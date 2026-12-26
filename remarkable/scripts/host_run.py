#!/usr/bin/env python3
"""Run the real reMarkable core on this computer and drive it like a tablet.

This script plays folio-shell: it makes the socket and the frame file, starts
folio-remarkable, answers its messages (remarkable/docs/ARCHITECTURE.md) and
draws live pen ink as the shell does. No tablet and no Qt.

  host_run.py --root DIR STEP...        each STEP is one argument, quoted
  host_run.py --root DIR -f steps.txt   one step a line, # starts a comment
  host_run.py --root DIR -f -           the steps from standard input

Steps (page pixels, 1404x1872, from the top left; OUT.png is optional):

  shot OUT.png                    save the screen, live ink included
  tap X Y [OUT.png]               a finger tap
  hold X Y [MS] [OUT.png]         press for MS (700)
  drag X0 Y0 X1 Y1 [... Xn Yn] [OUT.png]   one finger along the points
  pinch CX CY FROM TO [OUT.png]   two fingers, FROM and TO px apart
  pen X0 Y0 [X1 Y1 ... Xn Yn] [OUT.png]    one pen stroke (one point = a dot)
  pendown X0 Y0 [... Xn Yn] [OUT.png]      the same, but the pen stays down
  penup [OUT.png]                 lift it
  palm X Y X1 Y1 [... Xn Yn] [OUT.png]     a stroke with a hand on the glass
                                  at X Y before the pen arrives
  sleep [REASON] [OUT.png]        SLEEP (0 idle, 1 power button); prints ASLEEP
  wake [SECONDS] [OUT.png]        WAKE, having slept SECONDS
  wait MS                         let time pass
  stop                            STOP: the core saves and exits

Each step prints when the first and last PRESENT came, counted from the end
of the input (negative: while it was still going on), their modes and the area
that changed. NO PRESENT means nothing was drawn; with --strict that ends the
run with status 1. `stop` is added at the end when it is missing.

  --core PATH     default: the newer of target/{release,debug}/folio-remarkable
  --battery N     percent shown on Home (82); "none" = cannot be read
  --now SECONDS   Unix time shown (1798146000: Thursday 24 December 2026 21:00)
  --real-time     the real clock instead
  --settle MS     a step ends this long after the last PRESENT (350)
  --timeout MS    give up waiting for a first PRESENT (3000)
  --outdir DIR    where relative OUT.png names go (the current folder)
  --log FILE      the core's own output (default: printed only if it fails)
  --trace         print every message

As a class:

  with Host(root) as h:
      h.wait_start(); r = h.tap(700, 1100); h.shot("a.png"); print(r)

Needs Python 3.8 and Pillow. This computer is far faster than the tablet:
times are good for comparing builds, not for judging the tablet.
"""

import argparse
import collections
import math
import mmap
import os
import shlex
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

from PIL import Image, ImageChops, ImageDraw

W, H, PPI = 1404, 1872, 226
VERSION = 1
HELLO, READY, PRESENT, PRESENTED, TOUCH, PEN, INK, QUIT, STOP, TOUCHAREAS, ACTIVE, SLEEP, ASLEEP, WAKE = range(1, 15)
NAMES = ["?", "HELLO", "READY", "PRESENT", "PRESENTED", "TOUCH", "PEN", "INK", "QUIT", "STOP",
         "TOUCHAREAS", "ACTIVE", "SLEEP", "ASLEEP", "WAKE"]
DOWN, MOVE, UP, CANCEL = range(4)
MODES = {0: "content", 1: "full", 2: "ui", 3: "animation"}
STYLE_PEN, STYLE_HIGHLIGHTER, STYLE_ERASER = range(3)
INK_ON, INK_MORE, INK_RECTS_MAX = 1, 2, 4
# As in remarkable/shell/pen/ink.h and page_view.cpp.
PEN_WIDTH, HIGHLIGHTER_WIDTH, HIGHLIGHTER_GRAY = 4, 36, 187
PEN_QUIET_S = 0.5
NOW = 1798146000

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def find_core():
    built = [os.path.join(REPO, "target", p, "folio-remarkable") for p in ("release", "debug")]
    built = [p for p in built if os.path.exists(p)]
    if not built:
        raise SystemExit("host_run: no core; cargo build --release -p folio-remarkable")
    return max(built, key=os.path.getmtime)


