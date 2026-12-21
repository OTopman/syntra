#if defined(_WIN32)
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#define _POSIX_C_SOURCE 200809L
#include <dlfcn.h>
#include <pthread.h>
#endif

#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// SQLite3 ABI constants (stable since SQLite 3.0)
#define SYNTRA_SQLITE_OK 0
#define SYNTRA_SQLITE_ROW 100
#define SYNTRA_SQLITE_DONE 101
#define SYNTRA_SQLITE_OPEN_READWRITE 0x00000002
#define SYNTRA_SQLITE_OPEN_CREATE 0x00000004
#define SYNTRA_SQLITE_OPEN_FULLMUTEX 0x00010000
#define SYNTRA_SQLITE_TRANSIENT ((void (*)(void*))(intptr_t)(-1))

#define SYNTRA_DB_MAX_CONNS_CAP 4096u
#define SYNTRA_DB_MAX_STMTS_CAP 16384u

typedef int (*fn_sqlite3_open_v2_t)(const char*, void**, int, const char*);
typedef int (*fn_sqlite3_close_v2_t)(void*);
typedef int (*fn_sqlite3_busy_timeout_t)(void*, int);
typedef int (*fn_sqlite3_exec_t)(void*, const char*, void*, void*, char**);
typedef void (*fn_sqlite3_free_t)(void*);
typedef const char* (*fn_sqlite3_errmsg_t)(void*);
typedef int (*fn_sqlite3_changes_t)(void*);
typedef int64_t (*fn_sqlite3_last_insert_rowid_t)(void*);
typedef int (*fn_sqlite3_prepare_v2_t)(void*, const char*, int, void**, const char**);
typedef int (*fn_sqlite3_bind_int64_t)(void*, int, int64_t);
typedef int (*fn_sqlite3_bind_double_t)(void*, int, double);
typedef int (*fn_sqlite3_bind_text_t)(void*, int, const char*, int, void (*)(void*));
typedef int (*fn_sqlite3_bind_blob_t)(void*, int, const void*, int, void (*)(void*));
typedef int (*fn_sqlite3_bind_null_t)(void*, int);
typedef int (*fn_sqlite3_step_t)(void*);
typedef int (*fn_sqlite3_reset_t)(void*);
typedef int (*fn_sqlite3_clear_bindings_t)(void*);
typedef int (*fn_sqlite3_finalize_t)(void*);
typedef int (*fn_sqlite3_column_count_t)(void*);
typedef const char* (*fn_sqlite3_column_name_t)(void*, int);
typedef int (*fn_sqlite3_column_type_t)(void*, int);
typedef int64_t (*fn_sqlite3_column_int64_t)(void*, int);
typedef double (*fn_sqlite3_column_double_t)(void*, int);
typedef const unsigned char* (*fn_sqlite3_column_text_t)(void*, int);
typedef const void* (*fn_sqlite3_column_blob_t)(void*, int);
typedef int (*fn_sqlite3_column_bytes_t)(void*, int);

typedef struct {
    volatile int ready;
    void* lib;
    fn_sqlite3_open_v2_t open_v2;
    fn_sqlite3_close_v2_t close_v2;
    fn_sqlite3_busy_timeout_t busy_timeout;
    fn_sqlite3_exec_t exec;
    fn_sqlite3_free_t free_fn;
    fn_sqlite3_errmsg_t errmsg;
    fn_sqlite3_changes_t changes;
    fn_sqlite3_last_insert_rowid_t last_insert_rowid;
    fn_sqlite3_prepare_v2_t prepare_v2;
    fn_sqlite3_bind_int64_t bind_int64;
    fn_sqlite3_bind_double_t bind_double;
    fn_sqlite3_bind_text_t bind_text;
    fn_sqlite3_bind_blob_t bind_blob;
    fn_sqlite3_bind_null_t bind_null;
    fn_sqlite3_step_t step;
    fn_sqlite3_reset_t reset;
    fn_sqlite3_clear_bindings_t clear_bindings;
    fn_sqlite3_finalize_t finalize;
    fn_sqlite3_column_count_t column_count;
    fn_sqlite3_column_name_t column_name;
    fn_sqlite3_column_type_t column_type;
    fn_sqlite3_column_int64_t column_int64;
    fn_sqlite3_column_double_t column_double;
    fn_sqlite3_column_text_t column_text;
    fn_sqlite3_column_blob_t column_blob;
    fn_sqlite3_column_bytes_t column_bytes;
} syntra_sqlite_syms_t;

static syntra_sqlite_syms_t g_sq;

