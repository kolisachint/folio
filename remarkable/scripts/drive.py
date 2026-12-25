#!/usr/bin/env python3
"""See and drive Folio on the real reMarkable 2 from the Mac, over USB ssh.

  drive.py shot OUT.png            save the current Folio screen
  drive.py tap X Y [OUT.png]       tap; print the time to the next PRESENT
  drive.py drag X0 Y0 X1 Y1 [OUT]  one-finger drag (PDF pan / swipe)
  drive.py pinch CX CY FROM TO [OUT]  two-finger pinch about (CX, CY);
                                     FROM/TO are finger separations in px
  drive.py pen X0 Y0 X1 Y1 [OUT]   draw one pen stroke (highlights text)
  drive.py log [N]                 last N lines of Folio's log (default 40)

X and Y are page pixels: 1404x1872, portrait, from the top left.

How it works: the shell shares its page with the core in /run/folio-*/frame
(raw 8-bit gray), so a screenshot is a copy of that file. Live ink and the
panel's own ghosting are not in it. Taps and strokes are input events written
to the tablet's own touch and pen devices, found by name.

Input is sent only while the `folio` unit is active and xochitl is not, so it
can never act on the owner's notes in the stock UI. Tell the owner first: the
screen moves by itself, and their own touches mix with these.

Needs python3 and ssh only. Key: ~/.ssh/remarkable, no passwords.
"""

import os
import re
import struct
import subprocess
import sys
import time
import zlib

W, H = 1404, 1872
HOST = os.environ.get("FOLIO_RM_HOST", "10.11.99.1")
CONTROL = "/tmp/folio-drive-%d.sock" % os.getuid()
SSH = [
    "ssh", "-i", os.path.expanduser("~/.ssh/remarkable"),
    "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "ConnectTimeout=6",
    "-o", "StrictHostKeyChecking=yes", "-o", "ControlMaster=auto",
    "-o", "ControlPath=" + CONTROL, "-o", "ControlPersist=60",
    "root@" + HOST,
]
LOG = "/home/root/folio/state/folio.log"
GUARD = (
    '{ [ "$(systemctl is-active folio)" = active ] || [ "$(systemctl is-active folio-app)" = active ]; } && '
    '[ "$(systemctl is-active xochitl)" != active ] || '
    '{ echo "Folio is not on screen" >&2; exit 3; }; '
)
FIND = (
    'D=; for e in /sys/class/input/event*; do '
    '[ "$(cat $e/device/name)" = "%s" ] && D=/dev/input/${e##*/}; done; '
    '[ -n "$D" ] || { echo "no device %s" >&2; exit 4; }; '
)
EV_SYN, EV_KEY, EV_ABS = 0, 1, 3


def remote(cmd):
    r = subprocess.run(SSH + [cmd], capture_output=True)
    if r.returncode:
        sys.exit("drive: " + (r.stderr.decode(errors="replace").strip() or "ssh failed"))
    return r.stdout


def event(kind, code, value):
    # struct input_event on 32-bit ARM; the kernel sets the time.
    return struct.pack("<IIHHi", 0, 0, kind, code, value)


def send(device, steps):
    """Write (events, pause) steps to an input device, in real time."""
    cmd = GUARD + FIND % (device, device) + 'cat > "$D"'
    p = subprocess.Popen(SSH + [cmd], stdin=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        for data, pause in steps:
            p.stdin.write(data + event(EV_SYN, 0, 0))
            p.stdin.flush()
            time.sleep(pause)
        p.stdin.close()
    except BrokenPipeError:
        pass
    if p.wait():
        sys.exit("drive: " + p.stderr.read().decode(errors="replace").strip())


def png(path, raw):
    def chunk(tag, data):
        return (struct.pack(">I", len(data)) + tag + data
                + struct.pack(">I", zlib.crc32(tag + data)))
    rows = b"".join(b"\0" + raw[y * W:(y + 1) * W] for y in range(H))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n"
                + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 0, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))


def shot(path):
    raw = remote("cat /run/folio-*/frame")
    if len(raw) != W * H:
        sys.exit("drive: frame is %d bytes, expected %d" % (len(raw), W * H))
    png(path, raw)
    print("saved", path)


def presents():
    return int(remote("grep -c present: %s || true" % LOG) or 0)


def wait_present(before, start):
    while time.time() - start < 6:
        if presents() > before:
            # Includes one or two ssh round trips (a few ms each over USB).
            print("next PRESENT after about %d ms" % ((time.time() - start) * 1000))
            return
    print("NO PRESENT within 6 s")


def tap(x, y):
    before = presents()
    send("pt_mt", [
        (event(EV_ABS, 47, 0) + event(EV_ABS, 57, 77) + event(EV_ABS, 53, x)
         + event(EV_ABS, 54, H - 1 - y) + event(EV_ABS, 58, 60), 0.08),
        (event(EV_ABS, 47, 0) + event(EV_ABS, 57, -1), 0),
    ])
    wait_present(before, time.time())


