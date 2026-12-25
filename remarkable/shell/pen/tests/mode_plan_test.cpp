// Host test for mode_plan.h (no Qt, no tablet):
//   sh remarkable/shell/pen/tests/mode-plan-test.sh
//
// Damage is counted by the rule measured on the tablet (rm.* logs,
// 2026-12-25): a frame damages its update rectangles, plus the old and
// new rectangles of every mode item that changed (geometry or mode).
// A placement that does not change damages nothing.
#include "../mode_plan.h"

#include <algorithm>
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

static long long boxArea(const Box &b)
{
    return b.empty() ? 0 : static_cast<long long>(b.x1 - b.x0) * (b.y1 - b.y0);
}

// Exact union area by coordinate compression.
static long long unionArea(std::vector<Box> rs)
{
    std::vector<int> xs, ys;
    for (const Box &b : rs) {
        if (b.empty())
            continue;
        xs.push_back(b.x0);
        xs.push_back(b.x1);
        ys.push_back(b.y0);
        ys.push_back(b.y1);
    }
    if (xs.empty())
        return 0;
    std::sort(xs.begin(), xs.end());
    xs.erase(std::unique(xs.begin(), xs.end()), xs.end());
    std::sort(ys.begin(), ys.end());
    ys.erase(std::unique(ys.begin(), ys.end()), ys.end());
    long long total = 0;
    for (size_t i = 0; i + 1 < xs.size(); ++i)
        for (size_t j = 0; j + 1 < ys.size(); ++j) {
            const int cx = (xs[i] + xs[i + 1]) / 2, cy = (ys[j] + ys[j + 1]) / 2;
            for (const Box &b : rs)
                if (b.has({cx, cy})) {
                    total += static_cast<long long>(xs[i + 1] - xs[i]) * (ys[j + 1] - ys[j]);
                    break;
                }
        }
    return total;
}

struct Sim {
    ModePlan plan;
    // Damage of a frame, given the item states before it was produced.
    long long damage(const std::array<ModeItemState, kItemCount> &before, const Frame &f) const
    {
        std::vector<Box> rs = f.updates;
        for (const Placement &p : f.placements) {
            if (before[p.item].on)
                rs.push_back(before[p.item].rect);
            if (p.on)
                rs.push_back(p.rect);
        }
        return unionArea(rs);
    }
    // One event: returns the damage it caused.
    template <typename Fn> long long step(Fn fn)
    {
        const auto before = plan.items();
        return damage(before, fn(plan));
    }
};

// What PenSurface::onInk hands the plan (pen_surface.cpp): the tool
// flag is "INK on and the pen style", over LiveInk's rectangles.
static void shellOnInk(ModePlan &plan, LiveInk &ink, int on, int x, int y, int w, int h,
                       int style, int width)
{
    ink.set(on, x, y, w, h, style, width);
    plan.onInkAreas(on != kInkOff && ink.style() == kStylePen, ink.rects());
}

static const Box kPage{0, 0, kPageW, kPageH};
static const Box kArea{0, 49, kPageW, 1824};  // one writing area, as in the logs

