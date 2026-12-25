# Folio: Own Software on a Kindle 8th Gen — Design Doc

**Status:** Draft v11
**Date:** 2026-12-22

**Revision history:**

| Version | Summary |
|---------|---------|
| v1 | KOReader plan written for the wrong model (7th gen). |
| v2 | KOReader plan corrected for the 8th gen. Archived at `docs/design/archive/DESIGN-v2-koreader.md`. |
| v3 | Replaces Amazon's software with an owner-built Rust stack. Amazon's kernel and drivers stay. |
| v4 | Owner answered §11 questions; MIT licensing constraints added; Dropbox moved to v1.1. |
| v5 | Languages set (English, Hindi, Marathi); Devanagari text pipeline; .txt support added. |
| v6 | Complexity cut: English-only v1; v1 ends with Amazon disabled (not deleted); 5 crates; full refresh per page; corner-tap sleep. Devanagari, Dropbox, own Wi-Fi/power and strip move to v1.1. |
| v7 | Screens and interaction (§7.7), storage and data (§7.8), runtime rules (§7.9). Owner decisions: centre-tap bar, Wi-Fi only while Upload is open, long-press delete, " (2)" on name clash, sleep frame, Exit to Kindle, sleep corner moved to top-left, positions keyed by path (known limit). Fixed: airplane mode vs Upload, fonts embedded (not mmap), lipc via CLI tools, M3/M4 open a debug path. Runbook split out (kindle/docs/RUNBOOK.md); pre-jailbreak USB copy, wipe risk accepted. |
| v8 | v1 UI update: folders and Move, reader menu with font steps and PDF zoom, Upload with a folder picker, restyled sleep and end screens (§7.7). Landscape is deferred. |
| v9 | v1 candidate update (2026-10-20): format fixtures and end-to-end tests for EPUB, PDF, TXT and Markdown; EPUB whole-book page counts; the reader menu blanks the band under its title strip, so no half-cut line shows (§7.7); `folio render --formats`; soft sleep and keep-awake, as the power button is broken (§7.9); CI workflow under `.github/workflows/`. Touch confirmed as zforce2 on the device. Cable wake is no longer relied on. |
| v10 | v2 UI (2026-12-21): the v2 prototype `docs/design/prototype/folio-v2.html` is adopted, with the owner decisions in §7.7 (GC16 everywhere, toasts until the next tap, FAT-safe keyboard). Repo reorganised: docs under `docs/design`, `kindle/docs` and `docs/sessions`; launchers under `kindle/launchers/`. Keep-awake now has a read-back, a launcher guardian loop and a launcher gate (§7.9). SSH is unavailable on the device, so the procedures use scriptlets and USB copy (RUNBOOK). |
| v11 | v6 UI (2026-12-22): the v6 prototype `docs/design/prototype/folio-v6.html` is adopted (§7.7). Library with a cover grid and a keep-reading card; Menu sheet; Kids lock; Get books; reader touch zones and reading menu; zoom, pan and pinch; landscape side bar and rail; first-run tip; soft sleep from the Sleep button or idle time (the corner tap and the power button do nothing). Partial GC16 refresh with a full refresh every `[display] full_every` turns (§7.4). Hindi and Marathi with Devanagari fonts and rustybuzz (§7.6). Justified body text. `finished` flag and cover cache (§7.8). |

"Folio" is a working name.

---

## 1. Goal

Build an owner-controlled e-reader. Amazon's Linux kernel and drivers stay. Everything the user sees is replaced by the owner's own Rust software. Amazon userspace is disabled in v1, not deleted. Removing it is a v1.1 task.

The end state is "pure vanilla": no Amazon account, no Amazon books, no Amazon store.

**v1 must:**

- Read EPUB, PDF, Markdown (`.md`) and plain text (`.txt`) files in English, Hindi and Marathi (§7.6). (PDF joined v1 by owner decision, 2026-10-12.)
- Receive files over Wi-Fi from an iPhone (upload page).
- Soft sleep from the Sleep button or idle time. The power button is broken, so it does not start sleep. Any tap wakes. The charger cable is not relied on (AGENTS.md).

**Non-goals for v1:**

- Audio.
- Bluetooth.
- DRM-protected books.
- Writing a new kernel or bootloader.
- On-screen Wi-Fi setup.
- Dropbox (v1.1).
- Highlights and notes (v1.1 candidate).
- Translated UI (UI text is English in v1).
- Own Wi-Fi and power code, and deletion of Amazon files (v1.1).

### 1.1 Success criteria for v1

| Criterion | How it is checked |
|-----------|-------------------|
| EPUB opens and reads with page turns | Open a sample EPUB on the device; turn pages to the end |
| Markdown with images opens | Upload a `.md` folder with an `images/` subfolder; images show in the reader |
| Plain text opens | Open a `.txt` file; turn pages to the end |
| Files arrive from iPhone | Upload from iPhone Safari to the on-device page; file appears in the library |
| Sleep button and idle sleep work | Tap Sleep (the Menu sheet, or the moon in the reading menu); the sleep frame shows. Soft sleep first; with `[power] real_sleep` on and a valid charger-wake pass note, a guarded real suspend after 30 min idle (§7.9) |
| Wake without the button | Any tap wakes Folio from soft sleep. A USB plug-in also wakes it once `USB_STATE_PATH` is set (verify; see Section 10) |
| Boot into Folio | Folio starts from the library scriptlet (S3). At boot after about a week of use (S4), Folio starts in place of the Amazon UI |
| Remove a book | Long-press a book in Library, confirm; file and position are gone |
| Exit to Kindle | "Exit to Kindle" in the Menu sheet of the Library returns to the Amazon UI (S3 and S4) |

---

## 2. Decisions

| Topic | Decision | Why |
|-------|----------|-----|
| Depth of change | Own Rust app running on Amazon's Linux kernel. Not mainline Linux, not bare metal. | No upstream Linux driver exists for the i.MX6SL e-ink controller (EPDC). The only work is an unmerged 2022 RFC by Andreas Kemnade. Wi-Fi, PMIC and touch are also unknown on mainline. |
| Bootstrap | One-time jailbreak. WinterBreak first; LanguageBreak as fallback. | WinterBreak keeps files. LanguageBreak wipes the device. |
| Firmware | 5.16.2.1.1 | This is the firmware the bootstrap targets. |
| Amazon removal | v1 disables Amazon UI and services with upstart override files. Files stay on disk. Replacing and deleting them is v1.1. | Smallest change that still boots Folio. Disabled services can be re-enabled by removing the override files. |
| Safety | Full eMMC backup and a tested USB recovery path before anything is deleted. | A bad change must be reversible. |
| File receive | On-device upload page in v1, no PIN (open on the home Wi-Fi). Dropbox pull moves to v1.1, built only after v1 is stable on the device. | Owner choice; simplest path first. |
| Library UI | Cover grid with a keep-reading card, six tiles a page (§7.7). A book with no cover gets one of four drawn covers. Covers are read in the background and cached, so a damaged book does not stop the library (§7.8). The v1 text list is replaced. | Owner adopted the v6 prototype (2026-12-22). |
| Highlights and notes | Not in v1. v1.1 candidate. | The v1 goal is reading. The position model (spine index + block + char offset) is already a stable anchor, so highlights can be added later without a format change. |
| Name | "Folio" (confirmed). | Owner confirmed. |
| License | MIT for Folio's own code (owner choice). See §13. | Owner choice. |
| Renderer | Own pure-Rust EPUB, Markdown and text engine. Supports a common CSS subset only. | Layout and e-ink output stay under Folio's control. |
| Wi-Fi | Use the network already saved on the Kindle. Folio turns Wi-Fi on only while Get books (the upload page) is open, and off on Done, before sleep, on exit, at once if it cannot start, and after 3 min without activity on Get books (§7.9). wifid reconnects by itself (test in S3). The `[wifi]` table in `config.toml` is read but not used yet: no code sets the network (§7.3). | No on-screen keyboard is needed in v1. Wi-Fi is off while reading. Own Wi-Fi code is v1.1. |
| Airplane mode | On from S0. Turned off at the end of S1, after `renameotabin` is in place. Folio then turns Wi-Fi on and off through wifid (lipc). Own Wi-Fi code is v1.1. | OTA is blocked by the renamed binaries, not by the radio being off. |
| Navigation | A tap on the top band of a reading page opens the reading menu. The Library has a top bar (Turn, Wi-Fi, Menu). Menu opens a sheet with New folder, Move or delete, Kids lock, Sleep and Exit to Kindle. §7.7. | Owner adopted the v6 prototype (2026-12-22). One rule for every screen. |
| Delete | Long-press a book or folder to open its sheet, then Delete and confirm. Move or delete mode (Menu sheet) also works on tiles. Deletes the file (or folder) and its position. | Owner choice. The long press stays; Move or delete mode is added in v6. |
| Upload name clash | Keep both. The new file gets " (2)", " (3)" and so on. | Owner choice. Nothing is overwritten. |
| Sleep screen | Folio draws a sleep picture with "Tap to wake" under it. Folio then waits. It does not suspend. | The power button is broken and a suspended device can only be woken by a drained battery and the charger (AGENTS.md). Soft sleep keeps the device reachable by touch. |
| Exit | "Exit to Kindle" in the Menu sheet of the Library. Amazon UI is started again on exit and after a crash loop. | Owner choice. Never leave a blank screen. |
| lipc access | Folio runs the device's `lipc-get-prop`, `lipc-set-prop` and `lipc-send-event` tools as child processes (exact ones per call: verify in M2). It does not link Amazon's lipc library. | No Amazon code is linked, so no licence question. Calls are rare. |
| Config | `config.toml` edited over USB from the Mac. There is no menu screen. | No on-screen keyboard or settings UI is needed in v1. |
| Owner profile | Comfortable with Rust. Has a Mac and a micro-USB cable. | These are the tools the plan assumes. |
| Languages | English, Hindi and Marathi. Hindi and Marathi text is drawn with Devanagari fonts (§7.6). Shaping is in place; Devanagari line breaking, search and language tags are in §14. | Owner adopted the v6 prototype, which ships Hindi and Marathi sample books. |
| Text engine | swash for Latin shaping (kerning, ligatures) and rasterization. harfrust for Devanagari runs only, because swash has no Indic shaper. No cosmic-text or fontdue. | swash has no Indic shaper, so Devanagari needs harfrust. Latin stays on one engine. |
| Fonts | Book: Noto Serif (Regular, Italic, Bold). Clear: Noto Sans. Kids: Andika. UI: Noto Sans. Devanagari: Noto Serif and Noto Sans Devanagari, and Baloo 2 for Kids. All OFL-1.1. Static instances, not variable fonts. Literata dropped. | Three reader faces chosen in the Letters sheet. Static instances keep the rasterizer simple. |
| Hyphenation and justification | Body text is justified up to 30 px, except Kids and Devanagari. Lines break at spaces and hyphens. Hyphenation is not done (§14). | Justified text is the look of the v6 prototype. |
| Refresh | GC16 partial refresh for page turns and small changes. A full GC16 refresh every `[display] full_every` page turns (default 6), and on opening a book, sleep, wake, rotation and screen changes (§7.4). | Partial refresh is quicker and flashes less. The full refresh clears ghosting. `full_every = 1` gives the old full refresh on every turn. |
| Sleep | Soft sleep (§7.9): the Sleep button (Menu sheet, reading menu) or `[power] sleep_after_minutes` (default 10) of no input. Any touch wakes it (a tap, a long press, a swipe or a pinch). Lifting a finger alone does not. The power button does nothing. With `[power] real_sleep` on (default true) and a valid charger-wake pass note, soft sleep escalates to a guarded real suspend after 30 min idle, woken by the charger only (§7.9); without a valid note it is locked to soft sleep. | The power button is broken. Only the charger wakes a suspended device, so suspend is allowed only on the one guarded path, with charger wake confirmed enabled first. The corner tap is gone (v6). |
| Keep awake | Folio sets powerd `preventScreenSaver` to 1 at start and never resets it. The launchers set it to 1 again before they start the stock UI. Config `[power] keep_awake` (default true). | The stock UI must not auto-suspend either. The values are unverified on the device (RUNBOOK acceptance test). |
| Idle exit to stock UI | Not used. Returning to the stock UI is never how long sleep is handled. | Sleep stays inside Folio, where Folio controls it. |
| Boot | One upstart job starts Folio at boot. Enabled after about a week of running Folio from the scriptlet. | Gives a trial period before Folio replaces the boot path. |
| Crates | Five workspace crates (§7.2). External crates are listed in §13. | Smaller build, smaller licence review. |
| .txt | Supported in v1 | Owner choice; cheap. |

