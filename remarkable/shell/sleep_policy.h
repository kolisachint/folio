#pragma once

// When the shell puts the tablet to sleep, and when it gives up. No Qt, no
// clock, no files: times (CLOCK_MONOTONIC, ms) and power readings are passed
// in, so the host can test it (tests/sleep_policy_test.cpp). sleeper.cpp does
// what the steps say.
//
// Awake -> Asking (SLEEP sent) -> Panel (ASLEEP 1, the rest screen settles) ->
// Suspending (alarm set, systemctl runs) -> Awake.

#include <algorithm>
#include <cstdint>

namespace folio {

struct Power {
    int online = -1;    // charger or USB: 1 or 0, -1 = read failed
    int capacity = -1;  // battery percent, -1 = read failed
};

// A short press: down, then up within a second.
class PowerKey {
public:
    bool event(int value, int64_t tMs)
    {
        if (value == 1) {
            downAt_ = tMs;
        } else if (value == 0) {
            const bool hit = downAt_ >= 0 && tMs - downAt_ <= 1000;
            downAt_ = -1;
            return hit;
        }
        return false;  // 2 = autorepeat
    }
    void reset() { downAt_ = -1; }

private:
    int64_t downAt_ = -1;
};

class SleepPolicy {
public:
    static constexpr int64_t kAnswerMs = 5000;    // wait for ASLEEP
    static constexpr int64_t kPanelMs = 1500;     // for the panel to show the rest screen
    static constexpr int64_t kResumeMs = 20000;   // suspend must have happened by then
    static constexpr int64_t kAbortMs = 3000;     // ...or by this long after a power key
    static constexpr int64_t kGapMs = 1000;       // BOOTTIME - MONOTONIC growth of a sleep
    static constexpr int64_t kQuietWakeMs = 60000;  // idle time after an untouched wake
    static constexpr int64_t kKeyDeadMs = 3000;   // keys ignored after a resume
    static constexpr int64_t kKeyBeforeMs = 2000;  // a key this long before the resume notice
    static constexpr int64_t kRetryMs = 60000;    // after a "not now"
    static constexpr int kQuietWakes = 6;
    static constexpr int kMinCapacity = 10;
    static constexpr int kAlarmSeconds = 24 * 3600;

    enum class Phase { Awake, Asking, Panel, Suspending };
    enum class Act { Wait, Ask, Suspend, Cancel, Fail, Quit };
    struct Step {
        Act act;
        int64_t waitMs;   // Wait from due(): look again then; -1 = no need
        const char *why;  // for the log, or nullptr
    };

    // idleMs > 0. testSeconds 0 = the real thing; else the alarm is that many
    // seconds ahead, external power is allowed and its wake is an ordinary one.
    SleepPolicy(int64_t idleMs, int testSeconds) : idleMs_(idleMs), test_(testSeconds) {}

    Phase phase() const { return phase_; }
    int alarmSeconds() const { return test_ > 0 ? test_ : kAlarmSeconds; }
    int quietWakes() const { return quietWakes_; }
    // The power button woke the tablet from the last sleep.
    bool ownerWoke() const { return ownerWoke_; }
    // A suspend was given up on but is still queued: it may happen late. Its
    // alarm stays set, and a gap counted from its start is its resume.
    bool pending() const { return pending_; }
    bool lateResume(int64_t gap) const { return pending_ && slept(gap); }

    // Why sleeping is not allowed now, or nullptr.
    const char *refusal(const Power &p) const
    {
        if (test_ == 0 && p.online != 0)
            return p.online == 1 ? "on external power" : "charger state unreadable";
        if (p.capacity < 0)
            return "battery unreadable";
        if (p.capacity < kMinCapacity)
            return "battery low";
        return nullptr;
    }

    // Awake: is it time? contact = the last touch or pen contact, active = the
    // last work the core reported.
    Step due(int64_t now, int64_t contact, int64_t active, const Power &p)
    {
        if (phase_ != Phase::Awake)
            return wait(-1);
        if (contact > wokeAt_)
            quietWakes_ = 0;
        const int64_t limit = quietWakes_ > 0 ? std::min(idleMs_, kQuietWakeMs) : idleMs_;
        const int64_t left = std::max({contact, active, wokeAt_}) + limit - now;
        if (left > 0)
            return wait(left);
        if (quietWakes_ >= kQuietWakes)
            return {Act::Quit, -1, "woke 6 times with no contact"};
        if (failed_)
            return wait(-1, "a sleep failed, no more automatic attempts");
        if (now < notBefore_)
            return wait(notBefore_ - now);
        if (const char *why = refusal(p)) {
            notBefore_ = now + kRetryMs;
            return wait(kRetryMs, why);
        }
        return ask(now);
    }

    // Key events are read and thrown away during a sleep and just after it: the
    // press that wakes the tablet must not send it back.
    bool ignoringKeys(int64_t now) const
    {
        return phase_ != Phase::Awake || now - wokeAt_ < kKeyDeadMs;
    }

