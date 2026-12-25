// PenSurface: see pen_surface.h for the border. The contact decision,
// live ink, mode placements, tracing and pen.conf handling moved here
// from PageView unchanged, plus the palm filter (palm.h) on touches.

#include "pen_surface.h"

#include <QDebug>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QQuickItem>

#include <algorithm>
#include <chrono>
#include <cmath>
#include <ctime>

namespace {

QRect toRect(const folio::Box &b)
{
    return QRect(QPoint(b.x0, b.y0), QPoint(b.x1 - 1, b.y1 - 1));
}

// Monotonic milliseconds: the same clock as the kernel's pen event times.
qint64 folioPenNowMs()
{
    using namespace std::chrono;
    return duration_cast<milliseconds>(steady_clock::now().time_since_epoch()).count();
}

// CLOCK_MONOTONIC in nanoseconds: the clock of the kernel pen times, at
// full resolution for --trace-ink.
qint64 folioPenNowNs()
{
    timespec ts{};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return qint64(ts.tv_sec) * 1000000000LL + ts.tv_nsec;
}

folio::FPoint fixedOf(const PenSnapshot &s)
{
    return {int32_t(std::llround(s.xf * 256.0)), int32_t(std::llround(s.yf * 256.0))};
}

PenSnapshot toSnapshot(const folio::PenSample &p)
{
    PenSnapshot s;
    s.inRange = p.inRange;
    s.touch = p.touch;
    s.rubber = p.rubber;
    s.resync = p.resync;
    s.x = p.x;
    s.y = p.y;
    s.xf = p.x;  // whole pixels; the sub-pixel place is patched in onPen
    s.yf = p.y;
    s.pressure = p.pressure;
    s.distance = p.distance;
    s.tiltX = p.tiltX;
    s.tiltY = p.tiltY;
    s.tMs = p.tMs;
    return s;
}

// Times go out as i32; the clock wraps after about 24 days, which is harmless here.
int32_t timeField(qint64 ms)
{
    return int32_t(ms & 0x7fffffff);
}

} // namespace

PenSurface::PenSurface(QQuickItem *item, uint8_t *pageBits, QObject *parent)
    : QObject(parent), item_(item), pageBits_(pageBits)
{
    lastContactMs_ = folioPenNowMs();
    settleTimer_.setSingleShot(true);
    // Precise, not coarse: a coarse timer may fire early, onSettleDue
    // then does nothing, and without re-arming no settle ever happens.
    settleTimer_.setTimerType(Qt::PreciseTimer);
    connect(&settleTimer_, &QTimer::timeout, this, [this] {
        applyFrame(plan_.onSettleDue(nowMs()));
        armSettleTimer(); // still pending (fired early): arm again
    });
    detector_.configure(penCfg_.contact);
    palm_.configure({penCfg_.palmMs, penCfg_.palmSizePx, penCfg_.penQuietMs});
    penConfTimer_.setInterval(1000);
    connect(&penConfTimer_, &QTimer::timeout, this, &PenSurface::checkPenConfig);
}

PenSurface::~PenSurface()
{
    pen_.stop(); // join the reader thread before the item goes away
}

qint64 PenSurface::nowMs() const
{
    return folioPenNowMs();
}

bool PenSurface::startReader()
{
    if (!pen_.start(this, [this](const std::vector<PenSnapshot> &batch) { onPenBatch(batch); })) {
        qWarning() << "pen: no device, touch only";
        return false;
    }
    return true;
}

void PenSurface::stopReader()
{
    pen_.stop();
}

const char *PenSurface::verdictName(folio::PalmVerdict v)
{
    switch (v) {
    case folio::PalmVerdict::Accepted:
        return "accepted";
    case folio::PalmVerdict::RejectedPenNear:
        return "pen near";
    case folio::PalmVerdict::RejectedSize:
        return "too large (palm)";
    case folio::PalmVerdict::RejectedBesideLarge:
        return "beside a palm";
    case folio::PalmVerdict::RejectedCancelled:
        return "cancelled";
    }
    return "?";
}

