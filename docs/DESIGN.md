# Folio: Own Software on a Kindle 8th Gen — Design Doc

**Status:** Draft v6
**Date:** 2026-10-11

**Revision history:**

| Version | Summary |
|---------|---------|
| v1 | KOReader plan written for the wrong model (7th gen). |
| v2 | KOReader plan corrected for the 8th gen. Archived at `docs/archive/DESIGN-v2-koreader.md`. |
| v3 | Replaces Amazon's software with an owner-built Rust stack. Amazon's kernel and drivers stay. |
| v4 | Owner answered §11 questions; MIT licensing constraints added; Dropbox moved to v1.1. |
| v5 | Languages set (English, Hindi, Marathi); Devanagari text pipeline; .txt support added. |
| v6 | Complexity cut: English-only v1; v1 ends with Amazon disabled (not deleted); 5 crates; full refresh per page; corner-tap sleep. Devanagari, Dropbox, own Wi-Fi/power and strip move to v1.1. |

"Folio" is a working name.

---

## 1. Goal

Build an owner-controlled e-reader. Amazon's Linux kernel and drivers stay. Everything the user sees is replaced by the owner's own Rust software. Amazon userspace is disabled in v1, not deleted. Removing it is a v1.1 task.

The end state is "pure vanilla": no Amazon account, no Amazon books, no Amazon store.

**v1 must:**

- Read EPUB, Markdown (`.md`) and plain text (`.txt`) files in English.
- Receive files over Wi-Fi from an iPhone (upload page).
- Sleep via a corner tap and wake via the charger cable (verify).

**Non-goals for v1:**

- Hindi and Marathi (v1.1; see §14).
- PDF.
- Audio.
- Bluetooth.
- DRM-protected books.
- Writing a new kernel or bootloader.
- On-screen Wi-Fi setup.
- Dropbox (v1.1).
- Highlights and notes (v1.1 candidate).
- Cover grid.
- Translated UI (UI text is English in v1).
- Own Wi-Fi and power code, and deletion of Amazon files (v1.1).

### 1.1 Success criteria for v1

| Criterion | How it is checked |
|-----------|-------------------|
| EPUB opens and reads with page turns | Open a sample EPUB on the device; turn pages to the end |
| Markdown with images opens | Upload a `.md` folder with an `images/` subfolder; images show in the reader |
| Plain text opens | Open a `.txt` file; turn pages to the end |
| Files arrive from iPhone | Upload from iPhone Safari to the on-device page; file appears in the library |
| Corner-tap sleep works | Tap the top-right corner on any screen; device sleeps via powerd |
| Wake without the button | Plugging in the charger cable wakes the device (verify; see Section 10) |
| Boot into Folio | Folio starts from KUAL (S3). At boot after about a week of use (S4), Folio starts in place of the Amazon UI |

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
| Library UI | Text list in v1 (title, author, progress as chapter fraction or byte %, sorted by last opened). Cover grid later. | Owner choice; less e-ink refresh and no cover extraction needed. |
| Highlights and notes | Not in v1. v1.1 candidate. | The v1 goal is reading. The position model (spine index + block + char offset) is already a stable anchor, so highlights can be added later without a format change. |
| Name | "Folio" (confirmed). | Owner confirmed. |
| License | MIT for Folio's own code (owner choice). See §13. | Owner choice. |
| Renderer | Own pure-Rust EPUB, Markdown and text engine. Supports a common CSS subset only. | Layout and e-ink output stay under Folio's control. |
| Wi-Fi | Use the network already saved on the Kindle. wifid reconnects by itself (test in S3). If that fails, Folio sets the network via lipc from `[wifi]` in `config.toml`. | No on-screen keyboard is needed in v1. Own Wi-Fi code is v1.1. |
| Config | `config.toml` edited over USB from the Mac. There is no menu screen. | No on-screen keyboard or settings UI is needed in v1. |
| Owner profile | Comfortable with Rust. Has a Mac and a micro-USB cable. | These are the tools the plan assumes. |
| Languages | English only in v1. Hindi and Marathi in v1.1 (§14). | Owner choice; cuts the Devanagari text pipeline from v1. |
| Text engine | swash for Latin shaping (kerning, ligatures) and rasterization. No rustybuzz, cosmic-text or fontdue in v1. | One engine for v1. The Devanagari design (rustybuzz) is kept in §14. |
| Fonts | Noto Serif Regular, Italic and Bold (body); Noto Sans Regular (UI). All OFL-1.1. Static instances, not variable fonts. Literata dropped. | One design family gives even text colour; static instances keep the rasterizer simple. |
| Hyphenation and justification | None in v1. Ragged-right; lines break at spaces and hyphens. | Keeps layout small. Both are v1.1 (§14). |
| Refresh | Full GC16 refresh on every page turn and screen change. Partial refresh in v1.1. | No ghosting; only one waveform mode is needed. Cost: slower and flashier (§10). |
| Sleep | Fixed corner tap (top-right) on any screen sleeps the device via powerd. Wake by plugging in the cable (verify). | The power button is broken. Idle auto-sleep is v1.1. |
| Boot | One upstart job starts Folio at boot. Enabled after about a week of running Folio from KUAL. | Gives a trial period before Folio replaces the boot path. |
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
| Touch | Infrared. Possibly zforce. | (verify) |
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

