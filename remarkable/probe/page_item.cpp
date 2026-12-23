#include "page_item.h"

#include <QCoreApplication>
#include <QDebug>
#include <QGuiApplication>
#include <QMetaMethod>
#include <QMetaType>
#include <QPainter>
#include <QQuickWindow>
#include <QTimer>

#include <dlfcn.h>

#include <algorithm>
#include <cmath>
#include <cstring>
#include <ctime>
#include <new>

// Defined here, set from main.cpp (--mode/--ab) before the engine loads.
int g_probeMode = -1;
bool g_probeAB = false;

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

const char *modeName(int m)
{
    switch (m) {
    case 0: return "PEN";
    case 1: return "MONO";
    case 2: return "ANIMATION";
    case 3: return "UI";
    case 4: return "CONTENT";
    default: return "DEFAULT";
    }
}

// Variant 0: white page, dark-to-light bars. Variant 1: light gray page, inverted bars.
// mode/ab draw the mode labels the owner compares on the real screen.
QImage makePage(int variant, int mode, bool ab)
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

    // Mode labels (drawn last, on top): what the owner reads off the panel.
    QFont lf;
    lf.setPixelSize(44);
    lf.setBold(true);
    q.setFont(lf);
    if (ab) {
        q.setPen(QPen(Qt::black, 4));
        q.drawLine(kW / 2, 20, kW / 2, kH - 140);  // the divider between the halves
        q.setPen(Qt::black);
        q.drawText(40, 350, "LEFT: DEFAULT");
        q.drawText(kW / 2 + 40, 350, QString("RIGHT: %1").arg(modeName(mode)));
        q.drawText(40, 1075, QString("AB test: left=default right=%1").arg(modeName(mode)));
    } else if (mode >= 0) {
        q.drawText(40, 350, QString("MODE: %1 (whole page)").arg(modeName(mode)));
        q.drawText(40, 1075, QString("Refresh mode: %1").arg(modeName(mode)));
    } else {
        q.drawText(40, 350, "MODE: DEFAULT (plugin)");
        q.drawText(40, 1075, "Refresh mode: default (plugin)");
    }
    return img;
}

} // namespace

PageItem::PageItem(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    setOpaquePainting(true);
    connect(this, &QQuickItem::windowChanged, this, [this] { hookWindow(); });
    mode_ = g_probeMode;
    ab_ = g_probeAB;
    setupModeItems();
    pages_[0] = makePage(0, mode_, ab_);
    pages_[1] = makePage(1, mode_, ab_);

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
    pages_[page_] = makePage(page_, mode_, ab_);
    drawing_ = false;
    update();
}

// --- EPScreenModeItem via dlsym (libqsgepaper.so, the epaper scene graph).
//
// What the exported symbols/meta data show (read 2026-12-23, local lib copy):
// a QQuickItem subclass whose only field is the mode at offset 0x10 (ctor:
// QQuickItem(parent), stamps its vtable, sets flag 8, mode = 3 = UI).
// setMode(m) stores it, emits modeChanged and calls update(). updatePaintNode
// builds an EPScreenModeNode carrying that mode and the item rect
// (0,0,width,height) plus the item objectName, and marks it dirty. So the
// mode applies to the item's own rectangle as a scene-graph node; the item
// paints nothing itself, has no other effect likely, and its children are
// separate branches. No qmlRegisterType reference exists in the library and
// QsgEpaperPlugin is a QSGRenderLoop plugin, not a QQmlExtensionPlugin, so
// there is no evidence of a registered QML type under any import. We check
// QMetaType registration anyway and log it, then construct directly.
//
// The object size is not in any header: allocate generously with
// ::operator new (so the deleting destructor's operator delete matches the
// allocation), zero it, and placement-construct through the dlsym'd C1 ctor.
// The ctor takes the parent, so QObject parenting/deletion runs as usual.
// If any symbol is missing we log once and fall back to the plugin default.
namespace {

struct EpItemSymbols {
    void *(*ctor)(void *, QQuickItem *);          // EPScreenModeItem(QQuickItem*)
    void (*setMode)(void *, int);                 // EPScreenModeItem::setMode(Mode)
    int (*mode)(const void *);                    // EPScreenModeItem::mode() const
    const QMetaObject *meta;                      // EPScreenModeItem::staticMetaObject
};

const EpItemSymbols &epItemSymbols()
{
    static const EpItemSymbols syms = [] {
        EpItemSymbols s{};
        const char *lib = "/usr/lib/plugins/scenegraph/libqsgepaper.so";
        void *h = dlopen(lib, RTLD_LAZY | RTLD_NOLOAD);  // already loaded by the backend?
        if (!h)
            h = dlopen(lib, RTLD_LAZY);
        if (!h) {
            qWarning() << "epaper mode: libqsgepaper.so not loadable, using plugin default:"
                       << dlerror();
            return s;
        }
        s.ctor = reinterpret_cast<void *(*)(void *, QQuickItem *)>(
            dlsym(h, "_ZN16EPScreenModeItemC1EP10QQuickItem"));
        s.setMode = reinterpret_cast<void (*)(void *, int)>(
            dlsym(h, "_ZN16EPScreenModeItem7setModeENS_4ModeE"));
        s.mode = reinterpret_cast<int (*)(const void *)>(
            dlsym(h, "_ZNK16EPScreenModeItem4modeEv"));
        s.meta = static_cast<const QMetaObject *>(
            dlsym(h, "_ZN16EPScreenModeItem16staticMetaObjectE"));
        return s;
    }();
    return syms;
}

} // namespace

