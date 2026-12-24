#include "page_view.h"

#include "core_link.h"
#include "protocol.h"

#include <QDebug>
#include <QEvent>
#include <QInputDevice>
#include <QPainter>
#include <QTouchEvent>

#include <algorithm>
#include <chrono>
#include <cstring>

namespace {

constexpr qint64 kPenQuietMs = 500;     // no new touch downs this long after the pen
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

// Monotonic milliseconds: the same clock as the kernel's pen event times.
qint64 nowMs()
{
    using namespace std::chrono;
    return duration_cast<milliseconds>(steady_clock::now().time_since_epoch()).count();
}

// Times go out as i32; the clock wraps after about 24 days, which is harmless here.
int32_t timeField(qint64 ms)
{
    return int32_t(ms & 0x7fffffff);
}

} // namespace

PageView::PageView(QQuickItem *parent)
    : QQuickPaintedItem(parent), page_(folio::kPageW, folio::kPageH, QImage::Format_Grayscale8),
      lastContactMs_(nowMs())
{
    page_.fill(255);
    Q_ASSERT(page_.bytesPerLine() == folio::kPageW);  // ink.h counts on it
    setOpaquePainting(true);
    setAcceptTouchEvents(true);
    // Pen-made mouse events must never become taps: no mouse buttons at all.
    setAcceptedMouseButtons(Qt::NoButton);
    setAcceptHoverEvents(false);

    fiveTimer_.setSingleShot(true);
    fiveTimer_.setInterval(kHoldToQuitMs);
    connect(&fiveTimer_, &QTimer::timeout, this, &PageView::exitRequested);

    if (!pen_.start(this, [this](const std::vector<PenSnapshot> &batch) { onPenBatch(batch); }))
        qWarning() << "pen: no device, touch only";
}

PageView::~PageView()
{
    pen_.stop();  // join the reader thread before the item goes away
}

void PageView::setPenThresholds(int penDown, int penUp, int distDown, int distUp)
{
    penDown_ = penDown;
    penUp_ = penUp;
    distDown_ = distDown;
    distUp_ = distUp;
    qInfo() << "pen: pressure down" << penDown_ << "up" << penUp_ << "distance down"
            << distDown_ << "up" << distUp_;
}

void PageView::attachCore(CoreLink *core)
{
    core_ = core;
    connect(core_, &CoreLink::presentRequested, this, &PageView::onPresent);
    connect(core_, &CoreLink::inkChanged, this, &PageView::onInk);
    connect(core_, &CoreLink::helloReceived, this, [this](int flags) {
        ink_.setCounted(flags & folio::kHelloPenUps);
    });
}

void PageView::useScreenModes()
{
    modes_.enable(this);
}

qint64 PageView::idleMs() const
{
    return nowMs() - lastContactMs_;
}

void PageView::paint(QPainter *painter)
{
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
        // Strokes the core had not seen when it drew this go back on top.
        ink_.presented(page_.bits(), toBox(r), uint32_t(penUps));
        qInfo() << "present: mode" << mode << "rect" << r;
        if (!contact_)
            modes_.ink(QRect());
        modes_.present(mode, r);
        update(r);
    }
    // PRESENTED means "copied", not "on the panel" (ARCHITECTURE.md, frame rule).
    core_->sendPresented(seq);
}

void PageView::onInk(int on, int x, int y, int w, int h, int style, int width)
{
    ink_.set(on, x, y, w, h, style, width);
    qInfo() << "ink: set" << on << "rect" << QRect(x, y, w, h) << "style" << ink_.style()
            << "width" << ink_.width() << "areas" << ink_.rects().size();
}

void PageView::onPenBatch(const std::vector<PenSnapshot> &batch)
{
    for (const PenSnapshot &s : batch)
        onPen(s);
    if (!inkDirty_.empty()) {
        update(toRect(inkDirty_));
        inkDirty_ = {};
    }
}

