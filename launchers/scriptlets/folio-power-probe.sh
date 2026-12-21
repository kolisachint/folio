#!/bin/sh
# Name: Folio power probe
# Author: Folio
# Read-only probe for Folio's power and sleep behaviour (RUNBOOK "Power probe").
# Writes /mnt/us/folio/power-probe.txt. Does NOT suspend, wake, or change any
# property. Safe to run at any time, with the charger connected or not.
# Also runs a 15 s read-only magnet test for a Hall cover sensor. It only reads
# /dev/input and lipc events. Captures go to /mnt/us/folio/hall-probe/.
# POSIX sh only: the device runs busybox ash.

OUT=/mnt/us/folio/power-probe.txt
FOLIO=/mnt/us/folio/folio
LOG=/mnt/us/folio/log.txt

sec() { echo; echo "=== $1"; }
# Run a command, show its exit status, keep going on failure.
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
# Read a lipc property. A missing property or tool is reported, not fatal.
prop() { echo "\$ lipc-get-prop com.lab126.powerd $1"; lipc-get-prop com.lab126.powerd "$1" 2>&1; echo "[exit $?]"; }

HALL_DIR=/mnt/us/folio/hall-probe
HALL_SECS=15

# busybox timeout: new form "timeout SECS cmd", old form "timeout -t SECS cmd".
# TO stays empty if neither works, and bounded() then uses sleep and kill.
if timeout 1 true >/dev/null 2>&1; then
  TO=timeout
elif timeout -t 1 true >/dev/null 2>&1; then
  TO="timeout -t"
else
  TO=
fi

# Run a command for at most SECS seconds. Stdout goes to OUT, stderr to OUT.err.
# Usage: bounded SECS OUT CMD [ARGS]
bounded() {
  b_secs=$1
  b_out=$2
  shift 2
  if [ -n "$TO" ]; then
    # TO has two words in the old form, so it is left unquoted on purpose.
    # shellcheck disable=SC2086
    $TO "$b_secs" "$@" > "$b_out" 2>> "$b_out.err"
  else
    "$@" > "$b_out" 2>> "$b_out.err" &
    b_pid=$!
    sleep "$b_secs"
    kill "$b_pid" 2>/dev/null
    wait "$b_pid" 2>/dev/null
  fi
  return 0
}

mkdir -p /mnt/us/folio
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

  sec "powerd lipc"
  if command -v lipc-probe >/dev/null 2>&1; then
    run lipc-probe -v com.lab126.powerd
  else
    echo "lipc-probe not found"
  fi
  prop status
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
    "$HALL_DIR"/lipc-events.txt "$HALL_DIR"/lipc-events.txt.err
  # Every input node and the lipc listener run in the same window, then wait.
  # Raw bytes are saved first; hexdump runs after, so no buffered output is lost.
  for n in /dev/input/event*; do
    [ -e "$n" ] || continue
    bounded "$HALL_SECS" "$HALL_DIR/$(basename "$n").bin" cat "$n" &
  done
  # -m and the '*' events argument mirror PowerdEvents in folio-hal lipc.rs (verify).
  if command -v lipc-wait-event >/dev/null 2>&1; then
    bounded "$HALL_SECS" "$HALL_DIR/lipc-events.txt" lipc-wait-event -m com.lab126.hal '*' &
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
  if [ -f "$HALL_DIR/lipc-events.txt" ]; then
    echo "lipc-events.txt: $(wc -l < "$HALL_DIR/lipc-events.txt") lines"
    if [ -s "$HALL_DIR/lipc-events.txt" ]; then
      echo "--- first 20 lines of lipc-events.txt"
      head -n 20 "$HALL_DIR/lipc-events.txt"
    fi
  fi

  sec "last 200 lines of folio log.txt"
  if [ -f "$LOG" ]; then
    tail -n 200 "$LOG"
  else
    echo "$LOG not found"
  fi

  sec "done"
} > "$OUT" 2>&1

sync
echo "Power probe written to $OUT"
echo "Plug in USB and copy it to the Mac."
