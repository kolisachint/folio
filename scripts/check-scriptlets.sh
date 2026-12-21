#!/usr/bin/env bash
# Check every shell script that ships to, or runs against, the Kindle.
#
#   scripts/check-scriptlets.sh [--help]
#
# 1. Syntax: `sh -n` on every launchers/**/*.sh and scripts/*.sh
#    (`bash -n` where the shebang says bash).
# 2. ShellCheck `-s sh` on the launchers (busybox ash on the device) when
#    shellcheck is installed; skipped with a notice otherwise.
# 3. AGENTS.md power-safety guards on the launchers. The power button is
#    physically broken, so a launcher that re-enables suspend can brick the
#    session until the battery drains. FAIL if any launcher script:
#      - sets `preventScreenSaver 0`
#      - writes /sys/power/state (redirection, tee, or cp onto it)
#      - calls a suspend: `lipc-set-prop com.lab126.powerd ... suspend`,
#        `powerd_test -p`, or `echo mem`
#      - runs `start lab126_gui` (directly, or with `brun N start
#        lab126_gui`) without an earlier
#        `lipc-set-prop com.lab126.powerd preventScreenSaver 1` in the same
#        function (or earlier in the file, for top-level code); a call to a
#        function that runs `start lab126_gui` (start_ui) is a start site too
#      - sends a suspend-like event with `lipc-send-event` to powerd
#      - sets any com.lab126.powerd prop other than preventScreenSaver 1
#        (allowlist)
#      - attaches a `>> "$LOG"` redirect to a critical command (`start
#        lab126_gui`, `stop lab126_gui`, `lipc-set-prop`, `"$FOLIO"`): in
#        sh, a failed redirect skips the command, leaving the UI stopped or
#        the device asleep
#
# Comment-only lines are ignored by the grep guards. Exit 1 on any failure.

set -uo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

for arg in "$@"; do
    case "$arg" in
        -h|--help) usage; exit 0 ;;
        *) echo "check-scriptlets: unknown argument: $arg" >&2; usage >&2; exit 2 ;;
    esac
done

REPO=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
cd "$REPO"

fail=0
say_fail() { echo "FAIL: $*" >&2; fail=1; }

# --- 1. Syntax ---------------------------------------------------------------
echo "== syntax"
found=0
while IFS= read -r f; do
    found=1
    if head -n 1 "$f" | grep -q 'bash'; then
        checker="bash -n"
    else
        checker="sh -n"
    fi
    if ! $checker "$f" 2>/tmp/check-scriptlets-err.$$; then
        say_fail "$f: $checker failed"
        sed 's/^/    /' /tmp/check-scriptlets-err.$$ >&2
    else
        echo "ok: $f"
    fi
done <<EOF
$(find launchers scripts -name '*.sh' -type f | LC_ALL=C sort)
EOF
rm -f /tmp/check-scriptlets-err.$$
[ "$found" = 1 ] || say_fail "no .sh files found under launchers/ or scripts/"

# --- 2. ShellCheck (launchers only, busybox ash) ------------------------------
echo "== shellcheck (launchers, -s sh)"
if command -v shellcheck >/dev/null 2>&1; then
    # shellcheck disable=SC2046  # word splitting of the file list is intended
    if ! shellcheck -s sh $(find launchers -name '*.sh' -type f | LC_ALL=C sort); then
        say_fail "shellcheck reported problems in launchers/"
    fi
else
    echo "notice: shellcheck not installed; skipping (-s sh on launchers/)"
    echo "        install it (e.g. brew install shellcheck) to run this locally;"
    echo "        CI installs it and runs the same check."
fi

# The bounded-run helper is copied into each scriptlet that needs it; every
# copy must stay identical.
echo "== brun helper copies match"
brun_ref=
brun_ref_file=
while IFS= read -r f; do
    grep -q '^brun() {$' "$f" || continue
    block=$(sed -n '/^brun() {$/,/^}$/p' "$f")
    if [ -z "$brun_ref" ]; then
        brun_ref=$block
        brun_ref_file=$f
    elif [ "$block" != "$brun_ref" ]; then
        say_fail "$f: brun helper differs from $brun_ref_file"
    fi
