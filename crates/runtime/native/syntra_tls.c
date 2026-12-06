#ifndef _WIN32
#define _POSIX_C_SOURCE 200809L
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

typedef struct syntra_tls_conn syntra_tls_conn_t;

static void syntra_tls_set_err(char* err_buf, size_t err_cap, const char* msg) {
    if (!err_buf || err_cap == 0) return;
    if (!msg) msg = "TLS verification failed";
    snprintf(err_buf, err_cap, "%s", msg);
}

#if defined(__APPLE__) || defined(__linux__)

struct syntra_tls_conn {
    void* ctx;
    void* ssl;
    int (*ssl_read)(void*, void*, int);
    int (*ssl_write)(void*, const void*, int);
    int (*ssl_get_error)(const void*, int);
    int (*ssl_shutdown)(void*);
    void (*ssl_free)(void*);
    void (*ctx_free)(void*);
    void (*err_clear_error)(void);
};

typedef const void* (*fn_tls_method_t)(void);
typedef void* (*fn_ctx_new_t)(const void*);
typedef void (*fn_ctx_free_t)(void*);
typedef long (*fn_ctx_ctrl_t)(void*, int, long, void*);
typedef int (*fn_ctx_default_paths_t)(void*);
typedef int (*fn_ctx_load_verify_t)(void*, const char*, const char*);
typedef void (*fn_ctx_set_verify_t)(void*, int, void*);
typedef void* (*fn_ssl_new_t)(void*);
typedef void (*fn_ssl_free_t)(void*);
typedef int (*fn_ssl_set_fd_t)(void*, int);
typedef long (*fn_ssl_ctrl_t)(void*, int, long, void*);
typedef int (*fn_ssl_set1_host_t)(void*, const char*);
typedef void* (*fn_ssl_get0_param_t)(void*);
typedef int (*fn_param_set1_ip_asc_t)(void*, const char*);
typedef int (*fn_ssl_connect_t)(void*);
typedef long (*fn_ssl_get_verify_res_t)(const void*);
typedef int (*fn_ssl_get_error_t)(const void*, int);
typedef int (*fn_ssl_rw_t)(void*, void*, int);
typedef int (*fn_ssl_w_t)(void*, const void*, int);
typedef int (*fn_ssl_shutdown_t)(void*);
typedef void (*fn_err_clear_t)(void);

typedef struct {
    int ready;
    void* libssl;
    void* libcrypto;
    fn_tls_method_t tls_client_method;
    fn_ctx_new_t ctx_new;
    fn_ctx_free_t ctx_free;
    fn_ctx_ctrl_t ctx_ctrl;
    fn_ctx_default_paths_t ctx_default_paths;
    fn_ctx_load_verify_t ctx_load_verify;
    fn_ctx_set_verify_t ctx_set_verify;
    fn_ssl_new_t ssl_new;
    fn_ssl_free_t ssl_free;
    fn_ssl_set_fd_t ssl_set_fd;
    fn_ssl_ctrl_t ssl_ctrl;
    fn_ssl_set1_host_t ssl_set1_host;
    fn_ssl_get0_param_t ssl_get0_param;
    fn_param_set1_ip_asc_t param_set1_ip_asc;
    fn_ssl_connect_t ssl_connect;
    fn_ssl_get_verify_res_t ssl_get_verify_result;
    fn_ssl_get_error_t ssl_get_error;
    fn_ssl_rw_t ssl_read;
    fn_ssl_w_t ssl_write;
    fn_ssl_shutdown_t ssl_shutdown;
    fn_err_clear_t err_clear_error;
} syntra_tls_syms_t;

static syntra_tls_syms_t g_tls_syms;
static pthread_once_t g_tls_syms_once = PTHREAD_ONCE_INIT;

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

