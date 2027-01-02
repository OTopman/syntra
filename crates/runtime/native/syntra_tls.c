#if defined(_WIN32)
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <wincrypt.h>
#else
#define _POSIX_C_SOURCE 200809L
#include <arpa/inet.h>
#include <dlfcn.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
#endif

#include <errno.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct syntra_tls_conn syntra_tls_conn_t;
typedef struct syntra_tls_server_ctx syntra_tls_server_ctx_t;

static void syntra_tls_set_err(char* err_buf, size_t err_cap, const char* msg) {
    if (!err_buf || err_cap == 0) return;
    if (!msg) msg = "TLS verification failed";
    snprintf(err_buf, err_cap, "%s", msg);
}

#if defined(__APPLE__) || defined(__linux__) || defined(_WIN32)

struct syntra_tls_server_ctx {
    void* ctx;
    void (*ctx_free)(void*);
};

struct syntra_tls_conn {
    void* ctx;
    void* ssl;
    int sock_fd;
    int owns_ctx;
    int handshake_done;
#if defined(_WIN32)
    CRITICAL_SECTION io_lock;
#else
    pthread_mutex_t io_lock;
#endif
    int (*ssl_accept)(void*);
    int (*ssl_read)(void*, void*, int);
    int (*ssl_write)(void*, const void*, int);
    int (*ssl_get_error)(const void*, int);
    int (*ssl_shutdown)(void*);
    void (*ssl_free)(void*);
    void (*ctx_free)(void*);
    void (*err_clear_error)(void);
};

static void syntra_tls_conn_lock_init(syntra_tls_conn_t* conn) {
#if defined(_WIN32)
    InitializeCriticalSection(&conn->io_lock);
#else
    pthread_mutex_init(&conn->io_lock, NULL);
#endif
}

static void syntra_tls_conn_lock(syntra_tls_conn_t* conn) {
#if defined(_WIN32)
    EnterCriticalSection(&conn->io_lock);
#else
    pthread_mutex_lock(&conn->io_lock);
#endif
}

static void syntra_tls_conn_unlock(syntra_tls_conn_t* conn) {
#if defined(_WIN32)
    LeaveCriticalSection(&conn->io_lock);
#else
    pthread_mutex_unlock(&conn->io_lock);
#endif
}

static void syntra_tls_conn_lock_destroy(syntra_tls_conn_t* conn) {
#if defined(_WIN32)
    DeleteCriticalSection(&conn->io_lock);
#else
    pthread_mutex_destroy(&conn->io_lock);
#endif
}

typedef const void* (*fn_tls_method_t)(void);
typedef void* (*fn_ctx_new_t)(const void*);
typedef void (*fn_ctx_free_t)(void*);
typedef int (*fn_ctx_up_ref_t)(void*);
typedef long (*fn_ctx_ctrl_t)(void*, int, long, void*);
typedef int (*fn_ctx_default_paths_t)(void*);
typedef int (*fn_ctx_load_verify_t)(void*, const char*, const char*);
typedef void (*fn_ctx_set_verify_t)(void*, int, void*);
typedef int (*fn_ctx_use_cert_chain_t)(void*, const char*);
typedef int (*fn_ctx_use_privkey_t)(void*, const char*, int);
typedef int (*fn_ctx_check_privkey_t)(const void*);
typedef void* (*fn_ssl_new_t)(void*);
typedef void (*fn_ssl_free_t)(void*);
typedef int (*fn_ssl_set_fd_t)(void*, int);
typedef long (*fn_ssl_ctrl_t)(void*, int, long, void*);
typedef int (*fn_ssl_set1_host_t)(void*, const char*);
typedef void* (*fn_ssl_get0_param_t)(void*);
typedef int (*fn_param_set1_ip_asc_t)(void*, const char*);
typedef int (*fn_ssl_connect_t)(void*);
typedef int (*fn_ssl_accept_t)(void*);
typedef long (*fn_ssl_get_verify_res_t)(const void*);
typedef void* (*fn_ssl_get_peer_cert_t)(const void*);
typedef void (*fn_x509_free_t)(void*);
typedef int (*fn_ssl_get_error_t)(const void*, int);
typedef int (*fn_ssl_rw_t)(void*, void*, int);
typedef int (*fn_ssl_w_t)(void*, const void*, int);
typedef int (*fn_ssl_shutdown_t)(void*);
typedef void (*fn_err_clear_t)(void);
#if defined(_WIN32)
typedef void* (*fn_ctx_get_cert_store_t)(const void*);
typedef void* (*fn_d2i_x509_t)(void**, const unsigned char**, long);
typedef int (*fn_x509_store_add_cert_t)(void*, void*);
#endif

typedef struct {
    int ready;
    int server_ready;
    void* libssl;
    void* libcrypto;
    fn_tls_method_t tls_client_method;
    fn_tls_method_t tls_server_method;
    fn_ctx_new_t ctx_new;
    fn_ctx_free_t ctx_free;
    fn_ctx_up_ref_t ctx_up_ref;
    fn_ctx_ctrl_t ctx_ctrl;
    fn_ctx_default_paths_t ctx_default_paths;
    fn_ctx_load_verify_t ctx_load_verify;
    fn_ctx_set_verify_t ctx_set_verify;
    fn_ctx_use_cert_chain_t ctx_use_cert_chain;
    fn_ctx_use_privkey_t ctx_use_privkey;
    fn_ctx_check_privkey_t ctx_check_privkey;
    fn_ssl_new_t ssl_new;
    fn_ssl_free_t ssl_free;
    fn_ssl_set_fd_t ssl_set_fd;
    fn_ssl_ctrl_t ssl_ctrl;
    fn_ssl_set1_host_t ssl_set1_host;
    fn_ssl_get0_param_t ssl_get0_param;
    fn_param_set1_ip_asc_t param_set1_ip_asc;
    fn_ssl_connect_t ssl_connect;
    fn_ssl_accept_t ssl_accept;
    fn_ssl_get_verify_res_t ssl_get_verify_result;
    fn_ssl_get_peer_cert_t ssl_get_peer_cert;
    fn_x509_free_t x509_free;
    fn_ssl_get_error_t ssl_get_error;
    fn_ssl_rw_t ssl_read;
    fn_ssl_w_t ssl_write;
    fn_ssl_shutdown_t ssl_shutdown;
    fn_err_clear_t err_clear_error;
#if defined(_WIN32)
    fn_ctx_get_cert_store_t ctx_get_cert_store;
    fn_d2i_x509_t d2i_x509;
    fn_x509_store_add_cert_t x509_store_add_cert;
#endif
} syntra_tls_syms_t;

static syntra_tls_syms_t g_tls_syms;
#if defined(_WIN32)
static INIT_ONCE g_tls_syms_once = INIT_ONCE_STATIC_INIT;
#else
static pthread_once_t g_tls_syms_once = PTHREAD_ONCE_INIT;
#endif

static int syntra_tls_last_sys_err(void) {
#if defined(_WIN32)
    return (int)WSAGetLastError();
#else
    return errno;
#endif
}

static void syntra_tls_clear_sys_err(void) {
#if defined(_WIN32)
    WSASetLastError(0);
#else
    errno = 0;
#endif
}

static int syntra_tls_err_is_intr(int err) {
#if defined(_WIN32)
    return err == WSAEINTR;
#else
    return err == EINTR;
#endif
}

static int syntra_tls_err_is_hard_timeout(int err) {
#if defined(_WIN32)
    return err == WSAETIMEDOUT;
#else
    return err == ETIMEDOUT;
#endif
}

