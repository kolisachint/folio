# Folio Runbook

How to build and run Folio. Decisions: DESIGN.md ("DESIGN §5" = its section 5).
**(verify)** = not confirmed yet. Check it before you rely on it.
KINDLE_IP = USBNetwork address (set up in Step 2.5).
KINDLE_USER = SSH user (verify, probably root).
Mac = your MacBook. Kindle = the device.

## Status (2026-10-20)

Session 2026-10-20 (code and docs, on the Mac):

- Merged `claude/folio-formats` (format fixtures, end-to-end tests, parser fixes, `folio render --formats`) into `claude/folio-v1-prod`. One conflict, in `shots.rs`, kept both sides.
- Fixed the reader menu: the title strip no longer leaves a half-cut line below its rule.
- `cargo test --workspace`: 405 passed, 1 ignored. fmt and clippy clean.
- The ARM binary is not on the device yet. The owner's next steps are in "Next session / next steps" below.

## Status (2026-10-11, earlier)

Done:

- [x] §1 S0 Prep: all four steps.
- [x] Step 2.1 WinterBreak: jailbroken, no wipe.
  - Proof: `documents/JAILBROKEN.txt` says "You are jailbroken! (jb.sh v2.2.1)".
  - `libkh/bin/fbink` appeared on the drive.
- [x] Step 2.2: skipped (not needed).
- [x] Step 5.1 facts, read with `scriptlets/folio-facts.sh` (2026-10-11).
  - Copy kept at `~/kindle-logs/folio-facts-2026-10-11-*.txt`.
  - mxcfb values from Amazon's GPL kernel for this device:
    `~/kindle-backup/gpl/Kindle_src_5.16.2.1.1_4097490002.tar.gz`
    ("Kindle (8th Generation)", SHA-256 in the `.sha256` beside it).
    FBInk's `mxcfb-kindle.h` agrees.
  - `device_facts.rs`: 6 left `None`, all lipc (M2 and M5).
- [x] Step 2.3 hotfix: present. `/var/local/kmc/` and `/etc/upstart/kmc.conf` exist.
- [x] Step 2.4: no KUAL. Launch from scriptlets in `documents/`.
- [x] Step 2.6 check: OTA looks blocked. `/usr/bin/otaupd.bck` and
  `/usr/bin/otav3.bck` are renamed. `fill_disk/` not deleted yet.

- [x] SSH probe, read with `scriptlets/folio-ssh-probe.sh` (2026-10-11).
  - Copy kept at `~/kindle-logs/folio-ssh-probe-2026-10-11-2202.txt`.
  - Result: **the stock SSH path cannot work as shipped.** Details in Step 2.5.

Found 2026-10-11 (kindlemodding.org):

- WinterBreak runs any `.sh` in `documents/` as a tappable "book" (scriptlet).
  Output shows on screen through FBInk. So device facts do not need SSH.
- SSH option: UsbNetLite (`notmarek/kindle-usbnetlite` 1.0.M, user `root`,
  password `kindle`). Its install says MRPI + KUAL, which WinterBreak lacks. Not tried.
- KPM official repo has only KOReader, KOmpanion, KPM, kTerm. No SSH package.

Code and docs on the Mac (2026-10-11):

- `device_facts.rs`: screen and touch facts filled. 6 lipc facts still `None`.
- `fb.rs`: update struct fixed to the KT3 layout (72 bytes, size-checked).
- `cargo test --workspace` passes. ARM `cargo check` passes.
- ARM binary built (Steps 4.3–4.6, 2026-10-11): static, soft-float.
  `cargo zigbuild` fails to link; `.cargo/config.toml` uses `rust-lld` instead.
- Clippy (host and ARM): no warnings.
- Nothing committed.

State on the device now (updated 2026-10-12):

- `fill_disk/` deleted; USB drive now has 2.5 GB free.
- Airplane mode is on.
- OTA still looks blocked (`/usr/bin/otaupd.bck`, `/usr/bin/otav3.bck` from facts).
- WinterBreak files are still at the drive root (`apps/`, `mesquito/`, `.active_content_sandbox/`).
- Folio scriptlets in `documents/`: "Folio facts", "Folio SSH probe", "Folio install",
  "Folio", "Folio M1". The install/launcher/M1 scriptlets are new.