static void syntra_init_tls_syms(void) {
#ifdef __APPLE__
    static const char* const k_ssl_candidates[] = {
        "/opt/homebrew/opt/openssl@3/lib/libssl.3.dylib",
        "/usr/local/opt/openssl@3/lib/libssl.3.dylib",
        "/opt/homebrew/opt/openssl@4/lib/libssl.4.dylib",
        "/usr/local/opt/openssl@4/lib/libssl.4.dylib",
        "/usr/lib/libssl.48.dylib",
        NULL
    };
    static const char* const k_crypto_candidates[] = {
        "/opt/homebrew/opt/openssl@3/lib/libcrypto.3.dylib",
        "/usr/local/opt/openssl@3/lib/libcrypto.3.dylib",
        "/usr/lib/libcrypto.46.dylib",
        NULL
    };
#else
    static const char* const k_ssl_candidates[] = {
        "libssl.so.3",
        "libssl.so.1.1",
        "libssl.so",
        NULL
    };
    static const char* const k_crypto_candidates[] = {
        "libcrypto.so.3",
        "libcrypto.so.1.1",
        "libcrypto.so",
        NULL
    };
#endif
    void* lib = NULL;
    for (int i = 0; k_ssl_candidates[i] != NULL; i++) {
        lib = dlopen(k_ssl_candidates[i], RTLD_NOW | RTLD_LOCAL);
        if (lib) break;
    }
    if (!lib) return;

    void* clib = NULL;
    for (int i = 0; k_crypto_candidates[i] != NULL; i++) {
        clib = dlopen(k_crypto_candidates[i], RTLD_NOW | RTLD_LOCAL);
        if (clib) break;
    }

    g_tls_syms.libssl = lib;
    g_tls_syms.libcrypto = clib;
    g_tls_syms.tls_client_method = (fn_tls_method_t)dlsym(lib, "TLS_client_method");
    g_tls_syms.ctx_new = (fn_ctx_new_t)dlsym(lib, "SSL_CTX_new");
    g_tls_syms.ctx_free = (fn_ctx_free_t)dlsym(lib, "SSL_CTX_free");
    g_tls_syms.ctx_ctrl = (fn_ctx_ctrl_t)dlsym(lib, "SSL_CTX_ctrl");
    g_tls_syms.ctx_default_paths =
        (fn_ctx_default_paths_t)dlsym(lib, "SSL_CTX_set_default_verify_paths");
    g_tls_syms.ctx_load_verify =
        (fn_ctx_load_verify_t)dlsym(lib, "SSL_CTX_load_verify_locations");
    g_tls_syms.ctx_set_verify = (fn_ctx_set_verify_t)dlsym(lib, "SSL_CTX_set_verify");
    g_tls_syms.ssl_new = (fn_ssl_new_t)dlsym(lib, "SSL_new");
    g_tls_syms.ssl_free = (fn_ssl_free_t)dlsym(lib, "SSL_free");
    g_tls_syms.ssl_set_fd = (fn_ssl_set_fd_t)dlsym(lib, "SSL_set_fd");
    g_tls_syms.ssl_ctrl = (fn_ssl_ctrl_t)dlsym(lib, "SSL_ctrl");
    g_tls_syms.ssl_set1_host = (fn_ssl_set1_host_t)dlsym(lib, "SSL_set1_host");
    g_tls_syms.ssl_get0_param = (fn_ssl_get0_param_t)dlsym(lib, "SSL_get0_param");
    g_tls_syms.param_set1_ip_asc = (fn_param_set1_ip_asc_t)dlsym(lib, "X509_VERIFY_PARAM_set1_ip_asc");
    if (!g_tls_syms.param_set1_ip_asc && clib) {
        g_tls_syms.param_set1_ip_asc =
            (fn_param_set1_ip_asc_t)dlsym(clib, "X509_VERIFY_PARAM_set1_ip_asc");
    }
    g_tls_syms.ssl_connect = (fn_ssl_connect_t)dlsym(lib, "SSL_connect");
    g_tls_syms.ssl_get_verify_result = (fn_ssl_get_verify_res_t)dlsym(lib, "SSL_get_verify_result");
    g_tls_syms.ssl_get_error = (fn_ssl_get_error_t)dlsym(lib, "SSL_get_error");
    g_tls_syms.ssl_read = (fn_ssl_rw_t)dlsym(lib, "SSL_read");
    g_tls_syms.ssl_write = (fn_ssl_w_t)dlsym(lib, "SSL_write");
    g_tls_syms.ssl_shutdown = (fn_ssl_shutdown_t)dlsym(lib, "SSL_shutdown");
    g_tls_syms.err_clear_error = (fn_err_clear_t)dlsym(lib, "ERR_clear_error");
    if (!g_tls_syms.err_clear_error && clib) {
        g_tls_syms.err_clear_error = (fn_err_clear_t)dlsym(clib, "ERR_clear_error");
    }

    if (g_tls_syms.tls_client_method && g_tls_syms.ctx_new && g_tls_syms.ctx_free &&
        g_tls_syms.ctx_set_verify && g_tls_syms.ssl_new && g_tls_syms.ssl_free &&
        g_tls_syms.ssl_set_fd && g_tls_syms.ssl_ctrl && g_tls_syms.ssl_set1_host &&
        g_tls_syms.ssl_connect && g_tls_syms.ssl_get_verify_result &&
        g_tls_syms.ssl_read && g_tls_syms.ssl_write && g_tls_syms.ssl_shutdown) {
        g_tls_syms.ready = 1;
    }
}

