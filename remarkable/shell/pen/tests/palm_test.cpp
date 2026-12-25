// Host test for palm.h (no Qt, no tablet):
//   sh remarkable/shell/pen/tests/palm-test.sh
#include "../palm.h"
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

static PalmFilter inked()
{
    PalmFilter f;
    f.setInkAreas({{100, 100, 1000, 1000}});
    return f;
}

static TouchContact touch(int id, int x, int y, double majorPx = 0)
{
    TouchContact c;
    c.id = id;
    c.x = x;
    c.y = y;
    c.majorPx = majorPx;
    c.minorPx = majorPx;
    c.hasSize = majorPx > 0;
    c.pressure = 1.0;
    return c;
}

static void testFingertipsWithoutThePen()
{
    // No pen ever near: taps, swipes and a two-finger pinch go through
    // at once, with no delay and no size fuss.
    PalmFilter f = inked();
    CHECK(f.onDown(touch(1, 500, 500, 30), 0).send);
    CHECK(f.onMove(touch(1, 560, 500, 30)).send);
    CHECK(f.onDown(touch(2, 700, 500, 30), 10).send);
    CHECK(f.onMove(touch(2, 760, 500, 30)).send);
    CHECK(f.onUp(2).send);
    CHECK(f.onUp(1).send);
    CHECK(!f.tracked(1));
}

static void testPenNearInInk()
{
    PalmFilter f = inked();
    f.onPenNear(true, 1000);
    // While the pen is in range, in the INK area: ignored.
    PalmDecision d = f.onDown(touch(1, 500, 500, 30), 1100);
    CHECK(!d.send && d.verdict == PalmVerdict::RejectedPenNear);
    CHECK(!f.onMove(touch(1, 600, 500)).send);
    f.onPenNear(false, 1200);
    // palm_ms (2000) after the pen last was near: still ignored, and
    // for its whole life even once the time runs out under it.
    CHECK(!f.onDown(touch(2, 520, 500), 2000).send);
    CHECK(!f.onMove(touch(1, 700, 500)).send); // t=3200 has no say here
    f.onPenNear(false, 3300);
    CHECK(!f.onMove(touch(1, 800, 500)).send);
    CHECK(!f.onUp(1).send);
    // A new touch after palm_ms: let through, with a pinch partner.
    CHECK(f.onDown(touch(3, 500, 500), 3400).send);
    CHECK(f.onDown(touch(4, 700, 500), 3410).send);
}

static void testOutsideInkUsesPenQuiet()
{
    PalmFilter f = inked();
    f.onPenNear(true, 1000);
    f.onPenNear(false, 1100);
    // On a bar (outside every INK area): pen_quiet_ms (500) governs.
    CHECK(!f.onDown(touch(1, 50, 50), 1300).send);
    PalmDecision d = f.onDown(touch(2, 50, 60), 1700); // 600 ms after: well past quiet
    CHECK(d.send);
    // ... but inside the INK area 600 ms is still inside palm_ms.
    CHECK(!f.onDown(touch(3, 500, 500), 1710).send);
    CHECK(f.verdict(3) == PalmVerdict::RejectedPenNear);
}

static void testSize()
{
    PalmFilter f = inked();
    // A palm-sized contact in the INK area: ignored, pen never near.
    PalmDecision d = f.onDown(touch(1, 500, 500, 400), 0);
    CHECK(!d.send && d.verdict == PalmVerdict::RejectedSize);
    // Any second contact beside it: ignored too, however small.
    d = f.onDown(touch(2, 560, 520, 30), 10);
    CHECK(!d.send && d.verdict == PalmVerdict::RejectedBesideLarge);
    CHECK(!f.onMove(touch(2, 600, 520)).send);
    // Once the large one lifts, fingertips work again.
    CHECK(!f.onUp(1).send);
    CHECK(!f.onUp(2).send);
    CHECK(f.onDown(touch(3, 500, 500, 30), 100).send);
    CHECK(!f.onUp(3).send == false);
    // A large contact outside the INK areas (a thumb on a button) is
    // not judged by size.
    CHECK(f.onDown(touch(4, 50, 50, 400), 200).send);
    CHECK(f.onUp(4).send);
    // No size information (the device sent no major axis): the size
    // rule is inert.
    TouchContact bare = touch(5, 500, 500);
    bare.hasSize = false;
    CHECK(f.onDown(bare, 300).send);
}

