# Folio device facts log

What has been seen on the Kindle, with the date and the source.
Write each fact here when you learn it. The code copy of these facts is
`crates/folio-hal/src/device_facts.rs`; when the two differ, the code
file is what the binary uses, so fix whichever is wrong.

## Open items

- UART TX pad voltage (Step 2.9)
- `/proc/cpuinfo` Features line (never recorded; the hard-float build needs `vfpv3` and `neon` or `vfpd32`, and `folio-install.sh` / the launchers refuse to run without them). Record with the **Folio facts** probe (section "cpu and float ABI").
- `preventScreenSaver` "on" value is set to 1 by convention; the device must confirm it (RUNBOOK §7, test 6)
- Whether `preventScreenSaver` survives a reboot (Settings > ⋮ > Restart, or the launcher's reboot fallback) is unknown. It is probably reset to 0, because it is powerd runtime state (verify). Test: RUNBOOK §7.4 test 14. The keep-awake tap sets 1 before it reads back, so read the value with the power probe (§7.3) before tapping. Record the result in the table below.
- USB drive mode is inert until `USB_STATE_PATH` is set (verify). It is filled by `kindle/launchers/scriptlets/folio-usb-probe.sh` (no SSH needed). To enable it:
  1. Tap `Folio USB probe` once with the Kindle unplugged, then plug it into the Mac with the micro-USB cable so the Mac mounts `KINDLE`, and tap it again. Each run appends a labelled snapshot to `/mnt/us/folio/usb-probe.txt` (copy that file to the Mac). While the Mac has the drive mounted `/mnt/us` may be unwritable on the device side (verify); then the snapshot goes to `/tmp/folio-usb-probe.txt` instead and is copied into `/mnt/us/folio/usb-probe.txt` on the next unplugged tap.
  2. How to read it: compare the two snapshots in `usb-probe.txt` and find a candidate `state:` path that reads exactly `DISCONNECTED` unplugged and `CONFIGURED` plugged (the app's parser in `crates/folio-hal/src/usb.rs` accepts only `DISCONNECTED`/`CONNECTED`/`CONFIGURED`, case and space ignored). Candidates printed include `/sys/devices/virtual/android_usb/android0/state`, `/sys/class/udc/*/state` and platform `*usb*` `state` files, plus `power_supply` `online`/`status` and powerd `isCharging` to tell the snapshots apart.
  3. If a candidate flips `DISCONNECTED` -> `CONFIGURED` like that, set `USB_STATE_PATH` to `Some("<that path>")` in `crates/folio-hal/src/device_facts.rs` (leading candidate: `/sys/devices/virtual/android_usb/android0/state`). Any other wording (e.g. a udc value like `not attached` (verify)) parses as Unknown in the app: leave it `None`.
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
| Touch event clock | `EVIOCSCLOCKID` 0x400445A0 with CLOCK_MONOTONIC, so touch events carry monotonic stamps; falls back to read time if refused. Not yet seen on the Kindle (verify) | | `crates/folio-hal/src/evdev.rs`; check with the touch probe |
| upstart version | 0.6.6 | 2026-10-11 | `initctl version` |
| powerd props | `preventScreenSaver` (rw Int), `rtcWakeup` (w), `deferSuspend` (w), `powerButton` (w), `wakeUp` (w); no suspend event seen | 2026-10-11 | `lipc-probe -v com.lab126.powerd` |
| powerd lipc events (`POWERD_EVENTS_TO_LOG`) | Not yet seen. Names the app listens for on `com.lab126.powerd`: `goingToScreenSaver`, `outOfScreenSaver`, `resuming`, `charging`, `notCharging` (verify) | | `kindle/launchers/scriptlets/folio-power-probe.sh`. How to read it: in `/mnt/us/folio/power-probe.txt` compare `preventScreenSaver` in the `powerd lipc (before)` and `(after)` sections (read only; also `state`, `status`, `battLevel`, `isCharging` and any `deferSuspend`-type props from the `lipc-probe` dump); event lines from the 15 s capture window are in `/mnt/us/folio/hall-probe/lipc-events-powerd.txt` (`com.lab126.powerd`) and `lipc-events-hal.txt` (`com.lab126.hal`) |
| Wi-Fi props | `com.lab126.wifid enable` and `com.lab126.cmd wirelessEnable` (both rw Int, 0). Folio uses `wifid enable` (1 on, 0 off), as decided in `device_facts.rs` | 2026-10-11 | `lipc-probe -v` |
| fbink -e | Segfaults (FBInk 1.25.0 from WinterBreak). Not needed | 2026-10-11 | folio-facts |
| /mnt/us or /tmp exec allowed | `/tmp` yes. `/mnt/us` is fuse with nosuid only (exec not tested) | 2026-10-11 | folio-facts |
| Release 0.2.1 on the device | Installed 16:29 (`2a63af11…1756461b3`), one run 16:29:19 to 16:37:15, exit code 0, stock UI restored, battery 42% at start. In the log: text page turns, size changes, PDF turn, pan and zoom, both orientations. **Not run on this build:** real sleep and charger wake, the five 2-minute sleep cycles, upload, reopening after a restart. The owner had reported all passed; the log does not show those. Real sleep with charger wake passed on 0.1.0 (`53558bd`, 2026-12-23) | 2026-12-25 | `log.txt`, `install.log` |
| Slow screens in text books (open) | 0.2.1: one page turn 24.5 s, one size change 13.7 s, others 2.7 s; the usual turn is about 20 ms. 0.2.0 (`2384ea7`) had 2.7 s. The app code of 0.2.1 equals `4d7997f`, so it did not start with 0.2.1. Book and cause unknown | 2026-12-25 | `log.txt` (`perf:`) |
| Real sleep, unexpected wake | On `4d7997f` (0.2.0): one real sleep, then one wake with no external power, cause unknown. The app logged it and was used again by touch | 2026-12-25 | `log.txt` |