int main()
{
    // Ten quick strokes: at the page-show PRESENT (mode 1, clean) the
    // ink items stay off inside its full damage; the first hover turns
    // them on (one Pen refresh of the area, on an idle screen). After
    // that, ten strokes cost only their own settling rectangles, and
    // hover / re-sent INK cost 0.
    {
        Sim s;
        s.plan.onInkAreas(true, {kArea});
        long long d = s.step([&](ModePlan &p) { return p.onPresent(kModeFullClean, kPage); });
        CHECK(d == boxArea(kPage));
        CHECK(!s.plan.items()[kItemInk0].on);  // clean present: ink suspended
        d = s.step([&](ModePlan &p) { return p.onPenInRange(true, 0); });
        CHECK(d == boxArea(kArea));  // restored once, before any contact
        CHECK(s.plan.items()[kItemInk0].on && s.plan.items()[kItemInk0].mode == kItemPen);
        for (int stroke = 0; stroke < 10; ++stroke) {
            const int64_t t = 1000 + stroke * 4000;
            d = s.step([&](ModePlan &p) { return p.onPenInRange(true, t); });
            CHECK(d == 0);  // ink already placed Pen over the area
            const Box dirty{100 + stroke * 10, 500, 300 + stroke * 10, 520};
            s.plan.onPenDirty(dirty);
            s.step([&](ModePlan &p) { return p.onPenInRange(true, t + 100); });  // still in
            s.plan.onInkAreas(true, {kArea});                                    // core re-sends INK
            const Box settle{dirty.x0 - 30, dirty.y0 - 30, dirty.x1 + 30, dirty.y1 + 30};
            d = s.step([&](ModePlan &p) { return p.onPresent(kModeContent, settle); });
            CHECK(d == boxArea(settle));  // Pen settling present, nothing else touched
            s.step([&](ModePlan &p) { return p.onPenInRange(false, t + 200); });
        }
    }
    // A stroke, then a page turn: the turn is clean (one full refresh,
    // ink off inside it), the pen coming back costs one Pen refresh of
    // the area, and the next stroke's settle is small again.
    {
        Sim s;
        s.plan.onInkAreas(true, {kArea});
        s.step([&](ModePlan &p) { return p.onPresent(kModeFullClean, kPage); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 0); });
        s.plan.onPenDirty({100, 500, 300, 520});
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 100); });
        long long d = s.step([&](ModePlan &p) { return p.onPresent(kModeContent, {70, 470, 330, 550}); });
        CHECK(d == boxArea({70, 470, 330, 550}));
        d = s.step([&](ModePlan &p) { return p.onPresent(kModeContent, kPage); });
        CHECK(d == boxArea(kPage));  // exactly one refresh of the area
        CHECK(!s.plan.items()[kItemInk0].on);
        d = s.step([&](ModePlan &p) { return p.onPenInRange(true, 5000); });
        CHECK(d == boxArea(kArea));  // pen back in range: Pen restored once
        CHECK(s.plan.items()[kItemInk0].on);
        s.plan.onPenDirty({200, 600, 260, 640});
        d = s.step([&](ModePlan &p) { return p.onPresent(kModeContent, {170, 570, 290, 670}); });
        CHECK(d == boxArea({170, 570, 290, 670}));
    }
    // A stroke, then a pause: settle_ms after leaving range, one
    // Content refresh of the inked box only. Coming back cancels a
    // pending settle; after a settle, the next hover restores Pen on
    // the settle box only (the ink items never moved).
    {
        Sim s;
        s.plan.onInkAreas(true, {kArea});
        s.step([&](ModePlan &p) { return p.onPresent(kModeFullClean, kPage); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 0); });
        s.plan.onPenDirty({101, 500, 303, 521});  // unaligned x on purpose
        s.step([&](ModePlan &p) { return p.onPresent(kModeContent, {71, 470, 333, 551}); });
        // Out of range, back in range at +1000 (before 1500): cancelled.
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 1000); });
        CHECK(s.plan.settleAtMs() == 2500);
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 2000); });
        CHECK(s.plan.settleAtMs() == -1);
        long long d = s.step([&](ModePlan &p) { return p.onSettleDue(2600); });
        CHECK(d == 0);
        // Out again and stay out: at +1500 the settle fires once.
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 3000); });
        d = s.step([&](ModePlan &p) { return p.onSettleDue(4499); });
        CHECK(d == 0);
        CHECK(s.plan.settleAtMs() == 4500); // early: still pending, caller re-arms
        const Box aligned{96, 500, 304, 521};  // 101->96, 303->304 (multiples of 8)
        d = s.step([&](ModePlan &p) { return p.onSettleDue(4500); });
        CHECK(d == boxArea(aligned));
        CHECK(s.plan.items()[kItemSettle].on && s.plan.items()[kItemSettle].mode == kItemContent);
        CHECK(s.plan.items()[kItemInk0].on);  // ink items never moved
        // Second settle with no new ink: nothing.
        d = s.step([&](ModePlan &p) { return p.onSettleDue(9000); });
        CHECK(d == 0);
        // Pen back: only the settle box is restored to Pen.
        d = s.step([&](ModePlan &p) { return p.onPenInRange(true, 10000); });
        CHECK(d == boxArea(aligned));
        CHECK(s.plan.items()[kItemSettle].mode == kItemPen);
        // A new page: no Pen box of the old one stays on top of it.
        d = s.step([&](ModePlan &p) { return p.onPresent(kModeContent, kPage); });
        CHECK(d == boxArea(kPage));
        CHECK(!s.plan.items()[kItemSettle].on);
        // Settled, then the writing is closed: gone with the next picture.
        // The core's ink-off is style pen with an empty rectangle
        // (proto.rs ink_off); LiveInk keeps the style and clears the
        // rects, so the shell hands the plan (false, {}) - never the
        // old (style == pen, {}) = (true, {}).
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 11000); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 12000); });
        s.plan.onPenDirty({100, 500, 300, 520});
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 13000); });
        s.step([&](ModePlan &p) { return p.onSettleDue(14500); });
        CHECK(s.plan.items()[kItemSettle].on);
        LiveInk inkOff;
        shellOnInk(s.plan, inkOff, kInkOff, 0, 0, 0, 0, kStylePen, 0);
        CHECK(inkOff.style() == kStylePen && inkOff.rects().empty());
        s.step([&](ModePlan &p) { return p.onPresent(kModeContent, kPage); });
        CHECK(!s.plan.items()[kItemSettle].on);
    }
    // Ink off, then a small PRESENT (not a page turn): the ink and
    // settle items come away with it. The damage is the old ink area
    // (the Pen item leaving) plus the PRESENT inside it - never the
    // whole page. Holds for a mode 2 step too, not only mode 0.
    for (int mode : {kModeContent, kModeFastUi}) {
        Sim s;
        LiveInk ink;
        shellOnInk(s.plan, ink, kInkOnly, 0, 49, kPageW, 1824 - 49, kStylePen, 4);
        s.step([&](ModePlan &p) { return p.onPresent(kModeFullClean, kPage); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 0) ; });
        CHECK(s.plan.items()[kItemInk0].on);
        s.plan.onPenDirty({101, 500, 303, 521});
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 100); });
        s.step([&](ModePlan &p) { return p.onSettleDue(1600); });
        CHECK(s.plan.items()[kItemSettle].on);
        shellOnInk(s.plan, ink, kInkOff, 0, 0, 0, 0, kStylePen, 0);
        const Box small{70, 470, 330, 550};
        long long d = s.step([&](ModePlan &p) { return p.onPresent(mode, small); });
        CHECK(!s.plan.items()[kItemInk0].on);
        CHECK(!s.plan.items()[kItemSettle].on);
        CHECK(d == boxArea(kArea));
        CHECK(d < boxArea(kPage));
        // A small mode 0 with no ink areas left never puts Pen back:
        // the ink item stays off at the next hover too.
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 5000); });
        CHECK(!s.plan.items()[kItemInk0].on);
    }
    // The sequence in the review: writing, INK off, a full PRESENT of
    // a new page, INK on again, then a small PRESENT (a bubble). The
    // Pen item must not be placed over the whole page by that small
    // PRESENT; it comes back at the next hover, as after any clean
    // PRESENT.
    {
        Sim s;
        LiveInk ink;
        shellOnInk(s.plan, ink, kInkOnly, 0, 49, kPageW, 1824 - 49, kStylePen, 4);
        s.step([&](ModePlan &p) { return p.onPresent(kModeFullClean, kPage); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 0); });
        CHECK(s.plan.items()[kItemInk0].on); // writing: Pen item placed
        shellOnInk(s.plan, ink, kInkOff, 0, 0, 0, 0, kStylePen, 0);
        s.step([&](ModePlan &p) { return p.onPresent(kModeContent, kPage); }); // new page
        CHECK(!s.plan.items()[kItemInk0].on);
        shellOnInk(s.plan, ink, kInkOnly, 0, 49, kPageW, 1824 - 49, kStylePen, 4);
        const Box bubble{100, 800, 400, 900};
        s.step([&](ModePlan &p) { return p.onPresent(kModeContent, bubble); });
        CHECK(!s.plan.items()[kItemInk0].on); // not placed by the small PRESENT
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 100); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 200); });
        CHECK(s.plan.items()[kItemInk0].on); // hover restores it, as usual
    }
    // Screen modes enabled late (pen.conf 0 -> 1 while running): the
    // plan replays everything it currently wants, as newly emitted.
    {
        Sim s;
        s.plan.onInkAreas(true, {kArea});
        s.step([&](ModePlan &p) { return p.onPresent(kModeFullClean, kPage); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 0); }); // ink item on
        const Frame f = s.plan.replayPlacements();
        CHECK(f.placements.size() == 1);
        CHECK(f.placements[0].item == kItemInk0 && f.placements[0].on &&
              f.placements[0].mode == kItemPen && f.placements[0].rect.x0 == kArea.x0 &&
              f.placements[0].rect.y0 == kArea.y0 && f.placements[0].rect.x1 == kArea.x1 &&
              f.placements[0].rect.y1 == kArea.y1);
        CHECK(s.plan.items()[kItemInk0].on); // wanting unchanged
        // Nothing wanted: nothing replayed.
        Sim empty;
        CHECK(empty.plan.replayPlacements().placements.empty());
    }
    // Three animation steps and a clean end: one growing union item,
    // x-aligned; a step inside the union changes nothing; the closing
    // Content PRESENT removes the item inside its own rectangle.
    {
        Sim s;
        const Box a{101, 100, 401, 250};   // unaligned x
        const Box ua{96, 100, 408, 250};   // aligned union after step 1
        long long d = s.step([&](ModePlan &p) { return p.onPresent(kModeAnimation, a); });
        CHECK(d == boxArea(ua));
        CHECK(s.plan.items()[kItemPresent].rect.x0 == ua.x0 &&
              s.plan.items()[kItemPresent].rect.x1 == ua.x1 &&
              s.plan.items()[kItemPresent].mode == kItemAnimation);
        const Box b{150, 120, 500, 300};
        const Box ub{96, 100, 504, 300};
        d = s.step([&](ModePlan &p) { return p.onPresent(kModeAnimation, b); });
        CHECK(d == boxArea(ub));  // growth damages old+new = the new union
        const Box c{200, 150, 300, 200};  // inside the union
        d = s.step([&](ModePlan &p) { return p.onPresent(kModeAnimation, c); });
        CHECK(d == boxArea(c));  // nothing moved
        d = s.step([&](ModePlan &p) { return p.onPresent(kModeContent, ub); });
        CHECK(d == boxArea(ub));  // item removed inside the PRESENT's own rect
        CHECK(!s.plan.items()[kItemPresent].on);
        // A Ui step after that starts a fresh union in Ui mode.
        d = s.step([&](ModePlan &p) { return p.onPresent(kModeFastUi, {48, 196, 695, 844}); });
        const Box uu{48, 196, 696, 844};
        CHECK(d == boxArea(uu));
        CHECK(s.plan.items()[kItemPresent].mode == kItemUi);
    }
    // Tool off (highlighter): the ink items come off at the next
    // PRESENT, riding its damage; the settle box still settles.
    {
        Sim s;
        s.plan.onInkAreas(true, {kArea});
        s.step([&](ModePlan &p) { return p.onPresent(kModeFullClean, kPage); });
        s.step([&](ModePlan &p) { return p.onPenInRange(true, 0); });  // ink on
        s.plan.onInkAreas(false, {kArea});
        long long d = s.step([&](ModePlan &p) { return p.onPresent(kModeFastUi, {0, 1700, 1404, 1824}); });
        CHECK(!s.plan.items()[kItemInk0].on);
        CHECK(d == unionArea({{0, 49, 1404, 1824}, {0, 1700, 1404, 1824}}));
        s.plan.onPenDirty({100, 500, 300, 540});
        s.step([&](ModePlan &p) { return p.onPenInRange(false, 0); });
        d = s.step([&](ModePlan &p) { return p.onSettleDue(1500); });
        CHECK(d == boxArea({96, 500, 304, 540}));
    }
    printf(failures ? "mode plan test: %d failed\n" : "mode plan test: all passed\n", failures);
    return failures ? 1 : 0;
}