class CoreGone(Exception):
    """The core ended or closed its socket when it should not have."""


class Result:
    """What the core drew after one step."""

    def __init__(self, name, start, end, presents):
        self.name = name
        self.input_ms = (end - start) * 1000
        self.presents = [((at - end) * 1000, mode, rect) for at, mode, rect in presents]

    @property
    def first_ms(self):
        return self.presents[0][0] if self.presents else None

    @property
    def last_ms(self):
        return self.presents[-1][0] if self.presents else None

    @property
    def modes(self):
        return [m for _, m, _ in self.presents]

    @property
    def area(self):
        """The box (x, y, w, h) around everything that was presented."""
        rs = [r for _, _, r in self.presents if r[2] > 0 and r[3] > 0]
        if not rs:
            return None
        x, y = min(r[0] for r in rs), min(r[1] for r in rs)
        return (x, y, max(r[0] + r[2] for r in rs) - x, max(r[1] + r[3] for r in rs) - y)

    def __str__(self):
        if not self.presents:
            return "%-28s NO PRESENT" % self.name
        x, y, w, h = self.area or (0, 0, 0, 0)
        modes = collections.Counter(MODES.get(m, str(m)) for m in self.modes)
        return "%-28s first %+6.0f ms  last %+6.0f ms  %d PRESENT (%s)  %dx%d+%d+%d" % (
            self.name, self.first_ms, self.last_ms, len(self.presents),
            ", ".join(k if n == 1 else "%s x%d" % (k, n) for k, n in modes.items()), w, h, x, y)


class Stroke:
    def __init__(self, ident, style, width, rect):
        self.id, self.style, self.width, self.rect = ident, style, width, rect
        self.points = []