static void testPalmGrows()
{
    // Two parts of a palm land as small as fingertips: a pinch, until one
    // of them grows. Then both are handed back once, and stay out.
    PalmFilter f = inked();
    CHECK(f.onDown(touch(1, 500, 500, 17), 0).send);
    CHECK(f.onDown(touch(2, 800, 500, 26), 5).send);
    CHECK(f.grown(touch(1, 502, 500, 44)).empty());
    CHECK(f.onMove(touch(1, 502, 500, 44)).send);
    CHECK(f.grown(touch(1, 504, 500, 61)).size() == 2);
    CHECK(!f.onMove(touch(1, 504, 500, 61)).send);
    CHECK(!f.onMove(touch(2, 820, 500, 26)).send);
    CHECK(f.grown(touch(1, 506, 500, 70)).empty());
    CHECK(!f.onDown(touch(3, 300, 300, 17), 40).send);
    CHECK(!f.onUp(1).send && !f.onUp(2).send && !f.onUp(3).send);
    CHECK(f.onDown(touch(4, 500, 500, 26), 100).send);
    // A thumb on a button may be as large as it likes.
    CHECK(f.onDown(touch(5, 50, 50, 20), 110).send);
    CHECK(f.grown(touch(5, 50, 50, 90)).empty());
}

static void testSizeOff()
{
    PalmFilter f = inked();
    PalmConfig cfg;
    cfg.palmSizePx = 0;
    f.configure(cfg);
    CHECK(f.onDown(touch(1, 500, 500, 400), 0).send);
}

static void testAcceptedThenPenArrives()
{
    PalmFilter f = inked();
    CHECK(f.onDown(touch(1, 500, 500, 30), 0).send);
    CHECK(f.onDown(touch(2, 700, 500, 30), 10).send);
    // A palm that landed just before the pen (already rejected).
    f.onPenNear(true, 20);
    CHECK(!f.onDown(touch(3, 300, 500, 30), 25).send);
    // The pen arriving cancels the accepted touches, once.
    std::vector<TouchContact> cancelled = f.cancelAll();
    CHECK(cancelled.size() == 2);
    CHECK(!f.onMove(touch(1, 550, 500)).send);
    CHECK(!f.onUp(1).send);
    CHECK(f.cancelAll().empty());
    // The rejected palm stays rejected for its whole life.
    CHECK(!f.onMove(touch(3, 320, 500)).send);
    CHECK(!f.onUp(3).send);
    CHECK(!f.tracked(3));
}

static void testLatchedAcceptance()
{
    // A touch let through before the pen came near keeps its moves
    // until the pen actually arrives (the cancel), even inside palm_ms.
    PalmFilter f = inked();
    CHECK(f.onDown(touch(1, 500, 500), 0).send);
    f.onPenNear(true, 100);
    CHECK(f.onMove(touch(1, 560, 500)).send);
    CHECK(f.cancelAll().size() == 1);
    CHECK(!f.onMove(touch(1, 600, 500)).send);
}

static void testFloatingButtons()
{
    // Buttons floating inside an INK area (Undo after writing outside
    // Write mode; the small map): judged as outside -- pen_quiet_ms,
    // no size rule, grown() never takes them back.
    PalmFilter f = inked();
    f.setTouchAreas({{800, 800, 980, 920}});
    f.onPenNear(true, 1000);
    f.onPenNear(false, 1100);
    // 1000 ms after the pen left: past pen_quiet_ms (500), inside
    // palm_ms (2000). The button works; the ink beside it does not.
    CHECK(f.onDown(touch(1, 850, 850, 30), 2100).send);
    CHECK(!f.onDown(touch(2, 500, 500, 30), 2110).send);
    // No size rule on the button, and growing there takes nothing back.
    CHECK(f.grown(touch(1, 852, 850, 90)).empty());
    CHECK(f.onMove(touch(1, 855, 850, 90)).send);
    CHECK(f.onUp(1).send);
    CHECK(f.onDown(touch(3, 850, 850, 90), 2200).send);
    CHECK(f.onUp(3).send);
    // A palm resting on the button while the pen is in range still
    // does nothing (pen_quiet_ms, outside rule).
    f.onPenNear(true, 3000);
    CHECK(!f.onDown(touch(4, 850, 850, 30), 3100).send);
    CHECK(f.verdict(4) == PalmVerdict::RejectedPenNear);
    f.onPenNear(false, 3200);
    CHECK(!f.onMove(touch(4, 860, 850, 30)).send);
    // Latched at the down: a touch that began in the ink stays ink
    // even if a touch area appears under it afterwards.
    PalmFilter g = inked();
    CHECK(g.onDown(touch(1, 850, 850, 20), 0).send);
    g.setTouchAreas({{800, 800, 980, 920}});
    CHECK(g.grown(touch(1, 852, 850, 90)).size() == 1);
    CHECK(!g.onMove(touch(1, 855, 850, 90)).send);
}

