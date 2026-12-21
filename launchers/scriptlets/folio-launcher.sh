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

# Make stop/start resolve on the device.
PATH=/sbin:/usr/sbin:/bin:/usr/bin:$PATH; export PATH

LOG=$FOLIO_ROOT/folio/log.txt
FOLIO=$FOLIO_ROOT/folio/folio
SAFE=$FOLIO_ROOT/folio/SAFE
POWERD=com.lab126.powerd
LOCK_DIR=/tmp/folio-launch.lock
LOCK_HELD=0
KEEPER_PID=

# Create the folder before any redirect into it.
mkdir -p "$FOLIO_ROOT/folio"

log() {
    # Best effort: a log write must never abort the script or skip a command.
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio: $*" >> "$LOG" 2>/dev/null || :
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
        wait "$KEEPER_PID" 2>/dev/null
        KEEPER_PID=
    fi
    # AGENTS.md: the power button is broken, so the stock UI must never
    # auto-suspend. Set preventScreenSaver 1 before it starts. Ignore failure.
    lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 \
        || log "preventScreenSaver 1 failed (ignored)"
    log "restoring UI: start lab126_gui"
    # First attempt plus up to 3 retries, 2 s apart. The UI being down with
    # Folio not running leaves the device unreachable (AGENTS.md).
    attempt=0
    rc=1
    while [ "$attempt" -le 3 ]; do
        start lab126_gui >/dev/null 2>&1
        rc=$?
        if [ "$rc" -eq 0 ]; then
            break
        fi
        if [ "$attempt" -lt 3 ]; then
            sleep 2
        fi
        attempt=$((attempt + 1))
    done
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
# A live pid in the lock means another launch is starting/running; a dead pid
# is a stale lock from a killed run, removed and retaken once.
release_lock() {
    if [ "$LOCK_HELD" = 1 ]; then
        rm -rf "$LOCK_DIR" 2>/dev/null || :
        LOCK_HELD=0
    fi
}

acquire_lock() {
    if mkdir "$LOCK_DIR" 2>/dev/null; then
        echo $$ > "$LOCK_DIR/pid" 2>/dev/null || :
        LOCK_HELD=1
        return 0
    fi
    holder=
    if [ -f "$LOCK_DIR/pid" ]; then
        holder=$(cat "$LOCK_DIR/pid" 2>/dev/null | tr -d '[:space:]')
    fi
    case "$holder" in
        ''|*[!0-9]*) holder= ;;
    esac
    if [ -n "$holder" ] && kill -0 "$holder" 2>/dev/null; then
        log "lock $LOCK_DIR held by live pid $holder; not starting"
        echo "Folio is already starting/running"
        return 1
    fi
    log "stale lock in $LOCK_DIR (pid ${holder:-none}); removing"
    rm -rf "$LOCK_DIR" 2>/dev/null || :
    if mkdir "$LOCK_DIR" 2>/dev/null; then
        echo $$ > "$LOCK_DIR/pid" 2>/dev/null || :
        LOCK_HELD=1
        return 0
    fi
    log "could not take lock $LOCK_DIR after clearing stale lock"
    echo "Folio is already starting/running"
    return 1
}

# Re-assert keep-awake every 30 s while Folio runs. restore_ui kills it, and
# it also exits on its own when its parent launcher is gone, so it can never
# outlive the UI restore.
keep_awake_loop() {
    while :; do
        kill -0 "$PARENT" 2>/dev/null || exit 0
        sleep 30
        kill -0 "$PARENT" 2>/dev/null || exit 0
        lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
    done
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
    exit 0
fi

# Keep-awake gate, before the UI is stopped and before the traps are set.
# The read-back is what powerd actually holds, not what was asked for.
# (verify) lipc-get-prop preventScreenSaver prints the value on the device.
lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
readback=$(lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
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
version=$("$FOLIO" --version 2>/dev/null)
vrc=$?
version=$(printf '%s\n' "$version" | head -n 1)
if [ "$vrc" -ne 0 ] || [ -z "$version" ]; then
    log "binary cannot run (--version rc=$vrc): $FOLIO"
    echo "Folio NOT started: binary missing or cannot run"
    release_lock
    exit 4
fi
log "binary ok: $version"

# Traps are set only after the guards above, so an early exit does not
# start the UI that was never stopped.
trap restore_ui EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Guardian: re-assert keep-awake while Folio runs. Killed in restore_ui.
PARENT=$$
keep_awake_loop &
KEEPER_PID=$!

log "starting"
stop lab126_gui >/dev/null 2>&1 || log "stop lab126_gui failed"
sleep 2

# stderr goes to tmpfs, never to $LOG: a failed open of a /mnt/us file
# must not decide whether the command runs. Its tail is logged after.
"$FOLIO" run >/dev/null 2>/tmp/folio-stderr.txt
code=$?
if [ -s /tmp/folio-stderr.txt ]; then
    tail -n 20 /tmp/folio-stderr.txt 2>/dev/null | while IFS= read -r l; do log "stderr: $l"; done
fi
log "folio exited $code"
# Exit with Folio's code. The EXIT trap then restores the UI and logs it.
exit "$code"
