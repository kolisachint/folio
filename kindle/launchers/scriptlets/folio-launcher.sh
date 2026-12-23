#!/bin/sh
# Name: Folio
# Author: Folio
# WinterBreak scriptlet launcher (RUNBOOK Step 2.4, DESIGN S3).
# Stops the Amazon UI, runs $FOLIO_ROOT/folio/folio, then starts it again.
# POSIX sh only: the device runs busybox ash.
#
# The power button is broken (AGENTS.md): a suspended device is lost until
# the battery drains. So keep-awake is confirmed before the UI is stopped,
# and re-asserted every 30 s while Folio runs.

set -u
# A signal that arrives while a log write is in flight must not abort a
# critical command (stop/start lab126_gui, preventScreenSaver 1).
trap '' PIPE

# Overridable for the host test harness; the device uses /mnt/us.
FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}
FOLIO_TMP=${FOLIO_TMP:-/tmp}

# Make stop/start resolve on the device.
PATH=/sbin:/usr/sbin:/bin:/usr/bin:$PATH; export PATH

LOG=$FOLIO_ROOT/folio/log.txt
FOLIO=$FOLIO_ROOT/folio/folio
SAFE=$FOLIO_ROOT/folio/SAFE
POWERD=com.lab126.powerd
LOCK=${FOLIO_LOCK:-$FOLIO_TMP/folio-launch.lock}
LOCK_HELD=0
PROC_ROOT=${PROC_ROOT:-/proc}
RETRY_DELAYS=${FOLIO_RETRY_DELAYS:-"2 2 4 4 8 8 16 16"}
UI_START_BUDGET=${FOLIO_UI_START_BUDGET:-150}
KEEPER_PID=
FOLIO_PID=
REBOOT_CMD=${FOLIO_REBOOT_CMD:-reboot}

# Create the folder before any redirect into it.
mkdir -p "$FOLIO_ROOT/folio"

log() {
    # Best effort: a log write must never abort the script or skip a command.
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio: $*" >> "$LOG" 2>/dev/null || :
}

# brun SECS cmd [args]: run a command with a hard time limit.
# Returns the command's exit status, or 124 when it timed out.
# Uses timeout when it works (busybox: "timeout SECS", old "timeout -t SECS",
# with -k 2 when supported), else runs the command in the background and
# enforces the limit with TERM, a 1 s grace, then KILL.
brun() {
    br_secs=$1
    shift
    if [ -z "${BR_PROBED:-}" ]; then
        BR_PROBED=1
        BR_TO=
        BR_KILL=
        if command -v timeout >/dev/null 2>&1; then
            if timeout 5 true >/dev/null 2>&1; then
                BR_TO=timeout
                if timeout -k 1 5 true >/dev/null 2>&1; then
                    BR_KILL=1
                fi
            elif timeout -t 5 true >/dev/null 2>&1; then
                BR_TO="timeout -t"
            fi
        fi
    fi
    if [ -n "$BR_TO" ]; then
        # BR_TO is two words in the old busybox form: unquoted on purpose.
        if [ -n "$BR_KILL" ]; then
            # shellcheck disable=SC2086
            $BR_TO -k 2 "$br_secs" "$@"
        else
            # shellcheck disable=SC2086
            $BR_TO "$br_secs" "$@"
        fi
        br_rc=$?
        # GNU timeout: 124 on timeout, 137 when -k had to KILL.
        [ "$br_rc" -eq 137 ] && br_rc=124
        return "$br_rc"
    fi
    "$@" &
    br_pid=$!
    br_waited=0
    while [ "$br_waited" -lt "$br_secs" ]; do
        kill -0 "$br_pid" 2>/dev/null || break
        sleep 1
        br_waited=$((br_waited + 1))
    done
    if kill -0 "$br_pid" 2>/dev/null; then
        kill "$br_pid" 2>/dev/null
        sleep 1
        kill -9 "$br_pid" 2>/dev/null
        wait "$br_pid" 2>/dev/null
        return 124
    fi
    br_rc=0
    wait "$br_pid" || br_rc=$?
    return "$br_rc"
}

