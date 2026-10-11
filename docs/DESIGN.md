# Folio: Own Software on a Kindle 8th Gen — Design Doc

**Status:** Draft v5
**Date:** 2026-10-11

**Revision history:**

| Version | Summary |
|---------|---------|
| v1 | KOReader plan written for the wrong model (7th gen). |
| v2 | KOReader plan corrected for the 8th gen. Archived at `docs/archive/DESIGN-v2-koreader.md`. |
| v3 | Replaces Amazon's software with an owner-built Rust stack. Amazon's kernel and drivers stay. |
| v4 | Owner answered §11 questions; MIT licensing constraints added; Dropbox moved to v1.1. |
| v5 | Languages set (English, Hindi, Marathi); Devanagari text pipeline; .txt support added. |

"Folio" is a working name.

---

## 1. Goal

Build an owner-controlled e-reader. Amazon's Linux kernel and drivers stay. Everything the user sees is replaced by the owner's own Rust software, and over time all Amazon userspace is removed.

The end state is "pure vanilla": no Amazon account, no Amazon books, no Amazon store.

**v1 must:**

- Read EPUB, Markdown (`.md`) and plain text (`.txt`) files in English, Hindi and Marathi.
- Receive files over Wi-Fi from an iPhone.
- Sleep and wake without the power button, which is broken.

**Non-goals for v1:**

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

### 1.1 Success criteria for v1

| Criterion | How it is checked |
|-----------|-------------------|
| EPUB opens and reads with page turns | Open a sample EPUB on the device; turn pages to the end |
| Markdown with images opens | Upload a `.md` folder with an `images/` subfolder; images show in the reader |
| Files arrive from iPhone | Upload from iPhone Safari to the on-device page; file appears in the library |
| Sleep gesture works | Gesture puts the device to sleep |
| Wake without the button | Plugging in the charger wakes the device (verify; see Section 10) |
| Device runs without Amazon UI | Folio starts from KUAL (S3) and at boot (S4) |

---

## 2. Decisions

| Topic | Decision | Why |
|-------|----------|-----|
| Depth of change | Own Rust app running on Amazon's Linux kernel. Not mainline Linux, not bare metal. | No upstream Linux driver exists for the i.MX6SL e-ink controller (EPDC). The only work is an unmerged 2022 RFC by Andreas Kemnade. Wi-Fi, PMIC and touch are also unknown on mainline. |
| Bootstrap | One-time jailbreak. WinterBreak first; LanguageBreak as fallback. | WinterBreak keeps files. LanguageBreak wipes the device. |
| Firmware | 5.16.2.1.1 | This is the firmware the bootstrap targets. |
| Amazon removal | Staged strip: disable, then replace, then delete. | Limits the blast radius of each change. Each stage has a rollback. |
| Safety | Full eMMC backup and a tested USB recovery path before anything is deleted. | A bad change must be reversible. |
| File receive | On-device upload page in v1, no PIN (open on the home Wi-Fi). Dropbox pull moves to v1.1, built only after v1 is stable on the device. | Owner choice; simplest path first. |
| Library UI | Text list in v1 (title, author, progress %, sorted by last opened). Cover grid later. | Owner choice; less e-ink refresh and no cover extraction needed. |
| Highlights and notes | Not in v1. v1.1 candidate. | The v1 goal is reading. The position model (spine index + block + char offset) is already a stable anchor, so highlights can be added later without a format change. |
| Name | "Folio" (confirmed). | Owner confirmed. |
| License | MIT for Folio's own code (owner choice). See §13. | Owner choice. |
| Renderer | Own pure-Rust EPUB and Markdown engine. Supports a common CSS subset only. | Layout and e-ink output stay under Folio's control. |
| Wi-Fi setup | Config file edited over USB from the Mac. | No on-screen keyboard is needed in v1. |
| Owner profile | Comfortable with Rust. Has a Mac and a micro-USB cable. | These are the tools the plan assumes. |
| Languages | English, Hindi, Marathi (Devanagari) | Owner choice. |
| Text shaping | Folio's own shaping layer on rustybuzz (MIT, HarfBuzz port with the Indic shaper). Not cosmic-text. | cosmic-text's Attrs has no language field, so Marathi-specific glyph forms (locl: ल, श, eyelash ra) can't be selected; rustybuzz exposes UnicodeBuffer::set_language. |
| Fonts | Noto Serif + Noto Serif Devanagari (body), Noto Sans + Noto Sans Devanagari (UI), Noto Sans Mono (code). All OFL-1.1. Static Regular/Bold/Italic instances, not variable fonts. Literata dropped. | One design family across scripts gives even text colour; static instances keep the rasterizer simple. |
| Hyphenation | English only (en-us). None for Hindi/Marathi. | Hindi/Marathi are usually set without hyphenation (verify); hi/mr pattern licences unverified. |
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

