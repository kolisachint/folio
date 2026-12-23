// folio-probe: reMarkable 2 measurement tool (throwaway). Not verified on device.
//
// Questions it answers:
//  1. Does a full-resolution gray page show, with usable full and partial refresh?
//  2. How fast does pen ink appear (pen event -> QQuickWindow::frameSwapped)?
// It excludes the panel's own refresh time, which needs a slow-motion video.

#include "page_item.h"  // g_probeMode/g_probeAB (--mode/--ab below)
#include "pen_reader.h"

#include <QCoreApplication>
#include <QDebug>
#include <QGuiApplication>
#include <QMetaEnum>
#include <QMetaObject>
#include <QQmlApplicationEngine>
#include <QSocketNotifier>
#include <QTimer>

#include <dlfcn.h>
#include <fcntl.h>
#include <unistd.h>

#include <algorithm>
#include <csignal>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

namespace {

int g_sigPipe[2] = {-1, -1};

// Async-signal-safe only: write one byte. Qt runs in the main loop.
void onSignal(int)
{
    const char c = 'q';
    ssize_t r = write(g_sigPipe[1], &c, 1);
    (void)r;
}

bool isRm2()
{
    FILE *f = fopen("/proc/device-tree/model", "rb");
    if (!f)
        return false;
    char buf[64] = {0};
    const size_t n = fread(buf, 1, sizeof buf - 1, f);
    fclose(f);
    return n > 0 && strncmp(buf, "reMarkable 2", 12) == 0;
}

// Logs the enum names of EPScreenModeItem if the symbol exists. Nothing is constructed.
void logEpMeta()
{
    const char *lib = "/usr/lib/plugins/scenegraph/libqsgepaper.so";
    void *h = dlopen(lib, RTLD_LAZY | RTLD_NOLOAD);
    if (!h)
        h = dlopen(lib, RTLD_LAZY);
    if (!h) {
        qInfo() << "epaper meta: libqsgepaper.so not loadable:" << dlerror();
        return;
    }
    const auto *mo = static_cast<const QMetaObject *>(
        dlsym(h, "_ZN16EPScreenModeItem16staticMetaObjectE"));
    if (!mo) {
        qInfo() << "epaper meta: EPScreenModeItem symbol not present, carrying on";
        return;
    }
    qInfo() << "epaper meta: class" << mo->className() << "enumerators" << mo->enumeratorCount();
    for (int i = 0; i < mo->enumeratorCount(); ++i) {
        const QMetaEnum e = mo->enumerator(i);
        qInfo() << "epaper meta: enum" << e.name();
        for (int j = 0; j < e.keyCount(); ++j)
            qInfo() << "epaper meta:   " << e.key(j) << "=" << e.value(j);
    }
}

} // namespace

int main(int argc, char *argv[])
{
    if (!isRm2()) {
        fprintf(stderr, "folio-probe: not a reMarkable 2, refusing to run\n");
        return 2;
    }

    int seconds = 120;
    const auto parseMode = [](const std::string &v) {
        // EPScreenModeItem::Mode values; anything else leaves the default.
        if (v == "pen") g_probeMode = 0;
        else if (v == "mono") g_probeMode = 1;
        else if (v == "animation") g_probeMode = 2;
        else if (v == "ui") g_probeMode = 3;
        else if (v == "content") g_probeMode = 4;
        else qWarning() << "probe: unknown --mode value, keeping plugin default:" << v.c_str();
    };
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--swap-xy")
            g_pen_options.swapXY = true;
        else if (a == "--invert-x")
            g_pen_options.invertX = true;
        else if (a == "--invert-y")
            g_pen_options.invertY = true;
        else if (a == "--pen-down" && i + 1 < argc)
            g_pen_options.penDown = atoi(argv[++i]);
        else if (a == "--pen-up" && i + 1 < argc)
            g_pen_options.penUp = atoi(argv[++i]);
        else if (a == "--dist-down" && i + 1 < argc)
            g_pen_options.distDown = atoi(argv[++i]);
        else if (a == "--dist-up" && i + 1 < argc)
            g_pen_options.distUp = atoi(argv[++i]);
        else if (a == "--seconds" && i + 1 < argc)
            seconds = atoi(argv[++i]);
        else if (a.rfind("--seconds=", 0) == 0)
            seconds = atoi(a.c_str() + 10);
        else if (a == "--mode" && i + 1 < argc)
            parseMode(argv[++i]);
        else if (a.rfind("--mode=", 0) == 0)
            parseMode(a.substr(7));
        else if (a == "--ab")
            g_probeAB = true;
    }
    seconds = std::clamp(seconds, 5, 600);
    if (g_probeAB && g_probeMode < 0) {
        g_probeMode = 0;  // --ab alone: right half demonstrates the pen mode
        qWarning() << "probe: --ab without --mode, right half shows PEN";
    }

    QGuiApplication app(argc, argv);
    qInfo() << "probe: run for" << seconds << "s (default 120, clamp 5..600)";
    qInfo() << "probe: pen options swap-xy" << g_pen_options.swapXY
            << "invert-x" << g_pen_options.invertX << "invert-y" << g_pen_options.invertY;
    qInfo() << "probe: refresh mode" << g_probeMode << "(0 pen 1 mono 2 animation 3 ui 4 content, -1 default), --ab" << g_probeAB;
    qInfo() << "probe: contact needs pressure" << g_pen_options.penDown
            << "and ends below" << g_pen_options.penUp << "; distance at most"
            << g_pen_options.distDown << "and ends above" << g_pen_options.distUp;
    logEpMeta();

    // Signals go through a pipe into the Qt loop; Qt is never called in the handler.
    if (pipe(g_sigPipe) == 0) {
        for (int fd : g_sigPipe) {
            fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK);
            fcntl(fd, F_SETFD, FD_CLOEXEC);
        }
        struct sigaction sa {};
        sa.sa_handler = onSignal;
        sigemptyset(&sa.sa_mask);
        sigaction(SIGTERM, &sa, nullptr);
        sigaction(SIGINT, &sa, nullptr);
        auto *notifier = new QSocketNotifier(g_sigPipe[0], QSocketNotifier::Read, &app);
        QObject::connect(notifier, &QSocketNotifier::activated, &app, [] {
            char b[8];
            ssize_t r = read(g_sigPipe[0], b, sizeof b);
            (void)r;
            qInfo() << "probe: signal, quitting";
            QCoreApplication::quit();
        });
    }

    QQmlApplicationEngine engine;
    QObject::connect(
        &engine, &QQmlApplicationEngine::objectCreationFailed, &app,
        [] { QCoreApplication::exit(-1); }, Qt::QueuedConnection);
    engine.loadFromModule("folioprobe", "Main");

    QTimer::singleShot(seconds * 1000, &app, [] {
        qInfo() << "probe: time is up, quitting";
        QCoreApplication::quit();
    });

    return app.exec();
}