def finger(slot, tid, x, y):
    # One protocol-B report for a finger: slot, tracking id, position
    # (Y is flipped, as in tap()), touch major.
    x = max(0, min(W - 1, round(x)))
    y = max(0, min(H - 1, round(y)))
    return (event(EV_ABS, 47, slot) + event(EV_ABS, 57, tid)
            + event(EV_ABS, 53, x) + event(EV_ABS, 54, H - 1 - y)
            + event(EV_ABS, 58, 60))


def drag(x0, y0, x1, y1):
    n = max(8, int(max(abs(x1 - x0), abs(y1 - y0)) / 16))
    before = presents()
    steps = [(finger(0, 77, x0, y0), 0.05)]
    steps += [(finger(0, 77, x0 + (x1 - x0) * i / n, y0 + (y1 - y0) * i / n), 0.016)
              for i in range(1, n + 1)]
    steps += [(event(EV_ABS, 47, 0) + event(EV_ABS, 57, -1), 0)]
    send("pt_mt", steps)
    wait_present(before, time.time())


def pinch(cx, cy, frm, to):
    # Two fingers on the horizontal axis through (cx, cy), moving
    # symmetrically from separation FROM to separation TO.
    n = 10
    before = presents()
    def at(half):
        return finger(0, 77, cx - half, cy) + finger(1, 78, cx + half, cy)
    steps = [(at(frm / 2), 0.05)]
    steps += [(at(frm / 2 + (to - frm) / 2 * i / n), 0.03) for i in range(1, n + 1)]
    steps += [(event(EV_ABS, 47, 0) + event(EV_ABS, 57, -1), 0.02),
              (event(EV_ABS, 47, 1) + event(EV_ABS, 57, -1), 0)]
    send("pt_mt", steps)
    wait_present(before, time.time())


def pen(x0, y0, x1, y1):
    def at(x, y):
        # The pen's long axis runs up the page (FACTS.md).
        return (event(EV_ABS, 0, round((H - 1 - y) * 20966 / (H - 1)))
                + event(EV_ABS, 1, round(x * 15725 / (W - 1))))
    n = max(12, int(max(abs(x1 - x0), abs(y1 - y0)) / 12))
    before = presents()
    steps = [(event(EV_KEY, 320, 1) + event(EV_ABS, 25, 60) + event(EV_ABS, 24, 0)
              + at(x0, y0), 0.03),
             # Low over the glass without pressure, as a real pen comes down:
             # the shell learns from this what "in the air" reads (contact.h).
             (event(EV_ABS, 25, 30) + at(x0, y0), 0.02),
             (event(EV_ABS, 25, 15) + at(x0, y0), 0.02),
             (event(EV_KEY, 330, 1) + event(EV_ABS, 25, 2) + event(EV_ABS, 24, 1500)
              + at(x0, y0), 0.01)]
    steps += [(at(x0 + (x1 - x0) * i / n, y0 + (y1 - y0) * i / n)
               + event(EV_ABS, 24, 1500 + i % 2), 0.01) for i in range(1, n + 1)]
    steps += [(event(EV_KEY, 330, 0) + event(EV_ABS, 24, 0) + event(EV_ABS, 25, 60), 0.02),
              (event(EV_KEY, 320, 0), 0)]
    send("Wacom I2C Digitizer", steps)
    wait_present(before, time.time())


def main(a):
    def numbers(n):
        if len(a) < n + 1 or not all(re.fullmatch(r"\d+", v) for v in a[1:n + 1]):
            sys.exit(__doc__)
        v = [int(t) for t in a[1:n + 1]]
        if any(p >= (H if i % 2 else W) for i, p in enumerate(v)):
            sys.exit("drive: outside the 1404x1872 page")
        return v
    if len(a) == 2 and a[0] == "shot":
        shot(a[1])
    elif a and a[0] in ("tap", "pen", "drag"):
        n = 2 if a[0] == "tap" else 4
        (tap if n == 2 else pen if a[0] == "pen" else drag)(*numbers(n))
        if len(a) == n + 2:
            time.sleep(0.4)
            shot(a[n + 1])
    elif a and a[0] == "pinch":
        if len(a) < 5 or not all(re.fullmatch(r"\d+", v) for v in a[1:5]):
            sys.exit(__doc__)
        cx, cy, frm, to = (int(t) for t in a[1:5])
        if cx >= W or cy >= H or frm > 2600 or to > 2600:
            sys.exit("drive: pinch centre/finger separation out of range")
        pinch(cx, cy, frm, to)
        if len(a) == 6:
            time.sleep(0.4)
            shot(a[5])
    elif a and a[0] == "log":
        n = numbers(1)[0] if len(a) > 1 else 40
        sys.stdout.write(remote("tail -n %d %s" % (n, LOG)).decode(errors="replace"))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
