#pragma once

// Which EPScreenModeItem gets which rectangle, and when -
// the decisions only, no Qt (like ink.h; host-tested in
// tests/mode_plan_test.cpp). PageView feeds it events (INK areas, PRESENTs,
// pen in-range edges, dirty boxes, the settle timer) and applies the
// Placements it returns to screen_modes items, plus update() for each
// rectangle in Frame.updates.
//
// Why (measured on the tablet, libqsgepaper logs with rm.*=true):
// changing a mode item's geometry damages its OLD and NEW rectangles
// together, and a mode change damages its rectangle, while a rectangle
// that does not change costs nothing. So the placements are meant to be
// boring:
// - Ink items (one per INK area, Pen): placed once over the areas and
//   left alone through strokes and settling PRESENTs. A settling PRESENT
//   inside an area is then a Pen update of its own small rectangle.
//   They come off only for a clean PRESENT (below), and come back when
//   the pen next comes into range - never at contact, never mid-stroke.
// - Present item (Animation/Ui only): Content is the plugin default, so
//   Content PRESENTs need no item. Steps of 2/3 share one rectangle,
//   the union of the steps since the last Content PRESENT, x-aligned
//   to 8 (the panel cuts x to a multiple of 8; an unaligned width
//   leaves a mono strip). It never shrinks during a sequence; the
//   Content PRESENT that ends the sequence removes it, its damage
//   already covered by that PRESENT's rectangle.
// - Settle item: after the pen has been out of range for settleMs, one
//   Content refresh of the inked box (edges and grid lines under Pen
//   updates come out clean), then Pen again at the next hover. The pen
//   coming back cancels a pending settle.
//
// A PRESENT is clean when it must be refreshed in Content although a
// Pen item lies over it: mode 1 (full clean), or mode 0 whose rectangle
// covers at least 90% of an ink area (page turn, zoom, bar close). A
// small mode 0 inside an area is a settling PRESENT and stays Pen.
// Cleaning takes the ink items off in that same frame: the damage is
// that PRESENT's rectangle (which covers them) - one refresh, no
// second one, because coming back waits for a hover with no frame of
// its own. mode 1 also asks for the ghost blink; PageView runs it
// after the frame lands, not before (before would flash the old
// picture: measured as a separate full swapBuffers QFlags(0x1)).

#include "ink.h"
#include "protocol.h"

#include <array>
#include <cstdint>
#include <vector>

namespace folio {

// EPScreenModeItem::Mode values (the plugin's enum).
enum ItemMode : int {
    kItemPen = 0,
    kItemMono = 1,
    kItemAnimation = 2,
    kItemUi = 3,
    kItemContent = 4,
};

// Item slots in a Frame. PageView maps them onto screen_modes items.
constexpr int kItemPresent = 0;
constexpr int kItemInk0 = 1;  // 1..4: one per INK area
constexpr int kItemSettle = 5;
constexpr int kItemCount = 6;

struct ModeItemState {
    bool on = false;
    Box rect;
    int mode = -1;
    bool operator==(const ModeItemState &o) const
    {
        return on == o.on && rect.x0 == o.rect.x0 && rect.y0 == o.rect.y0 && rect.x1 == o.rect.x1 &&
               rect.y1 == o.rect.y1 && mode == o.mode;
    }
    bool operator!=(const ModeItemState &o) const { return !(*this == o); }
};

struct Placement {
    int item = 0;
    int mode = -1;  // ItemMode when on
    Box rect;       // empty when !on
    bool on = false;
};

struct Frame {
    std::vector<Placement> placements;  // only items that change
    std::vector<Box> updates;           // rectangles for update()
    bool ghostClear = false;            // mode 1: blink after this frame
};

class ModePlan {
public:
    // How long the pen must be out of range before the one Content
    // settle refresh. 0 = never. Times are the caller's monotonic ms.
    void setSettleMs(int64_t ms) { settleMs_ = ms < 0 ? 0 : ms; }
    int64_t settleMs() const { return settleMs_; }
    int64_t settleAtMs() const { return settleAt_; }  // -1: no settle pending

