#!/bin/sh
# Name: Folio facts
# Author: Folio
# Read-only probe for RUNBOOK Step 5.1 and Steps 2.3/2.5/2.6.
# Writes /mnt/us/folio-facts.txt and one temp file in /tmp (removed).

FOLIO_TMP=${FOLIO_TMP:-/tmp}
FBINK=/mnt/us/libkh/bin/fbink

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

run() { echo "\$ $*"; brun 10 "$@" 2>&1; echo "[exit $?]"; }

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
  OUT=$FOLIO_TMP/folio-facts.txt
else
  OUT=/mnt/us/folio-facts.txt
fi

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
  T=$FOLIO_TMP/folio-exec-test.sh
  printf '#!/bin/sh\necho tmp-exec-ok\n' > "$T" && chmod +x "$T" && "$T"
  echo "[exit $?]"
  rm -f "$T"

  echo
  echo "=== done"
} > "$OUT" 2>&1
write_rc=$?

sync 2>/dev/null || :
if [ "$write_rc" -eq 0 ]; then
  echo "Folio facts written to $OUT"
else
  echo "Folio facts write FAILED: $OUT"
fi
if [ "$OUT" = "$FOLIO_TMP/folio-facts.txt" ]; then
  echo "USB looks attached: saved to $OUT; unplug, then copy it or tap again."
  echo "USB reason: $USB_WHY"
fi
echo "Plug in USB and copy it to the Mac."
