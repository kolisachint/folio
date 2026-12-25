#!/usr/bin/env python3
"""Make a FOLIO_ROOT that holds the prototype's sample library.

  make_fixtures.py OUTDIR [--prototype FILE.html]

OUTDIR must be new or made by this script before (it is then replaced).
Afterwards:

  OUTDIR/books/            the same titles, authors and shelves as prototype
                           v6: EPUBs with its texts, and its PDFs (tide table,
                           worksheet, picture book) printed page for page
  OUTDIR/state/            the order on Home, reading places, highlights,
                           bookmarks and settings of the prototype's start.
                           Answers are only in prototype.json until the core
                           stores them
  OUTDIR/prototype.json    the same facts for test scripts: per book its file,
                           place, highlights, bookmarks, and the strokes of the
                           answered worksheet in page units (1240 wide)

Then: remarkable/scripts/host_run.py --root OUTDIR "shot home.png"
Run it once before comparing pictures: titles and covers are read on the first
start.

Everything is taken from the running prototype, so this needs node with
Playwright and its Chromium (NODE_PATH, or `npm root -g`). Nothing else.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

HERE = os.path.dirname(os.path.abspath(__file__))
PROTOTYPE = os.path.join(os.path.dirname(HERE), "prototype", "folio-rm-v6.html")
MARKER = "prototype.json"
BASE_TIME = 1798000000  # newest book; the others are a minute older each

JS = r"""
const {chromium} = require('playwright');
const [html, out] = process.argv.slice(1);
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({viewport: {width: 1404, height: 1872}});
  await page.goto('file://' + html + '#go=home&bare=1&look=0&motion=0');
  await page.waitForFunction('window.ready===1', null, {timeout: 30000});
  const data = await page.evaluate(() => {
    reset();
    // Where word w of chapter c is: block (0 is the heading) and character.
    const at = (b, c, w, end) => {
      const d = words(b, c);
      for (let i = 0; i < d.ps.length; i++) {
        let n = 0;
        for (const [a, z] of d.ps[i].L || []) {
          for (let k = a; k < z; k++) {
            if (k === w) return [i + 1, n + (end ? d.plain[k].length : 0)];
            n += d.plain[k].length + 1;
          }
        }
      }
      return [1, 0];
    };
    const ink = l => l.map(s => ({kind: s.k, width: s.w, points: s.p}));
    return {
      books: LIB0.map(id => {
        const b = BOOKS[id], text = !b.pdf && !b.pic;
        return {id, title: b.t, author: b.a, lang: b.lang, shelf: b.shelf,
          kind: b.pic ? 'pictures' : b.pdf ? 'pdf' : 'epub', locked: !!b.bad, same: b.as || id,
          pages: b.pdf || b.pic ? b.n : 0, page: b.page || 0, share: share(b),
          chapters: text ? b.ch : [],
          label: text && share(b) ? whereIs(b) : '',
          place: text ? [b.pos.c, ...at(b, b.pos.c, b.pos.w)] : [b.page || 0, 0, 0],
          highlights: hlOf(id).map(m => ({chapter: m.c, start: at(b, m.c, m.a),
            end: at(b, m.c, m.z, 1), quote: quote(m)})),
          bookmarks: marksOf(id).map(m => ({chapter: m.c, at: at(b, m.c, m.w),
            words: startsWith(m)}))};
      }),
      worksheet: {one: ink(SEED.one()), answer1: ink(SEED.a1()), answer2: ink(SEED.a2())}
    };
  });
  // Each printed document is the prototype's own page elements, at the size of
  // a letter page (or 6 x 8 in for the picture book). No margin is added.
  for (const b of data.books.filter(b => b.kind !== 'epub' && !b.locked && b.same === b.id)) {
    const size = await page.evaluate(id => {
      const b = BOOKS[id], p = pageSize(b), w = b.pic ? 576 : 816, k = w / p.w,
        h = Math.ceil(p.h * k - .01);
      document.title = b.t;
      document.body.className = '';
      document.body.innerHTML = `<style>@page{margin:0}html,body{display:block!important;` +
        `height:auto!important;margin:0!important;padding:0!important;background:#fff!important;` +
        `overflow:visible!important}*{-webkit-print-color-adjust:exact}` +
        `.leafp{position:relative;width:${p.w}px;height:${p.h}px;overflow:hidden;` +
        `break-after:page;font:34px/50px Book,BookHi,serif;color:#000}` +
        `.leafp svg{display:block;flex:none}.leafp:last-child{break-after:auto}</style>` +
        b.pp.map((_, i) => `<div class="leafp">${fixedPage(b, i)}</div>`).join('');
      return [w, h, k];
    }, b.id);
    await page.evaluate(() => document.fonts.ready.then(() => 1));
    await page.pdf({path: `${out}/${b.id}.pdf`, width: size[0] + 'px', height: size[1] + 'px',
      scale: size[2], printBackground: true, margin: {top: 0, right: 0, bottom: 0, left: 0}});
    await page.reload();
    await page.waitForFunction('window.ready===1', null, {timeout: 30000});
  }
  await browser.close();
  require('fs').writeFileSync(out + '/data.json', JSON.stringify(data));
})().catch(e => { console.error(e.message || e); process.exit(1); });
"""

XHTML = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml"{ns} xml:lang="{lang}" lang="{lang}">
<head><title>{title}</title></head>
<body>
{body}
</body>
</html>
"""