static int syntra_tls_err_is_timeout(int err) {
#if defined(_WIN32)
    return err == WSAETIMEDOUT || err == WSAEWOULDBLOCK;
#else
    return err == EAGAIN || err == EWOULDBLOCK || err == ETIMEDOUT;
#endif
}

static uint64_t syntra_tls_now_ms(void) {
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

static int syntra_tls_get_sock_timeout_ms(int fd, int opt, int default_ms) {
#if defined(_WIN32)
    DWORD tv = 0;
    int len = (int)sizeof(tv);
    if (getsockopt((SOCKET)fd, SOL_SOCKET, opt, (char*)&tv, &len) == 0 && tv > 0) {
        return (int)tv;
    }
#else
    struct timeval tv;
    socklen_t len = (socklen_t)sizeof(tv);
    if (getsockopt(fd, SOL_SOCKET, opt, &tv, &len) == 0) {
        int64_t ms = (int64_t)tv.tv_sec * 1000 + (int64_t)(tv.tv_usec / 1000);
        if (ms > 0) return (ms > INT_MAX) ? INT_MAX : (int)ms;
    }
#endif
    return default_ms;
}

// Wait up to deadline_ms for fd readability (want_write==0) or writability (want_write==1).
// Returns 1 if ready, 0 if timed out, -1 on poll error.
static int syntra_tls_wait_fd(int fd, int want_write, uint64_t deadline_ms) {
    for (;;) {
        uint64_t now = syntra_tls_now_ms();
        if (now >= deadline_ms) return 0;
        uint64_t rem = deadline_ms - now;
        int wait_ms = (rem > (uint64_t)INT_MAX) ? INT_MAX : (int)rem;
        if (wait_ms <= 0) wait_ms = 1;
#if defined(_WIN32)
        WSAPOLLFD pfd;
        pfd.fd = (SOCKET)fd;
        pfd.events = want_write ? POLLOUT : POLLIN;
        pfd.revents = 0;
        int pr = WSAPoll(&pfd, 1, wait_ms);
        if (pr > 0) return 1;
        if (pr == 0) return 0;
        if (WSAGetLastError() == WSAEINTR) continue;
        return -1;
#else
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = want_write ? POLLOUT : POLLIN;
        pfd.revents = 0;
        int pr = poll(&pfd, 1, wait_ms);
        if (pr > 0) return 1;
        if (pr == 0) return 0;
        if (errno == EINTR) continue;
        return -1;
#endif
    }
}

static int syntra_is_ip_literal(const char* host, char* out_ip, size_t out_cap) {
    struct in_addr addr4;
    struct in6_addr addr6;
    if (!host || !out_ip || out_cap == 0) return 0;
    size_t len = strlen(host);
    const char* candidate = host;
    char unbracketed[128];
    if (len >= 3 && host[0] == '[' && host[len - 1] == ']' && len - 2 < sizeof(unbracketed)) {
        memcpy(unbracketed, host + 1, len - 2);
        unbracketed[len - 2] = '\0';
        candidate = unbracketed;
    }
    if (inet_pton(AF_INET, candidate, &addr4) == 1 || inet_pton(AF_INET6, candidate, &addr6) == 1) {
        snprintf(out_ip, out_cap, "%s", candidate);
        return 1;
    }
    return 0;
}

static void* syntra_tls_load_sym(void* lib, const char* name) {
    if (!lib || !name) return NULL;
#if defined(_WIN32)
    return (void*)GetProcAddress((HMODULE)lib, name);
#else
    return dlsym(lib, name);
#endif
}

static void syntra_init_tls_syms_impl(void) {
    typedef struct {
        const char* ssl_path;
        const char* crypto_path;
    } tls_lib_pair_t;

    static const tls_lib_pair_t k_pairs[] = {
#if defined(_WIN32)
        { "libssl-3-x64.dll", "libcrypto-3-x64.dll" },
        { "libssl-3-arm64.dll", "libcrypto-3-arm64.dll" },
        { "libssl-3.dll", "libcrypto-3.dll" },
        { "libssl-1_1-x64.dll", "libcrypto-1_1-x64.dll" },
        { "libssl-1_1.dll", "libcrypto-1_1.dll" },
        { "libssl.dll", "libcrypto.dll" },
#elif defined(__APPLE__)
        { "/opt/homebrew/opt/openssl@3/lib/libssl.3.dylib", "/opt/homebrew/opt/openssl@3/lib/libcrypto.3.dylib" },
        { "/usr/local/opt/openssl@3/lib/libssl.3.dylib", "/usr/local/opt/openssl@3/lib/libcrypto.3.dylib" },
        { "/opt/homebrew/opt/openssl@4/lib/libssl.4.dylib", "/opt/homebrew/opt/openssl@4/lib/libcrypto.4.dylib" },
        { "/usr/local/opt/openssl@4/lib/libssl.4.dylib", "/usr/local/opt/openssl@4/lib/libcrypto.4.dylib" },
        { "/usr/lib/libssl.48.dylib", "/usr/lib/libcrypto.46.dylib" },
#else
        { "libssl.so.3", "libcrypto.so.3" },
        { "libssl.so.1.1", "libcrypto.so.1.1" },
        { "libssl.so", "libcrypto.so" },
#endif
        { NULL, NULL }
    };

    void* lib = NULL;
    void* clib = NULL;
    for (int i = 0; k_pairs[i].ssl_path != NULL; i++) {
#if defined(_WIN32)
        // Restrict DLL search order to trusted default/system directories (prevents CWD DLL hijacking).
        lib = (void*)LoadLibraryExA(k_pairs[i].ssl_path, NULL, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        if (lib) {
            clib = (void*)LoadLibraryExA(k_pairs[i].crypto_path, NULL, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
            break;
        }
#else
        lib = dlopen(k_pairs[i].ssl_path, RTLD_NOW | RTLD_LOCAL);
        if (lib) {
            clib = dlopen(k_pairs[i].crypto_path, RTLD_NOW | RTLD_LOCAL);
            break;
        }
#endif
    }
    if (!lib) return;

#if !defined(_WIN32) && defined(SIGPIPE)
    /* OpenSSL SSL_write/SSL_shutdown uses write()/send() without MSG_NOSIGNAL on Linux.
     * Ignore SIGPIPE once on TLS initialization so peer disconnects return EPIPE instead
     * of terminating native binaries (matching Rust std::rt behavior in the interpreter). */
    {
        struct sigaction sa;
        memset(&sa, 0, sizeof(sa));
        sa.sa_handler = SIG_IGN;
        sigemptyset(&sa.sa_mask);
        sa.sa_flags = 0;
        (void)sigaction(SIGPIPE, &sa, NULL);
    }
#endif

    g_tls_syms.libssl = lib;
    g_tls_syms.libcrypto = clib;
    g_tls_syms.tls_client_method = (fn_tls_method_t)syntra_tls_load_sym(lib, "TLS_client_method");
    g_tls_syms.tls_server_method = (fn_tls_method_t)syntra_tls_load_sym(lib, "TLS_server_method");
    g_tls_syms.ctx_new = (fn_ctx_new_t)syntra_tls_load_sym(lib, "SSL_CTX_new");
    g_tls_syms.ctx_free = (fn_ctx_free_t)syntra_tls_load_sym(lib, "SSL_CTX_free");
    g_tls_syms.ctx_up_ref = (fn_ctx_up_ref_t)syntra_tls_load_sym(lib, "SSL_CTX_up_ref");
    g_tls_syms.ctx_ctrl = (fn_ctx_ctrl_t)syntra_tls_load_sym(lib, "SSL_CTX_ctrl");
    g_tls_syms.ctx_default_paths =
        (fn_ctx_default_paths_t)syntra_tls_load_sym(lib, "SSL_CTX_set_default_verify_paths");
    g_tls_syms.ctx_load_verify =
        (fn_ctx_load_verify_t)syntra_tls_load_sym(lib, "SSL_CTX_load_verify_locations");
    g_tls_syms.ctx_set_verify = (fn_ctx_set_verify_t)syntra_tls_load_sym(lib, "SSL_CTX_set_verify");
    g_tls_syms.ctx_use_cert_chain =
        (fn_ctx_use_cert_chain_t)syntra_tls_load_sym(lib, "SSL_CTX_use_certificate_chain_file");
    g_tls_syms.ctx_use_privkey =
        (fn_ctx_use_privkey_t)syntra_tls_load_sym(lib, "SSL_CTX_use_PrivateKey_file");
    g_tls_syms.ctx_check_privkey =
        (fn_ctx_check_privkey_t)syntra_tls_load_sym(lib, "SSL_CTX_check_private_key");
    g_tls_syms.ssl_new = (fn_ssl_new_t)syntra_tls_load_sym(lib, "SSL_new");
    g_tls_syms.ssl_free = (fn_ssl_free_t)syntra_tls_load_sym(lib, "SSL_free");
    g_tls_syms.ssl_set_fd = (fn_ssl_set_fd_t)syntra_tls_load_sym(lib, "SSL_set_fd");
    g_tls_syms.ssl_ctrl = (fn_ssl_ctrl_t)syntra_tls_load_sym(lib, "SSL_ctrl");
    g_tls_syms.ssl_set1_host = (fn_ssl_set1_host_t)syntra_tls_load_sym(lib, "SSL_set1_host");
    g_tls_syms.ssl_get0_param = (fn_ssl_get0_param_t)syntra_tls_load_sym(lib, "SSL_get0_param");
    g_tls_syms.param_set1_ip_asc =
        (fn_param_set1_ip_asc_t)syntra_tls_load_sym(lib, "X509_VERIFY_PARAM_set1_ip_asc");
    if (!g_tls_syms.param_set1_ip_asc && clib) {
        g_tls_syms.param_set1_ip_asc =
            (fn_param_set1_ip_asc_t)syntra_tls_load_sym(clib, "X509_VERIFY_PARAM_set1_ip_asc");
    }
    g_tls_syms.ssl_connect = (fn_ssl_connect_t)syntra_tls_load_sym(lib, "SSL_connect");
    g_tls_syms.ssl_accept = (fn_ssl_accept_t)syntra_tls_load_sym(lib, "SSL_accept");
    g_tls_syms.ssl_get_verify_result =
        (fn_ssl_get_verify_res_t)syntra_tls_load_sym(lib, "SSL_get_verify_result");
    g_tls_syms.ssl_get_peer_cert =
        (fn_ssl_get_peer_cert_t)syntra_tls_load_sym(lib, "SSL_get1_peer_certificate");
    if (!g_tls_syms.ssl_get_peer_cert) {
        g_tls_syms.ssl_get_peer_cert =
            (fn_ssl_get_peer_cert_t)syntra_tls_load_sym(lib, "SSL_get_peer_certificate");
    }
    g_tls_syms.x509_free = (fn_x509_free_t)syntra_tls_load_sym(lib, "X509_free");
    if (!g_tls_syms.x509_free && clib) {
        g_tls_syms.x509_free = (fn_x509_free_t)syntra_tls_load_sym(clib, "X509_free");
    }
    g_tls_syms.ssl_get_error = (fn_ssl_get_error_t)syntra_tls_load_sym(lib, "SSL_get_error");
    g_tls_syms.ssl_read = (fn_ssl_rw_t)syntra_tls_load_sym(lib, "SSL_read");
    g_tls_syms.ssl_write = (fn_ssl_w_t)syntra_tls_load_sym(lib, "SSL_write");
    g_tls_syms.ssl_shutdown = (fn_ssl_shutdown_t)syntra_tls_load_sym(lib, "SSL_shutdown");
    g_tls_syms.err_clear_error = (fn_err_clear_t)syntra_tls_load_sym(lib, "ERR_clear_error");
    if (!g_tls_syms.err_clear_error && clib) {
        g_tls_syms.err_clear_error = (fn_err_clear_t)syntra_tls_load_sym(clib, "ERR_clear_error");
    }
#if defined(_WIN32)
    g_tls_syms.ctx_get_cert_store =
        (fn_ctx_get_cert_store_t)syntra_tls_load_sym(lib, "SSL_CTX_get_cert_store");
    g_tls_syms.d2i_x509 = (fn_d2i_x509_t)syntra_tls_load_sym(lib, "d2i_X509");
    if (!g_tls_syms.d2i_x509 && clib) {
        g_tls_syms.d2i_x509 = (fn_d2i_x509_t)syntra_tls_load_sym(clib, "d2i_X509");
    }
    g_tls_syms.x509_store_add_cert =
        (fn_x509_store_add_cert_t)syntra_tls_load_sym(lib, "X509_STORE_add_cert");
    if (!g_tls_syms.x509_store_add_cert && clib) {
        g_tls_syms.x509_store_add_cert =
            (fn_x509_store_add_cert_t)syntra_tls_load_sym(clib, "X509_STORE_add_cert");
    }
#endif

    // Require peer-certificate extraction + X509_free so verification never silently skips peer cert check.
    if (g_tls_syms.tls_client_method && g_tls_syms.ctx_new && g_tls_syms.ctx_free &&
        g_tls_syms.ctx_set_verify && g_tls_syms.ssl_new && g_tls_syms.ssl_free &&
        g_tls_syms.ssl_set_fd && g_tls_syms.ssl_ctrl && g_tls_syms.ssl_set1_host &&
        g_tls_syms.ssl_connect && g_tls_syms.ssl_get_verify_result &&
        g_tls_syms.ssl_get_peer_cert && g_tls_syms.x509_free &&
        g_tls_syms.ssl_read && g_tls_syms.ssl_write && g_tls_syms.ssl_shutdown) {
        g_tls_syms.ready = 1;
    }

    if (g_tls_syms.tls_server_method && g_tls_syms.ctx_new && g_tls_syms.ctx_free &&
        g_tls_syms.ctx_ctrl && g_tls_syms.ctx_use_cert_chain && g_tls_syms.ctx_use_privkey &&
        g_tls_syms.ctx_check_privkey && g_tls_syms.ssl_new && g_tls_syms.ssl_free &&
        g_tls_syms.ssl_set_fd && g_tls_syms.ssl_accept && g_tls_syms.ssl_read &&
        g_tls_syms.ssl_write && g_tls_syms.ssl_shutdown) {
        g_tls_syms.server_ready = 1;
    }
}

#if defined(_WIN32)
static BOOL CALLBACK syntra_init_tls_syms_win(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once;
    (void)param;
    (void)ctx;
    syntra_init_tls_syms_impl();
    return TRUE;
}
#endif

static void syntra_init_tls_syms_once(void) {
#if defined(_WIN32)
    InitOnceExecuteOnce(&g_tls_syms_once, syntra_init_tls_syms_win, NULL, NULL);
#else
    pthread_once(&g_tls_syms_once, syntra_init_tls_syms_impl);
#endif
}

static int syntra_tls_sock_to_int(intptr_t fd, int* out_fd) {
#if defined(_WIN32)
    SOCKET s = (SOCKET)fd;
    if (s == INVALID_SOCKET || (uintptr_t)s > (uintptr_t)INT_MAX) return 0;
    *out_fd = (int)s;
    return 1;
#else
    if (fd < 0 || fd > INT_MAX) return 0;
    *out_fd = (int)fd;
    return 1;
#endif
}

#if defined(_WIN32)
static int syntra_tls_load_windows_root_store(void* ctx) {
    if (!g_tls_syms.ctx_get_cert_store || !g_tls_syms.d2i_x509 ||
        !g_tls_syms.x509_store_add_cert || !g_tls_syms.x509_free) {
        return 0;
    }
    void* store = g_tls_syms.ctx_get_cert_store(ctx);
    if (!store) return 0;
    HCERTSTORE hStore = CertOpenSystemStoreA(0, "ROOT");
    if (!hStore) return 0;
    int added = 0;
    PCCERT_CONTEXT cert_ctx = NULL;
    while ((cert_ctx = CertEnumCertificatesInStore(hStore, cert_ctx)) != NULL) {
        const unsigned char* der = cert_ctx->pbCertEncoded;
        void* x509 = g_tls_syms.d2i_x509(NULL, &der, (long)cert_ctx->cbCertEncoded);
        if (x509) {
            if (g_tls_syms.x509_store_add_cert(store, x509) == 1) {
                added++;
            }
            g_tls_syms.x509_free(x509);
        }
    }
    CertCloseStore(hStore, 0);
    return added > 0;
}
#endif

syntra_tls_conn_t* syntra_tls_connect_fd(
    intptr_t fd,
    const char* host,
    const char* ca_pem_path,
    char* err_buf,
    size_t err_cap
) {
    int sock_int = -1;
    if (!syntra_tls_sock_to_int(fd, &sock_int) || !host || host[0] == '\0') {
        syntra_tls_set_err(err_buf, err_cap, "verified TLS requires a valid socket and hostname");
        return NULL;
    }

    syntra_init_tls_syms_once();
    if (!g_tls_syms.libssl) {
        syntra_tls_set_err(
            err_buf,
            err_cap,
            "verified TLS requires OpenSSL/LibreSSL shared libraries (libssl)"
        );
        return NULL;
    }
    if (!g_tls_syms.ready) {
        syntra_tls_set_err(err_buf, err_cap, "loaded libssl lacks required verified TLS symbols");
        return NULL;
    }
    if (g_tls_syms.err_clear_error) g_tls_syms.err_clear_error();

    void* ctx = g_tls_syms.ctx_new(g_tls_syms.tls_client_method());
    if (!ctx) {
        syntra_tls_set_err(err_buf, err_cap, "SSL_CTX_new failed");
        return NULL;
    }

    /* Enforce TLS 1.2 minimum (SSL_CTRL_SET_MIN_PROTO_VERSION = 123, TLS1_2_VERSION = 0x0303) */
    if (!g_tls_syms.ctx_ctrl || g_tls_syms.ctx_ctrl(ctx, 123, 0x0303L, NULL) != 1) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "failed to enforce TLS 1.2 minimum protocol version");
        return NULL;
    }
    /* SSL_CTRL_MODE = 33:
     * SSL_MODE_ENABLE_PARTIAL_WRITE (0x1) |
     * SSL_MODE_ACCEPT_MOVING_WRITE_BUFFER (0x2) |
     * SSL_MODE_AUTO_RETRY (0x4)
     * Required so non-blocking SSL_write retries across newly sliced buffers succeed cleanly. */
    (void)g_tls_syms.ctx_ctrl(ctx, 33, 0x7L, NULL);

    if (ca_pem_path && ca_pem_path[0] != '\0') {
        if (!g_tls_syms.ctx_load_verify ||
            g_tls_syms.ctx_load_verify(ctx, ca_pem_path, NULL) != 1) {
            g_tls_syms.ctx_free(ctx);
            syntra_tls_set_err(err_buf, err_cap, "failed to load TLS CA certificate file");
            return NULL;
        }
    } else {
        int store_ok = (g_tls_syms.ctx_default_paths && g_tls_syms.ctx_default_paths(ctx) == 1);
#if defined(_WIN32)
        if (syntra_tls_load_windows_root_store(ctx)) {
            store_ok = 1;
        }
#endif
        if (!store_ok) {
            g_tls_syms.ctx_free(ctx);
            syntra_tls_set_err(err_buf, err_cap, "failed to configure system TLS trust store");
            return NULL;
        }
    }

    /* SSL_VERIFY_PEER = 1 */
    g_tls_syms.ctx_set_verify(ctx, 1, NULL);

    void* ssl = g_tls_syms.ssl_new(ctx);
    if (!ssl) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "SSL_new failed");
        return NULL;
    }

    int host_bound = 0;
    char ip_norm[128];
    if (syntra_is_ip_literal(host, ip_norm, sizeof(ip_norm))) {
        if (g_tls_syms.ssl_get0_param && g_tls_syms.param_set1_ip_asc) {
            void* param = g_tls_syms.ssl_get0_param(ssl);
            host_bound = param && g_tls_syms.param_set1_ip_asc(param, ip_norm) == 1;
        }
    } else {
        /* SSL_CTRL_SET_TLSEXT_HOSTNAME = 55, TLSEXT_NAMETYPE_host_name = 0 */
        host_bound = g_tls_syms.ssl_ctrl(ssl, 55, 0L, (void*)host) == 1 &&
                     g_tls_syms.ssl_set1_host(ssl, host) == 1;
    }

    if (!host_bound || g_tls_syms.ssl_set_fd(ssl, sock_int) != 1) {
        g_tls_syms.ssl_free(ssl);
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "failed to bind TLS hostname verification");
        return NULL;
    }

    int connect_timeout_ms = syntra_tls_get_sock_timeout_ms(sock_int, SO_RCVTIMEO, 15000);
    uint64_t deadline_ms = syntra_tls_now_ms() + (uint64_t)connect_timeout_ms;
    int connected = 0;
    for (;;) {
        if (g_tls_syms.err_clear_error) g_tls_syms.err_clear_error();
        syntra_tls_clear_sys_err();
        int rc = g_tls_syms.ssl_connect(ssl);
        if (rc == 1) {
            connected = 1;
            break;
        }
        int saved_err = syntra_tls_last_sys_err();
        if (g_tls_syms.ssl_get_error) {
            int ssl_err = g_tls_syms.ssl_get_error(ssl, rc);
            if (ssl_err == 2 || ssl_err == 3) {
                if (syntra_tls_err_is_hard_timeout(saved_err) || syntra_tls_now_ms() >= deadline_ms) {
                    syntra_tls_set_err(err_buf, err_cap, "TLS client handshake timed out");
                    break;
                }
                int wr = syntra_tls_wait_fd(sock_int, ssl_err == 3, deadline_ms);
                if (wr == 1) continue;
                syntra_tls_set_err(err_buf, err_cap, wr == 0 ? "TLS client handshake timed out" : "TLS client handshake failed");
                break;
            }
            if (ssl_err == 5 && syntra_tls_err_is_intr(saved_err)) {
                if (syntra_tls_now_ms() < deadline_ms) continue;
                syntra_tls_set_err(err_buf, err_cap, "TLS client handshake timed out");
                break;
            }
        }
        long verify_res = g_tls_syms.ssl_get_verify_result(ssl);
        char msg[128];
        if (verify_res != 0L) {
            snprintf(
                msg,
                sizeof(msg),
                "TLS certificate or hostname verification failed (X.509 code %ld)",
                verify_res
            );
        } else if (syntra_tls_err_is_timeout(saved_err)) {
            snprintf(msg, sizeof(msg), "TLS client handshake timed out");
        } else {
            snprintf(msg, sizeof(msg), "TLS handshake failed");
        }
        syntra_tls_set_err(err_buf, err_cap, msg);
        break;
    }
    if (!connected) {
        g_tls_syms.ssl_free(ssl);
        g_tls_syms.ctx_free(ctx);
        return NULL;
    }

    {
        void* peer_cert = g_tls_syms.ssl_get_peer_cert(ssl);
        if (!peer_cert) {
            syntra_tls_set_err(err_buf, err_cap, "TLS server presented no peer certificate");
            g_tls_syms.ssl_free(ssl);
            g_tls_syms.ctx_free(ctx);
            return NULL;
        }
        g_tls_syms.x509_free(peer_cert);
    }

    long verify_res = g_tls_syms.ssl_get_verify_result(ssl);
    if (verify_res != 0L) {
        char msg[128];
        snprintf(
            msg,
            sizeof(msg),
            "TLS certificate or hostname verification failed (X.509 code %ld)",
            verify_res
        );
        syntra_tls_set_err(err_buf, err_cap, msg);
        g_tls_syms.ssl_free(ssl);
        g_tls_syms.ctx_free(ctx);
        return NULL;
    }

    syntra_tls_conn_t* conn = (syntra_tls_conn_t*)calloc(1, sizeof(syntra_tls_conn_t));
    if (!conn) {
        g_tls_syms.ssl_free(ssl);
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "TLS connection allocation failed");
        return NULL;
    }
    conn->ctx = ctx;
    conn->ssl = ssl;
    conn->sock_fd = sock_int;
    conn->owns_ctx = 1;
    conn->handshake_done = 1;
    syntra_tls_conn_lock_init(conn);
    conn->ssl_accept = g_tls_syms.ssl_accept;
    conn->ssl_read = g_tls_syms.ssl_read;
    conn->ssl_write = g_tls_syms.ssl_write;
    conn->ssl_get_error = g_tls_syms.ssl_get_error;
    conn->ssl_shutdown = g_tls_syms.ssl_shutdown;
    conn->ssl_free = g_tls_syms.ssl_free;
    conn->ctx_free = g_tls_syms.ctx_free;
    conn->err_clear_error = g_tls_syms.err_clear_error;
    return conn;
}

