# Kindle Freedom: Design Doc

**Status:** Draft / for discussion
**Date:** 2026-10-11

---

## 1. Goal

Turn an Amazon Kindle Basic 7th gen (2014, codename KT2) into an open e-reader. The owner chooses the files: EPUB and Markdown (`.md`). The files are delivered wirelessly from an iPhone. The device does not depend on the Amazon store.

**Non-goals:**

- Writing new reader software.
- Audio.
- Color.
- Note-taking apps.
- Selling or sharing DRM content.
- Stripping DRM.

---

## 2. Device facts and constraints

| Fact | Value | Impact |
|------|-------|--------|
| SoC | NXP i.MX6 SoloLite | Limits what software can run; see Section 3 |
| RAM | ~256 MB (verify) | Keep the reader lightweight; large EPUBs may be slow (verify) |
| Storage | 4 GB | Enough for a large text library; check free space before the jailbreak |
| Display | 6", 600x800, 167 ppi, touch, no frontlight | Reading only; no light in the dark |
| Wi-Fi | 2.4 GHz b/g/n (band verify) | All wireless transfer goes over Wi-Fi |
| Bluetooth | **None** (Bluetooth came with the 8th gen, 2016) | **Corrects the assumption that Bluetooth is available.** All transfer is Wi-Fi or USB cable |
| Last firmware | 5.12.2.2 per kindlemodding firmware table (verify on device: Settings > menu > Device Info) | Decides the jailbreak method; see Section 6 |
| Power button | Broken | Cannot wake from sleep with the button; long-press hard reset unavailable; may need a charger plug to wake |
| Boot behavior | Device boots when charger is connected | Charging is the current way to power on |

**Possible root cause worth checking (Phase 0):** A deeply discharged battery, or a stuck or dirty button switch, can look like a "broken button."

- Cheap fixes: charge for several hours; clean and reseat the button.
- The battery and button flex are replaceable. See the iFixit teardown in Section 10.
- This is optional. It is listed as Phase 0 in Section 7.

---

## 3. Options considered

| Option | Summary | Pros | Cons |
|--------|---------|------|------|
| A. Stay stock | Send to Kindle (app or email) accepts EPUB, converted by Amazon | Lowest risk; no jailbreak; no OS changes | Markdown is not accepted, so it must be converted first. Needs an Amazon account and the cloud. Delivery to a 2014 device on old firmware is not guaranteed (verify). Least freedom |
| B. Jailbreak + KOReader (**recommended**) | Open-source reader. Supports EPUB, PDF, MOBI, FB2, CBZ, HTML, TXT, DjVu, and Markdown (`.md`, via crengine; documented in release 2025.04, verify exact version) | Opens EPUB and `.md` directly. Has Wi-Fi transfer features. Open source | Jailbreak can fail or brick the device. Recovery is serial-cable only. YAML front matter in `.md` is not handled |
| C. Replace the OS entirely (custom Linux) | Build a custom Linux system for the device | Full control | Far too much effort for no benefit. **Rejected** |
| D. Convert everything to EPUB on the phone; use the stock reader over USB | Convert on the phone, copy over USB | No jailbreak | Needs a computer each time. **Rejected as the main path; kept as fallback** |

**Decision:** Option B, with Option A as the fallback if a jailbreak is not possible on this unit.

---

## 4. Architecture

### 4.1 Data flow

```
 iPhone                     Transfer channel                 Kindle (jailbroken)
+-------------------+      +----------------------+      +-----------------------------+
| Files / share     | ---> | Cloud folder (Dropbox| ---> | KOReader library folder     |
| sheet             |      | / WebDAV / SSH / OPDS|      | /mnt/us/books (verify)      |
+-------------------+      +----------------------+      +--------------+--------------+
                                                                        |
                                                                        v
                                                             KOReader renders EPUB / MD
```

Short form: iPhone (Files / share sheet) -> transfer channel -> Kindle KOReader library folder (`/mnt/us/books` or `/mnt/us/documents`, verify) -> KOReader renders EPUB/MD.

### 4.2 Transfer channels (ranked)

1. **Primary: Cloud folder relay.**
   - The iPhone share sheet saves to a Dropbox (or WebDAV or Nextcloud) folder named "Kindle Inbox."
   - KOReader Cloud storage syncs that folder to the device on demand.
   - Pros: no server; the phone does not need to be awake; works off the home network.
   - Cons: needs an account; requires a manual "sync" tap.
