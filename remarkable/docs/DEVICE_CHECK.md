# First check on the reMarkable 2

What a computer cannot show. About 15 minutes. Install as the kit's `README.md`
says, and keep the cable in for the first start. Note what is wrong with the
step number; a photo helps. Your books, places and notes from before are kept.

Stop and go back at any time: five fingers on the screen for 2 seconds, or
`bash stop.sh` on the computer.

## Start and stop

1. [ ] `bash install.sh` ends with "installed to /home/root/folio".
2. [ ] `bash run.sh`: Folio shows a screen within a few seconds.
3. [ ] Home shows the book you read last. Continue: its old place, and its old
       highlights are in the menu.
4. [ ] Home, Close Folio: the tablet's own screen comes back, and works.
5. [ ] Start again. Five fingers for 2 seconds: the same.

## The panel

6. [ ] Ten page turns: quick enough? Old letters shining through?
7. [ ] Menus open and close cleanly, with no gray left behind.
8. [ ] Pressing a button shows at once that it is pressed.
9. [ ] Gray parts (highlights, covers) look right, small text is sharp.

## Pen and hand (use a copy of a worksheet)

10. [ ] A PDF, Write: ink follows the pen, in all three widths, and does not
        jump or vanish when you lift it.
11. [ ] Highlighter, eraser and Undo.
12. [ ] Write a few lines with your hand resting on the glass: no page turn, no
        stray marks.
13. [ ] In a book, draw over a line with the pen: it is highlighted.
14. [ ] Two fingers zoom a PDF, one finger moves it.

## Wi-Fi

15. [ ] Add books: the phone opens the page from the code and sends an EPUB and
        a PDF. Both can be opened.
16. [ ] Write on a worksheet, Done, Export: the phone gets the PDF, with the
        writing in it.

## Longer use

17. [ ] `bash enable.sh`: five fingers held still for 1.5 seconds start Folio.
        Restart the tablet; it still works.
18. [ ] On the charger, leave it alone for 10 minutes: Folio ends and the
        tablet's own screen is back.
19. [ ] An hour of reading: how much battery does it use?

## Sleep

`bash run.sh -- --sleep-test 30 --sleep-seconds 30` (the cable may stay in):
sleeps after 30 s idle and wakes itself 30 s later. Read
`/home/root/folio/state/folio.log` afterwards (lines `sleep: ...`).
The computer may lose the connection when the tablet sleeps; Folio goes on.

20. [ ] Open a book and wait: after 30 s the rest screen shows, the tablet
        sleeps, and by itself it comes back to the same page. Touch and pen
        work. Leave it: it sleeps again after 30 s; after six such wakes Folio
        ends.
21. [ ] Start again. Press the power button by hand: it sleeps at once. Press
        again within 30 s: it wakes to the same page and stays up (the log says
        "woken by the power button"; if not, note that).
22. [ ] Start without the test options and unplug. Press the button: it sleeps.
        Press: it wakes. Leave it 5 minutes: it sleeps by itself.

## How long things should take

Estimated, not measured: instructions of the ARM program counted in an
emulator, at 0.5 to 0.9 instructions per cycle and 1.0 to 1.2 GHz, so 1 to 2
seconds for a thousand million. The panel's own time comes on top.

| What | Million instructions | Estimate |
|---|---|---|
| Page turn in a book | 25 to 30 | under 0.1 s |
| A menu, the tools | 45 to 100 | 0.1 to 0.2 s |
| New text size, first page | 120 | 0.1 to 0.3 s |
| Start, Home | 100 to 200 | 0.1 to 0.4 s |
| PDF turn to a page made ready | 5 | under 0.1 s (a tap near a side turns at once; nearer the middle it waits 0.3 s for a second tap) |
| Scan of 150 dpi, a new page | 660 | 0.6 to 1.3 s |
| Colour scan of 300 dpi, a new page | 2350 | 2 to 5 s |
| Colour scan of 300 dpi, opened the first time | 5600, drawn again at 11250 | 5 to 11 s, then up to 22 s |
| Undo on a page with 600 long strokes | 1400 | 1 to 3 s |

The first time a library of some hundred books is there, covers are made in the
background for some minutes. Folio stays usable.

If a step is far slower than this, send the log (kit `README.md`, "When
something is wrong") and the name of the step.
