/*
 * Syntra Cross-Platform Non-Blocking OS I/O Poller (syntra_io.c)
 *
 * Shared identically by the Rust interpreter (linked via crates/runtime/build.rs)
 * and native Cranelift / LLVM binaries (compiled with -DSYNTRA_ENABLE_IO).
 *
 * Platform backends:
 *   - macOS / BSD: kqueue (EVFILT_READ, EVFILT_WRITE, EVFILT_USER lock-free wake)
 *   - Linux:       epoll_create1(EPOLL_CLOEXEC) + eventfd(EFD_NONBLOCK) wake
 *   - Windows:     IOCP (CreateIoCompletionPort + GetQueuedCompletionStatusEx +
 *                  PostQueuedCompletionStatus wake + O(1) zero-byte WSARecv with
 *                  cancel-safe ref-counted OVERLAPPED lifecycle + WSAEventSelect
 *                  listener bridge + backpressure-only WSAPoll write readiness)
 *
 * Semantics: uniform level-triggered readiness across all 3 platforms.
 * Event flags bitmask:
 *   SYNTRA_IO_READ   = 1
 *   SYNTRA_IO_WRITE  = 2
 *   SYNTRA_IO_CLOSED = 4
 *   SYNTRA_IO_ERROR  = 8
 *   SYNTRA_IO_WAKE   = 16
 */

#if defined(_WIN32)
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0600
#endif
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#elif defined(__APPLE__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__)
#if defined(__APPLE__)
#define _DARWIN_C_SOURCE 1
#endif
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sys/event.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>
#elif defined(__linux__)
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
#else
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#endif

#include <limits.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SYNTRA_IO_READ   1
#define SYNTRA_IO_WRITE  2
#define SYNTRA_IO_CLOSED 4
#define SYNTRA_IO_ERROR  8
#define SYNTRA_IO_WAKE   16

#define SYNTRA_IO_MAX_BATCH 4096

typedef struct syntra_io_poller syntra_io_poller_t;

static void syntra_io_set_err(char* err_buf, size_t err_cap, const char* msg) {
    if (!err_buf || err_cap == 0) return;
    if (!msg) msg = "I/O poller operation failed";
    snprintf(err_buf, err_cap, "%s", msg);
}

static uint64_t syntra_io_now_ms(void) {
#if defined(_WIN32)
    return (uint64_t)GetTickCount64();
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) == 0) {
        return (uint64_t)ts.tv_sec * 1000u + (uint64_t)(ts.tv_nsec / 1000000L);
    }
    return 0;
#endif
}

void syntra_io_raise_nofile_limit(int64_t desired) {
#if defined(_WIN32)
    (void)desired;
#else
    if (desired <= 0) desired = 65536;
    struct rlimit rl;
    if (getrlimit(RLIMIT_NOFILE, &rl) != 0) return;

    rlim_t target = (rlim_t)desired;
#if defined(__APPLE__)
    int max_per_proc = 0;
    size_t sz = sizeof(max_per_proc);
    if (sysctlbyname("kern.maxfilesperproc", &max_per_proc, &sz, NULL, 0) == 0 && max_per_proc > 0) {
        if (target > (rlim_t)max_per_proc) {
            target = (rlim_t)max_per_proc;
        }
    } else if (target > 10240u) {
        target = 10240u;
    }
#endif
    if (rl.rlim_max != RLIM_INFINITY && target > rl.rlim_max) {
        target = rl.rlim_max;
    }
    if (rl.rlim_cur < target) {
        rl.rlim_cur = target;
        (void)setrlimit(RLIMIT_NOFILE, &rl);
    }
#endif
}

int syntra_io_set_nonblocking(intptr_t fd, int enabled, char* err_buf, size_t err_cap) {
#if defined(_WIN32)
    SOCKET sock = (SOCKET)fd;
    if (sock == INVALID_SOCKET) {
        syntra_io_set_err(err_buf, err_cap, "invalid socket handle");
        return -1;
    }
    u_long mode = enabled ? 1UL : 0UL;
    if (ioctlsocket(sock, FIONBIO, &mode) != 0) {
        syntra_io_set_err(err_buf, err_cap, "ioctlsocket(FIONBIO) failed");
        return -1;
    }
    return 0;
#else
    int sfd = (int)fd;
    if (sfd < 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid file descriptor");
        return -1;
    }
    int flags = fcntl(sfd, F_GETFL, 0);
    if (flags < 0) {
        syntra_io_set_err(err_buf, err_cap, "fcntl(F_GETFL) failed");
        return -1;
    }
    int next_flags = enabled ? (flags | O_NONBLOCK) : (flags & ~O_NONBLOCK);
    if (next_flags != flags && fcntl(sfd, F_SETFL, next_flags) < 0) {
        syntra_io_set_err(err_buf, err_cap, "fcntl(F_SETFL) failed");
        return -1;
    }
    return 0;
#endif
}

/* =========================================================================
 * Backend 1: macOS / BSD kqueue
 * ========================================================================= */
#if defined(__APPLE__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__)

#define SYNTRA_KQ_WAKE_IDENT ((uintptr_t)0x53594E57u) /* "SYNW" */

struct syntra_io_poller {
    int kq_fd;
    pthread_mutex_t lock;
    int closed;
};

const char* syntra_io_poller_backend(void) {
    return "kqueue";
}

