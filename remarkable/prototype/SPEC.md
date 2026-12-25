# Folio for reMarkable 2: screen spec (v2)

Source of truth for looks: `folio-rm-v2.html`. Hash: `#screen=home&state=hindi&bare=1`.
Screens: read, home, books, contents, notes, spread, pdf, closed.

## Common

- Page 1404x1872 px, 226 ppi. Two pages: 1872x1404. 1 pt = 3.14 px. Positions are x, y from top left.
- "36/52" means font size 36 px, line height 52 px. Sizes: 25 = 8.0 pt, 28 = 8.9, 31 = 9.9, 34 = 10.8, 36 = 11.5, 40 = 12.7, 52 = 16.6, 60 = 19.1, 74 = 23.6, 164 = 52.
- Serif = Noto Serif (Regular, Bold, Italic); Hindi = Noto Serif Devanagari. Sans = Noto Sans, Noto Sans Devanagari. Tools, buttons and typed notes are Sans; all else is Serif.
- Hindi is never italic: use Regular where English is italic.
- Grays (0 black, 255 white): ink 0; second text 68; thin rules, ribbon, marked ticks 85; mark fill 204; live stroke 187. Ornament lines 119 are decoration only.
- No rotation, blur, transparency, animation or scrolling.
- Too long: cut at a word and end with "…". Line limits are given per item.

### Buttons (every screen, one component)

- Size: 100 px high (the Home Continue button is 116), corner radius 28, 5 px outline, white fill, bold Sans label 33 px, solid icon 44 px with a 16 px gap. Icon-only buttons are at least 100 px wide. The touch area is exactly the drawn rect.
- Styles: Normal (above); Main action solid black with a white label and icon; Selected outlined with a thick bar (6 px) under the label; Pressed inverted (black, white label); Unavailable dashed outline with a gray 85 label and icon, and no touch area.
- Fixed order on every screen: far left Home (Close on Home itself), then Back, then the tools in their usual order, and value controls at the right (Previous / page label / Next, PDF - / level / +, reader A- / A+). Icons are solid and heavy (filled house, book spines, pencil, list, pages, margins, map, thick +, -, x and tick); Previous is a filled triangle, Back a heavy arrow, and Next's triangle sits after its label. Rows start at x 40 with 28 px gaps across to 1364 (two pages: to 1832). Buttons share spare width equally (equal widths when the widest fits); a crowded row falls back to short labels (Prev, Back, Add, Show/Trim), then to icons alone, then to a narrower gap and narrower buttons, so a row never overlaps or leaves the margins in any language or state.
- The bottom strip box: 0,1724 1404x148 (two pages: 0,1256 1872x148), white with a 3 px top line. Buttons at y 1734. On Reading and Two pages the strip also has an info line (Sans 25/36 gray 68 at y 1733: chapter left at x 64, "Page 8 of 14" right at x 1340) and the buttons sit at y 1768 (spread: top + 44); the strip is hidden there until called, and always shown elsewhere. Paged lists show Previous, "1 of 5", Next at the right; an unavailable Previous/Next is dashed and keeps its space.
- Dialogs use the same buttons 100 high: quote panel Remove / All notes (Normal) and Done (Main); the Undo button (Normal, undo icon); Add books Try again / Open again (Main).

## Start

Opening Folio goes to Home, with the sky rising once (4 steps, about 0.4 s). The last book leads it; Continue opens it at its page. No book yet: Home, first run.

## Home

