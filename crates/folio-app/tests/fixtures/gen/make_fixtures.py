#!/usr/bin/env python3
"""Generates the format test fixtures for folio-app. Standard library only.

Run from anywhere (the script finds its own folder):

    python3 -I crates/folio-app/tests/fixtures/gen/make_fixtures.py

Output is deterministic: zip entries have a fixed timestamp and the PDF and
PNG bytes depend only on this script. Commit the generator and its outputs
together.

Source text: `texts/alice.txt` and `texts/moby.txt` are excerpts of two
public-domain books from Project Gutenberg (Lewis Carroll, "Alice's
Adventures in Wonderland", 1865; Herman Melville, "Moby-Dick", 1851).
Gutenberg's header and licence blocks are removed.
"""

import os
import struct
import zipfile
import zlib
from html import escape

HERE = os.path.dirname(os.path.abspath(__file__))
TEXTS = os.path.join(HERE, "texts")
OUT = os.path.abspath(os.path.join(HERE, ".."))
ZIP_TIME = (2020, 1, 1, 0, 0, 0)


# ---------- text helpers ----------

def read_sections(name):
    """Returns [(title, [paragraph, ...])] from a `# Title` sectioned text file."""
    sections = []
    with open(os.path.join(TEXTS, name), encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("# "):
                sections.append((line[2:].strip(), []))
            elif sections:
                sections[-1][1].append(line)
    out = []
    for title, lines in sections:
        paras, cur = [], []
        for line in lines:
            if line.strip() == "":
                if cur:
                    paras.append(" ".join(s.strip() for s in cur))
                    cur = []
            else:
                cur.append(line)
        if cur:
            paras.append(" ".join(s.strip() for s in cur))
        out.append((title, paras))
    return out


def smarten(s):
    """Straight quotes and -- to typographic UTF-8 punctuation."""
    s = s.replace("--", "—")
    out = []
    for i, ch in enumerate(s):
        prev = s[i - 1] if i > 0 else " "
        if ch == '"':
            out.append("“" if prev in " \t([{—" else "”")
        elif ch == "'":
            out.append("‘" if prev in " \t([{—“" else "’")
        else:
            out.append(ch)
    return "".join(out)


def inline_html(p):
    """Escapes a paragraph and turns _italic_ markers into <em>."""
    parts = p.split("_")
    html = []
    for i, part in enumerate(parts):
        text = escape(part, quote=False)
        html.append(f"<em>{text}</em>" if i % 2 == 1 and len(parts) > 1 else text)
    return "".join(html)


def chapter_html(title, paras, img=None, xml_lang="en", epub3=True):
    body = [f"<h2>{escape(title)}</h2>"]
    if img:
        src, alt = img
        body.append(f'<p class="fig"><img src="{src}" alt="{escape(alt)}"/></p>')
    for p in paras:
        if p.strip("* ") == "":
            body.append('<hr class="break"/>')
        else:
            body.append(f"<p>{inline_html(smarten(p))}</p>")
    head = f'<title>{escape(title)}</title><link rel="stylesheet" type="text/css" href="{{css}}"/>'
    ns = ' xmlns:epub="http://www.idpf.org/2007/ops"' if epub3 else ""
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<!DOCTYPE html>\n'
        f'<html xmlns="http://www.w3.org/1999/xhtml"{ns} xml:lang="{xml_lang}" lang="{xml_lang}">'
        f"<head>{head}</head><body>{''.join(body)}</body></html>\n"
    )


# ---------- PNG ----------

