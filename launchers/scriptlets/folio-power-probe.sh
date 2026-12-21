#!/bin/sh
# Name: Folio power probe
# Author: Folio
# Read-only probe for Folio's power and sleep behaviour (RUNBOOK "Power probe").
# Writes /mnt/us/folio/power-probe.txt. Does NOT suspend, wake, or change any
# property. Safe to run at any time, with the charger connected or not.
# Reads powerd properties relevant to keep-awake/suspend, including
# preventScreenSaver before and after the capture window (read only).
# Also runs a 15 s read-only magnet test for a Hall cover sensor. It only reads
# /dev/input and lipc events. In that same window it captures BOTH
# com.lab126.powerd (what the app's PowerdEvents listens to) and
# com.lab126.hal, in parallel, to separate files in /mnt/us/folio/hall-probe/.
# POSIX sh only: the device runs busybox ash.
# FOLIO_ROOT overrides /mnt/us (host dry runs only).

FOLIO_ROOT=${FOLIO_ROOT:-/mnt/us}
FOLIO_TMP=${FOLIO_TMP:-/tmp}
FOLIO=$FOLIO_ROOT/folio/folio
LOG=$FOLIO_ROOT/folio/log.txt

sec() { echo; echo "=== $1"; }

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

# Run a command, show its exit status, keep going on failure.
run() { echo "\$ $*"; brun 10 "$@" 2>&1; echo "[exit $?]"; }
# Read a lipc property. A missing property or tool is reported, not fatal.
prop() { echo "\$ lipc-get-prop com.lab126.powerd $1"; brun 10 lipc-get-prop com.lab126.powerd "$1" 2>&1; echo "[exit $?]"; }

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

# Never write /mnt/us while USB looks attached.
if usb_attached; then
  PROBE_DIR=$FOLIO_TMP/folio-probe
else
  PROBE_DIR=$FOLIO_ROOT/folio
fi
OUT=$PROBE_DIR/power-probe.txt
HALL_DIR=$PROBE_DIR/hall-probe
HALL_SECS=15

# busybox timeout probing moved into brun (one shared bounded-run helper).

# Run a command for at most SECS seconds. Stdout goes to OUT, stderr to OUT.err.
# Usage: bounded SECS OUT CMD [ARGS]
bounded() {
  b_secs=$1
  b_out=$2
  shift 2
  brun "$b_secs" "$@" > "$b_out" 2>> "$b_out.err"
  return 0
}

mkdir -p "$PROBE_DIR"
exec 3>&1  # fd 3 is the console, so the magnet prompt shows during the test

