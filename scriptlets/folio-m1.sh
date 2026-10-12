#!/bin/sh
# Name: Folio M1
# Author: Folio
# WinterBreak scriptlet for RUNBOOK Step 5 (display test).
# Copies the ARM binary from /mnt/us/folio/folio to /tmp and runs `folio m1`.
# Stops the Amazon UI first so Folio owns the screen, then restores it.
# Safe to tap: read-only except for /tmp/folio and /mnt/us/folio/log.txt.

set -u

PATH=/sbin:/usr/sbin:/bin:/usr/bin:$PATH; export PATH

LOG=/mnt/us/folio/log.txt
SRC=/mnt/us/folio/folio
TMP=/tmp/folio
SAFE=/mnt/us/folio/SAFE

mkdir -p /mnt/us/folio

log() {
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio-m1: $*" >> "$LOG"
}

# shellcheck disable=SC2329 # called by the EXIT trap, not directly
restore_ui() {
    code=$?
    trap - EXIT
    log "restoring UI: start lab126_gui"
    start lab126_gui >> "$LOG" 2>&1
    log "UI restored, exit code $code"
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

trap restore_ui EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

log "stopping UI"
stop lab126_gui >> "$LOG" 2>&1
sleep 2

log "copying binary to /tmp"
cp "$SRC" "$TMP"
chmod +x "$TMP"

log "running folio m1"
"$TMP" m1 >> "$LOG" 2>&1
code=$?
log "folio m1 exited $code"
exit "$code"
