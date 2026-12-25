#pragma once

// The page: one QQuickPaintedItem over a QImage (8-bit gray, 1404x1872). The
// epaper backend refuses QQuickWindow::createImageNode, so the page is painted
// here and update(rect) repaints only the rectangle that changed.
// Everything here runs on the GUI thread.
//
// Writing itself is not here: pen/pen_surface.h owns the detector, live
// ink, mode plan, settle timer, pen.conf reloading, tracing and the
// palm filter. This item only copies PRESENT rectangles into the page
// image, sends PRESENTED, maps touch points to page pixels (with their
// ellipse size and pressure), counts five fingers on the raw event --
// the way out that never depends on the core -- and forwards the
// surface's PEN/TOUCH results and update rectangles.

#include <QImage>
#include <QPointer>
#include <QQuickPaintedItem>
#include <QTimer>
#include <QtQml/qqmlregistration.h>

#include <cstdint>
#include <vector>

#include "pen_surface.h"

class CoreLink;
#ifdef FOLIO_HOST_TEST
class HostDriver;
#endif

class PageView : public QQuickPaintedItem {
    Q_OBJECT
    QML_ELEMENT

public:
    explicit PageView(QQuickItem *parent = nullptr);
    ~PageView() override;

    // The pen settings file (state/pen.conf under --root), owned by the
    // pen surface: written with defaults when missing, re-read on change.
    void setPenConfigFile(const QString &path);
    // Command-line --pen-down/--pen-up/--dist-down/--dist-up that were
    // actually given. They win over the file, on every load.
    void setPenCliOverrides(bool penDownSet, int penDown, bool penUpSet, int penUp,
                            bool distDownSet, int distDown, bool distUpSet, int distUp);
    // Connects the core's PRESENT and INK messages and sends PRESENTED and TOUCH/PEN.
    void attachCore(CoreLink *core);

    // --screen-modes: see pen/screen_modes.h.
    void useScreenModes();

    // --trace-ink (the pen surface times it; paint() tells it).
    void setTraceInk(bool on);
    void keepTraceInk() { pen_.keepTraceInk(); }
    bool traceInk() const { return pen_.traceInk(); }

    // Milliseconds (monotonic) since the last touch or pen contact. Hover does
    // not count, and neither does a finger that lies still and sends nothing.
    qint64 idleMs() const;

    void paint(QPainter *painter) override;
    void touchEvent(QTouchEvent *event) override;

signals:
    // Five fingers held for 2 s: the shell quits, whatever the core does.
    void exitRequested();

private slots:
    // The mode 1 ghost blink, once the frame has swapped (see the
    // windowChanged hook in the constructor). A named slot, not a
    // lambda: Qt 6 refuses UniqueConnection for lambdas, and a member
    // pointer can be disconnected by name when the window changes.
    void onFrameSwapped();

private:
#ifdef FOLIO_HOST_TEST
    friend class HostDriver;  // tests/host_driver.cpp
#endif
    QPointer<QQuickWindow> frameWindow_; // window frameSwapped is hooked to
    void onPresent(int seq, int x, int y, int w, int h, int mode, int penUps);
    void onInk(int on, int x, int y, int w, int h, int style, int width);
    void onTouchAreas(int on, int x, int y, int w, int h);
    void onPenBatch(const std::vector<PenSnapshot> &batch);

    CoreLink *core_ = nullptr;
    QImage page_;
    PenSurface pen_; // pen/pen_surface.h; constructed over page_.bits()
    QTimer fiveTimer_;
};