#if defined(_WIN32)
static INIT_ONCE g_sq_once = INIT_ONCE_STATIC_INIT;
static SRWLOCK g_sq_lock = SRWLOCK_INIT;
static CONDITION_VARIABLE g_sq_cond = CONDITION_VARIABLE_INIT;
static void sq_lock(void) { AcquireSRWLockExclusive(&g_sq_lock); }
static void sq_unlock(void) { ReleaseSRWLockExclusive(&g_sq_lock); }
static void sq_wait_cond(void) { SleepConditionVariableSRW(&g_sq_cond, &g_sq_lock, INFINITE, 0); }
static void sq_broadcast_cond(void) { WakeAllConditionVariable(&g_sq_cond); }
#else
static pthread_once_t g_sq_once = PTHREAD_ONCE_INIT;
static pthread_mutex_t g_sq_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_sq_cond = PTHREAD_COND_INITIALIZER;
static void sq_lock(void) { pthread_mutex_lock(&g_sq_lock); }
static void sq_unlock(void) { pthread_mutex_unlock(&g_sq_lock); }
static void sq_wait_cond(void) { pthread_cond_wait(&g_sq_cond, &g_sq_lock); }
static void sq_broadcast_cond(void) { pthread_cond_broadcast(&g_sq_cond); }
#endif

static void sq_set_err(char* err_buf, size_t err_cap, const char* msg) {
    if (!err_buf || err_cap == 0) return;
    snprintf(err_buf, err_cap, "%s", msg ? msg : "SQLite3 error");
}

static void* sq_dlsym(void* lib, const char* name) {
#if defined(_WIN32)
    return (void*)GetProcAddress((HMODULE)lib, name);
#else
    return dlsym(lib, name);
#endif
}

static void sq_load_syms_impl(void) {
    const char* candidates[] = {
#if defined(__APPLE__)
        "/usr/lib/libsqlite3.dylib",
        "libsqlite3.dylib",
        "/opt/homebrew/opt/sqlite/lib/libsqlite3.dylib",
        "/usr/local/opt/sqlite/lib/libsqlite3.dylib",
#elif defined(_WIN32)
        "sqlite3.dll",
        "winsqlite3.dll",
#else
        "libsqlite3.so.0",
        "libsqlite3.so",
        "/usr/lib/x86_64-linux-gnu/libsqlite3.so.0",
        "/usr/lib/aarch64-linux-gnu/libsqlite3.so.0",
#endif
        NULL
    };
    for (size_t i = 0; candidates[i] != NULL; i++) {
#if defined(_WIN32)
        void* lib = (void*)LoadLibraryA(candidates[i]);
#else
        void* lib = dlopen(candidates[i], RTLD_LAZY | RTLD_LOCAL);
#endif
        if (!lib) continue;

        syntra_sqlite_syms_t tmp;
        memset(&tmp, 0, sizeof(tmp));
        tmp.lib = lib;
        *(void**)(&tmp.open_v2) = sq_dlsym(lib, "sqlite3_open_v2");
        *(void**)(&tmp.close_v2) = sq_dlsym(lib, "sqlite3_close_v2");
        *(void**)(&tmp.busy_timeout) = sq_dlsym(lib, "sqlite3_busy_timeout");
        *(void**)(&tmp.exec) = sq_dlsym(lib, "sqlite3_exec");
        *(void**)(&tmp.free_fn) = sq_dlsym(lib, "sqlite3_free");
        *(void**)(&tmp.errmsg) = sq_dlsym(lib, "sqlite3_errmsg");
        *(void**)(&tmp.changes) = sq_dlsym(lib, "sqlite3_changes");
        *(void**)(&tmp.last_insert_rowid) = sq_dlsym(lib, "sqlite3_last_insert_rowid");
        *(void**)(&tmp.prepare_v2) = sq_dlsym(lib, "sqlite3_prepare_v2");
        *(void**)(&tmp.bind_int64) = sq_dlsym(lib, "sqlite3_bind_int64");
        *(void**)(&tmp.bind_double) = sq_dlsym(lib, "sqlite3_bind_double");
        *(void**)(&tmp.bind_text) = sq_dlsym(lib, "sqlite3_bind_text");
        *(void**)(&tmp.bind_blob) = sq_dlsym(lib, "sqlite3_bind_blob");
        *(void**)(&tmp.bind_null) = sq_dlsym(lib, "sqlite3_bind_null");
        *(void**)(&tmp.step) = sq_dlsym(lib, "sqlite3_step");
        *(void**)(&tmp.reset) = sq_dlsym(lib, "sqlite3_reset");
        *(void**)(&tmp.clear_bindings) = sq_dlsym(lib, "sqlite3_clear_bindings");
        *(void**)(&tmp.finalize) = sq_dlsym(lib, "sqlite3_finalize");
        *(void**)(&tmp.column_count) = sq_dlsym(lib, "sqlite3_column_count");
        *(void**)(&tmp.column_name) = sq_dlsym(lib, "sqlite3_column_name");
        *(void**)(&tmp.column_type) = sq_dlsym(lib, "sqlite3_column_type");
        *(void**)(&tmp.column_int64) = sq_dlsym(lib, "sqlite3_column_int64");
        *(void**)(&tmp.column_double) = sq_dlsym(lib, "sqlite3_column_double");
        *(void**)(&tmp.column_text) = sq_dlsym(lib, "sqlite3_column_text");
        *(void**)(&tmp.column_blob) = sq_dlsym(lib, "sqlite3_column_blob");
        *(void**)(&tmp.column_bytes) = sq_dlsym(lib, "sqlite3_column_bytes");

        if (tmp.open_v2 && tmp.close_v2 && tmp.exec && tmp.free_fn && tmp.errmsg
            && tmp.prepare_v2 && tmp.bind_int64 && tmp.bind_double && tmp.bind_text
            && tmp.bind_null && tmp.step && tmp.reset && tmp.finalize
            && tmp.column_count && tmp.column_name && tmp.column_type
            && tmp.column_int64 && tmp.column_double && tmp.column_text) {
            int (*init_fn)(void) = NULL;
            *(void**)(&init_fn) = sq_dlsym(lib, "sqlite3_initialize");
            if (init_fn) (void)init_fn();
            g_sq = tmp;
#if defined(_MSC_VER)
            InterlockedExchange((volatile LONG*)&g_sq.ready, 1);
#else
            __atomic_store_n(&g_sq.ready, 1, __ATOMIC_RELEASE);
#endif
            return;
        }
#if defined(_WIN32)
        FreeLibrary((HMODULE)lib);
#else
        dlclose(lib);
#endif
    }
}

