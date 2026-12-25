# The pen module (writing surface)

Everything about writing with the pen in Folio on the reMarkable 2
lives in this folder, behind one border (`PenSurface`) that any later
screen can reuse. It is not a separate library and there is no example
app: the shell's page item (`../page_view.*`) is its only caller today.

## What goes in, what comes out

In:

- the shell's page image (8-bit gray, page pixels) and the item it is
  drawn on;
- pen samples from the digitizer (`pen_reader.*`: `Wacom I2C Digitizer`
  found by name, one snapshot per SYN_REPORT, on its own thread);
- touch points, mapped to page pixels by the caller, with their ellipse
  diameters (page pixels) and pressure from Qt;
- the core's PRESENT (mode, rectangle, pen-ups count), INK
  (areas, style, width) and TOUCHAREAS (buttons floating inside an INK
  area) messages, as plain numbers (`../protocol.h`);
- `state/pen.conf` under `--root`, re-read live.

Out:

- PEN messages (`down`/`move`/`up` with pressure and kernel time) and
  TOUCH messages (down/move/up/cancel) for the core — the caller sends
  them on and keeps `PRESENTED` (exactly once per PRESENT) itself;
- update rectangles for the item, and refresh-mode placements on the
  item's screen-mode items (`screen_modes.*`, decisions in
  `mode_plan.h`), including the settle timer (one clean refresh of the
  inked box `settle_ms` after the pen leaves range) and the mode 1
  ghost blink (reported once the caller has drawn the new picture).

PageView (`../page_view.*`) therefore only: copies PRESENT rectangles
into the page image and sends PRESENTED, maps touch points, counts
five fingers on the raw touch event (the way out that never depends
on the core — counted before anything is sent), and forwards results.

Inside, and nowhere else: the contact detector (`contact.h`), live
ink (`ink.h`), the mode plan and its settle timer (`mode_plan.h`,
`screen_modes.*`), pen.conf loading/reloading (`pen_config.h`), ink
tracing, and the palm filter (`palm.h`). No knowledge of books, PDFs
or screens lives here: PRESENT/INK arrive as rectangles and counts.

Guarantees that hold across the border:

- five fingers held 2 s quit the shell, whatever the core does
  (counted in PageView, on the raw event, before the filter);
- the watchdog ping comes from the GUI thread in `../main.cpp` and is
  untouched;
- `PRESENTED` is sent once per PRESENT, empty rectangles included
  (the caller sends it after `PenSurface::onPresent` returns);
- strokes the core had not seen when it drew a PRESENT stay on top:
  live ink re-draws them after the copy (`ink.h`, `presented()`).

## How a screen uses it

A screen gives the surface its page image and item, and the core's
messages; the surface gives back PEN/TOUCH and repaint rectangles:

```cpp
pen_.setPenSink([](int phase, int x, int y, int pressure, int32_t t) { /* to core */ });
pen_.setTouchSink([](int phase, int id, int x, int y, int32_t t) { /* to core */ });
pen_.setUpdateSink([this](const folio::Box &b) { update(toRect(b)); });
pen_.setPenConfigFile(root + "/state/pen.conf");
pen_.startReader();
// per PRESENT (after copying the rectangle into the page image):
pen_.onPresent(mode, rect, penUps);          // the caller then sends PRESENTED
// per INK from the core:
pen_.onInk(on, x, y, w, h, style, width);
// per touch point (page pixels, ellipse diameters scaled to page pixels):
pen_.onTouchDown(contact, nowMs);            // / onTouchMove / onTouchUp / onTouchCancel
```

`PageView` is that screen today. A future screen with its own item and
page image does the same four lines; the detector, ink, plan, tracing
and palm behaviour come with it, unchanged.

## How writing works

- Contact (`contact.h`): only real contact sends PEN. In `rise` mode
  (default) the shell tracks a hovering pressure baseline (falls fast,
  rises slowly, never while in contact) and calls down at
  `rise_threshold` over it, or at once at saturation; up under
  `fall_threshold`, under `peak_fall_pct` of the stroke's peak rise, or
  past the distance gate. Median-of-3 filtering, sample confirmation,
  a `bridge_ms` gap bridge and backfill to the start of the rise keep
  light strokes whole. In `height` mode: BTN_TOUCH plus pressure and
  distance thresholds. Leaving range, `reset_distance`, or a resync
  ends a stroke at once.
