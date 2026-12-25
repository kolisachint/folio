#pragma once

// PenSurface: everything about writing in Folio, behind one border.
//
// In: the shell's page image (8-bit gray, page pixels), the item the
// page is drawn on, pen samples from the digitizer, touch points (page
// position, ellipse size and pressure from Qt), the core's PRESENT and
// INK messages, and the pen settings file.
//
// Out: PEN and TOUCH results for the core, update rectangles for the
// item, refresh-mode placements on the item's screen-mode items, and
// the ghost blink after a clean PRESENT. The caller keeps the frame
// copy, PRESENTED, five-finger quit (counted on the raw touch event,
// before anything is sent) and idle time.
//
// Inside, and nowhere else: the contact detector (contact.h), live ink
// (ink.h), the mode plan and its settle timer (mode_plan.h,
// screen_modes), pen.conf reloading, ink tracing, and the palm filter
// (palm.h, using the INK areas live ink holds). No knowledge of books,
// PDFs or screens: PRESENT and INK arrive as plain rectangles, phases
// and counts, exactly as the core sends them in protocol.h.
//
// Everything runs on the GUI thread (the PenReader thread only hands
// batches over). See README.md in this folder for how a screen uses it.

#include <QObject>
#include <QRect>
#include <QString>
#include <QTimer>

#include <cstdint>
#include <functional>
#include <utility>
#include <vector>

#include "ink.h"
#include "mode_plan.h"
#include "palm.h"
#include "pen_config.h"
#include "pen_reader.h"
#include "screen_modes.h"

class QQuickItem;

class PenSurface : public QObject {
public:
    // `item` is the page item (screen-mode items are made over it);
    // `pageBits` is the shell's copy of the page, kPageW bytes a row.
    PenSurface(QQuickItem *item, uint8_t *pageBits, QObject *parent = nullptr);
    ~PenSurface() override;

    // Starts the digitizer reader (its own thread). False (logged) if
    // there is no pen device: touch only.
    bool startReader();
    void stopReader();

    // The page image may be remade; live ink draws on these bits.
    void setPageBits(uint8_t *pageBits) { pageBits_ = pageBits; }

    // Outgoing results, as plain phases/points/counts (protocol.h
    // numbers). Unset sinks drop their messages, the drawing goes on.
    // fx/fy: the place in 1/256 px when the core asked for sub-pixel
    // places (HELLO flag), else 0.
    using PenSink = std::function<void(int phase, int x, int y, int pressure, int32_t timeMs,
                                       int32_t fx, int32_t fy)>;
    using TouchSink = std::function<void(int phase, int id, int x, int y, int timeMs)>;
    using UpdateSink = std::function<void(const folio::Box &rect)>;
    void setPenSink(PenSink sink) { penSink_ = std::move(sink); }
    void setTouchSink(TouchSink sink) { touchSink_ = std::move(sink); }
    void setUpdateSink(UpdateSink sink) { updateSink_ = std::move(sink); }

    // pen.conf (state/pen.conf): written with defaults when missing,
    // read now and re-read on change (about once a second, never
    // mid-stroke). Command-line --pen-down etc., when actually given,
    // win over the file on every load (see PageView).
    void setPenConfigFile(const QString &path);
    void setPenCliOverrides(bool penDownSet, int penDown, bool penUpSet, int penUp,
                            bool distDownSet, int distDown, bool distUpSet, int distUp);

    void useScreenModes(); // --screen-modes (screen_modes.h)

    // --trace-ink: time each pen batch (kernel event, handled here,
    // paint), summary at pen up. Off by default; when off there is no
    // clock read and no log line per batch. paint() tells the surface
    // via tracePainted().
    void setTraceInk(bool on);
    void keepTraceInk() { cliTraceInk_ = true; } // command line: pen.conf does not turn it off
    bool traceInk() const { return traceInk_; }
    void tracePainted();

    // Milliseconds since the last touch let through or pen contact.
    // Hover does not count, and neither do touches the palm filter
    // rejects: a resting palm must not hold off the idle quit.
    qint64 idleMs() const { return nowMs() - lastContactMs_; }
    qint64 nowMs() const; // monotonic ms, the kernel pen clock

    // The core's HELLO pen-ups flag: its PRESENTs count the PEN ups
    // their picture holds (ink.h). The counted false -> true edge is
    // the core connecting: ups before it were never sent, so the
    // count and waiting strokes are aligned to its zero (ink.h).
    void setCounted(bool counted);
    // The core reads PEN fields 6/7 as sub-pixel places (HELLO flag).
    void setSubpixel(bool sub) { subpixel_ = sub; }

