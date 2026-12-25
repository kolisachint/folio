#pragma once

// Palm rejection, as decisions only: which touches the shell forwards
// while the pen is writing, and which it swallows. No Qt here, so the
// host can test it (tests/palm_test.cpp) and the Mac replay tool can run
// a pair of recordings (pen + touch) through the same code
// (tests/pen_replay.cpp, remarkable/scripts/pen-tune.py).
//
// The owner's rule: zoom only when the pen is away. While he writes
// with his hand resting on the glass, two palm contacts look like a
// pinch and the page zooms, blinking, over the writing.
//
// - Inside an INK area (where the pen can write), a touch that begins
//   while the pen is in range, or within palm_ms after it was last in
//   range, is ignored for its whole life, even when the time runs out
//   while it still lies there. The decision is latched at the down, in
//   both directions: a touch let through stays let through however
//   soon the pen returns (the pen's arrival then cancels it, below).
// - Outside the INK areas (bars, buttons, sheets) touches work as
//   before, with pen_quiet_ms: no new touch down while the pen is in
//   range or within pen_quiet_ms after it left. The bars and buttons
//   always work. Some buttons float INSIDE an INK area (Undo and
//   Writing tools after writing outside Write mode; Show question and
//   the page map in Write mode): the core names those rectangles
//   (setTouchAreas) and a touch beginning there is judged as outside
//   -- pen_quiet_ms, no size rule, and grown() never takes it back --
//   while a palm resting on the button still does nothing while the
//   pen is in range. The pen itself keeps tapping them (PEN is
//   decided elsewhere).
// - Contact size, inside the INK areas only: a contact whose major
//   diameter is larger than palm_size (0 = off) is a palm, and any
//   second contact beside a live one is ignored too. What the shell
//   can know about size comes from Qt's evdev touch handler, which
//   passes ABS_MT_TOUCH_MAJOR on as a square ellipse (QEventPoint::
//   ellipseDiameters, scaled to screen pixels) and ABS_MT_PRESSURE /
//   ABS_MT_PRESSURE normalised to 0..1 as pressure; it drops
//   ABS_MT_TOUCH_MINOR, ABS_MT_ORIENTATION and ABS_MT_TOOL_TYPE, and
//   reports an 8x8 ellipse when the device sends no major at all. The
//   major diameter alone is what a palm rule needs; pressure is
//   carried for logging and replay, not used for a verdict. Measured
//   with the owner's hand: a fingertip is 8 to 44, a palm grows to 52 to
//   79, and starts as small as a fingertip (grown()).
// - Qt TouchBegin is supposed to mean the glass was empty, so
//   anything still held is stale (a lost release) - but that is not
//   confirmed for Qt Quick, so onTouchBegin() is safe either way: it
//   drops only held contacts whose ids are absent from this event or
//   present as a new Pressed contact (a reused slot), cancels the
//   accepted ones among them and drops the rest. A contact listed in
//   the event in any other state (a second finger joining) is kept
//   untouched, so a TouchBegin can never cancel a live first finger.
//   A lost palm release must not ignore every later touch for ever
//   (largeAlive()).
// - When the pen comes into range, touches in progress are cancelled
//   (as before): cancelAll hands back the accepted ones for the caller
//   to cancel with the core, and they stay rejected until they lift,
//   so a palm that landed just before the pen cannot slip back in.
//
// Nothing here waits: the verdict is made at the down, so fingertips
// when the pen has not been used are never delayed. Times are the
// caller's monotonic milliseconds.

#include "ink.h"

#include <algorithm>
#include <cstdint>
#include <map>
#include <vector>

