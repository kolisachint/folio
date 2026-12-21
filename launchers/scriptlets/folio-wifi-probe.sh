#!/bin/sh
# Name: Folio Wi-Fi probe
# Author: Folio
# Read-only probe for the Wi-Fi lipc facts used by Folio (RUNBOOK M5).
# Writes /mnt/us/folio-wifi-probe.txt. Does NOT turn Wi-Fi on or off.
# Safe to tap with airplane mode on.

OUT=/mnt/us/folio-wifi-probe.txt

sec() { echo; echo "=== $1"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }

{
  echo "folio-wifi-probe $(date '+%Y-%m-%d %H:%M:%S')"

  sec "airplane mode"
  run lipc-get-prop com.lab126.cmd airplaneMode

  sec "wifid properties"
  run lipc-probe -v com.lab126.wifid
  run lipc-get-prop com.lab126.wifid enable
  run lipc-get-prop com.lab126.wifid ssid
  run lipc-get-prop com.lab126.wifid bssid
  run lipc-get-prop com.lab126.wifid signalStrength

  sec "cmd properties"
  run lipc-probe -v com.lab126.cmd
  run lipc-get-prop com.lab126.cmd wirelessEnable

  sec "interfaces"
  run ifconfig -a
  run cat /proc/net/wireless

  sec "done"
} > "$OUT" 2>&1

sync
echo "Wi-Fi probe written to $OUT"
echo "Plug in USB and copy it to the Mac."
