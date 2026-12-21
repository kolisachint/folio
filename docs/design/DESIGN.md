# Folio: Own Software on a Kindle 8th Gen — Design Doc

**Status:** Draft v10
**Date:** 2026-12-21

**Revision history:**

| Version | Summary |
|---------|---------|
| v1 | KOReader plan written for the wrong model (7th gen). |
| v2 | KOReader plan corrected for the 8th gen. Archived at `docs/design/archive/DESIGN-v2-koreader.md`. |
| v3 | Replaces Amazon's software with an owner-built Rust stack. Amazon's kernel and drivers stay. |
| v4 | Owner answered §11 questions; MIT licensing constraints added; Dropbox moved to v1.1. |
| v5 | Languages set (English, Hindi, Marathi); Devanagari text pipeline; .txt support added. |
| v6 | Complexity cut: English-only v1; v1 ends with Amazon disabled (not deleted); 5 crates; full refresh per page; corner-tap sleep. Devanagari, Dropbox, own Wi-Fi/power and strip move to v1.1. |
| v7 | Screens and interaction (§7.7), storage and data (§7.8), runtime rules (§7.9). Owner decisions: centre-tap bar, Wi-Fi only while Upload is open, long-press delete, " (2)" on name clash, sleep frame, Exit to Kindle, sleep corner moved to top-left, positions keyed by path (known limit). Fixed: airplane mode vs Upload, fonts embedded (not mmap), lipc via CLI tools, M3/M4 open a debug path. Runbook split out (docs/device/RUNBOOK.md); pre-jailbreak USB copy, wipe risk accepted. |
| v8 | v1 UI update: folders and Move, reader menu with font steps and PDF zoom, Upload with a folder picker, restyled sleep and end screens (§7.7). Landscape is deferred. |
| v9 | v1 candidate update (2026-10-20): format fixtures and end-to-end tests for EPUB, PDF, TXT and Markdown; EPUB whole-book page counts; the reader menu blanks the band under its title strip, so no half-cut line shows (§7.7); `folio render --formats`; soft sleep and keep-awake, as the power button is broken (§7.9); CI workflow under `.github/workflows/`. Touch confirmed as zforce2 on the device. Cable wake is no longer relied on. |
| v10 | v2 UI (2026-12-21): the v2 prototype `docs/design/prototype/folio-v2.html` is adopted, with the owner decisions in §7.7 (GC16 everywhere, toasts until the next tap, FAT-safe keyboard). Repo reorganised: docs under `docs/design`, `docs/device` and `docs/sessions`; launchers under `launchers/`. Keep-awake now has a read-back, a launcher guardian loop and a launcher gate (§7.9). SSH is unavailable on the device, so the procedures use scriptlets and USB copy (RUNBOOK). |

"Folio" is a working name.

---

## 1. Goal

Build an owner-controlled e-reader. Amazon's Linux kernel and drivers stay. Everything the user sees is replaced by the owner's own Rust software. Amazon userspace is disabled in v1, not deleted. Removing it is a v1.1 task.

The end state is "pure vanilla": no Amazon account, no Amazon books, no Amazon store.

**v1 must:**

- Read EPUB, PDF, Markdown (`.md`) and plain text (`.txt`) files in English. (PDF joined v1 by owner decision, 2026-10-12.)
- Receive files over Wi-Fi from an iPhone (upload page).
- Soft sleep via a corner tap or idle time. The power button is broken, so it does not start sleep. Any tap wakes. The charger cable is not relied on (AGENTS.md).

**Non-goals for v1:**

