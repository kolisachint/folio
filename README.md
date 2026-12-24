# Folio

Own Rust software for a jailbroken Kindle 8th gen (2016, KT3).

It reads EPUB, PDF, Markdown and plain text. It receives files from an iPhone over Wi-Fi.

Its power button is broken, so Folio suspends the device only on the one
guarded real-sleep path (30 min idle, charger wake confirmed by the pass
note; see AGENTS.md). Instead of a power-button sleep:

- **Soft sleep.** Folio shows a sleep picture, turns Wi-Fi off, stops the upload server and waits for input. On Get books, Wi-Fi also turns itself off at once if it cannot start, and after 3 minutes without activity (Try again brings it back). The Sleep button (Menu sheet or the reading menu) and idle time (`[power] sleep_after_minutes`, default 10) start it. A tap, a long press or a swipe wakes it. The power button does nothing. A USB plug-in is seen only after the USB probe fills `USB_STATE_PATH` on the device (FACTS.md).
- **Keep-awake.** Folio sets powerd's `preventScreenSaver` to 1 at start and never resets it. The launchers set it to 1 again before they start the stock UI, so the stock UI does not auto-suspend either (`[power] keep_awake`, default true).

- **USB drive mode.** Once the USB state node is set on the Kindle, plugging the Mac in wakes Folio from soft sleep and shows "USB connected" and "Eject on the Mac to continue." While the Mac has the drive, Folio writes nothing to `/mnt/us`, and uploads in flight stop writing. The upload server stays off after eject until Get books is reopened. Eject, and Folio rescans `books/` and re-reads `config.toml`. Until `USB_STATE_PATH` is set (verify; kindle/docs/FACTS.md) the feature is inert and USB is never seen as connected.

The rules are in AGENTS.md. Do not weaken them.

## Status

The v6 UI (DESIGN v11, prototype `docs/design/prototype/folio-v6.html`) is
wired into the app: the app state machine draws the v6 views. It is host-tested
(unit tests, golden renders and the PNG screens from `folio render`). Nothing
here has been run on the Kindle yet. The device acceptance tests are in
RUNBOOK §7.4.

What v6 brings:

- **Library.** A cover grid of six tiles a page with a keep-reading card, folders, Move or delete mode, a Menu sheet, Kids lock, and a landscape side bar. Covers are read in the background, so a damaged book does not stop the library.
- **Reader.** Tap zones (a tap in the top band, above y 110, opens the reading menu; the left 30% goes back a page; the rest goes forward), swipe, pinch for text size or PDF zoom, a progress slider, chapters, a Letters sheet (Book, Clear and Kids faces; close or wide lines), a landscape rail, and a first-run tip.
- **Text.** Justified body text. Hindi and Marathi with Devanagari fonts (harfrust for Devanagari runs).
- **Refresh.** Partial GC16 refresh for page turns and small changes, with a full refresh every `[display] full_every` turns (default 6). `full_every = 1` is the fallback if ghosting shows.
- **Sleep.** Soft sleep from the Sleep button or idle time, as above.

Earlier on the device (2026-10-12 and 2026-12-21): the library, Upload, Wi-Fi, reading, soft sleep and keep-awake were run. The owner confirmed Upload and exit to the stock UI. The device still holds the old binary at `/mnt/us/folio/folio`. Do not run it: it has no keep-awake, and the device suspended under it once already (RUNBOOK §7.1).

Test status: run `cargo test --workspace` (see CI for the current counts). One test is ignored by default: a dev dump that writes PGM screens to `/tmp/folio-ui` (`cargo test -p folio-app -- --ignored`), not a check. `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` must be clean.

- The ARM build must be made from this commit. Its size and SHA-256 are recorded in the build record for the commit, not in this file.

The facts live in `crates/folio-hal/src/device_facts.rs`. Screen, touch and Wi-Fi facts are filled from the device. The remaining `None`s fail closed by design.

## Crates

