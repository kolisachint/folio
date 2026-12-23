#!/bin/sh
# Host test harness for the Folio launcher scriptlets (kindle/launchers/scriptlets).
#
# Usage: sh kindle/scripts/test-launchers.sh
#        TEST_SH=dash dash kindle/scripts/test-launchers.sh   (scriptlets under dash)
#
# No device, no Kindle, no lipc: runs the scriptlets on the host against
# fake lipc-get-prop, lipc-set-prop, stop, start, pidof, sleep and sha256sum
# plus a fake $FOLIO_ROOT/folio/folio, and prints PASS/FAIL per check.
# POSIX sh: works under dash (/bin/sh on ubuntu-latest) and bash 3.2 (macOS).
#
# How the fakes beat the scriptlets' PATH prepend
# ----------------------------------------------
# Every scriptlet does PATH=/sbin:/usr/sbin:/bin:/usr/bin:$PATH, so a fake
# that shares a name with a host tool loses the race: on Linux /usr/bin has
# pidof and /bin has sleep, on macOS /bin has sleep. lipc-*, stop and start
# have no host counterpart, so for them a fake earlier on PATH is enough.
# For the colliding names the harness runs each scriptlet through a small
# runner (sourced into the same shell) that defines sleep and pidof as shell
# functions pointing at the fakes. Functions are looked up before PATH and
# are inherited by subshells, so the keep-awake guardian gets the fake sleep
# too. The scriptlet text itself is not modified.
#
# Every fake appends a line to $CALL_LOG, and the checks read that log, so a
# fake that did not win shows up as a missing call rather than a silent pass.
#
# Isolation: each scenario gets its own root, FOLIO_TMP (every /tmp path in
# the scriptlets, including the launch lock) and events dir, and any process
# it left behind is killed and reaped before the next one starts.

set -u

# Shell that runs the scriptlets (default sh).
TEST_SH=${TEST_SH:-sh}

here=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$here/../.." && pwd)
SCRIPTLETS=$REPO/kindle/launchers/scriptlets

WORK=$(mktemp -d "${TMPDIR:-/tmp}/folio-launcher-test.XXXXXX") || exit 1
FAKE_BIN=$WORK/bin
ROOT=$WORK/us
CALL_DIR=$WORK/calls
PROC_ROOT=$WORK/proc
mkdir -p "$PROC_ROOT"
# Before the fake bin is prepended: a real sleep for a live lock holder.
REAL_SLEEP=$(command -v sleep)
REAL_AWK=$(command -v awk)

trap 'cleanup' EXIT
cleanup() {
    if command -v reap_pids >/dev/null 2>&1; then
        reap_pids
    fi
    rm -rf "$WORK"
}

pass=0
fail=0
check() { # check <name> <command...>
    name=$1
    shift
    if "$@" >/dev/null 2>&1; then
        echo "PASS $name"
        pass=$((pass + 1))
    else
        echo "FAIL $name"
        # Context for a flaky failure: the scriptlet's exit code and output.
        echo "    code=${CODE:-} out: $(printf '%s' "${OUT:-}" | head -n 3 | tr '\n' '|')"
        fail=$((fail + 1))
    fi
}

# ----- fakes -----
mkdir -p "$FAKE_BIN" "$CALL_DIR" "$ROOT/folio"

cat > "$FAKE_BIN/lipc-set-prop" <<'EOF'
#!/bin/sh
echo "lipc-set-prop $*" >> "$CALL_LOG"
# Wedged test: never return, so brun must bound and kill it.
if [ -f "$EVENTS_DIR/wedge_lipc" ]; then
    exec /bin/sleep 30
fi
# Optional: let a keep-awake re-assert make the fake read-back 1 (wake test).
if [ -f "$EVENTS_DIR/lipc_set_updates_readback" ] &&
   [ "$1" = "com.lab126.powerd" ] && [ "$2" = "preventScreenSaver" ] &&
   [ "$3" = "1" ]; then
    printf '1' > "$READBACK"
fi
exit 0
EOF

cat > "$FAKE_BIN/lipc-get-prop" <<'EOF'
#!/bin/sh
# $1 publisher, $2 property
echo "lipc-get-prop $*" >> "$CALL_LOG"
case "$2" in
    preventScreenSaver)
        # No READBACK file means lipc-get-prop failed: exit 1, no output.
        [ -f "$READBACK" ] || exit 1
        # Sleep-test scenario: simulate keep-awake lost right after resume.
        if [ -f "$EVENTS_DIR/resume_keep_awake_0" ] &&
           [ ! -f "$EVENTS_DIR/resume_keep_awake_0_hit" ] &&
           [ -f "$SYS_ROOT/power/state" ] &&
           [ "$(tr -d ' \r\n' < "$SYS_ROOT/power/state" 2>/dev/null)" = "mem" ]; then
            : > "$EVENTS_DIR/resume_keep_awake_0_hit"
            echo 0
            exit 0
        fi
        cat "$READBACK"
        ;;
    battLevel)
        if [ -f "$EVENTS_DIR/batt_unreadable" ]; then exit 1; fi
        # Sleep-test TERM test: hold the 2nd battLevel call (after arming,
        # before the suspend write) so the test can signal the script.
        if [ -f "$EVENTS_DIR/sleep_delay_batt_before_suspend" ]; then
            _bc=0
            [ -f "$EVENTS_DIR/sleep_batt_count" ] && _bc=$(cat "$EVENTS_DIR/sleep_batt_count")
            _bc=$((_bc + 1))
            echo "$_bc" > "$EVENTS_DIR/sleep_batt_count"
            if [ "$_bc" -eq 2 ]; then
                : > "$EVENTS_DIR/before_suspend_hit"
                /bin/sleep 1
            fi
        fi
        if [ -f "$EVENTS_DIR/batt_level" ]; then
            cat "$EVENTS_DIR/batt_level"
        else
            echo 87
        fi
        ;;
    status) echo Active ;;
    isCharging)
        if [ -f "$EVENTS_DIR/slow_is_charging" ]; then
            /bin/sleep 0.5
            if [ -f "$PROC_ROOT/uptime" ]; then
                awk -v a="60" 'NR == 1 { printf "%.2f 0.00\n", $1 + a; exit }' \
                    "$PROC_ROOT/uptime" > "$PROC_ROOT/uptime.new.$$" 2>/dev/null &&
                    mv "$PROC_ROOT/uptime.new.$$" "$PROC_ROOT/uptime"
            fi
        fi
        if [ -f "$EVENTS_DIR/is_charging" ]; then
            cat "$EVENTS_DIR/is_charging"
        else
            exit 1
        fi
        ;;
    *) exit 1 ;;
esac
EOF

cat > "$FAKE_BIN/stop" <<'EOF'
#!/bin/sh
echo "stop $*" >> "$CALL_LOG"
# stop_fail: upstart stop fails (the status fake decides if it stopped).
if [ -f "$EVENTS_DIR/stop_fail" ]; then exit 1; fi
# release_lock test: overwrite our lock's pid with someone else's while we run.
if [ -f "$EVENTS_DIR/steal_lock_pid" ]; then
    cat "$EVENTS_DIR/steal_lock_pid" > "$FOLIO_LOCK/pid" 2>/dev/null
fi
exit 0
EOF

cat > "$FAKE_BIN/start" <<'EOF'
#!/bin/sh
echo "start $*" >> "$CALL_LOG"
: > "$EVENTS_DIR/start_attempted"
# Wedged test: never return, so brun must bound and kill it.
if [ -f "$EVENTS_DIR/wedge_start" ]; then
    exec /bin/sleep 30
fi
if [ -f "$EVENTS_DIR/start_always_fail" ]; then exit 1; fi
if [ -f "$EVENTS_DIR/start_fail_once" ]; then rm -f "$EVENTS_DIR/start_fail_once"; exit 1; fi
exit 0
EOF

# upstart job status. Default: stopped (stop/). ui_running: start/running;
# ui_running_after_start: start/running once start has been attempted (the
# `start` exit-1-on-running-job case).
cat > "$FAKE_BIN/status" <<'EOF'
#!/bin/sh
echo "status $*" >> "$CALL_LOG"
if [ -f "$EVENTS_DIR/ui_running" ]; then
    echo "lab126_gui start/running, process 4242"
    exit 0
fi
if [ -f "$EVENTS_DIR/ui_running_after_start" ] &&
   [ -f "$EVENTS_DIR/start_attempted" ]; then
    echo "lab126_gui start/running, process 4242"
    exit 0
fi
echo "lab126_gui stop/waiting"
exit 0
EOF

# eips: logs the text it was asked to draw.
cat > "$FAKE_BIN/eips" <<'EOF'
#!/bin/sh
echo "eips $*" >> "$CALL_LOG"
exit 0
EOF

# The reboot fallback command (FOLIO_REBOOT_CMD).
cat > "$FAKE_BIN/reboot" <<'EOF'
#!/bin/sh
echo "reboot $*" >> "$CALL_LOG"
exit 0
EOF

cat > "$FAKE_BIN/pidof" <<'EOF'
#!/bin/sh
echo "pidof $*" >> "$CALL_LOG"
if [ -f "$EVENTS_DIR/folio_running" ]; then
    echo 1234
    exit 0
fi
if [ -f "$EVENTS_DIR/folio_pid" ]; then
    cat "$EVENTS_DIR/folio_pid"
    exit 0
fi
exit 1
EOF

cat > "$FAKE_BIN/sleep" <<'EOF'
#!/bin/sh
# Long waits become 50 ms so the 2 s stop pause and the 30 s guardian tick
# do not slow the run, while the guardian loop still yields instead of
# spinning as fast as it can.
echo "sleep $*" >> "$CALL_LOG"
# Wake-check tests use a fake /proc/uptime advanced by each fake sleep.
if [ -f "$EVENTS_DIR/advance_uptime" ] && [ -f "$PROC_ROOT/uptime" ]; then
    case "$1" in
        ''|*[!0-9.]*) ;;
        *)
            awk -v a="$1" 'NR == 1 { printf "%.2f 0.00\n", $1 + a; exit }' \
                "$PROC_ROOT/uptime" > "$PROC_ROOT/uptime.new.$$" 2>/dev/null &&
                mv "$PROC_ROOT/uptime.new.$$" "$PROC_ROOT/uptime"
            ;;
    esac
fi
# Sleep-test refusal check reads both RTCs' since_epoch across sleep 2.
# Only advance them before suspend (the state file is not exactly mem yet).
if [ -f "$EVENTS_DIR/advance_rtc" ]; then
    case "$1" in
        ''|*[!0-9.]*) ;;
        *)
            if [ "$(tr -d ' \r\n' < "$SYS_ROOT/power/state" 2>/dev/null)" != "mem" ]; then
                if [ ! -f "$EVENTS_DIR/stuck_rtc0" ] &&
                   [ -f "$SYS_ROOT/class/rtc/rtc0/since_epoch" ]; then
                    awk -v a="$1" 'NR == 1 { printf "%d\n", $1 + a; exit }' \
                        "$SYS_ROOT/class/rtc/rtc0/since_epoch" \
                        > "$SYS_ROOT/class/rtc/rtc0/since_epoch.new.$$" 2>/dev/null &&
                        mv "$SYS_ROOT/class/rtc/rtc0/since_epoch.new.$$" \
                            "$SYS_ROOT/class/rtc/rtc0/since_epoch"
                fi
                if [ ! -f "$EVENTS_DIR/stuck_rtc1" ] &&
                   [ -f "$SYS_ROOT/class/rtc/rtc1/since_epoch" ]; then
                    awk -v a="$1" 'NR == 1 { printf "%d\n", $1 + a; exit }' \
                        "$SYS_ROOT/class/rtc/rtc1/since_epoch" \
                        > "$SYS_ROOT/class/rtc/rtc1/since_epoch.new.$$" 2>/dev/null &&
                        mv "$SYS_ROOT/class/rtc/rtc1/since_epoch.new.$$" \
                            "$SYS_ROOT/class/rtc/rtc1/since_epoch"
                fi
            fi
            ;;
    esac
fi
# TERM-during-restore test: after the first start has failed, make the retry
# sleep 2 long enough for the harness to signal the launcher during it.
if [ "$1" = 2 ] && [ -f "$EVENTS_DIR/sleep_slow_retry" ] &&
   [ ! -f "$EVENTS_DIR/start_fail_once" ]; then
    rm -f "$EVENTS_DIR/sleep_slow_retry"
    : > "$EVENTS_DIR/in_retry_sleep"
    /bin/sleep 2
    exit 0
fi
# The guardian keep-awake tick (30 s). 0.5 s, not 50 ms: a 50 ms tick woke
# during short scenarios and raced restore_ui, flipping CALL_LOG order.
if [ "$1" = 30 ]; then
    /bin/sleep 0.5
    exit 0
fi
# Sleep-test helper window: after the suspend write, give the helper that
# updates the fake resume state 0.2 s on the first settle sleep.
if [ -f "$EVENTS_DIR/sleep_slow_resume" ] && [ "$1" = 1 ] &&
   [ "$(tr -d ' \r\n' < "$SYS_ROOT/power/state" 2>/dev/null)" = "mem" ]; then
    /bin/sleep 0.2
    exit 0
fi
# Slow countdown sleeps so a helper can plug in mid-countdown.
if [ -f "$EVENTS_DIR/sleep_slow_countdown" ] && [ "$1" = 1 ] &&
   [ "$(tr -d ' \r\n' < "$SYS_ROOT/power/state" 2>/dev/null)" != "mem" ]; then
    /bin/sleep 0.2
    exit 0
fi
# reassert_slow: hold the post-start re-assert loop open so the launcher's
# exit cannot be waiting on it.
if [ -f "$EVENTS_DIR/reassert_slow" ]; then
    case "$1" in
        10|20|60)
            : > "$EVENTS_DIR/reassert_in_loop"
            /bin/sleep 5
            exit 0 ;;
    esac
fi
/bin/sleep 0.05
EOF

cat > "$FAKE_BIN/sha256sum" <<'EOF'
#!/bin/sh
# Real hash, busybox/busybox-like interface. Linux has a real sha256sum
# (found first on the scriptlet's PATH); macOS has shasum.
if [ -x /usr/bin/sha256sum ]; then
    exec /usr/bin/sha256sum "$@"
fi
exec /usr/bin/shasum -a 256 "$@"
EOF

# Sleep-test resume gate: the first awk after the suspend write waits 0.2 s,
# so the fake resume helper always finishes before the script's first reads.
cat > "$FAKE_BIN/awk" <<EOF
#!/bin/sh
if [ -f "\$EVENTS_DIR/resume_read_gate" ] && [ -r "\$SYS_ROOT/power/state" ]; then
    IFS= read -r _st < "\$SYS_ROOT/power/state" || _st=
    case "\$_st" in
        mem)
            rm -f "\$EVENTS_DIR/resume_read_gate"
            /bin/sleep 0.2
            ;;
    esac
fi
exec $REAL_AWK "\$@"
EOF

# Fake sync: logs, and on a chosen call runs a scenario hook (used to mutate
# the fake sysfs between the final save_log and the pre-write checks).
cat > "$FAKE_BIN/sync" <<'EOF'
#!/bin/sh
echo "sync $*" >> "$CALL_LOG"
if [ -f "$EVENTS_DIR/sync_hook" ]; then
    n=0
    [ -f "$EVENTS_DIR/sync_count" ] && n=$(cat "$EVENTS_DIR/sync_count")
    n=$((n + 1))
    echo "$n" > "$EVENTS_DIR/sync_count"
    at=2
    [ -f "$EVENTS_DIR/sync_hook_at" ] && at=$(cat "$EVENTS_DIR/sync_hook_at")
    if [ "$n" -eq "$at" ]; then
        sh "$EVENTS_DIR/sync_hook" >/dev/null 2>&1 || :
    fi
fi
exit 0
EOF

# Fake wakealarm write hook (FOLIO_SLEEP_TEST_WRITE_HOOK): runs at the
# moment of each wakealarm write, so enforcement is synchronous - no
# background poller can miss the intermediate 0. A nonzero write is
# rejected (file left unchanged, ebusy_rejected marked) while the
# current value is nonzero, as the real driver does with EBUSY; a 0
# write always lands and marks ebusy_cleared. With the hook_rb240
# marker present, an allowed rtc1 set also rewrites since_epoch to
# target-239 (the readback-240 scenario), in the same instant.
cat > "$FAKE_BIN/wakealarm-write" <<'EOF'
#!/bin/sh
f=$1; v=$2
cur=$(tr -d ' \t\r\n' < "$f" 2>/dev/null || :)
if [ "$v" = "0" ]; then
    printf '0\n' > "$f" 2>/dev/null || :
    : > "$EVENTS_DIR/ebusy_cleared"
    exit 0
fi
case "$cur" in
    ''|0) ;;
    *)
        : > "$EVENTS_DIR/ebusy_rejected"
        exit 0
        ;;
esac
printf '%s\n' "$v" > "$f" 2>/dev/null || :
if [ -f "$EVENTS_DIR/hook_rb240" ]; then
    case "$f" in
        */rtc1/wakealarm)
            printf '%s\n' "$((v - 239))" > "${f%/wakealarm}/since_epoch" 2>/dev/null || :
            ;;
    esac
fi
exit 0
EOF

