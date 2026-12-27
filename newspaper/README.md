# The Weekly Folio

The week's news as one newspaper for the reMarkable 2: one PDF, the size of the
screen, always the same file. A refresh gathers the news again and replaces it.

    ./newspaper/refresh              # make it and copy it to the tablet (USB)
    ./newspaper/refresh --no-send    # make it only: newspaper/out/
    ./newspaper/refresh --open       # and open it on the Mac
    ./newspaper/refresh --layout-only  # set the last news again, after a change to paper.typ

The first time, have the tablet on USB: that also tells it where to ask for the
next paper. It needs `uv` and the internet.

## Refresh over Wi-Fi

    ./newspaper/serve --install      # once: the Mac answers the tablet, from every login
    ./newspaper/serve --uninstall

Tap **Refresh** on the front page. Folio turns Wi-Fi on, finds the Mac on the same
network, takes the new paper and turns Wi-Fi off. The Mac gathers the news and
sets the pages, so the tablet only downloads one file of about 6 MB.

| When | What happens |
|---|---|
| Refresh is tapped | A new paper (the same one within 10 minutes). Wi-Fi may be off in the tablet's settings: the tap is your leave |
| Once a day, on Home or in the paper | The same, without a word, if Wi-Fi is on in the tablet's settings and the battery has 20 % |
| No Wi-Fi, the Mac is off or asleep | The old paper stays. By itself Folio tries again after 3 hours |
| Sleep, or the power button | The refresh stops, Wi-Fi goes off, the tablet sleeps. It never wakes for news |
| Add books or Export is opened | The refresh stops; they get Wi-Fi |
| Folio ends, crashes or restarts | Wi-Fi is given back as it was; a half paper is thrown away |
| You are past the front page, or writing | The new paper waits until you tap Refresh or open it again |

The rules are in `crates/folio-remarkable/src/app/paper.rs`, each with a test in
`app/tests.rs` ("newspaper").

## Three sizes of text

The file has the whole paper three times: `sizes` in `paper.toml`, in points. The
three letters at the top of every page open the same story in another size, at
once and without Wi-Fi. Photographs are in the file once, so this costs about
1 MB. From 14.5 points a page has one column. Folio takes every page with the
Refresh link as the start of a size: it counts pages and stops turning within
that size, and opens the next paper in the size that was read last.

## Changing it

Everything you can choose is in `paper.toml`: the mix of languages, sections,
feeds, subjects to search for, words to favour or never print, text size, city.
It is made to be changed by prompt. For an agent:

- "More Marathi": `[mix]`. The numbers are shares of the full stories.
- "Add a section on X": a `[[section]]` with `search = ["X"]`, or `feeds`.
  Check that a feed answers and is fresh before you add it.
- "Less of Y": `never` in `[taste]`; "more of Z": `more`.
- Then run `./newspaper/refresh --no-send`, read the log (a feed that failed says
  `FAILED`), and look at the pages before sending.
- A new language also needs its few words in `tongues` in `paper.typ`, and a
  font in `fonts/` if it has its own script.

| File | What it does |
|---|---|
| `paper.toml` | What is printed |
| `paper.py` | Gathers, picks, reads, sets, sends |
| `paper.typ` | How it looks (Typst) |
| `serve.py` | Gives the paper to the tablet over Wi-Fi |
| `fonts/` | OFL fonts; Devanagari comes from `../assets/fonts` |
| `out/` | The paper, the week's headlines so far, a cache. Not in git |

## Good to know

- **The week fills up.** Feeds hold a day or more of news. Every refresh adds to
  `out/seen.json`, which keeps seven days, so refresh every day or two. The Week
  (page 3) always has all seven days: it comes from Wikipedia's current events.
- **Reading like a newspaper.** Stories on the front page, the index, "See page"
  and the strip at the foot of every page are links. Folio follows them from the
  build with `Pdf::link_at`; older builds turn the page instead.
- **Margins.** The pages are made for the screen, 1404 x 1872, and Folio shows them
  as they are. In other PDFs it trims white margins.
- **Pen marks.** Folio keeps ink by file name and page number, so ink stays on its
  page number of the whole file when the news under it changes. Only in the
  smallest size does the puzzle stay on its page after a refresh.
- **For one reader.** The stories belong to their papers. Do not publish `out/`.
