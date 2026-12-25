#!/usr/bin/env python3
"""Random input for the reMarkable core on this computer, to find what breaks.

  soak.py [SEED...] [--seconds N] [--jobs N] [--fixtures DIR] [--core FILE]
          [--keep DIR]

Each seed gets its own copy of the prototype's library (make_fixtures.py) with
broken and odd files added, and N seconds (60) of taps, holds, drags, pinches
and pen strokes from that seed. The core is stopped now and then, or killed
(-9) in the middle of anything, and started again on the same files.

It reports, and ends with status 1:

  - a core that ended by itself, or a panic in its log
  - a core that does not end within 6 seconds after STOP
  - a state file that cannot be read, or that the core set aside
  - highlights or pen strokes gone after a kill, though they were on the
    screen for a second (every other life of the core only adds notes)

The seed gives the same input again; the timing is the machine's. --keep DIR
keeps the folders and logs there.
"""

import argparse
import json
import os
import random
import shutil
import struct
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import make_fixtures  # noqa: E402
from host_run import CoreGone, H, Host, W  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
# Rows and columns where buttons are; the rest is chance.
ROWS = (60, 95, 150, 250, 300, 380, 500, 640, 780, 900, 965, 1080, 1110, 1195, 1300, 1420, 1540,
        1672, 1760, 1792, 1810, 1845)
COLS = (70, 117, 210, 351, 420, 500, 585, 700, 819, 905, 980, 1053, 1118, 1220, 1287, 1340)


def odd_files(books, rng):
    """Files as people really have them, and worse."""
    def put(name, data):
        path = os.path.join(books, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)
    good = {}
    for folder, _, names in os.walk(books):
        for n in sorted(names):
            with open(os.path.join(folder, n), "rb") as f:
                good.setdefault(n.rsplit(".", 1)[-1], []).append(f.read())
    epub, pdf = good["epub"][0], max(good["pdf"], key=len)
    for ext in ("epub", "pdf", "txt", "md"):
        put("Odd/empty." + ext, b"")
        put("Odd/noise." + ext, rng.randbytes(20000))
    for share in (0.02, 0.5, 0.98):
        put("Odd/cut %d.epub" % (100 * share), epub[:int(len(epub) * share)])
        put("Odd/cut %d.pdf" % (100 * share), pdf[:int(len(pdf) * share)])
    for name, data in (("epub", epub), ("pdf", pdf)):
        for k in range(3):
            bad = bytearray(data)
            for _ in range(60):
                bad[rng.randrange(len(bad))] = rng.randrange(256)
            put("Odd/scratched %d.%s" % (k, name), bytes(bad))
    put("Odd/one line.txt", b"word " * 400000)
    put("Odd/one word.txt", b"x" * 300000)
    put("Odd/not utf8.txt", "caf\u00e9 \u201cquoted\u201d ".encode("cp1252", "replace") * 2000)
    put("Odd/no pages.pdf", b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n"
        b"2 0 obj<</Type/Pages/Count 0/Kids[]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF")
    put("Odd/tall page.pdf", b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n"
        b"2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R"
        b"/MediaBox[0 0 20 14000]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF")
    put("Odd/not an epub.epub", pdf)
    put("Odd/not a pdf.pdf", epub)
    long_name = "\u0932\u0902\u092c\u093e " * 16
    put("Odd/" + long_name.strip() + ".txt", b"A long name in Hindi.\n" * 50)
    put("Odd/" + "A very long name " * 14 + ".epub", epub)
    put("Odd/\"quotes\" 'and' `more` & <b>.txt", b"Hello.\n" * 200)
    put("Odd/\U0001F4DA\U0001F60A \u200d emoji\u0301.epub", epub)
    put("Odd/line\nbreak\t.txt", b"Hello.\n" * 200)
    put("Odd/.hidden.epub", epub)
    put("1/2/3/4/5/6/7/8/deep.txt", b"Deep down.\n" * 100)
    os.makedirs(os.path.join(books, "Odd/empty folder"), exist_ok=True)
    os.makedirs(os.path.join(books, "Odd/folder.epub"), exist_ok=True)
    os.symlink("nowhere.epub", os.path.join(books, "Odd/dangling.epub"))
    os.symlink("..", os.path.join(books, "Odd/loop"))
    os.symlink("/dev/zero", os.path.join(books, "Odd/zero.txt"))
    os.mkfifo(os.path.join(books, "Odd/pipe.txt"))