#if defined(_WIN32)
static BOOL CALLBACK sq_init_cb(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once; (void)param; (void)ctx;
    sq_load_syms_impl();
    return TRUE;
}
#endif

static int sq_ensure_ready(char* err_buf, size_t err_cap) {
#if defined(_WIN32)
    InitOnceExecuteOnce(&g_sq_once, sq_init_cb, NULL, NULL);
#else
    pthread_once(&g_sq_once, sq_load_syms_impl);
#endif
#if defined(_MSC_VER)
    int rdy = (int)InterlockedCompareExchange((volatile LONG*)&g_sq.ready, 0, 0);
#else
    int rdy = __atomic_load_n(&g_sq.ready, __ATOMIC_ACQUIRE);
#endif
    if (!rdy) {
        sq_set_err(err_buf, err_cap, "SQLite3 shared library (libsqlite3) not found on host");
        return 0;
    }
    return 1;
}

typedef struct {
    int64_t handle;
    void* db;
    int in_use;
    int closing;
} sq_conn_slot_t;

typedef struct {
    int64_t handle;
    int64_t conn_handle;
    void* stmt;
    void* db;
    int in_use;
    int closing;
} sq_stmt_slot_t;

static sq_conn_slot_t* g_conns = NULL;
static size_t g_conns_cap = 0;
static sq_stmt_slot_t* g_stmts = NULL;
static size_t g_stmts_cap = 0;
static int64_t g_next_handle = 1;

static int sq_pin_conn(int64_t conn_h, size_t* out_idx, void** out_db) {
    if (conn_h <= 0) return 0;
    sq_lock();
    for (size_t i = 0; i < g_conns_cap; i++) {
        if (g_conns[i].handle == conn_h) {
            if (g_conns[i].closing || !g_conns[i].db) {
                sq_unlock();
                return 0;
            }
            g_conns[i].in_use++;
            if (out_idx) *out_idx = i;
            if (out_db) *out_db = g_conns[i].db;
            sq_unlock();
            return 1;
        }
    }
    sq_unlock();
    return 0;
}

static void sq_unpin_conn(size_t idx) {
    sq_lock();
    if (idx < g_conns_cap && g_conns[idx].in_use > 0) {
        g_conns[idx].in_use--;
        if (g_conns[idx].in_use == 0) {
            sq_broadcast_cond();
        }
    }
    sq_unlock();
}

// Acquires exclusive ownership of statement slot `stmt_h` (serializing concurrent
// step/reset/bind/column_* operations on the same sqlite3_stmt* to prevent UAF).
static int sq_pin_stmt(int64_t stmt_h, size_t* out_idx, void** out_stmt, void** out_db) {
    if (stmt_h <= 0) return 0;
    sq_lock();
    for (;;) {
        int found = 0;
        for (size_t i = 0; i < g_stmts_cap; i++) {
            if (g_stmts[i].handle == stmt_h) {
                found = 1;
                if (g_stmts[i].closing || !g_stmts[i].stmt) {
                    sq_unlock();
                    return 0;
                }
                if (g_stmts[i].in_use > 0) {
                    sq_wait_cond();
                    break;
                }
                g_stmts[i].in_use = 1;
                if (out_idx) *out_idx = i;
                if (out_stmt) *out_stmt = g_stmts[i].stmt;
                if (out_db) *out_db = g_stmts[i].db;
                sq_unlock();
                return 1;
            }
        }
        if (!found) {
            sq_unlock();
            return 0;
        }
    }
}