syntra_io_poller_t* syntra_io_poller_create(char* err_buf, size_t err_cap) {
    syntra_io_raise_nofile_limit(65536);
    int kq = kqueue();
    if (kq < 0) {
        syntra_io_set_err(err_buf, err_cap, "kqueue() failed");
        return NULL;
    }
    (void)fcntl(kq, F_SETFD, FD_CLOEXEC);

    struct kevent wake_ev;
    EV_SET(&wake_ev, SYNTRA_KQ_WAKE_IDENT, EVFILT_USER, EV_ADD | EV_CLEAR, 0, 0, NULL);
    if (kevent(kq, &wake_ev, 1, NULL, 0, NULL) < 0) {
        close(kq);
        syntra_io_set_err(err_buf, err_cap, "kqueue failed to register EVFILT_USER wake event");
        return NULL;
    }

    syntra_io_poller_t* p = (syntra_io_poller_t*)calloc(1, sizeof(syntra_io_poller_t));
    if (!p) {
        close(kq);
        syntra_io_set_err(err_buf, err_cap, "out of memory allocating IoPoller");
        return NULL;
    }
    p->kq_fd = kq;
    p->closed = 0;
    pthread_mutex_init(&p->lock, NULL);
    return p;
}

void syntra_io_poller_destroy(syntra_io_poller_t* p) {
    if (!p) return;
    pthread_mutex_lock(&p->lock);
    int fd = p->kq_fd;
    p->kq_fd = -1;
    p->closed = 1;
    pthread_mutex_unlock(&p->lock);
    if (fd >= 0) {
        close(fd);
    }
    pthread_mutex_destroy(&p->lock);
    free(p);
}

static int syntra_kq_apply_interest(
    syntra_io_poller_t* p,
    int sfd,
    int64_t token,
    int interest,
    int is_new,
    char* err_buf,
    size_t err_cap
) {
    if (!p || sfd < 0 || token <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid IoPoller, socket, or token (token must be >= 1)");
        return -1;
    }
    pthread_mutex_lock(&p->lock);
    if (p->closed || p->kq_fd < 0) {
        pthread_mutex_unlock(&p->lock);
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }

    struct kevent changes[2];
    int nchanges = 0;
    void* udata = (void*)(intptr_t)token;

    if (interest & SYNTRA_IO_READ) {
        EV_SET(&changes[nchanges++], (uintptr_t)sfd, EVFILT_READ, EV_ADD | EV_ENABLE, 0, 0, udata);
    } else if (!is_new) {
        EV_SET(&changes[nchanges++], (uintptr_t)sfd, EVFILT_READ, EV_DELETE, 0, 0, NULL);
    }

    if (interest & SYNTRA_IO_WRITE) {
        EV_SET(&changes[nchanges++], (uintptr_t)sfd, EVFILT_WRITE, EV_ADD | EV_ENABLE, 0, 0, udata);
    } else if (!is_new) {
        EV_SET(&changes[nchanges++], (uintptr_t)sfd, EVFILT_WRITE, EV_DELETE, 0, 0, NULL);
    }

    int rc = 0;
    for (int i = 0; i < nchanges; i++) {
        /* Pass eventlist=NULL, nevents=0 so kevent applies the change immediately,
         * never blocks waiting for events, and never consumes pending queue events. */
        int kr = kevent(p->kq_fd, &changes[i], 1, NULL, 0, NULL);
        if (kr < 0) {
            if ((changes[i].flags & EV_DELETE) && (errno == ENOENT || errno == EBADF)) {
                continue;
            }
            rc = -1;
            syntra_io_set_err(err_buf, err_cap, "kevent registration failed");
            break;
        }
    }

    pthread_mutex_unlock(&p->lock);
    return rc;
}

int syntra_io_poller_register(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    int is_listener,
    char* err_buf,
    size_t err_cap
) {
    (void)is_listener;
    return syntra_kq_apply_interest(p, (int)fd, token, interest, 1, err_buf, err_cap);
}

int syntra_io_poller_modify(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    char* err_buf,
    size_t err_cap
) {
    return syntra_kq_apply_interest(p, (int)fd, token, interest, 0, err_buf, err_cap);
}

int syntra_io_poller_deregister(
    syntra_io_poller_t* p,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
) {
    (void)err_buf;
    (void)err_cap;
    if (!p || (int)fd < 0) return 0;
    pthread_mutex_lock(&p->lock);
    if (p->closed || p->kq_fd < 0) {
        pthread_mutex_unlock(&p->lock);
        return 0;
    }
    struct kevent dels[2];
    EV_SET(&dels[0], (uintptr_t)(int)fd, EVFILT_READ, EV_DELETE, 0, 0, NULL);
    EV_SET(&dels[1], (uintptr_t)(int)fd, EVFILT_WRITE, EV_DELETE, 0, 0, NULL);
    /* Delete individually so ENOENT on EVFILT_WRITE never aborts deleting EVFILT_READ. */
    (void)kevent(p->kq_fd, &dels[0], 1, NULL, 0, NULL);
    (void)kevent(p->kq_fd, &dels[1], 1, NULL, 0, NULL);
    pthread_mutex_unlock(&p->lock);
    return 0;
}

int syntra_io_poller_wake(syntra_io_poller_t* p, char* err_buf, size_t err_cap) {
    if (!p) {
        syntra_io_set_err(err_buf, err_cap, "IoPoller is null");
        return -1;
    }
    pthread_mutex_lock(&p->lock);
    int kq = p->closed ? -1 : p->kq_fd;
    pthread_mutex_unlock(&p->lock);
    if (kq < 0) {
        return 0;
    }
    struct kevent trig;
    EV_SET(&trig, SYNTRA_KQ_WAKE_IDENT, EVFILT_USER, 0, NOTE_TRIGGER, 0, NULL);
    int rc = kevent(kq, &trig, 1, NULL, 0, NULL);
    if (rc < 0 && errno != EBADF) {
        syntra_io_set_err(err_buf, err_cap, "kqueue wake failed");
        return -1;
    }
    return 0;
}

