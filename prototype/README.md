# Folio UI prototype

Clickable mockup of the Folio reader UI for a 7-inch e-ink screen.

- File: `folio-v1-ui.html` (single file, needs network for the Tailwind CDN).
- Open it: `open prototype/folio-v1-ui.html` on the Mac.
- It is a **mockup, not the device UI**. The real UI is drawn in
  `crates/folio-app/src/ui.rs` + `zones.rs` (Rust, GC16 full refresh).

## What it shows (v1 target)

- Library: flat list, Recent/A–Z sort toggle, select + Delete.
  (Folders and Move are v1.1.)
- Wi-Fi upload portal: network name + IP.
- Reader: 3-column taps, always-visible page indicator,
  menu bar (Library, Exit, font +/-).
- Tapping a PDF opens it as fixed pages: tap edges to turn, page
  indicator counts up, font +/- hides (fixed layout has no font size).
  Encrypted PDFs get a "needs a password" note (no decrypt in v1).
- Portrait only. (Landscape is out.)

## Scope note

v1 ships a flat text-list library, EPUB/MD/TXT only, portrait only,
settings via `config.toml` over USB (see DESIGN §2, §7.2, §14).
Folders, PDF, and landscape in this mockup are v1.1 or later.

Cheap to adopt for v1: 4px borders, persistent page indicator,
on-device font +/-, upload screen showing the network name.
