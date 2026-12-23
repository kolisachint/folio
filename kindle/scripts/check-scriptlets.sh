#!/usr/bin/env bash
# Check every shell script that ships to, or runs against, the Kindle.
#
#   kindle/scripts/check-scriptlets.sh [--help]
#
# 1. Syntax: `sh -n` on every kindle/launchers/**/*.sh , kindle/scripts/*.sh and scripts/*.sh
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
#      - folio-wake-check.sh gains any write to sysfs/proc, wakealarm,
#        power/wakeup, a mount, a start/stop of lab126_gui, a lipc-send-event
#        or any lipc-set-prop other than preventScreenSaver 1
#      - any scriptlet other than folio-sleep-test.sh writes /sys/power/state
#        or an RTC wakealarm
#      - folio-sleep-test.sh writes anything in sysfs/proc besides the one
#        suspend write (mem to $STATE_PATH) and its own RTC wakealarm; its
#        suspend write must be the only one and come after the alarm
#        readback check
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
$(find kindle/launchers kindle/scripts scripts -name '*.sh' -type f | LC_ALL=C sort)
EOF
rm -f /tmp/check-scriptlets-err.$$
[ "$found" = 1 ] || say_fail "no .sh files found under kindle/launchers/ , kindle/scripts/ or scripts/"

# --- 2. ShellCheck (launchers only, busybox ash) ------------------------------
echo "== shellcheck (launchers, -s sh)"
if command -v shellcheck >/dev/null 2>&1; then
    # Warnings and errors only: what is reported must not depend on which
    # info-level hints a given shellcheck version adds. Excluded, checked by
    # hand and harmless here:
    #   SC2097/SC2098: `FOLIO_ROOT="$FOLIO_ROOT" ... exec sh "$FOLIO_TMP/..."`
    #     passes values on and expands the current ones, as intended.
    #   SC2320: `$?` after a `{ ...; } > "$OUT"` group, to catch a failed
    #     redirect.
    # shellcheck disable=SC2046  # word splitting of the file list is intended
    if ! shellcheck -s sh -S warning -e SC2097,SC2098,SC2320 $(find kindle/launchers -name '*.sh' -type f | LC_ALL=C sort); then
        say_fail "shellcheck reported problems in kindle/launchers/"
    fi
