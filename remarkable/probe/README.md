# folio-probe (reMarkable 2)

A throwaway Qt Quick test program. It has not run on a device yet.

## What it tests

1. Does a full-resolution gray page (1404x1872) show, with a full page swap
   and small partial changes that look right?
2. How fast does pen ink appear? It logs the time from the pen event (kernel
   time, CLOCK_MONOTONIC) to `QQuickWindow::frameSwapped`, then min, median,
   p95 and max. This does not include the panel's own refresh time. Measuring
   that needs a slow-motion video.

On the screen: tap the left half for a 200x200 partial change, the right half
for the other full page, the top-right EXIT box to quit. Draw with the pen to
test ink. Only pen contact draws; hovering does nothing.

It also logs the enum names of `EPScreenModeItem` if the library exposes them.
That is read-only and undocumented.

## Refresh modes (`--mode`, `--ab`, CLEAN)

`--mode X` covers the whole page with an `EPScreenModeItem` set to X
(pen 0, mono 1, animation 2, ui 3, content 4); `--ab` splits the page: left
half labelled DEFAULT (no mode item), right half the chosen mode (pen if no
`--mode` given), with a divider line and labels drawn on the page. Ink and
the tap squares work in both halves. The CLEAN box (bottom right) asks
`EPFramebuffer` for a ghost-free full refresh (`clearGhosting` slot if
present in its metaobject), else flips once in Content mode and restores the
requested mode. Exit stays possible at all times (EXIT box, `--seconds`).

The item is built only through the mangled symbols resolved with `dlsym`
(ctor, `setMode`, `mode`, `staticMetaObject` all checked first; allocation
is 4096 zeroed bytes via `::operator new`). No registered QML type was found
in the library (see the log line), and if any symbol is missing the probe
logs it and runs with the plugin default — it must never crash at start.

What to look for, per mode (judge on the panel, preferably with `--ab`):

- `pen`: ink latency and trail quality while drawing; does the stroke lag,
  smear or leave a visible partial-refresh ghost?
- `mono`: crisp black/white only? Do the gray bars and checkerboard posterise
  or dither, and how bad are ghosts after a partial tap?
- `animation`: smoothness of a fast sequence (draw fast strokes, swap pages
  repeatedly); expected fast but ghosty.
- `ui`: the ctor default; compare general sharpness/ghosting against default.
- `content`: full-page swaps; expected slowest, cleanest, most flash.
- After several partial taps in any mode, tap CLEAN: the ghosts should be
  gone without changing the page. Note from `probe.log` which path CLEAN
  took (`clearGhosting invoked` vs the Content fallback).

## Build (CI)

The GitHub workflow `.github/workflows/remarkable-probe.yml` downloads the
reMarkable SDK (3.29.1.0, rm2, x86_64), builds the probe and uploads only
`folio-probe` and `run-on-tablet.sh`. No reMarkable library is uploaded.

To build by hand, on Linux, with the SDK installed:

    source <sdk>/environment-setup-cortexa7hf-neon-remarkable-linux-gnueabi
    cmake . -B build
    cmake --build build

## Copy and run

    scp -O build/folio-probe run-on-tablet.sh root@10.11.99.1:/home/root/folio-probe/
    ssh root@10.11.99.1
    cd /home/root/folio-probe
    sh run-on-tablet.sh --seconds 60

Options: `--seconds N` (5..600, default 120), `--swap-xy`, `--invert-x`,
`--invert-y`, `--pen-down N`, `--pen-up N` (pressure, 0..4095),
`--dist-down N`, `--dist-up N` (height above the page, 0..255),
`--mode pen|mono|animation|ui|content` and `--ab`. All options pass through
`run-on-tablet.sh` unchanged. On this
tablet use `--swap-xy --invert-y`. Pick the pen mapping that matches the drawn stroke. The first
run may need a different combination (verify).

The script refuses to run unless the model is reMarkable 2 and the binary is
present. Output goes to `/home/root/folio-probe/probe.log`.

## Restore the stock UI

The script stops `xochitl` inside a transient unit (`folio-probe`,
`RuntimeMaxSec=660`). `ExecStopPost` starts `xochitl` again when the unit ends,
whether the probe exits normally, crashes, hits the time limit, or the SSH
session drops. The probe itself quits on its own after `--seconds`, and also
on SIGTERM or SIGINT.

If the screen is still blank, run:

    systemctl start xochitl

## What to look for

- Each full-page swap shows the whole page with no ghosts or missing bars.
- The 200x200 tap square changes without the rest of the page flickering.
- Pen ink appears under the nose of the pen; no ink appears when hovering.
- The log's latency line: a median of a few tens of ms would be a good sign.
  This is a guess (verify).

## Notes

- The probe chooses a refresh mode only when `--mode`/`--ab` is given, via
  the undocumented `EPScreenModeItem` in `libqsgepaper.so` (symbols only;
  no library code copied). Without the options it tests the stock plugin
  default, unchanged.
- systemd keeps its own transient-unit state under `/run`. Nothing else is
  written outside `/home/root/folio-probe`.
- Tap the right half to clear the ink.
- Nothing is enabled at boot.