void PenSurface::sendPen(int phase, int x, int y, int pressure, qint64 tMs, int32_t fx,
                         int32_t fy)
{
    if (!subpixel_)
        fx = fy = 0;  // the core reads whole pixels, as before
    if (penSink_)
        penSink_(phase, x, y, pressure, timeField(tMs), fx, fy);
}

void PenSurface::sendTouch(int phase, const folio::TouchContact &c, qint64 now)
{
    if (touchSink_)
        touchSink_(phase, c.id, c.x, c.y, timeField(now));
}

int PenSurface::cancelAcceptedTouches(const char *why, qint64 now)
{
    int n = 0;
    for (const folio::TouchContact &c : palm_.cancelAll()) {
        qInfo() << "touch: cancel id" << c.id << "(" << why << ")";
        sendTouch(folio::kCancel, c, now);
        ++n;
    }
    return n;
}

// ---------------------------------------------------------------- config

void PenSurface::setCounted(bool counted)
{
    if (counted && !ink_.counted())
        ink_.coreConnected(); // core starts counting ups at 0; align
    ink_.setCounted(counted);
}

void PenSurface::setPenConfigFile(const QString &path)
{
    penConfPath_ = path;
    loadPenConfig(true);
    penConfTimer_.start();
}

void PenSurface::setPenCliOverrides(bool penDownSet, int penDown, bool penUpSet, int penUp,
                                    bool distDownSet, int distDown, bool distUpSet, int distUp)
{
    cliPenDown_ = penDownSet;
    cliPenDownV_ = penDown;
    cliPenUp_ = penUpSet;
    cliPenUpV_ = penUp;
    cliDistDown_ = distDownSet;
    cliDistDownV_ = distDown;
    cliDistUp_ = distUpSet;
    cliDistUpV_ = distUp;
    if (cliPenDown_ || cliPenUp_ || cliDistDown_ || cliDistUp_) {
        penCfg_ = mergedPenConfig(filePenCfg_);
        detector_.configure(penCfg_.contact);
        qInfo() << "pen: command-line thresholds win over pen.conf"
                << QString::fromStdString(folio::penConfigSummary(penCfg_));
    }
}

folio::PenConfig PenSurface::mergedPenConfig(const folio::PenConfig &file) const
{
    folio::PenConfig out = file;
    if (cliPenDown_)
        out.contact.heightPenDown = cliPenDownV_;
    if (cliPenUp_)
        out.contact.heightPenUp = cliPenUpV_;
    if (cliDistDown_)
        out.contact.heightDistDown = cliDistDownV_;
    if (cliDistUp_)
        out.contact.heightDistUp = cliDistUpV_;
    // A CLI half-pair can collide with a file half-pair (only --pen-down
    // given, pen.conf has a higher pen_up). Pairs land together or not at all.
    if (out.contact.heightPenUp >= out.contact.heightPenDown) {
        qWarning() << "pen: pen-up/pen-down disagree between command line and pen.conf;"
                      " file values kept";
        out.contact.heightPenDown = file.contact.heightPenDown;
        out.contact.heightPenUp = file.contact.heightPenUp;
    }
    if (out.contact.heightDistDown > out.contact.heightDistUp) {
        qWarning() << "pen: dist-down/dist-up disagree between command line and pen.conf;"
                      " file values kept";
        out.contact.heightDistDown = file.contact.heightDistDown;
        out.contact.heightDistUp = file.contact.heightDistUp;
    }
    return out;
}