int syntra_io_poller_poll(
    syntra_io_poller_t* p,
    int64_t* out_tokens,
    int64_t* out_flags,
    int max_events,
    int timeout_ms,
    char* err_buf,
    size_t err_cap
) {
    if (!p || !out_tokens || !out_flags || max_events <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid arguments to IoPoller.poll");
        return -1;
    }
    pthread_mutex_lock(&p->lock);
    int kq = p->closed ? -1 : p->kq_fd;
    pthread_mutex_unlock(&p->lock);
    if (kq < 0) {
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }

    int batch = max_events > SYNTRA_IO_MAX_BATCH ? SYNTRA_IO_MAX_BATCH : max_events;
    struct kevent stack_evs[256];
    struct kevent* evs = stack_evs;
    if (batch > 256) {
        evs = (struct kevent*)malloc((size_t)batch * sizeof(struct kevent));
        if (!evs) {
            syntra_io_set_err(err_buf, err_cap, "out of memory allocating kevent buffer");
            return -1;
        }
    }

    uint64_t deadline = (timeout_ms > 0) ? (syntra_io_now_ms() + (uint64_t)timeout_ms) : 0;
    int n = 0;
    for (;;) {
        struct timespec ts;
        struct timespec* tsp = NULL;
        if (timeout_ms == 0) {
            ts.tv_sec = 0;
            ts.tv_nsec = 0;
            tsp = &ts;
        } else if (timeout_ms > 0) {
            uint64_t now = syntra_io_now_ms();
            uint64_t rem = (now < deadline) ? (deadline - now) : 0;
            ts.tv_sec = (time_t)(rem / 1000u);
            ts.tv_nsec = (long)((rem % 1000u) * 1000000u);
            tsp = &ts;
        }
        n = kevent(kq, NULL, 0, evs, batch, tsp);
        if (n < 0 && errno == EINTR) {
            if (timeout_ms == 0) {
                n = 0;
                break;
            }
            if (timeout_ms > 0 && syntra_io_now_ms() >= deadline) {
                n = 0;
                break;
            }
            continue;
        }
        break;
    }

    if (n < 0) {
        if (evs != stack_evs) free(evs);
        syntra_io_set_err(err_buf, err_cap, "kevent() poll failed");
        return -1;
    }

    int out_count = 0;
    for (int i = 0; i < n && out_count < max_events; i++) {
        struct kevent* ev = &evs[i];
        if (ev->filter == EVFILT_USER && ev->ident == SYNTRA_KQ_WAKE_IDENT) {
            out_tokens[out_count] = 0;
            out_flags[out_count] = SYNTRA_IO_WAKE;
            out_count++;
            continue;
        }
        int64_t flags = 0;
        if (ev->filter == EVFILT_READ) {
            flags |= SYNTRA_IO_READ;
        } else if (ev->filter == EVFILT_WRITE) {
            flags |= SYNTRA_IO_WRITE;
        }
        if (ev->flags & EV_EOF) {
            flags |= SYNTRA_IO_CLOSED;
        }
        if (ev->flags & EV_ERROR) {
            flags |= SYNTRA_IO_ERROR;
        }
        if (flags != 0) {
            out_tokens[out_count] = (int64_t)(intptr_t)ev->udata;
            out_flags[out_count] = flags;
            out_count++;
        }
    }

    if (evs != stack_evs) free(evs);
    return out_count;
}

/* =========================================================================
 * Backend 2: Linux epoll + eventfd
 * ========================================================================= */
#elif defined(__linux__)

#define SYNTRA_EPOLL_WAKE_SENTINEL UINT64_MAX

struct syntra_io_poller {
    int ep_fd;
    int wake_fd;
    pthread_mutex_t lock;
    int closed;
};

const char* syntra_io_poller_backend(void) {
    return "epoll";
}

syntra_io_poller_t* syntra_io_poller_create(char* err_buf, size_t err_cap) {
    syntra_io_raise_nofile_limit(65536);
    int ep = epoll_create1(EPOLL_CLOEXEC);
    if (ep < 0) {
        syntra_io_set_err(err_buf, err_cap, "epoll_create1() failed");
        return NULL;
    }
    int wfd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    if (wfd < 0) {
        close(ep);
        syntra_io_set_err(err_buf, err_cap, "eventfd() failed");
        return NULL;
    }

    struct epoll_event ev;
    memset(&ev, 0, sizeof(ev));
    ev.events = EPOLLIN;
    ev.data.u64 = SYNTRA_EPOLL_WAKE_SENTINEL;
    if (epoll_ctl(ep, EPOLL_CTL_ADD, wfd, &ev) < 0) {
        close(wfd);
        close(ep);
        syntra_io_set_err(err_buf, err_cap, "epoll_ctl failed to add wake eventfd");
        return NULL;
    }

    syntra_io_poller_t* p = (syntra_io_poller_t*)calloc(1, sizeof(syntra_io_poller_t));
    if (!p) {
        close(wfd);
        close(ep);
        syntra_io_set_err(err_buf, err_cap, "out of memory allocating IoPoller");
        return NULL;
    }
    p->ep_fd = ep;
    p->wake_fd = wfd;
    p->closed = 0;
    pthread_mutex_init(&p->lock, NULL);
    return p;
}

void syntra_io_poller_destroy(syntra_io_poller_t* p) {
    if (!p) return;
    pthread_mutex_lock(&p->lock);
    int ep = p->ep_fd;
    int wfd = p->wake_fd;
    p->ep_fd = -1;
    p->wake_fd = -1;
    p->closed = 1;
    pthread_mutex_unlock(&p->lock);
    if (wfd >= 0) close(wfd);
    if (ep >= 0) close(ep);
    pthread_mutex_destroy(&p->lock);
    free(p);
}

static uint32_t syntra_epoll_mask(int interest, int is_listener) {
    uint32_t m = 0;
    if (interest & SYNTRA_IO_READ) m |= EPOLLIN;
    if (interest & SYNTRA_IO_WRITE) m |= EPOLLOUT;
    if (!is_listener) m |= EPOLLRDHUP;
    return m;
}