static void sq_unpin_stmt(size_t idx) {
    sq_lock();
    if (idx < g_stmts_cap && g_stmts[idx].in_use > 0) {
        g_stmts[idx].in_use--;
        if (g_stmts[idx].in_use == 0) {
            sq_broadcast_cond();
        }
    }
    sq_unlock();
}

static int sq_ensure_conn_slot_locked(size_t* out_idx) {
    for (size_t i = 0; i < g_conns_cap; i++) {
        if (g_conns[i].handle == 0 && g_conns[i].in_use == 0) {
            *out_idx = i;
            return 1;
        }
    }
    size_t new_cap = g_conns_cap ? (g_conns_cap * 2u) : 256u;
    if (new_cap > SYNTRA_DB_MAX_CONNS_CAP) new_cap = SYNTRA_DB_MAX_CONNS_CAP;
    if (new_cap <= g_conns_cap) return 0;
    sq_conn_slot_t* grown = (sq_conn_slot_t*)realloc(g_conns, new_cap * sizeof(sq_conn_slot_t));
    if (!grown) return 0;
    memset(grown + g_conns_cap, 0, (new_cap - g_conns_cap) * sizeof(sq_conn_slot_t));
    *out_idx = g_conns_cap;
    g_conns = grown;
    g_conns_cap = new_cap;
    return 1;
}

static int sq_ensure_stmt_slot_locked(size_t* out_idx) {
    for (size_t i = 0; i < g_stmts_cap; i++) {
        if (g_stmts[i].handle == 0 && g_stmts[i].in_use == 0) {
            *out_idx = i;
            return 1;
        }
    }
    size_t new_cap = g_stmts_cap ? (g_stmts_cap * 2u) : 1024u;
    if (new_cap > SYNTRA_DB_MAX_STMTS_CAP) new_cap = SYNTRA_DB_MAX_STMTS_CAP;
    if (new_cap <= g_stmts_cap) return 0;
    sq_stmt_slot_t* grown = (sq_stmt_slot_t*)realloc(g_stmts, new_cap * sizeof(sq_stmt_slot_t));
    if (!grown) return 0;
    memset(grown + g_stmts_cap, 0, (new_cap - g_stmts_cap) * sizeof(sq_stmt_slot_t));
    *out_idx = g_stmts_cap;
    g_stmts = grown;
    g_stmts_cap = new_cap;
    return 1;
}

void syntra_db_sqlite_free_buf(void* p) {
    free(p);
}

int64_t syntra_db_sqlite_open_raw(const char* path, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return -1;
    if (!path || path[0] == '\0') {
        sq_set_err(err_buf, err_cap, "SQLite database path must not be empty");
        return -1;
    }
    void* db = NULL;
    int flags = SYNTRA_SQLITE_OPEN_READWRITE | SYNTRA_SQLITE_OPEN_CREATE | SYNTRA_SQLITE_OPEN_FULLMUTEX;
    int rc = g_sq.open_v2(path, &db, flags, NULL);
    if (rc != SYNTRA_SQLITE_OK || !db) {
        const char* msg = db ? g_sq.errmsg(db) : "sqlite3_open_v2 failed";
        sq_set_err(err_buf, err_cap, msg);
        if (db) g_sq.close_v2(db);
        return -1;
    }
    if (g_sq.busy_timeout) {
        g_sq.busy_timeout(db, 5000);
    }
    (void)g_sq.exec(db, "PRAGMA foreign_keys = ON;", NULL, NULL, NULL);

    sq_lock();
    size_t idx = 0;
    int64_t h = -1;
    if (sq_ensure_conn_slot_locked(&idx)) {
        h = g_next_handle++;
        g_conns[idx].handle = h;
        g_conns[idx].db = db;
        g_conns[idx].in_use = 0;
        g_conns[idx].closing = 0;
    }
    sq_unlock();
    if (h < 0) {
        g_sq.close_v2(db);
        sq_set_err(err_buf, err_cap, "SQLite connection pool limit reached");
        return -1;
    }
    return h;
}