def ink_bytes(path):
    """How much writing a worksheet file holds (worksheet.rs, storage)."""
    with open(path, "rb") as f:
        data = f.read()
    at, total, kind = data.index(b"H", 4), 0, b""
    while at < len(data):
        kind, size = data[at:at + 1], struct.unpack("<I", data[at + 1:at + 5])[0]
        total += size if kind == b"I" else 0
        at += 9 + size
    if kind != b"E" or at != len(data):
        raise ValueError("not whole: " + path)
    return total


def notes(root):
    """(highlights and bookmarks, bytes of pen ink) in the state folder;
    raises when a file cannot be read."""
    marks = ink = 0
    for folder, _, names in os.walk(os.path.join(root, "state")):
        for n in names:
            path = os.path.join(folder, n)
            if "corrupt" in n or "damaged" in n:
                raise ValueError("set aside: " + path)
            if n.endswith(".ink"):
                ink += ink_bytes(path)
            if n.endswith(".json"):
                with open(path, encoding="utf-8") as f:
                    data = json.load(f)
                marks += len(data.get("highlights") or [])
                if n == "state.json":
                    marks += sum(len(b.get("bookmarks") or []) for b in data["books"].values())
    return marks, ink


class Soak:
    def __init__(self, seed, base, core, folder, seconds):
        self.rng = random.Random(seed)
        self.seed, self.core, self.folder = seed, core, folder
        self.root = os.path.join(folder, "root")
        make_fixtures.copy_library(base, self.root)
        odd_files(os.path.join(self.root, "books"), self.rng)
        self.end = time.monotonic() + seconds
        self.steps, self.lives, self.silent = 0, 0, 0
        self.last = []
        self.bad = []

    def point(self):
        r = self.rng
        if r.random() < 0.7:
            return r.choice(COLS) + r.randint(-9, 9), r.choice(ROWS) + r.randint(-9, 9)
        return r.randrange(W), r.randrange(H)

    def step(self, h):
        r = self.rng
        k = r.random()
        x, y = self.point()
        if k < 0.62:
            got = h.tap(x, y)
            self.silent += not got.presents
        elif k < 0.70:
            got = h.hold(x, y, r.choice((450, 700, 1100)))
        elif k < 0.80:
            got = h.drag(x, y, *self.point(), pause=0.004)
        elif k < 0.86:
            got = h.pinch(r.randrange(200, 1200), r.randrange(200, 1600), r.randrange(80, 900),
                          r.randrange(80, 900), pause=0.008)
        elif k < 0.90:
            # Taps faster than anything is drawn.
            for _ in range(4):
                h._touch(0, 1, *self.point())
                h._touch(2, 1, x, y)
            got = h.tap(x, y)
        else:
            points = [x, y]
            for _ in range(r.randrange(0, 5)):
                points += [points[-2] + r.randint(-250, 250), points[-1] + r.randint(-60, 60)]
            got = h.pen(*points, pause=0.001)
        self.last = self.last[:1] + self.last[1:][-11:] + [str(got)]

    def choose(self):
        """Another book is the last one read: a broken one half of the time."""
        books = os.path.join(self.root, "books")
        all_ = [os.path.relpath(os.path.join(at, n), books)
                for at, _, names in os.walk(books) for n in sorted(names)]
        odd = [n for n in all_ if n.startswith("Odd/")]
        rel = self.rng.choice(odd if odd and self.rng.random() < 0.5 else all_ or [""])
        path = os.path.join(self.root, "state", "state.json")
        with open(path, encoding="utf-8") as f:
            state = json.load(f)
        state["seq"] += 1
        state["books"].setdefault(rel, {})["opened"] = state["seq"]
        with open(path, "w", encoding="utf-8") as f:
            json.dump(state, f)
        self.last = ["book " + repr(rel)]

    def life(self):
        """One run of the core: it starts, gets input, and ends."""
        self.lives += 1
        self.choose()
        log = os.path.join(self.folder, "%03d.log" % self.lives)
        env = {"FOLIO_WIFI": "127.0.%d.%d" % (self.seed % 250 + 1, self.lives % 250 + 1)}
        h = Host(self.root, core=self.core, log=log, env=env, settle=0.05, timeout=0.6)
        try:
            h.wait_start()
            h.tap(980, 1110)
            kill = self.rng.random() < 0.5
            for _ in range(self.rng.randrange(5, 40)):
                if h.quit or time.monotonic() > self.end:
                    break
                self.step(h)
                self.steps += 1
            if kill and not h.quit:
                # In the middle of something.
                x, y = self.point()
                h._touch(0, 1, x, y)
                h._touch(2, 1, x, y)
                time.sleep(self.rng.random() * 0.4)
                h.stopping = True
                h.proc.kill()
            elif h.stop():
                raise CoreGone("ended with %d" % h.exit_code)
        except CoreGone as e:
            self.note(str(e))
        finally:
            h.close()
        self.look(log)

    def adding(self):
        """A run that only adds notes, killed a second after the last one:
        nothing may be missing."""
        self.lives += 1
        self.choose()
        log = os.path.join(self.folder, "%03d.log" % self.lives)
        before = notes(self.root)
        h = Host(self.root, core=self.core, log=log, settle=0.15, timeout=2)
        try:
            h.wait_start()
            h.tap(980, 1110)
            time.sleep(0.3)
            y = self.rng.randrange(700, 1500)
            before = notes(self.root)
            h.pen(300, y, 700, y + 3)
            time.sleep(1.0)
            h.stopping = True
            h.proc.kill()
        except CoreGone as e:
            self.note(str(e))
        finally:
            h.close()
        self.look(log)
        after = notes(self.root)
        if after[0] < before[0] or after[1] < before[1]:
            self.note("notes gone: %s, then %s" % (before, after))

    def look(self, log):
        with open(log, "rb") as f:
            text = f.read().decode(errors="replace")
        for line in text.splitlines():
            if "panicked" in line or "overflow" in line:
                self.note("%s: %s" % (os.path.basename(log), line))
        try:
            notes(self.root)
        except (OSError, ValueError) as e:
            self.note(str(e))

    def note(self, why):
        self.bad.append("seed %d, run %d: %s\n    %s" % (
            self.seed, self.lives, why, "\n    ".join(self.last)))

    def run(self):
        while time.monotonic() < self.end and len(self.bad) < 5:
            self.life()
            if self.lives % 3 == 0 and not self.bad:
                self.adding()
        return "seed %d: %d steps, %d starts, %d taps on nothing, notes %s" % (
            self.seed, self.steps, self.lives, self.silent, notes(self.root)), self.bad