| Unknown | How to check | Needed by |
|---------|--------------|-----------|
| Framebuffer bit depth | Read the framebuffer info on the device (verify tool) | M1 |
| Waveform IDs | Read the mxcfb and EPDC headers on the device; never copy from one source alone | M1 |
| Touch device node | `cat /proc/bus/input/devices`; find the `eventN` for touch | M2 |
| Binary ABI | `readelf -A` on a device binary; expect soft-float | M1 |
| Serial UART levels and pads | Multimeter and UART adapter; 1.8 V logic (verify) | Before S2 |
| Wake sources | Test charger plug, RTC alarm and the USB cable (verify) | S3 |
| wifid reconnects to saved network without the framework UI | Stop the framework UI; check whether wifid reconnects on its own (verify) | S3 |

---

## 4. Amazon software map

What stays, what is disabled in v1, and what goes in v1.1. Columns map to the stages in Section 5.

| Component | Role | v1 (S3–S4) | v1.1 |
|-----------|------|------------|------|
| Linux kernel and modules (EPDC, Wi-Fi, touch, PMIC) | Hardware support | Kept | Kept |
| Bootloader (u-boot), diagnostics partition and kernel | Boot and recovery | Kept | Kept |
| upstart, busybox, udev, libc | Base system | Kept | Kept |
| `lab126_gui`, framework, cvm, awesome (X), appmgrd | Amazon UI stack | Disabled (override); stopped | Deleted |
| Store, webreader, kfxreader, todo, tmd, rcm, archive, scanner | Amazon apps | Disabled (override) | Deleted |
| ads (adManager) | Advertising | Disabled (override) | Deleted |
| OTA (otav3, otaupd) | Firmware updates | Disabled (override); blocked in S1 | Deleted |
| `wifid` and `cmd` (Wi-Fi via lipc) | Wi-Fi control | Used by Folio through lipc; reconnects to the saved network | Replaced by wpa_supplicant and udhcpc (unverified). `wifid` must be stopped because it owns the driver. Deleted only after the replacement is proven. |
| `powerd` (suspend, screensaver) | Power management | Used by Folio through lipc (corner-tap sleep) | Replaced by Folio's own suspend code. `echo mem > /sys/power/state` (verify). `powerd` also drives EPDC and PMIC steps. Deleted only if proven unnecessary. |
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
| S0. Prep | Charge to 100%. Keep airplane mode on. Back up `/documents` to the Mac (optional, since no Amazon books are kept). | Device at 100%. Airplane mode on. | Not applicable |
| S1. Jailbreak | WinterBreak first. LanguageBreak as fallback (wipes). Install hotfix, KUAL, MRPI and USBNetwork. Block OTA (`renameotabin`, plus airplane mode). | Device runs custom code from KUAL. OTA blocked. | Fallback to LanguageBreak (wipes device) |
| S2. Safety net | Over SSH, `dd` every eMMC partition (whole `mmcblk0` and each `pN`) to the Mac. Checksum each image. Test the USB recovery path: `uuu` SDP (VID 15a2, PID 0063) loads a patched u-boot (MollySophia `imx6_android_u-boot_kindle`, `mx6sl_heisenberg`). Then `fastboot` (VID 1949, PID d0d0). Test reaching fastboot only. Do not flash. | All images checksummed. Recovery reaches fastboot. | Not applicable |
| S3. Folio from KUAL | Folio runs from KUAL. Its launcher script stops Amazon UI (`stop lab126_gui`) and restores it on exit, as KOReader does. Test whether wifid reconnects to the saved network (§3.1). | Folio starts and exits cleanly from KUAL. Amazon UI restored on exit. | Reboot restores stock UI |
| S4. Folio at boot | One upstart job (`folio.conf`) starts Folio in place of `lab126_gui`. Amazon UI and services are disabled with override files and stay on disk (§4). Safe-mode rule applies (Section 6). Enable the job after about a week of running Folio from KUAL. | Device boots into Folio. Safe mode tested. | Remove `folio.conf`, or create the safe-mode file. Remove the override files to re-enable Amazon services. |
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