- Hindi and Marathi (v1.1; see §14).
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
| Corner-tap sleep works | Tap the top-left corner on any screen; the sleep frame shows. Soft sleep only: the device never suspends |
| Wake without the button | Plugging in the charger cable wakes the device (verify; see Section 10) |
| Boot into Folio | Folio starts from the library scriptlet (S3). At boot after about a week of use (S4), Folio starts in place of the Amazon UI |
| Remove a book | Long-press a book in Library, confirm; file and position are gone |
| Exit to Kindle | "Exit to Kindle" in the Library bar returns to the Amazon UI (S3 and S4) |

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
| Wi-Fi | Use the network already saved on the Kindle. Folio turns Wi-Fi on only while the Upload screen is open, and off on close and before sleep (§7.9). wifid reconnects by itself (test in S3). If that fails, Folio sets the network via lipc from `[wifi]` in `config.toml`. | No on-screen keyboard is needed in v1. Wi-Fi is off while reading. Own Wi-Fi code is v1.1. |
| Airplane mode | On from S0. Turned off at the end of S1, after `renameotabin` is in place. Folio then turns Wi-Fi on and off through wifid (lipc). Own Wi-Fi code is v1.1. | OTA is blocked by the renamed binaries, not by the radio being off. |
| Navigation | Centre tap in Reader shows a top bar (Library, Upload, Sleep). Library has its own bar (Upload, Exit to Kindle). §7.7. | Owner choice. One rule for every screen. |
| Delete | Long-press a book in Library, then confirm. Deletes the file (or folder) and its position. | Owner choice. |
| Upload name clash | Keep both. The new file gets " (2)", " (3)" and so on. | Owner choice. Nothing is overwritten. |
| Sleep screen | Folio draws a sleep frame: "Sleeping" and "Tap anywhere to wake". Folio then waits. It does not suspend. | The power button is broken and a suspended device can only be woken by a drained battery and the charger (AGENTS.md). Soft sleep keeps the device reachable by touch. |
| Exit | "Exit to Kindle" in the Library bar. Amazon UI is started again on exit and after a crash loop. | Owner choice. Never leave a blank screen. |
| lipc access | Folio runs the device's `lipc-get-prop`, `lipc-set-prop` and `lipc-send-event` tools as child processes (exact ones per call: verify in M2). It does not link Amazon's lipc library. | No Amazon code is linked, so no licence question. Calls are rare. |
| Config | `config.toml` edited over USB from the Mac. There is no menu screen. | No on-screen keyboard or settings UI is needed in v1. |
| Owner profile | Comfortable with Rust. Has a Mac and a micro-USB cable. | These are the tools the plan assumes. |
| Languages | English only in v1. Hindi and Marathi in v1.1 (§14). | Owner choice; cuts the Devanagari text pipeline from v1. |
| Text engine | swash for Latin shaping (kerning, ligatures) and rasterization. No rustybuzz, cosmic-text or fontdue in v1. | One engine for v1. The Devanagari design (rustybuzz) is kept in §14. |
| Fonts | Noto Serif Regular, Italic and Bold (body); Noto Sans Regular (UI). All OFL-1.1. Static instances, not variable fonts. Literata dropped. | One design family gives even text colour; static instances keep the rasterizer simple. |
| Hyphenation and justification | None in v1. Ragged-right; lines break at spaces and hyphens. | Keeps layout small. Both are v1.1 (§14). |
| Refresh | Full GC16 refresh on every page turn and screen change. Partial refresh in v1.1. | No ghosting; only one waveform mode is needed. Cost: slower and flashier (§10). |
| Sleep | Soft sleep (§7.9): the top-left corner tap, the power button, or `[power] sleep_after_minutes` (default 10) of no input. Any tap wakes. Folio never suspends the device. | The power button is broken. Only the charger wakes a suspended device, so Folio must never suspend it. |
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
| Touch | Infrared. zforce2 (`/dev/input/event0`, Type B multitouch, 16-byte events). | Read on the device 2026-10-11 (docs/device/FACTS.md). Calibration is still to check (RUNBOOK, "Still open after this session"). |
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

Status 2026-10-11: the first five rows and the upstart version are answered (docs/device/FACTS.md).
They were read on the device by scriptlet, and checked against Amazon's GPL kernel for 5.16.2.1.1.
The update struct is the Lab126 pre-Zelda layout (72 bytes). Upstart is 0.6.6.
The powerd and wifid rows have candidate properties, still to test.