# shellcheck disable=SC2329 # called by the EXIT trap, not directly
restore_ui() {
    # Runs on every exit path: normal exit, Folio's exit code, or a signal
    # to this script. Signals call exit first, so this trap runs with the
    # signal's exit code (129, 130, 143).
    code=$?
    # A signal must not abort the restore loop: the UI being down with Folio
    # gone leaves the device unreachable (AGENTS.md).
    trap '' HUP INT TERM
    trap - EXIT
    # Stop the keep-awake guardian first, so it cannot outlive the UI restore.
    if [ -n "$KEEPER_PID" ]; then
        kill "$KEEPER_PID" 2>/dev/null
        kw=0
        while [ "$kw" -lt 2 ] && kill -0 "$KEEPER_PID" 2>/dev/null; do
            sleep 1
            kw=$((kw + 1))
        done
        kill -9 "$KEEPER_PID" 2>/dev/null
        wait "$KEEPER_PID" 2>/dev/null
        KEEPER_PID=
    fi
    # AGENTS.md: the power button is broken, so the stock UI must never
    # auto-suspend. Set preventScreenSaver 1 before it starts. A failure or
    # timeout here is logged and ignored: start lab126_gui must still run.
    brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 \
        || log "preventScreenSaver 1 failed (ignored)"
    log "restoring UI: start lab126_gui"
    start_ui
    rc=$?
    if [ "$rc" -eq 0 ]; then
        log "UI restored, exit code $code"
        echo "Folio stopped (exit $code): UI restored"
    else
        log "UI RESTORE FAILED (start lab126_gui rc=$rc), exit code $code"
        echo "UI RESTORE FAILED (start lab126_gui rc=$rc)"
        # (verify) eips draws two lines of text on the device screen.
        if command -v eips >/dev/null 2>&1; then
            brun 5 eips 1 1 "UI RESTORE FAILED - see RUNBOOK 7.5" >/dev/null 2>&1 || :
        fi
        reboot_if_ui_down
    fi
    release_lock
    exit "$code"
}

# Single-instance lock, shared with folio-m1.sh. mkdir is atomic on tmpfs.
# A live pid whose command line mentions folio holds it; anything else is
# stale and is stolen once.
release_lock() {
    if [ "$LOCK_HELD" = 1 ]; then
        if [ "$(cat "$LOCK/pid" 2>/dev/null | tr -d '[:space:]')" = "$$" ]; then
            rm -rf "$LOCK" 2>/dev/null || :
        fi
        LOCK_HELD=0
    fi
}

lock_pid() { cat "$LOCK/pid" 2>/dev/null | tr -d '[:space:]'; }

pid_is_folio() { # pid_is_folio <pid>: alive and its cmdline mentions folio
    lp_pid=$1
    kill -0 "$lp_pid" 2>/dev/null || return 1
    lp_cmd=$(tr '\000' ' ' < "$PROC_ROOT/$lp_pid/cmdline" 2>/dev/null)
    case "$lp_cmd" in
        *folio*) return 0 ;;
    esac
    return 1
}

acquire_lock() {
    if mkdir "$LOCK" 2>/dev/null; then
        echo $$ > "$LOCK/pid" 2>/dev/null || :
        LOCK_HELD=1
        return 0
    fi
    holder=$(lock_pid)
    lp_try=0
    # An empty pid can be the instant between mkdir and writing the pid file:
    # re-read a few times before calling it stale.
    while [ -z "$holder" ] && [ "$lp_try" -lt 3 ]; do
        sleep 1
        lp_try=$((lp_try + 1))
        holder=$(lock_pid)
    done
    case "$holder" in
        ''|*[!0-9]*) holder= ;;
    esac
    if [ -n "$holder" ] && pid_is_folio "$holder"; then
        return 1
    fi
    # Stale: steal atomically, then re-check the pid we judged stale.
    lp_stale=$LOCK.stale.$$
    rm -rf "$lp_stale" 2>/dev/null || :
    if ! mv "$LOCK" "$lp_stale" 2>/dev/null; then
        return 1
    fi
    holder2=$(cat "$lp_stale/pid" 2>/dev/null | tr -d '[:space:]')
    case "$holder2" in
        ''|*[!0-9]*) holder2= ;;
    esac
    if [ "$holder2" != "$holder" ]; then
        # Someone retook it between our read and the steal: put it back.
        mv "$lp_stale" "$LOCK" 2>/dev/null || rm -rf "$lp_stale" 2>/dev/null || :
        return 1
    fi
    rm -rf "$lp_stale" 2>/dev/null || :
    if mkdir "$LOCK" 2>/dev/null; then
        echo $$ > "$LOCK/pid" 2>/dev/null || :
        LOCK_HELD=1
        return 0
    fi
    return 1
}