- Folio binary copied to `/Volumes/KINDLE/folio/folio`.
- **M1 launch succeeded.** Tapping "Folio" from the library runs the binary, draws the
  library screen, and the Amazon UI restores on exit.
- **Upload screen was blocked** because the Wi-Fi lipc facts were unverified.
  Probed 2026-10-12: `com.lab126.wifid enable` is `rw Int`, 0 = off, 1 = on.
  Facts filled and binary rebuilt.
- No `/mnt/us/emergency.sh` exists yet (good: it would run at every boot).

Session 2026-10-12 summary:

- Deleted `fill_disk/` (owner OK); USB drive went from 3 GB used to 546 MB used.
- Built ARM binary with `rust-lld` (zigbuild still broken).
- Created WinterBreak scriptlets: Folio install, Folio, Folio M1.
- First launch succeeded: tapping "Folio" in the library draws the library screen
  and restores the Amazon UI on exit.
- Probed Wi-Fi lipc: `com.lab126.wifid enable` is `rw Int`, 0 = off, 1 = on.
- Filled `WIFI_*` device facts and rebuilt binary.
- Added sample book (`folio/books/README.md`) for offline reading tests.
- Latest binary copied to Kindle, ready to test Upload screen and reading.

Session 2026-10-12 (evening):

- **Upload works** (owner-tested): Wi-Fi on/off, IP shown, web upload
  from iPhone Safari. Back to Library and exit to Kindle UI both work.
- **PDF joined v1** (owner decision). Engine: hayro 0.8 (pure Rust,
  no `unsafe`, MIT/Apache; `cargo deny` ok). Fit-page raster at 1200 px
  long side through the existing image path; `Pg n/m` progress;
  32 MB cap; encrypted files refused with a password note.
- Prototype reworked to the v1 target: flat library + Recent/A–Z sort,
  fixed PDF page view, no folders/landscape/pan. Logic smoke-tested
  with node (`/tmp/prototest.js`, not kept).
  Files: `prototype/folio-v1-ui.html`, `prototype/ui-review.html`.
- Restored accidentally deleted `docs/DESIGN.md`.
- Upgraded `quick-xml` 0.37.5 → 0.41.0 to close
  `RUSTSEC-2026-0194` and `RUSTSEC-2026-0195`; updated EPUB parser
  for the new `GeneralRef` event model.
- Added shared `crates/folio-app/src/limits.rs` so upload cap and
  book opener agree per format.
- Added in-memory metadata cache so the Library does not reopen every
  PDF on every redraw.
- 274 host tests passed on that date (now 405); clippy clean host + ARM; `cargo deny` ok;
  ARM release rebuilt:
  8,705,828 bytes, static, soft-float (`e_flags` 0x05000200),
  SHA-256 `f444872b17b70bfacad4d932bf4e25349f19ee0c933aed9f3d2e599dd18bd706…`. **Not yet copied to the device.**

Power problem (2026-10-12 incident, analysed 2026-10-20):

- The owner was using Folio. The Kindle suspended and only the charger
  woke it. The power button is broken, so nothing else can. The root
  cause and the fix are in §7 (Power and sleep). Do not follow the older
  "Exit on power press" or "idle exit to the stock UI" plans from
  2026-10-12: both were withdrawn.
- Recovery when the device is dark: leave it unplugged until the battery
  drains, then plug it into a charger or Mac USB and wait for it to boot.

## Next session / next steps (owner, in order)

Updated 2026-10-20 for the v1 candidate on `claude/folio-v1-prod`. Do them in order. Record each result in §6 or the session notes.

