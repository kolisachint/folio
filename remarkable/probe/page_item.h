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

// Set by main.cpp from --mode/--ab before the QML engine loads. g_probeMode is
// an EPScreenModeItem::Mode value (0 pen, 1 mono, 2 animation, 3 ui, 4
// content), or -1 for the plugin default. g_probeAB: left half default,
// right half g_probeMode.
extern int g_probeMode;
extern bool g_probeAB;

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
    // Called from QML. Full ghost-free refresh (see page_item.cpp cleanPage).
    Q_INVOKABLE void cleanPage();

    void paint(QPainter *painter) override;

private:
    void setupModeItems();  // dlsym EPScreenModeItem(s); logs and falls back if absent
    bool clearGhostingViaFramebuffer();
    void onPen(const PenSample &s);
    void addLine(const PenSample &from, const PenSample &to);
    bool penIsNear() const;  // a recent pen contact: ignore taps it may cause
    void onFrameSwapped();   // may be the render thread
    void hookWindow();
    void printStats();       // GUI thread, on aboutToQuit

    QImage pages_[2];
    int page_ = 0;
    int mode_ = -1;  // chosen mode, or -1 = plugin default
    bool ab_ = false;
    // EPScreenModeItem objects made by setupModeItems (opaque void*: the class
    // only exists inside libqsgepaper.so). modeItems_[i] carries modeItemsModes_[i].
    std::vector<void *> modeItems_;
    std::vector<int> modeItemsModes_;
    void (*epSetMode_)(void *, int) = nullptr;  // EPScreenModeItem::setMode, if resolved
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