syntra_tls_server_ctx_t* syntra_tls_server_ctx_new(
    const char* cert_pem_path,
    const char* key_pem_path,
    char* err_buf,
    size_t err_cap
) {
    if (!cert_pem_path || cert_pem_path[0] == '\0' || !key_pem_path || key_pem_path[0] == '\0') {
        syntra_tls_set_err(err_buf, err_cap, "TLS server requires non-empty certificate and private key PEM paths");
        return NULL;
    }

    syntra_init_tls_syms_once();
    if (!g_tls_syms.libssl) {
        syntra_tls_set_err(
            err_buf,
            err_cap,
            "TLS server requires OpenSSL/LibreSSL shared libraries (libssl)"
        );
        return NULL;
    }
    if (!g_tls_syms.server_ready) {
        syntra_tls_set_err(err_buf, err_cap, "loaded libssl lacks required TLS server symbols");
        return NULL;
    }
    if (g_tls_syms.err_clear_error) g_tls_syms.err_clear_error();

    void* ctx = g_tls_syms.ctx_new(g_tls_syms.tls_server_method());
    if (!ctx) {
        syntra_tls_set_err(err_buf, err_cap, "SSL_CTX_new (server) failed");
        return NULL;
    }

    /* Enforce TLS 1.2 minimum (SSL_CTRL_SET_MIN_PROTO_VERSION = 123, TLS1_2_VERSION = 0x0303) */
    if (g_tls_syms.ctx_ctrl(ctx, 123, 0x0303L, NULL) != 1) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "failed to enforce TLS 1.2 minimum protocol version on server");
        return NULL;
    }
    /* SSL_CTRL_MODE = 33:
     * SSL_MODE_ENABLE_PARTIAL_WRITE (0x1) |
     * SSL_MODE_ACCEPT_MOVING_WRITE_BUFFER (0x2) |
     * SSL_MODE_AUTO_RETRY (0x4)
     * Required so non-blocking SSL_write retries across newly sliced buffers succeed cleanly. */
    (void)g_tls_syms.ctx_ctrl(ctx, 33, 0x7L, NULL);

    if (g_tls_syms.ctx_use_cert_chain(ctx, cert_pem_path) != 1) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "failed to load TLS server certificate chain PEM file");
        return NULL;
    }
    /* SSL_FILETYPE_PEM = 1 */
    if (g_tls_syms.ctx_use_privkey(ctx, key_pem_path, 1) != 1) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "failed to load TLS server private key PEM file");
        return NULL;
    }
    if (g_tls_syms.ctx_check_privkey(ctx) != 1) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "TLS server private key does not match certificate");
        return NULL;
    }

    syntra_tls_server_ctx_t* sctx =
        (syntra_tls_server_ctx_t*)calloc(1, sizeof(syntra_tls_server_ctx_t));
    if (!sctx) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "TLS server context allocation failed");
        return NULL;
    }
    sctx->ctx = ctx;
    sctx->ctx_free = g_tls_syms.ctx_free;
    return sctx;
}