| Item | Position | Style |
|---|---|---|
| Scene | 0,0 1404x690, full width | embedded PNG, decoded once; morning picture 06:00-17:59 local time, night picture otherwise. Chosen when Home is drawn; the hour passing never redraws Home. The picture already carries the "Folio" lettering |
| Lead block | y 732 to 1202, margins 64; one touch area over the whole block | continues the book (tap anywhere on it, cover, text or Continue) |
| Cover | left, vertically centred with the text block | black frame 4 px; at most 420x462, wide covers (wider than tall) at most 560x462. From the book: an EPUB cover, or a PDF's first page rendered by folio-pdf at its own shape. Scaled covers are cached on disk in the state folder (keyed by path, size and mtime, written atomically, bounded to 6 MB / 32 files, corrupt entries ignored, "no cover" remembered); Home draws the generated cover first and fills real covers in one at a time from the idle path, presenting Home once more when the last lands. A damaged, encrypted or failing book falls back to the generated cover |
| Generated cover (no cover) | 330x462 | black ground, white arch inset 9% (semicircular top, small foot corners), title Bold centred in the arch at the largest size that fits 6 lines and whose longest word fits whole (words are only split at the smallest size), and a lotus 56% as wide as the cover at its foot (bottom 9%): five petals from one base point, the centre petal filled gray 187, others white, black outline. Used for the lead book and every shelf book |
| Title | right of the cover (48 px gap) to x 1340 | Bold Serif 78, line 1.12x; Hindi/Marathi up to 120, line 1.25x. Shrinks by 4 to at least 54 until it fits 3 lines and the whole block fits 470 px; then 3 lines at most with an ellipsis |
| Author | under the title (+8) | Italic 42/52, 1 line (Hindi upright) |
| Place | under the author (+14) | Regular 34/44, 1 line: chapter and page, e.g. "Chapter Seven, page 8" |
| Progress bar | +16 under the place, 26 high | radius 13; gray 187 track, ink read part |
| Continue | +26 under the bar, full text width, 116 high | Main button (solid black, white bold label, no icon) |
| Shelf heading | 64,1226 | Bold 42/56: "Pick up again", or with no other book "Your shelf is waiting for more books" |
| Shelf books | standing on the line at y 1662; up to five other recent books (opened first, then unopened) | each at most 300x350 (generated 220x320), black frame 3 px, 26 px gaps; all scaled by one factor so the row always fits inside the margins. Each drawn cover is its own touch area |
| Shelf line | x 40, y 1662, 1324x18 | solid black, radius 4 |
| Bottom row | y 1734, 100 high, x 40 to 1364, gaps 28, equal widths | Close (x icon), All books (shelf icon), Add books (+ icon) - see Buttons |

### Home states

- First run (no books at all): the scene stays. "Your first book goes here" Bold 76/88 at 64,760; help text Regular 36/54, width 1000, at 64,880: "Send it from your phone over Wi-Fi. Or copy an EPUB or PDF file into the books folder over USB, then tap Look again."; a black Add books button at 64,1090, 520x100 and a normal Look again button beside it at 612,1090; then the empty-shelf heading and line, and the usual bottom row (All books opens the empty list).
- One book: the shelf heading reads "Your shelf is waiting for more books" over the empty shelf line.
- A book that fails to open still leads Home (generated cover from its title) and its Continue tap shows why.

## All books

- "All books" Bold 60/80 at 112,76. Sort words right-aligned at 1292, y 66, each 100 high, at least 110 wide, Sans 29; the chosen one is Bold with a 5 px line under it.
- Rule 3 px at y 196, x 112 to 1292. 11 rows of 136 px, 2 px gray 85 line under each. The row is the touch area.
- Title Regular 40/58, 1 line; author Italic 29/44 gray 68; right: "71%", "New" or "page 1 of 3", Regular 29.
- **Shelves** (folders in `books/`) come first, by name, then the loose books. A shelf row: name, "26 books" in Regular gray 68, a 40 px chevron at the right. Tap opens it; the title is then its path ("Hindi, Stories") and the strip has Back (one level up). Sorting is for the books in it. The open shelf is remembered until Folio closes.
- Sorting: recent; title without The, A, An; author by last word. Latin before Devanagari.

## Reading