void PenSurface::loadPenConfig(bool initial)
{
    const QFileInfo info(penConfPath_);
    const QString stamp =
        QString::number(info.lastModified().toMSecsSinceEpoch()) + "/" +
        QString::number(info.size());
    QFile f(penConfPath_);
    if (!info.exists()) {
        if (initial) {
            // First run (or the file was removed): write every key with its
            // default and a one-line explanation.
            QDir().mkpath(info.absolutePath());
            // Temporary name in the same folder, then rename: a reader (the
            // core reads this file too) never sees half of it.
            const QString tmpPath = penConfPath_ + ".tmp";
            QFile tmp(tmpPath);
            if (tmp.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
                tmp.write(folio::penConfigFileText(filePenCfg_).c_str());
                tmp.close();
                if (QFile::rename(tmpPath, penConfPath_)) {
                    qInfo() << "pen.conf: wrote defaults to" << penConfPath_;
                } else {
                    QFile::remove(penConfPath_);
                    if (QFile::rename(tmpPath, penConfPath_))
                        qInfo() << "pen.conf: wrote defaults to" << penConfPath_;
                    else
                        qWarning() << "pen.conf: cannot rename" << tmpPath << "into place,"
                                      " using defaults in memory";
                }
            } else {
                qWarning() << "pen.conf: cannot write" << penConfPath_ << tmp.errorString()
                           << ", using defaults in memory";
            }
        } else if (!penConfMissingLogged_) {
            qWarning() << "pen.conf:" << penConfPath_ << "is gone, last good settings kept";
            penConfMissingLogged_ = true;
        }
        penConfExisted_ = false;
        // Re-stat: the defaults just written must not look like a change.
        const QFileInfo after(penConfPath_);
        penConfStamp_ = QString::number(after.lastModified().toMSecsSinceEpoch()) + "/" +
                        QString::number(after.size());
        penCfg_ = mergedPenConfig(filePenCfg_);
        applyPenConfig();
        qInfo() << QString::fromStdString(folio::penConfigSummary(penCfg_));
        return;
    }
    penConfExisted_ = true;
    penConfMissingLogged_ = false;
    if (!f.open(QIODevice::ReadOnly)) {
        qWarning() << "pen.conf: cannot read" << penConfPath_ << f.errorString()
                   << ", last good settings kept";
        return;
    }
    const std::string text = QString::fromUtf8(f.readAll()).toStdString();
    f.close();
    folio::PenConfig next = filePenCfg_;
    std::vector<std::string> errors;
    folio::parsePenConfig(text, next, errors);
    for (const std::string &e : errors)
        qWarning() << QString::fromStdString(e);
    filePenCfg_ = next;
    penCfg_ = mergedPenConfig(filePenCfg_);
    applyPenConfig();
    penConfStamp_ = stamp;
    qInfo() << QString::fromStdString(folio::penConfigSummary(penCfg_));
}

// Puts penCfg_ to work. Fast modes can be turned on while Folio runs; turning
// them off waits for the next start (the items stay where they are).
void PenSurface::applyPenConfig()
{
    detector_.configure(penCfg_.contact);
    palm_.configure({penCfg_.palmMs, penCfg_.palmSizePx, penCfg_.penQuietMs});
    plan_.setSettleMs(penCfg_.settleMs);
    if (penCfg_.traceInk != traceInk_ && !cliTraceInk_)
        setTraceInk(penCfg_.traceInk);
    if (penCfg_.screenModes)
        useScreenModes();
    else if (modes_.enabled())
        qInfo() << "pen.conf: screen_modes = 0 counts from the next start";
}

void PenSurface::checkPenConfig()
{
    if (penConfPath_.isEmpty())
        return;
    const QFileInfo info(penConfPath_);
    if (!info.exists()) {
        if (penConfExisted_ && !penConfMissingLogged_) {
            qWarning() << "pen.conf:" << penConfPath_ << "is gone, last good settings kept";
            penConfMissingLogged_ = true;
        }
        penConfExisted_ = false;
        return;
    }
    const QString stamp =
        QString::number(info.lastModified().toMSecsSinceEpoch()) + "/" +
        QString::number(info.size());
    if (stamp == penConfStamp_)
        return;
    if (contact_)
        return; // never in the middle of a stroke; a later tick retries
    penConfStamp_ = stamp;
    loadPenConfig(false);
}

void PenSurface::useScreenModes()
{
    if (modes_.enabled())
        return;
    if (!modes_.enable(item_))
        return;
    // pen.conf screen_modes 0 -> 1 while running: the plan has been
    // recording placements against its own emitted state all along,
    // and the fresh items know none of them. Replay what it wants.
    applyFrame(plan_.replayPlacements());
}

