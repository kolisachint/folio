// Host test of sleep_policy.h: sh tests/sleep-test.sh

#include "sleep_policy.h"

#include <cstdio>
#include <cstdlib>

using folio::Power;
using folio::PowerKey;
using folio::SleepPolicy;
using Act = SleepPolicy::Act;
using Phase = SleepPolicy::Phase;

#define CHECK(c)                                                  \
    do {                                                          \
        if (!(c)) {                                               \
            fprintf(stderr, "line %d: %s\n", __LINE__, #c);       \
            exit(1);                                              \
        }                                                         \
    } while (0)

namespace {

constexpr int64_t kMin = 60000;
const Power kBattery{0, 50};
const Power kCharger{1, 50};

// Idle at `now`, through ASLEEP and the panel wait, to Suspending.
int64_t toSuspend(SleepPolicy &p, int64_t now, int64_t contact)
{
    CHECK(p.due(now, contact, 0, kBattery).act == Act::Ask);
    p.asleep(now + 100);
    CHECK(p.tick(now + 1500, contact, kBattery).act == Act::Wait);
    CHECK(p.tick(now + 1600, contact, kBattery).act == Act::Suspend);
    CHECK(p.phase() == Phase::Suspending);
    return now + 1600;
}

void idle()
{
    SleepPolicy p(5 * kMin, 0);
    auto s = p.due(1000, 1000, 0, kBattery);
    CHECK(s.act == Act::Wait && s.waitMs == 5 * kMin);
    // Core work without a touch holds sleep off too.
    s = p.due(5 * kMin + 1000, 1000, 2000, kBattery);
    CHECK(s.act == Act::Wait && s.waitMs == 1000);
    CHECK(p.due(5 * kMin + 2000, 1000, 2000, kBattery).act == Act::Ask);
    CHECK(p.phase() == Phase::Asking);
    CHECK(p.alarmSeconds() == 86400);
}

void guards()
{
    const Power bad[] = {{1, 50}, {-1, 50}, {0, -1}, {0, 9}, {-1, -1}};
    for (const Power &w : bad) {
        SleepPolicy p(kMin, 0);
        const auto s = p.due(2 * kMin, 0, 0, w);
        CHECK(s.act == Act::Wait && s.why && s.waitMs == SleepPolicy::kRetryMs);
        CHECK(p.press(2 * kMin, w).act == Act::Wait);
        CHECK(p.phase() == Phase::Awake);
    }
    SleepPolicy p(kMin, 0);
    CHECK(p.due(2 * kMin, 0, 0, Power{0, 10}).act == Act::Ask);
}

void cancels()
{
    // Touched while asking.
    SleepPolicy a(kMin, 0);
    CHECK(a.due(kMin, 0, 0, kBattery).act == Act::Ask);
    CHECK(a.tick(kMin + 100, kMin + 50, kBattery).act == Act::Cancel);
    CHECK(a.phase() == Phase::Awake);
    // No answer in 5 s; a late ASLEEP changes nothing; retried later.
    SleepPolicy b(kMin, 0);
    CHECK(b.due(kMin, 0, 0, kBattery).act == Act::Ask);
    CHECK(b.tick(kMin + 4999, 0, kBattery).act == Act::Wait);
    CHECK(b.tick(kMin + 5000, 0, kBattery).act == Act::Cancel);
    b.asleep(kMin + 5100);
    CHECK(b.phase() == Phase::Awake);
    CHECK(b.due(kMin + 6000, 0, 0, kBattery).act == Act::Wait);
    CHECK(b.due(2 * kMin + 5000, 0, 0, kBattery).act == Act::Ask);
    // Charger plugged in during the panel wait.
    SleepPolicy c(kMin, 0);
    CHECK(c.due(kMin, 0, 0, kBattery).act == Act::Ask);
    c.asleep(kMin);
    CHECK(c.tick(kMin + 1500, 0, kCharger).act == Act::Cancel);
    // A press during an attempt is ignored.
    SleepPolicy d(kMin, 0);
    CHECK(d.press(1000, kBattery).act == Act::Ask);
    CHECK(d.ignoringKeys(1100));
    d.asleep(1100);
    CHECK(d.press(1200, kBattery).act == Act::Wait);
    CHECK(d.phase() == Phase::Panel);
}

void failures()
{
    SleepPolicy p(kMin, 0);
    const int64_t at = toSuspend(p, kMin, 0);
    CHECK(!SleepPolicy::slept(999) && SleepPolicy::slept(1000));
    CHECK(p.suspendTick(at + 19999).act == Act::Wait);
    CHECK(p.suspendTick(at + 20000).act == Act::Fail);
    CHECK(p.phase() == Phase::Awake && p.pending());
    // No more automatic attempts, even after new contact; the button still tries.
    CHECK(p.due(10 * kMin, 0, 0, kBattery).act == Act::Wait);
    CHECK(p.due(30 * kMin, 20 * kMin, 0, kBattery).waitMs == -1);
    CHECK(p.press(31 * kMin, kBattery).act == Act::Ask);
}

void wakes()
{
    SleepPolicy p(5 * kMin, 0);
    int64_t now = toSuspend(p, 5 * kMin, 0);
    CHECK(p.resumed(now, 0, 3600, kBattery).act == Act::Wait);
    // Keys are dead for 3 s after the resume.
    CHECK(p.ignoringKeys(now + 2999) && !p.ignoringKeys(now + 3000));
    CHECK(p.press(now + 1000, kBattery).act == Act::Wait);
    // Untouched: asleep again after 1 minute, and 6 wakes in a row quit.
    for (int wake = 1; wake < 6; ++wake) {
        CHECK(p.quietWakes() == wake);
        CHECK(p.due(now + kMin - 1, 0, 0, kBattery).act == Act::Wait);
        now = toSuspend(p, now + kMin, 0);
        CHECK(p.resumed(now, 0, 60, kBattery).act == Act::Wait);
    }
    CHECK(p.quietWakes() == 6);
    CHECK(p.due(now + kMin, 0, 0, kBattery).act == Act::Quit);
    // A contact starts the count and the 5 minutes again.
    const int64_t touch = now + 10;
    auto s = p.due(now + kMin, touch, 0, kBattery);
    CHECK(s.act == Act::Wait && s.waitMs == touch + 4 * kMin - now);
    CHECK(p.quietWakes() == 0);
}

void quits()
{
    SleepPolicy a(kMin, 0);
    int64_t now = toSuspend(a, kMin, 0);
    CHECK(a.resumed(now, 0, 86400 - 121, kBattery).act == Act::Wait);
    now = toSuspend(a, now + kMin, 0);
    CHECK(a.resumed(now, 0, 86400 - 120, kBattery).act == Act::Quit);

    SleepPolicy b(kMin, 0);
    now = toSuspend(b, kMin, 0);
    CHECK(b.resumed(now, 0, 60, Power{0, 9}).act == Act::Quit);
    SleepPolicy c(kMin, 0);
    now = toSuspend(c, kMin, 0);
    CHECK(c.resumed(now, 0, 60, Power{1, 9}).act == Act::Wait);
}

void buttonWakes()
{
    // The key is read before the resume is noticed, or just after it.
    for (const int64_t offset : {-2000, -10, 0, 2999}) {
        SleepPolicy p(5 * kMin, 0);
        int64_t now = toSuspend(p, 5 * kMin, 0) + 10000;
        if (offset <= 0)
            p.powerKey(now + offset);
        CHECK(p.resumed(now, 0, 60, kBattery).act == Act::Wait);
        if (offset > 0)
            p.powerKey(now + offset);
        CHECK(p.ownerWoke() && p.quietWakes() == 0);
        // It starts no sleep, and the next one is after the full time.
        CHECK(p.press(now + 100, kBattery).act == Act::Wait);
        CHECK(p.phase() == Phase::Awake);
        const auto s = p.due(now + kMin, 0, 0, kBattery);
        CHECK(s.act == Act::Wait && s.waitMs == 4 * kMin);
        // The next wake with no key is a quiet one again.
        now = toSuspend(p, now + 5 * kMin, 0);
        p.resumed(now, 0, 60, kBattery);
        CHECK(!p.ownerWoke() && p.quietWakes() == 1);
    }
    // Keys too early, too late, or with no sleep at all count for nothing.
    SleepPolicy p(5 * kMin, 0);
    p.powerKey(1000);
    int64_t now = toSuspend(p, 5 * kMin, 0) + 10000;
    p.powerKey(now - 2001);
    p.resumed(now, 0, 60, kBattery);
    p.powerKey(now + 3000);
    CHECK(!p.ownerWoke() && p.quietWakes() == 1);
    // A button wake ends a run of quiet wakes.
    now = toSuspend(p, now + kMin, 0);
    p.powerKey(now);
    p.resumed(now, 0, 60, kBattery);
    CHECK(p.quietWakes() == 0);
}

void lateAndAborted()
{
    // A power key with no suspend 3 s later: cancelled, not a failure.
    SleepPolicy p(kMin, 0);
    const int64_t at = toSuspend(p, kMin, 0);
    p.powerKey(at + 1000);
    p.powerKey(at + 2000);  // the first one counts
    CHECK(p.suspendTick(at + 3999).act == Act::Wait);
    CHECK(p.suspendTick(at + 4000).act == Act::Cancel);
    CHECK(p.phase() == Phase::Awake && p.pending());
    CHECK(!p.lateResume(999) && p.lateResume(1000));
    CHECK(p.due(at + 5000, 0, 0, kBattery).act == Act::Wait);
    CHECK(p.due(at + 4000 + kMin, 0, 0, kBattery).act == Act::Ask);
    // It happens late after all.
    p.resumed(at + 70000, 0, 30, kBattery);
    CHECK(!p.pending() && !p.lateResume(30000) && p.phase() == Phase::Awake);
    CHECK(p.ignoringKeys(at + 70000));

    // A key near the 20 s limit still cancels rather than fails.
    SleepPolicy a(kMin, 0);
    const int64_t t = toSuspend(a, kMin, 0);
    a.powerKey(t + 19000);
    CHECK(a.suspendTick(t + 20000).act == Act::Wait);
    CHECK(a.suspendTick(t + 22000).act == Act::Cancel);
    // The next suspend replaces the pending one, with no key left over.
    const int64_t next = toSuspend(a, t + 22000 + kMin, 0);
    CHECK(!a.pending());
    CHECK(a.suspendTick(next + 3000).act == Act::Wait);
    a.failed();  // alarm or systemctl: nothing left to wait for
    CHECK(!a.pending());
}

void testMode()
{
    SleepPolicy p(5000, 30);
    CHECK(p.alarmSeconds() == 30);
    CHECK(p.due(5000, 0, 0, kCharger).act == Act::Ask);
    p.asleep(5000);
    CHECK(p.tick(6500, 0, kCharger).act == Act::Suspend);
    CHECK(p.resumed(7000, 0, 86400, kCharger).act == Act::Wait);
    // The quiet wake time is never longer than the idle time.
    CHECK(p.due(7000, 0, 0, kCharger).waitMs == 5000);
}

void key()
{
    PowerKey k;
    CHECK(!k.event(1, 1000));
    CHECK(!k.event(2, 1500));
    CHECK(k.event(0, 2000));
    CHECK(!k.event(1, 3000));
    CHECK(!k.event(0, 4001));
    CHECK(!k.event(0, 4002));  // up with no down
    k.event(1, 5000);
    k.reset();
    CHECK(!k.event(0, 5100));
}

} // namespace

int main()
{
    idle();
    guards();
    cancels();
    failures();
    wakes();
    quits();
    buttonWakes();
    lateAndAborted();
    testMode();
    key();
    printf("sleep_policy_test: ok\n");
    return 0;
}
