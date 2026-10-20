# Folio

Own Rust software for a jailbroken Kindle 8th gen (2016, KT3).

It reads EPUB, PDF, Markdown and plain text. It receives files from an iPhone over Wi-Fi. Its power button is broken, so Folio never suspends the device: it soft-sleeps and any tap wakes it (AGENTS.md).

## Status

- M1 done on the device (2026-10-12). Upload works and exit
  restores the Amazon UI (owner-tested 2026-10-12).
- PDF joined v1 (2026-10-12): hayro raster, fit-page, `Pg n/m`.
- 269 host tests pass. Clippy clean (host and ARM). `cargo deny` ok.
- ARM binary (2026-10-12): 8,705,828 bytes, static, soft-float,
  SHA-256 `f444872b…`. **Not yet copied to the device.**
- Next: reading tests on the device (page turns, bar, sleep, one
  EPUB + one PDF), then the §3 eMMC backup gate, then M6.
- The facts live in `crates/folio-hal/src/device_facts.rs`.
  Screen, touch and Wi-Fi facts are filled from the device; the
  remaining `None`s fail closed by design.

## Crates

- `folio-doc`: document model shared by all readers.
- `folio-hal`: hardware layer and device facts.
- `folio-parse`: EPUB, PDF, Markdown and plain text parsers.
- `folio-layout`: page layout and golden render tests.
- `folio-app`: the app. Its binary is `folio`.

## Mac commands

Run all tests:

    cargo test --workspace

Render the first 10 pages of a book to `.pgm` files:

    cargo run -p folio-app --release -- render book.epub --out /tmp/pages --pages 10

Open the `.pgm` files in Preview.

Re-bless the golden renders (only after a deliberate layout change):

    FOLIO_BLESS=1 cargo test -p folio-layout --test golden

## Device build

Build the ARM binary:

    cargo build --target armv7-unknown-linux-musleabi --release -p folio-app

`.cargo/config.toml` links it with `rust-lld` (zig is not needed).
Then check the binary with `readelf`. See RUNBOOK §4.

## KUAL launcher

The launcher lives in `kual/`. See [kual/README.md](kual/README.md).

## Licences

- Code: MIT.
- Fonts: SIL Open Font License. See `assets/fonts/OFL.txt`.
- Check dependency licences with `cargo deny check licenses`. The rules are in `deny.toml`.

## Docs

- Design: [docs/DESIGN.md](docs/DESIGN.md) (Draft v7)
- Runbook: [docs/RUNBOOK.md](docs/RUNBOOK.md)
- Archived earlier plan (KOReader): [docs/archive/DESIGN-v2-koreader.md](docs/archive/DESIGN-v2-koreader.md)

## Next step

Done on 2026-10-12:

- M1 on the device; Upload works; exit restores the Amazon UI.
- PDF in v1 (app + prototype). Prototype reworked to the v1 target
  (`prototype/folio-v1-ui.html`, review in `prototype/ui-review.html`).
- ARM binary rebuilt with PDF (SHA-256 `f444872b…`), not yet on the device.

Still to do (RUNBOOK "Next session"):

1. Copy the new binary over USB and run the reading tests
   (sample book + one EPUB + one PDF).
2. RUNBOOK Step 2.5: pick an SSH route, or keep using USB + scriptlets.
3. RUNBOOK Steps 2.7–2.9, then §3: eMMC backup (hard gate for M6).

## Scriptlets

`scriptlets/` holds `.sh` files for the Kindle's `documents/` folder.
WinterBreak lists each one as a book. Tap it to run it.

- `folio-facts.sh`: read-only device facts. Writes `/mnt/us/folio-facts.txt`.
- `folio-ssh-probe.sh`: read-only SSH and USB-network check. Writes `/mnt/us/folio-ssh-probe.txt`.
- `folio-install.sh`: copies `/mnt/us/folio/folio` into place and makes it executable.
- `folio-launcher.sh`: stops the UI, runs `folio run`, restores the UI on exit.
- `folio-m1.sh`: stops the UI, runs `folio m1`, restores the UI on exit.
