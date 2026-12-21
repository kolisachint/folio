# Kindle Freedom: Design Doc

**Status:** Draft v2, decisions locked (see §2)
**Date:** 2026-10-11

**Revision history:** v1 assumed a 7th gen Kindle. v2 corrected this from the on-device Device Info screen, 2026-10-11.

---

## 1. Goal

Make the owner's Kindle an open e-reader for EPUB and Markdown (`.md`). Files are delivered wirelessly from an iPhone. Amazon books are kept.

**Non-goals:**

- New reader software.
- Audio.
- DRM stripping.

---

## 2. Decisions

The owner answered these questions. Decisions are locked for this draft.

| Question | Decision |
|----------|----------|
| Block updates | Airplane mode ON now, until the jailbreak is done |
| Setup computer | Mac + micro-USB data cable |
| Transfer | Dropbox folder "Kindle Inbox" via iPhone share sheet; KOReader cloud storage sync on the Kindle |
| Markdown sources | Obsidian vault and GitHub docs; they contain images and plain text |
| Markdown images | Send the folder as-is (`.md` file plus images folder) to Dropbox |
| Jailbreak order | WinterBreak first (keeps files); LanguageBreak as fallback (wipes) |
| Amazon books | Keep both. Stock reader stays; KOReader is launched from KUAL |
| Power button | Software workaround: sleep by gesture, wake by plugging in the cable |

---

## 3. Device facts

Values come from the owner's Device Info screen unless marked (verify).

| Fact | Value | Impact |
|------|-------|--------|
| Model | Kindle (8th Generation) | Sets the jailbreak path (Section 6) |
| Codename / serial prefix | KT3 (2016); serial prefix G000K9 | Use KT3 when looking up guides and packages |
| SoC | NXP i.MX6 class (verify) | Limits what software can run |
| RAM | 512 MB | Keep the reader lightweight |
| Storage | 4 GB; 2.51 GB free | Enough for a large text library; check free space before jailbreak |
| Display | 6", 600x800, 167 ppi, touch, no frontlight | Reading only; no light in the dark |
| Network | Wi-Fi, 802.11n (bands verify) | All wireless transfer uses Wi-Fi |
| Bluetooth | 4.2 hardware exists, but only for VoiceView audio | No file transfer over Bluetooth, stock or jailbroken. Transfer is Wi-Fi or USB |
| Firmware | 5.16.2.1.1 | Last jailbreakable firmware for KT3 per the kindlemodding table. No evidence Amazon pushed 5.18.x to KT3 (verify) |
| Battery | 23% | Charge fully before any work (Section 5) |
| Power button | Broken | Sleep and wake need a software workaround |
| Boot behavior | Boots when charger is connected | Charging is the current way to power on |

---

## 4. Architecture

### 4.1 Data flow

```
 +----------------------------+
 | Mac (Obsidian vault,       |
 | GitHub docs) or iPhone     |
 | Files                      |
 +-------------+--------------+
               |
               v
 +----------------------------+
 | Share sheet / Dropbox app  |
 +-------------+--------------+
               |
               v
 +----------------------------+
 | Dropbox "/Apps/.../Kindle  |
 | Inbox" (exact path: verify)|
 +-------------+--------------+
               |
               v
 +----------------------------+
 | Kindle KOReader cloud      |
 | storage sync (Dropbox)     |
 +-------------+--------------+
               |
               v
 +----------------------------+
 | /mnt/us/documents/inbox    |
 | (verify)                   |
 +-------------+--------------+
               |
               v
 +----------------------------+
 | KOReader opens EPUB / MD   |
 +----------------------------+
```

Short form: Mac or iPhone Files -> share sheet / Dropbox app -> Dropbox "/Apps/.../Kindle Inbox" (exact path: verify) -> KOReader cloud storage sync -> `/mnt/us/documents/inbox` (verify) -> KOReader opens EPUB / MD.

### 4.2 Inbox layout

- EPUB files sit at the top level of the inbox.
- Each Markdown note gets its own subfolder, containing the `.md` file and an images folder:

```
Kindle Inbox/
├── novel-chapter.epub
└── my-note/
    ├── my-note.md
    └── images/
        └── diagram.png
```

- Whether KOReader's Dropbox sync handles subfolders: verify in the Phase 4 test.

### 4.3 Markdown rendering

- KOReader opens `.md` natively through crengine. Documented from release 2025.04 (verify exact version).
- Known limits:

| Input | Behavior |
|-------|----------|
| YAML front matter | Not handled; shows as text |
| Obsidian embeds `![[image.png]]` | Not standard Markdown; will not render |
| Obsidian wikilinks `[[note]]` | Not standard Markdown; will not render |
| Standard image `![alt](images/x.png)` | Use this form. Whether relative image paths render in KOReader: verify in Phase 4 |

- Obsidian setting: turn off "Use [[Wikilinks]]" so links are written in standard form (verify setting name).
- Fallback if images do not show: convert on the Mac with Pandoc to EPUB, which bundles images. This stays an optional fallback, not the default.

### 4.4 Fallback transfer paths

| Path | Needs | Notes |
|------|-------|-------|
| iPhone WebDAV app | Same Wi-Fi network as the Kindle | App stays in the foreground during transfer |
| USB cable from Mac | Mac + micro-USB data cable | Works without Wi-Fi |
| KOReader SSH | Port 2222; set a password first | Enable only when needed; turn off when done |

---

## 5. Power and sleep (broken button)