| Unknown | How to check | Needed by |
|---------|--------------|-----------|
| Framebuffer bit depth | Read the framebuffer info on the device (verify tool) | Before M1 (read over SSH after S1) |
| Waveform IDs | Read the mxcfb and EPDC headers on the device; never copy from one source alone | Before M1 (read over SSH after S1) |
| mxcfb ioctl numbers and `mxcfb_update_data` layout for this kernel (verify) | Read the headers on the device; write the numbers and layout in Rust (§13) | Before M1 |
| Touch device node | `cat /proc/bus/input/devices`; find the `eventN` for touch | M2 |
| Binary ABI | `readelf -A` on a device binary; expect soft-float | M1 |
| Serial UART levels and pads | Multimeter and UART adapter; 1.8 V logic (verify) | Before S2 |
| Wake sources | Test charger plug, RTC alarm and the USB cable (verify) | M2 (recheck in S3) |
| Keep powerd from suspending the device | `preventScreenSaver` set to 1 (KOReader/KUAL convention). Check the device stays awake for an hour with the stock UI idle (RUNBOOK acceptance) | Acceptance test (RUNBOOK) |
| Power button and powerd events | Broken button (known). Optional `lipc-wait-event` log and read-only probe (`folio-power-probe.sh`) | Diagnostics only |
| Long-press on IR touch | Log down/up times and movement; tune 800 ms / 20 px | M2 |
| wifid reconnects to saved network without the framework UI | Stop the framework UI; check whether wifid reconnects on its own (verify) | S3 |
| wifid on/off by lipc | Resolved 2026-10-12: `com.lab126.wifid enable` (rw Int, 1 on, 0 off). See docs/device/FACTS.md | M5 (done) |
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
- Target: `armv7-unknown-linux-musleabi` (soft-float, static). Not `musleabihf`.
- Build tool: plain `cargo build`, linked by `rust-lld` (`.cargo/config.toml`).
  `cargo-zigbuild` was tried and fails to link (zig 0.17 musl, RUNBOOK Step 4.3).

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
| `folio-hal` | Hardware access. The only crate that touches the device. Display: mmap `/dev/fb0`, own clean-room mxcfb module (`MXCFB_SEND_UPDATE` GC16 full; `MXCFB_WAIT_FOR_UPDATE_COMPLETE` with non-zero marker). Converts the 8-bit gray page to the real framebuffer format. Input: evdev taps and long-presses as raw points; zones are decided in `folio-app` (§7.7). Power: powerd via lipc. Network: wifid via lipc. lipc is reached by running `lipc-get-prop`, `lipc-set-prop` and `lipc-send-event` (§2). Uses `libc` only. |
| `folio-doc` | Document model (blocks: heading, paragraph, list, quote, code, simple table, image, rule; inline: styled text runs, links). Also the `.txt` parser: UTF-8; blank line = paragraph. Depends on nothing. |
| `folio-parse` | EPUB: zip, `container.xml`, OPF spine, XHTML with quick-xml. Honours bold, italic and `display:none`. Built-in stylesheet for headings, lists, quotes, code and images. DRM'd or encrypted EPUB is rejected with a message. Spine next/prev; no TOC. Markdown: pulldown-cmark basics; front matter stripped; tables shown as plain rows; images resolved inside an uploaded `.zip` folder. |
| `folio-layout` | swash shaping and rasterization. Noto Serif Regular/Italic/Bold and Noto Sans Regular. Breaks on spaces and hyphens; ragged-right (no justification, no hyphenation). Lazy per-chapter pagination from the stored anchor (no pagination cache). Images scaled and quantized to 16 grays (no dithering). |
| `folio-app` | Screens (§7.7): Library, Reader, Upload, plus the sleep frame and confirm dialog. Upload server with tiny_http (sync; accepts `.epub`, `.md`, `.txt`, `.zip`; size limit 50 MB; no delete or download over HTTP; runs only while the Upload screen is open). Storage and positions (§7.8). Reads `config.toml`. Wires everything together. |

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
size = 26
margins = 12                # pixels; an old `margins = 40` without margins_v2 is read as 12 and rewritten

[display]
orientation = "portrait"    # or "landscape"; set by the Library's rotate button

# [debug]
# open = "books/sample.epub"   # M3–M4 only

# [touch]
# keys decided in M2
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
- Fonts are embedded in the binary with `include_bytes!`. Four static files are small; this avoids a font path on the device. They count toward the memory budget (§7.9).
- Ship OFL.txt with the binary.
- v1 has no monospace font. Code blocks use the fonts above (verify on device in M3). Noto Sans Mono is v1.1 (§14).

### 7.7 Screens and interaction

Screen is 600x800 px in portrait. All sizes below are in pixels. Every screen change is a full GC16 refresh.

**Landscape.** The rotate button on the Library's top bar (left of Wi-Fi Upload) switches the whole UI between portrait and landscape; its icon shows the shape it switches to. Landscape is the device turned clockwise, USB port on the left: the screen is 800 wide and 600 tall. The app draws every screen into a canvas of the logical size and turns the frame in software before the panel update (`folio-hal` `rotation.rs`); the framebuffer's own rotation is never changed. Touches are turned back in one place (`App::on_gesture`). The choice is saved as `[display] orientation` and restored at start. In landscape the same layout is stretched or moved (`zones::Geom`): the Library is compact (64 px top bar, 56 px action row, 82 px rows, a 64x100 sleep corner) and shows 5 rows a page, dialogs sit centred clear of the sleep corner, the keyboard has 80 px keys and 70 px rows, and EPUB, TXT and Markdown are laid out again at 800x600 with the position kept by text offset (EPUB page counts are cached per orientation). A PDF fills the width, rendered 1:1 at 800 px from its trimmed content box: a forward tap scrolls down one screen less a 48 px overlap, and at the page's bottom turns to the next page at its top; a back tap scrolls up, and at the top goes to the previous page at its bottom. Portrait PDF is unchanged. Turning the panel is a full GC16 refresh like any screen change.

