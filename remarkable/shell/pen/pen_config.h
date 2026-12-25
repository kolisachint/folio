#pragma once

// Every pen and writing setting in one plain-text file, `state/pen.conf`
// under the --root folder: one `key = value` per line, `#` comments. Folio
// writes the file with all keys and defaults when it is missing, reads it at
// start-up and again whenever it changes (page_view.cpp watches its mtime
// about once a second), so tuning needs no rebuild and no restart. The Mac
// side edits it with remarkable/scripts/pen-tune.py (`show`, `set`, `reset`).
//
// Rules: a missing file means defaults. An unknown key, a malformed line or
// an out-of-range value is reported in the returned errors (the caller logs
// each once per load) and the last good value is kept; nothing here crashes
// or refuses to run. Command-line options that exist today (--pen-down etc.)
// win over the file; the caller applies them after loading.
//
// No Qt here, so the host test and the replay tool share this parser.
// remarkable/scripts/pen-tune.py mirrors the key table below for its own
// validation; the shell stays authoritative and keeps the last good value
// when the two ever disagree, so keep them in step when adding a key.

#include "contact.h"

#include <cctype>
#include <string>
#include <vector>

namespace folio {

struct PenConfig {
    ContactConfig contact;
    int penQuietMs = 500;            // no new touch downs this long after the pen left
    int palmMs = 2000;               // in an INK area: pen near this long, no touch downs (palm.h)
    int palmSizePx = 48;             // in an INK area: major diameter over this (page px) is a palm;
                                     // 0 = off. (verify: no fingertip/palm recording yet)
    int penWidthDefault = 0;         // INK width 0 for the pen; 0 = the core's 4
    int highlighterWidthDefault = 0; // INK width 0 for the highlighter; 0 = 36
    // Nib widths in thousandths of a millimetre. Read by the Rust core,
    // which owns the same file; the shell only carries these through (it
    // neither uses them nor logs them as unknown). Missing keys in an older
    // pen.conf simply stay at these defaults.
    int nib1Milli = 500;         // nib_1_mm
    int nib2Milli = 600;         // nib_2_mm
    int nib3Milli = 800;         // nib_3_mm
    int highlighterMilli = 6100; // highlighter_mm
    // All three are used (pen_surface.cpp applyPenConfig): screenModes
    // enables the EPScreenModeItems, settleMs arms the settle timer,
    // traceInk turns on ink timing logs.
    bool screenModes = true;   // screen_modes: map PRESENT modes to refresh modes
    int settleMs = 1500;       // settle_ms: pen away this long before a slow clean refresh
    bool traceInk = false;     // trace_ink: log ink timing
};

enum class PenKeyKind { Int, Bool, ContactMode, Decimal };
// Decimal values are stored in thousandths (the Int accessors carry them);
// lo/hi in the spec are thousandths too.

struct PenKeySpec {
    const char *key;
    PenKeyKind kind;
    int lo, hi;         // Int range; unused for Bool/ContactMode
    const char *help;   // one line, also written into the file as a comment
};

inline const std::vector<PenKeySpec> &penKeySpecs()
{
    static const std::vector<PenKeySpec> specs = {
        {"contact", PenKeyKind::ContactMode, 0, 0,
         "contact: rise | height. rise = pressure rise over a tracked hover baseline "
         "(the owner's pen); height = the old pressure+distance thresholds"},
        {"rise_threshold", PenKeyKind::Int, 1, 2000,
         "rise_threshold: rise over the baseline that means contact down"},
        {"fall_threshold", PenKeyKind::Int, 0, 2000,
         "fall_threshold: rise under this ends contact (must be < rise_threshold)"},
        {"peak_fall_pct", PenKeyKind::Int, 0, 90,
         "peak_fall_pct: contact also ends when the rise falls under this percent of "
         "the stroke's peak rise (0 = off; covers a hover baseline that warmed up "
         "during the stroke)"},
        {"saturated_pressure", PenKeyKind::Int, 0, 4095,
         "saturated_pressure: at/above this filtered pressure is contact at once, "
         "even with no baseline or confirm samples"},
        {"rise_dist_down", PenKeyKind::Int, 0, 255,
         "rise_dist_down: ABS_DISTANCE at or under this for a rise-mode down"},
        {"rise_dist_up", PenKeyKind::Int, 0, 255,
         "rise_dist_up: ABS_DISTANCE at or under this keeps rise-mode contact "
         "(rise_dist_down <= rise_dist_up <= reset_distance)"},
        {"reset_distance", PenKeyKind::Int, 0, 255,
         "reset_distance: past this distance the hover baseline is dropped"},
        {"height_corr", PenKeyKind::Int, -20, 20,
         "height_corr: added to the pressure per unit of ABS_DISTANCE before the "
         "baseline maths (0 = off; the recording wants 0)"},
        {"baseline_fall_ms", PenKeyKind::Int, 1, 1000,
         "baseline_fall_ms: baseline time constant falling to a lower pressure"},
        {"baseline_rise_ms", PenKeyKind::Int, 1, 20000,
         "baseline_rise_ms: baseline time constant rising while not in contact"},
        {"backfill_ms", PenKeyKind::Int, 0, 200,
         "backfill_ms: a stroke starts at most this long before its down was sure (more = "
         "fuller starts, less = fewer hooks from the air)"},
        {"early_rise", PenKeyKind::Int, 0, 2000,
         "early_rise: a smaller rise that already means contact, only right after a stroke or on the glass (0 = off)"},
        {"early_after_up_ms", PenKeyKind::Int, 0, 5000,
         "early_after_up_ms: early_rise counts this long after the last stroke"},
        {"early_dist", PenKeyKind::Int, 0, 255,
         "early_dist: ... with ABS_DISTANCE at or under this"},
        {"near_dist", PenKeyKind::Int, 0, 255,
         "near_dist: early_rise also counts with ABS_DISTANCE at or under this"},
        {"near_ms", PenKeyKind::Int, 0, 500,
         "near_ms: ... for at least this long"},
        {"near_rise", PenKeyKind::Int, 0, 2000,
         "near_rise: the on-the-glass gate above needs this rise (0 = early_rise; "
         "try 100-110 if a resting pen draws after a pause)"},
        {"sat_dist", PenKeyKind::Int, 0, 255,
         "sat_dist: saturated_pressure alone means contact only at ABS_DISTANCE "
         "at or under this (16 = off)"},
        {"glass_fall", PenKeyKind::Int, 0, 2000,
         "glass_fall: a stroke on the glass (glass_dist) ends only when the rise falls under this: fewer cut letters, longer stroke ends (0 = off; try 30)"},
        {"glass_dist", PenKeyKind::Int, 0, 255,
         "glass_dist: ABS_DISTANCE at or under this counts as on the glass for glass_fall"},
        {"glass_hold", PenKeyKind::Int, 0, 2000,
         "glass_hold: on the glass, samples under the normal fall line but at/above "
         "this are held (stroke stays alive, nothing drawn) instead of ending it: "
         "light dips survive, lift-off decays draw no tail (0 = off; try 30)"},
        {"glass_hold_ms", PenKeyKind::Int, 0, 60000,
         "glass_hold_ms: a glass hold lasts at most this long"},
        {"bridge_ms", PenKeyKind::Int, 0, 500,
         "bridge_ms: contact gaps under this do not end the stroke"},
        {"confirm_samples", PenKeyKind::Int, 1, 20,
         "confirm_samples: consecutive hit samples before a down (saturation skips)"},
        {"median_filter", PenKeyKind::Bool, 0, 1,
         "median_filter: 1 = median-of-3 pressure filter on"},
        {"require_touch", PenKeyKind::Bool, 0, 1,
         "require_touch: 1 = BTN_TOUCH must be set for contact (healthy pens; the "
         "owner's pen always sets it)"},
        {"pen_down", PenKeyKind::Int, 0, 4095,
         "pen_down: height mode pressure for down (must be > pen_up)"},
        {"pen_up", PenKeyKind::Int, 0, 4095,
         "pen_up: height mode pressure under which contact ends"},
        {"dist_down", PenKeyKind::Int, 0, 255,
         "dist_down: height mode ABS_DISTANCE for down (must be <= dist_up)"},
        {"dist_up", PenKeyKind::Int, 0, 255,
         "dist_up: height mode ABS_DISTANCE that keeps contact"},
        {"pen_quiet_ms", PenKeyKind::Int, 0, 5000,
         "pen_quiet_ms: no new touch downs while the pen is in range and for this "
         "long after it leaves, outside the INK areas (bars, buttons)"},
        {"palm_ms", PenKeyKind::Int, 0, 10000,
         "palm_ms: inside an INK area, a touch that begins while the pen is in range "
         "or within this long after is ignored for its whole life (zoom only when the "
         "pen is away)"},
        {"palm_size", PenKeyKind::Int, 0, 1000,
         "palm_size: inside an INK area, a contact with a major diameter over this many "
         "page pixels is a palm and is ignored (likewise any second contact beside it); "
         "0 = off (verify: Qt reports the major axis only, scaled; recording to come)"},
        {"pen_width_default", PenKeyKind::Int, 0, 200,
         "pen_width_default: pen width when the core sends INK width 0; 0 = core default (4). "
         "Widths the core sends (e.g. after zoom) are not touched"},
        {"highlighter_width_default", PenKeyKind::Int, 0, 200,
         "highlighter_width_default: like pen_width_default for the highlighter; 0 = 36"},
        {"nib_1_mm", PenKeyKind::Decimal, 100, 3000,
         "nib_1_mm: nib width for tool 1 in mm, read by the core (the shell does not use it)"},
        {"nib_2_mm", PenKeyKind::Decimal, 100, 3000,
         "nib_2_mm: nib width for tool 2 in mm, read by the core"},
        {"nib_3_mm", PenKeyKind::Decimal, 100, 3000,
         "nib_3_mm: nib width for tool 3 in mm, read by the core"},
        {"highlighter_mm", PenKeyKind::Decimal, 500, 30000,
         "highlighter_mm: highlighter width in mm, read by the core"},
        {"screen_modes", PenKeyKind::Bool, 0, 1,
         "screen_modes: 1 = the panel's fast modes for ink and movements (0 counts from "
         "the next start)"},
        {"settle_ms", PenKeyKind::Int, 0, 60000,
         "settle_ms: pen away this long before the ink is refreshed once, cleanly "
         "(0 = never)"},
        {"trace_ink", PenKeyKind::Bool, 0, 1,
         "trace_ink: 1 = log how long ink takes, at each pen up"},
    };
    return specs;
}

inline const PenKeySpec *findPenKey(const std::string &key)
{
    for (const PenKeySpec &sp : penKeySpecs())
        if (key == sp.key)
            return &sp;
    return nullptr;
}

// Int/bool access by key name; the parser and the file writer share these.
inline bool penConfigGetInt(const PenConfig &c, const std::string &key, int &out)
{
    const ContactConfig &k = c.contact;
    if (key == "rise_threshold") out = k.rise;
    else if (key == "fall_threshold") out = k.fall;
    else if (key == "peak_fall_pct") out = k.peakFallPct;
    else if (key == "saturated_pressure") out = k.saturated;
    else if (key == "rise_dist_down") out = k.distDown;
    else if (key == "rise_dist_up") out = k.distUp;
    else if (key == "reset_distance") out = k.resetDistance;
    else if (key == "height_corr") out = k.heightCorr;
    else if (key == "baseline_fall_ms") out = k.baselineFallMs;
    else if (key == "baseline_rise_ms") out = k.baselineRiseMs;
    else if (key == "bridge_ms") out = k.bridgeMs;
    else if (key == "glass_fall") out = k.glassFall;
    else if (key == "glass_dist") out = k.glassDist;
    else if (key == "glass_hold") out = k.glassHold;
    else if (key == "glass_hold_ms") out = k.glassHoldMs;
    else if (key == "early_rise") out = k.earlyRise;
    else if (key == "early_after_up_ms") out = k.earlyAfterUpMs;
    else if (key == "early_dist") out = k.earlyDist;
    else if (key == "near_dist") out = k.nearDist;
    else if (key == "near_ms") out = k.nearMs;
    else if (key == "near_rise") out = k.nearRise;
    else if (key == "sat_dist") out = k.satDist;
    else if (key == "backfill_ms") out = k.backfillMs;
    else if (key == "confirm_samples") out = k.confirmSamples;
    else if (key == "pen_down") out = k.heightPenDown;
    else if (key == "pen_up") out = k.heightPenUp;
    else if (key == "dist_down") out = k.heightDistDown;
    else if (key == "dist_up") out = k.heightDistUp;
    else if (key == "pen_quiet_ms") out = c.penQuietMs;
    else if (key == "palm_ms") out = c.palmMs;
    else if (key == "palm_size") out = c.palmSizePx;
    else if (key == "pen_width_default") out = c.penWidthDefault;
    else if (key == "highlighter_width_default") out = c.highlighterWidthDefault;
    else if (key == "nib_1_mm") out = c.nib1Milli;
    else if (key == "nib_2_mm") out = c.nib2Milli;
    else if (key == "nib_3_mm") out = c.nib3Milli;
    else if (key == "highlighter_mm") out = c.highlighterMilli;
    else if (key == "settle_ms") out = c.settleMs;
    else return false;
    return true;
}

inline bool penConfigSetInt(PenConfig &c, const std::string &key, int v)
{
    ContactConfig &k = c.contact;
    if (key == "rise_threshold") k.rise = v;
    else if (key == "fall_threshold") k.fall = v;
    else if (key == "peak_fall_pct") k.peakFallPct = v;
    else if (key == "saturated_pressure") k.saturated = v;
    else if (key == "rise_dist_down") k.distDown = v;
    else if (key == "rise_dist_up") k.distUp = v;
    else if (key == "reset_distance") k.resetDistance = v;
    else if (key == "height_corr") k.heightCorr = v;
    else if (key == "baseline_fall_ms") k.baselineFallMs = v;
    else if (key == "baseline_rise_ms") k.baselineRiseMs = v;
    else if (key == "bridge_ms") k.bridgeMs = v;
    else if (key == "glass_fall") k.glassFall = v;
    else if (key == "glass_dist") k.glassDist = v;
    else if (key == "glass_hold") k.glassHold = v;
    else if (key == "glass_hold_ms") k.glassHoldMs = v;
    else if (key == "early_rise") k.earlyRise = v;
    else if (key == "early_after_up_ms") k.earlyAfterUpMs = v;
    else if (key == "early_dist") k.earlyDist = v;
    else if (key == "near_dist") k.nearDist = v;
    else if (key == "near_ms") k.nearMs = v;
    else if (key == "near_rise") k.nearRise = v;
    else if (key == "sat_dist") k.satDist = v;
    else if (key == "backfill_ms") k.backfillMs = v;
    else if (key == "confirm_samples") k.confirmSamples = v;
    else if (key == "pen_down") k.heightPenDown = v;
    else if (key == "pen_up") k.heightPenUp = v;
    else if (key == "dist_down") k.heightDistDown = v;
    else if (key == "dist_up") k.heightDistUp = v;
    else if (key == "pen_quiet_ms") c.penQuietMs = v;
    else if (key == "palm_ms") c.palmMs = v;
    else if (key == "palm_size") c.palmSizePx = v;
    else if (key == "pen_width_default") c.penWidthDefault = v;
    else if (key == "highlighter_width_default") c.highlighterWidthDefault = v;
    else if (key == "nib_1_mm") c.nib1Milli = v;
    else if (key == "nib_2_mm") c.nib2Milli = v;
    else if (key == "nib_3_mm") c.nib3Milli = v;
    else if (key == "highlighter_mm") c.highlighterMilli = v;
    else if (key == "settle_ms") c.settleMs = v;
    else return false;
    return true;
}

inline bool penConfigGetBool(const PenConfig &c, const std::string &key, bool &out)
{
    if (key == "median_filter") out = c.contact.median;
    else if (key == "require_touch") out = c.contact.requireTouch;
    else if (key == "screen_modes") out = c.screenModes;
    else if (key == "trace_ink") out = c.traceInk;
    else return false;
    return true;
}

inline bool penConfigSetBool(PenConfig &c, const std::string &key, bool v)
{
    if (key == "median_filter") c.contact.median = v;
    else if (key == "require_touch") c.contact.requireTouch = v;
    else if (key == "screen_modes") c.screenModes = v;
    else if (key == "trace_ink") c.traceInk = v;
    else return false;
    return true;
}

// Thousandths to a plain decimal: 300 -> "0.3", 6100 -> "6.1", 3000 -> "3".
inline std::string formatMilli(int milli)
{
    std::string sign;
    if (milli < 0) {
        sign = "-";
        milli = -milli;
    }
    std::string frac = std::to_string(milli % 1000);
    frac = std::string(3 - frac.size(), '0') + frac;
    while (!frac.empty() && frac.back() == '0')
        frac.pop_back();
    std::string out = sign + std::to_string(milli / 1000);
    if (!frac.empty())
        out += "." + frac;
    return out;
}

inline std::string penConfigValueText(const PenConfig &c, const PenKeySpec &sp)
{
    if (sp.kind == PenKeyKind::Decimal) {
        int v = 0;
        penConfigGetInt(c, sp.key, v);
        return formatMilli(v);
    }
    if (sp.kind == PenKeyKind::ContactMode)
        return c.contact.mode == ContactMode::Height ? "height" : "rise";
    if (sp.kind == PenKeyKind::Bool) {
        bool b = false;
        penConfigGetBool(c, sp.key, b);
        return b ? "1" : "0";
    }
    int v = 0;
    penConfigGetInt(c, sp.key, v);
    return std::to_string(v);
}

// The whole file: a header, then every key with a one-line explanation.
inline std::string penConfigFileText(const PenConfig &c)
{
    std::string out =
        "# Folio pen settings. Read at start-up and re-read whenever this file "
        "changes.\n"
        "# One `key = value` per line; # starts a comment. Unknown keys and "
        "out-of-range\n"
        "# values are logged and ignored (the last good value is kept). "
        "Command-line\n"
        "# options (--pen-down etc.) win over this file. Tune with "
        "pen-tune.py or a text\n"
        "# editor; no restart needed, changes apply between strokes.\n";
    for (const PenKeySpec &sp : penKeySpecs()) {
        out += "# ";
        out += sp.help;
        out += "\n";
        out += sp.key;
        out += " = ";
        out += penConfigValueText(c, sp);
        out += "\n";
    }
    return out;
}

// One line with everything in force, for the log after each load.
inline std::string penConfigSummary(const PenConfig &c)
{
    std::string out = "pen.conf:";
    for (const PenKeySpec &sp : penKeySpecs()) {
        out += " ";
        out += sp.key;
        out += "=";
        out += penConfigValueText(c, sp);
    }
    return out;
}

namespace penconf_detail {

inline std::string trim(const std::string &s)
{
    size_t a = 0, b = s.size();
    while (a < b && std::isspace(static_cast<unsigned char>(s[a])))
        ++a;
    while (b > a && std::isspace(static_cast<unsigned char>(s[b - 1])))
        --b;
    return s.substr(a, b - a);
}

inline std::string lower(std::string s)
{
    for (char &ch : s)
        ch = char(std::tolower(static_cast<unsigned char>(ch)));
    return s;
}

// Whole-string integer. False for empty, trailing junk, or overflow games.
inline bool parseInt(const std::string &s, int &out)
{
    if (s.empty())
        return false;
    size_t i = (s[0] == '-' || s[0] == '+') ? 1 : 0;
    if (i == s.size())
        return false;
    long long v = 0;
    for (; i < s.size(); ++i) {
        if (!std::isdigit(static_cast<unsigned char>(s[i])))
            return false;
        v = v * 10 + (s[i] - '0');
        if (v > 100000000)
            return false;
    }
    out = int(s[0] == '-' ? -v : v);
    return true;
}

// Plain decimal ("0.3", "3", "3.0", ".5") to thousandths. At most three
// fractional digits; anything else is malformed.
inline bool parseDecimalMilli(const std::string &s, int &out)
{
    size_t i = 0;
    bool neg = false;
    if (i < s.size() && (s[i] == '-' || s[i] == '+')) {
        neg = s[i] == '-';
        ++i;
    }
    long long whole = 0;
    size_t digits = 0;
    while (i < s.size() && std::isdigit(static_cast<unsigned char>(s[i]))) {
        whole = whole * 10 + (s[i] - '0');
        if (whole > 1000000)
            return false;
        ++i;
        ++digits;
    }
    long long frac = 0;
    int fracDigits = 0;
    if (i < s.size() && s[i] == '.') {
        ++i;
        while (i < s.size() && std::isdigit(static_cast<unsigned char>(s[i]))) {
            if (fracDigits == 3)
                return false;
            frac = frac * 10 + (s[i] - '0');
            ++fracDigits;
            ++i;
            ++digits;
        }
    }
    if (digits == 0 || i != s.size())
        return false;
    while (fracDigits < 3) {
        frac *= 10;
        ++fracDigits;
    }
    const long long milli = whole * 1000 + frac;
    out = int(neg ? -milli : milli);
    return true;
}

inline bool parseBool(const std::string &s, bool &out)
{
    const std::string v = lower(s);
    if (v == "1" || v == "true" || v == "on" || v == "yes") {
        out = true;
        return true;
    }
    if (v == "0" || v == "false" || v == "off" || v == "no") {
        out = false;
        return true;
    }
    return false;
}

} // namespace penconf_detail

// Parses `text` into `cfg` in place. Valid lines apply; each bad line adds
// one entry to `errors` and leaves the previous value. Cross-field rules
// (fall < rise, distDown <= distUp <= resetDistance, penUp < penDown,
// heightDistDown <= heightDistUp) are checked on the result: a violated pair
// goes back to what it was before this parse, with an error. Blank lines and
// comments (whole-line or trailing) are skipped.
inline void parsePenConfig(const std::string &text, PenConfig &cfg,
                           std::vector<std::string> &errors)
{
    const PenConfig before = cfg;
    size_t pos = 0;
    int lineNo = 0;
    while (pos <= text.size()) {
        size_t end = text.find('\n', pos);
        if (end == std::string::npos)
            end = text.size();
        std::string line = penconf_detail::trim(text.substr(pos, end - pos));
        pos = end + 1;
        ++lineNo;
        if (end == text.size() && line.empty())
            break;
        const size_t hash = line.find('#');
        if (hash != std::string::npos)
            line = penconf_detail::trim(line.substr(0, hash));
        if (line.empty())
            continue;
        const size_t eq = line.find('=');
        if (eq == std::string::npos) {
            errors.push_back("pen.conf line " + std::to_string(lineNo) +
                             ": no '=' in '" + line + "', ignored");
            continue;
        }
        const std::string key = penconf_detail::trim(line.substr(0, eq));
        const std::string val = penconf_detail::trim(line.substr(eq + 1));
        const PenKeySpec *sp = findPenKey(key);
        if (!sp) {
            errors.push_back("pen.conf line " + std::to_string(lineNo) + ": unknown key '" +
                             key + "', ignored");
            continue;
        }
        if (val.empty()) {
            errors.push_back("pen.conf line " + std::to_string(lineNo) + ": '" + key +
                             "' has no value, ignored");
            continue;
        }
        if (sp->kind == PenKeyKind::ContactMode) {
            const std::string v = penconf_detail::lower(val);
            if (v == "rise")
                cfg.contact.mode = ContactMode::Rise;
            else if (v == "height")
                cfg.contact.mode = ContactMode::Height;
            else
                errors.push_back("pen.conf line " + std::to_string(lineNo) + ": '" + key +
                                 "' needs rise or height, got '" + val + "', ignored");
        } else if (sp->kind == PenKeyKind::Bool) {
            bool b = false;
            if (penconf_detail::parseBool(val, b))
                penConfigSetBool(cfg, key, b);
            else
                errors.push_back("pen.conf line " + std::to_string(lineNo) + ": '" + key +
                                 "' needs 0 or 1, got '" + val + "', ignored");
        } else if (sp->kind == PenKeyKind::Decimal) {
            int v = 0;
            if (!penconf_detail::parseDecimalMilli(val, v))
                errors.push_back("pen.conf line " + std::to_string(lineNo) + ": '" + key +
                                 "' needs a number like 0.3, got '" + val + "', ignored");
            else if (v < sp->lo || v > sp->hi)
                errors.push_back("pen.conf line " + std::to_string(lineNo) + ": '" + key +
                                 "' = " + val + " is outside " + formatMilli(sp->lo) + ".." +
                                 formatMilli(sp->hi) + ", ignored");
            else
                penConfigSetInt(cfg, key, v);
        } else {
            int v = 0;
            if (!penconf_detail::parseInt(val, v))
                errors.push_back("pen.conf line " + std::to_string(lineNo) + ": '" + key +
                                 "' needs a whole number, got '" + val + "', ignored");
            else if (v < sp->lo || v > sp->hi)
                errors.push_back("pen.conf line " + std::to_string(lineNo) + ": '" + key +
                                 "' = " + std::to_string(v) + " is outside " +
                                 std::to_string(sp->lo) + ".." + std::to_string(sp->hi) +
                                 ", ignored");
            else
                penConfigSetInt(cfg, key, v);
        }
        if (end == text.size())
            break;
    }

    // Cross-field rules, each reverted as a group to the last good values so
    // neither half of a pair ever lands alone.
    if (cfg.contact.fall >= cfg.contact.rise) {
        errors.push_back("pen.conf: fall_threshold must be < rise_threshold, "
                         "last good values kept");
        cfg.contact.fall = before.contact.fall;
        cfg.contact.rise = before.contact.rise;
    }
    if (cfg.contact.distDown > cfg.contact.distUp ||
        cfg.contact.distUp > cfg.contact.resetDistance) {
        errors.push_back("pen.conf: need rise_dist_down <= rise_dist_up <= "
                         "reset_distance, last good values kept");
        cfg.contact.distDown = before.contact.distDown;
        cfg.contact.distUp = before.contact.distUp;
        cfg.contact.resetDistance = before.contact.resetDistance;
    }
    if (cfg.contact.heightPenUp >= cfg.contact.heightPenDown) {
        errors.push_back("pen.conf: pen_up must be < pen_down, last good values kept");
        cfg.contact.heightPenDown = before.contact.heightPenDown;
        cfg.contact.heightPenUp = before.contact.heightPenUp;
    }
    if (cfg.contact.heightDistDown > cfg.contact.heightDistUp) {
        errors.push_back("pen.conf: dist_down must be <= dist_up, last good values kept");
        cfg.contact.heightDistDown = before.contact.heightDistDown;
        cfg.contact.heightDistUp = before.contact.heightDistUp;
    }
}
} // namespace folio
