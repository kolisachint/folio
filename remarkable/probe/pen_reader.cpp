#include "pen_reader.h"

#include <QDebug>
#include <QMetaObject>
#include <QObject>

#include <dirent.h>
#include <fcntl.h>
#include <linux/input.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <cstring>
#include <ctime>

namespace {

constexpr int kScreenW = 1404;
constexpr int kScreenH = 1872;
constexpr const char *kPenName = "Wacom I2C Digitizer";

// Finds the pen by its EVIOCGNAME string, never by event number.
bool findPen(std::string &path)
{
    DIR *dir = opendir("/dev/input");
    if (!dir)
        return false;
    bool found = false;
    while (dirent *e = readdir(dir)) {
        if (strncmp(e->d_name, "event", 5) != 0)
            continue;
        std::string p = std::string("/dev/input/") + e->d_name;
        int fd = open(p.c_str(), O_RDONLY | O_CLOEXEC);
        if (fd < 0)
            continue;
        char name[256] = {0};
        if (ioctl(fd, EVIOCGNAME(sizeof name), name) >= 0 && strcmp(name, kPenName) == 0) {
            path = p;
            found = true;
        }
        close(fd);
        if (found)
            break;
    }
    closedir(dir);
    return found;
}

// Axis range from the device, never hardcoded.
bool absRange(int fd, int code, int &lo, int &hi)
{
    input_absinfo a{};
    if (ioctl(fd, EVIOCGABS(code), &a) < 0)
        return false;
    lo = a.minimum;
    hi = a.maximum;
    return hi > lo;
}

} // namespace

PenReader::~PenReader()
{
    stop();
}

bool PenReader::start(QObject *target, Sink sink)
{
    std::string path;
    if (!findPen(path)) {
        qWarning() << "pen: no device named" << kPenName;
        return false;
    }
    qInfo() << "pen: found" << kPenName << "at" << QString::fromStdString(path);
    stop_ = false;
    th_ = std::thread([this, target, sink, path] { run(target, sink, path); });
    return true;
}

void PenReader::stop()
{
    stop_ = true;
    if (th_.joinable())
        th_.join();
}

void PenReader::run(QObject *target, Sink sink, std::string path)
{
    int fd = open(path.c_str(), O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) {
        qWarning() << "pen: open failed" << strerror(errno);
        return;
    }

    // Event timestamps become CLOCK_MONOTONIC, same clock as our latency probe.
    int clk = CLOCK_MONOTONIC;
    if (ioctl(fd, EVIOCSCLOCKID, &clk) < 0)
        qWarning() << "pen: EVIOCSCLOCKID failed" << strerror(errno);

    int xlo = 0, xhi = 1, ylo = 0, yhi = 1;
    if (!absRange(fd, ABS_X, xlo, xhi) || !absRange(fd, ABS_Y, ylo, yhi))
        qWarning() << "pen: ABS_X/ABS_Y range not readable";
    qInfo() << "pen: ranges x" << xlo << xhi << "y" << ylo << yhi
            << "swap-xy" << g_pen_options.swapXY << "invert-x" << g_pen_options.invertX
            << "invert-y" << g_pen_options.invertY;

    const PenOptions opt = g_pen_options;
    int rawX = 0, rawY = 0;
    bool btn = false, touch = false, lastTouch = false;
    int pressure = 0, distance = 0;
    // Pressure counts in steps of 50, split by BTN_TOUCH, to choose thresholds.
    std::array<int, 82> histOff{}, histOn{};
    std::array<int, 64> histDist{};  // distance in steps of 4, while BTN_TOUCH is on
    struct pollfd pfd = {fd, POLLIN, 0};

    while (!stop_) {
        if (poll(&pfd, 1, 200) <= 0)
            continue;
        input_event ev{};
        while (read(fd, &ev, sizeof ev) == (ssize_t)sizeof ev) {
            if (ev.type == EV_ABS && ev.code == ABS_X) {
                rawX = ev.value;
            } else if (ev.type == EV_ABS && ev.code == ABS_Y) {
                rawY = ev.value;
            } else if (ev.type == EV_KEY && ev.code == BTN_TOUCH) {
                btn = ev.value != 0;
                qInfo() << "pen: BTN_TOUCH" << ev.value << "pressure" << pressure
                        << "distance" << distance;
            } else if (ev.type == EV_KEY && ev.code == BTN_TOOL_PEN) {
                qInfo() << "pen:" << (ev.value ? "in range" : "out of range");
            } else if (ev.type == EV_ABS && ev.code == ABS_PRESSURE) {
                pressure = ev.value;
            } else if (ev.type == EV_ABS && ev.code == ABS_DISTANCE) {
                distance = ev.value;
            } else if (ev.type == EV_SYN && ev.code == SYN_REPORT) {
                (btn ? histOn : histOff)[std::clamp(pressure / 50, 0, 81)]++;
                if (btn)
                    histDist[std::clamp(distance / 4, 0, 63)]++;
                touch = btn && pressure >= (lastTouch ? opt.penUp : opt.penDown)
                    && distance <= (lastTouch ? opt.distUp : opt.distDown);
                if (!touch && !lastTouch)
                    continue;  // hover: drop
                PenSample s;
                s.rawX = rawX;
                s.rawY = rawY;
                double nx = std::clamp(double(rawX - xlo) / double(xhi - xlo), 0.0, 1.0);
                double ny = std::clamp(double(rawY - ylo) / double(yhi - ylo), 0.0, 1.0);
                if (opt.swapXY)
                    std::swap(nx, ny);
                if (opt.invertX)
                    nx = 1.0 - nx;
                if (opt.invertY)
                    ny = 1.0 - ny;
                s.x = int(nx * (kScreenW - 1) + 0.5);
                s.y = int(ny * (kScreenH - 1) + 0.5);
                s.down = touch;
                s.tNs = qint64(ev.input_event_sec) * 1000000000LL + qint64(ev.input_event_usec) * 1000LL;
                if (touch != lastTouch)
                    qInfo() << "pen:" << (touch ? "down" : "up") << "pressure" << pressure
                            << "distance" << distance << "raw" << rawX << rawY
                            << "mapped" << s.x << s.y;
                lastTouch = touch;
                // Hand the sample to the GUI thread; the functor runs on target's thread.
                QMetaObject::invokeMethod(
                    target, [sink, s] { sink(s); }, Qt::QueuedConnection);
            }
        }
    }
    for (int i = 0; i < 82; ++i)
        if (histOff[i] || histOn[i])
            qInfo() << "pen: pressure" << i * 50 << "+ reports: BTN_TOUCH off" << histOff[i]
                    << "on" << histOn[i];
    for (int i = 0; i < 64; ++i)
        if (histDist[i])
            qInfo() << "pen: distance" << i * 4 << "+ reports with BTN_TOUCH on" << histDist[i];
    close(fd);
}
