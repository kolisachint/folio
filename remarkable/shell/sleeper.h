#pragma once

// Puts the reMarkable 2 to sleep after idle time or a short press of the power
// button, and wakes back into Folio. The decisions are in sleep_policy.h; here
// are the sysfs readings, the RTC wake alarm, `systemctl suspend`, the resume
// check and the power key. GUI thread only. The timers run only until the next
// idle check, and during an attempt.

#include "sleep_policy.h"

#include <QObject>
#include <QProcess>
#include <QTimer>

class CoreLink;
class PageView;
class QSocketNotifier;

class Sleeper : public QObject {
    Q_OBJECT

public:
    // idleMs > 0. testSeconds: see SleepPolicy. link and page outlive this.
    Sleeper(CoreLink *link, PageView *page, qint64 idleMs, int testSeconds,
            QObject *parent = nullptr);
    ~Sleeper() override;

signals:
    // Back from sleep: the idle exit counts from now.
    void woke();

private:
    void arm();    // the next idle check
    void onStep(); // during an attempt
    void onAsleep(int ok);
    void openPowerKey();
    void onPowerKey();
    bool readKey(bool &pressed); // one event; false when none is left
    void ask(int reason);
    void suspend();
    void resume(qint64 gap);
    bool lateResume(); // a given-up suspend happened after all
    void fail(const char *why);
    void stop(); // the session is over
    bool setAlarm(int seconds);
    void clearAlarm();
    qint64 contactMs(qint64 now) const;

    CoreLink *link_;
    PageView *page_;
    folio::SleepPolicy policy_;
    folio::PowerKey key_;
    QTimer due_;
    QTimer step_;
    QProcess systemctl_;
    QSocketNotifier *keyNote_ = nullptr;
    int keyFd_ = -1;
    qint64 activeMs_ = 0;
    qint64 gapBefore_ = 0;  // BOOTTIME - MONOTONIC when the suspend started
    bool alarmSet_ = false;
    bool stopped_ = false;
    const char *lastWhy_ = nullptr;  // logged once until it changes
};