- Body 34 px (10.8 pt), line = size x 1.48 rounded (50); Hindi x 1.62 (55). A− and A+ change it by 3 px, from 28 to 49.
- Text box: width 1080 ALWAYS (about 62 characters), y from 120, height = whole lines within 1580. Justified, hyphenated (English). Indent 1.4 em, none after a chapter title. No space between paragraphs.
- **Two positions, one measure.** No mark on this page: x = 162 (centred). One or more marks: x = 56, and the margin is used. Only x changes. Line breaks and page breaks are computed once from width 1080 and must never depend on marks.
- Chapter start: new page. Name 0.88 em gray 68, one line; title 1.6 em, line 1.5 lines high; one empty line.
- An initial (or the big Hindi word) needs a first paragraph of at least 3 (2) lines; a shorter one is plain text. The initial is never smaller.
- Picture page (a chapter that is one picture and at most 600 characters): the picture fills what the text leaves, up to 1348 wide, both centred on the page. Logos (up to 480 px) keep their own size.
- Initial, Latin: square of 3 lines minus 14 px (136), 8 px down, 20 px to its right; the first 3 lines are indented by 156. Outer frame 4 px, inner frame 2 px at 7 px in; level lines 2 px gray 119 every 8 px; the letter Bold at 0.76 of the square, centred, baseline at 0.77, first drawn with a 7 px white edge, then in ink. An opening quotation mark is left out. No letter A to Z at the start: normal text.
- First word, Hindi: Bold at 1.75 em on the same baseline; line height does not change. Never cut a letter out.
- Margin: x 1150, width 230. A 5 px ink bar, 15 px gap, text at x 1170: quote Italic 25/37, or the typed note in Sans 25/37. 4 lines at most. Its top is the top of the mark's first line on this page. If two would touch, the later one moves down (176 px from top to top). Leave it out if it would start below y 1600.
- Progress: y 1796, x 162 to 1242 in both positions. Line 2 px gray 85; a 2 px by 24 px ink tick at each chapter start; 8 px ink up to the end of this page. Scale = pages. More than 60 chapters: leave out the ticks.

### Touch

Top 110 px or bottom 148 px: show the strip. Otherwise left third: back; right two thirds: next. On a mark or margin note: quote panel. When the strip or panel is open, a tap on the page closes it.

### Marking

- Live stroke: gray 187, 36 px. On lift: if the stroke is lower than 1.3 x the text size it is one line, so use its average y and its two ends. Else use the first and last points. Take the nearest word to each (vertical distance counts 4 times). Mark all words between, spaces too. Join marks that overlap.
- Undo: button 1168,(top of the mark) 200x100, 3 px outline, in place of that mark's margin note. It goes at the next tap or page turn. No room, after Remove, or on Two pages: bottom right, right edge 1242 (1760), 24 px from the bottom, over a shortened progress line. Never over text.
- Quote panel: from the bottom, full width, white, 3 px top line, padding 36 162 40. Quote Italic 38/58, 6 lines at most; note; "page 8" gray 68; buttons 100 high: Remove, All notes, Done (black).

## Contents

- Book title Bold 60/80 at 112,76, 1 line. First stop y 270. Rows evenly spaced: 122 px if over 8 chapters, else 176. 12 rows a page; open on the page with the current chapter.
- Stops: x 286 (even index) or 314 (odd), radius 15, 5 px ink outline; filled ink up to and including the current chapter, white after.
- Line from stop i to i+1: cubic, control points at 1/3 and 2/3 of the row, both moved 48 px left (even) or right (odd). Read: 8 px solid. Ahead: 5 px, dash 5, gap 11. After the last chapter: half a row, straight. A page that is not the first starts with a 60 px straight lead-in.
- You are here: t = (word − chapter start) / chapter words. Split the curve at t: solid before, dashed after. From that point a 3 px line runs left to x 212, up 52; flag triangle 212,-54 212,-22 176,-38 filled; "You are here" Italic 26, right edge x 200, baseline +10. It is LEFT of the line, so it can never touch a chapter name.
- Marked passage: 40 px wide, 7 px thick gray 85 dash across the line at its own t, kept within 0.20 to 0.86.
- Names: x 380, width 832 at most, Regular 37/48 (Hindi 37/54), 2 lines at most, centred on the stop; current one Bold. Page number right-aligned at 1292, Regular 33.
- Touch: 260 to 1292, full row height. Goes to the chapter start.

