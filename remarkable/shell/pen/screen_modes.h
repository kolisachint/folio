#pragma once

// Optional: tells reMarkable's epaper plugin which refresh mode to use for a
// part of the page, through its EPScreenModeItems (probe/page_item.cpp is
// where this was first tried). Undocumented, and not seen working in the app
// yet (verify). On by default through pen.conf screen_modes = 1; --screen-modes
// forces it on at start, and pen.conf 0 counts from the next start.
// Anything missing in the library leaves the plugin's own choice.
//
// The items are dumb: mode_plan.h decides which rectangle and mode each
// one gets, and when. This class only places them. Stacking (last wins
// where items overlap, measured on the tablet 2026-12-25): the ink items
// at the bottom, then the present item, then the settle item on top.
// An empty rectangle takes an item off; changing geometry or mode
// damages the old and new rectangles, so placements must stay boring -
// the plan class exists to keep them that way.

#include <QRect>

class QQuickItem;

class ScreenModes {
public:
    // EPScreenModeItem::Mode, read from the library's enum (docs/FACTS.md).
    enum Mode { Pen = 0, Mono = 1, Animation = 2, Ui = 3, Content = 4 };

    // Makes the items over `page`. False (logged) if the library has none.
    bool enable(QQuickItem *page);
    bool enabled() const { return setMode_ != nullptr; }

    // Place one item; an empty rectangle takes it off. Modes are
    // ItemMode values from mode_plan.h (same numbers as Mode above).
    void setPresent(int mode, const QRect &r);
    void setInk(int index, const QRect &r);  // Pen over INK area `index` (0..3)
    void setSettle(int mode, const QRect &r);

    // The whole-panel ghost blink. Call only after the new picture has
    // been drawn (PageView does, on frameSwapped): called earlier it
    // blinks the old picture, then the new one again in Content.
    bool clearGhostingNow();

private:
    struct Item {
        void *self = nullptr;
        int mode = -1;
    };
    void place(Item &item, int mode, const QRect &r);

    Item present_, ink_[4], settle_;
    void (*setMode_)(void *, int) = nullptr;
    int (*mode_)(const void *) = nullptr;  // read-back check, may be null
};
