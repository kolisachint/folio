#!/bin/sh
# Name: Folio USB probe
# Author: Folio
# Read-only probe to fill the USB_STATE_PATH device fact
# (crates/folio-hal/src/device_facts.rs, docs/device/FACTS.md).
# Tap it twice: once unplugged, once plugged into the Mac with the drive
# mounted. Each run appends a labelled snapshot; compare the two snapshots
# to see which candidate state node flips DISCONNECTED -> CONFIGURED.
# Writes only to /mnt/us/folio/usb-probe.txt, or to /tmp/folio-usb-probe.txt
# when /mnt/us/folio is not writable (while the Mac has the drive mounted,
# /mnt/us may be unmounted on the device side (verify)); a pending /tmp
# snapshot is appended to usb-probe.txt on the next writable run.
# Never writes sysfs, lipc properties, or the USB gadget, and never mounts
# debugfs (/sys/kernel/debug is not mounted or read here).
# POSIX sh only: the device runs busybox ash.
# FOLIO_ROOT overrides /mnt/us (host dry runs only).

FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}
FOLIO_DIR=$FOLIO_ROOT/folio
OUT=$FOLIO_DIR/usb-probe.txt
TMP_OUT=/tmp/folio-usb-probe.txt

sec() { echo; echo "=== $1"; }
# Print "path: contents" for a sysfs file, or note its absence. Read only.
show_file() {
  if [ -e "$1" ]; then
    printf '%s: ' "$1"
    cat "$1" 2>&1
    echo
  else
    echo "$1: (absent)"
  fi
}

snapshot() {
  echo "===== folio-usb-probe $(date '+%Y-%m-%d %H:%M:%S') ====="
  echo "Tap order: first tap unplugged, second tap plugged into the Mac."
  echo "(verify which snapshot is which by time; contents should agree:"
  echo " unplugged = DISCONNECTED / isCharging 0, plugged = CONFIGURED)"
  if [ -n "$PENDING_NOTE" ]; then
    echo "$PENDING_NOTE"
  fi
  echo "The app (crates/folio-hal/src/usb.rs) parses USB_STATE_PATH as exactly"
  echo "DISCONNECTED, CONNECTED or CONFIGURED (case/space ignored); anything"
  echo "else is Unknown. Look for a candidate below that reads DISCONNECTED"
  echo "unplugged and CONFIGURED plugged. (verify on device)"

  sec "android_usb gadget state (leading USB_STATE_PATH candidate, verify)"
  show_file /sys/devices/virtual/android_usb/android0/state
  show_file /sys/devices/virtual/android_usb/android0/functions
  echo "\$ ls -la /sys/devices/virtual/android_usb"
  ls -la /sys/devices/virtual/android_usb 2>&1
  echo "[exit $?]"
  for f in /sys/devices/virtual/android_usb/*/state; do
    if [ -e "$f" ]; then
      show_file "$f"
    else
      echo "/sys/devices/virtual/android_usb/*/state: (no match)"
    fi
  done
  for f in /sys/class/android_usb/*/state; do
    if [ -e "$f" ]; then
      show_file "$f"
    fi
  done

  sec "udc state (/sys/class/udc/*/state)"
  echo "\$ ls -la /sys/class/udc"
  ls -la /sys/class/udc 2>&1
  echo "[exit $?]"
  for f in /sys/class/udc/*/state; do
    if [ -e "$f" ]; then
      show_file "$f"
    else
      echo "/sys/class/udc/*/state: (no match)"
    fi
  done

  sec "platform usb state candidates (find, -maxdepth 5)"
  echo "\$ find /sys/devices/platform -maxdepth 5 -name state | grep -i usb"
  found=$(find /sys/devices/platform -maxdepth 5 -name state 2>/dev/null | grep -i usb)
  if [ -n "$found" ]; then
    printf '%s\n' "$found" | while read -r f; do
      show_file "$f"
    done
  else
    echo "(no *usb* state file under /sys/devices/platform within -maxdepth 5)"
  fi

  sec "power_supply online/status (/sys/class/power_supply/*)"
  for d in /sys/class/power_supply/*; do
    if [ -e "$d" ]; then
      echo "--- $d"
      show_file "$d/type"
      show_file "$d/online"
      show_file "$d/status"
    else
      echo "/sys/class/power_supply/*: (no match)"
    fi
  done

  sec "powerd isCharging (read only)"
  echo "\$ lipc-get-prop com.lab126.powerd isCharging"
  lipc-get-prop com.lab126.powerd isCharging 2>&1
  echo "[exit $?]"

  sec "gadget modules (lsmod | grep -i g_)"
  lsmod 2>&1 | grep -i 'g_' || echo "(no g_* module loaded)"

  sec "mnt/us mount (cat /proc/mounts | grep -i mnt/us)"
  cat /proc/mounts 2>&1 | grep -i 'mnt/us' || echo "(no /mnt/us line in /proc/mounts)"

  echo "===== end of snapshot $(date '+%Y-%m-%d %H:%M:%S') ====="
  echo
}

# Decide where this snapshot goes. While the Mac has the drive mounted,
# /mnt/us may be unmounted on the device side and $FOLIO_DIR not writable
# (verify); then write to /tmp and let the next unplugged run copy it over.
PENDING_NOTE=
FLUSHED=0
TARGET=$OUT
mkdir -p "$FOLIO_DIR" 2>/dev/null
if [ -d "$FOLIO_DIR" ] && [ -w "$FOLIO_DIR" ] && { [ ! -f "$OUT" ] || [ -w "$OUT" ]; }; then
  TARGET=$OUT
  if [ -s "$TMP_OUT" ]; then
    if cat "$TMP_OUT" >> "$OUT" 2>/dev/null; then
      rm -f "$TMP_OUT"
      FLUSHED=1
      PENDING_NOTE="note: pending snapshot from $TMP_OUT (collected while /mnt/us was unwritable) was appended to $OUT before this snapshot"
    else
      TARGET=$TMP_OUT
      PENDING_NOTE="note: could not append pending $TMP_OUT to $OUT; this snapshot also goes to $TMP_OUT"
    fi
  fi
else
  TARGET=$TMP_OUT
  PENDING_NOTE="note: $FOLIO_DIR is not writable (drive mounted/exported? (verify)); writing to $TMP_OUT instead"
fi

snapshot >> "$TARGET" 2>&1
sync

# Short on-screen summary. (verify) WinterBreak shows scriptlet stdout on
# screen via FBInk; if not, these lines are the last thing the run prints.
echo "Folio USB probe snapshot written to $TARGET"
if [ "$FLUSHED" = 1 ]; then
  echo "Copied pending $TMP_OUT snapshot to $OUT"
fi
if [ "$TARGET" = "$TMP_OUT" ]; then
  echo "Unplug, then tap Folio USB probe again to copy it to $OUT."
else
  echo "Tap again plugged into the Mac for the second snapshot."
  echo "Then plug in USB and copy usb-probe.txt to the Mac."
fi