These are unknowns. Each one has a check and a milestone where it is needed.

| Unknown | How to check | Needed by |
|---------|--------------|-----------|
| Framebuffer bit depth | Read the framebuffer info on the device (verify tool) | M1 |
| Waveform IDs | Read the mxcfb and EPDC headers on the device; never copy from one source alone | M1 |
| Touch device node | `cat /proc/bus/input/devices`; find the `eventN` for touch | M2 |
| Wi-Fi chip | Kernel log and loaded modules (verify) | S5 |
| Binary ABI | `readelf -A` on a device binary; expect soft-float | M1 |
| Serial UART levels and pads | Multimeter and UART adapter; 1.8 V logic (verify) | Before S2 |
| Wake sources | Test charger plug, RTC alarm and the USB cable (verify) | S3 |
| `echo mem > /sys/power/state` | Test with `powerd` still running (verify) | S5 |

---

## 4. Amazon software map

What stays, what goes. Columns map to the stages in Section 5.

| Component | Role | Disable (S3–S4) | Replace (S5) | Delete (S6) |
|-----------|------|---------|---------|---------|
| Linux kernel and modules (EPDC, Wi-Fi, touch, PMIC) | Hardware support | Keep | Keep | Keep |
| Bootloader (u-boot), diagnostics partition and kernel | Boot and recovery | Keep | Keep | Keep |
| upstart, busybox, udev, libc | Base system | Keep | Keep | Keep |
| `lab126_gui`, framework, cvm, awesome (X), appmgrd | Amazon UI stack | Stopped; not started at boot | Stopped | Deleted |
| Store, webreader, kfxreader, todo, tmd, rcm, archive, scanner | Amazon apps | Disabled | Disabled | Deleted |
| ads (adManager) | Advertising | Disabled | Disabled | Deleted |
| OTA (otav3, otaupd) | Firmware updates | Disabled | Disabled | Deleted |
| `wifid` and `cmd` (Wi-Fi via lipc) | Wi-Fi control | Used by Folio through lipc | Replaced by wpa_supplicant and udhcpc (unverified). `wifid` must be stopped because it owns the driver. | Deleted only after the replacement is proven |
| `powerd` (suspend, screensaver) | Power management | Used by Folio through lipc properties (`rtcWakeup`, `deferSuspend`, `wakeUp`, and others) | Replaced by Folio's own suspend code. `echo mem > /sys/power/state` (verify). `powerd` also drives EPDC and PMIC steps. | Deleted only if proven unnecessary |
| `volumd` (exports `/mnt/us` as a USB drive to the Mac) | USB mass storage | Keep | Keep, or replace with an own USB gadget (`g_mass_storage`) | Keep until replacement is proven |
| lipc daemon and tools | IPC used by `wifid` and `powerd` | Keep | Keep until both are replaced | Deleted with them |
| Hotfix `kmc.conf` job and `/mnt/us/emergency.sh` hook | Escape hatch | Keep | Keep | Keep |
| USBNetwork (SSH over USB and Wi-Fi) | Development access | Keep | Keep | Keep during development |