1. **Build or download the ARM binary and check its SHA-256.** Either build it locally with `cargo build --release --locked --target armv7-unknown-linux-musleabi -p folio-app` (§4.4), or take the `folio-armv7` artifact from CI once CI runs on the branch (see README "CI"). Check the file is ARM and static (§4.6) and that `sha256sum` matches the build record for the commit.
2. **Copy it to the Kindle** over USB, as in §5.2.
3. **Run the read-only power probe** (`scriptlets/folio-power-probe.sh`, §7.3). Copy `/mnt/us/folio/power-probe.txt` to the Mac and send it back.
4. **Run the on-device power acceptance checklist** (§7.4, tests 1 to 9). Charge to at least 50% first. If the device goes dark, follow §7.5.
5. **Reading tests** for EPUB, PDF, TXT and Markdown, with the fixtures in `crates/folio-app/tests/fixtures`. Copy into the Folio books folder: `alice-epub2.epub`, `moby-epub3.epub`, `three-page.pdf`, `utf8-long.txt`, `latin1.txt`, `crlf.txt`, `sample.md`. Check page turns, the footer counts, PDF zoom and pan (Fit recentres), the reader menu, and that an empty file shows its message.
6. **Wi-Fi upload from the phone**, including folder select: open Upload, pick a folder, send a file, and check it lands in that folder. Send one more with the root selected.
7. **Device-gated items still open:**
   - Touch calibration and long-press timing (M2).
   - UART TX pad voltage (Step 2.9). Required before S2.
   - eMMC backup (§3). This is the hard gate before M6.
   - The upstart job for M6, only after the eMMC backup gate has passed.

Files on the Mac:

- `~/kindle-backup/usb-2026-10-11/`: Step 1.4 copy.
- `~/kindle-backup/usb-2026-10-11.sha256`: its checksums.
- `~/kindle-backup/jailbreak/`:
  - `WinterBreak.tar.gz` (v2.1.0, SHA-256 `dc04fff5…`)
  - `Update_hotfix_universal.bin` (SHA-256 `94d5c052…`)
  - `Filler.sh` (not used)
- `~/kindle-backup/gpl/`: Amazon GPL source for this device and firmware.
  - `Kindle_src_5.16.2.1.1_4097490002.tar.gz` + `.sha256`
  - `k/`: the extracted mxcfb, input and EPDC driver files.
- `~/kindle-logs/`: `folio-facts-2026-10-11-2148.txt`, `folio-ssh-probe-2026-10-11-2202.txt`.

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

- DESIGN S3 and `kual/` assume KUAL.
- 2026-10-11: no `extensions/` or `mrpackages/` on the drive. KUAL is not installed.
- Scriptlets work: `folio-facts.sh` and `folio-ssh-probe.sh` both ran from the library.
- **Decision for v1: launch Folio from a scriptlet.** Files live in `scriptlets/` and are copied to `documents/` on the Kindle.
  - `folio-install.sh` copies the binary from `/mnt/us/folio/folio`.
  - `folio-launcher.sh` runs `folio run` and restores the UI on exit.
  - `folio-m1.sh` runs the M1 display test.
- Then update DESIGN S1/S3 and `kual/` to match.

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
2. Before renaming anything, write the original path of each file in §6.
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

Check: the TX voltage is written in §6. If it fails: reading not about 1.8 V → connect nothing. Stop and ask the owner.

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

### Step 4.2: Pin the toolchain and add the target

In the project root, create `rust-toolchain.toml`:

```toml
[toolchain]
channel = "<version you tested>"
targets = ["armv7-unknown-linux-musleabi"]
```

Replace the placeholder with a version you tested (verify). Then:

```sh
rustup target add armv7-unknown-linux-musleabi
```

Check: the command says the target is installed.

### Step 4.3: Linker (no zig needed)

`.cargo/config.toml` links the Kindle target with `rust-lld` and Rust's
bundled musl. Nothing extra to install.

Tried 2026-10-11: `cargo zigbuild` (0.23.4, zig 0.17.0) fails to link.
Zig's musl lacks `fminimum_num`, `fminimum_numf`, `fmaximum_numf`.
Do not switch back to zigbuild unless that is fixed.

### Step 4.4: Build

Target: `armv7-unknown-linux-musleabi` (soft-float, static). NOT `musleabihf`.

```sh
cargo build --target armv7-unknown-linux-musleabi --release
```

Check: the build ends with no errors. Binary: `target/armv7-unknown-linux-musleabi/release/folio`.

First build 2026-10-11: 5,311,564 bytes, SHA-256 `bfbe2232…` (changes with code).

If it fails: read the first error. Do not change the target to musleabihf.

### Step 4.5: Install binutils and set READELF

macOS ships no readelf. `file` gives a quick first check:

```sh
file target/armv7-unknown-linux-musleabi/release/folio
```

Want: `ELF 32-bit LSB executable, ARM, EABI5 … statically linked`.
Checked 2026-10-11 without binutils: no INTERP or DYNAMIC header,
`e_flags` 0x05000200 (soft-float), no `Tag_ABI_VFP_args`. Same ABI as `/bin/busybox`.
For the full check, install binutils:

```sh
brew install binutils
READELF="$(brew --prefix binutils)/bin/readelf"
ls "$READELF"
```

Use the same shell for Step 4.6. The variable exists only in that shell.

Check: `ls` shows the path.

### Step 4.6: Check static and soft-float

```sh
"$READELF" -d target/armv7-unknown-linux-musleabi/release/folio
"$READELF" -A target/armv7-unknown-linux-musleabi/release/folio
```

Check: no `NEEDED` lines (static), and NO line containing `Tag_ABI_VFP_args: VFP registers` (soft-float).

If it fails: a `NEEDED` line means a shared library; `VFP registers` means hard-float. Do not copy the binary to the Kindle. Fix the build.

Exit: every Check above passes.

---

## 5. M1: display test (copy and run)

M1 draws text on /dev/fb0 (full GC16). Run it only after the Amazon UI is stopped.

### Step 5.1: Read device facts first (BEFORE M1 code)

Already done (RUNBOOK Status, 2026-10-11). The facts are in §6.
If any framebuffer, mxcfb ioctl or waveform row is empty, do not run M1.

### Step 5.2: Copy the binary to the Kindle

Two ways:

**A) Over SSH (if you set it up in Step 2.5):**

```sh
scp target/armv7-unknown-linux-musleabi/release/folio \
  KINDLE_USER@KINDLE_IP:/tmp/folio
ssh KINDLE_USER@KINDLE_IP "chmod +x /tmp/folio"
ssh KINDLE_USER@KINDLE_IP "ls -l /tmp/folio"
```

If scp fails with an SFTP error, add `-O` after `scp`.

**B) Over USB (no SSH):**

1. Copy the binary into the Kindle's USB drive:

```sh
cp target/armv7-unknown-linux-musleabi/release/folio /Volumes/KINDLE/folio/
```

2. Eject the Kindle.
3. Tap **Folio install** in the library. It copies `/mnt/us/folio/folio` into place and chmods it.

Check: the size matches the Mac file and the binary is executable.

### Step 5.3: Stop the Amazon UI

M1 must have the screen to itself.

If using SSH:

```sh
ssh KINDLE_USER@KINDLE_IP "stop lab126_gui"
```

If using the scriptlet, the scriptlet stops it for you.

Check: the Amazon UI disappears. If not, ask the owner. Do not run M1.

### Step 5.4: Run the test

If using SSH:

```sh
mkdir -p ~/kindle-logs
ssh KINDLE_USER@KINDLE_IP "/tmp/folio m1 2>&1" \
  | tee ~/kindle-logs/m1-$(date +%F-%H%M).log
```

If using the scriptlet, tap **Folio M1** in the library. The scriptlet:
- stops the Amazon UI,
- copies the binary to `/tmp/folio`,
- runs `/tmp/folio m1`,
- restores the UI on exit.

The subcommand `m1` is required. Without it the binary prints usage and exits 0 (`crates/folio-app/src/main.rs:18`). Wait for the full refresh.
Check: the test text is visible on the screen (look, not only the log). If not, say what you see; do not run it again in a loop.

### Step 5.5: Restore the Amazon UI

If using SSH:

```sh
ssh KINDLE_USER@KINDLE_IP "start lab126_gui"
```

If the scriptlet was used, the UI is restored automatically. If it was not, run:

```sh
stop lab126_gui
```

from a shell (verify command) or reboot the device.

If the screen hangs, follow the §0 reboot rules first. Over SSH, try `ssh KINDLE_USER@KINDLE_IP "reboot"` (verify).
Exit: every Check passes, the M1 text was seen on screen, and the Amazon UI is restored (DESIGN §5).

---

## 6. Device facts log

Write each fact here when you learn it.
### Open items

