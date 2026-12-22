# Folio UI prototype

Clickable mockup of the Folio reader UI for a 7-inch e-ink screen.

- **v6 is current:** `folio-v6.html` (single file; needs network only for the web
  fonts and for opening your own EPUB or PDF).
- **v2 is kept for history:** `folio-v2.html` (needs network for the Tailwind CDN).
- **v1 is kept for history:** `folio-v1-ui.html`, plus `ui-review.html` from the same round.
- Open it: `open docs/design/prototype/folio-v6.html` on the Mac.
- It is a **mockup, not the device UI**. The real UI is drawn in
  `crates/folio-app/src/ui.rs` + `zones.rs` (Rust, GC16 full refresh).

## Source of truth

The mockup is a design reference. The pixel source of truth is the spec in
DESIGN §7.7 and the zones in `crates/folio-app/src/zones.rs`. Where the
mockup and the spec differ, the spec wins.

## v2 (current)

- Library: folders (up to 3 levels) and books. Action row: Back, + Folder,
  Move, Delete. Rows have a select box; long-press selects. Bottom nav with
  page label or toast.
- Keyboard without Shift: letters in capitals, and a symbol page with
  FAT-safe symbols only.
- Toasts: `Created “X”`, `Moved to <folder>`, `Deleted “X”`, and
  "Folders nest 3 levels deep at most". A folder or move name clash gets the
  " 2" suffix.
- Upload: Done returns to where you came from (Library or reader). The
  Library rescans on each upload and shows `Uploaded X`.
- PDF: a page turn resets pan, and a zoom keeps pan proportional.
- Reader footer: the chapter title on the left.

Owner decisions for v2:

- Full GC16 refresh everywhere. Partial refresh is deferred to v1.1.
- Toasts stay until the next tap. No timers.

## v1 (history)

Flat library with Recent/A–Z sort, fixed PDF page view, no folders,
landscape or pan. Kept to show how the UI got to v2.

## Scope note

Portrait only. Landscape is deferred to v1.1.
