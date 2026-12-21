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
# `start lab126_gui`), or a call to a function that contains one (start_ui)
# -- needs an earlier preventScreenSaver 1 in the same function, or earlier
# in the file for top-level code. The body of a function that runs the UI is
# checked at its call sites instead.
echo "== start lab126_gui guard"
while IFS= read -r f; do
    violations=$(awk '
        # Two passes over the same file: pass 1 finds the functions that run
        # `start lab126_gui`; pass 2 checks each start site.
        FNR == 1 { pass++ }
        /^[[:space:]]*#/ { next }
        pass == 1 {
            if ($0 ~ /^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)[[:space:]]*\{/) {
                f = $0; sub(/^[[:space:]]*/, "", f); sub(/[[:space:]]*\(.*/, "", f); fn = f; next
            }
            if ($0 ~ /^\}/) { fn = ""; next }
            if ($0 ~ /^[[:space:]]*(brun[[:space:]]+[0-9]+[[:space:]]+)?start[[:space:]]+lab126_gui([^A-Za-z0-9_]|$)/) {
                if (fn != "") start_fn[fn] = 1
            }
            next
        }
        pass == 2 {
            line = $0
            # POWERD=com.lab126.powerd lets "$POWERD" stand for the publisher.
            if (line ~ /^[[:space:]]*POWERD="?com\.lab126\.powerd"?[[:space:]]*$/) powerd_var = 1
            is_prev = 0
            if (line ~ /lipc-set-prop[[:space:]]+com\.lab126\.powerd[[:space:]]+preventScreenSaver[[:space:]]+1/) is_prev = 1
            if (powerd_var && line ~ /lipc-set-prop[[:space:]]+"?\$\{?POWERD\}?"?[[:space:]]+preventScreenSaver[[:space:]]+1/) is_prev = 1
            if (line ~ /^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)[[:space:]]*\{/) {
                f = line; sub(/^[[:space:]]*/, "", f); sub(/[[:space:]]*\(.*/, "", f)
                fn = f; fn_line = FNR; fn_prevent = 0; next
            }
            if (line ~ /^\}/) { fn = ""; fn_prevent = 0; next }
            if (is_prev) {
                if (fn != "") fn_prevent = 1
                else file_prevent_line = FNR
                next
            }
            is_site = 0
            direct = 0
            if (line ~ /^[[:space:]]*(brun[[:space:]]+[0-9]+[[:space:]]+)?start[[:space:]]+lab126_gui([^A-Za-z0-9_]|$)/) {
                is_site = 1; direct = 1
            } else {
                tmp = line
                sub(/^[[:space:]]*/, "", tmp)
                # `if ! start_ui ...` is a call site too.
                sub(/^if[[:space:]]+!?[[:space:]]*/, "", tmp)
                if (match(tmp, /^[A-Za-z_][A-Za-z0-9_]*/)) {
                    w = substr(tmp, 1, RLENGTH)
                    rest = substr(tmp, RLENGTH + 1)
                    if ((w in start_fn) && rest !~ /^[[:space:]]*\(\)[[:space:]]*\{/) is_site = 1
                }
            }
            if (!is_site) next
            # A start command inside a function that runs the UI (start_ui)
            # is checked where that function is called.
            if (direct && fn != "" && (fn in start_fn)) next
            ok = 0
            if (fn != "" && fn_prevent) ok = 1
            if (fn != "" && file_prevent_line > 0 && file_prevent_line < fn_line) ok = 1
            if (fn == "" && file_prevent_line > 0 && file_prevent_line < FNR) ok = 1
            if (!ok) printf "%s:%d: start lab126_gui without an earlier lipc-set-prop com.lab126.powerd preventScreenSaver 1 in the same function/file\n", FILENAME, FNR
        }
    ' "$f" "$f")
    if [ -n "$violations" ]; then
        say_fail "$f:"
        printf '%s\n' "$violations" | sed 's/^/    /' >&2
    fi
done <<EOF
$(find launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF

if [ "$fail" != 0 ]; then
    echo "check-scriptlets: FAILED" >&2
    exit 1
fi
echo "check-scriptlets: all checks passed"
