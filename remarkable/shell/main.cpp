// folio-shell: the screen, touch and pen half of Folio on the reMarkable 2.
// It starts the Rust core (folio-remarkable), speaks the contract in
// remarkable/docs/ARCHITECTURE.md, and quits with the core's exit code.
//
// Usage (run-on-tablet.sh passes these):
//   folio-shell [-platform epaper] [--core PATH] [--root DIR]
//               [--pen-down N] [--pen-up N] [--dist-down N] [--dist-up N]
// Defaults: core = folio-remarkable next to this binary, root = /home/root/folio,
// pen-down 200, pen-up 100 (raw ABS_PRESSURE), dist-down 12, dist-up 20 (raw
// ABS_DISTANCE). Not verified on device yet.

#include "core_link.h"
#include "page_view.h"
#include "systemd_notify.h"

#include <QCoreApplication>
#include <QDebug>
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QSocketNotifier>
#include <QTimer>

#include <fcntl.h>
#include <unistd.h>

#include <csignal>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

namespace {

// A quarter of WatchdogSec=60 (folio-app.service, run-on-tablet.sh).
constexpr int kWatchdogPingMs = 15000;

int g_sigPipe[2] = {-1, -1};

// Async-signal-safe only: write one byte. The Qt loop does the shutdown.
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

void usage()
{
    fprintf(stderr,
            "usage: folio-shell [--core PATH] [--root DIR] [--pen-down N] [--pen-up N]\n"
            "                   [--dist-down N] [--dist-up N]\n");
}

} // namespace

int main(int argc, char *argv[])
{
    // Refuse before anything else: this binary only runs on a reMarkable 2.
    if (!isRm2()) {
        fprintf(stderr, "folio-shell: not a reMarkable 2, refusing to run\n");
        return 2;
    }

    // Our own options; anything else (such as -platform) is left for Qt.
    std::string corePath;
    std::string root = "/home/root/folio";
    int penDown = 200;
    int penUp = 100;
    int distDown = 12;
    int distUp = 20;
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        const bool hasNext = i + 1 < argc;
        if (a == "--core" && hasNext)
            corePath = argv[++i];
        else if (a == "--root" && hasNext)
            root = argv[++i];
        else if (a == "--pen-down" && hasNext)
            penDown = atoi(argv[++i]);
        else if (a == "--pen-up" && hasNext)
            penUp = atoi(argv[++i]);
        else if (a == "--dist-down" && hasNext)
            distDown = atoi(argv[++i]);
        else if (a == "--dist-up" && hasNext)
            distUp = atoi(argv[++i]);
        else if (a == "-h" || a == "--help") {
            usage();
            return 0;
        }
    }
    if (penDown < 0 || penDown > 4095 || penUp < 0 || penUp >= penDown) {
        fprintf(stderr, "folio-shell: need 0 <= pen-up < pen-down <= 4095\n");
        return 2;
    }

    if (distDown < 0 || distDown > distUp || distUp > 255) {
        fprintf(stderr, "folio-shell: need 0 <= dist-down <= dist-up <= 255\n");
        return 2;
    }

    QGuiApplication app(argc, argv);
    if (corePath.empty())
        corePath = QCoreApplication::applicationDirPath().toStdString() + "/folio-remarkable";
    qInfo() << "shell: core" << QString::fromStdString(corePath) << "root"
            << QString::fromStdString(root) << "pen-down" << penDown << "pen-up" << penUp;

    // Set when the session ends. exit() before exec() has no effect in Qt, so a
    // code that arrives before the loop starts is returned from main instead.
    int sessionCode = -1;

    // Before the core starts, so the core does not inherit NOTIFY_SOCKET.
    const SystemdNotify notify;

    // Declared before the engine: the engine (and the page) go first.
    CoreLink link;
    if (!link.open(QString::fromStdString(corePath), QString::fromStdString(root))) {
        qCritical() << "shell: cannot start the core";
        return 1;
    }
    QObject::connect(&link, &CoreLink::done, &app, [&sessionCode](int code) {
        qInfo() << "shell: session over, exit" << code;
        sessionCode = code;
        QCoreApplication::exit(code);
    });

    // SIGTERM and SIGINT go through a pipe into the Qt loop: STOP, then the core is ended.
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
        QObject::connect(notifier, &QSocketNotifier::activated, &app, [&link] {
            char b[8];
            ssize_t r = read(g_sigPipe[0], b, sizeof b);
            (void)r;
            qInfo() << "shell: signal, stopping the core";
            link.shutdown(0);
        });
    }

    QQmlApplicationEngine engine;
    // Through shutdown, so the core saves before the shell exits.
    QObject::connect(
        &engine, &QQmlApplicationEngine::objectCreationFailed, &app,
        [&link] { link.shutdown(1); }, Qt::QueuedConnection);
    engine.loadFromModule("folioshell", "Main");
    if (engine.rootObjects().isEmpty()) {
        link.shutdown(1);
        return 1;
    }

    auto *page = engine.rootObjects().first()->findChild<PageView *>();
    if (!page) {
        qCritical() << "shell: no PageView in Main.qml";
        link.shutdown(1);
        return 1;
    }
    page->setPenThresholds(penDown, penUp, distDown, distUp);
    page->attachCore(&link);
    QObject::connect(page, &PageView::exitRequested, &app, [&link] {
        qInfo() << "shell: five fingers held, quitting";
        link.shutdown(0);
    });

    // The watchdog: pings come from the GUI thread, so a hung GUI thread stops
    // them and systemd ends the unit (ExecStopPost then brings xochitl back).
    // shutdown() blocks this thread for about 7 s at most, well inside 60 s.
    QTimer watchdog;
    if (notify.active()) {
        QObject::connect(&watchdog, &QTimer::timeout, &app,
                         [&notify] { notify.send("WATCHDOG=1"); });
        watchdog.start(kWatchdogPingMs);
        const bool sent = notify.send("READY=1") && notify.send("WATCHDOG=1");
        qInfo() << "shell: watchdog pings every" << kWatchdogPingMs << "ms, first sent" << sent;
    }

    if (sessionCode >= 0)
        return sessionCode;  // the session ended before the loop started
    return app.exec();
}
