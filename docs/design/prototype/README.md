# Folio UI prototype

Clickable mockup of the Folio reader UI for a 7-inch e-ink screen.

- File: `folio-v1-ui.html` (single file, needs network for the Tailwind CDN).
- Open it: `open docs/design/prototype/folio-v1-ui.html` on the Mac.
- It is a **mockup, not the device UI**. The real UI is drawn in
  `crates/folio-app/src/ui.rs` + `zones.rs` (Rust, GC16 full refresh).

## What it shows (v1 target)

- Library: folders (up to 3 levels) and books. Action row: Back, + Folder,
  Move, Delete (disabled until something is selected). Rows have a select
  box; long-press selects. Bottom nav with page label or toast.
- Modals: Delete confirm, Move to (any folder except the current one and
  the item itself), New folder with an on-screen keyboard.
- Wi-Fi upload: QR, numbered steps, dashed URL box, received count, Done.
  The phone page has a folder picker.
- Reader: thirds to turn pages; centre tap shows the menu (Library, Wi-Fi,
  Aa-/Aa+ or Zoom-/Zoom+, title strip, progress, chapter or page buttons).
  PDF zoom 100 to 300% with a 3x3 pan pad.
- Sleep frame and end-of-book screen restyled.
- Portrait only.

## Scope note

v1 has folders and Move (DESIGN §7.7). Landscape is deferred to v1.1.
The mockup is a design reference: the pixel layout in the spec and in
`crates/folio-app/src/zones.rs` is the source of truth, and the Rust UI
follows it. Where the mockup and the spec differ, the spec wins.