## Notes

- Title as Contents; "5 passages marked" 30/42 gray 68 at 112,160. List from y 226, 6 a page.
- Chapter: 3 px rule, name Bold 32/50. Quote Italic 35/52, 3 lines at most; note Sans 28; "page 8" 29 right. Row at least 100 high; tap goes there.
- None: "Draw over any line with the pen, and it will be kept here.", 36/54.

## Two pages (1872x1404)

Two columns 752 wide at x 112 and 1008, y 84, whole lines within 1150. Body is 3 px smaller. Gutter line x 935, 2 px gray 85. Page numbers are counted for this layout. Progress y 1318, x 112 to 1760. No margin notes. Turns by two.

## PDF

- View 1404x1724. Fit = largest scale with 28 px free on each side, on the trimmed page. Zoom 1.5, 2, 3 times that.
- Strip: the shared buttons - Home, Margins (constant label; Selected while margins are shown), Map (Selected while the page map is on), "Page 1 of 3", then − level + together at the right (− dashed and untappable at fit, + dashed at the top zoom). One tap area from each drawn button. Zoomed: page map 161x209, 28 px from the right and from the strip, 3 px outline, 5 px frame for the view; tap moves the view.
- Tap right two thirds: down by one view less 160 px, then right, then next page. Left third: the reverse.

## Add books (v3, approved by the owner, 2026-12-24)

Looks: `folio-rm-v3.html`. Hash: `#screen=add&state=receiving&view=tablet&bare=1`; `view=phone&phone=lost` for the phone.

### Ways in

- Home: "Add books" at the right of the bottom button row (see Home).
- All books and every shelf: "Add books" in the strip (plus icon).
- First run: see Home.

### Screen

| Item | Position | Style |
|---|---|---|
| "Send books here" | 112,64 | Bold 74/88 |
| "Scan with your phone. It must be on the same Wi-Fi." | 112,164 | Italic 36/52; only when the QR code shows |
| Card | 112,250 1180x620 | outer line 4 px; inner line 2 px at 124,262 1156x596 |
| QR code | 190,328 464x464 | 33x33 modules of 14 px, black on white |
| Divider | x 720, y 296 to 824 | 2 px ink |
| Stamp | 1016,292 234x186 | 3 px edge with half-round bites, radius 6, every 16 px; picture 190x142, fill 221; small open book |
| Three address lines | x 750, y 520, 622, 724; 500x84 | Regular 34, 43, 43; 2 px gray 85 line under each |
| "Books can be sent only while this page is open." | 112,882 | Regular 28, gray 68 |
| Rule | x 112 to 1292, y 950 | 3 px ink |
| "Just arrived" | 112,966 | Bold 52/70 |
| Books | from y 1050, 5 rows of 128 | below |
| Strip | as everywhere | Home, Done, All books; pager at the right if over 5 |

- Lines read "On your phone, open", "<address>:<port>", "Code 4821". The longest address (21 characters) must fit 500 px.
- QR text: `http://<address>:<port>/?k=<key>`, where the key is 22 letters and trades for the cookie (below); the page clears it from the address bar at once. Version 4, level M, byte mode: 62 bytes at most; the longest address with its key needs 54, so version 4 (33 modules) is the size to draw, at 14 px a module. Any mask is allowed. Keep white around it. Never scale the finished picture.
- Row: title Regular 40/56; below, Italic 29/44 gray 68 "author, on shelf Hindi, Stories" ("on shelf" upright; no shelf: author only); right "New" 29. Newest first. The row is the touch area and opens the book. 2 px gray 85 line under each row.
- Done goes back to Home or All books, whichever opened this. Leaving in any way stops the server. The list is empty again next time.

