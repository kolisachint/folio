#!/usr/bin/env python3
"""Drive the running core to every state of prototype v6 and compare them.

  check_states.py OUTDIR [STATE...]      all states, or those named (home, ws.split)

It makes the sample library (make_fixtures.py), runs several cores at once with
real touches and pen strokes, and saves:

  OUTDIR/<state>.png      what the app shows
  OUTDIR/sheet-NN.png     prototype | app, six pairs a sheet
  OUTDIR/scores.txt       a line per state, the worst first

  --proto DIR     pictures of the prototype, <state>.png; what is missing there
                  is drawn from the prototype (default: OUTDIR/proto)
  --fixtures DIR  a sample library made before (it is copied, never changed)
  --core PATH     default: target/debug/folio-remarkable. It must be a debug
                  build: only that takes FOLIO_WIFI, FOLIO_FREE and
                  FOLIO_QUIET_S, for Add books and Export without a tablet
  --jobs N        cores at once (8)

A score (compare.py) finds missing pieces, not beauty: look at the sheets.
Known differences, and right: Hindi and Marathi are not hyphenated, the
worksheet shows its real first page as its cover, the QR codes, addresses and
codes are real, and "In this prototype" is not said. The first page of a PDF
lies about 20 pixels higher: the prototype measures lines of text with the
white round them, the app the ink. That makes the scores of PDFs low. Exit 1 when a state was
not reached. Needs what make_fixtures.py needs, and Pillow.
"""

import argparse
import io
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.parse
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor

from PIL import Image, ImageDraw, ImageFont

import compare
import make_fixtures
from host_run import H, PRESENT, REPO, W, Host

SHOW_JS = r"""
const {chromium} = require('playwright');
const [html, out, ...states] = process.argv.slice(1);
(async () => {
  const browser = await chromium.launch();
  await Promise.all([1, 2, 3, 4].map(async () => {
    while (states.length) {
      const k = states.shift();
      const page = await browser.newPage({viewport: {width: 1404, height: 1872}});
      await page.goto(`file://${html}#go=${k}&bare=1&look=0&motion=0`);
      await page.waitForFunction('window.ready===1', null, {timeout: 30000});
      await page.waitForTimeout(150);
      await page.screenshot({path: `${out}/${k}.png`});
      await page.close();
    }
  }));
  await browser.close();
})().catch(e => { console.error(e.message || e); process.exit(1); });
"""

NAV = {"home": (175, 1810), "books": (526, 1810), "add": (1228, 1810)}
TABS = {t: (117 + 234 * i, 1792) for i, t in enumerate(
    ("home", "contents", "bookmarks", "highlights", "text", "last"))}
MOST = dict(size=1, lines="tight", margin="thin")
EASY = dict(size=4, lines="relaxed", para="space", weight="dark")

# (function, states it saves), in the order they are started.
JOBS = []


def job(*states):
    def add(f):
        JOBS.append((f, states))
        return f
    return add


class Run(Host):
    """One core on its own copy of the library."""

    def __init__(self, ctx, name, **kw):
        self.ctx = ctx
        self.first = None       # True: keep the next picture of the whole screen
        self.log_file = os.path.join(ctx.tmp, name + ".log")
        env = {"FOLIO_WIFI": kw.pop("wifi", "127.0.0.1")}
        env.update(kw.pop("env", {}))
        super().__init__(kw.pop("root", None) or ctx.root(name, **kw), core=ctx.core,
                         log=self.log_file, env=env, settle=0.3)
        self.wait_start()
        self.quiet(1.0)

    def _handle(self, kind, f):
        super()._handle(kind, f)
        if kind == PRESENT and self.first is True and f[4] == 1872:
            self.first = self.image()

    def quiet(self, still=0.5, limit=6.0):
        """Waits until nothing was drawn for `still` seconds."""
        end = time.monotonic() + limit
        while time.monotonic() < end:
            with self.lock:
                last = self.presents[-1][0] if self.presents else 0
            left = last + still - time.monotonic()
            if left <= 0:
                return
            time.sleep(left)

    def go(self, *points):
        for x, y in points:
            r = self.tap(x, y)
            if not r.presents and not self.quit:
                raise AssertionError("nothing happened on %s" % r.name)

    def read(self):
        """Continue on Home."""
        self.go((980, 1110))
        self.quiet()

    def tools(self, tab=None):
        self.go((702, 1845))
        if tab:
            self.go(TABS[tab])

    def save(self, state):
        self.quiet()
        self.shot(os.path.join(self.ctx.out, state + ".png"))

    def phone(self):
        """The phone that scanned the code on the glass."""
        for _ in range(40):
            with open(self.log_file, encoding="utf-8") as f:
                found = re.findall(r"http://([\d.]+):(\d+)/\S* code (\d+)", f.read())
            if found:
                addr, port, code = found[-1]
                return Phone(addr, int(port), code)
            time.sleep(0.1)
        raise AssertionError("the server did not start")

    def write(self, strokes, at):
        """Pen strokes given in page units; `at` maps them to the glass."""
        for s in strokes:
            self._stroke([at(*p) for p in s["points"]], True, 0.0015)
            time.sleep(0.012)
        self.settled(len(self.presents) - 1, time.monotonic())