void PenSurface::applyFrame(const folio::Frame &frame)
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
        if (updateSink_)
            updateSink_(b);
}

void PenSurface::armSettleTimer()
{
    const qint64 at = plan_.settleAtMs();
    if (at < 0) {
        settleTimer_.stop();
        return;
    }
    const qint64 left = at - nowMs();
    settleTimer_.start(left > 0 ? int(left) : 0);
}

void PenSurface::onFrameSwapped()
{
    if (!ghostClearPending_)
        return;
    ghostClearPending_ = false;
    if (!modes_.clearGhostingNow())
        qInfo() << "screen modes: no clearGhosting";
}

void PenSurface::setTraceInk(bool on)
{
    traceInk_ = on;
    if (on)
        qInfo() << "trace-ink: on (summary at each pen up)";
}

// ---------------------------------------------------------------- present

void PenSurface::onPresent(int mode, const folio::Box &rect, int penUps)
{
    // Strokes the core had not seen when it drew this go back on top.
    ink_.presented(pageBits_, rect, uint32_t(penUps));
    // Mode placements (mode_plan.h): the frame's own update(rect) is in
    // there too. A mode 1 ghost blink waits for frameSwapped.
    const folio::Frame frame = plan_.onPresent(mode, rect);
    if (frame.ghostClear)
        ghostClearPending_ = true;
    applyFrame(frame);
}

void PenSurface::onInk(int on, int x, int y, int w, int h, int style, int width)
{
    // pen.conf may set the width the core's 0 stands for. Widths the core
    // actually sends (zoomed) are never touched.
    if (width == 0 && style == folio::kStylePen && penCfg_.penWidthDefault > 0)
        width = penCfg_.penWidthDefault;
    else if (width == 0 && style == folio::kStyleHighlighter &&
             penCfg_.highlighterWidthDefault > 0)
        width = penCfg_.highlighterWidthDefault;
    ink_.set(on, x, y, w, h, style, width);
    // Recorded only: the plan places the items at the next PRESENT or
    // pen hover, where the damage is already paid for (mode_plan.h).
    // The palm filter judges touches by these areas at their down.
    // INK off arrives with style pen and no rectangles (LiveInk::set
    // keeps the style, clears the rects): it must reach the plan as
    // "not the pen tool", or the old Pen/settle boxes stay on the new
    // page and a small PRESENT can put Pen mode over it (mode_plan.h
    // also reads empty areas as not-the-pen-tool).
    plan_.onInkAreas(on != folio::kInkOff && ink_.style() == folio::kStylePen, ink_.rects());
    palm_.setInkAreas(ink_.rects());
    qInfo() << "ink: set" << on << "rect" << QRect(x, y, w, h) << "style" << ink_.style()
            << "width" << ink_.width() << "areas" << ink_.rects().size();
}

void PenSurface::onTouchAreas(int on, int x, int y, int w, int h)
{
    if (on != folio::kTouchAreasMore)
        touchAreas_.clear();
    if (on != folio::kTouchAreasOff && touchAreas_.size() < folio::kMaxTouchRects) {
        // 64-bit sums, clipped to the page: the numbers come from the
        // other program (as in LiveInk::set).
        const auto at = [](int64_t v, int most) { return int(std::clamp<int64_t>(v, 0, most)); };
        const folio::Box r{at(x, folio::kPageW), at(y, folio::kPageH),
                           at(int64_t(x) + w, folio::kPageW), at(int64_t(y) + h, folio::kPageH)};
        if (!r.empty())
            touchAreas_.push_back(r);
    }
    palm_.setTouchAreas(touchAreas_);
    qInfo() << "touch areas: set" << on << "rect" << QRect(x, y, w, h) << "areas"
            << touchAreas_.size();
}

// ------------------------------------------------------------------- pen

