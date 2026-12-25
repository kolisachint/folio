// Replay a raw pen recording through the real contact detector (contact.h)
// and print the figures pen-tune.py promises: ink time overall and in the
// recording periods sim.py used (73-100 s looks like pure hovering), stroke
// counts, short gaps between strokes, firm samples missed, and the delay
// from the start of the pressure rise to the emitted down. This is the one
// copy of the rules; pen-tune.py `replay` compiles and runs this program, so
// the Mac figures can never drift from the shell.
//
//   pen_replay FILE.bin [--touch TOUCH.bin] [KEY VALUE...]
//
// FILE.bin is raw 16-byte little-endian input_event records `<IIHHi` from
// the 32-bit tablet (evdev as read from /dev/input/event*). KEY VALUE pairs
// are pen.conf settings over the defaults, parsed by pen_config.h; a bad
// pair is an error exit, not a silent ignore. Output is key=value lines.
//
// With --touch TOUCH.bin (the pair pen-tune.py `record` writes, pen and
// pt_mt together), the touch stream is also run through the palm filter
// (palm.h) on the pen's range timeline, and every touch contact is
// printed with the verdict its down got: let through, or ignored for
// pen-near / size / beside-a-large-one, with the sizes it showed. The
// recording does not know the core's INK areas, so every touch is
// judged as if it began on the writing surface; its raw major axis is
// scaled to page pixels by the axis ranges the recording shows (the
// same shape as Qt's sizeRatio, approximately). Both streams carry
// kernel CLOCK_MONOTONIC times, so they merge by timestamp.
#include "../contact.h"
#include "../palm.h"
#include "../pen_config.h"

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <map>
#include <set>
#include <string>
#include <vector>

using namespace folio;

namespace {

uint32_t le32(const uint8_t *p)
{
    return uint32_t(p[0]) | (uint32_t(p[1]) << 8) | (uint32_t(p[2]) << 16) |
           (uint32_t(p[3]) << 24);
}
uint16_t le16(const uint8_t *p)
{
    return uint16_t(p[0]) | (uint16_t(p[1]) << 8);
}

struct Stroke {
    int64_t start = 0, lastOk = 0, emit = 0;
};

} // namespace