void syntra_tls_server_ctx_free(syntra_tls_server_ctx_t* server_ctx) {
    if (!server_ctx) return;
    if (server_ctx->ctx && server_ctx->ctx_free) {
        server_ctx->ctx_free(server_ctx->ctx);
    }
    free(server_ctx);
}

syntra_tls_conn_t* syntra_tls_accept_fd(
    syntra_tls_server_ctx_t* server_ctx,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
) {
    int sock_int = -1;
    if (!server_ctx || !server_ctx->ctx || !syntra_tls_sock_to_int(fd, &sock_int)) {
        syntra_tls_set_err(err_buf, err_cap, "TLS server accept requires a valid server context and socket");
        return NULL;
    }

    syntra_init_tls_syms_once();
    if (!g_tls_syms.server_ready) {
        syntra_tls_set_err(err_buf, err_cap, "loaded libssl lacks required TLS server symbols");
        return NULL;
    }

    void* ssl = g_tls_syms.ssl_new(server_ctx->ctx);
    if (!ssl) {
        syntra_tls_set_err(err_buf, err_cap, "SSL_new (server) failed");
        return NULL;
    }

    if (g_tls_syms.ssl_set_fd(ssl, sock_int) != 1) {
        g_tls_syms.ssl_free(ssl);
        syntra_tls_set_err(err_buf, err_cap, "SSL_set_fd (server) failed");
        return NULL;
    }

    int accept_timeout_ms = syntra_tls_get_sock_timeout_ms(sock_int, SO_RCVTIMEO, 10000);
    uint64_t deadline_ms = syntra_tls_now_ms() + (uint64_t)accept_timeout_ms;
    int accepted = 0;
    for (;;) {
        if (g_tls_syms.err_clear_error) g_tls_syms.err_clear_error();
        syntra_tls_clear_sys_err();
        int rc = g_tls_syms.ssl_accept(ssl);
        if (rc == 1) {
            accepted = 1;
            break;
        }
        int saved_err = syntra_tls_last_sys_err();
        if (g_tls_syms.ssl_get_error) {
            int ssl_err = g_tls_syms.ssl_get_error(ssl, rc);
            /* SSL_ERROR_WANT_READ = 2, SSL_ERROR_WANT_WRITE = 3, SSL_ERROR_SYSCALL = 5 */
            if (ssl_err == 2 || ssl_err == 3) {
                if (syntra_tls_err_is_hard_timeout(saved_err) || syntra_tls_now_ms() >= deadline_ms) {
                    syntra_tls_set_err(err_buf, err_cap, "TLS server handshake timed out");
                    g_tls_syms.ssl_free(ssl);
                    return NULL;
                }
                int wr = syntra_tls_wait_fd(sock_int, ssl_err == 3, deadline_ms);
                if (wr == 1) continue;
                syntra_tls_set_err(err_buf, err_cap, wr == 0 ? "TLS server handshake timed out" : "TLS server handshake failed");
                g_tls_syms.ssl_free(ssl);
                return NULL;
            }
            if (ssl_err == 5 && syntra_tls_err_is_intr(saved_err)) {
                if (syntra_tls_now_ms() < deadline_ms) continue;
                syntra_tls_set_err(err_buf, err_cap, "TLS server handshake timed out");
                g_tls_syms.ssl_free(ssl);
                return NULL;
            }
            if (ssl_err == 5 && syntra_tls_err_is_timeout(saved_err)) {
                syntra_tls_set_err(err_buf, err_cap, "TLS server handshake timed out");
                g_tls_syms.ssl_free(ssl);
                return NULL;
            }
        }
        syntra_tls_set_err(err_buf, err_cap, "TLS server handshake failed");
        g_tls_syms.ssl_free(ssl);
        return NULL;
    }

    if (!accepted) {
        syntra_tls_set_err(err_buf, err_cap, "TLS server handshake failed");
        g_tls_syms.ssl_free(ssl);
        return NULL;
    }

    syntra_tls_conn_t* conn = (syntra_tls_conn_t*)calloc(1, sizeof(syntra_tls_conn_t));
    if (!conn) {
        g_tls_syms.ssl_free(ssl);
        syntra_tls_set_err(err_buf, err_cap, "TLS server connection allocation failed");
        return NULL;
    }
    if (g_tls_syms.ctx_up_ref && g_tls_syms.ctx_up_ref(server_ctx->ctx) == 1) {
        conn->ctx = server_ctx->ctx;
        conn->owns_ctx = 1;
    } else {
        conn->ctx = NULL;
        conn->owns_ctx = 0;
    }
    conn->ssl = ssl;
    conn->sock_fd = sock_int;
    conn->handshake_done = 1;
    syntra_tls_conn_lock_init(conn);
    conn->ssl_accept = g_tls_syms.ssl_accept;
    conn->ssl_read = g_tls_syms.ssl_read;
    conn->ssl_write = g_tls_syms.ssl_write;
    conn->ssl_get_error = g_tls_syms.ssl_get_error;
    conn->ssl_shutdown = g_tls_syms.ssl_shutdown;
    conn->ssl_free = g_tls_syms.ssl_free;
    conn->ctx_free = g_tls_syms.ctx_free;
    conn->err_clear_error = g_tls_syms.err_clear_error;
    return conn;
}