else
    echo "notice: shellcheck not installed; skipping (-s sh on kindle/launchers/)"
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
$(find kindle/launchers -name '*.sh' -type f | LC_ALL=C sort)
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
$(find kindle/launchers -name '*.sh' -type f | LC_ALL=C sort)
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
$(find kindle/launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF

# --- 3b. Wake-check read-only guard (folio-wake-check.sh) -------------------
# The wake check must never write sysfs/proc, wakealarm, power/wakeup or any
# other system file, never mount, never stop/start the stock UI, and never
# call lipc-set-prop for anything except the existing keep-awake assert
# (com.lab126.powerd preventScreenSaver 1). Its only log redirections are to
# $TMP_LOG or $OUT.
wake_check_violations() { # <file>: print every forbidden write / call
    awk '
    function norm_target(t,   x) {
        x = t
        gsub(/"/, "", x); gsub(/\047/, "", x)
        return x
    }
    function allowed_target(x) {
        return x == "/dev/null" || x == "&1" || x == "&2" || x == "&3" ||
               x == "$TMP_LOG" || x == "${TMP_LOG}" ||
               x == "$OUT" || x == "${OUT}"
    }
    BEGIN { gq = "" }
    {
        raw = $0
        # A quoted string that started on an earlier line is not shell code.
        if (gq != "") {
            n = length(raw); i = 1
            while (i <= n && gq != "") {
                c = substr(raw, i, 1)
                if (c == "\\" && i < n) { i += 2; continue }
                if (c == gq) gq = ""
                i++
            }
            next
        }
        scan = ""; plain = ""; n = length(raw); i = 1
        while (i <= n) {
            c = substr(raw, i, 1)
            if (gq != "") {
                scan = scan c
                if (c == "\\" && i < n) { i++; scan = scan substr(raw, i, 1); i++; continue }
                if (c == gq) gq = ""
                i++; continue
            }
            if (c == "\"" || c == "\047") { gq = c; scan = scan c; i++; continue }
            if (c == "#") break
            scan = scan c; plain = plain c; i++
        }
        if (scan ~ /lipc-set-prop[[:space:]]+/) {
            if (scan !~ /lipc-set-prop[[:space:]]+("?com\.lab126\.powerd"?|"?\$\{?POWERD\}?"?)[[:space:]]+preventScreenSaver[[:space:]]+1([[:space:]]|[0-9]*>|2>|\|\||;|&&|$)/) {
                printf "%s:%d: lipc-set-prop other than com.lab126.powerd preventScreenSaver 1\n", FILENAME, NR
            }
        }
        if (scan ~ /lipc-send-event/) {
            printf "%s:%d: lipc-send-event is forbidden in the wake check\n", FILENAME, NR
        }
        if (scan ~ /(^|[;&|([:space:]])(mount|umount)([[:space:]]|$)/) {
            printf "%s:%d: mount/umount is forbidden in the wake check\n", FILENAME, NR
        }
        if (scan ~ /(^|[;&|([:space:]])(start|stop)[[:space:]]+lab126_gui([^A-Za-z0-9_]|$)/) {
            printf "%s:%d: start/stop lab126_gui is forbidden in the wake check\n", FILENAME, NR
        }
        # Every output redirection in code (outside quotes) must target an
        # allowed log/device path.
        n = length(scan); q = ""; i = 1
        while (i <= n) {
            c = substr(scan, i, 1)
            if (q != "") {
                if (c == "\\" && i < n) { i += 2; continue }
                if (c == q) q = ""
                i++; continue
            }
            if (c == "\"" || c == "\047") { q = c; i++; continue }
            if (c == ">") {
                j = i + 1
                if (j <= n && substr(scan, j, 1) == ">") j++
                while (j <= n && substr(scan, j, 1) ~ /[ \t]/) j++
                tgt = ""
                if (j <= n && substr(scan, j, 1) == "&") {
                    tgt = "&"; j++
                    while (j <= n && substr(scan, j, 1) ~ /[0-9]/) {
                        tgt = tgt substr(scan, j, 1); j++
                    }
                } else if (j <= n && (substr(scan, j, 1) == "\"" || substr(scan, j, 1) == "\047")) {
                    qc = substr(scan, j, 1); tgt = qc; j++
                    while (j <= n) {
                        c2 = substr(scan, j, 1); tgt = tgt c2; j++
                        if (c2 == "\\" && j <= n) { tgt = tgt substr(scan, j, 1); j++; continue }
                        if (c2 == qc) break
                    }
                } else {
                    while (j <= n && substr(scan, j, 1) !~ /[ \t;&|();]/) {
                        tgt = tgt substr(scan, j, 1); j++
                    }
                }
                if (!allowed_target(norm_target(tgt))) {
                    printf "%s:%d: redirection to a non-log target (%s)\n", FILENAME, NR, tgt
                }
                i = j; continue
            }
            i++
        }
        if (scan ~ /(^|[;&|([:space:]])(tee|cp|mv|ln|install|dd|truncate|touch|chmod|chown|mkdir|rmdir|sed)[[:space:]]/ &&
            scan ~ /(\/sys\/|SYS_ROOT|sysfs|wakealarm|power\/wakeup|power\/state|hall_detect|wakeup_count|wakeup_active_count|wakeup_last_time_ms|PROC_ROOT)/) {
            printf "%s:%d: command may write a system path\n", FILENAME, NR
        }
        # Direct redirection to a system path, even inside a quoted sh -c.
        if (scan ~ />[[:space:]]*["\047]?(\/sys\/|\/proc\/|\$\{?SYS_ROOT\}?|\$\{?PROC_ROOT\}?|wakealarm|power\/wakeup|power\/state|hall_detect|wakeup_count|wakeup_active_count|wakeup_last_time_ms)/) {
            printf "%s:%d: redirection to a system path\n", FILENAME, NR
        }
    }
    ' "$1"
}

echo "== wake-check read-only guard"
wake_file=kindle/launchers/scriptlets/folio-wake-check.sh
if [ -f "$wake_file" ]; then
    violations=$(wake_check_violations "$wake_file")
    if [ -n "$violations" ]; then
        say_fail "$wake_file:"
        printf '%s\n' "$violations" | sed 's/^/    /' >&2
    fi
    # Self-test the guard: these forbidden lines must all be caught.
    wake_sample_dir=$(mktemp -d "${TMPDIR:-/tmp}/check-scriptlets-wake.XXXXXX") || {
        say_fail "could not create a temp dir for the wake guard self-test"
        wake_sample_dir=
    }
    if [ -n "$wake_sample_dir" ]; then
        wake_guard_catches() { # <label> <body line>
            wgc_label=$1
            wgc_body=$2
            {
                echo '#!/bin/sh'
                printf '%s\n' "$wgc_body"
            } > "$wake_sample_dir/sample.sh"
            if [ -z "$(wake_check_violations "$wake_sample_dir/sample.sh")" ]; then
                say_fail "wake guard self-test did not catch: $wgc_label ($wgc_body)"
            fi
        }
        wake_guard_catches "sysfs state write" 'echo mem > "$SYS_ROOT/power/state"'
        wake_guard_catches "sysfs power state literal" 'echo mem > /sys/power/state'
        wake_guard_catches "wakealarm write" 'echo 0 > /sys/class/rtc/rtc0/wakealarm'
        wake_guard_catches "power/wakeup write" 'echo disabled > /sys/devices/platform/x/power/wakeup'
        wake_guard_catches "indirect sysfs variable write" 'echo 1 > "$somevar"'
        wake_guard_catches "proc write" 'echo 1 > /proc/sys/foo'
        wake_guard_catches "curl-ish tee sysfs" 'printf 1 | tee /sys/power/state'
        wake_guard_catches "cp sysfs" 'cp x "$SYS_ROOT/power/state"'
        wake_guard_catches "lipc rtcWakeup" 'lipc-set-prop com.lab126.powerd rtcWakeup 1'
        wake_guard_catches "lipc suspend" 'lipc-set-prop com.lab126.cmd foo 1'
        wake_guard_catches "lipc send-event" 'lipc-send-event com.lab126.powerd suspend'
        wake_guard_catches "mount debugfs" 'mount -t debugfs none /sys/kernel/debug'
        wake_guard_catches "stop UI" 'stop lab126_gui'
        wake_guard_catches "quoted sh -c sysfs write" "sh -c 'echo 1 > /sys/power/state'"
        wake_guard_catches "quoted sh -c wakealarm write" "sh -c 'echo 0 > /sys/class/rtc/rtc0/wakealarm'"
        # Positive sample: an allowed read + keep-awake assert + log write.
        {
            echo '#!/bin/sh'
            echo 'POWERD=com.lab126.powerd'
            echo 'v=$(cat "$SYS_ROOT/power/state" 2>/dev/null)'
            echo 'brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :'
            echo 'printf "%s\n" "$v" >> "$TMP_LOG" 2>/dev/null || :'
        } > "$wake_sample_dir/positive.sh"
        if [ -n "$(wake_check_violations "$wake_sample_dir/positive.sh")" ]; then
            say_fail "wake guard self-test flagged an allowed read/keep-awake/log write"
            wake_check_violations "$wake_sample_dir/positive.sh" | sed 's/^/    /' >&2
        fi
        rm -rf "$wake_sample_dir"
    fi
else
    say_fail "$wake_file: wake check scriptlet missing"
fi

# --- 3c. Sleep-test guard (folio-sleep-test.sh) -----------------------------
# One-off, owner-approved test: this file alone may write the power state
# (exactly one write of mem, after the RTC alarm readback check) and its own
# snvs RTC wakealarm. Every other sysfs/proc write, a second suspend write, a
# suspend before the readback check, lipc-send-event, mount, or start/stop of
# lab126_gui is forbidden.
sleep_test_violations() { # <file>: print every violation
    awk '
    function norm_target(t,   x) {
        x = t
        gsub(/"/, "", x); gsub(/\047/, "", x)
        return x
    }
    function log_target(x) {
        return x == "/dev/null" || x == "&1" || x == "&2" || x == "&3" ||
               x == "$TMP_LOG" || x == "${TMP_LOG}" ||
               x == "$OUT" || x == "${OUT}" ||
               x == "$note_tmp" || x == "${note_tmp}"
    }
    function allowed_target(x) {
        return log_target(x) ||
               x == "$STATE_PATH" || x == "${STATE_PATH}" ||
               x == "$RTC_WAKEALARM" || x == "${RTC_WAKEALARM}" ||
               x == "$PMIC_RTC_WAKEALARM" || x == "${PMIC_RTC_WAKEALARM}"
    }
    function emit(msg) {
        printf "%s:%d: %s\n", FILENAME, FNR, msg
    }
    BEGIN {
        gq = ""; rb_line = 0; refuse_after_rb = 0
        pmic_rb_line = 0; pmic_refuse_after_rb = 0; state_writes = 0
    }
    {
        raw = $0
        if (gq != "") {
            n = length(raw); i = 1
            while (i <= n && gq != "") {
                c = substr(raw, i, 1)
                if (c == "\\" && i < n) { i += 2; continue }
                if (c == gq) gq = ""
                i++
            }
            next
        }
        scan = ""; n = length(raw); i = 1
        while (i <= n) {
            c = substr(raw, i, 1)
            if (gq != "") {
                scan = scan c
                if (c == "\\" && i < n) { i++; scan = scan substr(raw, i, 1); i++; continue }
                if (c == gq) gq = ""
                i++; continue
            }
            if (c == "\"" || c == "\047") { gq = c; scan = scan c; i++; continue }
            if (c == "#") break
            scan = scan c; i++
        }
        if (scan ~ /lipc-set-prop[[:space:]]+/) {
            if (scan !~ /lipc-set-prop[[:space:]]+("?com\.lab126\.powerd"?|"?\$\{?POWERD\}?"?)[[:space:]]+preventScreenSaver[[:space:]]+1([[:space:]]|[0-9]*>|2>|\|\||;|&&|$)/) {
                emit("lipc-set-prop other than com.lab126.powerd preventScreenSaver 1")
            }
        }
        if (scan ~ /lipc-send-event/) emit("lipc-send-event is forbidden")
        if (scan ~ /(^|[;&|([:space:]])(mount|umount)([[:space:]]|$)/) emit("mount/umount is forbidden")
        if (scan ~ /(^|[;&|([:space:]])(start|stop)[[:space:]]+lab126_gui([^A-Za-z0-9_]|$)/)
            emit("start/stop lab126_gui is forbidden")
        if (scan ~ /^[[:space:]]*SLEEP_STATE=/) {
            sleep_state_assign++
            v = scan
            sub(/^[[:space:]]*SLEEP_STATE=/, "", v)
            sub(/[[:space:]].*$/, "", v)
            if (v != "mem") emit("SLEEP_STATE must be mem")
            sleep_state_declared = 1
        }
        if (scan ~ /^[[:space:]]*STATE_PATH=/) {
            state_path_assign++
            v = scan
            sub(/^[[:space:]]*STATE_PATH=/, "", v)
            sub(/[[:space:]].*$/, "", v)
            if (v != "$SYS_ROOT/power/state") emit("STATE_PATH must be $SYS_ROOT/power/state")
        }
        if (scan ~ /read_trim[[:space:]]+"?\$\{?RTC_WAKEALARM/) {
            rb_line = FNR
            refuse_after_rb = 0
        }
        if (scan ~ /read_trim[[:space:]]+"?\$\{?PMIC_RTC_WAKEALARM/) {
            pmic_rb_line = FNR
            pmic_refuse_after_rb = 0
        }
        if (rb_line > 0 && FNR > rb_line && scan ~ /(^|[;&|([:space:]])(refuse|exit)([[:space:]]|$)/ && refuse_after_rb == 0)
            refuse_after_rb = FNR
        if (pmic_rb_line > 0 && FNR > pmic_rb_line && scan ~ /(^|[;&|([:space:]])(refuse|exit)([[:space:]]|$)/ && pmic_refuse_after_rb == 0)
            pmic_refuse_after_rb = FNR
        # write_wakealarm call sites with literal targets count as
        # wakealarm writes; its one indirect redirect (to $1) inside
        # the helper is sanctioned, so the literal targets at the call
        # sites remain what the guard checks.
        if (scan ~ /^write_wakealarm\(\)/) in_wa_helper = 1
        if (in_wa_helper && scan ~ /^}/) in_wa_helper = 0
        if (scan ~ /(^|[;&|([:space:]])write_wakealarm[[:space:]]+"?\$\{?PMIC_RTC_WAKEALARM/) {
            wakealarm_writes++
            if (pmic_wakealarm_first == 0) pmic_wakealarm_first = FNR
        } else if (scan ~ /(^|[;&|([:space:]])write_wakealarm[[:space:]]+"?\$\{?RTC_WAKEALARM/) {
            wakealarm_writes++
            if (wakealarm_first == 0) wakealarm_first = FNR
        }
        # Output redirections.
        n = length(scan); q = ""; i = 1
        while (i <= n) {
            c = substr(scan, i, 1)
            if (q != "") {
                if (c == "\\" && i < n) { i += 2; continue }
                if (c == q) q = ""
                i++; continue
            }
            if (c == "\"" || c == "\047") { q = c; i++; continue }
            if (c == ">") {
                j = i + 1
                if (j <= n && substr(scan, j, 1) == ">") j++
                while (j <= n && substr(scan, j, 1) ~ /[ \t]/) j++
                tgt = ""
                if (j <= n && substr(scan, j, 1) == "&") {
                    tgt = "&"; j++
                    while (j <= n && substr(scan, j, 1) ~ /[0-9]/) {
                        tgt = tgt substr(scan, j, 1); j++
                    }
                } else if (j <= n && (substr(scan, j, 1) == "\"" || substr(scan, j, 1) == "\047")) {
                    qc = substr(scan, j, 1); tgt = qc; j++
                    while (j <= n) {
                        c2 = substr(scan, j, 1); tgt = tgt c2; j++
                        if (c2 == "\\" && j <= n) { tgt = tgt substr(scan, j, 1); j++; continue }
                        if (c2 == qc) break
                    }
                } else {
                    while (j <= n && substr(scan, j, 1) !~ /[ \t;&|();]/) {
                        tgt = tgt substr(scan, j, 1); j++
                    }
                }
                tg = norm_target(tgt)
                if (tg ~ /(STATE_PATH|power\/state)/) {
                    state_writes++
                    last_state_line = FNR
                    if (!(tg == "$STATE_PATH" || tg == "${STATE_PATH}"))
                        emit("power state write target must be $STATE_PATH")
                    if (scan !~ /\$SLEEP_STATE|\$\{SLEEP_STATE\}/)
                        emit("power state write must use $SLEEP_STATE")
                } else if (tg ~ /(RTC_WAKEALARM|wakealarm)/) {
                    wakealarm_writes++
                    if (tg ~ /PMIC_RTC_WAKEALARM|PMIC_RTC_DIR\/wakealarm/) {
                        if (pmic_wakealarm_first == 0) pmic_wakealarm_first = FNR
                        if (!(tg == "$PMIC_RTC_WAKEALARM" || tg == "${PMIC_RTC_WAKEALARM}" ||
                              tg == "$PMIC_RTC_DIR/wakealarm" || tg == "${PMIC_RTC_DIR}/wakealarm"))
                            emit("bd7181x-rtc wakealarm write target must be $PMIC_RTC_WAKEALARM")
                    } else {
                        if (wakealarm_first == 0) wakealarm_first = FNR
                        if (!(tg == "$RTC_WAKEALARM" || tg == "${RTC_WAKEALARM}" ||
                              tg == "$RTC_DIR/wakealarm" || tg == "${RTC_DIR}/wakealarm"))
                            emit("snvs wakealarm write target must be $RTC_WAKEALARM")
                    }
                } else if (!log_target(tg) && !(in_wa_helper && tg == "$1")) {
                    emit("redirection to a non-log target (" tgt ")")
                }
                i = j; continue
            }
            i++
        }
        if (scan ~ /(^|[;&|([:space:]])(tee|cp|mv|ln|install|dd|truncate|touch|chmod|chown|rmdir|sed)[[:space:]]/ &&
            tolower(scan) ~ /(\/sys\/|sys_root|sysfs|wakealarm|power\/wakeup|power\/state|proc_root|state_path)/) {
            emit("command may write a system path")
        }
        if (scan ~ />[[:space:]]*["\047]?(\/sys\/|\/proc\/|\$\{?SYS_ROOT\}?|\$\{?PROC_ROOT\}?|power\/wakeup|power\/state)/)
            emit("redirection to a system path")
    }
    END {
        if (!sleep_state_declared) printf "%s: missing SLEEP_STATE=mem\n", FILENAME
        if (state_path_assign != 1) printf "%s: STATE_PATH must be assigned once\n", FILENAME
        if (state_writes != 1)
            printf "%s: must have exactly one suspend write (found %d)\n", FILENAME, state_writes
        if (rb_line == 0) printf "%s: missing snvs RTC alarm readback\n", FILENAME
        else if (last_state_line > 0 && !(rb_line < last_state_line))
            printf "%s: suspend write must come after the snvs alarm readback (%d >= %d)\n", FILENAME, last_state_line, rb_line
        if (rb_line > 0 && last_state_line > 0 && !(refuse_after_rb > rb_line && refuse_after_rb < last_state_line))
            printf "%s: no snvs alarm readback refusal check before suspend\n", FILENAME
        if (pmic_rb_line == 0) printf "%s: missing bd7181x-rtc alarm readback\n", FILENAME
        else if (last_state_line > 0 && !(pmic_rb_line < last_state_line))
            printf "%s: suspend write must come after the bd7181x-rtc alarm readback (%d >= %d)\n", FILENAME, last_state_line, pmic_rb_line
        if (pmic_rb_line > 0 && last_state_line > 0 && !(pmic_refuse_after_rb > pmic_rb_line && pmic_refuse_after_rb < last_state_line))
            printf "%s: no bd7181x-rtc alarm readback refusal check before suspend\n", FILENAME
        if (wakealarm_first == 0 || (rb_line > 0 && !(wakealarm_first < rb_line)))
            printf "%s: snvs wakealarm must be written before its readback check\n", FILENAME
        if (pmic_wakealarm_first == 0 || (pmic_rb_line > 0 && !(pmic_wakealarm_first < pmic_rb_line)))
            printf "%s: bd7181x-rtc wakealarm must be written before its readback check\n", FILENAME
    }
    ' "$1"
}

# Every scriptlet other than folio-sleep-test.sh must stay read-only on
# /sys/power/state and any RTC wakealarm.
other_power_writes_violations() { # <file>
    awk '
    /^[[:space:]]*#/ { next }
    {
        low = tolower($0)
        if (low ~ /(>>?)[[:space:]]*["\047]?[^[:space:];&|)]*(wakealarm|power\/state|state_path|rtc_wakealarm|wake_alarm)/ ||
            low ~ /(^|[;&|([:space:]])(tee|cp|mv|dd|ln|install|truncate)[[:space:]][^#]*(wakealarm|power\/state|rtc_wakealarm|wake_alarm)/) {
            printf "%s:%d: writes power state or wakealarm (only folio-sleep-test.sh may)\n", FILENAME, FNR
        }
    }
    ' "$1"
}

echo "== sleep-test guard"
sleep_file=kindle/launchers/scriptlets/folio-sleep-test.sh
if [ -f "$sleep_file" ]; then
    violations=$(sleep_test_violations "$sleep_file")
    if [ -n "$violations" ]; then
        say_fail "$sleep_file:"
        printf '%s\n' "$violations" | sed 's/^/    /' >&2
    fi
    # Other scriptlets must not write the power state or a wakealarm.
    while IFS= read -r f; do
        [ "$f" = "$sleep_file" ] && continue
        violations=$(other_power_writes_violations "$f")
        if [ -n "$violations" ]; then
            say_fail "$f:"
            printf '%s\n' "$violations" | sed 's/^/    /' >&2
        fi
    done <<EOF
$(find kindle/launchers -name '*.sh' -type f | LC_ALL=C sort)
EOF
    # Self-test the sleep-test guard.
    sleep_sample_dir=$(mktemp -d "${TMPDIR:-/tmp}/check-scriptlets-sleep.XXXXXX") || {
        say_fail "could not create a temp dir for the sleep guard self-test"
        sleep_sample_dir=
    }
    if [ -n "$sleep_sample_dir" ]; then
        sleep_base() {
            cat > "$1" <<'SLEEPEOF'
#!/bin/sh
SLEEP_STATE=mem
STATE_PATH=$SYS_ROOT/power/state
RTC_WAKEALARM=$RTC_DIR/wakealarm
PMIC_RTC_WAKEALARM=$PMIC_RTC_DIR/wakealarm
printf '0\n' > "$RTC_WAKEALARM" 2>/dev/null || :
printf '%s\n' "$target" > "$RTC_WAKEALARM" 2>/dev/null || :
alarm_rb=$(read_trim "$RTC_WAKEALARM")
if [ "$alarm_rb" != "$target" ]; then
    refuse "snvs bad readback"
fi
printf '0\n' > "$PMIC_RTC_WAKEALARM" 2>/dev/null || :
printf '%s\n' "$pmic_target" > "$PMIC_RTC_WAKEALARM" 2>/dev/null || :
pmic_alarm_rb=$(read_trim "$PMIC_RTC_WAKEALARM")
if [ "$pmic_alarm_rb" != "$pmic_target" ]; then
    refuse "bd7181x-rtc bad readback"
fi
printf '%s\n' "$SLEEP_STATE" > "$STATE_PATH" 2>/dev/null
SLEEPEOF
        }
        sleep_helper_positive() {
            cat > "$1" <<'SLEEPEOF'
#!/bin/sh
SLEEP_STATE=mem
STATE_PATH=$SYS_ROOT/power/state
RTC_WAKEALARM=$RTC_DIR/wakealarm
PMIC_RTC_WAKEALARM=$PMIC_RTC_DIR/wakealarm
write_wakealarm() {
    printf '%s\n' "$2" > "$1" 2>/dev/null || :
}
write_wakealarm "$RTC_WAKEALARM" 0
write_wakealarm "$RTC_WAKEALARM" "$target"
alarm_rb=$(read_trim "$RTC_WAKEALARM")
if [ "$alarm_rb" != "$target" ]; then
    refuse "snvs bad readback"
fi
write_wakealarm "$PMIC_RTC_WAKEALARM" 0
write_wakealarm "$PMIC_RTC_WAKEALARM" "$pmic_target"
pmic_alarm_rb=$(read_trim "$PMIC_RTC_WAKEALARM")
if [ "$pmic_alarm_rb" != "$pmic_target" ]; then
    refuse "bd7181x-rtc bad readback"
fi
printf '%s\n' "$SLEEP_STATE" > "$STATE_PATH" 2>/dev/null
SLEEPEOF
        }
        sleep_helper_positive "$sleep_sample_dir/positive-helper.sh"
        sv_posh=$(sleep_test_violations "$sleep_sample_dir/positive-helper.sh")
        if [ -n "$sv_posh" ]; then
            say_fail "sleep guard self-test flagged the write_wakealarm helper sample"
            printf '%s\n' "$sv_posh" | sed 's/^/    /' >&2
        fi
        sv_helper_late() {
            cat > "$1" <<'SLEEPEOF'
#!/bin/sh
SLEEP_STATE=mem
STATE_PATH=$SYS_ROOT/power/state
RTC_WAKEALARM=$RTC_DIR/wakealarm
PMIC_RTC_WAKEALARM=$PMIC_RTC_DIR/wakealarm
write_wakealarm() {
    printf '%s\n' "$2" > "$1" 2>/dev/null || :
}
alarm_rb=$(read_trim "$RTC_WAKEALARM")
if [ "$alarm_rb" != "$target" ]; then
    refuse "snvs bad readback"
fi
pmic_alarm_rb=$(read_trim "$PMIC_RTC_WAKEALARM")
if [ "$pmic_alarm_rb" != "$pmic_target" ]; then
    refuse "bd7181x-rtc bad readback"
fi
write_wakealarm "$RTC_WAKEALARM" "$target"
write_wakealarm "$PMIC_RTC_WAKEALARM" "$pmic_target"
printf '%s\n' "$SLEEP_STATE" > "$STATE_PATH" 2>/dev/null
SLEEPEOF
        }
        sleep_base "$sleep_sample_dir/positive.sh"
        sv_pos=$(sleep_test_violations "$sleep_sample_dir/positive.sh")
        if [ -n "$sv_pos" ]; then
            say_fail "sleep guard self-test flagged a valid minimal sample"
            printf '%s\n' "$sv_pos" | sed 's/^/    /' >&2
        fi
        sleep_guard_catches() { # <label> <builder fn>
            sgc_label=$1
            sgc_build=$2
            "$sgc_build" "$sleep_sample_dir/case.sh"
            if [ -z "$(sleep_test_violations "$sleep_sample_dir/case.sh")" ]; then
                say_fail "sleep guard self-test did not catch: $sgc_label"
            fi
        }
        sv_extra_suspend() { sleep_base "$1"; echo 'printf mem > "$STATE_PATH"' >> "$1"; }
        sv_early_suspend() {
            cat > "$1" <<'SLEEPEOF'
#!/bin/sh
SLEEP_STATE=mem
STATE_PATH=$SYS_ROOT/power/state
RTC_WAKEALARM=$RTC_DIR/wakealarm
PMIC_RTC_WAKEALARM=$PMIC_RTC_DIR/wakealarm
printf '%s\n' "$target" > "$RTC_WAKEALARM" 2>/dev/null || :
printf '%s\n' "$pmic_target" > "$PMIC_RTC_WAKEALARM" 2>/dev/null || :
alarm_rb=$(read_trim "$RTC_WAKEALARM")
if [ "$alarm_rb" != "$target" ]; then
    refuse "snvs bad readback"
fi
printf '%s\n' "$SLEEP_STATE" > "$STATE_PATH" 2>/dev/null
pmic_alarm_rb=$(read_trim "$PMIC_RTC_WAKEALARM")
if [ "$pmic_alarm_rb" != "$pmic_target" ]; then
    refuse "bd7181x-rtc bad readback"
fi
SLEEPEOF
        }
        sv_no_readback() {
            sleep_base "$1"
            sed -i.bak '/read_trim.*\$RTC_WAKEALARM/d' "$1"
        }
        sv_no_pmic_readback() {
            sleep_base "$1"
            sed -i.bak '/read_trim.*\$PMIC_RTC_WAKEALARM/d' "$1"
        }
        sv_wrong_state() {
            sleep_base "$1"
            sed -i.bak 's/^SLEEP_STATE=mem/SLEEP_STATE=freeze/' "$1"
        }
        sv_literal_state() {
            sleep_base "$1"
            sed -i.bak 's/"\$SLEEP_STATE" >/"mem" >/' "$1"
        }
        sv_other_sysfs() { sleep_base "$1"; echo 'printf 0 > "$SYS_ROOT/class/rtc/rtc0/wakealarm"' >> "$1"; }
        sv_power_wakeup() { sleep_base "$1"; echo 'printf enabled > "$SYS_ROOT/devices/x/power/wakeup"' >> "$1"; }
        sv_proc_write() { sleep_base "$1"; echo 'printf 1 > /proc/sys/foo' >> "$1"; }
        sv_lipc_suspend() { sleep_base "$1"; echo 'lipc-set-prop com.lab126.powerd suspend 1' >> "$1"; }
        sv_lipc_event() { sleep_base "$1"; echo 'lipc-send-event com.lab126.powerd suspend' >> "$1"; }
        sv_start_ui() { sleep_base "$1"; echo 'start lab126_gui' >> "$1"; }
        sv_cp_state() { sleep_base "$1"; echo 'cp x "$STATE_PATH"' >> "$1"; }
        sleep_guard_catches "helper writes after readback" sv_helper_late
        sleep_guard_catches "second suspend write" sv_extra_suspend
        sleep_guard_catches "suspend before alarm readback" sv_early_suspend
        sleep_guard_catches "missing snvs alarm readback" sv_no_readback
        sleep_guard_catches "missing bd7181x-rtc alarm readback" sv_no_pmic_readback
        sleep_guard_catches "SLEEP_STATE not mem" sv_wrong_state
        sleep_guard_catches "literal state value" sv_literal_state
        sleep_guard_catches "other sysfs write" sv_other_sysfs
        sleep_guard_catches "power/wakeup write" sv_power_wakeup
        sleep_guard_catches "proc write" sv_proc_write
        sleep_guard_catches "lipc suspend" sv_lipc_suspend
        sleep_guard_catches "lipc send-event" sv_lipc_event
        sleep_guard_catches "start lab126_gui" sv_start_ui
        sleep_guard_catches "cp onto state" sv_cp_state
        # Other scriptlets: wakealarm/state writes caught, read-only allowed.
        other_guard_catches() { # <label> <body line>
            ogc_label=$1
            ogc_body=$2
            {
                echo '#!/bin/sh'
                printf '%s\n' "$ogc_body"
            } > "$sleep_sample_dir/other.sh"
            if [ -z "$(other_power_writes_violations "$sleep_sample_dir/other.sh")" ]; then
                say_fail "other scriptlet guard self-test did not catch: $ogc_label"
            fi
        }
        other_guard_catches "literal wakealarm write" 'printf 0 > /sys/class/rtc/rtc1/wakealarm'
        other_guard_catches "variable wakealarm write" 'printf 0 > "$RTC_WAKEALARM"'
        other_guard_catches "variable power state write" 'printf mem > "$SYS_ROOT/power/state"'
        other_guard_catches "cp onto wakealarm" 'cp x /sys/class/rtc/rtc1/wakealarm'
        {
            echo '#!/bin/sh'
            echo 'v=$(cat "$SYS_ROOT/power/state" 2>/dev/null)'
            echo 'show_file "$rtc_d/wakealarm"'
            echo 'printf "%s\n" "$v" >> "$TMP_LOG" 2>/dev/null || :'
        } > "$sleep_sample_dir/other-ok.sh"
        if [ -n "$(other_power_writes_violations "$sleep_sample_dir/other-ok.sh")" ]; then
            say_fail "other scriptlet guard self-test flagged a read-only sample"
        fi
        rm -rf "$sleep_sample_dir"
    fi
else
    say_fail "$sleep_file: sleep test scriptlet missing"
fi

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
$(find kindle/launchers -name '*.sh' -type f | LC_ALL=C sort)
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
$(find kindle/launchers -name '*.sh' -type f | LC_ALL=C sort)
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