2. **Local LAN: WebDAV server app on the iPhone.**
   - Use an app such as PocketServer or LudyServer (verify features and price).
   - KOReader WebDAV cloud storage pulls the files.
   - Pros: no cloud account needed.
   - Cons: same Wi-Fi network required; the app must stay in the foreground.
3. **Power user: KOReader SSH server with an iOS SFTP client.**
   - KOReader SSH server runs Dropbear on port 2222, as root.
   - iOS SFTP client: Secure ShellFish or Termius (verify).
   - Set a password. Enable only when needed.
4. **Optional home server: Calibre or Calibre-Web OPDS.**
   - Runs on a PC or Raspberry Pi.
   - Access from KOReader through its OPDS browser, or through Calibre wireless (TCP 9090).
   - Adds library management and Markdown-to-EPUB conversion (`ebook-convert`).
5. **Fallback: USB cable from a computer.**

### 4.3 Transfer channel summary

| Rank | Channel | Needs | Pros | Cons |
|------|---------|-------|------|------|
| 1 | Cloud folder relay (Dropbox, WebDAV, Nextcloud) | Cloud account | No server; phone need not be awake; works off the home network | Manual "sync" tap |
| 2 | Local LAN WebDAV app on iPhone | Same Wi-Fi; app (PocketServer or LudyServer, verify) | No cloud account | App must stay in the foreground |
| 3 | KOReader SSH server (Dropbear, port 2222, root) + iOS SFTP client | Password; SFTP client (verify) | Direct file access | Security risk if left open |
| 4 | Calibre or Calibre-Web OPDS on PC or Raspberry Pi | Home server | Library management; Markdown-to-EPUB conversion | Extra hardware to run |
| 5 | USB cable from a computer | Computer and cable | Works without any network | Needs a computer each time |

### 4.4 Markdown handling

- Send `.md` files as-is. KOReader opens them.
- If rendering is poor (tables, images), convert to EPUB first. Options:
  - Pandoc or Calibre on a computer.
  - A server-side conversion step.
- Images referenced by relative path do not come along with a single `.md` file.
- For image-heavy documents, use a self-contained EPUB instead.

---

## 5. Power and sleep strategy

The broken button makes sleep and wake the key design problem.

- **Sleep without the button.** KOReader dispatcher actions exist: Sleep (suspend), Exit sleep screen, Reboot, and Power off. Bind a corner tap or swipe to "Sleep."
- **Wake.** Touch is likely off during suspend, so a tap probably will not wake the device (verify).
  - Expected wake method: plug in the charger or USB cable. The owner already sees the device power on this way.
  - Test plan: suspend the device, plug in the charger, and confirm it wakes.
- **Options:**

| Option | Description | Trade-off |
|--------|-------------|-----------|
| (a) Let it sleep; wake by plugging in a cable | Default | Needs a cable each time |
| (b) Disable auto-sleep; leave on a stand on the charger | E-ink screen draws nothing while static, but the CPU stays awake. Wi-Fi off | Drains in days rather than weeks unless left on the charger; no need to plug in to wake |
| (c) Repair the button | Hardware fix | Requires opening the device (see Section 9, question 8) |

**Test plan (sleep and wake):**

| Step | Action | Expected result |
|------|--------|-----------------|
| 1 | Bind the Sleep action to a corner tap or swipe | Gesture suspends the device |
| 2 | Tap the screen while suspended | Device stays asleep (verify) |
| 3 | Plug in the charger or USB cable | Device wakes and shows the reader (verify) |
| 4 | Repeat steps 1 to 3 several times | Wake works each time; record any failures |

- Turn Wi-Fi off when not transferring, to save battery.
- **Risk:** If the device suspends and a charger plug does not wake it, it stays asleep until the battery dies. Charging then boots it again. This is acceptable because it matches current behavior.

---

## 6. Jailbreak path (high level, not step-by-step)

**Step 0:** Record the firmware version. Put the device in airplane mode to stop OTA updates.

### 6.1 Firmware-to-method mapping

Verify with the kindlemodding.org Jailbreak Wizard before choosing a method.