- `folio-doc`: document model shared by all readers.
- `folio-hal`: hardware layer and device facts.
- `folio-parse`: EPUB, PDF, Markdown and plain text parsers.
- `folio-layout`: page layout and golden render tests.
- `folio-app`: the app, its screens, storage, upload server and the `folio` binary.

## Mac commands

Run all tests:

    cargo test --workspace

Check formatting and lints (the same checks the CI runs):

    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings

Render the first 10 pages of a book to `.pgm` files:

    cargo run -p folio-app --release -- render book.epub --out /tmp/pages --pages 10

Open the `.pgm` files in Preview.

Write PNG shots of every screen, and of each format, into a directory:

    cargo run -p folio-app -- render --screens DIR
    cargo run -p folio-app -- render --formats DIR

Re-bless the golden renders (only after a deliberate layout change):

    FOLIO_BLESS=1 cargo test -p folio-layout --test golden

## Device build

Build the ARM binary:

    cargo build --release --locked --target armv7-unknown-linux-musleabihf -p folio-app

`.cargo/config.toml` links it with `rust-lld` (zig is not needed).
Then check the binary with `readelf` and `sha256sum`. See RUNBOOK §4 and §5.2.

## CI and releases

CI is `.github/workflows/ci.yml`. On pull requests and pushes to `main`,
`folio-*` and `claude/**` it runs host fmt, clippy and tests, the launcher guards
(`kindle/scripts/check-scriptlets.sh`), the ARM build (checked static and hard-float
by `kindle/scripts/verify-arm-binary.sh`) and cargo deny, behind one required
`ci-ok` check.

A `vX.Y.Z` tag, cut locally with `scripts/release.sh` (it prints the push
commands, it never pushes), runs `.github/workflows/release.yml`. It re-runs
CI, builds the ARM binary, stages the device kit and drafts a GitHub release
with `folio-kit-<ver>.tar.gz`, `folio-armv7-<ver>`, the reMarkable 2 kit
`folio-remarkable-kit-<ver>.tar.gz` and `SHA256SUMS`. The draft
is published by hand only after the on-device acceptance checklist passes.
Full flow: [kindle/docs/RELEASE.md](kindle/docs/RELEASE.md).

## KUAL launcher

KUAL is not installed on this device (WinterBreak runs scriptlets instead). The unused KUAL launcher lives in `kindle/launchers/kual/`. See [kindle/launchers/kual/README.md](kindle/launchers/kual/README.md).

## Licences

- Code: MIT.
- Fonts: SIL Open Font License. See `assets/fonts/OFL.txt`.
- Check dependency licences with `cargo deny check licenses`. The rules are in `deny.toml`.
- The device kit and the release tarball ship `licenses/`: `LICENSE`, `OFL.txt`
  and `THIRD_PARTY_LICENSES` (crate name, version and licence, generated by
  `scripts/third-party-licenses.sh` from `cargo metadata`).

## Docs

- Design: [docs/design/DESIGN.md](docs/design/DESIGN.md) (Draft v11)
- UI prototype (current, v6): [docs/design/prototype/folio-v6.html](docs/design/prototype/folio-v6.html). Earlier: `folio-v2.html` and `folio-v1-ui.html` in the same folder (see its README).
- Runbook: [kindle/docs/RUNBOOK.md](kindle/docs/RUNBOOK.md)
- Device facts log: [kindle/docs/FACTS.md](kindle/docs/FACTS.md)
- Session notes: [docs/sessions/](docs/sessions/)
- Agent notes and the power rule: [AGENTS.md](AGENTS.md)
- Archived earlier plan (KOReader): [docs/design/archive/DESIGN-v2-koreader.md](docs/design/archive/DESIGN-v2-koreader.md)

## Next steps

The owner's full procedure is RUNBOOK "Next session / next steps (owner: plug in and tap, no SSH)". It has Pass, If-fail and STOP rules for each step. In short:

1. On the Mac: host checks green, ARM build, static and hard-float check, then stage the kit with `kindle/scripts/stage-device-kit.sh` (`~/kindle-stage/latest`).
2. Plug into the Mac and let the stock UI charge to at least 50%. (For waking Folio from real sleep use a **wall charger**, not a computer: a computer plug can take `/mnt/us` while Folio runs and writes to it.)
3. Copy the kit with `kindle/scripts/copy-to-kindle.sh` (scriptlets to `documents/`, the new binary and its checksum to `folio/`, the fixtures to `folio/books/`), then eject.
4. Tap **Folio keep awake** (must print `KEEP-AWAKE OK`), then **Folio install** (must print `INSTALLED <first8>…<last8>` matching the sha256 you wrote down from `folio.new.sha256`).
5. With the cable unplugged, stay with the device and check the screen every 2 minutes for at least 25 minutes (RUNBOOK Phase E). If a screensaver or dark screen appears, plug the USB into the Mac straight away and stop: no Folio runs this session.
6. Tap the read-only probes (**Folio power probe**, **Folio USB probe**; RUNBOOK Phase F) and pull their files back with `kindle/scripts/copy-to-kindle.sh --pull-logs`. The SSH probe is not needed: SSH is not available on this Kindle.
7. Only after step 5 passes: tap **Folio** and run the acceptance tests (§7.4), the reading tests and the Wi-Fi upload tests. SSH-dependent tests are skipped.
8. Exit to the stock UI and pull the logs back with `kindle/scripts/copy-to-kindle.sh --pull-logs`.

Still open: touch calibration and long-press timing, the eMMC backup gate before M6, the upstart job for M6, the UART check (Step 2.9), SSH (not available), and `USB_STATE_PATH`.

## Scriptlets

`kindle/launchers/scriptlets/` holds `.sh` files for the Kindle's `documents/` folder.
WinterBreak lists each one as a book. Tap it to run it.

- `folio-facts.sh`: read-only device facts. Writes `/mnt/us/folio-facts.txt`.
- `folio-ssh-probe.sh`: read-only SSH and USB-network check. Writes `/mnt/us/folio-ssh-probe.txt`. SSH is not available on this Kindle; the USB state comes from **Folio USB probe**.
- `folio-wifi-probe.sh`: read-only Wi-Fi lipc check. Does not turn Wi-Fi on or off. Writes `/mnt/us/folio-wifi-probe.txt`.
- `folio-power-probe.sh`: read-only power and sleep check. Does not suspend or wake. Writes `/mnt/us/folio/power-probe.txt`.
- `folio-usb-probe.sh`: read-only USB state probe. Appends a labelled snapshot to `/mnt/us/folio/usb-probe.txt` (or `/tmp/folio-usb-probe.txt` while the Mac has the drive; a later unplugged tap copies it over). Fills `USB_STATE_PATH` (FACTS.md).
- `folio-install.sh`: installs a staged binary. `kindle/scripts/copy-to-kindle.sh` puts `folio.new` and `folio.new.sha256` in `/mnt/us/folio/`. The script refuses while Folio runs, checks the checksum (a mismatch keeps the old binary), keeps the old one as `folio.prev`, and prints `INSTALLED <first8>…<last8>`.
- `folio-keep-awake.sh`: sets `preventScreenSaver` to 1 and prints the read-back: `KEEP-AWAKE OK` or `KEEP-AWAKE FAILED ... - do not start Folio`, plus `battLevel` and `status`. Appends to `/mnt/us/folio/keep-awake.log`. It stops and starts nothing.
- `folio-launcher.sh`: sets `preventScreenSaver` to 1 and confirms the read-back *before* stopping the UI (it exits 3 without stopping it if unconfirmed), re-sets it every 30 s while Folio runs, runs `folio run`, and restores the UI on exit.
- `folio-m1.sh`: the same keep-awake gate, stops the UI, runs `folio m1`, and restores the UI with keep-awake set again first.
