#pragma once

// Pen contact decision: which samples are real contact (down/move/up), as
// opposed to hovering. No Qt here, so the host can test it (tests/
// contact_test.cpp) and the Mac replay tool can run the very same code over a
// recording (tests/pen_replay.cpp, driven by remarkable/scripts/pen-tune.py).
//
// Two modes (pen_config.h, key `contact`):
//
// - rise (default): the owner's pen always reports BTN_TOUCH=1 and a pressure
//   of about 3300-3900 in the air, so absolute pressure and height do not say
//   whether it touches (FACTS.md, "The owner's pen"). What changes on contact
//   is the pressure *relative to a slowly tracked baseline*: it jumps 100-450
//   above the hovering level and falls back on lifting. The baseline falls
//   fast to a lower value and rises slowly to a higher one, and only while not
//   in contact, so it follows the hover level (which drifts with height and
//   warms up) but not a stroke. Down when the excess over the baseline
//   reaches `rise` (or the pressure saturates, see below), up when it falls
//   under `fall`. See tests/pen_replay.cpp for the measured figures.
// - height: the old rule (pressure and ABS_DISTANCE thresholds). Kept so a
//   healthy pen, or a regression, can fall back to it from pen.conf.
//
// Rise-mode details, each aimed at a measured failure:
// - Pressure is median-of-3 filtered: one-sample spikes never reach the
//   detector, at a cost of about one sample (2 ms (verify)).
// - A hit must appear on `confirmSamples` consecutive samples before Down is
//   emitted, unless the filtered pressure is at/above `saturatedPressure`:
//   a firm stroke saturates at 4095 at once, and that is never hover on this
//   pen (hover stayed under 4000 in the recording). Saturation also covers a
//   pen that lands before any baseline exists: with no baseline there is no
//   excess to measure, so only saturation can declare that first touch. A
//   light touch arriving with no baseline is missed until the pressure
//   changes or the pen lifts and lands again (documented limit).
// - A gap of under `bridgeMs` below the fall threshold does not end the
//   stroke: brief dropouts in firm writing (distance and pressure both wobble)
//   stay one stroke. The up is emitted late, at the end of the gap, and the
//   gap samples themselves are sent nowhere. A real lift shorter than the
//   bridge therefore merges the two strokes into one (the next down is a
//   move, and ink joins the two ends with a straight segment); a quick tap
//   still ends, just with its up sent bridgeMs late. Leaving range always
//   ends the stroke at once, bridge or not.
// - When Down is emitted, the samples since the excess first rose above a
//   quarter of `rise` are handed back as backfill, so the stroke starts at
//   its true beginning, not at the threshold crossing. The core still gets
//   the samples' own timestamps.
// - Early down at `earlyRise` (80) under two gates instead of waiting for
//   the full `rise` (130), measured on both recordings (pen_replay):
//   (a) within `earlyAfterUpMs` (250) of the last up, at distance
//   <= `earlyDist` (8), and only once the excess since that up has dipped
//   under half of `earlyRise` - a genuine new rise, not the hover level
//   the pen warmed to during the last stroke bouncing back over the line
//   (the faulty-pen test's lift sits at +52 and must not redraw);
//   (b) at distance <= `nearDist` (2) held for `nearMs` (10) - the pen has
//   been on the glass while the pressure builds. Every wider gate tried
//   (a bare lower threshold, slope, turn from the pressure trough, looser
//   distance gates) bought its milliseconds with ink drawn in the air in
//   the hovering stretch of pen-114410 (73-100 s: 0.12 s there now), which
//   costs the owner more than the delay. The gates above keep that stretch
//   at 0.13 s / 3 strokes and leave firm-sample misses unchanged. The
//   median delay the replay tool reports falls 11->9 ms and p90 37->30 ms
//   on pen-114410, 13->12 ms and 32->28 ms on pen-124218. (The replay
//   delay is measured from the last dip in the noisy rise, so it understates
//   the whole rise; the early down still fire at the same excess crossing
//   either way.) `earlyRise` 0, or >= `rise`, turns both gates off.
// - Glass hold (`glassHold`, 30; 0 = off):
//   on the glass, a dip under the normal fall line neither ends the stroke
//   nor is drawn yet; the samples are buffered and handed back in
//   `ContactEvent::replay` on recovery, so a light mid-stroke dip (most
//   cuts in pen-132136: 87 -> 30 with the hold, at distance 0-3, excess
//   still 25-110) keeps its true path, while the decay at a real lift is
//   dropped with the up and draws no tail (tails >6 px: 266 for the plain
//   glass_fall=30, 109 for the hold, 80 with neither, on pen-132136).
//   Without the shell consuming `replay` the same hold joins straight
//   chords across dips (126 joins >6 px) - better than cuts, worse paths.
//   A hold lasts at most `glassHoldMs` (300), so a pen resting on the
//   glass cannot hold a stroke open. Two refinements, from the failure
//   where a firm start (fall line ~99) went light at +85 for 400 ms and
//   every sample was held then dropped - light writing lost whole:
//   (a) at/above the near-gate line (`nearRise`, else `earlyRise`) at
//   distance <= `nearDist` the sample is a normal Move, held samples
//   replay first - only below that line is anything held; (b) a hold
//   that ran over 60 ms is real writing: at the cap a moved hold is
//   flushed as replay instead of cutting, and at an up a long hold is
//   replayed trimmed (its last 40 ms, the lift decay, stays undrawn,
//   so no tail comes back). Short holds still drop whole at an up.
// - Saturation alone (`satDist`, default 14) needs the pen near the glass:
//   in pen-132136's first seconds and after long pauses the hovering
//   pressure itself reaches 4000-4095 at distance 16, and the old rule
//   drew dots there (no rise at all: peak excess -38..+50). At 14 those
//   strokes shrink or vanish and firm-sample misses do not change on any
//   recording; at 12 they explode on pen-125505, whose baseline creeps up
//   to ~4030 for tens of seconds (hover pressure ~4095 sustained, baseline
//   rising at tau 400 between strokes) so writing there lives off
//   saturation alone. That creep is also why no baseline-tau change is
//   taken: faster rise/fall taus all cost down delay on some recording.
// - `nearRise` (0 = `earlyRise`): gate (b) at its own threshold. A pen
//   resting on the glass after a pause sits at +80..100 for seconds
//   (pen-132136 t=518-520 s: isolated dabs peaking at +88..96, ~1 s from
//   any writing); near_rise 100 removes those at a cost of 1-3 ms on the
//   replay delay p90, so it stays a pen.conf choice, not the default.
// - Leaving range, or a distance past `resetDistance`, ends any stroke at
//   once and drops the baseline: the next approach starts a fresh one.
// - SYN_DROPPED (resync sample): any stroke ends, the baseline and the filter
//   are dropped, and the re-read state is judged afresh from the next sample.
// - The rubber end goes through the same decision as the pen end; the core
//   decides from the tool what the stroke means. Palm rejection uses
//   inRange, not contact, and is not affected by any of this.
//
// Sample times: the detector keeps its own clock, advancing by the sample
// timestamp delta, or by a nominal 2 ms when timestamps repeat or go
// backwards (a whole batch can share one millisecond; the host test driver
// sends 0). Baseline, confirm and bridge timing all use that clock.

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <deque>
#include <utility>
#include <vector>

