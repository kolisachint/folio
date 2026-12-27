// The look of the newspaper. paper.py copies this beside paper.json and sets it.
// The page is the reMarkable 2 screen: 1404 x 1872 pixels at 226 dpi.

#let d = json("paper.json")

// The paper's own words, in each language it prints.
#let tongues = (
  english: (code: "en", go-on: n => [Continued on page #n], from: [From page 1], also: "Also this week", cut: s => [Shortened. The rest is at #s.],
    days: (:)),
  hindi: (code: "hi", go-on: n => [शेष पृष्ठ #n पर], from: [पृष्ठ 1 से], also: "इस सप्ताह और भी", cut: s => [संक्षिप्त। पूरी ख़बर: #s],
    days: (Monday: "सोमवार", Tuesday: "मंगलवार", Wednesday: "बुधवार", Thursday: "गुरुवार", Friday: "शुक्रवार", Saturday: "शनिवार", Sunday: "रविवार")),
  marathi: (code: "mr", go-on: n => [पुढे पान #n वर], from: [पान 1 वरून], also: "या आठवड्यात आणखी", cut: s => [संक्षिप्त. पूर्ण बातमी: #s],
    days: (Monday: "सोमवार", Tuesday: "मंगळवार", Wednesday: "बुधवार", Thursday: "गुरुवार", Friday: "शुक्रवार", Saturday: "शनिवार", Sunday: "रविवार")),
)
#let tongue(name) = tongues.at(name, default: tongues.english)
// Devanagari hangs marks above and below its letters and needs more air.
#let speak(name, body) = {
  if name == "english" { body } else {
    set text(lang: tongue(name).code)
    set par(leading: 0.72em, spacing: 0.72em)
    body
  }
}
#set document(title: d.name, author: "Folio")

// The whole paper is set once in every size, one after the other. Each is
// complete, and every page has a link to the same place in the others.
// Folio takes each front page (it has the Refresh link) as the start of a
// paper of its own, and stays in the size the reader chose.
#let edition(e, size) = [
#let base = size * 1pt
// Everything small grows with the text: sizes below are for text of 9.6 points.
#let k = size / 9.6
// Headlines grow less, and on the front page, which stays one page, hardly.
#let head-k = calc.min(k, 1.4)
#let front-k = calc.min(k, 1.1)
// Very large text needs the whole width.
#let cols = if size < 14.5 { 2 } else { 1 }

#let ink = luma(0)
#let soft = luma(70) // lighter grays turn to dots on e-ink

#let face(name) = (name, "Noto Serif", "Noto Serif Devanagari")
#let head(size, weight: 700, body) = {
  set text(font: face("Frank Ruhl Libre"), size: size, weight: weight, hyphenate: false, bottom-edge: "descender")
  set par(leading: 0.1em, justify: false, first-line-indent: 0pt)
  context { set par(leading: if text.lang == "en" { 0.1em } else { 0em }); set text(size: if text.lang == "en" { 1em } else { 0.9em }); body }
}
#let label(size: 6.6pt * k, fill: ink, track: 0.06em, body) = text(font: ("Libre Franklin", "Noto Sans", "Noto Sans Devanagari"), size: size, weight: 700, tracking: track, fill: fill, body)
#let small(most: 9, body) = text(font: ("Libre Franklin", "Noto Sans", "Noto Sans Devanagari"), size: 6.6pt * calc.min(k, most), weight: 500, fill: soft, body)

#let thin = line(length: 100%, stroke: 0.5pt + ink)
#let thick = line(length: 100%, stroke: 2.2pt + ink)
#let double = stack(spacing: 1.6pt, line(length: 100%, stroke: 1.8pt + ink), line(length: 100%, stroke: 0.5pt + ink))