int syntra_io_poller_register(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    int is_listener,
    char* err_buf,
    size_t err_cap
) {
    if (!p || (int)fd < 0 || token <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid IoPoller, socket, or token (token must be >= 1)");
        return -1;
    }
    pthread_mutex_lock(&p->lock);
    if (p->closed || p->ep_fd < 0) {
        pthread_mutex_unlock(&p->lock);
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }
    struct epoll_event ev;
    memset(&ev, 0, sizeof(ev));
    ev.events = syntra_epoll_mask(interest, is_listener);
    ev.data.u64 = (uint64_t)token;
    int rc = epoll_ctl(p->ep_fd, EPOLL_CTL_ADD, (int)fd, &ev);
    if (rc < 0 && errno == EEXIST) {
        rc = epoll_ctl(p->ep_fd, EPOLL_CTL_MOD, (int)fd, &ev);
    }
    pthread_mutex_unlock(&p->lock);
    if (rc < 0) {
        syntra_io_set_err(err_buf, err_cap, "epoll_ctl(ADD) failed");
        return -1;
    }
    return 0;
}

int syntra_io_poller_modify(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    char* err_buf,
    size_t err_cap
) {
    if (!p || (int)fd < 0 || token <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid IoPoller, socket, or token (token must be >= 1)");
        return -1;
    }
    pthread_mutex_lock(&p->lock);
    if (p->closed || p->ep_fd < 0) {
        pthread_mutex_unlock(&p->lock);
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }
    struct epoll_event ev;
    memset(&ev, 0, sizeof(ev));
    ev.events = syntra_epoll_mask(interest, 0);
    ev.data.u64 = (uint64_t)token;
    int rc = epoll_ctl(p->ep_fd, EPOLL_CTL_MOD, (int)fd, &ev);
    if (rc < 0 && errno == ENOENT) {
        rc = epoll_ctl(p->ep_fd, EPOLL_CTL_ADD, (int)fd, &ev);
    }
    pthread_mutex_unlock(&p->lock);
    if (rc < 0) {
        syntra_io_set_err(err_buf, err_cap, "epoll_ctl(MOD) failed");
        return -1;
    }
    return 0;
}

int syntra_io_poller_deregister(
    syntra_io_poller_t* p,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
) {
    (void)err_buf;
    (void)err_cap;
    if (!p || (int)fd < 0) return 0;
    pthread_mutex_lock(&p->lock);
    if (!p->closed && p->ep_fd >= 0) {
        (void)epoll_ctl(p->ep_fd, EPOLL_CTL_DEL, (int)fd, NULL);
    }
    pthread_mutex_unlock(&p->lock);
    return 0;
}

int syntra_io_poller_wake(syntra_io_poller_t* p, char* err_buf, size_t err_cap) {
    if (!p) {
        syntra_io_set_err(err_buf, err_cap, "IoPoller is null");
        return -1;
    }
    pthread_mutex_lock(&p->lock);
    int wfd = p->closed ? -1 : p->wake_fd;
    pthread_mutex_unlock(&p->lock);
    if (wfd < 0) return 0;

    uint64_t one = 1;
    ssize_t w = write(wfd, &one, sizeof(one));
    if (w < 0 && errno != EAGAIN && errno != EWOULDBLOCK && errno != EBADF) {
        syntra_io_set_err(err_buf, err_cap, "eventfd wake write failed");
        return -1;
    }
    return 0;
}

int syntra_io_poller_poll(
    syntra_io_poller_t* p,
    int64_t* out_tokens,
    int64_t* out_flags,
    int max_events,
    int timeout_ms,
    char* err_buf,
    size_t err_cap
) {
    if (!p || !out_tokens || !out_flags || max_events <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid arguments to IoPoller.poll");
        return -1;
    }
    pthread_mutex_lock(&p->lock);
    int ep = p->closed ? -1 : p->ep_fd;
    int wfd = p->closed ? -1 : p->wake_fd;
    pthread_mutex_unlock(&p->lock);
    if (ep < 0) {
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }

    int batch = max_events > SYNTRA_IO_MAX_BATCH ? SYNTRA_IO_MAX_BATCH : max_events;
    struct epoll_event stack_evs[256];
    struct epoll_event* evs = stack_evs;
    if (batch > 256) {
        evs = (struct epoll_event*)malloc((size_t)batch * sizeof(struct epoll_event));
        if (!evs) {
            syntra_io_set_err(err_buf, err_cap, "out of memory allocating epoll_event buffer");
            return -1;
        }
    }

    uint64_t deadline = (timeout_ms > 0) ? (syntra_io_now_ms() + (uint64_t)timeout_ms) : 0;
    int n = 0;
    for (;;) {
        int wait_ms = timeout_ms;
        if (timeout_ms > 0) {
            uint64_t now = syntra_io_now_ms();
            uint64_t rem = (now < deadline) ? (deadline - now) : 0;
            wait_ms = (rem > (uint64_t)INT_MAX) ? INT_MAX : (int)rem;
        }
        n = epoll_wait(ep, evs, batch, wait_ms);
        if (n < 0 && errno == EINTR) {
            if (timeout_ms == 0) {
                n = 0;
                break;
            }
            if (timeout_ms > 0 && syntra_io_now_ms() >= deadline) {
                n = 0;
                break;
            }
            continue;
        }
        break;
    }

    if (n < 0) {
        if (evs != stack_evs) free(evs);
        syntra_io_set_err(err_buf, err_cap, "epoll_wait() failed");
        return -1;
    }

    int out_count = 0;
    for (int i = 0; i < n && out_count < max_events; i++) {
        struct epoll_event* ev = &evs[i];
        if (ev->data.u64 == SYNTRA_EPOLL_WAKE_SENTINEL) {
            if (wfd >= 0) {
                uint64_t drained = 0;
                while (read(wfd, &drained, sizeof(drained)) > 0) {
                    /* Drain all accumulated wake counts. */
                }
            }
            out_tokens[out_count] = 0;
            out_flags[out_count] = SYNTRA_IO_WAKE;
            out_count++;
            continue;
        }
        int64_t flags = 0;
        if (ev->events & EPOLLIN) flags |= SYNTRA_IO_READ;
        if (ev->events & EPOLLOUT) flags |= SYNTRA_IO_WRITE;
        if (ev->events & (EPOLLRDHUP | EPOLLHUP)) flags |= SYNTRA_IO_CLOSED;
        if (ev->events & EPOLLERR) flags |= SYNTRA_IO_ERROR;
        if (flags != 0) {
            out_tokens[out_count] = (int64_t)ev->data.u64;
            out_flags[out_count] = flags;
            out_count++;
        }
    }

    if (evs != stack_evs) free(evs);
    return out_count;
}