    const std::array<ModeItemState, kItemCount> &items() const { return emitted_; }

    // INK from the core. Only records: placement waits for the next
    // PRESENT (whose damage covers the change) or the next pen hover.
    // No areas (INK off, or every rectangle clipped away) is never the
    // pen tool, whatever style arrived with it: the core's ink-off
    // carries style pen (proto.rs ink_off), and with empty areas a
    // "pen tool" here would leave the settle box on the new page.
    void onInkAreas(bool penTool, const std::vector<Box> &areas)
    {
        pendingAreas_.clear();
        for (const Box &b : areas) {
            const Box c = kPageBox.cut(b);
            if (!c.empty() && pendingAreas_.size() < kMaxInkRects)
                pendingAreas_.push_back(c);
        }
        pendingTool_ = penTool && !pendingAreas_.empty();
        hasPending_ = true;
    }

    // Every item the plan currently wants, as if newly emitted.
    // Screen modes were just enabled (pen.conf screen_modes 0 -> 1
    // while running): the fresh items know nothing of what the plan
    // already decided, so the caller places these at once instead of
    // waiting for the next change that may never come.
    Frame replayPlacements()
    {
        emitted_ = {};
        Frame f;
        f.placements = changedItems();
        return f;
    }

    // A PRESENT of rectangle r (already clipped to the page), mode one
    // of protocol.h's PresentMode.
    Frame onPresent(int mode, const Box &r)
    {
        applyPendingInk();
        // INK off (no areas at all): the writing is over on every mode,
        // so the settle box goes with this PRESENT too - its removal
        // damages its own box, not the whole page. (A non-pen tool with
        // areas keeps the mode 0 rule below.) Suspend the ink items
        // too: if INK comes back on before the next hover, its Pen
        // item must not be placed by this next PRESENT (a small one
        // would put Pen mode over the whole page).
        if (inkAreas_.empty()) {
            forgetSettle();
            inkSuspended_ = true;
        }
        Frame f;
        if (mode == kModeFullClean) {
            f.ghostClear = true;
            clean();
        } else if (mode == kModeContent) {
            presentOff();
            if (coversInkArea(r)) {
                inkSuspended_ = true;
                forgetSettle();
            } else if (!inkPenTool_) {
                forgetSettle();  // the writing is over: no Pen box stays behind
            }
        } else {  // kModeFastUi, kModeAnimation (unknown modes land here too)
            const Box a = alignX(r);
            presentUnion_ = presentOn_ ? alignX(presentUnion_.join(a)) : a;
            presentOn_ = true;
            presentMode_ = mode == kModeAnimation ? kItemAnimation : kItemUi;
        }
        f.placements = changedItems();
        if (!r.empty())
            f.updates = {r};
        return f;
    }

    // The pen entered or left range (hover, not contact).
    Frame onPenInRange(bool inRange, int64_t nowMs)
    {
        if (inRange == inRange_)
            return {};
        inRange_ = inRange;
        if (inRange) {
            // Restore Pen before contact. The damage this causes (the
            // areas, and the settle box if it was mid-settle) lands on
            // an idle screen, not inside a stroke.
            inkSuspended_ = false;
            settleContent_ = false;
            settleAt_ = -1;
            applyPendingInk();
            Frame f;
            f.placements = changedItems();
            return f;
        }
        if (settleMs_ > 0 && !inkedBox_.empty())
            settleAt_ = nowMs + settleMs_;
        return {};
    }

    // Ink actually drawn by the shell (one LiveInk dirty box).
    void onPenDirty(const Box &b)
    {
        if (!b.empty())
            inkedBox_ = inkedBox_.join(b);
    }

