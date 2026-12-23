# Folio Runbook

How to build and run Folio. Decisions: [../design/DESIGN.md](../../docs/design/DESIGN.md) ("DESIGN §5" = its section 5).
**(verify)** = not confirmed yet. Check it before you rely on it.
KINDLE_IP = USBNetwork address (set up in Step 2.5).
KINDLE_USER = SSH user (verify, probably root).
SSH is NOT available on this device. The 2026-10-11 probe found the stock
`dropbear` and `usbnetd` binaries missing (Step 2.5). Skip every SSH step
until it is set up. The device is reached by touch, by scriptlets in
`/mnt/us/documents/`, and by copying files over USB.
Mac = your MacBook. Kindle = the device.

## Status

Session notes live in [../sessions/](../../docs/sessions/). The latest is
[../sessions/2026-12.md](../../docs/sessions/2026-12.md). The power incident and the
v1 device state are in [../sessions/2026-10.md](../../docs/sessions/2026-10.md).

## Next session / next steps (owner: plug in and tap, no SSH)

Updated 2026-12-21 for the v2 candidate. Do the phases in order. Record each result in FACTS.md or the session notes.

How this session works:

- **No SSH.** Stock `dropbear` and `usbnetd` are missing (Step 2.5). The device is reached by touch, by scriptlets, and by copying files over USB.
- **Scriptlets.** Each `.sh` in `/mnt/us/documents/` is a tappable "book" in the library. Tap it to run it. Its output shows on the screen (verify).
- **The old binary is still on the device.** `/mnt/us/folio/folio` is the OLD 2026-10-12 binary. It has no keep-awake and must not be run. Do NOT tap **Folio** or **Folio M1** until Phase G.
- Every step has **Pass**, **If-fail** and **STOP** rules. A STOP means: do nothing more on the device this session. Photograph the screen, note what you saw, and send it back.

### Phase A: Mac, before plugging in

1. **Host checks green.**

   ```sh
   cargo test --workspace
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   ```

   Pass: all three end with no errors. If-fail: fix or stop. STOP: a red tree; do not take a binary from it.

2. **Stage the device kit** with the Mac script. Run inside the repo, on a clean committed tree ([scripts/README.md](../../scripts/README.md)):

   ```sh
   kindle/scripts/stage-device-kit.sh
   ```

   It builds `folio-app` for `armv7-unknown-linux-musleabihf` through `cargo-locked.sh` (locked), checks the binary is static ARM EABI5 hard-float, and stages `~/kindle-stage/latest` (a symlink to `~/kindle-stage/<UTC date>-<short sha>/`) with `folio/folio.new`, `folio/folio.new.sha256`, `documents/` (the scriptlets from `kindle/launchers/scriptlets/`), `folio/books/` (the reading fixtures) and `MANIFEST.txt` (sha256 of every staged file).

   Pass: the script ends by printing `staged: ...`, `latest: ...`, `11 scriptlets` and `15 fixtures`. If-fail: read the first error. The script refuses a dirty tree (commit, or pass `--allow-dirty`) and refuses a binary that is not static hard-float ARM. Do not switch back to `musleabi`; the launchers refuse to run this build unless `/proc/cpuinfo` lists `vfpv3` and `neon` or `vfpd32`. STOP: no staged kit, no device step.

   A draft GitHub release kit ([RELEASE.md](RELEASE.md)) is an alternative source for the same contents.

3. **Write down the binary hash.** Read the first 8 and last 8 hex characters of `folio.new`'s sha256 from `~/kindle-stage/latest/MANIFEST.txt` (or from `folio/folio.new.sha256`):

   ```sh
   cat ~/kindle-stage/latest/folio/folio.new.sha256
   ```

   Pass: the first 8 and last 8 hex chars are written in the session notes. Phase D compares the on-screen hash to them after the drive is ejected. If-fail: the file is missing; redo step 2. STOP: none; this step only reads.

### Phase B: plug in and charge

1. **Plug the Kindle into the Mac** with the USB cable. Wait for it to boot. The Mac mounts the drive as `KINDLE` (`ls /Volumes/`). The Mac USB is the only charger (there is no wall charger).

   Pass: the stock UI is on the screen and `/Volumes/KINDLE` exists. If-fail: try another cable or port once. STOP: no stock home screen after 10 minutes on the cable. Follow §7.5.

2. **Do not tap Folio or Folio M1.** They run the old binary. Touch only the scriptlets named in Phases D and F.

   Pass: the old binary was not run. If-fail: it ran; note the time and follow §7.5. STOP: do not run anything else. If the device stops responding, follow §7.5.

3. **Charge in the stock UI to at least 50%** (ideally 100%; Settings > Device Info, verify menu path), plugged into the Mac. Touch the screen every few minutes until Phase D confirms keep-awake, so the stock UI does not reach its screensaver or sleep.

   After Phase C has copied the files, eject the drive on the Mac. The Kindle keeps charging from the Mac and the stock UI stays usable.

   Pass: the battery shows at least 50%. If-fail: keep charging. STOP: the device stops responding; follow §7.5. The stock UI wakes on USB (owner-confirmed), so charge and continue only once the stock home screen is back.

### Phase C: copy the files

1. **Check what would be copied (dry run):**

   ```sh
   kindle/scripts/copy-to-kindle.sh --dry-run
   ```

   It reads `~/kindle-stage/latest` (`documents/*.sh`, `folio.new`, `folio.new.sha256`, `folio/books/*`) and lists each file it would copy to `/Volumes/KINDLE`.

   Pass: the list shows the scriptlets, `folio.new`, `folio.new.sha256` and the fixtures. If-fail: read the error (no Kindle volume, or two). STOP: no volume; go back to Phase B.

2. **Copy the kit and verify:**

   ```sh
   kindle/scripts/copy-to-kindle.sh
   ```

   It copies `documents/*.sh` (11 scriptlets) to `KINDLE/documents/`, `folio.new` and `folio.new.sha256` to `KINDLE/folio/`, and the fixtures (15 books) to `KINDLE/folio/books/` (existing books are kept). It checks every copied file against `MANIFEST.txt`. It never writes `KINDLE/folio/folio`: the "Folio install" scriptlet owns that file.

   Pass: the last lines say `verified ... copied files against MANIFEST.txt` and `Now eject: diskutil eject /Volumes/KINDLE`. If-fail: read the error (space, checksum mismatch) and run the script once more. STOP: it fails again; do not copy files by hand.

3. **Eject properly:**

   ```sh
   diskutil eject /Volumes/KINDLE
   ```

   Pass: `diskutil eject` says the volume was ejected. If-fail: run it once more. STOP: the eject fails; unplug and replug once, then stop if it still fails.

### Phase D: keep-awake and install

1. **Tap "Folio keep awake"** in the library. It sets `preventScreenSaver` to 1, reads it back, and prints the result and the battery level. It stops nothing. It writes `/mnt/us/folio/keep-awake.log`.

   Pass: the screen shows `KEEP-AWAKE OK: preventScreenSaver = 1`. Photograph the screen. If-fail: `KEEP-AWAKE FAILED ...` on the screen. Photograph it. STOP: no Folio runs this session. Keep the log for the Mac.

2. **Tap "Folio install"**. It checks `folio.new` against `folio.new.sha256`, checks that `folio.new` is an ARM binary, keeps the old binary as `folio.prev`, and installs `folio.new` as `folio`.

   Pass: the screen shows `INSTALLED <first8>…<last8>`, and those match the first 8 and last 8 hex chars you wrote down in Phase A (from `~/kindle-stage/latest/folio/folio.new.sha256`). If-fail: read the message in the list below. STOP: it fails again; do not tap **Folio**.

   Install messages (shown on the screen; the install also writes `install.log`). Install does not touch the stock UI.
   - `INSTALLED <first8>…<last8>`: done. `kept as prev: <version>` means the old binary is saved as `folio.prev`.
   - `No …/folio.new` or `No …/folio.new.sha256`: a file is missing. Plug in, run `kindle/scripts/copy-to-kindle.sh` again (Phase C), eject, retry once.
   - `INSTALL FAILED: checksum mismatch`, or `checksum file is empty or malformed`: the copy is wrong. Run Phase C again, eject, retry once. STOP if it fails again.
   - `INSTALL FAILED: cannot compute the sha256 of folio.new`, or `cannot read ELF header (od missing?)`: the device cannot check the file. STOP: send the logs back.
   - `INSTALL FAILED: not an ARM binary`: the file is not the ARM build. Do not retry. Rebuild on the Mac (Phase A). STOP this session.
   - `INSTALL FAILED: cannot read CPU features …` or `CPU or kernel lacks …` (`vfpv3` or `neon or vfpd32`): `/proc/cpuinfo` is unreadable or does not list VFPv3 with 32 D registers, so the hard-float binary would crash with SIGILL. The old binary was not touched. Do not tap **Folio**. STOP and send the logs back (record `/proc/cpuinfo` with the **Folio facts** probe).
   - `INSTALL FAILED: new binary does not run`: the new file failed its `--version` check. The old binary was not touched. Do not tap **Folio**. STOP: send the logs back.
   - `INSTALL FAILED: folio is running - exit Folio first`, or `Folio is running or starting; exit it first`: Folio is open, or a launch is still starting. Exit to Kindle (Menu, then Exit to Kindle) if Folio is on screen, wait up to a minute, then tap **Folio install** again.
   - `INSTALL FAILED: could not save …` or `folio.prev does not match the current binary`: the old binary was kept and nothing was replaced. Do not tap **Folio**. STOP: send the logs back.
   - `INSTALL FAILED: <step>; old binary restored`: a step failed after the old binary was saved, and it was put back. Do not tap **Folio**. STOP: send the logs back.
   - `INSTALL FAILED: COULD NOT RESTORE old binary — do not tap Folio`: the old binary is not back. Do not tap **Folio**. Plug in, run `kindle/scripts/copy-to-kindle.sh --pull-logs`, eject, and send the logs back. `folio.prev` on the device is the saved old copy.

   **Messages to know before the first launch.** If **Folio** shows `Folio NOT started: binary missing or cannot run` (exit 4), the launcher ran the binary with `--version` before stopping the UI and refused to start. If it shows `Folio NOT started: cannot read CPU features …` or `CPU or kernel lacks …` (exit 7), `/proc/cpuinfo` did not list `vfpv3` and `neon` or `vfpd32`, so the hard-float binary would crash; the stock UI was not stopped and no update is sent. In both cases STOP all Folio tests this session. Do not tap **Folio** again. Photograph the screen, plug in, pull the logs (Phase H step 2), eject, and send the logs back. If an exit shows `UI RESTORE FAILED - see RUNBOOK 7.5`, wait up to 4 minutes for the stock home screen, then follow §7.5. Photograph the screen and note the time.

**Battery gate.** The launcher also refuses to start below 20% battery, with `Folio NOT started: battery N% (charge to 50% first)`. The stock UI is untouched. Charge on the Mac cable to at least 50%, then tap **Folio** again (Phase G has the full list).

