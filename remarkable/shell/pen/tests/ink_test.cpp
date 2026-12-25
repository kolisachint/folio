// Host test for ink.h and protocol.h (no Qt, no tablet):
//   sh remarkable/shell/pen/tests/ink-test.sh
#include "../ink.h"

#include <cstdio>
#include <vector>

using namespace folio;

static int failures = 0;
#define CHECK(x)                                                       \
    do {                                                               \
        if (!(x)) {                                                    \
            printf("not ok: %s:%d %s\n", __FILE__, __LINE__, #x);      \
            ++failures;                                                \
        }                                                              \
    } while (0)

struct Page {
    std::vector<uint8_t> px = std::vector<uint8_t>(size_t(kPageW) * kPageH, 255);
    uint8_t *data() { return px.data(); }
    int at(int x, int y) const { return px[size_t(y) * kPageW + size_t(x)]; }
    void fill(const Box &b, uint8_t v)
    {
        for (int y = b.y0; y < b.y1; ++y)
            for (int x = b.x0; x < b.x1; ++x)
                px[size_t(y) * kPageW + size_t(x)] = v;
    }
    int dark(const Box &b) const
    {
        int n = 0;
        for (int y = b.y0; y < b.y1; ++y)
            for (int x = b.x0; x < b.x1; ++x)
                n += at(x, y) < 255;
        return n;
    }
    // The height of the ink in column x.
    int thick(int x) const { return dark({x, 0, x + 1, kPageH}); }
};

static void stroke(LiveInk &ink, Page &p, Point a, Point b)
{
    ink.down(p.data(), a);
    ink.move(p.data(), b);
    ink.up(p.data());
}

int main()
{
    { // Every width draws a line of that width, and reports the box it drew in.
        for (int w : {1, 2, 5, 6, 8, 9, 13, 15, 36, 163, 200}) {
            LiveInk ink;
            Page p;
            ink.set(kInkOnly, 0, 0, kPageW, kPageH, kStylePen, w);
            Box box = ink.down(p.data(), Point{300, 500});
            box = box.join(ink.move(p.data(), Point{700, 500}));
            // Anti-aliased: full width w, plus at most the faint outer pixel row.
            CHECK(p.thick(500) == w || p.thick(500) == w + 1);
            CHECK(p.dark(box) == p.dark(kPageBox));
            CHECK(p.at(500, 500) < 128);  // centre dark (a 1px line is half-covered)
        }
    }
    { // Width 0 is the first version's pen and highlighter; too wide is capped.
        LiveInk ink;
        ink.set(1, 0, 0, 100, 100, 0, 0);
        CHECK(ink.width() == 4);
        ink.set(1, 0, 0, 100, 100, 1, 0);
        CHECK(ink.width() == 36);
        ink.set(1, 0, 0, 100, 100, 7, 1 << 30);
        CHECK(ink.style() == kStylePen && ink.width() == kMaxInkWidth);
        ink.set(0, 0, 0, 0, 0, 0, 0);
        CHECK(!ink.on());
        ink.set(1, 0x7fffffff, 5, 0x7fffffff, 10, 0, 0);
        CHECK(!ink.on());
        ink.set(1, -50, -50, 0x7fffffff, 0x7fffffff, 0, 0);
        CHECK(ink.on() && ink.rects()[0].x1 == kPageW && ink.rects()[0].y0 == 0);
    }
    { // A stroke keeps the width (and style) it went down with: an INK
      // width change mid-stroke, and one while it waits for a PRESENT,
      // must not redraw it at the new width.
        LiveInk ink;
        Page p;
        ink.setCounted(true);
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 2);
        ink.down(p.data(), {300, 500});
        ink.move(p.data(), {500, 500});
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 40); // width changes mid-stroke
        ink.move(p.data(), {700, 500});
        ink.up(p.data());
        CHECK(p.thick(400) == 2 && p.thick(600) == 2);
        // Waiting stroke redrawn by a PRESENT after another width change:
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 60);
        p.fill(kPageBox, 255);
        ink.presented(p.data(), kPageBox, 0); // core has not seen it: back on top
        CHECK(p.thick(500) == 2);
        CHECK(p.at(500, 500) < 255 && p.at(500, 480) == 255); // no 60-wide halo
    }
    { // The highlighter only darkens: print stays, a second pass changes nothing.
        LiveInk ink;
        Page p;
        p.fill({400, 480, 420, 520}, 0);
        ink.set(1, 0, 0, kPageW, kPageH, kStyleHighlighter, 40);
        stroke(ink, p, {300, 500}, {600, 500});
        CHECK(p.at(410, 500) == 0 && p.at(500, 500) == kHighlighterGray);
        const auto once = p.px;
        stroke(ink, p, {600, 500}, {300, 500});
        CHECK(p.px == once);
    }
    { // A stroke stays in the rectangle it starts in; outside there is no ink.
        LiveInk ink;
        Page p;
        ink.set(kInkOnly, 0, 124, 1404, 650, kStylePen, 8);
        ink.set(kInkMore, 0, 866, 1404, 1006, kStylePen, 8);
        stroke(ink, p, {200, 700}, {200, 1000});
        CHECK(p.at(200, 773) == 0 && p.at(200, 774) == 255 && p.at(200, 900) == 255);
        stroke(ink, p, {400, 900}, {400, 700});
        CHECK(p.at(400, 866) == 0 && p.at(400, 865) == 255);
        const int before = p.dark(kPageBox);
        stroke(ink, p, {600, 800}, {600, 1000});  // starts between them
        stroke(ink, p, {600, 60}, {600, 400});    // starts in the bar
        CHECK(p.dark(kPageBox) == before);
    }
    { // The eraser draws nothing.
        LiveInk ink;
        Page p;
        ink.set(1, 0, 0, kPageW, kPageH, kStyleEraser, 30);
        CHECK(ink.on() && ink.down(p.data(), Point{500, 500}).empty());
        CHECK(ink.move(p.data(), Point{600, 500}).empty() && p.dark(kPageBox) == 0);
    }
    { // A PRESENT that holds stroke 1 leaves strokes 2 and 3 on the page.
        LiveInk ink;
        Page p;
        ink.setCounted(true);
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 8);
        stroke(ink, p, {100, 100}, {200, 100});
        stroke(ink, p, {100, 200}, {200, 200});
        ink.down(p.data(), Point{100, 300});
        ink.move(p.data(), Point{150, 300});
        const Box r{0, 0, 180, 400};
        p.fill(r, 255);
        ink.presented(p.data(), r, 1);
        CHECK(p.at(150, 100) == 255);
        CHECK(p.at(150, 200) == 0 && p.at(130, 300) == 0);
        CHECK(p.at(190, 100) == 0);  // outside the PRESENT: untouched
        CHECK(ink.waiting() == 2);
        ink.move(p.data(), Point{200, 300});  // and the third goes on
        ink.up(p.data());
        CHECK(p.at(190, 300) == 0);
        p.fill(r, 255);
        ink.presented(p.data(), r, 3);
        CHECK(p.dark(r) == 0 && ink.waiting() == 0);
    }
    { // A core that does not count: a PRESENT replaces all finished strokes.
        LiveInk ink;
        Page p;
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 8);
        stroke(ink, p, {100, 100}, {200, 100});
        p.fill(kPageBox, 255);
        ink.presented(p.data(), kPageBox, 0);
        CHECK(p.dark(kPageBox) == 0 && ink.waiting() == 0);
    }
    { // Ups before the core connected were never sent to it: aligning
      // at connect restarts the ids, so the newest stroke is not
      // redrawn on another page by a PRESENT counted from the core's 0.
        LiveInk ink;
        Page p;
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 8);
        stroke(ink, p, {100, 100}, {200, 100}); // up counted, never sent
        stroke(ink, p, {100, 200}, {200, 200}); // the newest stroke
        CHECK(ink.waiting() == 2);
        ink.coreConnected();
        CHECK(ink.waiting() == 0);
        ink.setCounted(true);
        stroke(ink, p, {100, 300}, {200, 300}); // id 1 in the core's count
        p.fill(kPageBox, 255);
        ink.presented(p.data(), kPageBox, 1); // core holds this one
        CHECK(p.dark(kPageBox) == 0 && ink.waiting() == 0);
        stroke(ink, p, {100, 400}, {200, 400}); // id 2, core has seen 1
        p.fill(kPageBox, 255);
        ink.presented(p.data(), kPageBox, 1);
        CHECK(p.at(150, 400) == 0 && ink.waiting() == 1); // stays on top
    }
    { // Strokes nobody presents do not pile up; changing the tool keeps them.
        LiveInk ink;
        Page p;
        ink.setCounted(true);
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 2);
        for (int i = 0; i < 60; ++i) {
            ink.down(p.data(), Point{10, 10});
            for (int k = 0; k < 500; ++k)
                ink.move(p.data(), Point{10 + k, 10 + k % 7}, k * 2);
            ink.up(p.data());
        }
        // 501 a stroke now: the up-flush to the pen's true end is a point too.
        CHECK(ink.waiting() == kMaxInkPoints / 501);
        ink.set(1, 0, 0, kPageW, kPageH, kStyleEraser, 0);
        CHECK(ink.waiting() == kMaxInkPoints / 501);
    }
    { // The wire: spare fields survive.
        const Msg m = makeMsg(kInk, kInkMore, 1, 2, 3, 4, kStyleHighlighter, 41);
        uint8_t b[32];
        encode(m, b);
        const Msg n = decode(b);
        CHECK(n.type == kInk && n.f[0] == kInkMore && n.f[5] == 1 && n.f[6] == 41);
        CHECK(b[28] == 41 && b[0] == 7);
    }
    { // Sub-pixel places and the filter: a slow, jittery hand draws a steady dot;
      // a fast hand's line ends where the pen ends (flush on up).
        LiveInk ink;
        Page p;
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 3);
        ink.down(p.data(), FPoint{500 * 256 + 65, 500 * 256 + 65}, 0);
        for (int i = 1; i < 200; ++i) {
            const int j = (i % 2 ? 100 : -100);  // +/-0.4 px jitter at 2 ms
            ink.move(p.data(), FPoint{500 * 256 + 65 + j, 500 * 256 + 65 - j}, i * 2);
        }
        ink.up(p.data());
        // The 3px disc's worth, give or take the AA rim: jitter did not smear.
        CHECK(p.dark({490, 490, 515, 515}) <= 25);
        CHECK(p.at(500, 500) == 0);
    }
    { // Fast: 300 px/s in 2 ms steps. After up the drawn end is at the pen's
      // last place, not the filter's lagging one.
        LiveInk ink;
        Page p;
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 3);
        ink.down(p.data(), FPoint{300 * 256, 500 * 256}, 0);
        for (int i = 1; i <= 100; ++i)
            ink.move(p.data(), FPoint{(300 + (i * 3) / 5) * 256 + (i * 3 % 5) * 51, 500 * 256}, i * 2);
        ink.up(p.data());
        CHECK(p.at(359, 500) == 0);  // pen ended at x=360.4: ink reaches it
        CHECK(p.at(365, 500) == 255);
    }
    { // Anti-aliasing: a diagonal of width 3 has gray edge pixels, like the
      // core's line, instead of a binary stamp rim.
        LiveInk ink;
        Page p;
        ink.set(1, 0, 0, kPageW, kPageH, kStylePen, 3);
        ink.down(p.data(), FPoint{300 * 256, 300 * 256}, 0);
        ink.move(p.data(), FPoint{700 * 256, 700 * 256}, 10);
        ink.up(p.data());
        bool gray = false, black = false;
        for (int y = 480; y < 520 && !gray; ++y)
            for (int x = 480; x < 520; ++x) {
                const int v = p.at(x, y);
                gray = gray || (v > 0 && v < 255);
                black = black || v == 0;
            }
        CHECK(gray && black);
        CHECK(p.at(500, 500) == 0);
    }
    { // The filter numbers are the core's (ink.rs Smooth), so live and stored agree.
        CHECK(kSmoothMinCutoff == 12.0 && kSmoothBeta == 0.25 && kSmoothDCutoff == 20.0);
        SmoothAxis a;
        CHECK(a.push(10.0, 100) == 10.0);
        const double v = a.push(11.0, 102);
        // 1 px in 2 ms: speed estimate is still waking up, place moves partway.
        CHECK(v > 10.0 && v < 11.0);
    }
    printf(failures ? "ink test: %d failed\n" : "ink test: all passed\n", failures);
    return failures ? 1 : 0;
}
