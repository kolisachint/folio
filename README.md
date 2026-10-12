# Folio

Own Rust software for a jailbroken Kindle 8th gen (2016, KT3).

It reads EPUB, Markdown and plain text. It receives files from an iPhone over Wi-Fi. It sleeps and wakes without the power button.

## Status

- v1 code is written and tested on the Mac.
- It is **not yet run on the device**.
- The facts live in `crates/folio-hal/src/device_facts.rs`.
- Screen and touch facts are filled (2026-10-11), from the device and Amazon's GPL kernel source.
- `folio m1` is no longer blocked by missing facts.
- 6 lipc facts are still `None` (sleep in M2, Wi-Fi in M5). Code that needs them returns an error.
- This is deliberate. Nothing touches the hardware with guessed values.

## Crates

- `folio-doc`: document model shared by all readers.
- `folio-hal`: hardware layer and device facts.
- `folio-parse`: EPUB, Markdown and plain text parsers.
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

Done on 2026-10-11:

- RUNBOOK §1 prep.
- Step 2.1: jailbroken with WinterBreak.
- Steps 2.3, 2.4, 2.6 (check) and 5.1, using the `scriptlets/folio-facts.sh` probe.
- ARM binary builds and passes ABI checks (Steps 4.3–4.6).

Where we stopped is in the "Status" block at the top of the RUNBOOK.

- SSH probe (`scriptlets/folio-ssh-probe.sh`): Amazon's SSH and USB-network binaries are missing.
- Launcher decision: use WinterBreak scriptlets, not KUAL.

Still to do:

1. Delete `fill_disk/` (owner OK).
2. RUNBOOK Step 2.5: pick an SSH route, or keep using USB + scriptlets.
3. RUNBOOK §3: eMMC backup.
4. M1. The ARM binary builds; run it from the **Folio M1** scriptlet (no SSH needed).

## Scriptlets

`scriptlets/` holds `.sh` files for the Kindle's `documents/` folder.
WinterBreak lists each one as a book. Tap it to run it.

- `folio-facts.sh`: read-only device facts. Writes `/mnt/us/folio-facts.txt`.
- `folio-ssh-probe.sh`: read-only SSH and USB-network check. Writes `/mnt/us/folio-ssh-probe.txt`.
- `folio-install.sh`: copies `/mnt/us/folio/folio` into place and makes it executable.
- `folio-launcher.sh`: stops the UI, runs `folio run`, restores the UI on exit.
- `folio-m1.sh`: stops the UI, runs `folio m1`, restores the UI on exit.