static void testLostPalmRelease()
{
    // The release of a palm-sized contact is lost (never onUp): while
    // it is held, every other INK touch is beside-a-large one. Qt then
    // reports TouchBegin (glass empty), which must drop the stale
    // palm instead of ignoring touches for ever.
    PalmFilter f = inked();
    CHECK(!f.onDown(touch(1, 500, 500, 400), 0).send); // the palm
    CHECK(!f.onDown(touch(2, 560, 520, 30), 10).send); // beside it
    // TouchBegin for a new touch (id 3 pressed): the stale contacts
    // are absent from the event, so they drop (nothing accepted).
    CHECK(f.onTouchBegin({3}, {3}).empty());
    CHECK(!f.tracked(1) && !f.tracked(2));
    CHECK(f.onDown(touch(3, 500, 500, 30), 100).send); // fingertips work again
    CHECK(f.onUp(3).send);
    // An accepted contact left stale is handed back for cancel, once.
    PalmFilter g = inked();
    CHECK(g.onDown(touch(1, 500, 500, 30), 0).send);
    std::vector<TouchContact> stale = g.onTouchBegin({2}, {2});
    CHECK(stale.size() == 1 && stale[0].id == 1);
    CHECK(!g.tracked(1));
    CHECK(!g.onMove(touch(1, 560, 500)).send);
    CHECK(g.onDown(touch(2, 500, 500, 30), 10).send);
    // Safe either way: Qt may send TouchBegin again for a second
    // finger while the first is still down (listed, not Pressed).
    // The first finger must survive untouched, moves still sending.
    PalmFilter h = inked();
    CHECK(h.onDown(touch(1, 500, 500, 30), 0).send);
    CHECK(h.onTouchBegin({1, 2}, {2}).empty()); // nothing cancelled
    CHECK(h.accepted(1) && h.tracked(1));
    CHECK(h.onMove(touch(1, 560, 500, 30)).send);
    CHECK(h.onDown(touch(2, 700, 500, 30), 10).send);
    CHECK(h.onUp(1).send && h.onUp(2).send);
    // A held id the event presses anew is a new contact on a reused
    // slot: the stale entry is cancelled and dropped, then the new
    // touch itself goes through the down path.
    PalmFilter k = inked();
    CHECK(k.onDown(touch(1, 500, 500, 30), 0).send);
    stale = k.onTouchBegin({1}, {1});
    CHECK(stale.size() == 1 && stale[0].id == 1);
    CHECK(!k.tracked(1));
    CHECK(k.onDown(touch(1, 520, 500, 30), 10).send);
}

static void testRestingPalmNeverSends()
{
    // The idle quit counts only let-through touches (pen_surface.cpp
    // keys off PalmDecision::send): a resting palm keeps sending
    // moves, and none of them may send - so none reset the idle timer.
    PalmFilter f = inked();
    f.onPenNear(true, 1000);
    CHECK(!f.onDown(touch(1, 500, 500, 60), 1010).send); // palm-sized, INK
    for (int i = 0; i < 50; ++i)
        CHECK(!f.onMove(touch(1, 500 + i, 500, 60)).send);
    f.onPenNear(false, 2000);
    CHECK(!f.onMove(touch(1, 560, 500, 60)).send); // still rejected, latched
    CHECK(!f.onUp(1).send);
    // A let-through touch sends down, moves and up - those count.
    CHECK(f.onDown(touch(2, 500, 500, 30), 5000).send);
    CHECK(f.onMove(touch(2, 520, 500, 30)).send);
    CHECK(f.onUp(2).send);
}

static void testConfig()
{
    // The settings ride in pen.conf beside pen_quiet_ms; an old file
    // without them parses to the defaults.
    PenConfig cfg;
    CHECK(cfg.palmMs == 2000);
    CHECK(cfg.palmSizePx == 48);
    std::vector<std::string> errors;
    parsePenConfig("palm_ms = 3000\npalm_size = 0\n", cfg, errors);
    CHECK(errors.empty());
    CHECK(cfg.palmMs == 3000 && cfg.palmSizePx == 0);
    PenConfig old;
    parsePenConfig("pen_quiet_ms = 400\n", old, errors);
    CHECK(old.palmMs == 2000 && old.palmSizePx == 48 && old.penQuietMs == 400);
    // The written file carries the new keys with their values.
    const std::string text = penConfigFileText(cfg);
    CHECK(text.find("palm_ms = 3000") != std::string::npos);
    CHECK(text.find("palm_size = 0") != std::string::npos);
}

int main()
{
    testFingertipsWithoutThePen();
    testPenNearInInk();
    testOutsideInkUsesPenQuiet();
    testSize();
    testPalmGrows();
    testSizeOff();
    testAcceptedThenPenArrives();
    testLatchedAcceptance();
    testFloatingButtons();
    testLostPalmRelease();
    testRestingPalmNeverSends();
    testConfig();
    if (failures) {
        printf("palm test: %d failures\n", failures);
        return 1;
    }
    printf("palm test: all passed\n");
    return 0;
}
