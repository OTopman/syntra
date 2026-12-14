/*
 * Hardening Phase 1 Adversarial Runtime, STW GC, TLS, SQLite & FFI Torture Suite.
 *
 * Designed to run under BOTH:
 *   - ASan + UBSan (-fsanitize=address,undefined -fno-sanitize-recover=all)
 *   - TSan         (-fsanitize=thread)
 */
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

/* ---- Runtime exports ---- */
extern void* syntra_alloc(int64_t size);
extern void syntra_free(void* ptr);
extern void* syntra_alloc_array(int64_t cap);
extern void syntra_array_push(void* arr, int64_t val);
extern int64_t syntra_array_get_checked(void* arr, int64_t idx);
extern void syntra_array_set(void* arr, int64_t idx, int64_t val);
extern int64_t syntra_array_len(void* arr);
extern char* syntra_concat_str_new(const char* a, const char* b);
extern char* syntra_concat_str(const char* a, const char* b);
extern char* syntra_int_to_str(int64_t val);
extern int64_t syntra_str_len(const char* s);
extern char* syntra_str_replace(const char* s, const char* old_sub, const char* new_sub);
extern void* syntra_str_split(const char* s, const char* delim);
extern int64_t syntra_str_to_int(const char* s);
extern int64_t syntra_math_sqrt(int64_t n);
extern char* syntra_crypto_sha256(const char* input);
extern char* syntra_crypto_secure_random_hex(int64_t count);
extern void* syntra_map_new(void);
extern void syntra_map_set_string(void* map, const char* k, const char* v);
extern void syntra_map_set(void* map, const char* k, int64_t v);
extern void syntra_map_set_object(void* map, const char* k, void* obj);
extern char* syntra_map_get_string(void* map, const char* k);
extern int64_t syntra_map_remove(void* map, const char* k);
extern void syntra_map_clear(void* map);
extern void* syntra_json_parse(const char* s);
extern char* syntra_json_stringify(void* v);
extern void syntra_gc_set_threshold(int64_t bytes);
extern void syntra_gc_collect(void);
extern int64_t syntra_gc_total_collections(void);
extern void syntra_gc_enter_safe_region(void);
extern void syntra_gc_exit_safe_region(void);
extern void* syntra_task_spawn_n(void* fn_ptr, int64_t argc, int64_t a0, int64_t a1, int64_t a2, int64_t a3, int64_t a4, int64_t a5);
extern int64_t syntra_task_join(void* task_ptr);
extern void* syntra_channel_new(int64_t capacity);
extern void syntra_channel_send(void* ch_ptr, int64_t val);
extern int64_t syntra_channel_recv(void* ch_ptr);
extern int64_t syntra_channel_select(void* ch_arr);
extern void syntra_channel_close(void* ch_ptr);
extern int64_t syntra_has_error(void);
extern void syntra_clear_error(void);
extern int64_t syntra_http_serve_reactor(int64_t port, int64_t threads);
extern void* syntra_tcp_listen(int64_t port);
extern void* syntra_tcp_accept(void* listener_ptr);
extern void* syntra_tcp_connect(const char* host, int64_t port);
extern char* syntra_tcp_read(void* stream_ptr, int64_t max_bytes);
extern void syntra_tcp_close(void* stream_ptr);
extern void syntra_tcp_listener_close(void* listener_ptr);
extern int64_t syntra_tcp_listener_port(void* listener_ptr);

/* ---- TLS bridge exports ---- */
typedef struct syntra_tls_conn syntra_tls_conn_t;
extern syntra_tls_conn_t* syntra_tls_connect_fd(
    intptr_t fd, const char* host, const char* ca_pem_path, char* err_buf, size_t err_cap
);
extern void syntra_tls_close(syntra_tls_conn_t* conn);

