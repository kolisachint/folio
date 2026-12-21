#!/bin/sh
# Name: Folio M1
# Author: Folio
# WinterBreak scriptlet for RUNBOOK Step 5 (display test).
# Copies the ARM binary from $FOLIO_ROOT/folio/folio to /tmp and runs `folio m1`.
# Stops the Amazon UI first so Folio owns the screen, then restores it.
# Safe to tap: read-only except for /tmp/folio and $FOLIO_ROOT/folio/log.txt.
#
# Keep-awake is confirmed before the UI is stopped and set again before it is
# started (AGENTS.md: the power button is broken, a suspend loses the device).

set -u

# Overridable for the host test harness; the device uses /mnt/us.
FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}

PATH=/sbin:/usr/sbin:/bin:/usr/bin:$PATH; export PATH

LOG=$FOLIO_ROOT/folio/log.txt
SRC=$FOLIO_ROOT/folio/folio
TMP=/tmp/folio
SAFE=$FOLIO_ROOT/folio/SAFE
POWERD=com.lab126.powerd

mkdir -p "$FOLIO_ROOT/folio"

log() {
    # Best effort: a log write must never abort the script or skip a command.
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio-m1: $*" >> "$LOG" 2>/dev/null || :
}

# shellcheck disable=SC2329 # called by the EXIT trap, not directly
restore_ui() {
    code=$?
    # A signal must not abort the restore loop: the UI being down with Folio
    # gone leaves the device unreachable (AGENTS.md).
    trap '' HUP INT TERM
    trap - EXIT
    # AGENTS.md: never let the stock UI auto-suspend. 1 before it starts.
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
        echo "Folio M1 stopped (exit $code): UI restored"
    else
        log "UI RESTORE FAILED (start lab126_gui rc=$rc), exit code $code"
        echo "UI RESTORE FAILED (start lab126_gui rc=$rc)"
    fi
    exit "$code"
}

if [ -e "$SAFE" ]; then
    log "SAFE file present, aborting"
    exit 0
fi

if [ ! -x "$SRC" ]; then
    log "binary missing or not executable: $SRC"
    exit 2
fi

# Keep-awake gate, before the UI is stopped and before the traps are set.
# (verify) lipc-get-prop preventScreenSaver prints the value on the device.
lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1 || :
readback=$(lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')
if [ "$readback" != "1" ]; then
    log "keep-awake not confirmed (read: ${readback:-none}); not stopping the UI"
    echo "Folio M1 NOT started: keep-awake not confirmed (read: ${readback:-none})"
    exit 3
fi
log "keep-awake confirmed (preventScreenSaver 1)"

# Preflight on the /tmp copy, before the UI is stopped: it must exist and run
# (--version prints "folio <ver> (<sha>, <date>)").
log "copying binary to /tmp"
if ! cp "$SRC" "$TMP" 2>/dev/null || ! chmod +x "$TMP" 2>/dev/null; then
    log "could not copy $SRC to $TMP"
    echo "Folio M1 NOT started: binary missing or cannot run"
    exit 4
fi
if [ ! -x "$TMP" ]; then
    log "copy not executable: $TMP"
    echo "Folio M1 NOT started: binary missing or cannot run"
    exit 4
fi
version=$("$TMP" --version 2>/dev/null)
vrc=$?
version=$(printf '%s\n' "$version" | head -n 1)
if [ "$vrc" -ne 0 ] || [ -z "$version" ]; then
    log "binary cannot run (--version rc=$vrc): $TMP"
    echo "Folio M1 NOT started: binary missing or cannot run"
    exit 4
fi
log "binary ok: $version"

trap restore_ui EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

log "stopping UI"
stop lab126_gui >/dev/null 2>&1 || log "stop lab126_gui failed"
sleep 2

log "running folio m1"
# stderr goes to tmpfs, never to $LOG: a failed open of a /mnt/us file
# must not decide whether the command runs. Its tail is logged after.
"$TMP" m1 >/dev/null 2>/tmp/folio-stderr.txt
code=$?
if [ -s /tmp/folio-stderr.txt ]; then
    tail -n 20 /tmp/folio-stderr.txt 2>/dev/null | while IFS= read -r l; do log "stderr: $l"; done
fi
log "folio m1 exited $code"
exit "$code"
