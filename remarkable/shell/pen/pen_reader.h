#pragma once

// Reads the Wacom pen on a dedicated thread (evdev, poll + read). Each
// SYN_REPORT adds a snapshot to a buffer shared with the GUI thread. At most one
// queued call is pending; it hands the whole batch over, in order. The contact
// decision (down, move, up) is made on the GUI thread in PageView.
// Mapping: swap-xy plus invert-y, so raw x (0..20966, the long side) runs
// down the page and raw y (the short side) runs across it.

#include <QtGlobal>

#include <atomic>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

class QObject;

struct PenSnapshot {
    bool inRange = false;  // BTN_TOOL_PEN or BTN_TOOL_RUBBER: the tool is near
    bool touch = false;    // BTN_TOUCH: contact (may be set while hovering)
    bool rubber = false;   // BTN_TOOL_RUBBER: the rubber end, not the pen end
    bool resync = false;   // after SYN_DROPPED: state re-read, any stroke must end
    int x = 0, y = 0;      // page pixels, 1404x1872
    double xf = 0.0, yf = 0.0;  // the same place, sub-pixel (the digitiser is ~11 codes/px)
    int pressure = 0;      // ABS_PRESSURE, raw (0..4095)
    int distance = 0;      // ABS_DISTANCE, raw
    int tiltX = 0, tiltY = 0;  // ABS_TILT_X/Y, raw (verify)
    qint64 tMs = 0;        // kernel event time, CLOCK_MONOTONIC, ms
};

class PenReader {
public:
    // Called on the thread that owns the target, with the samples in order.
    using Sink = std::function<void(const std::vector<PenSnapshot> &)>;

    PenReader() = default;
    ~PenReader();

    // Finds "Wacom I2C Digitizer" by name. Returns false if it is absent.
    // The sink is called on the thread that owns `target`; a pending call is
    // dropped if `target` goes away first.
    bool start(QObject *target, Sink sink);
    void stop();

private:
    void run(std::string path);
    void publish(const PenSnapshot &s);  // reader thread
    void drain();                        // GUI thread, queued
    void dropMiddle();                   // called with mu_ held

    std::thread th_;
    std::atomic<bool> stop_{false};
    QObject *target_ = nullptr;
    Sink sink_;

    std::mutex mu_;
    std::vector<PenSnapshot> pending_;  // guarded by mu_
    bool queued_ = false;               // a drain() call is pending; guarded by mu_
};
