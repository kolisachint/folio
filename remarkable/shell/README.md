# folio-shell (reMarkable 2)

The C++/Qt Quick half of Folio. It owns the screen, touch and pen, starts the
Rust core (`folio-remarkable`) and speaks the contract in
`../docs/ARCHITECTURE.md`. Not verified on a device yet: CI builds it, and the
first run on the tablet is the test.

## Files

- `main.cpp`: checks the model, reads options, starts the core, wires signals,
  quits with the core's exit code.
- `sleeper.h/.cpp`: suspend after idle time or the power button, the wake
  alarm, the resume; `sleep_policy.h`: its decisions, Qt-free and host-tested.
- `protocol.h`: the 32-byte messages (explicit little-endian encode/decode).
- `core_link.h/.cpp`: private 0700 directory (`$XDG_RUNTIME_DIR` or `/run`),
  the frame file (1404 x 1872 bytes, mapped shared), the listening socket
  (one client), the core process (QProcess), 5 s HELLO timeout, shutdown.
- `page_view.h/.cpp`: the page, a `QQuickPaintedItem` over a `QImage`
  (8-bit gray). PRESENT copies the rectangle, `update(rect)`, PRESENTED.
  It only forwards to the pen module: touch mapping, five fingers.
- `pen/` (see `pen/README.md`): everything about writing, behind
  `PenSurface` — `pen_surface.h/.cpp` (owns the pieces below, the settle
  timer, pen.conf reloading, tracing and the palm filter),
  `pen_reader.h/.cpp` (evdev reader on its own thread, `Wacom I2C
  Digitizer` found by name, one snapshot per SYN_REPORT), `contact.h`
  (the contact decision, rise and height modes), `ink.h` (live ink),
  `mode_plan.h` + `screen_modes.h/.cpp` (refresh modes through
  `EPScreenModeItem`; on by default via pen.conf `screen_modes = 1`,
  verify),
  `pen_config.h` (`state/pen.conf`), `palm.h` (palm rejection). The
  decisions are Qt-free and host-tested in `pen/tests/`.
- `systemd_notify.h`: READY=1 and watchdog pings to `$NOTIFY_SOCKET`.
- `Main.qml`: the window with the page.
- `run-on-tablet.sh`: the safe runner (transient unit, `xochitl` restored).

## Options

`folio-shell [--core PATH] [--root DIR] [--pen-down N] [--pen-up N] [--idle-minutes N] [--sleep-minutes N] [--screen-modes] [--trace-ink] [--sleep-test N [--sleep-seconds N]]`

- `--core`: default `folio-remarkable` next to the shell binary.
- `--root`: data folder, default `/home/root/folio`.
- `--pen-down` (200) and `--pen-up` (100): raw ABS_PRESSURE thresholds, 0..4095,
  with `pen-up < pen-down`. These, and the other pen settings, normally come
  from `pen.conf` (next); either option, when given, wins over the file.

## pen.conf (tuning without a rebuild)

`state/pen.conf` under `--root`, written with all keys and defaults when
missing, read at start-up and re-read whenever it changes (about once a
second, never mid-stroke). One `key = value` per line, `#` comments. Bad
lines are logged once per load and the last good value is kept. Change it
with `remarkable/scripts/pen-tune.py` (`show`, `set KEY VALUE...`, `reset`)
or any text editor; no restart needed.

The one table of keys (ranges and defaults, `early_*`/`near_*`/`glass_*`
included) is in `pen/README.md`, "pen.conf"; this file does not repeat
it. `screen_modes`, `settle_ms` and `trace_ink` are all used (not only
stored): they enable the screen-mode items, arm the settle refresh
and turn on ink timing. The nib-width keys in the same file are read
by the Rust core; the shell only carries them through.
`pen-tune.py replay PEN.bin [TOUCH.bin] [KEY VALUE...]` runs a recording
(pair) through the same `contact.h` and `palm.h` on the Mac; `record
OUT.bin [SECONDS]` records the raw pen events and the touch device
(`pt_mt`, to `OUT.touch.bin`) while Folio runs. See `pen/README.md`.
- `--idle-minutes` (10): quit normally after N minutes with no touch or pen
  contact, 0 to 1440, 0 = never. Hover does not count. Other values are refused.
