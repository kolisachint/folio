// Replay a raw pen recording through the real contact detector (contact.h)
// and print the figures pen-tune.py promises: ink time overall and in the
// recording periods sim.py used (73-100 s looks like pure hovering), stroke
// counts, short gaps between strokes, firm samples missed, and the delay
// from the start of the pressure rise to the emitted down. This is the one
// copy of the rules; pen-tune.py `replay` compiles and runs this program, so
// the Mac figures can never drift from the shell.
//
//   pen_replay FILE.bin [KEY VALUE...]
//
// FILE.bin is raw 16-byte little-endian input_event records `<IIHHi` from
// the 32-bit tablet (evdev as read from /dev/input/event*). KEY VALUE pairs
// are pen.conf settings over the defaults, parsed by pen_config.h; a bad
// pair is an error exit, not a silent ignore. Output is key=value lines.
#include "../contact.h"
#include "../pen_config.h"

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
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
    if (argc < 2 || argc % 2 != 0) {
        fprintf(stderr, "usage: pen_replay FILE.bin [KEY VALUE...]\n");
        return 2;
    }
    PenConfig cfg;
    if (argc > 2) {
        std::string text;
        for (int i = 2; i < argc; i += 2)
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

    ContactDetector det;
    det.configure(cfg.contact);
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
    for (const PenSample &s : samples) {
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
