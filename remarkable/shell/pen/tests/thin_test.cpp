// Host test for pen_thin.h (no Qt, no tablet):
//   sh remarkable/shell/pen/tests/thin-test.sh
#include "../pen_thin.h"

#include <algorithm>
#include <cstdio>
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

// The fields thinBacklog reads; x carries the original index.
struct Sample {
    bool inRange = true;
    bool touch = true; // the owner's pen: always set, air included
    bool resync = false;
    int pressure = 3700;
    int distance = 30;
    int x = 0;
};

static std::vector<Sample> flat(int n)
{
    std::vector<Sample> v;
    for (int i = 0; i < n; ++i) {
        Sample s;
        s.x = i;
        v.push_back(s);
    }
    return v;
}

static bool keptX(const std::vector<Sample> &v, int x)
{
    return std::any_of(v.begin(), v.end(), [&](const Sample &s) { return s.x == x; });
}

int main()
{
    { // Nothing to thin.
        std::vector<Sample> empty;
        thinBacklog(empty);
        CHECK(empty.empty());
        std::vector<Sample> one = flat(1);
        thinBacklog(one);
        CHECK(one.size() == 1);
        std::vector<Sample> two = flat(2);
        thinBacklog(two);
        CHECK(two.size() == 2);
    }
    { // Flat backlog (hover, BTN_TOUCH always 1): thinned ~8x, first
      // and last kept - not dropped wholesale as the old interior
      // rule dropped it (every neighbour pair read "in contact").
        std::vector<Sample> v = flat(100);
        thinBacklog(v);
        CHECK(v.size() == 14); // 0, 8, 16, ..., 96 and the last, 99
        CHECK(v.front().x == 0 && v.back().x == 99);
        CHECK(keptX(v, 48) && keptX(v, 64)); // the stroke's shape survives
    }
    { // A whole stroke in the backlog (touch always 1, x sweeping):
      // middle samples survive by the nth rule, ends always.
        std::vector<Sample> v = flat(200);
        thinBacklog(v);
        CHECK(v.size() > 2);
        CHECK(v.front().x == 0 && v.back().x == 199);
        CHECK(keptX(v, 104)); // every 8th of the flat run
    }
    { // Pressure moving much since the last kept sample: kept densely.
        std::vector<Sample> v = flat(100);
        for (int i = 0; i < 100; ++i)
            v[size_t(i)].pressure = 3700 + i * 60; // +60/sample, >100 every 2
        thinBacklog(v);
        CHECK(v.size() >= 40);
        CHECK(v.back().x == 99);
    }
    { // A distance (height) jump is kept at once, not at the nth sample.
        std::vector<Sample> v = flat(100);
        v[50].distance = 60; // +30 since the last kept
        thinBacklog(v);
        CHECK(keptX(v, 50));
    }
    { // Range and touch edges and resyncs are kept.
        std::vector<Sample> v = flat(120);
        v[40].inRange = false;
        v[70].touch = false;
        v[90].resync = true;
        thinBacklog(v);
        CHECK(keptX(v, 40));
        CHECK(keptX(v, 70));
        CHECK(keptX(v, 90));
    }
    { // Thinning again (still over the bound on the next publish)
        // thins what remains and still keeps first/last.
        std::vector<Sample> v = flat(1000);
        thinBacklog(v);
        const size_t once = v.size();
        thinBacklog(v);
        CHECK(v.size() < once);
        CHECK(v.front().x == 0 && v.back().x == 999);
    }
    printf(failures ? "thin test: %d failed\n" : "thin test: all passed\n", failures);
    return failures ? 1 : 0;
}
