#pragma once

// Only in the FOLIO_HOST_TEST build. Reads one step a line from standard input:
//   down ID X Y | move ID X Y | up ID    fingers (all in one touch event)
//   pen X Y | hover X Y | away           the pen: in contact, near, gone
//   shot FILE                            the shell's page, as PNG
// and answers "ok" on standard output when it is done.

#include <QHash>
#include <QObject>
#include <QPoint>
#include <QSocketNotifier>

class PageView;
class QPointingDevice;

class HostDriver : public QObject {
public:
    explicit HostDriver(PageView *page);

private:
    void readSteps();
    void step(const QByteArray &line);
    void pen(int x, int y, bool near, bool touch);

    PageView *page_;
    QSocketNotifier in_;
    QByteArray buf_;
    QPointingDevice *touch_;
    QHash<int, QPoint> fingers_;
    bool penTouching_ = false;  // last pen step was a touch (see pen())
};