**Touch rules (checked in this order):**

| Order | Zone | Action |
|-------|------|--------|
| 1 | Sleep corner: top-left box, 100x100 | Sleep (§7.9). Works on every screen. No button is placed in this box; a small sleep mark may be drawn. Top-left, so it is away from next page (right third), the most-used tap. |
| 2 | Bar or dialog, if shown | Press the button under the finger. A tap outside the bar hides it. A tap outside a dialog cancels it. |
| 3 | Screen-specific zones | See each screen below. |

- **Long-press:** finger down for 800 ms or more without moving more than 20 px (verify on IR touch in M2).
- **Buttons:** at least 80 px tall, text labels in Noto Sans, no icons only.
- Taps are acted on at finger-up, so a long-press never also counts as a tap.

**Library (file manager)**

The library lists one folder at a time. Folders are real subdirectories of `books/`, up to 3 levels deep (`Home › A › B › C`).

- Top bar: moon (sleep corner), path, rotate (portrait or landscape), Wi-Fi Upload icon, Exit to Kindle.
- Action row: [‹ Back] [+ Folder] [Move] [Delete]. Back is disabled at Home. Move and Delete are disabled when nothing is selected. A disabled button keeps its place and is drawn with a dashed border.
- 5 rows of 100 px (5 rows of 82 px in landscape). Each has a select box (tap to select). Tapping a folder opens it; tapping a book opens it at its saved position. Long-press a row to select it. One item can be selected at a time, and a selected row is shown inverted.
- Folders come first, then books, each A to Z.
- Meta line: "EPUB · 1.8 MB · 42%" (or "Not started"), and "Folder · 3 items".
- Bottom nav: [‹ Prev] page label [Next ›]. A message (for example "Moved X to Fiction") replaces the page label until the next tap.

**Modals** (centred card, 4 px border; a tap outside cancels):

- *Delete*: "Delete “Moby Dick”?" or "Delete folder “Fiction” and its 3 books?". [Cancel] [Delete].
- *Move to*: Home and every folder except the current one, the item itself and its subfolders. Destinations that would go past 3 levels are hidden. Tap a row to move. Paged when there are more than 5.
- *New folder*: a name field and an on-screen keyboard (letters on one page, digits and `- _ ( ) .` on the 123 page). Names may use letters, digits, spaces and `. - _ ( )`. `/ \ :` and leading dots are refused. A clash gets " 2", " 3" and so on. Letters are lowercase; the first letter of an empty name is a capital (v2, see below).

Moving a folder is refused if it would go into itself or below itself, or past the 3-level limit. Moving or deleting a book also moves or drops its reading position (positions are keyed by path, §7.8).

**Reader**

- Tap zones with the menu hidden: left third previous page, right third next page, centre third shows the menu. The top-left sleep corner has no moon drawn over the text.
- Footer (menu hidden): title in grey on the left, "12 / 240" on the right, and a 2 px progress bar at y 756.
- Margins: 40 px left and right, 48 px top, 64 px bottom.
- Menu (centre tap): top bar [Moon][‹ Library][Wi-Fi][Aa-][Aa+]. For PDF the last two are [Zoom-][Zoom+]. Then a title strip with "Size 4/8" or "Zoom 150%", and a bottom panel with "Page 12 of 240 · 5%" and [‹ Prev chapter] [Next chapter ›] (EPUB), or [Prev page] [Next page] (PDF). A tap outside the bars hides the menu.
- Font size: steps of 18, 20, 23, 26, 30, 34, 40 and 48 px, default 26. A step re-lays out the chapter at the same position and saves `[reader] size` to `config.toml`.
- PDF zoom: 100, 125, 150, 200 and 300%, done on the raster page. Above 100% the bottom panel starts at y 480 and a 3x3 pan pad (90 px cells) sits below the progress line. Each cell pans by a third of the view, clamped to the page edges. The centre cell is Fit.

**Upload**

- Top bar: moon, "Wi-Fi Upload", [Done].
- Ready: QR code (300 px), two numbered steps, the URL in a dashed box, "Received this session: N books", and the last three names.
- Turning on: Wi-Fi icon. No Wi-Fi: "No Wi-Fi connection" with [Retry]. Error: the message with [Retry].
- The phone page (GET /) has a Folder picker (Home plus every folder). POST /upload saves into the chosen folder. A folder that has gone is refused with a message.

**Sleep frame**