class Host:
    """The shell's half of the contract, for one run of the core."""

    def __init__(self, root, core=None, battery=82, now=NOW, tz="UTC", settle=0.35,
                 timeout=3.0, log=None, trace=False, env=None):
        self.root = os.path.abspath(root)
        self.core = core or find_core()
        self.settle, self.timeout, self.trace = settle, timeout, trace
        self.dir = tempfile.mkdtemp(prefix="folio-host-")
        self.frame_path = os.path.join(self.dir, "frame")
        with open(self.frame_path, "wb") as f:
            f.truncate(W * H)
        self._frame_file = open(self.frame_path, "rb")
        self.frame = mmap.mmap(self._frame_file.fileno(), W * H, prot=mmap.PROT_READ)
        self.page = Image.new("L", (W, H), 255)
        self.lock = threading.Condition()
        self.presents = []          # (time, mode, clipped rect)
        self.ink_rects, self.ink_style, self.ink_width = [], STYLE_PEN, 0
        self.strokes = []           # drawn live, not yet in a PRESENT
        self.pen_ups = 0
        self.asleep = None          # the last ASLEEP answer
        self.counts_ups = False
        self.pen_down = None        # the stroke in progress, or False when it has no ink
        self.pen_at = (0, 0)
        self.pen_left = -1e9
        self.quit = self.closed = self.stopping = False
        self.exit_code = None
        self.log_path = log or os.path.join(self.dir, "core.log")
        self.touches = {}

        power = os.path.join(self.dir, "battery")
        os.mkdir(power)
        if battery is not None:
            with open(os.path.join(power, "capacity"), "w") as f:
                f.write("%d\n" % battery)
        full_env = dict(os.environ, FOLIO_FRAME=self.frame_path, FOLIO_ROOT=self.root,
                        FOLIO_SOCKET=os.path.join(self.dir, "core.sock"),
                        FOLIO_BATTERY_DIR=power, RUST_BACKTRACE="1")
        if tz:
            full_env["TZ"] = tz
        if now is not None:
            full_env["FOLIO_NOW"] = str(int(now))
        full_env.update(env or {})
        listener = socket.socket(socket.AF_UNIX)
        listener.bind(full_env["FOLIO_SOCKET"])
        listener.listen(1)
        listener.settimeout(10)
        with open(self.log_path, "ab") as out:
            self.proc = subprocess.Popen([self.core], env=full_env, stdout=out, stderr=out)
        self.t0 = time.monotonic()
        try:
            self.sock, _ = listener.accept()
        except socket.timeout:
            self._fail("the core did not connect")
        finally:
            listener.close()
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()

    # ---- messages

    def _send(self, kind, *fields):
        fields = [int(v) for v in fields] + [0] * (7 - len(fields))
        if self.trace:
            print("  -> %s %s" % (NAMES[kind], fields))
        try:
            self.sock.sendall(struct.pack("<I7i", kind, *fields))
        except OSError:
            if not self.stopping:
                raise CoreGone("the core closed its socket")

    def _read(self):
        buf = b""
        while True:
            try:
                got = self.sock.recv(4096)
            except OSError:
                got = b""
            if not got:
                with self.lock:
                    self.closed = True
                    self.lock.notify_all()
                return
            buf += got
            while len(buf) >= 32:
                kind, *f = struct.unpack("<I7i", buf[:32])
                buf = buf[32:]
                if self.trace:
                    name = NAMES[kind] if kind < len(NAMES) else kind
                    print("  <- %s %s" % (name, f))
                try:
                    self._handle(kind, f)
                except CoreGone:
                    pass  # recv says so next

    def _handle(self, kind, f):
        if kind == HELLO:
            if f[0] != VERSION:
                self.proc.kill()
                return
            self.counts_ups = bool(f[1] & 1)
            self._send(READY, VERSION, W, H, PPI)
        elif kind == PRESENT:
            seq, x, y, w, h, mode, ups = f
            x0, y0 = max(0, x), max(0, y)
            x1, y1 = min(W, x + w), min(H, y + h)
            with self.lock:
                if x1 > x0 and y1 > y0:
                    raw = Image.frombuffer("L", (W, H), self.frame[:], "raw", "L", 0, 1)
                    self.page.paste(raw.crop((x0, y0, x1, y1)), (x0, y0))
                    # Strokes the picture does not hold yet stay on top.
                    self.strokes = [s for s in self.strokes
                                    if s is self.pen_down or self.counts_ups and s.id > ups]
                    for s in self.strokes:
                        self._draw_stroke(s, s.points, (x0, y0, x1, y1))
                self.presents.append((time.monotonic(), mode,
                                      (x0, y0, max(0, x1 - x0), max(0, y1 - y0))))
                self.lock.notify_all()
            self._send(PRESENTED, seq)
        elif kind == INK:
            on, x, y, w, h, style, width = f
            with self.lock:
                rect = (max(0, x), max(0, y), min(W, x + w), min(H, y + h))
                if on != INK_MORE:
                    self.ink_rects = []
                    self.ink_style = style if style in (0, 1, 2) else STYLE_PEN
                    self.ink_width = width
                if on and len(self.ink_rects) < INK_RECTS_MAX and rect[2] > rect[0] \
                        and rect[3] > rect[1]:
                    self.ink_rects.append(rect)
        elif kind == ASLEEP:
            with self.lock:
                self.asleep = f[0]
        elif kind == QUIT:
            with self.lock:
                self.quit = True
                self.lock.notify_all()
            self._send(STOP)

    # ---- live ink

    def _draw_stroke(self, s, points, clip=None):
        """Draws `points` of `s`, only ever darkening, inside its rectangle."""
        x0, y0, x1, y1 = s.rect
        if clip:
            x0, y0 = max(x0, clip[0]), max(y0, clip[1])
            x1, y1 = min(x1, clip[2]), min(y1, clip[3])
        r = s.width / 2
        x0 = max(x0, int(min(p[0] for p in points) - r) - 1)
        y0 = max(y0, int(min(p[1] for p in points) - r) - 1)
        x1 = min(x1, int(max(p[0] for p in points) + r) + 2)
        y1 = min(y1, int(max(p[1] for p in points) + r) + 2)
        if x1 <= x0 or y1 <= y0:
            return
        gray = HIGHLIGHTER_GRAY if s.style == STYLE_HIGHLIGHTER else 0
        ink = Image.new("L", (x1 - x0, y1 - y0), 255)
        d = ImageDraw.Draw(ink)
        pts = [(px - x0, py - y0) for px, py in points]
        for px, py in pts:
            d.ellipse((px - r, py - r, px + r - 1, py + r - 1), fill=gray)
        if len(pts) > 1:
            d.line(pts, fill=gray, width=max(1, int(s.width)))
        self.page.paste(ImageChops.darker(self.page.crop((x0, y0, x1, y1)), ink), (x0, y0))

    def _pen(self, phase, x, y):
        x, y = min(W - 1, max(0, round(x))), min(H - 1, max(0, round(y)))
        with self.lock:
            if phase == DOWN:
                self.pen_down = False
                rect = next((r for r in self.ink_rects
                             if r[0] <= x < r[2] and r[1] <= y < r[3]), None)
                if rect and self.ink_style != STYLE_ERASER:
                    width = self.ink_width or (HIGHLIGHTER_WIDTH if self.ink_style
                                               == STYLE_HIGHLIGHTER else PEN_WIDTH)
                    self.pen_down = Stroke(self.pen_ups + 1, self.ink_style, width, rect)
                    self.strokes.append(self.pen_down)
            s = self.pen_down
            if s and phase != UP:
                s.points.append((x, y))
                self._draw_stroke(s, s.points[-2:])
            if phase == UP:
                self.pen_ups += 1
                self.pen_down = None
            self.pen_at = (x, y)
        self._send(PEN, phase, x, y, 0 if phase == UP else 1500, self._ms())

    # ---- input

    def _ms(self):
        return int((time.monotonic() - self.t0) * 1000) + 1000

    def _touch(self, phase, ident, x, y):
        x, y = min(W - 1, max(0, round(x))), min(H - 1, max(0, round(y)))
        if phase == DOWN:
            self.touches[ident] = (x, y)
        elif ident not in self.touches:
            return
        elif phase == MOVE:
            self.touches[ident] = (x, y)
        else:
            del self.touches[ident]
        self._send(TOUCH, phase, ident, x, y, self._ms())

    def _pen_arrives(self):
        for ident, (x, y) in list(self.touches.items()):
            self._touch(CANCEL, ident, x, y)

    def _pen_quiet(self):
        """The shell takes no new touch for 500 ms after the pen leaves."""
        time.sleep(max(0, self.pen_left + PEN_QUIET_S + 0.02 - time.monotonic()))

    @staticmethod
    def _along(points, step):
        for (ax, ay), (bx, by) in zip(points, points[1:]):
            n = max(1, math.ceil(math.hypot(bx - ax, by - ay) / step))
            for i in range(1, n + 1):
                yield ax + (bx - ax) * i / n, ay + (by - ay) * i / n

    def _step(self, name, run, wait=True):
        with self.lock:
            mark = len(self.presents)
        start = time.monotonic()
        run()
        end = time.monotonic()
        if wait:
            self.settled(mark, end)
        with self.lock:
            return Result(name, start, end, self.presents[mark:])

    def settled(self, mark, since, timeout=None):
        """Waits for a PRESENT after number `mark`, then for quiet."""
        with self.lock:
            while True:
                if self.closed and not self.stopping and not self.quit:
                    break
                if self.quit:
                    return
                now = time.monotonic()
                if len(self.presents) > mark:
                    left = max(self.presents[-1][0], since) + self.settle - now
                else:
                    left = since + (timeout or self.timeout) - now
                if left <= 0:
                    return
                self.lock.wait(left)
        self._fail("the core ended")

    def wait_start(self):
        """Waits for the first screen."""
        with self.lock:
            start = self.t0
        self.settled(0, start, 12)
        with self.lock:
            return Result("start", start, start, self.presents[:])

    def tap(self, x, y):
        return self.hold(x, y, 80, "tap %d %d" % (x, y))

    def hold(self, x, y, ms=700, name=None):
        def run():
            self._touch(DOWN, 1, x, y)
            time.sleep(ms / 1000)
            self._touch(UP, 1, x, y)
        self._pen_quiet()
        return self._step(name or "hold %d %d %d" % (x, y, ms), run)

    def drag(self, *xy, pause=0.016):
        points = list(zip(xy[::2], xy[1::2]))
        def run():
            self._touch(DOWN, 1, *points[0])
            time.sleep(0.05)
            for x, y in self._along(points, 16):
                self._touch(MOVE, 1, x, y)
                time.sleep(pause)
            self._touch(UP, 1, *points[-1])
        self._pen_quiet()
        return self._step("drag " + " ".join(map(str, xy)), run)

    def pinch(self, cx, cy, frm, to, steps=12, pause=0.03):
        def run():
            self._touch(DOWN, 1, cx - frm / 2, cy)
            self._touch(DOWN, 2, cx + frm / 2, cy)
            time.sleep(0.05)
            half = frm / 2
            for i in range(1, steps + 1):
                half = (frm + (to - frm) * i / steps) / 2
                self._touch(MOVE, 1, cx - half, cy)
                self._touch(MOVE, 2, cx + half, cy)
                time.sleep(pause)
            self._touch(UP, 1, cx - half, cy)
            time.sleep(0.02)
            self._touch(UP, 2, cx + half, cy)
        self._pen_quiet()
        return self._step("pinch %d %d %d %d" % (cx, cy, frm, to), run)

    def _stroke(self, points, lift, pause):
        self._pen_arrives()
        self._pen(DOWN, *points[0])
        for x, y in self._along(points, 8):
            time.sleep(pause)
            self._pen(MOVE, x, y)
        time.sleep(pause)
        if lift:
            self._pen(UP, *points[-1])
            self.pen_left = time.monotonic()

    def pen(self, *xy, pause=0.004):
        points = list(zip(xy[::2], xy[1::2]))
        name = "pen %d %d%s" % (points[0] + (" ... %d %d" % points[-1] if points[1:] else "",))
        return self._step(name, lambda: self._stroke(points, True, pause))

    def pendown(self, *xy, pause=0.004):
        points = list(zip(xy[::2], xy[1::2]))
        return self._step("pendown %d %d" % points[0],
                          lambda: self._stroke(points, False, pause), wait=False)

    def penup(self):
        def run():
            self._pen(UP, *self.pen_at)
            self.pen_left = time.monotonic()
        return self._step("penup", run)

    def palm(self, px, py, *xy):
        points = list(zip(xy[::2], xy[1::2]))
        def run():
            self._touch(DOWN, 1, px, py)
            time.sleep(0.03)
            self._touch(MOVE, 1, px + 6, py + 4)
            time.sleep(0.03)
            self._stroke(points, True, 0.004)
        self._pen_quiet()
        return self._step("palm %d %d" % (px, py), run)

    # ---- sleep

    def sleep(self, reason=0):
        self.asleep = None
        r = self._step("sleep %d" % reason, lambda: self._send(SLEEP, reason))
        r.name += " (ASLEEP %s)" % self.asleep
        return r

    def wake(self, seconds=0):
        return self._step("wake %d" % seconds, lambda: self._send(WAKE, 0, seconds))

    # ---- pictures and the end


    def image(self):
        """The screen now, as a Pillow image (a copy)."""
        with self.lock:
            return self.page.copy()

    def shot(self, path):
        os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
        self.image().save(path)

    def stop(self, wait=6):
        """STOP, as the shell sends it. Returns the core's exit code."""
        if self.exit_code is None:
            self.stopping = True
            self._send(STOP)
            try:
                self.exit_code = self.proc.wait(wait)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
                self._fail("no exit %d s after STOP" % wait)
        return self.exit_code

    def log(self):
        with open(self.log_path, "rb") as f:
            return f.read().decode(errors="replace")

    def _fail(self, why):
        self.stopping = True
        try:
            code = self.proc.wait(2)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            code = "killed"
        raise CoreGone("%s (exit %s)\n%s" % (why, code, self.log()[-4000:]))

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()
        self.sock.close()
        self.reader.join(2)
        self.frame.close()
        self._frame_file.close()
        shutil.rmtree(self.dir, ignore_errors=True)

    def __enter__(self):
        return self

    def __exit__(self, kind, _value, _tb):
        try:
            if kind is None and self.exit_code is None and not self.closed:
                self.stop()
        finally:
            self.close()


