# Folio device facts log

What has been seen on the Kindle, with the date and the source.
Write each fact here when you learn it. The code copy of these facts is
`crates/folio-hal/src/device_facts.rs`; when the two differ, the code
file is what the binary uses, so fix whichever is wrong.

## Open items

- UART TX pad voltage (Step 2.9)
- `preventScreenSaver` "on" value is set to 1 by convention; the device must confirm it (RUNBOOK §7, test 6)
- USB drive mode is inert until `USB_STATE_PATH` is set (verify). To enable it:
  1. Plug the Kindle into the Mac with the micro-USB cable, so the Mac mounts `KINDLE`.
  2. Run `launchers/scriptlets/folio-ssh-probe.sh` on the Kindle, over SSH or from KUAL. It writes `/mnt/us/folio-ssh-probe.txt`. Copy that file to the Mac.
  3. Find the `cat /sys/devices/virtual/android_usb/android0/state` line. If it reads `CONFIGURED`, set `USB_STATE_PATH` to `Some("/sys/devices/virtual/android_usb/android0/state")` in `crates/folio-hal/src/device_facts.rs`. Any other value: leave it `None`.
  Tests 10 to 13 need it. Still to learn: what volumd does to `/mnt/us` while the Mac has it (verify).
- Cable wake: not used. Folio never suspends the device (RUNBOOK §7, AGENTS.md)
- Hall cover sensor: unknown. Run the power probe with a magnet (RUNBOOK §7.3). On 2026-10-11, `/proc/bus/input/devices` listed only zforce2 (verify)

| Fact | Value | Date (YYYY-MM-DD) | Source |
|---|---|---|---|
| Firmware version | 5.16.2.1.1 (last for KT3) | 2026-10-11 | Settings > Device Info (1.2) |
| Battery at start | 100% | 2026-10-11 | Settings (1.1) |
| USB drive name | `KINDLE` (FAT, 3.0 GiB) | 2026-10-11 | `ls /Volumes/` (1.4) |
| Restart without power button | Settings > ⋮ > Restart works | 2026-10-11 | On device |
| Power button | Does nothing at all | 2026-10-11 | Owner |
| Jailbreak method | WinterBreak v2.1.0, worked first try (no wipe) | 2026-10-11 | Step 2.1 |
| Storage fill | `fill_disk/`, 26 files, about 2.5 GB, about 70 MB free | 2026-10-11 | Before 2.1 |
| USBNetwork IP | Not set up. Stock `dropbear` and `usbnetd` binaries are missing | 2026-10-11 | folio-ssh-probe (2.5) |
| USBNetwork user | `root` (shell `/bin/sh`); password unknown | 2026-10-11 | `/etc/passwd` (2.5) |
| Root from scriptlets | `/var/local/kmc/kindlepw2/bin/su` (gandalf, setuid root) | 2026-10-11 | folio-ssh-probe |
| Emergency hatch | `/mnt/us/emergency.sh` runs at boot from `/etc/upstart/kmc.conf` | 2026-10-11 | folio-ssh-probe (2.7) |
| USB copy file count | 1073; 2 damaged Ikigai `.kfx`/`.sdr` entries unreadable on the device, accepted | 2026-10-11 | Step 1.4 |
| Rootfs writable | No: `/dev/root` ext3 `ro`, 38 MB free | 2026-10-11 | `mount`, `df` (folio-facts) |
| OTA binaries | `/usr/bin/otaupd.bck`, `/usr/bin/otav3.bck` (renamed by the jailbreak) | 2026-10-11 | `ls /usr/bin` (folio-facts) |
| Cable wake works | | | Plug in USB while off (§0, tested in M2) |
| UART TX pad voltage | | | Step 2.9 |
| Partition list | mmcblk0 3817472 KiB: p1 460800 (root), p2 65536 (`/usr/share/nh`), p3 65536 (`/var/local`), p4 3192832 (user store). Also boot0, boot1, rpmb 4096 each | 2026-10-11 | `/proc/partitions` (folio-facts) |
| sha256sum on device | Yes (also md5sum) | 2026-10-11 | `command -v` (folio-facts) |
| Partition checksums | | | Step 3.6 |
| fb bits per pixel | 8, `GRAYSCALE_8BIT` (0 = black), driver `mxc_epdc_fb`, rotate 3 | 2026-10-11 | sysfs, `fbset`, GPL kernel |
| fb virtual size | 608 × 10752, stride 608, visible 600 × 800 | 2026-10-11 | sysfs, `fbset` |
| Waveform IDs | GC16 = 2, DU = 1, A2 = 4, GL16 = 5, REAGL = 8, AUTO = 257; FULL = 1; TEMP_USE_AMBIENT = 0x1000 | 2026-10-11 | GPL kernel `uapi/linux/mxcfb.h` + FBInk |
| mxcfb ioctl numbers | SEND_UPDATE 0x4048462E (72-byte struct), WAIT_FOR_UPDATE_COMPLETE 0xC008462F | 2026-10-11 | GPL kernel `uapi/linux/mxcfb.h` + FBInk |
| Kernel version | 3.10.53-lab126 #8 PREEMPT, 2023-08-01; board Heisenberg; i.MX6 SoloLite | 2026-10-11 | `uname -a`, `/etc/version.txt` |
| Binary ABI | Soft-float EABI5 (`e_flags` 0x05000202, `/lib/ld-linux.so.3`) | 2026-10-11 | `/bin/busybox` header |
| Touch device | `/dev/input/event0`, "zforce2", Type B multitouch; 16-byte events | 2026-10-11 | `/proc/bus/input/devices` |
| upstart version | 0.6.6 | 2026-10-11 | `initctl version` |
| powerd props | `preventScreenSaver` (rw Int), `rtcWakeup` (w), `deferSuspend` (w), `powerButton` (w), `wakeUp` (w); no suspend event seen | 2026-10-11 | `lipc-probe -v com.lab126.powerd` |
| Wi-Fi props | `com.lab126.wifid enable` and `com.lab126.cmd wirelessEnable` (both rw Int, 0). Folio uses `wifid enable` (1 on, 0 off), as decided in `device_facts.rs` | 2026-10-11 | `lipc-probe -v` |
| fbink -e | Segfaults (FBInk 1.25.0 from WinterBreak). Not needed | 2026-10-11 | folio-facts |
| /mnt/us or /tmp exec allowed | `/tmp` yes. `/mnt/us` is fuse with nosuid only (exec not tested) | 2026-10-11 | folio-facts |
