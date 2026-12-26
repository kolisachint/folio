// folio-shell: the screen, touch and pen half of Folio on the reMarkable 2.
// It starts the Rust core (folio-remarkable), speaks the contract in
// remarkable/docs/ARCHITECTURE.md, and quits with the core's exit code.
//
// Usage (run-on-tablet.sh passes these):
//   folio-shell [-platform epaper] [--core PATH] [--root DIR]
//               [--pen-down N] [--pen-up N] [--dist-down N] [--dist-up N]
//               [--idle-minutes N] [--sleep-minutes N] [--screen-modes] [--trace-ink]
//               [--sleep-test N] [--sleep-seconds N]
// Defaults: core = folio-remarkable next to this binary, root = /home/root/folio,
// pen-down 200, pen-up 100 (raw ABS_PRESSURE), dist-down 12, dist-up 20 (raw
// ABS_DISTANCE), idle-minutes 10 (0 = never quit when idle), sleep-minutes 5
// (0 = never suspend, not by the power button either; sleeper.h). For tests on
// the tablet: --sleep-test N (10..600) sets the wake alarm N s ahead, allows
// external power and takes that wake as an ordinary one; only with it,
// --sleep-seconds N replaces the sleep minutes. The pen thresholds
// normally come from <root>/state/pen.conf (pen_config.h, re-read live); the
// four --pen-* / --dist-* options, when given, win over that file. Screen modes are on
// by default through pen.conf screen_modes = 1 (screen_modes.h); --screen-modes forces
// them on at start regardless of the file. Setting 0 in pen.conf counts from the next start.

#include "core_link.h"
#include "page_view.h"
#include "sleeper.h"
#include "systemd_notify.h"
#ifdef FOLIO_HOST_TEST
#include "tests/host_driver.h"
#endif

#include <QCoreApplication>
#include <QDebug>
#include <QElapsedTimer>
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QSocketNotifier>
#include <QTimer>

#include <fcntl.h>
#include <unistd.h>

#include <algorithm>
#include <csignal>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>

namespace {

// A quarter of WatchdogSec=60 (folio-app.service, run-on-tablet.sh).
constexpr int kWatchdogPingMs = 15000;

constexpr int kMaxIdleMinutes = 1440;

int g_sigPipe[2] = {-1, -1};

// Async-signal-safe only: write one byte. The Qt loop does the shutdown.
void onSignal(int)
{
    const char c = 'q';
    ssize_t r = write(g_sigPipe[1], &c, 1);
    (void)r;
}

// Digits only, 0..max. -1 for anything else.
int parseDigits(const char *s, int max)
{
    int n = 0;
    if (!*s)
        return -1;
    for (; *s; ++s) {
        if (*s < '0' || *s > '9')
            return -1;
        n = n * 10 + (*s - '0');
        if (n > max)
            return -1;
    }
    return n;
}

bool isRm2()
{
#ifdef FOLIO_HOST_TEST
    return true;  // the CMake option for tests/shell-smoke.py, never in a release
#endif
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
            "                   [--dist-down N] [--dist-up N] [--idle-minutes N]\n"
            "                   [--sleep-minutes N] [--screen-modes] [--trace-ink]\n"
            "                   [--sleep-test N [--sleep-seconds N]]\n");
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
    // Whether each threshold option was actually given: only then does it
    // win over pen.conf (page_view.h, setPenCliOverrides).
    bool penDownSet = false, penUpSet = false, distDownSet = false, distUpSet = false;
    int idleMinutes = 10;
    int sleepMinutes = 5;
    int sleepTest = 0;     // 0 = not given
    int sleepSeconds = 0;  // 0 = not given
    bool screenModes = false;
    bool traceInk = false;
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        const bool hasNext = i + 1 < argc;
        if (a == "--core" && hasNext)
            corePath = argv[++i];
        else if (a == "--root" && hasNext)
            root = argv[++i];
        else if (a == "--pen-down" && hasNext) {
            penDown = atoi(argv[++i]);
            penDownSet = true;
        } else if (a == "--pen-up" && hasNext) {
            penUp = atoi(argv[++i]);
            penUpSet = true;
        } else if (a == "--dist-down" && hasNext) {
            distDown = atoi(argv[++i]);
            distDownSet = true;
        } else if (a == "--dist-up" && hasNext) {
            distUp = atoi(argv[++i]);
            distUpSet = true;
        }
        else if (a == "--idle-minutes")
            idleMinutes = hasNext ? parseDigits(argv[++i], kMaxIdleMinutes) : -1;
        else if (a == "--sleep-minutes")
            sleepMinutes = hasNext ? parseDigits(argv[++i], kMaxIdleMinutes) : -1;
        else if (a == "--sleep-test") {
            sleepTest = hasNext ? parseDigits(argv[++i], 600) : -1;
            if (sleepTest < 10)
                sleepTest = -1;
        } else if (a == "--sleep-seconds") {
            sleepSeconds = hasNext ? parseDigits(argv[++i], 86400) : -1;
            if (sleepSeconds == 0)
                sleepSeconds = -1;
        }
        else if (a == "--screen-modes")
            screenModes = true;
        else if (a == "--trace-ink")
            traceInk = true;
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

