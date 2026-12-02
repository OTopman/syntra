#ifndef _WIN32
#define _POSIX_C_SOURCE 200809L
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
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
    void* lib_handle;
    void* ctx;
    void* ssl;
    int (*ssl_read)(void*, void*, int);
    int (*ssl_write)(void*, const void*, int);
    int (*ssl_get_error)(const void*, int);
    int (*ssl_shutdown)(void*);
    void (*ssl_free)(void*);
    void (*ctx_free)(void*);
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

static int syntra_is_ip_literal(const char* host) {
    struct in_addr addr4;
    struct in6_addr addr6;
    return inet_pton(AF_INET, host, &addr4) == 1 || inet_pton(AF_INET6, host, &addr6) == 1;
}

static void* syntra_open_libssl(void) {
#ifdef __APPLE__
    static const char* const k_candidates[] = {
        "/opt/homebrew/opt/openssl@3/lib/libssl.3.dylib",
        "/usr/local/opt/openssl@3/lib/libssl.3.dylib",
        "/opt/homebrew/opt/openssl@4/lib/libssl.4.dylib",
        "/usr/local/opt/openssl@4/lib/libssl.4.dylib",
        "/usr/lib/libssl.48.dylib",
        NULL
    };
#else
    static const char* const k_candidates[] = {
        "libssl.so.3",
        "libssl.so.1.1",
        "libssl.so",
        NULL
    };
#endif
    for (int i = 0; k_candidates[i] != NULL; i++) {
        void* h = dlopen(k_candidates[i], RTLD_NOW | RTLD_LOCAL);
        if (h) return h;
    }
    return NULL;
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

    void* lib = syntra_open_libssl();
    if (!lib) {
        syntra_tls_set_err(
            err_buf,
            err_cap,
            "verified TLS requires OpenSSL/LibreSSL shared libraries (libssl)"
        );
        return NULL;
    }

    fn_tls_method_t tls_client_method = (fn_tls_method_t)dlsym(lib, "TLS_client_method");
    fn_ctx_new_t ctx_new = (fn_ctx_new_t)dlsym(lib, "SSL_CTX_new");
    fn_ctx_free_t ctx_free = (fn_ctx_free_t)dlsym(lib, "SSL_CTX_free");
    fn_ctx_ctrl_t ctx_ctrl = (fn_ctx_ctrl_t)dlsym(lib, "SSL_CTX_ctrl");
    fn_ctx_default_paths_t ctx_default_paths =
        (fn_ctx_default_paths_t)dlsym(lib, "SSL_CTX_set_default_verify_paths");
    fn_ctx_load_verify_t ctx_load_verify =
        (fn_ctx_load_verify_t)dlsym(lib, "SSL_CTX_load_verify_locations");
    fn_ctx_set_verify_t ctx_set_verify =
        (fn_ctx_set_verify_t)dlsym(lib, "SSL_CTX_set_verify");
    fn_ssl_new_t ssl_new = (fn_ssl_new_t)dlsym(lib, "SSL_new");
    fn_ssl_free_t ssl_free = (fn_ssl_free_t)dlsym(lib, "SSL_free");
    fn_ssl_set_fd_t ssl_set_fd = (fn_ssl_set_fd_t)dlsym(lib, "SSL_set_fd");
    fn_ssl_ctrl_t ssl_ctrl = (fn_ssl_ctrl_t)dlsym(lib, "SSL_ctrl");
    fn_ssl_set1_host_t ssl_set1_host = (fn_ssl_set1_host_t)dlsym(lib, "SSL_set1_host");
    fn_ssl_get0_param_t ssl_get0_param = (fn_ssl_get0_param_t)dlsym(lib, "SSL_get0_param");
    fn_param_set1_ip_asc_t param_set1_ip_asc =
        (fn_param_set1_ip_asc_t)dlsym(lib, "X509_VERIFY_PARAM_set1_ip_asc");
    fn_ssl_connect_t ssl_connect = (fn_ssl_connect_t)dlsym(lib, "SSL_connect");
    fn_ssl_get_verify_res_t ssl_get_verify_result =
        (fn_ssl_get_verify_res_t)dlsym(lib, "SSL_get_verify_result");
    fn_ssl_get_error_t ssl_get_error = (fn_ssl_get_error_t)dlsym(lib, "SSL_get_error");
    fn_ssl_rw_t ssl_read = (fn_ssl_rw_t)dlsym(lib, "SSL_read");
    fn_ssl_w_t ssl_write = (fn_ssl_w_t)dlsym(lib, "SSL_write");
    fn_ssl_shutdown_t ssl_shutdown = (fn_ssl_shutdown_t)dlsym(lib, "SSL_shutdown");

    if (!tls_client_method || !ctx_new || !ctx_free || !ctx_set_verify || !ssl_new || !ssl_free ||
        !ssl_set_fd || !ssl_ctrl || !ssl_set1_host || !ssl_connect || !ssl_get_verify_result ||
        !ssl_read || !ssl_write || !ssl_shutdown) {
        dlclose(lib);
        syntra_tls_set_err(err_buf, err_cap, "loaded libssl lacks required verified TLS symbols");
        return NULL;
    }

    void* ctx = ctx_new(tls_client_method());
    if (!ctx) {
        dlclose(lib);
        syntra_tls_set_err(err_buf, err_cap, "SSL_CTX_new failed");
        return NULL;
    }

    /* Enforce TLS 1.2 minimum (SSL_CTRL_SET_MIN_PROTO_VERSION = 123, TLS1_2_VERSION = 0x0303) */
    if (!ctx_ctrl || ctx_ctrl(ctx, 123, 0x0303L, NULL) != 1) {
        ctx_free(ctx);
        dlclose(lib);
        syntra_tls_set_err(err_buf, err_cap, "failed to enforce TLS 1.2 minimum protocol version");
        return NULL;
    }

    if (ca_pem_path && ca_pem_path[0] != '\0') {
        if (!ctx_load_verify || ctx_load_verify(ctx, ca_pem_path, NULL) != 1) {
            ctx_free(ctx);
            dlclose(lib);
            syntra_tls_set_err(err_buf, err_cap, "failed to load TLS CA certificate file");
            return NULL;
        }
    } else if (!ctx_default_paths || ctx_default_paths(ctx) != 1) {
        ctx_free(ctx);
        dlclose(lib);
        syntra_tls_set_err(err_buf, err_cap, "failed to configure system TLS trust store");
        return NULL;
    }

    /* SSL_VERIFY_PEER = 1 */
    ctx_set_verify(ctx, 1, NULL);

    void* ssl = ssl_new(ctx);
    if (!ssl) {
        ctx_free(ctx);
        dlclose(lib);
        syntra_tls_set_err(err_buf, err_cap, "SSL_new failed");
        return NULL;
    }

    int host_bound = 0;
    if (syntra_is_ip_literal(host)) {
        if (ssl_get0_param && param_set1_ip_asc) {
            void* param = ssl_get0_param(ssl);
            host_bound = param && param_set1_ip_asc(param, host) == 1;
        } else {
            host_bound = ssl_set1_host(ssl, host) == 1;
        }
    } else {
        /* SSL_CTRL_SET_TLSEXT_HOSTNAME = 55, TLSEXT_NAMETYPE_host_name = 0 */
        host_bound =
            ssl_ctrl(ssl, 55, 0L, (void*)host) == 1 && ssl_set1_host(ssl, host) == 1;
    }

    if (!host_bound || ssl_set_fd(ssl, fd) != 1) {
        ssl_free(ssl);
        ctx_free(ctx);
        dlclose(lib);
        syntra_tls_set_err(err_buf, err_cap, "failed to bind TLS hostname verification");
        return NULL;
    }

    if (ssl_connect(ssl) != 1) {
        long verify_res = ssl_get_verify_result(ssl);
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
        ssl_free(ssl);
        ctx_free(ctx);
        dlclose(lib);
        return NULL;
    }

    long verify_res = ssl_get_verify_result(ssl);
    if (verify_res != 0L) {
        char msg[128];
        snprintf(
            msg,
            sizeof(msg),
            "TLS certificate or hostname verification failed (X.509 code %ld)",
            verify_res
        );
        syntra_tls_set_err(err_buf, err_cap, msg);
        ssl_free(ssl);
        ctx_free(ctx);
        dlclose(lib);
        return NULL;
    }

    syntra_tls_conn_t* conn = (syntra_tls_conn_t*)calloc(1, sizeof(syntra_tls_conn_t));
    if (!conn) {
        ssl_free(ssl);
        ctx_free(ctx);
        dlclose(lib);
        syntra_tls_set_err(err_buf, err_cap, "TLS connection allocation failed");
        return NULL;
    }
    conn->lib_handle = lib;
    conn->ctx = ctx;
    conn->ssl = ssl;
    conn->ssl_read = ssl_read;
    conn->ssl_write = ssl_write;
    conn->ssl_get_error = ssl_get_error;
    conn->ssl_shutdown = ssl_shutdown;
    conn->ssl_free = ssl_free;
    conn->ctx_free = ctx_free;
    return conn;
}

