#include "sleeper.h"

#include "core_link.h"
#include "page_view.h"
#include "protocol.h"

#include <QDebug>
#include <QSocketNotifier>
#include <QStringList>

#include <fcntl.h>
#include <linux/input.h>
#include <sys/ioctl.h>
#include <unistd.h>

#include <algorithm>
#include <cerrno>
#include <cstdlib>
#include <cstring>
#include <ctime>

namespace {

constexpr const char *kPowerKey = "/dev/input/by-path/platform-30370000.snvs:snvs-powerkey-event";
constexpr const char *kWakeAlarm = "/sys/class/rtc/rtc0/wakealarm";
constexpr const char *kRtcNow = "/sys/class/rtc/rtc0/since_epoch";
constexpr const char *kCapacity = "/sys/class/power_supply/max77818_battery/capacity";
constexpr const char *kOnline = "/sys/class/power_supply/max77818-charger/online";

constexpr int kAttemptTickMs = 100;
constexpr int kResumeTickMs = 500;

// A sysfs file holding one whole number. -1 if it cannot be read as one.
long long readNumber(const char *path)
{
    const int fd = ::open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return -1;
    char buf[32] = {0};
    const ssize_t n = ::read(fd, buf, sizeof buf - 1);
    ::close(fd);
    if (n <= 0 || buf[0] < '0' || buf[0] > '9')
        return -1;
    char *end = nullptr;
    const long long v = strtoll(buf, &end, 10);
    return (*end == '\0' || *end == '\n') ? v : -1;
}

bool writeText(const char *path, const QByteArray &text)
{
    const int fd = ::open(path, O_WRONLY | O_CLOEXEC);
    if (fd < 0)
        return false;
    const bool ok = ::write(fd, text.constData(), size_t(text.size())) == ssize_t(text.size());
    return ::close(fd) == 0 && ok;
}

folio::Power readPower()
{
    folio::Power p;
    const long long online = readNumber(kOnline);
    const long long capacity = readNumber(kCapacity);
    p.online = (online == 0 || online == 1) ? int(online) : -1;
    p.capacity = (capacity >= 0 && capacity <= 100) ? int(capacity) : -1;
    return p;
}

qint64 clockMs(clockid_t id)
{
    timespec t{};
    clock_gettime(id, &t);
    return qint64(t.tv_sec) * 1000 + t.tv_nsec / 1000000;
}

qint64 monoMs()
{
    return clockMs(CLOCK_MONOTONIC);
}

// Grows by the time slept: MONOTONIC stands still in suspend, BOOTTIME does not.
qint64 sleptGapMs()
{
    return clockMs(CLOCK_BOOTTIME) - clockMs(CLOCK_MONOTONIC);
}

} // namespace

Sleeper::Sleeper(CoreLink *link, PageView *page, qint64 idleMs, int testSeconds, QObject *parent)
    : QObject(parent), link_(link), page_(page), policy_(idleMs, testSeconds)
{
    due_.setSingleShot(true);
    connect(&due_, &QTimer::timeout, this, &Sleeper::arm);
    connect(&step_, &QTimer::timeout, this, &Sleeper::onStep);
    connect(link_, &CoreLink::asleepReceived, this, &Sleeper::onAsleep);
    connect(link_, &CoreLink::activeReceived, this, [this] { activeMs_ = monoMs(); });
    connect(link_, &CoreLink::done, this, [this] { stop(); });
    systemctl_.setProcessChannelMode(QProcess::ForwardedChannels);
    connect(&systemctl_, &QProcess::finished, this,
            [this](int code, QProcess::ExitStatus status) {
                if (stopped_)
                    return;
                if (status == QProcess::NormalExit && code == 0)
                    return;  // queued: the resume check says what happened
                qWarning() << "sleep: systemctl ended with" << code;
                if (policy_.phase() != folio::SleepPolicy::Phase::Suspending)
                    return;
                const qint64 gap = sleptGapMs() - gapBefore_;
                if (folio::SleepPolicy::slept(gap))
                    resume(gap);
                else
                    fail("systemctl failed");
            });
    connect(&systemctl_, &QProcess::errorOccurred, this, [this](QProcess::ProcessError e) {
        if (!stopped_ && e == QProcess::FailedToStart &&
            policy_.phase() == folio::SleepPolicy::Phase::Suspending)
            fail("systemctl did not start");
    });
    openPowerKey();
    qInfo() << "sleep: on after" << idleMs / 1000 << "s idle, wake alarm"
            << policy_.alarmSeconds() << "s" << (testSeconds > 0 ? "(TEST)" : "");
    arm();
}

Sleeper::~Sleeper()
{
    stop();
    if (keyFd_ >= 0)
        ::close(keyFd_);
}