- White, "Sleeping", a moon, and "Tap anywhere to wake". The book title is not shown (v1 sleep frame). This copy is the same in `ui.rs` (`draw_sleep`).

**End of book**

- "The End", the book title, and [‹ Library].

**Errors shown to the user**

| Case | Where | Text (short) |
|------|-------|--------------|
| DRM or encrypted EPUB | Upload reply; Library message line if copied over USB | "Can't open: this book has DRM." |
| Parse failure | Upload reply or Library message line | "Can't open <name>: file is damaged." |
| Wrong file type | Upload reply | "Only .epub, .md, .txt and .zip." |
| Bad zip | Upload reply | "Zip must hold exactly one .md file" / "Zip too large or unsafe paths" |
| Too large / storage full | Upload reply | "File too large" or "Storage full" |

Only encrypted content documents count as DRM. Font obfuscation entries in `META-INF/encryption.xml` are ignored.

**v2 changes (2026-12-21):** the v2 prototype `docs/design/prototype/folio-v2.html` is adopted. The spec here and `zones.rs` stay the pixel source of truth.

- **Keyboard:** Letters are lowercase; the first letter of an empty name is a capital (a deliberate difference from the v2 prototype). The symbol page offers FAT-safe symbols only.
- **Toasts:** `Created “X”`, `Moved to <folder>`, `Deleted “X”`, and "Folders nest 3 levels deep at most" when a new folder would pass the limit. A move never shows this toast: destinations that would pass the limit are hidden from the Move list. A folder or move name clash gets the " 2" suffix (then " 3" and so on).
- **Upload:** Done returns to where you came from (Library or reader). The Library rescans on each upload and shows `Uploaded X`.
- **PDF:** a page turn resets pan. A zoom keeps pan proportional.
- **Reader footer:** the chapter title on the left.
- **Owner decisions:** full GC16 refresh everywhere (partial refresh is deferred to v1.1). Toasts stay until the next tap (no timers).

### 7.8 Storage and data

**Layout:**

```
 /mnt/us/folio/
   config.toml
   SAFE              (optional; safe mode, §6.2)
   log.txt           (rotated to log.old.txt at 256 KB, on start)
   books/            uploaded files; a .zip becomes books/<name>/
   state/library.json   positions and order
   tmp/              upload in progress; emptied at start
```

- `tmp/` and `books/` are on the same filesystem, so a finished upload is a rename.
- Books copied into `books/` over USB also show up. Folio scans `books/` at start and when Library opens. A book found by scan with no entry gets `added` = current `seq`. On scan, entries whose file is missing are dropped.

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
- Saved on every page turn, before sleep and on exit. Always written to a temp file, then renamed.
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
- Refuse if less than 100 MB would be free afterwards.
- File names: keep letters, digits, spaces, `.-_()`; replace the rest with `_`.
- `.zip` rules: exactly one `.md` file (at the root or in one top folder). No absolute paths or `..`. At most 500 entries and 100 MB unpacked. Extracted to `tmp/` first, then renamed to `books/<name>/`. Missing images show their alt text.
- On an iPhone, make the zip in the Files app (long-press folder, Compress).

**Delete:** removes the file or folder and its `library.json` entry. Then the message line shows "Removed <title>".

### 7.9 Runtime rules

**Wi-Fi:** off while reading. Opening Upload turns it on through wifid (lipc; exact property, verify in M5). Leaving Upload, sleeping or exiting turns it off. On start, Folio turns Wi-Fi off if wifid has reconnected.

**Sleep (soft sleep). Triggers: the top-left corner tap, a power press (while awake), the Upload screen's Sleep, and idle time.**

Root cause that set this design (RUNBOOK, 2026-10-20): the power button is broken, so the only wake source is the charger. A real suspend (powerd) on this device could not be undone by Folio.

1. Save position and library.
2. Stop the upload server and turn Wi-Fi off.
3. Draw the sleep frame ("Sleeping", "Tap anywhere to wake") with a full refresh.
4. Wait for input with no redraws. The input wait is bounded to 2 s, so a USB plug-in is seen, and a tap ends it at once. Between waits, powerd events and the resume check run.

Folio never calls powerd suspend or writes `/sys/power/state`. `KindlePower::suspend` stays in the HAL unused, with its event name `None`. Wiring it up is forbidden while the button is broken (AGENTS.md).

Waking: any tap, or a power press while asleep, redraws the screen that was up with a full GC16 refresh. A power press while awake soft-sleeps. It never exits.

Idle: with `[power] sleep_after_minutes` (default 10, 0 = never), Folio soft-sleeps after that many minutes with no touch and no upload activity.