- Live ink (`ink.h`): the shell draws the stroke on its own page copy
  inside the INK areas the core named (up to 4 rectangles; a stroke
  stays in the area it starts in, at the style and width it went down
  with — a later INK change never redraws it). Pen black, highlighter gray 187
  (darkens only), eraser draws nothing (PEN still goes to the core).
  Places arrive sub-pixel (1/256 px, PEN fields 6/7 when the core's
  HELLO asks), carried through the detector in `PenSample` xf/yf so
  backfilled and replayed samples keep their own places even at equal
  kernel times, and pass through the same one-euro filter the core keeps
  its points with, drawn as anti-aliased segments with the core's
  capsule coverage; on lifting the line ends at the pen's true last
  place. The live line and the finished stroke are the same shape.
  A PRESENT replaces ink the core has drawn; ink whose PEN up the core
  had not counted when it drew comes back on top.
- Mode plan (`mode_plan.h`/`screen_modes.*`): which EPScreenModeItem
  holds which rectangle and mode, decided without Qt. On by default
  through pen.conf (`screen_modes = 1`, written on first run) or
  `--screen-modes`; off only when pen.conf says 0 (from the next
  start) — the plugin's own choice otherwise (verify).

## Palm rejection (`palm.h`)

Zoom only when the pen is away. The owner's resting palm used to land
as two contacts and pinch-zoom the page, blinking, while he wrote.

- Inside an INK area, a touch that begins while the pen is in range
  or within `palm_ms` (default 2000) after it was last in range is
  ignored for its whole life, even when the time runs out while it
  still lies there. Two real fingertips can zoom once the pen has
  been away that long; they are never delayed when the pen was not
  used.
- Outside the INK areas (bars, buttons, sheets) touches work as
  before, with `pen_quiet_ms`: while the pen is in range and for that
  long after, no new touch downs. The bars and buttons always work.
- Buttons floating inside an INK area -- Undo and Writing tools after
  writing outside Write mode (the area is then the whole page), Show
  question and the small page map in Write mode -- are the exception the
  palm filter needs: the core names them in TOUCHAREAS messages (sent
  only when they change; base hits meeting an ink rectangle, plus the
  map), and a touch beginning there is judged as outside: `pen_quiet_ms`,
  no size rule (a growing thumb is never taken back), while a palm
  resting on the button still does nothing while the pen is in range.
  Without this, Undo straight after a stroke was dead for `palm_ms`,
  exactly when it is wanted. TOUCHAREAS is a new message type (10), not
  a new INK field value, because an older shell ignores unknown types
  while `LiveInk::set` would garble any other INK value. The pen itself
  keeps tapping these buttons as before.
- Contact size, inside the INK areas only: a contact whose major
  diameter exceeds `palm_size` page pixels (default 48, 0 = off) is
  ignored, and so is any second contact beside a live one. Qt's evdev
  handler passes `ABS_MT_TOUCH_MAJOR` on as a square
  `ellipseDiameters` (screen pixels, scaled here to page pixels) and
  `ABS_MT_PRESSURE` normalised as pressure; it drops the minor axis,
  orientation and tool type, and reports an 8x8 ellipse when the
  device sends no major at all. Measured with the owner's hand: a
  fingertip is 8 to 44, a palm grows to 52 to 79 and starts as small as
  a fingertip (`grown()` takes an accepted ink-area touch back when it
  grows past `palm_size`); the default 48 sits between the two.
- A palm that lands just before the pen: touches in progress are
  cancelled when the pen arrives (TOUCH cancel), and the core puts
  the page back exactly as it was before the pinch or drag began,
  presenting only what differs -- the zoom label's own small rectangle
  for a cancelled pinch, never the whole page -- and none when nothing
  was shown yet (`crates/folio-remarkable/src/pdf_reader.rs`,
  `cancel()`; the app presents changes, `app/pdf.rs`).
- Every rejected down is logged once with its verdict and size, so
  the tablet log shows what the hand did.

## pen.conf

`state/pen.conf` under `--root`: written with all keys and defaults
when missing, read at start-up and re-read whenever it changes (about
once a second, never mid-stroke). One `key = value` per line, `#`
comments. Bad lines are logged once per load and the last good value
kept; a file without the newer keys simply stays at their defaults.
Change it with `remarkable/scripts/pen-tune.py` (`show`, `set KEY
VALUE...`, `reset`) or any editor; no restart needed. Command-line
`--pen-down/--pen-up/--dist-down/--dist-up`, when given, win over the
file.

Keys (range, default):