int syntra_tls_read(syntra_tls_conn_t* conn, char* buf, size_t cap, char* err_buf, size_t err_cap) {
    if (!conn || !buf || cap == 0) return -1;
    const size_t max_chunk = 16u * 1024u * 1024u;
    int req_len = (cap > max_chunk) ? (int)max_chunk : (int)cap;
    syntra_tls_conn_lock(conn);
    if (!conn->ssl) {
        syntra_tls_conn_unlock(conn);
        syntra_tls_set_err(err_buf, err_cap, "TLS stream is closed");
        return -1;
    }
    int timeout_ms = syntra_tls_get_sock_timeout_ms(conn->sock_fd, SO_RCVTIMEO, 15000);
    uint64_t deadline_ms = syntra_tls_now_ms() + (uint64_t)timeout_ms;
    for (;;) {
        if (conn->err_clear_error) conn->err_clear_error();
        syntra_tls_clear_sys_err();
        int n = conn->ssl_read(conn->ssl, buf, req_len);
        if (n > 0) {
            syntra_tls_conn_unlock(conn);
            return n;
        }
        int saved_err = syntra_tls_last_sys_err();
        if (conn->ssl_get_error) {
            int ssl_err = conn->ssl_get_error(conn->ssl, n);
            /* SSL_ERROR_WANT_READ = 2, SSL_ERROR_WANT_WRITE = 3, SSL_ERROR_SYSCALL = 5, SSL_ERROR_ZERO_RETURN = 6 */
            if (ssl_err == 6) {
                syntra_tls_conn_unlock(conn);
                return 0;
            }
            if (ssl_err == 2 || ssl_err == 3) {
                if (syntra_tls_err_is_hard_timeout(saved_err) || syntra_tls_now_ms() >= deadline_ms) {
                    syntra_tls_conn_unlock(conn);
                    syntra_tls_set_err(err_buf, err_cap, "TLS stream read timed out");
                    return -2;
                }
                int sock_fd = conn->sock_fd;
                syntra_tls_conn_unlock(conn);
                int wr = syntra_tls_wait_fd(sock_fd, ssl_err == 3, deadline_ms);
                if (wr == 1) {
                    syntra_tls_conn_lock(conn);
                    if (!conn->ssl) {
                        syntra_tls_conn_unlock(conn);
                        syntra_tls_set_err(err_buf, err_cap, "TLS stream closed during read");
                        return -1;
                    }
                    continue;
                }
                if (wr == 0) {
                    syntra_tls_set_err(err_buf, err_cap, "TLS stream read timed out");
                    return -2;
                }
                syntra_tls_set_err(err_buf, err_cap, "TLS stream read failed");
                return -1;
            }
            if (ssl_err == 5 && syntra_tls_err_is_intr(saved_err)) {
                if (syntra_tls_now_ms() < deadline_ms) continue;
                syntra_tls_conn_unlock(conn);
                syntra_tls_set_err(err_buf, err_cap, "TLS stream read timed out");
                return -2;
            }
            if (ssl_err == 5 && syntra_tls_err_is_timeout(saved_err)) {
                syntra_tls_conn_unlock(conn);
                syntra_tls_set_err(err_buf, err_cap, "TLS stream read timed out");
                return -2;
            }
        }
        syntra_tls_conn_unlock(conn);
        if (n == 0) {
            syntra_tls_set_err(err_buf, err_cap, "TLS stream closed uncleanly (possible truncation)");
        } else if (syntra_tls_err_is_timeout(saved_err)) {
            syntra_tls_set_err(err_buf, err_cap, "TLS stream read timed out");
            return -2;
        } else {
            syntra_tls_set_err(err_buf, err_cap, "TLS stream read failed");
        }
        return -1;
    }
}