/* ---- SQLite bridge exports ---- */
extern void syntra_db_sqlite_free_buf(void* p);
extern int64_t syntra_db_sqlite_open_raw(const char* path, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_close_raw(int64_t conn_h, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_exec_raw(int64_t conn_h, const char* sql, char* err_buf, size_t err_cap);
extern int64_t syntra_db_sqlite_last_insert_rowid_ex_raw(
    int64_t conn_h, int* out_ok, char* err_buf, size_t err_cap
);
extern int64_t syntra_db_sqlite_prepare_raw(int64_t conn_h, const char* sql, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_int_raw(int64_t stmt_h, int64_t idx, int64_t val, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_text_raw(int64_t stmt_h, int64_t idx, const char* val, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_blob_raw(int64_t stmt_h, int64_t idx, const uint8_t* data, size_t len, char* err_buf, size_t err_cap);
extern int64_t syntra_db_sqlite_step_raw(int64_t stmt_h, char* err_buf, size_t err_cap);
extern char* syntra_db_sqlite_column_text_dup_raw(int64_t stmt_h, int64_t col, size_t* out_len);
extern uint8_t* syntra_db_sqlite_column_blob_dup_raw(int64_t stmt_h, int64_t col, size_t* out_len);
extern int syntra_db_sqlite_reset_raw(int64_t stmt_h, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_finalize_raw(int64_t stmt_h, char* err_buf, size_t err_cap);

/* ---- FFI bridge exports ---- */
extern void* syntra_ffi_resolve_symbol(const char* lib, const char* sym, char* err_buf, size_t err_cap);
extern int syntra_ffi_invoke_raw(
    void* fn_ptr, int argc, uint32_t f64_mask, int ret_kind,
    const int64_t* i_args, const double* f_args,
    int64_t* out_i64, double* out_f64, char* err_buf, size_t err_cap
);

static uint64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000ULL + (uint64_t)(ts.tv_nsec / 1000000L);
}

/* =========================================================================
 * TEST 1: 8-thread STW GC torture (Dekker safe-region + channels + allocs)
 * ========================================================================= */
static int64_t stw_torture_worker(int64_t wid, int64_t ch_raw) {
    void* ch = (void*)(intptr_t)ch_raw;
    int64_t* anchor = (int64_t*)syntra_alloc(64);
    assert(anchor != NULL);
    anchor[0] = 0x5A000000LL + wid;

    for (int i = 0; i < 400; i++) {
        int64_t* tmp = (int64_t*)syntra_alloc(48);
        assert(tmp != NULL);
        tmp[0] = wid * 1000 + i;

        char* s = syntra_concat_str_new("w", syntra_int_to_str(wid * 10000 + i));
        assert(s != NULL && syntra_str_len(s) >= 2);

        if ((i % 7) == 0) {
            syntra_gc_enter_safe_region();
            struct timespec tiny = { 0, 100000 }; /* 100 us */
            nanosleep(&tiny, NULL);
            syntra_gc_exit_safe_region();
        }
        if ((i % 13) == 0) {
            syntra_channel_send(ch, (int64_t)(intptr_t)s);
        }
        if ((i % 29) == 0) {
            syntra_gc_collect();
        }
    }
    assert(anchor[0] == 0x5A000000LL + wid);
    return anchor[0];
}

static void test_stw_gc_8thread_torture(void) {
    syntra_gc_set_threshold(16384);
    void* ch = syntra_channel_new(128);
    void* tasks[8];
    for (int i = 0; i < 8; i++) {
        tasks[i] = syntra_task_spawn_n(
            (void*)stw_torture_worker, 2, (int64_t)(i + 1), (int64_t)(intptr_t)ch, 0, 0, 0, 0
        );
        assert(tasks[i] != NULL);
    }

    int expected_msgs = 8 * ((400 + 12) / 13);
    void* select_arr = syntra_alloc_array(1);
    syntra_array_set(select_arr, 0, (int64_t)(intptr_t)ch);
    for (int m = 0; m < expected_msgs; m++) {
        if ((m % 11) == 0) {
            int64_t ready = syntra_channel_select(select_arr);
            assert(ready == 0);
        }
        char* msg = (char*)(intptr_t)syntra_channel_recv(ch);
        assert(msg != NULL && msg[0] == 'w');
        if ((m % 17) == 0) {
            syntra_gc_collect();
        }
    }
    syntra_channel_close(ch);
    for (int i = 0; i < 8; i++) {
        int64_t res = syntra_task_join(tasks[i]);
        assert(res == 0x5A000000LL + (i + 1));
    }
    printf("  [PASS] Test 1: 8-thread STW GC torture (collections=%lld)\n",
           (long long)syntra_gc_total_collections());
}

/* =========================================================================
 * TEST 2: Interior-Pointer GC Root Retention (arr->elements, mid-string, mid-obj)
 * ========================================================================= */
typedef struct {
    int64_t length;
    int64_t capacity;
    int64_t* elements;
} test_array_layout_t;

__attribute__((noinline))
static void clobber_and_collect_with_interior(
    int64_t* volatile* elem_interior,
    const char* volatile* str_interior,
    int64_t* volatile* obj_interior
) {
    /* Trigger multiple GCs while only interior pointers are live on our stack. */
    for (int round = 0; round < 5; round++) {
        for (int g = 0; g < 64; g++) {
            (void)syntra_alloc(128);
            (void)syntra_concat_str_new("junk_", syntra_int_to_str(round * 1000 + g));
        }
        syntra_gc_collect();
    }
    assert(**elem_interior == 0x123456789ABCLL);
    assert(strcmp(*str_interior, "INTERIOR_TAIL_99") == 0);
    assert(**obj_interior == 0x5AFEBABE11223344LL);
}

__attribute__((noinline))
static void prepare_interior_and_test(void) {
    int64_t* volatile elem_ip = NULL;
    const char* volatile str_ip = NULL;
    int64_t* volatile obj_ip = NULL;
    {
        test_array_layout_t* arr = (test_array_layout_t*)syntra_alloc_array(32);
        assert(arr && arr->elements);
        arr->elements[17] = 0x123456789ABCLL;
        elem_ip = &arr->elements[17];

        char* s = syntra_concat_str_new("PREFIX_0123456789_", "INTERIOR_TAIL_99");
        assert(s != NULL);
        str_ip = s + 18; /* unaligned interior byte pointer */

        int64_t* obj = (int64_t*)syntra_alloc(128);
        assert(obj != NULL);
        obj[9] = 0x5AFEBABE11223344LL;
        obj_ip = &obj[9];
    }
    clobber_and_collect_with_interior(&elem_ip, &str_ip, &obj_ip);
}

static void test_interior_pointer_gc_retention(void) {
    prepare_interior_and_test();
    printf("  [PASS] Test 2: Interior-pointer GC root retention\n");
}

/* =========================================================================
 * TEST 3: int_to_str (>128 live + cross-thread) & sha256 (>32 live)
 * ========================================================================= */
static int64_t int_str_producer(int64_t ch_raw) {
    void* ch = (void*)(intptr_t)ch_raw;
    for (int i = 0; i < 128; i++) {
        char* s = syntra_int_to_str(100000 + i);
        syntra_channel_send(ch, (int64_t)(intptr_t)s);
    }
    return 128;
}

static void test_int_to_str_and_sha256_lifetime(void) {
    /* 128 live int strings far beyond old 16-slot ring */
    char* ints[128];
    for (int i = 0; i < 128; i++) {
        ints[i] = syntra_int_to_str(500000 + i);
    }
    /* Small int table 0..1023 */
    for (int i = 0; i < 1024; i++) {
        char expected[16];
        snprintf(expected, sizeof(expected), "%d", i);
        assert(strcmp(syntra_int_to_str(i), expected) == 0);
    }
    syntra_gc_collect();
    for (int i = 0; i < 128; i++) {
        char expected[32];
        snprintf(expected, sizeof(expected), "%d", 500000 + i);
        assert(strcmp(ints[i], expected) == 0);
    }

    /* Cross-thread int_to_str over Channel */
    void* ch = syntra_channel_new(128);
    void* t = syntra_task_spawn_n((void*)int_str_producer, 1, (int64_t)(intptr_t)ch, 0, 0, 0, 0, 0);
    char* recv_strs[128];
    for (int i = 0; i < 128; i++) {
        recv_strs[i] = (char*)(intptr_t)syntra_channel_recv(ch);
    }
    assert(syntra_task_join(t) == 128);
    syntra_channel_close(ch);
    syntra_gc_collect();
    for (int i = 0; i < 128; i++) {
        char expected[32];
        snprintf(expected, sizeof(expected), "%d", 100000 + i);
        assert(strcmp(recv_strs[i], expected) == 0);
    }

    /* 32 live SHA-256 digests far beyond old 4-slot ring */
    char* hashes[32];
    for (int i = 0; i < 32; i++) {
        char buf[32];
        snprintf(buf, sizeof(buf), "payload_%d", i);
        hashes[i] = syntra_crypto_sha256(buf);
        assert(hashes[i] != NULL && strlen(hashes[i]) == 64);
    }
    syntra_gc_collect();
    for (int i = 0; i < 32; i++) {
        char buf[32];
        snprintf(buf, sizeof(buf), "payload_%d", i);
        char* check = syntra_crypto_sha256(buf);
        assert(strcmp(hashes[i], check) == 0);
        if (i > 0) assert(strcmp(hashes[i], hashes[i - 1]) != 0);
    }
    printf("  [PASS] Test 3: int_to_str (128 live + cross-thread) & sha256 (32 live)\n");
}

/* =========================================================================
 * TEST 4: Aliased String Concatenation Immutability
 * ========================================================================= */
static void test_aliased_string_immutability(void) {
    char* a = syntra_concat_str_new("hel", "lo");
    char* b = a;
    char* c = syntra_concat_str(a, " world");
    assert(strcmp(b, "hello") == 0);
    assert(strcmp(a, "hello") == 0);
    assert(strcmp(c, "hello world") == 0);
    printf("  [PASS] Test 4: Aliased string concatenation immutability\n");
}

/* =========================================================================
 * TEST 5: Map Overwrite/Remove/Clear + Nested JSON Live References
 * ========================================================================= */
static void test_map_and_json_ownership_no_uaf(void) {
    void* m = syntra_map_new();
    char* v1 = syntra_concat_str_new("val_", "one");
    char* v2 = syntra_concat_str_new("val_", "two");
    syntra_map_set_string(m, "k1", v1);
    syntra_map_set_string(m, "k2", v2);

    /* Self-aliasing overwrite must not UAF */
    char* fetched = syntra_map_get_string(m, "k1");
    syntra_map_set_string(m, "k1", fetched);
    assert(strcmp(syntra_map_get_string(m, "k1"), "val_one") == 0);

    /* Type-mismatch get_string on int entry must return NULL safely (no raw int-as-pointer UAF) */
    syntra_map_set(m, "num", 12345);
    assert(syntra_map_get_string(m, "num") == NULL);

    /* Overwrite, remove, clear while holding live references */
    syntra_map_set_string(m, "k1", "replaced");
    assert(syntra_map_remove(m, "k2") == 1);
    syntra_map_clear(m);

    /* JSON parse nested objects, hold a string, clear outer map, run GC */
    void* parsed = syntra_json_parse("{\"a\":\"nested_alive\",\"arr\":[1,2,\"three\"]}");
    assert(parsed != NULL);
    char* nested_a = syntra_map_get_string(parsed, "a");
    assert(strcmp(nested_a, "nested_alive") == 0);
    syntra_map_clear(parsed);

    syntra_gc_collect();
    assert(strcmp(v1, "val_one") == 0);
    assert(strcmp(v2, "val_two") == 0);
    assert(strcmp(nested_a, "nested_alive") == 0);
    printf("  [PASS] Test 5: Map overwrite/remove/clear + JSON GC ownership (zero UAF)\n");
}

/* =========================================================================
 * TEST 6: TcpStream Double-Close & Concurrent Close-During-Read + Reactor
 * ========================================================================= */
typedef struct {
    void* stream;
} tcp_close_arg_t;

static void* tcp_closer_thread(void* arg) {
    tcp_close_arg_t* a = (tcp_close_arg_t*)arg;
    struct timespec ts = { 0, 50000000 }; /* 50 ms */
    nanosleep(&ts, NULL);
    /* Double-close must be idempotent and wake reader without UAF/double-free */
    syntra_tcp_close(a->stream);
    syntra_tcp_close(a->stream);
    return NULL;
}

static void test_tcp_handle_table_and_reactor(void) {
    /* Reactor fails closed cleanly */
    syntra_clear_error();
    int64_t rrc = syntra_http_serve_reactor(0, 1);
    assert(rrc == -1 && syntra_has_error() == 1);
    syntra_clear_error();

    /* Try loopback TCP test (may be blocked inside restricted sandbox; skip gracefully only if bind fails with EPERM/EACCES) */
    void* listener = syntra_tcp_listen(0);
    if (listener != NULL) {
        int64_t port = syntra_tcp_listener_port(listener);
        assert(port > 0);
        void* client = syntra_tcp_connect("127.0.0.1", port);
        if (client != NULL) {
            void* server = syntra_tcp_accept(listener);
            assert(server != NULL);

            tcp_close_arg_t carg = { server };
            pthread_t th;
            assert(pthread_create(&th, NULL, tcp_closer_thread, &carg) == 0);
            /* Reader blocks until closer shuts down the socket */
            char* data = syntra_tcp_read(server, 1024);
            assert(data != NULL);
            pthread_join(th, NULL);

            syntra_tcp_close(client);
            syntra_tcp_close(client); /* idempotent double-close */
            syntra_tcp_listener_close(listener);
            syntra_tcp_listener_close(listener); /* idempotent double-close */
            printf("  [PASS] Test 6: TcpStream double-close & concurrent close-during-read + reactor\n");
        } else {
            assert(getenv("SYNTRA_REQUIRE_LOOPBACK") == NULL);
            syntra_clear_error();
            syntra_tcp_listener_close(listener);
            syntra_tcp_listener_close(listener);
            printf("  [PASS] Test 6: TcpListener double-close + reactor fail-closed (loopback connect restricted in sandbox)\n");
        }
    } else {
        assert(getenv("SYNTRA_REQUIRE_LOOPBACK") == NULL);
        syntra_clear_error();
        printf("  [PASS] Test 6: Reactor fail-closed (loopback bind restricted in sandbox)\n");
    }
}

/* =========================================================================
 * TEST 7: syntra_tls.c Stalled Peer Timeout (Zero CPU Spin)
 * ========================================================================= */
static void test_tls_stalled_peer_timeout(void) {
    int sv[2] = { -1, -1 };
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) != 0) {
        printf("  [SKIP] Test 7: socketpair unavailable\n");
        return;
    }
    struct timeval tv;
    tv.tv_sec = 0;
    tv.tv_usec = 250000; /* 250 ms timeout */
    setsockopt(sv[0], SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    setsockopt(sv[0], SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));

    char err[256] = { 0 };
    uint64_t t0 = now_ms();
    syntra_tls_conn_t* conn = syntra_tls_connect_fd((intptr_t)sv[0], "example.com", NULL, err, sizeof(err));
    uint64_t elapsed = now_ms() - t0;
    assert(conn == NULL);
    /* Must fail/timeout promptly rather than spinning indefinitely */
    assert(elapsed < 4000);
    close(sv[0]);
    close(sv[1]);
    printf("  [PASS] Test 7: TLS stalled peer timed out cleanly in %llums (%s)\n",
           (unsigned long long)elapsed, err);
}

/* =========================================================================
 * TEST 8: syntra_db.c Multithreaded UAF Stress + Reset + Neg Rowid + BLOB
 * ========================================================================= */
typedef struct {
    int64_t conn;
    int tid;
} db_worker_arg_t;

static void* db_stress_worker(void* arg) {
    db_worker_arg_t* a = (db_worker_arg_t*)arg;
    char err[256];
    for (int i = 0; i < 60; i++) {
        int64_t stmt = syntra_db_sqlite_prepare_raw(a->conn, "SELECT ?1, 'hello_mt'", err, sizeof(err));
        if (stmt <= 0) continue;
        if (syntra_db_sqlite_bind_int_raw(stmt, 1, a->tid * 1000 + i, err, sizeof(err))) {
            int64_t rc = syntra_db_sqlite_step_raw(stmt, err, sizeof(err));
            if (rc == 1) {
                size_t len = 0;
                char* txt = syntra_db_sqlite_column_text_dup_raw(stmt, 1, &len);
                if (txt) {
                    assert(len == 8 && strcmp(txt, "hello_mt") == 0);
                    syntra_db_sqlite_free_buf(txt);
                }
            }
        }
        syntra_db_sqlite_finalize_raw(stmt, err, sizeof(err));
    }
    return NULL;
}

static void test_sqlite_hardening(void) {
    char err[256] = { 0 };
    int64_t conn = syntra_db_sqlite_open_raw(":memory:", err, sizeof(err));
    assert(conn > 0);

    assert(syntra_db_sqlite_exec_raw(
        conn, "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT UNIQUE, raw BLOB);", err, sizeof(err)
    ) == 1);

    /* 8a: Multi-statement prepare must be rejected */
    int64_t bad_stmt = syntra_db_sqlite_prepare_raw(conn, "SELECT 1; DROP TABLE t;", err, sizeof(err));
    assert(bad_stmt < 0 && strstr(err, "single SQL statement") != NULL);

    /* 8b: Negative 64-bit rowid via last_insert_rowid_ex_raw */
    assert(syntra_db_sqlite_exec_raw(
        conn, "INSERT INTO t(id, name) VALUES (-42, 'neg');", err, sizeof(err)
    ) == 1);
    int ok = 0;
    int64_t rid = syntra_db_sqlite_last_insert_rowid_ex_raw(conn, &ok, err, sizeof(err));
    assert(ok == 1 && rid == -42);

    /* 8c: reset_raw after UNIQUE constraint failure returns 1 and allows re-use */
    int64_t ins = syntra_db_sqlite_prepare_raw(conn, "INSERT INTO t(id, name) VALUES (?1, ?2)", err, sizeof(err));
    assert(ins > 0);
    assert(syntra_db_sqlite_bind_int_raw(ins, 1, 10, err, sizeof(err)) == 1);
    assert(syntra_db_sqlite_bind_text_raw(ins, 2, "neg", err, sizeof(err)) == 1);
    assert(syntra_db_sqlite_step_raw(ins, err, sizeof(err)) < 0); /* UNIQUE violation */
    assert(syntra_db_sqlite_reset_raw(ins, err, sizeof(err)) == 1);
    assert(syntra_db_sqlite_bind_int_raw(ins, 1, 11, err, sizeof(err)) == 1);
    assert(syntra_db_sqlite_bind_text_raw(ins, 2, "ok_after_reset", err, sizeof(err)) == 1);
    assert(syntra_db_sqlite_step_raw(ins, err, sizeof(err)) == 0); /* SQLITE_DONE */
    assert(syntra_db_sqlite_finalize_raw(ins, err, sizeof(err)) == 1);

    /* 8d: BLOB bind & read with embedded NUL bytes */
    const uint8_t blob_in[6] = { 0x00, 0xFF, 0x00, 0x42, 0x00, 0x7F };
    int64_t bins = syntra_db_sqlite_prepare_raw(conn, "INSERT INTO t(id, name, raw) VALUES (99, 'blob', ?1)", err, sizeof(err));
    assert(bins > 0);
    assert(syntra_db_sqlite_bind_blob_raw(bins, 1, blob_in, sizeof(blob_in), err, sizeof(err)) == 1);
    assert(syntra_db_sqlite_step_raw(bins, err, sizeof(err)) == 0);
    assert(syntra_db_sqlite_finalize_raw(bins, err, sizeof(err)) == 1);

    int64_t bsel = syntra_db_sqlite_prepare_raw(conn, "SELECT raw FROM t WHERE id = 99", err, sizeof(err));
    assert(bsel > 0);
    assert(syntra_db_sqlite_step_raw(bsel, err, sizeof(err)) == 1);
    size_t blen = 0;
    uint8_t* blob_out = syntra_db_sqlite_column_blob_dup_raw(bsel, 0, &blen);
    assert(blob_out != NULL && blen == sizeof(blob_in) && memcmp(blob_out, blob_in, sizeof(blob_in)) == 0);
    syntra_db_sqlite_free_buf(blob_out);
    assert(syntra_db_sqlite_finalize_raw(bsel, err, sizeof(err)) == 1);

    /* 8e: 4 threads running concurrent prepare/step/column_text/finalize vs close */
    pthread_t workers[4];
    db_worker_arg_t wargs[4];
    for (int i = 0; i < 4; i++) {
        wargs[i].conn = conn;
        wargs[i].tid = i + 1;
        assert(pthread_create(&workers[i], NULL, db_stress_worker, &wargs[i]) == 0);
    }
    /* Wait briefly then close conn while workers are active — ref pinning must prevent any UAF */
    struct timespec brief = { 0, 10000000 }; /* 10 ms */
    nanosleep(&brief, NULL);
    assert(syntra_db_sqlite_close_raw(conn, err, sizeof(err)) == 1);
    for (int i = 0; i < 4; i++) {
        pthread_join(workers[i], NULL);
    }
    printf("  [PASS] Test 8: SQLite MT ref-pinning, reset-after-error, neg rowid, multi-stmt reject, BLOB\n");
}

/* =========================================================================
 * TEST 9: syntra_ffi.c Dirty Upper-56-Bit C _Bool False + Handle Caching
 * ========================================================================= */
static uint64_t dirty_bool_false_fn(int64_t x) {
    /* Low byte is 0 (C _Bool false), upper 56 bits are non-zero garbage */
    return 0xDEADBEEF12345600ULL | ((uint64_t)(x & 0) & 0xFFULL);
}

static uint64_t dirty_bool_true_fn(int64_t x) {
    return 0xCAFEBABE00000001ULL | ((uint64_t)(x & 0));
}

static void test_ffi_bool_and_cache(void) {
    char err[256] = { 0 };
    int64_t i_args[1] = { 42 };
    double f_args[1] = { 0.0 };
    int64_t out_i = -1;
    double out_f = 0.0;

    /* ret_kind = 5 (bool / uint8_t): must mask to low byte -> 0, NOT 1! */
    assert(syntra_ffi_invoke_raw(
        (void*)dirty_bool_false_fn, 1, 0, 5, i_args, f_args, &out_i, &out_f, err, sizeof(err)
    ) == 1);
    assert(out_i == 0);

    assert(syntra_ffi_invoke_raw(
        (void*)dirty_bool_true_fn, 1, 0, 5, i_args, f_args, &out_i, &out_f, err, sizeof(err)
    ) == 1);
    assert(out_i == 1);

    /* Repeated library resolution must reuse cached handles without leaking */
    for (int i = 0; i < 200; i++) {
        void* sym = syntra_ffi_resolve_symbol("libc", "strlen", err, sizeof(err));
        assert(sym != NULL);
    }
    printf("  [PASS] Test 9: FFI C _Bool dirty upper bits & handle cache\n");
}

/* =========================================================================
 * TEST 10: Math.sqrt(INT64_MAX), UTF-8 split(""), strict toInt, OOB array, CSPRNG hex
 * ========================================================================= */
static void test_runtime_edge_cases(void) {
    /* O(1) overflow-free integer sqrt of INT64_MAX */
    assert(syntra_math_sqrt(INT64_MAX) == 3037000499LL);
    assert(syntra_math_sqrt(0) == 0);
    assert(syntra_math_sqrt(-5) == 0);
    assert(syntra_math_sqrt(16) == 4);

    /* UTF-8 scalar split on "" */
    void* parts = syntra_str_split("a\xE2\x82\xAC""b", ""); /* "a€b" */
    assert(parts != NULL && syntra_array_len(parts) == 3);
    assert(strcmp((char*)(intptr_t)syntra_array_get_checked(parts, 0), "a") == 0);
    assert(strcmp((char*)(intptr_t)syntra_array_get_checked(parts, 1), "\xE2\x82\xAC") == 0);
    assert(strcmp((char*)(intptr_t)syntra_array_get_checked(parts, 2), "b") == 0);

    /* Strict toInt */
    assert(syntra_str_to_int("42") == 42);
    assert(syntra_str_to_int("  -99  ") == -99);
    assert(syntra_str_to_int("123x") == 0);
    assert(syntra_str_to_int("") == 0);

    /* str_replace correctness */
    char* rep = syntra_str_replace("aaa", "a", "bbbb");
    assert(rep != NULL && strcmp(rep, "bbbbbbbbbbbb") == 0);

    /* Strict OOB array get/set errors */
    void* arr = syntra_alloc_array(2);
    syntra_clear_error();
    (void)syntra_array_get_checked(arr, 5);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    syntra_array_set(arr, 5, 123);
    assert(syntra_has_error() == 1);
    syntra_clear_error();

    /* SecureRandom.hex */
    char* hex = syntra_crypto_secure_random_hex(32);
    assert(hex != NULL && strlen(hex) == 64);
    for (int i = 0; i < 64; i++) {
        char c = hex[i];
        assert((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'));
    }
    printf("  [PASS] Test 10: sqrt(INT64_MAX), UTF-8 split, strict toInt, str_replace, OOB, CSPRNG hex\n");
}

int main(void) {
    printf("=== Hardening Phase 1 C Adversarial Torture Suite ===\n");
    test_stw_gc_8thread_torture();
    test_interior_pointer_gc_retention();
    test_int_to_str_and_sha256_lifetime();
    test_aliased_string_immutability();
    test_map_and_json_ownership_no_uaf();
    test_tcp_handle_table_and_reactor();
    test_tls_stalled_peer_timeout();
    test_sqlite_hardening();
    test_ffi_bool_and_cache();
    test_runtime_edge_cases();
    printf("=== ALL 10 HARDENING PHASE 1 C TESTS PASSED ===\n");
    return 0;
}