**Keep awake (`preventScreenSaver`):** Folio sets powerd `preventScreenSaver` to 1 at start (`[power] keep_awake`, default true) and never sets it to 0. Every 60 s, and while soft-asleep, it re-asserts the value, reads it back and logs the result. If it cannot confirm the value (at start, or at any later check: the 60 s re-assert, a powerd event or a config reload), it shows the toast "Keep-awake not confirmed. Tap Exit.". If it is still not confirmed twice in a row (about 2 minutes), Folio exits to the stock UI. Every lipc call times out after 5 s. On the Library it appears at once; on another screen, while soft-asleep or while the Mac has the drive it waits and appears the next time the Library is shown, with no redraw while asleep. When the read-back confirms again the pending toast is dropped and a Library message that is still that toast is cleared. The launchers (`launchers/scriptlets/folio-launcher.sh`, `launchers/kual/folio/run.sh`) set it to 1 and read it back before they stop the stock UI: if the read-back is not 1, they do not stop it. While Folio runs, a guardian loop in the launcher re-sets it to 1 every 30 s. Before `start lab126_gui` they set it again, ignoring failure, so the stock UI does not auto-sleep either. If `lab126_gui` is already running when Folio exits, the restore counts as success. If `stop lab126_gui` fails, Folio is not started. After the stock UI returns, the launcher sets it to 1 again at +10, +30, +60 and +120 s. The value 1 is a convention from common Kindle tooling and is unverified on this device (RUNBOOK acceptance test).

**Low battery:** the launcher refuses to start Folio below 20% battery, with `Folio NOT started: battery N% (charge to 50% first)`, and does not touch the stock UI. In Folio, a toast `Battery low: N%. Charge soon.` shows once per 5% step at 15% or below. After two readings in a row at 8% or below, Folio exits to the stock UI by itself.

**UI restore:** every exit first draws "Returning to Kindle…". The launcher retries starting the stock UI for about 2½ minutes, then reboots the Kindle; wait up to 4 minutes for the stock home screen (a reboot takes about a minute). The stock UI comes back after the reboot, which is not a suspend. If `eips` exists, the launcher draws `UI RESTORE FAILED - see RUNBOOK 7.5` on the screen. The outcome is written to `log.txt`, so the on-screen text is not relied on for the pass check. Recovery is RUNBOOK §7.5.

**Resume detection:** on every awake tick, Folio compares `CLOCK_BOOTTIME` with `CLOCK_MONOTONIC`. If boottime pulled ahead by more than 5 s, the device was suspended by something else: Folio logs it and redraws the current screen (or the sleep frame) with a full refresh.

**powerd events (diagnostics only):** if `lipc-wait-event` is on PATH, Folio runs it for `goingToScreenSaver`, `outOfScreenSaver`, `resuming`, `charging` and `notCharging` (names and flags unverified) and logs every line. On `goingToScreenSaver` it logs a warning, re-asserts `preventScreenSaver` 1 and calls `wake_up` (`wakeUp` on powerd, seen as a write property on 2026-10-11, value unverified). It never exits or sleeps. A missing tool only logs.

**Evdev power key:** the `KEY_POWER` decode stays, but the press only soft-sleeps or wakes. The probe scriptlet reports which input nodes advertise the key. Folio does not poll other nodes.

**Stop signals and exit:** SIGHUP, SIGINT and SIGTERM set a stop flag. The loop checks it and returns, and so does every other exit: the Exit button, an input or display error, and a caught panic. All of them run `App::shutdown`: save position and library, Wi-Fi off, upload stopped. A `kill -9` cannot be caught. The launcher then restores the stock UI, and `preventScreenSaver` stays 1, so the stock UI still does not suspend.

**USB drive mode (implemented 2026-10-21, host-tested; device behaviour (verify)):** `folio-hal::usb` reads the gadget state from the sysfs node in `device_facts::USB_STATE_PATH` (candidate `/sys/devices/virtual/android_usb/android0/state`). `CONFIGURED` means the Mac has the drive. `CONNECTED` and `DISCONNECTED` mean it does not. Any other text, or an unreadable node, is unknown: Folio keeps the state it had and logs the first unknown read once. `USB_STATE_PATH` stays `None` until the node is read on the Kindle (`folio-usb-probe.sh` reads it; docs/device/FACTS.md). Until then every read fails with `Unverified`, so the feature is inert and USB is never seen as connected. The app polls the state on every tick. While awake that is every 500 ms. While asleep the input wait is bounded to 2 s, so a plug-in is seen within about 2 s, and a tap still ends the wait at once. The state never triggers a redraw by itself.