namespace folio {

struct PalmConfig {
    int64_t palmMs = 2000;   // pen near this long after range: no INK touch downs
    int palmSizePx = 48;     // major diameter over this (page px) is a palm; 0 = off
                             // (owner's hand: fingertips 8 to 44, palm 52 to 79)
    int64_t penQuietMs = 500; // outside the INK areas: the old pen_quiet_ms rule
};

struct TouchContact {
    int id = 0;
    int x = 0, y = 0;          // page pixels
    double majorPx = 0;        // ellipseDiameters, scaled to page pixels
    double minorPx = 0;
    double pressure = 0;       // QEventPoint::pressure, 0..1 (logging only)
    bool hasSize = false;      // the device reported a size
    double major() const { return std::max(majorPx, minorPx); }
};

enum class PalmAction { None, Down, Move, Up };

enum class PalmVerdict {
    Accepted,
    RejectedPenNear,     // pen in range, or too soon after it
    RejectedSize,        // larger than palm_size
    RejectedBesideLarge, // a second contact beside a larger one
    RejectedCancelled,   // was accepted, then the pen arrived
};

struct PalmDecision {
    PalmAction action = PalmAction::None;
    PalmVerdict verdict = PalmVerdict::Accepted;
    bool send = false; // action != None
};

class PalmFilter {
public:
    void configure(const PalmConfig &cfg) { cfg_ = cfg; }
    const PalmConfig &config() const { return cfg_; }

    // The areas where the pen can write (the INK areas, ink.h). A touch
    // is judged by where it begins, and latched.
    void setInkAreas(const std::vector<Box> &areas) { areas_ = areas; }
    // Buttons floating inside an INK area (the core's touch areas): a
    // touch beginning there counts as outside the INK areas.
    void setTouchAreas(const std::vector<Box> &areas) { touchAreas_ = areas; }
    bool inTouchArea(int x, int y) const
    {
        for (const Box &b : touchAreas_)
            if (b.has({x, y}))
                return true;
        return false;
    }
    bool inInk(int x, int y) const
    {
        if (inTouchArea(x, y))
            return false;
        for (const Box &b : areas_)
            if (b.has({x, y}))
                return true;
        return false;
    }

    // The pen's range state, per sample: hover counts as near, as the
    // palm rule has always used inRange, never just contact.
    void onPenNear(bool inRange, int64_t nowMs)
    {
        penInRange_ = inRange;
        if (inRange) {
            lastNearMs_ = nowMs;
            haveNear_ = true;
        }
    }
    bool penNear() const { return penInRange_; }

    PalmDecision onDown(const TouchContact &c, int64_t nowMs)
    {
        const auto held = contacts_.find(c.id);
        if (held != contacts_.end()) {
            held->second.contact = c;
            return {PalmAction::None, held->second.verdict, false};
        }
        PalmVerdict v = PalmVerdict::Accepted;
        if (inInk(c.x, c.y)) {
            if (cfg_.palmSizePx > 0 && c.hasSize && c.major() > double(cfg_.palmSizePx))
                v = PalmVerdict::RejectedSize;
            else if (largeAlive())
                v = PalmVerdict::RejectedBesideLarge;
            else if (penInRange_ || nearWithin(nowMs, cfg_.palmMs))
                v = PalmVerdict::RejectedPenNear;
        } else if (penInRange_ || nearWithin(nowMs, cfg_.penQuietMs)) {
            v = PalmVerdict::RejectedPenNear;
        }
        contacts_.emplace(c.id, Held{c, v, inInk(c.x, c.y)});
        if (v != PalmVerdict::Accepted)
            return {PalmAction::None, v, false};
        return {PalmAction::Down, v, true};
    }

    PalmDecision onMove(const TouchContact &c)
    {
        const auto held = contacts_.find(c.id);
        if (held == contacts_.end())
            return {PalmAction::None, PalmVerdict::RejectedCancelled, false};
        held->second.contact = c;
        if (held->second.verdict != PalmVerdict::Accepted)
            return {PalmAction::None, held->second.verdict, false};
        return {PalmAction::Move, PalmVerdict::Accepted, true};
    }