    // Any KEY_POWER event, at its own time. One from around a wake means the
    // owner woke the tablet: a contact, so the full idle time comes next. It
    // starts no sleep (ignoringKeys). The kernel may hand it over before the
    // resume is noticed (kept for resumed()) or after (counted here).
    void powerKey(int64_t t)
    {
        if (phase_ == Phase::Suspending) {
            keyAt_ = t;
            if (abortKeyAt_ == kNever)
                abortKeyAt_ = t;
        } else if (phase_ == Phase::Awake && t >= wokeAt_ - kKeyBeforeMs &&
                   t < wokeAt_ + kKeyDeadMs) {
            ownerWoke_ = true;
            quietWakes_ = 0;
        }
    }

    Step press(int64_t now, const Power &p)
    {
        if (ignoringKeys(now))
            return wait(-1);
        if (const char *why = refusal(p))
            return wait(-1, why);
        return ask(now);
    }

    // ASLEEP 1.
    void asleep(int64_t now)
    {
        if (phase_ == Phase::Asking) {
            phase_ = Phase::Panel;
            since_ = now;
        }
    }

    // ASLEEP 0, or any other reason to try again later.
    void notNow(int64_t now)
    {
        phase_ = Phase::Awake;
        notBefore_ = now + kRetryMs;
    }

    // Asking and Panel. Cancel = send WAKE 1 (not a failure).
    Step tick(int64_t now, int64_t contact, const Power &p)
    {
        if (phase_ != Phase::Asking && phase_ != Phase::Panel)
            return wait(-1);
        const char *why = nullptr;
        if (contact > askedAt_)
            why = "touched";
        else if (phase_ == Phase::Asking && now - since_ >= kAnswerMs)
            why = "no answer from the core";
        else if (phase_ == Phase::Panel && now - since_ >= kPanelMs) {
            why = refusal(p);
            if (!why) {
                phase_ = Phase::Suspending;
                since_ = now;
                keyAt_ = abortKeyAt_ = kNever;
                pending_ = false;  // this suspend replaces an older one
                return {Act::Suspend, -1, nullptr};
            }
        }
        if (!why)
            return wait(-1);
        notNow(now);
        return {Act::Cancel, -1, why};
    }

    // Suspending: gap = how much BOOTTIME - MONOTONIC grew since the start.
    static bool slept(int64_t gap) { return gap >= kGapMs; }

    // No gap yet. A power key means the owner is there and the suspend was
    // likely aborted: Cancel (WAKE 1, not a failure) 3 s after it. With no key,
    // Fail at 20 s. Either way the queued suspend is pending().
    Step suspendTick(int64_t now)
    {
        if (phase_ != Phase::Suspending)
            return wait(-1);
        if (abortKeyAt_ != kNever) {
            if (now - abortKeyAt_ < kAbortMs)
                return wait(-1);
            notNow(now);
            pending_ = true;
            return {Act::Cancel, -1, "power button, and no suspend"};
        }
        if (now - since_ < kResumeMs)
            return wait(-1);
        failed();
        pending_ = true;
        return {Act::Fail, -1, "no suspend within 20 s"};
    }

    // The alarm or the suspend did not work.
    void failed()
    {
        phase_ = Phase::Awake;
        failed_ = true;
        pending_ = false;
    }

    // The tablet slept and is back. Quit = give the tablet to the stock UI.
    Step resumed(int64_t now, int64_t contact, int64_t sleptSeconds, const Power &p)
    {
        if (contact > wokeAt_)
            quietWakes_ = 0;
        ownerWoke_ = keyAt_ >= now - kKeyBeforeMs;
        keyAt_ = kNever;
        pending_ = false;
        quietWakes_ = ownerWoke_ ? 0 : quietWakes_ + 1;
        wokeAt_ = now;
        phase_ = Phase::Awake;
        notBefore_ = 0;
        if (test_ == 0 && sleptSeconds >= kAlarmSeconds - 120)
            return {Act::Quit, -1, "woken by the 24 h alarm"};
        if (p.capacity >= 0 && p.capacity < kMinCapacity && p.online != 1)
            return {Act::Quit, -1, "battery low"};
        return wait(-1);
    }

private:
    static constexpr int64_t kNever = INT64_MIN / 2;

    static Step wait(int64_t ms, const char *why = nullptr) { return {Act::Wait, ms, why}; }

    Step ask(int64_t now)
    {
        phase_ = Phase::Asking;
        askedAt_ = since_ = now;
        return {Act::Ask, -1, nullptr};
    }

    int64_t idleMs_;
    int test_;
    Phase phase_ = Phase::Awake;
    int64_t askedAt_ = 0;
    int64_t since_ = 0;  // start of the current phase
    int64_t notBefore_ = 0;
    int64_t wokeAt_ = kNever;  // last resume
    int64_t keyAt_ = kNever;   // last power key event during the suspend
    int64_t abortKeyAt_ = kNever;  // first power key event during the suspend
    bool ownerWoke_ = false;
    bool pending_ = false;
    int quietWakes_ = 0;              // wakes in a row with no contact
    bool failed_ = false;
};

} // namespace folio