int main(int argc, char *argv[])
{
    if (argc < 2) {
        fprintf(stderr, "usage: pen_replay FILE.bin [--touch TOUCH.bin] [KEY VALUE...]\n");
        return 2;
    }
    const char *touchPath = nullptr;
    int firstPair = 2;
    if (argc > 3 && std::string(argv[2]) == "--touch") {
        touchPath = argv[3];
        firstPair = 4;
    }
    if ((argc - firstPair) % 2 != 0) {
        fprintf(stderr, "usage: pen_replay FILE.bin [--touch TOUCH.bin] [KEY VALUE...]\n");
        return 2;
    }
    PenConfig cfg;
    if (argc > firstPair) {
        std::string text;
        for (int i = firstPair; i < argc; i += 2)
            text += std::string(argv[i]) + " = " + argv[i + 1] + "\n";
        std::vector<std::string> errors;
        parsePenConfig(text, cfg, errors);
        for (const std::string &e : errors)
            fprintf(stderr, "pen_replay: %s\n", e.c_str());
        if (!errors.empty())
            return 2;
    }

    FILE *f = fopen(argv[1], "rb");
    if (!f) {
        fprintf(stderr, "pen_replay: cannot open %s\n", argv[1]);
        return 2;
    }
    std::vector<uint8_t> data;
    uint8_t buf[8192];
    size_t n = 0;
    while ((n = fread(buf, 1, sizeof buf, f)) > 0)
        data.insert(data.end(), buf, buf + n);
    fclose(f);

    // Decode to samples, in the shape PenReader produces on the tablet.
    std::vector<PenSample> samples;
    {
        PenSample cur;
        bool dropping = false;
        for (size_t off = 0; off + 16 <= data.size(); off += 16) {
            const uint8_t *r = data.data() + off;
            const uint32_t sec = le32(r), usec = le32(r + 4);
            const uint16_t type = le16(r + 8), code = le16(r + 10);
            const int32_t value = int32_t(le32(r + 12));
            if (type == 0 && code == 3) {  // SYN_DROPPED
                dropping = true;
                continue;
            }
            if (type == 0 && code == 0) {  // SYN_REPORT
                cur.tMs = int64_t(sec) * 1000 + int64_t(usec) / 1000;
                cur.resync = dropping;
                dropping = false;
                samples.push_back(cur);
                cur.resync = false;
                continue;
            }
            if (dropping)
                continue;
            if (type == 3) {  // EV_ABS
                switch (code) {
                case 0: cur.x = value; break;
                case 1: cur.y = value; break;
                case 24: cur.pressure = value; break;
                case 25: cur.distance = value; break;
                case 26: cur.tiltX = value; break;
                case 27: cur.tiltY = value; break;
                default: break;
                }
            } else if (type == 1) {  // EV_KEY
                switch (code) {
                case 330: cur.touch = value != 0; break;
                case 320: cur.inRange = value != 0 || cur.rubber; break;
                case 321:
                    cur.rubber = value != 0;
                    cur.inRange = cur.inRange || cur.rubber;
                    break;
                default: break;
                }
            }
        }
    }
    const size_t count = samples.size();
    if (count == 0) {
        fprintf(stderr, "pen_replay: no SYN_REPORT samples in %s\n", argv[1]);
        return 2;
    }
    const int64_t t0 = samples.front().tMs;

    // The touch recording, decoded to contacts (protocol B: slots and
    // tracking ids, what Qt's evdev handler reads). Raw values here;
    // scaling to page pixels happens once the ranges are known.
    struct TouchEvent {
        int64_t tMs = 0;
        int phase = 0; // 0 down, 1 move, 2 up
        int id = -1;
        int xRaw = 0, yRaw = 0;
        int majorRaw = -1, minorRaw = -1, pressureRaw = 0;
        int x = 0, y = 0;
        double majorPx = 0;
    };
    std::vector<TouchEvent> touches;
    if (touchPath) {
        FILE *tf = fopen(touchPath, "rb");
        if (!tf) {
            fprintf(stderr, "pen_replay: cannot open %s\n", touchPath);
            return 2;
        }
        std::vector<uint8_t> tdata;
        while ((n = fread(buf, 1, sizeof buf, tf)) > 0)
            tdata.insert(tdata.end(), buf, buf + n);
        fclose(tf);
        struct Slot {
            int trackingId = -1, lastId = -1, x = 0, y = 0, major = -1, minor = -1, pressure = 0;
            bool active = false;
        };
        std::map<int, Slot> slots;
        std::set<int> changed;
        int currentSlot = 0;
        for (size_t off = 0; off + 16 <= tdata.size(); off += 16) {
            const uint8_t *r = tdata.data() + off;
            const uint32_t sec = le32(r), usec = le32(r + 4);
            const uint16_t type = le16(r + 8), code = le16(r + 10);
            const int32_t value = int32_t(le32(r + 12));
            const int64_t tMs = int64_t(sec) * 1000 + int64_t(usec) / 1000;
            if (type == 0 && code == 0) { // SYN_REPORT
                for (int sl : changed) {
                    Slot &s = slots[sl];
                    TouchEvent e;
                    e.tMs = tMs;
                    e.id = s.active ? s.trackingId : s.lastId; // the lifted id on an up
                    e.xRaw = s.x;
                    e.yRaw = s.y;
                    e.majorRaw = s.major;
                    e.minorRaw = s.minor;
                    e.pressureRaw = s.pressure;
                    e.phase = !s.active ? 2 : e.id < 0 ? 2 : 0;
                    touches.push_back(e);
                }
                changed.clear();
                continue;
            }
            if (type != 3) // EV_ABS only
                continue;
            Slot &s = slots[currentSlot];
            switch (code) {
            case 47: // ABS_MT_SLOT
                currentSlot = value;
                break;
            case 57: // ABS_MT_TRACKING_ID
                s.trackingId = value;
                s.active = value >= 0;
                if (value >= 0)
                    s.lastId = value;
                changed.insert(currentSlot);
                break;
            case 53: s.x = value; changed.insert(currentSlot); break;
            case 54: s.y = value; changed.insert(currentSlot); break;
            case 48: s.major = value; changed.insert(currentSlot); break;
            case 49: s.minor = value; changed.insert(currentSlot); break;
            case 58: s.pressure = value; changed.insert(currentSlot); break;
            default: break;
            }
        }
        // Down/move/up per tracking id: a slot's first report with an
        // id is a down, its report with id -1 an up, the rest moves.
        // (Rebuild phase from the stream order: up events above carry
        // the lifted id, so walk and fix the phases ends-first.)
        std::map<int, bool> downNow;
        for (TouchEvent &e : touches) {
            if (e.id < 0)
                continue;
            const bool isDown = !downNow[e.id];
            // An up is the event whose slot just lost the id: the
            // decoder tagged it by the slot going inactive, kept in
            // phase=2; moves keep phase 0 here and become 1 below.
            if (e.phase == 2) {
                downNow[e.id] = false;
            } else {
                e.phase = isDown ? 0 : 1;
                downNow[e.id] = true;
            }
        }
        touches.erase(std::remove_if(touches.begin(), touches.end(),
                                     [](const TouchEvent &e) { return e.id < 0; }),
                      touches.end());
        int xLo = touches.empty() ? 0 : touches[0].xRaw, xHi = xLo;
        int yLo = touches.empty() ? 0 : touches[0].yRaw, yHi = yLo;
        for (const TouchEvent &e : touches) {
            xLo = std::min(xLo, e.xRaw);
            xHi = std::max(xHi, e.xRaw);
            yLo = std::min(yLo, e.yRaw);
            yHi = std::max(yHi, e.yRaw);
        }
        const double denom = double(xHi - xLo) + double(yHi - yLo);
        const double scale = denom > 0 ? double(kPageW + kPageH) / denom : 0.0;
        for (TouchEvent &e : touches) {
            e.x = xHi > xLo ? int(double(e.xRaw - xLo) / double(xHi - xLo) * (kPageW - 1)) : 0;
            e.y = yHi > yLo ? int(double(e.yRaw - yLo) / double(yHi - yLo) * (kPageH - 1)) : 0;
            e.majorPx = e.majorRaw > 0 ? double(e.majorRaw) * scale : 0.0;
        }
    }

    ContactDetector det;
    det.configure(cfg.contact);
    PalmFilter palm;
    palm.configure({cfg.palmMs, cfg.palmSizePx, cfg.penQuietMs});
    palm.setInkAreas({kPageBox}); // the recording cannot know the real areas
    struct LiveTouch {
        int64_t startRel = 0;
        int majorRawMax = -1, pressureRawMax = 0;
        double majorPxMax = 0;
        const char *verdict = "?";
    };
    std::map<int, LiveTouch> live;
    int touchDowns = 0, touchLetThrough = 0, touchPenNear = 0, touchSize = 0, touchBeside = 0;
    const auto closeTouch = [&](int id, int64_t endMs) {
        const auto it = live.find(id);
        if (it == live.end())
            return;
        printf("touch id=%d start_ms=%lld end_ms=%lld verdict=%s major_raw_max=%d "
               "major_px_max=%d pressure_raw_max=%d\n",
               id, (long long)it->second.startRel, (long long)(endMs - t0),
               it->second.verdict, it->second.majorRawMax, int(it->second.majorPxMax + 0.5),
               it->second.pressureRawMax);
        live.erase(it);
    };
    std::vector<Stroke> strokes;
    std::vector<char> ink(count, 0);
    bool open = false;
    Stroke cur;
    const auto closeStroke = [&] {
        strokes.push_back(cur);
        for (int64_t i = cur.start; i <= cur.lastOk && i >= 0 && size_t(i) < count; ++i)
            ink[size_t(i)] = 1;
        open = false;
    };
    // One loop in timestamp order: pen samples (detector and the palm
    // filter's clock) and touch events (the palm filter) interleaved.
    size_t si = 0, ti = 0;
    while (si < count || ti < touches.size()) {
        const bool takeTouch =
            ti < touches.size() && (si >= count || touches[ti].tMs < samples[si].tMs);
        if (takeTouch) {
            const TouchEvent &e = touches[ti++];
            TouchContact c;
            c.id = e.id;
            c.x = e.x;
            c.y = e.y;
            c.majorPx = e.majorPx;
            c.hasSize = e.majorRaw > 0;
            if (e.phase == 0) {
                const PalmDecision d = palm.onDown(c, e.tMs);
                ++touchDowns;
                LiveTouch lt;
                lt.startRel = e.tMs - t0;
                lt.majorRawMax = e.majorRaw;
                lt.majorPxMax = e.majorPx;
                lt.pressureRawMax = e.pressureRaw;
                switch (d.verdict) {
                case PalmVerdict::Accepted:
                    lt.verdict = "let-through";
                    ++touchLetThrough;
                    break;
                case PalmVerdict::RejectedPenNear:
                    lt.verdict = "ignored-pen-near";
                    ++touchPenNear;
                    break;
                case PalmVerdict::RejectedSize:
                    lt.verdict = "ignored-size";
                    ++touchSize;
                    break;
                case PalmVerdict::RejectedBesideLarge:
                    lt.verdict = "ignored-beside-large";
                    ++touchBeside;
                    break;
                default:
                    lt.verdict = "ignored";
                    break;
                }
                live[e.id] = lt;
            } else if (e.phase == 1) {
                palm.onMove(c);
                const auto it = live.find(e.id);
                if (it != live.end()) {
                    it->second.majorRawMax = std::max(it->second.majorRawMax, e.majorRaw);
                    it->second.majorPxMax = std::max(it->second.majorPxMax, e.majorPx);
                    it->second.pressureRawMax =
                        std::max(it->second.pressureRawMax, e.pressureRaw);
                }
            } else {
                palm.onUp(e.id);
                closeTouch(e.id, e.tMs);
            }
            continue;
        }
        const PenSample &s = samples[si++];
        palm.onPenNear(s.inRange, s.tMs);
        if (s.inRange)
            palm.cancelAll(); // as the shell does when the pen arrives
        const ContactEvent ev = det.feed(s);
        switch (ev.type) {
        case ContactEvent::Down:
            cur = Stroke{ev.firstSeq, ev.seq, ev.seq};
            open = true;
            break;
        case ContactEvent::Move:
            if (open)
                cur.lastOk = ev.seq;
            break;
        case ContactEvent::Up:
            if (open)
                closeStroke();
            break;
        case ContactEvent::None:
            break;
        }
    }
    if (open)
        closeStroke();
    if (touchPath) {
        const int64_t lastT = touches.empty() ? t0 : touches.back().tMs;
        for (const auto &kv : live)
            closeTouch(kv.first, lastT);
        printf("touch_note=all touches judged inside the INK areas; major scaled by "
               "the axis ranges in the recording (approx)\n");
        printf("touch_contacts=%d\n", touchDowns);
        printf("touch_let_through=%d\n", touchLetThrough);
        printf("touch_ignored_pen_near=%d\n", touchPenNear);
        printf("touch_ignored_size=%d\n", touchSize);
        printf("touch_ignored_beside_large=%d\n", touchBeside);
    }

    const auto inkSeconds = [&](int64_t aMs, int64_t bMs) {
        double sec = 0;
        for (size_t i = 1; i < count; ++i) {
            const int64_t rel = samples[i].tMs - t0;
            if (rel >= aMs && rel < bMs && ink[i])
                sec += double(samples[i].tMs - samples[i - 1].tMs) / 1000.0;
        }
        return sec;
    };

    int64_t firm = 0, missedFirm = 0;
    for (size_t i = 0; i < count; ++i) {
        const PenSample &s = samples[i];
        if (s.inRange && s.pressure >= 4000 && s.distance <= 14) {
            ++firm;
            if (!ink[i])
                ++missedFirm;
        }
    }
    int gaps40 = 0, gaps250 = 0;
    for (size_t i = 1; i < strokes.size(); ++i) {
        const int64_t gap =
            samples[size_t(strokes[i].start)].tMs - samples[size_t(strokes[i - 1].lastOk)].tMs;
        if (gap < 40)
            ++gaps40;
        else if (gap <= 250)
            ++gaps250;
    }
    std::vector<int64_t> delays;
    for (const Stroke &st : strokes) {
        int64_t j = st.emit;
        while (j > 0 && samples[size_t(j - 1)].pressure < samples[size_t(j)].pressure + 3 &&
               samples[size_t(st.emit)].tMs - samples[size_t(j)].tMs < 100)
            --j;
        delays.push_back(samples[size_t(st.emit)].tMs - samples[size_t(j)].tMs);
    }
    std::sort(delays.begin(), delays.end());
    const int64_t delayMed = delays.empty() ? 0 : delays[delays.size() / 2];
    const int64_t delayP90 =
        delays.empty() ? 0 : delays[std::min(delays.size() - 1, delays.size() * 9 / 10)];

    printf("samples=%zu\n", count);
    printf("duration_s=%.3f\n", double(samples.back().tMs - t0) / 1000.0);
    printf("ink_s=%.3f\n", inkSeconds(0, INT64_MAX));
    printf("strokes=%zu\n", strokes.size());
    printf("gaps_lt40ms=%d\n", gaps40);
    printf("gaps_40_250ms=%d\n", gaps250);
    printf("firm_samples=%lld\n", (long long)firm);
    printf("missed_firm=%lld\n", (long long)missedFirm);
    printf("delay_ms_median=%lld\n", (long long)delayMed);
    printf("delay_ms_p90=%lld\n", (long long)delayP90);
    // The periods used since the first simulation of this recording. 73-100 s
    // looks like pure hovering (verify with the owner); the rest are writing.
    static const struct {
        const char *name;
        int64_t a, b;
    } periods[] = {{"0_3", 0, 3000},       {"17_34", 17000, 34000}, {"35_41", 35000, 41000},
                   {"41_60", 41000, 60000}, {"60_73", 60000, 73000}, {"73_100", 73000, 100000},
                   {"100_112", 100000, 112000}, {"120_145", 120000, 145000}};
    for (const auto &p : periods) {
        if (samples.back().tMs - t0 < p.a)
            continue;
        printf("period_%s_ink_s=%.3f\n", p.name, inkSeconds(p.a, p.b));
        int64_t inPeriod = 0;
        for (const Stroke &st : strokes) {
            const int64_t rel = samples[size_t(st.start)].tMs - t0;
            if (rel >= p.a && rel < p.b)
                ++inPeriod;
        }
        printf("period_%s_strokes=%lld\n", p.name, (long long)inPeriod);
    }
    return 0;
}