namespace folio {

struct PenSample {
    bool inRange = false;  // tool (pen or rubber) near the glass
    bool touch = false;    // BTN_TOUCH
    bool rubber = false;   // the rubber end, not the pen end
    bool resync = false;   // first sample after SYN_DROPPED: state was re-read
    int x = 0, y = 0;      // page pixels (raw units are fine for replay)
    double xf = 0, yf = 0; // the same place, sub-pixel (page px when the
                           // caller has them; carried untouched through
                           // backfill/replay so equal-time samples keep
                           // their own places)
    int pressure = 0;      // ABS_PRESSURE, raw (0..4095)
    int distance = 0;      // ABS_DISTANCE, raw (0..255)
    int tiltX = 0, tiltY = 0;  // ABS_TILT_X/Y, raw (verify)
    int64_t tMs = 0;       // kernel event time, CLOCK_MONOTONIC, ms
};

enum class ContactMode { Rise, Height };

struct ContactConfig {
    ContactMode mode = ContactMode::Rise;
    // Rise mode.
    int rise = 130;              // excess over baseline that means contact
    int fall = 60;               // excess under which contact ends (< rise)
    int peakFallPct = 25;        // ...or under this percent of the stroke's peak
                                 // excess, whichever is higher (0 = off)
    int glassFall = 0;           // excess under which contact ends while the pen is on the
                                 // glass (0 = off: the two rules above, at any height)
    int glassDist = 3;           // ABS_DISTANCE at or under this is on the glass
    int glassHold = 30;          // on the glass, samples with excess under the normal
                                 // fall line but at/above this are held (alive, not
                                 // drawn) instead of ending the stroke: a light dip
                                 // mid-stroke is replayed on recovery, the decay at
                                 // a real lift is never drawn (0 = off; try 30 once
                                 // the shell consumes ContactEvent::replay)
    int glassHoldMs = 300;       // a hold lasts at most this long, then the normal
                                 // rules take over (pen resting on the glass)
    int saturated = 4000;        // filtered pressure that alone means contact
    int satDist = 14;            // ... but only at distance <= this (16 = off, the
                                 // old rule; the pen in the air can reach 4000+)
    int distDown = 16;           // down needs distance <= this
    int distUp = 24;             // contact holds while distance <= this
    int resetDistance = 45;      // past this, the baseline is dropped
    int heightCorr = 0;          // added to the pressure per unit of distance
    int baselineFallMs = 8;      // baseline time constant falling to a lower value
    int baselineRiseMs = 400;    // ... rising to a higher one (not in contact)
    int backfillMs = 20;         // a stroke starts at most this long before its down
    int bridgeMs = 15;           // gaps under this do not end a stroke
    int confirmSamples = 1;      // consecutive hits before Down (saturation skips);
                                 // 1: the median-of-3 already needs 2 of 3 raw high
    int earlyRise = 80;          // excess that means contact under the gates below
                                 // (0, or >= rise, turns the gates off)
    int earlyAfterUpMs = 250;    // gate (a): within this long after the last up
    int earlyDist = 8;           // gate (a): ... and at distance <= this
    int nearDist = 2;            // gate (b): distance <= this ...
    int nearMs = 10;             // gate (b): ... held this long means on the glass
    int nearRise = 0;            // gate (b) excess (0 = earlyRise; a pen resting on
                                 // the glass after a pause can sit at +80..100)
    bool median = true;          // median-of-3 pressure filter
    bool requireTouch = true;    // BTN_TOUCH must be set (healthy pens need it;
                                 // the owner's pen always sets it)
    // Height mode (the old rule).
    int heightPenDown = 200;
    int heightPenUp = 100;
    int heightDistDown = 12;
    int heightDistUp = 20;
};

struct ContactEvent {
    enum Type { None, Down, Move, Up };
    Type type = None;
    int64_t seq = -1;       // sequence number of the sample fed now
    int64_t firstSeq = -1;  // Down only: seq of backfill[0]
    // Down only: the samples the stroke starts with, oldest first, ending with
    // the sample fed now. Empty for other events.
    std::vector<PenSample> backfill;
    // Move (recovery / cap flush) and Up (long hold, trimmed): glass-
    // hold samples before this one, oldest first, to be drawn/sent (in
    // order) before the sample fed now (or before the up), so a
    // recovered dip keeps its true path instead of a straight chord.
    // Empty unless a hold just ended. A short hold that ends in an up
    // is dropped whole, which is the point: the lift-off decay draws
    // no tail; a long hold's replay is trimmed of its last 40 ms.
    std::vector<PenSample> replay;
};

class ContactDetector {
public:
    void configure(const ContactConfig &cfg)
    {
        const bool modeChanged = cfg.mode != cfg_.mode;
        cfg_ = cfg;
        if (modeChanged)
            resetState();
    }
    const ContactConfig &config() const { return cfg_; }
    bool contact() const { return contact_; }
    // For tests and logging.
    bool baselineValid() const { return baselineValid_; }
    double baseline() const { return baseline_; }
    int filteredPressure() const { return filtered_; }