def main():
    ap = argparse.ArgumentParser(add_help=False)
    ap.add_argument("seeds", nargs="*", type=int, default=[])
    ap.add_argument("--seconds", type=int, default=60)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--fixtures")
    ap.add_argument("--keep")
    ap.add_argument("--core", default=os.path.join(REPO, "target", "debug", "folio-remarkable"))
    ap.add_argument("-h", "--help", action="store_true")
    a = ap.parse_args()
    if a.help:
        print(__doc__)
        return 0
    if not os.path.exists(a.core):
        sys.exit("soak: no core; cargo build -p folio-remarkable")
    bad = []
    with tempfile.TemporaryDirectory(prefix="folio-soak-") as tmp:
        base = a.fixtures
        if not base:
            base = os.path.join(tmp, "base")
            with tempfile.TemporaryDirectory() as t:
                make_fixtures.build(make_fixtures.PROTOTYPE, t, base)

        def one(seed):
            folder = os.path.join(a.keep or tmp, "seed-%d" % seed)
            shutil.rmtree(folder, ignore_errors=True)
            os.makedirs(folder)
            return Soak(seed, base, os.path.abspath(a.core), folder, a.seconds).run()
        with ThreadPoolExecutor(a.jobs) as pool:
            for line, found in pool.map(one, a.seeds or [1, 2, 3, 4]):
                print(line, flush=True)
                bad += found
    for b in bad:
        print("\n" + b)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