### Phase E: stock-UI keep-awake proof (recoverable)

This test is safe to fail: the stock UI is running, and plugging USB into the Mac wakes it from the screensaver (owner-confirmed). That is why it comes before any Folio run.

1. **Unplug the Kindle from the Mac.** Leave it on battery (it was charged to at least 50% in Phase B). Leave the stock UI on its normal home screen.

2. **Stay with the device and watch it.** Check the screen every 2 minutes for at least 25 minutes. Do not leave it alone.

3. **The moment ANY screensaver image appears, or the screen stops responding, plug the USB cable into the Mac straight away.** Do not wait to see if it goes further. That is the confirmed recovery path from the stock-UI screensaver. Record the minute it happened and what was on the screen.

Pass: 25 minutes with the home screen still up and touch responding (a tap opens the item you tapped). If-fail: a screensaver appeared, or the screen stopped responding; plug the USB into the Mac (step 3), record the minute and photograph the screen. Leave it on the Mac cable; do not unplug this session. STOP: no Folio runs this session.

Note: a screensaver appearing at all means keep-awake failed. STOP; no Folio this session.

### Phase F: read-only probes

1. **Tap "Folio power probe"** (§7.3). It only reads. It writes `/mnt/us/folio/power-probe.txt` and runs the 15 s magnet capture (slide a weak fridge magnet along the right and bottom bezel when the console prompts). If the screen goes to sleep during the capture, take the magnet away; if it stays asleep, plug the Kindle into the Mac (§7.5 step 2). Record the result. The capture now records both powerd (`com.lab126.powerd`) and hal (`com.lab126.hal`) lipc events in `/mnt/us/folio/hall-probe/`.

   Pass: the screen says the probe file was written (verify the wording). If-fail: note what the screen says. STOP: none; this step only reads.

2. **Tap "Folio USB probe"** with the Kindle unplugged. It only reads and appends the first snapshot to `/mnt/us/folio/usb-probe.txt`. This fills `USB_STATE_PATH` (FACTS.md).

   Pass: the screen says the snapshot was written. If-fail: note what the screen says. STOP: none; this step only reads.

3. **Plug the Kindle into the Mac** so the drive mounts. If the stock UI still accepts taps while the drive is mounted, tap "Folio USB probe" again. While the Mac has the drive, `/mnt/us` may be unwritable on the device, so the snapshot goes to `/tmp/folio-usb-probe.txt` instead; the next unplugged tap copies it into `usb-probe.txt`.

   If the screen does not accept taps while the drive is mounted, record that. The snapshots taken after eject still help.

   Pass: the second snapshot is written (or queued in `/tmp`), or you noted that taps do not work while mounted. STOP: none; this step only reads.

4. **Eject on the Mac, then tap "Folio USB probe" a third time.** That flushes any pending `/tmp` snapshot into `usb-probe.txt`.

   ```sh
   diskutil eject /Volumes/KINDLE
   ```

   Pass: the screen says the snapshot was written and, if there was a pending one, `Copied pending /tmp/folio-usb-probe.txt snapshot to /mnt/us/folio/usb-probe.txt`. STOP: none.

5. **Pull the probes to the Mac** (plug the Kindle back into the Mac):

   ```sh
   kindle/scripts/copy-to-kindle.sh --pull-logs
   diskutil eject /Volumes/KINDLE
   ```

   It copies `usb-probe.txt`, `power-probe.txt`, `hall-probe/` and any `folio` logs to `~/kindle-logs/<UTC date>/` and prints the folder.

   Pass: `usb-probe.txt`, `power-probe.txt` and `hall-probe/` are in `~/kindle-logs/<UTC date>/`. In `usb-probe.txt`, compare the snapshots and look for a `state` path that reads `DISCONNECTED` unplugged and `CONFIGURED` plugged (the leading candidate is `/sys/devices/virtual/android_usb/android0/state`):

   ```sh
   grep -A1 'android_usb/android0/state' ~/kindle-logs/*/usb-probe.txt
   ```

   If it reads `CONFIGURED`, record the state path in FACTS.md. Any other value: leave it `None`. If-fail: a file is missing; repeat the taps above. STOP: none.

   **Follow-up after the probe identifies the state file.** Record the fact in FACTS.md. Filling `USB_STATE_PATH`, rebuilding, re-staging and re-installing happen in a later session. They may happen later in this session only if Phase E passed, and then Phases A to D must be repeated for the new binary. Never edit `device_facts.rs` on the fly mid-session without the host checks (Phase A step 1). Identifying the path does not enable tests 5 or 10 to 13 on the binary already installed: they wait for the later binary.

### Phase G: Folio, only after Phase E passed

Do not start this phase if Phase E failed.

**While Folio is running, do not plug the Kindle into the Mac.** `USB_STATE_PATH` is still `None`, so Folio cannot tell that the Mac has mounted the drive. It keeps writing `log.txt`, `library.json` and positions to `/mnt/us` while the Mac has the FAT volume mounted. That can corrupt files. The USB screen (DESIGN §7.9) cannot appear either. This rule stays until a later binary with `USB_STATE_PATH` set has passed Phases A to D. If you must charge during Phase G, exit to Kindle first, wait for the stock UI, then plug in.

**Exit in v6:** in the Library, tap **Menu**, then **Exit to Kindle**. Inside a book, open the reading menu (tap the top band) and tap **My books** first, then Menu and Exit to Kindle. Every place below that says "exit to Kindle" means this.

Before the first Folio launch, check that the stock UI home screen is showing and the battery is at least 50%.

1. **Tap "Folio"** in the library. The launcher sets `preventScreenSaver` 1 and reads it back. It stops the stock UI only if the read-back is 1. While Folio runs, a guardian loop sets it to 1 again every 30 s. Folio also re-asserts it every 60 s (and while soft-asleep), reads it back, and logs each result. If Folio cannot confirm it, the screen shows the toast "Keep-awake not confirmed. Menu, then Exit to Kindle." Under the Kids lock that Menu is hidden, so the lock goes off first (a line in `log.txt` says so). If it still cannot confirm it at the next 60 s check, Folio exits to the stock UI by itself (see the exit rules below).

   Pass: Folio draws the Library and the launcher log has the read-back as 1. Messages you may see when you tap **Folio**:
   - `Folio is already starting/running`: another launch holds the launch lock. Wait a minute. Do not tap **Folio** again. If the same message shows after a minute, STOP and send the logs back.
   - `Folio NOT started: battery N% (charge to 50% first)`: the battery is below 20%. The stock UI was not touched, so the stock home screen is still up. Do not tap **Folio** again until it is charged: plug in the Mac cable, charge to at least 50%, then tap **Folio** once.
   - `Folio NOT started: keep-awake not confirmed (read: …)`: the stock UI was not stopped. Do not tap **Folio** again. STOP: pull the logs (Phase H step 2) and send them back.
   - `Folio NOT started: binary missing or cannot run` (exit 4): STOP all Folio tests this session: do not tap **Folio** again. Photograph the screen, plug in, pull the logs (Phase H step 2), eject, and send the logs back.
   - `Folio NOT started: cannot read CPU features …` or `CPU or kernel lacks …` (exit 7): the stock UI was not stopped. STOP all Folio tests this session: do not tap **Folio** again. Photograph the screen, plug in, pull the logs (Phase H step 2), eject, and send them back with `/proc/cpuinfo`.
   - `Folio NOT started: could not stop the UI` (exit 6): `stop lab126_gui` failed and the stock UI is still running, so Folio did not start. The stock UI stays usable. STOP Folio tests this session, pull the logs and send them back.
   - Folio not started, and `log.txt` says `stop lab126_gui failed`: the stock UI stayed up. Folio did not start. STOP: pull the logs (Phase H step 2) and send them back.

   **Exit rules (Folio does these by itself).** Every exit saves (the position if a book is open, and the library), turns Wi-Fi off and stops the upload server. Then it draws "Returning to Kindle…" and returns to the stock UI.
   - Battery 15% or below: the toast `Battery low: N%. Charge soon.` shows once per 5% step. Keep reading, but charge soon.
   - Battery 8% or below on two readings in a row: Folio exits to the stock UI. Wait for the stock home screen, then charge on the Mac cable.
   - Keep-awake not confirmed at start or at a 60 s check, and again at the next check (about a minute after the first failure): Folio exits to the stock UI. Wait for the stock home screen, then pull the logs (Phase H step 2). A failure seen only at a powerd event or a config reload shows the toast and does not exit.

   **If every try to start the stock UI fails** (about 2½ minutes of retries), the launcher reboots the Kindle; wait up to 4 minutes for the stock home screen (a reboot takes about a minute). The stock UI comes back after the reboot. A reboot is not a suspend. If the Kindle rebooted (boot screen, then the stock home screen), tap **Folio keep awake** at once and check it prints KEEP-AWAKE OK. If it still does not come back within 4 minutes, follow §7.5.

   If-fail (other): the launcher restores the stock UI and writes why to `log.txt`. Exit to Kindle and stop. STOP: the device stops responding; follow §7.5.

2. **Acceptance tests** (§7.4), short tests first: 1, 3, then 2, 4, 6.
   - Test 3 needs `sleep_after_minutes = 1` in `config.toml`. Set it over USB BEFORE tapping **Folio**. To restore it after the test: exit to Kindle first, wait for the stock UI, then plug in and edit `config.toml` from the Mac back to 10. Eject, then relaunch Folio if more tests remain.
   - Tests 7 and 8 need SSH: mark them "skipped: no SSH".
   - Test 9: the power probe is a stock-UI scriptlet. It cannot run while Folio holds the screen. Exit to Kindle, wait for the stock UI, run "Folio power probe" as in Phase F, then relaunch Folio if more tests remain.
   - Test 5 plugs into the Mac while Folio runs: mark it "skipped until USB_STATE_PATH is set". Tests 10 to 13 also need `USB_STATE_PATH`: mark them "skipped until set" (unless a later binary with it set has passed Phases A to D).

   Pass: every test that ran passed, and the device stayed awake. If-fail: stop that test, exit to Kindle, and record what you saw. STOP: the keep-awake toast shows; exit to Kindle, then stop. If the device stops responding, follow §7.5.

3. **Reading tests** with the fixtures in `books/`: `alice-epub2.epub`, `moby-epub3.epub`, `three-page.pdf`, `utf8-long.txt`, `latin1.txt`, `crlf.txt`, `sample.md`. Check page turns, the footer ("N min", the minutes left in the chapter, on the left, and on the right: until the pages are counted, the chapter and the page in it ("Ch 1/3 · 1/2"), then the place in the whole book ("12 / 240"); no chapter title; a PDF has no footer), the reading menu (Smaller, Bigger, Letters, Chapters, Back to page N), PDF zoom (100 to 300%) and pan by swipe (a page turn resets pan; Full page resets the view), and that an empty file shows its message.

   Pass: each book opens and turns pages, and each check above looks right. If-fail: note the file and the screen. STOP: the device stops responding; follow §7.5.