---

## 3. Hardware and platform facts

| Fact | Value | Source / verify |
|------|-------|-----------------|
| Model | Kindle 8th gen, basic | Owner's device |
| Model number | SY69JL (KT3) | Owner's device; recovery repo (verify) |
| Serial prefix | G000K9 | Owner's device |
| SoC | NXP i.MX6SoloLite. SDP shows "MX6SL". Boots at 792 MHz. | fgarancini recovery repo (verify) |
| RAM | 512 MB | Owner's device |
| Storage | 4 GB eMMC | Owner's device |
| Display | 6", 600x800, 167 ppi, e-ink | Owner's device |
| Framebuffer | `/dev/fb0` via the mxcfb driver | Bit depth (verify) |
| Touch | Infrared. zforce2 (`/dev/input/event0`, Type B multitouch, 16-byte events). | Read on the device 2026-10-11 (kindle/docs/FACTS.md). Calibration is still to check (RUNBOOK, "Still open after this session"). |
| Input device | `/dev/input/eventN` | Check `/proc/bus/input/devices` on device |
| Wi-Fi | 802.11n. Chip unknown. Interface `wlan0`. | Chip (verify) |
| Bluetooth | 4.2, audio only. Not used. | Owner's device |
| Firmware | 5.16.2.1.1 | Owner's device |
| Userland ABI | Soft-float. Expected class: kindlepw2. | Check with `readelf -A` on a device binary (verify) |
| Init system | upstart (`/etc/upstart`) | (verify) |
| Power button | Broken. Device boots when the charger is connected. | Owner's device |
| Serial console | UART pads present: TX, RX, GND. Logic level 1.8 V. | (verify) |

### 3.1 Facts to confirm on the device

These are unknowns. Each one has a check and a stage or milestone where it is needed.

Status 2026-10-11: the first five rows and the upstart version are answered (kindle/docs/FACTS.md).
They were read on the device by scriptlet, and checked against Amazon's GPL kernel for 5.16.2.1.1.
The update struct is the Lab126 pre-Zelda layout (72 bytes). Upstart is 0.6.6.
The powerd and wifid rows have candidate properties, still to test.

| Unknown | How to check | Needed by |
|---------|--------------|-----------|
| Framebuffer bit depth | Read the framebuffer info on the device (verify tool) | Before M1 (read over SSH after S1) |
| Waveform IDs | Read the mxcfb and EPDC headers on the device; never copy from one source alone | Before M1 (read over SSH after S1) |
| mxcfb ioctl numbers and `mxcfb_update_data` layout for this kernel (verify) | Read the headers on the device; write the numbers and layout in Rust (§13) | Before M1 |
| Touch device node | `cat /proc/bus/input/devices`; find the `eventN` for touch | M2 |
| Binary ABI | `readelf -A` on a device binary; expect hard-float (`Tag_ABI_VFP_args: VFP registers`), and `/proc/cpuinfo` Features lists `vfpv3` and `neon` or `vfpd32` | M1 |
| Serial UART levels and pads | Multimeter and UART adapter; 1.8 V logic (verify) | Before S2 |
| Wake sources | Test charger plug, RTC alarm and the USB cable (verify) | M2 (recheck in S3) |
| Keep powerd from suspending the device | `preventScreenSaver` set to 1 (KOReader/KUAL convention). Check the device stays awake for an hour with the stock UI idle (RUNBOOK acceptance) | Acceptance test (RUNBOOK) |
| Power button and powerd events | Broken button (known). Optional `lipc-wait-event` log and read-only probe (`folio-power-probe.sh`) | Diagnostics only |
| Long-press on IR touch | Log down/up times and movement. The code uses 600 ms and 16 px (`gesture.rs`); tune on the device | M2 |
| wifid reconnects to saved network without the framework UI | Stop the framework UI; check whether wifid reconnects on its own (verify) | S3 |
| wifid on/off by lipc | Resolved 2026-10-12: `com.lab126.wifid enable` (rw Int, 1 on, 0 off). See kindle/docs/FACTS.md | M5 (done) |
| lipc property for setting the Wi-Fi network from `[wifi]` (verify) | Find the wifid property that sets the saved network (verify) | S3 |
| USB drive mode | What volumd does to `/mnt/us` while the Mac has it mounted (verify). Folio reads the gadget state from `USB_STATE_PATH`, which stays `None` until the sysfs node is read on the device | M5 |
| upstart `normal exit` and `post-stop` | Check the device's upstart version supports them (verify) | M6 |

---

## 4. Amazon software map

What stays, what is disabled in v1, and what goes in v1.1. Columns map to the stages in Section 5.

| Component | Role | v1 (S3–S4) | v1.1 |
|-----------|------|------------|------|
| Linux kernel and modules (EPDC, Wi-Fi, touch, PMIC) | Hardware support | Kept | Kept |
| Bootloader (u-boot), diagnostics partition and kernel | Boot and recovery | Kept | Kept |
| upstart, busybox, udev, libc | Base system | Kept | Kept |
| `lab126_gui`, framework, cvm, awesome (X), appmgrd | Amazon UI stack | Stopped (S3); disabled with override (S4) | Deleted |
| Store, webreader, kfxreader, todo, tmd, rcm, archive, scanner | Amazon apps | Disabled (override) | Deleted |
| ads (adManager) | Advertising | Disabled (override) | Deleted |
| OTA (otav3, otaupd) | Firmware updates | Disabled (override); blocked in S1 | Deleted |
| `wifid` and `cmd` (Wi-Fi via lipc) | Wi-Fi control | Used by Folio through lipc; reconnects to the saved network | Replaced by wpa_supplicant and udhcpc (unverified). `wifid` must be stopped because it owns the driver. Deleted only after the replacement is proven. |
| `powerd` (suspend, screensaver) | Power management | Used by Folio through lipc: `preventScreenSaver` 1 keeps the device awake (AGENTS.md) | Kept. Folio does not suspend, so its suspend path is not used. `powerd` also drives EPDC and PMIC steps. Deleted only if proven unnecessary. |
| `volumd` (exports `/mnt/us` as a USB drive to the Mac) | USB mass storage | Used; keeps `config.toml` editable over USB | Kept, or replaced with an own USB gadget (`g_mass_storage`). Kept until the replacement is proven. |
| lipc daemon and tools | IPC used by `wifid`, `powerd` and `volumd` | Used | Kept until all users are replaced. Deleted with them. |
| Hotfix `kmc.conf` job and `/mnt/us/emergency.sh` hook | Escape hatch | Kept | Kept |
| USBNetwork (SSH over USB and Wi-Fi) | Development access | Kept | Kept during development |

**How "disabled" works (verify):** a `manual` stanza in `/etc/upstart/<job>.override` stops the job from starting automatically. The original job file stays on disk. Removing the override file re-enables the job.

**Important:** Wi-Fi config over USB depends on USB mass storage. Do not remove `volumd` until an own USB gadget is in place and tested. In v1, `volumd` is not touched.

---

## 5. Staged plan

v1 is stages S0–S4. S5 and S6 are v1.1 and are kept here for reference.

| Stage | What | Exit criteria | Rollback |
|-------|------|---------------|----------|
| S0. Prep | Charge to 100%. Keep airplane mode on until the end of S1. Back up `/documents` to the Mac (optional, since no Amazon books are kept). Copy the visible USB drive contents to the Mac before S1 (§11 row 20). | Device at 100%. Airplane mode on. USB copy on the Mac and checked. | Not applicable |
| S1. Jailbreak | WinterBreak first. LanguageBreak as fallback (wipes). Install hotfix, KUAL, MRPI and USBNetwork. Block OTA (`renameotabin`, plus airplane mode). | Device runs custom code from KUAL. OTA blocked. Airplane mode off; wlan0 comes up. | Fallback to LanguageBreak (wipes device) |
| S2. Safety net | Over SSH, `dd` every eMMC partition (whole `mmcblk0` and each `pN`) to the Mac. Checksum each image. Test the USB recovery path: `uuu` SDP (VID 15a2, PID 0063) loads a patched u-boot (MollySophia `imx6_android_u-boot_kindle`, `mx6sl_heisenberg`). Then `fastboot` (VID 1949, PID d0d0). Test reaching fastboot only. Do not flash. | All images checksummed. Recovery reaches fastboot. | Not applicable |
| S3. Folio from scriptlet | Folio runs from a WinterBreak scriptlet in `documents/`. The scriptlet stops the Amazon UI (`stop lab126_gui`) and restores it on exit. Test whether wifid reconnects to the saved network (§3.1). | Folio starts and exits cleanly from the library. Amazon UI restored on exit. | Reboot restores stock UI |
| S4. Folio at boot | One upstart job (`folio.conf`) starts Folio in place of `lab126_gui`. Amazon UI and services are disabled with override files and stay on disk (§4). Safe-mode rule applies (Section 6). Enable the job after about a week of running Folio from the scriptlet. | Device boots into Folio. Safe mode tested. | Remove `folio.conf`, or create the safe-mode file. Remove the override files to re-enable Amazon services. |
| S5. Own Wi-Fi and power (v1.1) | Replace `wifid` and `powerd` with Folio-owned code. | One week of daily use with no failures. | Re-enable `wifid` and `powerd` |
| S6. Strip (v1.1) | Remount root read-write. Delete Amazon UI, store and services per Section 4. Keep a list of deleted paths. Compare free space. | Device boots and runs Folio after the strip. | Restore system partition image from S2 |