// A place that links lead to: the front page, a section, a story.
#let spot(key) = [#metadata((e, key))#std.label("spot")]
#let find(key, e: e) = {
  let at = query(std.label("spot")).find(x => x.value == (e, key))
  if at != none { at.location() }
}
// Pages count from the front page of this size.
#let number(at) = at.page() - find("front").page() + 1
// The three sizes; a tap opens this very story in another one.
#let sizes = context {
  let mine = query(std.label("spot")).filter(x => x.value.first() == e and x.location().page() <= here().page())
  let on = mine.filter(x => x.location().page() == here().page())
  let key = if on.len() > 0 { on.first().value.last() } else if mine.len() > 0 { mine.last().value.last() } else { "front" }
  let a(n) = {
    let this = n == e
    let l = box(width: 28pt, height: 19pt, fill: if this { ink }, stroke: 0.8pt + ink, align(center + horizon,
      text(font: "Libre Franklin", weight: 700, size: 8pt + 3.5pt * n, fill: if this { white } else { ink }, top-edge: "cap-height", bottom-edge: "baseline")[A]))
    let to = find(key, e: n)
    if this or to == none { l } else { link(to, l) }
  }
  if d.sizes.len() > 1 { box(baseline: 5pt, stack(dir: ltr, spacing: 4pt, ..range(d.sizes.len()).map(a))) }
}
// The page is the screen, shown as it is. Folio draws its ribbon at the top
// right and its handle at the foot: both are left free.
#let (side, head-room, foot-room) = (9pt, 33pt, 37pt)
#set page(
  width: 447.3pt,
  height: 596.4pt,
  margin: (x: side, top: head-room, bottom: foot-room),
  footer-descent: 5pt,
  // The way from any page to any section.
  footer: context if number(here()) > 1 {
    let go(name, at) = link(at, box(inset: (y: 4pt), label(size: calc.min(7pt, 6.4pt * k), track: 0em, name)))
    set align(center)
    thin
    v(1pt, weak: true)
    let all = (go("Front page", find("front")), ..d.sections.map(x => {
      let at = find(x.name)
      if at != none { go([#x.name #number(at)], at) }
    }))
    // Folio's handle stands in the middle.
    let half = calc.ceil(all.len() / 2)
    let row(l) = if l.len() > 0 { grid(columns: l.len(), column-gutter: 1fr, ..l) }
    grid(columns: (1fr, 1fr), column-gutter: 86pt, row(all.slice(0, half)), row(all.slice(half)))
  },
  header-ascent: 7pt,
  header: context if number(here()) > 1 {
    grid(columns: (1fr, auto, 1fr), align: (left + bottom, center + bottom, right + bottom),
      sizes, pad(bottom: 3pt, text(font: "UnifrakturMaguntia", size: 11pt, d.name)), pad(right: 34pt, bottom: 3pt, label(size: 7.5pt * head-k, str(number(here())))))
    v(3.5pt, weak: true)
    thin
  },
)
#set text(font: face("PT Serif"), size: base, fill: ink, lang: "en", region: "GB", hyphenate: true, costs: (hyphenation: 60%))
// Large text in a column has few words to a line: even edges would tear holes.
#set par(justify: k < 1.15, leading: 0.52em, spacing: 0.52em, first-line-indent: 1em)
#set columns(gutter: 14pt)

#let flat(body) = { set par(first-line-indent: 0pt); body }
#let byline(s, before: none) = flat(small[#before#text(weight: 700, fill: ink, s.source) #h(3pt) #context { let t = tongues.values().find(t => t.code == text.lang); t.days.at(s.when, default: s.when) }])
#let photo(path, ratio: 56.25%) = layout(z => image(path, width: z.width, height: z.width * ratio, fit: "cover"))

// As many words of a story as fit in a space, then where it goes on.
#let fit(paras, width, height, tail, tongue: "english") = {
  let words = paras.join(" ¶ ").split(" ")
  let made(n) = {
    let cut = words.slice(0, n).join(" ").trim(regex("[ ,;:¶]"))
    if n < words.len() and not cut.ends-with(regex("[.?!।”]")) { cut += "…" }
    let ps = cut.split("¶").map(p => p.trim())
    flat(ps.first())
    for p in ps.slice(1) { parbreak(); p }
    if tail != none { block(above: 5pt, below: 0pt, width: 100%, align(right, tail)) }
  }
  let (lo, hi) = (0, words.len())
  while lo < hi {
    let mid = calc.ceil((lo + hi) / 2)
    if measure(block(width: width, speak(tongue, made(mid)))).height <= height { lo = mid } else { hi = mid - 1 }
  }
  if lo > 8 { made(lo) }
}

// Every printed story is marked, so that the front page can say where it is.
#let to(title, body) = context {
  let at = find(title)
  if at != none { link(at, body) } else { body }
}
#let page-of(title) = context {
  let at = find(title)
  if at != none { link(at, str(number(at))) }
}
#let onward(title) = text(font: ("Libre Franklin", "Noto Sans", "Noto Sans Devanagari"), size: 6.6pt * k, weight: 700, context { let t = tongues.values().find(t => t.code == text.lang); (t.go-on)(page-of(title)) })