/* =========================================================================
 * Backend 3: Windows Native IOCP (CreateIoCompletionPort)
 * ========================================================================= */
#elif defined(_WIN32)

#define SYNTRA_IOCP_WAKE_KEY ((ULONG_PTR)1)

typedef struct syntra_win_entry {
    syntra_io_poller_t* poller;
    SOCKET sock;
    int64_t token;
    int interest;
    int is_listener;
    int removed;
    int iocp_bound;
    int read_armed;
    int pending_ops;
    OVERLAPPED read_ov;
    OVERLAPPED accept_ov;
    OVERLAPPED err_ov;
    char dummy_buf[1];
    HANDLE accept_event;
    HANDLE accept_wait;
    struct syntra_win_entry* next_drain;
} syntra_win_entry_t;

struct syntra_io_poller {
    HANDLE iocp;
    CRITICAL_SECTION lock;
    int closed;
    syntra_win_entry_t** entries;
    size_t count;
    size_t cap;
    syntra_win_entry_t* drain_head;
};

const char* syntra_io_poller_backend(void) {
    return "iocp";
}

static void CALLBACK syntra_win_listener_wait_cb(PVOID param, BOOLEAN timed_out) {
    (void)timed_out;
    syntra_win_entry_t* entry = (syntra_win_entry_t*)param;
    if (!entry || !entry->poller) return;
    WSANETWORKEVENTS net_ev;
    memset(&net_ev, 0, sizeof(net_ev));
    if (WSAEnumNetworkEvents(entry->sock, entry->accept_event, &net_ev) != 0) {
        (void)WSAResetEvent(entry->accept_event);
        return;
    }
    if ((net_ev.lNetworkEvents & (FD_ACCEPT | FD_CLOSE)) == 0) {
        return;
    }
    if (!entry->removed && entry->poller->iocp) {
        (void)PostQueuedCompletionStatus(
            entry->poller->iocp,
            0,
            (ULONG_PTR)entry,
            &entry->accept_ov
        );
    }
}

static void syntra_win_arm_read_locked(syntra_io_poller_t* p, syntra_win_entry_t* e) {
    if (!p || !e || e->removed || e->is_listener || e->read_armed) return;
    if (!(e->interest & SYNTRA_IO_READ)) return;
    if (!e->iocp_bound) {
        /* Detach any WSAEventSelect binding inherited from a listening socket on accept(). */
        (void)WSAEventSelect(e->sock, NULL, 0);
        HANDLE bound = CreateIoCompletionPort((HANDLE)e->sock, p->iocp, (ULONG_PTR)e, 0);
        if (!bound) {
            e->pending_ops++;
            (void)PostQueuedCompletionStatus(p->iocp, 0, (ULONG_PTR)e, &e->err_ov);
            return;
        }
        e->iocp_bound = 1;
    }
    memset(&e->read_ov, 0, sizeof(e->read_ov));
    WSABUF wbuf;
    wbuf.len = 0;
    wbuf.buf = e->dummy_buf;
    DWORD flags = 0;
    int rc = WSARecv(e->sock, &wbuf, 1, NULL, &flags, &e->read_ov, NULL);
    if (rc == 0) {
        e->read_armed = 1;
        e->pending_ops++;
        return;
    }
    int werr = WSAGetLastError();
    if (werr == WSA_IO_PENDING) {
        e->read_armed = 1;
        e->pending_ops++;
        return;
    }
    /* Immediate disconnect / error on socket: surface via IOCP completion. */
    e->pending_ops++;
    (void)PostQueuedCompletionStatus(p->iocp, 0, (ULONG_PTR)e, &e->err_ov);
}

static void syntra_win_free_or_drain_locked(syntra_io_poller_t* p, syntra_win_entry_t* e) {
    if (!e) return;
    if (e->pending_ops <= 0) {
        free(e);
        return;
    }
    e->next_drain = p->drain_head;
    p->drain_head = e;
}

static void syntra_win_unlink_drain_and_free_locked(syntra_io_poller_t* p, syntra_win_entry_t* target) {
    syntra_win_entry_t** cur = &p->drain_head;
    while (*cur) {
        if (*cur == target) {
            *cur = target->next_drain;
            free(target);
            return;
        }
        cur = &(*cur)->next_drain;
    }
}

syntra_io_poller_t* syntra_io_poller_create(char* err_buf, size_t err_cap) {
    HANDLE iocp = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    if (!iocp) {
        syntra_io_set_err(err_buf, err_cap, "CreateIoCompletionPort() failed");
        return NULL;
    }
    syntra_io_poller_t* p = (syntra_io_poller_t*)calloc(1, sizeof(syntra_io_poller_t));
    if (!p) {
        CloseHandle(iocp);
        syntra_io_set_err(err_buf, err_cap, "out of memory allocating IoPoller");
        return NULL;
    }
    p->iocp = iocp;
    p->closed = 0;
    InitializeCriticalSection(&p->lock);
    return p;
}

