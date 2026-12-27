# Changelog

All notable changes to Folio are recorded here, newest first.
`scripts/release.sh` moves the `[Unreleased]` section into a new
`## [<version>] - <date>` section at release time, and the release
workflow refuses a tag whose version has no section here.
The format follows [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

### Added

- **A newspaper** (`newspaper/`): the week's news in English, Hindi and Marathi
  as one PDF for the reMarkable 2. `./newspaper/refresh` replaces it. A tap on
  Refresh in the paper, and once a day by itself, fetches a new one from the Mac
  with Wi-Fi on only for that.
  Three letters at the top of every page change the size of the text at once;
  Folio opens the next paper in the size that was read last.
- **Links in a PDF** (reMarkable): a tap on a link to another page goes there.

### Fixed

- **reMarkable: fingers did nothing after a five-finger start** when the hand was
  still on the glass as Folio opened. Only the pen worked, and one processor core
  ran all the while. The launcher now keeps the touches back until the hand is off.
- **reMarkable: the pen opens the tools at the foot of a PDF page** also when it
  slips a little or comes right after writing; it used to leave a small mark.

## [0.3.0] - 2026-12-27

### Added

- **reMarkable 2: games.** A Games place in the bottom bar, with 41 quiet
  games for the finger or the pen, in four groups. Most have three levels, a
  game left half way waits for you, and nothing runs while nobody plays.
  - **Words:** Word wheel, Word ladder, Crossword, Word groups, Unscramble, Word
    search and Word rocket.
  - **Puzzles:** Double up, Sudoku, Traffic jam, Pipes, Star battle, Picture grid,
    Lights out, Slide, Bees, Code breaker, Maze and Number pyramid.
  - **Together,** for two to four at one tablet or against it: Tic tac toe, Big
    tic tac toe, Four in a row, Snakes and ladders, Ludo, Rich market, Chess,
    Checkers, Reversi, Mancala, Sea battle, Dots and boxes, SOS, Paper soccer,
    Race track, Draw and guess, Build a beetle and Pairs. In Word rocket and
    Code breaker a friend can hide the word or the code.
  - **Little ones,** with no reading needed: Join the dots, Odd one out, Spot the
    difference, Picture sudoku and the easiest of the others.

### Changed

- **reMarkable 2: PDF page turns.** A tap near either side of the
  page turns at once, on a zoomed page too. Only a tap nearer the middle waits
  0.3 s for a second one, which zooms.
- **reMarkable 2: PDF drawing ahead.** Pages are drawn ahead on a second,
  low-priority thread, so taps, drags and quick page turns do not wait for it.
  On a zoomed page the next step, the next page and its page map come first.
  Once you stop for a moment the whole page and then the whole next page are
  drawn ahead, where they are not too large, so moving and stepping over them
  need no drawing. A drag waits only briefly for a place
  that is not drawn yet.
- **reMarkable 2: sleep.** After 5 minutes without a touch or the pen, or at a
  short press of the power button, Folio puts the tablet to sleep. The power
  button brings back the same page, game or drawing. It does not sleep on
  a charger, with little battery left, or while a book is being sent. When it
  cannot sleep, Folio closes after 10 minutes, not 30, as the tablet's own
  sleep then takes over.
- **reMarkable 2: Wi-Fi.** Off while Folio is open and on only to send books to
  and from the phone. Closing Folio gives it back as you had it. In flight mode
  nothing is turned on unless you tap "Turn on Wi-Fi".
- **reMarkable 2: battery log.** `state/battery.log` notes the battery at each
  start, sleep and wake; `remarkable/scripts/battery-report.py` sums it up.
- **Kindle: page turns.** The next page, with its picture, and the chapters
  before and after are laid out while you read, so a turn finds them ready.

### Fixed

- **Kindle: very slow chapters.** Pictures are no longer decoded only to find
  where the pages of a chapter start, which could hold a page turn or a text
  size change for many seconds. A page drawn again does not decode its picture
  again.
- **reMarkable 2: moving a zoomed PDF.** Places the finger has already left are
  not drawn any more, so the page does not fall behind it.
- **reMarkable: page counting.** It waits while a finger or the pen is in use
  and for 1 s after, and a book left half counted keeps its counted chapters.

### Known issues

- **reMarkable 2: the 26 new games** were played to the end on a computer, not
  yet on a tablet. How the pen feels in them and how fast they answer there is
  still to be seen.

## [0.2.1] - 2026-12-25

### Added

- **`[reader] contrast` (0 to 3, default 2).** Black book body text is
  blended through a coverage curve that darkens thin strokes, so text
  reads crisper on the gray panel; 0 is the uncurved rendering. Body
  text only — menus, gray text, pictures and covers are unchanged.
- **reMarkable 2: `state/pen.conf`.** Every setting of the pen, the palm filter,
  the nibs and the panel's fast modes in one file, read again while Folio runs.
  `remarkable/scripts/pen-tune.py` changes it from the Mac, records a pen and
  replays the recording. The pen code is a module of its own,
  `remarkable/shell/pen/`.

### Changed

- **reMarkable 2: writing.** Ink no longer waits for full-page refreshes and
  does not flash at each lift. Contact is told from the rise of the pressure,
  so a pen that reports pressure in the air no longer draws there. A resting
  hand does not zoom the page. Lines are smoothed, with sub-pixel places. The
  pens are 0.5, 0.6 and 0.8 mm; writing made before keeps its width.
- **reMarkable 2: highlighter.** Pieces that follow each other become one
  highlight, and overlapping ones do not get darker, on screen and in exports.
- **reMarkable 2: page bar and movements.** The knob follows the finger, the
  small page comes when it rests, and movements are paced by the clock.
- **reMarkable 2: format.** Writing is stored in a finer format. Older files
  open as before; a file saved by this version cannot be read by 0.2.0.

### Known issues

- **reMarkable 2: a small mark can still show now and then when the pen is
  lifted.** Much rarer than in 0.2.0; to be looked at in a later version.

## [0.2.0] - 2026-12-25

### Added

- **reMarkable 2: Folio version 6.** The whole app is new, after prototype v6:
  - Home with the book you are reading and a pile of the next ones, All books
    with shelves, and Add books from a phone over Wi-Fi;
  - reading with a bar of menus (contents, bookmarks, highlights, text), three
    kinds of letters, eight sizes, and Hindi and Marathi;
  - PDFs with their margins cut away, zoom, and writing on them: pen,
    highlighter, eraser, undo, answer pages, and export as one PDF.
  - Places, highlights and settings of the older Folio are kept.

  Not yet verified on the tablet: everything here was tested on a computer
  only, the tablet's own program in an emulator too. The pen, the panel
  (ghosting, flashes), real speed, Wi-Fi sending and the five-finger start need
  the short check in `remarkable/docs/DEVICE_CHECK.md`. Known to be slow: PDFs
  that are colour scans of 300 dpi take several seconds a page the first time.
- **reMarkable 2: a kit to download.** Each release also holds
  `folio-remarkable-kit-<version>.tar.gz`: unpack it, `bash install.sh`,
  `bash run.sh`. It needs neither the repo nor `gh`. Its README says how to add
  books, start Folio with five fingers and go back to the stock UI. The Kindle
  kit and binary are unchanged; `SHA256SUMS` covers all three.
- **reMarkable 2: live ink with tools.** The pen's width, the highlighter and
  the eraser, in up to four areas of the page. A stroke drawn while the page is
  being redrawn no longer disappears for a moment.
- **reMarkable 2: Home, All books and Add books as in v6.** Real covers, made
  between touches; notes, writing and the place in a book follow it to another
  shelf, stay when the file is removed, and come back when the same file is sent
  again. Pressed buttons show it at once.
- **reMarkable 2: Folio on a computer.** `host_run.py` runs the core with
  touches, pen strokes and screenshots, `make_fixtures.py` makes the
  prototype's library, `compare.py` compares pictures. The shell itself can
  also be built and tested on a computer.
- **reMarkable 2: checked against the prototype.** `check_states.py` drives
  the core to all 77 states of prototype v6 and puts them side by side,
  `soak.py` gives it random input over broken files and kills it now and then.
- **Wi-Fi battery saving on Get books.** A failed start (no address in
  30 s, Wi-Fi would not turn on, server would not start) turns Wi-Fi off
  at once instead of leaving it on; Try again retries with a fresh wait.
  With the server ready, 3 minutes without activity (touch, page load,
  upload bytes, finished upload) stops the server and turns Wi-Fi off,
  staying on Get books with "Wi-Fi is off to save battery" and Try again.
  Slow uploads are never cut while bytes arrive; stalled ones go idle-off.
  The No Wi-Fi text now also says to check airplane mode is off (Folio
  never touches airplane mode itself).
 Stopping the server now drains queued events first, so a book
  finishing as Wi-Fi stops is still logged, toasted and scanned; and
  upload bytes (not page loads) hold the 10-minute soft sleep off
  while a slow upload is still receiving.
- **v6 UI** (DESIGN v11, prototype `folio-v6.html`). The Library has a cover
  grid of six tiles a page, a keep-reading card, a Menu sheet, Move or
  delete mode and, in landscape, a side bar. Get books shows a QR code and
  the upload address. The reader has touch zones, swipe, pinch for text size
  or PDF zoom, a progress slider, a Chapters sheet, a Letters sheet, a
  first-run tip, and an end screen with Read again and More books.
- **Covers.** Book covers are read on a background thread and cached in
  `state/covers/`. A book with no cover gets one of four drawn covers. A
  damaged book does not stop the library.
- **Kids lock.** Hides Wi-Fi, the Menu button, the long-press sheets, Move,
  Delete and Exit to Kindle. Holding the lock button for 3 s unlocks, and so
  do ten taps on it in a row (each within 3 s of the last). It is not saved.
  A restart unlocks, but nobody can restart the device while Exit is hidden,
  so these are the way out. Unverified on the panel: RUNBOOK test 21.
- **Hindi and Marathi.** Devanagari text with Noto Serif Devanagari, Noto
  Sans Devanagari and Baloo 2 (Kids). Devanagari runs are shaped with
  harfrust. Fonts are OFL-1.1.
- **Kids and clear faces.** Andika (Kids) and Noto Sans (Clear) for reading,
  chosen in the Letters sheet, with close or wide lines.
- **Partial refresh.** Page turns and most small changes use GC16 partial
  refresh. A full refresh happens every `[display] full_every` page turns
  (default 6, range 1 to 50), and on opening a book, sleep, wake, rotation
  and screen changes (DESIGN §7.4).
- **Finished books.** `library.json` keeps a `finished` flag, set when the
  reader reaches the end of the book.
- **Clock and battery.** Local time (12-hour, no AM or PM) in the status line
  of the Library and the reading menu, and a battery with a charging mark.
  The reader footer shows a battery at 10% or less, unless charging.
- **Config keys.** `[reader] font` and `spacing`, `[display] full_every`,
  `[ui] tip_seen`, and `[power]` in the sample file. A value outside its
  choices takes its default, with a warning in the log.
- **Justified text.** Body text is justified up to 30 px (not Kids or
  Devanagari).
- **Landscape mode.** The Turn button on the Library's top bar turns the
  whole UI to landscape (the device turned clockwise, 800 x 600) and back.
  The screen is drawn turned in software and touches are mapped back.
  Saved as `[display] orientation` in `config.toml`. `folio render --landscape DIR`
  writes the landscape screens. Host-tested; the on-device check is RUNBOOK
  §7.4 test 15 (verify).
- **Real sleep (guarded by the charger-wake pass note).** Soft sleep
  escalates after 30 minutes idle to a real suspend when `[power]
  real_sleep` is on (default true; false or malformed means off) and a
  valid `state/charger-wake-ok` note from the one-off device test is
  present (`v1 usb <5..=284> <running kernel> <date>`; missing,
  unreadable, malformed or mismatched locks Folio to soft sleep, logged
  once). Every guard (valid note, no external power, PMIC charger wake
  enabled, keep-awake reads 1, `mem` listed, nothing uploading, drive
  home, no finger down) must confirm immediately before one `mem` write
  to `/sys/power/state`, after saving the position and library, showing
  "Plug in the charger to wake", settling the panel, Wi-Fi off and
  sync. On resume, external power is polled for up to 5 s (the PMIC
  interrupt precedes `bd7181x_ac/online` by ~1 s); a charger then, or
  appearing later while the sleep screen is up, wakes Folio fully
  (full refresh, place kept) and is not counted unexpected. An
  unexpected wake gets a 60 s tap window; 3 in an hour stay in soft
  sleep. RUNBOOK §7.4 tests 34-38 (verify). The lipc suspend stays
  unused and `preventScreenSaver` 1 always, including after exit.
- **Keep-awake read-back and guardian.** Folio sets powerd's
  `preventScreenSaver` to 1 at start, reads it back, and re-asserts it every
  60 s. Soft sleep only (sleep frame, Wi-Fi off, upload server stopped, bounded
  input wait so a USB plug-in is seen), never a suspend. The power button
  on this Kindle is physically broken (AGENTS.md).
- **No-SSH device session.** Installs and logs move over USB instead of
  SSH: `scripts/stage-device-kit.sh` stages a kit (binary, scriptlets,
  fixture books, MANIFEST.txt), `scripts/copy-to-kindle.sh` copies it to the
  Kindle volume and pulls logs back, and the "Folio install" scriptlet
  copies `folio.new` into place on the device.
- **Read-only probes.** Scriptlets for device facts, power and sleep
  (including powerd and Hall-sensor events), USB state, Wi-Fi and SSH/USB
  network, so device facts can be filled in from the Kindle itself.
- **CI and releases.** Host fmt/clippy/tests, ARM build with a shared
  soft-float/no-INTERP check (`scripts/verify-arm-binary.sh`), cargo deny,
  and launcher guards (`scripts/check-scriptlets.sh`); tag-driven draft
  releases with a device kit (see `docs/device/RELEASE.md`).

### Changed
- **reMarkable 2: Folio opens at Home.** Continue opens the last book. A last
  book that cannot be read no longer stands in the way.
- **reMarkable 2: small corrections.** A pen stroke lands where the pen was
  while a page is still being redrawn. A highlight drawn past the end of a
  short line stays on that line. No ribbon on a page because of a bookmark
  further on. A PDF called "untitled" or "Microsoft Word - x.docx" shows its
  file name. The Text sheet opens where it was left.
- **Devanagari shaping uses harfrust.** It replaces the unmaintained rustybuzz
  (RUSTSEC-2026-0206). Glyph positions and rendered pages are unchanged, and
  shaping is about twice as fast.
- **Security: dependency updates.** serde_json 1.0.157, zip 9.0.5 and serde
  1.0.230 (the yanked serde crates) fix the advisories `cargo deny` reported
  against serde_json and zip; the minimum versions are raised in Cargo.toml.
- **Reader saves after the page is shown.** A page turn (and a jump, the
  slider or a text size change) draws and sends the new page before the
  reading place is saved; the place is applied in memory and `library.json`
  is written on a tick, and at once on book close, soft sleep, USB export
  and exit.
- **PDF region rendering and raster cache.** At high zoom only the
  visible region is rendered. A bounded 16 MB cache keeps PDF rasters, so
  turning or zooming back reuses one instead of rendering it again.
- **Next PDF page prepared when idle.** After an idle tick the reader warms
  and rasterises the next PDF page, at most one page ahead and never while
  asleep or with a finger down.
- **Faster PDF resampling.** The scalar drawing path computes its spans
  once per draw instead of per pixel; the output is unchanged.
- **Page counting no longer blocks taps.** An EPUB's chapters are counted
  in short slices across ticks, and no background work runs while a finger
  is down.
- **Perf summary in the log.** Page turns, zooms, pans, pinches, jumps and
  text resizes keep their timings in memory and write one summary line per
  action kind to `log.txt` on book close, soft sleep, USB connect and exit,
  never on each turn. `wait_prev` is the time waiting for the previous
  panel update plus pack and send; `gesture` is the time from gesture
  handled to frame sent.
- **Deferred display update wait.** `KindleFb::present` waits for the
  previous `MXCFB_WAIT_FOR_UPDATE_COMPLETE` marker just before the next
  framebuffer write instead of blocking after every update. The kernel wait
  is 5 s; a timed-out wait is retried once. If the retry also times out the
  marker is dropped, noted, and the next frame is sent as a full refresh
  (one lost marker no longer blocks every later frame), while the present
  still returns the wait error so a genuinely dead display reaches the app's
  `MAX_PRESENT_FAILURES` guard. A partial update counts as successful only
  when its completion wait succeeds, and a failed partial send is still
  retried as a full one. `Display::wait_idle` was added (default no-op;
  `MockDisplay` records calls) for the app to settle the panel before soft
  sleep or exit, and `Drop` waits for a pending marker before unmapping.
- **Faster Kindle build.** The ARM binary is built for
  `armv7-unknown-linux-musleabihf` (`-Ctarget-cpu=cortex-a9`) at
  `opt-level = 3` instead of soft-float `musleabi` at `opt-level = "s"`.
  f32 maths now uses VFP instructions instead of `__aeabi_*` software
  calls. Static binary with no interpreter, so the hard-float ABI is
  self-contained; the launchers and installer refuse unless `/proc/cpuinfo`
  lists `vfpv3` and 32 D registers (`neon` or `vfpd32`).
- **VFP preflight in the launchers.** `folio-install.sh`, `folio-launcher.sh`
  and `folio-m1.sh` read the `Features` line of `/proc/cpuinfo` and refuse
  with a clear message (install exit 1, launchers exit 7) unless it lists
  `vfpv3` and (`neon` or `vfpd32`): the release binary uses VFPv3 scalar
  instructions and d16-d31 (0 NEON instructions, 0 half-precision
  conversions). An unreadable cpuinfo also refuses. The check runs before the new
  binary is executed and before `lab126_gui` is stopped, so a Kindle (or
  kernel) without VFP keeps the stock UI and never crashes.
- **Safety toasts.** The keep-awake toast now reads "Keep-awake not confirmed.
  Menu, then Exit to Kindle." A toast too long for the title line is wrapped
  into a band under the bar, so it is never cut. Under the Kids lock the lock
  goes off first, since the Menu is hidden.
- **Soft sleep wakes on any touch.** A tap, long press, long hold, swipe or
  pinch wakes it. A release and the power button do not.
- **Name bubble.** A release, a tap, a swipe, a pinch end, sleep, wake or a
  USB plug-in always clears the bubble and the press in progress.
- **USB screen.** A tap redraws it. A plug-in drops any sheet, menu, pick
  mode, bubble or tip.
- **Library.** A long press on a tile in Kids mode opens it as a tap does.
  Move keeps the library on the same page. Up keeps Move or delete mode on.
  The 123 key gives a capital at an empty name, as the prototype does.
- **Uploads.** A file received as Done is pressed is logged and toasted.

- **Sleep.** Soft sleep starts from the Sleep button (Menu sheet or the
  reading menu) and from idle time (`[power] sleep_after_minutes`, default 10).
  The top-left corner tap is gone. The power button does nothing; a press is
  only logged. The sleep picture reads "Tap to wake". A tap, a long press or a
  swipe wakes it.
- **Library navigation.** Turn, Wi-Fi and Menu are in the top bar. Exit to
  Kindle is in the Menu sheet. Long-press opens a sheet for a book or folder.
- **Toasts.** Good news has a tick ("✓ Made", "✓ Moved", "✓ Deleted",
  "✓ Locked", "✓ Unlocked"). Other messages have none (for example
  "Uploaded <name>"). Toasts stay until the next touch.
- **Text size.** Eight steps from 20 to 56 px (was 18 to 48). The default is
  still 26.
- **PDF zoom.** Steps of 100, 125, 150, 200, 250 and 300% for the buttons.
  Pinch sets any zoom from 1x to 3x. Pan by swipe when zoomed.
- **Margins.** Reader side margin 12 px (was 40) and top margin 6 px (was 48).
  An old `margins = 40` in `config.toml` without `margins_v2 = true` is read
  as 12 and written back with the marker.
- **Reader footer.** The minutes left in the chapter (at 150 words a minute)
  on the left, and the place in the whole book ("12 / 240") on the right. The
  chapter title is gone. A PDF has no footer. While an EPUB's chapters are
  still being counted, the place reads "Ch 3/12 · 2/18".
- **Get books.** Step 3 names the reading formats EPUB, PDF, MD and TXT.
- **Upload limits.** EPUB and `.zip` up to 50 MB, PDF up to 32 MB, `.md` and
  `.txt` up to 10 MB.

### Removed

- The corner sleep tap and the centre-tap bar in the reader.
- The "Sleeping" text on the sleep picture, and the v2 "Created", "Moved to"
  and "Deleted" toasts.
- The v2 reader title strip and the PDF pan pad. The footer shows the place
  in the whole book ("12 / 240") once the pages are counted; until then the
  chapter form ("Ch 1/3 · 1/2").

Nothing in this section has been run on the Kindle. The acceptance tests are
in RUNBOOK §7.4.

## [0.1.0] - 2026-12-21

The v1 candidate on `main` up to the repository tidy-up at `3682f83`
(docs under `docs/design`, `docs/device`, `docs/sessions`; launchers under
`launchers/`; CI under `.github/workflows/`). Not tagged or released on
GitHub at the time; recorded here as the baseline the next release bumps
from.

### Added

- **Library, reader and upload.** EPUB (2 and 3), PDF, Markdown and plain
  text readers with fixtures and end-to-end tests for all four formats;
  folders, Move, New folder and delete in the library; Wi-Fi upload from a
  phone; PDF fit-to-page and zoom; EPUB chapter navigation with whole-book
  page counts.
- **Power behaviour.** Soft sleep and keep-awake as above: `preventScreenSaver`
  stays 1 after Folio exits, launchers set it again before starting the
  stock UI, and nothing ever calls a real suspend.
- **USB drive mode.** Plugging in USB wakes Folio from soft sleep, pauses
  writes while the Mac has `/mnt/us`, and rescans books and config on eject
  (inert until the USB state node is verified on the device).
- **Scriptlets and ARM build.** WinterBreak/KUAL launchers under
  `launchers/`; a static ARMv7 musl build checked with `readelf`/`file`,
  using soft-float EABI5 as the Kindle requires.
- **CI.** Host fmt, clippy and tests, the ARM build, and cargo deny, in
  `.github/workflows/ci.yml`.