### States

- Starting: card without QR, divider and lines; "Getting ready…" Bold 52/70 at 176,470; "This takes a few seconds." 36/54.
- Ready, nothing yet: "Nothing yet. Each book you send will appear here. Tap it to start reading." 36/54, width 900.
- Receiving: first row has the title, "60%", and a progress line in place of the author (2 px gray 85, 8 px ink). Redraw only at the start, at 20, 40, 60, 80%, and at the end. Not tappable.
- Refused: file name, reason in Italic, right "Not added". Not tappable. A file the phone refuses itself never appears here.
- The next three use the card for a message at x 176, y 380, width 800, and a black button 100 high. The stamp and the arrived books stay.
  - No Wi-Fi: "Turn it on in reMarkable’s own settings, then come back." Try again.
  - No space left: "Remove something from the tablet, then try again. Books that arrived are safe." Try again.
  - This page is closed (10 minutes without a page load or upload byte): "Nothing came for 10 minutes, so Folio stopped listening. Books that arrived are safe." Open again.

### Phone page

`phone-upload.html` is the page to serve, without its FAKE SERVER block. One file, no other request for looks. Paper #fdf8ef, ink #17120f, red #8f272b; dark mode has its own set. All sizes in rem, so it follows the phone's text size.

- Requests (cookie `folio` on each, set by the server after the QR key or the typed code): `GET /api/shelves`, `GET /api/alive` (every 15 s, must not count as activity), `PUT /api/book?name=&shelf=` with the file as body. Replies are listed in the page. `POST /api/code` with the 4-digit code as the body answers 204 and sets the cookie; five wrong codes close the session. `/` itself needs no code and shows nothing private.
- Opened by QR: the key comes after `?k=` and the page clears it from the address bar at once, so it is not left in the address or the history. Goes straight to Ready.
- Opened by address: "Type the 4-digit code from your tablet", Continue. Wrong: "That is not the code. Check the tablet and try again."
- Shelf: the phone's own list, "No shelf" first, nested ones as "Hindi, Picture Books". New shelf: a name field, Add shelf, Cancel. The folder is made when the first book arrives. The tablet must check every name again.
- Files go one at a time: Waiting, 60%, "✓ On your tablet", "Not sent". Heading: "Sending 2 of 3", then "3 books are on your tablet"; the red area then says "Send more".
- Refused: "Folio cannot read this kind of file", "This file is damaged or locked", "This file is too big for Folio". The others go on.
- Same name on that shelf: "You already had this name, so both are kept. This one is “Heidi (2)”."
- No answer: "Your tablet is not answering. Open Add books on your tablet again. Check that both are on the same Wi-Fi." Try again sends what is left; the file that was cut off starts again.
- No space: "No space left on your tablet. Remove something from the tablet, then try again." Try again.

## Shelves (v3, approved by the owner, 2026-12-24)

- A shelf is a folder in `books/`. All books shows shelves first, by name, then the books on no shelf. Sorting changes the books only. 11 rows of 136 px a page, shelves and books counted together.
- Shelf row: name Bold 40/58; under it the shelves inside, Italic 29/44 gray 68, 1 line; right-aligned at 1292, width 130, "25 books" Regular 29 (all books under it, at every depth); left of it, with a 40 px gap, the drawing.
- Drawing: 350x92. A 4 px ink board at y 84. One upright rectangle for each book, 32 at most, 2 px ink outline, standing on the board, ending 6 px from its right end. Widths repeat 9 12 8 10 14 8 11; heights repeat 62 54 70 58 66 50 74 60 68 56 64. Counting from 0: fill 68 when i mod 5 = 3, else 204 when i mod 7 = 5, else white.
- Open shelf: title "Hindi, Stories", Bold 60/80, width 760, 1 line. Strip: Home, Back (one level up), Add books, pager at the right. Shelves inside come first here too.
- An empty shelf shows "0 books" and the board alone.

