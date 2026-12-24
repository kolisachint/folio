#!/usr/bin/env python3
"""Runs the real folio-shell on a computer (no window, no tablet).

  shell_smoke.py SHELL [--core CORE --root DIR]

SHELL is folio-shell built with -DFOLIO_HOST_TEST=ON (../README.md). Without
--core it talks to a small core written here, which checks the messages, live
ink, palm rejection and every way out. With --core it also runs the real
folio-remarkable once on the books in DIR. Needs Pillow.

It cannot show anything about the e-paper panel: Qt runs with its "offscreen"
platform here.
"""

import json
import mmap
import os
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

W, H = 1404, 1872
HELLO, READY, PRESENT, PRESENTED, TOUCH, PEN, INK, QUIT, STOP = range(1, 10)
checks = failures = 0


def check(ok, what):
    global checks, failures
    checks += 1
    if not ok:
        failures += 1
    print("%s: %s" % ("ok" if ok else "NOT OK", what), flush=True)


# ---- the core written here. A finger lifted at x < 100 is a command, by its y.

BLANK, BLANK_LATE, HIGHLIGHTER, ERASER, QUIT_NOW, DIE, OFF_PAGE = range(10, 80, 10)


def fake_core():
    s = socket.socket(socket.AF_UNIX)
    s.connect(os.environ["FOLIO_SOCKET"])
    frame = mmap.mmap(os.open(os.environ["FOLIO_FRAME"], os.O_RDWR), W * H)
    log = open(os.path.join(os.environ["FOLIO_ROOT"], "messages"), "w")
    seq, ups = 0, 0

    def send(*m):
        s.sendall(struct.pack("<I7i", *(m + (0,) * (8 - len(m)))))

    def present(x, y, w, h, mode, held):
        nonlocal seq
        seq += 1
        send(PRESENT, seq, x, y, w, h, mode, held)

    send(HELLO, 1, 1)
    while True:
        b = b""
        while len(b) < 32:
            got = s.recv(32 - len(b))
            if not got:
                return 0
            b += got
        m = struct.unpack("<I7i", b)
        log.write(json.dumps(m) + "\n")
        log.flush()
        if m[0] == READY:
            frame[:] = b"\xff" * (W * H)
            frame[500 * W:501 * W] = bytes(W)  # one black line
            present(0, 0, W, H, 1, 0)
            send(INK, 1, 0, 124, W, 650, 0, 9)
            send(INK, 2, 0, 866, W, 1006, 0, 9)
        elif m[0] == PEN and m[1] == 2:
            ups += 1
        elif m[0] == TOUCH and m[1] == 2 and m[3] < 100:
            what = m[4] // 10 * 10
            frame[:] = b"\xff" * (W * H)
            if what == BLANK:
                present(0, 0, W, H, 0, ups)
            elif what == BLANK_LATE:
                present(0, 0, W, H, 2, ups - 1)
            elif what == HIGHLIGHTER:
                send(INK, 1, 0, 0, W, H, 1, 40)
            elif what == ERASER:
                send(INK, 1, 0, 0, W, H, 2, 30)
            elif what == QUIT_NOW:
                send(QUIT)
            elif what == DIE:
                os.kill(os.getpid(), signal.SIGKILL)
            elif what == OFF_PAGE:
                present(2000, 0, 50, 50, 0, ups)
                present(1400, 1870, 90, 90, 3, ups)
        elif m[0] == STOP:
            log.write('"saved"\n')
            return 0


# ---- driving the shell

