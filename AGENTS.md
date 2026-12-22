# Agent notes for Folio

Folio is a Rust e-reader for a jailbroken Kindle 8th gen (KT3, kernel 3.10,
firmware 5.x). Read `README.md` for the project, `docs/design/DESIGN.md` for the
design and `docs/device/RUNBOOK.md` for the device procedures and the on-device
acceptance checklist.

## Hardware constraint (read first)

The power button on this Kindle is **physically broken**. It cannot wake,
sleep or restart the device.

If the device enters a real suspend, the only recovery is to wait for the
battery to drain completely, then plug in power, which boots it. The owner
has already lost access to a device this way.

Therefore:

- Folio, and anything Folio launches, must never let the device suspend.
- `preventScreenSaver` stays at `1` after Folio exits. The launchers set it
  to `1` again before `start lab126_gui`, so the stock UI does not auto-sleep
  either.
- "Sleep" in Folio is a **soft sleep**: sleep frame on screen, Wi-Fi off,
  upload server stopped, no periodic redraws, input wait bounded to 2 s so a
  USB plug-in is seen. Never a suspend. A tap wakes it.
- Never call powerd suspend (`KindlePower::suspend`) or write
  `/sys/power/state` from the runtime. The HAL function is kept for future
  use only (see `crates/folio-hal/src/lipc.rs`).
- Never rely on the power button for any feature. A `Power` gesture or a
  `goingToScreenSaver` event may be logged, but must never exit or sleep the
  device by itself.
- Always keep a way to reach the device: touch, the Wi-Fi upload page, and
  SSH or USB as described in RUNBOOK.

Any change that touches power, the launcher scripts (`launchers/scriptlets/`,
`launchers/kual/folio/run.sh`), `lab126_gui` start or stop, or Wi-Fi must keep this
guarantee. It must also be covered by the on-device acceptance checklist in
`docs/device/RUNBOOK.md`.

## Layout

- `crates/folio-hal`: hardware access. The only crate that touches the device.
  Device facts (lipc names, input nodes) live in `device_facts.rs`. An
  unverified fact is `None` and fails closed with `HalError::Unverified`.
- `crates/folio-app`: screens, storage, upload server, config, and the
  `folio` binary (`main.rs` is the run loop). The v6 screens are drawn by
  `views/` (library, sheets, reader overlays, Get books, end and sleep) with
  the drawing kit in `kit/`. `scene.rs` is the contract: each view records its
  touch areas there. `covers.rs` makes the library covers on a background
  thread. `app/` is the state machine.
- `crates/folio-doc`, `folio-parse`, `folio-layout`: document model, parsers
  and layout.
- `launchers/scriptlets/` and `launchers/kual/folio/`: device launchers and
  read-only probes.
- `scripts/`: Mac-side kit staging, copy-to-kindle, release and check
  scripts (see `scripts/README.md`).
- `.github/workflows/`: CI (`ci.yml`) and the tag-driven draft release
  (`release.yml`).
- `docs/design/`: DESIGN.md, the UI prototypes (`prototype/`, v6 is current;
  v1 and v2 are history) and the archive. `docs/device/`: RUNBOOK.md,
  FACTS.md and RELEASE.md (the release flow). `docs/sessions/`: dated session
  notes.
- `CHANGELOG.md`: release notes; `scripts/release.sh` moves `[Unreleased]`
  into the new `[<version>]` section.

## Build and test

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash scripts/check-scriptlets.sh
sh scripts/test-launchers.sh
cargo build --release --target armv7-unknown-linux-musleabihf -p folio-app
```

All host checks must stay green at every commit. Do not skip or ignore tests.

## Conventions

- Scripts in `launchers/` are POSIX `sh` (the device runs busybox ash).
- Device-only behaviour that has not been seen on the Kindle is marked
  `(verify)` in comments and in `device_facts.rs`.
- Do not push or open a PR unless the owner asks.
