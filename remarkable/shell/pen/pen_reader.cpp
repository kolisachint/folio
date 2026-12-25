#include "pen_reader.h"

#include "protocol.h"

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
#include <cerrno>
#include <cstring>
#include <ctime>

namespace {

constexpr const char *kPenName = "Wacom I2C Digitizer";
// Past this many pending samples, the middle of contact runs is dropped.
constexpr size_t kMaxPending = 2000;

// The pen's state, kept between events; a SYN_REPORT emits it.
struct PenState {
    int rawX = 0, rawY = 0;
    int pressure = 0, distance = 0, tiltX = 0, tiltY = 0;
    bool touch = false;
    bool penTool = false;     // BTN_TOOL_PEN
    bool rubberTool = false;  // BTN_TOOL_RUBBER
};

// A sample inside a contact run whose neighbours are in contact too, in the same
// range state, and not a resync: dropping it only shortens the stroke's polyline.
bool interior(const std::vector<PenSnapshot> &v, size_t i)
{
    if (i == 0 || i + 1 >= v.size())
        return false;
    const PenSnapshot &p = v[i - 1], &s = v[i], &n = v[i + 1];
    return p.touch && s.touch && n.touch && p.inRange == s.inRange && s.inRange == n.inRange &&
           !s.resync && !n.resync;
}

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

bool keyDown(const unsigned char *keys, int code)
{
    return (keys[code / 8] >> (code % 8)) & 1;
}

// After SYN_DROPPED the events are lost: re-read the whole state from the kernel.
void readState(int fd, PenState &st)
{
    input_absinfo a{};
    if (ioctl(fd, EVIOCGABS(ABS_X), &a) == 0)
        st.rawX = a.value;
    if (ioctl(fd, EVIOCGABS(ABS_Y), &a) == 0)
        st.rawY = a.value;
    if (ioctl(fd, EVIOCGABS(ABS_PRESSURE), &a) == 0)
        st.pressure = a.value;
    if (ioctl(fd, EVIOCGABS(ABS_DISTANCE), &a) == 0)
        st.distance = a.value;
    if (ioctl(fd, EVIOCGABS(ABS_TILT_X), &a) == 0)
        st.tiltX = a.value;
    if (ioctl(fd, EVIOCGABS(ABS_TILT_Y), &a) == 0)
        st.tiltY = a.value;
    unsigned char keys[(KEY_MAX + 7) / 8] = {0};
    if (ioctl(fd, EVIOCGKEY(sizeof keys), keys) >= 0) {
        st.touch = keyDown(keys, BTN_TOUCH);
        st.penTool = keyDown(keys, BTN_TOOL_PEN);
        st.rubberTool = keyDown(keys, BTN_TOOL_RUBBER);
    }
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
    target_ = target;
    sink_ = std::move(sink);
    th_ = std::thread([this, path] { run(path); });
    return true;
}

void PenReader::stop()
{
    stop_ = true;
    if (th_.joinable())
        th_.join();
}

void PenReader::publish(const PenSnapshot &s)
{
    std::lock_guard<std::mutex> lk(mu_);
    pending_.push_back(s);
    if (pending_.size() > kMaxPending)
        dropMiddle();
    if (!queued_) {
        queued_ = true;
        QMetaObject::invokeMethod(
            target_, [this] { drain(); }, Qt::QueuedConnection);
    }
}

void PenReader::drain()
{
    std::vector<PenSnapshot> batch;
    {
        std::lock_guard<std::mutex> lk(mu_);
        batch.swap(pending_);
        queued_ = false;
    }
    if (!batch.empty() && sink_)
        sink_(batch);
}

// Keeps contact and range changes, resync and the first and last samples.
void PenReader::dropMiddle()
{
    std::vector<PenSnapshot> kept;
    kept.reserve(pending_.size());
    for (size_t i = 0; i < pending_.size(); ++i)
        if (!interior(pending_, i))
            kept.push_back(pending_[i]);
    pending_.swap(kept);
}

void PenReader::run(std::string path)
{
    int fd = open(path.c_str(), O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) {
        qWarning() << "pen: open failed" << strerror(errno);
        return;
    }

    // Event timestamps become CLOCK_MONOTONIC, the same clock as the touch times.
    int clk = CLOCK_MONOTONIC;
    if (ioctl(fd, EVIOCSCLOCKID, &clk) < 0)
        qWarning() << "pen: EVIOCSCLOCKID failed" << strerror(errno);

    int xlo = 0, xhi = 1, ylo = 0, yhi = 1;
    if (!absRange(fd, ABS_X, xlo, xhi) || !absRange(fd, ABS_Y, ylo, yhi)) {
        qWarning() << "pen: ABS_X/ABS_Y range not readable, pen disabled";
        close(fd);
        return;
    }
    qInfo() << "pen: ranges x" << xlo << xhi << "y" << ylo << yhi << "(swap-xy, invert-y)";

    PenState st;
    bool dropping = false;
    struct pollfd pfd = {fd, POLLIN, 0};

    while (!stop_) {
        if (poll(&pfd, 1, 200) <= 0)
            continue;
        input_event ev{};
        while (read(fd, &ev, sizeof ev) == (ssize_t)sizeof ev) {
            if (ev.type == EV_SYN && ev.code == SYN_DROPPED) {
                dropping = true;
                continue;
            }
            if (ev.type == EV_SYN && ev.code == SYN_REPORT) {
                PenSnapshot s;
                s.resync = dropping;
                if (dropping) {
                    readState(fd, st);
                    dropping = false;
                    qWarning() << "pen: SYN_DROPPED, state re-read";
                }
                // swap-xy: raw y runs across the page, raw x runs down it; invert y.
                const double nx = std::clamp(double(st.rawY - ylo) / double(yhi - ylo), 0.0, 1.0);
                const double ny =
                    1.0 - std::clamp(double(st.rawX - xlo) / double(xhi - xlo), 0.0, 1.0);
                s.xf = nx * (folio::kPageW - 1);
                s.yf = ny * (folio::kPageH - 1);
                s.x = int(s.xf + 0.5);
                s.y = int(s.yf + 0.5);
                s.inRange = st.penTool || st.rubberTool;
                s.touch = st.touch;
                s.rubber = st.rubberTool;
                s.pressure = st.pressure;
                s.distance = st.distance;
                s.tiltX = st.tiltX;
                s.tiltY = st.tiltY;
                s.tMs = qint64(ev.input_event_sec) * 1000 + qint64(ev.input_event_usec) / 1000;
                publish(s);
                continue;
            }
            if (dropping)
                continue;
            if (ev.type == EV_ABS) {
                if (ev.code == ABS_X)
                    st.rawX = ev.value;
                else if (ev.code == ABS_Y)
                    st.rawY = ev.value;
                else if (ev.code == ABS_PRESSURE)
                    st.pressure = ev.value;
                else if (ev.code == ABS_DISTANCE)
                    st.distance = ev.value;
                else if (ev.code == ABS_TILT_X)
                    st.tiltX = ev.value;
                else if (ev.code == ABS_TILT_Y)
                    st.tiltY = ev.value;
            } else if (ev.type == EV_KEY) {
                if (ev.code == BTN_TOUCH)
                    st.touch = ev.value != 0;
                else if (ev.code == BTN_TOOL_PEN)
                    st.penTool = ev.value != 0;
                else if (ev.code == BTN_TOOL_RUBBER)
                    st.rubberTool = ev.value != 0;
            }
        }
    }
    close(fd);
}