- **Connect (`CONFIGURED`):** a soft sleep wakes. Folio drops the open book, stops the Upload server and turns Wi-Fi off. It shows "USB connected. Eject on the Mac to continue.". Taps only redraw that screen. The power press, the corner tap and idle time do not sleep the device.
- **Uploads stop on connect.** A request in flight checks the stop flag before each write, create and rename. That covers the body stream, the temp file and zip extraction into `tmp/`, which checks per entry, per directory and per write. A stopped request writes and deletes nothing more, and nothing reaches `books/`. Any temp files it left are cleared on eject.
- Nothing else is written to `/mnt/us` (`library.json`, positions, config, `log.txt`, `tmp/`): every write checks `writes_allowed`. Log lines are held in memory (the last 200) and written on eject. A panic while exported goes to stderr only.
- **Eject:** Folio recreates `tmp/` if needed, writes the held log lines, re-reads `config.toml` (the font size and margins apply, keep-awake is re-asserted), rescans `books/` and saves `library.json`, resets the idle timer and returns to the Library with "USB ejected. Library updated.". The Upload server stays off after eject until Upload is reopened, as elsewhere.
- **Start while the Mac has the drive:** the same screen. Folder setup and log rotation wait for eject.
- **Not covered (verify):** what volumd does to `/mnt/us` while exported; whether the Mac's copies are visible to Folio before eject. Held log lines are not flushed on shutdown, so they are lost if the process exits (stop signal or kill) while the drive is exported.

**Exit and crashes:**

- "Exit to Kindle": draws "Returning to Kindle…", then saves, turns Wi-Fi off and exits with code 0. The low-battery and keep-awake exits (above) draw the same frame first.
- S3: the scriptlet launcher (`launchers/scriptlets/folio-launcher.sh`) runs `start lab126_gui` when Folio exits for any reason.
- S4: `folio.conf` uses `normal exit 0` so a clean exit is not respawned. Its `post-stop` runs `start lab126_gui` on a clean exit or once the respawn limit is hit (verify upstart stanzas).
- A panic hook writes the message to `log.txt` and exits non-zero.

**Config:** read at start and after USB eject. A missing key uses the built-in default. A broken file uses all defaults and logs the error. `size` is in pixels, the saved reader step (18 to 48, default 26). Aa buttons write it back; comments in the file are not kept when it is rewritten. `[touch]` holds calibration from M2 (keys decided in M2). `[power]` holds `keep_awake` (default true) and `sleep_after_minutes` (default 10, 0 = never); see the keep-awake and soft-sleep rules above. `[display] orientation` is `"portrait"` (default) or `"landscape"`; the rotate button writes it back. The sleep and exit frames are drawn in the current orientation.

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

Step-by-step commands for S0, S1, S2, Mac setup and M1: see `docs/device/RUNBOOK.md`.

| Step | Where | How |
|------|-------|-----|
| Layout tests | Mac | Headless render to PNG. About 5 golden fixtures: .txt, Markdown with an image, Markdown table, EPUB chapter, long paragraph. Unit tests for line breaking and anchors. |
| Licence check | Mac and CI | `cargo-deny` in CI (Section 13). |
| Cross-compile | Mac | `cargo build --target armv7-unknown-linux-musleabi --release` |
| ABI check | Device | `readelf -A` on device binaries before first run (verify) |
| Deploy | Mac to device | Copy to `/mnt/us/folio/` over USB, then tap **Folio install**. SSH is not available on this device (RUNBOOK Step 2.5) |
| Run | Device | From a scriptlet during S3; at boot after S4 |
| Debug open | Device | M3 and M4 come before the Library (M5). A `[debug] open = "books/x.epub"` key opens that file directly. The code path is removed after M5. |
| Logs | Device | `/mnt/us/folio/log.txt` |

There is no desktop window simulator in v1. The UI is checked on the device.

### 8.1 Test matrix

| Test | Mac | Device |
|------|-----|--------|
| Layout of known EPUB, Markdown and text pages | Golden PNG compare (headless) | Spot check on screen |
| Line breaking and anchors | Unit tests | Covered by Mac tests |
| Page turn by tap zones | Unit tests on synthetic touch events (verify) | Touch (M2) |
| Soft sleep, tap wake, power-press sleep, idle sleep, resume redraw | Unit tests with `MockPower` and a fake clock. `MockPower.suspend_count` must stay 0 | Device acceptance checklist in RUNBOOK (five cycles each, plus the stock UI and kill -9 checks) |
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

v1.1 work is listed in Section 14.

---

## 10. Risks