int syntra_tls_write(
    syntra_tls_conn_t* conn,
    const char* buf,
    size_t len,
    char* err_buf,
    size_t err_cap
) {
    if (!conn || !buf) return -1;
    const size_t max_chunk = 16u * 1024u * 1024u;
    size_t sent = 0;
    size_t target = (len > max_chunk) ? max_chunk : len;
    syntra_tls_conn_lock(conn);
    if (!conn->ssl) {
        syntra_tls_conn_unlock(conn);
        syntra_tls_set_err(err_buf, err_cap, "TLS stream is closed");
        return -1;
    }
    int timeout_ms = syntra_tls_get_sock_timeout_ms(conn->sock_fd, SO_SNDTIMEO, 15000);
    uint64_t deadline_ms = syntra_tls_now_ms() + (uint64_t)timeout_ms;
    while (sent < target) {
        if (conn->err_clear_error) conn->err_clear_error();
        syntra_tls_clear_sys_err();
        int chunk = (int)(target - sent);
        int n = conn->ssl_write(conn->ssl, buf + sent, chunk);
        if (n <= 0) {
            int saved_err = syntra_tls_last_sys_err();
            if (conn->ssl_get_error) {
                int ssl_err = conn->ssl_get_error(conn->ssl, n);
                if (ssl_err == 2 || ssl_err == 3) {
                    if (syntra_tls_err_is_hard_timeout(saved_err) || syntra_tls_now_ms() >= deadline_ms) {
                        syntra_tls_conn_unlock(conn);
                        syntra_tls_set_err(err_buf, err_cap, "TLS stream write timed out");
                        return -2;
                    }
                    int sock_fd = conn->sock_fd;
                    syntra_tls_conn_unlock(conn);
                    int wr = syntra_tls_wait_fd(sock_fd, ssl_err == 3, deadline_ms);
                    if (wr == 1) {
                        syntra_tls_conn_lock(conn);
                        if (!conn->ssl) {
                            syntra_tls_conn_unlock(conn);
                            syntra_tls_set_err(err_buf, err_cap, "TLS stream closed during write");
                            return -1;
                        }
                        continue;
                    }
                    if (wr == 0) {
                        syntra_tls_set_err(err_buf, err_cap, "TLS stream write timed out");
                        return -2;
                    }
                    syntra_tls_set_err(err_buf, err_cap, "TLS stream write failed");
                    return -1;
                }
                if (ssl_err == 5 && syntra_tls_err_is_intr(saved_err)) {
                    if (syntra_tls_now_ms() < deadline_ms) continue;
                    syntra_tls_conn_unlock(conn);
                    syntra_tls_set_err(err_buf, err_cap, "TLS stream write timed out");
                    return -2;
                }
                if (ssl_err == 5 && syntra_tls_err_is_timeout(saved_err)) {
                    syntra_tls_conn_unlock(conn);
                    syntra_tls_set_err(err_buf, err_cap, "TLS stream write timed out");
                    return -2;
                }
            }
            syntra_tls_conn_unlock(conn);
            syntra_tls_set_err(
                err_buf,
                err_cap,
                syntra_tls_err_is_timeout(saved_err) ? "TLS stream write timed out"
                                                     : "TLS stream write failed"
            );
            return syntra_tls_err_is_timeout(saved_err) ? -2 : -1;
        }
        sent += (size_t)n;
    }
    syntra_tls_conn_unlock(conn);
    return (int)sent;
}