| Method | Firmware range | Notes |
|--------|----------------|-------|
| WinterBreak | < 5.18.1 | KT2 support on 5.12.2.2 unclear (verify). One July 2026 forum report of failure |
| LanguageBreak | <= 5.16.2.1.1 | **Wipes the device** |
| AdBreak | 5.18.1 to 5.18.5 | Ad-supported devices only. Not relevant if KT2 maxes at 5.12.2.2 |
| Older methods | 5.6.x | Do not apply |

### 6.2 Requirements and steps

- A USB cable and a computer are needed once, for copying files.
- The iPhone alone cannot do the jailbreak. iPhone-to-Kindle micro-USB file access is not expected to work (verify).
- **Post-jailbreak installs:**
  - Hotfix (persists the jailbreak).
  - KUAL (launcher).
  - MRPI (package installer).
  - KOReader `kindlepw2` package. kindlemodding states the PW2 build covers KT2 on firmware <= 5.16.2.
  - `renameotabin` to block OTA updates on 5.11 and later.
- **Back up the Kindle's documents folder before starting.**

---

## 7. Phased plan

| Phase | Outcome | Done when |
|-------|---------|-----------|
| P0. Diagnose | Battery and button problem identified | Device charges fully; button tested after charge and cleaning |
| P1. Prepare | Firmware known; OTA blocked; backup taken | Firmware recorded; airplane mode set; documents folder backed up |
| P2. Jailbreak | Device jailbroken and protected | Hotfix installed; KUAL and MRPI running; OTA block in place |
| P3. Reader | KOReader installed and default | KOReader set as default reader; sleep gesture bound |
| P4. Transfer | Files reach the device from the iPhone | EPUB and `.md` test files sent from iPhone and opened on device |
| P5. Optional extras | Extra features | Home OPDS server, KOSync progress sync, news or RSS downloader |
| P6. Documentation | Owner's steps recorded in this repo | Steps for this device documented |

---

## 8. Risks and mitigations

| Risk | Mitigation |
|------|------------|
| Brick during jailbreak | Back up first. Follow the wizard exactly. Serial recovery exists but needs the device opened |
| OTA update removes the jailbreak | Airplane mode during setup. `renameotabin` |
| Jailbreak not available for this firmware | Fall back to Option A, or wait and check the forums |
| Dropbox API or plugin change breaks sync | Use the WebDAV fallback (Section 4.2, channel 2) |
| SSH left open | Set a password. Disable SSH when done |
| Battery drain from no sleep | Turn Wi-Fi off. Use the sleep gesture. See Section 5 |
| Amazon account deregistration | Not needed. Keep the account for any store books |

---

## 9. Open questions for the owner

1. What firmware does Settings > Device Info show? This decides the jailbreak path.
2. Do you have access to a computer (Windows, Mac, or Linux) and a micro-USB data cable for one-time setup?
3. Is the Kindle ad-supported ("Special Offers")?
4. Is it OK if the jailbreak wipes the device (LanguageBreak does)? Are there any Amazon books you need to keep? (They stay in your Amazon cloud.)
5. Preferred transfer method: Dropbox, iCloud (note: KOReader has no iCloud support, verify), a WebDAV app on the iPhone, or a home server?
6. Where do your Markdown files come from (Obsidian, a notes app, GitHub)? Do they contain images or tables?
7. Do you want to keep reading Kindle store books too? The stock reader stays available alongside KOReader via KUAL.
8. Is repairing the power button an option? It is a cheap part, but it requires opening the device.
9. Do you want reading progress synced with your iPhone (for example, KOReader on another device, via KOSync)?

---

## 10. References

- https://kindlemodding.org/
- https://kindlemodding.org/firmware-and-flashing/downloading-updates.html
- https://kindlemodding.org/jailbreaking/WinterBreak/
- https://github.com/notmarek/LanguageBreak
- https://kindlemodding.org/jailbreaking/AdBreak/
- https://wiki.mobileread.com/wiki/KT2_Index
- https://www.ifixit.com/Teardown/Kindle+7th+Generation+Teardown/29802
- https://github.com/koreader/koreader
- https://koreader.rocks/user_guide/
- https://github.com/koreader/koreader/wiki/calibre
- https://github.com/koreader/koreader/wiki/SSH
- https://github.com/koreader/koreader/issues/12683
- https://ebookfriendly.com/kindle-2016-white-black/