**Important:** Wi-Fi config over USB depends on USB mass storage. Do not remove `volumd` until an own USB gadget is in place and tested.

---

## 5. Staged plan

| Stage | What | Exit criteria | Rollback |
|-------|------|---------------|----------|
| S0. Prep | Charge to 100%. Keep airplane mode on. Back up `/documents` to the Mac (optional, since no Amazon books are kept). Deregister the Amazon account later, after the jailbreak. | Device at 100%. Airplane mode on. | Not applicable |
| S1. Jailbreak | WinterBreak first. LanguageBreak as fallback (wipes). Install hotfix, KUAL, MRPI and USBNetwork. Block OTA (`renameotabin`, plus airplane mode). | Device runs custom code from KUAL. OTA blocked. | Fallback to LanguageBreak (wipes device) |
| S2. Safety net | Over SSH, `dd` every eMMC partition (whole `mmcblk0` and each `pN`) to the Mac. Checksum each image. Test the USB recovery path: `uuu` SDP (VID 15a2, PID 0063) loads a patched u-boot (MollySophia `imx6_android_u-boot_kindle`, `mx6sl_heisenberg`). Then `fastboot` (VID 1949, PID d0d0). Test reaching fastboot only. Do not flash. | All images checksummed. Recovery reaches fastboot. | Not applicable |
| S3. Folio from KUAL | Folio runs from KUAL. Its launcher script stops Amazon UI (`stop lab126_gui`) and restores it on exit, as KOReader does. | Folio starts and exits cleanly from KUAL. Amazon UI restored on exit. | Reboot restores stock UI |
| S4. Folio at boot | Custom upstart job starts Folio in place of `lab126_gui`. Safe-mode rule applies (Section 6). Deregister the Amazon account. Disable Amazon services. | Device boots into Folio. Safe mode tested. | Remove the job, or create the safe-mode file |
| S5. Own Wi-Fi and power | Replace `wifid` and `powerd` with Folio-owned code. | One week of daily use with no failures. | Re-enable `wifid` and `powerd` |
| S6. Strip | Remount root read-write. Delete Amazon UI, store and services per Section 4. Keep a list of deleted paths. Compare free space. | Device boots and runs Folio after the strip. | Restore system partition image from S2 |

### 5.1 Stage order

```
 S0 --> S1 --> S2 --> S3 --> S4 --> S5 --> S6
 prep   jail-  safety  Folio   Folio   own     strip
        break  net     from    at      Wi-Fi   Amazon
                       KUAL    boot    and     software
                                       power
```

Each stage must meet its exit criteria before the next one starts. S2 is a hard gate: nothing is deleted before the image backups are checksummed and recovery is tested.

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
 folio.conf job
     |
     v
 Folio (or safe mode: USBNetwork and SSH)
```

### 6.2 Safe mode and crash guard

| Rule | Behavior |
|------|----------|
| Safe-mode file | If `/mnt/us/folio/SAFE` exists, Folio does not start. Upstart starts USBNetwork and SSH instead. |
| Crash-loop guard | Folio's job counts its starts in a file. After 3 crashes within 2 minutes, the device enters safe mode. |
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
 input events --+
 timers --------+--> state update --> render --> e-ink refresh
 network -------+
 power ---------+
```

### 7.2 Cargo workspace

