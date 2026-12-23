# reMarkable 2 facts

Read over SSH (USB) on 2026-12-23, without changing anything. An OS update can
change these; read them again after one.

| Fact | Value |
|---|---|
| Model | `reMarkable 2.0` (`/proc/device-tree/model`) |
| OS | `IMG_VERSION` 3.29.2.1, Codex Linux 6.0.113 (wrynose) |
| Kernel | 5.4.70-v1.6.4-rm11x, armv7l |
| CPU | i.MX7 Dual; neon, vfpv3, vfpv4, vfpd32 |
| RAM | 1026640 kB total, 764100 kB available with `xochitl` running |
| C library | glibc, `/lib/ld-linux-armhf.so.3` |
| Qt | 6.10.3 |
| Storage | `/home` 6.2 GB free; `/` 20.4 MB free |
| `/dev/fb0` | `mxs-lcdif`, 32 bpp, virtual size 260x23936, stride 1040 |
| Display plugins | `/usr/lib/plugins/platforms/libepaper.so`, `/usr/lib/plugins/scenegraph/libqsgepaper.so` |
| Touch | `pt_mt` (event2 at the time; find it by name) |
| Pen | `Wacom I2C Digitizer` (event1 at the time) |
| Power key | `30370000.snvs:snvs-powerkey` (event0 at the time) |
| Battery | `/sys/class/power_supply/max77818_battery` (`capacity`, `status`) |
| Charger | `/sys/class/power_supply/max77818-charger` (`online`) |
| `/sys/power/state` | `freeze standby mem` |
| Wi-Fi | NetworkManager and wpa_supplicant |
| Stock UI | `xochitl.service`, `WatchdogSec=60`, `OnFailure=remarkable-fail.service` |
| USB network | tablet `10.11.99.1/29` |

`/dev/fb0` is the raw LCD controller, not a picture of the screen. The Kindle's
mxcfb update calls do not apply.

## Not known yet (verify)

- Whether an app built with the SDK for 3.29.1.0 (the closest one published)
  runs on 3.29.2.1.
- Whether the Qt plugin gives usable partial and full refreshes. The library
  has an `EPScreenModeItem` type; how to use it is not documented.
- Touch: axis ranges, direction, slot count, `input_event` size.
- Wi-Fi interface name (Wi-Fi was off or absent in `ip addr`).
- What the tablet does about sleep while `xochitl` is stopped.
