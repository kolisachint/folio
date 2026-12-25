#!/usr/bin/env python3
"""Tune Folio's pen settings on the reMarkable 2, and replay recordings.

  pen-tune.py show                       print state/pen.conf from the tablet
  pen-tune.py set KEY VALUE [KEY VALUE...]
                                         change keys (re-read live by Folio)
  pen-tune.py reset                      write all-defaults pen.conf
  pen-tune.py record OUT.bin [SECONDS]   record raw pen events (default 30 s),
                                         plus the touch device (pt_mt) to
                                         OUT.touch.bin beside it
  pen-tune.py replay PEN.bin [TOUCH.bin] [KEY VALUE...]
                                         run the recording through the real
                                         detector (shell/pen/tests/pen_replay.cpp,
                                         compiled here) and print the figures:
                                         ink seconds (overall and per period,
                                         73-100 s looks like pure hovering),
                                         strokes, short gaps, firm samples
                                         missed, rise-to-down delay median/p90.
                                         With a touch recording too, also the
                                         palm filter's verdict per touch

The settings file is <root>/state/pen.conf on the tablet (root =
/home/root/folio, override with FOLIO_RM_ROOT). Folio reads it at start-up
and again whenever it changes, between strokes, so `set` takes effect with
no rebuild and no restart. Keys, ranges and defaults mirror
remarkable/shell/pen/pen_config.h; the shell is authoritative and logs and
ignores anything invalid, keeping the last good value.

`replay` needs no tablet: it compiles the host program over shell/pen/contact.h
with the system c++, so its figures are the shell's own rules, not a copy.

`record` reads the pen device and the touch device (pt_mt, found by
name) while Folio runs and xochitl does not (the same guard as drive.py),
polling every second, and stops when either changes or the time is up.
Never run it against the stock UI. Recordings hold handwriting:
never commit them.

Needs python3 and ssh only. Key: ~/.ssh/remarkable, no passwords.
"""

import hashlib
import os
from decimal import Decimal, InvalidOperation
import re
import select
import shlex
import subprocess
import sys
import tempfile
import time

HOST = os.environ.get("FOLIO_RM_HOST", "10.11.99.1")
ROOT = os.environ.get("FOLIO_RM_ROOT", "/home/root/folio")
CONF = ROOT + "/state/pen.conf"
CONTROL = "/tmp/folio-pentune-%d.sock" % os.getuid()
SSH = [
    "ssh", "-i", os.path.expanduser("~/.ssh/remarkable"),
    "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "ConnectTimeout=6",
    "-o", "StrictHostKeyChecking=yes", "-o", "ControlMaster=auto",
    "-o", "ControlPath=" + CONTROL, "-o", "ControlPersist=60",
    "root@" + HOST,
]
GUARD = (
    '{ [ "$(systemctl is-active folio)" = active ] || [ "$(systemctl is-active folio-app)" = active ]; } && '
    '[ "$(systemctl is-active xochitl)" != active ] || '
    '{ echo "Folio is not on screen" >&2; exit 3; }; '
)
FIND = (
    'D=; for e in /sys/class/input/event*; do '
    '[ "$(cat $e/device/name)" = "Wacom I2C Digitizer" ] && D=/dev/input/${e##*/}; done; '
    '[ -n "$D" ] || { echo "no pen device" >&2; exit 4; }; '
)
PEN_DEVICE = "Wacom I2C Digitizer"
FIND_TOUCH = FIND.replace(PEN_DEVICE, "pt_mt")
TOUCH_DEVICE = "pt_mt"

