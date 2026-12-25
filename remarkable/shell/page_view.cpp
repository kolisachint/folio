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
#include <chrono>
#include <cstring>
#include <ctime>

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

// CLOCK_MONOTONIC in nanoseconds: the clock of the kernel pen times, at
// full resolution for --trace-ink.
qint64 nowNs()
{
    timespec ts{};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return qint64(ts.tv_sec) * 1000000000LL + ts.tv_nsec;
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

    settleTimer_.setSingleShot(true);
    connect(&settleTimer_, &QTimer::timeout, this,
            [this] { applyFrame(plan_.onSettleDue(nowMs())); });
    // The mode 1 ghost blink must wait until the new picture is drawn.
    connect(this, &QQuickItem::windowChanged, this, [this](QQuickWindow *w) {
        if (w)
            connect(w, &QQuickWindow::frameSwapped, this, &PageView::onFrameSwappedGhostClear,
                    Qt::UniqueConnection);
    });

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

void PageView::setInkSettleMs(int ms)
{
    plan_.setSettleMs(ms);
}

void PageView::applyFrame(const folio::Frame &frame)
{
    for (const folio::Placement &p : frame.placements) {
        const QRect r = p.on ? toRect(p.rect) : QRect();
        if (p.item == folio::kItemPresent)
            modes_.setPresent(p.mode, r);
        else if (p.item == folio::kItemSettle)
            modes_.setSettle(p.mode, r);
        else
            modes_.setInk(p.item - folio::kItemInk0, r);
    }
    for (const folio::Box &b : frame.updates)
        update(toRect(b));
}

void PageView::armSettleTimer()
{
    const qint64 at = plan_.settleAtMs();
    if (at < 0) {
        settleTimer_.stop();
        return;
    }
    const qint64 left = at - nowMs();
    settleTimer_.start(left > 0 ? int(left) : 0);
}

void PageView::onFrameSwappedGhostClear()
{
    if (!ghostClearPending_)
        return;
    ghostClearPending_ = false;
    if (!modes_.clearGhostingNow())
        qInfo() << "screen modes: no clearGhosting";
}

void PageView::setTraceInk(bool on)
{
    traceInk_ = on;
    if (on)
        qInfo() << "trace-ink: on (summary at each pen up)";
}

qint64 PageView::idleMs() const
{
    return nowMs() - lastContactMs_;
}

void PageView::paint(QPainter *painter)
{
    if (traceInk_)
        tracePainted();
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
        // Mode placements (mode_plan.h): the frame's own update(r) is in
        // there too. A mode 1 ghost blink waits for frameSwapped.
        const folio::Frame frame = plan_.onPresent(mode, toBox(r));
        if (frame.ghostClear)
            ghostClearPending_ = true;
        applyFrame(frame);
    }
    // PRESENTED means "copied", not "on the panel" (ARCHITECTURE.md, frame rule).
    core_->sendPresented(seq);
}

void PageView::onInk(int on, int x, int y, int w, int h, int style, int width)
{
    ink_.set(on, x, y, w, h, style, width);
    // Recorded only: the plan places the items at the next PRESENT or
    // pen hover, where the damage is already paid for (mode_plan.h).
    plan_.onInkAreas(ink_.style() == folio::kStylePen, ink_.rects());
    qInfo() << "ink: set" << on << "rect" << QRect(x, y, w, h) << "style" << ink_.style()
            << "width" << ink_.width() << "areas" << ink_.rects().size();
}

void PageView::onPenBatch(const std::vector<PenSnapshot> &batch)
{
    // One sample per batch, taken before any work: the oldest snapshot's
    // kernel time against now is the hand-over cost (reader thread, queued
    // call, GUI backlog). Only when tracing; off costs nothing here.
    size_t traceAt = size_t(-1);
    if (traceInk_ && !batch.empty()) {
        traceAt = tracePending_.size();
        tracePending_.push_back({batch.front().tMs * 1000000, nowNs(), -1, int(batch.size()), {}});
    }
    for (const PenSnapshot &s : batch)
        onPen(s);
    if (!inkDirty_.empty()) {
        if (traceAt != size_t(-1))
            tracePending_[traceAt].dirty = toRect(inkDirty_);
        // No mode item moves here: changing one would damage its old
        // and new rectangles on every segment (measured). The ink items
        // already lie over the INK areas in Pen.
        update(toRect(inkDirty_));
        inkDirty_ = {};
    }
}

