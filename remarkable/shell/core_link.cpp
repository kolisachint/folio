#include "core_link.h"

#include "protocol.h"

#include <QDebug>
#include <QFileInfo>
#include <QMetaObject>
#include <QProcess>
#include <QProcessEnvironment>
#include <QSocketNotifier>

#include <fcntl.h>
#include <poll.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#include <array>
#include <cerrno>
#include <cstdlib>
#include <cstring>

namespace {

constexpr int kHelloTimeoutMs = 5000;
constexpr int kStopWaitMs = 2000;
constexpr int kKillWaitMs = 1000;

std::array<uint8_t, 32> wire(const folio::Msg &m)
{
    std::array<uint8_t, 32> b{};
    folio::encode(m, b.data());
    return b;
}

} // namespace

CoreLink::CoreLink(QObject *parent) : QObject(parent)
{
    helloTimer_.setSingleShot(true);
    connect(&helloTimer_, &QTimer::timeout, this, &CoreLink::onHelloTimeout);
}

CoreLink::~CoreLink()
{
    if (proc_ && proc_->state() != QProcess::NotRunning) {
        proc_->kill();
        proc_->waitForFinished(kKillWaitMs);
    }
    cleanup();
}

bool CoreLink::open(const QString &corePath, const QString &root)
{
    corePath_ = corePath;
    root_ = root;
    if (!QFileInfo(corePath).isExecutable()) {
        qCritical() << "core: not executable:" << corePath;
        return false;
    }

    // mkdtemp creates the directory mode 0700; chmod states it again.
    const char *rt = getenv("XDG_RUNTIME_DIR");
    QByteArray tmpl = ((rt && *rt) ? QByteArray(rt) : QByteArray("/run")) + "/folio-XXXXXX";
    if (!mkdtemp(tmpl.data())) {
        qCritical() << "core: mkdtemp failed:" << strerror(errno);
        return false;
    }
    dir_ = QString::fromLocal8Bit(tmpl);
    if (chmod(tmpl.constData(), 0700) != 0) {
        qCritical() << "core: chmod 0700 failed:" << strerror(errno);
        cleanup();
        return false;
    }
    socketPath_ = dir_ + "/core.sock";
    framePath_ = dir_ + "/frame";

    // Frame: exactly width * height bytes, mapped shared.
    frameBytes_ = size_t(folio::kPageW) * size_t(folio::kPageH);
    const QByteArray framePath = framePath_.toLocal8Bit();
    frameFd_ = ::open(framePath.constData(), O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (frameFd_ < 0 || ftruncate(frameFd_, off_t(frameBytes_)) != 0) {
        qCritical() << "core: frame file:" << strerror(errno);
        cleanup();
        return false;
    }
    void *m = mmap(nullptr, frameBytes_, PROT_READ, MAP_SHARED, frameFd_, 0);
    if (m == MAP_FAILED) {
        qCritical() << "core: mmap frame:" << strerror(errno);
        cleanup();
        return false;
    }
    frame_ = static_cast<uint8_t *>(m);

    // Listening unix stream socket; one client is accepted, then the listener closes.
    const QByteArray sockPath = socketPath_.toLocal8Bit();
    sockaddr_un addr{};
    if (sockPath.size() >= int(sizeof addr.sun_path)) {
        qCritical() << "core: socket path too long";
        cleanup();
        return false;
    }
    listenFd_ = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    addr.sun_family = AF_UNIX;
    strncpy(addr.sun_path, sockPath.constData(), sizeof addr.sun_path - 1);
    if (listenFd_ < 0 || bind(listenFd_, reinterpret_cast<sockaddr *>(&addr), sizeof addr) != 0 ||
        listen(listenFd_, 1) != 0) {
        qCritical() << "core: socket:" << strerror(errno);
        cleanup();
        return false;
    }
    listenNote_ = new QSocketNotifier(listenFd_, QSocketNotifier::Read, this);
    connect(listenNote_, &QSocketNotifier::activated, this, &CoreLink::onNewConnection);

    // The core: FOLIO_SOCKET, FOLIO_FRAME, FOLIO_ROOT. Its output goes to our stdout,
    // which the run script sends to state/folio.log.
    proc_ = new QProcess(this);
    QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
    env.insert("FOLIO_SOCKET", socketPath_);
    env.insert("FOLIO_FRAME", framePath_);
    env.insert("FOLIO_ROOT", root_);
    proc_->setProcessEnvironment(env);
    proc_->setProcessChannelMode(QProcess::ForwardedChannels);
    connect(proc_, &QProcess::finished, this, &CoreLink::onProcessFinished);
    connect(proc_, &QProcess::errorOccurred, this, [this](QProcess::ProcessError e) {
        if (e == QProcess::FailedToStart) {
            qCritical() << "core: failed to start" << corePath_;
            // Queued, so open() has returned before the session ends.
            QMetaObject::invokeMethod(this, [this] { finish(1); }, Qt::QueuedConnection);
        }
    });
    proc_->start(corePath_, QStringList());
    helloTimer_.start(kHelloTimeoutMs);
    qInfo() << "core: started" << corePath_ << "frame" << framePath_;
    return true;
}

void CoreLink::onNewConnection()
{
    const int fd = accept4(listenFd_, nullptr, nullptr, SOCK_CLOEXEC | SOCK_NONBLOCK);
    if (fd < 0)
        return;
    // One client only: stop listening and remove the socket name.
    listenNote_->setEnabled(false);
    listenNote_->deleteLater();
    listenNote_ = nullptr;
    ::close(listenFd_);
    listenFd_ = -1;
    unlink(socketPath_.toLocal8Bit().constData());

    clientFd_ = fd;
    clientNote_ = new QSocketNotifier(clientFd_, QSocketNotifier::Read, this);
    connect(clientNote_, &QSocketNotifier::activated, this, &CoreLink::onClientReadable);
    qInfo() << "core: client connected";
}

void CoreLink::onClientReadable()
{
    uint8_t buf[256];
    for (;;) {
        const ssize_t n = ::read(clientFd_, buf, sizeof buf);
        if (n > 0) {
            inbuf_.append(reinterpret_cast<const char *>(buf), int(n));
            continue;
        }
        if (n < 0 && errno == EINTR)
            continue;
        if (n < 0 && errno == EAGAIN)
            break;
        onSocketGone();  // EOF or error
        return;
    }
    // Whole 32-byte messages only; a partial tail waits for the next read.
    while (inbuf_.size() >= 32) {
        uint8_t m[32];
        memcpy(m, inbuf_.constData(), 32);
        inbuf_.remove(0, 32);
        handle(m);
        if (done_)
            return;
    }
}

void CoreLink::handle(const uint8_t *raw)
{
    const folio::Msg m = folio::decode(raw);
    switch (m.type) {
    case folio::kHello:
        if (m.f[0] != int32_t(folio::kProtocolVersion)) {
            qCritical() << "core: wrong protocol version" << m.f[0];
            shutdown(1);
            return;
        }
        helloSeen_ = true;
        helloTimer_.stop();
        qInfo() << "core: hello";
        send(wire(folio::makeMsg(folio::kReady, int32_t(folio::kProtocolVersion),
                                 folio::kPageW, folio::kPageH, folio::kPagePpi))
                 .data(),
             32);
        break;
    case folio::kPresent:
        emit presentRequested(m.f[0], m.f[1], m.f[2], m.f[3], m.f[4], m.f[5]);
        break;
    case folio::kInk:
        emit inkChanged(m.f[0] != 0, m.f[1], m.f[2], m.f[3], m.f[4], m.f[5]);
        break;
    case folio::kQuit:
        qInfo() << "core: quit requested by core";
        shutdown(0);
        break;
    default:
        break;  // unknown types are ignored
    }
}

void CoreLink::sendPresented(int seq)
{
    send(wire(folio::makeMsg(folio::kPresented, seq)).data(), 32);
}

void CoreLink::sendTouch(int phase, int id, int x, int y, int timeMs)
{
    send(wire(folio::makeMsg(folio::kTouch, phase, id, x, y, timeMs)).data(), 32);
}

void CoreLink::sendPen(int phase, int x, int y, int pressure, int timeMs)
{
    send(wire(folio::makeMsg(folio::kPen, phase, x, y, pressure, timeMs)).data(), 32);
}

void CoreLink::sendStop()
{
    send(wire(folio::makeMsg(folio::kStop, 0)).data(), 32);
}

void CoreLink::send(const uint8_t *buf, size_t len)
{
    if (clientFd_ < 0)
        return;
    size_t off = 0;
    int waits = 0;
    while (off < len) {
        const ssize_t n = ::send(clientFd_, buf + off, len - off, MSG_NOSIGNAL);
        if (n > 0) {
            off += size_t(n);
            continue;
        }
        if (n < 0 && errno == EINTR)
            continue;
        if (n < 0 && errno == EAGAIN && waits++ < 50) {
            pollfd p{clientFd_, POLLOUT, 0};
            poll(&p, 1, 100);
            continue;
        }
        qWarning() << "core: send failed:" << strerror(errno);
        return;
    }
}

void CoreLink::onProcessFinished(int exitCode, int exitStatus)
{
    if (stopping_ || done_)
        return;  // shutdown() reports its own code
    const int code = exitStatus == QProcess::NormalExit ? exitCode : 1;
    qInfo() << "core: exited with" << code;
    finish(code);
}

void CoreLink::onSocketGone()
{
    if (stopping_ || done_)
        return;
    qWarning() << "core: socket closed";
    // The core should be exiting. Give it 2 s to report its exit code, then kill it.
    int code = 1;
    if (proc_->state() != QProcess::NotRunning) {
        if (proc_->waitForFinished(kStopWaitMs)) {
            code = proc_->exitStatus() == QProcess::NormalExit ? proc_->exitCode() : 1;
        } else {
            qWarning() << "core: still running after socket closed, killing";
            proc_->kill();
            proc_->waitForFinished(kKillWaitMs);
        }
    }
    finish(code);  // no-op if the finished signal already ended the session
}

void CoreLink::onHelloTimeout()
{
    if (helloSeen_ || done_)
        return;
    qCritical() << "core: no HELLO within 5 s";
    shutdown(1);
}

void CoreLink::shutdown(int code)
{
    if (done_ || stopping_)
        return;
    stopping_ = true;
    helloTimer_.stop();
    if (proc_ && proc_->state() != QProcess::NotRunning) {
        sendStop();
        if (!proc_->waitForFinished(kStopWaitMs)) {
            qWarning() << "core: no exit 2 s after STOP, terminating";
            proc_->terminate();
            if (!proc_->waitForFinished(kKillWaitMs)) {
                qWarning() << "core: still running, killing";
                proc_->kill();
                proc_->waitForFinished(kKillWaitMs);
            }
        }
    }
    finish(code);
}

void CoreLink::finish(int code)
{
    if (done_)
        return;
    done_ = true;
    cleanup();
    emit done(code);
}

void CoreLink::cleanup()
{
    // Notifiers may be on the call stack, so they are deleted later.
    for (QSocketNotifier *n : {listenNote_, clientNote_}) {
        if (n) {
            n->setEnabled(false);
            n->deleteLater();
        }
    }
    listenNote_ = nullptr;
    clientNote_ = nullptr;
    if (clientFd_ >= 0) {
        ::close(clientFd_);
        clientFd_ = -1;
    }
    if (listenFd_ >= 0) {
        ::close(listenFd_);
        listenFd_ = -1;
    }
    if (frame_) {
        munmap(frame_, frameBytes_);
        frame_ = nullptr;
    }
    if (frameFd_ >= 0) {
        ::close(frameFd_);
        frameFd_ = -1;
    }
    if (!socketPath_.isEmpty())
        unlink(socketPath_.toLocal8Bit().constData());
    if (!framePath_.isEmpty())
        unlink(framePath_.toLocal8Bit().constData());
    if (!dir_.isEmpty()) {
        rmdir(dir_.toLocal8Bit().constData());
        dir_.clear();
    }
}