# key -> (kind, lo, hi, default). Mirrors penKeySpecs() in
# remarkable/shell/pen/pen_config.h; keep in step when a key is added there.
# kind "int" uses lo..hi, "bool" 0/1, "mode" rise|height, "decimal" a plain
# decimal checked with Decimal against the lo..hi strings.
KEYS = {
    "contact": ("mode", None, None, "rise"),
    "rise_threshold": ("int", 1, 2000, 130),
    "fall_threshold": ("int", 0, 2000, 60),
    "peak_fall_pct": ("int", 0, 90, 25),
    "saturated_pressure": ("int", 0, 4095, 4000),
    "rise_dist_down": ("int", 0, 255, 16),
    "rise_dist_up": ("int", 0, 255, 24),
    "reset_distance": ("int", 0, 255, 45),
    "height_corr": ("int", -20, 20, 0),
    "baseline_fall_ms": ("int", 1, 1000, 8),
    "baseline_rise_ms": ("int", 1, 20000, 400),
    "backfill_ms": ("int", 0, 200, 20),
    "early_rise": ("int", 0, 2000, 80),
    "early_after_up_ms": ("int", 0, 5000, 250),
    "early_dist": ("int", 0, 255, 8),
    "near_dist": ("int", 0, 255, 2),
    "near_ms": ("int", 0, 500, 10),
    "near_rise": ("int", 0, 2000, 0),
    "sat_dist": ("int", 0, 255, 14),
    "glass_fall": ("int", 0, 2000, 0),
    "glass_dist": ("int", 0, 255, 3),
    "glass_hold": ("int", 0, 2000, 30),
    "glass_hold_ms": ("int", 0, 60000, 300),
    "bridge_ms": ("int", 0, 500, 15),
    "confirm_samples": ("int", 1, 20, 1),
    "median_filter": ("bool", 0, 1, 1),
    "require_touch": ("bool", 0, 1, 1),
    "pen_down": ("int", 0, 4095, 200),
    "pen_up": ("int", 0, 4095, 100),
    "dist_down": ("int", 0, 255, 12),
    "dist_up": ("int", 0, 255, 20),
    "pen_quiet_ms": ("int", 0, 5000, 500),
    "palm_ms": ("int", 0, 10000, 2000),
    "palm_size": ("int", 0, 1000, 48),
    "pen_width_default": ("int", 0, 200, 0),
    "highlighter_width_default": ("int", 0, 200, 0),
    # The next four are read by the Rust core from the same file; the shell
    # carries them through and does not use them.
    "nib_1_mm": ("decimal", "0.1", "3.0", "0.5"),
    "nib_2_mm": ("decimal", "0.1", "3.0", "0.6"),
    "nib_3_mm": ("decimal", "0.1", "3.0", "0.8"),
    "highlighter_mm": ("decimal", "0.5", "30.0", "6.1"),
    "screen_modes": ("bool", 0, 1, 1),
    "settle_ms": ("int", 0, 60000, 1500),
    "trace_ink": ("bool", 0, 1, 0),
}
BOOLS = {"1": "1", "true": "1", "on": "1", "yes": "1",
         "0": "0", "false": "0", "off": "0", "no": "0"}


def die(msg, code=2):
    print("pen-tune: " + msg, file=sys.stderr)
    sys.exit(code)


def remote(cmd, ok=(0,)):
    r = subprocess.run(SSH + [cmd], capture_output=True, timeout=30)
    if r.returncode not in ok:
        die(r.stderr.decode(errors="replace").strip() or "ssh failed", 1)
    return r


def validate(key, value):
    """Local check; returns the normalized value text."""
    if key not in KEYS:
        die("unknown key %r (keys: %s)" % (key, ", ".join(KEYS)))
    kind, lo, hi, _ = KEYS[key]
    if kind == "mode":
        if value.lower() not in ("rise", "height"):
            die("%s needs rise or height, got %r" % (key, value))
        return value.lower()
    if kind == "decimal":
        try:
            d = Decimal(value)
        except InvalidOperation:
            die("%s needs a number like 0.3, got %r" % (key, value))
        if not d.is_finite() or d < Decimal(lo) or d > Decimal(hi):
            die("%s = %s is outside %s..%s" % (key, value, lo, hi))
        return format(d.normalize(), "f")
    if kind == "bool":
        if value.lower() not in BOOLS:
            die("%s needs 0 or 1, got %r" % (key, value))
        return BOOLS[value.lower()]
    if not re.fullmatch(r"[+-]?\d+", value):
        die("%s needs a whole number, got %r" % (key, value))
    n = int(value)
    if n < lo or n > hi:
        die("%s = %d is outside %d..%d" % (key, n, lo, hi))
    return str(n)


def pairs(args, what):
    """KEY VALUE... -> [(key, normalized value)] with usage errors."""
    if not args or len(args) % 2:
        die("usage: pen-tune.py %s KEY VALUE [KEY VALUE...]" % what)
    return [(args[i], validate(args[i], args[i + 1]))
            for i in range(0, len(args), 2)]


