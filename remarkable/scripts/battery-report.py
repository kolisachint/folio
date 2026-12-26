#!/usr/bin/env python3
"""What Folio's battery log says about the battery of the reMarkable 2.

  battery-report.py [LOG ...]     these files, oldest first
  battery-report.py               the log of the tablet, over USB ssh
  battery-report.py --self-test

A log line is `<unix seconds> <event> <percent> <charge_uAh> <power 0|1>
<detail>` (crates/folio-remarkable/src/battery.rs). Time is counted between
one line and the next: awake in Folio or asleep, with the Wi-Fi off, on or
not said yet. A stretch with external power at either end, one that charged
the battery, and the time when Folio was not running are left out.

Needs python3 (and ssh without a LOG). Key: ~/.ssh/remarkable. FOLIO_RM_HOST
names another host than 10.11.99.1.
"""

import collections
import os
import subprocess
import sys
import time

HOST = os.environ.get("FOLIO_RM_HOST", "10.11.99.1")
LOG = "/home/root/folio/state/battery.log"
# A rise of more than this is charging, less is the gauge's noise.
CHARGED_UAH = 20000
KINDS = [("off", "awake, Wi-Fi off"), ("on", "awake, Wi-Fi on"),
         ("?", "awake, Wi-Fi not said"), ("sleep", "asleep")]


def parse(text):
    """The lines that are whole and make sense."""
    out = []
    for line in text.splitlines():
        f = line.split()
        if len(f) < 6:
            continue
        try:
            out.append((int(f[0]), f[1], int(f[2]), int(f[3]), int(f[4]), f[5]))
        except ValueError:
            continue
    return out


def day_of(t):
    return time.strftime("%Y-%m-%d", time.localtime(t))


def tally(lines):
    """{(day, kind): [seconds, percent, mAh]}, kind as in KINDS."""
    sums = collections.defaultdict(lambda: [0.0, 0.0, 0.0])
    wifi, asleep = "?", False
    for a, b in zip(lines, lines[1:] + [None]):
        event = a[1]
        if event == "start":
            wifi, asleep = "?", False
        elif event == "sleep":
            asleep = True
        elif event == "wake":
            asleep = False
        elif event in ("wifi-on", "wifi-off"):
            wifi = event[5:]
        # Not running after a stop; unknown before a start.
        if b is None or event == "stop" or b[1] == "start":
            continue
        seconds = b[0] - a[0]
        used = a[3] - b[3]
        if seconds <= 0 or a[4] or b[4] or used < -CHARGED_UAH:
            continue
        if asleep:
            slept = seconds
            if b[1] == "wake":
                slept = min(seconds, int(b[5]) if b[5].isdigit() else 0)
            # The charge cannot be split: it goes where most time went.
            parts = [("sleep", slept), (wifi, seconds - slept)]
            main = "sleep" if 2 * slept >= seconds else wifi
        else:
            parts, main = [(wifi, seconds)], wifi
        day = day_of(a[0])
        for kind, s in parts:
            if s:
                sums[day, kind][0] += s
        sums[day, main][1] += a[2] - b[2]
        sums[day, main][2] += used / 1000
    return sums


def rows(sums):
    out = []
    for kind, name in KINDS:
        if kind not in sums:
            continue
        seconds, percent, mah = sums[kind]
        hours = seconds / 3600
        per, span = ("day", hours / 24) if kind == "sleep" else ("hour", hours)
        rate = "%.2f %%/%s" % (percent / span, per) if span else "-"
        out.append("  %-22s %7.2f h %5.0f %% %7.0f mAh   %s" % (name, hours, percent, mah, rate))
    return out


def report(lines):
    sums = tally(lines)
    if not sums:
        return "Nothing to count yet."
    out, total = [], {}
    for day in sorted({d for d, _ in sums}):
        one = {k: v for (d, k), v in sums.items() if d == day}
        out += [day] + rows(one)
        for k, v in one.items():
            total[k] = [x + y for x, y in zip(total.get(k, [0, 0, 0]), v)]
    return "\n".join(out + ["total"] + rows(total))


def fetch():
    r = subprocess.run(
        ["ssh", "-i", os.path.expanduser("~/.ssh/remarkable"), "-o", "IdentitiesOnly=yes",
         "-o", "BatchMode=yes", "-o", "ConnectTimeout=6", "-o", "StrictHostKeyChecking=yes",
         "root@" + HOST, "cat %s.1 2>/dev/null; cat %s" % (LOG, LOG)],
        capture_output=True)
    if r.returncode:
        sys.exit("battery-report: " + (r.stderr.decode(errors="replace").strip() or "ssh failed"))
    return r.stdout.decode(errors="replace")


def self_test():
    log = """\
1000 start 90 3000000 0 -
4600 wifi-on 88 2930000 0 -
6400 wifi-off 86 2860000 0 -
6400 sleep 86 2860000 0 0
half a li
92810 wake 85 2820000 0 86400
92810 stop 85 2820000 0 -
99000 start 80 2600000 0 -
99600 tick 95 3100000 1 -
100200 tick 94 3090000 0 -
100300 start 70 2000000 0 -
100400 sleep 70 2000000 0 1
101000 wake 69 1990000 0 0
"""
    total = collections.defaultdict(lambda: [0, 0, 0])
    for (_, kind), v in tally(parse(log)).items():
        total[kind] = [x + y for x, y in zip(total[kind], v)]
    got = {k: (round(v[0]), round(v[1]), round(v[2])) for k, v in total.items()}
    # "?": the hour before Wi-Fi was said, 100 s before a sleep, and the
    # sleep that did not happen. Power, the gap and the restarts are out.
    assert got == {"?": (3600 + 100 + 600, 3, 80), "on": (1800, 2, 70),
                   "sleep": (86400, 1, 40), "off": (10, 0, 0)}, got
    assert "1.00 %/day" in report(parse(log))
    assert report([]) == "Nothing to count yet."
    print("ok")


def main(a):
    if a == ["--self-test"]:
        return self_test()
    if any(v.startswith("-") for v in a):
        sys.exit(__doc__)
    text = "".join(open(p, errors="replace").read() for p in a) if a else fetch()
    print(report(parse(text)))


if __name__ == "__main__":
    main(sys.argv[1:])