# verb: (fewest numbers, most, must be even)
VERBS = {"shot": (0, 0, 0), "tap": (2, 2, 0), "hold": (2, 3, 0), "drag": (4, 4000, 1),
         "pinch": (4, 4, 0), "pen": (2, 4000, 1), "pendown": (2, 4000, 1), "penup": (0, 0, 0),
         "palm": (4, 4000, 1), "sleep": (0, 1, 0), "wake": (0, 1, 0), "wait": (1, 1, 0),
         "stop": (0, 0, 0)}


def parse(line):
    """("tap", [700, 900], "a.png") from "tap 700 900 a.png"."""
    words = shlex.split(line, comments=True)
    if not words:
        return None
    verb, rest = words[0], words[1:]
    out = rest.pop() if rest and not rest[-1].lstrip("-").isdigit() else None
    if verb not in VERBS:
        raise ValueError("unknown step: " + line)
    try:
        nums = [int(v) for v in rest]
    except ValueError:
        raise ValueError("not a number in: " + line)
    low, high, even = VERBS[verb]
    if not low <= len(nums) <= high or even and len(nums) % 2 or verb == "shot" and not out:
        raise ValueError("wrong count of numbers in: " + line)
    return verb, nums, out


def main():
    ap = argparse.ArgumentParser(add_help=False)
    ap.add_argument("--root")
    ap.add_argument("--core")
    ap.add_argument("--battery", default="82")
    ap.add_argument("--now", type=int, default=NOW)
    ap.add_argument("--real-time", action="store_true")
    ap.add_argument("--settle", type=int, default=350)
    ap.add_argument("--timeout", type=int, default=3000)
    ap.add_argument("--outdir", default=".")
    ap.add_argument("--log")
    ap.add_argument("--trace", action="store_true")
    ap.add_argument("--strict", action="store_true")
    ap.add_argument("-f", "--file")
    ap.add_argument("-h", "--help", action="store_true")
    ap.add_argument("steps", nargs="*")
    a = ap.parse_args()
    if a.help or not a.root:
        print(__doc__)
        return 0 if a.help else 2
    lines = list(a.steps)
    if a.file:
        with (sys.stdin if a.file == "-" else open(a.file)) as f:
            lines += f.read().splitlines()
    try:
        steps = [s for s in map(parse, lines) if s]
    except ValueError as e:
        print("host_run:", e, file=sys.stderr)
        return 2
    silent = 0
    try:
        with Host(a.root, core=a.core, battery=None if a.battery == "none" else int(a.battery),
                  now=None if a.real_time else a.now, tz=None if a.real_time else "UTC",
                  settle=a.settle / 1000, timeout=a.timeout / 1000,
                  log=a.log, trace=a.trace) as h:
            print(h.wait_start(), flush=True)
            for verb, nums, out in steps:
                if verb == "stop":
                    print("%-28s exit %d" % ("stop", h.stop()))
                    break
                if h.quit:
                    print("the core has quit (Close Folio)")
                    break
                if verb == "wait":
                    time.sleep(nums[0] / 1000)
                elif verb != "shot":
                    r = getattr(h, verb)(*nums)
                    silent += verb not in ("pendown", "sleep") and not r.presents and not h.quit
                    print(r, flush=True)
                if out:
                    path = os.path.join(a.outdir, out)
                    h.shot(path)
                    print("  saved", path, flush=True)
            if h.quit:
                print("%-28s exit %s" % ("core quit", h.proc.wait(6)))
                h.exit_code = h.proc.returncode
            elif h.exit_code is None:
                print("%-28s exit %d" % ("stop", h.stop()))
            code = h.exit_code
    except CoreGone as e:
        print("host_run:", e, file=sys.stderr)
        return 1
    return 1 if code or a.strict and silent else 0


if __name__ == "__main__":
    sys.exit(main())