void syntra_io_poller_destroy(syntra_io_poller_t* p) {
    if (!p) return;
    EnterCriticalSection(&p->lock);
    p->closed = 1;
    HANDLE iocp = p->iocp;
    size_t n = p->count;
    syntra_win_entry_t** list = p->entries;
    p->entries = NULL;
    p->count = 0;
    p->cap = 0;
    for (size_t i = 0; i < n; i++) {
        syntra_win_entry_t* e = list[i];
        e->removed = 1;
        if (e->read_armed) {
            (void)CancelIoEx((HANDLE)e->sock, &e->read_ov);
        }
    }
    LeaveCriticalSection(&p->lock);

    for (size_t i = 0; i < n; i++) {
        syntra_win_entry_t* e = list[i];
        if (e->accept_wait) {
            (void)UnregisterWaitEx(e->accept_wait, INVALID_HANDLE_VALUE);
            e->accept_wait = NULL;
        }
        if (e->accept_event) {
            (void)WSAEventSelect(e->sock, NULL, 0);
            CloseHandle(e->accept_event);
            e->accept_event = NULL;
        }
        free(e);
    }
    free(list);

    if (iocp) {
        CloseHandle(iocp);
    }
    EnterCriticalSection(&p->lock);
    p->iocp = NULL;
    syntra_win_entry_t* d = p->drain_head;
    p->drain_head = NULL;
    LeaveCriticalSection(&p->lock);
    while (d) {
        syntra_win_entry_t* nxt = d->next_drain;
        free(d);
        d = nxt;
    }
    DeleteCriticalSection(&p->lock);
    free(p);
}

static syntra_win_entry_t* syntra_win_find_locked(syntra_io_poller_t* p, SOCKET sock, size_t* out_idx) {
    for (size_t i = 0; i < p->count; i++) {
        if (p->entries[i]->sock == sock) {
            if (out_idx) *out_idx = i;
            return p->entries[i];
        }
    }
    return NULL;
}

int syntra_io_poller_register(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    int is_listener,
    char* err_buf,
    size_t err_cap
) {
    SOCKET sock = (SOCKET)fd;
    if (!p || sock == INVALID_SOCKET || token <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid IoPoller, socket, or token (token must be >= 1)");
        return -1;
    }
    EnterCriticalSection(&p->lock);
    if (p->closed || !p->iocp) {
        LeaveCriticalSection(&p->lock);
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }
    syntra_win_entry_t* existing = syntra_win_find_locked(p, sock, NULL);
    if (existing) {
        existing->token = token;
        existing->interest = interest;
        if (!existing->is_listener) {
            syntra_win_arm_read_locked(p, existing);
        }
        LeaveCriticalSection(&p->lock);
        return 0;
    }

    if (p->count == p->cap) {
        size_t next_cap = p->cap ? (p->cap * 2u) : 64u;
        syntra_win_entry_t** grown = (syntra_win_entry_t**)realloc(
            p->entries,
            next_cap * sizeof(syntra_win_entry_t*)
        );
        if (!grown) {
            LeaveCriticalSection(&p->lock);
            syntra_io_set_err(err_buf, err_cap, "out of memory growing IOCP table");
            return -1;
        }
        p->entries = grown;
        p->cap = next_cap;
    }

    syntra_win_entry_t* e = (syntra_win_entry_t*)calloc(1, sizeof(syntra_win_entry_t));
    if (!e) {
        LeaveCriticalSection(&p->lock);
        syntra_io_set_err(err_buf, err_cap, "out of memory allocating IOCP entry");
        return -1;
    }
    e->poller = p;
    e->sock = sock;
    e->token = token;
    e->interest = interest;
    e->is_listener = is_listener ? 1 : 0;

    if (e->is_listener) {
        e->accept_event = WSACreateEvent();
        if (!e->accept_event) {
            free(e);
            LeaveCriticalSection(&p->lock);
            syntra_io_set_err(err_buf, err_cap, "WSACreateEvent failed");
            return -1;
        }
        if (WSAEventSelect(sock, e->accept_event, FD_ACCEPT | FD_CLOSE) != 0) {
            CloseHandle(e->accept_event);
            free(e);
            LeaveCriticalSection(&p->lock);
            syntra_io_set_err(err_buf, err_cap, "WSAEventSelect(FD_ACCEPT) failed");
            return -1;
        }
        if (!RegisterWaitForSingleObject(
                &e->accept_wait,
                e->accept_event,
                syntra_win_listener_wait_cb,
                e,
                INFINITE,
                WT_EXECUTEDEFAULT
            )) {
            (void)WSAEventSelect(sock, NULL, 0);
            CloseHandle(e->accept_event);
            free(e);
            LeaveCriticalSection(&p->lock);
            syntra_io_set_err(err_buf, err_cap, "RegisterWaitForSingleObject failed");
            return -1;
        }
    } else {
        syntra_win_arm_read_locked(p, e);
    }

    p->entries[p->count++] = e;
    LeaveCriticalSection(&p->lock);
    return 0;
}

int syntra_io_poller_modify(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    char* err_buf,
    size_t err_cap
) {
    SOCKET sock = (SOCKET)fd;
    if (!p || sock == INVALID_SOCKET || token <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid IoPoller, socket, or token (token must be >= 1)");
        return -1;
    }
    EnterCriticalSection(&p->lock);
    if (p->closed || !p->iocp) {
        LeaveCriticalSection(&p->lock);
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }
    syntra_win_entry_t* e = syntra_win_find_locked(p, sock, NULL);
    if (!e) {
        LeaveCriticalSection(&p->lock);
        return syntra_io_poller_register(p, fd, token, interest, 0, err_buf, err_cap);
    }
    e->token = token;
    e->interest = interest;
    if (!e->is_listener) {
        syntra_win_arm_read_locked(p, e);
    }
    LeaveCriticalSection(&p->lock);
    return 0;
}

