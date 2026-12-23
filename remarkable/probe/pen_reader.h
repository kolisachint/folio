#pragma once

// Reads the Wacom pen on a dedicated thread (evdev, poll + read).
// Samples are handed to the GUI thread with a queued invokeMethod.
// Only contact samples are sent: BTN_TOUCH, enough pressure and a small
// distance. A worn tip can stick pressed: it then reports BTN_TOUCH and near
// full pressure in the air, and only the distance tells hover from contact.

#include <QtGlobal>

#include <atomic>
#include <functional>
#include <string>
#include <thread>

class QObject;

struct PenOptions {
    bool swapXY = false;
    bool invertX = false;
    bool invertY = false;
    int penDown = 200;  // contact starts at this pressure (0..4095)
    int penUp = 100;    // and ends below this one
    int distDown = 12;  // contact also needs ABS_DISTANCE at or below this
    int distUp = 20;    // and ends above this one
};

// Set by main.cpp from the command line before the pen starts.
inline PenOptions g_pen_options;

struct PenSample {
    int rawX = 0, rawY = 0;  // raw evdev values
    int x = 0, y = 0;        // mapped page pixels (1404x1872)
    bool down = false;       // BTN_TOUCH contact
    qint64 tNs = 0;          // kernel event time, CLOCK_MONOTONIC, ns
};

class PenReader {
public:
    using Sink = std::function<void(const PenSample &)>;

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
