#include "page_item.h"

#include <QCoreApplication>
#include <QDebug>
#include <QGuiApplication>
#include <QPainter>
#include <QQuickWindow>

#include <algorithm>
#include <cmath>
#include <ctime>

namespace {

constexpr int kW = 1404;
constexpr int kH = 1872;
constexpr int kTapSide = 200;
constexpr int kInkSide = 4;

qint64 monoNs()
{
    timespec ts{};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return qint64(ts.tv_sec) * 1000000000LL + ts.tv_nsec;
}

// Variant 0: white page, dark-to-light bars. Variant 1: light gray page, inverted bars.
QImage makePage(int variant)
{
    const int bg = variant == 0 ? 255 : 230;
    QImage img(kW, kH, QImage::Format_RGB32);
    img.fill(qRgb(bg, bg, bg));

    QPainter p(&img);
    p.setPen(Qt::NoPen);
    for (int i = 0; i < 16; ++i) {  // 16 gray bars
        const int g = variant == 0 ? i * 17 : 255 - i * 17;
        p.fillRect(QRect(i * kW / 16, 40, kW / 16, 160), QColor(g, g, g));
    }

    p.setPen(Qt::black);
    QFont f;
    f.setPixelSize(28);  // small text
    p.setFont(f);
    p.drawText(40, 260, "Small text: the quick brown fox 0123456789");
    f.setPixelSize(120);  // large text
    p.setFont(f);
    p.drawText(40, 500, "Folio");

    p.setPen(QPen(Qt::black, 1));  // fine lines
    for (int y = 600; y < 1000; y += 8)
        p.drawLine(40, y, kW - 40, y);
    p.end();

    for (int y = 1100; y < 1500; ++y)  // 1 px checkerboard
        for (int x = 40; x < 440; ++x)
            img.setPixel(x, y, ((x + y) & 1) ? qRgb(0, 0, 0) : qRgb(255, 255, 255));

    QPainter q(&img);
    q.setPen(Qt::black);
    q.setFont(f);
    q.drawText(40, kH - 60, variant == 0 ? "PAGE A" : "PAGE B");
    return img;
}

} // namespace

PageItem::PageItem(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    setOpaquePainting(true);
    connect(this, &QQuickItem::windowChanged, this, [this] { hookWindow(); });
    pages_[0] = makePage(0);
    pages_[1] = makePage(1);

    // Pen thread. Samples come back on this (GUI) thread via queued calls.
    if (!pen_.start(this, [this](const PenSample &s) { onPen(s); }))
        qWarning() << "pen: ink disabled, no pen device";

    connect(qApp, &QCoreApplication::aboutToQuit, this, [this] { printStats(); });  // context: this
}

PageItem::~PageItem()
{
    pen_.stop();  // join the reader thread before the item goes away
}

void PageItem::partialTap(qreal x, qreal y)
{
    if (penIsNear())
        return;
    qInfo() << "tap: partial" << x << y;
    // Change only a 200x200 square, centred on the tap, kept inside the page.
    const qreal left = std::clamp(x - kTapSide / 2, 0.0, qreal(kW - kTapSide));
    const qreal top = std::clamp(y - kTapSide / 2, 0.0, qreal(kH - kTapSide));
    const QColor c = (tapCount_++ % 2) ? QColor(255, 255, 255) : QColor(0, 0, 0);
    const QRect box(int(left), int(top), kTapSide, kTapSide);
    QPainter p(&pages_[page_]);
    p.fillRect(box, c);
    p.end();
    update(box);
}

void PageItem::swapPage()
{
    if (penIsNear())
        return;
    qInfo() << "tap: full page";
    // A whole new page, redrawn clean: ink and tap squares are gone.
    page_ = 1 - page_;
    pages_[page_] = makePage(page_);
    drawing_ = false;
    update();
}

bool PageItem::penIsNear() const
{
    // Qt may also turn pen contact into clicks; those must not swap the page.
    return lastPenNs_ != 0 && monoNs() - lastPenNs_ < 500000000LL;
}

void PageItem::onPen(const PenSample &s)
{
    lastPenNs_ = monoNs();
    // Contact only: the reader already drops hover, this is the second check.
    if (!s.down) {
        if (drawing_)
            qInfo() << "ink: stroke end";
        drawing_ = false;
        return;
    }
    if (!drawing_) {
        drawing_ = true;
        last_ = s;
    }
    pendingT0_.push_back(s.tNs);  // latency starts at the pen event time
    addLine(last_, s);
    last_ = s;
}

void PageItem::addLine(const PenSample &from, const PenSample &to)
{
    const QPoint a(from.x, from.y), b(to.x, to.y);
    QPainter p(&pages_[page_]);
    p.setPen(QPen(Qt::black, kInkSide, Qt::SolidLine, Qt::RoundCap));
    p.drawLine(a, b);
    p.end();
    // Only this segment's box is dirty.
    update(QRect(a, b).normalized().adjusted(-kInkSide, -kInkSide, kInkSide, kInkSide));
}

void PageItem::paint(QPainter *painter)
{
    const QRect all(0, 0, kW, kH);
    const QRect dirty = painter->hasClipping()
        ? painter->clipBoundingRect().toAlignedRect().intersected(all) : all;
    painter->drawImage(dirty, pages_[page_], dirty);
    std::lock_guard<std::mutex> lock(mu_);
    inFlight_.insert(inFlight_.end(), pendingT0_.begin(), pendingT0_.end());
    pendingT0_.clear();
}

void PageItem::hookWindow()
{
    if (window())
        connect(window(), &QQuickWindow::frameSwapped, this, [this] { onFrameSwapped(); },
                Qt::DirectConnection);
}

void PageItem::onFrameSwapped()
{
    // Every pen sample that went into this frame gets its latency here.
    const qint64 now = monoNs();
    std::lock_guard<std::mutex> lock(mu_);
    for (qint64 t0 : inFlight_)
        latencyMs_.push_back(double(now - t0) / 1e6);
    inFlight_.clear();
}

void PageItem::printStats()
{
    std::lock_guard<std::mutex> lock(mu_);
    qInfo() << "latency: pen event (kernel, CLOCK_MONOTONIC) -> QQuickWindow::frameSwapped";
    qInfo() << "latency: this EXCLUDES the panel's own refresh time (needs a slow-motion video)";
    if (latencyMs_.empty()) {
        qInfo() << "latency: no samples (no pen contact, or no pen device)";
        return;
    }
    std::vector<double> v = latencyMs_;
    std::sort(v.begin(), v.end());
    const size_t n = v.size();
    const double median = n % 2 ? v[n / 2] : (v[n / 2 - 1] + v[n / 2]) / 2.0;
    const double p95 = v[std::min(n - 1, size_t(double(n) * 0.95))];
    qInfo() << "latency: samples" << n << "min" << v.front() << "ms median" << median
            << "ms p95" << p95 << "ms max" << v.back() << "ms";
}