chmod +x "$FAKE_BIN"/*

# Runner: source one scriptlet with the fakes winning (see header).
cat > "$WORK/runner.sh" <<'EOF'
#!/bin/sh
FAKE_BIN=$1
SCRIPTLET=$2
shift 2
# Host paths of the tools wrapped below, resolved before the wrappers exist.
# The wrappers call these paths, never "command <tool>": macOS bash 3.2 (sh)
# execs "command <external>" in place inside a background subshell, which
# replaced the launcher's guardian with timeout at its first brun.
T_TIMEOUT=$(command -v timeout)
T_CHMOD=$(command -v chmod)
T_OD=$(command -v od)
T_HEXDUMP=$(command -v hexdump)
T_CP=$(command -v cp)
# Looked up before PATH, and inherited by subshells (the keep-awake loop).
sleep() { "$FAKE_BIN/sleep" "$@"; }
pidof() { "$FAKE_BIN/pidof" "$@"; }
# Test-only timeout wrapper: shrink long limits so a wedged fake is killed
# quickly, while healthy commands keep enough headroom that a fork stall on a
# loaded machine cannot be mistaken for a wedge (a 2 s blanket limit made the
# --version preflight checks flaky under load). The 1 s probes are left alone.
scale_secs() {
    case "$1" in
        1) echo 1 ;;
        5) echo 4 ;;
        10) echo 5 ;;
        30) echo 4 ;;
        90) echo 3 ;;
        *) echo 2 ;;
    esac
}
timeout() {
    t_cmd=
    t_limit=
    while [ $# -gt 0 ]; do
        case "$1" in
            -k) t_cmd="$t_cmd -k $(scale_secs "$2")"; shift 2 ;;
            -t) t_cmd="$t_cmd -t"; shift ;;
            *) t_limit=$1; t_cmd="$t_cmd $(scale_secs "$1")"; shift; break ;;
        esac
    done
    # Record the unscaled limit and the command word so the tests can see
    # which brun limit each call used (the limit itself is scaled below).
    echo "timeout-limit $t_limit ${1:-}" >> "$CALL_LOG"
    # shellcheck disable=SC2086
    "$T_TIMEOUT" $t_cmd "$@"
}
# Optional failing mv for the install rollback test.
if [ "${FAKE_MV_FAIL:-0}" = 1 ]; then
    mv() { echo "mv $*" >> "$CALL_LOG"; return 1; }
fi
# Optional chmod failure for the install rollback tests. The preflight
# staging chmod ("$FOLIO_TMP/folio-new-check") always succeeds; FAKE_CHMOD_FAIL_ONCE
# fails only the first chmod of the installed binary, so the rollback's chmod
# works and the restored prev ends up executable.
chmod() {
    if [ "${2:-}" != "$FOLIO_TMP/folio-new-check" ]; then
        if [ "${FAKE_CHMOD_FAIL:-0}" = 1 ]; then
            echo "chmod $*" >> "$CALL_LOG"
            return 1
        fi
        if [ "${FAKE_CHMOD_FAIL_ONCE:-0}" = 1 ] &&
           [ ! -f "$EVENTS_DIR/chmod_failed_once" ]; then
            : > "$EVENTS_DIR/chmod_failed_once"
            echo "chmod $*" >> "$CALL_LOG"
            return 1
        fi
    fi
    "$T_CHMOD" "$@"
}
# Synthetic ELF header bytes for a script stub, which cannot be a real ARM
# ELF and executable on the host. FAKE_ELF_KIND=hard (default), soft or
# short. Only a 40-byte read (the e_flags read) is intercepted; the real
# header checks on real fixture files are passed through untouched.
fake_elf_header() {
    case "${FAKE_ELF_KIND:-hard}" in
        soft)
            echo "7f 45 4c 46 01 01 01 00 00 00 00 00 00 00 00 00 02 00 28 00 01 00 00 00 38 6d 7a 00 34 00 00 00 ec 84 d3 00 00 02 00 05"
            ;;
        short)
            echo "7f 45 4c 46 01 01 01 00 00 00 00 00 00 00 00 00 02 00 28 00"
            ;;
        *)
            echo "7f 45 4c 46 01 01 01 00 00 00 00 00 00 00 00 00 02 00 28 00 01 00 00 00 89 a6 7a 00 34 00 00 00 3c 46 33 01 00 04 00 05"
            ;;
    esac
}
# Route a 40-byte read of a non-ELF (script stub) to the synthetic header.
fake_elf_for() { # fake_elf_for <file>
    [ -f "$1" ] || return 1
    fef_magic=$("$T_OD" -An -tx1 -N 4 "$1" 2>/dev/null | tr -d ' \t\n')
    [ "$fef_magic" != "7f454c46" ] || return 1
    fake_elf_header
}
# Optional od/hexdump failures for the ELF header fallback tests.
od() {
    if [ "${FAKE_OD_FAIL:-0}" = 1 ]; then
        echo "od $*" >> "$CALL_LOG"
        return 1
    fi
    od_target=
    od_n=
    od_prev=
    for od_arg in "$@"; do
        if [ "$od_prev" = "-N" ]; then od_n=$od_arg; fi
        case "$od_arg" in
            -N*) od_n=${od_arg#-N} ;;
            -*) ;;
            *) od_target=$od_arg ;;
        esac
        od_prev=$od_arg
    done
    if [ "$od_n" = 40 ] && fake_elf_for "$od_target" >/dev/null 2>&1; then
        fake_elf_header
        return 0
    fi
    "$T_OD" "$@"
}
hexdump() {
    if [ "${FAKE_HEXDUMP_FAIL:-0}" = 1 ]; then
        echo "hexdump $*" >> "$CALL_LOG"
        return 1
    fi
    hex_target=
    hex_n=
    hex_prev=
    for hex_arg in "$@"; do
        if [ "$hex_prev" = "-n" ]; then hex_n=$hex_arg; fi
        case "$hex_arg" in
            -n*) hex_n=${hex_arg#-n} ;;
            -*) ;;
            *) hex_target=$hex_arg ;;
        esac
        hex_prev=$hex_arg
    done
    if [ "$hex_n" = 40 ] && fake_elf_for "$hex_target" >/dev/null 2>&1; then
        fake_elf_header
        return 0
    fi
    "$T_HEXDUMP" "$@"
}
# The host cannot execute the ARM ELF that folio-install.sh preflights, so
# its copy to "$FOLIO_TMP/folio-new-check" becomes a stub script answering --version.
# NEW_VERSION_FAIL=1 makes that stub fail (a broken new binary).
cp() {
    if [ "${2:-}" = "$FOLIO_TMP/folio-new-check" ]; then
        echo "cp $*" >> "$CALL_LOG"
        cat > "$2" <<'STUB'
#!/bin/sh
if [ "${NEW_VERSION_FAIL:-0}" = 1 ]; then exit 1; fi
echo "folio 0.0.0-new (a11ce, 2026-01-01)"
exit 0
STUB
        # Let a test make pidof report Folio right after the preflight.
        if [ -f "$EVENTS_DIR/pidof_after_preflight" ]; then
            : > "$EVENTS_DIR/folio_running"
        fi
        return 0
    fi
    "$T_CP" "$@"
}
. "$SCRIPTLET"
EOF

PATH=$FAKE_BIN:$PATH
FOLIO_ROOT=$ROOT
EVENTS_DIR=$WORK
READBACK=$WORK/readback
CALL_LOG=$CALL_DIR/none.log
export PATH FOLIO_ROOT EVENTS_DIR READBACK CALL_LOG PROC_ROOT

# A stand-in for the folio binary. FOLIO_TEST_MODE picks its exit path.
write_folio() {
    cat > "$ROOT/folio/folio" <<'EOF'
#!/bin/sh
echo "folio $*" >> "$CALL_LOG"
case "$1" in
    --version)
        if [ "${FOLIO_VERSION_FAIL:-0}" = 1 ]; then exit 1; fi
        if [ "${FOLIO_VERSION_BAD:-0}" = 1 ]; then echo "notfolio 0.0.0"; exit 0; fi
        echo "folio 0.0.0 (deadbeef, 2026-01-01)"
        exit 0
        ;;
esac
case "${FOLIO_TEST_MODE:-exit0}" in
    exit0) exit 0 ;;
    exit42) exit 42 ;;
    term)
        # Killed by SIGTERM: the launcher must see 143 and restore the UI.
        kill -TERM $$
        /bin/sleep 0.1
        exit 143
        ;;
    wait)
        # Wait until the harness says stop, so it can signal the launcher.
        : > "$EVENTS_DIR/folio_started"
        echo $$ > "$EVENTS_DIR/folio_pid"
        trap 'echo "folio got TERM" >> "$CALL_LOG"; rm -f "$EVENTS_DIR/folio_pid"; exit 143' TERM
        while [ ! -f "$EVENTS_DIR/folio_stop" ]; do /bin/sleep 0.05; done
        echo "folio wait done" >> "$CALL_LOG"
        rm -f "$EVENTS_DIR/folio_pid"
        exit 7
        ;;
esac
exit 0
EOF
    chmod +x "$ROOT/folio/folio"
}

# Fake /proc/cpuinfo. The default is the real Cortex-A9 Features line like
# the KT3: vfpv3 and vfpd32/neon. Pass a features string to test a CPU or
# kernel that lacks one of the required features.
write_cpuinfo() {
    if [ $# -ge 1 ]; then
        printf 'Processor\t: ARMv7 Processor rev 10 (v7l)\nFeatures\t: %s\n' "$1" > "$PROC_ROOT/cpuinfo"
    else
        printf 'Processor\t: ARMv7 Processor rev 10 (v7l)\nFeatures\t: swp half thumb fastmult vfp edsp neon vfpv3 tls vfpd32\n' > "$PROC_ROOT/cpuinfo"
    fi
}

# Fake sysfs/proc for folio-wake-check.sh (FOLIO_SYSFS=$SYS_ROOT).
write_wake_device() { # <device dir> <wakeup value>
    mkdir -p "$1/power"
    printf '%s\n' "$2" > "$1/power/wakeup"
    printf '0\n' > "$1/power/wakeup_count"
    printf '0\n' > "$1/power/wakeup_active_count"
    printf '0\n' > "$1/power/wakeup_last_time_ms"
}

write_wake_sysfs() {
    ws_s=$SYS_ROOT
    rm -rf "$ws_s"
    mkdir -p "$ws_s/power" "$ws_s/class/power_supply/ac" \
        "$ws_s/class/power_supply/bd7181x_ac" \
        "$ws_s/class/power_supply/imx6_usb_charger" \
        "$ws_s/class/power_supply/bat" "$ws_s/class/rtc/rtc0" \
        "$ws_s/class/rtc/rtc1" \
        "$ws_s/devices/platform" "$ws_s/devices/virtual/android_usb/android0" \
        "$ws_s/bus/i2c/devices" "$ws_s/class/udc" "$ws_s/kernel/debug"
    printf 'mem freeze\n' > "$ws_s/power/state"
    printf '0\n' > "$ws_s/power/wakeup_count"

    write_wake_device "$ws_s/devices/platform/heisenberg_hall.0" disabled
    printf '0\n' > "$ws_s/devices/platform/heisenberg_hall.0/hall_detect"
    printf '1\n' > "$ws_s/devices/platform/heisenberg_hall.0/hall_enable"
    printf '0\n' > "$ws_s/devices/platform/heisenberg_hall.0/hall_trig_wkup"

    write_wake_device "$ws_s/devices/platform/i2c-0/0-004b" enabled
    ln -s "$ws_s/devices/platform/i2c-0/0-004b" "$ws_s/bus/i2c/devices/0-004b"

    write_wake_device "$ws_s/devices/platform/bd7181x-rtc.0" disabled
    printf 'bd7181x-rtc\n' > "$ws_s/class/rtc/rtc0/name"
    printf '1970-01-01\n' > "$ws_s/class/rtc/rtc0/since"
    printf '2000000\n' > "$ws_s/class/rtc/rtc0/since_epoch"
    : > "$ws_s/class/rtc/rtc0/wakealarm"
    ln -s "$ws_s/devices/platform/bd7181x-rtc.0" "$ws_s/class/rtc/rtc0/device"

    # snvs RTC: the sleep test finds it by this name, never by rtc number.
    write_wake_device "$ws_s/devices/platform/20cc034.snvs-rtc-lp" enabled
    printf '20cc034.snvs-rtc-lp\n' > "$ws_s/class/rtc/rtc1/name"
    printf '1000000\n' > "$ws_s/class/rtc/rtc1/since_epoch"
    : > "$ws_s/class/rtc/rtc1/wakealarm"
    ln -s "$ws_s/devices/platform/20cc034.snvs-rtc-lp" "$ws_s/class/rtc/rtc1/device"

    write_wake_device "$ws_s/devices/platform/usb-otg" enabled
    printf 'DISCONNECTED\n' > "$ws_s/devices/virtual/android_usb/android0/state"

    printf 'Mains\n' > "$ws_s/class/power_supply/ac/type"
    printf '0\n' > "$ws_s/class/power_supply/ac/online"
    printf 'Mains\n' > "$ws_s/class/power_supply/bd7181x_ac/type"
    printf '0\n' > "$ws_s/class/power_supply/bd7181x_ac/online"
    printf 'Mains\n' > "$ws_s/class/power_supply/imx6_usb_charger/type"
    printf '0\n' > "$ws_s/class/power_supply/imx6_usb_charger/online"
    printf 'Battery\n' > "$ws_s/class/power_supply/bat/type"
    printf '0\n' > "$ws_s/class/power_supply/bat/online"
    printf 'Discharging\n' > "$ws_s/class/power_supply/bat/status"
    printf '80\n' > "$ws_s/class/power_supply/bat/capacity"

    mkdir -p "$PROC_ROOT"
    printf 'rootfs / rootfs rw 0 0\n' > "$PROC_ROOT/mounts"
    cat > "$PROC_ROOT/interrupts" <<'EIF'
            CPU0
 45:        10          0          0          0   heisenberg_hall
 51:         0          0          0   GIC  rtc alarm
 60:        20          0          0          0   bd7181x
 70:         5          0          0          0   usb-otg
 80:         2          0          0          0   bd7181x-rtc
 90:         0          0          0   bd7181x  bd7181x-power
EIF
}

sysfs_manifest() {
    (cd "$SYS_ROOT" && find . -type f | LC_ALL=C sort | while IFS= read -r f; do
        printf '%s ' "$f"
        cksum < "$f"
    done)
}

# True when the fake sysfs still matches the saved manifest.
sysfs_equals() { sysfs_manifest | cmp -s - "$1"; }

# Bounded wait for fixed text in a file (background test helpers).
wait_for_log_text() {
    wflt_i=0
    while ! grep -q -F "$1" "$2" 2>/dev/null; do
        wflt_i=$((wflt_i + 1))
        [ "$wflt_i" -lt "${3:-400}" ] || return 1
        /bin/sleep 0.02
    done
    return 0
}

# Atomic fake-sysfs edits for background test helpers.
write_atomic() { # <path> <value>
    printf '%s\n' "$2" > "$1.new" 2>/dev/null
    mv "$1.new" "$1"
}

set_interrupts() { # <hall> <pmic> <usb> <rtc> [rtc alarm] [bd7181x-power]
    cat > "$PROC_ROOT/interrupts.new" <<EIF
            CPU0
 45:        $1          0          0          0   heisenberg_hall
 51:        ${5:-0}          0          0   GIC  rtc alarm
 60:        $2          0          0          0   bd7181x
 70:        $3          0          0          0   usb-otg
 80:        $4          0          0          0   bd7181x-rtc
 90:        ${6:-0}          0          0   bd7181x  bd7181x-power
EIF
    mv "$PROC_ROOT/interrupts.new" "$PROC_ROOT/interrupts"
}

# Fake charger presence for the sleep tests (ac is enough for the script's
# external_power_present; update all three so the log reads like the device).
set_charger_present() {
    write_atomic "$SYS_ROOT/class/power_supply/ac/online" 1
    write_atomic "$SYS_ROOT/class/power_supply/bd7181x_ac/online" 1
    write_atomic "$SYS_ROOT/class/power_supply/imx6_usb_charger/online" 1
    write_atomic "$SYS_ROOT/class/power_supply/bat/status" Charging
}

set_charger_absent() {
    write_atomic "$SYS_ROOT/class/power_supply/ac/online" 0
    write_atomic "$SYS_ROOT/class/power_supply/bd7181x_ac/online" 0
    write_atomic "$SYS_ROOT/class/power_supply/imx6_usb_charger/online" 0
    write_atomic "$SYS_ROOT/class/power_supply/bat/status" Discharging
}

# Simulate one real suspend on the host: wait for the script's single write of
# mem to the fake power/state, then update the fake resume state (RTC clock,
# interrupt counts, charger last). The script polls the charger state for up
# to 5 s before reading these, and the fake sleep marker slows the first poll
# so the helper always wins.
sleep_resume_helper() { # <elapsed> <usb|timer|timer-bd|timer-both|timer-charger|unknown|unknown-pmic|early-noncharger|short>
    srh_elapsed=$1
    srh_mode=$2
    (
        srh_i=0
        while [ "$(tr -d ' \r\n' < "$SYS_ROOT/power/state" 2>/dev/null)" != "mem" ]; do
            /bin/sleep 0.005
            srh_i=$((srh_i + 1))
            [ "$srh_i" -lt 2000 ] || exit 1
        done
        # Capture the armed wakealarm values before the script clears them.
        srh_snvs_since=$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc1/since_epoch" 2>/dev/null)
        srh_pmic_since=$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc0/since_epoch" 2>/dev/null)
        printf '%s\n' "$srh_snvs_since" > "$EVENTS_DIR/armed-snvs-since"
        printf '%s\n' "$srh_pmic_since" > "$EVENTS_DIR/armed-pmic-since"
        tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc1/wakealarm" > "$EVENTS_DIR/armed-snvs"
        tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc0/wakealarm" > "$EVENTS_DIR/armed-pmic"
        rm -f "$EVENTS_DIR/advance_rtc" 2>/dev/null || :
        srh_new=$((srh_snvs_since + srh_elapsed))
        write_atomic "$SYS_ROOT/class/rtc/rtc1/since_epoch" "$srh_new"
        srh_pnew=$((srh_pmic_since + srh_elapsed))
        write_atomic "$SYS_ROOT/class/rtc/rtc0/since_epoch" "$srh_pnew"
        case "$srh_mode" in
            usb)
                set_interrupts 10 22 6 2 0 4
                set_charger_present
                ;;
            usb-snvs-unreadable)
                # The snvs clock cannot be read after resume: since_epoch
                # is gone (a directory in its place), so the script must
                # take the uptime fallback for the elapsed time.
                rm -f "$SYS_ROOT/class/rtc/rtc1/since_epoch" 2>/dev/null || :
                mkdir "$SYS_ROOT/class/rtc/rtc1/since_epoch" 2>/dev/null || :
                set_interrupts 10 22 6 2 0 4
                set_charger_present
                ;;
            usb-online-late)
                # PMIC rose by the first resume read, but online lags and
                # shows the charger only during the settle poll.
                set_interrupts 10 22 6 2 0 4
                /bin/sleep 0.3
                set_charger_present
                ;;
            timer)
                set_interrupts 10 20 5 2 1 0
                ;;
            timer-bd)
                set_interrupts 10 22 5 3 0 2
                ;;
            timer-both)
                set_interrupts 10 22 5 3 1 2
                ;;
            timer-charger)
                set_interrupts 10 22 5 3 0 2
                set_charger_present
                ;;
            unknown|short)
                set_interrupts 10 20 5 2 0 0
                ;;
            unknown-pmic)
                set_interrupts 10 22 5 2 0 0
                ;;
            early-noncharger)
                # Non-charger wake (e.g. Wi-Fi) first: first resume reads see
                # baseline PMIC and no charger; the charger arrives later in
                # the settle poll and raises PMIC only then.
                /bin/sleep 0.3
                set_interrupts 10 22 6 2 0 4
                set_charger_present
                ;;
        esac
        rm -f "$EVENTS_DIR/sleep_slow_resume" 2>/dev/null || :
    ) &
    SLEEP_HELPER_PID=$!
}

# A runnable old binary, so folio-install.sh's --version check treats the
# current folio as working and keeps it as folio.prev. Saved as $WORK/old.bin.
old_folio() {
    cat > "$ROOT/folio/folio" <<'EOF'
#!/bin/sh
if [ "$1" = "--version" ]; then
    echo "folio 0.0.0-old (01d01d, 2025-12-01)"
    exit 0
fi
exit 0
EOF
    chmod +x "$ROOT/folio/folio"
    cp "$ROOT/folio/folio" "$WORK/old.bin"
}

# Pids of processes this run started that still live: anything whose command
# line has $WORK in it (the runner and its background guardian, the fake
# folio), plus a lock holder. The harness's own pid and ps/awk are skipped.
scen_pids() {
    # Skip zombies: an orphaned subshell that was just killed is reaped by
    # launchd/init and can linger as Z for a moment, and waiting on it made
    # every scenario pay ~1 s.
    ps -A -o pid= -o stat= -o args= 2>/dev/null |
        awk -v w="$WORK/" -v me="$$" \
            'index($0, w) && $1 != me && $2 !~ /^Z/ && $3 !~ /(^|\/)(ps|awk)$/ { print $1 }'
    if [ -n "${FOLIO_TMP:-}" ] && [ -f "$FOLIO_TMP/holder.pid" ]; then
        cat "$FOLIO_TMP/holder.pid"
    fi
}

# wait_gone <tenths>: poll until no scenario process is left; 1 on timeout.
wait_gone() {
    wg_i=0
    while [ -n "$(scen_pids)" ]; do
        [ "$wg_i" -lt "$1" ] || return 1
        /bin/sleep 0.1
        wg_i=$((wg_i + 1))
    done
    return 0
}

# Kill and reap anything a scenario left behind (guardian, Folio, holder),
# so no process from one scenario can write into the next one's files.
reap_pids() {
    for rp_pid in $(scen_pids); do
        kill -9 "$rp_pid" 2>/dev/null
    done
    if ! wait_gone 100; then
        echo "FAIL: leftover processes not reaped: $(scen_pids | tr '\n' ' ')" >&2
        fail=$((fail + 1))
    fi
    # Reap our own zombies (background children of this shell).
    wait 2>/dev/null
    if [ -n "${FOLIO_TMP:-}" ]; then
        rm -f "$FOLIO_TMP/holder.pid"
    fi
}

new_scenario() { # new_scenario <name>: isolated root, lock, tmp, events, log
    reap_pids
    SCEN=$WORK/scen/$1
    rm -rf "$SCEN"
    mkdir -p "$SCEN/tmp" "$SCEN/events" "$SCEN/us/folio"
    FOLIO_TMP=$SCEN/tmp
    FOLIO_LOCK=$FOLIO_TMP/folio-launch.lock
    EVENTS_DIR=$SCEN/events
    READBACK=$SCEN/readback
    ROOT=$SCEN/us
    FOLIO_ROOT=$ROOT
    SYS_ROOT=$SCEN/sys
    FOLIO_SYSFS=$SYS_ROOT
    FOLIO_WAKE_CHECK_SECS=2
    FOLIO_WAKE_CHECK_UNPLUG_SECS=2
    FOLIO_WAKE_CHECK_GRACE_SECS=1
    CALL_LOG=$CALL_DIR/$1.log
    FOLIO_REBOOT_CMD=$FAKE_BIN/reboot
    FOLIO_SLEEP_TEST_WRITE_HOOK=
    export FOLIO_TMP FOLIO_LOCK EVENTS_DIR READBACK ROOT FOLIO_ROOT CALL_LOG FOLIO_REBOOT_CMD FOLIO_SLEEP_TEST_WRITE_HOOK
    export SYS_ROOT FOLIO_SYSFS FOLIO_WAKE_CHECK_SECS
    export FOLIO_WAKE_CHECK_UNPLUG_SECS FOLIO_WAKE_CHECK_GRACE_SECS
    : > "$CALL_LOG"
    echo 1 > "$READBACK"
    rm -rf "$PROC_ROOT"
    mkdir -p "$PROC_ROOT"
    write_cpuinfo
    write_wake_sysfs
    case "$1" in
        wake-*)
            printf '1000.00 0.00\n' > "$PROC_ROOT/uptime"
            : > "$EVENTS_DIR/advance_uptime"
            ;;
        sleep-*)
            printf '1000.00 0.00\n' > "$PROC_ROOT/uptime"
            : > "$EVENTS_DIR/advance_rtc"
            : > "$EVENTS_DIR/resume_read_gate"
            printf '1000000\n' > "$SYS_ROOT/class/rtc/rtc1/since_epoch"
            ;;
    esac
    FOLIO_SLEEP_TEST_COUNTDOWN=0
    export FOLIO_SLEEP_TEST_COUNTDOWN
    write_folio
    FOLIO_TEST_MODE=exit0
    export FOLIO_TEST_MODE
    FOLIO_VERSION_FAIL=0
    export FOLIO_VERSION_FAIL
    FOLIO_VERSION_BAD=0
    export FOLIO_VERSION_BAD
    FOLIO_RETRY_DELAYS=
    export FOLIO_RETRY_DELAYS
    FOLIO_UI_START_BUDGET=150
    export FOLIO_UI_START_BUDGET
    FAKE_MV_FAIL=0
    export FAKE_MV_FAIL
    NEW_VERSION_FAIL=0
    export NEW_VERSION_FAIL
    FAKE_CHMOD_FAIL=0
    export FAKE_CHMOD_FAIL
    FAKE_CHMOD_FAIL_ONCE=0
    export FAKE_CHMOD_FAIL_ONCE
    FAKE_OD_FAIL=0
    export FAKE_OD_FAIL
    FAKE_HEXDUMP_FAIL=0
    export FAKE_HEXDUMP_FAIL
    FAKE_ELF_KIND=hard
    export FAKE_ELF_KIND
}

run_script() { # run_script <scriptlet-name>: sets OUT and CODE
    OUT=$("$TEST_SH" "$WORK/runner.sh" "$FAKE_BIN" "$SCRIPTLETS/$1" 2>&1)
    CODE=$?
}

# A live process for the lock tests. Its fake /proc cmdline decides whether
# pid_is_folio treats it as Folio or as a foreign holder.
start_holder() { # start_holder [cmdline]
    "$REAL_SLEEP" 60 &
    HOLDER_PID=$!
    echo "$HOLDER_PID" > "$FOLIO_TMP/holder.pid"
    mkdir -p "$PROC_ROOT/$HOLDER_PID"
    printf '%s' "${1:-folio holder}" > "$PROC_ROOT/$HOLDER_PID/cmdline"
}
stop_holder() {
    kill "$HOLDER_PID" 2>/dev/null
    wait "$HOLDER_PID" 2>/dev/null
    rm -f "$FOLIO_TMP/holder.pid"
}

# ----- predicates on the current scenario -----
log_has() { grep -q -E "$1" "$CALL_LOG"; }
log_lacks() { ! grep -q -E "$1" "$CALL_LOG"; }
out_has() { printf '%s\n' "$OUT" | grep -q -F "$1"; }
out_lacks() { ! printf '%s\n' "$OUT" | grep -q -F "$1"; }
file_has() { grep -q -F "$2" "$1"; }
file_lacks() { ! grep -q -F "$2" "$1"; }

# Sleep-test predicates.
power_state_is_mem() {
    [ "$(tr -d ' \r\n' < "$SYS_ROOT/power/state" 2>/dev/null)" = "mem" ]
}
power_state_not_mem() { ! power_state_is_mem; }
note_absent() { [ ! -e "$ROOT/folio/state/charger-wake-ok" ]; }
note_present() { [ -f "$ROOT/folio/state/charger-wake-ok" ]; }
alarm_empty() {
    [ -z "$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc1/wakealarm" 2>/dev/null)" ] &&
        [ -z "$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc0/wakealarm" 2>/dev/null)" ]
}
alarm_cleared() {
    [ "$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc1/wakealarm" 2>/dev/null)" = "0" ] &&
        [ "$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc0/wakealarm" 2>/dev/null)" = "0" ]
}
snvs_alarm_cleared() {
    [ "$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc1/wakealarm" 2>/dev/null)" = "0" ]
}
pmic_alarm_cleared() {
    [ "$(tr -d ' \r\n' < "$SYS_ROOT/class/rtc/rtc0/wakealarm" 2>/dev/null)" = "0" ]
}
sleep_log_has() { grep -q -E "$1" "$ROOT/folio/sleep-test.txt"; }
# note_shape_ok <file> <kernel or ->: one line matching Folio's charger-wake
# pass-note format (v1 usb <elapsed 5..=284> <kernel> <date>).
note_shape_ok() {
    awk -v kern="${2:--}" '
        { if (seen) exit 1; seen = 1
            n = split($0, f, /[ \t]+/)
            if (!(n == 5 && f[1] == "v1" && f[2] == "usb" &&
                  f[3] ~ /^[0-9]+$/ && f[3] + 0 >= 5 && f[3] + 0 <= 284 &&
                  f[4] != "" && (kern == "-" || f[4] == kern) &&
                  f[5] ~ /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$/)) exit 1
        }
        END { if (!seen) exit 1 }
    ' "$1"
}

# line_of <fixed text>: last matching line number in the call log, or 0
line_of() {
    n=$(grep -n -F "$1" "$CALL_LOG" | tail -n 1 | cut -d: -f1)
    [ -n "$n" ] || n=0
    echo "$n"
}

# before <a> <b>: both appear in the call log and the last <a> is before <b>
before() {
    a=$(line_of "$1")
    b=$(line_of "$2")
    [ "$a" -gt 0 ] && [ "$b" -gt 0 ] && [ "$a" -lt "$b" ]
}

# wait_for_file <path> [tenths]: bounded polling until the file exists.
wait_for_file() {
    wff_i=0
    while [ ! -f "$1" ]; do
        [ "$wff_i" -lt "${2:-400}" ] || return 1
        /bin/sleep 0.05
        wff_i=$((wff_i + 1))
    done
    return 0
}

# wait_log <regex> [tenths]: bounded polling for the call log line.
wait_log() {
    wl_i=0
    while ! grep -q -E "$1" "$CALL_LOG"; do
        [ "$wl_i" -lt "${2:-400}" ] || return 1
        /bin/sleep 0.05
        wl_i=$((wl_i + 1))
    done
    return 0
}

# between <n> <lo> <hi>: true when lo <= n <= hi.
between() { [ "$1" -ge "$2" ] && [ "$1" -le "$3" ]; }

# wait_count <regex> <n> [tenths]: bounded polling until n log lines match.
wait_count() {
    wc_i=0
    while [ "$(grep -c -E "$1" "$CALL_LOG")" -lt "$2" ]; do
        [ "$wc_i" -lt "${3:-400}" ] || return 1
        /bin/sleep 0.05
        wc_i=$((wc_i + 1))
    done
    return 0
}

# prevent_before_start: a lipc-set-prop preventScreenSaver 1 precedes the
# last start lab126_gui. The detached re-assert loop may call it again
# afterwards, so the last prevent is not the one that matters.
prevent_before_start() {
    pbs_s=$(grep -n -F 'start lab126_gui' "$CALL_LOG" | tail -n 1 | cut -d: -f1)
    [ -n "$pbs_s" ] || return 1
    head -n $((pbs_s - 1)) "$CALL_LOG" | grep -q '^lipc-set-prop .*preventScreenSaver 1$'
}

# wait_prevent_after_start [tenths]: bounded polling until a preventScreenSaver
# 1 call is logged after the last start lab126_gui (the re-assert loop is
# detached and runs after the scriptlet exits).
wait_prevent_after_start() {
    wps_i=0
    while :; do
        wps_s=$(grep -n -F 'start lab126_gui' "$CALL_LOG" | tail -n 1 | cut -d: -f1)
        wps_p=$(grep -n '^lipc-set-prop .*preventScreenSaver 1$' "$CALL_LOG" | tail -n 1 | cut -d: -f1)
        if [ -n "$wps_s" ] && [ -n "$wps_p" ] && [ "$wps_p" -gt "$wps_s" ]; then
            return 0
        fi
        [ "$wps_i" -lt "${1:-400}" ] || return 1
        /bin/sleep 0.05
        wps_i=$((wps_i + 1))
    done
}

sha256_of() {
    if [ -x /usr/bin/sha256sum ]; then
        /usr/bin/sha256sum "$1" | cut -d ' ' -f 1
    else
        /usr/bin/shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# A tiny file with a valid 32-bit little-endian ARM ELF header (20 bytes +
# payload), so folio-install.sh's header check accepts it.
write_arm_elf() {
    printf '\177ELF\001\001\001\000\000\000\000\000\000\000\000\000\002\000\050\000' > "$1"
    printf 'ARM binary payload\n' >> "$1"
}

# The real 52-byte ELF header of the new hard-float release binary
# (e_flags 0x05000400 at offset 36) plus a payload, and the real header of
# the older soft-float binary (e_flags 0x05000200) for rollback tests.
write_real_hf_elf() {
    printf '\177ELF\001\001\001\000\000\000\000\000\000\000\000\000\002\000\050\000\001\000\000\000\211\246\172\000\064\000\000\000\074\106\063\001\000\004\000\005\064\000\040\000\012\000\050\000\041\000\037\000' > "$1"
    printf 'ARM binary payload\n' >> "$1"
}

write_real_sf_elf() {
    printf '\177ELF\001\001\001\000\000\000\000\000\000\000\000\000\002\000\050\000\001\000\000\000\070\155\172\000\064\000\000\000\354\204\323\000\000\002\000\005\064\000\040\000\012\000\050\000\025\000\024\000' > "$1"
    printf 'ARM binary payload\n' >> "$1"
}

# e_flags (4 bytes little-endian at offset 36), as raw hex bytes on one line.
elf_eflags_hex() {
    dd if="$1" bs=1 skip=36 count=4 2>/dev/null | od -An -tx1 | tr -s ' \n' ' ' | sed 's/^ //;s/ $//'
}

# ===== launcher: gate passes =====
new_scenario launcher-gate-pass
run_script folio-launcher.sh
check "launcher: gate pass exits 0" [ "$CODE" -eq 0 ]
check "launcher: gate pass stops lab126_gui" log_has '^stop lab126_gui$'
check "launcher: gate pass runs folio run" log_has '^folio run$'
check "launcher: gate pass starts lab126_gui" log_has '^start lab126_gui$'
check "launcher: gate pass stops the UI before running folio" \
    before "stop lab126_gui" "folio run"
check "launcher: gate pass one-line result" \
    out_has 'Folio stopped (exit 0): UI restored'
check "launcher: gate pass sets preventScreenSaver 1 before start lab126_gui" \
    prevent_before_start
check "launcher: gate pass starts the guardian (sleep 30)" log_has '^sleep 30$'
# Item 4: the detached loop re-asserts keep-awake after the UI start.
check "launcher: gate pass re-asserts keep-awake after start" \
    wait_count '^lipc-set-prop .*preventScreenSaver 1$' 6
check "launcher: gate pass re-assert happens after start lab126_gui" \
    wait_prevent_after_start
# The launcher has returned; its guardian must not outlive it.
check "launcher: gate pass kills the guardian" wait_gone 50

# ===== launcher: gate fails =====
new_scenario launcher-gate-fail-0
echo 0 > "$READBACK"
run_script folio-launcher.sh
check "launcher: read-back 0 exits 3" [ "$CODE" -eq 3 ]
check "launcher: read-back 0 message" \
    out_has 'Folio NOT started: keep-awake not confirmed (read: 0)'
check "launcher: read-back 0 never stops the UI" log_lacks '^stop'
check "launcher: read-back 0 never starts the UI" log_lacks '^start'
check "launcher: read-back 0 never runs folio" log_lacks '^folio'
check "launcher: read-back 0 releases the launch lock" \
    [ ! -e "$FOLIO_LOCK" ]

new_scenario launcher-gate-fail-empty
: > "$READBACK"
run_script folio-launcher.sh
check "launcher: empty read-back exits 3" [ "$CODE" -eq 3 ]
check "launcher: empty read-back message" \
    out_has 'Folio NOT started: keep-awake not confirmed (read: none)'
check "launcher: empty read-back never stops the UI" log_lacks '^stop'
check "launcher: empty read-back never starts the UI" log_lacks '^start'

new_scenario launcher-gate-fail-lipc
rm -f "$READBACK"
run_script folio-launcher.sh
check "launcher: lipc-get-prop failure exits 3" [ "$CODE" -eq 3 ]
check "launcher: lipc-get-prop failure message" \
    out_has 'Folio NOT started: keep-awake not confirmed (read: none)'
check "launcher: lipc-get-prop failure never stops the UI" log_lacks '^stop'
check "launcher: lipc-get-prop failure never starts the UI" log_lacks '^start'

# ===== launcher: SAFE and already running =====
new_scenario launcher-safe
: > "$ROOT/folio/SAFE"
run_script folio-launcher.sh
check "launcher: SAFE exits 0" [ "$CODE" -eq 0 ]
check "launcher: SAFE stops nothing" log_lacks '^stop'
check "launcher: SAFE starts nothing" log_lacks '^start'
check "launcher: SAFE does not run folio" log_lacks '^folio'

new_scenario launcher-running
: > "$EVENTS_DIR/folio_running"
run_script folio-launcher.sh
check "launcher: already running exits 0" [ "$CODE" -eq 0 ]
check "launcher: already running stops nothing" log_lacks '^stop'
check "launcher: already running starts nothing" log_lacks '^start'
check "launcher: already running does not run folio" log_lacks '^folio'

# ===== single-instance lock =====
new_scenario launcher-lock-live
start_holder
mkdir -p "$FOLIO_LOCK"
echo "$HOLDER_PID" > "$FOLIO_LOCK/pid"
run_script folio-launcher.sh
check "launcher: live lock exits 0" [ "$CODE" -eq 0 ]
check "launcher: live lock message" out_has 'Folio is already starting/running'
check "launcher: live lock stops nothing" log_lacks '^stop'
check "launcher: live lock starts nothing" log_lacks '^start'
check "launcher: live lock does not run folio" log_lacks '^folio'
check "launcher: live lock is left in place" [ -f "$FOLIO_LOCK/pid" ]
stop_holder
rm -rf "$FOLIO_LOCK"

new_scenario launcher-lock-stale
sh -c 'exit 0' &
dead_pid=$!
wait "$dead_pid"
mkdir -p "$FOLIO_LOCK"
echo "$dead_pid" > "$FOLIO_LOCK/pid"
run_script folio-launcher.sh
check "launcher: stale lock exits 0" [ "$CODE" -eq 0 ]
check "launcher: stale lock stops the UI" log_has '^stop lab126_gui$'
check "launcher: stale lock runs folio" log_has '^folio run$'
check "launcher: stale lock restores the UI" log_has '^start lab126_gui$'
check "launcher: stale lock is released" [ ! -e "$FOLIO_LOCK" ]

new_scenario launcher-lock-empty-pid
mkdir -p "$FOLIO_LOCK"
run_script folio-launcher.sh
check "launcher: empty-pid lock proceeds after grace" [ "$CODE" -eq 0 ]
check "launcher: empty-pid lock stops the UI" log_has '^stop lab126_gui$'
check "launcher: empty-pid lock re-read 3 times" \
    [ "$(grep -c '^sleep 1$' "$CALL_LOG")" -ge 3 ]
check "launcher: empty-pid lock released" [ ! -e "$FOLIO_LOCK" ]

new_scenario launcher-lock-foreign-cmdline
start_holder "bash"
mkdir -p "$FOLIO_LOCK"
echo "$HOLDER_PID" > "$FOLIO_LOCK/pid"
run_script folio-launcher.sh
check "launcher: foreign-cmdline holder treated stale" \
    log_has '^stop lab126_gui$'
check "launcher: foreign-cmdline lock released" \
    [ ! -e "$FOLIO_LOCK" ]
stop_holder

new_scenario launcher-release-foreign-lock
echo 12345 > "$EVENTS_DIR/steal_lock_pid"
run_script folio-launcher.sh
check "launcher: release_lock keeps another's lock" \
    [ -f "$FOLIO_LOCK/pid" ]
check "launcher: release_lock keeps the other pid" \
    [ "$(cat "$FOLIO_LOCK/pid")" = 12345 ]
rm -rf "$FOLIO_LOCK"

# ===== launcher: folio's exit paths restore the UI =====
new_scenario launcher-folio-fail
FOLIO_TEST_MODE=exit42
export FOLIO_TEST_MODE
run_script folio-launcher.sh
check "launcher: folio exit 42 propagated" [ "$CODE" -eq 42 ]
check "launcher: folio exit 42 restores the UI" log_has '^start lab126_gui$'
check "launcher: folio exit 42 sets 1 before start lab126_gui" \
    prevent_before_start

new_scenario launcher-folio-term
FOLIO_TEST_MODE=term
export FOLIO_TEST_MODE
run_script folio-launcher.sh
check "launcher: folio killed by TERM exits 143" [ "$CODE" -eq 143 ]
check "launcher: folio killed by TERM restores the UI" log_has '^start lab126_gui$'
check "launcher: folio killed by TERM sets 1 before start lab126_gui" \
    prevent_before_start

# TERM to the launcher itself while folio runs.
new_scenario launcher-term-signal
FOLIO_TEST_MODE=wait
export FOLIO_TEST_MODE
"$TEST_SH" "$WORK/runner.sh" "$FAKE_BIN" "$SCRIPTLETS/folio-launcher.sh" \
    > "$WORK/out" 2>&1 &
lpid=$!
check "launcher: TERM test reached folio" wait_for_file "$EVENTS_DIR/folio_started"
kill -TERM "$lpid" 2>/dev/null
wait "$lpid"
CODE=$?
OUT=$(cat "$WORK/out")
check "launcher: TERM to launcher exits 143" [ "$CODE" -eq 143 ]
check "launcher: TERM to launcher reaches folio" log_has 'folio got TERM'
check "launcher: TERM to launcher restores the UI" log_has '^start lab126_gui$'
check "launcher: TERM to launcher sets 1 before start lab126_gui" \
    prevent_before_start

# TERM during the restore retry sleep must not abort the restore loop.
new_scenario launcher-term-during-restore
: > "$EVENTS_DIR/start_fail_once"
: > "$EVENTS_DIR/sleep_slow_retry"
"$TEST_SH" "$WORK/runner.sh" "$FAKE_BIN" "$SCRIPTLETS/folio-launcher.sh" \
    > "$WORK/out" 2>&1 &
lpid=$!
check "launcher: TERM-during-restore reached the retry sleep" \
    wait_for_file "$EVENTS_DIR/in_retry_sleep"
kill -TERM "$lpid" 2>/dev/null
wait "$lpid"
CODE=$?
OUT=$(cat "$WORK/out")
check "launcher: TERM during restore still restores the UI" out_has 'UI restored'
check "launcher: TERM during restore reports no failure" out_lacks 'UI RESTORE FAILED'
check "launcher: TERM during restore retried start lab126_gui" \
    [ "$(grep -c '^start lab126_gui$' "$CALL_LOG")" -ge 2 ]
check "launcher: TERM during restore releases the lock" \
    [ ! -e "$FOLIO_LOCK" ]

# SIGKILL of the launcher: the guardian must wait for Folio to exit, then
# restore the UI on its own.
new_scenario launcher-sigkill-guardian
FOLIO_TEST_MODE=wait
export FOLIO_TEST_MODE
"$TEST_SH" "$WORK/runner.sh" "$FAKE_BIN" "$SCRIPTLETS/folio-launcher.sh" \
    > "$WORK/out" 2>&1 &
lpid=$!
check "launcher: SIGKILL test reached folio" \
    wait_for_file "$EVENTS_DIR/folio_started"
kill -KILL "$lpid" 2>/dev/null
wait "$lpid" 2>/dev/null
# Let the fake folio exit; the guardian sees pidof empty twice and restores.
: > "$EVENTS_DIR/folio_stop"
check "launcher: guardian restores the UI after SIGKILL" \
    wait_log '^start lab126_gui$' 600
check "launcher: guardian waits for Folio to exit first" \
    before "folio wait done" "start lab126_gui"
check "launcher: guardian sets 1 before start lab126_gui" \
    prevent_before_start
# Item 4: the guardian's restore re-asserts keep-awake too.
check "launcher: guardian re-asserts keep-awake after restoring the UI" \
    wait_prevent_after_start

# ===== folio-m1.sh =====
new_scenario m1-gate-pass
run_script folio-m1.sh
check "m1: gate pass exits 0" [ "$CODE" -eq 0 ]
check "m1: gate pass stops lab126_gui" log_has '^stop lab126_gui$'
check "m1: gate pass starts lab126_gui" log_has '^start lab126_gui$'
check "m1: gate pass runs folio m1" log_has '^folio m1$'
check "m1: gate pass stops the UI before running m1" \
    before "stop lab126_gui" "folio m1"
check "m1: gate pass sets preventScreenSaver 1 before start lab126_gui" \
    prevent_before_start
check "m1: gate pass re-asserts keep-awake after start" \
    wait_count '^lipc-set-prop .*preventScreenSaver 1$' 6
check "m1: gate pass re-assert happens after start lab126_gui" \
    wait_prevent_after_start

new_scenario m1-gate-fail-0
echo 0 > "$READBACK"
run_script folio-m1.sh
check "m1: read-back 0 exits 3" [ "$CODE" -eq 3 ]
check "m1: read-back 0 never stops the UI" log_lacks '^stop'
check "m1: read-back 0 never starts the UI" log_lacks '^start'
check "m1: read-back 0 never runs m1" log_lacks '^folio'
check "m1: read-back 0 releases the launch lock" \
    [ ! -e "$FOLIO_LOCK" ]

new_scenario m1-lock-live
start_holder
mkdir -p "$FOLIO_LOCK"
echo "$HOLDER_PID" > "$FOLIO_LOCK/pid"
run_script folio-m1.sh
check "m1: live lock exits 0" [ "$CODE" -eq 0 ]
check "m1: live lock message" out_has 'Folio is already starting/running'
check "m1: live lock stops nothing" log_lacks '^stop'
check "m1: live lock starts nothing" log_lacks '^start'
check "m1: live lock does not run m1" log_lacks '^folio'
stop_holder
rm -rf "$FOLIO_LOCK"

new_scenario m1-lock-stale
sh -c 'exit 0' &
dead_pid=$!
wait "$dead_pid"
mkdir -p "$FOLIO_LOCK"
echo "$dead_pid" > "$FOLIO_LOCK/pid"
run_script folio-m1.sh
check "m1: stale lock exits 0" [ "$CODE" -eq 0 ]
check "m1: stale lock stops the UI" log_has '^stop lab126_gui$'
check "m1: stale lock runs m1" log_has '^folio m1$'
check "m1: stale lock releases the lock" [ ! -e "$FOLIO_LOCK" ]

# ===== folio-keep-awake.sh =====
new_scenario keep-awake-ok
run_script folio-keep-awake.sh
check "keep-awake: OK exits 0" [ "$CODE" -eq 0 ]
check "keep-awake: OK line" \
    out_has 'KEEP-AWAKE OK: preventScreenSaver = 1'
check "keep-awake: battLevel line" out_has 'battLevel: 87'
check "keep-awake: status line" out_has 'status: Active'
check "keep-awake: appends to keep-awake.log" \
    file_has "$ROOT/folio/keep-awake.log" 'KEEP-AWAKE OK: preventScreenSaver = 1'
check "keep-awake: never stops the UI" log_lacks '^stop'
check "keep-awake: never starts the UI" log_lacks '^start'
run_script folio-keep-awake.sh
lines=$(wc -l < "$ROOT/folio/keep-awake.log" | tr -d ' ')
check "keep-awake: log is appended, not rewritten (2 lines after 2 runs)" \
    [ "$lines" -eq 2 ]

new_scenario keep-awake-failed
echo 0 > "$READBACK"
run_script folio-keep-awake.sh
check "keep-awake: FAILED line" \
    out_has 'KEEP-AWAKE FAILED (read: 0) - do not start Folio'
check "keep-awake: FAILED appended to keep-awake.log" \
    file_has "$ROOT/folio/keep-awake.log" 'KEEP-AWAKE FAILED (read: 0)'
check "keep-awake: failed run never stops the UI" log_lacks '^stop'
check "keep-awake: failed run never starts the UI" log_lacks '^start'

# ===== folio-install.sh =====
new_scenario install-match
old_folio
write_arm_elf "$ROOT/folio/folio.new"
cp "$ROOT/folio/folio.new" "$WORK/new.bin"
sum=$(sha256_of "$ROOT/folio/folio.new")
printf '%s  folio.new\n' "$sum" > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: match exits 0" [ "$CODE" -eq 0 ]
check "install: match prints INSTALLED" \
    out_has "INSTALLED $(printf '%s' "$sum" | cut -c 1-8)…$(printf '%s' "$sum" | cut -c 57-64)"
check "install: match logs the full hash" \
    file_has "$ROOT/folio/install.log" "$sum"
check "install: match puts the new binary in place" \
    cmp -s "$ROOT/folio/folio" "$WORK/new.bin"
check "install: match keeps the old binary as folio.prev" \
    cmp -s "$ROOT/folio/folio.prev" "$WORK/old.bin"
check "install: match makes the new binary executable" [ -x "$ROOT/folio/folio" ]
check "install: match moves folio.new away" [ ! -e "$ROOT/folio/folio.new" ]

new_scenario install-mismatch
old_folio
printf 'tampered\n' > "$ROOT/folio/folio.new"
printf '%s  folio.new\n' \
    0000000000000000000000000000000000000000000000000000000000000000 \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: mismatch exits 1" [ "$CODE" -eq 1 ]
check "install: mismatch prints INSTALL FAILED" \
    out_has 'INSTALL FAILED: checksum mismatch'
check "install: mismatch leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: mismatch keeps folio.new" [ -e "$ROOT/folio/folio.new" ]
check "install: mismatch writes no folio.prev" [ ! -e "$ROOT/folio/folio.prev" ]

new_scenario install-missing
old_folio
run_script folio-install.sh
check "install: missing folio.new exits non-zero" [ "$CODE" -ne 0 ]
check "install: missing folio.new prints instructions" out_has 'folio.new'
check "install: missing folio.new mentions shasum" out_has 'shasum -a 256'
check "install: missing folio.new leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: missing folio.new does not print INSTALLED" \
    out_lacks 'INSTALLED'

new_scenario install-running
: > "$EVENTS_DIR/folio_running"
old_folio
printf 'new binary\n' > "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: running exits 1" [ "$CODE" -eq 1 ]
check "install: running refuses" out_has 'folio is running'
check "install: running leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: running keeps folio.new" [ -e "$ROOT/folio/folio.new" ]

# ===== launcher: unwritable log must not skip the critical commands =====
new_scenario launcher-log-unwritable
rm -f "$ROOT/folio/log.txt"
mkdir -p "$ROOT/folio/log.txt"
run_script folio-launcher.sh
check "launcher: unwritable log exits 0" [ "$CODE" -eq 0 ]
check "launcher: unwritable log still stops the UI" log_has '^stop lab126_gui$'
check "launcher: unwritable log still runs folio" log_has '^folio run$'
check "launcher: unwritable log still restores the UI" log_has '^start lab126_gui$'

new_scenario m1-log-unwritable
rm -f "$ROOT/folio/log.txt"
mkdir -p "$ROOT/folio/log.txt"
run_script folio-m1.sh
check "m1: unwritable log exits 0" [ "$CODE" -eq 0 ]
check "m1: unwritable log still stops the UI" log_has '^stop lab126_gui$'
check "m1: unwritable log still runs m1" log_has '^folio m1$'
check "m1: unwritable log still restores the UI" log_has '^start lab126_gui$'

# ===== launcher: start lab126_gui retry =====
new_scenario launcher-start-fails-once
: > "$EVENTS_DIR/start_fail_once"
run_script folio-launcher.sh
check "launcher: start fails once then succeeds exits 0" [ "$CODE" -eq 0 ]
check "launcher: start fails once then succeeds reports UI restored" \
    out_has 'UI restored'
check "launcher: start fails once then succeeds does not report failure" \
    out_lacks 'UI RESTORE FAILED'

new_scenario m1-start-fails-once
: > "$EVENTS_DIR/start_fail_once"
run_script folio-m1.sh
check "m1: start fails once then succeeds exits 0" [ "$CODE" -eq 0 ]
check "m1: start fails once then succeeds reports UI restored" \
    out_has 'UI restored'
check "m1: start fails once then succeeds does not report failure" \
    out_lacks 'UI RESTORE FAILED'

new_scenario launcher-start-always-fails
: > "$EVENTS_DIR/start_always_fail"
run_script folio-launcher.sh
check "launcher: start always fails reports UI RESTORE FAILED" \
    out_has 'UI RESTORE FAILED (start lab126_gui rc=1)'
n_start=$(grep -c '^start lab126_gui$' "$CALL_LOG")
check "launcher: start always fails retried (>= 2 attempts)" \
    [ "$n_start" -ge 2 ]
check "launcher: start always fails still exits with folio's code" \
    [ "$CODE" -eq 0 ]

new_scenario launcher-wedged-lipc-restore
: > "$EVENTS_DIR/wedge_lipc"
run_script folio-launcher.sh
check "launcher: wedged lipc-set-prop still starts the UI" \
    log_has '^start lab126_gui$'
check "launcher: wedged lipc-set-prop exits 0" [ "$CODE" -eq 0 ]
check "launcher: wedged lipc-set-prop reports UI restored" \
    out_has 'UI restored'
check "launcher: wedged lipc-set-prop bounded in gate and restore" \
    [ "$(grep -c '^lipc-set-prop .*preventScreenSaver 1$' "$CALL_LOG")" -ge 2 ]

new_scenario launcher-wedged-start
: > "$EVENTS_DIR/wedge_start"
FOLIO_RETRY_DELAYS="0 0 0"
export FOLIO_RETRY_DELAYS
run_script folio-launcher.sh
check "launcher: wedged start eventually reports UI RESTORE FAILED" \
    out_has 'UI RESTORE FAILED'
check "launcher: wedged start retried every attempt" \
    [ "$(grep -c '^start lab126_gui$' "$CALL_LOG")" -ge 4 ]
check "launcher: wedged start exits with folio's code" [ "$CODE" -eq 0 ]

new_scenario m1-start-always-fails
: > "$EVENTS_DIR/start_always_fail"
run_script folio-m1.sh
check "m1: start always fails reports UI RESTORE FAILED" \
    out_has 'UI RESTORE FAILED (start lab126_gui rc=1)'

# ===== item 1: first start attempt 90 s, retries 30 s, total cap =====
new_scenario launcher-start-limits
: > "$EVENTS_DIR/start_always_fail"
FOLIO_RETRY_DELAYS="0 0"
export FOLIO_RETRY_DELAYS
run_script folio-launcher.sh
check "launcher: only the first start attempt uses brun 90" \
    [ "$(grep -c '^timeout-limit 90 start$' "$CALL_LOG")" -eq 1 ]
check "launcher: start retries use brun 30" \
    [ "$(grep -c '^timeout-limit 30 start$' "$CALL_LOG")" -ge 1 ]

new_scenario m1-start-limits
: > "$EVENTS_DIR/start_always_fail"
FOLIO_RETRY_DELAYS="0 0"
export FOLIO_RETRY_DELAYS
run_script folio-m1.sh
check "m1: only the first start attempt uses brun 90" \
    [ "$(grep -c '^timeout-limit 90 start$' "$CALL_LOG")" -eq 1 ]
check "m1: start retries use brun 30" \
    [ "$(grep -c '^timeout-limit 30 start$' "$CALL_LOG")" -ge 1 ]

new_scenario launcher-wedged-start-budget
: > "$EVENTS_DIR/wedge_start"
FOLIO_RETRY_DELAYS="0 0 0 0 0 0 0 0"
export FOLIO_RETRY_DELAYS
FOLIO_UI_START_BUDGET=1
export FOLIO_UI_START_BUDGET
run_script folio-launcher.sh
n_budget=$(grep -c '^start lab126_gui$' "$CALL_LOG")
check "launcher: wedged start capped by the UI budget (not all 9 attempts)" \
    between "$n_budget" 1 3
check "launcher: wedged start under budget reports UI RESTORE FAILED" \
    out_has 'UI RESTORE FAILED (start lab126_gui rc=124)'
check "launcher: wedged start under budget reaches the reboot fallback" \
    file_has "$ROOT/folio/log.txt" 'UI restore failed; rebooting'
check "launcher: wedged start under budget calls reboot" log_has '^reboot'

# ===== item 1: upstart status decides UI start success =====
# `start` exits 1 on an already-running job: status start/ must count as
# success (no retries).
new_scenario launcher-start-exit1-already-running
: > "$EVENTS_DIR/start_always_fail"
: > "$EVENTS_DIR/ui_running_after_start"
run_script folio-launcher.sh
check "launcher: start exit 1 with status start/ exits 0" [ "$CODE" -eq 0 ]
check "launcher: start exit 1 with status start/ reports UI restored" \
    out_has 'UI restored'
check "launcher: start exit 1 with status start/ does not report failure" \
    out_lacks 'UI RESTORE FAILED'
check "launcher: start exit 1 with status start/ logs already running" \
    file_has "$ROOT/folio/log.txt" 'UI already running'
check "launcher: start exit 1 with status start/ makes one attempt only" \
    [ "$(grep -c '^start lab126_gui$' "$CALL_LOG")" -eq 1 ]
check "launcher: start exit 1 with status start/ reads status" \
    log_has '^status lab126_gui$'

new_scenario launcher-status-running
: > "$EVENTS_DIR/ui_running"
run_script folio-launcher.sh
check "launcher: status running exits 0" [ "$CODE" -eq 0 ]
check "launcher: status running logs already running" \
    file_has "$ROOT/folio/log.txt" 'UI already running'
check "launcher: status running starts no UI (already running)" \
    log_lacks '^start lab126_gui$'
check "launcher: status running reports UI restored" out_has 'UI restored'
check "launcher: status running stops the UI first" log_has '^stop lab126_gui$'

new_scenario m1-status-running
: > "$EVENTS_DIR/ui_running"
run_script folio-m1.sh
check "m1: status running exits 0" [ "$CODE" -eq 0 ]
check "m1: status running logs already running" \
    file_has "$ROOT/folio/log.txt" 'UI already running'
check "m1: status running starts no UI (already running)" \
    log_lacks '^start lab126_gui$'
check "m1: status running reports UI restored" out_has 'UI restored'

# Stop fails and status does not say stop/: exit before Folio runs.
new_scenario launcher-stop-fails-not-stopped
: > "$EVENTS_DIR/stop_fail"
: > "$EVENTS_DIR/ui_running"
run_script folio-launcher.sh
check "launcher: stop fails, UI not stopped exits non-zero" [ "$CODE" -ne 0 ]
check "launcher: stop fails, UI not stopped message" \
    out_has 'Folio NOT started: could not stop the UI'
check "launcher: stop fails, UI not stopped never runs Folio" \
    log_lacks '^folio run$'
check "launcher: stop fails, UI not stopped logs stop failure" \
    file_has "$ROOT/folio/log.txt" 'stop lab126_gui failed'
check "launcher: stop fails, UI not stopped reads status" \
    log_has '^status lab126_gui$'
check "launcher: stop fails, UI not stopped restores UI via trap" \
    out_has 'UI restored'

new_scenario m1-stop-fails-not-stopped
: > "$EVENTS_DIR/stop_fail"
: > "$EVENTS_DIR/ui_running"
run_script folio-m1.sh
check "m1: stop fails, UI not stopped exits non-zero" [ "$CODE" -ne 0 ]
check "m1: stop fails, UI not stopped message" \
    out_has 'Folio M1 NOT started: could not stop the UI'
check "m1: stop fails, UI not stopped never runs m1" \
    log_lacks '^folio m1$'

# Stop fails but status confirms stop/: continue.
new_scenario launcher-stop-fails-but-stopped
: > "$EVENTS_DIR/stop_fail"
run_script folio-launcher.sh
check "launcher: stop fails but status stop/ continues" log_has '^folio run$'
check "launcher: stop fails but status stop/ exits 0" [ "$CODE" -eq 0 ]

# ===== item 2: reboot fallback =====
new_scenario launcher-reboot-fallback
: > "$EVENTS_DIR/start_always_fail"
run_script folio-launcher.sh
check "launcher: reboot fallback logs restore failed and rebooting" \
    file_has "$ROOT/folio/log.txt" 'UI restore failed; rebooting'
check "launcher: reboot fallback calls the reboot command" \
    log_has '^reboot'
check "launcher: reboot fallback draws the screen message" \
    log_has '^eips 1 1 UI RESTORE FAILED - see RUNBOOK 7.5$'
check "launcher: reboot fallback draws the message before reboot" \
    before "eips 1 1" "reboot"
check "launcher: reboot fallback has status confirming not running" \
    log_has '^status lab126_gui$'
check "launcher: reboot fallback exits with folio's code" [ "$CODE" -eq 0 ]

new_scenario m1-reboot-fallback
: > "$EVENTS_DIR/start_always_fail"
run_script folio-m1.sh
check "m1: reboot fallback logs restore failed and rebooting" \
    file_has "$ROOT/folio/log.txt" 'UI restore failed; rebooting'
check "m1: reboot fallback calls the reboot command" log_has '^reboot'
check "m1: reboot fallback draws the screen message" \
    log_has '^eips 1 1 UI RESTORE FAILED - see RUNBOOK 7.5$'
check "m1: reboot fallback draws the message before reboot" \
    before "eips 1 1" "reboot"

# ===== item 3: battery gate =====
new_scenario launcher-battery-low
echo 15 > "$EVENTS_DIR/batt_level"
run_script folio-launcher.sh
check "launcher: battery 15 exits 5" [ "$CODE" -eq 5 ]
check "launcher: battery 15 message" \
    out_has 'Folio NOT started: battery 15% (charge to 50% first)'
check "launcher: battery 15 never stops the UI" log_lacks '^stop'
check "launcher: battery 15 never starts the UI" log_lacks '^start'
check "launcher: battery 15 never runs folio" log_lacks '^folio'
check "launcher: battery 15 releases the lock" [ ! -e "$FOLIO_LOCK" ]
check "launcher: battery 15 reads battLevel" \
    log_has '^lipc-get-prop com.lab126.powerd battLevel$'

new_scenario m1-battery-low
echo 15 > "$EVENTS_DIR/batt_level"
run_script folio-m1.sh
check "m1: battery 15 exits 5" [ "$CODE" -eq 5 ]
check "m1: battery 15 message" \
    out_has 'Folio M1 NOT started: battery 15% (charge to 50% first)'
check "m1: battery 15 never stops the UI" log_lacks '^stop'
check "m1: battery 15 never runs m1" log_lacks '^folio'
check "m1: battery 15 releases the lock" [ ! -e "$FOLIO_LOCK" ]

new_scenario launcher-battery-20
echo 20 > "$EVENTS_DIR/batt_level"
run_script folio-launcher.sh
check "launcher: battery 20 (not < 20) continues" log_has '^folio run$'
check "launcher: battery 20 exits 0" [ "$CODE" -eq 0 ]

new_scenario launcher-battery-unreadable
: > "$EVENTS_DIR/batt_unreadable"
run_script folio-launcher.sh
check "launcher: unreadable battery logs and continues" \
    file_has "$ROOT/folio/log.txt" 'battery level unreadable'
check "launcher: unreadable battery still runs folio" log_has '^folio run$'
check "launcher: unreadable battery exits 0" [ "$CODE" -eq 0 ]

# ===== item 4: post-start re-assert loop does not block exit =====
new_scenario launcher-reassert-detached
: > "$EVENTS_DIR/reassert_slow"
run_script folio-launcher.sh
check "launcher: re-assert loop does not block exit (launcher done)" \
    [ "$CODE" -eq 0 ]
check "launcher: re-assert loop is still running after exit" \
    wait_for_file "$EVENTS_DIR/reassert_in_loop"
check "launcher: re-assert loop had not fired before exit" \
    [ "$(grep -c '^lipc-set-prop .*preventScreenSaver 1$' "$CALL_LOG")" -eq 2 ]

# ===== item 5: trap PIPE and eips =====
check "launcher: ignores SIGPIPE" \
    grep -q "trap '' PIPE" "$SCRIPTLETS/folio-launcher.sh"
check "m1: ignores SIGPIPE" \
    grep -q "trap '' PIPE" "$SCRIPTLETS/folio-m1.sh"

# ===== launcher/m1 preflight: bad binary never stops the UI =====
new_scenario launcher-no-binary
rm -f "$ROOT/folio/folio"
run_script folio-launcher.sh
check "launcher: missing binary exits 4" [ "$CODE" -eq 4 ]
check "launcher: missing binary message" \
    out_has 'Folio NOT started: binary missing or cannot run'
check "launcher: missing binary never stops the UI" log_lacks '^stop'
check "launcher: missing binary never starts the UI" log_lacks '^start lab126_gui'
check "launcher: missing binary releases the launch lock" \
    [ ! -e "$FOLIO_LOCK" ]

new_scenario launcher-not-executable
chmod -x "$ROOT/folio/folio"
run_script folio-launcher.sh
check "launcher: non-executable binary exits 4" [ "$CODE" -eq 4 ]
check "launcher: non-executable binary message" \
    out_has 'Folio NOT started: binary missing or cannot run'
check "launcher: non-executable binary never stops the UI" log_lacks '^stop'

new_scenario launcher-version-fails
FOLIO_VERSION_FAIL=1
export FOLIO_VERSION_FAIL
run_script folio-launcher.sh
check "launcher: --version failure exits 4" [ "$CODE" -eq 4 ]
check "launcher: --version failure message" \
    out_has 'Folio NOT started: binary missing or cannot run'
check "launcher: --version failure never stops the UI" log_lacks '^stop'
check "launcher: --version failure never starts the UI" log_lacks '^start lab126_gui'

new_scenario launcher-version-bad-prefix
FOLIO_VERSION_BAD=1
export FOLIO_VERSION_BAD
run_script folio-launcher.sh
check "launcher: --version without folio prefix exits 4" [ "$CODE" -eq 4 ]
check "launcher: --version without folio prefix message" \
    out_has 'Folio NOT started: binary missing or cannot run'
check "launcher: --version without folio prefix never stops the UI" \
    log_lacks '^stop'

new_scenario launcher-version-ok
run_script folio-launcher.sh
check "launcher: logs the version line" \
    file_has "$ROOT/folio/log.txt" 'binary ok: folio 0.0.0 (deadbeef, 2026-01-01)'

# ===== launcher/m1 CPU feature preflight =====
# vfp alone (VFPv2) is not enough: the binary uses VFPv3 instructions.
new_scenario launcher-cpu-vfp-only
write_cpuinfo "swp half thumb fastmult vfp edsp tls"
run_script folio-launcher.sh
check "launcher: cpuinfo with vfp only exits 7" [ "$CODE" -eq 7 ]
check "launcher: cpuinfo with vfp only message" \
    out_has 'Folio NOT started: CPU or kernel lacks vfpv3'
check "launcher: cpuinfo with vfp only never stops the UI" log_lacks '^stop'
check "launcher: cpuinfo with vfp only never starts the UI" log_lacks '^start'
check "launcher: cpuinfo with vfp only never runs folio" log_lacks '^folio'
check "launcher: cpuinfo with vfp only releases the lock" [ ! -e "$FOLIO_LOCK" ]

# vfpv3 but only 16 D registers: the binary uses d16-d31, so refuse.
new_scenario launcher-cpu-no-d32
write_cpuinfo "swp half thumb fastmult vfp edsp vfpv3 tls"
run_script folio-launcher.sh
check "launcher: vfpv3 without neon/vfpd32 exits 7" [ "$CODE" -eq 7 ]
check "launcher: vfpv3 without neon/vfpd32 message" \
    out_has 'Folio NOT started: CPU or kernel lacks neon or vfpd32'
check "launcher: vfpv3 without neon/vfpd32 never stops the UI" log_lacks '^stop'
check "launcher: vfpv3 without neon/vfpd32 never runs folio" log_lacks '^folio'
check "launcher: vfpv3 without neon/vfpd32 releases the lock" [ ! -e "$FOLIO_LOCK" ]

# The real Cortex-A9 line passes (also covers the default cpuinfo fixture).
new_scenario launcher-cpu-cortex-a9
write_cpuinfo "swp half thumb fastmult vfp edsp neon vfpv3 tls vfpd32"
run_script folio-launcher.sh
check "launcher: real Cortex-A9 cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "launcher: real Cortex-A9 cpuinfo stops the UI" log_has '^stop lab126_gui$'
check "launcher: real Cortex-A9 cpuinfo runs folio" log_has '^folio run$'
check "launcher: real Cortex-A9 cpuinfo restores the UI" log_has '^start lab126_gui$'

# vfpd32 without neon also passes: no NEON instructions are used.
new_scenario launcher-cpu-vfpd32-no-neon
write_cpuinfo "swp half thumb fastmult vfp edsp vfpv3 tls vfpd32"
run_script folio-launcher.sh
check "launcher: vfpv3+vfpd32 without neon exits 0" [ "$CODE" -eq 0 ]
check "launcher: vfpv3+vfpd32 without neon runs folio" log_has '^folio run$'

# Tabs, spaces around the colon, and a last line with no newline all parse.
new_scenario launcher-cpu-features-tabs-no-newline
printf 'Processor\t: ARMv7\nModel\t: test\nFeatures   :\tswp\thalf\tthumb\tfastmult\tvfp\tedsp\tneon\tvfpv3\ttls\tvfpd32' > "$PROC_ROOT/cpuinfo"
run_script folio-launcher.sh
check "launcher: tabs/spaces/no-newline cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "launcher: tabs/spaces/no-newline cpuinfo runs folio" log_has '^folio run$'
check "launcher: tabs/spaces/no-newline cpuinfo restores the UI" log_has '^start lab126_gui$'

# A cpuinfo with no Features line fails closed.
new_scenario launcher-cpuinfo-no-features-line
printf 'Processor\t: ARMv7\nHardware\t: unknown\n' > "$PROC_ROOT/cpuinfo"
run_script folio-launcher.sh
check "launcher: cpuinfo without Features exits 7" [ "$CODE" -eq 7 ]
check "launcher: cpuinfo without Features message" \
    out_has 'Folio NOT started: cannot read CPU features'
check "launcher: cpuinfo without Features never stops the UI" log_lacks '^stop'

new_scenario launcher-cpuinfo-unreadable
rm -f "$PROC_ROOT/cpuinfo"
run_script folio-launcher.sh
check "launcher: unreadable cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "launcher: unreadable cpuinfo message" \
    out_has 'Folio NOT started: cannot read CPU features'
check "launcher: unreadable cpuinfo never stops the UI" log_lacks '^stop'
check "launcher: unreadable cpuinfo never starts the UI" log_lacks '^start'
check "launcher: unreadable cpuinfo releases the lock" [ ! -e "$FOLIO_LOCK" ]

new_scenario m1-version-fails
FOLIO_VERSION_FAIL=1
export FOLIO_VERSION_FAIL
run_script folio-m1.sh
check "m1: --version failure exits 4" [ "$CODE" -eq 4 ]
check "m1: --version failure message" \
    out_has 'Folio M1 NOT started: binary missing or cannot run'
check "m1: --version failure never stops the UI" log_lacks '^stop'
check "m1: --version failure releases the launch lock" \
    [ ! -e "$FOLIO_LOCK" ]

new_scenario m1-version-bad-prefix
FOLIO_VERSION_BAD=1
export FOLIO_VERSION_BAD
run_script folio-m1.sh
check "m1: --version without folio prefix exits 4" [ "$CODE" -eq 4 ]
check "m1: --version without folio prefix message" \
    out_has 'Folio M1 NOT started: binary missing or cannot run'
check "m1: --version without folio prefix never stops the UI" \
    log_lacks '^stop'

new_scenario m1-cpu-vfp-only
write_cpuinfo "swp half thumb fastmult vfp edsp tls"
run_script folio-m1.sh
check "m1: cpuinfo with vfp only exits 7" [ "$CODE" -eq 7 ]
check "m1: cpuinfo with vfp only message" \
    out_has 'Folio M1 NOT started: CPU or kernel lacks vfpv3'
check "m1: cpuinfo with vfp only never stops the UI" log_lacks '^stop'
check "m1: cpuinfo with vfp only never runs m1" log_lacks '^folio'
check "m1: cpuinfo with vfp only releases the lock" [ ! -e "$FOLIO_LOCK" ]

new_scenario m1-cpu-no-d32
write_cpuinfo "swp half thumb fastmult vfp edsp vfpv3 tls"
run_script folio-m1.sh
check "m1: vfpv3 without neon/vfpd32 exits 7" [ "$CODE" -eq 7 ]
check "m1: vfpv3 without neon/vfpd32 message" \
    out_has 'Folio M1 NOT started: CPU or kernel lacks neon or vfpd32'
check "m1: vfpv3 without neon/vfpd32 never stops the UI" log_lacks '^stop'
check "m1: vfpv3 without neon/vfpd32 never runs m1" log_lacks '^folio'
check "m1: vfpv3 without neon/vfpd32 releases the lock" [ ! -e "$FOLIO_LOCK" ]

new_scenario m1-cpu-cortex-a9
write_cpuinfo "swp half thumb fastmult vfp edsp neon vfpv3 tls vfpd32"
run_script folio-m1.sh
check "m1: real Cortex-A9 cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "m1: real Cortex-A9 cpuinfo stops the UI" log_has '^stop lab126_gui$'
check "m1: real Cortex-A9 cpuinfo runs m1" log_has '^folio m1$'

new_scenario m1-cpuinfo-unreadable
rm -f "$PROC_ROOT/cpuinfo"
run_script folio-m1.sh
check "m1: unreadable cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "m1: unreadable cpuinfo message" \
    out_has 'Folio M1 NOT started: cannot read CPU features'
check "m1: unreadable cpuinfo never stops the UI" log_lacks '^stop'
check "m1: unreadable cpuinfo releases the lock" [ ! -e "$FOLIO_LOCK" ]

# ===== folio-install.sh: checksum formats and atomicity =====
new_scenario install-bsd-sha
old_folio
write_arm_elf "$ROOT/folio/folio.new"
cp "$ROOT/folio/folio.new" "$WORK/new.bin"
printf 'SHA256 (folio.new) = %s\r\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: BSD sha format (with CRLF) exits 0" [ "$CODE" -eq 0 ]
check "install: BSD sha format prints INSTALLED" out_has 'INSTALLED '
check "install: BSD sha format installs the binary" \
    cmp -s "$ROOT/folio/folio" "$WORK/new.bin"

new_scenario install-empty-sha
old_folio
write_arm_elf "$ROOT/folio/folio.new"
: > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: empty sha file exits 1" [ "$CODE" -eq 1 ]
check "install: empty sha file prints INSTALL FAILED" out_has 'INSTALL FAILED'
check "install: empty sha file leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: empty sha file does not print INSTALLED" out_lacks 'INSTALLED'
check "install: empty sha file keeps folio.new" [ -e "$ROOT/folio/folio.new" ]

new_scenario install-malformed-sha
old_folio
write_arm_elf "$ROOT/folio/folio.new"
printf 'not a hash\n' > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: malformed sha file exits 1" [ "$CODE" -eq 1 ]
check "install: malformed sha file prints INSTALL FAILED" out_has 'INSTALL FAILED'
check "install: malformed sha file leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"

new_scenario install-non-arm
old_folio
printf '#!/bin/sh\necho not an ARM binary\n' > "$ROOT/folio/folio.new"
sum=$(sha256_of "$ROOT/folio/folio.new")
printf '%s  folio.new\n' "$sum" > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: non-ARM folio.new exits 1" [ "$CODE" -eq 1 ]
check "install: non-ARM folio.new says not an ARM binary" \
    out_has 'INSTALL FAILED: not an ARM binary'
check "install: non-ARM folio.new leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: non-ARM folio.new keeps folio.new" [ -e "$ROOT/folio/folio.new" ]
check "install: non-ARM folio.new writes no folio.prev" \
    [ ! -e "$ROOT/folio/folio.prev" ]

new_scenario install-mv-fails
old_folio
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
FAKE_MV_FAIL=1
export FAKE_MV_FAIL
run_script folio-install.sh
check "install: mv failure exits 1" [ "$CODE" -eq 1 ]
check "install: mv failure reports the old binary restored" \
    out_has 'INSTALL FAILED: could not move folio.new into place; old binary restored'
check "install: mv failure leaves the old binary in place" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: mv failure does not print INSTALLED" out_lacks 'INSTALLED'

# ===== folio-install.sh: rollback, preflight and header fallback =====
new_scenario install-chmod-fails-once
old_folio
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
FAKE_CHMOD_FAIL_ONCE=1
export FAKE_CHMOD_FAIL_ONCE
run_script folio-install.sh
check "install: chmod fail once exits 1" [ "$CODE" -eq 1 ]
check "install: chmod fail once reports the old binary restored" \
    out_has 'old binary restored'
check "install: chmod fail once does not report could not restore" \
    out_lacks 'COULD NOT RESTORE'
check "install: chmod fail once puts the prev back" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: chmod fail once leaves the restored prev executable" \
    [ -x "$ROOT/folio/folio" ]

new_scenario install-chmod-always-fails
old_folio
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
FAKE_CHMOD_FAIL=1
export FAKE_CHMOD_FAIL
run_script folio-install.sh
check "install: chmod always fails exits 1" [ "$CODE" -eq 1 ]
check "install: chmod always fails says do not tap Folio" \
    out_has 'INSTALL FAILED: COULD NOT RESTORE old binary — do not tap Folio'
check "install: chmod always fails does not claim restored" \
    out_lacks 'old binary restored'

new_scenario install-new-version-fails
old_folio
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
NEW_VERSION_FAIL=1
export NEW_VERSION_FAIL
run_script folio-install.sh
check "install: new --version fails exits 1" [ "$CODE" -eq 1 ]
check "install: new --version fails message" \
    out_has 'INSTALL FAILED: new binary does not run'
check "install: new --version fails leaves old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: new --version fails writes no folio.prev" \
    [ ! -e "$ROOT/folio/folio.prev" ]
check "install: new --version fails does not print INSTALLED" \
    out_lacks 'INSTALLED'

new_scenario install-broken-current-keeps-prev
old_folio
cp "$ROOT/folio/folio" "$ROOT/folio/folio.prev"
printf '#!/bin/sh\nexit 1\n' > "$ROOT/folio/folio"
chmod +x "$ROOT/folio/folio"
write_arm_elf "$ROOT/folio/folio.new"
cp "$ROOT/folio/folio.new" "$WORK/new.bin"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: broken current exits 0" [ "$CODE" -eq 0 ]
check "install: broken current keeps existing folio.prev" \
    cmp -s "$ROOT/folio/folio.prev" "$WORK/old.bin"
check "install: broken current installs the new binary" \
    cmp -s "$ROOT/folio/folio" "$WORK/new.bin"
check "install: broken current prints the installed version" \
    out_has 'installed version: folio 0.0.0-new'

new_scenario install-od-falls-back
old_folio
write_arm_elf "$ROOT/folio/folio.new"
cp "$ROOT/folio/folio.new" "$WORK/new.bin"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
FAKE_OD_FAIL=1
export FAKE_OD_FAIL
run_script folio-install.sh
check "install: od failure falls back to hexdump and installs" [ "$CODE" -eq 0 ]
check "install: od failure installs the new binary" \
    cmp -s "$ROOT/folio/folio" "$WORK/new.bin"

new_scenario install-hdr-unreadable
old_folio
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
FAKE_OD_FAIL=1
export FAKE_OD_FAIL
FAKE_HEXDUMP_FAIL=1
export FAKE_HEXDUMP_FAIL
run_script folio-install.sh
check "install: unreadable header exits 1" [ "$CODE" -eq 1 ]
check "install: unreadable header message" \
    out_has 'INSTALL FAILED: cannot read ELF header (od missing?)'
check "install: unreadable header leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: unreadable header writes no folio.prev" \
    [ ! -e "$ROOT/folio/folio.prev" ]

new_scenario install-lock-held
start_holder
old_folio
mkdir -p "$FOLIO_LOCK"
echo "$HOLDER_PID" > "$FOLIO_LOCK/pid"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: lock held exits 1" [ "$CODE" -eq 1 ]
check "install: lock held message" \
    out_has 'Folio is running or starting; exit it first'
check "install: lock held leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: lock held keeps the lock" [ -f "$FOLIO_LOCK/pid" ]
stop_holder
rm -rf "$FOLIO_LOCK"

new_scenario install-running-before-mv
old_folio
: > "$EVENTS_DIR/pidof_after_preflight"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: folio starting before mv exits 1" [ "$CODE" -eq 1 ]
check "install: folio starting before mv refuses" out_has 'folio is running'
check "install: folio starting before mv leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: folio starting before mv does not print INSTALLED" \
    out_lacks 'INSTALLED'

new_scenario install-broken-prev-not-rollback
printf '#!/bin/sh\nexit 1\n' > "$ROOT/folio/folio"
chmod +x "$ROOT/folio/folio"
printf 'broken prev\n' > "$ROOT/folio/folio.prev"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: broken prev not counted exits 0" [ "$CODE" -eq 0 ]
check "install: broken prev not counted prints none" \
    out_has 'kept as prev: none'

# ===== folio-install.sh: real ELF headers (hard-float new, soft-float rollback) =====
new_scenario install-real-hard-float-hdr
old_folio
write_real_hf_elf "$ROOT/folio/folio.new"
cp "$ROOT/folio/folio.new" "$WORK/new.bin"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
flags=$(elf_eflags_hex "$ROOT/folio/folio.new")
check "install: real new binary fixture has e_flags 0x05000400" \
    [ "$flags" = "00 04 00 05" ]
run_script folio-install.sh
check "install: real hard-float header exits 0" [ "$CODE" -eq 0 ]
check "install: real hard-float header prints INSTALLED" out_has 'INSTALLED '
check "install: real hard-float header installs the binary" \
    cmp -s "$ROOT/folio/folio" "$WORK/new.bin"
check "install: real hard-float header keeps prev" \
    cmp -s "$ROOT/folio/folio.prev" "$WORK/old.bin"

# An older soft-float binary can still be installed by the same script (rollback
# by reinstall): the install check does not reject the old e_flags 0x05000200.
new_scenario install-real-soft-float-hdr
old_folio
write_real_sf_elf "$ROOT/folio/folio.new"
cp "$ROOT/folio/folio.new" "$WORK/new.bin"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
flags=$(elf_eflags_hex "$ROOT/folio/folio.new")
check "install: old soft-float fixture has e_flags 0x05000200" \
    [ "$flags" = "00 02 00 05" ]
run_script folio-install.sh
check "install: old soft-float header exits 0" [ "$CODE" -eq 0 ]
check "install: old soft-float header prints INSTALLED" out_has 'INSTALLED '
check "install: old soft-float header installs the binary" \
    cmp -s "$ROOT/folio/folio" "$WORK/new.bin"

# Failed install of the new binary rolls back to the old soft-float binary,
# and the restored copy still starts (--version works).
new_scenario install-rollback-old-soft-float
old_folio
write_real_hf_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
FAKE_MV_FAIL=1
export FAKE_MV_FAIL
run_script folio-install.sh
check "install: rollback to old exits 1" [ "$CODE" -eq 1 ]
check "install: rollback to old restored the old binary" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: rollback to old binary is executable" [ -x "$ROOT/folio/folio" ]
check "install: rollback to old binary starts (--version)" \
    sh -c '"$1" --version 2>/dev/null | grep -q "^folio "' _ "$ROOT/folio/folio"

# The launcher starts the older soft-float binary on a VFPv3 CPU.
new_scenario launcher-old-soft-float
cat > "$ROOT/folio/folio" <<'EOF'
#!/bin/sh
echo "folio $*" >> "$CALL_LOG"
if [ "$1" = "--version" ]; then
    echo "folio 0.0.0-old (01d01d, 2025-12-01)"
    exit 0
fi
exit 0
EOF
chmod +x "$ROOT/folio/folio"
run_script folio-launcher.sh
check "launcher: old soft-float binary exits 0" [ "$CODE" -eq 0 ]
check "launcher: old soft-float binary runs" log_has '^folio run$'
check "launcher: old soft-float binary restores the UI" log_has '^start lab126_gui$'

new_scenario install-cpu-vfp-only
old_folio
write_cpuinfo "swp half thumb fastmult vfp edsp tls"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: cpuinfo with vfp only exits 1" [ "$CODE" -eq 1 ]
check "install: cpuinfo with vfp only message" \
    out_has 'INSTALL FAILED: CPU or kernel lacks vfpv3'
check "install: cpuinfo with vfp only leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: cpuinfo with vfp only keeps folio.new" \
    [ -e "$ROOT/folio/folio.new" ]
check "install: cpuinfo with vfp only writes no folio.prev" \
    [ ! -e "$ROOT/folio/folio.prev" ]
check "install: cpuinfo with vfp only does not print INSTALLED" \
    out_lacks 'INSTALLED'

new_scenario install-cpu-no-d32
old_folio
write_cpuinfo "swp half thumb fastmult vfp edsp vfpv3 tls"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: vfpv3 without neon/vfpd32 exits 1" [ "$CODE" -eq 1 ]
check "install: vfpv3 without neon/vfpd32 message" \
    out_has 'INSTALL FAILED: CPU or kernel lacks neon or vfpd32'
check "install: vfpv3 without neon/vfpd32 leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: vfpv3 without neon/vfpd32 does not print INSTALLED" \
    out_lacks 'INSTALLED'

new_scenario install-cpu-cortex-a9
old_folio
write_cpuinfo "swp half thumb fastmult vfp edsp neon vfpv3 tls vfpd32"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: real Cortex-A9 cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "install: real Cortex-A9 cpuinfo prints INSTALLED" out_has 'INSTALLED '

new_scenario install-cpuinfo-unreadable
old_folio
rm -f "$PROC_ROOT/cpuinfo"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: unreadable cpuinfo exits 1" [ "$CODE" -eq 1 ]
check "install: unreadable cpuinfo message" \
    out_has 'INSTALL FAILED: cannot read CPU features'
check "install: unreadable cpuinfo leaves the old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: unreadable cpuinfo does not print INSTALLED" \
    out_lacks 'INSTALLED'

# ===== folio-usb-probe.sh: attached means /mnt/us is never touched =====
new_scenario usb-probe-attached
USBROOT=$WORK/usbroot
rm -rf "$USBROOT"
mkdir -p "$USBROOT"
FOLIO_ROOT=$USBROOT "$TEST_SH" "$WORK/runner.sh" "$FAKE_BIN" "$SCRIPTLETS/folio-usb-probe.sh" \
    > "$WORK/out" 2>&1
CODE=$?
OUT=$(cat "$WORK/out")
check "usb probe: attached exits 0" [ "$CODE" -eq 0 ]
check "usb probe: attached creates no folio dir under FOLIO_ROOT" \
    [ ! -e "$USBROOT/folio" ]
check "usb probe: attached writes to the scenario tmp" \
    out_has "$FOLIO_TMP/folio-usb-probe.txt"

# ===== float ABI gating: soft-float skips VFP, hard-float needs it =====
NO_VFP_FEATURES="swp half thumb fastmult edsp tls"

# Soft-float binary with a no-VFP cpuinfo installs and launches.
new_scenario install-soft-float-no-vfp
old_folio
write_cpuinfo "$NO_VFP_FEATURES"
write_real_sf_elf "$ROOT/folio/folio.new"
cp "$ROOT/folio/folio.new" "$WORK/new.bin"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: soft-float with no-VFP cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "install: soft-float with no-VFP cpuinfo prints INSTALLED" out_has 'INSTALLED '
check "install: soft-float with no-VFP cpuinfo installed the binary" \
    cmp -s "$ROOT/folio/folio" "$WORK/new.bin"

new_scenario launcher-soft-float-no-vfp
FAKE_ELF_KIND=soft
export FAKE_ELF_KIND
write_cpuinfo "$NO_VFP_FEATURES"
run_script folio-launcher.sh
check "launcher: soft-float with no-VFP cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "launcher: soft-float with no-VFP cpuinfo stops the UI" log_has '^stop lab126_gui$'
check "launcher: soft-float with no-VFP cpuinfo runs folio" log_has '^folio run$'
check "launcher: soft-float with no-VFP cpuinfo restores the UI" log_has '^start lab126_gui$'

new_scenario m1-soft-float-no-vfp
FAKE_ELF_KIND=soft
export FAKE_ELF_KIND
write_cpuinfo "$NO_VFP_FEATURES"
run_script folio-m1.sh
check "m1: soft-float with no-VFP cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "m1: soft-float with no-VFP cpuinfo runs m1" log_has '^folio m1$'
check "m1: soft-float with no-VFP cpuinfo restores the UI" log_has '^start lab126_gui$'

# Hard-float binary with the same no-VFP cpuinfo is refused everywhere.
new_scenario install-hard-float-no-vfp
old_folio
write_cpuinfo "$NO_VFP_FEATURES"
write_real_hf_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: hard-float with no-VFP cpuinfo exits 1" [ "$CODE" -eq 1 ]
check "install: hard-float with no-VFP cpuinfo message" \
    out_has 'INSTALL FAILED: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "install: hard-float with no-VFP cpuinfo leaves old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"
check "install: hard-float with no-VFP cpuinfo does not print INSTALLED" \
    out_lacks 'INSTALLED'

new_scenario launcher-hard-float-no-vfp
FAKE_ELF_KIND=hard
export FAKE_ELF_KIND
write_cpuinfo "$NO_VFP_FEATURES"
run_script folio-launcher.sh
check "launcher: hard-float with no-VFP cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "launcher: hard-float with no-VFP cpuinfo message" \
    out_has 'Folio NOT started: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "launcher: hard-float with no-VFP cpuinfo never stops the UI" log_lacks '^stop'
check "launcher: hard-float with no-VFP cpuinfo never runs folio" log_lacks '^folio'

new_scenario m1-hard-float-no-vfp
FAKE_ELF_KIND=hard
export FAKE_ELF_KIND
write_cpuinfo "$NO_VFP_FEATURES"
run_script folio-m1.sh
check "m1: hard-float with no-VFP cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "m1: hard-float with no-VFP cpuinfo message" \
    out_has 'Folio M1 NOT started: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "m1: hard-float with no-VFP cpuinfo never stops the UI" log_lacks '^stop'
check "m1: hard-float with no-VFP cpuinfo never runs m1" log_lacks '^folio'

# Unreadable cpuinfo: soft-float still installs/launches, hard-float refuses.
new_scenario install-soft-float-cpuinfo-unreadable
old_folio
rm -f "$PROC_ROOT/cpuinfo"
write_real_sf_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: soft-float with unreadable cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "install: soft-float with unreadable cpuinfo prints INSTALLED" out_has 'INSTALLED '

new_scenario install-hard-float-cpuinfo-unreadable
old_folio
rm -f "$PROC_ROOT/cpuinfo"
write_real_hf_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: hard-float with unreadable cpuinfo exits 1" [ "$CODE" -eq 1 ]
check "install: hard-float with unreadable cpuinfo message" \
    out_has 'INSTALL FAILED: cannot read CPU features'
check "install: hard-float with unreadable cpuinfo leaves old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"

new_scenario launcher-soft-float-cpuinfo-unreadable
FAKE_ELF_KIND=soft
export FAKE_ELF_KIND
rm -f "$PROC_ROOT/cpuinfo"
run_script folio-launcher.sh
check "launcher: soft-float with unreadable cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "launcher: soft-float with unreadable cpuinfo runs folio" log_has '^folio run$'

new_scenario launcher-hard-float-cpuinfo-unreadable
FAKE_ELF_KIND=hard
export FAKE_ELF_KIND
rm -f "$PROC_ROOT/cpuinfo"
run_script folio-launcher.sh
check "launcher: hard-float with unreadable cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "launcher: hard-float with unreadable cpuinfo message" \
    out_has 'Folio NOT started: cannot read CPU features'
check "launcher: hard-float with unreadable cpuinfo never stops the UI" log_lacks '^stop'

new_scenario m1-soft-float-cpuinfo-unreadable
FAKE_ELF_KIND=soft
export FAKE_ELF_KIND
rm -f "$PROC_ROOT/cpuinfo"
run_script folio-m1.sh
check "m1: soft-float with unreadable cpuinfo exits 0" [ "$CODE" -eq 0 ]
check "m1: soft-float with unreadable cpuinfo runs m1" log_has '^folio m1$'

new_scenario m1-hard-float-cpuinfo-unreadable
FAKE_ELF_KIND=hard
export FAKE_ELF_KIND
rm -f "$PROC_ROOT/cpuinfo"
run_script folio-m1.sh
check "m1: hard-float with unreadable cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "m1: hard-float with unreadable cpuinfo message" \
    out_has 'Folio M1 NOT started: cannot read CPU features'
check "m1: hard-float with unreadable cpuinfo never stops the UI" log_lacks '^stop'

# Short or unreadable ELF headers count as hard-float: gated, not skipped.
new_scenario install-short-header-no-vfp
old_folio
write_cpuinfo "$NO_VFP_FEATURES"
write_arm_elf "$ROOT/folio/folio.new"
printf '%s  folio.new\n' "$(sha256_of "$ROOT/folio/folio.new")" \
    > "$ROOT/folio/folio.new.sha256"
run_script folio-install.sh
check "install: short header with no-VFP cpuinfo exits 1" [ "$CODE" -eq 1 ]
check "install: short header with no-VFP cpuinfo gated as hard-float" \
    out_has 'INSTALL FAILED: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "install: short header with no-VFP cpuinfo leaves old binary untouched" \
    cmp -s "$ROOT/folio/folio" "$WORK/old.bin"

new_scenario launcher-short-header-no-vfp
FAKE_ELF_KIND=short
export FAKE_ELF_KIND
write_cpuinfo "$NO_VFP_FEATURES"
run_script folio-launcher.sh
check "launcher: short header with no-VFP cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "launcher: short header with no-VFP cpuinfo gated as hard-float" \
    out_has 'Folio NOT started: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "launcher: short header with no-VFP cpuinfo never stops the UI" log_lacks '^stop'

new_scenario launcher-short-header-cortex-a9
FAKE_ELF_KIND=short
export FAKE_ELF_KIND
write_cpuinfo "swp half thumb fastmult vfp edsp neon vfpv3 tls vfpd32"
run_script folio-launcher.sh
check "launcher: short header with Cortex-A9 exits 0" [ "$CODE" -eq 0 ]
check "launcher: short header with Cortex-A9 runs folio" log_has '^folio run$'

new_scenario m1-short-header-no-vfp
FAKE_ELF_KIND=short
export FAKE_ELF_KIND
write_cpuinfo "$NO_VFP_FEATURES"
run_script folio-m1.sh
check "m1: short header with no-VFP cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "m1: short header with no-VFP cpuinfo gated as hard-float" \
    out_has 'Folio M1 NOT started: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "m1: short header with no-VFP cpuinfo never stops the UI" log_lacks '^stop'

new_scenario launcher-unreadable-header-no-vfp
write_cpuinfo "$NO_VFP_FEATURES"
FAKE_OD_FAIL=1
FAKE_HEXDUMP_FAIL=1
export FAKE_OD_FAIL FAKE_HEXDUMP_FAIL
run_script folio-launcher.sh
check "launcher: unreadable header with no-VFP cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "launcher: unreadable header with no-VFP cpuinfo gated as hard-float" \
    out_has 'Folio NOT started: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "launcher: unreadable header with no-VFP cpuinfo never stops the UI" log_lacks '^stop'

new_scenario launcher-unreadable-header-cortex-a9
write_cpuinfo "swp half thumb fastmult vfp edsp neon vfpv3 tls vfpd32"
FAKE_OD_FAIL=1
FAKE_HEXDUMP_FAIL=1
export FAKE_OD_FAIL FAKE_HEXDUMP_FAIL
run_script folio-launcher.sh
check "launcher: unreadable header with Cortex-A9 exits 0" [ "$CODE" -eq 0 ]
check "launcher: unreadable header with Cortex-A9 runs folio" log_has '^folio run$'

new_scenario m1-unreadable-header-no-vfp
write_cpuinfo "$NO_VFP_FEATURES"
FAKE_OD_FAIL=1
FAKE_HEXDUMP_FAIL=1
export FAKE_OD_FAIL FAKE_HEXDUMP_FAIL
run_script folio-m1.sh
check "m1: unreadable header with no-VFP cpuinfo exits 7" [ "$CODE" -eq 7 ]
check "m1: unreadable header with no-VFP cpuinfo gated as hard-float" \
    out_has 'Folio M1 NOT started: CPU or kernel lacks vfpv3 and neon or vfpd32'
check "m1: unreadable header with no-VFP cpuinfo never stops the UI" log_lacks '^stop'

# ===== folio-wake-check.sh =====
new_scenario wake-magnet-reacts
FOLIO_WAKE_CHECK_SECS=4; export FOLIO_WAKE_CHECK_SECS
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'magnet baseline:' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.1
    write_atomic "$SYS_ROOT/devices/platform/heisenberg_hall.0/hall_detect" 1
    set_interrupts 12 20 5 2
    /bin/sleep 0.2
    write_atomic "$SYS_ROOT/devices/platform/heisenberg_hall.0/hall_detect" 0
    sysfs_manifest > "$WORK/sys.expected"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake magnet reacts: exits 0" [ "$CODE" -eq 0 ]
check "wake magnet reacts: reports MAGNET: found" out_has 'MAGNET: found'
check "wake magnet reacts: logs hall_detect 0 -> 1" \
    file_has "$ROOT/folio/wake-check.txt" 'magnet change: hall_detect 0 -> 1'
check "wake magnet reacts: logs hall_detect 1 -> 0" \
    file_has "$ROOT/folio/wake-check.txt" 'magnet change: hall_detect 1 -> 0'
check "wake magnet reacts: logs both values seen" \
    file_has "$ROOT/folio/wake-check.txt" 'magnet values seen: 0 -> 1 -> 0'
check "wake magnet reacts: logs hall interrupt change" \
    file_has "$ROOT/folio/wake-check.txt" 'magnet change: hall interrupt count 10 -> 12'
check "wake magnet reacts: ends early after both ways" \
    file_has "$ROOT/folio/wake-check.txt" 'magnet stage end: early'
check "wake magnet reacts: final screen" out_has 'WAKE CHECK DONE'
check "wake magnet reacts: final USB line" out_has 'USB: no event'
check "wake magnet reacts: final TIMER line" out_has 'TIMER: present'
check "wake magnet reacts: final KEEP-AWAKE line" out_has 'KEEP-AWAKE: 1'
check "wake magnet reacts: never stops the UI" log_lacks '^stop'
check "wake magnet reacts: never starts the UI" log_lacks '^start'
check "wake magnet reacts: only keep-awake set-prop" \
    sh -c '! grep "^lipc-set-prop " "$1" | grep -v "preventScreenSaver 1$" | grep -q .' _ "$CALL_LOG"
check "wake magnet reacts: script modified no fake sysfs (only test edits)" \
    sysfs_equals "$WORK/sys.expected"

new_scenario wake-magnet-no-reaction
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake magnet no reaction: exits 0" [ "$CODE" -eq 0 ]
check "wake magnet no reaction: reports no reaction" out_has 'MAGNET: no reaction'
check "wake magnet no reaction: log has no reaction" \
    file_has "$ROOT/folio/wake-check.txt" 'magnet result: no reaction'
check "wake magnet no reaction: final screen" out_has 'WAKE CHECK DONE'
check "wake magnet no reaction: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-no-hall
rm -rf "$SYS_ROOT/devices/platform/heisenberg_hall.0"
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake no hall: exits 0" [ "$CODE" -eq 0 ]
check "wake no hall: reports no sensor" out_has 'MAGNET: no sensor'
check "wake no hall: says skipping" out_has 'skipping magnet stage'
check "wake no hall: log notes absent hall_detect" \
    file_has "$ROOT/folio/wake-check.txt" 'no heisenberg_hall*/hall_detect node'
