#pragma once

// Optional: tells reMarkable's epaper plugin which refresh mode to use for a
// part of the page, through its EPScreenModeItem (probe/page_item.cpp is where
// this was first tried). Undocumented, and not seen working in the app yet
// (verify), so it is off unless the shell runs with --screen-modes. Anything
// missing in the library leaves the plugin's own choice.
//
// Read in libqsgepaper.so (2026-12-25): the item's paint node carries its
// mode and its own rectangle; the renderer starts from EPScreenModeMap's
// uiScreenMode (Content, 4) for the whole damaged region and then lets each
// screen-mode node's rectangle override, in scene-graph order, last wins.
// So an ink rectangle placed after (above) a present rectangle wins where
// they overlap. The ink rectangle must stay tight around the stroke: a
// full-page Pen item would make the whole damage refresh as pen (verify).

#include <QRect>

class QQuickItem;

class ScreenModes {
public:
    // EPScreenModeItem::Mode, read from the library's enum (docs/FACTS.md).
    enum Mode { Pen = 0, Mono = 1, Animation = 2, Ui = 3, Content = 4 };

    // Makes the two items over `page`. False (logged) if the library has none.
    bool enable(QQuickItem *page);

    // A PRESENT of rectangle r: its mode, one of protocol.h's PresentMode.
    void present(int presentMode, const QRect &r);
    // Where live ink may be drawn; an empty rectangle while there is none.
    // The rectangle actually placed, so callers need not re-place it.
    void ink(const QRect &r);
    const QRect &inkRect() const { return inkRect_; }

private:
    struct Item {
        void *self = nullptr;
        int mode = -1;
    };
    void place(Item &item, Mode mode, const QRect &r);

    Item present_, ink_;
    QRect inkRect_;  // last rectangle given to ink(), empty when none
    void (*setMode_)(void *, int) = nullptr;
    int (*mode_)(const void *) = nullptr;  // read-back check, may be null
};