    if (idleMinutes < 0) {
        fprintf(stderr, "folio-shell: --idle-minutes needs a whole number, 0 to %d (0 = never)\n",
                kMaxIdleMinutes);
        return 2;
    }

    if (sleepMinutes < 0 || sleepTest < 0 || sleepSeconds < 0) {
        fprintf(stderr,
                "folio-shell: need --sleep-minutes 0 to %d, --sleep-test 10 to 600, "
                "--sleep-seconds 1 to 86400\n",
                kMaxIdleMinutes);
        return 2;
    }

    // Qt waits this many ms before it draws an update, to gather more of them:
    // 5 by default. Without the wait live ink is drawn 1.5 ms after the pen's
    // event instead of 6.5 (measured on the tablet).
    if (!qEnvironmentVariableIsSet("QT_QPA_UPDATE_IDLE_TIME"))
        qputenv("QT_QPA_UPDATE_IDLE_TIME", "0");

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
    if (traceInk) {
        page->setTraceInk(true);
        page->keepTraceInk();
    }
    page->setPenConfigFile(QString::fromStdString(root + "/state/pen.conf"));
    page->setPenCliOverrides(penDownSet, penDown, penUpSet, penUp, distDownSet, distDown,
                             distUpSet, distUp);
    page->attachCore(&link);
    if (screenModes)
        page->useScreenModes();
#ifdef FOLIO_HOST_TEST
    HostDriver driver(page);
#endif
    QObject::connect(page, &PageView::exitRequested, &app, [&link] {
        qInfo() << "shell: five fingers held, quitting";
        link.shutdown(0);
    });

    // Idle exit: while Folio runs xochitl is stopped, and the shell's own sleep
    // (below) does not happen on external power, on a low battery or after a
    // failed attempt. So after a while without contact Folio quits normally: the
    // core saves, xochitl returns and can sleep. One timer, set to the time left.
    // Work the core reports without a touch (a phone transfer) counts as contact.
    QElapsedTimer active;
    QObject::connect(&link, &CoreLink::activeReceived, &app, [&active] { active.start(); });
    QTimer idle;
    idle.setSingleShot(true);
    if (idleMinutes > 0) {
        const qint64 limitMs = qint64(idleMinutes) * 60000;
        QObject::connect(&idle, &QTimer::timeout, &app, [&idle, &link, &active, page, limitMs, idleMinutes] {
            qint64 quiet = page->idleMs();
            if (active.isValid())
                quiet = std::min(quiet, active.elapsed());
            const qint64 left = limitMs - quiet;
            if (left > 0) {
                idle.start(int(left));
                return;
            }
            qInfo() << "shell: no touch or pen contact for" << idleMinutes << "minutes, quitting";
            link.shutdown(0);
        });
        idle.start(int(limitMs));
        qInfo() << "shell: idle exit after" << idleMinutes << "minutes";
    } else {
        qInfo() << "shell: idle exit off";
    }

    // Sleep (sleeper.h), after the idle exit's state so a wake can restart it.
    std::unique_ptr<Sleeper> sleeper;
    if (sleepSeconds > 0 && sleepTest == 0)
        qWarning() << "sleep: --sleep-seconds counts only with --sleep-test";
    const qint64 sleepMs = sleepTest > 0 && sleepSeconds > 0 ? qint64(sleepSeconds) * 1000
                                                             : qint64(sleepMinutes) * 60000;
    if (sleepMs > 0) {
        sleeper = std::make_unique<Sleeper>(&link, page, sleepMs, sleepTest);
        QObject::connect(sleeper.get(), &Sleeper::woke, &app, [&active] { active.start(); });
    } else {
        qInfo() << "sleep: off";
    }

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
