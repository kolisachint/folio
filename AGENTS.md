# Agent notes for Folio

Folio is a Rust e-reader for a jailbroken Kindle 8th gen (KT3, kernel 3.10,
firmware 5.x). Read `README.md` for the project, `docs/design/DESIGN.md` for the
design and `kindle/docs/RUNBOOK.md` for the device procedures and the on-device
acceptance checklist.

## Hardware constraint (read first)

The power button on this Kindle is **physically broken**. It cannot wake,
sleep or restart the device.

If the device enters a real suspend, the only recovery is to wait for the
battery to drain completely, then plug in power, which boots it. The owner
has already lost access to a device this way.

Therefore:

- Folio, and anything Folio launches, must never let the device suspend,
  **except the two owner-approved paths: the guarded real sleep after
  30 min idle in Folio, and the one-off `Folio sleep test` scriptlet
  (`kindle/launchers/scriptlets/folio-sleep-test.sh`)** (see below). There is no
  other suspend.
- `preventScreenSaver` stays at `1` always, including after Folio exits.
  The launchers set it to `1` again before `start lab126_gui`, so the
  stock UI does not auto-sleep either.
- "Sleep" in Folio starts as a **soft sleep**: sleep frame on screen,
  Wi-Fi off, upload server stopped, no periodic redraws, input wait
  bounded to 2 s so a USB plug-in is seen. A tap wakes it. Soft sleep
  (default 10 min idle, `[power] sleep_after_minutes`) is unchanged.
- Real sleep is the guarded escalation from soft sleep, and nothing
  else may suspend the device. Only the Kindle binary installs the
  suspend control; the shared `App` defaults to `NoSuspend`:
  - `[power] real_sleep` must be on (it defaults to true; `false` in the
    config, or a malformed value, turns it off). Real sleep also needs a
    valid charger-wake pass note: `state/charger-wake-ok`, written only
    by the separate one-off device test (a wall charger really woke the
    device), one line `v1 usb <elapsed 5..=284> <kernel release> <date>`
    with the kernel release equal to the running one. A missing,
    unreadable, malformed or mismatched note means locked: soft sleep
    only. The note is re-read at every due attempt, logged once per
    state, and Folio never creates, changes or deletes it.
  - Checked just before the write, every one must hold: 30 minutes
    since the last input; already soft-asleep; a valid pass note (see
    above); no external power; the
    PMIC wakeup gate reads `enabled`
    (`/sys/bus/i2c/devices/0-004b/power/wakeup`, so a charger interrupt
    can wake the device); keep-awake reads `1`; `mem` is listed in
    `/sys/power/state`; no upload or download running; the USB drive
    not exported; no finger down. If any read fails, Folio stays in
    soft sleep, logs it once, and re-checks later at a slow rate.
  - Then, in order: save the reading position and library, show the
    real-sleep frame ("Plug in the charger to wake"), wait for the
    panel, Wi-Fi off, flush the log, sync; check external power once
    more; one write of `mem` to `/sys/power/state` (the constant in
    `device_facts.rs`, (verify) until the device test passes). A failed
    frame or panel wait means no suspend. A failed write retries at
    most 3 times, 5 minutes apart, then stays in soft sleep.
  - Wake is by charging cable only: no timer wake, no "sleep now"
    button, no wake from the power button or touch (touch has no power
    in suspend). After a resume, keep-awake is re-asserted and
    confirmed first, then external power is polled for up to 5 s (the
    PMIC interrupt precedes `bd7181x_ac/online` by about a second);
    present within the window wakes fully (full refresh, idle timer
    reset), as does a charger appearing at any later time while the
    sleep screen is up, and neither counts as unexpected. A resume
    with no external power after the window
    is unexpected: the sleep screen stays, a tap within 60 s wakes it,
    then it sleeps again; after 3 unexpected wakes within an hour it
    stays in soft sleep until the next input or charger.
  - Never sleep while external power is present.
- Only two paths may write `/sys/power/state`: `folio_hal::suspend` from
  the guarded real-sleep path above, and the one-off `Folio sleep test`
  scriptlet (`kindle/launchers/scriptlets/folio-sleep-test.sh`), which refuses
  unless both RTC alarms are armed and read back, writes `mem` exactly
  once, and clears both alarms on every path (the guard in
  `kindle/scripts/check-scriptlets.sh` allows only that scriptlet in `kindle/launchers/`).
  Never call powerd suspend (`KindlePower::suspend`): the HAL function stays
  unused (see `crates/folio-hal/src/lipc.rs`).
- Never rely on the power button for any feature. A `Power` gesture or a
  `goingToScreenSaver` event may be logged, but must never exit or sleep the
  device by itself.
- Always keep a way to reach the device: touch, the Wi-Fi upload page, and
  SSH or USB as described in RUNBOOK. (In real sleep, touch is gone by
  design: the way in is the charger, which is why every guard above
  exists.)

Any change that touches power, the launcher scripts (`kindle/launchers/scriptlets/`,
`kindle/launchers/kual/folio/run.sh`), `lab126_gui` start or stop, or Wi-Fi must keep this
guarantee. It must also be covered by the on-device acceptance checklist in
`kindle/docs/RUNBOOK.md`. Any change to the guarded real-sleep path must keep
every guard and be covered by the real-sleep tests in RUNBOOK §7.4.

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
- `kindle/`: everything only the Kindle uses.
  - `launchers/scriptlets/` and `launchers/kual/folio/`: device launchers and
    read-only probes.
  - `scripts/`: Mac-side kit staging, copy-to-kindle and check scripts.
  - `docs/`: RUNBOOK.md, FACTS.md and RELEASE.md (the release flow).