int syntra_io_poller_deregister(
    syntra_io_poller_t* p,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
) {
    (void)err_buf;
    (void)err_cap;
    SOCKET sock = (SOCKET)fd;
    if (!p || sock == INVALID_SOCKET) return 0;

    EnterCriticalSection(&p->lock);
    if (p->closed) {
        LeaveCriticalSection(&p->lock);
        return 0;
    }
    size_t idx = 0;
    syntra_win_entry_t* e = syntra_win_find_locked(p, sock, &idx);
    if (!e) {
        LeaveCriticalSection(&p->lock);
        return 0;
    }
    e->removed = 1;
    p->entries[idx] = p->entries[p->count - 1];
    p->count--;

    HANDLE accept_wait = e->accept_wait;
    HANDLE accept_event = e->accept_event;
    e->accept_wait = NULL;
    e->accept_event = NULL;
    if (e->read_armed) {
        (void)CancelIoEx((HANDLE)e->sock, &e->read_ov);
    }
    LeaveCriticalSection(&p->lock);

    if (accept_wait) {
        (void)UnregisterWaitEx(accept_wait, INVALID_HANDLE_VALUE);
    }
    if (accept_event) {
        (void)WSAEventSelect(sock, NULL, 0);
        CloseHandle(accept_event);
    }

    EnterCriticalSection(&p->lock);
    syntra_win_free_or_drain_locked(p, e);
    LeaveCriticalSection(&p->lock);
    return 0;
}

int syntra_io_poller_wake(syntra_io_poller_t* p, char* err_buf, size_t err_cap) {
    if (!p) {
        syntra_io_set_err(err_buf, err_cap, "IoPoller is null");
        return -1;
    }
    EnterCriticalSection(&p->lock);
    HANDLE iocp = p->closed ? NULL : p->iocp;
    LeaveCriticalSection(&p->lock);
    if (!iocp) return 0;

    if (!PostQueuedCompletionStatus(iocp, 0, SYNTRA_IOCP_WAKE_KEY, NULL)) {
        syntra_io_set_err(err_buf, err_cap, "PostQueuedCompletionStatus wake failed");
        return -1;
    }
    return 0;
}

int syntra_io_poller_poll(
    syntra_io_poller_t* p,
    int64_t* out_tokens,
    int64_t* out_flags,
    int max_events,
    int timeout_ms,
    char* err_buf,
    size_t err_cap
) {
    if (!p || !out_tokens || !out_flags || max_events <= 0) {
        syntra_io_set_err(err_buf, err_cap, "invalid arguments to IoPoller.poll");
        return -1;
    }

    int out_count = 0;
    size_t poll_watch_count = 0;
    size_t write_watch_count = 0;
    WSAPOLLFD* wpoll = NULL;
    int64_t* wtokens = NULL;
    int* w_is_listener = NULL;

    EnterCriticalSection(&p->lock);
    if (p->closed || !p->iocp) {
        LeaveCriticalSection(&p->lock);
        syntra_io_set_err(err_buf, err_cap, "IoPoller is closed");
        return -1;
    }
    HANDLE iocp = p->iocp;
    /* Re-arm level-triggered read readiness probes & collect listener/write watchers. */
    for (size_t i = 0; i < p->count; i++) {
        syntra_win_entry_t* e = p->entries[i];
        if (!e->is_listener && (e->interest & SYNTRA_IO_READ) && !e->read_armed) {
            syntra_win_arm_read_locked(p, e);
        }
        if (e->is_listener && (e->interest & SYNTRA_IO_READ)) {
            poll_watch_count++;
        } else if (!e->is_listener && (e->interest & SYNTRA_IO_WRITE)) {
            poll_watch_count++;
            write_watch_count++;
        }
    }
    if (poll_watch_count > 0) {
        wpoll = (WSAPOLLFD*)malloc(poll_watch_count * sizeof(WSAPOLLFD));
        wtokens = (int64_t*)malloc(poll_watch_count * sizeof(int64_t));
        w_is_listener = (int*)malloc(poll_watch_count * sizeof(int));
        if (wpoll && wtokens && w_is_listener) {
            size_t wi = 0;
            for (size_t i = 0; i < p->count && wi < poll_watch_count; i++) {
                syntra_win_entry_t* e = p->entries[i];
                if (e->is_listener && (e->interest & SYNTRA_IO_READ)) {
                    wpoll[wi].fd = e->sock;
                    wpoll[wi].events = POLLRDNORM;
                    wpoll[wi].revents = 0;
                    wtokens[wi] = e->token;
                    w_is_listener[wi] = 1;
                    wi++;
                } else if (!e->is_listener && (e->interest & SYNTRA_IO_WRITE)) {
                    wpoll[wi].fd = e->sock;
                    wpoll[wi].events = POLLOUT;
                    wpoll[wi].revents = 0;
                    wtokens[wi] = e->token;
                    w_is_listener[wi] = 0;
                    wi++;
                }
            }
            poll_watch_count = wi;
        } else {
            free(wpoll);
            free(wtokens);
            free(w_is_listener);
            wpoll = NULL;
            wtokens = NULL;
            w_is_listener = NULL;
            poll_watch_count = 0;
            write_watch_count = 0;
        }
    }
    LeaveCriticalSection(&p->lock);

    if (poll_watch_count > 0) {
        int wr = WSAPoll(wpoll, (ULONG)poll_watch_count, 0);
        if (wr > 0) {
            for (size_t i = 0; i < poll_watch_count && out_count < max_events; i++) {
                SHORT rev = wpoll[i].revents;
                if (rev != 0) {
                    int64_t flags = 0;
                    if (w_is_listener[i]) {
                        if (rev & POLLRDNORM) flags |= SYNTRA_IO_READ;
                        if (rev & POLLHUP) flags |= SYNTRA_IO_CLOSED;
                        if (rev & (POLLERR | POLLNVAL)) flags |= SYNTRA_IO_ERROR;
                    } else {
                        if (rev & POLLOUT) flags |= SYNTRA_IO_WRITE;
                        if (rev & POLLHUP) flags |= SYNTRA_IO_CLOSED;
                        if (rev & (POLLERR | POLLNVAL)) flags |= SYNTRA_IO_ERROR;
                    }
                    if (flags != 0) {
                        out_tokens[out_count] = wtokens[i];
                        out_flags[out_count] = flags;
                        out_count++;
                    }
                }
            }
        }
        free(wpoll);
        free(wtokens);
        free(w_is_listener);
    }

    int remaining_cap = max_events - out_count;
    if (remaining_cap <= 0) {
        return out_count;
    }

    DWORD wait_ms;
    if (out_count > 0) {
        wait_ms = 0;
    } else if (timeout_ms < 0) {
        wait_ms = (write_watch_count > 0) ? 10 : INFINITE;
    } else {
        wait_ms = (DWORD)timeout_ms;
        if (write_watch_count > 0 && wait_ms > 10) {
            wait_ms = 10;
        }
    }

    ULONG batch = (ULONG)(remaining_cap > SYNTRA_IO_MAX_BATCH ? SYNTRA_IO_MAX_BATCH : remaining_cap);
    OVERLAPPED_ENTRY stack_entries[256];
    OVERLAPPED_ENTRY* ov_entries = stack_entries;
    if (batch > 256) {
        ov_entries = (OVERLAPPED_ENTRY*)malloc((size_t)batch * sizeof(OVERLAPPED_ENTRY));
        if (!ov_entries) {
            syntra_io_set_err(err_buf, err_cap, "out of memory allocating OVERLAPPED_ENTRY buffer");
            return -1;
        }
    }

    ULONG removed = 0;
    BOOL ok = GetQueuedCompletionStatusEx(iocp, ov_entries, batch, &removed, wait_ms, FALSE);
    if (!ok) {
        DWORD err = GetLastError();
        if (ov_entries != stack_entries) free(ov_entries);
        if (err == WAIT_TIMEOUT) {
            return out_count;
        }
        syntra_io_set_err(err_buf, err_cap, "GetQueuedCompletionStatusEx() failed");
        return -1;
    }

    EnterCriticalSection(&p->lock);
    for (ULONG i = 0; i < removed && out_count < max_events; i++) {
        OVERLAPPED_ENTRY* oe = &ov_entries[i];
        if (oe->lpCompletionKey == SYNTRA_IOCP_WAKE_KEY) {
            out_tokens[out_count] = 0;
            out_flags[out_count] = SYNTRA_IO_WAKE;
            out_count++;
            continue;
        }
        syntra_win_entry_t* e = (syntra_win_entry_t*)oe->lpCompletionKey;
        if (!e) continue;
        if (oe->lpOverlapped == &e->read_ov) {
            e->read_armed = 0;
            if (e->pending_ops > 0) e->pending_ops--;
            if (e->removed) {
                if (e->pending_ops == 0) {
                    syntra_win_unlink_drain_and_free_locked(p, e);
                }
                continue;
            }
            int64_t flags = SYNTRA_IO_READ;
            if (oe->Internal != 0) {
                flags |= SYNTRA_IO_CLOSED;
            }
            out_tokens[out_count] = e->token;
            out_flags[out_count] = flags;
            out_count++;
        } else if (oe->lpOverlapped == &e->err_ov) {
            if (e->pending_ops > 0) e->pending_ops--;
            if (e->removed) {
                if (e->pending_ops == 0) {
                    syntra_win_unlink_drain_and_free_locked(p, e);
                }
                continue;
            }
            out_tokens[out_count] = e->token;
            out_flags[out_count] = SYNTRA_IO_READ | SYNTRA_IO_ERROR;
            out_count++;
        } else if (oe->lpOverlapped == &e->accept_ov) {
            if (!e->removed) {
                int already_emitted = 0;
                for (int j = 0; j < out_count; j++) {
                    if (out_tokens[j] == e->token && (out_flags[j] & SYNTRA_IO_READ) != 0) {
                        already_emitted = 1;
                        break;
                    }
                }
                if (!already_emitted) {
                    out_tokens[out_count] = e->token;
                    out_flags[out_count] = SYNTRA_IO_READ;
                    out_count++;
                }
            }
        }
    }
    LeaveCriticalSection(&p->lock);

    if (ov_entries != stack_entries) free(ov_entries);
    return out_count;
}