{
  echo "folio-power-probe $(date '+%Y-%m-%d %H:%M:%S')"

  sec "folio binary"
  if [ -f "$FOLIO" ]; then
    if command -v sha256sum >/dev/null 2>&1; then
      run sha256sum "$FOLIO"
    else
      run md5sum "$FOLIO"
    fi
  else
    echo "$FOLIO not found"
  fi

  sec "input devices (KEY_POWER is bit 116 in the KEY bitmap)"
  run cat /proc/bus/input/devices

  sec "powerd lipc (before)"
  if command -v lipc-probe >/dev/null 2>&1; then
    run lipc-probe -v com.lab126.powerd
    # Short filtered view of the dump above: keep-awake/suspend-type props
    # (state, status, battLevel, isCharging, preventScreenSaver, and any
    # deferSuspend-type props such as deferSuspend itself) for a quick read.
    # Any other prop listed by the full lipc-probe dump above is also worth
    # recording if it looks suspend-related (verify on device).
    echo "\$ lipc-probe -v com.lab126.powerd | grep -i -E 'suspend|screenSaver|power|charg|batt|state|status|wake'"
    lipc-probe -v com.lab126.powerd 2>&1 | grep -i -E 'suspend|screenSaver|power|charg|batt|state|status|wake'
    echo "[exit $?]"
  else
    echo "lipc-probe not found"
  fi
  prop status
  prop state
  prop battLevel
  prop isCharging
  echo "-- preventScreenSaver (before)"
  prop preventScreenSaver
  prop deferSuspend
  prop powerButton

  sec "lipc event tools on PATH"
  for t in lipc-wait-event lipc-send-event lipc-set-prop lipc-get-prop; do
    if command -v "$t" >/dev/null 2>&1; then
      echo "$t: $(command -v "$t")"
    else
      echo "$t: not found"
    fi
  done

  sec "input wakeup flags (sysfs)"
  find /sys/devices -path '*input*' -name wakeup 2>/dev/null | sort | while read -r f; do
    printf '%s: ' "$f"
    cat "$f" 2>&1
    echo
  done

  sec "hall cover sensor: input devices (sysfs)"
  echo "Look for the 'B: SW=' line for each device in the input devices section above."
  echo "SW bit 0 is SW_LID, the lid or cover switch (verify on this Kindle)."
  for d in /sys/class/input/event*; do
    [ -e "$d" ] || continue
    echo "--- $d"
    if [ -r "$d/device/name" ]; then
      echo "name: $(cat "$d/device/name")"
    fi
    for c in ev sw key; do
      if [ -r "$d/device/capabilities/$c" ]; then
        echo "$c: $(cat "$d/device/capabilities/$c")"
      fi
    done
  done

  sec "hall cover sensor: magnet test (read-only, ${HALL_SECS} s)"
  MSG="Slide a weak fridge magnet slowly along the right and bottom bezel now (${HALL_SECS} s)"
  echo "$MSG"
  echo "$MSG" >&3
  mkdir -p "$HALL_DIR"
  rm -f "$HALL_DIR"/event*.bin "$HALL_DIR"/event*.bin.err "$HALL_DIR"/event*.hex \
    "$HALL_DIR"/lipc-events-powerd.txt "$HALL_DIR"/lipc-events-powerd.txt.err \
    "$HALL_DIR"/lipc-events-hal.txt "$HALL_DIR"/lipc-events-hal.txt.err
  # Every input node and both lipc listeners run in the same window, then wait.
  # Raw bytes are saved first; hexdump runs after, so no buffered output is lost.
  for n in /dev/input/event*; do
    [ -e "$n" ] || continue
    bounded "$HALL_SECS" "$HALL_DIR/$(basename "$n").bin" cat "$n" &
  done
  # Both publishers in parallel, each bounded by the same timeout helper:
  # - powerd: mirrors PowerdEvents in folio-hal lipc.rs, which uses
  #   com.lab126.powerd (POWERD_PUBLISHER in device_facts.rs) with the
  #   POWERD_EVENTS_TO_LOG list joined by commas. The -m flag is (verify).
  # - hal: the previous capture, kept because the HAL may publish Hall/lid
  #   events; '*' asks for all events (verify).
  if command -v lipc-wait-event >/dev/null 2>&1; then
    bounded "$HALL_SECS" "$HALL_DIR/lipc-events-powerd.txt" lipc-wait-event -m com.lab126.powerd 'goingToScreenSaver,outOfScreenSaver,resuming,charging,notCharging' &
    bounded "$HALL_SECS" "$HALL_DIR/lipc-events-hal.txt" lipc-wait-event -m com.lab126.hal '*' &
  else
    echo "lipc-wait-event not found: no lipc capture"
  fi
  wait
  echo "Capture finished. Files in $HALL_DIR"

  for n in /dev/input/event*; do
    [ -e "$n" ] || continue
    b=$(basename "$n")
    bin="$HALL_DIR/$b.bin"
    hex="$HALL_DIR/$b.hex"
    if command -v hexdump >/dev/null 2>&1; then
      hexdump -v -e '16/1 "%02x " "\n"' "$bin" > "$hex" 2>&1
    else
      echo "hexdump not found" > "$hex"
    fi
    echo "$b: $(wc -l < "$hex") lines, $(wc -c < "$bin") bytes raw"
    if [ -s "$bin.err" ]; then
      echo "$b errors:"
      head -n 5 "$bin.err"
    fi
    if [ -s "$hex" ]; then
      echo "--- first 20 lines of $b.hex"
      head -n 20 "$hex"
    fi
  done
  for ev in lipc-events-powerd.txt lipc-events-hal.txt; do
    if [ -f "$HALL_DIR/$ev" ]; then
      echo "$ev: $(wc -l < "$HALL_DIR/$ev") lines"
      if [ -s "$HALL_DIR/$ev" ]; then
        echo "--- first 20 lines of $ev"
        head -n 20 "$HALL_DIR/$ev"
      fi
      if [ -s "$HALL_DIR/$ev.err" ]; then
        echo "$ev errors:"
        head -n 5 "$HALL_DIR/$ev.err"
      fi
    else
      echo "$ev: no capture file"
    fi
  done

  sec "powerd lipc (after)"
  echo "-- preventScreenSaver (after; read only, compare with 'before' above)"
  prop preventScreenSaver

  sec "last 200 lines of folio log.txt"
  if [ -f "$LOG" ]; then
    tail -n 200 "$LOG"
  else
    echo "$LOG not found"
  fi

  sec "done"
} > "$OUT" 2>&1
write_rc=$?

sync 2>/dev/null || :
# Short on-screen summary. (verify) WinterBreak shows scriptlet stdout on
# screen via FBInk; if not, these lines are the last thing the run prints.
if [ "$write_rc" -eq 0 ] && [ -s "$OUT" ]; then
  echo "Power probe written to $OUT"
else
  echo "Power probe write FAILED: $OUT"
fi
if [ "$PROBE_DIR" = "$FOLIO_TMP/folio-probe" ]; then
  echo "USB looks attached: saved to $OUT; unplug, then copy it or tap again."
  echo "USB reason: $USB_WHY"
fi
for ev in lipc-events-powerd.txt lipc-events-hal.txt; do
  if [ -f "$HALL_DIR/$ev" ]; then
    echo "$ev: $(wc -l < "$HALL_DIR/$ev" 2>/dev/null) lines in $HALL_DIR"
  fi
done
echo "preventScreenSaver before/after: see powerd lipc sections in $OUT"
echo "Plug in USB and copy the files to the Mac."
