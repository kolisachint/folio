#!/bin/sh
# Name: Folio keep awake
# Author: Folio
# Tap before starting Folio: sets powerd's preventScreenSaver to 1 and reads
# it back. Shows the result big and plain, plus the battery level and powerd
# status. Appends one line to $FOLIO_ROOT/folio/keep-awake.log.
#
# It never stops or starts anything and never sets preventScreenSaver to 0:
# the power button is broken, so a suspended device is lost (AGENTS.md).
# POSIX sh only: the device runs busybox ash.

set -u

# Overridable for the host test harness; the device uses /mnt/us.
FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}

LOG=$FOLIO_ROOT/folio/keep-awake.log
POWERD=com.lab126.powerd

mkdir -p "$FOLIO_ROOT/folio"

# Ask for 1, then read back what powerd holds. (verify) on the device.
lipc-set-prop "$POWERD" preventScreenSaver 1 >/dev/null 2>&1
readback=$(lipc-get-prop "$POWERD" preventScreenSaver 2>/dev/null | tr -d '[:space:]')

if [ "$readback" = "1" ]; then
    line="KEEP-AWAKE OK: preventScreenSaver = 1"
else
    line="KEEP-AWAKE FAILED (read: ${readback:-none}) - do not start Folio"
fi
echo "$line"

# Informational only: a failure here is ignored and never changes the result.
batt=$(lipc-get-prop "$POWERD" battLevel 2>/dev/null)
status=$(lipc-get-prop "$POWERD" status 2>/dev/null)
echo "battLevel: ${batt:-unknown}"
echo "status: ${status:-unknown}"

# Best effort: a log write must never change the result or abort the script.
echo "$(date '+%Y-%m-%d %H:%M:%S') $line battLevel=${batt:-unknown} status=${status:-unknown}" >> "$LOG" 2>/dev/null || :