void PageView::tracePainted()
{
    if (tracePending_.empty())
        return;
    const qint64 now = nowNs();
    // paint() runs on this thread, so every pending batch went into this
    // frame or was coalesced into it by update().
    for (TraceBatch &b : tracePending_) {
        b.paintNs = now;
        traceDone_.push_back(b);
    }
    tracePending_.clear();
    if (traceSummaryPending_)
        traceSummary();
}

void PageView::traceSummary()
{
    traceSummaryPending_ = false;
    if (traceDone_.empty()) {
        tracePending_.clear();
        return;
    }
    const auto stats = [](std::vector<double> v, double &med, double &p95, double &top) {
        std::sort(v.begin(), v.end());
        const size_t n = v.size();
        med = n % 2 ? v[n / 2] : (v[n / 2 - 1] + v[n / 2]) / 2.0;
        p95 = v[std::min(n - 1, size_t(double(n) * 0.95))];
        top = v.back();
    };
    std::vector<double> queue, paintWait, total;
    int maxSamples = 0;
    qlonglong maxArea = 0;
    for (const TraceBatch &b : traceDone_) {
        queue.push_back(double(b.handledNs - b.kernelNs) / 1e6);
        paintWait.push_back(double(b.paintNs - b.handledNs) / 1e6);
        total.push_back(double(b.paintNs - b.kernelNs) / 1e6);
        maxSamples = std::max(maxSamples, b.samples);
        maxArea = std::max(maxArea, qlonglong(b.dirty.width()) * b.dirty.height());
    }
    double qm, q9, qx, pm, p9, px, tm, t9, tx;
    stats(queue, qm, q9, qx);
    stats(paintWait, pm, p9, px);
    stats(total, tm, t9, tx);
    // Queue is measured to the batch's oldest sample; paint wait is frame
    // coalescing plus the render loop up to paint(), not the panel itself.
    qInfo() << "trace-ink: batches" << traceDone_.size() << "queue ms median" << qm << "p95"
            << q9 << "max" << qx << "| handled->paint ms median" << pm << "p95" << p9 << "max"
            << px << "| kernel->paint ms median" << tm << "p95" << t9 << "max" << tx
            << "| batch max" << maxSamples << "dirty area max px" << maxArea;
    traceDone_.clear();
    tracePending_.clear();
}

void PageView::onPen(const PenSnapshot &s)
{
    const qint64 now = nowMs();
    // Hover edges for the mode plan (ink restore, settle deadline).
    // This does not touch the contact decision below.
    if (s.inRange != inRange_) {
        applyFrame(plan_.onPenInRange(s.inRange, now));
        armSettleTimer();
    }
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
    const folio::Box box = ink_.down(page_.bits(), {s.x, s.y});
    inkDirty_ = inkDirty_.join(box);
    if (!box.empty())
        plan_.onPenDirty(box);
}

void PageView::penMoveTo(const PenSnapshot &s)
{
    lastContactMs_ = nowMs();
    if (core_)
        core_->sendPen(folio::kMove, s.x, s.y, s.pressure, timeField(s.tMs));
    const folio::Box box = ink_.move(page_.bits(), {s.x, s.y});
    inkDirty_ = inkDirty_.join(box);
    if (!box.empty())
        plan_.onPenDirty(box);
    last_ = s;
}

void PageView::penUpAt()
{
    contact_ = false;
    lastContactMs_ = nowMs();
    qInfo() << "pen: up" << last_.x << last_.y;
    ink_.up();
    // The trace summary waits for paint() (this batch has not been
    // painted yet) and logs there. No mode item moves at pen up.
    if (traceInk_)
        traceSummaryPending_ = true;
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