Each stage must meet its exit criteria before the next one starts. S2 is a hard gate: nothing is deleted before the image backups are checksummed and recovery is tested. v1 deletes nothing.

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
- Target: `armv7-unknown-linux-musleabi` (soft-float, static). Not `musleabihf`.
- Build tool: `cargo-zigbuild`.

The main loop:

```
 input events (taps, corner) --+
 upload requests (tiny_http) --+--> state update --> render --> full GC16 refresh
 timers ----------------------+
```

The upload server is synchronous and runs in its own thread while the Upload screen is open. There is no async runtime.

### 7.2 Cargo workspace

| Crate | Job |
|-------|-----|
| `folio-hal` | Hardware access. The only crate that touches the device. Display: mmap `/dev/fb0`, own clean-room mxcfb module (`MXCFB_SEND_UPDATE` GC16 full; `MXCFB_WAIT_FOR_UPDATE_COMPLETE` with non-zero marker). Input: evdev taps, left/centre/right zones, and top-right corner for sleep. Power: powerd via lipc. Network: wifid via lipc. Uses `libc` only. |
| `folio-doc` | Document model (blocks: heading, paragraph, list, quote, code, simple table, image, rule; inline: styled text runs, links). Also the `.txt` parser: UTF-8; blank line = paragraph. Depends on nothing. |
| `folio-parse` | EPUB: zip, `container.xml`, OPF spine, XHTML with quick-xml. Honours bold, italic and `display:none`. Built-in stylesheet for headings, lists, quotes, code and images. DRM'd or encrypted EPUB is rejected with a message. Spine next/prev; no TOC. Markdown: pulldown-cmark basics; front matter stripped; tables shown as plain rows; images resolved inside an uploaded `.zip` folder. |
| `folio-layout` | swash shaping and rasterization. Noto Serif Regular/Italic/Bold and Noto Sans Regular. Breaks on spaces and hyphens; ragged-right (no justification, no hyphenation). Lazy per-chapter pagination from the stored anchor (no pagination cache). Images scaled and quantized to 16 grays (no dithering). |
| `folio-app` | Screens: Library (text list: title, author, progress as chapter fraction or byte %), Reader, Upload (shows the IP address; no mDNS or QR). Upload server with tiny_http (sync; accepts `.epub`, `.md`, `.txt`, `.zip`; size limit 50 MB; no delete or download; runs only while the Upload screen is open). JSON position per book. Reads `config.toml`. Wires everything together. |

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
[wifi]                      # optional fallback; used only if the saved network fails
ssid = "HomeNetwork"
psk  = "changeme"