# elf_is_hard_float <file>: true when the ELF e_flags (offset 36, 4 bytes
# little-endian) has the hard-float bit 0x400 (bit 2 of byte 37). A header
# that cannot be read or is shorter than 40 bytes is treated as hard-float,
# so the CPU gate applies. Uses od/hexdump/awk, the tools the ELF header
# check uses.
elf_is_hard_float() {
    ehf_file=$1
    ehf_hdr=
    if command -v od >/dev/null 2>&1; then
        if ehf_hdr=$(od -An -tx1 -N 40 "$ehf_file" 2>/dev/null); then :; else ehf_hdr=; fi
    fi
    ehf_hdr=$(printf '%s' "$ehf_hdr" | tr -s ' \t\n' ' ')
    if [ -z "$ehf_hdr" ] && command -v hexdump >/dev/null 2>&1; then
        if ehf_hdr=$(hexdump -v -e '1/1 "%02x "' -n 40 "$ehf_file" 2>/dev/null); then :; else ehf_hdr=; fi
        ehf_hdr=$(printf '%s' "$ehf_hdr" | tr -s ' \t\n' ' ')
    fi
    ehf_byte=
    if [ -n "$ehf_hdr" ]; then
        ehf_byte=$(printf '%s\n' "$ehf_hdr" | awk '{ if (NF >= 40) print $38 }')
    fi
    if [ -z "$ehf_byte" ]; then
        return 0
    fi
    case "$ehf_byte" in
        *[4567cdefABCDEF]) return 0 ;;
    esac
    return 1
}

# Features the hard-float Cortex-A9 binary needs in /proc/cpuinfo. The
# release binary uses VFPv3 scalar instructions (no NEON) and uses the high
# double registers d16-d31 (s32-s63), so it needs vfpv3 and 32 D registers:
# neon or vfpd32. Disassembly of the release binary: 23,377 instructions use
# d16-d31, 0 NEON instructions, 0 vcvtb/vcvtt half-precision conversions.
# Without these the binary would die with SIGILL.
# cpu_feature_problem: succeeds when the Features line of /proc/cpuinfo lists
# everything required; otherwise prints a reason and returns 1. An unreadable
# or missing cpuinfo fails closed. Parsed with a POSIX sh read loop (tabs,
# spaces and a last line without a newline), no awk character classes.
# PROC_ROOT is overridable for the host tests, like the other /proc reads.
cpu_feature_problem() {
    cfp_file=$PROC_ROOT/cpuinfo
    cfp_found=0
    cfp_vfpv3=0
    cfp_d32=0
    if [ -r "$cfp_file" ]; then
        while IFS= read -r cfp_line || [ -n "$cfp_line" ]; do
            cfp_key=${cfp_line%%:*}
            while :; do
                case "$cfp_key" in
                    *' '|*'	') cfp_key=${cfp_key%?} ;;
                    *) break ;;
                esac
            done
            [ "$cfp_key" = "Features" ] || continue
            cfp_rest=${cfp_line#*:}
            # shellcheck disable=SC2086 # default IFS splits tabs and spaces
            for cfp_word in $cfp_rest; do
                case "$cfp_word" in
                    vfpv3) cfp_vfpv3=1 ;;
                    neon|vfpd32) cfp_d32=1 ;;
                esac
            done
            cfp_found=1
            break
        done < "$cfp_file"
    fi
    if [ "$cfp_found" -ne 1 ]; then
        echo "cannot read CPU features from $cfp_file (need vfpv3 and neon or vfpd32)"
        return 1
    fi
    cfp_missing=
    if [ "$cfp_vfpv3" -ne 1 ]; then
        cfp_missing=vfpv3
    fi
    if [ "$cfp_d32" -ne 1 ]; then
        cfp_missing="${cfp_missing:+$cfp_missing and }neon or vfpd32"
    fi
    if [ -n "$cfp_missing" ]; then
        echo "CPU or kernel lacks $cfp_missing (need vfpv3 and neon or vfpd32; this build uses d16-d31)"
        return 1
    fi
    return 0
}