class Phone:
    def __init__(self, addr, port, code):
        self.to, self.host, self.cookie = (addr, port), "%s:%d" % (addr, port), ""
        r = self.ask("POST", "/api/code", code.encode())
        self.cookie = "Cookie: folio=%s\r\n" % re.search("folio=([^;]+)", r).group(1)

    def ask(self, verb, path, body=b"", part=None):
        """`part`: send only this much of the body and keep the line open."""
        s = socket.create_connection(self.to, timeout=20)
        s.sendall(("%s %s HTTP/1.1\r\nHost: %s\r\n%sContent-Length: %d\r\n\r\n" % (
            verb, path, self.host, self.cookie, len(body))).encode() + body[:part])
        if part is not None:
            return s
        got = b""
        while True:
            try:
                b = s.recv(65536)
            except ConnectionResetError:
                b = b""
            if not b:
                s.close()
                return got.decode("utf-8", "replace")
            got += b

    def send(self, name, body, part=None):
        q = urllib.parse.urlencode({"name": name, "shelf": ""}, quote_via=urllib.parse.quote)
        got = self.ask("PUT", "/api/book?" + q, body, part)
        time.sleep(1.3)         # it is read, and lands on the pile
        return got


class Context:
    def __init__(self, out, tmp, core, base):
        self.out, self.tmp, self.core, self.base = out, tmp, core, base
        with open(os.path.join(base, make_fixtures.MARKER), encoding="utf-8") as f:
            data = json.load(f)
        self.books = {b["id"]: b for b in data["books"]}
        self.ink = data["worksheet"]

    def root(self, name, book=None, place=None, only=None, **sets):
        """A copy of the library: `book` read last, at `place`, with these
        settings; `only` some of the books."""
        root = os.path.join(self.tmp, name)
        make_fixtures.copy_library(self.base, root, only)
        self.last(root, book, place, **sets)
        return root

    def last(self, root, book=None, place=None, **sets):
        path = os.path.join(root, "state", "state.json")
        with open(path, encoding="utf-8") as f:
            state = json.load(f)
        if book:
            state["seq"] = state.get("seq", 0) + 1
            b = state["books"].setdefault(self.books[book]["file"], {})
            b["opened"] = state["seq"]
            if place:
                b["place"] = {"spine": place[0], "block": place[1], "char": place[2],
                              "label": ""}
        state["set"].update(sets)
        make_fixtures.write_json(path, state)

    def epub(self, title, author, lang="en", words=30000):
        """A small book to send."""
        text = "<p>%s</p>" % " ".join(["word"] * 40)
        out = io.BytesIO()
        make_fixtures.epub(out, {"id": title, "title": title, "author": author, "lang": lang,
                                 "chapters": [("Chapter One", "", [text] * (words // 40))]})
        return out.getvalue()


# --------------------------------------------------------------- the states


@job("home", "home.held")
def home(c, states):
    with Run(c, "home") as r:
        r.save("home")
        r.hold(330, 900)
        r.save("home.held")


@job("home.one")
def one(c, states):
    with Run(c, "one", only=["alice"]) as r:
        r.save("home.one")


@job("home.first", "books.none", "closed")
def none(c, states):
    with Run(c, "none", only=[], tip_seen=False) as r:
        r.save("home.first")
        r.go(NAV["books"])
        r.save("books.none")
        r.go(NAV["home"], (1220, 88))
        r.save("closed")


@job("home.hindi")
def home_hindi(c, states):
    with Run(c, "hhindi", book="eidgah") as r:
        r.save("home.hindi")


@job("home.marathi")
def home_marathi(c, states):
    with Run(c, "hmarathi", book="manu") as r:
        r.save("home.marathi")


@job("books", "books.2", "books.shelf", "books.hindi", "books.move", "books.remove",
     "books.locked")
def books(c, states):
    with Run(c, "books") as r:
        r.go(NAV["books"])
        r.save("books")
        r.hold(1210, 980)
        r.go((880, 1780))
        r.save("books.move")
        r.go((700, 150), (960, 1672))
        r.save("books.2")
        r.hold(700, 300)        # Treasure Island
        r.go((1210, 1780))
        r.save("books.remove")
        r.go((1230, 1770), (500, 1672))
        r.go((400, 250))
        r.save("books.shelf")
        r.go((190, 95), (400, 780))
        r.save("books.hindi")
        r.go((190, 95), (400, 380), (180, 300))
        r.save("books.locked")


@job("read", "mark.off", "hl.undo", "hl.one", "rest")
def read(c, states):
    with Run(c, "read") as r:
        r.read()
        r.save("read")
        r.save("mark.off")
        r.go((660, 814))
        r.save("hl.one")
        r.go((1210, 1770))
        r.pen(150, 914, 690, 914)
        r.save("hl.undo")
        r.go((1290, 1772))
        r.tools("last")
        r.save("rest")


@job("tools", "read.chapter")
def tools(c, states):
    with Run(c, "tools", book="alice", place=(0, 0, 0)) as r:
        r.read()
        r.save("read.chapter")
        r.tools("contents")
        r.go((600, 1200))       # A Mad Tea-Party
        r.tools()
        r.save("tools")


@job("text", "text.page")
def text(c, states):
    with Run(c, "text") as r:
        r.read()
        r.tools("text")
        r.save("text")
        r.go((535, 965))
        r.save("text.page")


@job("menu.home", "menu.contents", "menu.bookmarks", "menu.highlights")
def menus(c, states):
    with Run(c, "menus") as r:
        r.read()
        r.tools()
        for tab in ("home", "contents", "bookmarks", "highlights"):
            r.go(TABS[tab])
            r.save("menu." + tab)


@job("mark.none", "hl.none")
def nothing_yet(c, states):
    with Run(c, "nothing", book="prince") as r:
        r.read()
        r.tools("bookmarks")
        r.save("mark.none")
        r.go(TABS["highlights"])
        r.save("hl.none")


@job("read.end")
def the_end(c, states):
    with Run(c, "end", book="alice", place=(11, 99999, 0)) as r:
        r.read()
        for _ in range(12):
            if not r.tap(1200, 1000).presents:
                break
        r.save("read.end")


def page_job(state, tab=None, **kw):
    """A state that is one page of a book with some settings."""
    def run(c, states):
        with Run(c, state, **kw) as r:
            r.read()
            if tab:
                r.tools(tab)
            r.save(state)
    job(state)(run)


page_job("menu.long", tab="contents", book="moby")
page_job("read.verse", book="alice", place=(4, 27, 0))
page_job("read.hindi", book="eidgah", place=(0, 0, 0))
page_job("read.marathi", book="manu", place=(0, 0, 0))
page_job("read.tip", tip_seen=False)
page_job("mark.on", book="alice", place=(5, 54, 0))
page_job("text.most", **MOST)
page_job("text.mostset", tab="text", **MOST)
page_job("text.mosthi", book="eidgah", **MOST)
page_job("text.easy", **EASY)
page_job("text.thin", margin="thin")
page_job("text.bare", margin="thin", edge=False, foot=False)
page_job("text.kids", face="kids", lines="wide", size=4)


@job("pdf", "pdf.zoom", "pdf.tools", "pdf.pages", "pdf.text", "pdf.textpage", "pdf.normal",
     "pdf.wide", "pdf.marks")
def pdf(c, states):
    with Run(c, "pdf", book="tides") as r:
        r.read()
        r.save("pdf")
        r.pinch(152, 190, 100, 200)
        time.sleep(1)
        r.save("pdf.zoom")
        r.pinch(700, 900, 500, 100)
        time.sleep(1)
        r.tools()
        r.save("pdf.tools")
        r.go(TABS["contents"])
        r.save("pdf.pages")
        r.go(TABS["text"])
        r.save("pdf.text")
        r.go((480, 965))
        r.save("pdf.textpage")
        # The sheet opens again where it was left, on Page.
        for state, x in (("pdf.normal", 520), ("pdf.wide", 668)):
            r.go((x, 1080), (700, 300))
            r.save(state)
            r.tools("text")
        r.go((370, 1080), (700, 300))
        r.go((1250, 900), (1360, 40), (150, 900))
        r.tools("bookmarks")
        r.save("pdf.marks")


@job("pic", "pic.3")
def pictures(c, states):
    with Run(c, "pic", book="boat") as r:
        r.read()
        r.save("pic")
        r.go((1250, 900))
        time.sleep(0.4)
        r.go((1250, 900))
        r.save("pic.3")


WS = ("ws", "ws.write", "ws.done1", "ws.add", "ws.answer", "ws.split", "ws.finish", "ws.export",
      "ws.sent", "ws.pages", "ws.hl", "home.sheet", "home.heldsheet", "ws.clear")


@job(*WS)
def worksheet(c, states):
    """A child does the worksheet, and sends it."""
    # Page units to the glass: a question page, an answer page.
    question = lambda x, y: (x * 1.3686 - 146.5, y * 1.3686 - 131.2)
    k = min(1404 / 1240, 1748 / 1605)
    answer = lambda x, y: (x * k + (1404 - 1240 * k) / 2, y * k + 124 + (1748 - 1605 * k) / 2)
    pen, light = (210, 60), (328, 60)
    with Run(c, "ws", book="sheet") as r:
        r.read()
        r.save("ws")
        r.tools("last")
        r.save("ws.write")
        one = c.ink["one"]
        r.write([s for s in one if s["kind"] == "pen"], question)
        r.go(light)
        r.write([s for s in one if s["kind"] != "pen"], question)
        r.go(pen)
        r.save("ws.done1")
        r.go((1118, 60), (1340, 60))
        r.save("ws.add")
        r.go((1160, 1758))
        time.sleep(1.2)
        r.write(c.ink["answer1"], answer)
        r.go((1118, 60))
        time.sleep(1.2)
        r.write(c.ink["answer2"], answer)
        r.go((905, 60))
        r.save("ws.answer")
        r.go((1200, 200))
        r.save("ws.split")
        r.go((500, 822), (1118, 60), (70, 60))
        r.save("ws.finish")
        r.go((1200, 1765))
        time.sleep(1.5)
        r.save("ws.export")
        r.go((800, 352))
        time.sleep(1.5)
        phone = r.phone()
        phone.ask("GET", "/out/file")
        time.sleep(1)
        r.save("ws.sent")
        r.go((190, 95), (70, 60), (945, 1765), (150, 900))
        time.sleep(0.4)
        r.go((150, 900))
        time.sleep(0.4)
        r.go((150, 900))
        time.sleep(1.2)
        r.tools("contents")
        r.quiet(1.0)
        r.save("ws.pages")
        r.go(TABS["highlights"])
        r.save("ws.hl")
        r.go(TABS["home"], (260, 1130))
        r.save("home.sheet")
        r.stop()
    root = os.path.join(c.tmp, "ws")
    c.last(root, "alice")
    with Run(c, "ws2", root=root) as r:
        r.hold(700, 1246)
        r.save("home.heldsheet")
        r.go((420, 1780))
        r.save("ws.clear")


# ------------------------------------------------------------- Add books


@job("add.starting", "add", "add.refused")
def add(c, states):
    with Run(c, "add", wifi="127.0.0.2") as r:
        r.first = True
        r.go(NAV["add"])
        # The server starts at once here: it is the first picture only.
        r.first.save(os.path.join(c.out, "add.starting.png"))
        r.save("add")
        phone = r.phone()
        phone.send("Heidi.epub", c.epub("Heidi", "Johanna Spyri"))
        phone.send("damaged.epub", b"nonsense")
        r.save("add.refused")


@job("add.receiving")
def add_receiving(c, states):
    with Run(c, "add2", wifi="127.0.0.3", only=["alice"]) as r:
        r.go(NAV["add"])
        phone = r.phone()
        with open(os.path.join(c.base, "books", "ईदगाह.epub"), "rb") as f:
            phone.send("ईदगाह.epub", f.read())
        body = c.epub("Heidi", "Johanna Spyri") + bytes(300000)
        line = phone.send("Heidi.epub", body, len(body) * 61 // 100)
        r.save("add.receiving")
        line.close()


@job("add.arrived")
def add_arrived(c, states):
    with Run(c, "add3", wifi="127.0.0.4") as r:
        r.go(NAV["add"])
        phone = r.phone()
        for title, author, lang in (("The Secret Garden", "Frances Hodgson Burnett", "en"),
                                    ("श्यामची आई", "साने गुरुजी", "mr"),
                                    ("Heidi", "Johanna Spyri", "en")):
            phone.send(title + ".epub", c.epub(title, author, lang))
        r.save("add.arrived")


@job("add.wifi")
def add_wifi(c, states):
    with Run(c, "add4", wifi="none") as r:
        r.go(NAV["add"])
        r.save("add.wifi")


@job("add.closed")
def add_closed(c, states):
    with Run(c, "add5", wifi="127.0.0.5", env={"FOLIO_QUIET_S": "3"}) as r:
        r.go(NAV["add"])
        r.phone().send("Heidi.epub", c.epub("Heidi", "Johanna Spyri"))
        time.sleep(3.5)
        r.save("add.closed")


@job("add.space")
def add_space(c, states):
    # Room for one book, by the size it says it has.
    env = {"FOLIO_FREE": str(260 << 20)}
    with Run(c, "add6", wifi="127.0.0.6", env=env) as r:
        r.go(NAV["add"])
        phone = r.phone()
        phone.send("Heidi.epub", c.epub("Heidi", "Johanna Spyri"))
        s = socket.create_connection(phone.to, timeout=20)
        s.sendall(("PUT /api/book?name=big.epub&shelf= HTTP/1.1\r\nHost: %s\r\n%s"
                   "Content-Length: %d\r\n\r\n" % (phone.host, phone.cookie, 100 << 20)).encode())
        s.recv(100)
        s.close()
        time.sleep(0.6)
        r.save("add.space")


# ---------------------------------------------------------------- pictures


def sheets(out, proto, states):
    """Six pairs a sheet, each page 600 wide."""
    w, h, gap, head = 600, 800, 8, 34
    try:
        font = ImageFont.load_default(24)
    except TypeError:       # Pillow before 10.1
        font = ImageFont.load_default()
    for old in os.listdir(out):
        if re.fullmatch(r"sheet-\d+\.png", old):
            os.remove(os.path.join(out, old))
    names = []
    for n in range(0, len(states), 6):
        im = Image.new("L", (4 * w + 5 * gap, 3 * (h + head) + gap), 120)
        d = ImageDraw.Draw(im)
        for i, (state, score) in enumerate(states[n:n + 6]):
            x, y = gap + i % 2 * 2 * (w + gap), i // 2 * (h + head)
            d.text((x + 6, y + 3), "%s   %.1f   (left: prototype, right: app)" % (state, score),
                   fill=255, font=font)
            for k, folder in enumerate((proto, out)):
                p = Image.open(os.path.join(folder, state + ".png")).convert("L")
                im.paste(p.resize((w, h), Image.LANCZOS), (x + k * (w + gap), y + head))
        names.append(os.path.join(out, "sheet-%02d.png" % (n // 6 + 1)))
        im.save(names[-1])
    return names


def draw_prototype(folder, states):
    states = [s for s in states if not os.path.exists(os.path.join(folder, s + ".png"))]
    if not states:
        return
    os.makedirs(folder, exist_ok=True)
    env = dict(os.environ)
    if not env.get("NODE_PATH"):
        root = subprocess.run(["npm", "root", "-g"], capture_output=True, text=True)
        env["NODE_PATH"] = root.stdout.strip()
    r = subprocess.run(["node", "-e", SHOW_JS, make_fixtures.PROTOTYPE, folder] + states, env=env)
    if r.returncode:
        sys.exit("check_states: the prototype was not drawn")


def score(proto, out, state):
    p = compare.load(os.path.join(proto, state + ".png"))
    r = compare.compare(p, compare.load(os.path.join(out, state + ".png"), p.size))
    return state, r[0], r[3][1]


def warm(core, base):
    """Titles, covers and page counts are found once, before the copies."""
    with Host(base, core=core) as h:
        h.wait_start()
        h.tap(*NAV["books"])
        still, end = 0, time.monotonic() + 40
        while still < 4 and time.monotonic() < end:
            n = len(h.presents)
            time.sleep(0.5)
            still = still + 1 if len(h.presents) == n else 0


def main():
    ap = argparse.ArgumentParser(add_help=False)
    ap.add_argument("outdir", nargs="?")
    ap.add_argument("states", nargs="*")
    ap.add_argument("--proto")
    ap.add_argument("--fixtures")
    ap.add_argument("--core", default=os.path.join(REPO, "target", "debug", "folio-remarkable"))
    ap.add_argument("--jobs", type=int, default=12)
    ap.add_argument("-h", "--help", action="store_true")
    a = ap.parse_args()
    if a.help or not a.outdir:
        print(__doc__)
        return 0 if a.help else 2
    known = [s for _, l in JOBS for s in l]
    unknown = [s for s in a.states if s not in known]
    if unknown:
        sys.exit("check_states: no such state: %s\nThere are: %s" % (
            " ".join(unknown), " ".join(sorted(known))))
    if not os.path.exists(a.core):
        sys.exit("check_states: no core; cargo build -p folio-remarkable")
    out = os.path.abspath(a.outdir)
    proto = os.path.abspath(a.proto or os.path.join(out, "proto"))
    os.makedirs(out, exist_ok=True)
    started = time.monotonic()
    wanted = [s for s in known if not a.states or s in a.states]
    for s in wanted:
        if os.path.exists(os.path.join(out, s + ".png")):
            os.remove(os.path.join(out, s + ".png"))
    bad = {}
    with tempfile.TemporaryDirectory(prefix="folio-states-") as tmp:
        base = os.path.join(tmp, "base")
        if a.fixtures:
            shutil.copytree(a.fixtures, base)
        else:
            with tempfile.TemporaryDirectory() as t:
                make_fixtures.build(make_fixtures.PROTOTYPE, t, base)
        draw_prototype(proto, wanted)
        warm(a.core, base)
        ctx = Context(out, tmp, os.path.abspath(a.core), base)
        lock = threading.Lock()

        def run(item):
            f, states = item
            t = time.monotonic()
            try:
                f(ctx, states)
            except Exception:
                with lock:
                    bad[f.__name__ + " " + states[0]] = traceback.format_exc()
            return "%5.1f s  %s" % (time.monotonic() - t, " ".join(states))

        # The longest first.
        todo = sorted((j for j in JOBS if set(j[1]) & set(wanted)), key=lambda j: -len(j[1]))
        with ThreadPoolExecutor(a.jobs) as pool:
            times = list(pool.map(run, todo))
        reached = [s for s in wanted if os.path.exists(os.path.join(out, s + ".png"))]

        with ProcessPoolExecutor(4) as pool:
            scores = list(pool.map(score, [proto] * len(reached), [out] * len(reached), reached))
    sheets(out, proto, [(s, v) for s, v, _ in scores])
    lines = ["%5.1f  %-16s most at y %d" % (v, s, y) for s, v, y in sorted(scores,
                                                                       key=lambda r: r[1])]
    with open(os.path.join(out, "scores.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    print("slowest:", *sorted(times, reverse=True)[:3], sep="\n  ")
    for name, why in bad.items():
        print("FAILED %s\n%s" % (name, why))
    print("%d of %d states in %.0f s" % (len(reached), len(wanted), time.monotonic() - started))
    return 1 if bad or len(reached) < len(wanted) else 0


if __name__ == "__main__":
    sys.exit(main())