- `--sleep-minutes` (5): suspend after N minutes with no contact, 0 to 1440,
  0 = never suspend, the power button included (ARCHITECTURE.md, "Sleep").
- `--sleep-test N` (10 to 600, testing): wake alarm N s ahead instead of 24 h,
  external power allowed, the alarm wake is an ordinary wake.
  `--sleep-seconds N` (testing, only with `--sleep-test`): sleep after N s idle.

- `--screen-modes`: force on at start the refresh modes of PRESENT
  (ARCHITECTURE.md), which pen.conf `screen_modes = 1` (the default)
  already turns on; pen.conf 0 counts from the next start. It
  calls symbols of reMarkable's own library that no header names. If they are
  missing the shell says so in the log and goes on without. Placement of
  every mode item is decided by `mode_plan.h` (host-tested): changing an
  item damages its old and new rectangles (measured on the tablet), so
  Pen items lie over the INK areas and stay there through strokes, the
  present item only carries animation/UI steps as one growing union,
  a clean PRESENT (full page, or mode 0 covering an ink area) takes the
  Pen items off inside its own damage, and 1500 ms after the pen leaves
  range the inked box is refreshed once in Content (the pen surface's settle timer).
  The mode 1 ghost blink runs after the frame lands, not before.
- `--trace-ink`: at each pen up, log one summary line: for every pen batch,
  kernel event time to handled on the GUI thread, handled to `paint()`, and
  kernel to paint (median, p95, max, ms), plus the largest batch and dirty
  rectangle. Off by default; off costs no clock read and logs nothing.
  It does not include the panel's own refresh time.

## Behaviour

- Pen: mapping is swap-xy plus invert-y. What counts as contact is
  `contact.h` in one of two modes (pen.conf `contact`): `rise` (default)
  tracks a hover pressure baseline and calls contact when the pressure
  rises 130 over it (or saturates at 4000), which is what the owner's pen
  does — it reports ~3700 and BTN_TOUCH in the air; `height` is the old
  rule (BTN_TOUCH, pressure >= pen-down, distance <= dist-down; up below
  pen-up/dist-up). Only contact sends PEN. A rise-mode down is backfilled
  to the start of the rise, gaps under `bridge_ms` do not end a stroke
  (a real lift shorter than that merges two strokes into one; a tap's up
  is sent `bridge_ms` late, with the tap's own last point), and leaving
  range (or passing `reset_distance`) ends it at once.
  SYN_DROPPED ends the stroke and re-reads the state.
- Palm rejection (`pen/palm.h`, zoom only when the pen is away): inside an
  INK area a touch beginning while the pen is in range or within `palm_ms`
  (2000) after is ignored for its whole life, as is a contact larger than
  `palm_size` page px (and any second contact beside one); outside the INK
  areas `pen_quiet_ms` (500) governs as before, so bars and buttons always
  work. A touch active when the pen arrives gets TOUCH cancel, and the core
  puts the page back as it was, with at most one redraw.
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

Nothing is enabled at boot. The script itself does not touch power management;
the shell may suspend the tablet (ARCHITECTURE.md, "Sleep").

## Tests on a computer

    sh remarkable/shell/pen/tests/ink-test.sh          # live ink; needs only c++
    sh remarkable/shell/pen/tests/contact-test.sh      # pen contact + pen.conf; only c++
    sh remarkable/shell/pen/tests/mode-plan-test.sh    # mode placement plan; only c++
    sh remarkable/shell/pen/tests/palm-test.sh         # palm filter + palm settings; only c++
    sh remarkable/shell/pen/tests/thin-test.sh         # pen backlog thinning; only c++
    sh remarkable/shell/tests/run-on-tablet-test.sh
    sh remarkable/shell/tests/sleep-test.sh           # when to sleep; only c++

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