void PenSurface::onPenBatch(const std::vector<PenSnapshot> &batch)
{
    // One sample per batch, taken before any work: the oldest snapshot's
    // kernel time against now is the hand-over cost (reader thread, queued
    // call, GUI backlog). Only when tracing; off costs nothing here.
    size_t traceAt = size_t(-1);
    if (traceInk_ && !batch.empty()) {
        traceAt = tracePending_.size();
        tracePending_.push_back({batch.front().tMs * 1000000, folioPenNowNs(), -1,
                                 int(batch.size()), {}});
    }
    for (const PenSnapshot &s : batch)
        onPen(s);
    // A batch that drew nothing (the pen in the air) is not painted: counted,
    // it would show the time until the next stroke as a delay of the ink.
    if (traceAt != size_t(-1) && inkDirty_.empty())
        tracePending_.pop_back();
    if (!inkDirty_.empty()) {
        if (traceAt != size_t(-1))
            tracePending_[traceAt].dirty = toRect(inkDirty_);
        // No mode item moves here: changing one would damage its old
        // and new rectangles on every segment (measured). The ink items
        // already lie over the INK areas in Pen.
        if (updateSink_)
            updateSink_(inkDirty_);
        inkDirty_ = {};
    }
}

void PenSurface::tracePainted()
{
    if (tracePending_.empty())
        return;
    const qint64 now = folioPenNowNs();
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

void PenSurface::traceSummary()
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

void PenSurface::onPen(const PenSnapshot &s)
{
    const qint64 now = nowMs();
    // Hover edges for the mode plan (ink restore, settle deadline).
    // This does not touch the contact decision below.
    if (s.inRange != inRange_) {
        applyFrame(plan_.onPenInRange(s.inRange, now));
        armSettleTimer();
    }
    // The palm: the pen is near (palm.h times it), and any touch in
    // progress is cancelled. A palm that landed just before the pen
    // goes back with the core's cancel handling; nothing of it is
    // forwarded from here on.
    palm_.onPenNear(s.inRange, now);
    if (s.inRange)
        cancelAcceptedTouches("pen arrived", now);
    inRange_ = s.inRange;

    if (s.resync && contact_)
        qInfo() << "pen: resync, ending stroke";
    // The contact decision (down/move/up, backfill at the true start of a
    // stroke, bridged gaps) is contact.h's; pen.conf tunes it live.
    folio::PenSample ps;
    ps.inRange = s.inRange;
    ps.touch = s.touch;
    ps.rubber = s.rubber;
    ps.resync = s.resync;
    ps.x = s.x;
    ps.y = s.y;
    ps.pressure = s.pressure;
    ps.distance = s.distance;
    ps.tiltX = s.tiltX;
    ps.tiltY = s.tiltY;
    ps.tMs = s.tMs;
    // Remember this sample's sub-pixel place by its kernel time: the
    // detector's backfilled samples carry whole pixels only, and a
    // stroke that starts there should still begin at its true place.
    recent_.push_back({s.tMs, fixedOf(s)});
    // A glass hold hands back up to 300 ms, about 160 samples.
    if (recent_.size() > 1024)
        recent_.erase(recent_.begin(), recent_.begin() + 512);
    const auto subOf = [this](const folio::PenSample &p) {
        PenSnapshot b = toSnapshot(p);
        int64_t bestDt = 4;
        for (const auto &r : recent_) {
            const int64_t dt = r.first >= p.tMs ? r.first - p.tMs : p.tMs - r.first;
            if (dt < bestDt) {
                bestDt = dt;
                b.xf = r.second.x / 256.0;
                b.yf = r.second.y / 256.0;
            }
        }
        return b;
    };
    const folio::ContactEvent ev = detector_.feed(ps);
    switch (ev.type) {
    case folio::ContactEvent::Down:
        if (ev.backfill.empty()) {
            penDownAt(s);
        } else {
            penDownAt(subOf(ev.backfill.front()));
            for (size_t i = 1; i < ev.backfill.size(); ++i)
                penMoveTo(subOf(ev.backfill[i]));
        }
        break;
    case folio::ContactEvent::Move:
        // Held while the hand pressed less on the glass (glass_hold): it was
        // writing after all, so its true path is drawn first.
        for (const folio::PenSample &held : ev.replay)
            penMoveTo(subOf(held));
        penMoveTo(s);
        break;
    case folio::ContactEvent::Up:
        // A long glass hold that moved is replayed (trimmed by the
        // detector) before the up, so light writing is drawn instead
        // of dropped at the lift.
        for (const folio::PenSample &held : ev.replay)
            penMoveTo(toSnapshot(held));
        penUpAt();
        break;
    case folio::ContactEvent::None:
        break;
    }
}

void PenSurface::penDownAt(const PenSnapshot &s)
{
    contact_ = true;
    last_ = s;
    lastContactMs_ = nowMs();
    qInfo() << "pen: down" << s.x << s.y << "pressure" << s.pressure << "distance" << s.distance;
    const folio::FPoint f = fixedOf(s);
    sendPen(folio::kDown, s.x, s.y, s.pressure, s.tMs, f.x, f.y);
    const folio::Box box = ink_.down(pageBits_, f, s.tMs);
    inkDirty_ = inkDirty_.join(box);
    if (!box.empty())
        plan_.onPenDirty(box);
}

void PenSurface::penMoveTo(const PenSnapshot &s)
{
    lastContactMs_ = nowMs();
    const folio::FPoint f = fixedOf(s);
    sendPen(folio::kMove, s.x, s.y, s.pressure, s.tMs, f.x, f.y);
    const folio::Box box = ink_.move(pageBits_, f, s.tMs);
    inkDirty_ = inkDirty_.join(box);
    if (!box.empty())
        plan_.onPenDirty(box);
    last_ = s;
}

void PenSurface::penUpAt()
{
    contact_ = false;
    lastContactMs_ = nowMs();
    qInfo() << "pen: up" << last_.x << last_.y;
    ink_.up(pageBits_);
    // The trace summary waits for paint() (this batch has not been
    // painted yet) and logs there. No mode item moves at pen up.
    if (traceInk_)
        traceSummaryPending_ = true;
    const folio::FPoint f = fixedOf(last_);
    sendPen(folio::kUp, last_.x, last_.y, 0, last_.tMs, f.x, f.y);
}

// ----------------------------------------------------------------- touch

void PenSurface::onTouchDown(const folio::TouchContact &c, qint64 now)
{
    // Idle counts only touches let through: a rejected (resting palm)
    // touch keeps sending events and must not hold off the idle quit.
    const folio::PalmDecision d = palm_.onDown(c, now);
    if (d.send) {
        lastContactMs_ = now;
        sendTouch(folio::kDown, c, now);
    } else if (palm_.accepted(c.id)) {
        // A repeated down for a contact already through: nothing sent,
        // nothing to explain.
    } else {
        qInfo() << "touch: down id" << c.id << "ignored (" << verdictName(d.verdict) << ")"
                << "at" << c.x << c.y << "major px" << int(c.major()) << "pressure"
                << c.pressure;
    }
}

void PenSurface::onTouchMove(const folio::TouchContact &c, qint64 now)
{
    for (const folio::TouchContact &p : palm_.grown(c)) {
        qInfo() << "touch: cancel id" << p.id << "(a palm of" << int(c.major()) << "px)";
        sendTouch(folio::kCancel, p, now);
    }
    if (palm_.onMove(c).send) {
        lastContactMs_ = now;
        sendTouch(folio::kMove, c, now);
    }
}

void PenSurface::onTouchUp(const folio::TouchContact &c, qint64 now)
{
    if (palm_.onUp(c.id).send) {
        lastContactMs_ = now;
        sendTouch(folio::kUp, c, now);
    }
}

void PenSurface::onTouchCancel(qint64 now)
{
    // A system cancel of let-through touches is contact ending;
    // cancelling nothing (rejected palms only) is not activity.
    if (cancelAcceptedTouches("touch cancelled", now) > 0)
        lastContactMs_ = now;
    palm_.dropAll();
}

void PenSurface::onTouchBegin(qint64 now)
{
    for (const folio::TouchContact &c : palm_.onTouchBegin()) {
        qInfo() << "touch: cancel id" << c.id << "(stale at TouchBegin)";
        sendTouch(folio::kCancel, c, now);
    }
}