class Shell:
    def __init__(self, shell, core, root, *options):
        self.dir = tempfile.mkdtemp(prefix="folio-smoke-")
        self.root = root or self.dir
        env = dict(os.environ, QT_QPA_PLATFORM="offscreen", XDG_RUNTIME_DIR=self.dir,
                   QT_FORCE_STDERR_LOGGING="1", QT_QUICK_BACKEND="software", LC_ALL="C.UTF-8")
        env.pop("NOTIFY_SOCKET", None)
        self.log_path = os.path.join(self.dir, "log")
        with open(self.log_path, "wb") as log:
            self.p = subprocess.Popen(
                [shell, "--core", core, "--root", self.root] + list(options), env=env,
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True)

    def log(self):
        with open(self.log_path, errors="replace") as f:
            return f.read()

    def wait_log(self, text, n=1, timeout=10):
        end = time.time() + timeout
        while time.time() < end:
            if self.log().count(text) >= n:
                return True
            if self.p.poll() is not None:
                break
            time.sleep(0.02)
        return self.log().count(text) >= n

    def do(self, *lines):
        for line in lines:
            self.p.stdin.write(line + "\n")
            self.p.stdin.flush()
            # Anything the core prints arrives here too; "ok" is ours.
            while True:
                got = self.p.stdout.readline()
                if not got:
                    raise SystemExit("the shell ended:\n" + self.log())
                if got == "ok\n":
                    break

    def shot(self):
        from PIL import Image
        path = os.path.join(self.dir, "shot.png")
        self.do("shot " + path)
        return Image.open(path).convert("L")

    def tap(self, x, y):
        self.do("down 1 %d %d" % (x, y))
        time.sleep(0.03)
        self.do("up 1")

    def pen(self, points, lift=True):
        self.do(*["pen %d %d" % p for p in points])
        if lift:
            self.do("hover %d %d" % points[-1], "away %d %d" % points[-1])

    def messages(self):
        with open(os.path.join(self.root, "messages")) as f:
            return [json.loads(line) for line in f]

    def ended(self, timeout=9):
        try:
            return self.p.wait(timeout)
        except subprocess.TimeoutExpired:
            self.p.kill()
            return "still running"

    def close(self):
        if self.p.poll() is None:
            self.p.kill()
            self.p.wait()
        left = [n for n in os.listdir(self.dir) if n.startswith("folio-")]
        shutil.rmtree(self.dir)
        return left


def dark(im, box):
    return sum(im.crop(box).point(lambda v: v < 255 and 1).tobytes())


def messages_and_ink(shell, core):
    s = Shell(shell, core, None)
    check(s.wait_log("areas 2"), "start: hello, first PRESENT, two ink areas")
    check(s.messages()[0] == [READY, 1, W, H, 226, 0, 0, 0], "READY has version, size and ppi")
    check(s.shot().getpixel((700, 500)) == 0, "the frame is on the page")

    s.pen([(200, 300), (300, 300), (400, 300)], lift=False)
    im = s.shot()
    check(dark(im, (300, 200, 301, 400)) == 9, "live ink is as wide as the INK message says")
    s.do("pen 400 900", "hover 400 900")
    im = s.shot()
    check(im.getpixel((400, 700)) == 0 and im.getpixel((400, 800)) == 255
          and im.getpixel((400, 890)) == 255, "a stroke stays in the area it starts in")
    time.sleep(0.05)
    pens = [m[1] for m in s.messages() if m[0] == PEN]
    check(pens[0] == 0 and pens[-1] == 2 and len(pens) == 5, "PEN down, moves, one up")
    s.do("away 400 900")

    time.sleep(0.55)
    s.tap(50, BLANK_LATE)
    s.wait_log("present: mode 2")
    check(s.shot().getpixel((300, 300)) == 0, "a PRESENT made before the stroke keeps it")
    s.tap(50, BLANK)
    s.wait_log("present: mode 0")
    im = s.shot()
    check(dark(im, (0, 0, W, H)) == 0, "a PRESENT that holds the stroke replaces it")

    s.pen([(200, 800), (400, 800)])
    check(dark(s.shot(), (0, 0, W, H)) == 0, "no ink outside the areas")
    time.sleep(0.55)
    s.tap(50, HIGHLIGHTER)
    s.wait_log("width 40")
    s.pen([(200, 300), (500, 300)])
    im = s.shot()
    check(dark(im, (350, 200, 351, 400)) == 40 and im.getpixel((350, 300)) == 187,
          "highlighter: its own width and gray")
    time.sleep(0.55)
    s.tap(50, ERASER)
    s.wait_log("style 2")
    s.pen([(200, 600), (500, 600)])
    check(dark(s.shot(), (100, 500, 700, 700)) == 0, "eraser: no ink")

    # The palm.
    before = len(s.messages())
    s.tap(50, 5)
    check([m[1] for m in s.messages()[before:] if m[0] == TOUCH] == [],
          "no touch within 500 ms of the pen")
    time.sleep(0.6)
    before = len(s.messages())
    s.do("down 1 900 1500", "hover 400 400", "move 1 910 1500", "down 2 950 1550",
         "up 1", "up 2", "away 400 400")
    time.sleep(0.05)
    got = [m[1] for m in s.messages()[before:] if m[0] == TOUCH]
    check(got == [0, 3], "the pen arrives: the touch is cancelled, no new one starts")

    time.sleep(0.6)
    before = s.log().count("present:")
    s.tap(50, OFF_PAGE)
    s.wait_log("present:", before + 2)
    time.sleep(0.05)
    acks = [m[1] for m in s.messages() if m[0] == PRESENTED]
    check(acks == list(range(1, len(acks) + 1)) and len(acks) == 5,
          "every PRESENT is answered, also one off the page")
    s.do(*["down %d %d 1500" % (i, 200 * i) for i in range(1, 6)])
    check(s.ended() == 0, "five fingers held: exit 0")
    check(s.messages()[-2:] == [[STOP, 0, 0, 0, 0, 0, 0, 0], "saved"], "and the core saved first")
    check(s.close() == [], "the private folder is gone")


