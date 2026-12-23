#!/bin/sh
# Name: Folio SSH probe
# Author: Folio
# Note: SSH is known not to work on this Kindle; USB state now comes from folio-usb-probe.sh.
# Read-only. Shows how the stock usbnet and sshd jobs work (RUNBOOK Step 2.5).
# Writes /mnt/us/folio-ssh-probe.txt. Starts nothing.

OUT=/mnt/us/folio-ssh-probe.txt

sec() { echo; echo "=== $1"; }
run() { echo "\$ $*"; "$@" 2>&1; echo "[exit $?]"; }

{
  echo "folio-ssh-probe $(date '+%Y-%m-%d %H:%M:%S')"

  for f in sshd.conf usbnetd.conf usbnet-autostart.conf network.conf; do
    sec "/etc/upstart/$f"
    run cat "/etc/upstart/$f"
  done

  sec "job status"
  run initctl status sshd
  run initctl status usbnetd
  run initctl status usbnet-autostart

  sec "ssh and usbnet binaries"
  run ls -la /usr/sbin/sshd /usr/bin/sshd /usr/sbin/dropbear /usr/bin/dropbear \
             /usr/local/bin/dropbear /usr/bin/usbnetd /usr/sbin/usbnetd
  run find / -xdev \( -name '*sshd*' -o -name '*dropbear*' -o -name '*usbnet*' \) -print
  run ls -la /var/local/kmc/kindlepw2/bin /var/local/kmc/sbin

  sec "ssh config and keys"
  run ls -la /etc/ssh /etc/dropbear /var/local/ssh /var/local/dropbear
  run cat /etc/ssh/sshd_config

  sec "root password and shells"
  run grep -E '^root:' /etc/passwd
  run ls -la /etc/shadow

  # USB gadget state (lsmod, /sys/class/udc, android_usb state/functions)
  # moved to folio-usb-probe.sh; only the volumd publisher probe stays here.
  sec "volumd (see folio-usb-probe.sh for USB gadget state)"
  run lipc-probe -v com.lab126.volumd

  sec "kmc hotfix"
  run cat /var/local/kmc/run_hotfix.sh
  run cat /etc/upstart/kmc.conf

  echo
  echo "=== done"
} > "$OUT" 2>&1

sync
echo "Folio SSH probe written to $OUT"
echo "Plug in USB and copy it to the Mac."
