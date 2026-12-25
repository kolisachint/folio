#include "host_driver.h"

#include "../page_view.h"

#include <QElapsedTimer>
#include <QPointingDevice>
#include <QQuickWindow>
#include <QtTest/qtesttouch.h>

#include <unistd.h>

#include <cstdio>

HostDriver::HostDriver(PageView *page)
    : page_(page), in_(STDIN_FILENO, QSocketNotifier::Read), touch_(QTest::createTouchDevice())
{
    connect(&in_, &QSocketNotifier::activated, this, [this] { readSteps(); });
}

void HostDriver::readSteps()
{
    char b[4096];
    const ssize_t n = ::read(STDIN_FILENO, b, sizeof b);
    if (n <= 0) {
        in_.setEnabled(false);
        return;
    }
    buf_.append(b, int(n));
    for (int at; (at = int(buf_.indexOf('\n'))) >= 0;) {
        const QByteArray line = buf_.left(at);
        buf_.remove(0, at + 1);
        step(line.trimmed());
        printf("ok\n");
        fflush(stdout);
    }
}

void HostDriver::pen(int x, int y, bool near, bool touch)
{
    // A real pen approaches through the air first, which is what the rise
    // detector measures the touch against: send that hover sample when a
    // stroke starts (pressure 0, like a healthy pen), never a teleport.
    if (touch && near && !penTouching_) {
        PenSnapshot hover;
        hover.inRange = true;
        hover.touch = false;
        hover.x = x;
        hover.y = y;
        hover.pressure = 0;
        hover.distance = 30;
        page_->onPenBatch({hover});
    }
    penTouching_ = touch && near;
    PenSnapshot s;
    s.inRange = near;
    s.touch = touch;
    s.x = x;
    s.y = y;
    s.pressure = touch ? 1500 : 0;
    s.distance = touch ? 2 : 60;
    page_->onPenBatch({s});
}

void HostDriver::step(const QByteArray &line)
{
    const QList<QByteArray> w = line.split(' ');
    const auto at = [&w](int i) { return i < w.size() ? w[i].toInt() : 0; };
    if (w[0] == "shot") {
        if (!page_->page_.save(QString::fromLocal8Bit(line.mid(5)), "PNG"))
            qWarning() << "driver: cannot save" << line;
    } else if (w[0] == "pen") {
        pen(at(1), at(2), true, true);
    } else if (w[0] == "hover") {
        pen(at(1), at(2), true, false);
    } else if (w[0] == "away") {
        pen(at(1), at(2), false, false);
    } else {
        // Qt wants every finger in every event.
        const int id = at(1);
        const QPoint p(at(2), at(3));
        auto seq = QTest::touchEvent(page_->window(), touch_, false);
        for (auto it = fingers_.cbegin(); it != fingers_.cend(); ++it)
            if (it.key() != id)
                seq.stationary(it.key());
        if (w[0] == "down") {
            seq.press(id, p, page_->window());
            fingers_[id] = p;
        } else if (w[0] == "move") {
            seq.move(id, p, page_->window());
            fingers_[id] = p;
        } else if (w[0] == "up") {
            seq.release(id, fingers_.take(id), page_->window());
        } else {
            qWarning() << "driver: unknown step" << line;
            return;
        }
        seq.commit(false);
    }
}
