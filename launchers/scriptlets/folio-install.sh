#!/bin/sh
# Name: Folio install
# Author: Folio
# WinterBreak scriptlet: install the Mac-built ARM binary.
#
# The Mac stages two files on the USB drive:
#   $FOLIO_ROOT/folio/folio.new         the new binary
#   $FOLIO_ROOT/folio/folio.new.sha256  `shasum -a 256 folio.new` output
# Then tap this scriptlet. It checks nothing is running, verifies the checksum,
# keeps the old binary as folio.prev and moves folio.new into place.
# POSIX sh only: the device runs busybox ash.

set -u

# Overridable for the host test harness; the device uses /mnt/us.
FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}

DIR=$FOLIO_ROOT/folio
NEW=$DIR/folio.new
SUM=$DIR/folio.new.sha256
DST=$DIR/folio
PREV=$DIR/folio.prev
LOG=$DIR/install.log

mkdir -p "$DIR"

log() {
    # Best effort: a log write must never abort the script or skip a command.
    echo "$(date '+%Y-%m-%d %H:%M:%S') folio-install: $*" >> "$LOG" 2>/dev/null || :
}

# The running binary must not be replaced under its own feet.
if command -v pidof >/dev/null 2>&1 && pidof folio >/dev/null 2>&1; then
    echo "INSTALL FAILED: folio is running - exit Folio first"
    log "refused: folio is running"
    exit 1
fi

if [ ! -f "$NEW" ]; then
    echo "No $NEW. On the Mac: cp target/armv7-unknown-linux-musleabi/release/folio $NEW"
    echo "Then: shasum -a 256 folio.new > folio.new.sha256  (both in $DIR)"
    log "missing $NEW"
    exit 1
fi

if [ ! -f "$SUM" ]; then
    echo "No $SUM. On the Mac: shasum -a 256 folio.new > folio.new.sha256"
    log "missing $SUM"
    exit 1
fi

# sha256sum prints "<hash>  <file>": keep the hash.
got=$(sha256sum "$NEW" | cut -d ' ' -f 1)
want=$(cut -d ' ' -f 1 < "$SUM")
if [ "$got" != "$want" ]; then
    echo "INSTALL FAILED: checksum mismatch"
    echo "  new:  $got"
    echo "  file: $want"
    log "checksum mismatch: new $got, file $want; old binary kept"
    exit 1
fi

# Keep one old binary for a rollback.
if [ -f "$DST" ]; then
    cp "$DST" "$PREV"
fi
mv "$NEW" "$DST"
chmod +x "$DST"
sync
echo "INSTALLED $got"
log "installed $got (previous kept as $PREV)"