#else

/* Fallback stub for unsupported targets */
struct syntra_io_poller { int unused; };

const char* syntra_io_poller_backend(void) { return "unsupported"; }
syntra_io_poller_t* syntra_io_poller_create(char* err_buf, size_t err_cap) {
    syntra_io_set_err(err_buf, err_cap, "IoPoller is unsupported on this OS");
    return NULL;
}
void syntra_io_poller_destroy(syntra_io_poller_t* p) { free(p); }
int syntra_io_poller_register(syntra_io_poller_t* p, intptr_t fd, int64_t token, int interest, int is_listener, char* err_buf, size_t err_cap) {
    (void)p; (void)fd; (void)token; (void)interest; (void)is_listener;
    syntra_io_set_err(err_buf, err_cap, "IoPoller is unsupported on this OS");
    return -1;
}
int syntra_io_poller_modify(syntra_io_poller_t* p, intptr_t fd, int64_t token, int interest, char* err_buf, size_t err_cap) {
    (void)p; (void)fd; (void)token; (void)interest;
    syntra_io_set_err(err_buf, err_cap, "IoPoller is unsupported on this OS");
    return -1;
}
int syntra_io_poller_deregister(syntra_io_poller_t* p, intptr_t fd, char* err_buf, size_t err_cap) {
    (void)p; (void)fd; (void)err_buf; (void)err_cap;
    return 0;
}
int syntra_io_poller_wake(syntra_io_poller_t* p, char* err_buf, size_t err_cap) {
    (void)p;
    syntra_io_set_err(err_buf, err_cap, "IoPoller is unsupported on this OS");
    return -1;
}
int syntra_io_poller_poll(syntra_io_poller_t* p, int64_t* out_tokens, int64_t* out_flags, int max_events, int timeout_ms, char* err_buf, size_t err_cap) {
    (void)p; (void)out_tokens; (void)out_flags; (void)max_events; (void)timeout_ms;
    syntra_io_set_err(err_buf, err_cap, "IoPoller is unsupported on this OS");
    return -1;
}

#endif
