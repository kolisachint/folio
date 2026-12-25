#include "screen_modes.h"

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
bool blinkGhosts()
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
    const auto mode = reinterpret_cast<int (*)(const void *)>(
        dlsym(h, "_ZNK16EPScreenModeItem4modeEv"));
    if (!ctor || !setMode || !mode) {
        qWarning() << "screen modes: EPScreenModeItem symbol(s) missing (ctor" << bool(ctor)
                   << "setMode" << bool(setMode) << "mode" << bool(mode)
                   << "), plugin default";
        return false;
    }
    struct Slot {
        Item *item;
        int z;
    };
    const Slot table[] = {{&present_, 1010},
                          {&ink_[0], 1000},
                          {&ink_[1], 1001},
                          {&ink_[2], 1002},
                          {&ink_[3], 1003},
                          {&settle_, 1020}};
    for (const Slot &slot : table) {
        // ::operator new, so that the deleting destructor (run by the parent
        // item) matches it.
        void *mem = ::operator new(kItemBytes);
        memset(mem, 0, kItemBytes);
        ctor(mem, page);
        auto *q = static_cast<QQuickItem *>(mem);
        q->setSize(QSizeF(0, 0));
        q->setZ(slot.z);  // they paint nothing themselves
        slot.item->self = mem;
    }
    setMode_ = setMode;
    mode_ = mode;
    // The constructor leaves mode Ui (3) at offset 0x10; read it back once
    // so a library whose layout differs is spotted in the log (verify).
    qInfo() << "screen modes: on, ctor mode reads back"
            << mode_(static_cast<QQuickItem *>(present_.self));
    return true;
}

void ScreenModes::place(Item &item, int mode, const QRect &r)
{
    auto *q = static_cast<QQuickItem *>(item.self);
    if (r.isEmpty()) {  // off: forget the mode too, next placement re-sets it
        q->setPosition(QPointF(0, 0));
        q->setSize(QSizeF(0, 0));
        item.mode = -1;
        return;
    }
    // Geometry first, then the mode: setMode() calls update(), and the node
    // reads both at the next sync, so both must be settled before the
    // caller's own update().
    q->setPosition(QPointF(r.topLeft()));
    q->setSize(QSizeF(r.size()));
    if (item.mode != mode) {
        item.mode = mode;
        setMode_(item.self, mode);
        if (mode_ && mode_(item.self) != mode)
            qWarning() << "screen modes: mode read-back mismatch, want" << mode << "got"
                       << mode_(item.self) << "(verify)";
    }
}

void ScreenModes::setPresent(int mode, const QRect &r)
{
    if (setMode_)
        place(present_, mode, r);
}

void ScreenModes::setInk(int index, const QRect &r)
{
    if (setMode_ && index >= 0 && index < 4)
        place(ink_[index], Pen, r);
}

void ScreenModes::setSettle(int mode, const QRect &r)
{
    if (setMode_)
        place(settle_, mode, r);
}

bool ScreenModes::clearGhostingNow()
{
    return enabled() && blinkGhosts();
}