# Re-assert keep-awake every 30 s while Folio runs, and act as a watchdog: if
# this launcher is gone (e.g. SIGKILL), wait until Folio is gone for two
# consecutive checks, then make sure the UI is back. restore_ui kills it on
# the normal path.
guardian_restore() {
    gr_gone=0
    # pidof missing counts as "not running": better to try the restore.
    while [ "$gr_gone" -lt 2 ]; do
        if pidof folio >/dev/null 2>&1; then
            gr_gone=0
        else
            gr_gone=$((gr_gone + 1))
        fi
        [ "$gr_gone" -ge 2 ] || sleep 2
    done
    brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    if ! start_ui >/dev/null 2>&1; then
        reboot_if_ui_down
    fi
}

keep_awake_loop() {
    while :; do
        if ! kill -0 "$PARENT" 2>/dev/null; then
            guardian_restore
            exit 0
        fi
        sleep 30
        kill -0 "$PARENT" 2>/dev/null || continue
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    done
}

# ui_running: upstart status says lab126_gui start/running.
ui_running() {
    ur=$(brun 5 status lab126_gui 2>/dev/null)
    case "$ur" in
        *start/*) return 0 ;;
    esac
    return 1
}

# ui_stopped: upstart status says lab126_gui stop/waiting.
ui_stopped() {
    us=$(brun 5 status lab126_gui 2>/dev/null)
    case "$us" in
        *stop/*) return 0 ;;
    esac
    return 1
}

# After the UI is up, re-assert preventScreenSaver 1 at +10, +30, +60 and
# +120 s in a detached loop, each call bounded by brun 5, so the stock UI
# cannot reach its screensaver (AGENTS.md). Detached: exit never waits
# for it.
reassert_keep_awake() {
    (
        sleep 10
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
        sleep 20
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
        sleep 30
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
        sleep 60
        brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    ) >/dev/null 2>&1 &
}

# The UI is down and start_ui failed: reboot when upstart confirms it is not
# running. The boot returns to the stock UI (AGENTS.md: a reboot is not a
# suspend), so the device stays reachable.
reboot_if_ui_down() {
    if ui_running; then
        return 1
    fi
    log "UI restore failed; rebooting"
    sync
    brun 30 "$REBOOT_CMD" >/dev/null 2>&1 || log "reboot failed"
    return 0
}

# ui_start_left <start_epoch_or_empty> <spent_secs>: budget seconds left for
# start_ui. Uses the wall clock when date works, else the sleeps and limits
# already spent.
ui_start_left() {
    usl_left=$((UI_START_BUDGET - $2))
    if [ -n "$1" ]; then
        usl_now=$(date +%s 2>/dev/null)
        case "$usl_now" in
            ''|*[!0-9]*) ;;
            *) usl_left=$((UI_START_BUDGET - (usl_now - $1))) ;;
        esac
    fi
    if [ "$usl_left" -lt 0 ]; then
        usl_left=0
    fi
    echo "$usl_left"
}

# Start the stock UI with bounded attempts and a total budget of
# UI_START_BUDGET seconds (150 by default), so a wedged upstart reaches the
# reboot fallback in ~2.5 min instead of ~16 min (9 attempts x brun 90 plus
# backoff). First attempt brun 90, retries brun 30. Retry backoff is
# 2,2,4,4,8,8,16,16 s by default; FOLIO_RETRY_DELAYS and
# FOLIO_UI_START_BUDGET override them for the host tests.
# upstart `start` on an already-running job exits 1, so upstart status is
# read before each attempt and after every failure: "start/" is success
# (log "UI already running").
start_ui() {
    if ui_running; then
        log "UI already running"
        reassert_keep_awake
        return 0
    fi
    su_start=$(date +%s 2>/dev/null)
    case "$su_start" in
        ''|*[!0-9]*) su_start= ;;
    esac
    su_spent=0
    su_phase=0
    su_rc=1
    for su_delay in "" $RETRY_DELAYS; do
        if [ "$su_phase" -ne 0 ]; then
            su_left=$(ui_start_left "$su_start" "$su_spent")
            if [ "$su_left" -le 0 ]; then
                break
            fi
            if [ "$su_delay" -gt "$su_left" ]; then
                su_delay=$su_left
            fi
            sleep "$su_delay"
            su_spent=$((su_spent + su_delay))
            if ui_running; then
                log "UI already running"
                su_rc=0
                break
            fi
        fi
        su_left=$(ui_start_left "$su_start" "$su_spent")
        if [ "$su_left" -le 0 ]; then
            break
        fi
        if [ "$su_phase" -eq 0 ]; then
            su_limit=90
        else
            su_limit=30
        fi
        if [ "$su_limit" -gt "$su_left" ]; then
            su_limit=$su_left
        fi
        brun "$su_limit" start lab126_gui >/dev/null 2>&1
        su_rc=$?
        su_spent=$((su_spent + su_limit))
        su_phase=$((su_phase + 1))
        if [ "$su_rc" -ne 0 ] && ui_running; then
            log "UI already running"
            su_rc=0
        fi
        if [ "$su_rc" -eq 0 ]; then
            break
        fi
    done
    if [ "$su_rc" -eq 0 ]; then
        reassert_keep_awake
    fi
    return "$su_rc"
}

# Signal path: stop Folio first, then exit with 129/130/143 so the EXIT
# trap restores the UI. TERM, a 5 s poll, then KILL.
on_signal() {
    os_code=$1
    trap '' HUP INT TERM
    if [ -n "$FOLIO_PID" ]; then
        kill -TERM "$FOLIO_PID" 2>/dev/null
        os_wait=0
        while [ "$os_wait" -lt 5 ] && kill -0 "$FOLIO_PID" 2>/dev/null; do
            sleep 1
            os_wait=$((os_wait + 1))
        done
        kill -9 "$FOLIO_PID" 2>/dev/null
        wait "$FOLIO_PID" 2>/dev/null
        FOLIO_PID=
    fi
    exit "$os_code"
}

# Single-instance guard: do not stop the UI twice.
if command -v pidof >/dev/null 2>&1 && pidof folio >/dev/null 2>&1; then
    log "already running, not stopping the UI"
    exit 0
fi

# SAFE mode: leave the Amazon UI alone. The binary checks SAFE too.
if [ -e "$SAFE" ]; then
    log "SAFE file present, not stopping the UI"
    exit 0
fi

# Single instance: take the lock before the keep-awake gate. Failure exits 0
# without touching the UI.
if ! acquire_lock; then
    log "launch lock $LOCK held; not starting"
    echo "Folio is already starting/running"
    exit 0
fi

# Keep-awake gate, before the UI is stopped and before the traps are set.
# The read-back is what powerd actually holds, not what was asked for.
# (verify) lipc-get-prop preventScreenSaver prints the value on the device.
brun 5 lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
readback=$(brun 5 lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
if [ "$readback" != "1" ]; then
    log "keep-awake not confirmed (read: ${readback:-none}); not stopping the UI"
    echo "Folio NOT started: keep-awake not confirmed (read: ${readback:-none})"
    release_lock
    exit 3
fi
log "keep-awake confirmed (preventScreenSaver 1)"

# Battery gate: do not start Folio on a nearly empty battery (charge to 50%
# first, RUNBOOK Phase B). An unreadable level is logged and ignored.
bg_batt=$(brun 5 lipc-get-prop "$POWERD" battLevel 2>/dev/null | tr -d '[:space:]')
case "$bg_batt" in
    ''|*[!0-9]*)
        log "battery level unreadable (${bg_batt:-none}); continuing"
        ;;
    *)
        if [ "$bg_batt" -lt 20 ]; then
            log "battery ${bg_batt}% too low; not stopping the UI"
            echo "Folio NOT started: battery ${bg_batt}% (charge to 50% first)"
            release_lock
            exit 5
        fi
        ;;
esac

# CPU preflight: only a hard-float binary needs VFPv3 with d16-d31; the
# older soft-float binary runs on any ARM. Test the binary that will really
# run ($FOLIO). An unreadable or short header counts as hard-float.
if elf_is_hard_float "$FOLIO"; then
    cpu_problem=
    if ! cpu_problem=$(cpu_feature_problem); then
        log "cpu preflight failed: $cpu_problem"
        echo "Folio NOT started: $cpu_problem"
        release_lock
        exit 7
    fi
fi

# Preflight: the binary must exist and run. Checked before the UI is stopped,
# so a missing or broken binary leaves the stock UI up. --version prints
# "folio <ver> (<sha>, <date>)".
if [ ! -x "$FOLIO" ]; then
    log "binary missing or not executable: $FOLIO"
    echo "Folio NOT started: binary missing or cannot run"
    release_lock
    exit 4
fi
version=$(brun 10 "$FOLIO" --version 2>/dev/null)
vrc=$?
version=$(printf '%s\n' "$version" | head -n 1)
version_ok=0
if [ "$vrc" -eq 0 ]; then
    case "$version" in
        "folio "*) version_ok=1 ;;
    esac
fi
if [ "$version_ok" -ne 1 ]; then
    log "binary cannot run (--version rc=$vrc): $FOLIO"
    echo "Folio NOT started: binary missing or cannot run"
    release_lock
    exit 4
fi
log "binary ok: $version"

# Traps are set only after the guards above, so an early exit does not
# start the UI that was never stopped.
trap restore_ui EXIT
trap 'on_signal 129' HUP
trap 'on_signal 130' INT
trap 'on_signal 143' TERM

# Guardian: keep-awake and UI watchdog while Folio runs. Killed in
# restore_ui before it starts the UI, so they never both start it (starting an
# already-running job is harmless anyway).
# Note: setsid cannot run a shell function without duplicating its code, so the
# guardian is a plain background subshell. It survives a SIGKILL of this pid
# (it is reparented) but not a process-group kill. (verify)
PARENT=$$
keep_awake_loop >/dev/null 2>&1 &
KEEPER_PID=$!

log "starting"
# upstart `stop` can fail. Proceed only when upstart status confirms the UI is
# stopped (stop/); otherwise exit before Folio runs and let the EXIT trap
# restore the UI harmlessly.
if ! brun 30 stop lab126_gui >/dev/null 2>&1; then
    log "stop lab126_gui failed"
    if ! ui_stopped; then
        log "UI not stopped (status has no stop/); not starting Folio"
        echo "Folio NOT started: could not stop the UI"
        exit 6
    fi
fi
sleep 2

# stderr goes to tmpfs, never to $LOG: a failed open of a /mnt/us file
# must not decide whether the command runs. Its tail is logged after.
"$FOLIO" run >/dev/null 2>"$FOLIO_TMP/folio-stderr.txt" &
FOLIO_PID=$!
# A trapped signal interrupts wait; the loop waits again while Folio lives.
wait "$FOLIO_PID"
code=$?
while kill -0 "$FOLIO_PID" 2>/dev/null; do
    wait "$FOLIO_PID"
    code=$?
done
FOLIO_PID=
if [ -s "$FOLIO_TMP/folio-stderr.txt" ]; then
    tail -n 20 "$FOLIO_TMP/folio-stderr.txt" 2>/dev/null | while IFS= read -r l; do log "stderr: $l"; done
fi
log "folio exited $code"
# Exit with Folio's code. The EXIT trap then restores the UI and logs it.
exit "$code"
