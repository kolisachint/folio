# Changelog

All notable changes to Folio are recorded here, newest first.
`scripts/release.sh` moves the `[Unreleased]` section into a new
`## [<version>] - <date>` section at release time, and the release
workflow refuses a tag whose version has no section here.
The format follows [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

### Added

- **v6 UI** (DESIGN v11, prototype `folio-v6.html`). Library with a cover
  grid (six tiles a page), a keep-reading card, a Menu sheet, Move or
  delete mode and a landscape side bar. Get books has a QR code and the
  four formats. The reader has touch zones, swipe, pinch for text size or
  PDF zoom, a progress slider, a Chapters sheet, a Letters sheet, a
  first-run tip, and an end screen with Read again.
- **Covers.** Book covers are read on a background thread and cached in
  `state/covers/`. A book with no cover gets one of four drawn covers. A
  damaged book does not stop the library.
- **Kids lock.** Hides Wi-Fi, Menu and the long-press sheets. Hold the lock
  to unlock. It is not saved, so a restart unlocks.
- **Hindi and Marathi.** Devanagari text with Noto Serif Devanagari, Noto
  Sans Devanagari and Baloo 2 (Kids). Devanagari runs are shaped with
  rustybuzz. Fonts are OFL-1.1.
- **Kids and clear faces.** Andika (Kids) and Noto Sans (Clear) for reading,
  chosen in the Letters sheet, with close or wide lines.
- **Partial refresh.** Page turns and most small changes use GC16 partial
  refresh. A full refresh happens every `[display] full_every` turns
  (default 6, 1 to 50), and on opening a book, sleep, wake and rotation.
- **Finished books.** `library.json` keeps a `finished` flag. Reaching the
  end marks the book; opening it again starts from page 1.
- **Clock and battery.** Local time in the status line, a battery with a
  charging mark, and a low-battery mark in the reader footer.
- **Config keys.** `[reader] font` and `spacing`, `[display] full_every`,
  `[ui] tip_seen`, and `[power]` in the sample file. Unknown values take
  their default with a warning.
- **Justified text.** Body text is justified up to 30 px (not Kids or
  Devanagari).

- **Landscape mode.** A rotate button on the Library's top bar, left of
  Wi-Fi Upload, turns the whole UI to landscape (device turned clockwise,
  USB port on the left, 800 x 600) and back. Frames are turned in software
  and touches mapped back; the framebuffer rotation is not changed. EPUB,
  TXT and Markdown re-lay out and keep their place; PDF fits the width and
  scrolls a screen per tap before turning the page. Saved as
  `[display] orientation` in `config.toml`. `folio render --landscape DIR`
  writes the landscape screens. Host-tested; on-device check is RUNBOOK
  §7.4 test 15 (verify).
- **More page, less margin.** Reader side margin 12 px (was 40), top 14
  (was 48), a 26 px footer with 17 px labels; PDF view 600 x 770 (was
  688) and 800 x 570 in landscape. An old `margins = 40` in config.toml
  without `margins_v2 = true` is read as 12 and written back with the
  marker. The landscape Library shows 5 rows.

- **v2 UI behaviours.** Library folders with Move and New folder, delete
  with confirmation, and the bold v2 screens; reader menu with title strip
  and whole-book EPUB page counts; PDF zoom with pan pad and Fit-to-page;
  font steps for Markdown and plain text; Wi-Fi upload into a folder picked
  on the upload page. Host-tested and screenshot-checked; on-device
  acceptance is still outstanding for most of it (RUNBOOK §7.4).
- **Keep-awake read-back and guardian.** Folio sets powerd's
  `preventScreenSaver` to 1 at start, reads it back, and re-asserts it;
  soft sleep only (sleep frame, Wi-Fi off, upload server stopped, bounded
  input wait so a USB plug-in is seen) — never a suspend. The power button
  on this Kindle is physically broken (AGENTS.md).
- **No-SSH device session.** Installs and logs move over USB instead of
  SSH: `scripts/stage-device-kit.sh` stages a kit (binary, scriptlets,
  fixture books, MANIFEST.txt), `scripts/copy-to-kindle.sh` copies it to the
  Kindle volume and pulls logs back, and the “Folio install” scriptlet
  copies `folio.new` into place on the device.
- **Read-only probes.** Scriptlets for device facts, power and sleep
  (including powerd and Hall-sensor events), USB state, Wi-Fi and SSH/USB
  network, so device facts can be filled in from the Kindle itself.
- **CI and releases.** Host fmt/clippy/tests, ARM build with a shared
  soft-float/no-INTERP check (`scripts/verify-arm-binary.sh`), cargo deny,
  and launcher guards (`scripts/check-scriptlets.sh`); tag-driven draft
  releases with a device kit (see `docs/device/RELEASE.md`).

### Changed

- **Sleep.** Soft sleep starts from the Sleep button (Menu sheet or the
  reading menu) and from idle time. The top-left corner tap is gone. The
  power button does nothing; a press is only logged. The sleep picture
  reads "Tap to wake".
- **Library navigation.** Turn, Wi-Fi and Menu are in the top bar. Exit to
  Kindle is in the Menu sheet. Long-press opens a sheet for a book or
  folder, and Move or delete mode is in the Menu sheet.
- **Toasts.** Short ✓ texts (for example "✓ Moved", "✓ Deleted") replace
  the v2 texts with names. Toasts stay until the next touch.
- **Text size.** Eight steps from 20 to 56 px (was 18 to 48). The default is
  still 26.
- **PDF zoom.** Steps of 100, 125, 150, 200, 250 and 300%, with pinch
  between them and pan by swipe. The 3 by 3 pan pad is gone.
- **Reader footer.** Minutes left and the place. The chapter title is gone.
- **Get books.** Step 3 names all four reading formats: EPUB, PDF, MD and TXT.
- **Landscape.** A side bar and grid in the Library and a rail for the
  reading menu. A PDF fits the width in landscape.

### Removed

- The corner sleep tap, the select box and the action row in the Library,
  and the centre-tap bar in the reader.
- The "Sleeping" text on the sleep picture, and the v2 "Created", "Moved to"
  and "Deleted" toasts.
- The "Removed <title>" message line (replaced by toasts).

Not yet run on the Kindle: RUNBOOK §7.4 tests 16 to 27 (partial refresh,
gestures, Kids lock, covers, Devanagari, clock, charging mark, binary size).
The app state machine still runs the v2 screens until it is wired to the v6
views.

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
