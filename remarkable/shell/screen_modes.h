#pragma once

// Optional: tells reMarkable's epaper plugin which refresh mode to use for a
// part of the page, through its EPScreenModeItem (probe/page_item.cpp is where
// this was first tried). Undocumented, and not seen working in the app yet
// (verify), so it is off unless the shell runs with --screen-modes. Anything
// missing in the library leaves the plugin's own choice.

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
    void ink(const QRect &r);

private:
    struct Item {
        void *self = nullptr;
        int mode = -1;
    };
    void place(Item &item, Mode mode, const QRect &r);

    Item present_, ink_;
    void (*setMode_)(void *, int) = nullptr;
};