check "wake no hall: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-usb-event
FOLIO_WAKE_CHECK_SECS=4; export FOLIO_WAKE_CHECK_SECS
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'usb baseline: external_power=' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    write_atomic "$SYS_ROOT/class/power_supply/ac/online" 1
    write_atomic "$SYS_ROOT/class/power_supply/bat/status" Charging
    write_atomic "$SYS_ROOT/devices/platform/i2c-0/0-004b/power/wakeup_count" 1
    write_atomic "$SYS_ROOT/devices/platform/usb-otg/power/wakeup_count" 1
    set_interrupts 10 21 6 2
    sysfs_manifest > "$WORK/sys.expected"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake usb event: exits 0" [ "$CODE" -eq 0 ]
check "wake usb event: reports event seen with PMIC irq yes" \
    out_has 'USB: event seen, PMIC irq yes'
check "wake usb event: logs external power event" \
    file_has "$ROOT/folio/wake-check.txt" 'usb event: external power online 0 -> 1'
check "wake usb event: logs charging supporting change" \
    file_has "$ROOT/folio/wake-check.txt" 'usb change (supporting): charging'
check "wake usb event: logs PMIC wakeup_count supporting change" \
    file_has "$ROOT/folio/wake-check.txt" 'PMIC wakeup_count 0 -> 1'