// ---- front page ----------------------------------------------------------------

// The three best stories, each from its own section. Sections nearer the top
// of paper.toml weigh more.
#let best = d.sections.enumerate().map(((n, s)) => (section: s.name, language: s.language, rank: s.stories.first().score - n, ..s.stories.first())).sorted(key: s => -s.rank)
#let lead = {
  let main = d.sections.enumerate().filter(((n, x)) => x.language == d.sections.first().language)
  let all = main.map(((n, x)) => x.stories.map(s => (section: x.name, language: x.language, rank: s.score - 1.5 * n, ..s))).flatten().sorted(key: s => -s.rank)
  let shown = all.filter(s => s.picture != "")
  if shown.len() > 0 { shown.first() } else { all.first() }
}
// Beside it the best of every other language, then whatever is best.
#let seconds = {
  let rest = best.filter(s => s.section != lead.section)
  let others = ()
  for s in rest { if s.language != lead.language and not others.any(o => o.language == s.language) { others.push(s) } }
  others + rest.filter(s => others.all(o => o.section != s.section))
}

#let front-titles = (lead, ..seconds.slice(0, calc.min(2, seconds.len()))).map(s => s.title)

#let masthead = {
  let w = d.weather
  grid(
    columns: (1fr, auto, 1fr),
    align: (left + horizon, center + horizon, right + horizon),
    flat(small(most: 1.2)[#set par(justify: false)
 #text(weight: 700, fill: ink, d.issue) \ #d.span.replace(" to ", " to\n")]),
    text(font: "UnifrakturMaguntia", size: calc.min(38pt, 38pt * 16 / d.name.len()), bottom-edge: "descender", d.name),
    if w != none { flat(small(most: 1.2)[#text(weight: 700, fill: ink, w.city) \ #w.days.first().sky, #w.days.first().high°]) },
  )
  v(5pt, weak: true)
  double
  v(3.5pt, weak: true)
  grid(columns: (1fr, auto, 1fr), align: (left + horizon, center + horizon, right + horizon),
    sizes, label(size: 7pt * front-k, d.date),
    // Folio on the tablet fetches a new paper on this address.
    [#text(size: 0.8em, small(most: 1.3)[#d.printed]) #h(4pt) #link("folio:refresh", box(stroke: 1pt + ink, radius: 2pt, inset: (x: 6pt, y: 3.5pt), baseline: 3.5pt, label(size: 7pt * calc.min(k, 1.3))[Refresh]))])
  v(3.5pt, weak: true)
  thin
}

#let front = {
  let inside = block(width: 100%, {
    double
    v(5pt, weak: true)
    set par(justify: false, first-line-indent: 0pt)
    grid(columns: (54pt * calc.min(k, 1.3), 1fr, auto), row-gutter: 5pt, column-gutter: 5pt, align: (left + top, left + top, right + top),
      ..d.sections.map(x => {
        let fresh = x.stories.filter(y => y.title not in front-titles)
        let y = if fresh.len() > 0 { fresh.first() } else { x.stories.first() }
        (to(y.title, label(size: 7pt * calc.min(k, 1.3), x.name)), to(y.title, text(font: face("Frank Ruhl Libre"), size: 9.4pt * front-k, weight: 500, hyphenate: false, y.title)), label(size: 8pt * calc.min(k, 1.3), page-of(y.title)))
      }).flatten())
  })

  layout(z => {
    let gap = 14pt
    let side = (z.width - 2 * gap) / 3
    let main = z.width - side - gap
    let foot = measure(block(width: z.width, inside)).height
    let tall = z.height - foot - 10pt

    let top(ratio) = {
      if lead.picture != "" { photo(lead.picture, ratio: ratio); v(7pt, weak: true) }
      head(if lead.title.len() > 48 { 21pt } else { 25pt }, weight: 900, lead.title)
      v(6pt, weak: true)
      if lead.deck != "" and lead.deck.len() < 150 { flat(text(style: "italic", size: base * 1.05, par(justify: false, lead.deck))); v(6pt, weak: true) }
      byline(lead)
      v(7pt, weak: true)
    }
    set par(justify: false)
    // The photograph gives way until there is a fair piece of the story.
    let left(ratio) = tall - measure(block(width: main, top(ratio))).height - 5pt
    let ratio = (56.25%, 50%, 44%, 38%, 32%).find(x => left(x) > 95pt)
    if ratio == none { ratio = 32% }
    let room = left(ratio)
    let col = (main - gap * (cols - 1)) / cols
    // Two columns: measured as one tall one, less a line lost at the turn.
    let story = block(width: main, height: room, { set par(justify: false); columns(cols, fit(lead.body, col, if cols == 2 { 2 * room - 2.2 * base } else { room }, onward(lead.title))) })

    let two = seconds.slice(0, calc.min(2, seconds.len()))
    let share = (tall - 12pt * calc.max(0, two.len() - 1)) / calc.max(1, two.len())
    let second(s) = {
      let above = {
        label(s.section)
        v(7pt, weak: true)
        head(if s.title.clusters().len() > 60 { 12pt * front-k } else { 14.5pt * front-k }, s.title)
        v(5pt, weak: true)
        byline(s)
        v(7pt, weak: true)
      }
      let left = share - measure(block(width: side, speak(s.language, above))).height - 5pt
      block(width: side, height: share, { above; set text(size: base * 0.95); set par(justify: false); fit(s.body, side, left, onward(s.title), tongue: s.language) })
    }
    grid(columns: (main, side), column-gutter: gap,
      to(lead.title, block(height: tall, { top(ratio); story })),
      stack(spacing: 6pt, ..two.map(x => to(x.title, speak(x.language, second(x)))).intersperse(thin)))
    v(10pt, weak: true)
    inside
  })
}
#spot("front")#grid(columns: 100%, rows: (auto, 1fr), row-gutter: 8pt, masthead, front)

// ---- page two: for the pen. Folio keeps ink by page number, so in the first
// size this page never moves, and what is written in the puzzle survives a refresh. -------------------------------------------------------------------

#let board(cells, side, size) = {
  let n = side / 9
  box(stroke: 1.8pt + ink, grid(columns: (n,) * 9, rows: (n,) * 9, align: center + horizon,
    stroke: (x, y) => (left: if x == 0 { none } else if calc.rem(x, 3) == 0 { 1.5pt + ink } else { 0.4pt + ink },
      top: if y == 0 { none } else if calc.rem(y, 3) == 0 { 1.5pt + ink } else { 0.4pt + ink }),
    ..cells.map(c => if c == 0 { [] } else { text(font: "Frank Ruhl Libre", size: size, weight: 500, str(c)) })))
}

#page({
    spot("pastimes")
    set par(first-line-indent: 0pt, justify: false)
    head(27pt, weight: 900)[Pastimes]
    v(5pt, weak: true)
    thick
    v(8pt, weak: true)
    if d.weather != none {
      grid(columns: (1fr,) * 7, align: center,
        ..d.weather.days.map(x => stack(spacing: 4pt, label(size: 7.5pt * k, x.day), head(14pt)[#x.high°], small(most: 1.25)[#x.low° at night], small(most: 1.25, x.sky))))
      v(7pt, weak: true)
      thin
      v(9pt, weak: true)
    }
    if d.sudoku != none {
      grid(columns: (auto, 1fr), column-gutter: 16pt,
        board(d.sudoku.puzzle, 236pt, 16pt),
        block(height: 236pt, {
          head(19pt)[Sudoku]
          v(6pt, weak: true)
          [Fill every row, column and box with the numbers 1 to 9. The puzzle stays the same all week, however often the paper is refreshed.]
          v(1fr)
          small[Answer, upside down]
          v(4pt, weak: true)
          rotate(180deg, board(d.sudoku.answer, 84pt, 6.5pt))
        }))
      v(9pt, weak: true)
    }
    if d.comic != none {
      thin
      v(6pt, weak: true)
      block(height: 1fr, width: 100%, layout(z => {
        let cap = { head(12pt, d.comic.title); v(3pt, weak: true); text(style: "italic", size: 8pt * k, d.comic.alt); v(3pt, weak: true); small[xkcd.com/#d.comic.number, CC BY-NC 2.5] }
        // A tall comic stands beside its caption, a wide one above it.
        let beside = d.comic.tall > 0.45
        let room = if beside { z.height } else { z.height - measure(block(width: z.width, cap)).height - 6pt }
        let wide = calc.min(if beside { z.width * 0.68 } else { z.width }, room / d.comic.tall)
        let pic = image(d.comic.picture, width: wide)
        if beside { grid(columns: (wide, 1fr), column-gutter: 14pt, pic, cap) } else { align(center, pic); v(6pt, weak: true); cap }
      }))
    } else { v(1fr) }
    v(6pt, weak: true)
    thin
    v(4pt, weak: true)
    small(most: 1.2)[Printed for one reader from #d.headlines headlines. Reporting by #d.sources.join(", ", last: " and "). The week by Wikipedia’s editors (CC BY-SA 4.0). Weather by Open-Meteo.]
  })

// ---- the week, day by day --------------------------------------------------------

#let band(name, note: none) = place(top, scope: "parent", float: true, clearance: 9pt, {
  grid(columns: (1fr, auto), align: (left + bottom, right + bottom), head(27pt, weight: 900, name), if note != none { pad(bottom: 6pt, small(note)) })
  v(5pt, weak: true)
  thick
})

// Prints items from a list until the page is full, and no further.
#let fill(items, gap: 7pt, header: none) = layout(z => context {
  let at = here().position()
  let floor = 596.4pt - foot-room
  let width = (447.3pt - 2 * side - 14pt * (cols - 1)) / cols
  let second = cols == 1 or at.x > 447.3pt / 2
  let room = floor - at.y - gap
  // z.height is a whole column of this page, whatever floats above it.
  let more = if second { 0 } else { 1 }
  let first = true
  for it in items {
    if first { it = { header; it } }
    let tall = measure(block(width: width, it)).height + gap
    if tall > room {
      if more == 0 { continue } // a shorter one may still fit
      more -= 1
      room = z.height
      colbreak(weak: true)
    }
    first = false
    block(width: 100%, breakable: false, below: gap, above: gap, it)
    room -= tall
  }
})

#if d.week.len() > 0 {
  page(columns: cols, {
    spot("week")
    band("The Week", note: d.span)
    set par(first-line-indent: 0pt, justify: false)
    set text(size: base * 0.95)
    let per = 4
    let see(it) = if it.at("see", default: none) != none { to(it.see, text(font: ("Libre Franklin", "Noto Sans", "Noto Sans Devanagari"), size: 6.6pt * k, weight: 700)[ See~page~#page-of(it.see)]) }
    for day in d.week {
      block(breakable: false, above: 10pt, below: 5pt, {
        thin
        v(4pt, weak: true)
        grid(columns: (1fr, auto), align: bottom, head(14pt * head-k, day.day), pad(bottom: 3pt, small(day.date)))
        v(5pt, weak: true)
        let it = day.items.first()
        [#label(size: 6.4pt * k, it.topic) \ #it.text#see(it)]
      })
      for it in day.items.slice(1, calc.min(per, day.items.len())) {
        block(breakable: false, above: 7pt * k, below: 5pt)[#label(size: 6.4pt * k, it.topic) \ #it.text#see(it)]
      }
    }
    let rest = d.week.map(x => x.items.slice(calc.min(per, x.items.len())).map(it => (x.day, it))).flatten().chunks(2)
    fill(rest.map(((day, it)) => [#label(size: 6.4pt * k)[#day: #it.topic] \ #it.text#see(it)]))
  })
}

// ---- sections ------------------------------------------------------------------

#let story(s, first: false, on-front: false) = {
  let title = {
    spot(s.title)
    if s.picture != "" and not on-front and not first { photo(s.picture); v(5pt, weak: true) }
    head(if first { 24pt * calc.min(k, 1.2) } else { 15.5pt * head-k }, weight: if first { 900 } else { 700 }, s.title)
    v(5pt, weak: true)
    if s.deck != "" { flat(text(style: "italic", par(justify: false, s.deck))); v(6pt * k, weak: true) }
    byline(s, before: if s.title in front-titles { context link(find("front"), text(weight: 700, fill: ink)[#context tongues.values().find(t => t.code == text.lang).from #h(6pt)]) })
  }
  if first {
    place(top, scope: "parent", float: true, clearance: 9pt, {
      if s.picture != "" { photo(s.picture, ratio: 50%); v(7pt, weak: true) }
      title
    })
  } else {
    block(breakable: false, sticky: true, above: 12pt, below: 7pt, { thin; v(6pt, weak: true); title })
  }
  flat(s.body.first())
  for p in s.body.slice(1) { parbreak(); p }
  if s.cut { parbreak(); flat(small(context (tongues.values().find(t => t.code == text.lang).cut)(link(s.link, text(weight: 700, s.source))))) }
  parbreak()
}

#for s in d.sections {
  page(columns: cols, speak(s.language, {
    spot(s.name)
    band(s.name)
    // The front page lead has shown its picture; another story opens the section.
    let on-front(x) = x.title == lead.title
    let opener = s.stories.position(x => not on-front(x) and x.picture != "")
    if opener == none { opener = 0 }
    let order = (s.stories.at(opener), ..s.stories.enumerate().filter(((n, _)) => n != opener).map(((_, x)) => x))
    for (n, x) in order.enumerate() { story(x, first: n == 0, on-front: on-front(x)) }
    let brief(b) = { set par(first-line-indent: 0pt, justify: false); set text(size: base * 0.93)
      head(10.5pt * head-k, b.title); v(3pt, weak: true)
      if b.blurb != "" { b.blurb; v(4.5pt * k, weak: true) }
      byline(b) }
    if s.briefs.len() > 0 {
      let header = { v(6pt); thick; v(4pt, weak: true); label(size: 8pt * k, tongue(s.language).also); v(6pt, weak: true) }
      fill(s.briefs.map(b => { thin; v(5pt, weak: true); brief(b) }), header: header)
    }
  }))
}]

#for (e, size) in d.sizes.enumerate() { edition(e, size) }