    // A PRESENT was copied into the page image by the caller: unseen
    // strokes go back on top, the mode plan places its items.
    void onPresent(int mode, const folio::Box &rect, int penUps);
    // The core's INK areas/style/width (width 0 filled from pen.conf).
    void onInk(int on, int x, int y, int w, int h, int style, int width);
    // The core's touch areas: buttons floating inside an INK area,
    // which the palm filter judges as outside the ink (palm.h).
    void onTouchAreas(int on, int x, int y, int w, int h);
    // The mode 1 ghost blink, once the new picture has been drawn.
    void onFrameSwapped();

    // Pen samples, in order (the reader's batches).
    void onPenBatch(const std::vector<PenSnapshot> &batch);

    // Touch points, already mapped to page pixels and carrying their
    // ellipse diameters (page pixels) and pressure. The palm filter
    // decides what is sent; a rejected down is logged once, here.
    void onTouchDown(const folio::TouchContact &c, qint64 now);
    void onTouchMove(const folio::TouchContact &c, qint64 now);
    void onTouchUp(const folio::TouchContact &c, qint64 now);
    void onTouchCancel(qint64 now); // Qt TouchCancel: everything is gone
    // Qt TouchBegin: the glass was empty, so anything the palm filter
    // still holds is stale (a lost release); accepted ones are
    // cancelled to the core and all held contacts dropped (palm.h).
    void onTouchBegin(qint64 now);

private:
    void onPen(const PenSnapshot &s);
    void penDownAt(const PenSnapshot &s);
    void penMoveTo(const PenSnapshot &s);
    void penUpAt();
    int cancelAcceptedTouches(const char *why, qint64 now); // how many
    void applyFrame(const folio::Frame &frame); // placements + update()s
    void armSettleTimer();
    void traceSummary();
    void loadPenConfig(bool initial);
    void checkPenConfig();
    void applyPenConfig();
    folio::PenConfig mergedPenConfig(const folio::PenConfig &file) const; // + CLI overrides
    void sendPen(int phase, int x, int y, int pressure, qint64 tMs,
                 int32_t fx = 0, int32_t fy = 0);
    void sendTouch(int phase, const folio::TouchContact &c, qint64 now);
    static const char *verdictName(folio::PalmVerdict v);

    QQuickItem *item_;
    uint8_t *pageBits_;
    PenSink penSink_;
    TouchSink touchSink_;
    UpdateSink updateSink_;

    PenReader pen_;
    folio::PenConfig penCfg_;      // settings in force (file + CLI overrides)
    folio::PenConfig filePenCfg_;  // last good settings from the file alone
    folio::ContactDetector detector_;
    folio::PalmFilter palm_;
    QString penConfPath_;
    QString penConfStamp_; // mtime+size of the file as last read
    bool penConfExisted_ = false;
    bool penConfMissingLogged_ = false;
    QTimer penConfTimer_;
    bool cliPenDown_ = false, cliPenUp_ = false, cliDistDown_ = false, cliDistUp_ = false;
    int cliPenDownV_ = 0, cliPenUpV_ = 0, cliDistDownV_ = 0, cliDistUpV_ = 0;

    // Pen contact (GUI thread).
    bool inRange_ = false;
    bool contact_ = false;
    PenSnapshot last_;
    qint64 lastContactMs_;

    folio::LiveInk ink_;   // off until the core sends INK
    bool subpixel_ = false;  // the core reads PEN fields 6/7 (HELLO flag)
    // Recent snapshots' sub-pixel places by kernel time, so a stroke the
    // contact detector backfills keeps them (its samples carry whole px).
    std::vector<std::pair<qint64, folio::FPoint>> recent_;
    std::vector<folio::Box> touchAreas_; // as last set by the core
    folio::Box inkDirty_;  // joined box of the ink drawn in this batch, painted once
    ScreenModes modes_;    // does nothing unless enabled

    // Refresh-mode placements (--screen-modes): mode_plan.h decides,
    // screen_modes.h places. Nothing here touches the items directly.
    folio::ModePlan plan_;
    QTimer settleTimer_;        // fires plan_.onSettleDue
    bool ghostClearPending_ = false; // mode 1 blink, after the frame lands

    // --trace-ink samples (GUI thread only). Times are CLOCK_MONOTONIC
    // ns; the kernel time comes from the snapshot (ms there).
    struct TraceBatch {
        qint64 kernelNs = 0;
        qint64 handledNs = 0;
        qint64 paintNs = -1; // -1 until paint() has run for this batch
        int samples = 0;
        QRect dirty;
    };
    bool traceInk_ = false;
    bool cliTraceInk_ = false;
    bool traceSummaryPending_ = false;
    std::vector<TraceBatch> tracePending_; // handled, not yet painted
    std::vector<TraceBatch> traceDone_;    // painted, not yet summarised
};
