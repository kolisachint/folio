#pragma once

// The probe page. A QQuickItem that uses the scene graph directly:
// one image node holds the full-resolution gray page, and an
// overlay child list holds small rectangle nodes for ink and taps. Both come
// from QQuickWindow, so the epaper backend supplies its own node types.
// Only the nodes that change are new, so the renderer's damage is small.
// QQuickPaintedItem is avoided: it repaints and uploads the whole item.

#include <QColor>
#include <QImage>
#include <QQuickItem>
#include <QRectF>
#include <QtQml/qqmlregistration.h>

#include <cstdint>
#include <mutex>
#include <vector>

class QSGTexture;

#include "pen_reader.h"

class PageItem : public QQuickItem {
    Q_OBJECT
    QML_ELEMENT

public:
    explicit PageItem(QQuickItem *parent = nullptr);
    ~PageItem() override;

    // Called from QML. Tap on the left half: a 200x200 square changes.
    Q_INVOKABLE void partialTap(qreal x, qreal y);
    // Called from QML. Tap on the right half: the other full page.
    Q_INVOKABLE void swapPage();

protected:
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *data) override;

private:
    struct Square {
        QRectF rect;
        QColor color;
    };

    void onPen(const PenSample &s);
    void addLine(const PenSample &from, const PenSample &to);
    void addSquare(QRectF rect, QColor color);
    bool penIsNear() const;  // a recent pen contact: ignore taps it may cause
    void onFrameSwapped();   // render thread
    void printStats();       // GUI thread, on aboutToQuit

    QImage pages_[2];
    int page_ = 0;
    bool swapPending_ = false;
    int tapCount_ = 0;

    // Pen state (GUI thread only).
    bool drawing_ = false;
    PenSample last_;
    qint64 lastPenNs_ = 0;
    PenReader pen_;

    // GUI thread writes; updatePaintNode reads while the GUI thread is blocked.
    std::vector<Square> pendingSquares_;
    std::vector<qint64> pendingT0_;

    // Render thread only (updatePaintNode and frameSwapped).
    std::vector<qint64> inFlight_;
    bool hooked_ = false;
    QSGTexture *texture_ = nullptr;

    // Shared between the render thread and the GUI thread.
    std::mutex mu_;
    std::vector<double> latencyMs_;
};