- UART TX pad voltage (Step 2.9)
- `preventScreenSaver` "on" value is set to 1 by convention; the device must confirm it (§7, test 6)
- USB drive mode is inert until `USB_STATE_PATH` is set (verify). To enable it:
  1. Plug the Kindle into the Mac with the micro-USB cable, so the Mac mounts `KINDLE`.
  2. Run `scriptlets/folio-ssh-probe.sh` on the Kindle, over SSH or from KUAL. It writes `/mnt/us/folio-ssh-probe.txt`. Copy that file to the Mac.
  3. Find the `cat /sys/devices/virtual/android_usb/android0/state` line. If it reads `CONFIGURED`, set `USB_STATE_PATH` to `Some("/sys/devices/virtual/android_usb/android0/state")` in `crates/folio-hal/src/device_facts.rs`. Any other value: leave it `None`.
  Tests 10 to 13 need it. Still to learn: what volumd does to `/mnt/us` while the Mac has it (verify).
- Cable wake: not used. Folio never suspends the device (§7, AGENTS.md)
- Hall cover sensor: unknown. Run the power probe with a magnet (§7.3). On 2026-10-11, `/proc/bus/input/devices` listed only zforce2 (verify)

| Fact | Value | Date (YYYY-MM-DD) | Source |
|---|---|---|---|
| Firmware version | 5.16.2.1.1 (last for KT3) | 2026-10-11 | Settings > Device Info (1.2) |
| Battery at start | 100% | 2026-10-11 | Settings (1.1) |
| USB drive name | `KINDLE` (FAT, 3.0 GiB) | 2026-10-11 | `ls /Volumes/` (1.4) |
| Restart without power button | Settings > ⋮ > Restart works | 2026-10-11 | On device |
| Power button | Does nothing at all | 2026-10-11 | Owner |
| Jailbreak method | WinterBreak v2.1.0, worked first try (no wipe) | 2026-10-11 | Step 2.1 |
| Storage fill | `fill_disk/`, 26 files, about 2.5 GB, about 70 MB free | 2026-10-11 | Before 2.1 |
| USBNetwork IP | Not set up. Stock `dropbear` and `usbnetd` binaries are missing | 2026-10-11 | folio-ssh-probe (2.5) |
| USBNetwork user | `root` (shell `/bin/sh`); password unknown | 2026-10-11 | `/etc/passwd` (2.5) |
| Root from scriptlets | `/var/local/kmc/kindlepw2/bin/su` (gandalf, setuid root) | 2026-10-11 | folio-ssh-probe |
| Emergency hatch | `/mnt/us/emergency.sh` runs at boot from `/etc/upstart/kmc.conf` | 2026-10-11 | folio-ssh-probe (2.7) |
| USB copy file count | 1073; 2 damaged Ikigai `.kfx`/`.sdr` entries unreadable on the device, accepted | 2026-10-11 | Step 1.4 |
| Rootfs writable | No: `/dev/root` ext3 `ro`, 38 MB free | 2026-10-11 | `mount`, `df` (folio-facts) |
| OTA binaries | `/usr/bin/otaupd.bck`, `/usr/bin/otav3.bck` (renamed by the jailbreak) | 2026-10-11 | `ls /usr/bin` (folio-facts) |
| Cable wake works | | | Plug in USB while off (§0, tested in M2) |
| UART TX pad voltage | | | Step 2.9 |
| Partition list | mmcblk0 3817472 KiB: p1 460800 (root), p2 65536 (`/usr/share/nh`), p3 65536 (`/var/local`), p4 3192832 (user store). Also boot0, boot1, rpmb 4096 each | 2026-10-11 | `/proc/partitions` (folio-facts) |
| sha256sum on device | Yes (also md5sum) | 2026-10-11 | `command -v` (folio-facts) |
| Partition checksums | | | Step 3.6 |
| fb bits per pixel | 8, `GRAYSCALE_8BIT` (0 = black), driver `mxc_epdc_fb`, rotate 3 | 2026-10-11 | sysfs, `fbset`, GPL kernel |
| fb virtual size | 608 × 10752, stride 608, visible 600 × 800 | 2026-10-11 | sysfs, `fbset` |
| Waveform IDs | GC16 = 2, DU = 1, A2 = 4, GL16 = 5, REAGL = 8, AUTO = 257; FULL = 1; TEMP_USE_AMBIENT = 0x1000 | 2026-10-11 | GPL kernel `uapi/linux/mxcfb.h` + FBInk |
| mxcfb ioctl numbers | SEND_UPDATE 0x4048462E (72-byte struct), WAIT_FOR_UPDATE_COMPLETE 0xC008462F | 2026-10-11 | GPL kernel `uapi/linux/mxcfb.h` + FBInk |
| Kernel version | 3.10.53-lab126 #8 PREEMPT, 2023-08-01; board Heisenberg; i.MX6 SoloLite | 2026-10-11 | `uname -a`, `/etc/version.txt` |
| Binary ABI | Soft-float EABI5 (`e_flags` 0x05000202, `/lib/ld-linux.so.3`) | 2026-10-11 | `/bin/busybox` header |
| Touch device | `/dev/input/event0`, "zforce2", Type B multitouch; 16-byte events | 2026-10-11 | `/proc/bus/input/devices` |
| upstart version | 0.6.6 | 2026-10-11 | `initctl version` |
| powerd props | `preventScreenSaver` (rw Int), `rtcWakeup` (w), `deferSuspend` (w), `powerButton` (w), `wakeUp` (w); no suspend event seen | 2026-10-11 | `lipc-probe -v com.lab126.powerd` |
| Wi-Fi props | `com.lab126.wifid enable` and `com.lab126.cmd wirelessEnable` (both rw Int, 0). Folio uses `wifid enable` (1 on, 0 off), as decided in `device_facts.rs` | 2026-10-11 | `lipc-probe -v` |
| fbink -e | Segfaults (FBInk 1.25.0 from WinterBreak). Not needed | 2026-10-11 | folio-facts |
| /mnt/us or /tmp exec allowed | `/tmp` yes. `/mnt/us` is fuse with nosuid only (exec not tested) | 2026-10-11 | folio-facts |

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
- Sleep is soft: the corner tap, a power press, the Upload screen's Sleep, or idle time (`[power] sleep_after_minutes`, default 10, 0 = never). Folio saves, turns Wi-Fi off, draws "Sleeping" / "Tap anywhere to wake", and waits with no redraws. Any tap wakes it and redraws the previous screen.
- A power press while awake soft-sleeps. It never exits.
- Folio never calls powerd suspend or writes `/sys/power/state`.
- Every exit (Exit button, SIGHUP/INT/TERM, error, caught panic) calls `App::shutdown`: save, Wi-Fi off, upload stopped.
- Resume detection: if `CLOCK_BOOTTIME` runs more than 5 s ahead of `CLOCK_MONOTONIC`, Folio logs it and redraws.
- powerd events (`lipc-wait-event`, optional) are logged. On `goingToScreenSaver`, Folio re-asserts keep-awake. This is diagnostics only.

