#pragma once

// The sd_notify protocol without libsystemd: one datagram to the unix socket
// named in $NOTIFY_SOCKET ("/path", or "@name" for an abstract socket). Plain
// POSIX, GUI thread only. Does nothing when the variable is unset or bad, so a
// run outside systemd is unchanged. Never blocks: a lost datagram is one
// missed ping of four.

#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

class SystemdNotify {
public:
    // Reads $NOTIFY_SOCKET and removes it, so the core does not inherit it.
    SystemdNotify()
    {
        const char *e = getenv("NOTIFY_SOCKET");
        if (e)
            path_ = e;
        unsetenv("NOTIFY_SOCKET");
        if (path_.empty())
            return;
        // Needs a name after '/' or '@', and room for the final NUL.
        if ((path_[0] != '/' && path_[0] != '@') || path_.size() < 2 ||
            path_.size() >= sizeof(sockaddr_un::sun_path)) {
            fprintf(stderr, "notify: unusable NOTIFY_SOCKET, no watchdog pings\n");
            path_.clear();
            return;
        }
        fd_ = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
        if (fd_ < 0)
            perror("notify: socket");
    }
    ~SystemdNotify()
    {
        if (fd_ >= 0)
            close(fd_);
    }
    SystemdNotify(const SystemdNotify &) = delete;
    SystemdNotify &operator=(const SystemdNotify &) = delete;

    bool active() const { return fd_ >= 0; }

    bool send(const char *state) const
    {
        if (fd_ < 0)
            return false;
        sockaddr_un addr{};
        addr.sun_family = AF_UNIX;
        memcpy(addr.sun_path, path_.data(), path_.size());
        socklen_t len = socklen_t(offsetof(sockaddr_un, sun_path) + path_.size());
        if (path_[0] == '@')
            addr.sun_path[0] = '\0';  // abstract: the length ends the name, no NUL
        else
            ++len;  // a path includes its final NUL
        const size_t n = strlen(state);
        return sendto(fd_, state, n, MSG_NOSIGNAL | MSG_DONTWAIT,
                      reinterpret_cast<const sockaddr *>(&addr), len) == ssize_t(n);
    }

private:
    std::string path_;
    int fd_ = -1;
};