    // The settle timer fired. One Content refresh of the inked box;
    // the settle item stays Pen after the next hover (see above).
    Frame onSettleDue(int64_t nowMs)
    {
        if (settleAt_ < 0 || nowMs < settleAt_)
            return {};
        if (inkedBox_.empty()) {
            settleAt_ = -1;
            return {};
        }
        settleAt_ = -1;
        settleRect_ = alignX(inkedBox_);
        inkedBox_ = {};
        settleContent_ = true;
        Frame f;
        f.placements = changedItems();
        f.updates = {settleRect_};
        return f;
    }

private:
    // x/w alignment: the panel refreshes x in multiples of 8, so align
    // the item to avoid a leftover mono strip beside it.
    static Box alignX(const Box &b)
    {
        const Box c = kPageBox.cut(b);
        if (c.empty())
            return c;
        Box a = c;
        a.x0 -= a.x0 % 8;
        a.x1 += (8 - a.x1 % 8) % 8;
        if (a.x1 > kPageW)
            a.x1 = kPageW;
        return a;
    }

    static int64_t area(const Box &b)
    {
        return b.empty() ? 0 : int64_t(b.x1 - b.x0) * (b.y1 - b.y0);
    }

    void applyPendingInk()
    {
        if (!hasPending_)
            return;
        inkPenTool_ = pendingTool_;
        inkAreas_ = pendingAreas_;
        hasPending_ = false;
    }

    void clean()
    {
        inkSuspended_ = true;
        presentOff();
        forgetSettle();
    }
    // A new picture: the settle item lies on top of everything, so left where
    // it was it would draw its box of the new page in Pen.
    void forgetSettle()
    {
        settleRect_ = {};
        settleContent_ = false;
        settleAt_ = -1;
        inkedBox_ = {};
    }
    void presentOff()
    {
        presentOn_ = false;
        presentUnion_ = {};
    }

    // A mode 0 PRESENT that (almost) wholly covers an ink area is a new
    // picture there, not a settling stroke: page turn, zoom, bar close.
    bool coversInkArea(const Box &r) const
    {
        if (!inkPenTool_)
            return false;
        for (const Box &a : inkAreas_) {
            const int64_t inside = area(r.cut(a));
            if (inside > 0 && inside * 10 >= area(a) * 9)
                return true;
        }
        return false;
    }

    // Diff the wanted placements against what was last emitted.
    std::vector<Placement> changedItems()
    {
        std::array<ModeItemState, kItemCount> want{};
        want[kItemPresent] = {presentOn_, presentOn_ ? presentUnion_ : Box{},
                              presentOn_ ? presentMode_ : -1};
        for (size_t i = 0; i < kMaxInkRects; ++i) {
            ModeItemState s;
            if (inkPenTool_ && !inkSuspended_ && i < inkAreas_.size() && !inkAreas_[i].empty())
                s = {true, inkAreas_[i], kItemPen};
            want[kItemInk0 + int(i)] = s;
        }
        want[kItemSettle] = {!settleRect_.empty(), settleRect_,
                             settleRect_.empty() ? -1 : (settleContent_ ? kItemContent : kItemPen)};
        std::vector<Placement> out;
        for (int i = 0; i < kItemCount; ++i) {
            if (want[i] != emitted_[i]) {
                out.push_back({i, want[i].mode, want[i].on ? want[i].rect : Box{}, want[i].on});
                emitted_[i] = want[i];
            }
        }
        return out;
    }

    int64_t settleMs_ = 1500;

    bool inkPenTool_ = false;      // applied INK areas: tool is the pen
    std::vector<Box> inkAreas_;    // applied INK areas
    bool pendingTool_ = false;     // recorded, not yet applied
    std::vector<Box> pendingAreas_;
    bool hasPending_ = false;
    bool inkSuspended_ = false;  // off since a clean PRESENT, until hover

    bool presentOn_ = false;
    Box presentUnion_;
    int presentMode_ = kItemUi;

    Box settleRect_;             // the settle item's box (empty = none)
    bool settleContent_ = false;  // mid-settle: Content until next hover
    Box inkedBox_;               // drawn since the last settle refresh
    int64_t settleAt_ = -1;

    bool inRange_ = false;
    std::array<ModeItemState, kItemCount> emitted_{};
};

} // namespace folio
