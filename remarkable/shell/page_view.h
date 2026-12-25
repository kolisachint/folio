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
#include <string>
#include <vector>

#include "ink.h"
#include "pen_config.h"
#include "pen_reader.h"
#include "screen_modes.h"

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

    // The pen settings file (state/pen.conf under --root, pen_config.h):
    // written with defaults when missing, read now and re-read on change
    // (about once a second, never mid-stroke). See loadPenConfig().
    void setPenConfigFile(const QString &path);
    // Command-line --pen-down/--pen-up/--dist-down/--dist-up that were
    // actually given. They win over the file, on every load. Each flag says
    // whether its option was present (the defaults in main() must not
    // shadow the file when the option was not given).
    void setPenCliOverrides(bool penDownSet, int penDown, bool penUpSet, int penUp,
                            bool distDownSet, int distDown, bool distUpSet, int distUp);
    // Connects the core's PRESENT and INK messages and sends PRESENTED and TOUCH/PEN.
    void attachCore(CoreLink *core);

    // --screen-modes: see screen_modes.h.
    void useScreenModes();

    // Milliseconds (monotonic) since the last touch or pen contact. Hover does
    // not count, and neither does a finger that lies still and sends nothing.
    qint64 idleMs() const;

    void paint(QPainter *painter) override;
    void touchEvent(QTouchEvent *event) override;

signals:
    // Five fingers held for 2 s: the shell quits, whatever the core does.
    void exitRequested();

private:
#ifdef FOLIO_HOST_TEST
    friend class HostDriver;  // tests/host_driver.cpp
#endif
    void onPresent(int seq, int x, int y, int w, int h, int mode, int penUps);
    void onInk(int on, int x, int y, int w, int h, int style, int width);
    void onPenBatch(const std::vector<PenSnapshot> &batch);
    void onPen(const PenSnapshot &s);
    void penDownAt(const PenSnapshot &s);
    void penMoveTo(const PenSnapshot &s);
    void penUpAt();
    void cancelTouches();
    bool penNear(qint64 nowMs) const;  // in range, or left under penQuietMs ago
    void loadPenConfig(bool initial);
    void checkPenConfig();
    // file with the command-line overrides applied (and pair-checked).
    folio::PenConfig mergedPenConfig(const folio::PenConfig &file) const;

    CoreLink *core_ = nullptr;
    QImage page_;
    PenReader pen_;
    folio::PenConfig penCfg_;  // settings in force (file + CLI overrides)
    folio::PenConfig filePenCfg_;  // last good settings from the file alone
    folio::ContactDetector detector_;
    QString penConfPath_;
    QString penConfStamp_;  // mtime+size of the file as last read
    bool penConfExisted_ = false;
    bool penConfMissingLogged_ = false;
    QTimer penConfTimer_;
    // The CLI overrides as given (main.cpp); reapplied on every load.
    bool cliPenDown_ = false, cliPenUp_ = false, cliDistDown_ = false, cliDistUp_ = false;
    int cliPenDownV_ = 0, cliPenUpV_ = 0, cliDistDownV_ = 0, cliDistUpV_ = 0;

    // Pen contact (GUI thread).
    bool inRange_ = false;
    qint64 lastLeftMs_ = -1000000;
    bool contact_ = false;
    PenSnapshot last_;

    qint64 lastContactMs_;  // see idleMs()

    // Touch: the ids sent as down, with their last page point.
    QHash<int, QPoint> touches_;
    QTimer fiveTimer_;

    folio::LiveInk ink_;   // off until the core sends INK
    folio::Box inkDirty_;  // joined box of the ink drawn in this batch, painted once
    ScreenModes modes_;    // does nothing unless enabled
};