Sleep and wake are the key design problem, because the button cannot be used.

**Before anything else (Phase 0):** charge to 100% (battery is at 23%). A deeply drained battery can mimic a button fault, so the button may work once charged.

**Sleep:**

- KOReader dispatcher actions include Sleep (suspend), Exit sleep screen, Reboot, and Power off.
- Bind Sleep to a gesture, for example a two-finger swipe or a corner tap.

**Wake:**

- Touch is likely off during suspend, so a tap is not expected to wake the device (verify).
- Plan: wake by plugging in the USB cable.
- One MobileRead report says a KT3 may need a long charge before it wakes (verify).

**Stock reader:**

- An old tip says searching for `~ds` keeps the screen from sleeping until reboot. Verify on firmware 5.16.2.1.1 before relying on it.

**Test plan:**

| Step | Action | Expected result |
|------|--------|-----------------|
| 1 | Bind the Sleep action to a gesture | Gesture suspends the device |
| 2 | Tap the screen while suspended | Device stays asleep (verify) |
| 3 | Plug in the USB cable | Device wakes and shows the reader (verify) |
| 4 | Repeat steps 1 to 3, five times | Wake works every time; record any failures |

**Fallbacks and habits:**

- If cable wake fails: disable auto-sleep in KOReader and keep the device near the charger.
- Turn Wi-Fi off when not syncing.

---

## 6. Jailbreak plan (high level, not step-by-step)

### 6.1 Before

- Turn on airplane mode and keep it on until the OTA block is in place.
- Back up the `/documents` folder from the Mac.
  - Expect the Kindle to mount as a USB drive on macOS. Android File Transfer and OpenMTP are for MTP devices; the KT3 is expected to be USB mass storage (verify).
- Filling free space with filler files is a documented OTA-block trick (kindlemodding WinterBreak page).

### 6.2 Methods

| Method | Firmware range | Notes |
|--------|----------------|-------|
| A. WinterBreak (try first) | Firmware below 5.18.1 | KT3 support is not explicitly listed (verify with the kindlemodding Jailbreak Wizard). Copy files over USB; run from the Kindle Store page. Keeps content |
| B. LanguageBreak (fallback) | Covers 8th gen and newer on 5.16.2.1.1 or lower | Factory resets the device. Needs the Mac over USB. Wipes content |

### 6.3 After

- Install the hotfix (keeps the jailbreak across reboots).
- Install KUAL (launcher) and MRPI (package installer).
- Install KOReader using the `kindlepw2` package. The KOReader wiki lists KT3 under PW2 for firmware 5.16.2 or lower. `kindlehf` is only for 5.16.3 and later.
- Block OTA updates (`renameotabin`, plus airplane mode).
- Do not register new content or go online in stock mode until the OTA block is in place.

---

## 7. Phased plan

| Phase | Outcome | Done when |
|-------|---------|-----------|
| P0. Charge and check button | Battery and button state known | Device charged to 100%; button tested |
| P1. Prepare | OTA blocked; backup taken | Airplane mode on; `/documents` backed up to the Mac |
| P2. Jailbreak | Device jailbroken and protected | WinterBreak (or LanguageBreak) done; hotfix installed; OTA block in place |
| P3. Reader | KOReader installed and launchable | KUAL, MRPI and KOReader (`kindlepw2`) running; sleep gesture bound; wake test passed |
| P4. Transfer | Files reach the device from the iPhone | Dropbox cloud storage set up in KOReader; one EPUB, one plain `.md`, and one Obsidian note with images sent from iPhone and opened |
| P5. Fix-ups | Rendering problems resolved | Obsidian link settings fixed; Pandoc fallback used only if needed |
| P6. Optional extras | Extra features | KOSync or news downloader, if wanted; steps used are recorded in this repo |

---

## 8. Risks and mitigations

| Risk | Mitigation |
|------|------------|
| OTA update before jailbreak | Airplane mode now, until the jailbreak is done |
| WinterBreak fails on KT3 | Fall back to LanguageBreak, after the Mac backup |
| Brick | Follow the wizard exactly; back up first. Recovery over serial needs the case opened |
| Dropbox plugin or API breaks | Use WebDAV or USB fallback (Section 4.4) |
| Images in `.md` do not render | Pandoc to EPUB fallback (Section 4.3) |
| Cable does not wake the device | Disable auto-sleep; keep on the charger |
| SSH left open | Set a password; turn SSH off when unused |

---

## 9. Remaining open questions

1. Is the Kindle ad-supported (Special Offers)? This only matters if it ever updates to 5.18.x (AdBreak).
2. What exact Dropbox folder name and path do you prefer?
3. Do you want reading progress synced anywhere (KOSync)?

---

## 10. References

- https://kindlemodding.org/jailbreaking/
- https://kindlemodding.org/firmware-and-flashing/downloading-updates.html
- https://kindlemodding.org/jailbreaking/WinterBreak/
- https://github.com/KindleModding/WinterBreak
- https://github.com/notmarek/LanguageBreak
- https://liliputing.com/languagebreak-jailbreak-released-for-recent-kindle-devices-running-software-versions-5-16-2-1-1-or-lower/
- https://github.com/koreader/koreader/wiki/Installation-on-Kindle-devices
- https://github.com/koreader/koreader
- https://koreader.rocks/user_guide/
- https://github.com/koreader/koreader/issues/12683
- https://github.com/koreader/koreader/wiki/SSH
- https://www.mobileread.com/forums/showthread.php?p=3829827