void PageItem::setupModeItems()
{
    if (mode_ < 0 && !ab_) {
        qInfo() << "epaper mode: none requested (--mode/--ab), plugin default";
        return;
    }
    if (mode_ < 0)
        mode_ = 0;  // --ab without --mode (main.cpp normally already did this)
    // Prefer a registered QML/C++ type if one exists; both checks are logged
    // so the owner can see on-device whether they ever succeed.
    const bool qmlTypeKnown = QMetaType::fromName("EPScreenModeItem").isValid()
        || QMetaType::fromName("EPScreenModeItem*").isValid();
    qInfo() << "epaper mode: registered EPScreenModeItem QML type present:" << qmlTypeKnown
            << "(expected false; constructing directly either way, symbols checked below)";

    const EpItemSymbols &syms = epItemSymbols();
    epSetMode_ = syms.setMode;
    if (!syms.ctor || !syms.setMode || !syms.mode || !syms.meta) {
        qWarning() << "epaper mode: EPScreenModeItem symbol(s) missing (ctor" << bool(syms.ctor)
                   << "setMode" << bool(syms.setMode) << "mode" << bool(syms.mode) << "meta"
                   << bool(syms.meta) << "), falling back to plugin default";
        epSetMode_ = nullptr;
        return;
    }
    qInfo() << "epaper mode: EPScreenModeItem class" << syms.meta->className();

    const auto makeItem = [this, &syms](const QRect &geo, const char *what) {
        constexpr size_t kEpItemBytes = 4096;  // generous: true sizeof is unknown ( >0x14 )
        void *mem = nullptr;
        try {
            mem = ::operator new(kEpItemBytes);
        } catch (...) {
            qWarning() << "epaper mode: allocation failed, plugin default for" << what;
            return;
        }
        memset(mem, 0, kEpItemBytes);
        void *self = syms.ctor(mem, this);  // placement-new via the real ctor C1
        if (!self) {
            qWarning() << "epaper mode: ctor returned null for" << what << ", plugin default";
            ::operator delete(mem);
            return;
        }
        auto *item = static_cast<QQuickItem *>(self);
        item->setPosition(QPointF(geo.topLeft()));
        item->setSize(QSizeF(geo.size()));
        item->setZ(1000);  // top of this item's children; it paints nothing itself
        const int want = mode_;
        syms.setMode(self, want);
        const int got = syms.mode(self);
        qInfo() << "epaper mode:" << what << "setMode" << modeName(want) << "(" << want
                << "), mode() reads back" << got << (got == want ? "" : "  <-- MISMATCH");
        modeItems_.push_back(self);
        modeItemsModes_.push_back(want);
    };

    if (ab_)
        makeItem(QRect(kW / 2, 0, kW - kW / 2, kH), "right half (--ab), left half stays default");
    else
        makeItem(QRect(0, 0, kW, kH), "whole page");
}

bool PageItem::clearGhostingViaFramebuffer()
{
    // Safest clean we found: EPFramebuffer::instance() + its clearGhosting slot
    // (in its metaobject, between framebufferUpdated and scheduleGhostRemoval;
    // ghostControl(BlinkNow=0 / FactoryReset=3) both do a full-image
    // swapBuffers in the library). Invoked only if present in the metaobject.
    const char *lib = "/usr/lib/plugins/scenegraph/libqsgepaper.so";
    void *h = dlopen(lib, RTLD_LAZY | RTLD_NOLOAD);
    if (!h)
        h = dlopen(lib, RTLD_LAZY);
    if (!h) {
        qInfo() << "clean: libqsgepaper.so not loadable";
        return false;
    }
    const auto instance = reinterpret_cast<void *(*)()>(
        dlsym(h, "_ZN13EPFramebuffer8instanceEv"));
    if (!instance) {
        qInfo() << "clean: EPFramebuffer::instance symbol missing";
        return false;
    }
    void *fbVoid = instance();
    auto *fb = static_cast<QObject *>(fbVoid);
    if (!fb) {
        qInfo() << "clean: EPFramebuffer::instance() is null";
        return false;
    }
    const QMetaObject *mo = fb->metaObject();
    const int idx = mo ? mo->indexOfMethod("clearGhosting()") : -1;
    qInfo() << "clean: EPFramebuffer" << (mo ? mo->className() : "?")
            << "clearGhosting method index" << idx;
    if (idx < 0)
        return false;
    const bool ok = QMetaObject::invokeMethod(fb, "clearGhosting", Qt::DirectConnection);
    qInfo() << "clean: clearGhosting invoked:" << ok;
    return ok;
}

void PageItem::cleanPage()
{
    if (penIsNear())
        return;
    qInfo() << "clean: full ghost-free refresh requested";
    if (clearGhostingViaFramebuffer())
        return;  // library did a full-image swap itself; nothing to repaint
    // Fallback: flip once in Content mode (4, the full-refresh mode) over the
    // mode item's rectangle, then restore the requested mode.
    qInfo() << "clean: no clearGhosting, falling back to a Content-mode full flip";
    if (epSetMode_ && !modeItems_.empty()) {
        for (void *it : modeItems_) epSetMode_(it, 4);
        update();
        QTimer::singleShot(600, this, [this] {
            for (size_t i = 0; i < modeItems_.size(); ++i)
                if (epSetMode_) epSetMode_(modeItems_[i], modeItemsModes_[i]);
            qInfo() << "clean: requested mode restored after Content flip";
        });
    } else {
        update();  // plugin default flip; also the no-item case
    }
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