int syntra_db_sqlite_close_raw(int64_t conn_h, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (conn_h <= 0) {
        sq_set_err(err_buf, err_cap, "SQLite connection handle is invalid or already closed");
        return 0;
    }

    void* db = NULL;
    void** orphan_stmts = NULL;
    size_t orphan_n = 0;
    size_t orphan_cap = 0;

    sq_lock();
    size_t cidx = SIZE_MAX;
    for (size_t i = 0; i < g_conns_cap; i++) {
        if (g_conns[i].handle == conn_h) {
            if (g_conns[i].closing) {
                sq_unlock();
                sq_set_err(err_buf, err_cap, "SQLite connection handle is already closing");
                return 0;
            }
            cidx = i;
            g_conns[i].closing = 1;
            break;
        }
    }
    if (cidx == SIZE_MAX) {
        sq_unlock();
        sq_set_err(err_buf, err_cap, "SQLite connection handle is invalid or already closed");
        return 0;
    }

    // Mark all child statements closing so no new operations pin them.
    for (size_t i = 0; i < g_stmts_cap; i++) {
        if (g_stmts[i].handle != 0 && g_stmts[i].conn_handle == conn_h) {
            g_stmts[i].closing = 1;
        }
    }

    // Wait for all in-flight operations on this connection and its statements to finish.
    for (;;) {
        int busy = (g_conns[cidx].in_use > 0);
        if (!busy) {
            for (size_t i = 0; i < g_stmts_cap; i++) {
                if (g_stmts[i].handle != 0 && g_stmts[i].conn_handle == conn_h && g_stmts[i].in_use > 0) {
                    busy = 1;
                    break;
                }
            }
        }
        if (!busy) break;
        sq_wait_cond();
        // Re-locate cidx in case g_conns was reallocated while unlocked.
        cidx = SIZE_MAX;
        for (size_t i = 0; i < g_conns_cap; i++) {
            if (g_conns[i].handle == conn_h) {
                cidx = i;
                break;
            }
        }
        if (cidx == SIZE_MAX) break;
    }

    if (cidx != SIZE_MAX) {
        db = g_conns[cidx].db;
        g_conns[cidx].handle = 0;
        g_conns[cidx].db = NULL;
        g_conns[cidx].closing = 0;
    }
    sq_unlock();

    if (!db) {
        free(orphan_stmts);
        sq_set_err(err_buf, err_cap, "SQLite connection handle is invalid or already closed");
        return 0;
    }

    // Drain and finalize every child statement owned by this connection without
    // relying on fallible realloc() (zero leaked handles even under OOM).
    for (;;) {
        void* next_stmt = NULL;
        sq_lock();
        for (size_t i = 0; i < g_stmts_cap; i++) {
            if (g_stmts[i].handle != 0 && g_stmts[i].conn_handle == conn_h) {
                next_stmt = g_stmts[i].stmt;
                g_stmts[i].handle = 0;
                g_stmts[i].conn_handle = 0;
                g_stmts[i].stmt = NULL;
                g_stmts[i].db = NULL;
                g_stmts[i].closing = 0;
                break;
            }
        }
        sq_unlock();
        if (!next_stmt) break;
        (void)g_sq.finalize(next_stmt);
    }
    (void)orphan_n;
    (void)orphan_cap;
    free(orphan_stmts);
    int rc = g_sq.close_v2(db);
    if (rc != SYNTRA_SQLITE_OK) {
        const char* detail = g_sq.errmsg ? g_sq.errmsg(db) : NULL;
        sq_set_err(err_buf, err_cap, (detail && detail[0]) ? detail : "sqlite3_close_v2 returned error");
        return 0;
    }
    return 1;
}

