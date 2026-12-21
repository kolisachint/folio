#!/bin/sh
# Name: Folio facts
# Author: Folio
# Read-only probe for RUNBOOK Step 5.1 and Steps 2.3/2.5/2.6.
# Writes /mnt/us/folio-facts.txt and one temp file in /tmp (removed).

OUT=/mnt/us/folio-facts.txt
FBINK=/mnt/us/libkh/bin/fbink

sec() { echo; echo "=== $1"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }

{
  echo "folio-facts $(date '+%Y-%m-%d %H:%M:%S')"

  sec "kernel and firmware"
  run uname -a
  run cat /proc/version
  run cat /etc/prettyversion.txt
  run cat /etc/version.txt

  sec "cpu and float ABI"
  run cat /proc/cpuinfo
  run ls -l /lib/ld-linux.so.3 /lib/ld-linux-armhf.so.3
  # ELF e_flags (offset 36, 4 bytes LE): 0x05000400 = hard-float, 0x05000200 = soft-float
  echo "\$ e_flags of /bin/busybox"
  dd if=/bin/busybox bs=1 skip=36 count=4 2>/dev/null | hexdump -C 2>&1

  sec "framebuffer sysfs"
  for f in /sys/class/graphics/fb0/*; do
    [ -f "$f" ] || continue
    case "$f" in */uevent|*/power) continue ;; esac
    printf '%s: ' "$f"; head -c 300 "$f" 2>&1 | tr '\n' ' '; echo
  done
  run fbset

  sec "fbink -e (eInk info)"
  run "$FBINK" -e
  run "$FBINK" --version

  sec "input devices"
  run cat /proc/bus/input/devices
  run ls -l /dev/input

  sec "partitions and mounts"
  run cat /proc/partitions
  run mount
  run df -k

  sec "tools"
  for t in sha256sum md5sum dropbear sshd ssh lipc-get-prop lipc-set-prop \
           lipc-send-event lipc-probe readelf fbset ip ifconfig start stop \
           initctl hexdump; do
    printf '%s: ' "$t"; command -v "$t" 2>&1 || echo "(missing)"
  done
  run ls -la /mnt/us/libkh /mnt/us/libkh/bin

  sec "ELF header tools (read only)"
  for t in od hexdump awk timeout sha256sum; do
    printf '%s: ' "$t"; command -v "$t" 2>&1 || echo "(missing)"
  done
  if command -v busybox >/dev/null 2>&1; then
    if busybox sha256sum /bin/sh >/dev/null 2>&1; then
      echo "busybox sha256sum: yes"
    else
      echo "busybox sha256sum: no"
    fi
  else
    echo "busybox sha256sum: no (busybox missing)"
  fi
  echo "\$ od -An -tx1 -N 4 /bin/sh"
  od -An -tx1 -N 4 /bin/sh 2>&1
  echo "[exit $?]"

  sec "upstart"
  run initctl version
  run ls /etc/upstart

  sec "hotfix, kmc, scriptlet stack"
  run ls -la /var/local/kmc
  run ls -la /var/local/kmc/hooks
  run ls -la /mnt/us/mrpackages /mnt/us/extensions
  run ls -la /etc/upstart/ | grep -i -E "kmc|hotfix|jb|kpm|sh_int"
  run ls -la /mnt/us/emergency.sh

  sec "OTA binaries (Step 2.6)"
  run ls -la /usr/bin/ | grep -i ota
  run ls -la /usr/sbin/ | grep -i ota

  sec "lipc: powerd"
  run lipc-probe -v com.lab126.powerd
  run lipc-get-prop com.lab126.powerd status

  sec "lipc: wifid and cmd"
  run lipc-probe -v com.lab126.wifid
  run lipc-probe -v com.lab126.cmd

  sec "usb network"
  run ls -la /mnt/us/usbnet /mnt/us/usbnetlite
  run ifconfig -a

  sec "tmp exec test"
  T=/tmp/folio-exec-test.sh
  printf '#!/bin/sh\necho tmp-exec-ok\n' > "$T" && chmod +x "$T" && "$T"
  echo "[exit $?]"
  rm -f "$T"

  echo
  echo "=== done"
} > "$OUT" 2>&1

sync
echo "Folio facts written to $OUT"
echo "Plug in USB and copy it to the Mac."
