#!/bin/sh
# Name: Folio install
# Author: Folio
# WinterBreak scriptlet: copy the Mac-built ARM binary from the USB drive.
# Put folio (no extension) in /mnt/us/folio/ on the Mac, then tap this scriptlet.
# Safe: only writes /mnt/us/folio/folio and /mnt/us/folio/install.log.

set -u

SRC=/mnt/us/folio/folio
DST=/mnt/us/folio/folio
LOG=/mnt/us/folio/install.log

mkdir -p /mnt/us/folio

log() {
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio-install: $*" >> "$LOG"
}

if [ ! -f "$SRC" ]; then
    log "missing $SRC — copy the ARM binary to /mnt/us/folio/folio on the Mac first"
    exit 1
fi

cp "$SRC" "$DST"
chmod +x "$DST"
log "installed $(ls -l "$DST")"
sync