int syntra_db_sqlite_exec_raw(int64_t conn_h, const char* sql, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (!sql) {
        sq_set_err(err_buf, err_cap, "SQLite SQL string must not be null");
        return 0;
    }
    size_t cidx = 0;
    void* db = NULL;
    if (!sq_pin_conn(conn_h, &cidx, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite connection handle is invalid or closed");
        return 0;
    }
    char* errmsg = NULL;
    int rc = g_sq.exec(db, sql, NULL, NULL, &errmsg);
    if (rc != SYNTRA_SQLITE_OK) {
        sq_set_err(err_buf, err_cap, errmsg ? errmsg : g_sq.errmsg(db));
        if (errmsg) g_sq.free_fn(errmsg);
        sq_unpin_conn(cidx);
        return 0;
    }
    if (errmsg) g_sq.free_fn(errmsg);
    sq_unpin_conn(cidx);
    return 1;
}

int64_t syntra_db_sqlite_changes_raw(int64_t conn_h, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return -1;
    size_t cidx = 0;
    void* db = NULL;
    if (!sq_pin_conn(conn_h, &cidx, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite connection handle is invalid or closed");
        return -1;
    }
    int64_t n = g_sq.changes ? (int64_t)g_sq.changes(db) : 0;
    sq_unpin_conn(cidx);
    return n;
}

int64_t syntra_db_sqlite_last_insert_rowid_ex_raw(
    int64_t conn_h,
    int* out_ok,
    char* err_buf,
    size_t err_cap
) {
    if (out_ok) *out_ok = 0;
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    size_t cidx = 0;
    void* db = NULL;
    if (!sq_pin_conn(conn_h, &cidx, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite connection handle is invalid or closed");
        return 0;
    }
    int64_t id = g_sq.last_insert_rowid ? g_sq.last_insert_rowid(db) : 0;
    sq_unpin_conn(cidx);
    if (out_ok) *out_ok = 1;
    return id;
}

int64_t syntra_db_sqlite_last_insert_rowid_raw(int64_t conn_h, char* err_buf, size_t err_cap) {
    int ok = 0;
    int64_t id = syntra_db_sqlite_last_insert_rowid_ex_raw(conn_h, &ok, err_buf, err_cap);
    return ok ? id : -1;
}

int64_t syntra_db_sqlite_prepare_raw(int64_t conn_h, const char* sql, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return -1;
    if (!sql) {
        sq_set_err(err_buf, err_cap, "SQLite SQL string must not be null");
        return -1;
    }
    size_t cidx = 0;
    void* db = NULL;
    if (!sq_pin_conn(conn_h, &cidx, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite connection handle is invalid or closed");
        return -1;
    }
    void* stmt = NULL;
    const char* tail = NULL;
    int rc = g_sq.prepare_v2(db, sql, -1, &stmt, &tail);
    if (rc != SYNTRA_SQLITE_OK || !stmt) {
        sq_set_err(err_buf, err_cap, g_sq.errmsg(db));
        if (stmt) (void)g_sq.finalize(stmt);
        sq_unpin_conn(cidx);
        return -1;
    }
    // Reject trailing non-whitespace SQL statements instead of silently dropping them.
    if (tail) {
        while (*tail == ' ' || *tail == '\t' || *tail == '\r' || *tail == '\n' || *tail == ';') {
            tail++;
        }
        if (*tail != '\0') {
            (void)g_sq.finalize(stmt);
            sq_unpin_conn(cidx);
            sq_set_err(err_buf, err_cap, "SQLite prepare accepts only a single SQL statement (use exec for scripts)");
            return -1;
        }
    }

    sq_lock();
    // Re-verify connection was not marked closing while preparing.
    int conn_alive = 0;
    for (size_t i = 0; i < g_conns_cap; i++) {
        if (g_conns[i].handle == conn_h && !g_conns[i].closing) {
            conn_alive = 1;
            break;
        }
    }
    int64_t sh = -1;
    size_t sidx = 0;
    if (conn_alive && sq_ensure_stmt_slot_locked(&sidx)) {
        sh = g_next_handle++;
        g_stmts[sidx].handle = sh;
        g_stmts[sidx].conn_handle = conn_h;
        g_stmts[sidx].stmt = stmt;
        g_stmts[sidx].db = db;
        g_stmts[sidx].in_use = 0;
        g_stmts[sidx].closing = 0;
    }
    sq_unlock();
    sq_unpin_conn(cidx);

    if (sh < 0) {
        (void)g_sq.finalize(stmt);
        sq_set_err(
            err_buf,
            err_cap,
            conn_alive ? "SQLite prepared statement limit reached"
                       : "SQLite connection was closed during prepare"
        );
        return -1;
    }
    return sh;
}

int syntra_db_sqlite_bind_int_raw(int64_t stmt_h, int64_t idx, int64_t val, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (idx < 1 || idx > INT_MAX) {
        sq_set_err(err_buf, err_cap, "SQLite bind index out of range");
        return 0;
    }
    size_t sidx = 0;
    void* stmt = NULL;
    void* db = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or finalized");
        return 0;
    }
    int rc = g_sq.bind_int64(stmt, (int)idx, val);
    if (rc != SYNTRA_SQLITE_OK) {
        sq_set_err(err_buf, err_cap, db ? g_sq.errmsg(db) : "sqlite3_bind_int64 failed");
        sq_unpin_stmt(sidx);
        return 0;
    }
    sq_unpin_stmt(sidx);
    return 1;
}

int syntra_db_sqlite_bind_float_raw(int64_t stmt_h, int64_t idx, double val, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (idx < 1 || idx > INT_MAX) {
        sq_set_err(err_buf, err_cap, "SQLite bind index out of range");
        return 0;
    }
    size_t sidx = 0;
    void* stmt = NULL;
    void* db = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or finalized");
        return 0;
    }
    int rc = g_sq.bind_double(stmt, (int)idx, val);
    if (rc != SYNTRA_SQLITE_OK) {
        sq_set_err(err_buf, err_cap, db ? g_sq.errmsg(db) : "sqlite3_bind_double failed");
        sq_unpin_stmt(sidx);
        return 0;
    }
    sq_unpin_stmt(sidx);
    return 1;
}

int syntra_db_sqlite_bind_text_raw(int64_t stmt_h, int64_t idx, const char* val, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (idx < 1 || idx > INT_MAX) {
        sq_set_err(err_buf, err_cap, "SQLite bind index out of range");
        return 0;
    }
    const char* text = val ? val : "";
    size_t len = strlen(text);
    if (len > (size_t)INT_MAX) {
        sq_set_err(err_buf, err_cap, "SQLite bindText exceeds maximum length");
        return 0;
    }
    size_t sidx = 0;
    void* stmt = NULL;
    void* db = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or finalized");
        return 0;
    }
    int rc = g_sq.bind_text(stmt, (int)idx, text, (int)len, SYNTRA_SQLITE_TRANSIENT);
    if (rc != SYNTRA_SQLITE_OK) {
        sq_set_err(err_buf, err_cap, db ? g_sq.errmsg(db) : "sqlite3_bind_text failed");
        sq_unpin_stmt(sidx);
        return 0;
    }
    sq_unpin_stmt(sidx);
    return 1;
}

int syntra_db_sqlite_bind_blob_raw(
    int64_t stmt_h,
    int64_t idx,
    const uint8_t* data,
    size_t len,
    char* err_buf,
    size_t err_cap
) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (!g_sq.bind_blob) {
        sq_set_err(err_buf, err_cap, "sqlite3_bind_blob unavailable");
        return 0;
    }
    if (idx < 1 || idx > INT_MAX || len > (size_t)INT_MAX) {
        sq_set_err(err_buf, err_cap, "SQLite bindBlob index or length out of range");
        return 0;
    }
    if (len > 0 && !data) {
        sq_set_err(err_buf, err_cap, "SQLite bindBlob requires non-null buffer for non-zero length");
        return 0;
    }
    size_t sidx = 0;
    void* stmt = NULL;
    void* db = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or finalized");
        return 0;
    }
    static const uint8_t empty_byte = 0;
    const void* ptr = (len > 0) ? (const void*)data : (const void*)&empty_byte;
    int rc = g_sq.bind_blob(stmt, (int)idx, ptr, (int)len, SYNTRA_SQLITE_TRANSIENT);
    if (rc != SYNTRA_SQLITE_OK) {
        sq_set_err(err_buf, err_cap, db ? g_sq.errmsg(db) : "sqlite3_bind_blob failed");
        sq_unpin_stmt(sidx);
        return 0;
    }
    sq_unpin_stmt(sidx);
    return 1;
}