    ContactEvent feed(const PenSample &s)
    {
        ContactEvent ev;
        ev.seq = seq_++;
        pushRecent(ev.seq, s);
        // The internal clock: timestamp deltas, nominal 2 ms when repeated.
        int64_t dt = 0;
        if (haveT_) {
            dt = s.tMs > lastRawT_ ? s.tMs - lastRawT_ : int64_t{2};
            if (dt > 60000)
                dt = 60000;
        }
        haveT_ = true;
        lastRawT_ = s.tMs;
        now_ += dt;

        if (s.resync) {
            const bool was = contact_;
            auto rep = trimmedHeldReplay();
            resetState();
            if (was) {
                ev.type = ContactEvent::Up;
                ev.replay = rep;
                noteUp();
            }
            return ev;
        }
        if (cfg_.mode == ContactMode::Height)
            return feedHeight(s, ev);

        // Median-of-3 over the raw pressure (the latest sample until 3 seen).
        if (cfg_.median) {
            filt_[filterN_ % 3] = s.pressure;
            ++filterN_;
            if (filterN_ >= 3) {
                int v[3] = {filt_[0], filt_[1], filt_[2]};
                std::sort(v, v + 3);
                filtered_ = v[1];
            } else {
                filtered_ = s.pressure;
            }
        } else {
            filtered_ = s.pressure;
        }

        if (!s.inRange) {
            baselineValid_ = false;
            candCount_ = 0;
            gapSince_ = -1;
            recent_.clear();
            lowDistSince_ = -1;
            // A fresh approach starts a fresh backfill window.
            lowSeq_ = seq_ - 1;
            if (contact_) {
                contact_ = false;
                ev.type = ContactEvent::Up;
                ev.replay = trimmedHeldReplay();
                noteUp();
            }
            return ev;
        }
        if (s.distance > cfg_.resetDistance) {
            baselineValid_ = false;
            candCount_ = 0;
            gapSince_ = -1;
            recent_.clear();
            lowDistSince_ = -1;
            lowSeq_ = seq_ - 1;
            if (contact_) {
                contact_ = false;
                ev.type = ContactEvent::Up;
                ev.replay = trimmedHeldReplay();
                noteUp();
            }
            return ev;
        }
        // Gate (b) clock: how long the pen has sat at the glass. Runs in
        // contact too, so a lift out of a stroke starts with it already held.
        if (s.distance <= cfg_.nearDist) {
            if (lowDistSince_ < 0)
                lowDistSince_ = now_;
        } else {
            lowDistSince_ = -1;
        }

        const double v = double(filtered_) + double(cfg_.heightCorr) * double(s.distance);
        if (!baselineValid_) {
            baseline_ = v;
            baselineValid_ = true;
        } else if (v < baseline_) {
            // Falls fast, in contact or not: a lift re-seeds the baseline at once.
            baseline_ += (v - baseline_) * std::min(1.0, double(dt) / double(cfg_.baselineFallMs));
        } else if (!contact_) {
            // Rises slowly, and not while in contact: it must not chase a stroke.
            baseline_ += (v - baseline_) * std::min(1.0, double(dt) / double(cfg_.baselineRiseMs));
        }
        const double excess = v - baseline_;
        if (!contact_ && haveUp_ && excess < minExcessSinceUp_)
            minExcessSinceUp_ = excess;
        const bool touchOk = !cfg_.requireTouch || s.touch;
        const bool sat = filtered_ >= cfg_.saturated;

        if (!contact_) {
            // Last sample still near the baseline: the stroke starts after it.
            if (excess < double(cfg_.rise) / 4.0)
                lowSeq_ = ev.seq;
            const int nearRise = cfg_.nearRise > 0 ? cfg_.nearRise : cfg_.earlyRise;
            const bool early = cfg_.earlyRise > 0 && cfg_.earlyRise < cfg_.rise &&
                               touchOk &&
                               ((excess >= cfg_.earlyRise && s.distance <= cfg_.earlyDist &&
                                 haveUp_ && now_ - lastUpNow_ <= cfg_.earlyAfterUpMs &&
                                 minExcessSinceUp_ < double(cfg_.earlyRise) / 2.0) ||
                                (excess >= nearRise && s.distance <= cfg_.nearDist &&
                                 lowDistSince_ >= 0 && now_ - lowDistSince_ >= cfg_.nearMs));
            const bool satHit = sat && s.distance <= cfg_.satDist;
            const bool hit = touchOk && s.distance <= cfg_.distDown &&
                             (excess >= cfg_.rise || satHit || early);
            if (!hit) {
                candCount_ = 0;
                return ev;
            }
            if (satHit || ++candCount_ >= cfg_.confirmSamples) {
                contact_ = true;
                peak_ = excess;
                gapSince_ = -1;
                holdSince_ = -1;
                held_.clear();
                heldAt_.clear();
                candCount_ = 0;
                ev.type = ContactEvent::Down;
                // If no baseline existed when this approach began (the pen
                // landed already touching), lowSeq_ sits on the current
                // sample and the backfill is just it: there is no rise yet.
                collectBackfill(ev);
                return ev;
            }
            return ev;
        }

        // In contact. The baseline cannot rise in contact, so a hover level
        // that warmed up during the stroke would sit above `fall` after a
        // lift; falling under a share of the stroke's own peak ends it too.
        if (excess > peak_)
            peak_ = excess;
        const double normalFall =
            std::max(double(cfg_.fall), peak_ * double(cfg_.peakFallPct) / 100.0);
        // Glass hold: on the glass (distance <= glassDist) a light hand is
        // still writing even when the excess dips under the normal fall
        // line, so those samples neither end the stroke nor are drawn
        // (like a bridged gap): if the pressure recovers the next move
        // joins straight across the dip; if it was a real lift, the decay
        // was never drawn, so no tail. At most glassHoldMs, so a pen
        // resting on the glass cannot hold a stroke open for ever.
        if (cfg_.glassHold > 0 && touchOk && s.distance <= cfg_.glassDist &&
            excess >= cfg_.glassHold && !sat) {
            // At or above the near-gate line on the glass the hand is
            // writing, not dipping: draw it as a normal Move (held
            // samples replay first). Holding everything under the
            // stroke's own fall line lost a whole light stretch
            // (a firm start, then +85 for 400 ms: all held, then all
            // dropped at the cap or the lift).
            const int nearGate = cfg_.nearRise > 0 ? cfg_.nearRise : cfg_.earlyRise;
            const bool nearMove = nearGate > 0 && excess >= nearGate &&
                                  s.distance <= cfg_.nearDist;
            if (excess >= normalFall || nearMove) {
                holdSince_ = -1;
                gapSince_ = -1;
                ev.type = ContactEvent::Move;
                ev.replay = held_;
                held_.clear();
                heldAt_.clear();
                return ev;
            }
            if (holdSince_ < 0)
                holdSince_ = now_;
            if (now_ - holdSince_ <= cfg_.glassHoldMs) {
                gapSince_ = -1;
                held_.push_back(s);
                heldAt_.push_back(now_);
                return ev;  // held: alive, nothing drawn yet
            }
            // Cap spent, pen still on the glass at/above glassHold: if
            // the held stretch actually moved, it was light writing,
            // not a rest - draw it (replay on this Move) instead of
            // cutting the stroke. A resting pen (held places equal)
            // falls through and ends as before.
            if (heldPathPx() > 12) {
                holdSince_ = -1;
                gapSince_ = -1;
                ev.type = ContactEvent::Move;
                ev.replay = held_;
                held_.clear();
                heldAt_.clear();
                return ev;
            }
            // Cap spent: fall through to the normal rules. holdSince_ stays
            // in the past (recovery above resets it), so the cap does not
            // re-arm on the next sample.
        }
        // On the glass a hand that presses less is still writing; a lift
        // shows in the height within a few samples. So near the glass only
        // `glassFall` ends a stroke, above it the stricter rule does.
        const bool onGlass = cfg_.glassFall > 0 && s.distance <= cfg_.glassDist;
        const double fallNow =
            onGlass ? double(std::min(cfg_.glassFall, cfg_.fall)) : normalFall;
        const bool ok = touchOk && s.distance <= cfg_.distUp && (excess >= fallNow || sat);
        if (ok) {
            // Recovery by saturation (sat skips the hold block above)
            // replays the held samples too, and must reset the hold
            // clock: otherwise a later dip finds its glassHoldMs
            // already spent on a hold that already ended.
            if (sat || excess >= normalFall)
                holdSince_ = -1;
            gapSince_ = -1;
            ev.type = ContactEvent::Move;
            if (!held_.empty()) {
                ev.replay = held_;
                held_.clear();
                heldAt_.clear();
            }
            return ev;
        }
        if (gapSince_ < 0)
            gapSince_ = now_;
        if (now_ - gapSince_ >= cfg_.bridgeMs) {
            contact_ = false;
            gapSince_ = -1;
            candCount_ = 0;
            lowSeq_ = ev.seq;
            ev.type = ContactEvent::Up;
            // A long hold that moved was real writing; replay it
            // trimmed (see trimmedHeldReplay) instead of dropping it
            // all at the lift. Short holds (the usual lift decay)
            // still drop whole, so no tail.
            ev.replay = trimmedHeldReplay();
            noteUp();
        }
        // Otherwise: inside a bridged gap. Nothing is sent for these samples.
        return ev;
    }

private:
    // Fills ev.backfill/ev.firstSeq for a Down: the samples since the excess
    // last sat under a quarter of `rise`, at most 64 of them.
    void collectBackfill(ContactEvent &ev)
    {
        ev.backfill.clear();
        int64_t first = ev.seq;
        int64_t windowStart = std::max(lowSeq_ + 1, ev.seq - 63);
        // The pressure falls all the way down to the glass and rises from the
        // touch on: what lies before its lowest point is the way through the
        // air, and drawn it is a hook at the start of the letter (measured:
        // up to 31 px). So the stroke starts at that lowest point, near the
        // glass, and not longer ago than backfillMs.
        int low = 0;
        bool haveLow = false;
        for (const auto &pr : recent_) {
            if (pr.first < windowStart || recent_.back().second.tMs - pr.second.tMs > cfg_.backfillMs ||
                pr.second.distance > cfg_.distDown)
                continue;
            if (!haveLow || pr.second.pressure <= low) {
                haveLow = true;
                low = pr.second.pressure;
                first = pr.first;
            }
        }
        windowStart = haveLow ? first : ev.seq;
        first = ev.seq;
        for (const auto &pr : recent_) {
            if (pr.first < windowStart)
                continue;
            if (ev.backfill.empty())
                first = pr.first;
            ev.backfill.push_back(pr.second);
            if (ev.backfill.size() >= 64)
                break;
        }
        if (ev.backfill.empty()) {
            ev.backfill.push_back(recent_.back().second);
            first = ev.seq;
        }
        ev.firstSeq = first;
    }