def ask_prototype(html, out):
    env = dict(os.environ)
    if not env.get("NODE_PATH"):
        root = subprocess.run(["npm", "root", "-g"], capture_output=True, text=True)
        env["NODE_PATH"] = root.stdout.strip()
    r = subprocess.run(["node", "-e", JS, os.path.abspath(html), out], env=env)
    if r.returncode:
        sys.exit("make_fixtures: the prototype did not answer (node, playwright, Chromium?)")
    with open(os.path.join(out, "data.json"), encoding="utf-8") as f:
        return json.load(f)


def paragraph(p):
    if p == "***":
        return "<p>***</p>"
    if p.startswith("¶"):  # verse: one line each
        return "<p>%s</p>" % "<br/>".join(p[1:].split("\n"))
    return "<p>%s</p>" % p


def epub(path, book):
    """The texts are the prototype's, with <i> as their only markup."""
    lang, title = book["lang"], escape(book["title"])
    files, items, refs, nav = [], [], [], []
    for n, (label, name, paras) in enumerate(book["chapters"], 1):
        body = "<h2>%s<br/>%s</h2>\n%s" % (
            label, name, "\n".join(paragraph(p.replace("&nbsp;", "\u00a0")) for p in paras))
        files.append(("OEBPS/c%03d.xhtml" % n,
                      XHTML.format(ns="", lang=lang, title=name, body=body)))
        items.append('<item id="c%d" href="c%03d.xhtml" media-type="application/xhtml+xml"/>'
                     % (n, n))
        refs.append('<itemref idref="c%d"/>' % n)
        nav.append('<li><a href="c%03d.xhtml">%s</a></li>' % (n, name))
    opf = """<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="id">folio-fixture-%s</dc:identifier>
<dc:title>%s</dc:title><dc:creator>%s</dc:creator><dc:language>%s</dc:language>
<meta property="dcterms:modified">2026-12-24T00:00:00Z</meta>
</metadata>
<manifest>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
%s
</manifest>
<spine>%s</spine>
</package>
""" % (book["id"], title, escape(book["author"]), lang, "\n".join(items), "".join(refs))
    files = [
        ("META-INF/container.xml",
         '<?xml version="1.0"?>\n<container version="1.0" '
         'xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile '
         'full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>'
         "</rootfiles></container>\n"),
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", XHTML.format(
            ns=' xmlns:epub="http://www.idpf.org/2007/ops"', lang=lang, title=title,
            body='<nav epub:type="toc"><ol>\n%s\n</ol></nav>' % "\n".join(nav))),
    ] + files
    with zipfile.ZipFile(path, "w") as z:
        def put(name, text, how):
            info = zipfile.ZipInfo(name, (2026, 12, 24, 0, 0, 0))
            info.compress_type = how
            z.writestr(info, text)
        put("mimetype", "application/epub+zip", zipfile.ZIP_STORED)
        for name, text in files:
            put(name, text, zipfile.ZIP_DEFLATED)


def locked_pdf(path):
    """A one-page PDF that asks for a password (the entries are made up)."""
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
        b"<< /Filter /Standard /V 1 /R 2 /Length 40 /P -4 /O <" + b"41" * 32 + b"> /U <"
        + b"42" * 32 + b"> >>",
    ]
    out, offsets = b"%PDF-1.4\n", []
    for n, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (n, body)
    start = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += (b"trailer\n<< /Size %d /Root 1 0 R /Encrypt 4 0 R /ID [<%s> <%s>] >>\n"
            b"startxref\n%d\n%%%%EOF\n" % (len(objects) + 1, b"43" * 16, b"43" * 16, start))
    with open(path, "wb") as f:
        f.write(out)