check "wake usb event: logs USB wakeup_count supporting change" \
    file_has "$ROOT/folio/wake-check.txt" 'USB wakeup_count'
check "wake usb event: logs PMIC interrupt count separately" \
    file_has "$ROOT/folio/wake-check.txt" 'usb change (supporting): PMIC interrupt count (bd7181x) 20 -> 21'
check "wake usb event: logs USB interrupt count separately" \
    file_has "$ROOT/folio/wake-check.txt" 'usb change (supporting): USB interrupt count 5 -> 6'
check "wake usb event: logs PMIC irq rose" \
    file_has "$ROOT/folio/wake-check.txt" 'usb pmic irq: baseline=20 last=21 rose=yes'
check "wake usb event: ends early after success" \
    file_has "$ROOT/folio/wake-check.txt" 'usb stage end: early'
check "wake usb event: script modified no fake sysfs (only test edits)" \
    sysfs_equals "$WORK/sys.expected"

new_scenario wake-usb-pmic-irq-no
FOLIO_WAKE_CHECK_SECS=4; export FOLIO_WAKE_CHECK_SECS
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'usb baseline: external_power=' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    write_atomic "$SYS_ROOT/class/power_supply/ac/online" 1
    write_atomic "$SYS_ROOT/class/power_supply/bat/status" Charging
    sysfs_manifest > "$WORK/sys.expected"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake usb pmic irq no: exits 0" [ "$CODE" -eq 0 ]
