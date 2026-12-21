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
KEEPER_PID=
FOLIO_PID=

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
            if timeout 1 true >/dev/null 2>&1; then
                BR_TO=timeout
                if timeout -k 1 1 true >/dev/null 2>&1; then
                    BR_KILL=1
                fi
            elif timeout -t 1 true >/dev/null 2>&1; then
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
    start_ui >/dev/null 2>&1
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

# Start the stock UI with bounded attempts and backoff (2,2,4,4,8,8,16,16 s
# by default, about 60 s). FOLIO_RETRY_DELAYS overrides it for the host tests.
# The UI being down with Folio not running leaves the device unreachable.
start_ui() {
    brun 30 start lab126_gui >/dev/null 2>&1
    su_rc=$?
    for su_delay in $RETRY_DELAYS; do
        [ "$su_rc" -eq 0 ] && break
        sleep "$su_delay"
        brun 30 start lab126_gui >/dev/null 2>&1
        su_rc=$?
    done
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
keep_awake_loop &
KEEPER_PID=$!

log "starting"
brun 30 stop lab126_gui >/dev/null 2>&1 || log "stop lab126_gui failed"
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