void syntra_tls_close(syntra_tls_conn_t* conn) {
    if (!conn) return;
    syntra_tls_conn_lock(conn);
    void* ssl = conn->ssl;
    void* ctx = conn->owns_ctx ? conn->ctx : NULL;
    conn->ssl = NULL;
    conn->ctx = NULL;
    if (ssl) {
        if (conn->handshake_done) {
            conn->ssl_shutdown(ssl);
        }
        conn->ssl_free(ssl);
    }
    if (ctx && conn->ctx_free) {
        conn->ctx_free(ctx);
    }
    syntra_tls_conn_unlock(conn);
    syntra_tls_conn_lock_destroy(conn);
    free(conn);
}

/* ─── Non-Blocking Server TLS Support (Event Loop) ─────────────────────── */

syntra_tls_conn_t* syntra_tls_accept_nb_begin(
    syntra_tls_server_ctx_t* server_ctx,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
) {
    int sock_int = -1;
    if (!server_ctx || !server_ctx->ctx || !syntra_tls_sock_to_int(fd, &sock_int)) {
        syntra_tls_set_err(err_buf, err_cap, "non-blocking TLS accept requires a valid server context and socket");
        return NULL;
    }
    syntra_init_tls_syms_once();
    if (!g_tls_syms.server_ready) {
        syntra_tls_set_err(err_buf, err_cap, "loaded libssl lacks required TLS server symbols");
        return NULL;
    }
    void* ssl = g_tls_syms.ssl_new(server_ctx->ctx);
    if (!ssl) {
        syntra_tls_set_err(err_buf, err_cap, "SSL_new (non-blocking server) failed");
        return NULL;
    }
    if (g_tls_syms.ssl_set_fd(ssl, sock_int) != 1) {
        g_tls_syms.ssl_free(ssl);
        syntra_tls_set_err(err_buf, err_cap, "SSL_set_fd (non-blocking server) failed");
        return NULL;
    }
    syntra_tls_conn_t* conn = (syntra_tls_conn_t*)calloc(1, sizeof(syntra_tls_conn_t));
    if (!conn) {
        g_tls_syms.ssl_free(ssl);
        syntra_tls_set_err(err_buf, err_cap, "TLS connection allocation failed");
        return NULL;
    }
    if (g_tls_syms.ctx_up_ref && g_tls_syms.ctx_up_ref(server_ctx->ctx) == 1) {
        conn->ctx = server_ctx->ctx;
        conn->owns_ctx = 1;
    } else {
        conn->ctx = NULL;
        conn->owns_ctx = 0;
    }
    conn->ssl = ssl;
    conn->sock_fd = sock_int;
    conn->handshake_done = 0;
    syntra_tls_conn_lock_init(conn);
    conn->ssl_accept = g_tls_syms.ssl_accept;
    conn->ssl_read = g_tls_syms.ssl_read;
    conn->ssl_write = g_tls_syms.ssl_write;
    conn->ssl_get_error = g_tls_syms.ssl_get_error;
    conn->ssl_shutdown = g_tls_syms.ssl_shutdown;
    conn->ssl_free = g_tls_syms.ssl_free;
    conn->ctx_free = g_tls_syms.ctx_free;
    conn->err_clear_error = g_tls_syms.err_clear_error;
    return conn;
}

/* Advances non-blocking server TLS handshake one step:
 *   0 = complete, 1 = WANT_READ, 2 = WANT_WRITE, -1 = fatal error. */
int syntra_tls_handshake_step(syntra_tls_conn_t* conn, char* err_buf, size_t err_cap) {
    if (!conn) {
        syntra_tls_set_err(err_buf, err_cap, "TLS connection is null");
        return -1;
    }
    syntra_tls_conn_lock(conn);
    if (!conn->ssl || !conn->ssl_accept) {
        syntra_tls_conn_unlock(conn);
        syntra_tls_set_err(err_buf, err_cap, "TLS stream is closed");
        return -1;
    }
    if (conn->handshake_done) {
        syntra_tls_conn_unlock(conn);
        return 0;
    }
    if (conn->err_clear_error) conn->err_clear_error();
    syntra_tls_clear_sys_err();
    int rc = conn->ssl_accept(conn->ssl);
    if (rc == 1) {
        conn->handshake_done = 1;
        syntra_tls_conn_unlock(conn);
        return 0;
    }
    int saved_err = syntra_tls_last_sys_err();
    if (conn->ssl_get_error) {
        int ssl_err = conn->ssl_get_error(conn->ssl, rc);
        if (ssl_err == 2) {
            syntra_tls_conn_unlock(conn);
            return 1; /* SSL_ERROR_WANT_READ */
        }
        if (ssl_err == 3) {
            syntra_tls_conn_unlock(conn);
            return 2; /* SSL_ERROR_WANT_WRITE */
        }
        if (ssl_err == 5 && (syntra_tls_err_is_intr(saved_err) || syntra_tls_err_is_timeout(saved_err))) {
            syntra_tls_conn_unlock(conn);
            return 1;
        }
    }
    syntra_tls_conn_unlock(conn);
    syntra_tls_set_err(err_buf, err_cap, "non-blocking TLS server handshake failed");
    return -1;
}