syntra_tls_conn_t* syntra_tls_connect_fd(
    int fd,
    const char* host,
    const char* ca_pem_path,
    char* err_buf,
    size_t err_cap
) {
    if (fd < 0 || !host || host[0] == '\0') {
        syntra_tls_set_err(err_buf, err_cap, "verified TLS requires a valid socket and hostname");
        return NULL;
    }

    pthread_once(&g_tls_syms_once, syntra_init_tls_syms);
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
    /* SSL_CTRL_MODE = 33, SSL_MODE_AUTO_RETRY = 0x4 */
    (void)g_tls_syms.ctx_ctrl(ctx, 33, 0x4L, NULL);

    if (ca_pem_path && ca_pem_path[0] != '\0') {
        if (!g_tls_syms.ctx_load_verify ||
            g_tls_syms.ctx_load_verify(ctx, ca_pem_path, NULL) != 1) {
            g_tls_syms.ctx_free(ctx);
            syntra_tls_set_err(err_buf, err_cap, "failed to load TLS CA certificate file");
            return NULL;
        }
    } else if (!g_tls_syms.ctx_default_paths || g_tls_syms.ctx_default_paths(ctx) != 1) {
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "failed to configure system TLS trust store");
        return NULL;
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

    if (!host_bound || g_tls_syms.ssl_set_fd(ssl, fd) != 1) {
        g_tls_syms.ssl_free(ssl);
        g_tls_syms.ctx_free(ctx);
        syntra_tls_set_err(err_buf, err_cap, "failed to bind TLS hostname verification");
        return NULL;
    }

    if (g_tls_syms.err_clear_error) g_tls_syms.err_clear_error();
    if (g_tls_syms.ssl_connect(ssl) != 1) {
        long verify_res = g_tls_syms.ssl_get_verify_result(ssl);
        char msg[128];
        if (verify_res != 0L) {
            snprintf(
                msg,
                sizeof(msg),
                "TLS certificate or hostname verification failed (X.509 code %ld)",
                verify_res
            );
        } else {
            snprintf(msg, sizeof(msg), "TLS handshake failed");
        }
        syntra_tls_set_err(err_buf, err_cap, msg);
        g_tls_syms.ssl_free(ssl);
        g_tls_syms.ctx_free(ctx);
        return NULL;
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
    if (!conn || !conn->ssl || !buf || cap == 0) return -1;
    const size_t max_chunk = 16u * 1024u * 1024u;
    int req_len = (cap > max_chunk) ? (int)max_chunk : (int)cap;
    for (;;) {
        if (conn->err_clear_error) conn->err_clear_error();
        errno = 0;
        int n = conn->ssl_read(conn->ssl, buf, req_len);
        if (n > 0) return n;
        int saved_errno = errno;
        if (conn->ssl_get_error) {
            int ssl_err = conn->ssl_get_error(conn->ssl, n);
            /* SSL_ERROR_WANT_READ = 2, SSL_ERROR_WANT_WRITE = 3, SSL_ERROR_SYSCALL = 5, SSL_ERROR_ZERO_RETURN = 6 */
            if (ssl_err == 6) return 0;
            if (ssl_err == 2 || ssl_err == 3 || (ssl_err == 5 && saved_errno == EINTR)) {
                continue;
            }
            if (ssl_err == 5 && (saved_errno == EAGAIN || saved_errno == EWOULDBLOCK)) {
                syntra_tls_set_err(err_buf, err_cap, "TLS stream read timed out");
                return -2;
            }
        }
        if (n == 0) {
            syntra_tls_set_err(err_buf, err_cap, "TLS stream closed uncleanly (possible truncation)");
        } else if (saved_errno == EAGAIN || saved_errno == EWOULDBLOCK) {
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
    if (!conn || !conn->ssl || !buf) return -1;
    const size_t max_chunk = 16u * 1024u * 1024u;
    size_t sent = 0;
    size_t target = (len > max_chunk) ? max_chunk : len;
    while (sent < target) {
        if (conn->err_clear_error) conn->err_clear_error();
        errno = 0;
        int chunk = (int)(target - sent);
        int n = conn->ssl_write(conn->ssl, buf + sent, chunk);
        if (n <= 0) {
            int saved_errno = errno;
            if (conn->ssl_get_error) {
                int ssl_err = conn->ssl_get_error(conn->ssl, n);
                if (ssl_err == 2 || ssl_err == 3 || (ssl_err == 5 && saved_errno == EINTR)) {
                    continue;
                }
                if (ssl_err == 5 && (saved_errno == EAGAIN || saved_errno == EWOULDBLOCK)) {
                    syntra_tls_set_err(err_buf, err_cap, "TLS stream write timed out");
                    return -2;
                }
            }
            syntra_tls_set_err(
                err_buf,
                err_cap,
                (saved_errno == EAGAIN || saved_errno == EWOULDBLOCK) ? "TLS stream write timed out"
                                                                      : "TLS stream write failed"
            );
            return (saved_errno == EAGAIN || saved_errno == EWOULDBLOCK) ? -2 : -1;
        }
        sent += (size_t)n;
    }
    return (int)sent;
}

void syntra_tls_close(syntra_tls_conn_t* conn) {
    if (!conn) return;
    if (conn->ssl) {
        conn->ssl_shutdown(conn->ssl);
        conn->ssl_free(conn->ssl);
    }
    if (conn->ctx && conn->ctx_free) {
        conn->ctx_free(conn->ctx);
    }
    free(conn);
}

#else

syntra_tls_conn_t* syntra_tls_connect_fd(
    int fd,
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

#endif
#endif
