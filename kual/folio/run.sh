#!/bin/sh
# KUAL launcher for Folio (DESIGN §5 S3).
# Stops the Amazon UI, runs `folio run`, and always starts the UI again.
# Runs from /mnt/us/extensions/folio via the KUAL menu item "Folio".
# POSIX sh only: the device runs busybox ash.

set -u

# Make stop/start resolve on the device (location: verify).
PATH=/sbin:/usr/sbin:/bin:/usr/bin:$PATH; export PATH # (verify)

LOG=/mnt/us/folio/log.txt
FOLIO=/mnt/us/folio/folio
SAFE=/mnt/us/folio/SAFE

# Create the folder before any redirect into it.
mkdir -p /mnt/us/folio

log() {
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio-kual: $*" >> "$LOG"
}

# shellcheck disable=SC2329 # called by the EXIT trap, not directly
restore_ui() {
    # Runs on every exit path: normal exit, Folio's exit code, or a signal
    # to this script (see the traps below).
    code=$?
    trap - EXIT
    # AGENTS.md: the power button is broken, so the stock UI must never
    # auto-suspend. Set preventScreenSaver 1 before it starts. Ignore failure.
    lipc-set-prop com.lab126.powerd preventScreenSaver 1 >> "$LOG" 2>&1 \
        || log "preventScreenSaver 1 failed (ignored)"
    log "restoring UI: start lab126_gui (verify)"
    start lab126_gui >> "$LOG" 2>&1 # (verify)
    log "UI restored, exit code $code"
    exit "$code"
}

# Single-instance guard: do not stop the UI twice. (pidof availability: verify)
if command -v pidof >/dev/null 2>&1 && pidof folio >/dev/null 2>&1; then # (verify)
    log "already running, not stopping the UI"
    exit 0
fi

# SAFE mode: leave the Amazon UI alone. The binary checks SAFE too.
if [ -e "$SAFE" ]; then
    log "SAFE file present, not stopping the UI"
    exit 0
fi

# Traps are set only after the guards above, so an early exit does not
# start the UI that was never stopped.
# Signals: HUP, INT and TERM call exit, so the EXIT trap restores the UI
# (verify with RUNBOOK/README check V4). A SIGKILL cannot be trapped (see README).
trap restore_ui EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

log "starting"
stop lab126_gui >> "$LOG" 2>&1 # (verify)
sleep 2

"$FOLIO" run >> "$LOG" 2>&1
code=$?
# Exit with Folio's code. The EXIT trap then restores the UI and logs it.
exit "$code"