/* Single non-blocking SSL_read attempt:
 *   >0 = bytes read, 0 = clean EOF, -3 = WANT_READ, -4 = WANT_WRITE, -1 = error. */
int syntra_tls_try_read(
    syntra_tls_conn_t* conn,
    char* buf,
    size_t cap,
    char* err_buf,
    size_t err_cap
) {
    if (!conn || !buf || cap == 0) return -1;
    const size_t max_chunk = 16u * 1024u * 1024u;
    int req_len = (cap > max_chunk) ? (int)max_chunk : (int)cap;
    syntra_tls_conn_lock(conn);
    if (!conn->ssl) {
        syntra_tls_conn_unlock(conn);
        syntra_tls_set_err(err_buf, err_cap, "TLS stream is closed");
        return -1;
    }
    if (conn->err_clear_error) conn->err_clear_error();
    syntra_tls_clear_sys_err();
    int n = conn->ssl_read(conn->ssl, buf, req_len);
    if (n > 0) {
        syntra_tls_conn_unlock(conn);
        return n;
    }
    int saved_err = syntra_tls_last_sys_err();
    if (conn->ssl_get_error) {
        int ssl_err = conn->ssl_get_error(conn->ssl, n);
        if (ssl_err == 6) {
            syntra_tls_conn_unlock(conn);
            return 0; /* SSL_ERROR_ZERO_RETURN */
        }
        if (ssl_err == 2) {
            syntra_tls_conn_unlock(conn);
            return -3; /* WANT_READ */
        }
        if (ssl_err == 3) {
            syntra_tls_conn_unlock(conn);
            return -4; /* WANT_WRITE */
        }
        if (ssl_err == 5 && (syntra_tls_err_is_intr(saved_err) || syntra_tls_err_is_timeout(saved_err))) {
            syntra_tls_conn_unlock(conn);
            return -3;
        }
    }
    syntra_tls_conn_unlock(conn);
    if (n == 0 && saved_err == 0) {
        return 0;
    }
    syntra_tls_set_err(err_buf, err_cap, "non-blocking TLS stream read failed");
    return -1;
}

/* Single non-blocking SSL_write attempt:
 *   >0 = bytes written, -3 = WANT_READ, -4 = WANT_WRITE, -1 = error. */
int syntra_tls_try_write(
    syntra_tls_conn_t* conn,
    const char* buf,
    size_t len,
    char* err_buf,
    size_t err_cap
) {
    if (!conn || !buf) return -1;
    if (len == 0) return 0;
    const size_t max_chunk = 16u * 1024u * 1024u;
    int req_len = (len > max_chunk) ? (int)max_chunk : (int)len;
    syntra_tls_conn_lock(conn);
    if (!conn->ssl) {
        syntra_tls_conn_unlock(conn);
        syntra_tls_set_err(err_buf, err_cap, "TLS stream is closed");
        return -1;
    }
    if (conn->err_clear_error) conn->err_clear_error();
    syntra_tls_clear_sys_err();
    int n = conn->ssl_write(conn->ssl, buf, req_len);
    if (n > 0) {
        syntra_tls_conn_unlock(conn);
        return n;
    }
    int saved_err = syntra_tls_last_sys_err();
    if (conn->ssl_get_error) {
        int ssl_err = conn->ssl_get_error(conn->ssl, n);
        if (ssl_err == 2) {
            syntra_tls_conn_unlock(conn);
            return -3; /* WANT_READ */
        }
        if (ssl_err == 3) {
            syntra_tls_conn_unlock(conn);
            return -4; /* WANT_WRITE */
        }
        if (ssl_err == 5 && (syntra_tls_err_is_intr(saved_err) || syntra_tls_err_is_timeout(saved_err))) {
            syntra_tls_conn_unlock(conn);
            return -4;
        }
    }
    syntra_tls_conn_unlock(conn);
    syntra_tls_set_err(err_buf, err_cap, "non-blocking TLS stream write failed");
    return -1;
}

#else

syntra_tls_conn_t* syntra_tls_connect_fd(
    intptr_t fd,
    const char* host,
    const char* ca_pem_path,
    char* err_buf,
    size_t err_cap
) {
    (void)fd;
    (void)host;
    (void)ca_pem_path;
    syntra_tls_set_err(err_buf, err_cap, "verified TLS is not supported on this target OS");
    return NULL;
}

syntra_tls_server_ctx_t* syntra_tls_server_ctx_new(
    const char* cert_pem_path,
    const char* key_pem_path,
    char* err_buf,
    size_t err_cap
) {
    (void)cert_pem_path;
    (void)key_pem_path;
    syntra_tls_set_err(err_buf, err_cap, "TLS server is not supported on this target OS");
    return NULL;
}

void syntra_tls_server_ctx_free(syntra_tls_server_ctx_t* server_ctx) {
    free(server_ctx);
}

syntra_tls_conn_t* syntra_tls_accept_fd(
    syntra_tls_server_ctx_t* server_ctx,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
) {
    (void)server_ctx;
    (void)fd;
    syntra_tls_set_err(err_buf, err_cap, "TLS server is not supported on this target OS");
    return NULL;
}

int syntra_tls_read(syntra_tls_conn_t* conn, char* buf, size_t cap, char* err_buf, size_t err_cap) {
    (void)conn;
    (void)buf;
    (void)cap;
    syntra_tls_set_err(err_buf, err_cap, "verified TLS is not supported on this target OS");
    return -1;
}

int syntra_tls_write(
    syntra_tls_conn_t* conn,
    const char* buf,
    size_t len,
    char* err_buf,
    size_t err_cap
) {
    (void)conn;
    (void)buf;
    (void)len;
    syntra_tls_set_err(err_buf, err_cap, "verified TLS is not supported on this target OS");
    return -1;
}

void syntra_tls_close(syntra_tls_conn_t* conn) {
    free(conn);
}

syntra_tls_conn_t* syntra_tls_accept_nb_begin(
    syntra_tls_server_ctx_t* server_ctx,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
) {
    (void)server_ctx;
    (void)fd;
    syntra_tls_set_err(err_buf, err_cap, "TLS server is not supported on this target OS");
    return NULL;
}

int syntra_tls_handshake_step(syntra_tls_conn_t* conn, char* err_buf, size_t err_cap) {
    (void)conn;
    syntra_tls_set_err(err_buf, err_cap, "TLS server is not supported on this target OS");
    return -1;
}

int syntra_tls_try_read(
    syntra_tls_conn_t* conn,
    char* buf,
    size_t cap,
    char* err_buf,
    size_t err_cap
) {
    (void)conn;
    (void)buf;
    (void)cap;
    syntra_tls_set_err(err_buf, err_cap, "verified TLS is not supported on this target OS");
    return -1;
}

int syntra_tls_try_write(
    syntra_tls_conn_t* conn,
    const char* buf,
    size_t len,
    char* err_buf,
    size_t err_cap
) {
    (void)conn;
    (void)buf;
    (void)len;
    syntra_tls_set_err(err_buf, err_cap, "verified TLS is not supported on this target OS");
    return -1;
}

#endif
