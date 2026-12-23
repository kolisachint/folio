#!/bin/sh
# KUAL launcher for Folio. KUAL is not installed on this device
# (WinterBreak runs scriptlets), so this is kept only as a fallback.
# It runs the one real launcher, the "Folio" scriptlet, so the two cannot
# drift apart. Copy kindle/launchers/scriptlets/folio-launcher.sh to
# /mnt/us/documents/ first. POSIX sh only: the device runs busybox ash.

set -u

LAUNCHER=/mnt/us/documents/folio-launcher.sh

if [ ! -f "$LAUNCHER" ]; then
    mkdir -p /mnt/us/folio
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio-kual: missing $LAUNCHER, not starting" \
        >> /mnt/us/folio/log.txt
    exit 2
fi

exec /bin/sh "$LAUNCHER"
