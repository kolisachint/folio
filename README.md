# Folio

Own Rust software for a jailbroken Kindle 8th gen (2016, KT3).

It reads EPUB, PDF, Markdown and plain text. It receives files from an iPhone over Wi-Fi.

Its power button is broken, so Folio never suspends the device. Instead:

- **Soft sleep.** Folio shows a sleep frame, turns Wi-Fi off, stops the upload server and waits for input. The corner tap, a power press and idle time (`[power] sleep_after_minutes`, default 10) start it. Any tap wakes it, and so does a USB plug-in.
- **Keep-awake.** Folio sets powerd's `preventScreenSaver` to 1 at start and never resets it. The launchers set it to 1 again before they start the stock UI, so the stock UI does not auto-suspend either (`[power] keep_awake`, default true).

- **USB drive mode.** Plug the Mac in and Folio wakes from soft sleep and shows "USB connected. Eject on the Mac to continue." While the Mac has the drive, Folio writes nothing to `/mnt/us`, and uploads in flight stop writing. The upload server stays off after eject until Upload is reopened. Eject, and Folio rescans `books/` and re-reads `config.toml`. The feature is inert until the USB state node is set on the Kindle (`USB_STATE_PATH`, verify; docs/device/FACTS.md).

The rules are in AGENTS.md. Do not weaken them.

## Status

`main` is the current candidate (`folio-v2` is merged into it): the v2 UI,
keep-awake hardening, the no-SSH device session, CI and releases. What it
has:

- **Library.** Folders, Move, and New folder with the on-screen keyboard. Delete with confirmation. Bold UI matching the approved demo.
- **Upload.** Wi-Fi on only while the Upload screen is open. Files go into the folder you select on the upload page.
- **Reader.**
  - EPUB: chapters, Prev and Next chapter, and whole-book page counts in the footer and menu (counted in the background, one chapter per tick).
  - PDF: fit-to-page, zoom with a pan pad, Fit to reset. Zoom starts at the top left.
  - Markdown and plain text: font steps (Aa− and Aa+).
  - The reader menu has a title strip. Its bottom edge blanks the band to the first full line, so no half-cut line shows.
- **Formats.** Four format families are covered by fixtures and end-to-end tests: EPUB 2 and 3 (including a missing spine and a truncated file), PDF (including a broken xref), TXT (UTF-8, Latin-1, CRLF and empty files) and Markdown (including a zipped folder that imports as one book with its images).
- **Sleep.** Soft sleep and keep-awake, as above.
- **CI.** See the CI section.

Test status: run `cargo test --workspace` (see CI for the current counts). One test is ignored by default: a dev dump that writes PGM screens to `/tmp/folio-ui` (`cargo test -p folio-app -- --ignored`), not a check. `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` must be clean.

On the device:

- The last binary run on the Kindle was from 2026-10-12. It covered the library, Upload, Wi-Fi and reading. The owner confirmed Upload and exit to the stock UI. A later build with PDF was never copied to the device (RUNBOOK).
- The device still holds that old binary at `/mnt/us/folio/folio`. Do not run it: it has no keep-awake, and the device suspended under it once already (RUNBOOK §7.1).
- PDF, folders, Move, zoom and pan, the menu changes, soft sleep, keep-awake and USB drive mode are host-tested and screenshot-checked only. They need the device acceptance steps in RUNBOOK §7.4 and the plug-in procedure below.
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

    cargo build --release --locked --target armv7-unknown-linux-musleabi -p folio-app

`.cargo/config.toml` links it with `rust-lld` (zig is not needed).
Then check the binary with `readelf` and `sha256sum`. See RUNBOOK §4 and §5.2.

## CI and releases

CI is `.github/workflows/ci.yml`. On pull requests and pushes to `main` and
`folio-*` it runs host fmt, clippy and tests, the launcher guards
(`scripts/check-scriptlets.sh`), the ARM build (checked static and soft-float
by `scripts/verify-arm-binary.sh`) and cargo deny, behind one required
`ci-ok` check.

A `vX.Y.Z` tag, cut locally with `scripts/release.sh` (it prints the push
commands, it never pushes), runs `.github/workflows/release.yml`. It re-runs
CI, builds the ARM binary, stages the device kit and drafts a GitHub release
with `folio-kit-<ver>.tar.gz`, `folio-armv7-<ver>` and `SHA256SUMS`. The draft
is published by hand only after the on-device acceptance checklist passes.
Full flow: [docs/device/RELEASE.md](docs/device/RELEASE.md).

## KUAL launcher

KUAL is not installed on this device (WinterBreak runs scriptlets instead). The unused KUAL launcher lives in `launchers/kual/`. See [launchers/kual/README.md](launchers/kual/README.md).

## Licences

