#pragma once

// Live pen ink: drawn on the shell's own copy of the page while the pen moves,
// before the core knows about the stroke. No Qt here, so the host can test it
// (tests/ink_test.cpp). The rules are in remarkable/docs/ARCHITECTURE.md.
//
// Places are sub-pixel (1/256 px): the digitiser is about eleven codes per
// pixel, and whole-pixel places stair-step visibly, which was the jank the
// owner saw. Each stroke's places go through the same one-euro filter the
// core keeps its stored points with (crates/folio-remarkable/src/ink.rs,
// `Smooth`: identical constants and arithmetic shape), so the live line and
// the finished stroke are the same points. Segments are laid with the same
// coverage ramp the core's capsule uses (full inside radius-1/2, none past
// radius+1/2), anti-aliased, never lighter: a joint drawn twice is the same
// as once, and the line does not change its shape when the pen lifts and
// the core draws it for keeps. On lifting, the line is finished to the
// pen's true last place, past the filter's lag.

#include "protocol.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <vector>

namespace folio {

constexpr int kPenWidth = 4;           // INK width 0, style pen
constexpr int kHighlighterWidth = 36;  // INK width 0, style highlighter
constexpr int kMaxInkWidth = 200;
constexpr uint8_t kPenGray = 0;
constexpr uint8_t kHighlighterGray = 187;
constexpr size_t kMaxInkRects = 4;
// Finished strokes wait here until a PRESENT holds them. Past this many points
// the oldest are forgotten; they stay on the page until something covers them.
constexpr size_t kMaxInkPoints = 20000;

struct Point {
    int x = 0, y = 0;
};

// A place in 1/256 pixel.
struct FPoint {
    int32_t x = 0, y = 0;
    bool operator==(const FPoint &o) const { return x == o.x && y == o.y; }
    bool operator!=(const FPoint &o) const { return !(*this == o); }
};

inline FPoint toFixed(Point p) { return {p.x * 256, p.y * 256}; }

// The whole pixel a fixed place rounds to.
inline Point toPixel(FPoint p)
{
    const auto px = [](int32_t v) {
        // floor((v + 128) / 256), also for negative v.
        int32_t n = v + 128;
        return n >= 0 ? n / 256 : -((-n + 255) / 256);
    };
    return {px(p.x), px(p.y)};
}

// One-euro smoothing of one axis, in pixels. Mirrors `Smooth` in
// crates/folio-remarkable/src/ink.rs exactly (same constants, same
// clamps): the shell draws what the core will store.
constexpr double kSmoothMinCutoff = 12.0;  // Hz at rest
constexpr double kSmoothBeta = 0.25;       // added Hz per px/s
constexpr double kSmoothDCutoff = 20.0;    // Hz, speed estimate

inline double smoothAlpha(double cutoffHz, double dt)
{
    const double tau = 1.0 / (2.0 * 3.141592653589793 * cutoffHz);
    return 1.0 / (1.0 + tau / dt);
}

struct SmoothAxis {
    double hat = 0.0, dhat = 0.0, prev = 0.0;
    int64_t lastMs = 0;
    bool started = false;

