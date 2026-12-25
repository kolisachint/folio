#include "page_view.h"

#include "core_link.h"
#include "protocol.h"

#include <QDebug>
#include <QEvent>
#include <QInputDevice>
#include <QPainter>
#include <QQuickWindow>
#include <QTouchEvent>

#include <algorithm>
#include <cstring>
#include <utility>

namespace {

constexpr int kFingersToQuit = 5;
constexpr int kHoldToQuitMs = 2000;

QRect toRect(const folio::Box &b)
{
    return QRect(QPoint(b.x0, b.y0), QPoint(b.x1 - 1, b.y1 - 1));
}

folio::Box toBox(const QRect &r)
{
    return {r.left(), r.top(), r.right() + 1, r.bottom() + 1};
}

} // namespace

PageView::PageView(QQuickItem *parent)
    : QQuickPaintedItem(parent), page_(folio::kPageW, folio::kPageH, QImage::Format_Grayscale8),
      pen_(this, page_.bits(), this)
{
    page_.fill(255);
    Q_ASSERT(page_.bytesPerLine() == folio::kPageW); // pen/ink.h counts on it
    setOpaquePainting(true);
    setAcceptTouchEvents(true);
    // Pen-made mouse events must never become taps: no mouse buttons at all.
    setAcceptedMouseButtons(Qt::NoButton);
    setAcceptHoverEvents(false);

    fiveTimer_.setSingleShot(true);
    fiveTimer_.setInterval(kHoldToQuitMs);
    connect(&fiveTimer_, &QTimer::timeout, this, &PageView::exitRequested);

    // The mode 1 ghost blink must wait until the new picture is drawn;
    // the pen surface owns the pending blink. Hooked by slot name and
    // unhooked from the old window, so a window change cannot double it
    // (a lambda with UniqueConnection is refused by Qt 6).
    connect(this, &QQuickItem::windowChanged, this, [this](QQuickWindow *w) {
        if (frameWindow_ == w)
            return;
        if (frameWindow_)
            disconnect(frameWindow_.data(), &QQuickWindow::frameSwapped, this,
                       &PageView::onFrameSwapped);
        frameWindow_ = w;
        if (frameWindow_)
            connect(frameWindow_.data(), &QQuickWindow::frameSwapped, this,
                    &PageView::onFrameSwapped);
    });

    pen_.startReader();
}

PageView::~PageView()
{
    pen_.stopReader(); // join the reader thread before the item goes away
}

void PageView::onFrameSwapped()
{
    pen_.onFrameSwapped();
}

void PageView::setPenConfigFile(const QString &path)
{
    pen_.setPenConfigFile(path);
}

void PageView::setPenCliOverrides(bool penDownSet, int penDown, bool penUpSet, int penUp,
                                  bool distDownSet, int distDown, bool distUpSet, int distUp)
{
    pen_.setPenCliOverrides(penDownSet, penDown, penUpSet, penUp, distDownSet, distDown,
                            distUpSet, distUp);
}

void PageView::attachCore(CoreLink *core)
{
    core_ = core;
    connect(core_, &CoreLink::presentRequested, this, &PageView::onPresent);
    connect(core_, &CoreLink::inkChanged, this, &PageView::onInk);
    connect(core_, &CoreLink::touchAreasChanged, this, &PageView::onTouchAreas);
    connect(core_, &CoreLink::helloReceived, this, [this](int flags) {
        pen_.setCounted(flags & folio::kHelloPenUps);
        pen_.setSubpixel(flags & folio::kHelloSubpixel);
    });
    // The pen surface's results go to the core; its update rectangles
    // repaint this item. Nothing else crosses the border.
    pen_.setPenSink([this](int phase, int x, int y, int pressure, int32_t timeMs, int32_t fx,
                            int32_t fy) {
        if (core_)
            core_->sendPen(phase, x, y, pressure, int(timeMs), int(fx), int(fy));
    });
    pen_.setTouchSink([this](int phase, int id, int x, int y, int32_t timeMs) {
        if (core_)
            core_->sendTouch(phase, id, x, y, int(timeMs));
    });
    pen_.setUpdateSink([this](const folio::Box &box) { update(toRect(box)); });
}

void PageView::useScreenModes()
{
    pen_.useScreenModes();
}

void PageView::setTraceInk(bool on)
{
    pen_.setTraceInk(on);
}

qint64 PageView::idleMs() const
{
    return pen_.idleMs();
}

void PageView::paint(QPainter *painter)
{
    if (pen_.traceInk())
        pen_.tracePainted();
    const QRect all = page_.rect();
    const QRect dirty = painter->hasClipping()
        ? painter->clipBoundingRect().toAlignedRect().intersected(all) : all;
    painter->drawImage(dirty, page_, dirty);
}