4. **Wi-Fi upload from the phone**, with folder select: in the Library tap **Wi-Fi** (Get books), pick a folder on the upload page, and send a file. Check it lands in that folder. Send one more with the root selected, and one of each format: `.epub`, `.pdf`, `.md` and `.txt`. Also send a `.zip` holding one `.md` with images. The Library shows the new books, with the message `Uploaded <name>` (or `Uploaded N books`) the next time it is drawn. **Done** on Get books returns to the Library.

   Pass: both files land in the right folders and the Library shows them. If-fail: note the page message. STOP: the device stops responding; follow §7.5.

5. **v6 UI checks:** the New folder keyboard (lowercase, a capital at the start of a name and after a space; the Shift key on the letter page makes the next letter a capital; the 123 page has the digits and the signs `- _ . , ! ( ) @ ' & # + = ;`, and `/ \ :` are refused); the toasts `✓ Made`, `✓ Moved`, `✓ Deleted`, `✓ Locked`, `✓ Unlocked`, `Hold 3 seconds` and `No more levels`; the " 2" suffix on a folder or move name clash; the Move list (My Books, then paths such as "Fiction › Classics"). Toasts stay until the next tap. Then the new tests in §7.4 (16 to 33).

   Pass: each looks as written. If-fail: photograph the screen and note it. STOP: the device stops responding; follow §7.5.

### Phase H: finish

1. **Exit to the stock UI.** In the Library, tap **Menu**, then **Exit to Kindle**. `preventScreenSaver` stays 1, so the stock UI does not auto-sleep either.

   Pass: the Folio "Returning to Kindle…" frame shows, then the stock home screen comes back, and `log.txt` has the line `UI restored, exit code N`. Do not rely on on-screen "Folio stopped…" text: it may not show once the UI restarts. After Exit, wait up to 4 minutes: the launcher retries starting the stock UI for about 2½ minutes, then reboots the Kindle (a reboot takes about a minute). If you choose Exit to Kindle and the screen is still on Folio, wait before you try again.

   If the launcher is killed instead (no message), a guardian starts the stock UI with the same retries, so wait up to 4 minutes.

   If the stock UI is already running when Folio exits, the restore counts as success. After the stock UI returns, the launcher sets `preventScreenSaver` to 1 again at 10, 30, 60 and 120 s. Do not change it by hand.

   If the stock UI does not start after the retries, the launcher reboots the Kindle; the stock UI comes back after the reboot (not a suspend). If the Kindle rebooted (boot screen, then the stock home screen), tap **Folio keep awake** at once and check it prints KEEP-AWAKE OK. If it still does not come back within 4 minutes, follow §7.5.

   If the screen says `UI RESTORE FAILED - see RUNBOOK 7.5`: wait up to 4 minutes, then follow §7.5. Photograph the screen and note the time. If-fail (other): exit to Kindle again once. STOP: the screen stays on Folio; follow §7.5.

2. **Pull the logs to the Mac** (plug the Kindle into the Mac first):

   ```sh
   kindle/scripts/copy-to-kindle.sh --pull-logs
   diskutil eject /Volumes/KINDLE
   ```

   It copies `log.txt`, `keep-awake.log`, `install.log`, `usb-probe.txt`, `power-probe.txt` and `hall-probe/` to `~/kindle-logs/<UTC date>/` and prints the folder (missing files are skipped).

   Pass: `log.txt`, `keep-awake.log` and `install.log` are in `~/kindle-logs/<UTC date>/`. If-fail: note which file is missing. STOP: none.

3. **Record the results** in FACTS.md and the session notes, and send the logs back.

### Still open after this session

- Touch calibration and long-press timing (M2).
- UART TX pad voltage (Step 2.9). Required before S2.
- eMMC backup (§3). This is the hard gate before M6.
- The upstart job for M6, only after the eMMC backup gate has passed.
- SSH: still unavailable. UsbNetLite or a Wi-Fi dropbear from a scriptlet (Step 2.5 options).
- `USB_STATE_PATH`, until the USB probe shows `CONFIGURED` (FACTS.md open item).
- **Next iteration feature: USB drive mode in Folio.** The code exists (USB screen, writes paused, rescan on eject) but is inert while `USB_STATE_PATH` is `None`. Steps:
  1. Finish branch `park/usb-probe-battery` (probes ignore a battery `power_supply` that reports `online=1` unplugged, and print why they think USB is attached). Run `check-scriptlets` and `test-launchers`.
  2. Copy the fixed probes. Tap **Folio USB probe** unplugged, then plugged in, then after eject. Pull the logs and find the state file that flips `DISCONNECTED` -> `CONFIGURED`.
  3. Fill `USB_STATE_PATH`, rebuild, restage, reinstall (Phases A to D), then run tests 5 and 10 to 13.
  Until then: file transfer is over Wi-Fi upload, and Folio is exited before the Kindle is plugged into the Mac.
- **Next iteration feature: Hindi and Marathi (Devanagari) books.** Folio bundles only Latin Noto fonts. Add Noto Sans Devanagari (OFL) and per-glyph font fallback in `folio-layout` (swash already shapes), then test with a Hindi and a Marathi EPUB.

Files on the Mac:

- `~/kindle-stage/`: staged kits from `kindle/scripts/stage-device-kit.sh` (`<UTC date>-<short sha>/`, with `latest` pointing at the newest).
- `~/kindle-backup/usb-2026-10-11/`: Step 1.4 copy.
- `~/kindle-backup/usb-2026-10-11.sha256`: its checksums.
- `~/kindle-backup/jailbreak/`:
  - `WinterBreak.tar.gz` (v2.1.0, SHA-256 `dc04fff5…`)
  - `Update_hotfix_universal.bin` (SHA-256 `94d5c052…`)
  - `Filler.sh` (not used)
- `~/kindle-backup/gpl/`: Amazon GPL source for this device and firmware.
  - `Kindle_src_5.16.2.1.1_4097490002.tar.gz` + `.sha256`
  - `k/`: the extracted mxcfb, input and EPDC driver files.
- `~/kindle-logs/`: `folio-facts-2026-10-11-2148.txt`, `folio-ssh-probe-2026-10-11-2202.txt`, and this session's pulled files and `hall-probe/` in `~/kindle-logs/<UTC date>/`.

---

## 0. Before you start

### Safety rules

1. Keep the charger plugged in unless a step says to unplug it (Step 3.8).
2. Never use a 3.3 V UART adapter. UART pads are 1.8 V logic (verify).
3. Stop on any unexpected screen. Note what you saw. Do not keep pressing buttons.
4. Finish one stage's exit line before the next stage.
5. The power button is BROKEN. Use the reboot methods below.
6. LanguageBreak (Step 2.2) WIPES the Kindle. Read its warning before S1.

### Reboot without the power button

- Settings > ⋮ (top-right menu) > Restart. Confirmed on 5.16.2.1.1 (2026-10-11).
- Over SSH: `reboot` (verify).
- Neither works: stop, connect the charger, ask the owner.
  Use the emergency hatch (step 2.7) only as the hotfix page says.

---

## 1. S0 Prep

### Step 1.1: Charge the Kindle

1. Plug in the charger until the battery shows 100% (verify menu path).

Check: battery 100%. Below 100%, do not start S1.

### Step 1.2: Record the firmware version

1. Settings > Device Info. Write down the firmware version.

Check: version written down. If not, photograph the screen.

### Step 1.3: Airplane mode

1. Settings > airplane mode on (verify menu path). Keep it on until the end of S1.

Check: airplane mode is on.

### Step 1.4: Copy the visible USB drive to the Mac

1. Connect the Kindle by USB. Find the drive name: `ls /Volumes/`. On this device it is `KINDLE` (all caps); use that in the commands below.
2. Copy it (before S1):

```sh
mkdir -p ~/kindle-backup/usb-$(date +%F)
rsync -a /Volumes/Kindle/ ~/kindle-backup/usb-$(date +%F)/
```

3. Compare:

```sh
find /Volumes/Kindle -type f | wc -l
find ~/kindle-backup/usb-$(date +%F) -type f | wc -l
diff -rq /Volumes/Kindle ~/kindle-backup/usb-$(date +%F)
```

Check: both counts match and `diff` prints nothing. This is a full copy, so it includes Amazon books, even though Folio does not keep them (DESIGN §1).

If it fails: wrong name → use `ls /Volumes/`. rsync error → stop, do not start S1. Counts or `diff` differ → run rsync again.

Exit: every Check above passes.

---

## 2. S1 Jailbreak

Exact file names and versions live on the linked pages. Do not guess them.

### Step 2.1: WinterBreak (first try)

1. Follow https://kindlemodding.org/jailbreaking/WinterBreak/ in order.

Notes from the 2026-10-11 run (done, worked first try):