## Buttons and the bottom strip (v4, awaiting owner sign-off)

Looks: `folio-rm-v4.html`. Where this differs from a section above, this one wins.

| Part | Rule |
|---|---|
| Pill | 84 px high in a 106 px touch area, corner radius 42, 3 px ink outline, white; padding 26; label Sans Bold 27 |
| Icon | one set, 24 grid, 2 units thick, drawn 36x36, 12 px before the label (after it in Next) |
| Chosen or main action | black fill, white icon and label |
| Disabled | label and icon gray 170, no outline, keeps its place, no touch |
| On black | outline and label white; chosen: white fill, black label |
| Segmented control | one pill 84 high, 3 px outline; the chosen part is black, radius 39 |
| Panel | destructive or cancel at the left end, main action at the right end |

Strip: 0,1724 1404x148 (two pages 0,1256 1872x148). 3 px top line. Info line Sans 24/32 gray 68 from y 1730, x 52 to 1352. Pills y 1766 to 1850, x 40 to 1364, 16 px between groups.

| Place | Holds |
|---|---|
| Far left, x 40, 170 wide | Home. On Home: Close (leave Folio) |
| Next, x 226, 170 wide | Back: "Page" (Contents, Notes), "Shelf" (inside a shelf), "Books" (Add books opened from there). Else empty |
| Middle, centred in what is left, 14 px between | in this order: Contents, Notes, Two pages, Trimmed / Full page, Minimap, All books, Add books. Only those that apply, without gaps |
| Right end, ends at x 1364 | Previous, "2 of 5", Next; or −, value, +; or A−, A+ (round ends 100 wide; value 92 wide) |

| Screen | Back | Middle | Right | Info line |
|---|---|---|---|---|
| Home | | All books, Add books | first run: Look again | date; number of books |
| Reading | | Contents, Notes, Two pages | A−, A+ | chapter; page |
| Two pages | | Contents, Notes, One page | A−, A+ | the same |
| Contents | Page | Notes | pager | "Contents"; "You are on page 8" |
| Notes | Page | Contents | pager | "Notes" |
| PDF | | Trimmed / Full page, Minimap | −, zoom, + | title; page |
| All books, shelf | Shelf | Add books | pager | path |
| Add books | Books | All books | pager | "7 arrived" |

The phone page uses the same pill (2 px, rem sizes). New shelf: Cancel left, Add shelf right.

## Front page (v4, awaiting owner sign-off: the owner picks A, B or C)

All three: the cover, title and Continue open the current page; every other cover opens its book; no Close at the top; strip as above. Titles: the largest size in the list that fits, then "…". Progress: 18 px high, ink on gray 187 (white on 85 on black).

**A, magazine.** Cover fits 56,56 640x900, centred. Black box 740,56 664x136, "Folio" Bold 108 white at x 772. Title x 772, y 222, width 576, Bold 88, 80, 72, 64, 56, 48, 3 lines (4 if over 44 characters). Author Italic 34/50. Passage Regular 30/44 from 84 px under the title, whole lines to about y 760, with a 118 px black square initial (Latin only); left out if under 3 lines. Progress y 806; place Sans 27; Continue y 852, right end 1348. Black band 0,1008 1404x276: quote mark Bold 240 gray 170, last quote Italic white 54/74 (44/62 from 70 characters), 3 lines. Shelf: 5 places of 226x340 from x 64 to 1340, covers standing on y 1682, board 16 px.