    ContactEvent feedHeight(const PenSample &s, ContactEvent &ev)
    {
        if (!s.inRange) {
            if (contact_) {
                contact_ = false;
                ev.type = ContactEvent::Up;
            }
            return ev;
        }
        const int needP = contact_ ? cfg_.heightPenUp : cfg_.heightPenDown;
        const int needD = contact_ ? cfg_.heightDistUp : cfg_.heightDistDown;
        if (s.touch && s.pressure >= needP && s.distance <= needD) {
            if (!contact_) {
                contact_ = true;
                ev.type = ContactEvent::Down;
                ev.firstSeq = ev.seq;
                ev.backfill = {s};
            } else {
                ev.type = ContactEvent::Move;
            }
        } else if (contact_) {
            contact_ = false;
            ev.type = ContactEvent::Up;
        }
        return ev;
    }

    void pushRecent(int64_t seq, const PenSample &s)
    {
        recent_.push_back({seq, s});
        while (recent_.size() > 256)
            recent_.pop_front();
    }

    void resetState()
    {
        contact_ = false;
        baselineValid_ = false;
        baseline_ = 0;
        filtered_ = 0;
        filterN_ = 0;
        candCount_ = 0;
        gapSince_ = -1;
        recent_.clear();
        lowSeq_ = -1;
        haveUp_ = false;
        lastUpNow_ = 0;
        minExcessSinceUp_ = 1e9;
        lowDistSince_ = -1;
        holdSince_ = -1;
        held_.clear();
                heldAt_.clear();
    }