void Sleeper::stop()
{
    if (stopped_)
        return;
    stopped_ = true;
    // ~QProcess may still emit finished, which must not touch the alarm.
    systemctl_.disconnect(this);
    due_.stop();
    step_.stop();
    if (keyNote_)
        keyNote_->setEnabled(false);
    // Quitting while a `systemctl suspend` is under way or queued: the tablet may
    // still sleep, so the alarm stays unless the resume has happened. A set alarm only
    // wakes the tablet; a cleared one loses the safety net.
    if ((policy_.phase() == folio::SleepPolicy::Phase::Suspending || policy_.pending()) &&
        !folio::SleepPolicy::slept(sleptGapMs() - gapBefore_)) {
        if (alarmSet_)
            qInfo() << "sleep: quitting during a suspend, wake alarm left set";
        return;
    }
    clearAlarm();
}

qint64 Sleeper::contactMs(qint64 now) const
{
    return now - page_->idleMs();
}

// Opened, not grabbed. Without it idle sleep still works.
void Sleeper::openPowerKey()
{
    keyFd_ = ::open(kPowerKey, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (keyFd_ < 0) {
        qWarning() << "sleep: no power button:" << strerror(errno);
        return;
    }
    int clk = CLOCK_MONOTONIC;
    if (ioctl(keyFd_, EVIOCSCLOCKID, &clk) < 0)
        qWarning() << "sleep: EVIOCSCLOCKID failed" << strerror(errno);
    keyNote_ = new QSocketNotifier(keyFd_, QSocketNotifier::Read, this);
    connect(keyNote_, &QSocketNotifier::activated, this, &Sleeper::onPowerKey);
}

bool Sleeper::readKey(bool &pressed)
{
    input_event ev{};
    const ssize_t n = ::read(keyFd_, &ev, sizeof ev);
    if (n != ssize_t(sizeof ev)) {
        if (n == 0 || (n < 0 && errno != EAGAIN && errno != EINTR)) {
            qWarning() << "sleep: power button lost";
            keyNote_->setEnabled(false);
        }
        return false;
    }
    if (ev.type != EV_KEY || ev.code != KEY_POWER)
        return true;
    const qint64 t = qint64(ev.input_event_sec) * 1000 + qint64(ev.input_event_usec) / 1000;
    const bool woke = policy_.ownerWoke();
    policy_.powerKey(t);
    if (!woke && policy_.ownerWoke())
        qInfo() << "sleep: woken by the power button"; // seen after the resume
    if (policy_.ignoringKeys(monoMs()))
        key_.reset();
    else if (key_.event(ev.value, t))
        pressed = true;
    return true;
}

void Sleeper::onPowerKey()
{
    bool pressed = false;
    if (!stopped_)
        lateResume(); // first: it reads and drops the keys
    while (readKey(pressed)) {
    }
    if (!pressed || stopped_)
        return;
    const folio::SleepPolicy::Step s = policy_.press(monoMs(), readPower());
    if (s.act == folio::SleepPolicy::Act::Ask) {
        qInfo() << "sleep: power button";
        ask(folio::kSleepButton);
    } else if (s.why) {
        qInfo() << "sleep: power button, not sleeping:" << s.why;
    }
}

bool Sleeper::lateResume()
{
    const qint64 gap = sleptGapMs() - gapBefore_;
    if (!policy_.lateResume(gap))
        return false;
    qInfo() << "sleep: the suspend happened late";
    resume(gap);
    return true;
}

void Sleeper::arm()
{
    if (stopped_ || lateResume()) // resume() arms
        return;
    const qint64 now = monoMs();
    const folio::SleepPolicy::Step s =
        policy_.due(now, contactMs(now), activeMs_, readPower());
    if (s.act == folio::SleepPolicy::Act::Wait && s.why && s.why != lastWhy_) {
        qInfo() << "sleep: not sleeping:" << s.why;
        lastWhy_ = s.why;
    }
    if (s.act == folio::SleepPolicy::Act::Ask) {
        lastWhy_ = nullptr;
        qInfo() << "sleep: idle";
        ask(folio::kSleepIdle);
    } else if (s.act == folio::SleepPolicy::Act::Quit) {
        qInfo() << "sleep:" << s.why << "- quitting";
        link_->shutdown(0);
    } else if (s.waitMs >= 0) {
        due_.start(int(std::min<qint64>(s.waitMs, 86400000)));
    }
}

void Sleeper::ask(int reason)
{
    due_.stop();
    qInfo() << "sleep: asking the core, reason" << reason;
    link_->sendSleep(reason);
    step_.start(kAttemptTickMs);
}

void Sleeper::onAsleep(int ok)
{
    if (stopped_ || policy_.phase() != folio::SleepPolicy::Phase::Asking)
        return;
    if (ok == 1) {
        qInfo() << "sleep: core is asleep, waiting for the panel";
        policy_.asleep(monoMs());
        return;
    }
    qInfo() << "sleep: core is busy, not now";
    policy_.notNow(monoMs());
    step_.stop();
    arm();
}

void Sleeper::onStep()
{
    if (stopped_ || lateResume())
        return;
    const qint64 now = monoMs();
    if (policy_.phase() == folio::SleepPolicy::Phase::Suspending) {
        const qint64 gap = sleptGapMs() - gapBefore_;
        if (folio::SleepPolicy::slept(gap)) {
            resume(gap);
            return;
        }
        // Given up on, but maybe still queued: the alarm and gapBefore_ stay.
        const folio::SleepPolicy::Step s = policy_.suspendTick(now);
        if (s.act == folio::SleepPolicy::Act::Wait)
            return;
        if (s.act == folio::SleepPolicy::Act::Fail)
            qWarning() << "sleep: failed:" << s.why << "- no more automatic attempts";
        else
            qInfo() << "sleep: cancelled:" << s.why;
        step_.stop();
        if (systemctl_.state() != QProcess::NotRunning)
            systemctl_.kill();
        link_->sendWake(folio::kWakeNotSlept, 0);
        arm();
        return;
    }
    // Readings only matter at the end of the panel wait; they are two tiny reads.
    const folio::SleepPolicy::Step s = policy_.tick(now, contactMs(now), readPower());
    if (s.act == folio::SleepPolicy::Act::Suspend) {
        suspend();
    } else if (s.act == folio::SleepPolicy::Act::Cancel) {
        qInfo() << "sleep: cancelled:" << s.why;
        link_->sendWake(folio::kWakeNotSlept, 0);
        step_.stop();
        arm();
    }
}

void Sleeper::suspend()
{
    if (systemctl_.state() != QProcess::NotRunning) {
        fail("systemctl is still running");
        return;
    }
    if (!setAlarm(policy_.alarmSeconds())) {
        fail("wake alarm not set");
        return;
    }
    gapBefore_ = sleptGapMs();
    step_.start(kResumeTickMs);  // before start(), which may report a failure at once
    qInfo() << "sleep: systemctl suspend";
    systemctl_.start(QStringLiteral("/usr/bin/systemctl"), QStringList{QStringLiteral("suspend")});
}

void Sleeper::resume(qint64 gap)
{
    step_.stop();
    clearAlarm();
    const qint64 now = monoMs();
    const qint64 seconds = gap / 1000;
    const folio::SleepPolicy::Step s =
        policy_.resumed(now, contactMs(now), seconds, readPower());
    if (policy_.ownerWoke())
        qInfo() << "sleep: woken by the power button"; // seen before the resume notice
    // The press that woke the tablet, if it is already here. It starts nothing.
    if (keyFd_ >= 0) {
        bool pressed = false;
        while (readKey(pressed)) {
        }
    }
    key_.reset();
    activeMs_ = now;
    lastWhy_ = nullptr;
    qInfo() << "sleep: woke after" << seconds << "s, wakes since the last contact"
            << policy_.quietWakes();
    link_->sendWake(folio::kWakeSlept, int(seconds));
    emit woke();
    if (s.act == folio::SleepPolicy::Act::Quit) {
        qInfo() << "sleep:" << s.why << "- quitting";
        link_->shutdown(0);
        return;
    }
    arm();
}

void Sleeper::fail(const char *why)
{
    qWarning() << "sleep: failed:" << why << "- no more automatic attempts";
    step_.stop();
    if (systemctl_.state() != QProcess::NotRunning)
        systemctl_.kill();
    clearAlarm();
    policy_.failed();
    link_->sendWake(folio::kWakeNotSlept, 0);
    arm();
}

// The alarm is what gets a forgotten tablet back to the stock UI, so it must
// read back before the tablet may sleep. A set alarm is cleared first: the
// kernel refuses to write over one.
bool Sleeper::setAlarm(int seconds)
{
    writeText(kWakeAlarm, "0");
    const long long now = readNumber(kRtcNow);
    if (now <= 0)
        return false;
    const long long at = now + seconds;
    alarmSet_ = true;
    if (!writeText(kWakeAlarm, QByteArray::number(at)) || readNumber(kWakeAlarm) != at) {
        clearAlarm();
        return false;
    }
    qInfo() << "sleep: wake alarm set" << seconds << "s ahead";
    return true;
}

void Sleeper::clearAlarm()
{
    if (!alarmSet_)
        return;
    if (writeText(kWakeAlarm, "0")) {
        alarmSet_ = false;
        qInfo() << "sleep: wake alarm cleared";
    } else {
        qWarning() << "sleep: cannot clear the wake alarm:" << strerror(errno);
    }
}
