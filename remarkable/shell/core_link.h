#pragma once

// The link to folio-remarkable (the Rust core): a private directory with the
// shared frame file and a listening unix socket, the core process started with
// QProcess, and one accepted client. Everything runs on the GUI thread.

#include <QByteArray>
#include <QObject>
#include <QString>
#include <QTimer>

#include <array>
#include <cstddef>
#include <cstdint>
#include <deque>

class QProcess;
class QSocketNotifier;

class CoreLink : public QObject {
    Q_OBJECT

public:
    explicit CoreLink(QObject *parent = nullptr);
    ~CoreLink() override;

    // Creates the private directory, frame and socket, then starts the core.
    // Returns false (nothing left behind) if any step fails.
    bool open(const QString &corePath, const QString &root);

    // The shared frame: frameBytes() bytes, 8-bit gray, top-left first.
    const uint8_t *frame() const { return frame_; }
    size_t frameBytes() const { return frameBytes_; }

    void sendPresented(int seq);
    void sendTouch(int phase, int id, int x, int y, int timeMs);
    // fx/fy in 1/256 px (0 = whole pixels only).
    void sendPen(int phase, int x, int y, int pressure, int timeMs, int fx = 0, int fy = 0);
    void sendSleep(int reason);
    void sendWake(int kind, int seconds);

    // Stops the session: STOP goes out after the queued messages (flushed for at
    // most 200 ms), 5 s for the core, then terminate (1 s), then kill (1 s).
    // Blocks the GUI thread. Emits done(code) once, after the private directory
    // is removed.
    void shutdown(int code);

signals:
    void helloReceived(int flags);
    void presentRequested(int seq, int x, int y, int w, int h, int mode, int penUps);
    void inkChanged(int on, int x, int y, int w, int h, int style, int width);
    void touchAreasChanged(int on, int x, int y, int w, int h);
    void activeReceived();
    void asleepReceived(int ok);
    void done(int code);

private:
    void onNewConnection();
    void onClientReadable();
    void onProcessFinished(int exitCode, int exitStatus);
    void onClientWritable();
    void onSocketGone();
    void onHelloTimeout();
    void handle(const uint8_t *m);
    // Outbound: whole 32-byte messages, written without blocking. A message
    // part-written is never split or dropped.
    void send(const uint8_t *buf, size_t len);
    bool makeRoom(const std::array<uint8_t, 32> &b);
    void dropMoves();
    void flush();
    void flushFor(int ms);
    void sendStop();
    void finish(int code);
    void cleanup();

    QString dir_;
    QString socketPath_;
    QString framePath_;
    QString corePath_;
    QString root_;

    int frameFd_ = -1;
    uint8_t *frame_ = nullptr;
    size_t frameBytes_ = 0;

    int listenFd_ = -1;
    int clientFd_ = -1;
    QSocketNotifier *listenNote_ = nullptr;
    QSocketNotifier *clientNote_ = nullptr;
    QSocketNotifier *writeNote_ = nullptr;  // enabled only while outq_ is not empty
    std::deque<std::array<uint8_t, 32>> outq_;
    size_t outOff_ = 0;        // bytes of outq_.front() already written
    size_t movesDropped_ = 0;  // TOUCH and PEN moves dropped or merged over the bound

    QProcess *proc_ = nullptr;
    QByteArray inbuf_;
    QTimer helloTimer_;
    bool helloSeen_ = false;
    bool stopping_ = false;
    bool done_ = false;
};
