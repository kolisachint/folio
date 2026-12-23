#pragma once

// Reads the Wacom pen on a dedicated thread (evdev, poll + read). One snapshot
// is handed to the GUI thread at every SYN_REPORT, with a queued call. The
// contact decision (down, move, up) is made on the GUI thread in PageView.
// Mapping: swap-xy plus invert-y, so raw x (0..20966, the long side) runs
// down the page and raw y (the short side) runs across it.

#include <QtGlobal>

#include <atomic>
#include <functional>
#include <string>
#include <thread>

class QObject;

struct PenSnapshot {
    bool inRange = false;  // BTN_TOOL_PEN or BTN_TOOL_RUBBER: the tool is near
    bool touch = false;    // BTN_TOUCH: contact (may be set while hovering)
    bool resync = false;   // after SYN_DROPPED: state re-read, any stroke must end
    int x = 0, y = 0;      // page pixels, 1404x1872
    int pressure = 0;      // ABS_PRESSURE, raw (0..4095)
    int distance = 0;      // ABS_DISTANCE, raw
    qint64 tMs = 0;        // kernel event time, CLOCK_MONOTONIC, ms
};

class PenReader {
public:
    using Sink = std::function<void(const PenSnapshot &)>;

    PenReader() = default;
    ~PenReader();

    // Finds "Wacom I2C Digitizer" by name. Returns false if it is absent.
    // The sink is called on the thread that owns `target`.
    bool start(QObject *target, Sink sink);
    void stop();

private:
    void run(QObject *target, Sink sink, std::string path);

    std::thread th_;
    std::atomic<bool> stop_{false};
};
