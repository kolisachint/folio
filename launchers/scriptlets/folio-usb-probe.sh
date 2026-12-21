#!/bin/sh
# Name: Folio USB probe
# Author: Folio
# Read-only probe to fill the USB_STATE_PATH device fact
# (crates/folio-hal/src/device_facts.rs, docs/device/FACTS.md).
# Tap it twice: once unplugged, once plugged into the Mac with the drive
# mounted. Each run appends a labelled snapshot; compare the two snapshots
# to see which candidate state node flips DISCONNECTED -> CONFIGURED.
# Writes only to /mnt/us/folio/usb-probe.txt, or to /tmp/folio-usb-probe.txt
# while USB looks attached or /mnt/us/folio is not writable (while the Mac
# has the drive mounted, /mnt/us may be unmounted on the device side
# (verify)); a pending /tmp snapshot is appended to usb-probe.txt only on a
# later unplugged tap. Never writes /mnt/us while USB looks attached.
# Never writes sysfs, lipc properties, or the USB gadget, and never mounts
# debugfs (/sys/kernel/debug is not mounted or read here).
# POSIX sh only: the device runs busybox ash.
# FOLIO_ROOT overrides /mnt/us (host dry runs only).

FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}
FOLIO_TMP=${FOLIO_TMP:-/tmp}
FOLIO_DIR=$FOLIO_ROOT/folio
OUT=$FOLIO_DIR/usb-probe.txt
TMP_OUT=$FOLIO_TMP/folio-usb-probe.txt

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
            if timeout 5 true >/dev/null 2>&1; then
                BR_TO=timeout
                if timeout -k 1 5 true >/dev/null 2>&1; then
                    BR_KILL=1
                fi
            elif timeout -t 5 true >/dev/null 2>&1; then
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
  brun 10 lipc-get-prop com.lab126.powerd isCharging 2>&1
  echo "[exit $?]"

  sec "gadget modules (lsmod | grep -i g_)"
  lsmod 2>&1 | grep -i 'g_' || echo "(no g_* module loaded)"

  sec "mnt/us mount (cat /proc/mounts | grep -i mnt/us)"
  cat /proc/mounts 2>&1 | grep -i 'mnt/us' || echo "(no /mnt/us line in /proc/mounts)"

  echo "===== end of snapshot $(date '+%Y-%m-%d %H:%M:%S') ====="
  echo
}

# USB looks attached? Any gadget state file reads CONFIGURED/CONNECTED, or a
# power_supply online is 1, or /proc/mounts lacks /mnt/us. Fail safe: when in
# doubt, treat USB as attached and keep away from /mnt/us.
usb_attached() {
  USB_WHY=
  for f in \
    /sys/devices/virtual/android_usb/android0/state \
    /sys/devices/virtual/android_usb/*/state \
    /sys/class/android_usb/*/state \
    /sys/class/udc/*/state; do
    [ -f "$f" ] || continue
    v=$(tr -d '[:space:]' < "$f" 2>/dev/null | tr 'a-z' 'A-Z')
    case "$v" in
      CONFIGURED|CONNECTED) USB_WHY="$f=$v"; return 0 ;;
    esac
  done
  for f in /sys/devices/platform/*usb*/state /sys/devices/platform/*/*usb*/state; do
    [ -f "$f" ] || continue
    v=$(tr -d '[:space:]' < "$f" 2>/dev/null | tr 'a-z' 'A-Z')
    case "$v" in
      CONFIGURED|CONNECTED) USB_WHY="$f=$v"; return 0 ;;
    esac
  done
  for f in /sys/class/power_supply/*/online; do
    [ -f "$f" ] || continue
    # A battery supply can report online=1 while unplugged (seen
    # 2026-12-21 on this KT3): only USB/Mains/AC supplies count.
    t=$(tr -d '[:space:]' < "${f%/online}/type" 2>/dev/null)
    case "$t" in
      Battery|battery|BATTERY) continue ;;
    esac
    case "${f%/online}" in
      *[Bb]att*) continue ;;
    esac
    v=$(tr -d '[:space:]' < "$f" 2>/dev/null)
    if [ "$v" = "1" ]; then
      USB_WHY="power_supply $f online=1 (type ${t:-unknown})"
      return 0
    fi
  done
  if ! grep -q '[[:space:]]/mnt/us[[:space:]]' /proc/mounts 2>/dev/null; then
    USB_WHY="/mnt/us not in /proc/mounts"
    return 0
  fi
  return 1
}

# Snapshot to /tmp first, then re-check USB before publishing anywhere:
# nothing may touch /mnt/us while USB looks attached.
ATTACHED=0
if usb_attached; then
  ATTACHED=1
fi
PENDING_NOTE=
if [ "$ATTACHED" = 1 ]; then
  PENDING_NOTE="note: USB looks attached (state CONFIGURED/CONNECTED, power_supply online 1, or /mnt/us not mounted); writing to $TMP_OUT instead, not /mnt/us; reason: $USB_WHY"
fi
SNAP=$FOLIO_TMP/folio-usb-snap.$$
snapshot > "$SNAP" 2>&1
snap_rc=$?

# Re-check: the drive may have been mounted while the snapshot ran.
ATTACHED=0
if usb_attached; then
  ATTACHED=1
fi

TARGET=$TMP_OUT
FLUSHED=0
WRITTEN=0
if [ "$snap_rc" -eq 0 ]; then
  if [ "$ATTACHED" = 0 ]; then
    mkdir -p "$FOLIO_DIR" 2>/dev/null
  fi
  if [ "$ATTACHED" = 0 ] && [ -d "$FOLIO_DIR" ] && [ -w "$FOLIO_DIR" ] && { [ ! -f "$OUT" ] || [ -w "$OUT" ]; }; then
    if [ -s "$TMP_OUT" ]; then
      if cat "$TMP_OUT" >> "$OUT" 2>/dev/null; then
        rm -f "$TMP_OUT"
        FLUSHED=1
      fi
    fi
    if cat "$SNAP" >> "$OUT" 2>/dev/null; then
      TARGET=$OUT
      WRITTEN=1
    fi
  fi
  if [ "$WRITTEN" = 0 ]; then
    if cat "$SNAP" >> "$TMP_OUT" 2>/dev/null; then
      TARGET=$TMP_OUT
      WRITTEN=1
    fi
  fi
fi
rm -f "$SNAP" 2>/dev/null || :

# Short on-screen summary. (verify) WinterBreak shows scriptlet stdout on
# screen via FBInk; if not, these lines are the last thing the run prints.
if [ "$WRITTEN" = 1 ]; then
  sync 2>/dev/null || :
  echo "Folio USB probe snapshot written to $TARGET"
  if [ "$FLUSHED" = 1 ]; then
    echo "Copied pending $TMP_OUT snapshot to $OUT"
  fi
  if [ "$TARGET" = "$TMP_OUT" ]; then
    if [ "$ATTACHED" = 1 ]; then
      echo "USB looks attached: unplug, then tap Folio USB probe again to copy it to $OUT."
    else
      echo "Unplug, then tap Folio USB probe again to copy it to $OUT."
    fi
  else
    echo "Tap again plugged into the Mac for the second snapshot."
    echo "Then plug in USB and copy usb-probe.txt to the Mac."
  fi
else
  echo "USB probe write FAILED: $TARGET"
  sync 2>/dev/null || :
fi