done <<EOF
$(find launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF
if [ -z "$brun_ref" ]; then
    say_fail "brun helper not found in any launcher"
fi

# --- 3. Power-safety guards (launchers only) ----------------------------------
echo "== power-safety guards (launchers)"
# Non-comment text of a file, for the line-based greps below.
code_only() { grep -v '^[[:space:]]*#' "$1" || true; }

guard_grep() { # guard_grep <label> <extended-regex>
    label=$1; pattern=$2
    while IFS= read -r f; do
        if code_only "$f" | grep -qE "$pattern"; then
            say_fail "$f: $label"
            code_only "$f" | grep -nE "$pattern" | sed 's/^/    /' >&2
        fi
    done <<EOF
$(find launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF
}

guard_grep "sets preventScreenSaver 0 (AGENTS.md: keep-awake stays 1)" \
    'preventScreenSaver[[:space:]]+0([^0-9]|$)'
guard_grep "writes /sys/power/state (AGENTS.md: never suspend the device)" \
    '(>>?|tee|cp)[^#]*/sys/power/state'
guard_grep "lipc-set-prop com.lab126.powerd ... suspend (AGENTS.md: never suspend)" \
    'lipc-set-prop[[:space:]]+com\.lab126\.powerd[^#]*\bsuspend\b'
guard_grep "powerd_test -p (AGENTS.md: never suspend)" \
    'powerd_test[[:space:]]+(-p|.*-p\b)'
guard_grep "echo mem (AGENTS.md: never write mem to /sys/power/state)" \
    'echo[[:space:]]+mem([^[:alnum:]_]|$)'
guard_grep "lipc-send-event powerd suspend-like event (AGENTS.md: never suspend)" \
    'lipc-send-event[^#]*(com\.lab126\.powerd|\$\{?POWERD\}?)[^#]*([Ss]uspend|[Ss]creen[Ss]aver|[Pp]ower[Bb]utton)'

# Any lipc-set-prop on com.lab126.powerd must set exactly preventScreenSaver 1
# (allowlist). Trailing redirects, `|| :`, `# comment` are fine.
echo "== powerd lipc-set-prop allowlist"
while IFS= read -r f; do
    violations=$(awk '
        /^[[:space:]]*#/ { next }
        /^[[:space:]]*POWERD="?com\.lab126\.powerd"?[[:space:]]*$/ { powerd_var = 1 }
        /lipc-set-prop[[:space:]]+/ {
            line = $0
            if (line !~ /com\.lab126\.powerd/ && !(powerd_var && line ~ /\$\{?POWERD\}?/)) next
            rest = line
            sub(/.*lipc-set-prop[[:space:]]+[^[:space:]]+[[:space:]]*/, "", rest)
            if (rest ~ /^preventScreenSaver[[:space:]]+1([[:space:]]|$)/) {
                tail = rest
                sub(/^preventScreenSaver[[:space:]]+1/, "", tail)
                sub(/^[[:space:]]+/, "", tail)
                if (tail == "" || tail ~ /^([0-9]*>|2>|\|\||;|&&|#)/) next
            }
            printf "%s:%d: lipc-set-prop com.lab126.powerd other than preventScreenSaver 1\n", FILENAME, NR
        }
    ' "$f")
    if [ -n "$violations" ]; then
        say_fail "$f:"
        printf '%s\n' "$violations" | sed 's/^/    /' >&2
    fi
done <<EOF
$(find launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF

# In sh a redirection that fails to open means the command is not run, so a
# critical command must never carry `>> "$LOG"` (run it and call log after).
echo "== no log redirect on critical commands"
while IFS= read -r f; do
    violations=$(awk '
        /^[[:space:]]*#/ { next }
        /(start[[:space:]]+lab126_gui|stop[[:space:]]+lab126_gui|lipc-set-prop|[$]FOLIO|[$]TMP)/ && />>[[:space:]]*"?[$]\{?LOG\}?"?/ {
            printf "%s:%d: critical command with >> \"$LOG\" redirect\n", FILENAME, NR
        }
    ' "$f")
    if [ -n "$violations" ]; then
        say_fail "$f:"
        printf '%s\n' "$violations" | sed 's/^/    /' >&2
    fi
done <<EOF
$(find launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF

# Every UI start site -- `brun N start lab126_gui` (or a bare
# `start lab126_gui`), in any command position (`;`, `&&`, `||`, `!`,
# `while`, `$(...)`, `( ... )`, `brun "$X" ...`, `initctl ...`,
# `/sbin/start ...`), or a call to a function that contains one (start_ui)
# -- needs an earlier preventScreenSaver 1 in the same function, or earlier
# in the file for top-level code. Only a prevent command at the start of a
# line (after optional whitespace/brun N/if/!) counts: one inside a quoted
# log string does not. The body of a function that runs the UI is checked
# at its call sites instead.
start_guard_violations() { # <file>: print each unguarded start site
    awk '
        # Quote- and comment-stripped view of a line: a log/echo string
        # mentioning a command is not that command.
        function code_line(line,   out, i, c, q, n, dq, sq) {
            dq = "\""; sq = "\047"
            out = ""; q = ""; n = length(line)
            for (i = 1; i <= n; i++) {
                c = substr(line, i, 1)
                if (q != "") {
                    if (c == "\\") { i++; continue }
                    if (c == q) q = ""
                    continue
                }
                if (c == dq || c == sq) { q = c; out = out " "; continue }
                if (c == "#") break
                out = out c
            }
            return out
        }
        function is_direct_start(code) {
            return (code ~ /(^|[^A-Za-z0-9_])start[[:space:]]+lab126_gui([^A-Za-z0-9_]|$)/)
        }
        function note_calls(code,   name, re, hit) {
            hit = 0
            for (name in start_fn) {
                re = "(^|[^A-Za-z0-9_])" name "([^A-Za-z0-9_]|$)"
                if (code ~ re) { called[name] = 1; hit = 1 }
            }
            return hit
        }
        function is_prevent_cmd(line,   s) {
            s = line
            sub(/^[[:space:]]+/, "", s)
            while (s ~ /^(if|elif|then|else|do|while|until)[[:space:]]+/) {
                sub(/^[A-Za-z]+[[:space:]]+/, "", s)
            }
            while (s ~ /^![[:space:]]*/) {
                sub(/^![[:space:]]*/, "", s)
            }
            if (s ~ /^brun[[:space:]]+/) {
                sub(/^brun[[:space:]]+/, "", s)
                if (s ~ /^"/) {
                    sub(/^"[^"]*"/, "", s)
                } else {
                    sub(/^[^[:space:]]+/, "", s)
                }
                sub(/^[[:space:]]+/, "", s)
            }
            if (s !~ /^([^[:space:]]*\/)?lipc-set-prop[[:space:]]+/) return 0
            sub(/^([^[:space:]]*\/)?lipc-set-prop[[:space:]]+/, "", s)
            if (s ~ /^com\.lab126\.powerd[[:space:]]+preventScreenSaver[[:space:]]+1([^0-9]|$)/) return 1
            if (powerd_var && s ~ /^"?\$\{?POWERD\}?"?[[:space:]]+preventScreenSaver[[:space:]]+1([^0-9]|$)/) return 1
            return 0
        }
        # Three passes over the same file: pass 1 finds the functions that
        # run `start lab126_gui`; pass 2 checks each start site; pass 3
        # checks a direct start inside a function that is never called
        # (nothing else can check it at a call site).
        FNR == 1 { pass++; fn = ""; fn_prevent = 0; powerd_var = 0 }
        pass == 1 {
            line = $0
            if (line ~ /^[[:space:]]*#/) next
            if (line ~ /^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)[[:space:]]*\{/) {
                f = line; sub(/^[[:space:]]*/, "", f); sub(/[[:space:]]*\(.*/, "", f)
                fn = f
                next
            }
            if (line ~ /^[[:space:]]*}[[:space:]]*$/) { fn = ""; next }
            if (fn != "" && is_direct_start(code_line(line))) start_fn[fn] = 1
            next
        }
        pass == 2 {
            line = $0
            if (line ~ /^[[:space:]]*#/) next
            # POWERD=com.lab126.powerd lets "$POWERD" stand for the publisher.
            if (line ~ /^[[:space:]]*POWERD="?com\.lab126\.powerd"?[[:space:]]*$/) {
                powerd_var = 1
                next
            }
            if (line ~ /^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)[[:space:]]*\{/) {
                f = line; sub(/^[[:space:]]*/, "", f); sub(/[[:space:]]*\(.*/, "", f)
                fn = f; fn_line = FNR; fn_prevent = 0
                next
            }
            if (line ~ /^[[:space:]]*}[[:space:]]*$/) { fn = ""; fn_prevent = 0; next }
            if (is_prevent_cmd(line)) {
                if (fn != "") fn_prevent = 1
                else file_prevent_line = FNR
                next
            }
            code = code_line(line)
            direct = is_direct_start(code)
            call = note_calls(code)
            if (!direct && !call) next
            # A start command inside a function that runs the UI (start_ui)
            # is checked where that function is called.
            if (direct && fn != "" && (fn in start_fn)) next
            ok = 0
            if (fn != "" && fn_prevent) ok = 1
            if (fn != "" && file_prevent_line > 0 && file_prevent_line < fn_line) ok = 1
            if (fn == "" && file_prevent_line > 0 && file_prevent_line < FNR) ok = 1
            if (!ok) printf "%s:%d: start lab126_gui without an earlier lipc-set-prop com.lab126.powerd preventScreenSaver 1 in the same function/file\n", FILENAME, FNR
            next
        }
        pass == 3 {
            line = $0
            if (line ~ /^[[:space:]]*#/) next
            if (line ~ /^[[:space:]]*POWERD="?com\.lab126\.powerd"?[[:space:]]*$/) next
            if (line ~ /^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)[[:space:]]*\{/) {
                f = line; sub(/^[[:space:]]*/, "", f); sub(/[[:space:]]*\(.*/, "", f)
                fn = f; fn_line = FNR; fn_prevent = 0
                next
            }
            if (line ~ /^[[:space:]]*}[[:space:]]*$/) { fn = ""; fn_prevent = 0; next }
            if (is_prevent_cmd(line)) {
                if (fn != "") fn_prevent = 1
                next
            }
            if (fn == "" || !(fn in start_fn) || (fn in called)) next
            if (!is_direct_start(code_line(line))) next
            ok = 0
            if (fn_prevent) ok = 1
            if (file_prevent_line > 0 && file_prevent_line < fn_line) ok = 1
            if (!ok) printf "%s:%d: start lab126_gui without an earlier lipc-set-prop com.lab126.powerd preventScreenSaver 1 in the same function/file\n", FILENAME, FNR
            next
        }
    ' "$1" "$1" "$1"
}

echo "== start lab126_gui guard"
while IFS= read -r f; do
    violations=$(start_guard_violations "$f")
    if [ -n "$violations" ]; then
        say_fail "$f:"
        printf '%s\n' "$violations" | sed 's/^/    /' >&2
    fi
done <<EOF
$(find launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF

# Self-test: every known start call form must be caught, and a quoted log
# string mentioning the prevent command must not count as a command.
guard_sample_dir=$(mktemp -d "${TMPDIR:-/tmp}/check-scriptlets-guard.XXXXXX") || {
    say_fail "could not create a temp dir for the start guard self-test"
    guard_sample_dir=
}
guard_self_test() { # <label> <body line> (top level, unguarded)
    gs_label=$1
    gs_body=$2
    {
        echo '#!/bin/sh'
        echo 'POWERD=com.lab126.powerd'
        echo 'start_ui() {'
        echo '    brun 90 start lab126_gui >/dev/null 2>&1'
        echo '}'
        printf '%s\n' "$gs_body"
    } > "$guard_sample_dir/sample.sh"
    gs_out=$(start_guard_violations "$guard_sample_dir/sample.sh")
    # The body is line 6; a violation on another line (e.g. the helper
    # start_ui body) does not prove this form was caught.
    case "$gs_out" in
        *":6:"*) ;;
        *) say_fail "start guard self-test did not catch: $gs_label ($gs_body)" ;;
    esac
}
guard_self_test_fn() { # <label> <body line> inside an uncalled function
    gf_label=$1
    gf_body=$2
    {
        echo '#!/bin/sh'
        echo 'POWERD=com.lab126.powerd'
        echo 'start_ui() {'
        echo '    brun 90 start lab126_gui >/dev/null 2>&1'
        echo '}'
        echo 'restore_ui() {'
        printf '    %s\n' "$gf_body"
        echo '}'
    } > "$guard_sample_dir/fn.sh"
    gf_out=$(start_guard_violations "$guard_sample_dir/fn.sh")
    case "$gf_out" in
        *":7:"*) ;;
        *) say_fail "start guard self-test did not catch in a function: $gf_label ($gf_body)" ;;
    esac
}
if [ -n "$guard_sample_dir" ]; then
    guard_self_test "negated call" '! start_ui'
    guard_self_test "while negated call" 'while ! start_ui; do break; done'
    guard_self_test "if negated call" 'if ! start_ui; then :; fi'
    guard_self_test "or call" 'true || start_ui'
    guard_self_test "and call" 'true && start_ui'
    guard_self_test "command substitution call" 'x=$(start_ui)'
    guard_self_test "subshell call" '(start_ui)'
    guard_self_test "and direct start" 'true && start lab126_gui'
    guard_self_test "or direct start" 'true || start lab126_gui'
    guard_self_test "semicolon direct start" 'true; start lab126_gui'
    guard_self_test "brun variable limit" 'brun "$X" start lab126_gui'
    guard_self_test "initctl start" 'initctl start lab126_gui'
    guard_self_test "absolute path start" '/sbin/start lab126_gui'
    guard_self_test_fn "function-wrapped direct start" 'true && start lab126_gui'
    guard_self_test_fn "function-wrapped initctl start" 'initctl start lab126_gui'
    guard_self_test_fn "function-wrapped call" '! start_ui'

    # A prevent inside a quoted log string is not a command.
    {
        echo '#!/bin/sh'
        echo 'POWERD=com.lab126.powerd'
        echo 'start_ui() {'
        echo '    brun 90 start lab126_gui >/dev/null 2>&1'
        echo '}'
        echo 'restore_ui() {'
        echo '    log "lipc-set-prop com.lab126.powerd preventScreenSaver 1"'
        echo '    start_ui'
        echo '}'
    } > "$guard_sample_dir/logstring.sh"
    gl_out=$(start_guard_violations "$guard_sample_dir/logstring.sh")
    case "$gl_out" in
        *":8:"*) ;;
        *) say_fail "start guard self-test counted a quoted log prevent as a command" ;;
    esac

    # Positive sample: a real prevent line before the call must pass.
    {
        echo '#!/bin/sh'
        echo 'POWERD=com.lab126.powerd'
        echo 'start_ui() {'
        echo '    brun 90 start lab126_gui >/dev/null 2>&1'
        echo '}'
        echo 'restore_ui() {'
        echo '    brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :'
        echo '    start_ui'
        echo '}'
    } > "$guard_sample_dir/positive.sh"
    if [ -n "$(start_guard_violations "$guard_sample_dir/positive.sh")" ]; then
        say_fail "start guard self-test flagged a properly guarded start"
    fi
    rm -rf "$guard_sample_dir"
fi

if [ "$fail" != 0 ]; then
    echo "check-scriptlets: FAILED" >&2
    exit 1
fi
echo "check-scriptlets: all checks passed"