check "wake usb pmic irq no: reports event seen with PMIC irq no" \
    out_has 'USB: event seen, PMIC irq no'
check "wake usb pmic irq no: logs PMIC irq did not rise" \
    file_has "$ROOT/folio/wake-check.txt" 'usb pmic irq: baseline=20 last=20 rose=no'
check "wake usb pmic irq no: script modified no fake sysfs (only test edits)" \
    sysfs_equals "$WORK/sys.expected"

new_scenario wake-usb-no-event
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake usb no event: exits 0" [ "$CODE" -eq 0 ]
check "wake usb no event: reports no event" out_has 'USB: no event'
check "wake usb no event: log has no event" \
    file_has "$ROOT/folio/wake-check.txt" 'usb result: no event'
check "wake usb no event: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-usb-rtc-irq-only
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'usb baseline: external_power=' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    set_interrupts 10 20 5 5
    sysfs_manifest > "$WORK/sys.expected"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake usb rtc irq only: exits 0" [ "$CODE" -eq 0 ]
check "wake usb rtc irq only: reports no event" out_has 'USB: no event'
check "wake usb rtc irq only: logs no usb event" \
    file_lacks "$ROOT/folio/wake-check.txt" 'usb event:'
check "wake usb rtc irq only: script modified no fake sysfs (only test edits)" \
    sysfs_equals "$WORK/sys.expected"