int syntra_db_sqlite_bind_null_raw(int64_t stmt_h, int64_t idx, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (idx < 1 || idx > INT_MAX) {
        sq_set_err(err_buf, err_cap, "SQLite bind index out of range");
        return 0;
    }
    size_t sidx = 0;
    void* stmt = NULL;
    void* db = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or finalized");
        return 0;
    }
    int rc = g_sq.bind_null(stmt, (int)idx);
    if (rc != SYNTRA_SQLITE_OK) {
        sq_set_err(err_buf, err_cap, db ? g_sq.errmsg(db) : "sqlite3_bind_null failed");
        sq_unpin_stmt(sidx);
        return 0;
    }
    sq_unpin_stmt(sidx);
    return 1;
}

// Returns 1 = SQLITE_ROW, 0 = SQLITE_DONE, -1 = error
int64_t syntra_db_sqlite_step_raw(int64_t stmt_h, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return -1;
    size_t sidx = 0;
    void* stmt = NULL;
    void* db = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, &db)) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or finalized");
        return -1;
    }
    int rc = g_sq.step(stmt);
    if (rc == SYNTRA_SQLITE_ROW) {
        sq_unpin_stmt(sidx);
        return 1;
    }
    if (rc == SYNTRA_SQLITE_DONE) {
        sq_unpin_stmt(sidx);
        return 0;
    }
    sq_set_err(err_buf, err_cap, db ? g_sq.errmsg(db) : "sqlite3_step failed");
    sq_unpin_stmt(sidx);
    return -1;
}

int64_t syntra_db_sqlite_column_count_raw(int64_t stmt_h) {
    if (!sq_ensure_ready(NULL, 0)) return 0;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) return 0;
    int64_t c = (int64_t)g_sq.column_count(stmt);
    sq_unpin_stmt(sidx);
    return c;
}

// Safe owned-copy column name (copied while statement slot is pinned; caller frees via syntra_db_sqlite_free_buf).
char* syntra_db_sqlite_column_name_dup_raw(int64_t stmt_h, int64_t col) {
    if (!sq_ensure_ready(NULL, 0) || col < 0 || col > INT_MAX) return NULL;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) return NULL;
    const char* name = g_sq.column_name(stmt, (int)col);
    char* copy = NULL;
    if (name) {
        size_t len = strlen(name);
        copy = (char*)malloc(len + 1u);
        if (copy) memcpy(copy, name, len + 1u);
    }
    sq_unpin_stmt(sidx);
    return copy;
}

int64_t syntra_db_sqlite_column_type_raw(int64_t stmt_h, int64_t col) {
    if (!sq_ensure_ready(NULL, 0) || col < 0 || col > INT_MAX) return 5;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) return 5;
    int64_t t = (int64_t)g_sq.column_type(stmt, (int)col);
    sq_unpin_stmt(sidx);
    return t;
}