### 5.1 Stage order

```
 S0 --> S1 --> S2 --> S3 --> S4          v1 ends after S4
 prep   jail-  safety  Folio   Folio
        break  net     from    at boot
                       KUAL

 S5 --> S6                               v1.1
 own    strip
 Wi-Fi  Amazon
 and    software
 power
```

Each stage must meet its exit criteria before the next one starts. S2 is a hard gate: nothing is deleted before the image backups are checksummed and recovery is tested. v1 deletes nothing. Exception: a LanguageBreak wipe in S1 (§11 row 20).

---

## 6. Boot and safety design

### 6.1 Boot chain

```
 power on (charger connected)
     |
     v
 u-boot  (keep)
     |
     v
 Amazon kernel  (keep)
     |
     v
 upstart  (keep)
     |
     +--> hotfix kmc job  -----> emergency.sh hook (escape hatch)
     |
     v
 folio.conf job (respawn; pre-start SAFE check)
     |
     v
 Folio (or safe mode: USBNetwork and SSH)
```

### 6.2 Safe mode and restart guard

| Rule | Behavior |
|------|----------|
| Safe-mode file | If `/mnt/us/folio/SAFE` exists, a pre-start check stops Folio from starting. USBNetwork and SSH start instead (exact stanza, verify). |
| Restart guard | `folio.conf` uses upstart `respawn` with `respawn limit 3 120` (verify upstart version supports it). After 3 restarts within 120 seconds, upstart stops restarting Folio. |
| Kernel and bootloader | Never edit the kernel, u-boot or diagnostics partition. |
| Escape hatch | Always keep the `emergency.sh` path working. |
| Backups | Keep the S2 images on the Mac. |

### 6.3 Recovery path

- The recovery path is tested in S2, but no flash is done during the test.
- Test sequence: `uuu` SDP loads the patched u-boot, then `fastboot` is reached.
- Flashing a backup is not part of this design. It is a last resort and needs its own procedure before it is used.
- Recovery needs the Mac, the micro-USB cable and the S2 images.

---

## 7. Folio architecture

### 7.1 Process model

- One static binary, `folio`.
- Language: Rust.
- Target: `armv7-unknown-linux-musleabihf` (hard-float VFP, static, `cortex-a9`). The launchers refuse to install or start unless `/proc/cpuinfo` lists `vfpv3` and `neon` or `vfpd32` (the build uses d16-d31).
- Build tool: plain `cargo build`, linked by `rust-lld` (`.cargo/config.toml`).
  `cargo-zigbuild` was tried and fails to link (zig 0.17 musl, RUNBOOK Step 4.3).

The main loop:

```
 input events (taps, long presses, swipes, pinches) --+
 upload requests (tiny_http) --+--> state update --> render --> GC16 partial or full refresh (§7.4)
 timers ----------------------+
```

The upload server is synchronous and runs in its own thread while Get books is open. There is no async runtime.

### 7.2 Cargo workspace

| Crate | Job |
|-------|-----|
| `folio-hal` | Hardware access. The only crate that touches the device. Display: `/dev/fb0` mapped with mmap, and Folio's own mxcfb module (`MXCFB_SEND_UPDATE` with GC16 partial or full mode; `MXCFB_WAIT_FOR_UPDATE_COMPLETE` with a non-zero marker). `present` waits for the previous update before it writes the framebuffer, then packs and sends the new one and returns; `wait_idle` settles the panel before soft sleep, exit and the USB screen. A wait is retried once; a lost marker is dropped and the next frame is full. A partial update that fails is sent again as a full one. Converts the 8-bit gray page to the real framebuffer format. Input: evdev touch as raw points, and the gesture recogniser (tap, long press at 600 ms, long hold at 3 s from touch-down, swipe, pinch). Zones are decided in `folio-app` (§7.7). Power: powerd via lipc. Network: wifid via lipc. USB: the gadget state from sysfs (§7.9). lipc is reached by running `lipc-get-prop`, `lipc-set-prop`, `lipc-send-event` and `lipc-wait-event` (§2). Uses `libc` only. |
| `folio-doc` | Document model (blocks: heading, paragraph, list, quote, code, simple table, image, rule; inline: styled text runs, links). Also the `.txt` parser: UTF-8; blank line = paragraph. Depends on nothing. |
| `folio-parse` | EPUB: zip, `container.xml`, OPF spine, XHTML with quick-xml, and the contents from the nav or NCX document (at most 4096 entries). Honours bold, italic and `display:none`. Built-in stylesheet for headings, lists, quotes, code and images. DRM'd or encrypted EPUB is rejected with a message. PDF: hayro renders the pages (with its embedded fonts), and the PDF outline gives the contents. Markdown: pulldown-cmark basics; front matter stripped; tables shown as plain rows; images resolved inside an uploaded `.zip` folder. |
| `folio-layout` | swash shaping and rasterization for Latin text (Noto Serif, Noto Sans, Andika). harfrust shapes the Devanagari runs (Noto Serif Devanagari, Noto Sans Devanagari, Baloo 2). Breaks on spaces and hyphens. Body text is justified up to 30 px, except Kids and Devanagari (§2). Lazy per-chapter pagination from the stored anchor (no pagination cache). Images scaled and quantized to 16 grays (no dithering). Golden render tests. |
| `folio-app` | The app and the `folio` binary. `app/` is the state machine: Home and its sheets (`library.rs`), the reader, Get books (`upload.rs`), power and USB (`power.rs`) and the refresh policy (`refresh.rs`). `views/` draws the screens (§7.7), `kit/` holds the drawing kit (widgets, icons, vector paths and sheets), and `scene.rs` is the contract: each view records its touch areas there. `covers.rs` reads the covers on a background thread (§7.8); `clock.rs` gives the status-line time; `pdf_geom.rs` holds the PDF view; `place.rs` holds the reading place. The upload server uses tiny_http (sync; accepts `.epub`, `.pdf`, `.md`, `.txt` and `.zip`, with a size cap by kind, §7.8; no delete or download over HTTP; runs only while Get books is open). Storage and positions (§7.8). Reads `config.toml`. Also uses `image` (PNG, JPEG, GIF), `qrcode` (the upload address), `zeno` (vector paths for the icons) and `zip`. |

**Dependency rule:** `folio-doc` depends on nothing in the workspace. Parsers (`folio-parse`, and the `.txt` parser in `folio-doc`) produce `folio-doc` values. `folio-layout` consumes them. Only `folio-hal` touches the device.

**Hardware trait sketch** (illustrative only; supporting types omitted):

```rust
pub trait Display {
    fn size(&self) -> (u32, u32);
    fn update(&mut self, region: Rect, mode: RefreshMode) -> Result<(), HalError>;
    fn wait_idle(&mut self) -> Result<(), HalError>;
}

pub trait Input {
    fn next_event(&mut self) -> Result<InputEvent, HalError>;
}
```

The `kindle` implementation maps `/dev/fb0` and issues mxcfb ioctls: `MXCFB_SEND_UPDATE` and `MXCFB_WAIT_FOR_UPDATE_COMPLETE`. In v1 the only refresh mode used is GC16 full. There is no desktop implementation and no desktop simulator in v1 (§8).

**Waveform IDs must be read from the device's kernel headers.** Sources disagree. An update marker of 0 reportedly panics the kernel.

**No FBInk.** FBInk is GPL-3.0-or-later; linking it would force the whole binary to GPL. Folio talks to mxcfb directly.

### 7.3 Config file

Path: `/mnt/us/folio/config.toml`. Values below are placeholders. The file is edited over USB from the Mac.

```toml
[wifi]                      # read, but not used yet: no code sets the network
ssid = "HomeNetwork"
psk  = "changeme"

[reader]
size = 26                   # pixels, 20 to 56; the text size steps are 20 23 26 30 34 40 48 56
margins = 12                # pixels; an old `margins = 40` without margins_v2 is read as 12 and rewritten
font = "book"               # "book" (Noto Serif), "clear" (Noto Sans) or "kids" (Andika)
spacing = "close"           # line spacing: "close" or "wide"
contrast = 2                # body-text contrast curve, 0 (off) to 3; book body text only

[display]
orientation = "portrait"    # or "landscape"; set by the Turn button
full_every = 6              # a full refresh every N page turns, from 1 to 50 (§7.4)

[power]
keep_awake = true
sleep_after_minutes = 10    # 0 = never
real_sleep = true           # false (or malformed) turns real sleep off; needs the pass note below

[ui]
tip_seen = false            # true once the first-time reader tip is dismissed

# [debug]
# open = "books/sample.epub"   # development: opens this book at start

# [touch]
# read as raw TOML; not used yet
```

There is no language setting. The interface is English only. Hindi and Marathi text in a book needs no setting (§7.6).

### 7.4 Display refresh strategy

Both modes use the GC16 waveform over the whole screen. Partial mode drives only the pixels that changed, which is quicker and flashes less. Full mode clears ghosting.

| Context | Mode | Notes |
|---------|------|-------|
| Page turns; menus, sheets, keys, toasts, bubbles; library paging; font, spacing and zoom changes; the clock's minute | GC16 partial | Default for small changes. |
| Opening a book; sleep; wake; rotation; any other screen change (the Books button, The End, Get books, USB connect or eject); the first frame after start | GC16 full | Sleep, exit and the USB screen call `wait_idle` after the frame. See Section 7.2 for the marker warning. |
| Every `[display] full_every` page turns (default 6, from 1 to 50) | GC16 full | `full_every = 1` makes every page turn full, the fallback if ghosting shows. |
| After 20 partial updates in a row, of any kind (the 21st is full) | GC16 full | Clears ghosting when there are no page turns. |

- Only page turns count toward `full_every`. Every partial update counts toward the run of 20. A full update resets both counts. A menu, sheet, toast or zoom never counts as a page turn.
- If the kernel rejects a partial update, the driver sends a full one (`folio-hal` `fb.rs`). The partial update mode value is unverified on the device (`device_facts.rs`; RUNBOOK §7.4 partial refresh tests).
- Each `present` returns after sending its update. The next `present` waits for the previous marker before it writes the framebuffer, so CPU work for the next frame overlaps the panel update. A wait that times out is retried once; if it also fails, the marker is dropped, the next frame is sent as a full refresh, and the present returns the wait error. A failed wait does not write the framebuffer. Before soft sleep, exit and the USB screen, the app calls `wait_idle` after the frame; it saves the position and library first, because the wait can block for up to 10 s.

