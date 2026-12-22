# Folio UI prototype

Clickable mockup of the Folio reader UI for the Kindle 8th gen: a 6-inch
e-ink screen, 600 by 800 pixels in portrait and 800 by 600 in landscape.

## v6 (current)

`folio-v6.html` is the design the device UI follows (adopted 2026-12-22, DESIGN v11).

- **Open it:** `open docs/design/prototype/folio-v6.html` on the Mac. It is a
  single file. It needs network only for the web fonts, and for opening your
  own EPUB or PDF.
- **What is in it:**
  - Library: a keep-reading card, six tiles a page (folders first), covers
    (drawn covers until a book has its own), a pager, and the Menu sheet
    (New folder, Move or delete, Kids lock, Sleep, Exit to Kindle).
  - Sheets: Item (Open, Move, Delete), Move, Delete, Kids lock, New folder
    with the keyboard.
  - Get books: the Wi-Fi steps, a QR code and the upload page.
  - Reader: touch zones (top band for the menu, left third back, the rest
    forward), swipe, pinch, the reading menu with a progress slider, chapters,
    the Letters sheet (Book, Clear and Kids faces; close or wide lines),
    text size steps, PDF zoom, pan and a page map, the end screen and the
    first-run tip.
  - Landscape: a side bar and grid in the Library, a rail for the reading menu.
  - Sample books in English, Hindi (Devanagari) and Marathi, and PDF samples.
- **Demo controls** (below the device): "Open your own EPUB or PDF", a battery
  slider, Charging, "Send a book from phone", No Wi-Fi, Upload error, Real
  e-ink look (shows the ghosting an e-ink panel leaves, and blends the screen
  like paper), Touch sizes (outlines the touch areas), and Reset.
- **Gestures:** tap, long press (hold an icon to see its name), swipe, and
  pinch (or Ctrl and scroll on a computer).
- Your own files stay in the browser and go away when you reload.

## Source of truth

The mockup is a design reference. The pixel source of truth is the spec in
DESIGN §7.7, together with the code that draws it: the views in
`crates/folio-app/src/views/` (`home.rs`, `sheets.rs`, `reader.rs`,
`screens.rs`), the widgets and icons in `crates/folio-app/src/kit/`, and the
touch areas each view records in `crates/folio-app/src/scene.rs`. Where the
mockup and the spec differ, the spec wins. The differences are listed at the
end of DESIGN §7.7.

## v2 (history)

`folio-v2.html` is the earlier UI, portrait only: folders up to 3 levels deep, Move,
the on-screen keyboard without Shift, and the toasts "Created", "Moved to" and
"Deleted". Full GC16 refresh everywhere, and toasts that stay until the next tap.
It needs network for the Tailwind CDN. Kept to show how the UI got to v6.

## v1 (history)

`folio-v1-ui.html` is the first UI: a flat library with Recent and A to Z sorting,
a fixed PDF page view, no folders, no landscape and no pan. `ui-review.html`
comes from the same round. Kept for the same reason.