**B, reading room.** Drawing 0,0 1404x652, taken from `scene()` in the prototype: rectangles, polygons, circles and curves only. It has three tone sets by local time: morning 5 to 16, evening 16 to 19, night. Draw it once for each time of day and keep it as an image. Open book (as in v2) at 40,676. Title x 896, y 676, width 460, Bold 68, 58, 48, 42, 4 lines; author; place y 1094; progress y 1144; Continue y 1196. Shelf: 6 places of 190x280 on y 1690. A PDF shows its first page in place of the open book.

**C, cover wall.** Black 0,0 1404x1724. Current cover fills 0,0 900x1240 (cropped, centred). "Folio" Bold 164 white at 920,22. Eight covers 212x331, cropped, at x 920 and 1152, y 206, 557, 908, 1259. Title 40,1258 width 830, Bold 96 to 50, 2 lines; Continue (white) y 1610; progress 300,1658 1064 wide.

### States

- No marks: a pen icon and "Draw over any line with the pen. The words you mark will be kept here." (A only.)
- One book: A and B: a dashed place with + "Add books" and "There is room on this shelf. Send more books from your phone." C: pattern tiles fill the wall.
- First run: "Your first book goes here", "Send it from your phone, or copy it over USB."; Add books is the black button.

### Covers

- Real: make each size once when the book arrives, never scale at drawing time. Steps: gray; fit or crop; stretch levels (cut 2% at each end); light sharpening (radius 1.2, 70%); 16 grays with Floyd-Steinberg error diffusion. Sizes: fit 640x900 and 232x325; crop 900x1240 and 212x331. Frame 3 px ink.
- No picture: drawn from the title. Grid 300x420, scaled. h = 7; for each character h = (h x 31 + code point) mod 2^32. Tones h mod 5, pattern (h >> 4) mod 8: see `TONE` and `PAT`. Title Bold 52 (Hindi, Marathi 56) and down by 4 until it fits 264x128, at x 18 in a plain top area of 166; 6 px rule; author 19 on a 42 px foot.

## List screens (v4, awaiting owner sign-off)

- Contents, Notes, All books, shelves: black head 0,0 1404x176. Cover fits 104x144 at 112,16 (not on All books). Title Bold 60/84 white at x 244 (112 without cover), y 28; one line 28/40 gray 221 at y 114. Sort control at the right, y 46.
- Lists start at y 186 (books), 206 (notes); first stop of Contents y 276.
- Book rows: cover fits 88x122, 28 px gap, title Bold 40/58. Notes: a 12 px ink bar at the left of each quote, 34 px gap; chapter Bold 36/54.

## PDF gestures (v4, awaiting owner sign-off)

- Zoom 1 (Fit) to 3. Buttons go to the next of 1, 1.5, 2, 3. A pinch stops anywhere; under 1.05 it becomes Fit. The point between the fingers stays in place. Start distance at least 20 px.
- Bubble while the level changes and 0.7 s after: 572,96 260x120, radius 60, black, Sans Bold 54 white, "1.75×".
- Zoomed: one finger drags the page after 24 px. A tap moves on by one view less 160 px. Fit: a swipe over 120 px, mostly sideways, or a tap turns the page. Double tap within 300 ms: 2× at that point; again: Fit.
- Minimap: 1215,1487 161x209, 3 px outline, view frame 6 px. It shows when zoomed or moved and goes after 4 s; the Minimap button (black while on) keeps it, also at Fit. A touch or drag inside it centres the view there.

## Version 6 (awaiting owner sign-off)

Looks: `folio-rm-v6.html`, hash `#go=ws.split&bare=1&look=0` (names: the buttons under "Every screen"). Built on v5, which was never written up here. Where this differs from a section above, this one wins. Shades of gray only: the panel has no colour.

**Gone:** two pages, the leaf and all other page-turn movement, writing in books, notes in the margin, note cards.

**Movement.** v5 had 22 animation calls, v6 has 4: the cover that opens (3 steps), Sweep if chosen, a sent book landing on the pile, the sky when Folio starts. Every other change is one update.