new_scenario wake-usb-pmic-irq-only
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'usb baseline: external_power=' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    set_interrupts 10 25 5 2
    sysfs_manifest > "$WORK/sys.expected"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake usb pmic irq only: exits 0" [ "$CODE" -eq 0 ]
check "wake usb pmic irq only: reports no event" out_has 'USB: no event'
check "wake usb pmic irq only: logs PMIC interrupt supporting change" \
    file_has "$ROOT/folio/wake-check.txt" 'usb change (supporting): PMIC interrupt count (bd7181x) 20 -> 25'
check "wake usb pmic irq only: logs no usb event" \
    file_lacks "$ROOT/folio/wake-check.txt" 'usb event:'
check "wake usb pmic irq only: script modified no fake sysfs (only test edits)" \
    sysfs_equals "$WORK/sys.expected"

new_scenario wake-usb-plugged-unplugged-only
write_atomic "$SYS_ROOT/class/power_supply/ac/online" 1
write_atomic "$SYS_ROOT/class/power_supply/bat/status" Charging
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'usb unplug wait start:' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    write_atomic "$SYS_ROOT/class/power_supply/ac/online" 0
    write_atomic "$SYS_ROOT/class/power_supply/bat/status" Discharging
    sysfs_manifest > "$WORK/sys.expected"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake plugged then unplugged: exits 0" [ "$CODE" -eq 0 ]