### 7.5 Rendering pipeline

```
 file (.epub, .pdf, .md, .txt, or uploaded .zip folder)
     |
     v
 parser: folio-parse (EPUB, PDF, Markdown); folio-doc (.txt)
     |
     v
 document model (folio-doc)
     |
     v
 layout: shape, break, paginate (folio-layout)
     |
     v
 page bitmap (8-bit gray)
     |   images: decode, scale, quantize to 16 levels (no dithering)
     v
 framebuffer (/dev/fb0)
     |
     v
 mxcfb GC16 partial or full update (folio-hal, §7.4)
```

### 7.6 Fonts

| Role | Font | Licence |
|------|------|---------|
| Book text | Noto Serif Regular, Italic, Bold | OFL-1.1 |
| Clear text | Noto Sans Regular, Bold | OFL-1.1 |
| Kids text | Andika Regular, Bold | OFL-1.1 |
| UI | Noto Sans Regular, Bold | OFL-1.1 |
| Hindi and Marathi, Book | Noto Serif Devanagari Regular, Bold | OFL-1.1 |
| Hindi and Marathi, Clear and UI | Noto Sans Devanagari Regular, Bold | OFL-1.1 |
| Hindi and Marathi, Kids | Baloo 2 Regular, Bold | OFL-1.1 |

- Ship static instances, not variable fonts.
- Fonts are embedded in the binary with `include_bytes!`, so there is no font path on the device. They count toward the memory budget (§7.9).
- Latin text is shaped and rasterized with swash. Devanagari runs are shaped with harfrust, because swash has no Indic shaper, and rasterized with swash.
- Clear and Kids have no italic file, and no Devanagari face has an italic. Italic in those is a software slant of 12 degrees.
- Ship `assets/fonts/OFL.txt` with the binary. Do not modify fonts that have a Reserved Font Name.
- There is no monospace font. Code blocks use the body fonts. Noto Sans Mono is in §14.

### 7.7 Screens and interaction

The screen is 600 x 800 px in portrait and 800 x 600 px in landscape. Sizes below are device pixels. The design is the v6 prototype, `docs/design/prototype/folio-v6.html`. The views in `crates/folio-app/src/views/` draw it, with the widgets in `kit/`. Each view also records the touch areas it draws in a scene (`scene.rs`). A touch takes the action of the area it lands in, so the picture and the touch zones cannot disagree. Where the mockup and this spec differ, the spec wins (see "Differences from the prototype").

**Common rules**

- The library and the reading menu show a status line: the local clock (12-hour, no AM or PM, such as 7:05), the battery with a charging mark, and a Wi-Fi mark while Wi-Fi is on.
- Taps act at finger-up, so a long press never also counts as a tap.
- **LongPress**: a finger held still for 600 ms from touch-down. **LongHold**: a finger held still for 3 s from touch-down (not counted from the LongPress). A finger that moves more than 16 px before then does not make either (verify on the IR touch).
- **Swipe**: a finger that moved more than 16 px and then lifted. It turns a page or the library page when it is a flick: more than 50 px, and more than 1.3 times as far sideways as up or down. Anything less does nothing.
- The bars and the reading menu buttons are 66 px or taller. The smallest touch target is 46 px. A pressed button is not inverted (see "Differences from the prototype").
- Any change to the picture is a refresh, partial or full, as set out in §7.4.

**Library**

The library opens at My Books, the root folder. Folders are real subdirectories of `books/`, up to 3 levels deep.

- *Portrait*, from the top: the bar (title and status line), the keep-reading card, six tiles (three to a row, two rows) and the pager. In Move or delete mode the bar shows "Tap a book or folder" and a Done button.
- *Landscape*: a 232 px side bar on the left, with the title, the card, the pager and a row of buttons at its foot. The grid is on the right, with two rows of 300 px.
- Top bar buttons: **Turn** (switches portrait and landscape; its icon shows the shape it switches to), **Wi-Fi** (opens Get books) and **Menu** (opens the Menu sheet). In Kids mode only Turn and the lock button are shown.
- **Keep-reading card**: the last book opened that is not finished and still exists. In portrait it shows only in the root folder. In landscape it shows in any folder. It is not shown in Move or delete mode. A tap opens the book at its place.
- **Tiles**: folders first, then books, each group in natural order ignoring case ("Sample 2" comes before "Sample 10"). A book shows its cover, its title (at most two lines) and a progress bar, which is empty until the book is opened and full when it is finished. A folder shows its number of books and up to two covers from inside.
- **Covers**: a book's own cover is scaled to fill a 3:4 frame. Until it is ready, or when the book has none, one of four drawn covers shows. The drawn cover is chosen by a stable hash of the file name. Covers are read on one background thread and cached (§7.8). The library redraws once per page of covers, or 3 s after the first new cover, whichever comes first. A damaged book does not stop the library: its cover is simply not made.
- **Pager**: [Back] page number [More]. Back is off on the first page and More on the last.
- **Tap** a book to open it at its saved place; tap a folder to open it. In Move or delete mode a tap on a tile opens its sheet instead.
- **Long-press** a tile to open its sheet (in Kids mode it opens the book or folder as a tap does).

**Sheets**

Sheets are drawn over the library or the reader. In portrait they rise from the bottom. In landscape they are panels on the right: 430 px wide, or 264 px for the letters panel. A tap on the area beside or above a sheet closes it.

| Sheet | Shows | Buttons |
|-------|-------|---------|
| Menu | Actions for the library | New folder, Move or delete, Kids lock, Sleep, Exit to Kindle, Close |
| Item | The title of a book or folder | Open, Move, Delete, Close |
| Move | "Move to…", the destinations: My Books for the root, else a path such as "Fiction › Classics". Eight a page (seven in landscape). "There is no other folder yet." when empty | Tap a destination |
| Delete | "Delete “X”?", and for a folder how many books are inside. "You cannot undo this." | Keep it, Delete |
| Kids | "Turn on Kids lock?", and what it hides | Not now, Lock |
| New folder | A name field and a keyboard | Cancel, Make folder |

Destinations that would go past 3 levels, the item itself and its subfolders are not offered in Move.

- **Keyboard** (New folder): letters are lowercase, except the first letter of a name and the first letter after a space, which are capitals. The Shift key on the letter page makes the next letter a capital. The 123 page has digits and the signs `- _ . , ! ( ) @ ' & # + = ;`. Names may use letters, digits, spaces and those signs. `/ \ :` and leading dots are refused, and trailing dots and spaces are trimmed. A name that clashes gets " 2", " 3" and so on.
- **Move or delete mode** (Menu sheet): the keep-reading card is hidden. A tap on a tile opens its sheet. Done ends the mode.

**Toasts**

A toast replaces the title line until the next touch. It does not time out, because a timer would make the panel flash. Good news has a tick: "✓ Made", "✓ Moved", "✓ Deleted", "✓ Locked", "✓ Unlocked". Other messages have no tick: "Hold 3 seconds" (the lock button), "No more levels" (a folder would pass 3 levels), "Uploaded <name>" or "Uploaded N books" (shown on the next Library after an upload), "USB ejected. Library updated.", "That folder is gone.", "Keep-awake not confirmed. Menu, then Exit to Kindle." and "Battery low: N%. Charge soon." (§7.9). These texts replace the v2 texts ("Created", "Moved to", "Deleted" with the name). A toast too long for the title line is not cut: it is wrapped into a band under the bar (two lines in portrait, up to four in the landscape side bar), and the title shows.

**Kids lock**

Menu, Kids lock, Lock. It hides Wi-Fi, the Menu button, long-press sheets, Move, Delete and Exit to Kindle. Reading still works: page turns, the reading menu, sleep and rotation. On the Lock button a tap shows "Hold 3 seconds"; a LongHold on it unlocks and shows "✓ Unlocked". Ten touches on the Lock button in a row unlock too: each within 3 s of the one before, and no other touch between. A tap and a long press on the Lock button each count as one touch, and the toast counts them. From the fifth touch the toast counts the touches left ("5 more taps"). The hold is the first way out; the ten taps are the second, for a panel where the hold is not proven. The lock is not saved, and a restart unlocks, but nobody can restart the device while Exit is hidden, so the hold and the ten taps are the only way out. A locked child or adult can always get back Home: Books in the reading menu. In Kids mode a long press on a tile opens it as a tap does, and never the item sheet. The safety exits (battery and keep-awake, §7.9) still work in Kids mode.

**Get books**

Opened from the Wi-Fi button in the library only. Wi-Fi goes on when it opens, and off when Done is tapped, on sleep and on exit. If no address comes within 30 s, the screen says "No Wi-Fi here" and Wi-Fi turns off at once; the same on any failed start (Wi-Fi would not turn on, or the server would not start). [Try again] turns Wi-Fi back on with a fresh 30 s wait. With the server ready, 3 minutes without activity (a touch here, a page load or upload bytes from the phone, a finished upload) turns Wi-Fi off to save battery and shows "Wi-Fi off"; [Try again] brings it back. A slow upload is never cut off while bytes keep arriving; a stalled one goes idle-off after the same 3 minutes without bytes. Folio never touches airplane mode: the No Wi-Fi text only says to check it is off in Kindle settings.

- Bar: "Get books" and [Done]. Done returns to the library.
- Ready: three steps. "Same Wi-Fi as the phone". "Scan, or open", with the QR code and the address in a box. "Send EPUB, PDF, MD or TXT". Under them, "Waiting for books…", then "Got N" with the newest names (at most two).
- Turning on: "Wi-Fi…". No Wi-Fi: "No Wi-Fi here", "Join a Wi-Fi network in Kindle settings, with airplane mode off. Then try again.", with [Try again]. A failed start: "That did not work", "The upload page did not start. Try again.", with [Try again]. Idle-off: "Wi-Fi off", "Wi-Fi is off to save battery. Tap Try again when you are ready for more books.", with [Try again].
- After an upload, the Library shows "Uploaded <name>" (or "Uploaded N books") the next time it is drawn.
- The phone page is the real upload page, with a folder picker (§7.8). The upload rules are unchanged.

**Reader**