int syntra_tls_read(syntra_tls_conn_t* conn, char* buf, size_t cap, char* err_buf, size_t err_cap) {
    if (!conn || !conn->ssl || !buf || cap == 0) return -1;
    int n = conn->ssl_read(conn->ssl, buf, (int)cap);
    if (n > 0) return n;
    if (n == 0) return 0;
    if (conn->ssl_get_error) {
        int ssl_err = conn->ssl_get_error(conn->ssl, n);
        /* SSL_ERROR_ZERO_RETURN = 6 */
        if (ssl_err == 6) return 0;
    }
    syntra_tls_set_err(
        err_buf,
        err_cap,
        (errno == EAGAIN || errno == EWOULDBLOCK) ? "TLS stream read timed out"
                                                  : "TLS stream read failed"
    );
    return -1;
}

int syntra_tls_write(
    syntra_tls_conn_t* conn,
    const char* buf,
    size_t len,
    char* err_buf,
    size_t err_cap
) {
    if (!conn || !conn->ssl || !buf) return -1;
    size_t sent = 0;
    while (sent < len) {
        int n = conn->ssl_write(conn->ssl, buf + sent, (int)(len - sent));
        if (n <= 0) {
            syntra_tls_set_err(
                err_buf,
                err_cap,
                (errno == EAGAIN || errno == EWOULDBLOCK) ? "TLS stream write timed out"
                                                          : "TLS stream write failed"
            );
            return -1;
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
    if (conn->lib_handle) {
        dlclose(conn->lib_handle);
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
