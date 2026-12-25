#pragma once

// Thinning a stalled pen backlog: decisions only, no Qt, templated
// over the sample type so pen_reader.cpp (PenSnapshot) and the host
// test (its own struct) share one rule. A sample needs: bool inRange,
// touch, resync; int pressure, distance.
//
// Why: when the GUI thread stalls, pen samples pile up past
// kMaxPending (pen_reader.cpp) and the middle must go. The old rule
// dropped every sample whose neighbours were "in contact" - but the
// owner's pen reports BTN_TOUCH always, in the air too, so a whole
// stroke's interior qualified and whole strokes could vanish.
//
// Instead: keep a sample when its pressure or distance (height) has
// moved much since the last kept one, when range or touch flips, on
// a resync, and every nth of the rest - the first and last always.
// Contact decisions live on pressure/distance over time, so what
// changes much is what must survive; the rest still thins ~8x per
// pass, and publish() thins again on the next sample if still over.

#include <cstdlib>
#include <vector>

namespace folio {

constexpr int kThinPressureStep = 100; // ABS_PRESSURE since last kept
constexpr int kThinDistanceStep = 16;  // ABS_DISTANCE since last kept
constexpr size_t kThinEveryNth = 8;    // of the unchanged rest

template <typename Sample>
void thinBacklog(std::vector<Sample> &v)
{
    if (v.size() <= 2)
        return;
    std::vector<Sample> kept;
    kept.reserve(v.size());
    size_t quiet = 0; // unchanged samples passed since the last kept one
    for (size_t i = 0; i < v.size(); ++i) {
        const Sample &s = v[i];
        bool keep = i == 0 || i + 1 == v.size() || s.resync;
        if (!keep) {
            const Sample &last = kept.back();
            keep = s.inRange != v[i - 1].inRange || s.inRange != last.inRange ||
                   s.touch != v[i - 1].touch ||
                   std::abs(s.pressure - last.pressure) >= kThinPressureStep ||
                   std::abs(s.distance - last.distance) >= kThinDistanceStep;
        }
        if (keep) {
            kept.push_back(s);
            quiet = 0;
        } else if (++quiet >= kThinEveryNth) {
            kept.push_back(s);
            quiet = 0;
        }
    }
    v.swap(kept);
}

} // namespace folio
