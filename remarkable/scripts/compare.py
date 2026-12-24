#!/usr/bin/env python3
"""Compare a prototype picture with the app's, side by side.

  compare.py PROTO.png APP.png OUT.png [--ignore X,Y,W,H]... [--shift N]

OUT.png shows the prototype, the app, and the difference: both pictures faint,
with red where only the app has ink and blue where only the prototype has it.
Prints one line:

  score 97.3  ink 1.9% of page differs  worst area 1404x120+0+620 (12.4%)

The score is 100 minus the share of ink that has no partner within --shift
pixels (3) in the other picture, so one-pixel moves of letters cost nothing
and a missing button does. 100 = the same. The worst area is the band of 120
rows with the most unmatched ink; the number is its share of the band.

--ignore leaves a box out (a clock, a date). Needs Pillow only.
"""

import sys

from PIL import Image, ImageChops, ImageDraw, ImageFilter

BAND = 120


def load(path, size=None):
    im = Image.open(path).convert("L")
    return im if size in (None, im.size) else im.resize(size, Image.LANCZOS)


def count(mask):
    return mask.histogram()[255]


def unmatched(a, b, shift):
    """Where picture a is clearly darker than anything near it in b."""
    near = b.filter(ImageFilter.MinFilter(2 * shift + 1))
    return ImageChops.subtract(near, a).point(lambda v: 255 if v > 72 else 0)


def compare(proto, app, ignore=(), shift=3):
    """(score, proto-only mask, app-only mask, worst band)."""
    proto, app = proto.copy(), app.copy()
    for x, y, w, h in ignore:
        for im in (proto, app):
            im.paste(255, (x, y, x + w, y + h))
    lost, extra = unmatched(proto, app, shift), unmatched(app, proto, shift)
    # Specks are anti-aliasing, not a difference.
    lost, extra = (m.filter(ImageFilter.MedianFilter(3)) for m in (lost, extra))
    ink = lambda im: count(im.point(lambda v: 255 if v < 184 else 0))
    total = ink(proto) + ink(app)
    wrong = count(lost) + count(extra)
    both = ImageChops.lighter(lost, extra)
    w, h = proto.size
    bands = [(count(both.crop((0, y, w, min(h, y + BAND)))), y) for y in range(0, h, BAND)]
    score = 100.0 * (1 - min(1.0, wrong / total)) if total else (0.0 if wrong else 100.0)
    return score, lost, extra, max(bands, key=lambda b: (b[0], -b[1]))


def picture(proto, app, lost, extra):
    w, h = proto.size
    faint = ImageChops.blend(proto, app, 0.5).point(lambda v: 200 + v * 55 // 255)
    diff = Image.merge("RGB", (faint,) * 3)
    diff.paste((40, 60, 220), mask=lost)
    diff.paste((220, 0, 0), mask=extra)
    head, gap = 40, 12
    out = Image.new("RGB", (3 * w + 2 * gap, h + head), (120, 120, 120))
    d = ImageDraw.Draw(out)
    for i, (im, name) in enumerate(((proto, "prototype"), (app, "app"), (
            diff, "difference: red = only in the app, blue = only in the prototype"))):
        x = i * (w + gap)
        out.paste(im.convert("RGB"), (x, head))
        d.text((x + 10, 6), name, fill=(255, 255, 255), font_size=24)
    return out


def main(argv):
    ignore, shift, names = [], 3, []
    it = iter(argv)
    try:
        for a in it:
            if a == "--ignore":
                box = tuple(int(v) for v in next(it).split(","))
                if len(box) != 4:
                    raise ValueError
                ignore.append(box)
            elif a == "--shift":
                shift = max(0, min(20, int(next(it))))
            else:
                names.append(a)
        if len(names) != 3 or names[0].startswith("-"):
            raise ValueError
    except (ValueError, StopIteration):
        print(__doc__)
        return 2
    proto = load(names[0])
    app = load(names[1], proto.size)
    score, lost, extra, (worst, y) = compare(proto, app, ignore, shift)
    picture(proto, app, lost, extra).save(names[2])
    w, h = proto.size
    share = 100.0 * (count(lost) + count(extra)) / (w * h)
    line = "score %.1f  ink %.1f%% of page differs" % (score, share)
    if worst:
        band = min(BAND, h - y)
        line += "  worst area %dx%d+0+%d (%.1f%%)" % (w, band, y, 100.0 * worst / (w * band))
    print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
