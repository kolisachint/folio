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
| SDK | an app built with the 3.29.1.0 SDK starts on 3.29.2.1 |
| Display plugins | `/usr/lib/plugins/platforms/libepaper.so`, `/usr/lib/plugins/scenegraph/libqsgepaper.so` |
| Touch | `pt_mt` (event2 at the time; find it by name) |
| Pen | `Wacom I2C Digitizer` (event1 at the time) |
| Pen axes | x 0..20966 (long side), y 0..15725 |
| Pen height | `ABS_DISTANCE` 0..255: about 2 at contact, 70 to 115 entering or leaving range |
| Owner's pen | faulty: BTN_TOUCH always 1, pressure 3300-3900 in the air (see below) |
| Refresh modes | `EPScreenModeItem::Mode`: Pen 0, Mono 1, Animation 2, UI 3, Content 4, Sleep 5, Overlay 6 |
| Drawing | the epaper backend refuses `createImageNode` (then crashes); use `QQuickPaintedItem` |
| Power key | `30370000.snvs:snvs-powerkey` (event0 at the time), `/dev/input/by-path/platform-30370000.snvs:snvs-powerkey-event`, `KEY_POWER` 116; free while Folio runs; logind `HandlePowerKey=ignore` |
| RTC | `/sys/class/rtc/rtc0/wakealarm` (write `0` to clear, then absolute epoch seconds; reads empty when unset), `rtc0/since_epoch` |
| Suspend | `systemctl suspend` (deep); `/usr/lib/systemd/system-sleep/sleep-wifi.sh` unbinds and binds the Wi-Fi chip |
| Battery | `/sys/class/power_supply/max77818_battery` (`capacity`, `status`) |
| Charger | `/sys/class/power_supply/max77818-charger` (`online`) |
| `/sys/power/state` | `freeze standby mem` |
| Wi-Fi | NetworkManager and wpa_supplicant |
| Stock UI | `xochitl.service`, `WatchdogSec=60`, 4 starts in 600 s; past that `remarkable-fail.service` runs, which **reboots** the tablet. Run `systemctl reset-failed xochitl` before each start. |
| Sleep | `xochitl` runs the sleep timer (`sleepDelayTimer`): while it is stopped only `folio-shell` puts the tablet to sleep (ARCHITECTURE.md, Sleep) |
| Stopping `xochitl` | clean, under 1 s (`TimeoutStopSec=90`, `KillMode=control-group`) |
| USB network | tablet `10.11.99.1/29` |

`/dev/fb0` is the raw LCD controller, not a picture of the screen. The Kindle's
mxcfb update calls do not apply.

## The owner's pen (measured 2026-12-25, one recording)

The pen is faulty: it reports BTN_TOUCH=1 always, and a pressure of about
3300-3900 of 4095 in the air — also with a new tip, also in the stock app.
So the height rule Folio used first (pressure + ABS_DISTANCE) was only a
height rule in disguise, and height alone cannot work: in firm writing
ABS_DISTANCE reads anything from 0 to 14, much as while hovering low.

What does change on contact is the pressure relative to a hovering
baseline: near the glass the hovering pressure is about 3600-3750, drifting
with height (roughly +4 per distance unit between 5 and 35) and warming up
by some 300 in its first seconds; on contact it jumps 100-450, usually to
saturation at 4095, and falls back on lifting. Light strokes may rise only
100-200, slowly. Tilt axes (ABS_TILT_X/Y) are present in the recording
(verify ranges on device); the rubber end never appeared in it (verify).

Folio therefore decides contact by the rise over a tracked baseline
(`shell/pen/contact.h`, mode `rise`; `height` keeps the old rule). On this
recording (144 s, not committed — it holds handwriting): old rule 8.1 s of
ink in 73-100 s (looks like pure hovering, owner not yet asked to confirm),
the new rule 0.13 s, with no firm sample (pressure >= 4000 near the glass)
missed and a median rise-to-down delay of about 11 ms. Re-record with
`scripts/pen-tune.py record` and labelled stretches (hover, light, firm,
saturation-first landing) to settle the light-stroke cases the recording
leaves ambiguous. (verify)

## Not known yet (verify)

- Whether the Qt plugin gives usable partial and full refreshes. How to use
  `EPScreenModeItem` is not documented.
- Touch: axis ranges, direction, slot count, `input_event` size, and whether
  `pt_mt` sends `ABS_MT_TOUCH_MAJOR`/`ABS_MT_PRESSURE` at all. Qt's evdev
  handler passes the major axis on as a square `ellipseDiameters` (8x8 when
  absent) scaled by `(screen w+h)/(hardware x+y ranges)`, pressure
  normalised over the `ABS_PRESSURE` range, and drops minor, orientation
  and tool type (Qt 6.8 source; the epaper plugin in front of it on the
  tablet is verify). `scripts/pen-tune.py record` now records `pt_mt`
  beside the pen so a fingertip/palm recording can settle `palm_size`.
- Wi-Fi interface name (Wi-Fi was off or absent in `ip addr`).