### 7.3 Read-only power probe

Run it when the device is awake and in any state. It only reads.

1. Copy `scriptlets/folio-power-probe.sh` to `/mnt/us/folio/` over USB.
2. Run it over SSH (Step 2.5), or from a KUAL item: `sh /mnt/us/folio/folio-power-probe.sh`.
3. Plug in USB and copy `/mnt/us/folio/power-probe.txt` to the Mac.

The file has the Folio binary hash, `/proc/bus/input/devices`, powerd's lipc properties (`status`, `preventScreenSaver`, `deferSuspend`, `powerButton`), which lipc tools are on PATH, input wakeup flags, and the last 200 lines of `log.txt`.

**Hall magnet test (optional, part of the same probe):** the probe runs a 15 s read-only capture of `/dev/input` and lipc events. When the console prompts, slide a weak fridge magnet slowly along the right and bottom bezel. Captures go to `/mnt/us/folio/hall-probe/`. Copy that folder to the Mac with `power-probe.txt`. The probe reads only, so it never suspends the device.

### 7.4 On-device acceptance test

Run this on the new binary before the device is trusted again. Record the date, the firmware and the result of each step in §6. The power button is broken, so button tests are not run. The code path is covered by unit tests.

**Safety for every test:** charge to at least 50% first. If the device goes dark at any point, stop and plug in the charger, then wait for it to boot (§7.5). Note the time and the step in §6.