def ways_out(shell, core):
    for name, act, code in (
            ("QUIT from the core", lambda s: s.tap(50, QUIT_NOW), 0),
            ("SIGTERM", lambda s: s.p.terminate(), 0),
            ("a core that dies", lambda s: s.tap(50, DIE), 1)):
        s = Shell(shell, core, None)
        s.wait_log("areas 2")
        act(s)
        got = s.ended()
        check(got == code, "%s: exit %s" % (name, got))
        check(s.close() == [], "%s: the private folder is gone" % name)
    s = Shell(shell, "/bin/false", None)
    check(s.ended() == 1, "a core that ends at once: exit 1")
    s.close()
    s = Shell(shell, core, None, "--screen-modes")
    check(s.wait_log("plugin default") and s.wait_log("areas 2"),
          "--screen-modes without the epaper library: carries on")
    s.p.terminate()
    s.ended()
    s.close()


def real_core(shell, core, root):
    s = Shell(shell, core, root)
    check(s.wait_log("present:"), "real core: first screen")
    im = s.shot()
    check(dark(im, (0, 0, W, H)) > 5000, "real core: something is on it")
    before = s.log().count("present:")
    s.tap(1030, 1114)
    check(s.wait_log("present:", before + 1), "real core: a tap changes the screen")
    s.pen([(300 + 20 * i, 600) for i in range(20)], lift=True)
    time.sleep(0.6)
    s.p.terminate()
    check(s.ended() == 0, "real core: STOP, exit 0")
    check("panicked" not in s.log(), "real core: no panic")
    s.close()


def main(a):
    if not a or a[0] == "--fake-core":
        return fake_core() if a else print(__doc__) or 2
    shell = os.path.abspath(a[0])
    opts = dict(zip(a[1::2], a[2::2]))
    with tempfile.TemporaryDirectory() as tmp:
        core = os.path.join(tmp, "core")
        with open(core, "w") as f:
            f.write('#!/bin/sh\nexec "%s" "%s" --fake-core\n'
                    % (sys.executable, os.path.abspath(__file__)))
        os.chmod(core, 0o755)
        messages_and_ink(shell, core)
        ways_out(shell, core)
    if "--core" in opts:
        real_core(shell, os.path.abspath(opts["--core"]), os.path.abspath(opts["--root"]))
    print("shell smoke: %d checks, %d failed" % (checks, failures))
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