check "wake plugged then unplugged: asks unplug first" out_has 'power is plugged in'
check "wake plugged then unplugged: reports no event" out_has 'USB: no event'
check "wake plugged then unplugged: logs unplugged" \
    file_has "$ROOT/folio/wake-check.txt" 'usb unplugged:'
check "wake plugged then unplugged: baseline is absent" \
    file_has "$ROOT/folio/wake-check.txt" 'usb baseline: external_power=0'
check "wake plugged then unplugged: logs no usb event" \
    file_lacks "$ROOT/folio/wake-check.txt" 'usb event:'
check "wake plugged then unplugged: script modified no fake sysfs (only test edits)" \
    sysfs_equals "$WORK/sys.expected"

new_scenario wake-usb-plugged-unplug-replug
FOLIO_WAKE_CHECK_SECS=4; export FOLIO_WAKE_CHECK_SECS
write_atomic "$SYS_ROOT/class/power_supply/ac/online" 1
write_atomic "$SYS_ROOT/class/power_supply/bat/status" Charging
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'usb unplug wait start:' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    write_atomic "$SYS_ROOT/class/power_supply/ac/online" 0
    write_atomic "$SYS_ROOT/class/power_supply/bat/status" Discharging
    wait_for_log_text 'usb baseline: external_power=0' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    write_atomic "$SYS_ROOT/class/power_supply/ac/online" 1
    write_atomic "$SYS_ROOT/class/power_supply/bat/status" Charging
    set_interrupts 10 21 5 2
    sysfs_manifest > "$WORK/sys.expected"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake plugged unplugged replugged: exits 0" [ "$CODE" -eq 0 ]
check "wake plugged unplugged replugged: unplugged first" \
    file_has "$ROOT/folio/wake-check.txt" 'usb unplugged:'
check "wake plugged unplugged replugged: reports event seen with PMIC irq yes" \
    out_has 'USB: event seen, PMIC irq yes'
check "wake plugged unplugged replugged: logs external power 0 -> 1" \
    file_has "$ROOT/folio/wake-check.txt" 'usb event: external power online 0 -> 1'
check "wake plugged unplugged replugged: script modified no fake sysfs (only test edits)" \
    sysfs_equals "$WORK/sys.expected"

new_scenario wake-usb-never-unplugged
write_atomic "$SYS_ROOT/class/power_supply/ac/online" 1
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake usb never unplugged: exits 0" [ "$CODE" -eq 0 ]
check "wake usb never unplugged: reports not tested" \
    out_has 'USB: not tested (still plugged in)'
check "wake usb never unplugged: log notes still present" \
    file_has "$ROOT/folio/wake-check.txt" 'usb power still present after 2s'
check "wake usb never unplugged: not reported as no event" \
    out_lacks 'USB: no event'
check "wake usb never unplugged: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-computer
write_atomic "$SYS_ROOT/devices/virtual/android_usb/android0/state" CONFIGURED
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake computer: exits 0" [ "$CODE" -eq 0 ]
check "wake computer: reports stopped computer" out_has 'USB: stopped (computer)'
check "wake computer: not reported as no event" out_lacks 'USB: no event'
check "wake computer: log notes computer stop" \
    file_has "$ROOT/folio/wake-check.txt" 'computer USB connection seen'
check "wake computer: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-slow-lipc
: > "$EVENTS_DIR/slow_is_charging"
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake slow lipc: exits 0" [ "$CODE" -eq 0 ]
check "wake slow lipc: stage end bounded by time" \
    sh -c 'grep -qE "usb stage end: time limit \\(elapsed [0-9]+s, polls 4\\)" "$1"' _ "$ROOT/folio/wake-check.txt"
check "wake slow lipc: reports no event" out_has 'USB: no event'
check "wake slow lipc: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-missing-rtc
rm -rf "$SYS_ROOT/class/rtc/rtc0" "$SYS_ROOT/devices/platform/bd7181x-rtc.0" \
    "$SYS_ROOT/class/rtc/rtc1" "$SYS_ROOT/devices/platform/20cc034.snvs-rtc-lp"
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake missing rtc: exits 0" [ "$CODE" -eq 0 ]
check "wake missing rtc: reports TIMER: missing" out_has 'TIMER: missing'
check "wake missing rtc: log notes no wakealarm node" \
    file_has "$ROOT/folio/wake-check.txt" 'no /class/rtc/rtc*/wakealarm node'
check "wake missing rtc: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-keep-awake-fail
echo 0 > "$READBACK"
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake keep-awake fail: exits non-zero" [ "$CODE" -ne 0 ]
check "wake keep-awake fail: stops clearly" \
    out_has 'WAKE CHECK STOPPED: keep-awake not confirmed (read: 0)'
check "wake keep-awake fail: never reaches final screen" out_lacks 'WAKE CHECK DONE'
check "wake keep-awake fail: writes no log" [ ! -e "$ROOT/folio/wake-check.txt" ]
check "wake keep-awake fail: never stops the UI" log_lacks '^stop'
check "wake keep-awake fail: never starts the UI" log_lacks '^start'
check "wake keep-awake fail: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-keep-awake-lost
: > "$EVENTS_DIR/lipc_set_updates_readback"
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'magnet baseline:' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    write_atomic "$READBACK" 0
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake keep-awake lost: exits 0" [ "$CODE" -eq 0 ]
check "wake keep-awake lost: re-asserts and records it" \
    file_has "$ROOT/folio/wake-check.txt" 'KEEP-AWAKE lost (read: 0); re-asserted, read: 1'
check "wake keep-awake lost: sets keep-awake again" \
    [ "$(grep -c '^lipc-set-prop .*preventScreenSaver 1$' "$CALL_LOG")" -ge 2 ]
check "wake keep-awake lost: final KEEP-AWAKE: 1" out_has 'KEEP-AWAKE: 1'
check "wake keep-awake lost: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-folio-running
: > "$EVENTS_DIR/folio_running"
sysfs_manifest > "$WORK/sys.before"
run_script folio-wake-check.sh
check "wake folio running: refuses non-zero" [ "$CODE" -ne 0 ]
check "wake folio running: says Folio is running" out_has 'Folio is running'
check "wake folio running: never reaches final screen" out_lacks 'WAKE CHECK DONE'
check "wake folio running: makes no lipc call" log_lacks '^lipc-'
check "wake folio running: never stops the UI" log_lacks '^stop'
check "wake folio running: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

new_scenario wake-usb-gone-midway
sysfs_manifest > "$WORK/sys.before"
(
    wait_for_log_text 'magnet baseline:' "$FOLIO_TMP/folio-wake-check.txt" 400 || exit 1
    /bin/sleep 0.05
    rm -rf "$FOLIO_ROOT"
) &
wake_helper=$!
run_script folio-wake-check.sh
wait "$wake_helper" 2>/dev/null || :
check "wake /mnt/us gone: exits 0" [ "$CODE" -eq 0 ]
check "wake /mnt/us gone: reaches final screen" out_has 'WAKE CHECK DONE'
check "wake /mnt/us gone: keeps log buffered in tmp" \
    file_has "$FOLIO_TMP/folio-wake-check.txt" 'WAKE CHECK DONE'
check "wake /mnt/us gone: copies nothing to the missing root" \
    [ ! -e "$ROOT/folio/wake-check.txt" ]
check "wake /mnt/us gone: script modified no fake sysfs" \
    sysfs_equals "$WORK/sys.before"

# ===== folio-sleep-test.sh =====
new_scenario sleep-refuse-folio
: > "$EVENTS_DIR/folio_running"
run_script folio-sleep-test.sh
check "sleep refuse folio: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse folio: message" out_has 'SLEEP TEST STOPPED: Folio is running'
check "sleep refuse folio: no suspend write" power_state_not_mem
check "sleep refuse folio: no note" note_absent
check "sleep refuse folio: no alarm" alarm_empty
check "sleep refuse folio: never stops/starts the UI" log_lacks '^(start|stop) '

new_scenario sleep-refuse-keep-awake
echo 0 > "$READBACK"
run_script folio-sleep-test.sh
check "sleep refuse keep-awake: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse keep-awake: message" out_has 'keep-awake not confirmed'
check "sleep refuse keep-awake: no suspend write" power_state_not_mem
check "sleep refuse keep-awake: no note" note_absent
check "sleep refuse keep-awake: no alarm" alarm_empty

new_scenario sleep-refuse-charger
set_charger_present
run_script folio-sleep-test.sh
check "sleep refuse charger: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse charger: message" out_has 'external power present'
check "sleep refuse charger: no suspend write" power_state_not_mem
check "sleep refuse charger: no note" note_absent
check "sleep refuse charger: no alarm" alarm_empty

new_scenario sleep-refuse-battery
echo 15 > "$EVENTS_DIR/batt_level"
run_script folio-sleep-test.sh
check "sleep refuse battery: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse battery: message" out_has 'battery 15% (need 20% or more)'
check "sleep refuse battery: no suspend write" power_state_not_mem
check "sleep refuse battery: no note" note_absent
check "sleep refuse battery: no alarm" alarm_empty

new_scenario sleep-refuse-state
printf 'freeze standby\n' > "$SYS_ROOT/power/state"
run_script folio-sleep-test.sh
check "sleep refuse state: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse state: message" out_has 'power state does not list mem'
check "sleep refuse state: no suspend write" power_state_not_mem
check "sleep refuse state: no note" note_absent
check "sleep refuse state: no alarm" alarm_empty

new_scenario sleep-refuse-pmic
printf 'disabled\n' > "$SYS_ROOT/devices/platform/i2c-0/0-004b/power/wakeup"
run_script folio-sleep-test.sh
check "sleep refuse pmic: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse pmic: message" out_has 'PMIC wakeup is not enabled'
check "sleep refuse pmic: no suspend write" power_state_not_mem
check "sleep refuse pmic: no note" note_absent
check "sleep refuse pmic: no alarm" alarm_empty

new_scenario sleep-refuse-rtc-missing
rm -rf "$SYS_ROOT/class/rtc/rtc1"
run_script folio-sleep-test.sh
check "sleep refuse rtc missing: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse rtc missing: message" out_has 'no snvs RTC found'
check "sleep refuse rtc missing: no suspend write" power_state_not_mem
check "sleep refuse rtc missing: no note" note_absent
check "sleep refuse rtc missing: no alarm" alarm_empty

new_scenario sleep-refuse-rtc-wakeup
printf 'disabled\n' > "$SYS_ROOT/devices/platform/20cc034.snvs-rtc-lp/power/wakeup"
run_script folio-sleep-test.sh
check "sleep refuse rtc wakeup: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse rtc wakeup: message" out_has 'snvs RTC wakeup is not enabled'
check "sleep refuse rtc wakeup: no suspend write" power_state_not_mem
check "sleep refuse rtc wakeup: no note" note_absent
check "sleep refuse rtc wakeup: no alarm" alarm_empty

new_scenario sleep-refuse-rtc-stuck
: > "$EVENTS_DIR/stuck_rtc1"
run_script folio-sleep-test.sh
check "sleep refuse snvs stuck: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse snvs stuck: message" out_has 'snvs RTC since_epoch did not advance'
check "sleep refuse snvs stuck: no suspend write" power_state_not_mem
check "sleep refuse snvs stuck: no note" note_absent
check "sleep refuse snvs stuck: no alarm" alarm_empty

new_scenario sleep-refuse-pmic-rtc-stuck
: > "$EVENTS_DIR/stuck_rtc0"
run_script folio-sleep-test.sh
check "sleep refuse bd rtc stuck: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse bd rtc stuck: message" out_has 'bd7181x-rtc since_epoch did not advance'
check "sleep refuse bd rtc stuck: no suspend write" power_state_not_mem
check "sleep refuse bd rtc stuck: no note" note_absent
check "sleep refuse bd rtc stuck: no alarm" alarm_empty

new_scenario sleep-refuse-pmic-rtc-missing
rm -rf "$SYS_ROOT/class/rtc/rtc0" "$SYS_ROOT/devices/platform/bd7181x-rtc.0"
run_script folio-sleep-test.sh
check "sleep refuse bd rtc missing: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep refuse bd rtc missing: message" out_has 'no bd7181x-rtc RTC found'
check "sleep refuse bd rtc missing: no suspend write" power_state_not_mem
check "sleep refuse bd rtc missing: no note" note_absent
check "sleep refuse bd rtc missing: no alarm" alarm_empty

new_scenario sleep-alarm-empty
rm -f "$SYS_ROOT/class/rtc/rtc1/wakealarm"
mkdir "$SYS_ROOT/class/rtc/rtc1/wakealarm"
run_script folio-sleep-test.sh
check "sleep snvs alarm empty: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep snvs alarm empty: names snvs" out_has 'snvs RTC alarm readback failed'
check "sleep snvs alarm empty: no suspend write" power_state_not_mem
check "sleep snvs alarm empty: no note" note_absent
check "sleep snvs alarm empty: bd7181x-rtc cleared" pmic_alarm_cleared

new_scenario sleep-alarm-wrong
rm -f "$SYS_ROOT/class/rtc/rtc1/wakealarm"
printf '12345\n' > "$SYS_ROOT/class/rtc/rtc1/wakealarm"
chmod 444 "$SYS_ROOT/class/rtc/rtc1/wakealarm"
run_script folio-sleep-test.sh
check "sleep snvs alarm wrong: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep snvs alarm wrong: names snvs" out_has 'snvs RTC alarm readback failed'
check "sleep snvs alarm wrong: no suspend write" power_state_not_mem
check "sleep snvs alarm wrong: no note" note_absent
check "sleep snvs alarm wrong: bd7181x-rtc cleared" pmic_alarm_cleared

new_scenario sleep-pmic-alarm-empty
rm -f "$SYS_ROOT/class/rtc/rtc0/wakealarm"
mkdir "$SYS_ROOT/class/rtc/rtc0/wakealarm"
run_script folio-sleep-test.sh
check "sleep bd alarm empty: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep bd alarm empty: names bd7181x-rtc" out_has 'bd7181x-rtc alarm readback failed'
check "sleep bd alarm empty: no suspend write" power_state_not_mem
check "sleep bd alarm empty: no note" note_absent
check "sleep bd alarm empty: snvs cleared" snvs_alarm_cleared

new_scenario sleep-pmic-alarm-wrong
rm -f "$SYS_ROOT/class/rtc/rtc0/wakealarm"
printf '12345\n' > "$SYS_ROOT/class/rtc/rtc0/wakealarm"
chmod 444 "$SYS_ROOT/class/rtc/rtc0/wakealarm"
run_script folio-sleep-test.sh
check "sleep bd alarm wrong: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep bd alarm wrong: names bd7181x-rtc" out_has 'bd7181x-rtc alarm readback failed'
check "sleep bd alarm wrong: no suspend write" power_state_not_mem
check "sleep bd alarm wrong: no note" note_absent
check "sleep bd alarm wrong: snvs cleared" snvs_alarm_cleared

new_scenario sleep-suspend-error
chmod 444 "$SYS_ROOT/power/state"
run_script folio-sleep-test.sh
check "sleep suspend error: exits 0" [ "$CODE" -eq 0 ]
check "sleep suspend error: did not sleep" out_has 'did not sleep'
check "sleep suspend error: final WOKE BY" out_has 'WOKE BY: did not sleep'
check "sleep suspend error: SLEPT 0 s" out_has 'SLEPT: 0 s'
check "sleep suspend error: KEEP-AWAKE 1" out_has 'KEEP-AWAKE: 1'
check "sleep suspend error: state unwritten" power_state_not_mem
check "sleep suspend error: no note" note_absent
check "sleep suspend error: alarm cleared" alarm_cleared
check "sleep suspend error: log notes failure" sleep_log_has 'did not sleep'

new_scenario sleep-wake-usb
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 30 usb
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep usb: exits 0" [ "$CODE" -eq 0 ]
check "sleep usb: final screen" out_has 'SLEEP TEST DONE'
check "sleep usb: pre-sleep text airplane mode" out_has 'Airplane mode on first'
check "sleep usb: pre-sleep text wall charger not computer" out_has 'WALL charger, not a computer'
check "sleep usb: pre-sleep text 6 minutes unplug 10 s" out_has 'after 6 minutes, unplug it for 10 s and plug it in again'
check "sleep usb: SLEPT 30 s" out_has 'SLEPT: 30 s'
check "sleep usb: WOKE BY USB" out_has 'WOKE BY: USB'
check "sleep usb: KEEP-AWAKE 1" out_has 'KEEP-AWAKE: 1'
check "sleep usb: log path line" out_has "Log: $ROOT/folio/sleep-test.txt"
check "sleep usb: pass note written" note_present
check "sleep usb: note format" sh -c 'grep -q "^v1 usb 30 $(uname -r) [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$" "$1"' _ "$ROOT/folio/state/charger-wake-ok"
check "sleep usb: shared charger-wake fixture has valid note shape" \
    note_shape_ok "$REPO/crates/folio-app/tests/fixtures/charger-wake-ok.note" -

check "sleep usb: script note matches shared charger-wake fixture shape" \
    note_shape_ok "$ROOT/folio/state/charger-wake-ok" "$(uname -r)"
