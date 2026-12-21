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
#      - runs `start lab126_gui` without an earlier
#        `lipc-set-prop com.lab126.powerd preventScreenSaver 1` in the same
#        function (or earlier in the file, for top-level code)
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

# Every `start lab126_gui` command line (leading word only, so a log line
# mentioning it does not count) needs an earlier preventScreenSaver 1 in
# the same function, or earlier in the file for top-level code.
echo "== start lab126_gui guard"
while IFS= read -r f; do
    violations=$(awk '
        /^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\(\)[[:space:]]*\{/ {
            fn = $0; sub(/^[[:space:]]*/, "", fn); sub(/[[:space:]]*\(.*/, "", fn)
            fn_line = NR; fn_prevent = 0; next
        }
        /^}/ { fn = ""; fn_prevent = 0 }
        # POWERD=com.lab126.powerd lets "$POWERD" stand for the publisher.
        /^[[:space:]]*POWERD="?com\.lab126\.powerd"?[[:space:]]*$/ { powerd_var = 1 }
        /lipc-set-prop[[:space:]]+com\.lab126\.powerd[[:space:]]+preventScreenSaver[[:space:]]+1/ ||
        (powerd_var && /lipc-set-prop[[:space:]]+"?\$\{?POWERD\}?"?[[:space:]]+preventScreenSaver[[:space:]]+1/) {
            if (fn != "") fn_prevent = 1
            file_prevent = NR; file_prevent_fn = fn
        }
        /^[[:space:]]*start[[:space:]]+lab126_gui([^A-Za-z0-9_]|$)/ {
            ok = 0
            if (fn != "" && fn_prevent) ok = 1
            if (fn == "" && file_prevent) ok = 1
            if (fn != "" && file_prevent && file_prevent_fn == "" && file_prevent < fn_line) ok = 1
            if (!ok) printf "%s:%d: start lab126_gui without an earlier lipc-set-prop com.lab126.powerd preventScreenSaver 1 in the same function/file\n", FILENAME, NR
        }
    ' "$f")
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
