# Architecture

Two programs run on the tablet:

- `folio-shell` (C++, Qt Quick, `remarkable/shell/`): owns the screen, touch
  and pen. Draws live ink. Starts the core and quits when the core ends.
- `folio-remarkable` (Rust, static musl, `crates/folio-remarkable/`): library,
  parsing, layout, notes. Never opens a device file.

`folio-remarkable` depends on `folio-doc`, `folio-parse` and `folio-layout`
only. It must not depend on `folio-app` or `folio-hal`: that keeps the Kindle
suspend code out of it by construction. CI checks both facts.

## Start-up

The shell creates a private directory (mode 0700) under `$XDG_RUNTIME_DIR` or
`/run`, with a frame file and a listening unix stream socket in it, then
starts the core with:

- `FOLIO_SOCKET`: socket path
- `FOLIO_FRAME`: frame file path
- `FOLIO_ROOT`: data folder, default `/home/root/folio` (books in `books/`,
  state in `state/`)

The frame file is exactly `width * height` bytes: 8-bit gray, 0 black, 255
white, no padding, top-left first, portrait 1404x1872. Both sides map it
shared.

## Messages

Every message is 32 bytes, little-endian: eight 4-byte fields. Field 0 is
the type (u32); fields 1 to 7 are i32 and are 0 when unused. An unknown type
is ignored. A short read or a wrong version ends the session.

| Type | From | Name | Fields 1.. |
|---|---|---|---|
| 1 | core | HELLO | version (1), flags (1: PRESENT field 7 counts PEN ups; 2: PEN fields 6/7 are sub-pixel places) |
| 2 | shell | READY | version (1), width, height, ppi (226) |
| 3 | core | PRESENT | seq, x, y, w, h, mode (0 content, 1 full clean, 2 fast UI, 3 animation step), pen ups |
| 4 | shell | PRESENTED | seq |
| 5 | shell | TOUCH | phase (0 down, 1 move, 2 up, 3 cancel), id, x, y, time ms |
| 6 | shell | PEN | phase (as TOUCH), x, y, pressure, time ms, x*256, y*256 when the core's HELLO asks (else 0, whole pixels) |
| 7 | core | INK | 0 off, 1 this rectangle only, 2 one more rectangle; x, y, w, h; style; width |
| 8 | core | QUIT | 0 |
| 9 | shell | STOP | 0: save and exit; the shell waits up to 5 s |
| 10 | core | TOUCHAREAS | 0 none, 1 this rectangle only, 2 one more rectangle; x, y, w, h |
| 11 | core | ACTIVE | 0: the phone page is open or a PDF is being made; counts as a touch for the idle exit |
| 12 | shell | SLEEP | reason (0 idle, 1 power button): save and show the rest screen |
| 13 | core | ASLEEP | 1 = saved and the rest screen has been PRESENTED; 0 = busy (phone page open, PDF being made), do not sleep |
| 14 | shell | WAKE | 0 slept and woke, 1 did not sleep (refused or failed); seconds slept |

While asleep, touches do nothing until WAKE, which brings back the screen that
was up with a full clean PRESENT.

The version stays 1: every later field was 0 before, and 0 means what it meant.
Type 10 is a new type, not a new INK field value: an older shell ignores
unknown types (and simply keeps the old palm behaviour), while an older
`LiveInk::set` would read any INK value other than 2 as a new first ink area
with garbled style and width.

### PRESENT modes

| Mode | Use | With screen modes on (verify) |
|---|---|---|
| 0 content | page turns, text, pictures | Content |
| 1 full clean | first screen, a new book, a screen full of ghosts | Content, then clear ghosting |
| 2 fast UI | sheets, buttons, highlights, a sweep's changed lines | Ui |
| 3 animation | a step of movement (a slider, a drag). Always end with 0 or 2 | Animation |

Screen modes are **on by default**: pen.conf `screen_modes = 1` (the
default written on first run) turns them on at start-up, and
`folio-shell --screen-modes` forces them on from the command line.
They map the modes above through `EPScreenModeItem`, which
reMarkable does not document (verify on the panel). Setting
`screen_modes = 0` in pen.conf counts from the next start; setting
it to 1 while Folio runs enables them at once (the plan replays its
placements). With screen modes off, the shell only logs the mode and
Qt's e-paper plugin chooses the refresh.

### Live ink

The shell draws the stroke itself while the pen is down. INK says where and how:

- Areas: up to 4 rectangles. INK 1 sets the first one and the style and width;
  INK 2 adds one and changes neither. So an open sheet or a bar can lie between
  two areas. A stroke stays inside the area it starts in. Outside every area
  the pen is reported but draws nothing.
- Style 0 pen: black. 1 highlighter: gray 187, only ever darkens. 2 eraser: the
  pen is reported, nothing is drawn.
- Width: screen pixels, 1 to 200. 0 is the default (pen 4, highlighter 36).
  The core sends the tool's width times the zoom, and sends INK again after
  every zoom.