| key | meaning |
|---|---|
| `contact` (rise\|height, rise) | contact rule (above) |
| `rise_threshold` (1..2000, 130) | rise over baseline that means down |
| `fall_threshold` (0..2000, 60) | rise under this ends contact |
| `peak_fall_pct` (0..90, 25) | contact also ends under this % of the stroke's peak rise |
| `glass_fall` (0..2000, 0) | on the glass a stroke ends only under this rise; 0 = off, 30 to try: fewer cut letters, longer stroke ends |
| `glass_dist` (0..255, 3) | ABS_DISTANCE at or under this is "on the glass" for `glass_fall` |
| `glass_hold` (0..2000, 30) | on the glass, samples under the normal fall line but at/above this are held (alive, not drawn) — below the near-gate line only (see `near_rise`): at/above it at distance <= `near_dist` samples are normal Moves; light dips survive, lift-off decays draw no tail; 0 = off, 30 to try |
| `glass_hold_ms` (0..60000, 300) | a glass hold lasts at most this long before a moved hold is flushed as replay (a resting pen's hold still ends the stroke); a long hold at a lift replays trimmed of its last 40 ms |
| `sat_dist` (0..255, 14) | `saturated_pressure` alone means contact only at ABS_DISTANCE at/under this; 16 = off |
| `near_rise` (0..2000, 0) | the on-the-glass early gate needs this rise; 0 = `early_rise` |
| `saturated_pressure` (0..4095, 4000) | filtered pressure that alone means contact at once |
| `rise_dist_down` (0..255, 16) | ABS_DISTANCE at/under for a rise-mode down |
| `rise_dist_up` (0..255, 24) | ABS_DISTANCE at/under keeps rise-mode contact |
| `reset_distance` (0..255, 45) | past this the baseline is dropped |
| `height_corr` (-20..20, 0) | pressure added per unit of distance before the baseline maths |
| `baseline_fall_ms` (1..1000, 8) | baseline time constant falling |
| `baseline_rise_ms` (1..20000, 400) | baseline time constant rising (not in contact) |
| `backfill_ms` (0..200, 20) | a stroke starts at most this long before its down was sure |
| `early_rise` (0..2000, 80) | a smaller rise that already means contact, only under the two gates below; 0 (or >= `rise_threshold`) = off |
| `early_after_up_ms` (0..5000, 250) | gate (a): `early_rise` counts within this long after the last up |
| `early_dist` (0..255, 8) | gate (a): ... with ABS_DISTANCE at or under this, once the excess since that up has dipped under half of `early_rise` |
| `near_dist` (0..255, 2) | gate (b): `early_rise` also counts at ABS_DISTANCE at or under this |
| `near_ms` (0..500, 10) | gate (b): ... held at that distance for at least this long (the pen has been on the glass while pressure builds) |
| `bridge_ms` (0..500, 15) | contact gaps under this do not end the stroke |
| `confirm_samples` (1..20, 1) | consecutive hit samples before a down (saturation skips) |
| `median_filter` (0..1, 1) | median-of-3 pressure filter |
| `require_touch` (0..1, 1) | BTN_TOUCH must be set for contact |
| `pen_down` (0..4095, 200) | height mode pressure for down |
| `pen_up` (0..4095, 100) | height mode pressure under which contact ends |
| `dist_down` (0..255, 12) | height mode ABS_DISTANCE for down |
| `dist_up` (0..255, 20) | height mode ABS_DISTANCE that keeps contact |
| `pen_quiet_ms` (0..5000, 500) | outside INK areas: no new touch downs while the pen is near, and this long after |
| `palm_ms` (0..10000, 2000) | inside INK areas: a touch beginning while the pen is near, or within this long after, is ignored for its whole life |
| `palm_size` (0..1000, 48) | inside INK areas (never on a floating button): major diameter over this many page px is a palm (and a second contact beside it is ignored, as is a touch that grows past it); 0 = off |
| `pen_width_default` (0..200, 0) | pen width when the core sends INK width 0; 0 = core default (4) |
| `highlighter_width_default` (0..200, 0) | as above for the highlighter; 0 = 36 |
| `nib_1_mm` (0.1..3.0, 0.5), `nib_2_mm` (0.6), `nib_3_mm` (0.8), `highlighter_mm` (0.5..30.0, 6.1) | nib widths read by the Rust core from this same file; the shell carries them through unused |
| `screen_modes` (0..1, 1) | 1 = the panel's fast modes for ink and movements (0 counts from the next start) |
| `settle_ms` (0..60000, 1500) | pen away this long before the inked box is refreshed once, cleanly |
| `trace_ink` (0..1, 0) | 1 = log how long ink takes, at each pen up |

## Recording and replaying a pen

Recordings are raw 16-byte little-endian `input_event` records from
the device, and they hold handwriting: never commit them.

```sh
python3 remarkable/scripts/pen-tune.py record OUT.bin [SECONDS]
# writes OUT.bin (pen, Wacom I2C Digitizer) and OUT.touch.bin
# (touch, pt_mt found by name), same clock, while Folio runs
python3 remarkable/scripts/pen-tune.py replay OUT.bin [KEY VALUE...]
python3 remarkable/scripts/pen-tune.py replay OUT.bin OUT.touch.bin [KEY VALUE...]
```

`replay` compiles `tests/pen_replay.cpp` here and runs it: the same
`contact.h` prints ink seconds, strokes, short gaps, firm samples
missed and rise-to-down delay. With the touch recording it also runs
`palm.h`: one line per touch contact with its verdict (let through,
or ignored for pen-near / size / beside-a-large-one) and the largest
major axis and pressure it showed, plus counts. Two notes on the
pair replay: the recording does not know the core's INK areas, so
every touch is judged as if it began on the writing surface; and the
raw major axis is scaled to page pixels with the axis ranges the
recording shows (approximately Qt's own scaling). Tune `palm_size`
against the major values a fingertip and a palm actually show there.

Label useful stretches while recording (hover, light strokes, firm
strokes, a palm resting while writing, two-finger pinch after the
pen, fingertips on buttons), and ask the owner to confirm what was
what: the figures alone do not say which stretch was writing.

## What was learnt on the tablet

From `contact.h`, `../docs/ARCHITECTURE.md` and `../docs/FACTS.md`
(measured 2026-12-25 unless noted):

- The owner's pen is faulty: BTN_TOUCH always 1, pressure about
  3300–3900 of 4095 in the air, also in the stock app. Absolute
  pressure and height therefore cannot say contact: in firm writing
  ABS_DISTANCE reads 0–14, much as hovering low.
- What changes on contact is the pressure relative to a hovering
  baseline: near the glass the hovering pressure is about 3600–3750,
  drifting with height (roughly +4 per distance unit between 5 and
  35) and warming up by some 300 in its first seconds; on contact it
  jumps 100–450, usually to saturation at 4095, and falls back on
  lifting. Light strokes may rise only 100–200, slowly. Tilt axes are
  present (ranges verify); the rubber end never appeared (verify).
- On that recording (144 s): the old height rule gave 8.1 s of ink in
  73–100 s (looks like pure hovering; owner not yet asked to confirm),
  the rise rule 0.13 s, with no firm sample missed and a median
  rise-to-down delay of about 11 ms. A saturation-first landing with
  no baseline yet still goes down; a light first touch with no
  baseline cannot be told from hover until the pressure changes.
- The pressure falls to the glass and rises from the touch on: a
  stroke drawn from before its lowest point hooks at the start of the
  letter (measured up to 31 px), so backfill starts at that lowest
  point. Brief dropouts in firm writing merged when bridged; a real
  lift shorter than the bridge merges two strokes into one.
- Changing a screen-mode item's geometry or mode damages its old and
  new rectangles (measured, `rm.*` logs): placements must stay boring
  — ink items lie over the INK areas in Pen and stay through strokes,
  and a clean PRESENT takes them off inside its own damage. INK off
  suspends them the same way, so INK coming back on is placed by the
  next hover, never by a small PRESENT in between.
- Qt's update gathering (5 ms by default) was costing live ink about
  5 ms: drawing 1.5 ms after the pen's event instead of 6.5 ms with
  `QT_QPA_UPDATE_IDLE_TIME=0`.
- Touch: `pt_mt` (find by name; event number moves). Axis ranges,
  direction, slot count and whether it sends a major axis at all are
  still (verify) — the touch half of `record` exists to settle them.
  Qt's evdev handler (read in its source, Qt 6.8): the major axis
  becomes a square `ellipseDiameters` scaled by
  `(screen w+h)/(hardware x+y ranges)`, an absent major reads as 8x8,
  pressure is normalised over the ABS_PRESSURE range (1.0 while down
  when the device has none), and minor/orientation/tool type are
  dropped. The reMarkable epaper plugin sits in front of this on the
  tablet (verify on device).

## Tests

Qt-free decisions, host-tested with only a C++ compiler:

```sh
sh remarkable/shell/pen/tests/contact-test.sh   # contact.h + pen_config.h
sh remarkable/shell/pen/tests/ink-test.sh       # ink.h + protocol.h
sh remarkable/shell/pen/tests/mode-plan-test.sh # mode_plan.h
sh remarkable/shell/pen/tests/palm-test.sh      # palm.h + palm settings
sh remarkable/shell/pen/tests/thin-test.sh      # pen_thin.h (backlog thinning)
```

CI (`.github/workflows/remarkable-probe.yml`) runs all of them and builds
the shell with the reMarkable SDK. `tests/pen_replay.cpp` is the
replay program above, not a test by itself.
