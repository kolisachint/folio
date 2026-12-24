#include "screen_modes.h"

#include "protocol.h"

#include <QDebug>
#include <QMetaObject>
#include <QObject>
#include <QQuickItem>

#include <dlfcn.h>

#include <cstring>
#include <new>

namespace {

constexpr const char *kLibrary = "/usr/lib/plugins/scenegraph/libqsgepaper.so";
// The true size is in no header; the probe found one int after QQuickItem's own.
constexpr size_t kItemBytes = 4096;

void *library()
{
    void *h = dlopen(kLibrary, RTLD_LAZY | RTLD_NOLOAD);  // already in use by the backend?
    return h ? h : dlopen(kLibrary, RTLD_LAZY);
}

// The slot that cleans the whole panel of ghosts.
bool clearGhosting()
{
    void *h = library();
    const auto instance =
        h ? reinterpret_cast<void *(*)()>(dlsym(h, "_ZN13EPFramebuffer8instanceEv")) : nullptr;
    auto *fb = instance ? static_cast<QObject *>(instance()) : nullptr;
    if (!fb || fb->metaObject()->indexOfMethod("clearGhosting()") < 0)
        return false;
    return QMetaObject::invokeMethod(fb, "clearGhosting", Qt::DirectConnection);
}

} // namespace

bool ScreenModes::enable(QQuickItem *page)
{
    void *h = library();
    if (!h) {
        qWarning() << "screen modes: no epaper library, plugin default:" << dlerror();
        return false;
    }
    const auto ctor = reinterpret_cast<void *(*)(void *, QQuickItem *)>(
        dlsym(h, "_ZN16EPScreenModeItemC1EP10QQuickItem"));
    const auto setMode = reinterpret_cast<void (*)(void *, int)>(
        dlsym(h, "_ZN16EPScreenModeItem7setModeENS_4ModeE"));
    if (!ctor || !setMode) {
        qWarning() << "screen modes: EPScreenModeItem not in the library, plugin default";
        return false;
    }
    for (Item *item : {&present_, &ink_}) {
        // ::operator new, so that the deleting destructor (run by the parent
        // item) matches it.
        void *mem = ::operator new(kItemBytes);
        memset(mem, 0, kItemBytes);
        ctor(mem, page);
        auto *q = static_cast<QQuickItem *>(mem);
        q->setSize(QSizeF(0, 0));
        q->setZ(item == &ink_ ? 1001 : 1000);  // it paints nothing itself
        item->self = mem;
    }
    setMode_ = setMode;
    qInfo() << "screen modes: on";
    return true;
}

void ScreenModes::place(Item &item, Mode mode, const QRect &r)
{
    auto *q = static_cast<QQuickItem *>(item.self);
    q->setPosition(QPointF(r.topLeft()));
    q->setSize(QSizeF(r.size()));
    if (item.mode != mode) {
        item.mode = mode;
        setMode_(item.self, mode);
    }
}

void ScreenModes::present(int presentMode, const QRect &r)
{
    if (!setMode_)
        return;
    switch (presentMode) {
    case folio::kModeAnimation:
        place(present_, Animation, r);
        break;
    case folio::kModeFastUi:
        place(present_, Ui, r);
        break;
    case folio::kModeFullClean:
        place(present_, Content, r);
        if (!clearGhosting())
            qInfo() << "screen modes: no clearGhosting";
        break;
    default:
        place(present_, Content, r);
        break;
    }
}

void ScreenModes::ink(const QRect &r)
{
    if (setMode_)
        place(ink_, Pen, r);
}