| Crate | Job | Key dependencies (verify versions) |
|-------|-----|------------------------------------|
| `folio-hal` | Hardware traits. Two implementations: `kindle` and `desktop`. The `kindle` backend is Folio's own clean-room mxcfb module: ioctl numbers and struct layouts taken as interface facts from the device's kernel headers, no header text copied. | `libc`, `nix` (verify) |
| `folio-doc` | Document model. Blocks: heading, paragraph, list, quote, code, simple table, image, rule. Inline: styled text runs, links. | None required |
| `folio-epub` | EPUB reading: zip, `container.xml`, OPF manifest and spine, XHTML parsing, CSS subset, TOC (`nav.xhtml` or NCX). Reads lang / xml:lang on elements and passes them to layout. | `zip`, `html5ever` or `quick-xml` (verify) |
| `folio-md` | Markdown reading: GFM tables, footnotes, task lists. Relative image paths resolved inside the uploaded folder. YAML front matter shown as metadata. Obsidian `![[x.png]]` and `[[link]]` translated by a small preprocessor. Markdown has no language tags: Devanagari runs use the book's language setting (default from config). | `pulldown-cmark` (verify) |
| `folio-txt` | Plain text: UTF-8 (UTF-16 with BOM accepted; other encodings rejected with a message). Blank line = paragraph break. Feeds folio-doc. | None required |
| `folio-layout` | Script itemization (split runs by script: Latin vs Devanagari) → language per run (from EPUB lang/xml:lang, else per-book setting, else config default) → font fallback chain → shaping with rustybuzz (set_script, set_language) → rasterization with swash (verify hinting at 167 ppi). Line breaking with unicode-linebreak (UAX #14; danda । ॥ are break-after) and unicode-segmentation for grapheme clusters; never break or stretch inside a conjunct cluster; justify only at spaces. Hyphenation (English only). Pagination into fixed 600x800 pages. Images decoded, scaled and dithered to 16 gray levels. | `rustybuzz`, `swash`, `unicode-linebreak`, `unicode-segmentation`, `unicode-script` (verify), `hyphenation`, `image` (verify) |
| `folio-ui` | Screens: Library (a text list in v1), Reader, Menu, Status. | Own code |
| `folio-net` | Wi-Fi control, upload server, Dropbox client (v1.1), SNTP time sync, mDNS. | `tiny_http` or `axum`; `ureq` with `rustls`; `mdns-sd` (verify) |
| `folio-store` | Library and reading state on disk. Text search normalizes query and text to NFC (unicode-normalization); nukta letters U+0958–095F decompose under NFC, so both sides must be normalized. | `serde`, `serde_json` (verify), `unicode-normalization` |
| `folio-power` | Sleep and wake policy. | Own code, using powerd via lipc until S5 |
| `folio-app` | Main binary. Wires everything together. Reads config. | Workspace crates |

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

The `kindle` implementation maps `/dev/fb0` and issues mxcfb ioctls: `MXCFB_SEND_UPDATE` and `MXCFB_WAIT_FOR_UPDATE_COMPLETE`. The `desktop` implementation draws to a window on the Mac, using `minifb` or `winit` with `softbuffer` (verify).

**Waveform IDs must be read from the device's kernel headers.** Sources disagree. An update marker of 0 reportedly panics the kernel.

**No FBInk.** FBInk is GPL-3.0-or-later; linking it would force the whole binary to GPL. Folio talks to mxcfb directly.

**Time before HTTPS:** TLS needs a correct clock. Set the time with SNTP before any HTTPS call.

### 7.3 Crate dependencies

```
                    folio-app
           /       /     |      \       \
   folio-ui   folio-net  folio-store  folio-power  folio-hal
      |   \                                           ^
      |    folio-layout ------------------------------|
      |        |                                  (Display trait)
      |    folio-doc <---- folio-epub
      |        ^      \---- folio-md
      +--------+
```

`folio-txt` sits beside `folio-epub` and `folio-md` (not drawn).

Rule: `folio-doc` depends on nothing in the workspace. Parsers produce `folio-doc` values. Layout consumes them. Only `folio-app` and the hardware-facing code know about the device.

### 7.4 Config file

Path: `/mnt/us/folio/config.toml`. Values below are placeholders.

```toml
[wifi]
ssid = "HomeNetwork"
psk  = "changeme"

# v1.1
[dropbox]
refresh_token = ""          # set once via OAuth PKCE on the Mac or iPhone
folder = "Kindle Inbox"

[reader]
body_font = "Noto Serif"
size = 18
margins = 40                # pixels
devanagari_lang = "mr"      # "mr" or "hi"; used when a file has no lang tag

[power]
idle_minutes = 10
```

### 7.5 Display refresh strategy

| Context | Mode | Notes |
|---------|------|-------|
| Page turn | GC16 full refresh every N pages | N defaults to 6 and is configurable. |
| Page turn between full refreshes | Faster partial update (GL16 or DU) | Exact waveform IDs (verify) |
| Menus and highlights | DU or A2 | Fast, low quality (verify) |
| All updates | Wait for completion using non-zero update markers | See Section 7.2 for the marker warning |

### 7.6 Rendering pipeline

```
 file (.epub / .md folder)
     |
     v
 parser (folio-epub | folio-md)
     |
     v
 document model (folio-doc)
     |
     v
 layout: shape text, break lines, paginate (folio-layout)
     |
     v
 page bitmap (8-bit gray)
     |   images: decode, scale, Floyd-Steinberg dither to 16 levels
     v
 framebuffer region (/dev/fb0)
     |
     v
 mxcfb update (folio-hal kindle)
```

### 7.7 Fonts

| Role | Latin | Devanagari | Licence |
|------|-------|------------|---------|
| Body | Noto Serif | Noto Serif Devanagari | OFL-1.1 (verified) |
| UI | Noto Sans | Noto Sans Devanagari | OFL-1.1 |
| Code | Noto Sans Mono | falls back to Noto Sans Devanagari | OFL-1.1 |

- Ship static instances: Regular, Bold and Italic for Latin; Regular and Bold for Devanagari.
- Check that Noto Serif Devanagari's GSUB has a Marathi (MAR) `locl` feature with fontTools before committing. If not, use Tiro Devanagari Marathi (OFL, verify) for Marathi text.
- Ship OFL.txt with the binary.

---

## 8. Development workflow

| Step | Where | How |
|------|-------|-----|
| Build and run UI | Mac | `cargo run` with the `desktop` simulator |
| Layout tests | Mac | Golden-image tests. Render known EPUB and Markdown pages to PNG and compare |
| Cross-compile | Mac | `cargo zigbuild --target armv7-unknown-linux-musleabi --release` |
| ABI check | Device | `readelf -A` on device binaries before first run (verify) |
| Deploy | Mac to device | `scp` over USBNetwork SSH |
| Run | Device | From KUAL during S3 |
| Logs | Device | `/mnt/us/folio/log.txt` |

### 8.1 Test matrix

| Test | Mac simulator | Device |
|------|---------------|--------|
| Layout of known EPUB and Markdown pages | Golden-image compare | Spot check on screen |
| Page turn by tap zones | Mouse or keyboard input (verify) | Touch (M2) |
| Image dithering | Golden-image compare | Visual check on e-ink |
| Refresh modes and ghosting | Not testable on Mac | Visual check over many page turns |
| Upload from iPhone | Local HTTP test | iPhone Safari on home Wi-Fi |
| Sleep and wake | Not testable on Mac | Five cycles, recorded (Section 10) |
| Crash guard and safe mode | Simulated crash | Forced crashes on device (S4) |
| Devanagari shaping (conjuncts, reph, matras) | Golden images vs HarfBuzz reference renders (hb-view) | Visual check |
| Marathi vs Hindi forms (ल, श, eyelash ra) | Golden images with lang=mr and lang=hi | Visual check |

---

## 9. Milestones

| Milestone | Demo |
|-----------|------|
| M1. Hello e-ink | Rust binary draws text and refreshes the screen on the device. |
| M2. Touch and page turn | Touch input turns pages of hardcoded text. Calibrate touch early. |
| M3. Markdown and .txt reader | pulldown-cmark feeds layout. Includes images. English and Devanagari sample text renders correctly. |
| M4. EPUB reader | Spine order, CSS subset, TOC. |
| M5. Library and upload | Library screen. Upload page works from iPhone Safari. |
| M6. Sleep and wake | Sleep gesture and wake test pass. Folio runs as boot app (S4). |
| M7. Own Wi-Fi and power | Stage 2 replacements in place (S5). |
| M8. Strip | Amazon software removed (S6). |

**v1.1** (after v1 is stable):

| Item | Notes |
|------|-------|
| Dropbox pull | Files pulled from the Kindle Inbox folder; starts only after v1 runs a week without problems. |
| Highlights and notes (candidate) | Candidate; not scheduled. |
| Cover grid library (candidate) | Candidate; not scheduled. |

---

## 10. Risks

| Risk | Impact | Mitigation |
|------|--------|------------|
| EPUB CSS breadth | Some books look wrong | Support a CSS subset. Use fallback styles. |
| IR touch quirks | Taps land in the wrong place | Calibrate. Test on the device early, in M2. |
| Wrong waveform IDs | Kernel panic or ghosting | Read IDs from kernel headers. Never use update marker 0. |
| Suspend without `powerd` fails | Device cannot sleep | Keep `powerd` until the replacement is proven. |
| Wake by USB is unverified | Device cannot wake without the button | Test in S3 using `powerd` first. Fallback: never suspend. Use low-power idle with Wi-Fi off. |
| Deleting `volumd` removes USB drive mode | No Wi-Fi config over USB | Replace it first with an own USB gadget. |
| Boot loop | Device will not start Folio | Safe mode, crash guard, SSH access. |
| Brick | Device unusable | S2 images on the Mac. Tested USB recovery path. |
| TLS clock wrong | HTTPS fails | Set time with SNTP before HTTPS. |
| Soft-float mismatch | Binary will not run | Static musl soft-float build. Check with `readelf`. |
| Closed third-party binaries in the recovery bundle | Security or trust risk. Flagged by Windows Defender. | Prefer open `uuu` and `fastboot` on the Mac (verify). |
| Open upload page (no PIN) | Anyone on the same Wi-Fi can upload files | Server runs only while the Upload screen is open; accepts only .epub, .md, .zip; size limit (e.g. 50 MB); no delete or download endpoints; Wi-Fi off otherwise. |
| Licence contamination | A GPL/AGPL dependency would force Folio off MIT | cargo-deny in CI; no FBInk, crengine, MuPDF; KOReader and Plato used as reading references only, never copied. |
| Devanagari shaping bugs or missing Marathi forms | Wrong conjuncts or Hindi glyph shapes in Marathi text | Golden tests against HarfBuzz; per-run language; fallback font Tiro Devanagari Marathi. |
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
| 7 | Which languages do you read? (Decides hyphenation pattern files and fonts.) | English, Hindi, Marathi. |
| 8 | Do you also want plain .txt support in v1? | Yes. |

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
- **Fonts:** Noto fonts (Noto Serif, Noto Serif Devanagari, Noto Sans, Noto Sans Devanagari, Noto Sans Mono), all OFL-1.1, and Tiro Devanagari Marathi if used. Embed as data, ship the OFL text, and do not modify fonts that have a Reserved Font Name.
- **Forbidden:** GPL, AGPL, LGPL (static linking), LPPL. Specifically excluded:
  - FBInk (GPL-3.0-or-later).
  - crengine (GPL, verify).
  - MuPDF (AGPL or commercial).
  - Plato and KOReader code (AGPL, verify). Reading for understanding is fine; copying is not.
- **mxcfb:** write ioctl numbers and struct layouts in Rust from the device's headers as interface facts. Do not paste header text. The header is NXP/Freescale kernel code (likely GPL-2.0 WITH Linux-syscall-note, verify). Get a short legal read before any public binary release.
- **Hyphenation patterns (hyph-utf8):** Only en-us patterns are bundled (verify its licence).
- **New crates:** unicode-normalization (MIT/Apache-2.0), unicode-segmentation (MIT/Apache-2.0, verify), unicode-script (verify).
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
