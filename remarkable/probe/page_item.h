#pragma once

// The probe page: a QQuickPaintedItem over a QImage in memory. The epaper
// backend refuses QQuickWindow::createImageNode ("requesting unsupported image
// node, prefer to use QQuickPaintedItem", seen on the tablet 2026-12-23).
// Taps and ink draw into the QImage, then update(rect) repaints only that rect.

#include <QColor>
#include <QImage>
#include <QQuickPaintedItem>
#include <QRect>
#include <QtQml/qqmlregistration.h>

#include <cstdint>
#include <mutex>
#include <vector>

#include "pen_reader.h"

class PageItem : public QQuickPaintedItem {
    Q_OBJECT
    QML_ELEMENT

public:
    explicit PageItem(QQuickItem *parent = nullptr);
    ~PageItem() override;

    // Called from QML. Tap on the left half: a 200x200 square changes.
    Q_INVOKABLE void partialTap(qreal x, qreal y);
    // Called from QML. Tap on the right half: the other full page.
    Q_INVOKABLE void swapPage();

    void paint(QPainter *painter) override;

private:
    void onPen(const PenSample &s);
    void addLine(const PenSample &from, const PenSample &to);
    bool penIsNear() const;  // a recent pen contact: ignore taps it may cause
    void onFrameSwapped();   // may be the render thread
    void hookWindow();
    void printStats();       // GUI thread, on aboutToQuit

    QImage pages_[2];
    int page_ = 0;
    int tapCount_ = 0;

    // Pen state (GUI thread only).
    bool drawing_ = false;
    PenSample last_;
    qint64 lastPenNs_ = 0;
    PenReader pen_;

    // Pen times waiting to be painted, then waiting for the frame to swap.
    // paint() runs while the GUI thread is blocked or on the GUI thread.
    std::vector<qint64> pendingT0_;
    std::vector<qint64> inFlight_;

    // Shared between the render thread and the GUI thread.
    std::mutex mu_;
    std::vector<double> latencyMs_;
};