- A book opens with a full refresh. The first book ever opened shows a tip, once. It has three dashed boxes: "Menu" at the top, "Back" at the left and "Next page" at the right. A "Start reading" button closes it and saves `[ui] tip_seen = true`.
- **Touch zones on a bare page**: the top band (above y 110) opens the reading menu. The left 30% goes back a page. The rest goes forward. A tap on the page while the menu is open closes the menu.
- **Swipe**: left turns forward and right turns back. On a zoomed PDF a swipe pans instead (see PDF below).
- **Pinch**: changes the text size or the PDF zoom. A bubble shows the new value, "Aa 4 / 8" for text or "1.75×" for a PDF. The change is applied when the finger lifts.
- **Footer** (text books with the menu closed; a PDF has none): the minutes left in the chapter on the left ("2 min", left out when the page has no words, at 150 words a minute), and the place on the right: the page in the whole book ("12 / 240"). While an EPUB's chapters are still being counted, the place is the chapter and the page within it ("Ch 3/12 · 2/18"), and it changes to the book's page when counting ends. The slider's dark part is the same whole-book fraction. At 10% battery or less, and not charging, a small battery shows before the place.
- **Reading menu**: opened by a tap on the top band. A tap on the page closes it. In portrait it is a 60 px bar at the top (the house button for My books, then the clock and the battery) and a panel at the bottom. The panel has a row with the chapter back, the page back, the progress slider, the page forward and the chapter forward (the chapter arrows only in a book with more than one chapter), then a row of tools: Smaller and Bigger (Zoom out and Zoom in for a PDF), Back to page N (the curved arrow, dimmed when there is no place to go back to), Letters (the Aa button; text only) or Full page (PDF only), Chapters (more than one chapter), Turn sideways or upright, and Sleep (the moon, last). In landscape the menu is a 264 px rail on the right, with the buttons in a grid.
- The menu stays open after its size, zoom and page buttons, so several changes can be made in a row.
- With the menu open in portrait, the page moves down below the bar and is cut at the last whole line above the panel. With the rail open in landscape, the text is laid out narrower and keeps the same first word on screen. That layout is not saved as the place. Beside the open landscape panel the arrows step by full pages, and the narrow page shows only its first words.
- **Chapters**: an EPUB with more than one chapter has Previous and Next chapter. The Chapters sheet lists them and marks the current one. Previous chapter first goes to the start of the current chapter, then to the one before.
- **Back to page N**: after a jump by the slider or a chapter, the menu offers to go back to the page you left.
- **Slider**: drag it to move to a place in the book (or a page in a PDF). The place changes when the finger lifts, not as it moves.
- **Letters sheet**: three typefaces, Book (Noto Serif), Clear (Noto Sans) and Kids (Andika), and two line spacings, "Lines close" and "Lines wide". A change applies at once and is saved to `[reader] font` and `spacing`.
- **Text size**: eight steps, 20, 23, 26, 30, 34, 40, 48 and 56 px (default 26). Smaller and Bigger step through them, and pinch does too. The chosen step is saved to `[reader] size`.
- **PDF**: a page is drawn from its raster. Above 100% only the visible region is rendered (when the page is at least 2.5x the visible area and no whole-page raster is cached); a bounded 16 MB raster cache keeps pages and regions, newest first. Zoom steps are 100, 125, 150, 200, 250 and 300%. Zoom in and out step through them, and pinch goes up to 300%. Above 100% a swipe pans the page. The small map of the whole page shows the part on screen in a frame, and a swipe on the map moves the view there. Full page returns to the whole page. A page turn resets the pan. A portrait page is shown whole; in landscape it fits the width. Zoom and pan work in both.
- **End of book**: "The End", "You finished", the title, and two buttons: Read again (opens the book from its start) and More books (goes to the root library). A tap elsewhere does nothing. Reaching the end marks the book finished.

**Landscape**

The Turn button switches the whole UI between portrait and landscape. The choice is saved as `[display] orientation` and restored at start. The landscape Library and reader use the layouts above. The app draws each screen into a canvas of the logical size and turns the frame in software before the panel update. Touches are turned back in one place. The framebuffer's own rotation is never changed.

**Sleep**

- The Sleep button: in the Menu sheet and in the reading menu (moon). Also idle time: after `[power] sleep_after_minutes` (default 10) with no touch.
- Soft sleep (§7.9) saves the position and library, stops the upload server and turns Wi-Fi off, then shows the sleep picture with "Tap to wake" under it; after the frame is sent it waits for it to settle (up to 10 s). Nothing is redrawn while asleep. The input wait is bounded to 2 s, so a USB plug-in is seen.
- Any touch gesture wakes: a tap, a long press, a long hold, a swipe or a pinch. A release and a power press do not. The screen that was up comes back with a full refresh.
- The power button does nothing. The old top-left sleep corner is gone.

**Clock**

On the Library, Get books, the end screen and while the reading menu is open, the clock is redrawn (partial) when the minute changes. It is never redrawn while asleep or while the Mac has the drive. It does not count as activity for the idle sleep.

**Differences from the prototype**

The power button does nothing: it is broken, and AGENTS.md forbids using it for a feature. There is no sleep corner. A toast stays until the next touch, not for 2.6 s. A pressed button is not inverted, because that would cost an extra refresh. A PDF page dragged by a finger moves when the finger lifts, not live. The 123 page has the signs listed above. The footer and the menu show the book's page ("12 / 240"), as the prototype does, once the pages are counted; until then the chapter form ("Ch 1/3 · 1/2"). Kids lock is not saved over a restart. The third Get books step names all four formats. The upload page is the real one, with a folder picker. The clock's time zone comes from the device's zone file (verify). Where the mockup and the spec differ, the spec wins.

### 7.8 Storage and data

**Layout:**

```
 /mnt/us/folio/
   config.toml
   SAFE              (optional; safe mode, §6.2)
   log.txt           (rotated to log.old.txt at 256 KB, on start)
   books/            uploaded files; a .zip becomes books/<name>/
   state/library.json   positions, order and finished flags
   state/covers/     cached cover pictures (§7.9 Covers)
   tmp/              upload in progress; emptied at start
```

- `tmp/` and `books/` are on the same filesystem, so a finished upload is a rename.
- Books copied into `books/` over USB show in the Library when it is next drawn, because the folder is read each time. The book list in `library.json` is rescanned at start, after an upload, when Get books is left or goes to sleep with new books, and on USB eject. A book found by a scan with no entry gets `added` = current `seq`. A scan drops entries whose file is missing.

**Book identity:** the path relative to `books/`. Known v1 limit, accepted by the owner: the reading position resets when a file is renamed over USB, or when a new version is uploaded (it lands as " (2)", a new path). Keeping positions across these is in §14.

**`state/library.json`:**

```json
{
  "v": 1,
  "seq": 57,
  "books": {
    "Dune.epub": { "spine": 3, "block": 41, "char": 120,
                   "byte": 84512, "opened": 57, "added": 12 }
  }
}
```

- `seq` is a counter, bumped on each open or upload. `opened` and `added` store it. Sorting uses it, so no clock is needed.
- `byte` is used for the `.md` and `.txt` percentage.
- `finished` is written only when it is true. Reaching the end of a book sets it, and the library shows the book as finished (a full progress bar). Opening a finished book starts it again from page 1 and clears the flag. Its position is kept until then.
- The keep-reading card shows the most recently opened book that is not finished.
- A page turn (and a jump, the slider or a text size change) shows the page first, applies the place in memory and writes it after a short delay on a tick (3 s from the first unsaved turn, at most one retry per interval on errors). It is written at once on book close, before soft sleep, before USB export and on exit. Always written to a temp file, then renamed.
- Unknown or broken file: start fresh and log it. Books keep working; only positions are lost.

**Title and author:**

| Format | Title | Author |
|--------|-------|--------|
| EPUB | `dc:title`, else file name | `dc:creator`, else blank |
| Markdown | front-matter `title`, else first `#` heading, else file name | front-matter `author`, else blank |
| Text | file name without extension | blank |

**Uploads:**

- The body is streamed to `tmp/`, never held in RAM. Done uploads are renamed into `books/`.
- Name clash: add " (2)", " (3)" and so on before the extension.
- Size caps by kind: EPUB and `.zip` 50 MB, PDF 32 MB, `.md` and `.txt` 10 MB (`limits.rs`). A larger file is refused.
- The upload page has a folder picker; the file lands in the folder picked there.
- Refuse if less than 100 MB would be free afterwards.
- File names: keep letters, digits, spaces, `.-_()`; replace the rest with `_`.
- `.zip` rules: exactly one `.md` file (at the root or in one top folder). No absolute paths or `..`. At most 500 entries and 100 MB unpacked. Extracted to `tmp/` first, then renamed to `books/<name>/`. Missing images show their alt text.
- On an iPhone, make the zip in the Files app (long-press folder, Compress).

**Delete:** removes the file or folder and its `library.json` entry. Then the toast "✓ Deleted" shows (§7.7).

**Covers:** `state/covers/` holds one cached picture per book, named by a hash of the book's path. Each entry records the book's size and modification time; a changed book is read again. Covers are read on one background thread, never while the Mac has the drive, and a book that fails gets a "no picture" entry so it is not tried on every start.

### 7.9 Runtime rules

**Wi-Fi:** off while reading. Opening Get books (the upload page) turns it on through wifid (lipc, `wifid enable`; FACTS.md). Leaving Get books, sleeping or exiting turns it off. On start, Folio turns Wi-Fi off, in case wifid reconnected by itself. A failed start (no address in 30 s, Wi-Fi would not turn on, server would not start) turns Wi-Fi off at once; [Try again] is the only way back, and a later tick restarts nothing. With the server ready, 3 minutes without activity (touch here, page load, upload bytes, finished upload) stops the server and turns Wi-Fi off, staying on Get books at the idle-off message. Each transition logs one line (`wifi: on requested`, `wifi: server ready`, `wifi: no address in time`, `wifi: error: …`, `wifi: idle off …`). The idle-off does not reset the soft-sleep clock: the 10-minute soft sleep still counts from the last input or finished upload. Stopping the server (idle-off, Done, sleep, USB, exit, failure) first stops it, then drains every queued event before the receiver drops, so a book finishing as the stop lands is still logged, toasted and scanned; while the Mac has the drive the drain only holds log lines in memory and counting waits for the eject rescan. While upload bytes are arriving (within the same 3-minute limit) the 10-minute soft sleep also stays off - page loads do not count - without resetting `last_input`; a stalled upload ends through the idle-off and soft sleep follows, and the Sleep button always works at once.

**Sleep (soft sleep). Triggers: the Sleep button (Menu sheet and reading menu), and idle time. The power button does nothing. There is no corner tap.**

Root cause that set this design (RUNBOOK, 2026-10-20): the power button is broken, so the only wake source is the charger. A real suspend (powerd) on this device could not be undone by Folio.

1. Save position and library.
2. Stop the upload server and turn Wi-Fi off.
3. Draw the sleep picture with "Tap to wake" under it, with a full refresh.
4. Wait for the sleep frame to settle (`wait_idle`; can block up to 10 s).
5. Wait for input with no redraws. The input wait is bounded to 2 s, so a USB plug-in is seen, and a tap ends it at once. Between waits, powerd events and the resume check run.