void PageView::onPresent(int seq, int x, int y, int w, int h, int mode, int penUps)
{
    if (mode < folio::kModeContent || mode > folio::kModeAnimation)
        qWarning() << "present: unknown mode" << mode;
    const QRect r = QRect(x, y, w, h).intersected(page_.rect());
    if (r.isEmpty()) {
        qInfo() << "present: seq" << seq << "empty after clipping, nothing copied";
    } else {
        // Copy the rectangle out of the shared frame: after this the core may reuse it.
        const uint8_t *src = core_->frame();
        for (int row = r.top(); row <= r.bottom(); ++row)
            memcpy(page_.scanLine(row) + r.left(), src + size_t(row) * folio::kPageW + r.left(),
                   size_t(r.width()));
        qInfo() << "present: mode" << mode << "rect" << r;
        // Unseen strokes back on top, mode placements (pen/mode_plan.h).
        pen_.onPresent(mode, toBox(r), penUps);
    }
    // PRESENTED means "copied", not "on the panel" (ARCHITECTURE.md, frame rule):
    // exactly once per PRESENT, empty or not.
    core_->sendPresented(seq);
}

void PageView::onInk(int on, int x, int y, int w, int h, int style, int width)
{
    pen_.onInk(on, x, y, w, h, style, width);
}

void PageView::onTouchAreas(int on, int x, int y, int w, int h)
{
    pen_.onTouchAreas(on, x, y, w, h);
}

void PageView::onPenBatch(const std::vector<PenSnapshot> &batch)
{
    pen_.onPenBatch(batch);
}

void PageView::touchEvent(QTouchEvent *event)
{
    // Touch screens only. A pen that Qt reports as a touch point is not one.
    if (!event->device() || event->device()->type() != QInputDevice::DeviceType::TouchScreen) {
        event->ignore();
        return;
    }
    event->accept();
    const qint64 now = pen_.nowMs();
    // No idle credit for the raw event: a resting palm that the filter
    // rejects must not hold off the idle quit (pen_surface.cpp counts
    // only touches let through).
    if (event->type() == QEvent::TouchCancel) {
        pen_.onTouchCancel(now);
        fiveTimer_.stop();
        return;
    }
    if (event->type() == QEvent::TouchBegin) {
        // Drop held contacts this event does not list (stale: their
        // release was lost) or presses anew; a point listed in another
        // state is a live touch (a second finger joining) and stays.
        std::vector<int> presentIds, pressedIds;
        for (const QEventPoint &pt : event->points()) {
            presentIds.push_back(pt.id());
            if (pt.state() == QEventPoint::State::Pressed)
                pressedIds.push_back(pt.id());
        }
        pen_.onTouchBegin(now, presentIds, pressedIds);
    }

    // Five fingers held: the way out that never depends on the core.
    // Counted on the raw event, before anything is sent anywhere.
    int fingers = 0;
    for (const QEventPoint &pt : event->points())
        if (pt.state() != QEventPoint::State::Released)
            ++fingers;
    if (fingers >= kFingersToQuit) {
        if (!fiveTimer_.isActive())
            fiveTimer_.start();
    } else {
        fiveTimer_.stop();
    }

    const double sx = width() > 0 ? folio::kPageW / width() : 1.0;
    const double sy = height() > 0 ? folio::kPageH / height() : 1.0;
    for (const QEventPoint &pt : event->points()) {
        folio::TouchContact c;
        c.id = pt.id();
        const QPointF p = pt.position();
        c.x = std::clamp(int(p.x() * sx + 0.5), 0, folio::kPageW - 1);
        c.y = std::clamp(int(p.y() * sy + 0.5), 0, folio::kPageH - 1);
        // Qt's evdev handler passes ABS_MT_TOUCH_MAJOR on as a square
        // ellipseDiameters (screen pixels; 8x8 when the device sends no
        // major) and a normalised pressure; minor, orientation and tool
        // type it drops. The palm filter judges the major diameter,
        // scaled here to page pixels (pen/palm.h) (verify).
        const QSizeF ellipse = pt.ellipseDiameters();
        c.majorPx = ellipse.width() * sx;
        c.minorPx = ellipse.height() * sy;
        c.hasSize = !ellipse.isEmpty() && ellipse.width() > 0;
        c.pressure = pt.pressure();
        switch (pt.state()) {
        case QEventPoint::State::Pressed:
            pen_.onTouchDown(c, now);
            break;
        case QEventPoint::State::Updated:
            pen_.onTouchMove(c, now);
            break;
        case QEventPoint::State::Released:
            pen_.onTouchUp(c, now);
            break;
        default:
            break;
        }
    }
}