def png(w, h, pixel):
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            raw += bytes(pixel(x, y))

    def chunk(kind, data):
        return (
            struct.pack(">I", len(data))
            + kind
            + data
            + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
        )

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def whale_png():
    def px(x, y):
        # Sky gradient, sea band, and a whale-shaped ellipse with a tail fin.
        if y > 80:
            return (40, 90 + y // 4, 140)
        body = ((x - 90) / 60.0) ** 2 + ((y - 45) / 22.0) ** 2 < 1
        tail = 150 < x < 185 and abs(y - (30 + (x - 150) * 0.4)) < 6
        if body or tail:
            return (25, 30, 45)
        return (200 + y // 4, 220, 245)

    return png(200, 120, px)


def tea_png():
    def px(x, y):
        # A plain teapot-like shape in grey on white.
        dx, dy = x - 80, y - 70
        if dx * dx + dy * dy < 45 * 45 and y > 40:
            return (90, 90, 90)
        if 110 < x < 130 and 50 < y < 60:
            return (90, 90, 90)
        return (255, 255, 255)

    return png(160, 100, px)


def fig_png():
    def px(x, y):
        # A red diagonal bar on light grey; used by the Markdown sample.
        if abs(x - y) < 6:
            return (200, 30, 30)
        return (240, 240, 240)

    return png(120, 80, px)


# ---------- zip / epub ----------

def zip_write(path, entries, store_first=None):
    """entries: [(name, bytes)]. `store_first` names an entry stored without compression."""
    with zipfile.ZipFile(path, "w") as z:
        for name, data in entries:
            info = zipfile.ZipInfo(name, ZIP_TIME)
            info.external_attr = 0o644 << 16
            info.compress_type = (
                zipfile.ZIP_STORED if name == store_first else zipfile.ZIP_DEFLATED
            )
            z.writestr(info, data)


CONTAINER = (
    '<?xml version="1.0" encoding="UTF-8"?>\n'
    '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
    '<rootfiles><rootfile full-path="OEBPS/PKG" '
    'media-type="application/oebps-package+xml"/></rootfiles></container>\n'
)

CSS = (
    "body { font-family: serif; margin: 0; }\n"
    "h2 { text-align: center; font-weight: bold; }\n"
    "p { text-indent: 1em; margin: 0 0 0.4em 0; }\n"
    ".fig { text-align: center; text-indent: 0; }\n"
    "hr.break { width: 30%; margin: 1em auto; }\n"
    "em { font-style: italic; }\n"
)


def epub2(title, author, identifier, chapters, illustrated_index, extra_missing=None):
    """EPUB 2.0.1: NCX table of contents, images under OEBPS/images."""
    manifest = [
        '<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>',
        '<item id="css" href="styles.css" media-type="text/css"/>',
        '<item id="tea" href="images/tea.png" media-type="image/png"/>',
    ]
    spine = []
    nav = []
    files = []
    for i, (ctitle, paras) in enumerate(chapters):
        cid = f"ch{i + 1}"
        href = f"text/{cid}.xhtml"
        manifest.append(f'<item id="{cid}" href="{href}" media-type="application/xhtml+xml"/>')
        spine.append(f'<itemref idref="{cid}"/>')
        nav.append(
            f'<navPoint id="np{i + 1}" playOrder="{i + 1}"><navLabel><text>{escape(ctitle)}</text>'
            f'</navLabel><content src="{href}"/></navPoint>'
        )
        img = ("../images/tea.png", "A teapot") if i == illustrated_index else None
        html = chapter_html(ctitle, paras, img, epub3=False).replace("{css}", "../styles.css")
        files.append((f"OEBPS/{href}", html.encode("utf-8")))
    if extra_missing:
        manifest.append(f'<item id="{extra_missing}" href="text/missing.xhtml" media-type="application/xhtml+xml"/>')
        spine.insert(1, f'<itemref idref="{extra_missing}"/>')
    opf = (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="bookid">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">'
        f'<dc:title>{escape(title)}</dc:title><dc:creator opf:role="aut">{escape(author)}</dc:creator>'
        f'<dc:identifier id="bookid" opf:scheme="UUID">{identifier}</dc:identifier>'
        '<dc:language>en</dc:language><dc:publisher>Folio fixtures</dc:publisher>'
        '<dc:date>1865-11-26</dc:date></metadata>'
        f'<manifest>{"".join(manifest)}</manifest>'
        f'<spine toc="ncx">{"".join(spine)}</spine>'
        '<guide><reference type="text" title="Start" href="text/ch1.xhtml"/></guide></package>\n'
    )
    ncx = (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">'
        f'<head><meta name="dtb:uid" content="{identifier}"/></head>'
        f'<docTitle><text>{escape(title)}</text></docTitle>'
        f'<navMap>{"".join(nav)}</navMap></ncx>\n'
    )
    return [
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", CONTAINER.replace("PKG", "content.opf").encode()),
        ("OEBPS/content.opf", opf.encode("utf-8")),
        ("OEBPS/toc.ncx", ncx.encode("utf-8")),
        ("OEBPS/styles.css", CSS.encode()),
        ("OEBPS/images/tea.png", tea_png()),
    ] + files


def epub3(title, author, identifier, chapters, illustrated_index, img_bytes, img_name,
          missing_spine=False):
    """EPUB 3.0: nav document (no NCX), HTML5 chapters under OEBPS/xhtml."""
    manifest = [
        '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>',
        '<item id="css" href="styles.css" media-type="text/css"/>',
        f'<item id="fig" href="images/{img_name}" media-type="image/png"/>',
    ]
    spine = []
    toc = []
    files = []
    for i, (ctitle, paras) in enumerate(chapters):
        cid = f"c{i + 1}"
        href = f"xhtml/{cid}.xhtml"
        manifest.append(f'<item id="{cid}" href="{href}" media-type="application/xhtml+xml"/>')
        spine.append(f'<itemref idref="{cid}"/>')
        toc.append(f'<li><a href="{href}">{escape(ctitle)}</a></li>')
        img = (f"../images/{img_name}", "A whale breaching") if i == illustrated_index else None
        html = chapter_html(ctitle, paras, img, epub3=True).replace("{css}", "../styles.css")
        files.append((f"OEBPS/{href}", html.encode("utf-8")))
    if missing_spine:
        # The spine names an item whose file is not in the zip.
        manifest.append('<item id="gone" href="xhtml/gone.xhtml" media-type="application/xhtml+xml"/>')
        spine.insert(1, '<itemref idref="gone"/>')
    opf = (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid" xml:lang="en">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
        f'<dc:identifier id="bookid">{identifier}</dc:identifier>'
        f'<dc:title>{escape(title)}</dc:title><dc:creator>{escape(author)}</dc:creator>'
        '<dc:language>en</dc:language>'
        '<meta property="dcterms:modified">2020-01-01T00:00:00Z</meta></metadata>'
        f'<manifest>{"".join(manifest)}</manifest>'
        f'<spine>{"".join(spine)}</spine></package>\n'
    )
    nav = (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<!DOCTYPE html>\n'
        '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en">'
        f'<head><title>{escape(title)}</title></head><body>'
        '<nav epub:type="toc" id="toc"><h1>Contents</h1><ol>'
        f'{"".join(toc)}</ol></nav></body></html>\n'
    )
    return [
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", CONTAINER.replace("PKG", "package.opf").encode()),
        ("OEBPS/package.opf", opf.encode("utf-8")),
        ("OEBPS/nav.xhtml", nav.encode("utf-8")),
        ("OEBPS/styles.css", CSS.encode()),
        (f"OEBPS/images/{img_name}", img_bytes),
    ] + files


def build_epubs():
    alice = read_sections("alice.txt")
    moby = read_sections("moby.txt")
    alice_path = os.path.join(OUT, "alice-epub2.epub")
    zip_write(alice_path,
              epub2("Alice's Adventures in Wonderland (excerpt)", "Lewis Carroll",
                    "urn:uuid:6a1b2c3d-0001-4000-8000-000000000001", alice, 1),
              store_first="mimetype")
    zip_write(os.path.join(OUT, "moby-epub3.epub"),
              epub3("Moby-Dick (excerpt)", "Herman Melville",
                    "urn:uuid:6a1b2c3d-0002-4000-8000-000000000002", moby, 0,
                    whale_png(), "whale.png"),
              store_first="mimetype")
    zip_write(os.path.join(OUT, "epub-missing-spine.epub"),
              epub3("Moby-Dick (missing item)", "Herman Melville",
                    "urn:uuid:6a1b2c3d-0003-4000-8000-000000000003", moby, 0,
                    whale_png(), "whale.png", missing_spine=True),
              store_first="mimetype")
    with open(alice_path, "rb") as f:
        whole = f.read()
    with open(os.path.join(OUT, "epub-truncated.epub"), "wb") as f:
        f.write(whole[: int(len(whole) * 0.55)])
    with open(os.path.join(OUT, "epub-not-zip.epub"), "wb") as f:
        f.write(b"This is a text file named like an EPUB.\n")
    with open(os.path.join(OUT, "empty.epub"), "wb") as f:
        f.write(b"")


# ---------- PDF ----------

def pdf_escape(s):
    return s.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def text_ops(lines, x, y, leading=16, size=12):
    ops = [f"BT /F1 {size} Tf {x} {y} Td {leading} TL"]
    for line in lines:
        ops.append(f"({pdf_escape(line)}) Tj T*")
    ops.append("ET")
    return "\n".join(ops)


def circle_ops(cx, cy, r):
    k = 0.5523 * r
    return "\n".join([
        f"{cx} {cy + r} m",
        f"{cx + k} {cy + r} {cx + r} {cy + k} {cx + r} {cy} c",
        f"{cx + r} {cy - k} {cx + k} {cy - r} {cx} {cy - r} c",
        f"{cx - k} {cy - r} {cx - r} {cy - k} {cx - r} {cy} c",
        f"{cx - r} {cy + k} {cx - k} {cy + r} {cx} {cy + r} c",
        "h S",
    ])


def page_streams():
    p1 = "\n".join([
        text_ops(["Folio PDF fixture: page one of three."], 72, 720, size=16),
        text_ops([
            "This page has real text and a vector shape. The text is set in",
            "Helvetica, so the parser needs no embedded font. Turn the page",
            "to see the next line of the fixture.",
        ], 72, 680),
        "0.16 0.42 0.72 rg 72 380 220 120 re f",
        "0.8 0.1 0.1 RG 3 w",
        circle_ops(420, 440, 60),
        text_ops(["Box: filled blue rectangle. Circle: red outline."], 72, 350, size=11),
    ])
    p2 = "\n".join([
        text_ops(["Page two: a grid of rules and labels."], 72, 720, size=16),
        "0 0 0 RG 0.6 w",
        *[f"72 {650 - i * 40} m 540 {650 - i * 40} l S" for i in range(6)],
        *[f"{72 + i * 78} 410 m {72 + i * 78} 650 l S" for i in range(7)],
        text_ops([f"Row {i + 1}: the quick brown fox jumps over the lazy dog." for i in range(5)],
                 72, 620, leading=40, size=11),
    ])
    p3 = "\n".join([
        text_ops(["Page three: escapes and the last page."], 72, 720, size=16),
        text_ops([
            "Parentheses (like these) and a backslash \\ must survive the parser.",
            "An em dash \\227 from WinAnsi encoding, and a closing line.",
            "The last line of the fixture is here.",
        ], 72, 680),
    ])
    return [p1, p2, p3]


def build_pdf(path, pages, title, author, broken=False):
    n = len(pages)
    kids = " ".join(f"{5 + 2 * i} 0 R" for i in range(n))
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [{kids}] /Count {n} >>".encode(),
        f"<< /Title ({pdf_escape(title)}) /Author ({pdf_escape(author)}) >>".encode(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    ]
    for i, stream in enumerate(pages):
        data = stream.encode("latin-1")
        objs.append(
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            f"/Resources << /Font << /F1 4 0 R >> >> /Contents {6 + 2 * i} 0 R >>".encode()
        )
        objs.append(f"<< /Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream")
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objs):
        offsets.append(len(out))
        out += f"{i + 1} 0 obj\n".encode() + body + b"\nendobj\n"
    xref_at = len(out)
    if broken:
        # Every xref entry is 13 bytes off and startxref points 40 bytes past
        # the real table: the damage a bad re-save leaves behind.
        offsets = [off + 13 for off in offsets]
        xref_at += 40
    out += f"xref\n0 {len(objs) + 1}\n".encode()
    out += b"0000000000 65535 f \n"
    for off in offsets:
        out += f"{off:010d} 00000 n \n".encode()
    out += (
        f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R /Info 3 0 R >>\n"
        f"startxref\n{xref_at}\n%%EOF\n"
    ).encode()
    with open(path, "wb") as f:
        f.write(bytes(out))


def build_pdfs():
    pages = page_streams()
    build_pdf(os.path.join(OUT, "three-page.pdf"), pages, "Folio PDF fixture", "Folio tests")
    build_pdf(os.path.join(OUT, "pdf-broken-xref.pdf"), pages, "Broken xref", "Folio tests",
              broken=True)
    with open(os.path.join(OUT, "empty.pdf"), "wb") as f:
        f.write(b"")


# ---------- text and Markdown ----------

LONG_WORD = "Supercalifragilisticexpialidocious" * 7  # 231 letters, no spaces


def wrap(text, width=70):
    words = text.split()
    lines, cur = [], ""
    for w in words:
        if cur and len(cur) + 1 + len(w) > width:
            lines.append(cur)
            cur = w
        else:
            cur = f"{cur} {w}" if cur else w
    if cur:
        lines.append(cur)
    return "\n".join(lines)


def txt_body():
    title, paras = read_sections("moby.txt")[0]
    parts = [title, ""]
    for i, p in enumerate(paras):
        parts.append(wrap(smarten(p)))
        parts.append("")
        if i == 1:
            parts.append(LONG_WORD)
            parts.append("")
            parts.append("Café — naïve “smart” quotes and a ‘single’ pair.")
            parts.append("")
    return "\n".join(parts)


def build_text():
    body = txt_body()
    with open(os.path.join(OUT, "utf8-long.txt"), "wb") as f:
        f.write(body.encode("utf-8"))
    with open(os.path.join(OUT, "crlf.txt"), "wb") as f:
        f.write(body.replace("\n", "\r\n").encode("utf-8"))
    # Windows-1252: the curly quotes and dashes become single bytes, which are
    # not valid UTF-8. The reader must show replacement characters, not fail.
    with open(os.path.join(OUT, "latin1.txt"), "wb") as f:
        f.write(body.encode("cp1252", errors="replace"))
    with open(os.path.join(OUT, "empty.txt"), "wb") as f:
        f.write(b"")


SAMPLE_MD = """# A Sample Book

*Emphasis* and **strong text**, with `inline code` and a [link to the Gutenberg site](https://www.gutenberg.org/).

## Lists

- First item, short.
- Second item with a longer line that should wrap across the page width without trouble.
  - A nested item.
- Third item.

1. Ordered one.
2. Ordered two.
3. Ordered three.

## A quotation

> "Call me Ishmael. Some years ago — never mind how long precisely — having little or no money in my purse, I thought I would sail about a little."
>
> The block quote holds two paragraphs.

## Code

```
def greet(name):
    return "Hello, " + name
```

## A figure

![A red diagonal bar](fig.png)

---

## The last section

Plain paragraph after the rule, with an em dash — and smart quotes “like these”.
"""


def md_text():
    """The sample plus a long section, so the book runs to several pages."""
    paras = read_sections("moby.txt")[0][1][:14]
    long = "\n\n".join(smarten(p) for p in paras)
    return SAMPLE_MD + "\n## Long reading\n\n" + long + "\n"


def build_markdown():
    md = md_text()
    with open(os.path.join(OUT, "sample.md"), "w", encoding="utf-8", newline="\n") as f:
        f.write(md)
    with open(os.path.join(OUT, "fig.png"), "wb") as f:
        f.write(fig_png())
    with open(os.path.join(OUT, "empty.md"), "wb") as f:
        f.write(b"")
    zip_write(os.path.join(OUT, "md-folder.zip"),
              [("Sample/sample.md", md.encode("utf-8")), ("Sample/fig.png", fig_png())])


def main():
    os.makedirs(OUT, exist_ok=True)
    build_epubs()
    build_pdfs()
    build_text()
    build_markdown()
    total = 0
    for name in sorted(os.listdir(OUT)):
        p = os.path.join(OUT, name)
        if os.path.isfile(p):
            total += os.path.getsize(p)
            print(f"{os.path.getsize(p):>8}  {name}")
    print(f"{total:>8}  total")


if __name__ == "__main__":
    main()