- `remarkable/`: the reMarkable 2 port: `shell/` (Qt display program), `docs/`,
  `prototype/` (the chosen design and its SPEC), `scripts/`, `probe/`. Its Rust
  half is `crates/folio-remarkable` (with `crates/folio-pdf`), which must never
  depend on `folio-app` or `folio-hal`. The power rules above are for the
  Kindle and stay as they are.
- `scripts/`: shared release and licence scripts; `scripts/README.md` covers
  the Kindle scripts too.
- `.github/workflows/`: CI (`ci.yml`) and the tag-driven draft release
  (`release.yml`).
- `docs/design/`: DESIGN.md, the UI prototypes (`prototype/`, v6 is current;
  v1 and v2 are history) and the archive. `docs/sessions/`: dated session
  notes.
- `CHANGELOG.md`: release notes; `scripts/release.sh` moves `[Unreleased]`
  into the new `[<version>]` section.

## reMarkable: sleep and Wi-Fi

These rules are for the reMarkable only; its power button works. The Kindle's
rules above are not changed by them.

- Only the shell may put the tablet to sleep, and only with `systemctl suspend`
  from `remarkable/shell/sleeper.cpp`: after 5 idle minutes or a short press of
  the power button. The core and the scripts never do.
- Every guard stays: the core has saved and shown the rest picture; no charger;
  battery at 10% or more; nothing being sent; the 24 h wake alarm is set and
  reads back. If a guard fails, Folio stays awake and the 10 minute exit applies.
- Wi-Fi is off while Folio runs. Never turn it on for an owner who had it off
  without their tap, and always give it back as it was, also after a crash
  (`remarkable/launch/wifi-restore.sh`).
- The newspaper (`newspaper/`, `app/paper.rs`) uses Wi-Fi for one download: on a
  tap on Refresh, or once a day for an owner who has Wi-Fi on. Sleep, Add books,
  Export and the end of Folio stop it. It never holds off or ends a sleep.
- To test: `run.sh -- --sleep-test 60 --sleep-seconds 30` sleeps on USB power
  and wakes by itself. SSH is away while the tablet sleeps.

## reMarkable: test on the real tablet, not only on the host

An agent can see and drive Folio on the reMarkable 2 over USB. Use this
before asking the owner to check something, and after every UI change.

```sh
bash remarkable/scripts/fetch-build.sh         # newest good CI build
bash remarkable/scripts/install.sh             # copy it to the tablet
python3 remarkable/scripts/drive.py shot a.png          # screenshot
python3 remarkable/scripts/drive.py tap 1100 900 b.png  # tap, then screenshot
python3 remarkable/scripts/drive.py drag 900 900 300 900 d.png  # drag (PDF pan/swipe)
python3 remarkable/scripts/drive.py pinch 700 900 300 900 e.png  # pinch zoom about centre
python3 remarkable/scripts/drive.py pen 200 460 1000 462 c.png  # pen stroke
python3 remarkable/scripts/drive.py log 40
```

- Without the tablet: `remarkable/scripts/host_run.py` runs the core on the host
  with the same verbs (remarkable/README.md, "Try it on a computer"). Do that
  first; the tablet still has the last word.
- Loop: screenshot, look at it (read the PNG), tap, look again, fix, rebuild
  in CI, install, repeat. Compare with `remarkable/prototype/` and its SPEC.
- A screenshot is the shared frame (`/run/folio-*/frame`): what Folio drew. It
  does not show live pen ink, ghosting, flashing or how grays look on the
  panel. Ask the owner about those.
- `tap` and `pen` print the time to the next PRESENT, so they also find slow
  screens. `NO PRESENT` means the tap did nothing.
- Input goes only to Folio: `drive.py` refuses while xochitl is running. Never
  send input to the stock UI, which holds the owner's notes.
- Ask the owner before starting or stopping Folio or installing on the tablet,
  and say so when the screen will move by itself. Their touches mix with yours.
- xochitl allows 4 starts in 600 s; past that the tablet REBOOTS. Start Folio
  only through `run-on-tablet.sh` (or `scripts/run.sh`), which clears that
  counter. If the stock UI is ever down:
  `systemctl reset-failed xochitl && systemctl start xochitl`.
- Never stop xochitl within 15 s of its start: it crashes while starting, and
  its failure handler REBOOTS the tablet. The launchers wait for this.
- Remove test highlights and restore the owner's reading place when done.
- The Kindle has none of this; its power rules above still apply in full.

## Build and test

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash kindle/scripts/check-scriptlets.sh
sh kindle/scripts/test-launchers.sh
cargo build --release --target armv7-unknown-linux-musleabihf -p folio-app
```

All host checks must stay green at every commit. Do not skip or ignore tests.

## Conventions

- Scripts in `kindle/launchers/` are POSIX `sh` (the device runs busybox ash).
- Device-only behaviour that has not been seen on the Kindle is marked
  `(verify)` in comments and in `device_facts.rs`.
- Do not push or open a PR unless the owner asks.