- First fill the storage to about 70 MB free (the page's "prevent automatic updates" step). Use 1 MB `dd` writes into `fill_disk/` and check `df -k` after each file. Do not use `Filler.sh`: it writes before confirming, and on macOS it may make sparse files.
- The page's "reboot" step: use Settings > ⋮ > Restart.
- Copy with `COPYFILE_DISABLE=1 rsync -rtv` from the extracted folder to the drive root, then delete the `._*` files macOS adds. Check with `cmp`.
- Opening the Store turns airplane mode off (tap Yes). This is required. Turn it back on after.
- Keep `fill_disk/` until OTA is blocked (Step 2.6).

Check: `documents/JAILBROKEN.txt` appears on the USB drive ("You are jailbroken!"), and text scrolls on screen before the GUI restarts. If it fails: stop. Get a fresh owner go-ahead before 2.2 (DESIGN §11 row 20).

### Step 2.2: LanguageBreak (fallback, WIPES the device)

**Warning: this step wipes the Kindle. Amazon data is lost, and no eMMC image exists yet.** The owner accepted this risk (DESIGN §11 row 20). Only do this after Step 1.4 and a fresh owner go-ahead.

1. Confirm the Step 1.4 USB copy is complete.
2. Follow https://github.com/notmarek/LanguageBreak in order.

Check: the device boots and the jailbreak sign appears (verify on the page). If it fails: stop. Do not repeat the wipe. Note what you saw and ask the owner.

### Step 2.3: Install the hotfix

1. Follow https://kindlemodding.org/kindle-hacking/hotfix.html and install it as the page says.

WinterBreak note: the setup page says "You may skip this if you jailbroke using Winterbreak … The hotfix has already been installed for you."
(https://kindlemodding.org/jailbreaking/Legacy/post-jailbreak/setting-up-a-hotfix/).

- So do not install `Update_hotfix_universal.bin`.
- Checked 2026-10-11 with the folio-facts scriptlet: installed.
  - `/var/local/kmc/` holds `kpm`, `fbink`, `sh_integration_launcher` and `gandalf`.
  - `su` there is a link to `gandalf` (setuid root).
  - `/etc/upstart/kmc.conf` runs `/mnt/us/emergency.sh` at boot if it exists.
    That is the emergency hatch for Step 2.7.

Check: the hotfix is listed as installed (verify on the page). If it fails: stop. Note the error.

### Step 2.4: Install KUAL and MRPI

1. Follow the KUAL and MRPI steps on the hotfix page (exact package names: verify there). Keep the install files on the Mac.

WinterBreak note (2026-10-11): it uses the newer "hdnext" stack.

- It pre-installs KPM, a package manager you run as `;kpm …` commands in the home-screen search bar.
- Apps are scriptlets: `.sh` files in `documents/`.
- Its "What's Next" page says KUAL "is now obsolete and does not work"
  (https://kindlemodding.org/jailbreaking/whats-next/installing-homebrew.html).

This affects Folio.

- DESIGN S3 and `kindle/launchers/kual/` assume KUAL.
- 2026-10-11: no `extensions/` or `mrpackages/` on the drive. KUAL is not installed.
- Scriptlets work: `folio-facts.sh` and `folio-ssh-probe.sh` both ran from the library.
- **Decision for v1: launch Folio from a scriptlet.** Files live in `kindle/launchers/scriptlets/` and are copied to `documents/` on the Kindle.
  - `folio-install.sh` copies the binary from `/mnt/us/folio/folio`.
  - `folio-launcher.sh` runs `folio run` and restores the UI on exit.
  - `folio-m1.sh` runs the M1 display test.
- Then update DESIGN S1/S3 and `kindle/launchers/kual/` to match.

Check: tapping the scriptlet in the library runs it. If it fails: stop. Note the error.

### Step 2.5: Install USBNetwork

1. Follow the install notes on the hotfix or WinterBreak page (verify which).

On WinterBreak, check whether USBNetwork is a KPM package first: `;kpm update`, then look for it (verify). This needs Wi-Fi on for a short time; `fill_disk/` stays in place while it is on.
2. Note the default IP and user it sets up: IP (verify), user (verify). Connect the Kindle by USB, then run on the Mac:

```sh
ssh KINDLE_USER@KINDLE_IP
```

Check: you get a shell prompt on the Kindle. If it fails: check the IP and user in the install notes (verify), try another cable or port, and run `ifconfig` on the Mac (verify).

#### Probe result (2026-10-11)

Amazon's own SSH and USB-network jobs exist, but their programs are missing:

| Piece | State |
|---|---|
| `/etc/upstart/sshd.conf` | Runs `/usr/local/sbin/dropbear`. **Binary missing.** No host key, no `/etc/ssh` |
| `initctl status sshd` | Says `start/running`, but the binary is absent. Treat as not working |
| `/etc/upstart/usbnetd.conf` | Runs `/usr/local/sbin/usbnetd`. **Binary missing.** Job is `stop/waiting` |
| `/etc/upstart/usbnet-autostart.conf` | If `/mnt/base-us/ENABLE_USBNET` exists, calls `lipc-set-prop com.lab126.usbnetd cmConnect`. Useless without usbnetd |
| `/usr/sbin/usbnetwork` | Present (stock). Contents not read yet |
| Kernel modules loaded | `g_mass_storage`, `libcomposite`. No USB Ethernet gadget loaded |
| `volumd useUsbForNetwork` | rw Int, 0 |
| root | Shell `/bin/sh`, home `/tmp/root`. Password unknown |

Options for next session (none tried):

1. **UsbNetLite** (`notmarek/kindle-usbnetlite` 1.0.M). Ships dropbear and USB networking.
   It is an MRPI package and WinterBreak has no MRPI.
   Check whether its `.bin` can be unpacked on the Mac and its install script run
   from a scriptlet instead.
2. **Over Wi-Fi.** A static ARM dropbear started from a scriptlet, reached over Wi-Fi.
   Needs airplane mode off, so do it after `fill_disk/` is decided.
3. **No SSH for §3.** Dump partitions from a scriptlet to `/mnt/us`, then copy over USB.
   Problem: about 70 MB free. Partition p1 is 450 MB and p4 is the user store itself.
   Only works for the small partitions unless `fill_disk/` is deleted.

Read first, with one more scriptlet: `/usr/sbin/usbnetwork`, and whether
`/lib/modules/3.10.53-lab126/` has `g_ether.ko` (only `usbnet.ko`, the host side, was found).

### Step 2.6: Block OTA updates

WinterBreak note: the disable-OTA page says "You may skip this if you jailbroke using Winterbreak … OTA updates have already been blocked for you."

- Still check it over SSH.
- Keep `fill_disk/` until it is confirmed.
- Then delete `fill_disk/` and any `.bin` or `update*.partial` files in the drive root, and empty the Mac Trash for the drive.

1. Check the root filesystem is writable (verify how, e.g. `mount` output over SSH).
2. Before renaming anything, write the original path of each file in FACTS.md.
3. Run the `renameotabin` step from the WinterBreak or hotfix instructions (exact command and path: verify).

Rollback: rename each file back to its recorded original path.

Check: the Kindle does not offer an update (Settings > Device Info, verify).

If it fails: do not reboot. Note the message.

### Step 2.7: Test the emergency hatch

The hatch is the hotfix kmc job plus `/mnt/us/emergency.sh`.

Confirmed 2026-10-11: `/etc/upstart/kmc.conf` runs `/bin/sh /mnt/us/emergency.sh`
on `framework_ready` if the file exists, then skips the rest of its own start.
The file does not exist now. It can be created over USB without SSH.

1. Check the script is there:

```sh
ssh KINDLE_USER@KINDLE_IP "ls -l /mnt/us/emergency.sh"
```

2. Copy the trigger command and pass sign from https://kindlemodding.org/kindle-hacking/hotfix.html. If the page does not say, mark this step not done and ask the owner.

Check: the script runs and the Kindle recovers as the hotfix page says. If it fails: do not go to S2. Ask the owner.

### Step 2.8: Run custom code, airplane mode off, check Wi-Fi

1. Open KUAL and run one entry from the installed menu (verify which).
2. Turn airplane mode off (Settings, verify menu path).
3. Check the Wi-Fi interface:

```sh
ssh KINDLE_USER@KINDLE_IP "ip addr show wlan0"
```

Check: wlan0 shows state UP (verify output format). If `ip` is missing, use `ifconfig wlan0`. If it fails: airplane mode on, wait 30 seconds, off, check again.

### Step 2.9: Measure the UART TX pad (required before S2)

1. Multimeter on DC volts. Black probe on GND pad, red probe on TX pad (pad positions: verify). Read with the Kindle on (verify).
2. Connect a UART adapter only if TX reads about 1.8 V AND the adapter is 1.8 V (check its label). Otherwise connect nothing.

Check: the TX voltage is written in FACTS.md. If it fails: reading not about 1.8 V → connect nothing. Stop and ask the owner.

Note: safe mode (`SAFE` file) is only active from S4 (DESIGN §6.2).

Exit: every Check above passes.

---

## 3. S2 Backup and recovery test

Do NOT skip this stage. It is the safety net.

### Step 3.1: List the partitions

```sh
ssh KINDLE_USER@KINDLE_IP "cat /proc/partitions"
```

Use the names exactly as the device shows them. Keep the block counts for Step 3.4.

Check: you see mmcblk0 and its pN partitions. If it fails: stop. Check the SSH connection first.

### Step 3.2: Set the backup folder

Run once in your shell. Use the same shell for all of §3.

```sh
BK=~/kindle-backup/emmc-$(date +%F)
mkdir -p "$BK"
```

These commands only read from the Kindle. Never run `dd` with `of=/dev/...` on the Kindle.

### Step 3.3: Dump each partition to the Mac

Dump to a `.part` file, one partition at a time. Replace N with the number from Step 3.1.

```sh
ssh KINDLE_USER@KINDLE_IP "dd if=/dev/mmcblk0pN bs=1M" \
  > "$BK/mmcblk0pN.img.part"
```

Then the whole disk:

```sh
ssh KINDLE_USER@KINDLE_IP "dd if=/dev/mmcblk0 bs=1M" \
  > "$BK/mmcblk0.img.part"
```

If the device lists mmcblk0boot0 or mmcblk0boot1, dump those too (verify).

Steps 3.4 and 3.6 apply to every `.part` file, including the whole-disk `mmcblk0.img.part` (device path `/dev/mmcblk0`).

Check: each `.part` file exists and is not empty. If it fails: dump it again into the same `.part` name. If a `.img` already exists, do not dump it again.

### Step 3.4: Check the size

Expected bytes = blocks × 1024 (blocks from Step 3.1).

```sh
stat -f %z "$BK/mmcblk0pN.img.part"
```

Check: the number matches blocks × 1024. If it fails: dump that partition again.

### Step 3.5: Check the device has sha256sum

```sh
ssh KINDLE_USER@KINDLE_IP "which sha256sum"
```

If it is missing, use busybox instead (verify):

```sh
ssh KINDLE_USER@KINDLE_IP "busybox sha256sum </dev/null"
```

Check: one of the two commands runs. If it fails: stop and ask the owner.

### Step 3.6: Compare checksums, then rename

Device hash (reads the partition directly):

```sh
ssh KINDLE_USER@KINDLE_IP "sha256sum /dev/mmcblk0pN"
```

Use `busybox sha256sum` here if Step 3.5 said so.

Mac hash:

```sh
shasum -a 256 "$BK/mmcblk0pN.img.part"
```

Check: the two hashes are identical. Then:

```sh
mv -n "$BK/mmcblk0pN.img.part" "$BK/mmcblk0pN.img"
```

`mv -n` never overwrites an existing `.img`. It can stay silent when it skips, so check the `.part` file is gone:

```sh
ls "$BK"/*.part
```

Check: "No such file" once all are done. If a `.part` file is left: its `.img` already exists. Compare the two hashes, and ask the owner before deleting either. If hashes differ: dump that partition again. Do not go on until every file, including `mmcblk0.img`, matches.

### Step 3.7: Keep a second copy

Copy the backup folder to a second place, e.g. an external drive (path: verify).

```sh
rsync -a "$BK/" /Volumes/BACKUP_NAME/emmc-$(date +%F)/
```

Check: the second copy has the same file count and sizes.

### Step 3.8: Recovery test (USB, SDP mode, boot-only)

Goal: reach a fastboot prompt. This test must not write to the eMMC.

You need: uuu (NXP mfgtools), fastboot (e.g. `brew install android-platform-tools`, verify), the patched u-boot from MollySophia `imx6_android_u-boot_kindle`, and the notes at https://github.com/fgarancini/kindle-kt3-sy69jl-recovery

1. Power the Kindle off over SSH (verify command).
2. Unplug the charger. Confirm the screen shows nothing (verify).
3. Connect micro-USB to the Mac. Enter SDP mode as the fgarancini page says (verify key combo).
4. Check the USB ID. Expect VID 0x15a2, PID 0x0063:

```sh
system_profiler SPUSBDataType | grep -i -B2 -A6 "15a2"
```

Check: the output shows Vendor ID 0x15a2 and Product ID 0x0063.

5. Load the patched u-boot, boot-only, with the exact command from the fgarancini repo (verify):

```sh
uuu "SDP: boot -f <patched-u-boot>.imx"
```

**Never run a uuu script containing `SDP: write`, `FB: flash` or `FB: ucmd` that writes. This step must not write to the eMMC.**

6. Check fastboot. Expect VID 0x1949, PID 0xd0d0 (DESIGN §5):

```sh
system_profiler SPUSBDataType | grep -i -B2 -A6 "1949"
fastboot devices
```

Check: the output shows Vendor ID 0x1949 and Product ID 0xd0d0, and the Kindle serial shows in `fastboot devices`.

If it fails: try another cable and port once, and check the uuu and fastboot versions (verify). Still failing: connect the charger, then stop and ask the owner.

### Step 3.9: Get back to normal boot

1. Run `fastboot reboot` (verify). Wait for the Kindle to start.

Check: the Kindle boots to its normal screen and SSH works again. If it fails: connect the charger and retry. If it still does not boot, stop and ask the owner.

Exit: every Check above passes.

---

## 4. Mac dev setup

### Step 4.1: Set up Rust paths and install

Add these to `~/.config/zsh/.zshrc` (keep $HOME free of dotfiles):

```sh
export CARGO_HOME=~/.local/share/cargo
export RUSTUP_HOME=~/.local/share/rustup
export PATH="$CARGO_HOME/bin:$PATH"
```

Install rustup per rustup's official instructions (verify). Restart the terminal, then:

```sh
rustc --version
cargo --version
```

Check: both print a version. If it fails: run `echo $CARGO_HOME` to check the exports.

### Step 4.2: Check the pinned toolchain and add the target

The project already has `rust-toolchain.toml` at the root, pinned to 1.98.1, with the Kindle target and clippy and rustfmt. Check it:

```sh
cat rust-toolchain.toml
```

Pass: `channel = "1.98.1"` and `targets` includes `armv7-unknown-linux-musleabihf`. Change the pin only after a tested upgrade. Then:

```sh
rustup target add armv7-unknown-linux-musleabihf
```

Check: the command says the target is installed.

### Step 4.3: Linker (no zig needed)

`.cargo/config.toml` links the Kindle target with `rust-lld` and Rust's
bundled musl. Nothing extra to install.

Tried 2026-10-11: `cargo zigbuild` (0.23.4, zig 0.17.0) fails to link.
Zig's musl lacks `fminimum_num`, `fminimum_numf`, `fmaximum_numf`.
Do not switch back to zigbuild unless that is fixed.

### Step 4.4: Build

Target: `armv7-unknown-linux-musleabihf` (hard-float, static, `cortex-a9`). NOT `musleabi`.

```sh
cargo build --target armv7-unknown-linux-musleabihf --release
```

Check: the build ends with no errors. Binary: `target/armv7-unknown-linux-musleabihf/release/folio`.

First build 2026-10-11: 5,311,564 bytes, SHA-256 `bfbe2232…` (changes with code).

If it fails: read the first error. Do not change the target back to musleabi.

### Step 4.5: Install binutils and set READELF

macOS ships no readelf. `file` gives a quick first check:

```sh
file target/armv7-unknown-linux-musleabihf/release/folio
```

Want: `ELF 32-bit LSB executable, ARM, EABI5 … statically linked`.
Checked 2026-10-11 on the old soft-float build: no INTERP or DYNAMIC header,
`e_flags` 0x05000200. The hard-float build has `e_flags` 0x05000400 and
`Tag_ABI_VFP_args: VFP registers`; it is static, so it does not share the
soft-float userland ABI.
For the full check, install binutils:

```sh
brew install binutils
READELF="$(brew --prefix binutils)/bin/readelf"
ls "$READELF"
```

Use the same shell for Step 4.6. The variable exists only in that shell.

Check: `ls` shows the path.

### Step 4.6: Check static and hard-float

```sh
"$READELF" -d target/armv7-unknown-linux-musleabihf/release/folio
"$READELF" -A target/armv7-unknown-linux-musleabihf/release/folio
```

Check: no `NEEDED` lines (static), `Tag_ABI_VFP_args: VFP registers` is
present (hard-float), and the `.fpu` or object attributes show VFPv3 for
Cortex-A9. Also confirm on the device that `/proc/cpuinfo` Features lists
`vfpv3` and `neon` or `vfpd32`: `folio-install.sh` and the launchers refuse
without them.

If it fails: a `NEEDED` line means a shared library; a missing
`Tag_ABI_VFP_args` means soft-float. Do not copy the binary to the Kindle.
Fix the build.

Exit: every Check above passes.

---

## 5. M1: display test (copy and run)

M1 draws text on /dev/fb0 (full GC16). Run it only after the Amazon UI is stopped.

### Step 5.1: Read device facts first (BEFORE M1 code)

Already done (RUNBOOK Status, 2026-10-11). The facts are in FACTS.md.
If any framebuffer, mxcfb ioctl or waveform row is empty, do not run M1.

### Step 5.2: Copy the binary to the Kindle

SSH is not available on this device (Step 2.5). The only way is over USB, with the **Folio install** scriptlet.

1. Write down the SHA-256 of the Mac binary:

```sh
shasum -a 256 target/armv7-unknown-linux-musleabihf/release/folio
```

2. Copy the binary and its checksum into the Kindle's USB drive, with the binary named `folio.new`:

```sh
cp target/armv7-unknown-linux-musleabihf/release/folio /Volumes/KINDLE/folio/folio.new
(cd /Volumes/KINDLE/folio && shasum -a 256 folio.new > folio.new.sha256)
```

Run `shasum` inside the folder, so the file name in `folio.new.sha256` is just `folio.new`.
3. Eject the Kindle properly: `diskutil eject /Volumes/KINDLE`.
4. Tap **Folio install** in the library. It checks `folio.new` against `folio.new.sha256`, keeps the current binary as `folio.prev`, and installs `folio.new` as `/mnt/us/folio/folio`.
5. It prints `INSTALLED <first8>…<last8>` on the screen (the first and last 8 hex characters of the hash), or `INSTALL FAILED ...`.

Check: the first 8 and last 8 characters on the screen match the Mac hash from step 1, and `/mnt/us/folio/folio` is the new binary. If it fails: the `INSTALL FAILED` message says why (missing `folio.new`, or checksum mismatch). Copy `folio.new` and `folio.new.sha256` again and retry once. Do not tap **Folio** until the install passes.

### Step 5.3: Stop the Amazon UI

M1 must have the screen to itself.

Over SSH (not available: Step 2.5):

```sh
ssh KINDLE_USER@KINDLE_IP "stop lab126_gui"
```

With the scriptlet, the scriptlet stops it for you.

Check: the Amazon UI disappears. If not, ask the owner. Do not run M1.

### Step 5.4: Run the test

Over SSH (not available: Step 2.5):

```sh
mkdir -p ~/kindle-logs
ssh KINDLE_USER@KINDLE_IP "/tmp/folio m1 2>&1" \
  | tee ~/kindle-logs/m1-$(date +%F-%H%M).log
```

With the scriptlet, tap **Folio M1** in the library. The scriptlet:
- stops the Amazon UI,
- copies the binary to `/tmp/folio`,
- runs `/tmp/folio m1`,
- restores the UI on exit.

The subcommand `m1` is required. Without it the binary prints usage and exits 0 (`crates/folio-app/src/main.rs:28-31`). Wait for the full refresh.
Check: the test text is visible on the screen (look, not only the log). If not, say what you see; do not run it again in a loop.

### Step 5.5: Restore the Amazon UI

Over SSH (not available: Step 2.5):

```sh
ssh KINDLE_USER@KINDLE_IP "start lab126_gui"
```

M1 draws one frame and exits quickly, so the text may be on screen only briefly. If the scriptlet was used, it restores the UI when it exits. If it was not, run this to bring the UI back:

```sh
start lab126_gui
```

from a shell (verify command). Do not use `stop` here: it stops the UI.

If the screen stops responding, follow §7.5 first. Over SSH, try `ssh KINDLE_USER@KINDLE_IP "reboot"` (verify).
Exit: every Check passes, the M1 text was seen on screen, and the Amazon UI is restored (DESIGN §5).

---

## 6. Device facts log

Moved to [FACTS.md](FACTS.md).


---

## 7. Power and sleep

Read AGENTS.md first. Hard rule: the power button is broken, so the device must never suspend. Only a fully drained battery and the charger can recover a suspended device.

### 7.1 Root cause (2026-10-12 incident, found by audit on 2026-10-20)

1. Folio never stopped powerd's own idle suspend. `preventScreenSaver` was never set, because `POWERD_PREVENT_SCREENSAVER_VALUES` was unfilled and `block_screensaver` returned `Unverified`.
2. Folio stops `lab126_gui` while it runs. When powerd suspends, no stock UI is left to handle the wake.
3. Folio's sleep corner called `suspend()`, which also returned `Unverified` (`POWERD_SUSPEND_EVENT` unfilled). The error was only logged, so the sleep was never a real sleep, and the device suspended by itself.
4. Folio read `KEY_POWER` only from `/dev/input/event0` (touch). The power button, even if it worked, was ignored.
5. The power-press exit skipped `stop_upload()` and `save_library()`, so Wi-Fi stayed on after Upload.
6. There was no resume detection, so a redraw after a wake never happened.
7. Tests used `MockPower`, which always succeeded, so the `Unverified` errors were invisible.

### 7.2 Design now (DESIGN §2, §7.9)

- `preventScreenSaver` is 1 while Folio runs and is never reset to 0. The launchers set it to 1 before they start `lab126_gui`. Config: `[power] keep_awake` (default true).
- Sleep is soft: the Sleep button (the Menu sheet, or the moon in the reading menu), or idle time (`[power] sleep_after_minutes`, default 10, 0 = never). Folio saves, turns Wi-Fi off, draws the sleep picture with "Tap to wake", and waits with no redraws. A tap, a long press or a swipe wakes it and redraws the previous screen. The power button does nothing.
- A power press is logged only. It never sleeps, wakes or exits.
- Folio never calls powerd suspend or writes `/sys/power/state`.
- Every exit (Exit to Kindle, SIGHUP/INT/TERM, error, caught panic) calls `App::shutdown`: save, Wi-Fi off, upload stopped.
- Resume detection: if `CLOCK_BOOTTIME` runs more than 5 s ahead of `CLOCK_MONOTONIC`, Folio logs it and redraws.
- powerd events (`lipc-wait-event`, optional) are logged. On `goingToScreenSaver`, Folio re-asserts keep-awake. This is diagnostics only.

### 7.3 Read-only power probe

Run it when the device is awake and in any state. It only reads.

1. Copy `kindle/launchers/scriptlets/folio-power-probe.sh` to the Kindle's `documents/` folder over USB (`/Volumes/KINDLE/documents/`).
2. Eject. Tap **Folio power probe** in the library. This is a stock-UI scriptlet: it needs the stock UI on screen, so it cannot run while Folio holds the screen. If Folio is running, exit to Kindle first and wait for the stock UI. The scriptlet runs itself and its output shows on the screen (verify). No SSH or KUAL is needed. Relaunch Folio afterwards only if more tests remain.
3. Plug in USB and copy `/mnt/us/folio/power-probe.txt` to the Mac.

The file has the Folio binary hash, `/proc/bus/input/devices`, powerd's lipc properties (`status`, `preventScreenSaver`, `deferSuspend`, `powerButton`), which lipc tools are on PATH, input wakeup flags, and the last 200 lines of `log.txt`.

**Hall magnet test (optional, part of the same probe):** the probe runs a 15 s read-only capture of `/dev/input` and lipc events. When the console prompts, slide a weak fridge magnet slowly along the right and bottom bezel. Captures go to `/mnt/us/folio/hall-probe/`. Copy that folder to the Mac with `power-probe.txt`. The probe reads only, so it never suspends the device.

If the screen goes to sleep during the magnet test, take the magnet away. If it stays asleep, plug the Kindle into the Mac (§7.5 step 2). Record the result in the session notes: whether it slept, when, and whether the magnet was near the bezel.

### 7.3.1 Wake source check (verify)

Run it on the stock UI with Folio not running. It is read-only except the
keep-awake assert (`preventScreenSaver = 1`): it never suspends, never writes
sysfs, `wakealarm` or `power/wakeup`, never mounts, and never stops or starts
the stock UI. It takes about 3 minutes, bounded by elapsed time, and returns
1 to keep-awake on every exit path. (verify the on-screen prompts and that the
log appears.)

1. Copy `kindle/launchers/scriptlets/folio-wake-check.sh` to `documents/` with the
   other scriptlets (the kit script stages it). Eject.
2. Tap **Folio wake check** in the library. If Folio is running it refuses.
   Confirm the screen says keep-awake was confirmed; if it says
   `WAKE CHECK STOPPED: keep-awake not confirmed`, do not continue.
3. For the ~60 s magnet stage, move a weak fridge magnet slowly around all
   four edges and across the front, on and off the sensor. The result is
   shown as `MAGNET: found`, `no reaction` or `no sensor`. When
   `hall_detect` changes both ways (0 and 1, then back) the stage ends about
   5 s later.
4. For the ~60 s USB stage, if the screen says power is plugged in, first
   unplug the cable (it waits up to 30 s). Then plug in a **wall charger or
   power bank**, never a computer (a computer can take `/mnt/us` away). The
   stage ends about 5 s after a clear event. It reports one of:
   `USB: event seen, PMIC irq yes`, `USB: event seen, PMIC irq no`,
   `USB: no event`, `USB: not tested (still plugged in)` or
   `USB: stopped (computer)`. The PMIC interrupt is the `bd7181x` line in
   `/proc/interrupts`; it is logged separately from the USB interrupt total.
5. Photograph the final screen:
   `WAKE CHECK DONE`, `MAGNET: ...`, `USB: ...`, `TIMER: present|missing`,
   `KEEP-AWAKE: 1`. Then plug in USB and copy `/mnt/us/folio/wake-check.txt`
   (or `/tmp/folio-wake-check.txt` if `/mnt/us` was not mounted at the end)
   to the Mac.

What the results mean (see the log's "proves / does not prove" lines):

- `MAGNET: found` proves the magnet changed `heisenberg_hall*/hall_detect`
  and/or the hall interrupt count while awake. It does **not** prove a magnet
  wakes from a real suspend. The GPL kernel driver reads one GPIO (1 = magnet
  / cover closed, 0 = open), requests both edges and calls `enable_irq_wake`;
  an absent/unwired sensor still creates `hall_detect` after a successful
  probe and can read a constant value, so `no reaction` does not prove the
  sensor is absent either. `no sensor` only means no `hall_detect` node.
- `USB: event seen, PMIC irq yes|no` proves a non-battery power_supply
  `online` went 0 -> 1 or powerd `isCharging` went 0 -> 1 while awake. It does
  **not** prove USB wakes from suspend. Interrupt and `wakeup_count` changes
  are supporting evidence only (a lone RTC or PMIC interrupt tick is not an
  event). `PMIC irq yes` means the `bd7181x` interrupt count rose during the
  stage; it is the likely wake source but not proof of wake.
- `USB: no event` means external power never went absent -> present.
- `USB: not tested (still plugged in)` means it never saw the unplug, so no
  absent -> present test ran. `USB: stopped (computer)` means a computer USB
  connection was seen; use a wall charger.
- `TIMER: present` means an RTC `wakealarm` node exists; it does not prove
  the RTC alarm IRQ is wake-enabled or wakes from suspend.
- The script never tests a real suspend: the power button is broken, so a
  failed wake could strand the device. Record the log with the results.

### 7.4 On-device acceptance test

Run this on the new binary before the device is trusted again. Record the date, the firmware and the result of each step in FACTS.md. The power button is broken, so button tests are not run. The code path is covered by unit tests.

SSH is not available (Step 2.5). Tests 7 and 8 need SSH: mark them "skipped: no SSH". Tests 5 and 10 to 13 need `USB_STATE_PATH`: mark them "skipped until USB_STATE_PATH is set" until a later binary with it set has passed Phases A to D.

**While Folio is running, do not plug the Kindle into the Mac.** `USB_STATE_PATH` is still `None`, so Folio cannot tell that the Mac has mounted the drive. It keeps writing `log.txt`, `library.json` and positions to `/mnt/us` while the Mac has the FAT volume mounted. That can corrupt files. The USB screen (DESIGN §7.9) cannot appear either. This rule stays until a later binary with `USB_STATE_PATH` set has passed Phases A to D. If you must charge during a test, tap **Exit** first, wait for the stock UI, then plug in. Test 5 plugs in while Folio runs, so it is skipped until then.

**Launcher messages during tests:** `Folio is already starting/running` means wait a minute and do not tap **Folio** again. `Folio NOT started: ...` means do not tap again; STOP and follow Phase G. After **Exit**, wait up to 4 minutes for the stock UI. If it does not come back, or the screen shows `UI RESTORE FAILED - see RUNBOOK 7.5`, follow §7.5.

**Buttons, by picture and place.** The tests name buttons this way. The pictures are the ones drawn on the screen.

| Name in the tests | Picture | Where it is |
|-------------------|---------|-------------|
| Turn | Rotate square | Library top bar, left. Reading menu tool row, after Chapters. Library side bar in landscape |
| Wi-Fi (Get books) | Arcs (signal) | Library top bar, middle |
| Menu | Three bars | Library top bar, right. Opens the Menu sheet |
| Lock (Kids) | Padlock | Library top bar, right, in Kids mode only |
| Menu sheet rows | Text rows | New folder, Move or delete, Kids lock, Sleep (moon), Exit to Kindle (arrow out of a box), Close |
| Books (My books) | House | Reading page: top-left of the reading menu bar |
| Smaller / Bigger | A minus / A plus | Reading menu tool row (text). In a PDF: magnifier minus / magnifier plus (Zoom out / Zoom in) |
| Back to page N | Curved undo arrow | Reading menu tool row. Dimmed until there is a place to go back to |
| Letters | Aa | Reading menu tool row (text only) |
| Chapters | List | Reading menu tool row, when the book has more than one chapter |
| Full page | Tall page | Reading menu tool row (PDF only) |
| Sleep | Moon | Last in the reading menu tool row, and the Menu sheet |
| Chapter back / forward | Double chevrons | Ends of the reading menu slider row |
| Page back / forward | Single chevrons | Either side of the slider in the reading menu |
| Done | Text button | Get books, top bar |

The reading menu opens with a tap in the top band of a page (the top 110 px). A tap on the page closes it.

**Safety for every test:** charge to at least 50% first. If the device stops responding at any point, stop and follow the recovery procedure in §7.5. Note the time and the step in FACTS.md.

| # | Test | Steps | Pass when |
|---|------|-------|-----------|
| 1 | Sleep button and tap wake, 5 cycles | Open a book. Open the reading menu (tap the top band) and tap the moon (Sleep). Wait 2 min. Tap the screen. Repeat 5 times. | Each time the sleep picture shows "Tap to wake". Each tap returns to the same page with a full refresh. `log.txt` has no `suspend` error. |
| 2 | Long sleep, tap wakes | Sleep Folio (reading menu moon) and leave it for 1 hour, unplugged. Tap the screen. | Tap wakes Folio. No reboot, no charger needed. |
| 3 | Idle soft sleep | Set `sleep_after_minutes = 1` in `config.toml` over USB before starting Folio. Leave Folio untouched for 2 min. Tap the screen. To restore: exit to Kindle first (Menu, then Exit to Kindle), then plug in and edit `config.toml` from the Mac back to 10. Eject, then relaunch Folio if more tests remain. | The sleep picture appears after about 1 min. Tap wakes. `log.txt` has `idle for 1 min: soft sleep`. |
| 4 | Get books, then idle sleep | Open Get books (Wi-Fi). Send one file from the iPhone. Leave the screen alone until the idle sleep (set `sleep_after_minutes = 1` as in test 3). Check from the iPhone that the upload page no longer loads. Tap the screen to wake Folio. It opens on Home, not Get books. | The upload page is unreachable while asleep (Wi-Fi off). After the wake the file is in the Library. |
| 5 | Cable plug while in Folio | **Skipped until `USB_STATE_PATH` is set.** Plug in the charger (the Mac USB) while Folio is awake. Plug in the USB cable while Folio is awake. Unplug the cable. Do not run this while Folio runs on the current binary: Folio cannot tell the Mac has the drive. | Folio keeps running and does not exit. The charger does not change the screen. The USB cable shows the USB screen (test 10). Eject returns to the Library. Never suspends. |
| 6 | Stock UI does not suspend | Done in Phase E: the stock UI stayed idle, unplugged, for 25+ minutes. Do not repeat it; after the session, check the probe. | Phase E passed, and `/mnt/us/folio/power-probe.txt` shows `preventScreenSaver` 1. |
| 7 | kill -9 Folio | Needs SSH: skipped until SSH works. Start Folio from the launcher. Over SSH, `kill -9` the `folio` process. Wait 5 s. | The stock UI comes back (the launcher restores it). Leave it idle past its timeout, then touch it: it responds. |
| 8 | Stop signal | Needs SSH: skipped until SSH works. Start Folio. Over SSH, `kill <pid>` (SIGTERM). | `log.txt` shows `stop signal: saving and exiting`. The stock UI comes back. Wi-Fi is off. |
| 9 | Probe | Exit to Kindle first (Menu, then Exit to Kindle): the power probe is a stock-UI scriptlet and cannot run while Folio holds the screen. Wait for the stock UI. Tap **Folio power probe** in the library (§7.3). Then relaunch Folio if more tests remain. | One run captures one snapshot at that moment: `power-probe.txt` is written, and its `log.txt` tail shows the events from the tests already run before you exited. It cannot show tests run after that probe run. |
| 10 | USB plug into the Mac while asleep | Sleep Folio (reading menu moon). Plug the USB cable into the Mac. | Within about 2 s the screen shows "USB connected" and "Eject on the Mac to continue.". Tap does not navigate. Needs `USB_STATE_PATH` filled in first (§6). |
| 11 | Copy a book and edit config over USB, then eject | Plug in. On the Mac, copy a `.txt` into `KINDLE/folio/books/` and set `size = 30` in `[reader]` of `config.toml`. Eject. | After eject the Library shows the new book and the reader uses size 30. `log.txt` has `USB: ejected; rescanning books and config`. Nothing was written to the drive while it was plugged in. |
| 12 | Upload refused while connected | Open Get books (Wi-Fi) and note the address. Plug in. From the iPhone, try to send a file to the address. Eject. Open Get books again. | While plugged in, the upload page does not load and no file lands in `books/`. After eject, Get books starts again and accepts a file. |
| 13 | Device never suspends during plug and unplug | Plug and unplug the USB cable 5 times, once while awake and once while asleep. Then leave the cable in for 15 min. | Folio never stops responding. Each plug shows the USB screen and each eject returns to the Library. `power-probe.txt` shows `preventScreenSaver` 1. |
| 14 | Keep-awake across a reboot (verify) | Tap **Folio keep awake** on the stock UI and check it prints `KEEP-AWAKE OK`. Tap **Settings > ⋮ > Restart** and wait for the stock home screen. Run the power probe (§7.3) and copy `power-probe.txt` to the Mac: it reads `preventScreenSaver` without setting it. Then tap **Folio keep awake** again and check it prints `KEEP-AWAKE OK`. Keep both `keep-awake.log` lines. | `power-probe.txt` records the value after the restart, before the second tap. Both taps print `KEEP-AWAKE OK: preventScreenSaver = 1`. The keep-awake tap sets the value before it reads it back, so only the probe shows whether the value survived the reboot. |
| 15 | Landscape (verify) | In the Library tap **Turn** (rotate-square icon, top bar, left of Wi-Fi). Turn the Kindle clockwise (USB port on the left). Check the side bar, the grid, the keep card, Get books and Menu. Tap a tile, More and Back (the pager at the foot of the grid). Open a book and turn pages both ways; open the reading menu (rail) and change the size. Open a PDF, turn pages, and swipe to pan when zoomed. Sleep (reading menu moon), wait 1 min, tap. Exit to Kindle, start Folio again. Tap **Turn** to go back to portrait. | Every screen reads upright with the USB port on the left, and each tap hits the button under the finger (touch remap). The sleep picture is the landscape one and a tap wakes it (soft sleep, never a suspend). Folio restarts in the orientation saved last, so it opens in landscape. Turning back restores portrait. |
| 16 | Partial refresh and ghosting (verify) | Open a text book. Turn 30 pages forward by tap, then 10 back. Change the size once, and open and close the Letters sheet. Note which turns flash. Then read a full page: every old line should be gone. | A flash about every 6th page turn (`[display] full_every` = 6). The other turns redraw without a full-screen flash. No old text stays after a flash. No line is cut in half. If ghosting stays (old text or grey patches), run test 17. |
| 17 | Fallback: full refresh on every turn (verify) | Only if test 16 shows ghosting. Exit to Kindle first. Set `full_every = 1` in `[display]` of `config.toml` over USB. Eject, start Folio, turn 10 pages. Set it back to 6 after the test if test 16 is not to be repeated. | Every page turn flashes, and the text is clean. Ghosting is gone at this setting. Record the result in FACTS.md. |
| 18 | Pinch (verify) | Open a PDF. Pinch out to about 2x, then back in. The bubble shows the zoom (for example "1.75×") while the fingers move; the zoom applies when the first finger lifts. Open a text book and pinch: the bubble reads "Aa n / 8" and the size changes on release. **Two-finger touch on this panel is not proven.** If the pinch does nothing, or the bubble does not appear, do not keep trying: use the buttons instead. In a PDF, tap Zoom in (magnifier plus) to 200% and Zoom out (magnifier minus) back to 100%. In a text book, tap Bigger (A plus) and then Smaller (A minus). Write "pinch not proven on this panel" in FACTS.md. | Either way, the size or zoom changes as expected. If the pinch works, the bubble follows it and the change applies on release; pinching below 100% stops at the whole page. The buttons give the same steps. Text sizes stay between the first and eighth steps. A failed pinch is not a failure of Folio: the button path must still pass. |
| 19 | Swipe (verify) | In a text book, swipe left (forward) and right (back) ten times each. In a zoomed PDF, swipe in all four directions. | Each clear sideways swipe turns one page. A pan takes effect when the finger lifts, not as it moves (verify). A short or mostly vertical move does not turn the page. A swipe of less than 50 px, or one that is not mostly sideways, does nothing. |
| 20 | Name bubble (verify) | In the Library, hold a finger still on the Turn button (rotate square) for about 600 ms, then on the Menu button (three bars). Let go each time. Do this test first: it shows that long presses work, which the Kids lock test needs. | A bubble with the name ("Turn sideways", "Menu") shows while the finger is down and goes when it lifts. Lifting does not press the button. |
| 21 | Kids lock: hold, then ten taps to unlock (verify) | Run the steps in order, and do step 4 even when step 3 worked. 1. Menu, Kids lock, Lock. The top bar shows only Turn and the padlock. 2. Tap the padlock once: the toast reads "Hold 3 seconds". 3. Hold the finger still on the padlock for 3 s from touch-down: the toast reads "✓ Unlocked". 4. Lock again (Menu, Kids lock, Lock). Then tap the padlock ten times, about one tap a second, with no other touch between. The toast reads "Hold 3 seconds" for the first four taps, then "5 more taps" ... "1 more tap"; the tenth unlocks with "✓ Unlocked". 5. Exit to Kindle cannot be done while locked (the Menu is hidden), so unlock first, then Menu, then Exit to Kindle. | A short tap never unlocks alone. The hold unlocks (3 s from touch-down; the 600 ms long press is one touch of the ten-tap run). The ten touches unlock only as a run, each within 3 s of the one before. While locked, Wi-Fi, Menu and the long-press sheets are gone, reading, page turns and sleep still work, and a long press on a tile opens the book as a tap does. **If neither the hold nor the ten taps works:** write "kids unlock not proven" in FACTS.md and do not lock again. Folio still answers touch, so do not start §7.5 step 3 (the battery drain). Folio leaves for the stock UI by itself at two battery readings of 8% or less (log.txt: `battery critical`, also under the lock), and the lock goes off by itself when keep-awake is not confirmed (log.txt: `Kids lock off: keep-awake not confirmed`). Those are the only ways out. Wait for one of them, then follow §7.5 step 1. Battery readings are unverified on this device: this way out exists only if log.txt has `battery: N%` lines.
| 22 | Covers appear (verify) | Copy a few books with covers (an EPUB and a PDF) and one book without a cover into `books/` over USB. Eject. Open the Library and wait 10 s. | Each book with a cover shows it within seconds (the Library redraws once when a cover is ready). A book with no cover shows one of the four drawn covers, the same one after each start. After Exit to Kindle, `state/covers/` holds a file per book. |
| 23 | A damaged book does not stop the library (verify) | Copy a damaged EPUB (for example one cut short) and a good book into `books/` over USB. Eject. Open the Library and wait 10 s, then open the damaged book. | The Library opens and shows the good book with its cover. The damaged book shows a drawn cover or none, and opening it gives the message "Can't open <name>: file is damaged.". Folio keeps running. |
| 24 | Hindi and Marathi text (verify) | Copy a Hindi `.txt` and a Marathi `.txt` (UTF-8) into `books/` over USB. Eject. Open each. Switch the Letters sheet through Book, Clear and Kids. | No empty boxes in any face. Matras and conjuncts are not cut, and do not touch the line above. Lines break at spaces. Devanagari titles show in the Library. Note any Marathi letter form that looks wrong (§14). |
| 25 | Soft sleep wakes on any touch (verify) | Menu, Sleep (or the reading menu moon). Wait for the sleep picture. Then, one at a time, tap, long-press, swipe, and pinch two fingers, and after each one check that the Library (or the page) is back. Sleep again and wait 1 min with no touch: it stays on the sleep picture. | Each touch gesture (tap, long press, swipe, pinch) wakes it to the screen that was up, with no button press. The power button does not wake it. Nothing is redrawn between touches (the clock does not change the picture while asleep). Two-finger touch is not proven on this panel (test 18): record the pinch result as it was. |
| 26 | Clock shows local time (verify) | Compare the status line clock with a watch. In the Library, wait for the next minute with no tap. | The clock shows local time (12-hour, no AM or PM, such as 7:05). It changes at the next minute, with the Library and the reading menu open. Nothing is redrawn while asleep. If it is off by whole hours, the time zone file is not picked up: check the device's zone (verify) before trusting it. |
| 27 | Charging mark (verify) | **Skipped until `USB_STATE_PATH` is set** (test 5 rule: no plugging in while Folio runs). Then, with Folio awake, plug in the charger: the battery in the status line shows the charging mark. Unplug: the mark goes. | The mark shows while plugged in and goes when unplugged. The battery percentage is right to within a few percent. |
| 28 | Binary size and start time (verify) | Note the size of `/mnt/us/folio/folio` (copy it to the Mac, or `ls -l` over USB) and compare it with the build record for the commit. With a stopwatch, time from tapping **Folio** to the Library being drawn. Record both in FACTS.md. | The size equals the build record. The start time is recorded; no limit is set yet (verify). |
| 29 | Exit during a page turn (verify) | Open a text book. Turn several pages quickly (a tap every second or so). Then turn one more page and at once tap the house button (My books), Menu and Exit to Kindle. Wait for the stock UI. | The stock UI comes back clean, with no leftover Folio page, bar or exit image on the screen. |
| 30 | Quick page turns in EPUB and PDF (verify) | Open a text book and turn 10 pages quickly (about one tap a second). Then open a PDF and turn 10 pages quickly the same way. | Every turn shows the right page and no tap is lost. The page is clean: no mixed old and new lines, and no half-drawn region. |
| 31 | PDF zoom in, out and pan (verify) | Open a PDF. Tap Zoom in (magnifier plus) to 200% and 250%, then swipe to pan in all four directions. Tap Zoom out (magnifier minus) back to 100%, then Full page. Repeat the pinch zoom and pan if pinch worked in test 18; otherwise use the buttons only. | Each zoom step shows the right part of the page, with no blank band at the edge and no text left over from the previous region or page. 100% shows the whole page, and Full page returns to it. |
| 32 | Place kept after a quick turn and Exit (verify) | Open a text book, turn 5 pages quickly, then turn one more and at once open the reading menu and tap Exit to Kindle (or Menu, then Exit to Kindle). Wait for the stock UI, start Folio again and open the same book. Repeat with a PDF. | The book opens on the page that was last on screen before the exit, not an earlier page. The footer or menu place matches that page. |
| 33 | `perf:` lines in log.txt (verify) | After tests 30 to 32, copy `log.txt` to the Mac over USB (or read it over SSH) and search for `perf:`. Then open a book, turn one page with the menu closed, and copy `log.txt` again. | After close, sleep, USB connect or exit there is one `perf:` line per action kind (for example `perf: turn pdf n=10 median=...ms worst=...ms render=...ms draw=...ms wait_prev=...ms save=...ms gesture=...ms`). `wait_prev` is the wait for the previous update plus pack and send, not this frame's refresh time. No new `perf:` line appears after the single page turn. |
| 34 | Real sleep at 30 min and charger wake (verify) | **Only after the separate one-off wake test has passed**: charge to at least 50%, exit Folio, then over USB set `sleep_after_minutes = 1` in `[power]` of `config.toml` (`real_sleep` defaults to true; the one-off test's pass note `state/charger-wake-ok` must be in place, see test 38), eject, and start Folio. Confirm in `log.txt` at start: `real sleep: charger-wake pass note valid (unlocked)` (if it says locked, stop: the note is missing or for another kernel, test 38). Open a book, turn a few pages, and leave it untouched. At about 1 min the soft-sleep picture shows ("Tap to wake"); tap to confirm soft wake still works, sleep again the same way, and this time leave it: at about 30 min idle the picture must change to two lines: "Plug in a WALL charger to wake it" and "Not a computer: it takes the drive". Now plug in a **wall charger (not the Mac)**. | The soft picture appears at ~1 min and a tap wakes it to the same page. At ~30 min the picture reads "Plug in a WALL charger to wake it" / "Not a computer: it takes the drive"; touch and the power button do nothing (touch has no power). Within seconds of the charger plug the book is back with a full refresh, on the same page. `log.txt` shows, in order: `real sleep: 30 min idle, all guards pass: suspending (mem)` then `real sleep: charger wake; waking fully`, and a keep-awake confirmation after the resume. (The resume polls external power for up to 5 s before deciding, so the ~1 s lag of `bd7181x_ac/online` behind the PMIC interrupt does not count as an unexpected wake.) If the device does not wake on the charger, do not repeat the test: follow §7.5. |
| 35 | Overnight real sleep: battery before and after (verify) | With test 34's config still on, note the battery percent (status line, and the `battery:` lines in `log.txt`). Leave Folio in real sleep (test 29's end state, charger unplugged) overnight. In the morning plug in the wall charger and note the percent again. | The device wakes on the charger and the percent is recorded in FACTS.md for both readings. Record the overnight drop; suspend should cost far less than a night in soft sleep (which keeps the panel and CPU deciding every 2 s). A drop to the critical range, or no wake, fails the test: `real_sleep` must then be set false in config (and the pass note removed) until the suspend path is fixed. |
| 36 | Page turns, touch and Wi-Fi after the charger wake (verify) | Straight after test 34's wake (or test 35's): turn pages both ways, tap the top band for the reading menu, pinch or use the size buttons, open Get books and send a file from the iPhone, then Done. | Everything answers as before the sleep: page turns, menu, touch zones and the upload all work with no stale-finger artefacts (a tap is a tap, not a swipe from before the sleep). `log.txt` has `charger wake` and no input errors. |
| 37 | Reading place kept across real sleep (verify) | In a book, turn to a page well into the book. Let Folio go through soft sleep into real sleep (test 34 timing), wake on the wall charger. Then exit to Kindle and start Folio again. | The wake lands on the same page, and after the restart "Keep reading" (or the book's saved place) opens on that page. `log.txt` shows the save before `suspending (mem)` and no `save library` error after it. |
| 38 | Pass-note lock (verify) | Exit Folio first. Over USB, rename `state/charger-wake-ok` away (keep a copy on the Mac), eject, and start Folio. Leave it idle past soft sleep and past 30 min. Then restore the note over USB (exit first) and start Folio again; leave it idle again. | Without the note the soft-sleep picture stays ("Tap to wake") past 30 min, `log.txt` has one `real sleep locked (pass note missing): soft sleep only` line, and there is no `suspending (mem)` line. With the note restored and Folio restarted, the start line is `charger-wake pass note valid (unlocked)` and test 34 can run. A note with a wrong kernel release, an elapsed outside 5..=284, or a garbled line locks the same way (the reason is in the log line); Folio never creates, changes or deletes the note. |
| 39 | Wi-Fi idle-off on Get books (verify) | Turn airplane mode on in Kindle settings and open Get books: "No Wi-Fi here" (with the airplane-mode line) and [Try again]. Leave it 1 min. Turn airplane mode off, join the network if needed, tap [Try again], and send one book from the phone. Then leave the ready screen untouched for 3 min. Tap [Try again] and leave it again, this time opening the upload page from the phone at about 2 min. | With airplane mode on, Wi-Fi goes off at once (no Wi-Fi mark in the bar); `log.txt` has one `wifi: on requested`, one `wifi: no address in time`, and no repeats. After [Try again] the server is ready (`wifi: server ready` once) and the book arrives. Untouched, at 3 min the screen reads "Wi-Fi off" / "Wi-Fi is off to save battery. Tap Try again when you are ready for more books." with the Wi-Fi mark gone, and `log.txt` has one `wifi: idle off` line. A phone page load at about 2 min renews the limit (still ready past 3 min, off 3 min after the load). Done and soft sleep still turn Wi-Fi off. |

If any test shows the device suspended (no response to touch, screen not changing, or the device off): do not repeat it. Follow §7.5 and record the step in FACTS.md. Then check `keep_awake` in `config.toml`, the launcher's `preventScreenSaver` line, and whether the value `1` is right for this firmware (`device_facts.rs`, `POWERD_PREVENT_SCREENSAVER_VALUES`).

### 7.5 Recovery when the device stops responding

This is the one recovery procedure. Phases B, D, E, G and H and §7.4 all point here.

**Frozen Folio or working Folio?** A frozen Folio keeps its last frame on the screen, and an e-ink screen does not go dark, so a frozen Folio looks like a normal page. Find the screen you are on in the table and tap the place named. One change on the screen is enough to show that Folio works. If nothing changes, try again up to three times, about 10 seconds apart. If nothing changes at all, Folio is frozen. A frozen Folio does not exit by itself, so the launcher never restores the stock UI.

| Screen you are on | Tap this | A working Folio changes the screen by |
|-------------------|----------|----------------------------------------|
| Home (My Books) | the **Turn** button, top bar, left | turning to the other shape |
| A book page | the top band (the top 110 px) | opening the reading menu |
| Reading menu open | the page below the bar, away from any control | closing the menu |
| First-book tip | its **OK** button | the tip going |
| A sheet (Letters, Menu, a question) | its **Close** button | closing the sheet |
| Sleep picture ("Tap to wake") | anywhere | the page coming back |
| The End of a book | the house button (**More books**) | showing Home |
| Get books | the tick button, top bar, right | showing Home |
| USB screen | anywhere | drawing again |

With the Kids lock on, the Menu and Get books are hidden, so use Turn on Home, the top band, the page, the tip, a sheet opened from the reading menu, or the sleep picture. Each of these still works under the lock.

1. **Wait up to 4 minutes for the stock home screen.** This covers a Folio exit or crash. The launcher retries starting the stock UI for about 2½ minutes, then reboots the Kindle (a reboot takes about a minute), and the stock UI comes back after the reboot. A reboot is not a suspend. If the Kindle rebooted (boot screen, then the stock home screen), tap **Folio keep awake** at once and check it prints KEEP-AWAKE OK. If Folio is frozen, skip to step 2.
2. **If there is no stock home screen, plug the USB cable into the Mac.** Watch `ls /Volumes/` for up to 10 minutes. The stock UI wakes on USB (owner-confirmed). Plugging in is the one exception to "do not plug in while Folio runs" (Phase G): a frozen Folio cannot be exited by tap. **When the screen shows real sleep ("Plug in a WALL charger to wake it" / "Not a computer: it takes the drive"), use a wall charger first, never the Mac; if a charger is already plugged in, unplug it for 10 s and plug it in again.**
3. **If there is still nothing after 10 minutes, unplug the cable** and leave the Kindle unplugged until the battery is completely flat. This can take weeks. While the cable is in, the battery stays charged and never drains, so the cable must come out for this step. When the battery is flat, plug in the charger (the Mac USB) and let it boot. **After the restart, keep the charger plugged in, tap Folio keep awake, check the screen shows `KEEP-AWAKE OK`, and only then unplug the charger.**

Before step 3, note the time and photograph the screen. Record every step and time in FACTS.md.

What the messages mean:

- No stock UI, and the screen still shows the last Folio frame, after Exit or a Folio crash: step 1. The launcher retries for about 2½ minutes, then reboots.
- `UI RESTORE FAILED - see RUNBOOK 7.5` on screen (shown when `eips` exists): the UI did not come back after the retries. The reason is in `log.txt`. Step 1 applies: wait up to 4 minutes, then step 2 if there is still no stock home screen.

Nothing else is known to wake a suspended device on this hardware.

### 7.6 Folio sleep test (verify)

One-off, owner-approved test of a single real suspend, to see whether a wall
charger wakes the device. The power button is broken, so the scriptlet refuses
to suspend unless both RTC alarms (snvs at 5 minutes, bd7181x-rtc at 5.5
minutes, each on its own clock) are armed and read back first, along with the
other checks in its log. It writes `/sys/power/state` exactly once and never
stops or starts `lab126_gui`.

1. Turn **airplane mode on** first (Settings > airplane mode on, verify menu path). Unplug all power, leave the stock UI on screen, check the battery is at
   least 20%, and make sure Folio is not running. Tap **Folio sleep test** in
   the library. It counts down 15 s and explains what to do next. Do not leave
   a charger plugged in.
2. Wait 1 full minute, then plug in a **WALL charger, not a computer or the Mac**. On a USB
   wake the screen shows `WOKE BY: USB` and `SLEEP TEST DONE`; the script
   writes `/mnt/us/folio/state/charger-wake-ok` only for a USB wake with
   keep-awake 1. Otherwise the device should wake by itself after about 5
   minutes (`WOKE BY: TIMER`); the second RTC alarm is a backstop. If nothing
   happens after 6 minutes, unplug the charger for 10 s and plug it in again.
   The log is `/mnt/us/folio/sleep-test.txt`.
3. Recovery (verify): if the screen is still blank, wait 6 minutes for the
   RTC alarms. If nothing happens, plug in a **wall charger** and leave it
   (not the Mac); if a charger is already plugged in, unplug it for 10 s and
   plug it in again. Battery drain is the last resort:
   unplug the charger and wait for the battery to go flat (can take weeks),
   then plug in the charger and let it boot. Follow §7.5 step 3 and record
   every step and time in FACTS.md; after the restart keep the charger plugged
   in, tap **Folio keep awake**, check for `KEEP-AWAKE OK`, and only then
   unplug.
4. Run this test again after any firmware update: the pass note holds only
   the kernel release, not the firmware version.
