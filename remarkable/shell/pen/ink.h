#pragma once

// Live pen ink: drawn on the shell's own copy of the page while the pen moves,
// before the core knows about the stroke. No Qt here, so the host can test it
// (tests/ink_test.cpp). The rules are in remarkable/docs/ARCHITECTURE.md.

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

// A filled circle, as one run of pixels per row.
class Disc {
public:
    explicit Disc(int width = kPenWidth) : width_(width), run_(size_t(width))
    {
        const double r = width / 2.0;
        for (int y = 0; y < width; ++y) {
            const double dy = y + 0.5 - r;
            const double half = std::sqrt(std::max(0.0, r * r - dy * dy));
            // Pixels whose centre lies inside; every row has at least one.
            int from = int(std::ceil(r - half - 0.5)), to = int(std::floor(r + half - 0.5)) + 1;
            if (to <= from) {
                from = width / 2;
                to = from + 1;
            }
            run_[size_t(y)] = {from, to};
        }
    }
    int width() const { return width_; }

    // Darkens the page (kPageW wide) under the disc, inside clip.
    void stamp(uint8_t *page, Point c, uint8_t gray, const Box &clip) const
    {
        const int left = c.x - width_ / 2, top = c.y - width_ / 2;
        const int y0 = std::max(top, clip.y0), y1 = std::min(top + width_, clip.y1);
        for (int y = y0; y < y1; ++y) {
            const Run &run = run_[size_t(y - top)];
            const int x0 = std::max(left + run.from, clip.x0);
            const int x1 = std::min(left + run.to, clip.x1);
            uint8_t *row = page + size_t(y) * kPageW;
            for (int x = x0; x < x1; ++x)
                row[x] = std::min(row[x], gray);
        }
    }

private:
    struct Run {
        int from = 0, to = 0;
    };
    int width_;
    std::vector<Run> run_;
};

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

    // The pen touched the page. Each call returns the box that changed.
    Box down(uint8_t *page, Point p)
    {
        drawing_ = false;
        if (style_ == kStyleEraser)
            return {};
        for (const Box &r : rects_) {
            if (!r.has(p))
                continue;
            strokes_.push_back({ups_ + 1, style_, r, Disc(width_), {p}});
            ++points_;
            drawing_ = true;
            return draw(page, strokes_.back(), 0, r);
        }
        return {};
    }
    Box move(uint8_t *page, Point p)
    {
        if (!drawing_)
            return {};
        Stroke &s = strokes_.back();
        if (p.x == s.points.back().x && p.y == s.points.back().y)
            return {};
        s.points.push_back(p);
        ++points_;
        return draw(page, s, s.points.size() - 1, s.clip);
    }
    // Call for every PEN up that is sent, with or without ink.
    void up()
    {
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
            draw(page, s, 0, s.clip.cut(r));
    }
    size_t waiting() const { return strokes_.size(); }

private:
    struct Stroke {
        uint32_t id;  // the PEN up that ends it is number id
        int style;
        Box clip;
        Disc disc;
        std::vector<Point> points;
    };

    void forget(size_t i)
    {
        points_ -= strokes_[i].points.size();
        strokes_.erase(strokes_.begin() + std::ptrdiff_t(i));
    }

    // Draws s from point `from` (with the line that leads to it) to its end.
    static Box draw(uint8_t *page, const Stroke &s, size_t from, const Box &clip)
    {
        if (clip.empty())
            return {};
        const uint8_t gray = s.style == kStyleHighlighter ? kHighlighterGray : kPenGray;
        const int w = s.disc.width(), step = std::max(1, w / 4);
        Box all;
        for (size_t i = from; i < s.points.size(); ++i) {
            const Point b = s.points[i], a = i ? s.points[i - 1] : b;
            const Box part = Box{std::min(a.x, b.x) - w / 2, std::min(a.y, b.y) - w / 2,
                                 std::max(a.x, b.x) - w / 2 + w, std::max(a.y, b.y) - w / 2 + w}
                                 .cut(clip);
            if (part.empty())
                continue;
            const int dx = b.x - a.x, dy = b.y - a.y;
            const int n = (std::max(std::abs(dx), std::abs(dy)) + step - 1) / step;
            for (int k = n ? 1 : 0; k <= n; ++k)
                s.disc.stamp(page, n ? Point{a.x + dx * k / n, a.y + dy * k / n} : b, gray, part);
            all = all.join(part);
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