Folio never calls powerd suspend. `KindlePower::suspend` stays in the HAL unused, with its event name `None`, and wiring it up is forbidden while the button is broken (AGENTS.md).

**Real sleep (guarded; `[power] real_sleep`, default true, locked by pass note).** The owner has lifted the never-suspend rule for exactly this path. It is gated by the one-off device test's pass note: `state/charger-wake-ok`, one line `v1 usb <elapsed seconds> <kernel release> <date>`, written only when a wall charger really woke the device, valid only with elapsed 5..=284 and a kernel release equal to the running one (`/proc/sys/kernel/osrelease`). A missing, unreadable, malformed or mismatched note means locked: soft sleep only, logged once per state/reason. The note is re-read at every due attempt (not only at start) and Folio never creates, changes or deletes it. `[power] real_sleep = false` (or a malformed value) also turns it off. Until the one-off test writes a note, every device is locked whatever the config says (RUNBOOK §7.4 tests 34-38, (verify)). From soft sleep, after 30 minutes without input, Folio suspends the device for real; plugging in a charger wakes it. There is no timer wake and no "sleep now" button: wake is the charging cable only (touch has no power in suspend, and the power button is broken). The suspend state is the `mem` constant in `device_facts.rs`, (verify): `/sys/power/state` lists `freeze standby mem` and the PMIC (`0-004b`) wakeup gate reads `enabled` with its interrupt rising on a charger plug (measured 2026-12-23); that writing `mem` suspends and the charger wakes from it is what the one-off test must show.

Every guard must hold, checked just before the write: 30 min since the last input; already soft-asleep; a valid pass note; no external power (`bd7181x_ac/online`); PMIC wakeup `enabled`; keep-awake reads 1 (a fresh read); `mem` listed; no upload or download running; drive not exported; no finger down. Any failed read keeps soft sleep, logs once per reason, and re-checks at a slow rate (60 s). The attempt then runs in this exact order: save the reading position and library; show the real-sleep frame ("Plug in the charger to wake", full refresh); `wait_idle` on the display; Wi-Fi off; flush the log and sync; check external power once more; one write of `mem` (`folio_hal::suspend`, the only writer of `/sys/power/state`). A failed frame or panel wait does not suspend. A write error stays in soft sleep and retries at most 3 times, 5 minutes apart. Folio never sleeps while external power is present.

After the resume: keep-awake is re-asserted and confirmed first, and the battery is read fresh (both 60 s schedules froze with `CLOCK_MONOTONIC`, which does not advance in suspend; the minute clock is wall time and the deferred position save was already flushed before the write, so neither needs the same care). Then external power is polled for up to 5 s: the PMIC interrupt rises about a second before `bd7181x_ac/online` flips (measured), so a first read of 0 does not yet mean an unexpected wake. Present within the window wakes fully (full refresh, idle timer reset, reading place kept) and is not counted unexpected; a charger appearing at any later time while the sleep screen is up (a real-sleep episode) also wakes fully and is not counted. Plain soft sleep does not wake on the charger, so sleeping on the charger by button still stays asleep. With no external power after the window (an unexpected wake) the sleep screen stays, a tap within 60 s wakes fully, then Folio suspends again; 3 unexpected wakes within an hour (wall clock) stay in soft sleep until the next input or charger. If keep-awake cannot be confirmed after a resume, Folio stays in soft sleep (tap-wakeable) and blocks real sleep until input or charger. The evdev recognizer drops stale contacts on resume and reopens the node on a read error.

Waking: any touch gesture (a tap, a long press, a long hold, a swipe or a pinch) redraws the screen that was up, with a full GC16 refresh. A release does not wake it, and neither does a power press. If Get books was up, Folio wakes on Home, because Get books is not kept up while asleep. A power press is logged and does nothing else: it never sleeps, wakes or exits.

Idle: with `[power] sleep_after_minutes` (default 10, 0 = never), Folio soft-sleeps after that many minutes with no touch and no upload activity.

**Keep awake (`preventScreenSaver`):** Folio sets powerd `preventScreenSaver` to 1 at start (`[power] keep_awake`, default true) and never sets it to 0. Every 60 s, and while soft-asleep, it re-asserts the value, reads it back and logs the result. If it cannot confirm the value (at start, or at any later check: the 60 s re-assert, a powerd event or a config reload), it shows the toast "Keep-awake not confirmed. Menu, then Exit to Kindle.". Under the Kids lock that Menu is hidden, so the lock goes off first, with a line in log.txt. A failure at start or at a 60 s check counts. If the check after it (60 s later) is not confirmed either, Folio exits to the stock UI: about a minute after the first failure. A failure at a powerd event or a config reload only shows the toast. Every lipc call times out after 5 s. On the Library it appears at once; on another screen, while soft-asleep or while the Mac has the drive it waits and appears the next time the Library is shown, with no redraw while asleep. When the read-back confirms again the pending toast is dropped and a Library message that is still that toast is cleared. The launchers (`kindle/launchers/scriptlets/folio-launcher.sh`, `kindle/launchers/kual/folio/run.sh`) set it to 1 and read it back before they stop the stock UI: if the read-back is not 1, they do not stop it. While Folio runs, a guardian loop in the launcher re-sets it to 1 every 30 s. Before `start lab126_gui` they set it again, ignoring failure, so the stock UI does not auto-sleep either. If `lab126_gui` is already running when Folio exits, the restore counts as success. If `stop lab126_gui` fails, Folio is not started. After the stock UI returns, the launcher sets it to 1 again at +10, +30, +60 and +120 s. The value 1 is a convention from common Kindle tooling and is unverified on this device (RUNBOOK acceptance test).

**Low battery:** the launcher refuses to start Folio below 20% battery, with `Folio NOT started: battery N% (charge to 50% first)`, and does not touch the stock UI. In Folio, a toast `Battery low: N%. Charge soon.` shows once per 5% step at 15% or below. After two readings in a row at 8% or below, Folio exits to the stock UI by itself.

**UI restore:** every exit first draws "Returning to Kindle…". The launcher retries starting the stock UI for about 2½ minutes, then reboots the Kindle; wait up to 4 minutes for the stock home screen (a reboot takes about a minute). The stock UI comes back after the reboot, which is not a suspend. If `eips` exists, the launcher draws `UI RESTORE FAILED - see RUNBOOK 7.5` on the screen. The outcome is written to `log.txt`, so the on-screen text is not relied on for the pass check. Recovery is RUNBOOK §7.5.

