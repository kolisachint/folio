#pragma once

// The shell/core message contract (remarkable/docs/ARCHITECTURE.md).
// Every message is 32 bytes, little-endian: eight 4-byte fields. Field 0 is
// the type; fields 1..7 are i32 and 0 when unused. Encoding is explicit byte
// by byte, so the host byte order does not matter.

#include <cstddef>
#include <cstdint>

namespace folio {

constexpr uint32_t kProtocolVersion = 1;

// Page geometry (portrait). The frame is kPageW * kPageH bytes, 8-bit gray.
constexpr int kPageW = 1404;
constexpr int kPageH = 1872;
constexpr int kPagePpi = 226;

enum MsgType : uint32_t {
    kHello = 1,      // core -> shell: version, flags
    kReady = 2,      // shell -> core: version, width, height, ppi
    kPresent = 3,    // core -> shell: seq, x, y, w, h, mode, pen ups
    kPresented = 4,  // shell -> core: seq
    kTouch = 5,      // shell -> core: phase, id, x, y, time ms
    kPen = 6,        // shell -> core: phase, x, y, pressure, time ms, x*256, y*256 (0 = whole px)
    kInk = 7,        // core -> shell: InkOn, x, y, w, h, InkStyle, width
    kQuit = 8,       // core -> shell
    kStop = 9,       // shell -> core: save and exit; the shell waits up to 5 s
    kTouchAreas = 10, // core -> shell: TouchAreasOn, x, y, w, h (buttons inside an INK area)
    kActive = 11,     // core -> shell: work without a touch (a phone transfer): not idle
    kSleep = 12,      // shell -> core: SleepReason: save and show the rest screen
    kAsleep = 13,     // core -> shell: 1 = the rest screen is presented, 0 = busy
    kWake = 14,       // shell -> core: WakeKind, seconds slept
};

// Version stays 1: types 10 to 14 are new, and an older shell ignores unknown
// types, as this shell does (core_link.cpp). It is not a new INK field
// value: LiveInk::set reads every value other than kInkMore as a new
// first area, style and width included.

// SLEEP field 1.
enum SleepReason : int32_t {
    kSleepIdle = 0,
    kSleepButton = 1,
};

// WAKE field 1.
enum WakeKind : int32_t {
    kWakeSlept = 0,
    kWakeNotSlept = 1,  // refused or failed
};

// Phases for TOUCH and PEN.
enum Phase : int32_t {
    kDown = 0,
    kMove = 1,
    kUp = 2,
    kCancel = 3,
};

// PRESENT modes.
enum PresentMode : int32_t {
    kModeContent = 0,
    kModeFullClean = 1,
    kModeFastUi = 2,
    kModeAnimation = 3,  // one step of movement; a content or full one follows
};

// HELLO field 2: PRESENT field 7 counts the PEN ups its picture holds.
constexpr int32_t kHelloPenUps = 1;
// HELLO field 2: PEN fields 6, 7 carry the place in 1/256 pixel. A core
// that does not set this gets 0 there and whole pixels, as before; a
// shell that sets it is simply ignored by an older core.
constexpr int32_t kHelloSubpixel = 2;

// INK field 1.
enum InkOn : int32_t {
    kInkOff = 0,
    kInkOnly = 1,  // this rectangle replaces those set before
    kInkMore = 2,  // one more rectangle beside them
};

// TOUCHAREAS field 1, as INK field 1.
enum TouchAreasOn : int32_t {
    kTouchAreasOff = 0,
    kTouchAreasOn = 1,  // this rectangle replaces those set before
    kTouchAreasMore = 2, // one more beside them
};
constexpr size_t kMaxTouchRects = 8; // further ones are ignored

// INK field 6.
enum InkStyle : int32_t {
    kStylePen = 0,
    kStyleHighlighter = 1,
    kStyleEraser = 2,  // the pen is reported, nothing is drawn
};

struct Msg {
    uint32_t type;
    int32_t f[7];
};

static_assert(sizeof(Msg) == 32, "contract: every message is 32 bytes");

inline void putU32(uint8_t *p, uint32_t v)
{
    p[0] = uint8_t(v);
    p[1] = uint8_t(v >> 8);
    p[2] = uint8_t(v >> 16);
    p[3] = uint8_t(v >> 24);
}

inline uint32_t getU32(const uint8_t *p)
{
    return uint32_t(p[0]) | (uint32_t(p[1]) << 8) | (uint32_t(p[2]) << 16) |
           (uint32_t(p[3]) << 24);
}

inline void encode(const Msg &m, uint8_t out[32])
{
    putU32(out, m.type);
    for (int i = 0; i < 7; ++i)
        putU32(out + 4 * (i + 1), uint32_t(m.f[i]));
}

inline Msg decode(const uint8_t in[32])
{
    Msg m{};
    m.type = getU32(in);
    for (int i = 0; i < 7; ++i)
        m.f[i] = int32_t(getU32(in + 4 * (i + 1)));
    return m;
}

inline Msg makeMsg(uint32_t type, int32_t a = 0, int32_t b = 0, int32_t c = 0,
                   int32_t d = 0, int32_t e = 0, int32_t f = 0, int32_t g = 0)
{
    Msg m{};
    m.type = type;
    m.f[0] = a;
    m.f[1] = b;
    m.f[2] = c;
    m.f[3] = d;
    m.f[4] = e;
    m.f[5] = f;
    m.f[6] = g;
    return m;
}

} // namespace folio
