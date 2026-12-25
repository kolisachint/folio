# folio-shell (reMarkable 2)

The C++/Qt Quick half of Folio. It owns the screen, touch and pen, starts the
Rust core (`folio-remarkable`) and speaks the contract in
`../docs/ARCHITECTURE.md`. Not verified on a device yet: CI builds it, and the
first run on the tablet is the test.

## Files

- `main.cpp`: checks the model, reads options, starts the core, wires signals,
  quits with the core's exit code.
- `protocol.h`: the 32-byte messages (explicit little-endian encode/decode).
- `core_link.h/.cpp`: private 0700 directory (`$XDG_RUNTIME_DIR` or `/run`),
  the frame file (1404 x 1872 bytes, mapped shared), the listening socket
  (one client), the core process (QProcess), 5 s HELLO timeout, shutdown.
- `page_view.h/.cpp`: the page, a `QQuickPaintedItem` over a `QImage`
  (8-bit gray). PRESENT copies the rectangle, `update(rect)`, PRESENTED.
  Touch, pen contact and live ink.
- `ink.h`: live ink: areas, tools, and which strokes go back on top of a
  PRESENT. No Qt, tested on the host.
- `mode_plan.h`: which screen-mode item gets which rectangle and when.
  No Qt, host-tested (`tests/mode-plan-test.sh`).
- `screen_modes.h/.cpp`: refresh modes through `EPScreenModeItem`. Off unless
  `--screen-modes` is given (verify).
- `pen_reader.h/.cpp`: evdev reader on its own thread (`Wacom I2C Digitizer`,
  found by name). Sends one snapshot per SYN_REPORT.
- `systemd_notify.h`: READY=1 and watchdog pings to `$NOTIFY_SOCKET`.
- `Main.qml`: the window with the page.
- `run-on-tablet.sh`: the safe runner (transient unit, `xochitl` restored).

## Options

`folio-shell [--core PATH] [--root DIR] [--pen-down N] [--pen-up N] [--idle-minutes N] [--screen-modes] [--trace-ink]`

- `--core`: default `folio-remarkable` next to the shell binary.
- `--root`: data folder, default `/home/root/folio`.
- `--pen-down` (200) and `--pen-up` (100): raw ABS_PRESSURE thresholds, 0..4095,
  with `pen-up < pen-down`.
- `--idle-minutes` (30): quit normally after N minutes with no touch or pen
  contact, 0 to 1440, 0 = never. Hover does not count. Other values are refused.

- `--screen-modes`: use the refresh modes of PRESENT (ARCHITECTURE.md). It
  calls symbols of reMarkable's own library that no header names. If they are
  missing the shell says so in the log and goes on without. Placement of
  every mode item is decided by `mode_plan.h` (host-tested): changing an
  item damages its old and new rectangles (measured on the tablet), so
  Pen items lie over the INK areas and stay there through strokes, the
  present item only carries animation/UI steps as one growing union,
  a clean PRESENT (full page, or mode 0 covering an ink area) takes the
  Pen items off inside its own damage, and 1500 ms after the pen leaves
  range the inked box is refreshed once in Content (`PageView::setInkSettleMs`).
  The mode 1 ghost blink runs after the frame lands, not before.
- `--trace-ink`: at each pen up, log one summary line: for every pen batch,
  kernel event time to handled on the GUI thread, handled to `paint()`, and
  kernel to paint (median, p95, max, ms), plus the largest batch and dirty
  rectangle. Off by default; off costs no clock read and logs nothing.
  It does not include the panel's own refresh time.

## Behaviour

- Pen: mapping is swap-xy plus invert-y. Contact is down when BTN_TOUCH is 1,
  the tool is in range and pressure >= pen-down; up when pressure < pen-up,
  BTN_TOUCH is 0, or the tool leaves. Only contact sends PEN. Hover is not
  trusted alone. SYN_DROPPED ends the stroke and re-reads the state.
- Palm rejection: while the pen is in range and for 500 ms after, no new touch
  downs. A touch active when the pen arrives gets TOUCH cancel.
- Touch: only touch-screen devices are accepted. Pen-made mouse events never
  become taps (no mouse buttons are accepted).
- Ink: off until the core sends INK. Areas, tools, widths and what a PRESENT
  does to it: `../docs/ARCHITECTURE.md`, "Live ink". Highlighter stamps are a
  quarter of the width apart, so a fast stroke stays solid. Each pen batch
  updates only the changed box. Ink is drawn on the shell's page copy, never on
  the shared frame.
- Way out that never depends on the core: five fingers held for 2 s quits.
- Watchdog: under systemd (`WatchdogSec=60`) the GUI thread sends WATCHDOG=1
  every 15 s. If it hangs, systemd kills the shell and `ExecStopPost` starts
  `xochitl`. Without `$NOTIFY_SOCKET` nothing is sent.
- Quit paths: the core exits (its exit code), the socket closes (wait 2 s,
  then kill, exit 1), HELLO does not arrive in 5 s (exit 1), SIGTERM/SIGINT
  or five fingers (STOP, flushed for at most 200 ms, wait 5 s, terminate,
  wait 1 s, kill). The private
  directory is removed each time.

## Build (CI)

`.github/workflows/remarkable-probe.yml` builds it with the reMarkable SDK
(3.29.1.0, rm2) and uploads `folio-shell-rm2` (`folio-shell` and
`run-on-tablet.sh`). No reMarkable library is uploaded.

## Run on the tablet

On the Mac, `remarkable/scripts/fetch-build.sh` and then
`remarkable/scripts/install.sh` put the kit in `/home/root/folio`
(`bin/folio-shell`, `bin/folio-remarkable`, `run-on-tablet.sh`). Then:

    ssh -i ~/.ssh/remarkable root@10.11.99.1
    cd /home/root/folio && sh run-on-tablet.sh

The script refuses unless the model is reMarkable 2 and both binaries are
present, and refuses if `folio` is already running. It stops `xochitl` inside
the transient unit `folio` (`RuntimeMaxSec=7200`). When the unit ends,
`ExecStopPost` runs `systemctl reset-failed xochitl` and then
`systemctl start xochitl`. Log: `/home/root/folio/state/folio.log`.

If the stock UI is left down: `systemctl reset-failed xochitl && systemctl start xochitl`.

Nothing is enabled at boot. Nothing here touches power management.

## Tests on a computer

    sh remarkable/shell/tests/ink-test.sh          # live ink; needs only c++
    sh remarkable/shell/tests/run-on-tablet-test.sh

The whole shell runs on a computer too, with no window. It needs Qt 6.5 or
newer (the tablet has 6.10.3) and Pillow:

    cmake -S remarkable/shell -B build -DFOLIO_HOST_TEST=ON -DCMAKE_PREFIX_PATH=<Qt>
    cmake --build build
    python3 remarkable/shell/tests/shell_smoke.py build/folio-shell
    # and with the real core:
    python3 remarkable/shell/tests/shell_smoke.py build/folio-shell \
        --core target/release/folio-remarkable --root FOLDER

`FOLIO_HOST_TEST` leaves out the model check and adds `tests/host_driver.cpp`,
which plays fingers and pen. CI never ships such a build. Nothing here shows
the panel: refresh, ghosting, pen delay and evdev are for the tablet.