def fetch_conf():
    r = remote("cat %s 2>/dev/null || true" % shlex.quote(CONF))
    return r.stdout.decode(errors="replace")


def defaults_text(overrides=None):
    lines = [
        "# Folio pen settings. Read at start-up and re-read whenever this file",
        "# changes. One `key = value` per line; # starts a comment. Unknown keys",
        "# and out-of-range values are logged by Folio and ignored (last good",
        "# value kept). Command-line options (--pen-down etc.) win over this file.",
        "# Explanations per key: remarkable/shell/pen/pen_config.h and shell README.",
    ]
    overrides = dict(overrides or [])
    for key, (_, _, _, default) in KEYS.items():
        value = overrides.get(key, str(default))
        lines.append("%s = %s" % (key, value))
    return "\n".join(lines) + "\n"


def put_conf_text(text):
    # Write to a temporary name and rename, so Folio can never read a
    # half-written file (it would keep the last good values anyway).
    cmd = ("mkdir -p %s && cat > %s && mv %s %s"
           % (shlex.quote(os.path.dirname(CONF)), shlex.quote(CONF + ".tmp"),
              shlex.quote(CONF + ".tmp"), shlex.quote(CONF)))
    r = subprocess.run(SSH + [cmd], input=text.encode(), capture_output=True, timeout=30)
    if r.returncode:
        die(r.stderr.decode(errors="replace").strip() or "ssh write failed", 1)


def show():
    text = fetch_conf()
    if not text.strip():
        print("pen-tune: no %s yet (Folio writes defaults on its next start); "
              "in force: the defaults from `pen-tune.py reset`" % CONF, file=sys.stderr)
        sys.exit(1)
    sys.stdout.write(text)
    if not text.endswith("\n"):
        sys.stdout.write("\n")


def apply_changes(lines, changes):
    """Set each key on its LAST line and remove earlier duplicates.

    Folio's parser applies lines in order, so the last occurrence of a
    duplicated key wins; changing the first (the old behaviour) left
    the effective value untouched. """
    lines = list(lines)
    for key, value in changes:
        pat = re.compile(r"^(\s*)" + re.escape(key) + r"\s*=.*$")
        hits = [i for i, line in enumerate(lines)
                if pat.match(line) and not line.lstrip().startswith("#")]
        if not hits:
            lines.append("%s = %s" % (key, value))
            continue
        last = hits[-1]
        indent = pat.match(lines[last]).group(1)
        lines[last] = "%s%s = %s" % (indent, key, value)
        for i in reversed(hits[:-1]):
            del lines[i]
    return lines


def set_keys(changes):
    text = fetch_conf()
    if not text.strip():
        text = defaults_text(changes)
        print("pen-tune: no pen.conf yet, writing one with the defaults plus "
              "your changes", file=sys.stderr)
    else:
        text = "\n".join(apply_changes(text.splitlines(), changes)) + "\n"
    put_conf_text(text)
    for key, value in changes:
        print("set %s = %s (Folio re-reads between strokes)" % (key, value))


def reset():
    put_conf_text(defaults_text())
    print("pen.conf reset to defaults (Folio re-reads between strokes; "
          "command-line --pen-* still win)")


def folio_on_screen():
    r = subprocess.run(SSH + [GUARD + "true"], capture_output=True, timeout=15)
    return r.returncode == 0


def touch_path_for(out_path):
    return out_path[:-4] + ".touch.bin" if out_path.endswith(".bin") else out_path + ".touch.bin"