check "sleep usb: no temp note left" sh -c '! ls "$1"/charger-wake-ok.tmp.* >/dev/null 2>&1' _ "$ROOT/folio/state"
check "sleep usb: suspend write happened" power_state_is_mem
check "sleep usb: both alarms cleared" alarm_cleared
check "sleep usb: both alarms armed" sh -c '
    a=$(cat "$1"); s=$(cat "$2"); [ "$a" -eq "$((s + 300))" ]' _ \
    "$EVENTS_DIR/armed-snvs" "$EVENTS_DIR/armed-snvs-since"
check "sleep usb: bd7181x-rtc alarm armed on its own clock" sh -c '
    a=$(cat "$1"); s=$(cat "$2"); [ "$a" -eq "$((s + 330))" ]' _ \
    "$EVENTS_DIR/armed-pmic" "$EVENTS_DIR/armed-pmic-since"
check "sleep usb: log last line on device" [ -f "$ROOT/folio/sleep-test.txt" ]
check "sleep usb: log RTC elapsed" sleep_log_has 'RTC elapsed: 30s'
check "sleep usb: log PMIC irq before/after" sleep_log_has 'PMIC interrupt count \(bd7181x\): before=20 at_resume=22 after_settle=22 rose_early=1 rose_after=1'
check "sleep usb: log PMIC power irq before/after" sleep_log_has 'PMIC power interrupt count \(bd7181x-power\): before=0 at_resume=4 after_settle=4'
check "sleep usb: log first resume reads" sleep_log_has 'first reads after resume: pmic_irq\(bd7181x\)=22 pmic_power_irq\(bd7181x-power\)=4 ext_power=1'
check "sleep usb: log snvs rtc irq before/after" sleep_log_has 'RTC interrupt count \(rtc alarm\): 0 -> 0 rose=0'
check "sleep usb: log bd7181x-rtc irq before/after" sleep_log_has 'RTC interrupt count \(bd7181x-rtc\): 2 -> 2 rose=0'
check "sleep usb: log no alarm fired" sleep_log_has 'alarm fired: snvs=no bd7181x-rtc=no'
check "sleep usb: log both alarms armed" sleep_log_has 'snvs RTC alarm armed and verified'
check "sleep usb: log bd alarm armed" sleep_log_has 'bd7181x-rtc alarm armed and verified'
check "sleep usb: log bd wakeup disabled (not required)" sleep_log_has 'bd7181x-rtc wakeup \(not required.*\): disabled'
check "sleep usb: log charger state" sleep_log_has 'charger state: external_power_resume=1 external_power_after_settle=1'
check "sleep usb: log wakeup_sources" sleep_log_has 'wakeup_sources:'
check "sleep usb: log battery before/after" sleep_log_has 'battery after:.*\(before lipc=87 capacity=80\)'
check "sleep usb: only keep-awake set-prop" \
    sh -c '! grep "^lipc-set-prop " "$1" | grep -v "preventScreenSaver 1$" | grep -q .' _ "$CALL_LOG"
check "sleep usb: never stops/starts the UI" log_lacks '^(start|stop) lab126_gui'

new_scenario sleep-usb-snvs-unreadable
sleep_resume_helper 30 usb-snvs-unreadable
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep snvs unreadable: exits 0" [ "$CODE" -eq 0 ]
check "sleep snvs unreadable: finishes" out_has 'SLEEP TEST DONE'
check "sleep snvs unreadable: fallback elapsed logged" sleep_log_has 'RTC elapsed:'
check "sleep snvs unreadable: alarms cleared" alarm_cleared
check "sleep snvs unreadable: KEEP-AWAKE 1" out_has 'KEEP-AWAKE: 1'
check "sleep snvs unreadable: no note" note_absent


new_scenario sleep-wake-usb-online-late
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 30 usb-online-late
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep usb late online: exits 0" [ "$CODE" -eq 0 ]
check "sleep usb late online: WOKE BY USB" out_has 'WOKE BY: USB'
check "sleep usb late online: pass note written" note_present
check "sleep usb late online: first read PMIC rose ext absent" sleep_log_has 'first reads after resume: pmic_irq\(bd7181x\)=22 .*ext_power=0'
check "sleep usb late online: charger after settle" sleep_log_has 'charger state: external_power_resume=0 external_power_after_settle=1'
check "sleep usb late online: both alarms cleared" alarm_cleared

new_scenario sleep-wake-timer
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 300 timer
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep timer: exits 0" [ "$CODE" -eq 0 ]
check "sleep timer: SLEPT 300 s" out_has 'SLEPT: 300 s'
check "sleep timer: WOKE BY TIMER" out_has 'WOKE BY: TIMER'
check "sleep timer: no note" note_absent
check "sleep timer: suspend write happened" power_state_is_mem
check "sleep timer: both alarms cleared" alarm_cleared
check "sleep timer: log cause TIMER" sleep_log_has 'cause: TIMER'
check "sleep timer: snvs alarm fired" sleep_log_has 'alarm fired: snvs=yes bd7181x-rtc=no'
check "sleep timer: log snvs rtc irq 0 -> 1" sleep_log_has 'RTC interrupt count \(rtc alarm\): 0 -> 1 rose=1'
check "sleep timer: log bd rtc irq unchanged" sleep_log_has 'RTC interrupt count \(bd7181x-rtc\): 2 -> 2 rose=0'

new_scenario sleep-wake-timer-charger
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 300 timer-charger
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep timer+charger: exits 0" [ "$CODE" -eq 0 ]
check "sleep timer+charger: WOKE BY TIMER" out_has 'WOKE BY: TIMER'
check "sleep timer+charger: no note" note_absent
check "sleep timer+charger: log cause TIMER despite charger" sleep_log_has 'cause: TIMER'
check "sleep timer+charger: log charger present" sleep_log_has 'charger state: external_power_resume=1'
check "sleep timer+charger: bd7181x-rtc alarm fired" sleep_log_has 'alarm fired: snvs=no bd7181x-rtc=yes'
check "sleep timer+charger: log bd rtc irq 2 -> 3" sleep_log_has 'RTC interrupt count \(bd7181x-rtc\): 2 -> 3 rose=1'
check "sleep timer+charger: log PMIC rose too" sleep_log_has 'PMIC interrupt count \(bd7181x\): before=20 at_resume=22 after_settle=22 rose_early=1 rose_after=1'
check "sleep timer+charger: both alarms cleared" alarm_cleared

new_scenario sleep-wake-timer-bd
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 300 timer-bd
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep timer bd: exits 0" [ "$CODE" -eq 0 ]
check "sleep timer bd: WOKE BY TIMER" out_has 'WOKE BY: TIMER'
check "sleep timer bd: no note" note_absent
check "sleep timer bd: bd7181x-rtc alarm fired" sleep_log_has 'alarm fired: snvs=no bd7181x-rtc=yes'
check "sleep timer bd: log bd rtc irq 2 -> 3" sleep_log_has 'RTC interrupt count \(bd7181x-rtc\): 2 -> 3 rose=1'
check "sleep timer bd: log snvs rtc irq unchanged" sleep_log_has 'RTC interrupt count \(rtc alarm\): 0 -> 0 rose=0'
check "sleep timer bd: both alarms cleared" alarm_cleared

new_scenario sleep-wake-timer-both
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 300 timer-both
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep timer both: exits 0" [ "$CODE" -eq 0 ]
check "sleep timer both: WOKE BY TIMER" out_has 'WOKE BY: TIMER'
check "sleep timer both: no note" note_absent
check "sleep timer both: both alarms fired" sleep_log_has 'alarm fired: snvs=yes bd7181x-rtc=yes'
check "sleep timer both: both alarms cleared" alarm_cleared

new_scenario sleep-wake-unknown
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 100 unknown
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep unknown: exits 0" [ "$CODE" -eq 0 ]
check "sleep unknown: WOKE BY UNKNOWN" out_has 'WOKE BY: UNKNOWN'
check "sleep unknown: SLEPT 100 s" out_has 'SLEPT: 100 s'
check "sleep unknown: no note" note_absent
check "sleep unknown: alarm cleared" alarm_cleared
check "sleep unknown: log cause UNKNOWN" sleep_log_has 'cause: UNKNOWN'

new_scenario sleep-wake-unknown-pmic
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 100 unknown-pmic
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep unknown pmic: exits 0" [ "$CODE" -eq 0 ]
check "sleep unknown pmic: WOKE BY UNKNOWN (PMIC alone not USB)" out_has 'WOKE BY: UNKNOWN'
check "sleep unknown pmic: log PMIC rose" sleep_log_has 'PMIC interrupt count \(bd7181x\): before=20 at_resume=22 after_settle=22 rose_early=1 rose_after=1'
check "sleep unknown pmic: log cause UNKNOWN" sleep_log_has 'cause: UNKNOWN'
check "sleep unknown pmic: no note" note_absent
check "sleep unknown pmic: both alarms cleared" alarm_cleared

new_scenario sleep-wake-short
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 2 short
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep short: exits 0" [ "$CODE" -eq 0 ]
check "sleep short: did not really sleep" out_has 'did not really sleep'
check "sleep short: WOKE BY UNKNOWN" out_has 'WOKE BY: UNKNOWN'
check "sleep short: SLEPT 2 s" out_has 'SLEPT: 2 s'
check "sleep short: no note" note_absent
check "sleep short: log did not really sleep" sleep_log_has 'did not really sleep'

new_scenario sleep-keep-awake-lost
: > "$EVENTS_DIR/resume_keep_awake_0"
: > "$EVENTS_DIR/lipc_set_updates_readback"
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 30 usb
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep keep-awake lost: exits 0" [ "$CODE" -eq 0 ]
check "sleep keep-awake lost: WOKE BY USB" out_has 'WOKE BY: USB'
check "sleep keep-awake lost: no note" note_absent
check "sleep keep-awake lost: log lost" sleep_log_has 'KEEP-AWAKE lost after resume'
check "sleep keep-awake lost: log read 0" sleep_log_has 'keep-awake after resume: 0'
check "sleep keep-awake lost: final KEEP-AWAKE 1" out_has 'KEEP-AWAKE: 1'
check "sleep keep-awake lost: re-asserted" \
    [ "$(grep -c '^lipc-set-prop .*preventScreenSaver 1$' "$CALL_LOG")" -ge 2 ]

new_scenario sleep-term-between-arm-suspend
: > "$EVENTS_DIR/sleep_delay_batt_before_suspend"
"$TEST_SH" "$WORK/runner.sh" "$FAKE_BIN" "$SCRIPTLETS/folio-sleep-test.sh" \
    > "$WORK/out" 2>&1 &
spid=$!
check "sleep term: reached the pre-suspend pause" wait_for_file "$EVENTS_DIR/before_suspend_hit"
kill -TERM "$spid" 2>/dev/null
wait "$spid"
CODE=$?
OUT=$(cat "$WORK/out")
check "sleep term: exits 143" [ "$CODE" -eq 143 ]
check "sleep term: both alarms cleared by trap" alarm_cleared
check "sleep term: no suspend write" power_state_not_mem
check "sleep term: no note" note_absent
check "sleep term: never stops/starts the UI" log_lacks '^(start|stop) lab126_gui'

new_scenario sleep-refuse-charger-countdown
FOLIO_SLEEP_TEST_COUNTDOWN=3
: > "$EVENTS_DIR/sleep_slow_countdown"
(
    wait_for_log_text 'countdown: 3' "$FOLIO_TMP/folio-sleep-test.txt" 400 || exit 1
    printf '1\n' > "$SYS_ROOT/class/power_supply/ac/online"
) &
cdpid=$!
run_script folio-sleep-test.sh
wait "$cdpid" 2>/dev/null || :
check "sleep countdown charger: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep countdown charger: message" out_has 'external power appeared during countdown'
check "sleep countdown charger: no suspend write" power_state_not_mem
check "sleep countdown charger: no alarm" alarm_empty
check "sleep countdown charger: no note" note_absent
check "sleep countdown charger: never stops/starts the UI" log_lacks '^(start|stop) lab126_gui'

new_scenario sleep-refuse-charger-after-arm
cat > "$EVENTS_DIR/sync_hook" <<'EOF'
#!/bin/sh
printf '1\n' > "$SYS_ROOT/class/power_supply/ac/online"
printf '1\n' > "$SYS_ROOT/class/power_supply/bd7181x_ac/online"
printf '1\n' > "$SYS_ROOT/class/power_supply/imx6_usb_charger/online"
printf 'Charging\n' > "$SYS_ROOT/class/power_supply/bat/status"
EOF
run_script folio-sleep-test.sh
check "sleep after-arm charger: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep after-arm charger: message" out_has 'charger seen, unplug and try again'
check "sleep after-arm charger: no suspend write" power_state_not_mem
check "sleep after-arm charger: both alarms cleared" alarm_cleared
check "sleep after-arm charger: no note" note_absent

new_scenario sleep-refuse-pmic-prewrite
cat > "$EVENTS_DIR/sync_hook" <<'EOF'
#!/bin/sh
cat > "$PROC_ROOT/interrupts" <<'EIF'
            CPU0
 45:        10          0          0          0   heisenberg_hall
 51:         0          0          0   GIC  rtc alarm
 60:        21          0          0          0   bd7181x
 70:         5          0          0          0   usb-otg
 80:         2          0          0          0   bd7181x-rtc
 90:         0          0          0   bd7181x  bd7181x-power
EIF
EOF
run_script folio-sleep-test.sh
check "sleep pmic prewrite: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep pmic prewrite: message" out_has 'charger seen, unplug and try again'
check "sleep pmic prewrite: no suspend write" power_state_not_mem
check "sleep pmic prewrite: both alarms cleared" alarm_cleared
check "sleep pmic prewrite: no note" note_absent
check "sleep pmic prewrite: log shows changed count" sleep_log_has 'pre-write: 21 \(before countdown: 20\)'

new_scenario sleep-refuse-alarm-changed-final
cat > "$EVENTS_DIR/sync_hook" <<'EOF'
#!/bin/sh
aw=$(cat "$SYS_ROOT/class/rtc/rtc1/wakealarm")
printf '%s\n' "$((aw + 50))" > "$SYS_ROOT/class/rtc/rtc1/wakealarm"
EOF
run_script folio-sleep-test.sh
check "sleep final alarm changed: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep final alarm changed: names snvs" out_has 'snvs RTC alarm final check failed'
check "sleep final alarm changed: no suspend write" power_state_not_mem
check "sleep final alarm changed: both alarms cleared" alarm_cleared
check "sleep final alarm changed: no note" note_absent

new_scenario sleep-refuse-alarm-close-final
cat > "$EVENTS_DIR/sync_hook" <<'EOF'
#!/bin/sh
aw=$(cat "$SYS_ROOT/class/rtc/rtc1/wakealarm")
printf '%s\n' "$((aw - 150))" > "$SYS_ROOT/class/rtc/rtc1/since_epoch"
EOF
run_script folio-sleep-test.sh
check "sleep final alarm close: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep final alarm close: names snvs" out_has 'snvs RTC alarm final check failed'
check "sleep final alarm close: no suspend write" power_state_not_mem
check "sleep final alarm close: both alarms cleared" alarm_cleared
check "sleep final alarm close: no note" note_absent

new_scenario sleep-refuse-readback-240
# Deterministic: the write hook rewrites since_epoch in the same
# instant the target lands, before the script's readback reads.
: > "$EVENTS_DIR/hook_rb240"
FOLIO_SLEEP_TEST_WRITE_HOOK=$FAKE_BIN/wakealarm-write
export FOLIO_SLEEP_TEST_WRITE_HOOK
run_script folio-sleep-test.sh
FOLIO_SLEEP_TEST_WRITE_HOOK=
export FOLIO_SLEEP_TEST_WRITE_HOOK
check "sleep readback 240: exits non-zero" [ "$CODE" -ne 0 ]
check "sleep readback 240: names snvs readback" out_has 'snvs RTC alarm readback failed'
check "sleep readback 240: log ahead 239" sleep_log_has 'snvs alarm readback:.*ahead=239'
check "sleep readback 240: no suspend write" power_state_not_mem
check "sleep readback 240: both alarms cleared" alarm_cleared
check "sleep readback 240: no note" note_absent

new_scenario sleep-ebusy-wakealarm
printf '12345\n' > "$SYS_ROOT/class/rtc/rtc1/wakealarm"
# Deterministic EBUSY: the write hook rejects a nonzero write while
# the preset 12345 is still inside, at the moment of the write. The
# script clears (0) first, so its set lands - no background poller.
FOLIO_SLEEP_TEST_WRITE_HOOK=$FAKE_BIN/wakealarm-write
export FOLIO_SLEEP_TEST_WRITE_HOOK
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 30 usb
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
FOLIO_SLEEP_TEST_WRITE_HOOK=
export FOLIO_SLEEP_TEST_WRITE_HOOK
check "sleep ebusy: exits 0" [ "$CODE" -eq 0 ]
check "sleep ebusy: WOKE BY USB" out_has 'WOKE BY: USB'
check "sleep ebusy: pass note written" note_present
check "sleep ebusy: clear was seen first" [ -f "$EVENTS_DIR/ebusy_cleared" ]
check "sleep ebusy: new value was not rejected" [ ! -f "$EVENTS_DIR/ebusy_rejected" ]
check "sleep ebusy: both alarms cleared" alarm_cleared

new_scenario sleep-wake-early-noncharger
: > "$EVENTS_DIR/sleep_slow_resume"
sleep_resume_helper 58 early-noncharger
run_script folio-sleep-test.sh
wait "$SLEEP_HELPER_PID" 2>/dev/null || :
check "sleep early noncharger: exits 0" [ "$CODE" -eq 0 ]
check "sleep early noncharger: SLEPT 58 s" out_has 'SLEPT: 58 s'
check "sleep early noncharger: WOKE BY UNKNOWN" out_has 'WOKE BY: UNKNOWN'
check "sleep early noncharger: no note" note_absent
check "sleep early noncharger: first read PMIC baseline" sleep_log_has 'first reads after resume: pmic_irq\(bd7181x\)=20 .*ext_power=0'
check "sleep early noncharger: log PMIC rose only later" sleep_log_has 'PMIC interrupt count \(bd7181x\): before=20 at_resume=20 after_settle=22 rose_early=0 rose_after=1'
check "sleep early noncharger: log charger late" sleep_log_has 'charger state: external_power_resume=0 external_power_after_settle=1'
check "sleep early noncharger: cause UNKNOWN" sleep_log_has 'cause: UNKNOWN'
check "sleep early noncharger: both alarms cleared" alarm_cleared

new_scenario sleep-old-note
mkdir -p "$ROOT/folio/state"
printf 'old note\n' > "$ROOT/folio/state/charger-wake-ok"
printf 'old tmp\n' > "$ROOT/folio/state/charger-wake-ok.tmp.999"
set_charger_present
run_script folio-sleep-test.sh
check "sleep old note: refused (charger present)" out_has 'SLEEP TEST STOPPED'
check "sleep old note: old note removed at start" note_absent
check "sleep old note: old temp removed at start" sh -c '! ls "$1"/charger-wake-ok.tmp.* >/dev/null 2>&1' _ "$ROOT/folio/state"

# ===== global: preventScreenSaver is never set to 0 =====
no_ps0() {
    for f in "$CALL_DIR"/*.log; do
        if grep -q -E '^lipc-set-prop .*preventScreenSaver 0' "$f"; then
            return 1
        fi
    done
    return 0
}

# A fake that lost the PATH race would leave no line in any call log.
fakes_used() {
    grep -q -E '^sleep ' "$CALL_DIR"/*.log || return 1
    grep -q -E '^pidof folio' "$CALL_DIR"/*.log || return 1
    grep -q -E '^lipc-set-prop .*preventScreenSaver 1' "$CALL_DIR"/*.log || return 1
    grep -q -E '^stop lab126_gui' "$CALL_DIR"/*.log || return 1
    grep -q -E '^start lab126_gui' "$CALL_DIR"/*.log || return 1
    return 0
}

check "global: no scriptlet ever sets preventScreenSaver 0" no_ps0
check "global: fakes were actually used (call logs recorded them)" fakes_used

echo
echo "$pass passed, $fail failed"
if [ "$fail" -eq 0 ]; then
    exit 0
fi
exit 1
