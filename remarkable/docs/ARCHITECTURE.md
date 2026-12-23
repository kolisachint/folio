# Architecture

Two programs run on the tablet:

- `folio-shell` (C++, Qt Quick, `remarkable/shell/`): owns the screen, touch
  and pen. Draws live ink. Starts the core and quits when the core ends.
- `folio-remarkable` (Rust, static musl, `crates/folio-remarkable/`): library,
  parsing, layout, notes. Never opens a device file.

`folio-remarkable` depends on `folio-doc`, `folio-parse` and `folio-layout`
only. It must not depend on `folio-app` or `folio-hal`: that keeps the Kindle
suspend code out of it by construction. CI checks both facts.

## Start-up

The shell creates a private directory (mode 0700) under `$XDG_RUNTIME_DIR` or
`/run`, with a frame file and a listening unix stream socket in it, then
starts the core with:

- `FOLIO_SOCKET`: socket path
- `FOLIO_FRAME`: frame file path
- `FOLIO_ROOT`: data folder, default `/home/root/folio` (books in `books/`,
  state in `state/`)

The frame file is exactly `width * height` bytes: 8-bit gray, 0 black, 255
white, no padding, top-left first, portrait 1404x1872. Both sides map it
shared.

## Messages

Every message is 32 bytes, little-endian: eight 4-byte fields. Field 0 is
the type (u32); fields 1 to 7 are i32 and are 0 when unused. An unknown type
is ignored. A short read or a wrong version ends the session.

| Type | From | Name | Fields 1.. |
|---|---|---|---|
| 1 | core | HELLO | version (1) |
| 2 | shell | READY | version (1), width, height, ppi (226) |
| 3 | core | PRESENT | seq, x, y, w, h, mode (0 content, 1 full clean, 2 fast UI) |
| 4 | shell | PRESENTED | seq |
| 5 | shell | TOUCH | phase (0 down, 1 move, 2 up, 3 cancel), id, x, y, time ms |
| 6 | shell | PEN | phase (as TOUCH), x, y, pressure, time ms |
| 7 | core | INK | enabled (0/1), x, y, w, h: where the shell may draw live ink; style (0 pen: black, 4 px; 1 highlighter: gray 200, 36 px, only ever darkens) |
| 8 | core | QUIT | 0 |
| 9 | shell | STOP | 0: save and exit; the shell waits up to 5 s |

## Frame rule

The core writes the frame, sends PRESENT, and does not touch the frame again
until the PRESENTED with the same seq. The shell copies the rectangle out of
the frame before it sends PRESENTED, so PRESENTED means "copied", not "visible
on the panel". A PRESENT over live ink replaces it. The shell clips every
rectangle to the page. A PRESENT that clips to nothing copies nothing but still
gets its PRESENTED.

While the pen is in range, and for 500 ms after, the shell sends no new touch
downs and cancels any touch in progress. PEN is sent only for real contact:
BTN_TOUCH alone is not trusted, so pressure and height above the page must also
pass thresholds (a worn tip sticks pressed and reports full pressure in the air). Five
fingers held for 2 s quit the shell, whatever the core does.

## Ways out

Only `xochitl` puts the tablet to sleep (its own timer), and it is stopped
while Folio runs. So Folio must always end and give it back:

- Idle exit: after 30 minutes with no touch or pen contact
  (`folio-shell --idle-minutes N`, 0 = never) the shell quits normally: STOP,
  the core saves, exit 0. A hovering pen does not count as contact.
- Five fingers held for 2 s. This needs only the shell's GUI thread.
  A hung core cannot block it: the finger count is taken before anything is
  sent, sends never block (bounded queue), and the shutdown waits are bounded:
  0.2 s to flush STOP, 5 s for the core, 1 s after terminate, 1 s after kill.
- Watchdog: the GUI thread pings systemd every 15 s (`WatchdogSec=60`). If it
  hangs, systemd kills the shell.

In each case the unit's `ExecStopPost` starts `xochitl` again.

## Milestones

1. Read: book list, open EPUB, Markdown and text, turn pages, text size,
   remember the place. Pen ignored.
2. Highlight: pen stroke over text marks the words; stored as text position
   plus quote.
3. Open-book mode (landscape, two pages) and PDF. PDF needs `book.rs` moved
   out of `folio-app` into a shared crate first.