def record(out_path, seconds):
    if not folio_on_screen():
        die("Folio is not on screen (or xochitl is running); refusing to record", 1)
    # The touch stream is next to Qt's: pt_mt by name, opened read-only
    # like pen_reader does, so a pair of recordings shares one clock.
    touch_path = touch_path_for(out_path)
    probe = subprocess.run(SSH + [GUARD + FIND_TOUCH + "true"], capture_output=True, timeout=15)
    have_touch = probe.returncode == 0
    if not have_touch:
        print("pen-tune: no %s device; recording the pen only" % TOUCH_DEVICE, file=sys.stderr)
    streams = []  # (process, file, total-getter)
    procs = {}
    totals = {}
    for name, find, path in (("pen", FIND, out_path), ("touch", FIND_TOUCH, touch_path)):
        if name == "touch" and not have_touch:
            continue
        p = subprocess.Popen(SSH + [GUARD + find + 'cat "$D"'], stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        procs[name] = p
        totals[name] = 0
        streams.append((name, p, path))
    started = time.time()
    next_check = started + 1.0
    reason = "time is up"
    ended = None  # a stream that ended early (EOF): stop, do not spin
    files = {name: open(path, "wb") for name, _, path in streams}
    try:
        while True:
            now = time.time()
            if now - started >= seconds:
                break
            if now >= next_check:
                next_check = now + 1.0
                if not folio_on_screen():
                    reason = "Folio stopped (or xochitl came back)"
                    break
            ready, _, _ = select.select([p.stdout for _, p, _ in streams], [], [], 0.25)
            for name, p, _ in streams:
                if p.stdout not in ready:
                    continue
                chunk = os.read(p.stdout.fileno(), 65536)
                if not chunk:
                    # EOF: select keeps reporting it readable, so
                    # carrying on would spin. Stop and say so.
                    ended = name
                    reason = "%s stream ended early" % name
                    break
                files[name].write(chunk)
                totals[name] += len(chunk)
            if ended:
                break
    finally:
        for f in files.values():
            f.close()
        for p in procs.values():
            p.terminate()
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
    if ended:
        print("pen-tune: %s stream ended early, recording stopped" % ended,
              file=sys.stderr)
    if totals.get("pen", 0) == 0:
        die("record failed (no pen bytes)", 1)
    print("recorded %d bytes (%d samples) to %s" % (totals["pen"], totals["pen"] // 16, out_path))
    if have_touch:
        print("recorded %d bytes (%d samples) to %s" % (totals["touch"], totals["touch"] // 16, touch_path))
    print("stopped: %s" % reason)


def replay(path, touch_path, changes):
    if not os.path.isfile(path):
        die("no such recording: %s" % path, 1)
    if touch_path and not os.path.isfile(touch_path):
        die("no such touch recording: %s" % touch_path, 1)
    shell = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "shell")
    src = os.path.join(shell, "pen", "tests", "pen_replay.cpp")
    headers = [os.path.join(shell, "pen", name) for name in
               ("contact.h", "palm.h", "pen_config.h", "ink.h")]
    headers.append(os.path.join(shell, "protocol.h"))
    if not os.path.isfile(src):
        die("pen_replay.cpp not found under %s" % shell, 1)
    stamp = hashlib.sha256()
    for h in [src] + headers:
        stamp.update(str(os.path.getmtime(h)).encode())
        stamp.update(str(os.path.getsize(h)).encode())
    binary = os.path.join(tempfile.gettempdir(),
                          "folio-pen-replay-%s" % stamp.hexdigest()[:16])
    if not os.path.exists(binary):
        tmp = binary + ".tmp%d" % os.getpid()
        r = subprocess.run(["c++", "-std=c++17", "-O1", "-Wall", "-Wextra",
                            "-I", shell, "-o", tmp, src], capture_output=True)
        if r.returncode:
            sys.stderr.write(r.stderr.decode(errors="replace"))
            die("compiling pen_replay.cpp failed", 1)
        os.replace(tmp, binary)
    argv = [binary, path]
    if touch_path:
        argv += ["--touch", touch_path]
    for key, value in changes:
        argv += [key, value]
    r = subprocess.run(argv)
    sys.exit(r.returncode)


def main(a):
    if not a:
        sys.exit(__doc__)
    cmd, rest = a[0], a[1:]
    if cmd == "show" and not rest:
        show()
    elif cmd == "set":
        set_keys(pairs(rest, "set"))
    elif cmd == "reset" and not rest:
        reset()
    elif cmd == "record":
        if len(rest) == 1:
            record(rest[0], 30)
        elif len(rest) == 2 and re.fullmatch(r"\d+", rest[1]):
            record(rest[0], int(rest[1]))
        else:
            sys.exit(__doc__)
    elif cmd == "replay":
        if not rest:
            sys.exit(__doc__)
        touch_path = None
        args = rest[1:]
        if args and args[0] not in KEYS and os.path.isfile(args[0]):
            touch_path, args = args[0], args[1:]
        replay(rest[0], touch_path, pairs(args, "replay FILE [TOUCH]") if args else [])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
