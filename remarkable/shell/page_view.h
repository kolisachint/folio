#pragma once

// The page: one QQuickPaintedItem over a QImage (8-bit gray, 1404x1872). The
// epaper backend refuses QQuickWindow::createImageNode, so the page is painted
// here and update(rect) repaints only the rectangle that changed.
// Everything here runs on the GUI thread.

#include <QHash>
#include <QImage>
#include <QPoint>
#include <QQuickPaintedItem>
#include <QRect>
#include <QTimer>
#include <QtQml/qqmlregistration.h>

#include <cstdint>
#include <vector>

#include "pen_reader.h"

class CoreLink;

class PageView : public QQuickPaintedItem {
    Q_OBJECT
    QML_ELEMENT

public:
    explicit PageView(QQuickItem *parent = nullptr);
    ~PageView() override;

    // Pen contact thresholds on raw ABS_PRESSURE (0..4095) and ABS_DISTANCE
    // (0..255). Distance matters because a worn tip can stick pressed and then
    // reports near full pressure in the air.
    void setPenThresholds(int penDown, int penUp, int distDown, int distUp);
    // Connects the core's PRESENT and INK messages and sends PRESENTED and TOUCH/PEN.
    void attachCore(CoreLink *core);

    // Milliseconds (monotonic) since the last touch or pen contact. Hover does
    // not count, and neither does a finger that lies still and sends nothing.
    qint64 idleMs() const;

    void paint(QPainter *painter) override;
    void touchEvent(QTouchEvent *event) override;

signals:
    // Five fingers held for 2 s: the shell quits, whatever the core does.
    void exitRequested();

private:
    void onPresent(int seq, int x, int y, int w, int h, int mode);
    void onInk(bool on, int x, int y, int w, int h, int style);
    void onPenBatch(const std::vector<PenSnapshot> &batch);
    void onPen(const PenSnapshot &s);
    void penDownAt(const PenSnapshot &s);
    void penMoveTo(const PenSnapshot &s);
    void penUpAt();
    void cancelTouches();
    bool penNear(qint64 nowMs) const;  // in range, or left under 500 ms ago
    void drawInk(QPoint from, QPoint to);
    void stampHighlight(int cx, int cy);  // one 36 px disc, darken-only, clipped to inkRect_
    // The one place where the epaper refresh mode will be set (EPScreenModeItem).
    // Not known yet: only logs for now.
    void refreshFor(int mode, const QRect &r);

    CoreLink *core_ = nullptr;
    QImage page_;
    PenReader pen_;
    int penDown_ = 200;
    int penUp_ = 100;
    int distDown_ = 12;
    int distUp_ = 20;

    // Pen contact (GUI thread).
    bool inRange_ = false;
    qint64 lastLeftMs_ = -1000000;
    bool contact_ = false;
    PenSnapshot last_;

    qint64 lastContactMs_;  // see idleMs()

    // Touch: the ids sent as down, with their last page point.
    QHash<int, QPoint> touches_;
    QTimer fiveTimer_;

    // Live ink, off by default. Drawn only inside inkRect_. inkStyle_: 0 pen, 1 highlighter.
    bool inkOn_ = false;
    int inkStyle_ = 0;
    QRect inkRect_;
    QRect inkDirty_;  // joined box of the ink drawn in this batch, painted once
};