int64_t syntra_db_sqlite_column_int_raw(int64_t stmt_h, int64_t col) {
    if (!sq_ensure_ready(NULL, 0) || col < 0 || col > INT_MAX) return 0;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) return 0;
    int64_t v = g_sq.column_int64(stmt, (int)col);
    sq_unpin_stmt(sidx);
    return v;
}

double syntra_db_sqlite_column_float_raw(int64_t stmt_h, int64_t col) {
    if (!sq_ensure_ready(NULL, 0) || col < 0 || col > INT_MAX) return 0.0;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) return 0.0;
    double v = g_sq.column_double(stmt, (int)col);
    sq_unpin_stmt(sidx);
    return v;
}

// Safe owned-copy column text (copied while pinned; caller frees via syntra_db_sqlite_free_buf).
char* syntra_db_sqlite_column_text_dup_raw(int64_t stmt_h, int64_t col, size_t* out_len) {
    if (out_len) *out_len = 0;
    if (!sq_ensure_ready(NULL, 0) || col < 0 || col > INT_MAX) return NULL;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) return NULL;
    const unsigned char* txt = g_sq.column_text(stmt, (int)col);
    char* copy = NULL;
    if (txt) {
        int b = g_sq.column_bytes ? g_sq.column_bytes(stmt, (int)col) : (int)strlen((const char*)txt);
        size_t len = (b > 0) ? (size_t)b : 0u;
        copy = (char*)malloc(len + 1u);
        if (copy) {
            if (len > 0) memcpy(copy, txt, len);
            copy[len] = '\0';
            if (out_len) *out_len = len;
        }
    }
    sq_unpin_stmt(sidx);
    return copy;
}

uint8_t* syntra_db_sqlite_column_blob_dup_raw(int64_t stmt_h, int64_t col, size_t* out_len) {
    if (out_len) *out_len = 0;
    if (!sq_ensure_ready(NULL, 0) || !g_sq.column_blob || col < 0 || col > INT_MAX) return NULL;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) return NULL;
    const void* blob = g_sq.column_blob(stmt, (int)col);
    int b = g_sq.column_bytes ? g_sq.column_bytes(stmt, (int)col) : 0;
    uint8_t* copy = NULL;
    if (blob && b > 0) {
        copy = (uint8_t*)malloc((size_t)b);
        if (copy) {
            memcpy(copy, blob, (size_t)b);
            if (out_len) *out_len = (size_t)b;
        }
    }
    sq_unpin_stmt(sidx);
    return copy;
}

int syntra_db_sqlite_reset_raw(int64_t stmt_h, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    size_t sidx = 0;
    void* stmt = NULL;
    if (!sq_pin_stmt(stmt_h, &sidx, &stmt, NULL)) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or finalized");
        return 0;
    }
    // Per SQLite C API, sqlite3_reset() returns the prior sqlite3_step() error code even
    // when the reset itself succeeded. Always reset and clear bindings cleanly.
    (void)g_sq.reset(stmt);
    if (g_sq.clear_bindings) (void)g_sq.clear_bindings(stmt);
    sq_unpin_stmt(sidx);
    return 1;
}

int syntra_db_sqlite_finalize_raw(int64_t stmt_h, char* err_buf, size_t err_cap) {
    if (!sq_ensure_ready(err_buf, err_cap)) return 0;
    if (stmt_h <= 0) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or already finalized");
        return 0;
    }
    void* stmt = NULL;
    sq_lock();
    size_t sidx = SIZE_MAX;
    for (size_t i = 0; i < g_stmts_cap; i++) {
        if (g_stmts[i].handle == stmt_h) {
            if (g_stmts[i].closing) {
                sq_unlock();
                sq_set_err(err_buf, err_cap, "SQLite statement handle is already finalizing");
                return 0;
            }
            sidx = i;
            g_stmts[i].closing = 1;
            break;
        }
    }
    if (sidx == SIZE_MAX) {
        sq_unlock();
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or already finalized");
        return 0;
    }
    while (g_stmts[sidx].in_use > 0) {
        sq_wait_cond();
        sidx = SIZE_MAX;
        for (size_t i = 0; i < g_stmts_cap; i++) {
            if (g_stmts[i].handle == stmt_h) {
                sidx = i;
                break;
            }
        }
        if (sidx == SIZE_MAX) break;
    }
    if (sidx != SIZE_MAX) {
        stmt = g_stmts[sidx].stmt;
        g_stmts[sidx].handle = 0;
        g_stmts[sidx].conn_handle = 0;
        g_stmts[sidx].stmt = NULL;
        g_stmts[sidx].db = NULL;
        g_stmts[sidx].closing = 0;
    }
    sq_unlock();
    if (!stmt) {
        sq_set_err(err_buf, err_cap, "SQLite statement handle is invalid or already finalized");
        return 0;
    }
    (void)g_sq.finalize(stmt);
    return 1;
}