**Resume detection:** on every awake tick, Folio compares `CLOCK_BOOTTIME` with `CLOCK_MONOTONIC`. If boottime pulled ahead by more than 5 s, the device was suspended by something else (or by Folio's own real sleep, whose resume handling stamps the clocks itself and so is not redrawn twice): Folio logs it and redraws the current screen (or the sleep frame) with a full refresh.

**powerd events (diagnostics only):** if `lipc-wait-event` is on PATH, Folio runs it for `goingToScreenSaver`, `outOfScreenSaver`, `resuming`, `charging` and `notCharging` (names and flags unverified) and logs every line. On `goingToScreenSaver` it logs a warning, re-asserts `preventScreenSaver` 1 and calls `wake_up` (`wakeUp` on powerd, seen as a write property on 2026-10-11, value unverified). It never exits or sleeps. A missing tool only logs.

**Evdev power key:** the `KEY_POWER` decode stays, but the press is only logged. It never sleeps, wakes or exits (AGENTS.md). The probe scriptlet reports which input nodes advertise the key. Folio does not poll other nodes.

**Stop signals and exit:** SIGHUP, SIGINT and SIGTERM set a stop flag. The loop checks it and returns, and so does every other exit: Exit to Kindle (Menu sheet), an input or display error, and a caught panic. All of them run `App::shutdown`: save position and library, Wi-Fi off, upload stopped. A `kill -9` cannot be caught. The launcher then restores the stock UI, and `preventScreenSaver` stays 1, so the stock UI still does not suspend.

**USB drive mode (implemented 2026-10-21, host-tested; device behaviour (verify)):** `folio-hal::usb` reads the gadget state from the sysfs node in `device_facts::USB_STATE_PATH` (candidate `/sys/devices/virtual/android_usb/android0/state`). `CONFIGURED` means the Mac has the drive. `CONNECTED` and `DISCONNECTED` mean it does not. Any other text, or an unreadable node, is unknown: Folio keeps the state it had and logs the first unknown read once. `USB_STATE_PATH` stays `None` until the node is read on the Kindle (`folio-usb-probe.sh` reads it; kindle/docs/FACTS.md). Until then every read fails with `Unverified`, so the feature is inert and USB is never seen as connected. The app polls the state on every tick. While awake that is every 500 ms. While asleep the input wait is bounded to 2 s, so a plug-in is seen within about 2 s, and a tap still ends the wait at once. The state never triggers a redraw by itself.

- **Connect (`CONFIGURED`):** a soft sleep wakes. Folio flushes the position, drops the open book, stops the upload server and turns Wi-Fi off. It shows "USB connected" and "Eject on the Mac to continue.", then waits for that frame to settle. A tap on the USB screen redraws it: the way back if its first draw failed. Plugging in drops any sheet, menu, pick mode, name bubble and tip. A power press does not sleep the device, and idle time does not start a soft sleep while the Mac has the drive.
- **Uploads stop on connect.** A request in flight checks the stop flag before each write, create and rename. That covers the body stream, the temp file and zip extraction into `tmp/`, which checks per entry, per directory and per write. A stopped request writes and deletes nothing more, and nothing reaches `books/`. Any temp files it left are cleared on eject.
- Nothing else is written to `/mnt/us` (`library.json`, positions, config, `log.txt`, `tmp/`): every write checks `writes_allowed`. Log lines are held in memory (the last 200) and written on eject. A panic while exported goes to stderr only.
- **Eject:** Folio recreates `tmp/` if needed, writes the held log lines, re-reads `config.toml` (the font size and margins apply, keep-awake is re-asserted), rescans `books/` and saves `library.json`, resets the idle timer and returns to the Library with "USB ejected. Library updated.". The upload server stays off after eject until Get books is reopened, as elsewhere.
- **Start while the Mac has the drive:** the same screen. Folder setup and log rotation wait for eject.
- **Not covered (verify):** what volumd does to `/mnt/us` while exported; whether the Mac's copies are visible to Folio before eject. Held log lines are not flushed on shutdown, so they are lost if the process exits (stop signal or kill) while the drive is exported.

**Exit and crashes:**

- "Exit to Kindle" (Menu sheet): saves, turns Wi-Fi off, draws "Returning to Kindle…", waits for that frame to settle (`wait_idle`; the saves come first because it can block up to 10 s), and exits with code 0. The low-battery and keep-awake exits (above) do the same.
- S3: the scriptlet launcher (`kindle/launchers/scriptlets/folio-launcher.sh`) runs `start lab126_gui` when Folio exits for any reason.
- S4: `folio.conf` uses `normal exit 0` so a clean exit is not respawned. Its `post-stop` runs `start lab126_gui` on a clean exit or once the respawn limit is hit (verify upstart stanzas).
- A panic hook writes the message to `log.txt` and exits non-zero.

**Config:** read at start and after USB eject. A missing key uses the built-in default. A broken file uses all defaults and logs the error. `size` is in pixels, the saved reader step (20 to 56, default 26). Smaller and Bigger write it back, and so does pinch; comments in the file are not kept when it is rewritten. `font` (`"book"`, `"clear"` or `"kids"`) and `spacing` (`"close"` or `"wide"`) are written by the Letters sheet. `contrast` (0 to 3, default 2) blends black body text through a coverage curve that darkens thin strokes (level 0 is no curve); it is read at start and on reload like the other keys, and nothing else is curved. `[display] full_every` (1 to 50, default 6) sets the full refresh interval (§7.4). `[ui] tip_seen` is set once the first-time reader tip is dismissed. A value outside its choices takes its default, and a warning is logged. `[touch]` is read as raw TOML and not used yet. `[wifi]` is read but not used yet. `[power]` holds `keep_awake` (default true), `sleep_after_minutes` (default 10, 0 = never) and `real_sleep` (default true; false or malformed means off, and a valid pass note is also required); see the keep-awake, soft-sleep and real-sleep rules above. `[display] orientation` is `"portrait"` (default) or `"landscape"`; the Turn button writes it back. The sleep and exit frames are drawn in the current orientation.

**Memory budget (512 MB total, shared with Amazon's kernel and daemons):**

| Item | Budget |
|------|--------|
| Page bitmaps (600x800, 8-bit): current + 1 | 1 MB |
| Embedded fonts | about 2 MB (verify) |
| Current EPUB chapter text and layout | 10 MB max; larger chapters are split |
| Decoded image | 600x800 after scaling; decoded originals over 16 MP are refused |
| Total target | under 64 MB resident |

**Backward paging:** keep the page-start anchors of the current chapter in memory. Going back from the first page of a chapter lays out the previous chapter from its start.

---

## 8. Development workflow

Step-by-step commands for S0, S1, S2, Mac setup and M1: see `kindle/docs/RUNBOOK.md`.

| Step | Where | How |
|------|-------|-----|
| Layout tests | Mac | Headless render to PNG. About 5 golden fixtures: .txt, Markdown with an image, Markdown table, EPUB chapter, long paragraph. Unit tests for line breaking and anchors. |
| Licence check | Mac and CI | `cargo-deny` in CI (Section 13). |
| Cross-compile | Mac | `cargo build --target armv7-unknown-linux-musleabihf --release` |
| ABI check | Device | `readelf -A` on device binaries before first run (verify) |
| Deploy | Mac to device | Copy to `/mnt/us/folio/` over USB, then tap **Folio install**. SSH is not available on this device (RUNBOOK Step 2.5) |
| Run | Device | From a scriptlet during S3; at boot after S4 |
| Debug open | Device | M3 and M4 come before the Library (M5). A `[debug] open = "books/x.epub"` key opens that file directly. The key is still in the code. Removing it is an open item. |
| Logs | Device | `/mnt/us/folio/log.txt` |

There is no desktop window. The Mac renders the screens to PNG (`folio render --screens DIR` and `--formats DIR`), and the view tests check each screen's touch areas. The check on the device is still to do (RUNBOOK §7.4).

### 8.1 Test matrix

| Test | Mac | Device |
|------|-----|--------|
| Layout of known EPUB, Markdown and text pages | Golden PNG compare (headless) | Spot check on screen |
| Line breaking and anchors | Unit tests | Covered by Mac tests |
| Page turn by tap zones | Unit tests on synthetic touch events (verify) | Touch (M2) |
| Soft sleep, tap wake, idle sleep, USB connect and eject, resume redraw | Unit tests with `MockPower` and a fake clock. `MockPower.suspend_count` must stay 0 | Device acceptance checklist in RUNBOOK (five cycles each, plus the stock UI and kill -9 checks) |
| Image quantization | Golden PNG compare | Visual check on e-ink |
| Refresh and ghosting | Not testable on Mac | Visual check over many page turns |
| Upload from iPhone | Local HTTP test (tiny_http, curl) | iPhone Safari on home Wi-Fi |
| Name clash, bad zip, full disk | Unit tests: " (2)" naming, `..` paths, entry and size caps, free-space check | One clash upload |
| Delete | Unit test on `library.json` | Long-press and confirm |
| Position file safety | Unit test: broken JSON starts fresh | Pull the cable mid-read; position kept |
| Long-press vs tap | Unit tests on synthetic events | Check in M2 |
| Exit to Kindle and crash loop | Not testable on Mac | Amazon UI comes back both ways (S3, S4) |
| Wi-Fi reconnect to saved network | Not testable on Mac | Stop the framework UI and check reconnect (S3) |
| Restart guard and safe mode | Not testable on Mac | Forced crashes on device (S4) |

---

## 9. Milestones

| Milestone | Demo |
|-----------|------|
| M1. Hello e-ink | Rust binary draws text and does a GC16 full refresh on the device. |
| M2. Taps, page turn and sleep | Touch input turns pages of hardcoded text. Long-press detected. Top-left corner tap shows the sleep frame and sleeps the device; cable wake test. Stop powerd's own screensaver. Calibrate touch early. |
| M3. .txt and Markdown reader | Markdown and .txt feed layout, opened through `[debug] open`. Includes images. Footer and End of book page. English sample text renders correctly. |
| M4. EPUB reader | Spine order, CSS subset, spine next/prev (no TOC). DRM rejection. |
| M5. Library and upload | Library screen with bars, delete and Exit to Kindle. Upload page works from iPhone Safari; Wi-Fi on/off around it. `library.json` positions. |
| M6. Boot into Folio (S4) | Folio runs from the scriptlet for about a week. Then the `folio.conf` job is enabled and the device boots into Folio. |

**Stage gates:** M1 needs S1 and S2 done. M1 runs from the **Folio M1** scriptlet, which stops `lab126_gui` first (SSH is not available; RUNBOOK Step 2.5); M2–M5 run from the scriptlets (S3). M6 is S4.

v1.1 work is listed in Section 14. The milestones are the v1 plan. The corner tap of M2 was dropped in v6, and §7.7 says what the code does.

---

## 10. Risks

| Risk | Impact | Mitigation |
|------|--------|------------|
| EPUB CSS breadth | Some books look wrong | Support a CSS subset. Use fallback styles. |
| IR touch quirks | Taps land in the wrong place | Calibrate. Test on the device early, in M2. |
| Wrong waveform IDs | Kernel panic or ghosting | Read IDs from kernel headers. Never use update marker 0. |
| Refresh flashes or ghosts | Reading comfort | GC16 partial for page turns, with a full refresh every `[display] full_every` turns (default 6). `full_every = 1` is the fallback. RUNBOOK §7.4 tests 16 and 17. |
| Device suspends and only the charger can wake it | Device is stuck until the battery drains (power button broken) | No suspend except the one guarded real-sleep path (§7.9, AGENTS.md): `[power] real_sleep` locked until the one-off test's pass note validates against the running kernel, every guard (valid note, charger wake enabled, keep-awake 1, no external power, `mem` listed) checked immediately before the one write. `preventScreenSaver` 1 always, including after exit. Soft sleep with tap wake otherwise. |
| `preventScreenSaver` values are wrong on this firmware | Device still auto-suspends | Acceptance test: stock UI idle past its timeout must not suspend. If it does, change the one const in `device_facts.rs`. |
| Zip bomb or bad paths in upload | Fills eMMC or writes outside `books/` | Entry and unpacked-size caps, path checks, extract to `tmp/` first (§7.8). |
| USB drive mode while Folio runs | Corrupt `library.json` or log | Stop writes while the Mac has `/mnt/us`; atomic renames (§7.9). |
| Long-press on IR touch | Accidental delete | Confirm dialog with far-apart buttons; tune the 600 ms threshold on the device (RUNBOOK §7.4). |
| Get books left open | Wi-Fi on and server reachable | Server and Wi-Fi stop when Get books closes or the device sleeps. |
| Boot loop | Device will not start Folio | Safe-mode file, `respawn limit`, SSH access. |
| Brick | Device unusable | S2 images on the Mac. Tested USB recovery path. |
| Wipe during jailbreak | Amazon data lost. LanguageBreak wipes the device; scope of wipe (verify). | Owner accepts losing Amazon data, which is not kept. USB drive copied to the Mac before S1 (§5 S0, §11 row 20). Full eMMC image only after the jailbreak (S2). |
| Float ABI / VFP mismatch | Binary will not run | Static musl hard-float build for Cortex-A9; check with `readelf` and `kindle/scripts/verify-arm-binary.sh`. Launchers refuse unless `/proc/cpuinfo` lists `vfpv3` and `neon` or `vfpd32`. |
| Closed third-party binaries in the recovery bundle | Security or trust risk. Flagged by Windows Defender. | Prefer open `uuu` and `fastboot` on the Mac (verify). |
| Open upload page (no PIN) | Anyone on the same Wi-Fi can upload files | Server runs only while Get books is open; accepts .epub, .pdf, .md, .txt and .zip, with a size cap by kind (§7.8); no delete or download endpoints; Wi-Fi off otherwise. |
| Licence contamination | A GPL/AGPL dependency would force Folio off MIT | cargo-deny in CI; no FBInk, crengine, MuPDF; KOReader and Plato used as reading references only, never copied. |
| Font size on 512 MB RAM | Multiple fonts loaded | Four static fonts embedded (about 2 MB); memory budget in §7.9. |

---

## 11. Resolved and open questions

| # | Question | Resolved answer |
|---|----------|-----------------|
| 1 | Get books page access | No PIN. Open on the home Wi-Fi. |
| 2 | Library layout | Cover grid with a keep-reading card and six tiles a page (v6, §7.7). |
| 3 | Highlights and notes in v1? | Not in v1. v1.1 candidate. |
| 4 | Project name | "Folio". |
| 5 | Source licence for Folio | MIT. |
| 6 | Dropbox pull in v1 or v1.1? | v1.1, after v1 is stable. |
| 7 | Which languages do you read? | English, Hindi and Marathi (v11, §7.6). |
| 8 | Do you also want plain .txt support in v1? | Yes. |
| 9 | Does v1 cover Hindi and Marathi? | Yes, from v11 (§7.6). The Devanagari items still open are in §14. |
| 10 | Does v1 delete Amazon software? | No. v1 ends with Amazon UI and services disabled (override files), not deleted. |
| 11 | Does v1 boot into Folio? | Yes, through one upstart job, enabled after about a week of running Folio from the scriptlet. |
| 12 | Refresh strategy | GC16 partial on page turns, with a full refresh every `[display] full_every` turns (default 6) (§7.4). |
| 13 | Sleep gesture | The Sleep button (Menu sheet, reading menu) and idle time. The corner tap was removed in v6. A tap wakes (soft sleep). Cable wake is not relied on (AGENTS.md). |
| 14 | Navigation between screens | A tap on the top band of a reading page opens the reading menu. The Library has a top bar with Turn, Wi-Fi and Menu (§7.7). |
| 15 | Airplane mode vs Get books | Folio turns Wi-Fi on only while Get books is open (verify). OTA stays blocked by `renameotabin`. |
| 16 | Removing books | Long-press in Library, then confirm. |
| 17 | Upload name clash | Keep both; the new one gets " (2)". |
| 18 | Sleep screen | A sleep picture with "Tap to wake" under it (§7.7). |
| 19 | Leaving Folio | "Exit to Kindle" in the Menu sheet of the Library; Amazon UI also returns after a crash loop. |
| 20 | Backup before the jailbreak? | Before S1, copy the visible USB drive to the Mac (§5 S0). The full eMMC image is only possible after the jailbreak (S2). If WinterBreak fails and LanguageBreak (which wipes) is used, the owner accepts losing Amazon data, which is not kept anyway. |

**Still open:** no owner questions. Device facts still to verify are in §3.1; resolved rows that depend on them (13, 15) are marked (verify). New questions will come from on-device checks (§3.1).

---

## 12. References

- https://github.com/fgarancini/kindle-kt3-sy69jl-recovery
- https://lkml.kernel.org/lkml/20220206080016.796556-7-andreas@kemnade.info/T/
- https://github.com/akemnade/linux/wiki/Kobo---Tolino-E-Bookreader-branches-and-status
- https://github.com/koreader/koreader/blob/master/platform/kindle/libkohelper.sh
- https://github.com/koreader/koreader/blob/master/frontend/device/kindle/device.lua
- https://kindlemodding.org/kindle-hacking/hotfix.html
- https://kindlemodding.org/kindle-apps-and-services/com.lab126.powerd.html
- https://github.com/NiLuJe/FBInk
- https://github.com/sublipri/fbink-rs
- https://github.com/NiLuJe/koxtoolchain
- https://sverre.me/blog/rust-on-kindle
- https://github.com/baskerville/plato
- https://github.com/fread-ink/inkwave
- https://kindlemodding.org/jailbreaking/WinterBreak/
- https://github.com/notmarek/LanguageBreak
- https://github.com/harfbuzz/harfrust
- https://docs.rs/harfrust/latest/harfrust/struct.Buffer.html
- https://github.com/notofonts/devanagari
- https://www.unicode.org/Public/UCD/latest/ucd/LineBreak.txt
- https://github.com/unicode-rs/unicode-normalization

---

## 13. Licensing

- **Folio's own code:** MIT.
- **Allowed dependency licences:** MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0 (webpki-roots).
- **External crates (v11, from `Cargo.toml`):** libc, serde, serde_json, toml, zip, tiny_http, image, qrcode, zeno, swash, harfrust, quick-xml, pulldown-cmark, hayro (PDF rendering, with its embedded fonts) and, for tests only, tempfile. Each is expected to be MIT, Apache-2.0 or another allowed licence (verify with cargo-deny; hayro and its embedded fonts need a check of their own).
- **Fonts:** Noto Serif, Noto Sans, Noto Serif Devanagari and Noto Sans Devanagari, Andika and Baloo 2, all OFL-1.1 (`assets/fonts/OFL.txt`). Embed as data, ship the OFL text, and do not modify fonts that have a Reserved Font Name.
- **Forbidden:** GPL, AGPL, LGPL (static linking), LPPL. Specifically excluded:
  - FBInk (GPL-3.0-or-later).
  - crengine (GPL, verify).
  - MuPDF (AGPL or commercial).
  - Plato and KOReader code (AGPL, verify). Reading for understanding is fine; copying is not.
- **mxcfb:** write ioctl numbers and struct layouts in Rust from the device's headers as interface facts. Do not paste header text. The header is NXP/Freescale kernel code (likely GPL-2.0 WITH Linux-syscall-note, verify). Get a short legal read before any public binary release.
- **Musl libc:** MIT (verify). Fine for static linking.

**Enforcement:** cargo-deny in CI, using this configuration:

```toml
[licenses]
confidence-threshold = 0.93
allow = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
         "Unicode-3.0", "CDLA-Permissive-2.0", "OFL-1.1"]
```

cargo-deny does not inspect C sources inside -sys crates. Avoid -sys crates or audit them by hand.

Binary releases must ship a THIRD_PARTY_LICENSES file (e.g. generated with cargo-about, verify).

---

## 14. v1.1 backlog

Everything removed from v1 is listed here, so nothing is lost. Items are not scheduled. Items done in v11 are struck through and kept for the record.

| Item | Why deferred |
|------|--------------|
| Keep position across rename and re-upload | v1 keys positions by path (§7.8). Needs a content key (for example hash of the first 1 MB plus size) and a "replace" choice on name clash. Hashing is slow on this CPU. |
| ~~Hindi and Marathi~~ | Done in v11 (§7.6, §2 Languages). On-device check still to do (RUNBOOK §7.4). |
| Devanagari shaping: per-run language (`set_language`) | Done in v11 for the script: Devanagari runs are shaped with harfrust (`set_script`; rustybuzz before the dependency swap). Open: the language of each run, from EPUB lang/xml:lang, else a per-book setting, else the config default. Every run is shaped as Hindi today. |
| ~~Devanagari fonts: Noto Serif Devanagari (body), Noto Sans Devanagari (UI)~~ | Done in v11 (§7.6), with Baloo 2 for Kids. The Marathi `locl` check is in the next rows. |
| Marathi vs Hindi forms (ल, श, eyelash ra) | Needs a check that Noto Serif Devanagari has the Marathi (MAR) `locl` feature (fontTools; if not, Tiro Devanagari Marathi, OFL, verify), and golden tests with lang=mr and lang=hi. |
| Devanagari line breaking | Partly done in v11: a word is never cut inside a cluster (`linebreak.rs`). Open: danda (। ॥) break-after; unicode-linebreak (UAX #14); unicode-segmentation for grapheme clusters. |
| Devanagari search | NFC normalization (unicode-normalization). Nukta letters U+0958–095F decompose under NFC, so query and text must both be normalized. |
| Language tags and config key | `lang` tags on runs; `devanagari_lang` config key for files with no tag. Depends on Devanagari shaping. |
| Golden tests against HarfBuzz | Reference renders with hb-view for conjuncts, reph and matras. Needs Devanagari shaping first. |
| Dropbox pull | Files pulled from the Kindle Inbox folder. Not needed to read files. Starts only after v1 runs a week without problems. |
| SNTP time sync | Only needed before HTTPS calls (Dropbox). |
| HTTPS client: `ureq` with `rustls` | Needed for Dropbox. TLS needs a correct clock. |
| Own Wi-Fi (wpa_supplicant and udhcpc) | Replaces `wifid` (S5). v1 uses the saved network through `wifid`. Wi-Fi chip still unknown (verify). |
| Own power code | Replaces `powerd` (S5). v1 uses `powerd` through lipc, for `preventScreenSaver` only. |
| Own suspend without `powerd` | Not planned. Suspend stays out of Folio while the power button is broken (AGENTS.md). Revisit only after a working wake button or a tested wake path exists. |
| Strip Amazon files (S6) | Deletes files. Only after the replacements are proven and S2 backups are checked. |
| Replace `volumd` with own USB gadget | `g_mass_storage`. Wi-Fi config over USB depends on it, so it is replaced first. |
| Deregistration of Amazon account | Not needed for Folio to run. Do it after the jailbreak is settled. |
| ~~Partial refresh with GC16 every N pages~~ | Done in v11 (§7.4): GC16 partial, with a full refresh every `[display] full_every` turns. Open: GL16 or DU waveforms (verify). |
| Floyd–Steinberg dithering | v1 quantizes images to 16 levels without dithering. Add if image quality needs it. |
| Hyphenation (English) | Justification is done in v11 (§7.7). Hyphenation is open: v1 has none, and en-us patterns need a licence check (verify). |
| ~~EPUB TOC (`nav.xhtml` or NCX)~~ | Done in v11 (Chapters sheet, §7.7). |
| Markdown footnotes, real tables | v1 shows tables as plain rows. |
| Obsidian `[[link]]` and `![[embed]]` preprocessor | Not needed for plain Markdown reading. |
| Menu screen | v1 settings are `config.toml` edited over USB. |
| Search | Not needed to read. |
| Highlights and notes | v1 goal is reading. The position model is already a stable anchor. |
| ~~Cover grid library~~ | Done in v11 (§7.7, §7.8). |
| ~~Idle auto-sleep (`idle_minutes`)~~ | Done in v11 as `[power] sleep_after_minutes` (§7.9). |
| Desktop window simulator | v1 uses headless PNG renders on the Mac (§8). |
| Noto Sans Mono for code | v1 ships only Noto Serif and Noto Sans (§7.6). |
| mDNS name on the Get books screen | The QR code is done in v11 (Get books, §7.7). The mDNS name is open. |
| Pagination cache | v1 paginates lazily per chapter. Add only if measured slow. |
| `unicode-linebreak` and `unicode-segmentation` | v1 breaks on spaces and hyphens in swash. Needed for Devanagari and UAX #14 cases. |

---

## Appendix A. Glossary

| Term | Meaning |
|------|---------|
| EPDC | E-paper display controller. The hardware that drives the e-ink panel. |
| mxcfb | Kernel framebuffer interface for the i.MX e-ink display. |
| lipc | Amazon's IPC tool and daemon for properties and events. |
| KUAL | Kindle Unified Application Launcher. Runs custom apps from the home screen. |
| MRPI | Package installer for Kindle custom packages. |
| SDP | Serial Download Protocol. The i.MX USB recovery mode used with `uuu`. |
| uuu | Universal Update Utility. Loads images over SDP. |
| upstart | Init system that starts services and jobs on Amazon Kindles. |
| GC16, GL16, DU, A2 | E-ink waveform modes. Trade quality for speed (verify exact IDs on device). |
| OPF, NCX, nav.xhtml | EPUB package and table-of-contents files. |
| SNTP | Simple Network Time Protocol. Used to set the clock before HTTPS. |
| PKCE | OAuth extension used for the one-time Dropbox sign-in. |
