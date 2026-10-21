#!/bin/sh
# Name: Folio power probe
# Author: Folio
# Read-only probe for Folio's power and sleep behaviour (RUNBOOK "Power probe").
# Writes /mnt/us/folio/power-probe.txt. Does NOT suspend, wake, or change any
# property. Safe to run at any time, with the charger connected or not.
# POSIX sh only: the device runs busybox ash.

OUT=/mnt/us/folio/power-probe.txt
FOLIO=/mnt/us/folio/folio
LOG=/mnt/us/folio/log.txt

sec() { echo; echo "=== $1"; }
# Run a command, show its exit status, keep going on failure.
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }
# Read a lipc property. A missing property or tool is reported, not fatal.
prop() { echo "\$ lipc-get-prop com.lab126.powerd $1"; lipc-get-prop com.lab126.powerd "$1" 2>&1; echo "[exit $?]"; }

mkdir -p /mnt/us/folio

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