    double push(double v, int64_t tMs)
    {
        if (!started) {
            started = true;
            hat = prev = v;
            dhat = 0.0;
            lastMs = tMs;
            return v;
        }
        const int64_t span = tMs - lastMs;
        if (span > 60000) {
            hat = v;
            dhat = 0.0;
        } else {
            const double dt = std::clamp(span / 1000.0, 0.0005, 0.05);
            const double dv = (v - prev) / dt;
            const double ad = smoothAlpha(kSmoothDCutoff, dt);
            dhat = ad * dv + (1.0 - ad) * dhat;
            const double cut = kSmoothMinCutoff + kSmoothBeta * std::abs(dhat);
            const double a = smoothAlpha(cut, dt);
            hat = a * v + (1.0 - a) * hat;
        }
        prev = v;
        lastMs = tMs;
        return hat;
    }
};

// A rectangle in page pixels; x1 and y1 are the first ones outside.
struct Box {
    int x0 = 0, y0 = 0, x1 = 0, y1 = 0;
    bool empty() const { return x1 <= x0 || y1 <= y0; }
    bool has(Point p) const { return p.x >= x0 && p.x < x1 && p.y >= y0 && p.y < y1; }
    Box cut(const Box &o) const
    {
        const Box b{std::max(x0, o.x0), std::max(y0, o.y0), std::min(x1, o.x1),
                    std::min(y1, o.y1)};
        return b.empty() ? Box{} : b;
    }
    Box join(const Box &o) const
    {
        if (empty())
            return o;
        if (o.empty())
            return *this;
        return {std::min(x0, o.x0), std::min(y0, o.y0), std::max(x1, o.x1), std::max(y1, o.y1)};
    }
};

constexpr Box kPageBox{0, 0, kPageW, kPageH};

class LiveInk {
public:
    // The INK message.
    void set(int on, int x, int y, int w, int h, int style, int width)
    {
        if (on != kInkMore) {
            rects_.clear();
            style_ = style == kStyleHighlighter || style == kStyleEraser ? style : kStylePen;
            width_ = std::clamp(width, 0, kMaxInkWidth);
            if (width_ == 0)
                width_ = style_ == kStyleHighlighter ? kHighlighterWidth : kPenWidth;
        }
        // 64-bit sums: the numbers come from the other program.
        const auto at = [](int64_t v, int most) { return int(std::clamp<int64_t>(v, 0, most)); };
        const Box r{at(x, kPageW), at(y, kPageH), at(int64_t(x) + w, kPageW),
                    at(int64_t(y) + h, kPageH)};
        if (on != kInkOff && !r.empty() && rects_.size() < kMaxInkRects)
            rects_.push_back(r);
    }
    bool on() const { return !rects_.empty(); }
    int style() const { return style_; }
    int width() const { return width_; }
    const std::vector<Box> &rects() const { return rects_; }

    // Does the core count PEN ups in its PRESENTs (HELLO field 2)? If not, a
    // PRESENT replaces every finished stroke, as in the first version.
    void setCounted(bool counted) { counted_ = counted; }
    bool counted() const { return counted_; }

    // The core connected (HELLO) and counts PEN ups from 0. Ups counted
    // here before it was there were never sent (core_link send drops
    // them with no client), so the core's count would lag for ever
    // and the newest stroke would be redrawn on another page. Restart
    // the count and drop strokes the core never saw.
    void coreConnected()
    {
        strokes_.clear();
        points_ = 0;
        ups_ = 0;
        drawing_ = false;
    }

    // The pen touched the page at a sub-pixel place, kernel time `tMs`.
    // Each call returns the box that changed.
    Box down(uint8_t *page, FPoint p, int64_t tMs)
    {
        drawing_ = false;
        if (style_ == kStyleEraser)
            return {};
        for (const Box &r : rects_) {
            if (!r.has(toPixel(p)))
                continue;
            Stroke s;
            s.id = ups_ + 1;
            s.style = style_;
            s.width = width_; // kept with the stroke: a later INK
                              // width change must not redraw it wider
            s.clip = r;
            s.points.push_back(filter(s, p, tMs));
            s.rawLast = p;
            strokes_.push_back(std::move(s));
            ++points_;
            drawing_ = true;
            return drawFrom(page, strokes_.back(), 0, r);
        }
        return {};
    }
    Box down(uint8_t *page, Point p, int64_t tMs = 0) { return down(page, toFixed(p), tMs); }

    Box move(uint8_t *page, FPoint p, int64_t tMs)
    {
        if (!drawing_)
            return {};
        Stroke &s = strokes_.back();
        s.rawLast = p;
        const FPoint f = filter(s, p, tMs);
        if (f == s.points.back())
            return {};
        const Box box = segment(page, s, s.points.back(), f, s.clip);
        s.points.push_back(f);
        ++points_;
        return box;
    }
    Box move(uint8_t *page, Point p, int64_t tMs = 0) { return move(page, toFixed(p), tMs); }

    // The pen lifted; `page` is finished to its true last place. Call for
    // every PEN up that is sent, with or without ink.
    void up(uint8_t *page)
    {
        if (drawing_ && !strokes_.empty()) {
            Stroke &s = strokes_.back();
            if (s.rawLast != s.points.back()) {
                segment(page, s, s.points.back(), s.rawLast, s.clip);
                s.points.push_back(s.rawLast);
                ++points_;
            }
        }
        ++ups_;
        drawing_ = false;
        while (points_ > kMaxInkPoints && !strokes_.empty())
            forget(0);
    }