[reader]
size = 18
margins = 40                # pixels
```

### 7.4 Display refresh strategy

| Context | Mode | Notes |
|---------|------|-------|
| Every page turn and screen change | GC16 full refresh | Wait for completion using a non-zero update marker. See Section 7.2 for the marker warning. No partial updates in v1 (§14). |

### 7.5 Rendering pipeline

```
 file (.epub, .md, .txt, or uploaded .zip folder)
     |
     v
 parser: folio-parse (EPUB, Markdown); folio-doc (.txt)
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
 mxcfb GC16 full update (folio-hal)
```

### 7.6 Fonts

| Role | Font | Licence |
|------|------|---------|
| Body | Noto Serif Regular, Italic, Bold | OFL-1.1 |
| UI | Noto Sans Regular | OFL-1.1 |

- Ship static instances, not variable fonts.
- Ship OFL.txt with the binary.
- v1 has no monospace font. Code blocks use the fonts above (verify on device in M3). Noto Sans Mono is v1.1 (§14).

---

## 8. Development workflow

| Step | Where | How |
|------|-------|-----|
| Layout tests | Mac | Headless render to PNG. About 5 golden fixtures: .txt, Markdown with an image, Markdown table, EPUB chapter, long paragraph. Unit tests for line breaking and anchors. |
| Licence check | Mac and CI | `cargo-deny` in CI (Section 13). |
| Cross-compile | Mac | `cargo zigbuild --target armv7-unknown-linux-musleabi --release` |
| ABI check | Device | `readelf -A` on device binaries before first run (verify) |
| Deploy | Mac to device | `scp` over USBNetwork SSH |
| Run | Device | From KUAL during S3; at boot after S4 |
| Logs | Device | `/mnt/us/folio/log.txt` |

There is no desktop window simulator in v1. The UI is checked on the device.

### 8.1 Test matrix

| Test | Mac | Device |
|------|-----|--------|
| Layout of known EPUB, Markdown and text pages | Golden PNG compare (headless) | Spot check on screen |
| Line breaking and anchors | Unit tests | Covered by Mac tests |
| Page turn by tap zones | Unit tests on synthetic touch events (verify) | Touch (M2) |
| Corner-tap sleep and cable wake | Not testable on Mac | Five cycles, recorded (Section 10) |
| Image quantization | Golden PNG compare | Visual check on e-ink |
| Refresh and ghosting | Not testable on Mac | Visual check over many page turns |
| Upload from iPhone | Local HTTP test (tiny_http, curl) | iPhone Safari on home Wi-Fi |
| Wi-Fi reconnect to saved network | Not testable on Mac | Stop the framework UI and check reconnect (S3) |
| Restart guard and safe mode | Not testable on Mac | Forced crashes on device (S4) |

---

## 9. Milestones

| Milestone | Demo |
|-----------|------|
| M1. Hello e-ink | Rust binary draws text and does a GC16 full refresh on the device. |
| M2. Taps, page turn and sleep | Touch input turns pages of hardcoded text. Top-right corner tap sleeps the device; cable wake test. Calibrate touch early. |
| M3. .txt and Markdown reader | Markdown and .txt feed layout. Includes images. English sample text renders correctly. |
| M4. EPUB reader | Spine order, CSS subset, spine next/prev (no TOC). |
| M5. Library and upload | Library screen. Upload page works from iPhone Safari. |
| M6. Boot into Folio (S4) | Folio runs from KUAL for about a week. Then the `folio.conf` job is enabled and the device boots into Folio. |

v1.1 work is listed in Section 14.

---

## 10. Risks

| Risk | Impact | Mitigation |
|------|--------|------------|
| EPUB CSS breadth | Some books look wrong | Support a CSS subset. Use fallback styles. |
| IR touch quirks | Taps land in the wrong place | Calibrate. Test on the device early, in M2. |
| Wrong waveform IDs | Kernel panic or ghosting | Read IDs from kernel headers. Never use update marker 0. |
| Full refresh each page feels slow or flashy | Reading comfort | Accept for v1. Partial refresh in v1.1. |
| Wake by cable is unverified | Device cannot wake without the button | Test in M2 with powerd. Fallback: do not suspend; Wi-Fi off between uses (verify). |
| Boot loop | Device will not start Folio | Safe-mode file, `respawn limit`, SSH access. |
| Brick | Device unusable | S2 images on the Mac. Tested USB recovery path. |
| Soft-float mismatch | Binary will not run | Static musl soft-float build. Check with `readelf`. |
| Closed third-party binaries in the recovery bundle | Security or trust risk. Flagged by Windows Defender. | Prefer open `uuu` and `fastboot` on the Mac (verify). |
| Open upload page (no PIN) | Anyone on the same Wi-Fi can upload files | Server runs only while the Upload screen is open; accepts only .epub, .md, .txt, .zip; size limit 50 MB; no delete or download endpoints; Wi-Fi off otherwise. |
| Licence contamination | A GPL/AGPL dependency would force Folio off MIT | cargo-deny in CI; no FBInk, crengine, MuPDF; KOReader and Plato used as reading references only, never copied. |
| Font size on 512 MB RAM | Multiple fonts loaded | Load fonts lazily, memory-map font files. |

---

## 11. Resolved and open questions

| # | Question | Resolved answer |
|---|----------|-----------------|
| 1 | Upload page access | No PIN. Open on the home Wi-Fi. |
| 2 | Library layout | Text list in v1. Cover grid later. |
| 3 | Highlights and notes in v1? | Not in v1. v1.1 candidate. |
| 4 | Project name | "Folio". |
| 5 | Source licence for Folio | MIT. |
| 6 | Dropbox pull in v1 or v1.1? | v1.1, after v1 is stable. |
| 7 | Which languages do you read? | English only in v1. Hindi and Marathi in v1.1 (§14). |
| 8 | Do you also want plain .txt support in v1? | Yes. |
| 9 | Does v1 cover Hindi and Marathi? | No. English only. Devanagari design kept in §14. |
| 10 | Does v1 delete Amazon software? | No. v1 ends with Amazon UI and services disabled (override files), not deleted. |
| 11 | Does v1 boot into Folio? | Yes, through one upstart job, enabled after about a week of running Folio from KUAL. |
| 12 | Refresh strategy | Full GC16 refresh on every page turn. Partial refresh in v1.1. |
| 13 | Sleep gesture | Fixed corner tap (top-right) on any screen. Wake by plugging in the cable (verify). |

**Still open:** None right now. New questions will come from on-device checks (§3.1).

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
- https://github.com/harfbuzz/rustybuzz
- https://docs.rs/rustybuzz/latest/rustybuzz/struct.UnicodeBuffer.html
- https://github.com/notofonts/devanagari
- https://www.unicode.org/Public/UCD/latest/ucd/LineBreak.txt
- https://github.com/unicode-rs/unicode-normalization

---

## 13. Licensing

- **Folio's own code:** MIT.
- **Allowed dependency licences:** MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0 (webpki-roots).
- **v1 external crates:** libc, swash, quick-xml, zip, pulldown-cmark, image, tiny_http, serde, serde_json, toml. Each is expected to be MIT or Apache-2.0 (verify with cargo-deny).
- **Fonts:** Noto Serif and Noto Sans, both OFL-1.1. Embed as data, ship the OFL text, and do not modify fonts that have a Reserved Font Name.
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

Everything removed from v1 is listed here, so nothing is lost. Items are not scheduled.

| Item | Why deferred |
|------|--------------|
| Hindi and Marathi | Owner decision: English only in v1. |
| Devanagari shaping: rustybuzz with per-run language (`set_script`, `set_language`) | Needs rustybuzz in place of swash for Devanagari runs. Language is set per run: from EPUB lang/xml:lang, else per-book setting, else config default. |
| Devanagari fonts: Noto Serif Devanagari (body), Noto Sans Devanagari (UI) | Font work. Check that Noto Serif Devanagari's GSUB has a Marathi (MAR) `locl` feature with fontTools. If not, use Tiro Devanagari Marathi (OFL, verify). |
| Marathi vs Hindi forms (ल, श, eyelash ra) | Needs the Marathi `locl` check above and golden tests with lang=mr and lang=hi. |
| Devanagari line breaking | Danda (। ॥) break-after; unicode-linebreak (UAX #14); no break or stretch inside a conjunct cluster; unicode-segmentation for grapheme clusters. |
| Devanagari search | NFC normalization (unicode-normalization). Nukta letters U+0958–095F decompose under NFC, so query and text must both be normalized. |
| Language tags and config key | `lang` tags on runs; `devanagari_lang` config key for files with no tag. Depends on Devanagari shaping. |
| Golden tests against HarfBuzz | Reference renders with hb-view for conjuncts, reph and matras. Needs Devanagari shaping first. |
| Dropbox pull | Files pulled from the Kindle Inbox folder. Not needed to read files. Starts only after v1 runs a week without problems. |
| SNTP time sync | Only needed before HTTPS calls (Dropbox). |
| HTTPS client: `ureq` with `rustls` | Needed for Dropbox. TLS needs a correct clock. |
| Own Wi-Fi (wpa_supplicant and udhcpc) | Replaces `wifid` (old S5). v1 uses the saved network through `wifid`. Wi-Fi chip still unknown (verify). |
| Own power code | Replaces `powerd` (old S5). v1 uses `powerd` through lipc. |
| Own suspend without `powerd` | `echo mem > /sys/power/state` (verify). Risky: suspend without `powerd` may fail to sleep or wake. |
| Strip Amazon files (old S6) | Deletes files. Only after the replacements are proven and S2 backups are checked. |
| Replace `volumd` with own USB gadget | `g_mass_storage`. Wi-Fi config over USB depends on it, so it is replaced first. |
| Deregistration of Amazon account | Not needed for Folio to run. Do it after the jailbreak is settled. |
| Partial refresh with GC16 every N pages | v1 uses full refresh on every page. Add when the reading comfort cost is measured. Waveform IDs for GL16 or DU (verify). |
| Floyd–Steinberg dithering | v1 quantizes images to 16 levels without dithering. Add if image quality needs it. |
| Hyphenation (English) and justification | v1 is ragged-right with no hyphenation. en-us patterns need a licence check (verify). |
| EPUB TOC (`nav.xhtml` or NCX) | v1 uses spine next/prev only. |
| Markdown footnotes, real tables | v1 shows tables as plain rows. |
| Obsidian `[[link]]` and `![[embed]]` preprocessor | Not needed for plain Markdown reading. |
| Menu screen | v1 settings are `config.toml` edited over USB. |
| Search | Not needed to read. |
| Highlights and notes | v1 goal is reading. The position model is already a stable anchor. |
| Cover grid library | v1 is a text list. |
| Idle auto-sleep (`idle_minutes`) | v1 sleep is a manual corner tap. |
| Desktop window simulator | v1 uses headless PNG renders on the Mac (§8). |
| Noto Sans Mono for code | v1 ships only Noto Serif and Noto Sans (§7.6). |
| mDNS name and QR code on Upload screen | v1 shows the IP address only. |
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
