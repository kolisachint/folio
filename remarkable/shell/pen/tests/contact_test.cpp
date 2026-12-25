// Host test for contact.h and pen_config.h (no Qt, no tablet):
//   sh remarkable/shell/pen/tests/contact-test.sh
// The pen sequences are synthetic and at the recorded 540 Hz (samples every
// 2 ms here). The recording itself is exercised by pen_replay.cpp through
// remarkable/scripts/pen-tune.py, not here: it holds handwriting coordinates.
#include "../contact.h"
#include "../pen_config.h"

#include <cstdio>
#include <string>
#include <vector>

using namespace folio;

static int failures = 0;
#define CHECK(x)                                                       \
    do {                                                               \
        if (!(x)) {                                                    \
            printf("not ok: %s:%d %s\n", __FILE__, __LINE__, #x);      \
            ++failures;                                                \
        }                                                              \
    } while (0)

// Feeds a run of samples at 2 ms spacing through a detector on its own clock.
struct Rig {
    ContactDetector det;
    int64_t t = 0;
    ContactEvent feed(PenSample s)
    {
        s.tMs = t;
        t += 2;
        return det.feed(s);
    }
    // n hover samples at pressure p, distance d, in range, BTN_TOUCH on
    // (the owner's pen reports touch in the air).
    void hover(int n, int p, int d = 20)
    {
        for (int i = 0; i < n; ++i) {
            PenSample s;
            s.inRange = true;
            s.touch = true;
            s.pressure = p;
            s.distance = d;
            feed(s);
        }
    }
    // n contact samples; returns the last event (Down when it fires).
    ContactEvent press(int n, int p, int d = 4)
    {
        ContactEvent ev;
        for (int i = 0; i < n; ++i) {
            PenSample s;
            s.inRange = true;
            s.touch = true;
            s.pressure = p;
            s.distance = d;
            ev = feed(s);
        }
        return ev;
    }
};

// The tests of bridging describe a bridge of 40 ms, whatever the default is.
static ContactConfig bridge40()
{
    ContactConfig c;
    c.bridgeMs = 40;
    return c;
}

// Seen in the owner's writing: hooks before a letter, drawn from
// the way down through the air, and lines between letters after a quick lift.
static void testNoHooksNoJoins()
{
    Rig r;
    r.det.configure(ContactConfig{});
    r.hover(50, 3700, 30);
    ContactEvent down;
    for (int i = 0; i < 20; ++i) {  // coming down: the pressure falls
        PenSample s;
        s.inRange = s.touch = true;
        s.pressure = 3700 - 5 * i;
        s.distance = 30 - i * 3 / 2;
        s.x = i * 3;
        CHECK(r.feed(s).type == ContactEvent::None);
    }
    for (int i = 0; i < 12 && down.type != ContactEvent::Down; ++i) {  // on the glass
        PenSample s;
        s.inRange = s.touch = true;
        s.pressure = 3600 + 40 * i;
        s.distance = 2;
        s.x = 60 + i;
        down = r.feed(s);
    }
    CHECK(down.type == ContactEvent::Down);
    CHECK(!down.backfill.empty() && down.backfill.front().x >= 57);
    // Written firmly, then a lift of 24 ms: two strokes, no line between.
    r.press(50, 4095, 6);
    int ups = 0;
    for (int i = 0; i < 12; ++i) {
        PenSample s;
        s.inRange = s.touch = true;
        s.pressure = 3650;
        s.distance = 9;
        ups += r.feed(s).type == ContactEvent::Up;
    }
    CHECK(ups == 1);
    CHECK(r.press(1, 4095, 3).type != ContactEvent::Move);
}

// glass_fall: a hand that presses less while the pen is on the glass goes on
// writing; the same pressure higher up is a lift.
static void testGlassFall()
{
    for (const int glass : {0, 30}) {
        for (const int height : {1, 9}) {
            Rig r;
            ContactConfig c;
            c.glassFall = glass;
            c.glassHold = 0;
            r.det.configure(c);
            r.hover(50, 3600, 20);
            r.press(20, 4090, 4);
            CHECK(r.det.contact());
            r.press(30, 3650, height);  // 50 over the hover level, for 60 ms
            CHECK(r.det.contact() == (glass > 0 && height == 1));
        }
    }
}

static void testHealthyPen()
{
    // Pressure 0 in the air, a firm rise on contact: works like the old rule.
    Rig r;
    r.det.configure(ContactConfig{});
    r.hover(25, 0, 30);  // no touch flag would also do; baseline settles at 0
    ContactEvent ev = r.press(5, 1500, 2);
    CHECK(ev.type == ContactEvent::Move);  // Down already fired inside press()
    CHECK(r.det.contact());
    // Lift: pressure back to 0 ends it (after the bridge window).
    bool up = false;
    for (int i = 0; i < 40 && !up; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = false;
        s.pressure = 0;
        s.distance = 30;
        up = r.feed(s).type == ContactEvent::Up;
    }
    CHECK(up && !r.det.contact());
}

static void testFaultyPen()
{
    // The owner's pen: ~3700 in the air with BTN_TOUCH on, 4095 on contact.
    // Hovering low must not draw; contact must; lifting must end it.
    Rig r;
    r.det.configure(bridge40());
    r.hover(50, 3600, 12);
    CHECK(!r.det.contact());
    r.hover(50, 3680, 6);  // lower and warmer: baseline follows slowly
    CHECK(!r.det.contact());
    ContactEvent ev = r.press(10, 4095, 3);
    CHECK(r.det.contact());
    CHECK(ev.type == ContactEvent::Move);
    // A wobble under the fall line for 20 ms is bridged, not an up.
    ContactEvent gap;
    for (int i = 0; i < 10; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.pressure = 3650;
        s.distance = 8;
        gap = r.feed(s);
    }
    CHECK(gap.type == ContactEvent::None && r.det.contact());
    ev = r.press(3, 4095, 3);
    CHECK(ev.type == ContactEvent::Move);
    // A real lift held past the bridge ends the stroke. 3670 is above the
    // fall line over the frozen baseline (about +70) but under 15% of the
    // stroke's peak rise (about +475): the peak rule is what ends it, as it
    // must when the hover level warmed up during the stroke.
    bool up = false;
    for (int i = 0; i < 60 && !up; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.pressure = 3670;
        s.distance = 10;
        up = r.feed(s).type == ContactEvent::Up;
    }
    CHECK(up);
    // Hovering again at the old level draws nothing.
    r.hover(50, 3720, 8);
    CHECK(!r.det.contact());
}

static void testLightSlowStrokeAndBackfill()
{
    Rig r;
    r.det.configure(ContactConfig{});
    r.hover(50, 3650, 10);
    ContactEvent down;
    bool fired = false;
    // Rise 3650 -> 3820 (+170) over 120 ms: a light stroke. It must fire, and
    // the backfill must start before the crossing (excess a quarter of rise).
    for (int i = 0; i <= 60 && !fired; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.pressure = 3650 + i * 3;
        s.distance = 8;
        ContactEvent ev = r.feed(s);
        if (ev.type == ContactEvent::Down) {
            down = ev;
            fired = true;
        }
    }
    CHECK(fired);
    CHECK(down.backfill.size() >= 4);
    CHECK(down.backfill.back().pressure >= 3780);  // ends at the firing sample
    CHECK(down.backfill.front().pressure < down.backfill.back().pressure);
    CHECK(down.firstSeq < down.seq);
}

static void testLandingWithoutBaseline()
{
    // First sample ever is a saturated touch: down at once, no backfill lie.
    Rig r;
    r.det.configure(ContactConfig{});
    PenSample s;
    s.inRange = true;
    s.touch = true;
    s.pressure = 4095;
    s.distance = 2;
    ContactEvent ev = r.feed(s);
    CHECK(ev.type == ContactEvent::Down);
    CHECK(ev.backfill.size() == 1 && ev.firstSeq == ev.seq);
    // A moderate first touch with no baseline: no down (documented limit) --
    // the baseline seeds at that pressure, so nothing rises.
    Rig r2;
    r2.det.configure(ContactConfig{});
    s.pressure = 1500;
    for (int i = 0; i < 10; ++i)
        CHECK(r2.feed(s).type != ContactEvent::Down);
    // Lifting re-seeds the baseline fast (pressure 0), and the next firm
    // touch works again.
    s.pressure = 0;
    s.distance = 30;
    s.touch = false;
    for (int i = 0; i < 10; ++i)
        r2.feed(s);
    s.pressure = 1500;
    s.distance = 2;
    s.touch = true;
    bool down = false;
    for (int i = 0; i < 10 && !down; ++i)
        down = r2.feed(s).type == ContactEvent::Down;
    CHECK(down);
}

static void testSpikeAndConfirm()
{
    // One-sample spike to saturation: the median eats it.
    Rig r;
    r.det.configure(ContactConfig{});
    r.hover(50, 3650, 10);
    PenSample spike;
    spike.inRange = true;
    spike.touch = true;
    spike.pressure = 4095;
    spike.distance = 4;
    r.feed(spike);
    r.hover(10, 3650, 10);
    CHECK(!r.det.contact());
    // One raw sample at +250: the median never passes it at all.
    r.press(1, 3900, 6);
    r.hover(10, 3650, 10);
    CHECK(!r.det.contact());
    // confirm_samples applies to filtered hits: with 3 required, two raw
    // samples at +250 (two filtered hits, counting the median tail) are not
    // enough.
    Rig r3;
    ContactConfig cfg;
    cfg.confirmSamples = 3;
    r3.det.configure(cfg);
    r3.hover(50, 3650, 10);
    r3.press(2, 3900, 6);
    r3.hover(10, 3650, 10);
    CHECK(!r3.det.contact());
}

static void testResyncAndRange()
{
    Rig r;
    r.det.configure(ContactConfig{});
    r.hover(30, 3650, 10);
    r.press(5, 4095, 3);
    CHECK(r.det.contact());
    PenSample rs;
    rs.inRange = true;
    rs.touch = true;
    rs.pressure = 4095;
    rs.distance = 3;
    rs.resync = true;
    CHECK(r.feed(rs).type == ContactEvent::Up);
    CHECK(!r.det.baselineValid());  // dropped: judged afresh
    // Leaving range also ends a stroke at once and drops the baseline.
    r.hover(20, 3650, 10);
    r.press(5, 4095, 3);
    PenSample away;
    away.inRange = false;
    away.pressure = 3650;
    away.distance = 80;
    CHECK(r.feed(away).type == ContactEvent::Up);
    CHECK(!r.det.baselineValid());
}

static void testHeightModeIsTheOldRule()
{
    ContactConfig cfg;
    cfg.mode = ContactMode::Height;
    ContactDetector det;
    det.configure(cfg);
    auto sample = [](int p, int d, bool touch = true, bool in = true) {
        PenSample s;
        s.inRange = in;
        s.touch = touch;
        s.pressure = p;
        s.distance = d;
        return s;
    };
    CHECK(det.feed(sample(199, 2)).type == ContactEvent::None);   // under pen_down
    CHECK(det.feed(sample(200, 13)).type == ContactEvent::None);  // too far
    CHECK(det.feed(sample(200, 12)).type == ContactEvent::Down);
    CHECK(det.feed(sample(100, 20)).type == ContactEvent::Move);  // hysteresis
    CHECK(det.feed(sample(99, 20)).type == ContactEvent::Up);
    CHECK(det.feed(sample(4000, 2)).type == ContactEvent::Down);
    CHECK(det.feed(sample(4000, 2, false)).type == ContactEvent::Up);  // touch lost
    CHECK(det.feed(sample(4000, 2, true, false)).type == ContactEvent::None);
}

static void testRubberAndTouchGate()
{
    // The rubber end detects contact the same way; require_touch=1 blocks a
    // touchless rise (a healthy pen reads 0 pressure in the air anyway).
    Rig r;
    r.det.configure(ContactConfig{});
    for (int i = 0; i < 30; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.rubber = true;
        s.pressure = 3600;
        s.distance = 15;
        r.feed(s);
    }
    for (int i = 0; i < 5; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.rubber = true;
        s.pressure = 4095;
        s.distance = 5;
        r.feed(s);
    }
    CHECK(r.det.contact());
    Rig r2;
    r2.det.configure(ContactConfig{});
    r2.hover(30, 0, 15);  // hover() sets touch; fix by hand below instead
    Rig r3;
    r3.det.configure(ContactConfig{});
    for (int i = 0; i < 30; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = false;
        s.pressure = 0;
        s.distance = 15;
        r3.feed(s);
    }
    for (int i = 0; i < 10; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = false;
        s.pressure = 2000;
        s.distance = 5;
        CHECK(r3.feed(s).type == ContactEvent::None);
    }
    CHECK(!r3.det.contact());
}

// The early down (contact.h): excess 80 is enough inside the two gates,
// and only there. Every sample here is +90 over the 3650 hover baseline
// unless said otherwise; a plain down needs +130.
static void testEarlyDown()
{
    const auto rise90 = [](Rig &r, int n, int d) {
        bool down = false;
        for (int i = 0; i < n; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3740;  // +90 over baseline
            s.distance = d;
            down = down || r.feed(s).type == ContactEvent::Down;
        }
        return down;
    };
    const auto strokeThenUp = [](Rig &r) {
        r.hover(50, 3650, 10);
        r.press(10, 4095, 3);
        for (int i = 0; i < 12; ++i) {  // lift past the 15 ms bridge
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3650;
            s.distance = 10;
            r.feed(s);
        }
    };
    {   // (a) just after an up, at distance 6: +90 is enough
        Rig r;
        r.det.configure(ContactConfig{});
        strokeThenUp(r);
        CHECK(!r.det.contact());
        CHECK(rise90(r, 3, 6));
    }
    {   // (a) but not at distance 10, and not after the window
        Rig r;
        r.det.configure(ContactConfig{});
        strokeThenUp(r);
        CHECK(!rise90(r, 3, 10));
        r.hover(200, 3650, 10);  // 400 ms: the window is shut
        CHECK(!rise90(r, 3, 6));
        CHECK(!r.det.contact());
    }
    {   // (b) at the glass (distance 2) held 10 ms: +90 is enough, no
        // recent up needed; a brief dip to the glass is not
        Rig r;
        r.det.configure(ContactConfig{});
        r.hover(50, 3650, 10);
        CHECK(rise90(r, 8, 2));
        Rig r2;
        r2.det.configure(ContactConfig{});
        r2.hover(50, 3650, 10);
        CHECK(!rise90(r2, 3, 2));  // 6 ms at the glass: not held long enough
        r2.hover(10, 3650, 10);
        CHECK(!r2.det.contact());
    }
    {   // earlyRise 0 (or >= rise) turns both gates off; the plain
        // threshold still fires
        Rig r;
        ContactConfig cfg;
        cfg.earlyRise = 0;
        r.det.configure(cfg);
        strokeThenUp(r);
        CHECK(!rise90(r, 3, 6));
        CHECK(!rise90(r, 8, 2));
        bool down = false;
        for (int i = 0; i < 6 && !down; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3800;  // +150
            s.distance = 2;
            down = r.feed(s).type == ContactEvent::Down;
        }
        CHECK(down);
    }
}

// Glass hold, sat_dist and near_rise (contact.h), from the pen-132136
// faults: strokes cut at a light dip on the glass, saturated-pressure
// dots in the air, and a resting pen drawing right after a pause.
static void testGlassHoldSatNear()
{
    const auto feedN = [](Rig &r, int n, int p, int d) {
        ContactEvent ev;
        for (int i = 0; i < n; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = p;
            s.distance = d;
            ev = r.feed(s);
        }
        return ev;
    };
    {   // hold: a dip to +70 on the glass (normal fall line is +111 here)
        // neither ends the stroke nor draws; recovery is a Move
        Rig r;
        ContactConfig cfg;
        cfg.glassHold = 30;
        r.det.configure(cfg);
        r.hover(50, 3650, 10);
        r.press(10, 4095, 2);
        CHECK(r.det.contact());
        bool up = false, held = false;
        for (int i = 0; i < 10; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3720;  // +70: under the fall line, over glassHold
            s.distance = 2;
            const ContactEvent ev = r.feed(s);
            up = up || ev.type == ContactEvent::Up;
            held = held || (ev.type == ContactEvent::None && r.det.contact());
        }
        CHECK(!up && held && r.det.contact());
        // recovery: a Move, carrying the held samples to replay in order
        bool recovered = false, replayed = false;
        for (int i = 0; i < 3; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 4095;
            s.distance = 2;
            const ContactEvent ev = r.feed(s);
            recovered = recovered || ev.type == ContactEvent::Move;
            replayed = replayed || !ev.replay.empty();
        }
        CHECK(recovered && replayed);
        // a real lift out of a hold still ends the stroke
        feedN(r, 3, 3720, 2);
        bool lifted = false;
        for (int i = 0; i < 12 && !lifted; ++i)
            lifted = feedN(r, 1, 3650, 10).type == ContactEvent::Up;
        CHECK(lifted);
    }
    {   // hold off: the same dip ends the stroke
        Rig r;
        ContactConfig off;
        off.glassHold = 0;
        r.det.configure(off);
        r.hover(50, 3650, 10);
        r.press(10, 4095, 2);
        bool up = false;
        for (int i = 0; i < 12 && !up; ++i)
            up = feedN(r, 1, 3720, 2).type == ContactEvent::Up;
        CHECK(up);
    }
    {   // the hold cap: a pen resting at +70 cannot hold the stroke open
        Rig r;
        ContactConfig cfg;
        cfg.glassHold = 30;
        cfg.glassHoldMs = 40;
        r.det.configure(cfg);
        r.hover(50, 3650, 10);
        r.press(10, 4095, 2);
        bool up = false;
        for (int i = 0; i < 60 && !up; ++i)
            up = feedN(r, 1, 3720, 2).type == ContactEvent::Up;
        CHECK(up);
    }
    {   // sat_dist: pressure at saturation in the air (+55 over a 4040
        // baseline) is not contact at distance 16, is at 14
        Rig r;
        ContactConfig cfg;
        cfg.satDist = 14;
        r.det.configure(cfg);
        r.hover(50, 4040, 20);
        CHECK(feedN(r, 3, 4095, 16).type != ContactEvent::Down);
        CHECK(!r.det.contact());
        bool down = false;
        for (int i = 0; i < 3 && !down; ++i)
            down = feedN(r, 1, 4095, 14).type == ContactEvent::Down;
        CHECK(down);
        Rig r2;
        ContactConfig cfg2;
        cfg2.satDist = 16;  // the old rule fires at distance 16
        r2.det.configure(cfg2);
        r2.hover(50, 4040, 20);
        bool down2 = false;
        for (int i = 0; i < 3 && !down2; ++i)
            down2 = feedN(r2, 1, 4095, 16).type == ContactEvent::Down;
        CHECK(down2);
    }
    {   // near_rise: gate (b) needs its own rise when set; 0 = earlyRise
        Rig r;
        ContactConfig cfg;
        cfg.nearRise = 110;
        r.det.configure(cfg);
        r.hover(50, 3650, 10);
        CHECK(feedN(r, 8, 3740, 2).type != ContactEvent::Down);  // +90 < 110
        CHECK(!r.det.contact());
        bool down = false;
        for (int i = 0; i < 6 && !down; ++i)
            down = feedN(r, 1, 3770, 2).type == ContactEvent::Down;  // +120
        CHECK(down);
    }
}

static void testGlassHoldNearGate()
{
    // The light-hand failure: a firm start (peak rise ~395, so the
    // normal fall line is 25% of it, ~99), then 400 ms at +85 on the
    // glass. At/above the near gate (earlyRise 80) at distance 1 every
    // sample is a normal Move - nothing held, nothing dropped, no cut.
    {
        Rig r;
        r.det.configure(ContactConfig{});
        r.hover(50, 3650, 10);
        r.press(10, 4045, 2); // +395 over the 3650 baseline
        CHECK(r.det.contact());
        int moves = 0, ups = 0, nones = 0;
        for (int i = 0; i < 200; ++i) { // 400 ms at +85, moving
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3735;
            s.distance = 1;
            s.x = 100 + i;
            const ContactEvent ev = r.feed(s);
            moves += ev.type == ContactEvent::Move;
            ups += ev.type == ContactEvent::Up;
            nones += ev.type == ContactEvent::None;
        }
        CHECK(moves == 200 && ups == 0 && nones == 0 && r.det.contact());
    }
    // Recovery by saturation goes through the ok branch, which must
    // reset the hold clock: a second dip after a saturated recovery
    // gets its own glassHoldMs, not the first dip's spent cap.
    {
        Rig r;
        r.det.configure(ContactConfig{}); // glassHoldMs 300
        r.hover(50, 3650, 10);
        r.press(10, 4095, 2);
        const auto dip = [&](int n) {
            bool up = false;
            for (int i = 0; i < n; ++i) {
                PenSample s;
                s.inRange = s.touch = true;
                s.pressure = 3720; // +70: below the near gate, held
                s.distance = 2;
                s.x = i;
                up = up || r.feed(s).type == ContactEvent::Up;
            }
            return up;
        };
        CHECK(!dip(50));            // 100 ms held
        r.press(5, 4095, 2);        // saturated recovery (ok branch)
        CHECK(r.det.contact());
        CHECK(!dip(140));           // 280 ms more held: cap re-armed
        CHECK(r.det.contact());
    }
    // A long hold at a lift replays trimmed on the Up (last 40 ms,
    // the decay, stays undrawn); a short hold drops whole (no tail).
    {
        Rig r;
        r.det.configure(ContactConfig{});
        r.hover(50, 3650, 10);
        r.press(10, 4095, 2);
        int heldNones = 0;
        for (int i = 0; i < 60; ++i) { // 120 ms at +70, moving (the
            // first sample or two still read saturated through the
            // median filter, so not every one is held)
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3720;
            s.distance = 1;
            s.x = 200 + i;
            const ContactEvent ev = r.feed(s);
            heldNones += ev.type == ContactEvent::None;
            CHECK(ev.type != ContactEvent::Up);
        }
        CHECK(heldNones >= 55);
        ContactEvent up;
        for (int i = 0; i < 30 && up.type != ContactEvent::Up; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3650;
            s.distance = 10;
            s.x = 300 + i;
            up = r.feed(s);
        }
        CHECK(up.type == ContactEvent::Up);
        CHECK(!up.replay.empty() && up.replay.size() < 60); // trimmed
        CHECK(up.replay.back().x < 259);                    // decay tail cut
        // Short hold: nothing replayed at the up.
        Rig r2;
        r2.det.configure(ContactConfig{});
        r2.hover(50, 3650, 10);
        r2.press(10, 4095, 2);
        for (int i = 0; i < 10; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3720;
            s.distance = 1;
            s.x = 200 + i;
            r2.feed(s);
        }
        ContactEvent up2;
        for (int i = 0; i < 30 && up2.type != ContactEvent::Up; ++i) {
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3650;
            s.distance = 10;
            up2 = r2.feed(s);
        }
        CHECK(up2.type == ContactEvent::Up && up2.replay.empty());
    }
    // At the cap, a moved hold flushes as replay instead of cutting
    // (the stationary resting pen still ends - testGlassHoldSatNear).
    {
        Rig r;
        ContactConfig cfg;
        cfg.glassHoldMs = 40;
        r.det.configure(cfg);
        r.hover(50, 3650, 10);
        r.press(10, 4095, 2);
        bool up = false, flushed = false;
        for (int i = 0; i < 80 && !up; ++i) { // 160 ms at +70, moving
            PenSample s;
            s.inRange = s.touch = true;
            s.pressure = 3720;
            s.distance = 1;
            s.x = 400 + i;
            const ContactEvent ev = r.feed(s);
            up = up || ev.type == ContactEvent::Up;
            flushed = flushed || (ev.type == ContactEvent::Move && !ev.replay.empty());
        }
        CHECK(!up && flushed && r.det.contact());
    }
}

static void testSubPixelCarried()
{
    // xf/yf ride in PenSample: backfill and glass-hold replay samples
    // keep the places they were fed with (the shell used to look them
    // up by time, giving every equal-time sample the first place).
    Rig r;
    r.det.configure(ContactConfig{});
    r.hover(50, 3650, 30); // above distDown: outside the backfill low search
    ContactEvent down;
    double lastXf = 0;
    for (int i = 0; i < 12 && down.type != ContactEvent::Down; ++i) {
        PenSample s;
        s.inRange = s.touch = true;
        s.pressure = 3600 + 40 * i; // lowest point is the first approach sample
        s.distance = 2;
        s.x = 100 + i;
        s.xf = 100.5 + 0.25 * i;
        s.yf = 200.75;
        lastXf = s.xf;
        down = r.feed(s);
    }
    CHECK(down.type == ContactEvent::Down);
    CHECK(!down.backfill.empty());
    CHECK(down.backfill.back().xf == lastXf);          // the down sample itself
    CHECK(down.backfill.front().xf == 101.25);         // the quarter-rise point
    CHECK(down.backfill.front().yf == 200.75);
    // Glass-hold replay carries xf too.
    r.press(3, 4095, 2);
    for (int i = 0; i < 8; ++i) {
        PenSample s;
        s.inRange = s.touch = true;
        s.pressure = 3720;
        s.distance = 1;
        s.x = 500 + i;
        s.xf = 500.25 + i;
        r.feed(s);
    }
    ContactEvent rec;
    for (int i = 0; i < 8 && rec.type != ContactEvent::Move; ++i) {
        PenSample s;
        s.inRange = s.touch = true;
        s.pressure = 4095;
        s.distance = 2;
        rec = r.feed(s);
    }
    CHECK(rec.type == ContactEvent::Move && !rec.replay.empty());
    // (the first dip sample still reads saturated through the median
    // filter, so the held run starts at the second dip sample; the
    // first recovery sample is held for the same reason and closes
    // the replay)
    CHECK(rec.replay.front().xf == 501.25 && rec.replay[rec.replay.size() - 2].xf == 507.25);
}

static void testConfig()
{
    PenConfig cfg;
    CHECK(cfg.contact.mode == ContactMode::Rise);
    CHECK(cfg.penQuietMs == 500);
    // The written file holds every key exactly once, with its default.
    const std::string text = penConfigFileText(cfg);
    for (const PenKeySpec &sp : penKeySpecs()) {
        const std::string needle = std::string("\n") + sp.key + " = ";
        size_t first = text.find(needle);
        CHECK(first != std::string::npos);
        CHECK(text.find(needle, first + 1) == std::string::npos);
        CHECK(text.find(penConfigValueText(cfg, sp), first + needle.size()) ==
              first + needle.size());
        CHECK(text.find("# ") != std::string::npos);
    }
    // Round trip: parsing the written file changes nothing.
    PenConfig again;
    std::vector<std::string> errs;
    parsePenConfig(text, again, errs);
    CHECK(errs.empty());
    CHECK(penConfigSummary(again) == penConfigSummary(cfg));

    // Comments, trailing comments, blank lines, spaces around '='.
    PenConfig c2;
    parsePenConfig("# header\n\n  rise_threshold = 150   # lighter pen\nfall_threshold=70\n",
                   c2, errs);
    CHECK(errs.empty());
    CHECK(c2.contact.rise == 150 && c2.contact.fall == 70);

    // Unknown key, malformed line, out-of-range and junk values: reported,
    // last good kept, parsing goes on.
    errs.clear();
    parsePenConfig("frobnicate = 3\njust some words\nrise_threshold = 99999\n"
                   "fall_threshold = soon\ncontact = sideways\nbridge_ms = 12\n",
                   c2, errs);
    CHECK(errs.size() == 5);
    CHECK(c2.contact.rise == 150 && c2.contact.fall == 70);
    CHECK(c2.contact.mode == ContactMode::Rise);
    CHECK(c2.contact.bridgeMs == 12);
    // A second load reporting the same bad file again is the caller's timing
    // (it parses only when the mtime changes), not the parser's.

    // Cross-field rules revert as a pair.
    errs.clear();
    parsePenConfig("rise_threshold = 50\n", c2, errs);  // fall 70 >= rise 50
    CHECK(!errs.empty());
    CHECK(c2.contact.rise == 150 && c2.contact.fall == 70);
    errs.clear();
    parsePenConfig("pen_up = 250\n", c2, errs);  // pen_down 200 <= pen_up
    CHECK(!errs.empty() && c2.contact.heightPenUp == 100);
    errs.clear();
    parsePenConfig("dist_down = 30\ndist_up = 25\n", c2, errs);
    CHECK(!errs.empty() && c2.contact.heightDistDown == 12 && c2.contact.heightDistUp == 20);

    // Bools and the mode; the three stored-only keys parse and are kept.
    errs.clear();
    parsePenConfig("contact = height\nmedian_filter = off\nscreen_modes = 1\n"
                   "settle_ms = 3500\ntrace_ink = true\nrequire_touch = 0\n",
                   c2, errs);
    CHECK(errs.empty());
    CHECK(c2.contact.mode == ContactMode::Height);
    CHECK(!c2.contact.median && !c2.contact.requireTouch);
    CHECK(c2.screenModes && c2.settleMs == 3500 && c2.traceInk);

    // The core's nib widths: decimals, carried through but not used here.
    // An older pen.conf without them stays valid at the defaults.
    errs.clear();
    parsePenConfig("rise_threshold = 140\n", c2, errs);
    CHECK(errs.empty());
    CHECK(c2.nib1Milli == 500 && c2.nib2Milli == 600 && c2.nib3Milli == 800 &&
          c2.highlighterMilli == 6100);
    errs.clear();
    parsePenConfig("nib_1_mm = 0.35\nnib_2_mm = 3\nnib_3_mm = 0.80\nhighlighter_mm = 6.1\n",
                   c2, errs);
    CHECK(errs.empty());
    CHECK(c2.nib1Milli == 350 && c2.nib2Milli == 3000 && c2.nib3Milli == 800 &&
          c2.highlighterMilli == 6100);
    CHECK(penConfigSummary(c2).find("nib_1_mm=0.35") != std::string::npos);
    errs.clear();
    parsePenConfig("nib_1_mm = 3.5\nnib_2_mm = soon\nhighlighter_mm = 0.1\nnib_3_mm = 0.1234\n",
                   c2, errs);
    CHECK(errs.size() == 4);
    CHECK(c2.nib1Milli == 350 && c2.nib2Milli == 3000 && c2.highlighterMilli == 6100 &&
          c2.nib3Milli == 800);

    // Negative and boundary values.
    errs.clear();
    parsePenConfig("height_corr = -3\nsaturated_pressure = 4095\n", c2, errs);
    CHECK(errs.empty() && c2.contact.heightCorr == -3);
    errs.clear();
    parsePenConfig("height_corr = -21\nsaturated_pressure = 4096\npen_quiet_ms = -1\n",
                   c2, errs);
    CHECK(errs.size() == 3);
    CHECK(c2.contact.heightCorr == -3 && c2.contact.saturated == 4095 &&
          c2.penQuietMs == 500);
}

static void testBridge()
{
    // A quick tap (20 ms down): the up is held for the bridge, then sent;
    // nothing is sent for the held samples, and no second stroke appears.
    Rig r;
    r.det.configure(bridge40());
    r.hover(50, 3650, 10);
    int downs = 0, ups = 0, moves = 0;
    const auto count = [&](ContactEvent ev) {
        if (ev.type == ContactEvent::Down)
            ++downs;
        else if (ev.type == ContactEvent::Up)
            ++ups;
        else if (ev.type == ContactEvent::Move)
            ++moves;
    };
    for (int i = 0; i < 10; ++i)
        count(r.press(1, 4095, 3));
    CHECK(downs == 1 && r.det.contact());
    int liftMoves = 0;
    for (int i = 0; i < 15; ++i) {  // 30 ms of lift: inside the 40 ms bridge
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.pressure = 3650;
        s.distance = 10;
        ContactEvent ev = r.feed(s);
        count(ev);
        if (ev.type == ContactEvent::Move)
            ++liftMoves;
    }
    // No up yet. At most one move: the median tail of the last contact
    // sample. The held samples themselves are sent nowhere.
    CHECK(ups == 0 && liftMoves <= 1 && r.det.contact());
    for (int i = 0; i < 15 && ups == 0; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.pressure = 3650;
        s.distance = 10;
        count(r.feed(s));
    }
    CHECK(ups == 1 && !r.det.contact());

    // Two strokes with a real lift of only 20 ms between them merge into
    // one: no up/down between, the next sample is a move (so ink joins the
    // two ends). That is the bridge's known cost.
    Rig r2;
    r2.det.configure(bridge40());
    r2.hover(50, 3650, 10);
    r2.press(10, 4095, 3);
    for (int i = 0; i < 10; ++i) {  // 20 ms lifted (first sample: median tail)
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.pressure = 3650;
        s.distance = 10;
        const ContactEvent ev = r2.feed(s);
        CHECK(ev.type == ContactEvent::None || ev.type == ContactEvent::Move);
    }
    CHECK(r2.press(2, 4095, 3).type == ContactEvent::Move);
    CHECK(r2.det.contact());

    // Leaving range inside the bridge window ends the stroke at once.
    Rig r3;
    r3.det.configure(ContactConfig{});
    r3.hover(50, 3650, 10);
    r3.press(10, 4095, 3);
    for (int i = 0; i < 5; ++i) {
        PenSample s;
        s.inRange = true;
        s.touch = true;
        s.pressure = 3650;
        s.distance = 10;
        r3.feed(s);
    }
    PenSample away;
    away.inRange = false;
    away.pressure = 3650;
    away.distance = 80;
    CHECK(r3.feed(away).type == ContactEvent::Up);
}

int main()
{
    testGlassFall();
    testNoHooksNoJoins();
    testHealthyPen();
    testFaultyPen();
    testLightSlowStrokeAndBackfill();
    testLandingWithoutBaseline();
    testSpikeAndConfirm();
    testResyncAndRange();
    testHeightModeIsTheOldRule();
    testRubberAndTouchGate();
    testBridge();
    testEarlyDown();
    testGlassHoldSatNear();
    testGlassHoldNearGate();
    testSubPixelCarried();
    testConfig();
    printf(failures ? "contact test: %d failed\n" : "contact test: all passed\n", failures);
    return failures ? 1 : 0;
}