| Risk | Impact | Mitigation |
|------|--------|------------|
| EPUB CSS breadth | Some books look wrong | Support a CSS subset. Use fallback styles. |
| IR touch quirks | Taps land in the wrong place | Calibrate. Test on the device early, in M2. |
| Wrong waveform IDs | Kernel panic or ghosting | Read IDs from kernel headers. Never use update marker 0. |
| Full refresh each page feels slow or flashy | Reading comfort | Accept for v1. Partial refresh in v1.1. |
| Device suspends and only the charger can wake it | Device is stuck until the battery drains (power button broken) | Folio never suspends (§7.9, AGENTS.md). `preventScreenSaver` 1 at start, on exit and in the launchers. Soft sleep with tap wake. The acceptance test in RUNBOOK must pass before the device is trusted. |
| `preventScreenSaver` values are wrong on this firmware | Device still auto-suspends | Acceptance test: stock UI idle past its timeout must not suspend. If it does, change the one const in `device_facts.rs`. |
| Zip bomb or bad paths in upload | Fills eMMC or writes outside `books/` | Entry and unpacked-size caps, path checks, extract to `tmp/` first (§7.8). |
| USB drive mode while Folio runs | Corrupt `library.json` or log | Stop writes while the Mac has `/mnt/us`; atomic renames (§7.9). |
| Long-press on IR touch | Accidental delete | Confirm dialog with far-apart buttons; tune the 800 ms threshold in M2. |
| Upload left open | Wi-Fi on and server reachable | Server and Wi-Fi stop when the Upload screen closes or the device sleeps. |
| Boot loop | Device will not start Folio | Safe-mode file, `respawn limit`, SSH access. |
| Brick | Device unusable | S2 images on the Mac. Tested USB recovery path. |
| Wipe during jailbreak | Amazon data lost. LanguageBreak wipes the device; scope of wipe (verify). | Owner accepts losing Amazon data, which is not kept. USB drive copied to the Mac before S1 (§5 S0, §11 row 20). Full eMMC image only after the jailbreak (S2). |
| Soft-float mismatch | Binary will not run | Static musl soft-float build. Check with `readelf`. |
| Closed third-party binaries in the recovery bundle | Security or trust risk. Flagged by Windows Defender. | Prefer open `uuu` and `fastboot` on the Mac (verify). |
| Open upload page (no PIN) | Anyone on the same Wi-Fi can upload files | Server runs only while the Upload screen is open; accepts only .epub, .md, .txt, .zip; size limit 50 MB; no delete or download endpoints; Wi-Fi off otherwise. |
| Licence contamination | A GPL/AGPL dependency would force Folio off MIT | cargo-deny in CI; no FBInk, crengine, MuPDF; KOReader and Plato used as reading references only, never copied. |
| Font size on 512 MB RAM | Multiple fonts loaded | Four static fonts embedded (about 2 MB); memory budget in §7.9. |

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
| 11 | Does v1 boot into Folio? | Yes, through one upstart job, enabled after about a week of running Folio from the scriptlet. |
| 12 | Refresh strategy | Full GC16 refresh on every page turn. Partial refresh in v1.1. |
| 13 | Sleep gesture | Fixed corner tap (top-left) on any screen. Any tap wakes (soft sleep). Cable wake is not relied on (AGENTS.md). |
| 14 | Navigation between screens | Centre tap in Reader shows a top bar; Library has its own bar (§7.7). |
| 15 | Airplane mode vs Upload | Folio turns Wi-Fi on only while Upload is open (verify). OTA stays blocked by `renameotabin`. |
| 16 | Removing books | Long-press in Library, then confirm. |
| 17 | Upload name clash | Keep both; the new one gets " (2)". |
| 18 | Sleep screen | Sleep frame: "Sleeping" and "Tap anywhere to wake" (§7.7). |
| 19 | Leaving Folio | "Exit to Kindle" in the Library bar; Amazon UI also returns after a crash loop. |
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
| Keep position across rename and re-upload | v1 keys positions by path (§7.8). Needs a content key (for example hash of the first 1 MB plus size) and a "replace" choice on name clash. Hashing is slow on this CPU. |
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
| Own Wi-Fi (wpa_supplicant and udhcpc) | Replaces `wifid` (S5). v1 uses the saved network through `wifid`. Wi-Fi chip still unknown (verify). |
| Own power code | Replaces `powerd` (S5). v1 uses `powerd` through lipc, for `preventScreenSaver` only. |
| Own suspend without `powerd` | Not planned. Suspend stays out of Folio while the power button is broken (AGENTS.md). Revisit only after a working wake button or a tested wake path exists. |
| Strip Amazon files (S6) | Deletes files. Only after the replacements are proven and S2 backups are checked. |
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
