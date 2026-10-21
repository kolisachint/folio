# Folio

Own Rust software for a jailbroken Kindle 8th gen (2016, KT3).

It reads EPUB, PDF, Markdown and plain text. It receives files from an iPhone over Wi-Fi.

Its power button is broken, so Folio never suspends the device. Instead:

- **Soft sleep.** Folio shows a sleep frame, turns Wi-Fi off, stops the upload server and waits for input. The corner tap, a power press and idle time (`[power] sleep_after_minutes`, default 10) start it. Any tap wakes it, and so does a USB plug-in.
- **Keep-awake.** Folio sets powerd's `preventScreenSaver` to 1 at start and never resets it. The launchers set it to 1 again before they start the stock UI, so the stock UI does not auto-suspend either (`[power] keep_awake`, default true).

- **USB drive mode.** Plug the Mac in and Folio wakes from soft sleep and shows "USB connected. Eject on the Mac to continue." While the Mac has the drive, Folio writes nothing to `/mnt/us`, and uploads in flight stop writing. The upload server stays off after eject until Upload is reopened. Eject, and Folio rescans `books/` and re-reads `config.toml`. The feature is inert until the USB state node is set on the Kindle (`USB_STATE_PATH`, verify; RUNBOOK §6).

The rules are in AGENTS.md. Do not weaken them.

## Status

The branch `claude/folio-v1-prod` is the v1 candidate. What it has:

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

Test status (`cargo test --workspace` on this branch): **428 passed, 0 failed, 1 ignored**. The ignored test is a dev dump that writes PGM screens to `/tmp/folio-ui` (`cargo test -p folio-app -- --ignored`), not a check. `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` are clean.

On the device:

- The last binary run on the Kindle was from 2026-10-12. It covered the library, Upload, Wi-Fi, reading and PDF. The owner confirmed Upload and exit to the stock UI.
- Folders, Move, zoom and pan, the menu changes, soft sleep, keep-awake and USB drive mode are host-tested and screenshot-checked only. They need the device acceptance steps in RUNBOOK §7.4 and "Next steps" below.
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

## CI

The workflow is staged at `ci/github-actions-ci.yml`. It is not active yet, because it is not under `.github/workflows/`. It runs on pull requests and on pushes to `main`:

- **fmt check.** Runs `cargo fmt --all -- --check`.
- **test (host).** Clippy with warnings denied, then `cargo test --workspace --locked`.
- **build armv7 (Kindle).** Builds the release binary for `armv7-unknown-linux-musleabi` with `--locked`, checks that it is an ARM and statically linked, prints its SHA-256, and uploads it as the artifact `folio-armv7`.
- **cargo deny.** Runs `cargo deny check` with the rules in `deny.toml`.

The toolchain is pinned by `rust-toolchain.toml`, which the jobs install with `rustup show`.

To enable it, a maintainer with workflow permission moves the file to `.github/workflows/ci.yml`. In the GitHub web UI, open `ci/github-actions-ci.yml`, choose edit, and change the path to `.github/workflows/ci.yml`. Or run `git mv ci/github-actions-ci.yml .github/workflows/ci.yml` and push. Until then, run the checks locally.

## KUAL launcher

The launcher lives in `kual/`. See [kual/README.md](kual/README.md).

## Licences

- Code: MIT.
- Fonts: SIL Open Font License. See `assets/fonts/OFL.txt`.
- Check dependency licences with `cargo deny check licenses`. The rules are in `deny.toml`.

## Docs

- Design: [docs/DESIGN.md](docs/DESIGN.md) (Draft v9)
- Runbook: [docs/RUNBOOK.md](docs/RUNBOOK.md)
- Agent notes and the power rule: [AGENTS.md](AGENTS.md)
- Archived earlier plan (KOReader): [docs/archive/DESIGN-v2-koreader.md](docs/archive/DESIGN-v2-koreader.md)

## Next steps

The owner's list is in RUNBOOK "Next session, in order". In short:

1. Build or download the ARM binary and check its SHA-256.
2. Copy it to the Kindle (RUNBOOK §5.2).
3. Run the read-only power probe and send back `power-probe.txt`.
4. Run the on-device power acceptance checklist (RUNBOOK §7.4).
5. Reading tests for EPUB, PDF, TXT and Markdown, with the fixtures in `crates/folio-app/tests/fixtures`.
6. Wi-Fi upload from the phone, including folder select.
7. Device-gated items: touch calibration and long-press timing, the eMMC backup gate before M6, the upstart job for M6, and the UART check (Step 2.9).

## Scriptlets

`scriptlets/` holds `.sh` files for the Kindle's `documents/` folder.
WinterBreak lists each one as a book. Tap it to run it.

- `folio-facts.sh`: read-only device facts. Writes `/mnt/us/folio-facts.txt`.
- `folio-ssh-probe.sh`: read-only SSH and USB-network check. Writes `/mnt/us/folio-ssh-probe.txt`.
- `folio-wifi-probe.sh`: read-only Wi-Fi lipc check. Does not turn Wi-Fi on or off. Writes `/mnt/us/folio-wifi-probe.txt`.
- `folio-power-probe.sh`: read-only power and sleep check. Does not suspend or wake. Writes `/mnt/us/folio/power-probe.txt`.
- `folio-install.sh`: copies `/mnt/us/folio/folio` into place and makes it executable.
- `folio-launcher.sh`: sets `preventScreenSaver` to 1, stops the UI, runs `folio run`, restores the UI on exit.
- `folio-m1.sh`: stops the UI, runs `folio m1`, restores the UI on exit.