    // Path length of the held samples so far, in sample units (page
    // px in the shell): a resting pen's held places are equal, real
    // light writing moves.
    double heldPathPx() const
    {
        double n = 0;
        for (size_t i = 1; i < held_.size(); ++i)
            n += std::hypot(double(held_[i].x - held_[i - 1].x),
                            double(held_[i].y - held_[i - 1].y));
        return n;
    }

    // Held samples worth drawing at an up, trimmed: only a hold that
    // ran over 60 ms is real writing worth saving, and its last
    // 40 ms is the lift decay (pressure falling, hand still
    // travelling), so it stays undrawn - saving the rest must not
    // bring tails back. Short holds drop whole, as before. (No
    // movement guard here: replaying a stationary hold draws
    // nothing new, and slow writing moves little in 60 ms.)
    std::vector<PenSample> trimmedHeldReplay() const
    {
        if (held_.size() < 2 || heldAt_.size() != held_.size() ||
            heldAt_.back() - heldAt_.front() <= 60)
            return {};
        const int64_t cut = heldAt_.back() - 40;
        std::vector<PenSample> out;
        for (size_t i = 0; i < held_.size(); ++i)
            if (heldAt_[i] <= cut)
                out.push_back(held_[i]);
        return out;
    }

    void noteUp()
    {
        haveUp_ = true;
        lastUpNow_ = now_;
        minExcessSinceUp_ = 1e9;
        // The caller has already taken any trimmed end-of-hold replay
        // (trimmedHeldReplay); what is left drops with the up (no tail).
        held_.clear();
        heldAt_.clear();
    }

    ContactConfig cfg_;
    bool contact_ = false;
    double peak_ = 0;  // largest excess since the current stroke went down
    bool baselineValid_ = false;
    double baseline_ = 0;
    int filtered_ = 0;
    int filt_[3] = {0, 0, 0};
    int filterN_ = 0;
    int candCount_ = 0;
    int64_t gapSince_ = -1;
    int64_t seq_ = 0;
    int64_t lowSeq_ = -1;
    bool haveUp_ = false;         // an up was emitted since the last reset
    int64_t lastUpNow_ = 0;       // internal clock at that up (gate (a))
    double minExcessSinceUp_ = 1e9;  // lowest excess since that up (gate (a))
    int64_t lowDistSince_ = -1;   // internal clock since distance <= nearDist (gate (b))
    int64_t holdSince_ = -1;      // internal clock since the current glass hold began
    std::vector<PenSample> held_;       // glass-hold samples, replayed on recovery
    std::vector<int64_t> heldAt_;       // internal clock at each held sample
    int64_t now_ = 0;
    int64_t lastRawT_ = 0;
    bool haveT_ = false;
    std::deque<std::pair<int64_t, PenSample>> recent_;
};

} // namespace folio