| # | Test | Steps | Pass when |
|---|------|-------|-----------|
| 1 | Corner soft sleep and tap wake, 5 cycles | Open a book. Tap the top-left corner. Wait 2 min. Tap anywhere. Repeat 5 times. | Each time the frame reads "Sleeping" / "Tap anywhere to wake". Each tap returns to the same page with a full refresh. `log.txt` has no `suspend` error. |
| 2 | Long sleep, tap wakes | Corner-sleep Folio and leave it for 1 hour, unplugged. Tap anywhere. | Tap wakes Folio. No reboot, no charger needed. |
| 3 | Idle soft sleep | Set `sleep_after_minutes = 1` in `config.toml` over USB. Leave Folio untouched for 2 min. Tap anywhere. Reset to 10 after. | Frame appears after about 1 min. Tap wakes. `log.txt` has `idle for 1 min: soft sleep`. |
| 4 | Upload then sleep | Open Upload. Send one file from the iPhone. Tap the corner. Check the upload page from the iPhone. Tap anywhere. | The upload page is unreachable while asleep (Wi-Fi off). The new file is in the Library after the tap. |
| 5 | Cable plug while in Folio | Plug in the charger while Folio is awake. Plug in the USB cable while Folio is awake. Unplug the cable. | Folio keeps running and does not exit. The charger does not change the screen. The USB cable shows the USB screen (test 10). Eject returns to the Library. Never suspends. |
| 6 | Stock UI does not suspend | Tap Exit to Kindle. Leave the stock UI idle for longer than its screensaver timeout (at least 30 min). Touch the screen. | The stock UI responds to touch with no reboot. `/mnt/us/folio/power-probe.txt` shows `preventScreenSaver` 1. |
| 7 | kill -9 Folio | Start Folio from the launcher. Over SSH, `kill -9` the `folio` process. Wait 5 s. | The stock UI comes back (the launcher restores it). Leave it idle past its timeout, then touch it: it responds. |
| 8 | Stop signal | Start Folio. Over SSH, `kill <pid>` (SIGTERM). | `log.txt` shows `stop signal: saving and exiting`. The stock UI comes back. Wi-Fi is off. |
| 9 | Probe | Run the probe (§7.3). | The file is written, and its `log.txt` tail shows the events from tests 1 to 8. |
| 10 | USB plug into the Mac while asleep | Corner-sleep Folio. Plug the USB cable into the Mac. | Within about 2 s the screen shows "USB connected. Eject on the Mac to continue.". Tap does not navigate. Needs `USB_STATE_PATH` filled in first (§6). |
| 11 | Copy a book and edit config over USB, then eject | Plug in. On the Mac, copy a `.txt` into `KINDLE/folio/books/` and set `size = 30` in `[reader]` of `config.toml`. Eject. | After eject the Library shows the new book and the reader uses size 30. `log.txt` has `USB: ejected; rescanning books and config`. Nothing was written to the drive while it was plugged in. |
| 12 | Upload refused while connected | Open Upload and note the address. Plug in. From the iPhone, try to send a file to the address. Eject. Open Upload again. | While plugged in, the upload page does not load and no file lands in `books/`. After eject, Upload starts again and accepts a file. |
| 13 | Device never suspends during plug and unplug | Plug and unplug the USB cable 5 times, once while awake and once while asleep. Then leave the cable in for 15 min. | Folio never goes dark. Each plug shows the USB screen and each eject returns to the Library. `power-probe.txt` shows `preventScreenSaver` 1. |

If any test shows the device suspended (no response to touch, screen not changing, or the device off): do not repeat it. Plug in the charger, wait for boot, and record the step in §6. Then check `keep_awake` in `config.toml`, the launcher's `preventScreenSaver` line, and whether the value `1` is right for this firmware (`device_facts.rs`, `POWERD_PREVENT_SCREENSAVER_VALUES`).

### 7.5 Recovery when the device is dark

1. Leave the Kindle unplugged until the battery fully drains.
2. Plug in the charger or Mac USB.
3. Wait for it to boot. Check `/mnt/us/folio/log.txt` afterwards.

Nothing else is known to wake a suspended device on this hardware.