void PageView::onPen(const PenSnapshot &s)
{
    const qint64 now = nowMs();
    if (s.inRange)
        cancelTouches();  // the palm: any touch in progress is cancelled
    if (inRange_ && !s.inRange)
        lastLeftMs_ = now;
    inRange_ = s.inRange;

    // Resync after SYN_DROPPED: the stroke ends; the re-read state may start a new one.
    if (s.resync && contact_) {
        qInfo() << "pen: resync, ending stroke";
        penUpAt();
    }
    if (!contact_) {
        if (s.inRange && s.touch && s.pressure >= penDown_ && s.distance <= distDown_)
            penDownAt(s);
    } else if (s.inRange && s.touch && s.pressure >= penUp_ && s.distance <= distUp_) {
        penMoveTo(s);
    } else {
        penUpAt();
    }
}

void PageView::penDownAt(const PenSnapshot &s)
{
    contact_ = true;
    last_ = s;
    lastContactMs_ = nowMs();
    qInfo() << "pen: down" << s.x << s.y << "pressure" << s.pressure << "distance" << s.distance;
    if (core_)
        core_->sendPen(folio::kDown, s.x, s.y, s.pressure, timeField(s.tMs));
    inkDirty_ = inkDirty_.join(ink_.down(page_.bits(), {s.x, s.y}));
    if (!inkDirty_.empty())
        modes_.ink(page_.rect());
}

void PageView::penMoveTo(const PenSnapshot &s)
{
    lastContactMs_ = nowMs();
    if (core_)
        core_->sendPen(folio::kMove, s.x, s.y, s.pressure, timeField(s.tMs));
    inkDirty_ = inkDirty_.join(ink_.move(page_.bits(), {s.x, s.y}));
    last_ = s;
}

void PageView::penUpAt()
{
    contact_ = false;
    lastContactMs_ = nowMs();
    qInfo() << "pen: up" << last_.x << last_.y;
    ink_.up();
    if (core_)
        core_->sendPen(folio::kUp, last_.x, last_.y, 0, timeField(last_.tMs));
}

bool PageView::penNear(qint64 t) const
{
    return inRange_ || t - lastLeftMs_ < kPenQuietMs;
}

void PageView::cancelTouches()
{
    const qint64 now = nowMs();
    for (auto it = touches_.cbegin(); it != touches_.cend(); ++it) {
        qInfo() << "touch: cancel id" << it.key() << "(pen arrived)";
        if (core_)
            core_->sendTouch(folio::kCancel, it.key(), it.value().x(), it.value().y(),
                             timeField(now));
    }
    touches_.clear();
}

void PageView::touchEvent(QTouchEvent *event)
{
    // Touch screens only. A pen that Qt reports as a touch point is not one.
    if (!event->device() || event->device()->type() != QInputDevice::DeviceType::TouchScreen) {
        event->ignore();
        return;
    }
    event->accept();
    const qint64 now = nowMs();
    lastContactMs_ = now;
    if (event->type() == QEvent::TouchCancel) {
        cancelTouches();
        fiveTimer_.stop();
        return;
    }

    // Five fingers held: the way out that never depends on the core.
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
        const int id = pt.id();
        const QPointF p = pt.position();
        const QPoint q(std::clamp(int(p.x() * sx + 0.5), 0, folio::kPageW - 1),
                       std::clamp(int(p.y() * sy + 0.5), 0, folio::kPageH - 1));
        switch (pt.state()) {
        case QEventPoint::State::Pressed:
            if (penNear(now))
                break;  // palm rejection: no new touch down while the pen is near
            touches_.insert(id, q);
            if (core_)
                core_->sendTouch(folio::kDown, id, q.x(), q.y(), timeField(now));
            break;
        case QEventPoint::State::Updated:
            if (touches_.contains(id)) {
                touches_[id] = q;
                if (core_)
                    core_->sendTouch(folio::kMove, id, q.x(), q.y(), timeField(now));
            }
            break;
        case QEventPoint::State::Released:
            if (touches_.remove(id) && core_)
                core_->sendTouch(folio::kUp, id, q.x(), q.y(), timeField(now));
            break;
        default:
            break;
        }
    }
}