    // A PRESENT was copied into the page. Its picture holds the first `ups`
    // strokes; later ones go back on top, so a fast hand never sees a stroke
    // vanish and return.
    void presented(uint8_t *page, const Box &r, uint32_t ups)
    {
        for (size_t i = strokes_.size(); i-- > 0;) {
            const bool now = drawing_ && i + 1 == strokes_.size();
            if (!now && (!counted_ || int32_t(strokes_[i].id - ups) <= 0))
                forget(i);
        }
        for (const Stroke &s : strokes_)
            drawFrom(page, s, 0, s.clip.cut(r));
    }
    size_t waiting() const { return strokes_.size(); }

private:
    struct Stroke {
        uint32_t id = 0;  // the PEN up that ends it is number id
        int style = kStylePen;
        int width = kPenWidth;  // width_ at down; segment() draws with this
        Box clip;
        std::vector<FPoint> points;  // filtered places
        FPoint rawLast;              // last raw place (for the finish on up)
        SmoothAxis smoothX, smoothY;
    };

    // The filtered place for a raw one (the filter belongs to the stroke:
    // a new pen-down starts it over, as in the core).
    static FPoint filter(Stroke &s, FPoint raw, int64_t tMs)
    {
        const double fx = s.smoothX.push(raw.x / 256.0, tMs);
        const double fy = s.smoothY.push(raw.y / 256.0, tMs);
        return {int32_t(std::llround(fx * 256.0)), int32_t(std::llround(fy * 256.0))};
    }

    void forget(size_t i)
    {
        points_ -= strokes_[i].points.size();
        strokes_.erase(strokes_.begin() + std::ptrdiff_t(i));
    }

    // One anti-aliased segment, round-ended, never lighter: full strength
    // within radius-1/2 of the line, fading over the outer pixel, exactly
    // the core's capsule coverage. Returns the box it may have touched.
    Box segment(uint8_t *page, const Stroke &s, FPoint a, FPoint b, const Box &clip) const
    {
        const uint8_t gray = s.style == kStyleHighlighter ? kHighlighterGray : kPenGray;
        const double half = s.width / 2.0;
        const double ax = a.x / 256.0, ay = a.y / 256.0, bx = b.x / 256.0, by = b.y / 256.0;
        const Box box{int(std::floor(std::min(ax, bx) - half)) - 1,
                      int(std::floor(std::min(ay, by) - half)) - 1,
                      int(std::ceil(std::max(ax, bx) + half)) + 1,
                      int(std::ceil(std::max(ay, by) + half)) + 1};
        const Box area = box.cut(clip);
        if (area.empty())
            return {};
        const double depth = 255.0 - gray;
        const double dx = bx - ax, dy = by - ay;
        const double len2 = dx * dx + dy * dy;
        for (int y = area.y0; y < area.y1; ++y) {
            const double cy = y + 0.5;
            uint8_t *row = page + size_t(y) * kPageW;
            for (int x = area.x0; x < area.x1; ++x) {
                const double px = x + 0.5 - ax, py = cy - ay;
                const double t = len2 > 0.0 ? std::clamp((px * dx + py * dy) / len2, 0.0, 1.0) : 0.0;
                const double d = std::hypot(px - dx * t, py - dy * t);
                const double cover = std::clamp(half + 0.5 - d, 0.0, 1.0);
                if (cover > 0.0) {
                    const uint8_t v = uint8_t(255.0 - cover * depth);
                    row[x] = std::min(row[x], v);
                }
            }
        }
        return area;
    }

    // Draws s from point `from` to its end (a dot at `from` 0).
    Box drawFrom(uint8_t *page, const Stroke &s, size_t from, const Box &clip) const
    {
        if (clip.empty() || s.points.empty())
            return {};
        Box all;
        const size_t begin = from == 0 ? 0 : from - 1;
        for (size_t i = begin; i < s.points.size(); ++i) {
            const FPoint a = s.points[i];
            const FPoint b = i + 1 < s.points.size() ? s.points[i + 1] : a;
            all = all.join(segment(page, s, a, b, clip));
            if (i + 1 >= s.points.size())
                break;
        }
        return all;
    }

    std::vector<Box> rects_;
    int style_ = kStylePen;
    int width_ = kPenWidth;
    bool counted_ = false;
    bool drawing_ = false;
    uint32_t ups_ = 0;
    std::vector<Stroke> strokes_;
    size_t points_ = 0;
};

} // namespace folio