### The bar and its submenus

Six equal places, 156 high, at the bottom, the same in books and PDFs: Home, Contents (Pages in a PDF), Bookmarks, Highlights, Text, and last Rest (book) or Write (PDF). A submenu opens above the bar in one frame: title left, close right, body, bar. The open place is black; tapping it again goes back to the tools.

### Bookmarks

- Make: tap the ribbon, top right, touch area 180x150. Outline = not kept, black and longer = kept. Tap again to take it out. Also "Bookmark this page" in the tools and in Bookmarks.
- Find: the four nearest are buttons in the tools; all are in Bookmarks with page, chapter and first words; black tabs on the page edge; small ribbons on the line and in Contents.
- Kept as chapter and first word of the page, so they survive a change of text size. In a PDF, by page; they move when answer pages are added or removed before them.

### Highlights

In a book the pen only highlights, snapped to words. Outside the text it does nothing. Tap a highlight to remove it.

### Text

Same rows in the same places for books and PDFs. A row a PDF cannot change says "Set by the PDF".

| Row | Book | PDF |
|---|---|---|
| Quick set | Most on a page, Balanced, Easy to read | Fill the screen, Balanced, Easy to read |
| Size | 8 sizes | 1, 1.25, 1.5, 2, 3, 4x |
| Letters | Book, Clear, Kids | set by the PDF |
| Darkness | Normal, Darker | the same |
| Lines | Super compact 1.2, Compact 1.33, Normal 1.47, Relaxed 1.65, Wide 1.86 (Hindi, Marathi +0.16) | set by the PDF |
| Margins | Thin 44, Normal 104, Wide 202 px | Thin 14, Normal 56, As printed. Remembered apart from books; starts as Thin |
| Paragraphs, Right side | Indented / Space between, Even / Ragged | set by the PDF |
| Page turn | Still (default), Sweep | the same |
| Last rows | Page edge, Bottom line: Shown / Hidden | While writing: Print turns gray / stays black |

### Finding PDF margins

1. Find the rows of ink on each page and join them into bands.
2. Drop a band under 60 units high at the top or bottom only if it stands more than 30 units apart and at the same height on another page (page number, running title).
3. All pages share the widest width and one scale, so letters keep their size from page to page.
4. Writing outside the box makes the box larger at the next opening. Nothing written is ever hidden.

The prototype measures its own page elements. The tablet must do this on a small rendering, ignore specks from scans, and leave out single odd pages (wide tables) when it picks the shared scale.

### Worksheets: write, add answer pages, export

- Write opens a 124 px bar at the top, away from the hand: Done, Pen, Highlight, Eraser, three pen sizes, Undo, page before, page after, Add page. While it is open a hand on the glass does nothing; pages turn only with the buttons; two fingers zoom.
- Pen 5, 8 (default) or 13 units on a 1240 wide page; highlighter 36, straightened when level. The eraser takes whole strokes, never print. Print is drawn at half strength while writing, so the answer stands out from it.
- The pen also writes when only reading a PDF; Undo and Writing tools then appear.
- Answer pages: Lined, Squared or Blank, 1 to 4 at a time, after this page or at the end. On the last answer page the "next" button becomes New and adds one more of the same paper.
- Show question: the question page is held in the upper 650 px, the answer page below. Both can be written on. Arrows move the question; Top and Bottom move the answer page.
- Done offers Export, Close, Keep writing. Export: questions and answers, or answer pages only; print black or gray; one PDF to the phone by QR code, and in the `exported` folder.
- The PDF that was sent is never changed. Writing is stored beside it. Clear writing (hold the book) empties the worksheet for another try.

### To prove on the tablet

Pen delay over a gray PDF page, palm on the glass during Write, whether half-strength print reads well, margin finding on scanned school PDFs, and writing the strokes into an exported PDF.