- Places are sub-pixel (the digitiser is ~11 codes per pixel; whole pixels
  stair-stepped visibly) and smoothed with a one-euro filter that the shell
  and the core run identically (pen/ink.h `SmoothAxis`, `ink.rs` `Smooth`),
  so the live line and the stored stroke are the same points. Segments are
  drawn with the core's capsule coverage, anti-aliased; on lifting the line
  is finished to the pen's true last place. Measured on a recording: the
  smoothed place ends 0.65 px (median) behind the pen at writing speeds.

In Rust: `Msg::ink_tool(&rects, style, width)` makes the messages.

A PRESENT replaces live ink, but the core may have drawn that picture before it
heard of the newest stroke. So the core counts the PEN ups it has read and puts
the count in PRESENT field 7 (`Link` does this by itself). The shell draws the
strokes after that count, and the one being drawn, again on top. A core without
the HELLO flag gets the old rule: only the stroke being drawn stays.

### Writing mode

While writing, the hand must do nothing except on the bars and with two fingers
(zoom). The core decides this: it knows which mode is on and where the bars
are. The shell sends every touch as before, with palm rejection as below, and
has no writing mode of its own. All of it lives in the pen module
(`remarkable/shell/pen/`, see its README): `PenSurface` owns the detector,
live ink, mode plan, settle timer, pen.conf reloading, tracing and the palm
filter, and PageView only forwards the page image, touch points and the
core's PRESENT/INK messages to it.

## Games

`crates/folio-remarkable/src/games/` holds the games: rules and drawing, no app
types; `games/README.md` says how to add one. `screens/games.rs` draws the
Games page (a place in the bottom bar) and the page of a game with its cards;
`app/play.rs` runs them. There are 41, in four groups on the Games page: Words,
Puzzles, Together (for two or more, most of them against the tablet too) and
Little ones (no reading needed); a game may stand in two. Parts of some games
come from other projects: `games/THIRD_PARTY.md`, in the kit as
`licenses/GAMES.md`.

- A game draws inside one rectangle, `BOARD`. A finger or the pen that comes
  down there belongs to the game until it lifts; a second finger is ignored.
- No INK is set on these screens, so the pen is reported and draws nothing
  (see Live ink), and it plays like a finger.
- No timers, animation or ACTIVE messages: nothing happens without a touch,
  so the 10 minute idle exit works. A drag is presented in the fast UI mode,
  at most every 100 ms.
- `state/games.json` (its own file, written like `state.json`): the group
  shown, and level, wins, plays and the waiting game for each. Written when a screen is left, on STOP
  and otherwise at most every 5 s. A broken file is a fresh start. A panic in
  a game drops its save and shows the Games page.

## Battery and time

The core reads both itself (`folio-remarkable/src/device.rs`), only when it
draws them, and never writes:

- `battery_percent()`: `/sys/class/power_supply/max77818_battery/capacity`
  (docs/FACTS.md). Missing or not a number from 0 to 100: `None`, and the screen
  leaves it out. `FOLIO_BATTERY_DIR` names another folder, for tests.
- `local_now()`: the clock and time zone of the system. `FOLIO_NOW` (Unix
  seconds) sets it, for tests.

## Frame rule

The core writes the frame, sends PRESENT, and does not touch the frame again
until the PRESENTED with the same seq. The shell copies the rectangle out of
the frame before it sends PRESENTED, so PRESENTED means "copied", not "visible
on the panel". The shell clips every
rectangle to the page. A PRESENT that clips to nothing copies nothing but still
gets its PRESENTED.

Palm rejection (`shell/pen/palm.h`, no Qt; zoom only when the pen is away):
inside an INK area a touch that begins while the pen is in range, or within
`palm_ms` (2000) after, is ignored for its whole life; a contact larger than
`palm_size` (48 page px by default, 0 = off) and any second contact
beside one are ignored there too. Buttons floating inside an INK area (Undo
and Writing tools after writing outside Write mode, Show question and the
page map in Write mode) are named in TOUCHAREAS messages -- sent only when
they change -- and a touch beginning there is judged as outside: pen_quiet_ms
and no size rule (grown() never takes it back), while a palm resting on the
button still does nothing while the pen is in range. The pen keeps tapping
them as before; this is touch-only. Outside the INK areas (bars, buttons,
sheets) the old rule stands as the first case above. Either way a touch in
progress is cancelled when the pen arrives, and the core then puts the page
back exactly as it was before the gesture, presenting only what differs
(one small rectangle for a cancelled zoom label, the drag preview's box for
a cancelled drag) and none when no preview was shown. Palm rejection uses inRange, never contact.
Contact size comes from Qt's evdev handler: `ABS_MT_TOUCH_MAJOR` as a square
`ellipseDiameters` (an absent major reads 8x8) and normalised pressure;
minor, orientation and tool type are dropped by Qt (verify on device).
PEN is sent only for real contact, decided by
`contact.h` (`shell/pen/`, no Qt) in one of two modes set by `pen.conf`:

- `rise` (default): the owner's pen reports BTN_TOUCH always and ~3300-3900
  pressure in the air, and its distance while writing overlaps hovering, so
  neither absolute pressure nor height says contact. The shell tracks the
  hovering pressure baseline (falls fast, rises slowly, not in contact) and
  calls down at +130 over it, or at once at saturation (4000+); up under +60,
  under 25% (`peak_fall_pct`) of the stroke's peak rise, or past the distance
  gate. Median-of-3 filtering, a 15 ms (`bridge_ms`) gap bridge and backfill
  to the start of the rise keep
  light strokes whole. A pen landing saturated before any baseline exists
  still goes down; a light first touch with no baseline cannot be told from
  hover until the pressure changes.
- `height`: the old rule (BTN_TOUCH, pressure and distance thresholds).

Every number is in `state/pen.conf` under `--root` (`pen/pen_config.h`), re-read
live between strokes and tunable from the Mac with `scripts/pen-tune.py`,
whose `record` writes the pen and touch (`pt_mt`) streams together and whose
`replay` runs a pair of recordings through the same `contact.h` and
`palm.h`. The file also
carries the core's nib widths (`nib_1_mm`, `nib_2_mm`, `nib_3_mm`,
`highlighter_mm`), which the shell carries through unused. Five fingers
held for 2 s quit the shell, whatever the core does.

## Ways out

`xochitl`, which puts the tablet to sleep by its own timer, is stopped while
Folio runs. So the shell sleeps itself (next section), and Folio must still
always end and give `xochitl` back:

- Idle exit: after 10 minutes with no touch or pen contact
  (`folio-shell --idle-minutes N`, 0 = never) the shell quits normally: STOP,
  the core saves, exit 0. A hovering pen does not count as contact.
- Five fingers held for 2 s. This needs only the shell's GUI thread.
  A hung core cannot block it: the finger count is taken before anything is
  sent, sends never block (bounded queue), and the shutdown waits are bounded:
  0.2 s to flush STOP, 5 s for the core, 1 s after terminate, 1 s after kill.
- Watchdog: the GUI thread pings systemd every 15 s (`WatchdogSec=60`). If it
  hangs, systemd kills the shell.

In each case the unit's `ExecStopPost` starts `xochitl` again.

## Sleep

Only the shell suspends the tablet, and only with `systemctl suspend`
(`shell/sleeper.h`; the decisions are in `shell/sleep_policy.h`, host-tested).
The core and the kit scripts never do, and the Kindle suspend code is never
linked in.

- When: 5 minutes with no touch or pen contact (`--sleep-minutes N`; 0 = never,
  the button included), or a short press of the power button (down and up within
  1 s; the key is read, not grabbed).
- Only if the charger/USB `online` reads 0 and the battery reads 10 % or more.
  A failed read means no sleep. On external power nothing changes: the idle
  exit applies.
- Steps: SLEEP, ASLEEP 1 within 5 s, 1.5 s for the panel, the checks again, a
  wake alarm 24 h ahead written and read back, `systemctl suspend`. A touch
  before the last step cancels it (WAKE 1).
- Wake: seen as `CLOCK_BOOTTIME - CLOCK_MONOTONIC` growing by 1 s or more. The
  alarm is cleared, WAKE 0 is sent, the idle exit counts from now. Keys are
  ignored for 3 s. A power key event around the wake means the owner woke it: a
  contact, so the full idle time comes next. With no key and no contact since
  the wake (charger, stray), the next sleep is after 1 minute; after 6 such wakes in a row Folio quits instead. It also quits if
  the 24 h alarm woke it, or the battery is under 10 % with no power.
- Failure: no good alarm, `systemctl` fails or no sleep within 20 s: WAKE 1, and
  no more automatic attempts this session (the button still tries). The idle
  exit then applies.
- A power key during `systemctl suspend` with no sleep 3 s later: WAKE 1, not a
  failure.
- After the 20 s limit or that key, the queued suspend may still happen: the
  alarm stays set, and a late sleep is handled as a wake before the next key
  press or idle check.
- Every quit clears the alarm the shell set, except while a `systemctl
  suspend` is under way or may still happen and no resume was seen: the alarm
  only wakes the tablet.
- Test on the tablet: `--sleep-test N` (10 to 600) sets the alarm N s ahead,
  allows external power and takes that wake as an ordinary one;
  `--sleep-seconds N`, only with it, replaces the sleep minutes. Every step is
  logged as `sleep: ...`.

## Milestones

1. Read: book list, open EPUB, Markdown and text, turn pages, text size,
   remember the place. Pen ignored.
2. Highlight: pen stroke over text marks the words; stored as text position
   plus quote.
3. Open-book mode (landscape, two pages) and PDF. PDF needs `book.rs` moved
   out of `folio-app` into a shared crate first.