    // A palm comes down small, like a fingertip, and grows while it settles.
    // Call with every move, before onMove(): once an accepted touch of an INK
    // area is larger than palm_size, it and every other accepted touch there
    // are handed back for the caller to cancel, and stay rejected.
    std::vector<TouchContact> grown(const TouchContact &c)
    {
        std::vector<TouchContact> out;
        const auto held = contacts_.find(c.id);
        if (held == contacts_.end() || !held->second.ink || cfg_.palmSizePx <= 0 ||
            !c.hasSize || c.major() <= double(cfg_.palmSizePx) ||
            held->second.verdict == PalmVerdict::RejectedSize)
            return out;
        const bool was = held->second.verdict == PalmVerdict::Accepted;
        held->second.verdict = PalmVerdict::RejectedSize;
        if (was)
            out.push_back(held->second.contact);
        for (auto &kv : contacts_) {
            if (kv.second.ink && kv.second.verdict == PalmVerdict::Accepted) {
                kv.second.verdict = PalmVerdict::RejectedBesideLarge;
                out.push_back(kv.second.contact);
            }
        }
        return out;
    }

    PalmDecision onUp(int id)
    {
        const auto held = contacts_.find(id);
        if (held == contacts_.end())
            return {PalmAction::None, PalmVerdict::RejectedCancelled, false};
        const PalmVerdict v = held->second.verdict;
        contacts_.erase(held);
        if (v != PalmVerdict::Accepted)
            return {PalmAction::None, v, false};
        return {PalmAction::Up, v, true};
    }

    // The pen arrived: every accepted touch is cancelled. They stay
    // tracked (rejected) until they lift, so their moves never reach
    // the core either. Rejected palms are untouched.
    std::vector<TouchContact> cancelAll()
    {
        std::vector<TouchContact> out;
        for (auto &kv : contacts_) {
            if (kv.second.verdict == PalmVerdict::Accepted) {
                kv.second.verdict = PalmVerdict::RejectedCancelled;
                out.push_back(kv.second.contact);
            }
        }
        return out;
    }

    // Qt said TouchCancel: every contact is gone at once, accepted or
    // not, and no release follows for any of them.
    void dropAll() { contacts_.clear(); }

    // Qt reported TouchBegin with these point ids on the glass and
    // these in state Pressed (new contacts). Drop held contacts that
    // are absent from the event (stale: their release was lost - left
    // held, a lost palm release makes largeAlive() true for ever) or
    // that the event presses anew (a reused slot). Accepted dropped
    // contacts are handed back for the caller to cancel. A held
    // contact the event lists in a non-Pressed state is a live touch
    // (e.g. a first finger when a second joins): keep it as it is.
    std::vector<TouchContact> onTouchBegin(const std::vector<int> &presentIds,
                                           const std::vector<int> &pressedIds)
    {
        const auto listed = [](const std::vector<int> &v, int id) {
            return std::find(v.begin(), v.end(), id) != v.end();
        };
        std::vector<TouchContact> out;
        for (auto it = contacts_.begin(); it != contacts_.end();) {
            const int id = it->first;
            const bool keep = listed(presentIds, id) && !listed(pressedIds, id);
            if (keep) {
                ++it;
                continue;
            }
            if (it->second.verdict == PalmVerdict::Accepted)
                out.push_back(it->second.contact);
            it = contacts_.erase(it);
        }
        return out;
    }

    bool tracked(int id) const { return contacts_.count(id) != 0; }
    bool accepted(int id) const
    {
        const auto held = contacts_.find(id);
        return held != contacts_.end() && held->second.verdict == PalmVerdict::Accepted;
    }
    // For tests and logging.
    PalmVerdict verdict(int id) const
    {
        const auto held = contacts_.find(id);
        return held == contacts_.end() ? PalmVerdict::RejectedCancelled : held->second.verdict;
    }

private:
    struct Held {
        TouchContact contact;
        PalmVerdict verdict;
        bool ink = false;  // began in an INK area, not on a floating button
    };

    bool nearWithin(int64_t nowMs, int64_t windowMs) const
    {
        return haveNear_ && nowMs - lastNearMs_ < windowMs;
    }
    bool largeAlive() const
    {
        for (const auto &kv : contacts_)
            if (kv.second.verdict == PalmVerdict::RejectedSize)
                return true;
        return false;
    }

    PalmConfig cfg_;
    std::vector<Box> areas_;
    std::vector<Box> touchAreas_;
    std::map<int, Held> contacts_;
    bool penInRange_ = false;
    bool haveNear_ = false;
    int64_t lastNearMs_ = 0;
};

} // namespace folio