- Code: MIT.
- Fonts: SIL Open Font License. See `assets/fonts/OFL.txt`.
- Check dependency licences with `cargo deny check licenses`. The rules are in `deny.toml`.
- The device kit and the release tarball ship `licenses/`: `LICENSE`, `OFL.txt`
  and `THIRD_PARTY_LICENSES` (crate name, version and licence, generated by
  `scripts/third-party-licenses.sh` from `cargo metadata`).

## Docs

- Design: [docs/design/DESIGN.md](docs/design/DESIGN.md) (Draft v10)
- UI prototype (current, v2): [docs/design/prototype/folio-v2.html](docs/design/prototype/folio-v2.html). Earlier: `folio-v1-ui.html` in the same folder.
- Runbook: [docs/device/RUNBOOK.md](docs/device/RUNBOOK.md)
- Device facts log: [docs/device/FACTS.md](docs/device/FACTS.md)
- Session notes: [docs/sessions/](docs/sessions/)
- Agent notes and the power rule: [AGENTS.md](AGENTS.md)
- Archived earlier plan (KOReader): [docs/design/archive/DESIGN-v2-koreader.md](docs/design/archive/DESIGN-v2-koreader.md)

## Next steps

The owner's full procedure is RUNBOOK "Next session / next steps (owner: plug in and tap, no SSH)". It has Pass, If-fail and STOP rules for each step. In short:

1. On the Mac: host checks green, ARM build, static and soft-float check, then stage the kit with `scripts/stage-device-kit.sh` (`~/kindle-stage/latest`).
2. Plug into the Mac (the only charger) and let the stock UI charge to at least 50%.
3. Copy the kit with `scripts/copy-to-kindle.sh` (scriptlets to `documents/`, the new binary and its checksum to `folio/`, the fixtures to `folio/books/`), then eject.
4. Tap **Folio keep awake** (must print `KEEP-AWAKE OK`), then **Folio install** (must print `INSTALLED <first8>…<last8>` matching the sha256 you wrote down from `folio.new.sha256`).
5. With the cable unplugged, stay with the device and check the screen every 2 minutes for at least 25 minutes (RUNBOOK Phase E). If a screensaver or dark screen appears, plug the USB into the Mac straight away and stop: no Folio runs this session.
6. Tap the read-only probes (**Folio power probe**, **Folio USB probe**; RUNBOOK Phase F) and pull their files back with `scripts/copy-to-kindle.sh --pull-logs`. The SSH probe is not needed: SSH is not available on this Kindle.
7. Only after step 5 passes: tap **Folio** and run the acceptance tests (§7.4), the reading tests and the Wi-Fi upload tests. SSH-dependent tests are skipped.
8. Exit to the stock UI and pull the logs back with `scripts/copy-to-kindle.sh --pull-logs`.

Still open: touch calibration and long-press timing, the eMMC backup gate before M6, the upstart job for M6, the UART check (Step 2.9), SSH (not available), and `USB_STATE_PATH`.

## Scriptlets

`launchers/scriptlets/` holds `.sh` files for the Kindle's `documents/` folder.
WinterBreak lists each one as a book. Tap it to run it.

- `folio-facts.sh`: read-only device facts. Writes `/mnt/us/folio-facts.txt`.
- `folio-ssh-probe.sh`: read-only SSH and USB-network check. Writes `/mnt/us/folio-ssh-probe.txt`. SSH is not available on this Kindle; the USB state comes from **Folio USB probe**.
- `folio-wifi-probe.sh`: read-only Wi-Fi lipc check. Does not turn Wi-Fi on or off. Writes `/mnt/us/folio-wifi-probe.txt`.
- `folio-power-probe.sh`: read-only power and sleep check. Does not suspend or wake. Writes `/mnt/us/folio/power-probe.txt`.
- `folio-usb-probe.sh`: read-only USB state probe. Appends a labelled snapshot to `/mnt/us/folio/usb-probe.txt` (or `/tmp/folio-usb-probe.txt` while the Mac has the drive; a later unplugged tap copies it over). Fills `USB_STATE_PATH` (FACTS.md).
- `folio-install.sh`: installs a staged binary. `scripts/copy-to-kindle.sh` puts `folio.new` and `folio.new.sha256` in `/mnt/us/folio/`. The script refuses while Folio runs, checks the checksum (a mismatch keeps the old binary), keeps the old one as `folio.prev`, and prints `INSTALLED <first8>…<last8>`.
- `folio-keep-awake.sh`: sets `preventScreenSaver` to 1 and prints the read-back: `KEEP-AWAKE OK` or `KEEP-AWAKE FAILED ... - do not start Folio`, plus `battLevel` and `status`. Appends to `/mnt/us/folio/keep-awake.log`. It stops and starts nothing.
- `folio-launcher.sh`: sets `preventScreenSaver` to 1 and confirms the read-back *before* stopping the UI (it exits 3 without stopping it if unconfirmed), re-sets it every 30 s while Folio runs, runs `folio run`, and restores the UI on exit.
- `folio-m1.sh`: the same keep-awake gate, stops the UI, runs `folio m1`, and restores the UI with keep-awake set again first.