def safe_file_name(rel):
    """highlights.rs: the name of a book's own file under state/."""
    s = "".join(c if c.isalnum() or is_mark(c) or c in ".-_" else "_" for c in rel) or "book"
    if s != rel or len(s.encode()) > 100:
        h = 0x811C9DC5
        for b in rel.encode():
            h = (h ^ b) * 0x01000193 & 0xFFFFFFFF
        s = "%s-%08x" % (s.encode()[:80].decode(errors="ignore"), h)
    return s


def is_mark(c):
    # Rust's is_alphanumeric is Alphabetic plus Number: vowel signs count,
    # the virama and nukta do not.
    return "\u0900" <= c <= "\u097f" and c not in "\u093c\u094d\u0951\u0952\u0953\u0954\u0964" \
        "\u0965\u0970"


def write_json(path, value):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        json.dump(value, f, ensure_ascii=False, indent=1)


def copy_library(base, root, only=None):
    """Copies a made library to a new folder, as one person's tablet: with
    `only` (ids of the prototype) without the other books."""
    shutil.copytree(base, root)
    if only is None:
        return
    with open(os.path.join(base, MARKER), encoding="utf-8") as f:
        books = json.load(f)["books"]
    keep = {b["file"] for b in books if b["id"] in only}
    folder = os.path.join(root, "books")
    for at, _, names in os.walk(folder, topdown=False):
        for name in names:
            path = os.path.join(at, name)
            if os.path.relpath(path, folder) not in keep:
                os.remove(path)
        if at != folder and not os.listdir(at):
            os.rmdir(at)
    path = os.path.join(root, "state", "state.json")
    with open(path, encoding="utf-8") as f:
        state = json.load(f)
    state["books"] = {k: v for k, v in state["books"].items() if k in keep}
    write_json(path, state)


def build(html, tmp, root):
    data = ask_prototype(html, tmp)
    books, state = data["books"], {}
    for n, b in enumerate(books):
        name = b["title"] + (".epub" if b["kind"] == "epub" else ".pdf")
        b["file"] = "%s/%s" % (b["shelf"], name) if b["shelf"] else name
        path = os.path.join(root, "books", b["file"])
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if b["kind"] == "epub":
            epub(path, b)
        elif b["locked"]:
            locked_pdf(path)
        else:
            with open(os.path.join(tmp, b["same"] + ".pdf"), "rb") as f:
                pdf = f.read()
            if b["same"] != b["id"]:
                # Its own title, of the same length: no offset may move.
                old = re.search(rb"/Title \([^)]*\)", pdf).group()
                new = b"/Title (%s)" % b["title"].encode()
                pdf = pdf.replace(old, new.ljust(len(old)))
            with open(path, "wb") as f:
                f.write(pdf)
        os.utime(path, (BASE_TIME - 60 * n,) * 2)
        chapter, block, char = b["place"]
        total = b["pages"]
        state[b["file"]] = {
            # One not begun has arrived, and was never opened.
            "opened" if b["share"] else "came": len(books) - n,
            "bookmarks": [{"spine": m["chapter"], "block": m["at"][0], "char": m["at"][1],
                           "made_ms": 1790000000000 + 1000 * i}
                          for i, m in enumerate(b["bookmarks"])],
            "place": {"spine": chapter, "block": block, "char": char,
                      "read": round(1000 * b["share"]),
                      "label": b["label"] or ("page %d / %d" % (chapter + 1, total)
                                              if total else "")}}
        if b["highlights"]:
            write_json(os.path.join(root, "state", "highlights",
                                    safe_file_name(b["file"]) + ".json"),
                       {"v": 1, "highlights": [
                           {"spine": h["chapter"], "start": h["start"], "end": h["end"],
                            "quote": h["quote"], "created_ms": 1790000000000 + 1000 * i}
                           for i, h in enumerate(b["highlights"])]})
        del b["chapters"]
    write_json(os.path.join(root, "state", "state.json"),
               {"v": 1, "seq": len(books), "sort": "recent", "books": state,
                # What is left out has the prototype's own default.
                "set": {"size": 2, "tip_seen": True}})
    write_json(os.path.join(root, MARKER), data)
    return books


def main(argv):
    html = PROTOTYPE
    if len(argv) == 3 and argv[1] == "--prototype":
        html = argv.pop()
        argv.pop()
    if len(argv) != 1 or argv[0].startswith("-"):
        print(__doc__)
        return 0 if argv in (["-h"], ["--help"]) else 2
    root = os.path.abspath(argv[0])
    if os.path.isdir(root) and os.listdir(root):
        if not os.path.isfile(os.path.join(root, MARKER)):
            sys.exit("make_fixtures: %s is not empty and not made by this script" % root)
        shutil.rmtree(root)
    os.makedirs(root, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        books = build(html, tmp, root)
    print("%d books in %s" % (len(books), root))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
