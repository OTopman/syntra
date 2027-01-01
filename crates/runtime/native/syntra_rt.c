#ifdef _WIN32
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS 1
#endif
#ifndef _CRT_NONSTDC_NO_DEPRECATE
#define _CRT_NONSTDC_NO_DEPRECATE 1
#endif
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <ctype.h>
#include <math.h>
#ifndef _WIN32
#include <pthread.h>
#endif
#include <limits.h>
#include <time.h>
#include <errno.h>
#include <setjmp.h>
#include <locale.h>
#ifdef __APPLE__
#include <xlocale.h>
#endif

void syntra_set_error(const char* msg);
void syntra_set_typed_error(const char* class_name, const char* code, const char* msg);
void* syntra_get_error_obj(void);
char* syntra_get_error(void);
int64_t syntra_has_error(void);
void syntra_clear_error(void);
void syntra_class_register_parent(const char* child_name, const char* parent_name);
int64_t syntra_obj_is_instance(void* obj, const char* target_class);
void* syntra_error_new(const char* class_name, const char* message);
void* syntra_error_with_code(void* err_obj, const char* code);
void* syntra_error_with_cause(void* err_obj, void* cause_obj);
int64_t syntra_error_has_cause(void* err_obj);
char* syntra_error_to_string(void* err_obj);
void* syntra_error_wrap(const char* message, void* cause_obj);
char* syntra_stack_frame_to_string(void* frame_obj);
void syntra_throw_error(void* err_obj, const char* fn, const char* file, int64_t line, int64_t col);
void syntra_rethrow_error(void* err_obj);
void syntra_trace_push(const char* fn, const char* file, int64_t line, int64_t col);
void syntra_print_unhandled_error(void* err_obj);

#ifdef _WIN32
#include <io.h>
#include <fcntl.h>
#include <direct.h>
#include <sys/stat.h>
#include <signal.h>
#include <process.h>
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#define NOMINMAX
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <bcrypt.h>
#ifndef S_ISREG
#define S_ISREG(m) (((m) & _S_IFMT) == _S_IFREG)
#endif
#ifndef S_ISDIR
#define S_ISDIR(m) (((m) & _S_IFMT) == _S_IFDIR)
#endif
#ifndef strdup
#define strdup _strdup
#endif
#if defined(_MSC_VER) && !defined(__clang__)
#include <intrin.h>
#define __thread __declspec(thread)
#ifndef __builtin_expect
#define __builtin_expect(x, expected) (x)
#endif
#define __ATOMIC_RELAXED 0
#define __ATOMIC_CONSUME 1
#define __ATOMIC_ACQUIRE 2
#define __ATOMIC_RELEASE 3
#define __ATOMIC_ACQ_REL 4
#define __ATOMIC_SEQ_CST 5
static inline int64_t syntra_msvc_atomic_load_n(const volatile void* ptr, size_t sz) {
    if (sz == 4) {
        return (int64_t)_InterlockedOr((volatile long*)ptr, 0);
    }
#if defined(_WIN64)
    return (int64_t)_InterlockedOr64((volatile long long*)ptr, 0);
#else
    return (int64_t)_InterlockedCompareExchange64((volatile long long*)ptr, 0, 0);
#endif
}
static inline void syntra_msvc_atomic_store_n(volatile void* ptr, int64_t val, size_t sz) {
    if (sz == 4) {
        (void)_InterlockedExchange((volatile long*)ptr, (long)val);
        return;
    }
#if defined(_WIN64)
    (void)_InterlockedExchange64((volatile long long*)ptr, (long long)val);
#else
    long long old_v = _InterlockedCompareExchange64((volatile long long*)ptr, 0, 0);
    for (;;) {
        long long prev = _InterlockedCompareExchange64((volatile long long*)ptr, (long long)val, old_v);
        if (prev == old_v) break;
        old_v = prev;
    }
#endif
}
static inline int64_t syntra_msvc_atomic_fetch_add(volatile void* ptr, int64_t delta, size_t sz) {
    if (sz == 4) {
        return (int64_t)_InterlockedExchangeAdd((volatile long*)ptr, (long)delta);
    }
#if defined(_WIN64)
    return (int64_t)_InterlockedExchangeAdd64((volatile long long*)ptr, (long long)delta);
#else
    long long old_v = _InterlockedCompareExchange64((volatile long long*)ptr, 0, 0);
    for (;;) {
        long long prev = _InterlockedCompareExchange64((volatile long long*)ptr, old_v + (long long)delta, old_v);
        if (prev == old_v) return (int64_t)old_v;
        old_v = prev;
    }
#endif
}
static inline int syntra_msvc_atomic_cas(volatile void* ptr, void* expected, int64_t desired, size_t sz) {
    if (sz == 4) {
        long exp32 = *(const long*)expected;
        long prev = _InterlockedCompareExchange((volatile long*)ptr, (long)desired, exp32);
        if (prev == exp32) return 1;
        *(long*)expected = prev;
        return 0;
    }
    long long exp64 = *(const long long*)expected;
    long long prev = _InterlockedCompareExchange64((volatile long long*)ptr, (long long)desired, exp64);
    if (prev == exp64) return 1;
    *(long long*)expected = prev;
    return 0;
}
#define __atomic_load_n(ptr, mo) ((void)(mo), syntra_msvc_atomic_load_n((ptr), sizeof(*(ptr))))
#define __atomic_store_n(ptr, val, mo) ((void)(mo), syntra_msvc_atomic_store_n((ptr), (int64_t)(val), sizeof(*(ptr))))
#define __atomic_fetch_add(ptr, val, mo) ((void)(mo), syntra_msvc_atomic_fetch_add((ptr), (int64_t)(val), sizeof(*(ptr))))
#define __atomic_fetch_sub(ptr, val, mo) ((void)(mo), syntra_msvc_atomic_fetch_add((ptr), -(int64_t)(val), sizeof(*(ptr))))
#define __atomic_add_fetch(ptr, val, mo) ((void)(mo), (syntra_msvc_atomic_fetch_add((ptr), (int64_t)(val), sizeof(*(ptr))) + (int64_t)(val)))
#define __atomic_sub_fetch(ptr, val, mo) ((void)(mo), (syntra_msvc_atomic_fetch_add((ptr), -(int64_t)(val), sizeof(*(ptr))) - (int64_t)(val)))
#define __atomic_compare_exchange_n(ptr, exp, des, weak, sm, fm) \
    ((void)(weak), (void)(sm), (void)(fm), syntra_msvc_atomic_cas((ptr), (exp), (int64_t)(des), sizeof(*(ptr))))
#define __atomic_thread_fence(mo) ((void)(mo), MemoryBarrier())
#endif /* _MSC_VER && !__clang__ */

// Native Win32 pthread compatibility shim (zero dependency on libwinpthread / MinGW pthreads)
typedef SRWLOCK pthread_mutex_t;
#define PTHREAD_MUTEX_INITIALIZER SRWLOCK_INIT
static inline int pthread_mutex_init(pthread_mutex_t* m, const void* attr) {
    (void)attr;
    InitializeSRWLock(m);
    return 0;
}
static inline int pthread_mutex_destroy(pthread_mutex_t* m) { (void)m; return 0; }
static inline int pthread_mutex_lock(pthread_mutex_t* m) { AcquireSRWLockExclusive(m); return 0; }
static inline int pthread_mutex_trylock(pthread_mutex_t* m) { return TryAcquireSRWLockExclusive(m) ? 0 : EBUSY; }
static inline int pthread_mutex_unlock(pthread_mutex_t* m) { ReleaseSRWLockExclusive(m); return 0; }

typedef CONDITION_VARIABLE pthread_cond_t;
#define PTHREAD_COND_INITIALIZER CONDITION_VARIABLE_INIT
static inline int pthread_cond_init(pthread_cond_t* c, const void* attr) {
    (void)attr;
    InitializeConditionVariable(c);
    return 0;
}
static inline int pthread_cond_destroy(pthread_cond_t* c) { (void)c; return 0; }
static inline int pthread_cond_wait(pthread_cond_t* c, pthread_mutex_t* m) {
    return SleepConditionVariableSRW(c, m, INFINITE, 0) ? 0 : EINVAL;
}
static inline int pthread_cond_signal(pthread_cond_t* c) { WakeConditionVariable(c); return 0; }
static inline int pthread_cond_broadcast(pthread_cond_t* c) { WakeAllConditionVariable(c); return 0; }

typedef INIT_ONCE pthread_once_t;
#define PTHREAD_ONCE_INIT INIT_ONCE_STATIC_INIT
static BOOL CALLBACK syntra_win_pthread_once_cb(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once;
    (void)ctx;
    void (*fn)(void) = (void (*)(void))(uintptr_t)param;
    if (fn) fn();
    return TRUE;
}
static inline int pthread_once(pthread_once_t* once, void (*fn)(void)) {
    return InitOnceExecuteOnce(once, syntra_win_pthread_once_cb, (PVOID)(uintptr_t)fn, NULL) ? 0 : EINVAL;
}

typedef struct {
    HANDLE handle;
    DWORD tid;
} pthread_t;
typedef struct {
    size_t stack_size;
} pthread_attr_t;
static inline int pthread_attr_init(pthread_attr_t* a) { if (a) a->stack_size = 0; return 0; }
static inline int pthread_attr_setstacksize(pthread_attr_t* a, size_t sz) { if (a) a->stack_size = sz; return 0; }
static inline int pthread_attr_destroy(pthread_attr_t* a) { (void)a; return 0; }
static inline pthread_t pthread_self(void) {
    pthread_t t;
    t.handle = NULL;
    t.tid = GetCurrentThreadId();
    return t;
}
static inline int pthread_equal(pthread_t a, pthread_t b) { return a.tid == b.tid; }

typedef struct {
    void* (*fn)(void*);
    void* arg;
} syntra_win_thread_trampoline_t;
static unsigned __stdcall syntra_win_thread_trampoline(void* raw) {
    syntra_win_thread_trampoline_t* ctx = (syntra_win_thread_trampoline_t*)raw;
    void* (*fn)(void*) = ctx->fn;
    void* arg = ctx->arg;
    free(ctx);
    (void)fn(arg);
    return 0;
}
static inline int pthread_create(pthread_t* out, const pthread_attr_t* attr, void* (*fn)(void*), void* arg) {
    if (!out || !fn) return EINVAL;
    syntra_win_thread_trampoline_t* ctx = (syntra_win_thread_trampoline_t*)malloc(sizeof(*ctx));
    if (!ctx) return ENOMEM;
    ctx->fn = fn;
    ctx->arg = arg;
    unsigned stack_sz = (attr && attr->stack_size > 0 && attr->stack_size <= (size_t)UINT_MAX)
        ? (unsigned)attr->stack_size : 0u;
    unsigned tid = 0;
    uintptr_t h = _beginthreadex(NULL, stack_sz, syntra_win_thread_trampoline, ctx, 0, &tid);
    if (h == 0) {
        free(ctx);
        return EAGAIN;
    }
    out->handle = (HANDLE)h;
    out->tid = (DWORD)tid;
    return 0;
}
static inline int pthread_join(pthread_t t, void** retval) {
    (void)retval;
    if (!t.handle) return EINVAL;
    WaitForSingleObject(t.handle, INFINITE);
    CloseHandle(t.handle);
    return 0;
}
static inline int pthread_detach(pthread_t t) {
    if (t.handle) CloseHandle(t.handle);
    return 0;
}

#define syntra_access _access
#else
#include <spawn.h>
#include <unistd.h>
#include <sched.h>
#include <fcntl.h>
#include <errno.h>
#include <signal.h>
#include <dirent.h>
#include <sys/stat.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#include <netdb.h>
#include <poll.h>
#ifdef __linux__
#include <sys/random.h>
#include <sys/epoll.h>
#include <ucontext.h>
#include <semaphore.h>
#endif
#ifdef __APPLE__
#include <sys/event.h>
#include <pthread/qos.h>
#include <mach/mach.h>
#include <mach/thread_act.h>
#include <mach/mach_time.h>
#include <CommonCrypto/CommonDigest.h>
#if !defined(SYNTRA_FORCE_SHA256_FALLBACK)
#define SYNTRA_HAS_CC_SHA256 1
#endif
#endif
#define syntra_access access
#endif
#if defined(__SSSE3__)
#include <tmmintrin.h>
#endif

void syntra_print_str(const char* s) {
    if (s) {
        fputs(s, stdout);
        fflush(stdout);
    }
}

void syntra_println_str(const char* s) {
    if (s) {
        puts(s);
    } else {
        putchar('\n');
    }
    fflush(stdout);
}

void syntra_println_int(int64_t v) {
    printf("%lld\n", (long long)v);
    fflush(stdout);
}

#define SYNTRA_STR_MAGIC 0x53595354 // "SYST"
#define SYNTRA_STR_MAGIC_POOLED 0x5359504F // "SYPO"
#define SYNTRA_STR_FLAG_ASCII 0x01u
#define SYNTRA_STR_FLAG_MARKED 0x02u

typedef struct syntra_str_hdr {
    uint32_t magic;
    uint32_t cap;
    uint32_t len;
    uint32_t flags;
    struct syntra_str_hdr* registry_next;
} syntra_str_hdr_t;

#define SYNTRA_STR_POOL_CAP 16
#define SYNTRA_STRING_REGISTRY_BUCKETS 2048
static __thread syntra_str_hdr_t* tl_str_pool[SYNTRA_STR_POOL_CAP];
static __thread int tl_str_pool_count = 0;
static __thread syntra_str_hdr_t* tl_last_str_hdr = NULL;
static __thread uint64_t tl_last_str_epoch = 0;
static syntra_str_hdr_t* g_syntra_string_registry_init[SYNTRA_STRING_REGISTRY_BUCKETS];
static syntra_str_hdr_t** g_syntra_string_registry_table = g_syntra_string_registry_init;
static size_t g_syntra_string_registry_cap = SYNTRA_STRING_REGISTRY_BUCKETS;
static size_t g_gc_str_hdr_count = 0;
static size_t g_gc_owned_str_count = 0;
static uintptr_t g_gc_str_min_addr = UINTPTR_MAX;
static uintptr_t g_gc_str_max_addr = 0;
static uintptr_t g_gc_owned_min_addr = UINTPTR_MAX;
static uintptr_t g_gc_owned_max_addr = 0;
static uintptr_t g_gc_map_min_addr = UINTPTR_MAX;
static uintptr_t g_gc_map_max_addr = 0;
static pthread_mutex_t g_syntra_string_registry_lock = PTHREAD_MUTEX_INITIALIZER;
static size_t g_gc_string_bytes = 0;
static size_t g_gc_live_string_count = 0;
static uint64_t g_gc_str_sweep_epoch = 1;
static size_t g_gc_map_bytes = 0;
static size_t g_gc_live_map_count = 0;
static uint64_t g_gc_map_sweep_epoch = 1;
static char s_ascii_table[256][2];

typedef struct syntra_owned_string_node {
    char* value;
    size_t byte_size;
    uint8_t marked;
    struct syntra_owned_string_node* next;
} syntra_owned_string_node_t;

#define SYNTRA_OWNED_STRING_BUCKETS SYNTRA_STRING_REGISTRY_BUCKETS
static syntra_owned_string_node_t* g_syntra_owned_strings[SYNTRA_OWNED_STRING_BUCKETS];

typedef struct {
    uintptr_t value;
    size_t length;
    uint64_t generation;
    uint64_t cached_generation;
} syntra_string_length_cache_t;

static syntra_string_length_cache_t g_syntra_string_length_cache[SYNTRA_STRING_REGISTRY_BUCKETS];

static int g_syntra_multithreaded = 0;
static __thread int tl_known_main_thread = 0;

static void syntra_gc_register_current_thread(void);
static int syntra_check_foreign_thread_slow(void);

static inline void syntra_mark_multithreaded(void) {
    syntra_gc_register_current_thread();
    __atomic_store_n(&g_syntra_multithreaded, 1, __ATOMIC_RELEASE);
}

static inline int syntra_is_multithreaded(void) {
    if (__builtin_expect(__atomic_load_n(&g_syntra_multithreaded, __ATOMIC_ACQUIRE), 0)) {
        return 1;
    }
    if (__builtin_expect(!tl_known_main_thread, 0)) {
        return syntra_check_foreign_thread_slow();
    }
    return 0;
}

static void syntra_gc_rt_lock_enter(void);
static void syntra_gc_rt_lock_exit(void);
static void syntra_gc_maybe_collect_for_pressure(void);

#define SYNTRA_LOCK_IF_MT(mtx) do { if (syntra_is_multithreaded()) { syntra_gc_rt_lock_enter(); pthread_mutex_lock(mtx); } } while (0)
#define SYNTRA_UNLOCK_IF_MT(mtx) do { if (syntra_is_multithreaded()) { pthread_mutex_unlock(mtx); syntra_gc_rt_lock_exit(); } } while (0)

static inline void syntra_bump_str_epoch(void) {
    if (syntra_is_multithreaded()) {
        __atomic_add_fetch(&g_gc_str_sweep_epoch, 1, __ATOMIC_RELEASE);
    } else {
        g_gc_str_sweep_epoch++;
    }
}

static inline void syntra_bump_map_epoch(void) {
    if (syntra_is_multithreaded()) {
        __atomic_add_fetch(&g_gc_map_sweep_epoch, 1, __ATOMIC_RELEASE);
    } else {
        g_gc_map_sweep_epoch++;
    }
}

static inline void syntra_tl_last_str_set(syntra_str_hdr_t* hdr) {
    tl_last_str_hdr = hdr;
    tl_last_str_epoch = syntra_is_multithreaded()
        ? __atomic_load_n(&g_gc_str_sweep_epoch, __ATOMIC_ACQUIRE)
        : g_gc_str_sweep_epoch;
}

static inline syntra_str_hdr_t* syntra_tl_last_str_get(const char* s) {
    syntra_str_hdr_t* h = tl_last_str_hdr;
    if (!h) return NULL;
    uint64_t epoch = syntra_is_multithreaded()
        ? __atomic_load_n(&g_gc_str_sweep_epoch, __ATOMIC_ACQUIRE)
        : g_gc_str_sweep_epoch;
    if (__builtin_expect(tl_last_str_epoch != epoch, 0)) {
        tl_last_str_hdr = NULL;
        return NULL;
    }
    if ((const char*)(h + 1) == s && h->magic == SYNTRA_STR_MAGIC) {
        return h;
    }
    return NULL;
}

static inline void syntra_gc_add_string_bytes(size_t bytes) {
    if (syntra_is_multithreaded()) {
        __atomic_add_fetch(&g_gc_string_bytes, bytes, __ATOMIC_RELAXED);
        __atomic_add_fetch(&g_gc_live_string_count, 1, __ATOMIC_RELAXED);
    } else {
        g_gc_string_bytes += bytes;
        g_gc_live_string_count++;
    }
}

static inline void syntra_gc_sub_string_bytes(size_t bytes) {
    if (syntra_is_multithreaded()) {
        size_t cur = __atomic_load_n(&g_gc_string_bytes, __ATOMIC_RELAXED);
        while (cur > 0) {
            size_t next = (cur >= bytes) ? (cur - bytes) : 0;
            if (__atomic_compare_exchange_n(&g_gc_string_bytes, &cur, next, 1, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
                break;
            }
        }
        size_t cnt = __atomic_load_n(&g_gc_live_string_count, __ATOMIC_RELAXED);
        while (cnt > 0) {
            if (__atomic_compare_exchange_n(&g_gc_live_string_count, &cnt, cnt - 1, 1, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
                break;
            }
        }
    } else {
        g_gc_string_bytes = (g_gc_string_bytes >= bytes) ? (g_gc_string_bytes - bytes) : 0;
        if (g_gc_live_string_count > 0) g_gc_live_string_count--;
    }
}

static inline void syntra_gc_add_map_bytes(size_t bytes, size_t count_delta) {
    if (syntra_is_multithreaded()) {
        __atomic_add_fetch(&g_gc_map_bytes, bytes, __ATOMIC_RELAXED);
        if (count_delta) __atomic_add_fetch(&g_gc_live_map_count, count_delta, __ATOMIC_RELAXED);
    } else {
        g_gc_map_bytes += bytes;
        g_gc_live_map_count += count_delta;
    }
}

static inline void syntra_gc_sub_map_bytes(size_t bytes, size_t count_delta) {
    if (syntra_is_multithreaded()) {
        size_t cur = __atomic_load_n(&g_gc_map_bytes, __ATOMIC_RELAXED);
        while (cur > 0) {
            size_t next = (cur >= bytes) ? (cur - bytes) : 0;
            if (__atomic_compare_exchange_n(&g_gc_map_bytes, &cur, next, 1, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
                break;
            }
        }
        if (count_delta) {
            size_t cnt = __atomic_load_n(&g_gc_live_map_count, __ATOMIC_RELAXED);
            while (cnt > 0) {
                size_t next = (cnt >= count_delta) ? (cnt - count_delta) : 0;
                if (__atomic_compare_exchange_n(&g_gc_live_map_count, &cnt, next, 1, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
                    break;
                }
            }
        }
    } else {
        g_gc_map_bytes = (g_gc_map_bytes >= bytes) ? (g_gc_map_bytes - bytes) : 0;
        g_gc_live_map_count = (g_gc_live_map_count >= count_delta) ? (g_gc_live_map_count - count_delta) : 0;
    }
}

static uint64_t g_syntra_str_mutation_epoch = 1;

static inline uint64_t syntra_str_mutation_epoch_load(void) {
    if (syntra_is_multithreaded()) {
        return __atomic_load_n(&g_syntra_str_mutation_epoch, __ATOMIC_ACQUIRE);
    }
    return g_syntra_str_mutation_epoch;
}

static inline void syntra_str_mutation_epoch_bump(void) {
    if (syntra_is_multithreaded()) {
        __atomic_add_fetch(&g_syntra_str_mutation_epoch, 1, __ATOMIC_RELEASE);
    } else {
        g_syntra_str_mutation_epoch++;
    }
}

static inline size_t syntra_ptr_hash_mix(const void* value) {
    uintptr_t key = (uintptr_t)value >> 4;
    key ^= key >> 11;
    key ^= key >> 21;
    return (size_t)key;
}

static size_t syntra_string_registry_bucket(const char* value) {
    return syntra_ptr_hash_mix(value) & (SYNTRA_STRING_REGISTRY_BUCKETS - 1);
}

static inline size_t syntra_str_table_bucket(const char* value) {
    return syntra_ptr_hash_mix(value) & (g_syntra_string_registry_cap - 1);
}

static void syntra_string_registry_changed_bucket(size_t bucket) {
    syntra_str_mutation_epoch_bump();
    if (syntra_is_multithreaded()) {
        __atomic_add_fetch(
            &g_syntra_string_length_cache[bucket].generation,
            1,
            __ATOMIC_RELEASE
        );
    } else {
        g_syntra_string_length_cache[bucket].generation++;
    }
}

static void syntra_string_registry_changed(const char* value) {
    syntra_string_registry_changed_bucket(syntra_string_registry_bucket(value));
}

static syntra_str_hdr_t** syntra_string_registry_link_locked(const char* value) {
    syntra_str_hdr_t** link =
        &g_syntra_string_registry_table[syntra_str_table_bucket(value)];
    while (*link && (const char*)(*link + 1) != value) {
        link = &(*link)->registry_next;
    }
    return link;
}

static void syntra_string_registry_maybe_grow_locked(void) {
    if (__builtin_expect(g_gc_str_hdr_count <= g_syntra_string_registry_cap * 2, 1)) return;
    if (g_syntra_string_registry_cap >= (1u << 20)) return;
    size_t new_cap = g_syntra_string_registry_cap * 2;
    syntra_str_hdr_t** next_tbl = (syntra_str_hdr_t**)calloc(new_cap, sizeof(syntra_str_hdr_t*));
    if (!next_tbl) return;
    size_t mask = new_cap - 1;
    for (size_t b = 0; b < g_syntra_string_registry_cap; b++) {
        syntra_str_hdr_t* cur = g_syntra_string_registry_table[b];
        while (cur) {
            syntra_str_hdr_t* nxt = cur->registry_next;
            size_t nb = syntra_ptr_hash_mix((const char*)(cur + 1)) & mask;
            cur->registry_next = next_tbl[nb];
            next_tbl[nb] = cur;
            cur = nxt;
        }
    }
    if (g_syntra_string_registry_table != g_syntra_string_registry_init) {
        free(g_syntra_string_registry_table);
    }
    g_syntra_string_registry_table = next_tbl;
    g_syntra_string_registry_cap = new_cap;
}

static void syntra_string_registry_register(syntra_str_hdr_t* hdr) {
    hdr->flags &= ~SYNTRA_STR_FLAG_MARKED;
    const char* value = (const char*)(hdr + 1);
    size_t accounted = sizeof(syntra_str_hdr_t) + (size_t)hdr->cap;
    size_t mix = syntra_ptr_hash_mix(value);
    size_t cache_bucket = mix & (SYNTRA_STRING_REGISTRY_BUCKETS - 1);
    SYNTRA_LOCK_IF_MT(&g_syntra_string_registry_lock);
    uintptr_t addr = (uintptr_t)value;
    if (addr < g_gc_str_min_addr) g_gc_str_min_addr = addr;
    if (addr > g_gc_str_max_addr) g_gc_str_max_addr = addr;
    size_t next_cnt;
    if (__builtin_expect(syntra_is_multithreaded(), 0)) {
        next_cnt = __atomic_add_fetch(&g_gc_str_hdr_count, 1, __ATOMIC_RELAXED);
    } else {
        next_cnt = g_gc_str_hdr_count + 1;
        __atomic_store_n(&g_gc_str_hdr_count, next_cnt, __ATOMIC_RELAXED);
    }
    if (__builtin_expect(next_cnt > g_syntra_string_registry_cap * 2, 0)) {
        syntra_string_registry_maybe_grow_locked();
    }
    size_t tbl_bucket = mix & (g_syntra_string_registry_cap - 1);
    hdr->registry_next = g_syntra_string_registry_table[tbl_bucket];
    g_syntra_string_registry_table[tbl_bucket] = hdr;
    syntra_string_registry_changed_bucket(cache_bucket);
    syntra_string_length_cache_t* cache = &g_syntra_string_length_cache[cache_bucket];
    size_t packed = ((size_t)hdr->len << 1) | ((hdr->flags & SYNTRA_STR_FLAG_ASCII) ? (size_t)1 : (size_t)0);
    if (syntra_is_multithreaded()) {
        uint64_t generation = __atomic_load_n(&cache->generation, __ATOMIC_RELAXED);
        __atomic_store_n(&cache->length, packed, __ATOMIC_RELAXED);
        __atomic_store_n(&cache->value, addr, __ATOMIC_RELAXED);
        __atomic_store_n(&cache->cached_generation, generation, __ATOMIC_RELEASE);
    } else {
        cache->length = packed;
        cache->value = addr;
        cache->cached_generation = cache->generation;
    }
    SYNTRA_UNLOCK_IF_MT(&g_syntra_string_registry_lock);
    syntra_gc_add_string_bytes(accounted);
}

static syntra_str_hdr_t* syntra_string_registry_take(const char* value) {
    if (!value) return NULL;
    size_t mix = syntra_ptr_hash_mix(value);
    SYNTRA_LOCK_IF_MT(&g_syntra_string_registry_lock);
    syntra_str_hdr_t** link =
        &g_syntra_string_registry_table[mix & (g_syntra_string_registry_cap - 1)];
    while (*link && (const char*)(*link + 1) != value) {
        link = &(*link)->registry_next;
    }
    syntra_str_hdr_t* hdr = *link;
    if (hdr) {
        *link = hdr->registry_next;
        hdr->registry_next = NULL;
        if (__builtin_expect(syntra_is_multithreaded(), 0)) {
            if (__atomic_load_n(&g_gc_str_hdr_count, __ATOMIC_RELAXED) > 0) {
                __atomic_sub_fetch(&g_gc_str_hdr_count, 1, __ATOMIC_RELAXED);
            }
        } else if (g_gc_str_hdr_count > 0) {
            __atomic_store_n(&g_gc_str_hdr_count, g_gc_str_hdr_count - 1, __ATOMIC_RELAXED);
        }
        if (tl_last_str_hdr == hdr) tl_last_str_hdr = NULL;
        syntra_bump_str_epoch();
        syntra_string_registry_changed_bucket(mix & (SYNTRA_STRING_REGISTRY_BUCKETS - 1));
    }
    SYNTRA_UNLOCK_IF_MT(&g_syntra_string_registry_lock);
    if (hdr) {
        syntra_gc_sub_string_bytes(sizeof(syntra_str_hdr_t) + (size_t)hdr->cap);
    }
    return hdr;
}

static char* syntra_owned_string_register(char* value) {
    if (!value) return NULL;
    syntra_gc_maybe_collect_for_pressure();
    syntra_owned_string_node_t* node =
        (syntra_owned_string_node_t*)malloc(sizeof(syntra_owned_string_node_t));
    if (!node) {
        free(value);
        syntra_set_error("string ownership tracking allocation failed");
        return (char*)"";
    }
    size_t byte_size = sizeof(syntra_owned_string_node_t) + strlen(value) + 1;

    size_t bucket = syntra_string_registry_bucket(value);
    SYNTRA_LOCK_IF_MT(&g_syntra_string_registry_lock);
    for (syntra_owned_string_node_t* curr = g_syntra_owned_strings[bucket]; curr; curr = curr->next) {
        if (curr->value == value) {
            SYNTRA_UNLOCK_IF_MT(&g_syntra_string_registry_lock);
            free(node);
            return value;
        }
    }
    node->value = value;
    node->byte_size = byte_size;
    node->marked = 0;
    node->next = g_syntra_owned_strings[bucket];
    g_syntra_owned_strings[bucket] = node;
    if (__builtin_expect(syntra_is_multithreaded(), 0)) {
        __atomic_add_fetch(&g_gc_owned_str_count, 1, __ATOMIC_RELAXED);
    } else {
        __atomic_store_n(&g_gc_owned_str_count, g_gc_owned_str_count + 1, __ATOMIC_RELAXED);
    }
    uintptr_t oaddr = (uintptr_t)value;
    if (oaddr < g_gc_owned_min_addr) g_gc_owned_min_addr = oaddr;
    if (oaddr > g_gc_owned_max_addr) g_gc_owned_max_addr = oaddr;
    SYNTRA_UNLOCK_IF_MT(&g_syntra_string_registry_lock);
    syntra_gc_add_string_bytes(byte_size);
    return value;
}

static syntra_owned_string_node_t* syntra_owned_string_take(const void* value) {
    if (!value) return NULL;
    size_t bucket = syntra_string_registry_bucket((const char*)value);
    SYNTRA_LOCK_IF_MT(&g_syntra_string_registry_lock);
    syntra_owned_string_node_t** link = &g_syntra_owned_strings[bucket];
    while (*link && (*link)->value != value) link = &(*link)->next;
    syntra_owned_string_node_t* node = *link;
    if (node) {
        *link = node->next;
        node->next = NULL;
        if (__builtin_expect(syntra_is_multithreaded(), 0)) {
            if (__atomic_load_n(&g_gc_owned_str_count, __ATOMIC_RELAXED) > 0) {
                __atomic_sub_fetch(&g_gc_owned_str_count, 1, __ATOMIC_RELAXED);
            }
        } else if (g_gc_owned_str_count > 0) {
            __atomic_store_n(&g_gc_owned_str_count, g_gc_owned_str_count - 1, __ATOMIC_RELAXED);
        }
    }
    SYNTRA_UNLOCK_IF_MT(&g_syntra_string_registry_lock);
    if (node) {
        syntra_gc_sub_string_bytes(node->byte_size);
    }
    return node;
}

static int syntra_owned_string_release(void* value) {
    syntra_owned_string_node_t* node = syntra_owned_string_take(value);
    if (!node) return 0;
    syntra_string_registry_changed((const char*)value);
    free(node);
    free(value);
    return 1;
}

static int syntra_owned_string_forget(void* value) {
    syntra_owned_string_node_t* node = syntra_owned_string_take(value);
    if (!node) return 0;
    free(node);
    return 1;
}

static inline syntra_str_hdr_t* syntra_str_pool_pop(size_t needed) {
    int count = tl_str_pool_count;
    if (__builtin_expect(count == 0, 0)) return NULL;
    if (__builtin_expect(count == 1, 1)) {
        syntra_str_hdr_t* hdr = tl_str_pool[0];
        if (hdr->cap >= needed) {
            tl_str_pool_count = 0;
            return hdr;
        }
        return NULL;
    }
    int best_idx = -1;
    uint32_t best_cap = UINT32_MAX;
    for (int p = count - 1; p >= 0; --p) {
        uint32_t c = tl_str_pool[p]->cap;
        if (c >= needed && c < best_cap) {
            best_cap = c;
            best_idx = p;
        }
    }
    if (best_idx >= 0) {
        syntra_str_hdr_t* hdr = tl_str_pool[best_idx];
        tl_str_pool[best_idx] = tl_str_pool[--tl_str_pool_count];
        return hdr;
    }
    return NULL;
}

static inline int syntra_str_pool_push(syntra_str_hdr_t* hdr) {
    if (tl_str_pool_count < SYNTRA_STR_POOL_CAP && hdr->cap <= 8192) {
        hdr->magic = SYNTRA_STR_MAGIC_POOLED;
        tl_str_pool[tl_str_pool_count++] = hdr;
        return 1;
    }
    return 0;
}

// Immutable static lookup table for integers 0..1023 (zero heap allocation, zero GC pressure, thread-safe).
static char g_small_int_strs[1024][5];
static uint8_t g_small_int_lens[1024];
static pthread_once_t g_small_int_once = PTHREAD_ONCE_INIT;
static int g_small_int_ready = 0;

static void syntra_init_small_int_table(void) {
    for (int i = 0; i < 1024; i++) {
        int n = snprintf(g_small_int_strs[i], sizeof(g_small_int_strs[i]), "%d", i);
        g_small_int_lens[i] = (uint8_t)(n > 0 ? n : 1);
    }
    __atomic_store_n(&g_small_int_ready, 1, __ATOMIC_RELEASE);
}

static inline int syntra_is_small_int_str(const char* ptr) {
    uintptr_t address = (uintptr_t)ptr;
    uintptr_t int_start = (uintptr_t)g_small_int_strs;
    return address >= int_start && address - int_start < sizeof(g_small_int_strs);
}

static inline size_t syntra_small_int_str_len(const char* ptr) {
    uintptr_t off = (uintptr_t)ptr - (uintptr_t)g_small_int_strs;
    size_t idx = (size_t)(off / 5u);
    if (idx < 1024u && (off % 5u) == 0) {
        return (size_t)g_small_int_lens[idx];
    }
    return strlen(ptr);
}

static syntra_str_hdr_t* syntra_alloc_str_hdr_bytes(size_t min_cap) {
    syntra_gc_maybe_collect_for_pressure();
    size_t cap = (min_cap < 64u) ? 64u : min_cap;
    syntra_str_hdr_t* hdr = syntra_str_pool_pop(cap);
    if (!hdr) {
        hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + cap);
        if (!hdr) return NULL;
        hdr->cap = (uint32_t)cap;
    }
    hdr->magic = SYNTRA_STR_MAGIC;
    hdr->len = 0;
    hdr->flags = 0;
    hdr->registry_next = NULL;
    return hdr;
}

static inline int syntra_string_length_cache_try_hit_ex(
    const char* value,
    size_t* length,
    int* is_ascii
) {
    if (!value || !length) return 0;
    size_t bucket = syntra_string_registry_bucket(value);
    syntra_string_length_cache_t* cache = &g_syntra_string_length_cache[bucket];
    size_t packed = 0;
    if (syntra_is_multithreaded()) {
        uint64_t cached_generation =
            __atomic_load_n(&cache->cached_generation, __ATOMIC_ACQUIRE);
        uint64_t generation = __atomic_load_n(&cache->generation, __ATOMIC_ACQUIRE);
        if (cached_generation != generation) return 0;
        uintptr_t cached_value = __atomic_load_n(&cache->value, __ATOMIC_RELAXED);
        if (cached_value != (uintptr_t)value) return 0;
        packed = __atomic_load_n(&cache->length, __ATOMIC_RELAXED);
        uint64_t generation_after = __atomic_load_n(&cache->generation, __ATOMIC_ACQUIRE);
        if (generation_after != generation) return 0;
        *length = packed >> 1;
        if (is_ascii) *is_ascii = (int)(packed & 1u);
        return 1;
    }
    if (cache->cached_generation == cache->generation && cache->value == (uintptr_t)value) {
        packed = cache->length;
        *length = packed >> 1;
        if (is_ascii) *is_ascii = (int)(packed & 1u);
        return 1;
    }
    return 0;
}

static inline int syntra_string_length_cache_try_hit(const char* value, size_t* length) {
    return syntra_string_length_cache_try_hit_ex(value, length, NULL);
}

static inline int syntra_bytes_are_ascii(const char* data, size_t len) {
    const unsigned char* p = (const unsigned char*)data;
    size_t i = 0;
    while (i + 8 <= len) {
        uint64_t w;
        memcpy(&w, p + i, sizeof(w));
        if (__builtin_expect((w & UINT64_C(0x8080808080808080)) != 0, 0)) {
            return 0;
        }
        i += 8;
    }
    while (i < len) {
        if (__builtin_expect((p[i] & 0x80u) != 0, 0)) return 0;
        i++;
    }
    return 1;
}

static int syntra_utf8_probe_ascii(const char* s, size_t* out_byte_len);

static inline size_t syntra_fast_str_len(const char* s) {
    if (__builtin_expect(!s, 0)) return 0;
    if (__builtin_expect(s[0] == '\0', 0)) return 0;
    syntra_str_hdr_t* last = syntra_tl_last_str_get(s);
    if (last) {
        return (size_t)last->len;
    }
    if (s[1] == '\0') return 1;
    if (s[2] == '\0') return 2;
    if (s[3] == '\0') return 3;
    if (s[4] == '\0') return 4;
    if (syntra_is_small_int_str(s)) return syntra_small_int_str_len(s);
    size_t length = 0;
    if (syntra_string_length_cache_try_hit(s, &length)) return length;
    return strlen(s);
}

char* syntra_concat_str_new(const char* a, const char* b) {
    syntra_gc_maybe_collect_for_pressure();
    const char* sa = a ? a : "";
    const char* sb = b ? b : "";
    size_t la = syntra_fast_str_len(sa);
    size_t lb = syntra_fast_str_len(sb);
    if (lb >= UINT32_MAX || la > (size_t)UINT32_MAX - lb - 1) {
        syntra_set_error("string concatenation exceeds the supported string size");
        return (char*)"";
    }
    size_t needed = la + lb + 1;
    size_t init_cap = (needed <= 64) ? 128 : ((needed <= 256) ? 1024 : ((needed <= 2048) ? 2048 : (needed * 2)));
    if (init_cap < needed || init_cap > UINT32_MAX || init_cap > SIZE_MAX - sizeof(syntra_str_hdr_t)) {
        init_cap = needed;
    }

    syntra_str_hdr_t* hdr = syntra_str_pool_pop(needed);
    if (!hdr) {
        hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + init_cap);
        if (__builtin_expect(!hdr, 0)) return (char*)"";
        hdr->cap = (uint32_t)init_cap;
        hdr->flags = 0;
    }

    hdr->magic = SYNTRA_STR_MAGIC;
    hdr->len = (uint32_t)(la + lb);

    char* data = (char*)(hdr + 1);
    memmove(data, sa, la);
    memcpy(data + la, sb, lb + 1);
    hdr->flags = syntra_bytes_are_ascii(data, la + lb) ? SYNTRA_STR_FLAG_ASCII : 0;
    syntra_string_registry_register(hdr);
    return data;
}

static char* syntra_concat_str_parts(const char* const* parts, size_t count) {
    syntra_gc_maybe_collect_for_pressure();
    size_t lens[4];
    size_t total = 0;
    for (size_t i = 0; i < count; i++) {
        const char* s = parts[i] ? parts[i] : "";
        size_t len = syntra_fast_str_len(s);
        if (len >= UINT32_MAX || total > (size_t)UINT32_MAX - len - 1) {
            syntra_set_error("string concatenation exceeds the supported string size");
            return (char*)"";
        }
        lens[i] = len;
        total += len;
    }
    size_t needed = total + 1;
    size_t init_cap = (needed <= 64) ? 128 : ((needed <= 256) ? 1024 : ((needed <= 2048) ? 2048 : (needed * 2)));
    if (init_cap < needed || init_cap > UINT32_MAX || init_cap > SIZE_MAX - sizeof(syntra_str_hdr_t)) {
        init_cap = needed;
    }

    syntra_str_hdr_t* hdr = syntra_str_pool_pop(needed);
    if (!hdr) {
        hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + init_cap);
        if (__builtin_expect(!hdr, 0)) return (char*)"";
        hdr->cap = (uint32_t)init_cap;
        hdr->flags = 0;
    }

    hdr->magic = SYNTRA_STR_MAGIC;
    hdr->len = (uint32_t)total;

    char* data = (char*)(hdr + 1);
    size_t offset = 0;
    for (size_t i = 0; i < count; i++) {
        const char* s = parts[i] ? parts[i] : "";
        size_t len = lens[i];
        if (len > 0) {
            memcpy(data + offset, s, len);
            offset += len;
        }
    }
    data[offset] = '\0';
    hdr->flags = syntra_bytes_are_ascii(data, offset) ? SYNTRA_STR_FLAG_ASCII : 0;
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return data;
}

char* syntra_concat_str3(const char* a, const char* b, const char* c) {
    const char* parts[3] = {a, b, c};
    return syntra_concat_str_parts(parts, 3);
}

char* syntra_concat_str4(const char* a, const char* b, const char* c, const char* d) {
    const char* parts[4] = {a, b, c, d};
    return syntra_concat_str_parts(parts, 4);
}

#define SYNTRA_KNOWN_LEN_ASCII_FLAG ((int64_t)1 << 62)
#define SYNTRA_KNOWN_LEN_MASK (SYNTRA_KNOWN_LEN_ASCII_FLAG - 1)

char* syntra_concat_str_n(const char* const* parts, const int64_t* known_lens, int64_t count) {
    if (__builtin_expect(!parts || count <= 0, 0)) return (char*)"";
    syntra_gc_maybe_collect_for_pressure();
    size_t n = (size_t)count;
    size_t stack_lens[64];
    size_t* lens = stack_lens;
    if (__builtin_expect(n > 64, 0)) {
        if (n > SIZE_MAX / sizeof(size_t)) {
            syntra_set_error("string concatenation exceeds the supported string size");
            return (char*)"";
        }
        lens = (size_t*)malloc(n * sizeof(size_t));
        if (!lens) {
            syntra_set_error("string concatenation allocation failed");
            return (char*)"";
        }
    }

    size_t total = 0;
    int all_ascii_known = 1;
    for (size_t i = 0; i < n; i++) {
        const char* s = parts[i];
        size_t len = 0;
        if (known_lens && known_lens[i] >= 0) {
            int64_t raw = known_lens[i];
            len = (size_t)(raw & SYNTRA_KNOWN_LEN_MASK);
            if ((raw & SYNTRA_KNOWN_LEN_ASCII_FLAG) == 0) {
                all_ascii_known = 0;
            }
        } else if (s && s[0] != '\0') {
            syntra_str_hdr_t* last = syntra_tl_last_str_get(s);
            if (last) {
                len = (size_t)last->len;
                if ((last->flags & SYNTRA_STR_FLAG_ASCII) == 0) {
                    all_ascii_known = 0;
                }
            } else if (syntra_is_small_int_str(s)) {
                len = syntra_small_int_str_len(s);
            } else {
                int part_ascii = 0;
                if (syntra_string_length_cache_try_hit_ex(s, &len, &part_ascii)) {
                    if (!part_ascii) all_ascii_known = 0;
                } else {
                    len = strlen(s);
                    all_ascii_known = 0;
                }
            }
        }
        if (__builtin_expect(len >= UINT32_MAX || total > (size_t)UINT32_MAX - len - 1, 0)) {
            if (lens != stack_lens) free(lens);
            syntra_set_error("string concatenation exceeds the supported string size");
            return (char*)"";
        }
        lens[i] = len;
        total += len;
    }

    size_t needed = total + 1;
    size_t init_cap = (needed <= 64) ? 128 : ((needed <= 256) ? 1024 : ((needed <= 2048) ? 2048 : (needed * 2)));
    if (init_cap < needed || init_cap > UINT32_MAX || init_cap > SIZE_MAX - sizeof(syntra_str_hdr_t)) {
        init_cap = needed;
    }

    syntra_str_hdr_t* hdr = syntra_str_pool_pop(needed);
    if (!hdr) {
        hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + init_cap);
        if (__builtin_expect(!hdr, 0)) {
            if (lens != stack_lens) free(lens);
            syntra_set_error("string concatenation allocation failed");
            return (char*)"";
        }
        hdr->cap = (uint32_t)init_cap;
        hdr->flags = 0;
    }

    hdr->magic = SYNTRA_STR_MAGIC;
    hdr->len = (uint32_t)total;

    char* data = (char*)(hdr + 1);
    size_t offset = 0;
    for (size_t i = 0; i < n; i++) {
        size_t len = lens[i];
        if (len > 0 && parts[i]) {
            memcpy(data + offset, parts[i], len);
            offset += len;
        }
    }
    data[offset] = '\0';
    hdr->flags = (all_ascii_known || syntra_bytes_are_ascii(data, offset))
        ? SYNTRA_STR_FLAG_ASCII
        : 0;
    if (lens != stack_lens) free(lens);
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return data;
}

static char* syntra_concat_str_append_parts(const char* a, const char* const* tail, size_t count) {
    // Always allocate a fresh immutable string — never mutate or realloc 'a' in place,
    // which would corrupt aliased references, arrays, or map key caches.
    const char* all[4];
    all[0] = a;
    for (size_t i = 0; i < count; i++) all[i + 1] = tail[i];
    return syntra_concat_str_parts(all, count + 1);
}

char* syntra_concat_str_append3(const char* a, const char* b, const char* c) {
    const char* tail[2] = {b, c};
    return syntra_concat_str_append_parts(a, tail, 2);
}

char* syntra_concat_str_append4(const char* a, const char* b, const char* c, const char* d) {
    const char* tail[3] = {b, c, d};
    return syntra_concat_str_append_parts(a, tail, 3);
}

char* syntra_concat_str(const char* a, const char* b) {
    return syntra_concat_str_new(a, b);
}

static const char g_digits100[] =
    "0001020304050607080910111213141516171819"
    "2021222324252627282930313233343536373839"
    "4041424344454647484950515253545556575859"
    "6061626364656667686970717273747576777879"
    "8081828384858687888990919293949596979899";

char* syntra_int_to_str(int64_t v) {
    if (__builtin_expect(v >= 0 && v < 1024, 1)) {
        if (__builtin_expect(!__atomic_load_n(&g_small_int_ready, __ATOMIC_ACQUIRE), 0)) {
            pthread_once(&g_small_int_once, syntra_init_small_int_table);
        }
        return g_small_int_strs[v];
    }
    char temp[32];
    int idx = 0;
    if (v >= 0 && v < 1000000) {
        if (v < 10000) {
            const char* d1 = &g_digits100[(v / 100) * 2];
            const char* d2 = &g_digits100[(v % 100) * 2];
            temp[0] = d1[0]; temp[1] = d1[1];
            temp[2] = d2[0]; temp[3] = d2[1];
            idx = 4;
        } else if (v < 100000) {
            temp[0] = (char)('0' + (v / 10000));
            const char* d1 = &g_digits100[((v / 100) % 100) * 2];
            const char* d2 = &g_digits100[(v % 100) * 2];
            temp[1] = d1[0]; temp[2] = d1[1];
            temp[3] = d2[0]; temp[4] = d2[1];
            idx = 5;
        } else {
            const char* d0 = &g_digits100[(v / 10000) * 2];
            const char* d1 = &g_digits100[((v / 100) % 100) * 2];
            const char* d2 = &g_digits100[(v % 100) * 2];
            temp[0] = d0[0]; temp[1] = d0[1];
            temp[2] = d1[0]; temp[3] = d1[1];
            temp[4] = d2[0]; temp[5] = d2[1];
            idx = 6;
        }
    } else {
        char rev[32];
        int ridx = 0;
        uint64_t n = v < 0 ? (uint64_t)(-(v + 1)) + 1u : (uint64_t)v;
        while (n > 0) {
            rev[ridx++] = (char)('0' + (n % 10u));
            n /= 10u;
        }
        if (v < 0) rev[ridx++] = '-';
        for (int j = 0; j < ridx; j++) {
            temp[j] = rev[ridx - 1 - j];
        }
        idx = ridx;
    }
    syntra_str_hdr_t* hdr = syntra_alloc_str_hdr_bytes((size_t)idx + 1u);
    if (__builtin_expect(!hdr, 0)) {
        syntra_set_error("integer formatting allocation failed");
        return (char*)"";
    }
    char* data = (char*)(hdr + 1);
    memcpy(data, temp, (size_t)idx);
    data[idx] = '\0';
    hdr->len = (uint32_t)idx;
    hdr->flags = SYNTRA_STR_FLAG_ASCII;
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return data;
}

char* syntra_float_to_str(double x) {
    if (isnan(x)) return (char*)"NaN";
    if (isinf(x)) return signbit(x) ? (char*)"-inf" : (char*)"inf";
    if (x == 0.0) return signbit(x) ? (char*)"-0" : (char*)"0";

    int neg = signbit(x) ? 1 : 0;
    double ax = fabs(x);
    char sci[64];
    for (int prec = 15; prec <= 17; prec++) {
        snprintf(sci, sizeof(sci), "%.*e", prec - 1, ax);
        if (prec == 17 || strtod(sci, NULL) == ax) {
            break;
        }
    }

    char digits[24];
    int k = 0;
    char* e_pos = strchr(sci, 'e');
    if (!e_pos) e_pos = strchr(sci, 'E');
    if (!e_pos) {
        char* fallback = strdup(sci);
        return fallback ? syntra_owned_string_register(fallback) : (char*)"0";
    }
    for (char* p = sci; p < e_pos && k < 20; p++) {
        if (*p >= '0' && *p <= '9') {
            digits[k++] = *p;
        }
    }
    while (k > 1 && digits[k - 1] == '0') {
        k--;
    }
    int exp10 = (int)strtol(e_pos + 1, NULL, 10);

    size_t cap = (size_t)(k + (exp10 >= 0 ? exp10 : -exp10) + 8);
    char* out = (char*)malloc(cap);
    if (!out) {
        syntra_set_error("float formatting allocation failed");
        return (char*)"";
    }
    size_t pos = 0;
    if (neg) out[pos++] = '-';

    if (exp10 >= k - 1) {
        memcpy(out + pos, digits, (size_t)k);
        pos += (size_t)k;
        int zeros = exp10 - (k - 1);
        memset(out + pos, '0', (size_t)zeros);
        pos += (size_t)zeros;
    } else if (exp10 >= 0) {
        int int_digits = exp10 + 1;
        memcpy(out + pos, digits, (size_t)int_digits);
        pos += (size_t)int_digits;
        out[pos++] = '.';
        int frac_digits = k - int_digits;
        memcpy(out + pos, digits + int_digits, (size_t)frac_digits);
        pos += (size_t)frac_digits;
    } else {
        out[pos++] = '0';
        out[pos++] = '.';
        int leading_zeros = -exp10 - 1;
        memset(out + pos, '0', (size_t)leading_zeros);
        pos += (size_t)leading_zeros;
        memcpy(out + pos, digits, (size_t)k);
        pos += (size_t)k;
    }
    out[pos] = '\0';
    return syntra_owned_string_register(out);
}

char* syntra_bool_to_str(int64_t v) {
    return (char*)(v ? "true" : "false");
}

#if !defined(__SSSE3__)
static const char hex_pairs[] =
    "000102030405060708090a0b0c0d0e0f"
    "101112131415161718191a1b1c1d1e1f"
    "202122232425262728292a2b2c2d2e2f"
    "303132333435363738393a3b3c3d3e3f"
    "404142434445464748494a4b4c4d4e4f"
    "505152535455565758595a5b5c5d5e5f"
    "606162636465666768696a6b6c6d6e6f"
    "707172737475767778797a7b7c7d7e7f"
    "808182838485868788898a8b8c8d8e8f"
    "909192939495969798999a9b9c9d9e9f"
    "a0a1a2a3a4a5a6a7a8a9aaabacadaeaf"
    "b0b1b2b3b4b5b6b7b8b9babbbcbdbebf"
    "c0c1c2c3c4c5c6c7c8c9cacbcccdcecf"
    "d0d1d2d3d4d5d6d7d8d9dadbdcdddedf"
    "e0e1e2e3e4e5e6e7e8e9eaebecedeeef"
    "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff";
#endif

static uint32_t syntra_sha256_rotr(uint32_t value, unsigned int count) {
    return (value >> count) | (value << (32 - count));
}

static void syntra_sha256_compress(uint32_t state[8], const uint8_t block[64]) {
    static const uint32_t constants[64] = {
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    };
    uint32_t words[64];
    for (size_t i = 0; i < 16; i++) {
        words[i] = ((uint32_t)block[i * 4] << 24) |
            ((uint32_t)block[i * 4 + 1] << 16) |
            ((uint32_t)block[i * 4 + 2] << 8) |
            (uint32_t)block[i * 4 + 3];
    }
    for (size_t i = 16; i < 64; i++) {
        uint32_t s0 = syntra_sha256_rotr(words[i - 15], 7) ^
            syntra_sha256_rotr(words[i - 15], 18) ^ (words[i - 15] >> 3);
        uint32_t s1 = syntra_sha256_rotr(words[i - 2], 17) ^
            syntra_sha256_rotr(words[i - 2], 19) ^ (words[i - 2] >> 10);
        words[i] = words[i - 16] + s0 + words[i - 7] + s1;
    }

    uint32_t a = state[0], b = state[1], c = state[2], d = state[3];
    uint32_t e = state[4], f = state[5], g = state[6], h = state[7];
    for (size_t i = 0; i < 64; i++) {
        uint32_t sigma1 = syntra_sha256_rotr(e, 6) ^ syntra_sha256_rotr(e, 11) ^ syntra_sha256_rotr(e, 25);
        uint32_t choose = (e & f) ^ (~e & g);
        uint32_t temp1 = h + sigma1 + choose + constants[i] + words[i];
        uint32_t sigma0 = syntra_sha256_rotr(a, 2) ^ syntra_sha256_rotr(a, 13) ^ syntra_sha256_rotr(a, 22);
        uint32_t majority = (a & b) ^ (a & c) ^ (b & c);
        uint32_t temp2 = sigma0 + majority;
        h = g;
        g = f;
        f = e;
        e = d + temp1;
        d = c;
        c = b;
        b = a;
        a = temp1 + temp2;
    }
    state[0] += a; state[1] += b; state[2] += c; state[3] += d;
    state[4] += e; state[5] += f; state[6] += g; state[7] += h;
}

static int syntra_sha256_fallback(const uint8_t* input, size_t length, uint8_t digest[32]) {
    if ((uint64_t)length > UINT64_MAX / 8) return 0;
    uint32_t state[8] = {
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    };
    size_t offset = 0;
    while (length - offset >= 64) {
        syntra_sha256_compress(state, input + offset);
        offset += 64;
    }

    uint8_t final_block[64] = {0};
    size_t remainder = length - offset;
    if (remainder > 0) memcpy(final_block, input + offset, remainder);
    final_block[remainder] = 0x80;
    if (remainder >= 56) {
        syntra_sha256_compress(state, final_block);
        memset(final_block, 0, sizeof(final_block));
    }
    uint64_t bit_length = (uint64_t)length * 8;
    for (size_t i = 0; i < 8; i++) {
        final_block[63 - i] = (uint8_t)(bit_length >> (i * 8));
    }
    syntra_sha256_compress(state, final_block);
    for (size_t i = 0; i < 8; i++) {
        digest[i * 4] = (uint8_t)(state[i] >> 24);
        digest[i * 4 + 1] = (uint8_t)(state[i] >> 16);
        digest[i * 4 + 2] = (uint8_t)(state[i] >> 8);
        digest[i * 4 + 3] = (uint8_t)state[i];
    }
    return 1;
}

char* syntra_crypto_sha256(const char* input) {
    if (__builtin_expect(!input, 0)) input = "";
    unsigned char md[32];
    size_t in_len = syntra_fast_str_len(input);

#if defined(SYNTRA_HAS_CC_SHA256)
    if (in_len <= UINT32_MAX) {
        CC_SHA256(input, (CC_LONG)in_len, md);
    } else if (!syntra_sha256_fallback((const uint8_t*)input, in_len, md)) {
        syntra_set_error("SHA-256 input is too large");
        return (char*)"";
    }
#else
    if (!syntra_sha256_fallback((const uint8_t*)input, in_len, md)) {
        syntra_set_error("SHA-256 input is too large");
        return (char*)"";
    }
#endif
    syntra_str_hdr_t* hdr = syntra_alloc_str_hdr_bytes(65u);
    if (__builtin_expect(!hdr, 0)) {
        syntra_set_error("SHA-256 hex output allocation failed");
        return (char*)"";
    }
    char* hex = (char*)(hdr + 1);

#if defined(__SSSE3__)
    __m128i lut = _mm_setr_epi8('0','1','2','3','4','5','6','7','8','9','a','b','c','d','e','f');
    __m128i mask = _mm_set1_epi8(0x0f);

    for (int i = 0; i < 2; i++) {
        __m128i bytes = _mm_loadu_si128((const __m128i*)(md + i * 16));
        __m128i hi = _mm_and_si128(_mm_srli_epi16(bytes, 4), mask);
        __m128i lo = _mm_and_si128(bytes, mask);
        __m128i hex_hi = _mm_shuffle_epi8(lut, hi);
        __m128i hex_lo = _mm_shuffle_epi8(lut, lo);
        __m128i out0 = _mm_unpacklo_epi8(hex_hi, hex_lo);
        __m128i out1 = _mm_unpackhi_epi8(hex_hi, hex_lo);
        _mm_storeu_si128((__m128i*)(hex + i * 32), out0);
        _mm_storeu_si128((__m128i*)(hex + i * 32 + 16), out1);
    }
#else
    for (size_t i = 0; i < 32; i++) {
        size_t pair_idx = (size_t)md[i] * 2;
        hex[i * 2] = hex_pairs[pair_idx];
        hex[i * 2 + 1] = hex_pairs[pair_idx + 1];
    }
#endif
    hex[64] = '\0';
    hdr->len = 64u;
    hdr->flags = SYNTRA_STR_FLAG_ASCII;
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return hex;
}

// ─── Managed Heap & Garbage Collection Subsystem (Specification 02) ──────────

#define SYNTRA_GC_MAGIC 0x53594E54 // "SYNT"
#define SYNTRA_GC_FLAG_MARKED  0x01
#define SYNTRA_GC_FLAG_ARRAY   0x02
#define SYNTRA_GC_FLAG_SCANNED 0x04
#define SYNTRA_GC_FLAG_TASK    0x08
#define SYNTRA_GC_FLAG_CHANNEL 0x10
#define SYNTRA_GC_FLAG_ARENA   0x20
#define SYNTRA_GC_FLAG_MUTEX   0x40
#define SYNTRA_MAX_GC_ROOTS    8192

static void syntra_json_array_meta_free_for_ptr(const void* arr_ptr);
static void syntra_task_gc_finalize(void* task_ptr);
static void syntra_task_gc_scan_children_locked(void* task_ptr);
static void syntra_channel_gc_finalize(void* ch_ptr);
static void syntra_channel_gc_scan_children_locked(void* ch_ptr);
static void syntra_arena_gc_finalize(void* arena_ptr);
static void syntra_mutex_gc_finalize(void* mtx_ptr);

typedef struct syntra_gc_header {
    struct syntra_gc_header* next;
    struct syntra_gc_header* prev;
    struct syntra_gc_header* registry_next;
    size_t size;
    size_t external_size;
    uint32_t flags;
    uint32_t magic;
    uint32_t type_id;
    uint32_t reserved_pad;
    uint64_t reserved_pad2;
} syntra_gc_header_t;

struct syntra_map;
static int syntra_gc_try_mark_map_locked(uintptr_t ptr);
static int syntra_gc_scan_map_if_gray_locked(uintptr_t ptr);
static void syntra_gc_rescan_gray_maps_locked(void);
static struct syntra_map* syntra_gc_sweep_maps_locked(size_t* out_freed_bytes, size_t* out_freed_count);
static void syntra_map_sweep_release_deferred(struct syntra_map* dead_list);
static void syntra_gc_mark_active_tasks_locked(void);
static void syntra_gc_mark_active_channels_locked(void);
static void syntra_gc_mark_arenas_locked(void);
static void syntra_gc_map_registry_lock_if_mt(void);
static void syntra_gc_map_registry_unlock_if_mt(void);

#define SYNTRA_GC_REGISTRY_BUCKETS 2048
#define SYNTRA_GC_DEFAULT_THRESHOLD (2u * 1024u * 1024u)
static pthread_mutex_t g_gc_lock = PTHREAD_MUTEX_INITIALIZER;
static syntra_gc_header_t* g_gc_head = NULL;
static syntra_gc_header_t* g_gc_registry_init[SYNTRA_GC_REGISTRY_BUCKETS];
static syntra_gc_header_t** g_gc_registry_table = g_gc_registry_init;
static size_t g_gc_registry_cap = SYNTRA_GC_REGISTRY_BUCKETS;
static size_t g_gc_live_obj_count = 0;
static uintptr_t g_gc_obj_min_addr = UINTPTR_MAX;
static uintptr_t g_gc_obj_max_addr = 0;
static size_t g_gc_allocated_bytes = 0;
static size_t g_gc_peak_bytes = 0;
static size_t g_gc_total_allocations = 0;
static size_t g_gc_total_freed = 0;
static size_t g_gc_collection_count = 0;
static size_t g_gc_threshold = SYNTRA_GC_DEFAULT_THRESHOLD;
static size_t g_gc_min_threshold = SYNTRA_GC_DEFAULT_THRESHOLD;

static inline size_t syntra_gc_allocated_bytes_load(void) {
    return syntra_is_multithreaded()
        ? __atomic_load_n(&g_gc_allocated_bytes, __ATOMIC_RELAXED)
        : g_gc_allocated_bytes;
}

static inline size_t syntra_gc_allocated_bytes_add_locked(size_t delta) {
    if (syntra_is_multithreaded()) {
        return __atomic_add_fetch(&g_gc_allocated_bytes, delta, __ATOMIC_RELAXED);
    }
    g_gc_allocated_bytes += delta;
    return g_gc_allocated_bytes;
}

static inline void syntra_gc_allocated_bytes_sub_locked(size_t delta) {
    if (syntra_is_multithreaded()) {
        size_t cur = __atomic_load_n(&g_gc_allocated_bytes, __ATOMIC_RELAXED);
        size_t next = (cur >= delta) ? (cur - delta) : 0;
        __atomic_store_n(&g_gc_allocated_bytes, next, __ATOMIC_RELAXED);
    } else {
        g_gc_allocated_bytes = (g_gc_allocated_bytes >= delta)
            ? (g_gc_allocated_bytes - delta)
            : 0;
    }
}

static inline void syntra_gc_threshold_store_locked(size_t val) {
    if (syntra_is_multithreaded()) {
        __atomic_store_n(&g_gc_threshold, val, __ATOMIC_RELAXED);
    } else {
        g_gc_threshold = val;
    }
}
static void* g_stack_base = NULL;
static pthread_t g_main_thread;
static int g_main_thread_init = 0;

// Fallback shadow-root stack and active error for threads before syntra_gc_thread_t registration
static __thread void*** tl_fallback_roots = NULL;
static __thread size_t tl_fallback_root_count = 0;
static __thread size_t tl_fallback_root_cap = 0;
static __thread void* tl_fallback_active_error = NULL;

// ─── Multithreaded Stop-The-World (STW) Thread Registry & Coordination ────────

typedef enum {
    SYNTRA_THREAD_RUNNING = 0,
    SYNTRA_THREAD_SAFE = 1,
    SYNTRA_THREAD_PARKED = 2
} syntra_thread_state_t;

typedef struct syntra_gc_thread {
    struct syntra_gc_thread* next;
    struct syntra_gc_thread* prev;
    pthread_t pthread_id;
#if defined(__APPLE__)
    mach_port_t mach_thread;
#elif defined(__linux__)
    sem_t sig_resume_sem;
    sem_t sig_resume_done_sem;
    int sig_sems_init;
#elif defined(_WIN32)
    HANDLE win_handle;
#endif
    void* stack_top;
    volatile uintptr_t safe_stack_low;
    volatile int state;
    volatile int in_rt_lock;
    volatile int os_suspended;
    volatile int sig_deferred;
    volatile int dead;
    uintptr_t saved_regs_raw[16];
    size_t saved_reg_count;
    uintptr_t os_regs[40];
    size_t os_reg_count;
    uintptr_t os_stack_low;
    void*** shadow_roots;
    size_t shadow_root_count;
    size_t shadow_root_cap;
    void* active_error;
} syntra_gc_thread_t;

static pthread_mutex_t g_gc_thread_lock = PTHREAD_MUTEX_INITIALIZER;
static syntra_gc_thread_t* g_gc_threads = NULL;
static __thread syntra_gc_thread_t* tl_gc_thread = NULL;

static pthread_mutex_t g_gc_stw_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_gc_stw_cond = PTHREAD_COND_INITIALIZER;
static volatile int g_gc_stw_requested = 0;

static void syntra_gc_drain_thread_local_pools(void);
static void syntra_gc_unregister_current_thread(void);

#if !defined(_WIN32)
static pthread_once_t g_tls_cleanup_once = PTHREAD_ONCE_INIT;
static pthread_key_t g_tls_cleanup_key;

static void syntra_tls_thread_exit_destructor(void* arg) {
    (void)arg;
    syntra_gc_unregister_current_thread();
    if (tl_fallback_roots) {
        free(tl_fallback_roots);
        tl_fallback_roots = NULL;
        tl_fallback_root_count = 0;
        tl_fallback_root_cap = 0;
    }
}

static void syntra_tls_cleanup_init(void) {
    pthread_key_create(&g_tls_cleanup_key, syntra_tls_thread_exit_destructor);
}

static void syntra_tls_arm_thread_cleanup(void) {
    pthread_once(&g_tls_cleanup_once, syntra_tls_cleanup_init);
    if (!pthread_getspecific(g_tls_cleanup_key)) {
        pthread_setspecific(g_tls_cleanup_key, (void*)1);
    }
}
#else
static INIT_ONCE g_win_fls_once = INIT_ONCE_STATIC_INIT;
static DWORD g_win_fls_cleanup_key = FLS_OUT_OF_INDEXES;

static VOID WINAPI syntra_win_fls_thread_exit_destructor(PVOID arg) {
    (void)arg;
    syntra_gc_unregister_current_thread();
    if (tl_fallback_roots) {
        free(tl_fallback_roots);
        tl_fallback_roots = NULL;
        tl_fallback_root_count = 0;
        tl_fallback_root_cap = 0;
    }
}

static BOOL CALLBACK syntra_win_fls_init(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once;
    (void)param;
    (void)ctx;
    g_win_fls_cleanup_key = FlsAlloc(syntra_win_fls_thread_exit_destructor);
    return TRUE;
}

static void syntra_tls_arm_thread_cleanup(void) {
    InitOnceExecuteOnce(&g_win_fls_once, syntra_win_fls_init, NULL, NULL);
    if (g_win_fls_cleanup_key != FLS_OUT_OF_INDEXES && !FlsGetValue(g_win_fls_cleanup_key)) {
        FlsSetValue(g_win_fls_cleanup_key, (PVOID)1);
    }
}
#endif

#if defined(__linux__)
static pthread_once_t g_gc_sig_once = PTHREAD_ONCE_INIT;
static sem_t g_gc_sig_ack_sem;
static volatile syntra_gc_thread_t* g_gc_sig_target = NULL;

static void syntra_gc_sigusr2_handler(int sig, siginfo_t* info, void* uctx_raw) {
    (void)sig;
    (void)info;
    syntra_gc_thread_t* t = (syntra_gc_thread_t*)__atomic_load_n(&g_gc_sig_target, __ATOMIC_ACQUIRE);
    if (!t || !pthread_equal(t->pthread_id, pthread_self())) {
        return;
    }
    if (__atomic_load_n(&t->in_rt_lock, __ATOMIC_ACQUIRE) > 0
        || __atomic_load_n(&t->state, __ATOMIC_ACQUIRE) != SYNTRA_THREAD_RUNNING) {
        __atomic_store_n(&t->sig_deferred, 1, __ATOMIC_RELEASE);
        sem_post(&g_gc_sig_ack_sem);
        return;
    }
    __atomic_store_n(&t->sig_deferred, 0, __ATOMIC_RELEASE);
    volatile uintptr_t sig_anchor = 0;
    t->os_stack_low = (uintptr_t)&sig_anchor;
    size_t nwords = 0;
    if (uctx_raw) {
        ucontext_t* uc = (ucontext_t*)uctx_raw;
#if defined(__x86_64__)
        uintptr_t uc_sp = (uintptr_t)uc->uc_mcontext.gregs[REG_RSP];
        if (uc_sp != 0) {
            t->os_stack_low = (uc_sp > 128u) ? (uc_sp - 128u) : uc_sp;
        }
#elif defined(__aarch64__)
        uintptr_t uc_sp = (uintptr_t)uc->uc_mcontext.sp;
        if (uc_sp != 0) {
            t->os_stack_low = uc_sp;
        }
#endif
        const uintptr_t* words = (const uintptr_t*)(const void*)&uc->uc_mcontext;
        size_t max_words = sizeof(uc->uc_mcontext) / sizeof(uintptr_t);
        if (max_words > 40) max_words = 40;
        for (size_t i = 0; i < max_words; i++) {
            t->os_regs[i] = words[i];
        }
        nwords = max_words;
    }
    t->os_reg_count = nwords;
    sem_post(&g_gc_sig_ack_sem);
    while (sem_wait(&t->sig_resume_sem) == -1 && errno == EINTR) {}
    sem_post(&t->sig_resume_done_sem);
}

static void syntra_gc_init_linux_signal(void) {
    sem_init(&g_gc_sig_ack_sem, 0, 0);
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_sigaction = syntra_gc_sigusr2_handler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_SIGINFO | SA_RESTART;
    sigaction(SIGUSR2, &sa, NULL);
}
#endif

static void* syntra_current_thread_stack_top(void);
static void syntra_gc_safepoint_park(void);

static void syntra_gc_register_current_thread(void) {
    if (tl_gc_thread) return;
    syntra_tls_arm_thread_cleanup();
#if defined(__linux__)
    pthread_once(&g_gc_sig_once, syntra_gc_init_linux_signal);
#endif
    syntra_gc_thread_t* t = (syntra_gc_thread_t*)calloc(1, sizeof(syntra_gc_thread_t));
    if (!t) return;
    t->pthread_id = pthread_self();
    t->stack_top = syntra_current_thread_stack_top();
    t->state = SYNTRA_THREAD_RUNNING;
    t->in_rt_lock = 0;
    t->os_suspended = 0;
    t->sig_deferred = 0;
    t->dead = 0;
    if (tl_fallback_root_count > 0 && tl_fallback_roots) {
        t->shadow_roots = tl_fallback_roots;
        t->shadow_root_count = tl_fallback_root_count;
        t->shadow_root_cap = tl_fallback_root_cap;
        tl_fallback_roots = NULL;
        tl_fallback_root_count = 0;
        tl_fallback_root_cap = 0;
    }
    if (tl_fallback_active_error) {
        t->active_error = tl_fallback_active_error;
        tl_fallback_active_error = NULL;
    }
#if defined(__APPLE__)
    t->mach_thread = mach_thread_self();
#elif defined(__linux__)
    if (sem_init(&t->sig_resume_sem, 0, 0) == 0 && sem_init(&t->sig_resume_done_sem, 0, 0) == 0) {
        t->sig_sems_init = 1;
    } else {
        free(t);
        return;
    }
#elif defined(_WIN32)
    DuplicateHandle(
        GetCurrentProcess(),
        GetCurrentThread(),
        GetCurrentProcess(),
        &t->win_handle,
        THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | SYNCHRONIZE,
        FALSE,
        0
    );
#endif
    pthread_mutex_lock(&g_gc_thread_lock);
    t->prev = NULL;
    t->next = g_gc_threads;
    if (g_gc_threads) g_gc_threads->prev = t;
    g_gc_threads = t;
    tl_gc_thread = t;
    pthread_mutex_unlock(&g_gc_thread_lock);
}

static void syntra_gc_unregister_current_thread(void) {
    syntra_gc_thread_t* t = tl_gc_thread;
    if (!t) {
        tl_fallback_active_error = NULL;
        syntra_gc_drain_thread_local_pools();
        return;
    }
    if (__atomic_load_n(&g_gc_stw_requested, __ATOMIC_SEQ_CST) != 0) {
        syntra_gc_safepoint_park();
    }
    __atomic_add_fetch(&t->in_rt_lock, 1, __ATOMIC_SEQ_CST);
    pthread_mutex_lock(&g_gc_thread_lock);
    if (t->prev) {
        t->prev->next = t->next;
    } else {
        g_gc_threads = t->next;
    }
    if (t->next) {
        t->next->prev = t->prev;
    }
    t->prev = NULL;
    t->next = NULL;
    tl_gc_thread = NULL;
    pthread_mutex_unlock(&g_gc_thread_lock);
    __atomic_sub_fetch(&t->in_rt_lock, 1, __ATOMIC_SEQ_CST);
    t->active_error = NULL;
    syntra_gc_drain_thread_local_pools();
    if (t->shadow_roots) {
        free(t->shadow_roots);
        t->shadow_roots = NULL;
    }
#if defined(__APPLE__)
    if (t->mach_thread != MACH_PORT_NULL) {
        mach_port_deallocate(mach_task_self(), t->mach_thread);
    }
#elif defined(__linux__)
    if (t->sig_sems_init) {
        sem_destroy(&t->sig_resume_sem);
        sem_destroy(&t->sig_resume_done_sem);
        t->sig_sems_init = 0;
    }
#elif defined(_WIN32)
    if (t->win_handle) {
        CloseHandle(t->win_handle);
    }
#endif
    free(t);
}

static void syntra_gc_rt_lock_enter(void) {
    syntra_gc_thread_t* t = tl_gc_thread;
    if (t) {
        if (__atomic_load_n(&t->in_rt_lock, __ATOMIC_RELAXED) == 0
            && __builtin_expect(__atomic_load_n(&g_gc_stw_requested, __ATOMIC_ACQUIRE) != 0, 0)) {
            syntra_gc_safepoint_park();
        }
        __atomic_add_fetch(&t->in_rt_lock, 1, __ATOMIC_ACQ_REL);
    }
}

static void syntra_gc_rt_lock_exit(void) {
    syntra_gc_thread_t* t = tl_gc_thread;
    if (t) {
        int remaining = __atomic_sub_fetch(&t->in_rt_lock, 1, __ATOMIC_ACQ_REL);
        if (remaining == 0 && __builtin_expect(__atomic_load_n(&g_gc_stw_requested, __ATOMIC_ACQUIRE) != 0, 0)) {
            syntra_gc_safepoint_park();
        }
    }
}

#if defined(_MSC_VER)
#define SYNTRA_NOINLINE __declspec(noinline)
#elif defined(__clang__) || defined(__GNUC__)
#define SYNTRA_NOINLINE __attribute__((noinline))
#else
#define SYNTRA_NOINLINE
#endif

#if defined(__clang__) || defined(__GNUC__)
#define SYNTRA_NO_SANITIZE_ADDR __attribute__((no_sanitize("address")))
#else
#define SYNTRA_NO_SANITIZE_ADDR
#endif

#if defined(__clang__)
#if __has_feature(thread_sanitizer)
#define SYNTRA_NO_SANITIZE_THREAD __attribute__((noinline, no_sanitize("thread")))
#else
#define SYNTRA_NO_SANITIZE_THREAD
#endif
#elif defined(__SANITIZE_THREAD__)
#define SYNTRA_NO_SANITIZE_THREAD __attribute__((noinline, no_sanitize("thread")))
#else
#define SYNTRA_NO_SANITIZE_THREAD
#endif

#if defined(__SANITIZE_THREAD__)
#define SYNTRA_TSAN_ACTIVE 1
#elif defined(__clang__)
#if __has_feature(thread_sanitizer)
#define SYNTRA_TSAN_ACTIVE 1
#else
#define SYNTRA_TSAN_ACTIVE 0
#endif
#else
#define SYNTRA_TSAN_ACTIVE 0
#endif

static void syntra_gc_safepoint_park(void);
static inline void syntra_gc_tsan_safepoint_poll(void) {
#if SYNTRA_TSAN_ACTIVE
    if (syntra_is_multithreaded()) {
        syntra_gc_thread_t* t = tl_gc_thread;
        if (t && __atomic_load_n(&t->in_rt_lock, __ATOMIC_RELAXED) == 0
            && __builtin_expect(__atomic_load_n(&g_gc_stw_requested, __ATOMIC_ACQUIRE) != 0, 0)) {
            syntra_gc_safepoint_park();
        }
    }
#endif
}

// Capture unmangled callee-saved registers without glibc setjmp PTR_MANGLE.
SYNTRA_NOINLINE
SYNTRA_NO_SANITIZE_ADDR
static size_t syntra_capture_callee_regs(uintptr_t out[16]) {
#if (defined(__clang__) || defined(__GNUC__)) && defined(__aarch64__)
    __asm__ volatile(
        "stp x19, x20, [%0, #0]\n\t"
        "stp x21, x22, [%0, #16]\n\t"
        "stp x23, x24, [%0, #32]\n\t"
        "stp x25, x26, [%0, #48]\n\t"
        "stp x27, x28, [%0, #64]\n\t"
        "stp x29, x30, [%0, #80]\n\t"
        "mov x9, sp\n\t"
        "str x9, [%0, #96]\n\t"
        :
        : "r"(out)
        : "x9", "memory"
    );
    return 13;
#elif (defined(__clang__) || defined(__GNUC__)) && defined(__x86_64__)
    __asm__ volatile(
        "movq %%rbx, 0(%0)\n\t"
        "movq %%rbp, 8(%0)\n\t"
        "movq %%r12, 16(%0)\n\t"
        "movq %%r13, 24(%0)\n\t"
        "movq %%r14, 32(%0)\n\t"
        "movq %%r15, 40(%0)\n\t"
        "movq %%rsp, 48(%0)\n\t"
        :
        : "r"(out)
        : "memory"
    );
    return 7;
#else
    jmp_buf jb;
    (void)setjmp(jb);
    size_t n = sizeof(jb) / sizeof(uintptr_t);
    if (n > 16) n = 16;
    const uintptr_t* words = (const uintptr_t*)(const void*)&jb;
    for (size_t i = 0; i < n; i++) out[i] = words[i];
    return n;
#endif
}

static inline uintptr_t syntra_captured_sp(const uintptr_t regs[16], uintptr_t fallback) {
#if (defined(__clang__) || defined(__GNUC__)) && defined(__aarch64__)
    return regs[12] ? regs[12] : fallback;
#elif (defined(__clang__) || defined(__GNUC__)) && defined(__x86_64__)
    return regs[6] ? regs[6] : fallback;
#else
    (void)regs;
    return fallback;
#endif
}

SYNTRA_NOINLINE
SYNTRA_NO_SANITIZE_ADDR
static void syntra_gc_safepoint_park(void) {
    syntra_gc_thread_t* t = tl_gc_thread;
    if (!t) return;
    if (__atomic_load_n(&t->in_rt_lock, __ATOMIC_ACQUIRE) > 0) return;
    volatile uintptr_t anchor = 0;
    t->saved_reg_count = syntra_capture_callee_regs(t->saved_regs_raw);
    uintptr_t stack_low = syntra_captured_sp(t->saved_regs_raw, (uintptr_t)&anchor);
    __atomic_store_n(&t->safe_stack_low, stack_low, __ATOMIC_RELEASE);
    // Mark PARKED BEFORE locking g_gc_stw_lock so GC cannot OS-suspend us while holding it.
    __atomic_store_n(&t->state, SYNTRA_THREAD_PARKED, __ATOMIC_SEQ_CST);
    pthread_mutex_lock(&g_gc_stw_lock);
    pthread_cond_broadcast(&g_gc_stw_cond);
    while (__atomic_load_n(&g_gc_stw_requested, __ATOMIC_SEQ_CST) != 0) {
        pthread_cond_wait(&g_gc_stw_cond, &g_gc_stw_lock);
    }
    // Hold in_rt_lock across state->RUNNING + unlock so OS-suspend cannot catch us holding g_gc_stw_lock.
    __atomic_add_fetch(&t->in_rt_lock, 1, __ATOMIC_SEQ_CST);
    __atomic_store_n(&t->state, SYNTRA_THREAD_RUNNING, __ATOMIC_SEQ_CST);
    pthread_mutex_unlock(&g_gc_stw_lock);
    __atomic_sub_fetch(&t->in_rt_lock, 1, __ATOMIC_SEQ_CST);
}

SYNTRA_NOINLINE
SYNTRA_NO_SANITIZE_ADDR
static void syntra_gc_safe_region_publish(
    syntra_gc_thread_t* t,
    const uintptr_t regs[16],
    size_t reg_count,
    uintptr_t stack_low
) {
    if (reg_count > 16) reg_count = 16;
    for (size_t i = 0; i < reg_count; i++) {
        t->saved_regs_raw[i] = regs[i];
    }
    t->saved_reg_count = reg_count;
    __atomic_store_n(&t->safe_stack_low, stack_low, __ATOMIC_RELEASE);
    __atomic_store_n(&t->state, SYNTRA_THREAD_SAFE, __ATOMIC_SEQ_CST);
}

#define syntra_gc_safe_region_enter() do {                                                 \
    if (__builtin_expect(syntra_is_multithreaded(), 0)) {                                  \
        syntra_gc_thread_t* _sgc_t = tl_gc_thread;                                         \
        if (_sgc_t && __atomic_load_n(&_sgc_t->in_rt_lock, __ATOMIC_ACQUIRE) == 0) {       \
            volatile uintptr_t _sgc_sp_anchor = 0;                                         \
            uintptr_t _sgc_regs[16];                                                       \
            size_t _sgc_rc = syntra_capture_callee_regs(_sgc_regs);                        \
            uintptr_t _sgc_low = syntra_captured_sp(_sgc_regs, (uintptr_t)&_sgc_sp_anchor); \
            syntra_gc_safe_region_publish(_sgc_t, _sgc_regs, _sgc_rc, _sgc_low);           \
        }                                                                                  \
    }                                                                                      \
} while (0)

static inline void syntra_gc_safe_region_exit(void) {
    if (__builtin_expect(syntra_is_multithreaded(), 0)) {
        syntra_gc_thread_t* t = tl_gc_thread;
        if (t && __atomic_load_n(&t->state, __ATOMIC_ACQUIRE) == SYNTRA_THREAD_SAFE) {
            // Dekker SeqCst protocol: publish RUNNING, fence, then observe g_gc_stw_requested.
            __atomic_store_n(&t->state, SYNTRA_THREAD_RUNNING, __ATOMIC_SEQ_CST);
            __atomic_thread_fence(__ATOMIC_SEQ_CST);
            if (__builtin_expect(__atomic_load_n(&g_gc_stw_requested, __ATOMIC_SEQ_CST) != 0, 0)) {
                __atomic_store_n(&t->state, SYNTRA_THREAD_SAFE, __ATOMIC_SEQ_CST);
                pthread_mutex_lock(&g_gc_stw_lock);
                while (__atomic_load_n(&g_gc_stw_requested, __ATOMIC_SEQ_CST) != 0) {
                    pthread_cond_wait(&g_gc_stw_cond, &g_gc_stw_lock);
                }
                __atomic_add_fetch(&t->in_rt_lock, 1, __ATOMIC_SEQ_CST);
                __atomic_store_n(&t->state, SYNTRA_THREAD_RUNNING, __ATOMIC_SEQ_CST);
                pthread_mutex_unlock(&g_gc_stw_lock);
                __atomic_sub_fetch(&t->in_rt_lock, 1, __ATOMIC_SEQ_CST);
            }
        }
    }
}

SYNTRA_NOINLINE
SYNTRA_NO_SANITIZE_ADDR
void syntra_gc_enter_safe_region(void) {
    // Capture caller callee-saved registers BEFORE touching TLS/runtime state so values held in
    // caller's registers cannot be spilled below the scanned stack range and overwritten after
    // this function returns into the caller's blocking operation.
    uintptr_t entry_regs[16];
    size_t nregs = syntra_capture_callee_regs(entry_regs);
    if (__builtin_expect(syntra_is_multithreaded(), 0)) {
        syntra_gc_thread_t* t = tl_gc_thread;
        if (t && __atomic_load_n(&t->in_rt_lock, __ATOMIC_ACQUIRE) == 0) {
#if defined(__GNUC__) || defined(__clang__)
            uintptr_t fp = (uintptr_t)__builtin_frame_address(0);
            if (fp && nregs < 16) {
                entry_regs[nregs++] = *(const volatile uintptr_t*)fp;
            }
            uintptr_t caller_sp = fp ? fp : syntra_captured_sp(entry_regs, (uintptr_t)&entry_regs);
#else
            uintptr_t caller_sp = syntra_captured_sp(entry_regs, (uintptr_t)&entry_regs);
#endif
            syntra_gc_safe_region_publish(t, entry_regs, nregs, caller_sp);
        }
    }
}
void syntra_gc_exit_safe_region(void) { syntra_gc_safe_region_exit(); }

static void syntra_gc_cond_wait_safe(pthread_cond_t* cond, pthread_mutex_t* mtx) {
    if (__builtin_expect(syntra_is_multithreaded(), 0)) {
        syntra_gc_thread_t* t = tl_gc_thread;
        if (t) {
            volatile uintptr_t cond_sp_anchor = 0;
            uintptr_t regs[16];
            __atomic_sub_fetch(&t->in_rt_lock, 1, __ATOMIC_ACQ_REL);
            size_t nregs = syntra_capture_callee_regs(regs);
            uintptr_t stack_low = syntra_captured_sp(regs, (uintptr_t)&cond_sp_anchor);
            syntra_gc_safe_region_publish(t, regs, nregs, stack_low);
            pthread_cond_wait(cond, mtx);
            pthread_mutex_unlock(mtx);
            syntra_gc_safe_region_exit();
            __atomic_add_fetch(&t->in_rt_lock, 1, __ATOMIC_ACQ_REL);
            pthread_mutex_lock(mtx);
            return;
        }
    }
    pthread_cond_wait(cond, mtx);
}

static int syntra_gc_os_suspend_thread(syntra_gc_thread_t* t) {
#if defined(__APPLE__)
    if (t->mach_thread == MACH_PORT_NULL) {
        __atomic_store_n(&t->dead, 1, __ATOMIC_RELEASE);
        return 0;
    }
    kern_return_t kr = thread_suspend(t->mach_thread);
    if (kr != KERN_SUCCESS) {
        if (kr == KERN_INVALID_ARGUMENT || kr == MACH_SEND_INVALID_DEST || kr == KERN_TERMINATED) {
            __atomic_store_n(&t->dead, 1, __ATOMIC_RELEASE);
        }
        return 0;
    }
    if (__atomic_load_n(&t->in_rt_lock, __ATOMIC_ACQUIRE) > 0
        || __atomic_load_n(&t->state, __ATOMIC_ACQUIRE) != SYNTRA_THREAD_RUNNING) {
        thread_resume(t->mach_thread);
        return 0;
    }
#if defined(__x86_64__)
    x86_thread_state64_t state;
    mach_msg_type_number_t count = x86_THREAD_STATE64_COUNT;
    if (thread_get_state(t->mach_thread, x86_THREAD_STATE64, (thread_state_t)&state, &count) != KERN_SUCCESS) {
        thread_resume(t->mach_thread);
        return 0;
    }
    const uintptr_t* words = (const uintptr_t*)(const void*)&state;
    size_t n = sizeof(state) / sizeof(uintptr_t);
    if (n > 40) n = 40;
    for (size_t i = 0; i < n; i++) t->os_regs[i] = words[i];
    t->os_reg_count = n;
    t->os_stack_low = ((uintptr_t)state.__rsp > 128u) ? ((uintptr_t)state.__rsp - 128u) : (uintptr_t)state.__rsp;
    t->os_suspended = 1;
    return 1;
#elif defined(__aarch64__)
    arm_thread_state64_t state;
    mach_msg_type_number_t count = ARM_THREAD_STATE64_COUNT;
    if (thread_get_state(t->mach_thread, ARM_THREAD_STATE64, (thread_state_t)&state, &count) != KERN_SUCCESS) {
        thread_resume(t->mach_thread);
        return 0;
    }
    const uintptr_t* words = (const uintptr_t*)(const void*)&state;
    size_t n = sizeof(state) / sizeof(uintptr_t);
    if (n > 40) n = 40;
    for (size_t i = 0; i < n; i++) t->os_regs[i] = words[i];
    t->os_reg_count = n;
    t->os_stack_low = (uintptr_t)__darwin_arm_thread_state64_get_sp(state);
    t->os_suspended = 1;
    return 1;
#else
    thread_resume(t->mach_thread);
    return 0;
#endif
#elif defined(__linux__)
    __atomic_store_n(&t->sig_deferred, 0, __ATOMIC_RELEASE);
    __atomic_store_n(&g_gc_sig_target, t, __ATOMIC_RELEASE);
    int kr = pthread_kill(t->pthread_id, SIGUSR2);
    if (kr != 0) {
        __atomic_store_n(&g_gc_sig_target, NULL, __ATOMIC_RELEASE);
        if (kr == ESRCH) {
            __atomic_store_n(&t->dead, 1, __ATOMIC_RELEASE);
        }
        return 0;
    }
    while (sem_wait(&g_gc_sig_ack_sem) == -1 && errno == EINTR) {}
    __atomic_store_n(&g_gc_sig_target, NULL, __ATOMIC_RELEASE);
    if (__atomic_load_n(&t->sig_deferred, __ATOMIC_ACQUIRE) != 0) {
        __atomic_store_n(&t->sig_deferred, 0, __ATOMIC_RELEASE);
        return 0;
    }
    t->os_suspended = 1;
    return 1;
#elif defined(_WIN32)
    if (!t->win_handle) {
        __atomic_store_n(&t->dead, 1, __ATOMIC_RELEASE);
        return 0;
    }
    if (WaitForSingleObject(t->win_handle, 0) == WAIT_OBJECT_0) {
        __atomic_store_n(&t->dead, 1, __ATOMIC_RELEASE);
        return 0;
    }
    if (SuspendThread(t->win_handle) == (DWORD)-1) {
        if (WaitForSingleObject(t->win_handle, 0) == WAIT_OBJECT_0) {
            __atomic_store_n(&t->dead, 1, __ATOMIC_RELEASE);
        }
        return 0;
    }
    if (__atomic_load_n(&t->in_rt_lock, __ATOMIC_ACQUIRE) > 0
        || __atomic_load_n(&t->state, __ATOMIC_ACQUIRE) != SYNTRA_THREAD_RUNNING) {
        ResumeThread(t->win_handle);
        return 0;
    }
    CONTEXT ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.ContextFlags = CONTEXT_INTEGER | CONTEXT_CONTROL;
    if (!GetThreadContext(t->win_handle, &ctx)) {
        ResumeThread(t->win_handle);
        return 0;
    }
#if defined(_M_X64) || defined(__x86_64__)
    t->os_regs[0] = (uintptr_t)ctx.Rax;
    t->os_regs[1] = (uintptr_t)ctx.Rbx;
    t->os_regs[2] = (uintptr_t)ctx.Rcx;
    t->os_regs[3] = (uintptr_t)ctx.Rdx;
    t->os_regs[4] = (uintptr_t)ctx.Rsi;
    t->os_regs[5] = (uintptr_t)ctx.Rdi;
    t->os_regs[6] = (uintptr_t)ctx.Rbp;
    t->os_regs[7] = (uintptr_t)ctx.Rsp;
    t->os_regs[8] = (uintptr_t)ctx.R8;
    t->os_regs[9] = (uintptr_t)ctx.R9;
    t->os_regs[10] = (uintptr_t)ctx.R10;
    t->os_regs[11] = (uintptr_t)ctx.R11;
    t->os_regs[12] = (uintptr_t)ctx.R12;
    t->os_regs[13] = (uintptr_t)ctx.R13;
    t->os_regs[14] = (uintptr_t)ctx.R14;
    t->os_regs[15] = (uintptr_t)ctx.R15;
    t->os_reg_count = 16;
    t->os_stack_low = (uintptr_t)ctx.Rsp;
#elif defined(_M_ARM64) || defined(__aarch64__)
    for (int r = 0; r < 29; r++) {
        t->os_regs[r] = (uintptr_t)ctx.X[r];
    }
    t->os_regs[29] = (uintptr_t)ctx.Fp;
    t->os_regs[30] = (uintptr_t)ctx.Lr;
    t->os_regs[31] = (uintptr_t)ctx.Sp;
    t->os_reg_count = 32;
    t->os_stack_low = (uintptr_t)ctx.Sp;
#else
    ResumeThread(t->win_handle);
    return 0;
#endif
    t->os_suspended = 1;
    return 1;
#else
    (void)t;
    return 0;
#endif
}


static void syntra_gc_os_resume_thread(syntra_gc_thread_t* t) {
    if (!t->os_suspended) return;
    t->os_suspended = 0;
#if defined(__APPLE__)
    if (t->mach_thread != MACH_PORT_NULL) {
        thread_resume(t->mach_thread);
    }
#elif defined(__linux__)
    sem_post(&t->sig_resume_sem);
    while (sem_wait(&t->sig_resume_done_sem) == -1 && errno == EINTR) {}
#elif defined(_WIN32)
    if (t->win_handle) {
        ResumeThread(t->win_handle);
    }
#endif
}

static __thread int tl_gc_lock_held = 0;

static int syntra_gc_lock_acquire(int* out_parked_for_gc) {
    if (out_parked_for_gc) *out_parked_for_gc = 0;
    if (__builtin_expect(!syntra_is_multithreaded(), 1)) {
        return 1;
    }
    syntra_gc_register_current_thread();
    for (;;) {
        if (__atomic_load_n(&g_gc_stw_requested, __ATOMIC_SEQ_CST) != 0) {
            syntra_gc_safepoint_park();
            if (out_parked_for_gc) *out_parked_for_gc = 1;
            continue;
        }
        if (pthread_mutex_trylock(&g_gc_lock) == 0) {
            if (__atomic_load_n(&g_gc_stw_requested, __ATOMIC_SEQ_CST) != 0) {
                pthread_mutex_unlock(&g_gc_lock);
                syntra_gc_safepoint_park();
                if (out_parked_for_gc) *out_parked_for_gc = 1;
                continue;
            }
            syntra_gc_rt_lock_enter();
            tl_gc_lock_held = 1;
            return 1;
        }
        if (__atomic_load_n(&g_gc_stw_requested, __ATOMIC_SEQ_CST) != 0) {
            syntra_gc_safepoint_park();
            if (out_parked_for_gc) *out_parked_for_gc = 1;
        } else {
            syntra_gc_safe_region_enter();
#if defined(_WIN32)
            SwitchToThread();
#else
            sched_yield();
#endif
            syntra_gc_safe_region_exit();
        }
    }
}

static void syntra_gc_lock_release(void) {
    if (__builtin_expect(tl_gc_lock_held, 0)) {
        tl_gc_lock_held = 0;
        pthread_mutex_unlock(&g_gc_lock);
        syntra_gc_rt_lock_exit();
    }
}

static void syntra_gc_stw_pause_all(void) {
    if (!syntra_is_multithreaded()) return;
    syntra_gc_register_current_thread();
    syntra_gc_thread_t* self = tl_gc_thread;

    pthread_mutex_lock(&g_gc_stw_lock);
    __atomic_store_n(&g_gc_stw_requested, 1, __ATOMIC_SEQ_CST);
    pthread_mutex_unlock(&g_gc_stw_lock);
    __atomic_thread_fence(__ATOMIC_SEQ_CST);

    pthread_mutex_lock(&g_gc_thread_lock);
    for (int round = 0; ; round++) {
        int all_paused = 1;
        for (syntra_gc_thread_t* t = g_gc_threads; t; t = t->next) {
            if (t == self) continue;
            if (t->os_suspended || __atomic_load_n(&t->dead, __ATOMIC_ACQUIRE) != 0) continue;
            int st = __atomic_load_n(&t->state, __ATOMIC_SEQ_CST);
            if (st == SYNTRA_THREAD_PARKED || st == SYNTRA_THREAD_SAFE) {
                continue;
            }
            all_paused = 0;
            // Under ThreadSanitizer, avoid Mach/signal async suspension for cooperative runtime
            // frames (no TSan happens-before edge for Mach thread_suspend + risk of shadow deadlock).
#if SYNTRA_TSAN_ACTIVE
            const int suspend_after_rounds = 10000;
#else
            const int suspend_after_rounds = 20;
#endif
            // After cooperative grace window, OS-suspend pure-compute threads not holding runtime locks.
            if (round >= suspend_after_rounds && __atomic_load_n(&t->in_rt_lock, __ATOMIC_ACQUIRE) == 0) {
                if (syntra_gc_os_suspend_thread(t)) {
                    continue;
                }
            }
        }
        if (all_paused) break;
        pthread_mutex_unlock(&g_gc_thread_lock);
#if defined(_WIN32)
        Sleep(0);
#else
        struct timespec ts;
        ts.tv_sec = 0;
        ts.tv_nsec = 10000; // 10us
        nanosleep(&ts, NULL);
#endif
        pthread_mutex_lock(&g_gc_thread_lock);
    }
    // Keep g_gc_thread_lock held across STW mark so no thread unregisters mid-scan.
}

static void syntra_gc_stw_resume_all(void) {
    if (!syntra_is_multithreaded()) return;
    pthread_mutex_lock(&g_gc_stw_lock);
    __atomic_store_n(&g_gc_stw_requested, 0, __ATOMIC_SEQ_CST);
    pthread_cond_broadcast(&g_gc_stw_cond);
    pthread_mutex_unlock(&g_gc_stw_lock);

    for (syntra_gc_thread_t* t = g_gc_threads; t; t = t->next) {
        if (t->os_suspended) {
            syntra_gc_os_resume_thread(t);
        }
    }
    pthread_mutex_unlock(&g_gc_thread_lock);
}

static inline size_t syntra_gc_registry_bucket(const void* value) {
    return syntra_ptr_hash_mix(value) & (g_gc_registry_cap - 1);
}

static syntra_gc_header_t** syntra_gc_registry_link_locked(const void* value) {
    syntra_gc_header_t** link = &g_gc_registry_table[syntra_gc_registry_bucket(value)];
    while (*link && (const void*)((*link) + 1) != value) {
        link = &(*link)->registry_next;
    }
    return link;
}

static void syntra_gc_registry_maybe_grow_locked(void) {
    if (__builtin_expect(g_gc_live_obj_count <= g_gc_registry_cap * 2, 1)) return;
    if (g_gc_registry_cap >= (1u << 20)) return;
    size_t new_cap = g_gc_registry_cap * 2;
    syntra_gc_header_t** next_tbl =
        (syntra_gc_header_t**)calloc(new_cap, sizeof(syntra_gc_header_t*));
    if (!next_tbl) return;
    size_t mask = new_cap - 1;
    for (size_t b = 0; b < g_gc_registry_cap; b++) {
        syntra_gc_header_t* cur = g_gc_registry_table[b];
        while (cur) {
            syntra_gc_header_t* nxt = cur->registry_next;
            size_t nb = syntra_ptr_hash_mix((const void*)(cur + 1)) & mask;
            cur->registry_next = next_tbl[nb];
            next_tbl[nb] = cur;
            cur = nxt;
        }
    }
    if (g_gc_registry_table != g_gc_registry_init) {
        free(g_gc_registry_table);
    }
    g_gc_registry_table = next_tbl;
    g_gc_registry_cap = new_cap;
}

static void syntra_gc_registry_insert_locked(syntra_gc_header_t* hdr) {
    void* value = (void*)(hdr + 1);
    uintptr_t addr = (uintptr_t)value;
    if (addr < g_gc_obj_min_addr) g_gc_obj_min_addr = addr;
    if (addr > g_gc_obj_max_addr) g_gc_obj_max_addr = addr;
    g_gc_live_obj_count++;
    syntra_gc_registry_maybe_grow_locked();
    size_t bucket = syntra_gc_registry_bucket(value);
    hdr->registry_next = g_gc_registry_table[bucket];
    g_gc_registry_table[bucket] = hdr;
}

static void syntra_gc_registry_remove_locked(syntra_gc_header_t* hdr) {
    syntra_gc_header_t** link = syntra_gc_registry_link_locked((void*)(hdr + 1));
    if (*link == hdr) {
        *link = hdr->registry_next;
        hdr->registry_next = NULL;
        if (g_gc_live_obj_count > 0) g_gc_live_obj_count--;
    }
}

static void* syntra_current_thread_stack_top(void) {
#if defined(__APPLE__)
    return pthread_get_stackaddr_np(pthread_self());
#elif defined(__linux__)
    pthread_attr_t attr;
    if (pthread_getattr_np(pthread_self(), &attr) == 0) {
        void* stack_addr = NULL;
        size_t stack_size = 0;
        if (pthread_attr_getstack(&attr, &stack_addr, &stack_size) == 0 && stack_addr && stack_size > 0) {
            pthread_attr_destroy(&attr);
            return (void*)((char*)stack_addr + stack_size);
        }
        pthread_attr_destroy(&attr);
    }
    return __builtin_frame_address(0);
#elif defined(_WIN32)
    return ((NT_TIB*)NtCurrentTeb())->StackBase;
#else
    return __builtin_frame_address(0);
#endif
}

static void syntra_gc_init_stack_base(void) {
    if (!g_stack_base) {
        g_stack_base = syntra_current_thread_stack_top();
    }
    if (!__atomic_load_n(&g_main_thread_init, __ATOMIC_ACQUIRE)) {
        g_main_thread = pthread_self();
        tl_known_main_thread = 1;
        __atomic_store_n(&g_main_thread_init, 1, __ATOMIC_RELEASE);
    }
}

static SYNTRA_NOINLINE int syntra_check_foreign_thread_slow(void) {
    if (!__atomic_load_n(&g_main_thread_init, __ATOMIC_ACQUIRE)) {
        syntra_gc_init_stack_base();
        return __atomic_load_n(&g_syntra_multithreaded, __ATOMIC_ACQUIRE);
    }
    if (pthread_equal(pthread_self(), g_main_thread)) {
        tl_known_main_thread = 1;
        return __atomic_load_n(&g_syntra_multithreaded, __ATOMIC_ACQUIRE);
    }
    syntra_mark_multithreaded();
    return 1;
}

// ─── Zero-Allocation Tri-Color Iterative Unified Mark Worklist & Span Table ─

typedef enum {
    SYNTRA_SPAN_OBJ = 1,
    SYNTRA_SPAN_STR = 2,
    SYNTRA_SPAN_OWNED_STR = 3,
    SYNTRA_SPAN_MAP = 4
} syntra_span_kind_t;

typedef struct {
    uintptr_t start;
    uintptr_t end;   // exclusive
    void* owner;     // base pointer of owning GC object / str_hdr / owned_node / map
    uint8_t kind;
} syntra_gc_span_t;

static syntra_gc_span_t* g_gc_spans = NULL;
static size_t g_gc_spans_len = 0;
static size_t g_gc_spans_cap = 0;
static size_t g_gc_spans_needed = 0;
static int g_gc_span_overflow = 0;
static uintptr_t g_gc_span_min_addr = UINTPTR_MAX;
static uintptr_t g_gc_span_max_addr = 0;

static void syntra_gc_collect_map_spans_locked(void);
static void syntra_gc_drain_tl_map_pool(void);

static void syntra_gc_span_push_locked(uintptr_t start, uintptr_t end, void* owner, uint8_t kind) {
    if (start >= end) return;
    g_gc_spans_needed++;
    if (g_gc_spans_len >= g_gc_spans_cap || !g_gc_spans) {
        g_gc_span_overflow = 1;
        return;
    }
    g_gc_spans[g_gc_spans_len].start = start;
    g_gc_spans[g_gc_spans_len].end = end;
    g_gc_spans[g_gc_spans_len].owner = owner;
    g_gc_spans[g_gc_spans_len].kind = kind;
    g_gc_spans_len++;
    if (start < g_gc_span_min_addr) g_gc_span_min_addr = start;
    if (end > g_gc_span_max_addr) g_gc_span_max_addr = end;
}

static void syntra_gc_spans_sift_down(syntra_gc_span_t* a, size_t start, size_t end) {
    size_t root = start;
    while (root * 2 + 1 < end) {
        size_t child = root * 2 + 1;
        if (child + 1 < end && a[child].start < a[child + 1].start) {
            child++;
        }
        if (a[root].start < a[child].start) {
            syntra_gc_span_t tmp = a[root];
            a[root] = a[child];
            a[child] = tmp;
            root = child;
        } else {
            return;
        }
    }
}

// Zero-allocation, zero-recursion iterative heapsort (safe inside STW).
static void syntra_gc_spans_sort_locked(void) {
    size_t n = g_gc_spans_len;
    if (n < 2) return;
    for (size_t i = n / 2; i > 0; i--) {
        syntra_gc_spans_sift_down(g_gc_spans, i - 1, n);
    }
    for (size_t end = n - 1; end > 0; end--) {
        syntra_gc_span_t tmp = g_gc_spans[0];
        g_gc_spans[0] = g_gc_spans[end];
        g_gc_spans[end] = tmp;
        syntra_gc_spans_sift_down(g_gc_spans, 0, end);
    }
}

static void syntra_gc_build_spans_locked(void) {
    g_gc_spans_len = 0;
    g_gc_spans_needed = 0;
    g_gc_span_overflow = 0;
    g_gc_span_min_addr = UINTPTR_MAX;
    g_gc_span_max_addr = 0;

    for (syntra_gc_header_t* h = g_gc_head; h; h = h->next) {
        if (h->magic != SYNTRA_GC_MAGIC) continue;
        uintptr_t base = (uintptr_t)(h + 1);
        syntra_gc_span_push_locked(base, base + h->size, h, SYNTRA_SPAN_OBJ);
        if (h->flags & SYNTRA_GC_FLAG_ARRAY) {
            typedef struct {
                int64_t length;
                int64_t capacity;
                int64_t* elements;
            } temp_array_t;
            temp_array_t* arr = (temp_array_t*)base;
            if (arr->elements && arr->capacity > 0) {
                uintptr_t es = (uintptr_t)arr->elements;
                syntra_gc_span_push_locked(
                    es,
                    es + (size_t)arr->capacity * sizeof(int64_t),
                    h,
                    SYNTRA_SPAN_OBJ
                );
            }
        }
    }
    for (size_t b = 0; b < g_syntra_string_registry_cap; b++) {
        for (syntra_str_hdr_t* sh = g_syntra_string_registry_table[b]; sh; sh = sh->registry_next) {
            if (sh->magic != SYNTRA_STR_MAGIC) continue;
            uintptr_t base = (uintptr_t)(sh + 1);
            syntra_gc_span_push_locked(base, base + (size_t)sh->cap, sh, SYNTRA_SPAN_STR);
        }
    }
    if (g_gc_owned_str_count > 0) {
        for (size_t b = 0; b < SYNTRA_OWNED_STRING_BUCKETS; b++) {
            for (syntra_owned_string_node_t* node = g_syntra_owned_strings[b]; node; node = node->next) {
                if (node->value && node->byte_size > 0) {
                    uintptr_t base = (uintptr_t)node->value;
                    syntra_gc_span_push_locked(base, base + node->byte_size, node, SYNTRA_SPAN_OWNED_STR);
                }
            }
        }
    }
    syntra_gc_collect_map_spans_locked();
    syntra_gc_spans_sort_locked();
}

#define SYNTRA_GC_MARK_QUEUE_CAP 4096
static uintptr_t g_gc_mark_queue[SYNTRA_GC_MARK_QUEUE_CAP];
static size_t g_gc_mark_q_len = 0;
static int g_gc_mark_overflow = 0;

static void syntra_gc_push_gray_locked(uintptr_t ptr) {
    if (g_gc_mark_q_len < SYNTRA_GC_MARK_QUEUE_CAP) {
        g_gc_mark_queue[g_gc_mark_q_len++] = ptr;
    } else {
        g_gc_mark_overflow = 1;
    }
}

static void syntra_gc_mark_one_ptr_locked(uintptr_t ptr);

static void syntra_gc_enqueue_ptr(uintptr_t ptr) {
    syntra_gc_mark_one_ptr_locked(ptr);
}

static void syntra_gc_scan_object_children_locked(syntra_gc_header_t* curr) {
    curr->flags |= SYNTRA_GC_FLAG_SCANNED;
    uintptr_t obj_start = (uintptr_t)(curr + 1);
    if (curr->flags & SYNTRA_GC_FLAG_TASK) {
        // Scan only task payload pointers — never internal gc_prev/gc_next links or mutex internals.
        syntra_task_gc_scan_children_locked((void*)obj_start);
        return;
    }
    if (curr->flags & SYNTRA_GC_FLAG_CHANNEL) {
        // Scan only queued channel values — never internal gc_next links or mutex/cond internals.
        syntra_channel_gc_scan_children_locked((void*)obj_start);
        return;
    }
    if (curr->flags & (SYNTRA_GC_FLAG_ARENA | SYNTRA_GC_FLAG_MUTEX)) {
        // Arenas are scanned directly via syntra_gc_mark_arenas_locked() without traversing registry_next;
        // Mutex objects hold no Syntra heap references.
        return;
    }
    uintptr_t* fields = (uintptr_t*)obj_start;
    size_t words = curr->size / sizeof(uintptr_t);
    for (size_t i = 0; i < words; i++) {
        syntra_gc_mark_one_ptr_locked(fields[i]);
    }
    if (curr->flags & SYNTRA_GC_FLAG_ARRAY) {
        typedef struct {
            int64_t length;
            int64_t capacity;
            int64_t* elements;
        } temp_array_t;
        temp_array_t* arr = (temp_array_t*)obj_start;
        if (arr->elements) {
            for (int64_t i = 0; i < arr->length; i++) {
                syntra_gc_mark_one_ptr_locked((uintptr_t)arr->elements[i]);
            }
        }
    }
}

static void syntra_gc_mark_one_ptr_locked(uintptr_t ptr) {
    if (ptr < 4096) return;

    // Fast path for 8-byte-aligned exact base pointers (O(1) hash lookup).
    if ((ptr & 7u) == 0) {
        // 1. Managed GC objects & arrays (white -> gray, push once)
        if (g_gc_live_obj_count > 0 && ptr >= g_gc_obj_min_addr && ptr <= g_gc_obj_max_addr) {
            syntra_gc_header_t* curr = *syntra_gc_registry_link_locked((const void*)ptr);
            if (curr && curr->magic == SYNTRA_GC_MAGIC) {
                if (!(curr->flags & SYNTRA_GC_FLAG_MARKED)) {
                    curr->flags |= SYNTRA_GC_FLAG_MARKED;
                    syntra_gc_push_gray_locked(ptr);
                }
                return;
            }
        }

        // 2. Pooled/dynamic Syntra heap strings (leaf: mark in-place, never queued)
        if (g_gc_str_hdr_count > 0 && ptr >= g_gc_str_min_addr && ptr <= g_gc_str_max_addr) {
            syntra_str_hdr_t* str_hdr = *syntra_string_registry_link_locked((const char*)ptr);
            if (str_hdr && str_hdr->magic == SYNTRA_STR_MAGIC) {
                str_hdr->flags |= SYNTRA_STR_FLAG_MARKED;
                return;
            }
        }

        // 3. Owned C heap strings (leaf: mark in-place, never queued)
        if (g_gc_owned_str_count > 0 && ptr >= g_gc_owned_min_addr && ptr <= g_gc_owned_max_addr) {
            size_t ob = syntra_string_registry_bucket((const char*)ptr);
            for (syntra_owned_string_node_t* node = g_syntra_owned_strings[ob]; node; node = node->next) {
                if (node->value == (char*)ptr) {
                    node->marked = 1;
                    return;
                }
            }
        }

        // 4. Managed Maps (white -> gray, push once)
        if (g_gc_live_map_count > 0 && ptr >= g_gc_map_min_addr && ptr <= g_gc_map_max_addr) {
            int mr = syntra_gc_try_mark_map_locked(ptr);
            if (mr == 2) {
                syntra_gc_push_gray_locked(ptr);
                return;
            } else if (mr == 1) {
                return;
            }
        }
    }

    // 5. Interior-pointer fallback (O(log N) binary search over sorted live spans).
    // Protects LLVM/Cranelift LSR/GVN/LICM interior pointers (obj+off, arr->elements+off, str+off).
    if (g_gc_spans_len > 0 && ptr >= g_gc_span_min_addr && ptr < g_gc_span_max_addr) {
        size_t lo = 0;
        size_t hi = g_gc_spans_len;
        while (lo < hi) {
            size_t mid = lo + ((hi - lo) >> 1);
            if (g_gc_spans[mid].start <= ptr) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if (lo > 0) {
            const syntra_gc_span_t* sp = &g_gc_spans[lo - 1];
            if (ptr >= sp->start && ptr < sp->end) {
                if (sp->kind == SYNTRA_SPAN_OBJ) {
                    syntra_gc_header_t* curr = (syntra_gc_header_t*)sp->owner;
                    if (curr && curr->magic == SYNTRA_GC_MAGIC && !(curr->flags & SYNTRA_GC_FLAG_MARKED)) {
                        curr->flags |= SYNTRA_GC_FLAG_MARKED;
                        syntra_gc_push_gray_locked((uintptr_t)(curr + 1));
                    }
                } else if (sp->kind == SYNTRA_SPAN_STR) {
                    syntra_str_hdr_t* sh = (syntra_str_hdr_t*)sp->owner;
                    if (sh && sh->magic == SYNTRA_STR_MAGIC) {
                        sh->flags |= SYNTRA_STR_FLAG_MARKED;
                    }
                } else if (sp->kind == SYNTRA_SPAN_OWNED_STR) {
                    syntra_owned_string_node_t* node = (syntra_owned_string_node_t*)sp->owner;
                    if (node) node->marked = 1;
                } else if (sp->kind == SYNTRA_SPAN_MAP) {
                    uintptr_t mptr = (uintptr_t)sp->owner;
                    if (syntra_gc_try_mark_map_locked(mptr) == 2) {
                        syntra_gc_push_gray_locked(mptr);
                    }
                }
            }
        }
    }
}

static void syntra_gc_drain_worklist_locked(void) {
    for (;;) {
        while (g_gc_mark_q_len > 0) {
            uintptr_t ptr = g_gc_mark_queue[--g_gc_mark_q_len];
            syntra_gc_header_t* curr = *syntra_gc_registry_link_locked((const void*)ptr);
            if (curr && curr->magic == SYNTRA_GC_MAGIC) {
                if ((curr->flags & (SYNTRA_GC_FLAG_MARKED | SYNTRA_GC_FLAG_SCANNED))
                    == SYNTRA_GC_FLAG_MARKED) {
                    syntra_gc_scan_object_children_locked(curr);
                }
                continue;
            }
            (void)syntra_gc_scan_map_if_gray_locked(ptr);
        }
        if (!g_gc_mark_overflow) break;
        g_gc_mark_overflow = 0;
        for (syntra_gc_header_t* h = g_gc_head; h; h = h->next) {
            if (h->magic == SYNTRA_GC_MAGIC
                && (h->flags & (SYNTRA_GC_FLAG_MARKED | SYNTRA_GC_FLAG_SCANNED))
                    == SYNTRA_GC_FLAG_MARKED) {
                syntra_gc_scan_object_children_locked(h);
            }
        }
        syntra_gc_rescan_gray_maps_locked();
        if (g_gc_mark_q_len == 0 && !g_gc_mark_overflow) break;
    }
}

SYNTRA_NO_SANITIZE_ADDR
SYNTRA_NO_SANITIZE_THREAD
static uintptr_t syntra_gc_read_stack_word(const uintptr_t* p) {
    return *(const volatile uintptr_t*)p;
}

SYNTRA_NO_SANITIZE_ADDR
static void syntra_gc_scan_stack_range_locked(uintptr_t low, uintptr_t high) {
    if (low == 0 || high == 0) return;
    if (high < low) {
        uintptr_t tmp = low;
        low = high;
        high = tmp;
    }
    low = (low + 7u) & ~(uintptr_t)7u;
    high = high & ~(uintptr_t)7u;
    if (high - low > 16u * 1024u * 1024u) {
        high = low + (16u * 1024u * 1024u);
    }
    uintptr_t* p = (uintptr_t*)low;
    uintptr_t* end = (uintptr_t*)high;
    while (p < end) {
        syntra_gc_mark_one_ptr_locked(syntra_gc_read_stack_word(p));
        p++;
    }
}

// Thread-local size-classed free-list pool for small GC objects (64B / 128B / 256B).
// Strictly thread-local: zero locks, zero cross-thread races, zeroed before reuse.
#define SYNTRA_OBJ_POOL_CLASSES 3
#define SYNTRA_OBJ_POOL_CAP 64
static __thread syntra_gc_header_t* tl_gc_obj_pool[SYNTRA_OBJ_POOL_CLASSES][SYNTRA_OBJ_POOL_CAP];
static __thread uint32_t tl_gc_obj_pool_len[SYNTRA_OBJ_POOL_CLASSES];

static inline int syntra_gc_obj_pool_class(size_t alloc_sz) {
    if (alloc_sz == 64u) return 0;
    if (alloc_sz == 128u) return 1;
    if (alloc_sz == 256u) return 2;
    return -1;
}

static inline syntra_gc_header_t* syntra_gc_obj_pool_pop(size_t alloc_sz) {
    int cls = syntra_gc_obj_pool_class(alloc_sz);
    if (cls < 0) return NULL;
    uint32_t n = tl_gc_obj_pool_len[cls];
    if (n == 0) return NULL;
    tl_gc_obj_pool_len[cls] = n - 1;
    return tl_gc_obj_pool[cls][n - 1];
}

static inline int syntra_gc_obj_pool_push(syntra_gc_header_t* hdr, size_t alloc_sz) {
    int cls = syntra_gc_obj_pool_class(alloc_sz);
    if (cls < 0) return 0;
    uint32_t n = tl_gc_obj_pool_len[cls];
    if (n >= SYNTRA_OBJ_POOL_CAP) return 0;
    hdr->magic = 0;
    tl_gc_obj_pool[cls][n] = hdr;
    tl_gc_obj_pool_len[cls] = n + 1;
    return 1;
}

static void syntra_gc_drain_thread_local_pools(void) {
    while (tl_str_pool_count > 0) {
        syntra_str_hdr_t* sh = tl_str_pool[--tl_str_pool_count];
        tl_str_pool[tl_str_pool_count] = NULL;
        if (sh) {
            sh->magic = 0;
            free(sh);
        }
    }
    tl_last_str_hdr = NULL;
    for (int cls = 0; cls < SYNTRA_OBJ_POOL_CLASSES; cls++) {
        while (tl_gc_obj_pool_len[cls] > 0) {
            uint32_t idx = --tl_gc_obj_pool_len[cls];
            syntra_gc_header_t* h = tl_gc_obj_pool[cls][idx];
            tl_gc_obj_pool[cls][idx] = NULL;
            if (h) free(h);
        }
    }
    syntra_gc_drain_tl_map_pool();
}

static pthread_mutex_t g_static_slots_lock = PTHREAD_MUTEX_INITIALIZER;
static int64_t* g_static_slots = NULL;
static size_t g_static_slots_cap = 0;

static void syntra_gc_mark_static_slots_locked(void) {
    for (size_t i = 0; i < g_static_slots_cap; i++) {
        syntra_gc_mark_one_ptr_locked((uintptr_t)g_static_slots[i]);
    }
}

int64_t syntra_static_get(int64_t slot_id) {
    if (slot_id < 0) return 0;
    size_t idx = (size_t)slot_id;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_static_slots_lock);
    int64_t val = (idx < g_static_slots_cap) ? g_static_slots[idx] : 0;
    pthread_mutex_unlock(&g_static_slots_lock);
    syntra_gc_rt_lock_exit();
    return val;
}

void syntra_static_set(int64_t slot_id, int64_t val) {
    if (slot_id < 0 || slot_id > 1048576) return;
    size_t idx = (size_t)slot_id;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_static_slots_lock);
    if (idx >= g_static_slots_cap) {
        size_t new_cap = g_static_slots_cap ? g_static_slots_cap : 32;
        while (new_cap <= idx) new_cap *= 2;
        int64_t* grown = (int64_t*)realloc(g_static_slots, new_cap * sizeof(int64_t));
        if (grown) {
            memset(grown + g_static_slots_cap, 0, (new_cap - g_static_slots_cap) * sizeof(int64_t));
            g_static_slots = grown;
            g_static_slots_cap = new_cap;
        }
    }
    if (idx < g_static_slots_cap) {
        g_static_slots[idx] = val;
    }
    pthread_mutex_unlock(&g_static_slots_lock);
    syntra_gc_rt_lock_exit();
}

SYNTRA_NOINLINE
SYNTRA_NO_SANITIZE_ADDR
static void syntra_gc_collect_with_regs(const volatile uintptr_t* reg_words, size_t reg_word_count) {
    syntra_gc_init_stack_base();

    // Deferred free lists (unlinked inside STW, freed safely AFTER threads resume).
    syntra_gc_header_t* dead_objs = NULL;
    syntra_str_hdr_t* dead_strs = NULL;
    syntra_owned_string_node_t* dead_owned = NULL;
    struct syntra_map* dead_maps = NULL;

    // Acquire GC lock. Pre-size interior-pointer span buffer BEFORE pausing sibling threads
    // so zero malloc/realloc calls ever execute inside STW (eliminating malloc-lock deadlocks).
    // If a concurrent allocation burst overflows g_gc_spans during pause ramp-up, resume all
    // threads, grow g_gc_spans outside STW, and retry — never silently drop spans & sweep live objects.
    syntra_gc_lock_acquire(NULL);
    int mt_stw = 0;
    size_t min_needed = 0;
    int spans_ready = 0;
    for (int span_attempt = 0; span_attempt < 3; span_attempt++) {
        size_t est_spans = (__atomic_load_n(&g_gc_live_obj_count, __ATOMIC_RELAXED) * 2u)
            + __atomic_load_n(&g_gc_str_hdr_count, __ATOMIC_RELAXED)
            + __atomic_load_n(&g_gc_owned_str_count, __ATOMIC_RELAXED)
            + (__atomic_load_n(&g_gc_live_map_count, __ATOMIC_RELAXED) * 2u)
            + 1024u;
        if (min_needed > est_spans) est_spans = min_needed;
        if (est_spans > g_gc_spans_cap || !g_gc_spans) {
            size_t new_cap = (est_spans < 1024u) ? 1024u : (est_spans * 2u);
            syntra_gc_span_t* grown = (syntra_gc_span_t*)realloc(
                g_gc_spans,
                new_cap * sizeof(syntra_gc_span_t)
            );
            if (grown) {
                g_gc_spans = grown;
                g_gc_spans_cap = new_cap;
            }
        }

        syntra_gc_stw_pause_all();
        mt_stw = syntra_is_multithreaded();
        if (mt_stw) {
            pthread_mutex_lock(&g_syntra_string_registry_lock);
            syntra_gc_map_registry_lock_if_mt();
        }

        g_gc_mark_q_len = 0;
        g_gc_mark_overflow = 0;
        syntra_gc_build_spans_locked();
        if (!g_gc_span_overflow) {
            spans_ready = 1;
            break;
        }
        min_needed = g_gc_spans_needed + 1024u;
        if (mt_stw) {
            syntra_gc_map_registry_unlock_if_mt();
            pthread_mutex_unlock(&g_syntra_string_registry_lock);
        }
        syntra_gc_stw_resume_all();
    }
    if (!spans_ready) {
        // Fail closed under extreme OOM: skip sweep rather than risking UAF on unindexed interior pointers.
        syntra_gc_lock_release();
        return;
    }

    // 1. Mark thread-local shadow stack roots & active error (collecting thread + all paused siblings)
    if (tl_gc_thread) {
        if (tl_gc_thread->active_error) {
            syntra_gc_mark_one_ptr_locked((uintptr_t)tl_gc_thread->active_error);
        }
        for (size_t i = 0; i < tl_gc_thread->shadow_root_count; i++) {
            if (tl_gc_thread->shadow_roots[i] && *tl_gc_thread->shadow_roots[i]) {
                syntra_gc_mark_one_ptr_locked((uintptr_t)*tl_gc_thread->shadow_roots[i]);
            }
        }
    } else {
        if (tl_fallback_active_error) {
            syntra_gc_mark_one_ptr_locked((uintptr_t)tl_fallback_active_error);
        }
        if (tl_fallback_roots) {
            for (size_t i = 0; i < tl_fallback_root_count; i++) {
                if (tl_fallback_roots[i] && *tl_fallback_roots[i]) {
                    syntra_gc_mark_one_ptr_locked((uintptr_t)*tl_fallback_roots[i]);
                }
            }
        }
    }

    // 2. Conservative register and stack scanning for the collecting thread
    volatile uintptr_t stack_anchor = 0;
    (void)stack_anchor;
    for (size_t i = 0; i < reg_word_count; i++) {
        syntra_gc_mark_one_ptr_locked(reg_words[i]);
    }
    uintptr_t low = (uintptr_t)&stack_anchor;
    void* thread_top = (g_main_thread_init && pthread_equal(pthread_self(), g_main_thread))
        ? g_stack_base
        : (tl_gc_thread ? tl_gc_thread->stack_top : syntra_current_thread_stack_top());
    syntra_gc_scan_stack_range_locked(low, thread_top ? (uintptr_t)thread_top : low);

    // 3. Scan all paused/safe/OS-suspended sibling threads
    if (syntra_is_multithreaded()) {
        syntra_gc_thread_t* self = tl_gc_thread;
        for (syntra_gc_thread_t* t = g_gc_threads; t; t = t->next) {
            if (t == self || __atomic_load_n(&t->dead, __ATOMIC_ACQUIRE) != 0) continue;
            if (t->active_error) {
                syntra_gc_mark_one_ptr_locked((uintptr_t)t->active_error);
            }
            if (t->shadow_roots) {
                for (size_t i = 0; i < t->shadow_root_count; i++) {
                    if (t->shadow_roots[i] && *t->shadow_roots[i]) {
                        syntra_gc_mark_one_ptr_locked((uintptr_t)*t->shadow_roots[i]);
                    }
                }
            }
            if (t->os_suspended) {
                for (size_t i = 0; i < t->os_reg_count; i++) {
                    syntra_gc_mark_one_ptr_locked(t->os_regs[i]);
                }
                syntra_gc_scan_stack_range_locked(t->os_stack_low, (uintptr_t)t->stack_top);
            } else {
                for (size_t i = 0; i < t->saved_reg_count; i++) {
                    syntra_gc_mark_one_ptr_locked(t->saved_regs_raw[i]);
                }
                syntra_gc_scan_stack_range_locked(t->safe_stack_low, (uintptr_t)t->stack_top);
            }
        }
    }

    // 4. Mark active arenas, active tasks, static fields, and queued channel values
    syntra_gc_mark_arenas_locked();
    syntra_gc_mark_active_tasks_locked();
    syntra_gc_mark_active_channels_locked();
    syntra_gc_mark_static_slots_locked();

    // 5. Drain iterative mark worklist to full transitive closure
    syntra_gc_drain_worklist_locked();

    // 6a. Unlink unreachable GC objects & arrays into dead_objs (zero free() calls!)
    syntra_gc_header_t** pcur = &g_gc_head;
    while (*pcur) {
        syntra_gc_header_t* h = *pcur;
        if (h->magic != SYNTRA_GC_MAGIC) {
            pcur = &h->next;
            continue;
        }
        if (!(h->flags & SYNTRA_GC_FLAG_MARKED)) {
            *pcur = h->next;
            if (h->next) {
                h->next->prev = h->prev;
            }
            syntra_gc_registry_remove_locked(h);
            size_t total_freed = h->size + h->external_size;
            syntra_gc_allocated_bytes_sub_locked(total_freed);
            g_gc_total_freed += total_freed;
            h->prev = NULL;
            h->next = dead_objs;
            dead_objs = h;
        } else {
            h->flags &= ~(SYNTRA_GC_FLAG_MARKED | SYNTRA_GC_FLAG_SCANNED);
            pcur = &h->next;
        }
    }

    // 6b. Unlink unreachable heap strings into dead_strs
    size_t swept_str_bytes = 0;
    size_t swept_str_count = 0;
    size_t swept_hdr_count = 0;
    for (size_t b = 0; b < g_syntra_string_registry_cap; b++) {
        syntra_str_hdr_t** slink = &g_syntra_string_registry_table[b];
        while (*slink) {
            syntra_str_hdr_t* sh = *slink;
            if (!(sh->flags & SYNTRA_STR_FLAG_MARKED)) {
                *slink = sh->registry_next;
                sh->registry_next = dead_strs;
                dead_strs = sh;
                swept_str_bytes += sizeof(syntra_str_hdr_t) + (size_t)sh->cap;
                swept_str_count++;
                swept_hdr_count++;
                syntra_string_registry_changed((const char*)(sh + 1));
            } else {
                sh->flags &= ~SYNTRA_STR_FLAG_MARKED;
                slink = &sh->registry_next;
            }
        }
    }
    if (swept_hdr_count > 0) {
        size_t cur_hdr_cnt = __atomic_load_n(&g_gc_str_hdr_count, __ATOMIC_RELAXED);
        size_t next_hdr_cnt = (cur_hdr_cnt >= swept_hdr_count)
            ? (cur_hdr_cnt - swept_hdr_count)
            : 0;
        __atomic_store_n(&g_gc_str_hdr_count, next_hdr_cnt, __ATOMIC_RELAXED);
    }

    // 6c. Unlink unreachable owned C strings into dead_owned
    size_t swept_owned_count = 0;
    if (__atomic_load_n(&g_gc_owned_str_count, __ATOMIC_RELAXED) > 0) {
        for (size_t b = 0; b < SYNTRA_OWNED_STRING_BUCKETS; b++) {
            syntra_owned_string_node_t** olink = &g_syntra_owned_strings[b];
            int bucket_dirty = 0;
            while (*olink) {
                syntra_owned_string_node_t* node = *olink;
                if (!node->marked) {
                    *olink = node->next;
                    node->next = dead_owned;
                    dead_owned = node;
                    swept_str_bytes += node->byte_size;
                    swept_str_count++;
                    swept_owned_count++;
                    bucket_dirty = 1;
                } else {
                    node->marked = 0;
                    olink = &node->next;
                }
            }
            if (bucket_dirty) {
                syntra_string_registry_changed_bucket(b);
            }
        }
        size_t cur_own_cnt = __atomic_load_n(&g_gc_owned_str_count, __ATOMIC_RELAXED);
        size_t next_own_cnt = (cur_own_cnt >= swept_owned_count)
            ? (cur_own_cnt - swept_owned_count)
            : 0;
        __atomic_store_n(&g_gc_owned_str_count, next_own_cnt, __ATOMIC_RELAXED);
    }

    if (swept_str_count > 0) {
        if (syntra_is_multithreaded()) {
            __atomic_add_fetch(&g_gc_str_sweep_epoch, 1, __ATOMIC_RELEASE);
            size_t cur_sb = __atomic_load_n(&g_gc_string_bytes, __ATOMIC_RELAXED);
            size_t next_sb = (cur_sb >= swept_str_bytes) ? (cur_sb - swept_str_bytes) : 0;
            __atomic_store_n(&g_gc_string_bytes, next_sb, __ATOMIC_RELAXED);
            size_t cur_sc = __atomic_load_n(&g_gc_live_string_count, __ATOMIC_RELAXED);
            size_t next_sc = (cur_sc >= swept_str_count) ? (cur_sc - swept_str_count) : 0;
            __atomic_store_n(&g_gc_live_string_count, next_sc, __ATOMIC_RELAXED);
        } else {
            g_gc_str_sweep_epoch++;
            g_gc_string_bytes = (g_gc_string_bytes >= swept_str_bytes)
                ? (g_gc_string_bytes - swept_str_bytes)
                : 0;
            g_gc_live_string_count = (g_gc_live_string_count >= swept_str_count)
                ? (g_gc_live_string_count - swept_str_count)
                : 0;
        }
        g_gc_total_freed += swept_str_bytes;
    }

    // 6d. Unlink unreachable Maps into dead_maps
    size_t swept_map_bytes = 0;
    size_t swept_map_count = 0;
    dead_maps = syntra_gc_sweep_maps_locked(&swept_map_bytes, &swept_map_count);
    if (swept_map_count > 0) {
        syntra_gc_sub_map_bytes(swept_map_bytes, swept_map_count);
        g_gc_total_freed += swept_map_bytes;
    }

    g_gc_collection_count++;

    // Adjust threshold proportionally to total surviving heap (objects + strings + maps)
    size_t total_live = syntra_gc_allocated_bytes_load()
        + (syntra_is_multithreaded() ? __atomic_load_n(&g_gc_string_bytes, __ATOMIC_RELAXED) : g_gc_string_bytes)
        + (syntra_is_multithreaded() ? __atomic_load_n(&g_gc_map_bytes, __ATOMIC_RELAXED) : g_gc_map_bytes);
    size_t new_thresh = (total_live <= SIZE_MAX / 2) ? (total_live * 2) : SIZE_MAX;
    if (new_thresh < g_gc_min_threshold) new_thresh = g_gc_min_threshold;
    syntra_gc_threshold_store_locked(new_thresh);

    // 7. Release registry locks, resume all threads, and release g_gc_lock BEFORE calling free()!
    if (mt_stw) {
        syntra_gc_map_registry_unlock_if_mt();
        pthread_mutex_unlock(&g_syntra_string_registry_lock);
    }
    syntra_gc_stw_resume_all();
    syntra_gc_lock_release();

    // 8. Deferred reclamation safely outside STW (eliminates malloc-lock deadlocks)
    while (dead_objs) {
        syntra_gc_header_t* h = dead_objs;
        dead_objs = h->next;
        if (h->flags & SYNTRA_GC_FLAG_ARRAY) {
            typedef struct {
                int64_t length;
                int64_t capacity;
                int64_t* elements;
            } temp_array_t;
            temp_array_t* arr = (temp_array_t*)(h + 1);
            syntra_json_array_meta_free_for_ptr((const void*)arr);
            if (arr->elements) {
                free(arr->elements);
                arr->elements = NULL;
            }
        } else if (h->flags & SYNTRA_GC_FLAG_TASK) {
            syntra_task_gc_finalize((void*)(h + 1));
        } else if (h->flags & SYNTRA_GC_FLAG_CHANNEL) {
            syntra_channel_gc_finalize((void*)(h + 1));
        } else if (h->flags & SYNTRA_GC_FLAG_ARENA) {
            syntra_arena_gc_finalize((void*)(h + 1));
        } else if (h->flags & SYNTRA_GC_FLAG_MUTEX) {
            syntra_mutex_gc_finalize((void*)(h + 1));
        }
        size_t obj_sz = h->size;
        h->magic = 0;
        if (!syntra_gc_obj_pool_push(h, obj_sz)) {
            free(h);
        }
    }
    while (dead_strs) {
        syntra_str_hdr_t* sh = dead_strs;
        dead_strs = sh->registry_next;
        sh->registry_next = NULL;
        if (tl_last_str_hdr == sh) tl_last_str_hdr = NULL;
        if (!syntra_str_pool_push(sh)) {
            sh->magic = 0;
            free(sh);
        }
    }
    while (dead_owned) {
        syntra_owned_string_node_t* node = dead_owned;
        dead_owned = node->next;
        free(node->value);
        free(node);
    }
    if (dead_maps) {
        syntra_map_sweep_release_deferred(dead_maps);
    }
}

SYNTRA_NOINLINE
SYNTRA_NO_SANITIZE_ADDR
static void syntra_gc_collect_internal(void) {
    uintptr_t regs[16];
    size_t reg_count = syntra_capture_callee_regs(regs);
    syntra_gc_collect_with_regs((const volatile uintptr_t*)regs, reg_count);
}

void syntra_gc_collect(void) {
    if (__builtin_expect(syntra_is_multithreaded(), 0)
        && __atomic_load_n(&g_gc_stw_requested, __ATOMIC_ACQUIRE) != 0) {
        syntra_gc_safepoint_park();
        return;
    }
    syntra_gc_collect_internal();
}

SYNTRA_NOINLINE
static void syntra_gc_maybe_collect_slow(void) {
    if (syntra_is_multithreaded()) {
        if (__builtin_expect(__atomic_load_n(&g_gc_stw_requested, __ATOMIC_ACQUIRE) != 0, 0)) {
            syntra_gc_safepoint_park();
        }
        size_t total = __atomic_load_n(&g_gc_allocated_bytes, __ATOMIC_RELAXED)
            + __atomic_load_n(&g_gc_string_bytes, __ATOMIC_RELAXED)
            + __atomic_load_n(&g_gc_map_bytes, __ATOMIC_RELAXED);
        size_t thresh = __atomic_load_n(&g_gc_threshold, __ATOMIC_RELAXED);
        if (__builtin_expect(total > thresh, 0)) {
            syntra_gc_collect();
        }
        return;
    }
    if (g_gc_allocated_bytes + g_gc_string_bytes + g_gc_map_bytes > g_gc_threshold) {
        syntra_gc_collect();
    }
}

static inline void syntra_gc_maybe_collect_for_pressure(void) {
    if (__builtin_expect(
        syntra_is_multithreaded()
            || (g_gc_allocated_bytes + g_gc_string_bytes + g_gc_map_bytes > g_gc_threshold),
        0
    )) {
        syntra_gc_maybe_collect_slow();
    }
}

void* syntra_alloc(int64_t size) {
    if (size <= 0) size = 8;
    if (size > INT64_MAX - 15 - (int64_t)sizeof(syntra_gc_header_t)) {
        fprintf(stderr, "Syntra fatal: allocation size overflow (%lld)\n", (long long)size);
        abort();
    }
    size_t alloc_sz = (size_t)size;
    alloc_sz = (alloc_sz + 15) & ~15; // 16-byte alignment

    syntra_gc_maybe_collect_for_pressure();

    size_t total_size = sizeof(syntra_gc_header_t) + alloc_sz;
    syntra_gc_header_t* hdr = syntra_gc_obj_pool_pop(alloc_sz);
    if (hdr) {
        memset(hdr, 0, total_size);
    } else {
        hdr = (syntra_gc_header_t*)calloc(1, total_size);
        if (__builtin_expect(!hdr, 0)) {
            syntra_gc_collect();
            hdr = (syntra_gc_header_t*)calloc(1, total_size);
            if (!hdr) {
                return NULL;
            }
        }
    }

    syntra_gc_lock_acquire(NULL);
    if (__builtin_expect(!g_stack_base, 0)) {
        syntra_gc_init_stack_base();
    }

    hdr->magic = SYNTRA_GC_MAGIC;
    hdr->size = alloc_sz;
    hdr->flags = 0;
    hdr->next = g_gc_head;
    hdr->prev = NULL;
    if (g_gc_head) {
        g_gc_head->prev = hdr;
    }
    g_gc_head = hdr;
    syntra_gc_registry_insert_locked(hdr);

    size_t cur_alloc = syntra_gc_allocated_bytes_add_locked(alloc_sz);
    g_gc_total_allocations++;
    if (cur_alloc > g_gc_peak_bytes) {
        g_gc_peak_bytes = cur_alloc;
    }

    syntra_gc_lock_release();
    return (void*)(hdr + 1);
}

int syntra_try_free_pooled_map(void* ptr);
static int syntra_try_free_head_map_fast(void* ptr);

void syntra_free(void* ptr) {
    if (!ptr) return;
    uintptr_t address = (uintptr_t)ptr;
    uintptr_t ascii_start = (uintptr_t)s_ascii_table;
    if (syntra_is_small_int_str((const char*)ptr)
        || (address >= ascii_start && address - ascii_start < sizeof(s_ascii_table))) {
        return;
    }
    if (!syntra_is_multithreaded() && syntra_try_free_head_map_fast(ptr)) return;
    syntra_str_hdr_t* str_hdr = syntra_string_registry_take((const char*)ptr);
    if (str_hdr) {
        if (syntra_str_pool_push(str_hdr)) return;
        str_hdr->magic = 0;
        free(str_hdr);
        return;
    }
    if (syntra_try_free_pooled_map(ptr)) return;
    if (syntra_owned_string_release(ptr)) return;

    syntra_gc_lock_acquire(NULL);
    syntra_gc_header_t** registry_link = syntra_gc_registry_link_locked(ptr);
    syntra_gc_header_t* hdr = *registry_link;
    if (!hdr) {
        syntra_gc_lock_release();
        syntra_set_error("cannot free a pointer not owned by the Syntra runtime");
        return;
    }
    *registry_link = hdr->registry_next;
    hdr->registry_next = NULL;
    if (g_gc_live_obj_count > 0) g_gc_live_obj_count--;
    if (hdr->prev) {
        hdr->prev->next = hdr->next;
    } else if (g_gc_head == hdr) {
        g_gc_head = hdr->next;
    }
    if (hdr->next) {
        hdr->next->prev = hdr->prev;
    }

    uint32_t freed_flags = hdr->flags;
    size_t total_freed = hdr->size + hdr->external_size;
    size_t obj_sz = hdr->size;
    syntra_gc_allocated_bytes_sub_locked(total_freed);
    g_gc_total_freed += total_freed;
    hdr->magic = 0;
    syntra_gc_lock_release();
    if (freed_flags & SYNTRA_GC_FLAG_ARRAY) {
        typedef struct {
            int64_t length;
            int64_t capacity;
            int64_t* elements;
        } temp_array_t;
        temp_array_t* arr = (temp_array_t*)(hdr + 1);
        syntra_json_array_meta_free_for_ptr((const void*)arr);
        if (arr->elements) {
            free(arr->elements);
            arr->elements = NULL;
        }
    } else if (freed_flags & SYNTRA_GC_FLAG_TASK) {
        syntra_task_gc_finalize((void*)(hdr + 1));
    } else if (freed_flags & SYNTRA_GC_FLAG_CHANNEL) {
        syntra_channel_gc_finalize((void*)(hdr + 1));
    } else if (freed_flags & SYNTRA_GC_FLAG_ARENA) {
        syntra_arena_gc_finalize((void*)(hdr + 1));
    } else if (freed_flags & SYNTRA_GC_FLAG_MUTEX) {
        syntra_mutex_gc_finalize((void*)(hdr + 1));
    }
    if (!syntra_gc_obj_pool_push(hdr, obj_sz)) {
        free(hdr);
    }
}

int64_t syntra_memory_allocated_bytes(void) {
    syntra_gc_lock_acquire(NULL);
    int64_t bytes = (int64_t)syntra_gc_allocated_bytes_load();
    syntra_gc_lock_release();
    return bytes;
}

int64_t syntra_gc_live_strings(void) {
    return (int64_t)(syntra_is_multithreaded()
        ? __atomic_load_n(&g_gc_live_string_count, __ATOMIC_RELAXED)
        : g_gc_live_string_count);
}

int64_t syntra_gc_live_maps(void) {
    return (int64_t)(syntra_is_multithreaded()
        ? __atomic_load_n(&g_gc_live_map_count, __ATOMIC_RELAXED)
        : g_gc_live_map_count);
}

int64_t syntra_gc_total_live_bytes(void) {
    syntra_gc_lock_acquire(NULL);
    size_t total = syntra_gc_allocated_bytes_load()
        + (syntra_is_multithreaded() ? __atomic_load_n(&g_gc_string_bytes, __ATOMIC_RELAXED) : g_gc_string_bytes)
        + (syntra_is_multithreaded() ? __atomic_load_n(&g_gc_map_bytes, __ATOMIC_RELAXED) : g_gc_map_bytes);
    syntra_gc_lock_release();
    return (int64_t)total;
}

int64_t syntra_gc_total_collections(void) {
    syntra_gc_lock_acquire(NULL);
    int64_t count = (int64_t)g_gc_collection_count;
    syntra_gc_lock_release();
    return count;
}

void syntra_gc_push_root(void** root_ptr) {
    if (!root_ptr) return;
    syntra_gc_thread_t* t = tl_gc_thread;
    if (t) {
        int mt = syntra_is_multithreaded();
        if (mt) syntra_gc_rt_lock_enter();
        if (t->shadow_root_count >= t->shadow_root_cap) {
            size_t new_cap = t->shadow_root_cap ? (t->shadow_root_cap * 2u) : 64u;
            void*** grown = (void***)realloc(t->shadow_roots, new_cap * sizeof(void**));
            if (!grown) {
                if (mt) syntra_gc_rt_lock_exit();
                return;
            }
            t->shadow_roots = grown;
            t->shadow_root_cap = new_cap;
        }
        t->shadow_roots[t->shadow_root_count] = root_ptr;
        __atomic_store_n(&t->shadow_root_count, t->shadow_root_count + 1u, __ATOMIC_RELEASE);
        if (mt) syntra_gc_rt_lock_exit();
        return;
    }
    syntra_tls_arm_thread_cleanup();
    if (tl_fallback_root_count >= tl_fallback_root_cap) {
        size_t new_cap = tl_fallback_root_cap ? (tl_fallback_root_cap * 2u) : 64u;
        void*** grown = (void***)realloc(tl_fallback_roots, new_cap * sizeof(void**));
        if (!grown) return;
        tl_fallback_roots = grown;
        tl_fallback_root_cap = new_cap;
    }
    tl_fallback_roots[tl_fallback_root_count++] = root_ptr;
}

void syntra_gc_pop_root(void) {
    syntra_gc_thread_t* t = tl_gc_thread;
    if (t) {
        int mt = syntra_is_multithreaded();
        if (mt) syntra_gc_rt_lock_enter();
        if (t->shadow_root_count > 0) {
            __atomic_store_n(&t->shadow_root_count, t->shadow_root_count - 1u, __ATOMIC_RELEASE);
        }
        if (mt) syntra_gc_rt_lock_exit();
        return;
    }
    if (tl_fallback_root_count > 0) tl_fallback_root_count--;
}

void syntra_gc_set_threshold(int64_t threshold_bytes) {
    if (threshold_bytes <= 1024) threshold_bytes = 1024;
    syntra_gc_lock_acquire(NULL);
    syntra_gc_threshold_store_locked((size_t)threshold_bytes);
    g_gc_min_threshold = (size_t)threshold_bytes;
    syntra_gc_lock_release();
}

// ─── Scoped Arena Memory Domain (Specification 02) ───────────────────────────

#define SYNTRA_MAX_ARENA_CAPACITY_BYTES (1024ULL * 1024ULL * 1024ULL)

typedef struct syntra_arena_slab {
    size_t capacity;
    size_t offset;
    uint8_t data[];
} syntra_arena_slab_t;

typedef struct syntra_arena {
    struct syntra_arena* registry_next;
    syntra_arena_slab_t* head;
    size_t max_capacity;
    size_t total_allocated;
    int is_destroyed;
} syntra_arena_t;

static pthread_mutex_t g_arena_lock = PTHREAD_MUTEX_INITIALIZER;
static syntra_arena_t* g_arena_registry = NULL;

static void syntra_gc_mark_arenas_locked(void) {
    int mt = syntra_is_multithreaded();
    if (mt) pthread_mutex_lock(&g_arena_lock);
    for (syntra_arena_t* arena = g_arena_registry; arena; arena = arena->registry_next) {
        if (arena->is_destroyed || !arena->head || arena->head->offset < sizeof(uintptr_t)) {
            continue;
        }
        size_t words = arena->head->offset / sizeof(uintptr_t);
        const uintptr_t* p = (const uintptr_t*)(const void*)arena->head->data;
        for (size_t i = 0; i < words; i++) {
            syntra_gc_mark_one_ptr_locked(p[i]);
        }
    }
    if (mt) pthread_mutex_unlock(&g_arena_lock);
}

static void syntra_arena_gc_finalize(void* arena_ptr) {
    if (!arena_ptr) return;
    syntra_arena_t* arena = (syntra_arena_t*)arena_ptr;
    syntra_arena_slab_t* slab = NULL;
    SYNTRA_LOCK_IF_MT(&g_arena_lock);
    syntra_arena_t** link = &g_arena_registry;
    while (*link && *link != arena) {
        link = &(*link)->registry_next;
    }
    if (*link == arena) {
        *link = arena->registry_next;
        arena->registry_next = NULL;
    }
    slab = arena->head;
    arena->head = NULL;
    arena->total_allocated = 0;
    arena->is_destroyed = 1;
    SYNTRA_UNLOCK_IF_MT(&g_arena_lock);
    if (slab) {
        free(slab);
    }
}

void* syntra_arena_create(int64_t initial_capacity) {
    if (initial_capacity <= 0) {
        syntra_set_error("Arena capacity must be positive");
        return NULL;
    }
    if ((uint64_t)initial_capacity > SYNTRA_MAX_ARENA_CAPACITY_BYTES) {
        syntra_set_error("Arena capacity is out of range");
        return NULL;
    }
    size_t cap = (size_t)initial_capacity;
    syntra_arena_t* arena = (syntra_arena_t*)syntra_alloc((int64_t)sizeof(syntra_arena_t));
    if (!arena) {
        syntra_set_error("Arena allocation failed");
        return NULL;
    }

    syntra_arena_slab_t* slab = (syntra_arena_slab_t*)malloc(sizeof(syntra_arena_slab_t) + cap);
    if (!slab) {
        syntra_free(arena);
        syntra_set_error("Arena slab allocation failed");
        return NULL;
    }
    slab->capacity = cap;
    slab->offset = 0;

    arena->head = slab;
    arena->max_capacity = cap;
    arena->total_allocated = 0;
    arena->is_destroyed = 0;

    syntra_gc_header_t* hdr = ((syntra_gc_header_t*)arena) - 1;
    syntra_gc_lock_acquire(NULL);
    hdr->flags |= SYNTRA_GC_FLAG_ARENA;
    syntra_gc_lock_release();

    SYNTRA_LOCK_IF_MT(&g_arena_lock);
    arena->registry_next = g_arena_registry;
    g_arena_registry = arena;
    SYNTRA_UNLOCK_IF_MT(&g_arena_lock);

    return arena;
}

void* syntra_arena_alloc(void* arena_ptr, int64_t size) {
    if (!arena_ptr) {
        syntra_set_error("Arena is invalid or unavailable");
        return NULL;
    }
    syntra_arena_t* arena = (syntra_arena_t*)arena_ptr;
    if (size > 0 && (uint64_t)size > SIZE_MAX - 7u) {
        syntra_set_error("Arena allocation size overflow");
        return NULL;
    }
    size_t raw_size = (size <= 0) ? 8u : (size_t)size;
    size_t aligned_size = (raw_size + 7u) & ~(size_t)7u;

    SYNTRA_LOCK_IF_MT(&g_arena_lock);
    if (arena->is_destroyed || !arena->head) {
        SYNTRA_UNLOCK_IF_MT(&g_arena_lock);
        syntra_set_error("Cannot allocate in destroyed Arena domain");
        return NULL;
    }
    if (aligned_size > arena->max_capacity - arena->total_allocated) {
        SYNTRA_UNLOCK_IF_MT(&g_arena_lock);
        syntra_set_error("Arena capacity exceeded");
        return NULL;
    }

    syntra_arena_slab_t* curr = arena->head;
    void* ptr = (void*)(curr->data + curr->offset);
    curr->offset += aligned_size;
    arena->total_allocated += aligned_size;
    memset(ptr, 0, aligned_size);
    SYNTRA_UNLOCK_IF_MT(&g_arena_lock);
    return ptr;
}

void syntra_arena_reset(void* arena_ptr) {
    if (!arena_ptr) return;
    syntra_arena_t* arena = (syntra_arena_t*)arena_ptr;
    SYNTRA_LOCK_IF_MT(&g_arena_lock);
    if (!arena->is_destroyed && arena->head) {
        arena->head->offset = 0;
        arena->total_allocated = 0;
    }
    SYNTRA_UNLOCK_IF_MT(&g_arena_lock);
}

void syntra_arena_destroy(void* arena_ptr) {
    syntra_arena_gc_finalize(arena_ptr);
}

int64_t syntra_arena_bytes_allocated(void* arena_ptr) {
    if (!arena_ptr) return 0;
    syntra_arena_t* arena = (syntra_arena_t*)arena_ptr;
    SYNTRA_LOCK_IF_MT(&g_arena_lock);
    int64_t bytes = arena->is_destroyed ? 0 : (int64_t)arena->total_allocated;
    SYNTRA_UNLOCK_IF_MT(&g_arena_lock);
    return bytes;
}

// Array runtime representation
typedef struct {
    int64_t length;
    int64_t capacity;
    int64_t* elements;
} syntra_array_t;

#define SYNTRA_ARRAY_MAX_ELEMENTS INT64_C(16777216)

#ifdef SYNTRA_TESTING
static int g_syntra_force_array_realloc_fail = 0;

void syntra_test_force_array_realloc_fail(int enable) {
    g_syntra_force_array_realloc_fail = enable;
}
#endif

static void syntra_gc_account_external_growth(void* gc_obj, size_t delta_bytes) {
    if (!gc_obj || delta_bytes == 0) return;
    syntra_gc_header_t* hdr = ((syntra_gc_header_t*)gc_obj) - 1;
    syntra_gc_lock_acquire(NULL);
    if (hdr->magic == SYNTRA_GC_MAGIC) {
        hdr->external_size += delta_bytes;
        syntra_gc_allocated_bytes_add_locked(delta_bytes);
    }
    syntra_gc_lock_release();
}

static int syntra_array_reserve(syntra_array_t* arr, int64_t required) {
    if (!arr || required < 0 || required > SYNTRA_ARRAY_MAX_ELEMENTS) {
        syntra_set_error("array size exceeds the supported element limit");
        return 0;
    }
    if (required <= arr->capacity) return 1;

    int64_t old_capacity = arr->capacity;
    int64_t new_capacity = old_capacity > 0 ? old_capacity : 16;
    if (new_capacity > SYNTRA_ARRAY_MAX_ELEMENTS) {
        syntra_set_error("array capacity is invalid");
        return 0;
    }
    while (new_capacity < required) {
        if (new_capacity > SYNTRA_ARRAY_MAX_ELEMENTS / 2) {
            new_capacity = SYNTRA_ARRAY_MAX_ELEMENTS;
        } else {
            new_capacity *= 2;
        }
    }
    if ((uint64_t)new_capacity > (uint64_t)(SIZE_MAX / sizeof(int64_t))) {
        syntra_set_error("array allocation size overflows the platform limit");
        return 0;
    }

    size_t delta_bytes = (new_capacity > old_capacity)
        ? ((size_t)(new_capacity - old_capacity) * sizeof(int64_t))
        : 0;
    if (delta_bytes >= 64 * 1024) {
        syntra_gc_maybe_collect_for_pressure();
    }

    syntra_gc_rt_lock_enter();
#ifdef SYNTRA_TESTING
    int64_t* elements = g_syntra_force_array_realloc_fail
        ? NULL
        : (int64_t*)realloc(arr->elements, (size_t)new_capacity * sizeof(int64_t));
#else
    int64_t* elements = (int64_t*)realloc(
        arr->elements,
        (size_t)new_capacity * sizeof(int64_t)
    );
#endif
    if (!elements) {
        syntra_gc_rt_lock_exit();
        syntra_set_error("array allocation failed");
        return 0;
    }
    if (new_capacity > old_capacity) {
        memset(
            elements + old_capacity,
            0,
            (size_t)(new_capacity - old_capacity) * sizeof(int64_t)
        );
    }
    arr->elements = elements;
    arr->capacity = new_capacity;
    syntra_gc_rt_lock_exit();
    if (delta_bytes > 0) {
        syntra_gc_header_t* hdr = ((syntra_gc_header_t*)arr) - 1;
        syntra_gc_lock_acquire(NULL);
        if (hdr->magic == SYNTRA_GC_MAGIC) {
            hdr->external_size += delta_bytes;
            syntra_gc_allocated_bytes_add_locked(delta_bytes);
        }
        syntra_gc_lock_release();
    }
    return 1;
}

void* syntra_alloc_array(int64_t length) {
    if (length < 0 || length > SYNTRA_ARRAY_MAX_ELEMENTS) {
        syntra_set_error("array length is outside the supported range");
        return NULL;
    }
    int64_t cap = length > 8 && length <= SYNTRA_ARRAY_MAX_ELEMENTS / 2
        ? length * 2
        : (length > 8 ? SYNTRA_ARRAY_MAX_ELEMENTS : 16);
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc(sizeof(syntra_array_t));
    if (!arr) {
        syntra_set_error("array allocation failed");
        return NULL;
    }
    syntra_gc_header_t* hdr = ((syntra_gc_header_t*)arr) - 1;
    hdr->flags |= SYNTRA_GC_FLAG_ARRAY;
    arr->length = length;
    arr->capacity = cap;
    arr->elements = (int64_t*)calloc((size_t)cap, sizeof(int64_t));
    if (!arr->elements) {
        syntra_free(arr);
        syntra_set_error("array element allocation failed");
        return NULL;
    }
    syntra_gc_account_external_growth(arr, (size_t)cap * sizeof(int64_t));
    return arr;
}

int64_t syntra_array_get(void* array_ptr, int64_t index) {
    syntra_gc_tsan_safepoint_poll();
    if (!array_ptr) return 0;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (index < 0 || index >= arr->length || !arr->elements) return 0;
    return arr->elements[index];
}

int64_t syntra_array_get_checked(void* array_ptr, int64_t index) {
    if (!array_ptr) {
        syntra_set_error("cannot read from a null array");
        return 0;
    }
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (index < 0 || index >= arr->length || !arr->elements) {
        char message[160];
        snprintf(
            message,
            sizeof(message),
            "array index %lld is outside length %lld",
            (long long)index,
            (long long)arr->length
        );
        syntra_set_error(message);
        return 0;
    }
    return arr->elements[index];
}

double syntra_array_get_checked_float(void* array_ptr, int64_t index) {
    int64_t bits = syntra_array_get_checked(array_ptr, index);
    double value = 0.0;
    memcpy(&value, &bits, sizeof(value));
    return value;
}

double syntra_array_get_float(void* array_ptr, int64_t index) {
    int64_t bits = syntra_array_get(array_ptr, index);
    double value = 0.0;
    memcpy(&value, &bits, sizeof(value));
    return value;
}

void syntra_array_set(void* array_ptr, int64_t index, int64_t val) {
    syntra_gc_tsan_safepoint_poll();
    if (!array_ptr) {
        syntra_set_error("cannot assign through a null array");
        return;
    }
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (index < 0 || index >= arr->length || !arr->elements) {
        char message[160];
        snprintf(
            message,
            sizeof(message),
            "array index %lld is outside length %lld",
            (long long)index,
            (long long)arr->length
        );
        syntra_set_error(message);
        return;
    }
    arr->elements[index] = val;
}

int64_t syntra_array_push(void* array_ptr, int64_t val) {
    syntra_gc_tsan_safepoint_poll();
    if (!array_ptr) {
        syntra_set_error("cannot append to a null array");
        return 0;
    }
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length >= SYNTRA_ARRAY_MAX_ELEMENTS) {
        char message[160];
        snprintf(
            message,
            sizeof(message),
            "array length %lld (capacity %lld) exceeds the supported element limit",
            (long long)arr->length,
            (long long)arr->capacity
        );
        syntra_set_error(message);
        return 0;
    }
    if (!syntra_array_reserve(arr, arr->length + 1)) return 0;
    arr->elements[arr->length] = val;
    arr->length++;
    syntra_gc_tsan_safepoint_poll();
    return arr->length;
}

int64_t syntra_array_len(void* array_ptr) {
    if (!array_ptr) return 0;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    return arr->length;
}

int64_t syntra_array_min(void* array_ptr) {
    if (!array_ptr) return 0;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length <= 0) return 0;
    int64_t m = arr->elements[0];
    for (int64_t i = 1; i < arr->length; i++) {
        if (arr->elements[i] < m) m = arr->elements[i];
    }
    return m;
}

int64_t syntra_array_max(void* array_ptr) {
    if (!array_ptr) return 0;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length <= 0) return 0;
    int64_t m = arr->elements[0];
    for (int64_t i = 1; i < arr->length; i++) {
        if (arr->elements[i] > m) m = arr->elements[i];
    }
    return m;
}

// Math built-ins
int64_t syntra_math_abs(int64_t x) {
    if (x == INT64_MIN) return INT64_MIN;
    return x < 0 ? -x : x;
}

int64_t syntra_math_min(int64_t a, int64_t b) {
    return a < b ? a : b;
}

int64_t syntra_math_max(int64_t a, int64_t b) {
    return a > b ? a : b;
}

int64_t syntra_math_clamp(int64_t val, int64_t low, int64_t high) {
    if (val < low) return low;
    if (val > high) return high;
    return val;
}

int64_t syntra_math_pow(int64_t base, int64_t exp) {
    if (exp < 0) return 0;
    uint64_t factor = (uint64_t)base;
    uint64_t result = 1;
    while (exp > 0) {
        if ((exp & 1) != 0) result *= factor;
        factor *= factor;
        exp /= 2;
    }
    int64_t signed_result;
    memcpy(&signed_result, &result, sizeof(signed_result));
    return signed_result;
}

int64_t syntra_math_sqrt(int64_t x) {
    if (x <= 0) return 0;
    uint64_t ux = (uint64_t)x;
    uint64_t r = (uint64_t)sqrt((double)ux);
    while (r > 0 && r > ux / r) {
        r--;
    }
    while ((r + 1u) <= ux / (r + 1u)) {
        r++;
    }
    return (int64_t)r;
}

double syntra_array_min_f64(void* array_ptr) {
    if (!array_ptr) return 0.0;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length <= 0) return 0.0;
    double m = 0.0;
    memcpy(&m, &arr->elements[0], sizeof(double));
    if (isnan(m)) return NAN;
    for (int64_t i = 1; i < arr->length; i++) {
        double v = 0.0;
        memcpy(&v, &arr->elements[i], sizeof(double));
        if (isnan(v)) return NAN;
        if (v == 0.0 && m == 0.0) {
            if (signbit(v)) m = v;
        } else if (v < m) {
            m = v;
        }
    }
    return m;
}

double syntra_array_max_f64(void* array_ptr) {
    if (!array_ptr) return 0.0;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length <= 0) return 0.0;
    double m = 0.0;
    memcpy(&m, &arr->elements[0], sizeof(double));
    if (isnan(m)) return NAN;
    for (int64_t i = 1; i < arr->length; i++) {
        double v = 0.0;
        memcpy(&v, &arr->elements[i], sizeof(double));
        if (isnan(v)) return NAN;
        if (v == 0.0 && m == 0.0) {
            if (!signbit(v)) m = v;
        } else if (v > m) {
            m = v;
        }
    }
    return m;
}

double syntra_math_abs_f64(double x) {
    return fabs(x);
}

double syntra_math_min_f64(double a, double b) {
    if (isnan(a) || isnan(b)) return NAN;
    if (a == 0.0 && b == 0.0) return signbit(a) ? a : b;
    return a < b ? a : b;
}

double syntra_math_max_f64(double a, double b) {
    if (isnan(a) || isnan(b)) return NAN;
    if (a == 0.0 && b == 0.0) return signbit(a) ? b : a;
    return a > b ? a : b;
}

double syntra_math_clamp_f64(double val, double low, double high) {
    if (isnan(val) || isnan(low) || isnan(high)) return NAN;
    if (val < low) return low;
    if (val > high) return high;
    return val;
}

double syntra_math_pow_f64(double base, double exp) {
    return pow(base, exp);
}

double syntra_math_sqrt_f64(double x) {
    return sqrt(x);
}

// First-class String Runtime Functions
static size_t syntra_utf8_scalar_width(const unsigned char* bytes, size_t remaining) {
    if (remaining == 0) return 0;
    unsigned char first = bytes[0];
    if (first <= 0x7F) return 1;
    if (first >= 0xC2 && first <= 0xDF) {
        return remaining >= 2 && bytes[1] >= 0x80 && bytes[1] <= 0xBF ? 2 : 0;
    }
    if (first == 0xE0) {
        return remaining >= 3 && bytes[1] >= 0xA0 && bytes[1] <= 0xBF &&
            bytes[2] >= 0x80 && bytes[2] <= 0xBF ? 3 : 0;
    }
    if ((first >= 0xE1 && first <= 0xEC) || (first >= 0xEE && first <= 0xEF)) {
        return remaining >= 3 && bytes[1] >= 0x80 && bytes[1] <= 0xBF &&
            bytes[2] >= 0x80 && bytes[2] <= 0xBF ? 3 : 0;
    }
    if (first == 0xED) {
        return remaining >= 3 && bytes[1] >= 0x80 && bytes[1] <= 0x9F &&
            bytes[2] >= 0x80 && bytes[2] <= 0xBF ? 3 : 0;
    }
    if (first == 0xF0) {
        return remaining >= 4 && bytes[1] >= 0x90 && bytes[1] <= 0xBF &&
            bytes[2] >= 0x80 && bytes[2] <= 0xBF && bytes[3] >= 0x80 && bytes[3] <= 0xBF ? 4 : 0;
    }
    if (first >= 0xF1 && first <= 0xF3) {
        return remaining >= 4 && bytes[1] >= 0x80 && bytes[1] <= 0xBF &&
            bytes[2] >= 0x80 && bytes[2] <= 0xBF && bytes[3] >= 0x80 && bytes[3] <= 0xBF ? 4 : 0;
    }
    if (first == 0xF4) {
        return remaining >= 4 && bytes[1] >= 0x80 && bytes[1] <= 0x8F &&
            bytes[2] >= 0x80 && bytes[2] <= 0xBF && bytes[3] >= 0x80 && bytes[3] <= 0xBF ? 4 : 0;
    }
    return 0;
}

static size_t syntra_utf8_scalar_count(const char* text, size_t* byte_length) {
    if (!text) {
        if (byte_length) *byte_length = 0;
        return 0;
    }
    size_t bytes = syntra_fast_str_len(text);
    size_t count = 0;
    for (size_t offset = 0; offset < bytes; count++) {
        size_t width = syntra_utf8_scalar_width((const unsigned char*)text + offset, bytes - offset);
        if (width == 0) width = 1;
        offset += width;
    }
    if (byte_length) *byte_length = bytes;
    return count;
}

typedef struct {
    const char* text;
    size_t bytes;
    uint64_t bucket_gen;
    int64_t scalar_index;
    size_t offset;
} syntra_utf8_cursor_cache_t;

static __thread syntra_utf8_cursor_cache_t tl_utf8_cursors[4];
static __thread int tl_utf8_cursor_next = 0;

static int syntra_utf8_scalar_bounds(const char* text, int64_t index, size_t* start, size_t* width) {
    if (!text || index < 0) return 0;
    size_t bytes = syntra_fast_str_len(text);
    size_t bucket = syntra_string_registry_bucket(text);
    uint64_t bucket_gen = __atomic_load_n(
        &g_syntra_string_length_cache[bucket].generation,
        __ATOMIC_ACQUIRE
    );
    size_t offset = 0;
    int64_t scalar_index = 0;
    int best_slot = -1;
    for (int i = 0; i < 4; i++) {
        syntra_utf8_cursor_cache_t* c = &tl_utf8_cursors[i];
        if (c->text == text
            && c->bytes == bytes
            && c->bucket_gen == bucket_gen
            && c->scalar_index <= index
            && c->offset <= bytes
            && (best_slot < 0 || c->scalar_index > tl_utf8_cursors[best_slot].scalar_index)) {
            best_slot = i;
        }
    }
    if (best_slot >= 0) {
        offset = tl_utf8_cursors[best_slot].offset;
        scalar_index = tl_utf8_cursors[best_slot].scalar_index;
    }
    while (offset < bytes) {
        size_t scalar_width = syntra_utf8_scalar_width((const unsigned char*)text + offset, bytes - offset);
        if (scalar_width == 0) return 0;
        if (scalar_index == index) {
            int target_slot = best_slot;
            if (target_slot < 0) {
                target_slot = tl_utf8_cursor_next;
                tl_utf8_cursor_next = (tl_utf8_cursor_next + 1) & 3;
            }
            tl_utf8_cursors[target_slot].text = text;
            tl_utf8_cursors[target_slot].bytes = bytes;
            tl_utf8_cursors[target_slot].bucket_gen = bucket_gen;
            tl_utf8_cursors[target_slot].scalar_index = scalar_index;
            tl_utf8_cursors[target_slot].offset = offset;
            *start = offset;
            *width = scalar_width;
            return 1;
        }
        offset += scalar_width;
        scalar_index++;
    }
    return 0;
}

int64_t syntra_str_len(const char* s) {
    if (__builtin_expect(!s || s[0] == '\0', 0)) return 0;
    syntra_str_hdr_t* last = syntra_tl_last_str_get(s);
    if (last && (last->flags & SYNTRA_STR_FLAG_ASCII)) {
        return (int64_t)last->len;
    }
    size_t byte_len = 0;
    if (__builtin_expect(syntra_utf8_probe_ascii(s, &byte_len), 1)) {
        return (int64_t)byte_len;
    }
    return (int64_t)syntra_utf8_scalar_count(s, NULL);
}

int64_t syntra_str_scalar_len(const char* s) {
    return syntra_str_len(s);
}

int64_t syntra_str_byte_len(const char* s) {
    if (__builtin_expect(!s || s[0] == '\0', 0)) return 0;
    syntra_str_hdr_t* last = syntra_tl_last_str_get(s);
    if (last) {
        return (int64_t)last->len;
    }
    if (syntra_is_small_int_str(s)) {
        return (int64_t)syntra_small_int_str_len(s);
    }
    size_t cached = 0;
    if (syntra_string_length_cache_try_hit(s, &cached)) {
        return (int64_t)cached;
    }
    return (int64_t)strlen(s);
}

int64_t syntra_str_is_empty(const char* s) {
    return (!s || s[0] == '\0') ? 1 : 0;
}

int64_t syntra_str_contains(const char* s, const char* sub) {
    if (!s || !sub) return 0;
    return strstr(s, sub) != NULL ? 1 : 0;
}

int64_t syntra_str_index_of(const char* s, const char* sub) {
    if (!s || !sub) return -1;
    const char* pos = strstr(s, sub);
    if (!pos) return -1;
    size_t byte_off = (size_t)(pos - s);
    size_t byte_len = 0;
    if (syntra_utf8_probe_ascii(s, &byte_len)) {
        return (int64_t)byte_off;
    }
    int64_t scalar_idx = 0;
    size_t i = 0;
    while (i < byte_off) {
        if (((unsigned char)s[i] & 0xC0u) != 0x80u) {
            scalar_idx++;
        }
        i++;
    }
    return scalar_idx;
}

int64_t syntra_str_starts_with(const char* s, const char* prefix) {
    if (!s || !prefix) return 0;
    size_t lp = strlen(prefix);
    return (strncmp(s, prefix, lp) == 0) ? 1 : 0;
}

int64_t syntra_str_ends_with(const char* s, const char* suffix) {
    if (!s || !suffix) return 0;
    size_t ls = strlen(s);
    size_t lsub = strlen(suffix);
    if (lsub > ls) return 0;
    return (strcmp(s + ls - lsub, suffix) == 0) ? 1 : 0;
}

// Auto-generated from rustc stdlib char::to_uppercase / to_lowercase for 100% parity.
typedef struct { uint32_t cp; uint8_t len; uint8_t utf8[7]; } syntra_case_map_t;
typedef struct { uint32_t start; uint32_t end; } syntra_cp_range_t;
static const syntra_case_map_t SYNTRA_UNICODE_UPPER[1526] = {
    { 0x00B5u, 2u, {0xce,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x00DFu, 2u, {0x53,0x53,0x00,0x00,0x00,0x00,0x00} }, { 0x00E0u, 2u, {0xc3,0x80,0x00,0x00,0x00,0x00,0x00} },
    { 0x00E1u, 2u, {0xc3,0x81,0x00,0x00,0x00,0x00,0x00} }, { 0x00E2u, 2u, {0xc3,0x82,0x00,0x00,0x00,0x00,0x00} }, { 0x00E3u, 2u, {0xc3,0x83,0x00,0x00,0x00,0x00,0x00} },
    { 0x00E4u, 2u, {0xc3,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x00E5u, 2u, {0xc3,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x00E6u, 2u, {0xc3,0x86,0x00,0x00,0x00,0x00,0x00} },
    { 0x00E7u, 2u, {0xc3,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x00E8u, 2u, {0xc3,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x00E9u, 2u, {0xc3,0x89,0x00,0x00,0x00,0x00,0x00} },
    { 0x00EAu, 2u, {0xc3,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x00EBu, 2u, {0xc3,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x00ECu, 2u, {0xc3,0x8c,0x00,0x00,0x00,0x00,0x00} },
    { 0x00EDu, 2u, {0xc3,0x8d,0x00,0x00,0x00,0x00,0x00} }, { 0x00EEu, 2u, {0xc3,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x00EFu, 2u, {0xc3,0x8f,0x00,0x00,0x00,0x00,0x00} },
    { 0x00F0u, 2u, {0xc3,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x00F1u, 2u, {0xc3,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x00F2u, 2u, {0xc3,0x92,0x00,0x00,0x00,0x00,0x00} },
    { 0x00F3u, 2u, {0xc3,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x00F4u, 2u, {0xc3,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x00F5u, 2u, {0xc3,0x95,0x00,0x00,0x00,0x00,0x00} },
    { 0x00F6u, 2u, {0xc3,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x00F8u, 2u, {0xc3,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x00F9u, 2u, {0xc3,0x99,0x00,0x00,0x00,0x00,0x00} },
    { 0x00FAu, 2u, {0xc3,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x00FBu, 2u, {0xc3,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x00FCu, 2u, {0xc3,0x9c,0x00,0x00,0x00,0x00,0x00} },
    { 0x00FDu, 2u, {0xc3,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x00FEu, 2u, {0xc3,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x00FFu, 2u, {0xc5,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x0101u, 2u, {0xc4,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0103u, 2u, {0xc4,0x82,0x00,0x00,0x00,0x00,0x00} }, { 0x0105u, 2u, {0xc4,0x84,0x00,0x00,0x00,0x00,0x00} },
    { 0x0107u, 2u, {0xc4,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0109u, 2u, {0xc4,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x010Bu, 2u, {0xc4,0x8a,0x00,0x00,0x00,0x00,0x00} },
    { 0x010Du, 2u, {0xc4,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x010Fu, 2u, {0xc4,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x0111u, 2u, {0xc4,0x90,0x00,0x00,0x00,0x00,0x00} },
    { 0x0113u, 2u, {0xc4,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x0115u, 2u, {0xc4,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x0117u, 2u, {0xc4,0x96,0x00,0x00,0x00,0x00,0x00} },
    { 0x0119u, 2u, {0xc4,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x011Bu, 2u, {0xc4,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x011Du, 2u, {0xc4,0x9c,0x00,0x00,0x00,0x00,0x00} },
    { 0x011Fu, 2u, {0xc4,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x0121u, 2u, {0xc4,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x0123u, 2u, {0xc4,0xa2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0125u, 2u, {0xc4,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x0127u, 2u, {0xc4,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x0129u, 2u, {0xc4,0xa8,0x00,0x00,0x00,0x00,0x00} },
    { 0x012Bu, 2u, {0xc4,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x012Du, 2u, {0xc4,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x012Fu, 2u, {0xc4,0xae,0x00,0x00,0x00,0x00,0x00} },
    { 0x0131u, 1u, {0x49,0x00,0x00,0x00,0x00,0x00,0x00} }, { 0x0133u, 2u, {0xc4,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x0135u, 2u, {0xc4,0xb4,0x00,0x00,0x00,0x00,0x00} },
    { 0x0137u, 2u, {0xc4,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x013Au, 2u, {0xc4,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x013Cu, 2u, {0xc4,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x013Eu, 2u, {0xc4,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x0140u, 2u, {0xc4,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x0142u, 2u, {0xc5,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x0144u, 2u, {0xc5,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0146u, 2u, {0xc5,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x0148u, 2u, {0xc5,0x87,0x00,0x00,0x00,0x00,0x00} },
    { 0x0149u, 3u, {0xca,0xbc,0x4e,0x00,0x00,0x00,0x00} }, { 0x014Bu, 2u, {0xc5,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x014Du, 2u, {0xc5,0x8c,0x00,0x00,0x00,0x00,0x00} },
    { 0x014Fu, 2u, {0xc5,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x0151u, 2u, {0xc5,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x0153u, 2u, {0xc5,0x92,0x00,0x00,0x00,0x00,0x00} },
    { 0x0155u, 2u, {0xc5,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x0157u, 2u, {0xc5,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x0159u, 2u, {0xc5,0x98,0x00,0x00,0x00,0x00,0x00} },
    { 0x015Bu, 2u, {0xc5,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x015Du, 2u, {0xc5,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x015Fu, 2u, {0xc5,0x9e,0x00,0x00,0x00,0x00,0x00} },
    { 0x0161u, 2u, {0xc5,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x0163u, 2u, {0xc5,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x0165u, 2u, {0xc5,0xa4,0x00,0x00,0x00,0x00,0x00} },
    { 0x0167u, 2u, {0xc5,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x0169u, 2u, {0xc5,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x016Bu, 2u, {0xc5,0xaa,0x00,0x00,0x00,0x00,0x00} },
    { 0x016Du, 2u, {0xc5,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x016Fu, 2u, {0xc5,0xae,0x00,0x00,0x00,0x00,0x00} }, { 0x0171u, 2u, {0xc5,0xb0,0x00,0x00,0x00,0x00,0x00} },
    { 0x0173u, 2u, {0xc5,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x0175u, 2u, {0xc5,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x0177u, 2u, {0xc5,0xb6,0x00,0x00,0x00,0x00,0x00} },
    { 0x017Au, 2u, {0xc5,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x017Cu, 2u, {0xc5,0xbb,0x00,0x00,0x00,0x00,0x00} }, { 0x017Eu, 2u, {0xc5,0xbd,0x00,0x00,0x00,0x00,0x00} },
    { 0x017Fu, 1u, {0x53,0x00,0x00,0x00,0x00,0x00,0x00} }, { 0x0180u, 2u, {0xc9,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0183u, 2u, {0xc6,0x82,0x00,0x00,0x00,0x00,0x00} },
    { 0x0185u, 2u, {0xc6,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x0188u, 2u, {0xc6,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x018Cu, 2u, {0xc6,0x8b,0x00,0x00,0x00,0x00,0x00} },
    { 0x0192u, 2u, {0xc6,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x0195u, 2u, {0xc7,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x0199u, 2u, {0xc6,0x98,0x00,0x00,0x00,0x00,0x00} },
    { 0x019Au, 2u, {0xc8,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x019Bu, 3u, {0xea,0x9f,0x9c,0x00,0x00,0x00,0x00} }, { 0x019Eu, 2u, {0xc8,0xa0,0x00,0x00,0x00,0x00,0x00} },
    { 0x01A1u, 2u, {0xc6,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x01A3u, 2u, {0xc6,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x01A5u, 2u, {0xc6,0xa4,0x00,0x00,0x00,0x00,0x00} },
    { 0x01A8u, 2u, {0xc6,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x01ADu, 2u, {0xc6,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x01B0u, 2u, {0xc6,0xaf,0x00,0x00,0x00,0x00,0x00} },
    { 0x01B4u, 2u, {0xc6,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x01B6u, 2u, {0xc6,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x01B9u, 2u, {0xc6,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x01BDu, 2u, {0xc6,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x01BFu, 2u, {0xc7,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x01C5u, 2u, {0xc7,0x84,0x00,0x00,0x00,0x00,0x00} },
    { 0x01C6u, 2u, {0xc7,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x01C8u, 2u, {0xc7,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x01C9u, 2u, {0xc7,0x87,0x00,0x00,0x00,0x00,0x00} },
    { 0x01CBu, 2u, {0xc7,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x01CCu, 2u, {0xc7,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x01CEu, 2u, {0xc7,0x8d,0x00,0x00,0x00,0x00,0x00} },
    { 0x01D0u, 2u, {0xc7,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x01D2u, 2u, {0xc7,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x01D4u, 2u, {0xc7,0x93,0x00,0x00,0x00,0x00,0x00} },
    { 0x01D6u, 2u, {0xc7,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x01D8u, 2u, {0xc7,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x01DAu, 2u, {0xc7,0x99,0x00,0x00,0x00,0x00,0x00} },
    { 0x01DCu, 2u, {0xc7,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x01DDu, 2u, {0xc6,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x01DFu, 2u, {0xc7,0x9e,0x00,0x00,0x00,0x00,0x00} },
    { 0x01E1u, 2u, {0xc7,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x01E3u, 2u, {0xc7,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x01E5u, 2u, {0xc7,0xa4,0x00,0x00,0x00,0x00,0x00} },
    { 0x01E7u, 2u, {0xc7,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x01E9u, 2u, {0xc7,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x01EBu, 2u, {0xc7,0xaa,0x00,0x00,0x00,0x00,0x00} },
    { 0x01EDu, 2u, {0xc7,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x01EFu, 2u, {0xc7,0xae,0x00,0x00,0x00,0x00,0x00} }, { 0x01F0u, 3u, {0x4a,0xcc,0x8c,0x00,0x00,0x00,0x00} },
    { 0x01F2u, 2u, {0xc7,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x01F3u, 2u, {0xc7,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x01F5u, 2u, {0xc7,0xb4,0x00,0x00,0x00,0x00,0x00} },
    { 0x01F9u, 2u, {0xc7,0xb8,0x00,0x00,0x00,0x00,0x00} }, { 0x01FBu, 2u, {0xc7,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x01FDu, 2u, {0xc7,0xbc,0x00,0x00,0x00,0x00,0x00} },
    { 0x01FFu, 2u, {0xc7,0xbe,0x00,0x00,0x00,0x00,0x00} }, { 0x0201u, 2u, {0xc8,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0203u, 2u, {0xc8,0x82,0x00,0x00,0x00,0x00,0x00} },
    { 0x0205u, 2u, {0xc8,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x0207u, 2u, {0xc8,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0209u, 2u, {0xc8,0x88,0x00,0x00,0x00,0x00,0x00} },
    { 0x020Bu, 2u, {0xc8,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x020Du, 2u, {0xc8,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x020Fu, 2u, {0xc8,0x8e,0x00,0x00,0x00,0x00,0x00} },
    { 0x0211u, 2u, {0xc8,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x0213u, 2u, {0xc8,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x0215u, 2u, {0xc8,0x94,0x00,0x00,0x00,0x00,0x00} },
    { 0x0217u, 2u, {0xc8,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x0219u, 2u, {0xc8,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x021Bu, 2u, {0xc8,0x9a,0x00,0x00,0x00,0x00,0x00} },
    { 0x021Du, 2u, {0xc8,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x021Fu, 2u, {0xc8,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x0223u, 2u, {0xc8,0xa2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0225u, 2u, {0xc8,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x0227u, 2u, {0xc8,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x0229u, 2u, {0xc8,0xa8,0x00,0x00,0x00,0x00,0x00} },
    { 0x022Bu, 2u, {0xc8,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x022Du, 2u, {0xc8,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x022Fu, 2u, {0xc8,0xae,0x00,0x00,0x00,0x00,0x00} },
    { 0x0231u, 2u, {0xc8,0xb0,0x00,0x00,0x00,0x00,0x00} }, { 0x0233u, 2u, {0xc8,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x023Cu, 2u, {0xc8,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x023Fu, 3u, {0xe2,0xb1,0xbe,0x00,0x00,0x00,0x00} }, { 0x0240u, 3u, {0xe2,0xb1,0xbf,0x00,0x00,0x00,0x00} }, { 0x0242u, 2u, {0xc9,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x0247u, 2u, {0xc9,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0249u, 2u, {0xc9,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x024Bu, 2u, {0xc9,0x8a,0x00,0x00,0x00,0x00,0x00} },
    { 0x024Du, 2u, {0xc9,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x024Fu, 2u, {0xc9,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x0250u, 3u, {0xe2,0xb1,0xaf,0x00,0x00,0x00,0x00} },
    { 0x0251u, 3u, {0xe2,0xb1,0xad,0x00,0x00,0x00,0x00} }, { 0x0252u, 3u, {0xe2,0xb1,0xb0,0x00,0x00,0x00,0x00} }, { 0x0253u, 2u, {0xc6,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x0254u, 2u, {0xc6,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0256u, 2u, {0xc6,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x0257u, 2u, {0xc6,0x8a,0x00,0x00,0x00,0x00,0x00} },
    { 0x0259u, 2u, {0xc6,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x025Bu, 2u, {0xc6,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x025Cu, 3u, {0xea,0x9e,0xab,0x00,0x00,0x00,0x00} },
    { 0x0260u, 2u, {0xc6,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x0261u, 3u, {0xea,0x9e,0xac,0x00,0x00,0x00,0x00} }, { 0x0263u, 2u, {0xc6,0x94,0x00,0x00,0x00,0x00,0x00} },
    { 0x0264u, 3u, {0xea,0x9f,0x8b,0x00,0x00,0x00,0x00} }, { 0x0265u, 3u, {0xea,0x9e,0x8d,0x00,0x00,0x00,0x00} }, { 0x0266u, 3u, {0xea,0x9e,0xaa,0x00,0x00,0x00,0x00} },
    { 0x0268u, 2u, {0xc6,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x0269u, 2u, {0xc6,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x026Au, 3u, {0xea,0x9e,0xae,0x00,0x00,0x00,0x00} },
    { 0x026Bu, 3u, {0xe2,0xb1,0xa2,0x00,0x00,0x00,0x00} }, { 0x026Cu, 3u, {0xea,0x9e,0xad,0x00,0x00,0x00,0x00} }, { 0x026Fu, 2u, {0xc6,0x9c,0x00,0x00,0x00,0x00,0x00} },
    { 0x0271u, 3u, {0xe2,0xb1,0xae,0x00,0x00,0x00,0x00} }, { 0x0272u, 2u, {0xc6,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x0275u, 2u, {0xc6,0x9f,0x00,0x00,0x00,0x00,0x00} },
    { 0x027Du, 3u, {0xe2,0xb1,0xa4,0x00,0x00,0x00,0x00} }, { 0x0280u, 2u, {0xc6,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x0282u, 3u, {0xea,0x9f,0x85,0x00,0x00,0x00,0x00} },
    { 0x0283u, 2u, {0xc6,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x0287u, 3u, {0xea,0x9e,0xb1,0x00,0x00,0x00,0x00} }, { 0x0288u, 2u, {0xc6,0xae,0x00,0x00,0x00,0x00,0x00} },
    { 0x0289u, 2u, {0xc9,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x028Au, 2u, {0xc6,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x028Bu, 2u, {0xc6,0xb2,0x00,0x00,0x00,0x00,0x00} },
    { 0x028Cu, 2u, {0xc9,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x0292u, 2u, {0xc6,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x029Du, 3u, {0xea,0x9e,0xb2,0x00,0x00,0x00,0x00} },
    { 0x029Eu, 3u, {0xea,0x9e,0xb0,0x00,0x00,0x00,0x00} }, { 0x0345u, 2u, {0xce,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x0371u, 2u, {0xcd,0xb0,0x00,0x00,0x00,0x00,0x00} },
    { 0x0373u, 2u, {0xcd,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x0377u, 2u, {0xcd,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x037Bu, 2u, {0xcf,0xbd,0x00,0x00,0x00,0x00,0x00} },
    { 0x037Cu, 2u, {0xcf,0xbe,0x00,0x00,0x00,0x00,0x00} }, { 0x037Du, 2u, {0xcf,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x0390u, 6u, {0xce,0x99,0xcc,0x88,0xcc,0x81,0x00} },
    { 0x03ACu, 2u, {0xce,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x03ADu, 2u, {0xce,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x03AEu, 2u, {0xce,0x89,0x00,0x00,0x00,0x00,0x00} },
    { 0x03AFu, 2u, {0xce,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x03B0u, 6u, {0xce,0xa5,0xcc,0x88,0xcc,0x81,0x00} }, { 0x03B1u, 2u, {0xce,0x91,0x00,0x00,0x00,0x00,0x00} },
    { 0x03B2u, 2u, {0xce,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x03B3u, 2u, {0xce,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x03B4u, 2u, {0xce,0x94,0x00,0x00,0x00,0x00,0x00} },
    { 0x03B5u, 2u, {0xce,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x03B6u, 2u, {0xce,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x03B7u, 2u, {0xce,0x97,0x00,0x00,0x00,0x00,0x00} },
    { 0x03B8u, 2u, {0xce,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x03B9u, 2u, {0xce,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x03BAu, 2u, {0xce,0x9a,0x00,0x00,0x00,0x00,0x00} },
    { 0x03BBu, 2u, {0xce,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x03BCu, 2u, {0xce,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x03BDu, 2u, {0xce,0x9d,0x00,0x00,0x00,0x00,0x00} },
    { 0x03BEu, 2u, {0xce,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x03BFu, 2u, {0xce,0x9f,0x00,0x00,0x00,0x00,0x00} }, { 0x03C0u, 2u, {0xce,0xa0,0x00,0x00,0x00,0x00,0x00} },
    { 0x03C1u, 2u, {0xce,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x03C2u, 2u, {0xce,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x03C3u, 2u, {0xce,0xa3,0x00,0x00,0x00,0x00,0x00} },
    { 0x03C4u, 2u, {0xce,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x03C5u, 2u, {0xce,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x03C6u, 2u, {0xce,0xa6,0x00,0x00,0x00,0x00,0x00} },
    { 0x03C7u, 2u, {0xce,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x03C8u, 2u, {0xce,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x03C9u, 2u, {0xce,0xa9,0x00,0x00,0x00,0x00,0x00} },
    { 0x03CAu, 2u, {0xce,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x03CBu, 2u, {0xce,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x03CCu, 2u, {0xce,0x8c,0x00,0x00,0x00,0x00,0x00} },
    { 0x03CDu, 2u, {0xce,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x03CEu, 2u, {0xce,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x03D0u, 2u, {0xce,0x92,0x00,0x00,0x00,0x00,0x00} },
    { 0x03D1u, 2u, {0xce,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x03D5u, 2u, {0xce,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x03D6u, 2u, {0xce,0xa0,0x00,0x00,0x00,0x00,0x00} },
    { 0x03D7u, 2u, {0xcf,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x03D9u, 2u, {0xcf,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x03DBu, 2u, {0xcf,0x9a,0x00,0x00,0x00,0x00,0x00} },
    { 0x03DDu, 2u, {0xcf,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x03DFu, 2u, {0xcf,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x03E1u, 2u, {0xcf,0xa0,0x00,0x00,0x00,0x00,0x00} },
    { 0x03E3u, 2u, {0xcf,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x03E5u, 2u, {0xcf,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x03E7u, 2u, {0xcf,0xa6,0x00,0x00,0x00,0x00,0x00} },
    { 0x03E9u, 2u, {0xcf,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x03EBu, 2u, {0xcf,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x03EDu, 2u, {0xcf,0xac,0x00,0x00,0x00,0x00,0x00} },
    { 0x03EFu, 2u, {0xcf,0xae,0x00,0x00,0x00,0x00,0x00} }, { 0x03F0u, 2u, {0xce,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x03F1u, 2u, {0xce,0xa1,0x00,0x00,0x00,0x00,0x00} },
    { 0x03F2u, 2u, {0xcf,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x03F3u, 2u, {0xcd,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x03F5u, 2u, {0xce,0x95,0x00,0x00,0x00,0x00,0x00} },
    { 0x03F8u, 2u, {0xcf,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x03FBu, 2u, {0xcf,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x0430u, 2u, {0xd0,0x90,0x00,0x00,0x00,0x00,0x00} },
    { 0x0431u, 2u, {0xd0,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x0432u, 2u, {0xd0,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x0433u, 2u, {0xd0,0x93,0x00,0x00,0x00,0x00,0x00} },
    { 0x0434u, 2u, {0xd0,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x0435u, 2u, {0xd0,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x0436u, 2u, {0xd0,0x96,0x00,0x00,0x00,0x00,0x00} },
    { 0x0437u, 2u, {0xd0,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x0438u, 2u, {0xd0,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x0439u, 2u, {0xd0,0x99,0x00,0x00,0x00,0x00,0x00} },
    { 0x043Au, 2u, {0xd0,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x043Bu, 2u, {0xd0,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x043Cu, 2u, {0xd0,0x9c,0x00,0x00,0x00,0x00,0x00} },
    { 0x043Du, 2u, {0xd0,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x043Eu, 2u, {0xd0,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x043Fu, 2u, {0xd0,0x9f,0x00,0x00,0x00,0x00,0x00} },
    { 0x0440u, 2u, {0xd0,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x0441u, 2u, {0xd0,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x0442u, 2u, {0xd0,0xa2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0443u, 2u, {0xd0,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x0444u, 2u, {0xd0,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x0445u, 2u, {0xd0,0xa5,0x00,0x00,0x00,0x00,0x00} },
    { 0x0446u, 2u, {0xd0,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x0447u, 2u, {0xd0,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x0448u, 2u, {0xd0,0xa8,0x00,0x00,0x00,0x00,0x00} },
    { 0x0449u, 2u, {0xd0,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x044Au, 2u, {0xd0,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x044Bu, 2u, {0xd0,0xab,0x00,0x00,0x00,0x00,0x00} },
    { 0x044Cu, 2u, {0xd0,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x044Du, 2u, {0xd0,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x044Eu, 2u, {0xd0,0xae,0x00,0x00,0x00,0x00,0x00} },
    { 0x044Fu, 2u, {0xd0,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x0450u, 2u, {0xd0,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0451u, 2u, {0xd0,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x0452u, 2u, {0xd0,0x82,0x00,0x00,0x00,0x00,0x00} }, { 0x0453u, 2u, {0xd0,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0454u, 2u, {0xd0,0x84,0x00,0x00,0x00,0x00,0x00} },
    { 0x0455u, 2u, {0xd0,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x0456u, 2u, {0xd0,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0457u, 2u, {0xd0,0x87,0x00,0x00,0x00,0x00,0x00} },
    { 0x0458u, 2u, {0xd0,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x0459u, 2u, {0xd0,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x045Au, 2u, {0xd0,0x8a,0x00,0x00,0x00,0x00,0x00} },
    { 0x045Bu, 2u, {0xd0,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x045Cu, 2u, {0xd0,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x045Du, 2u, {0xd0,0x8d,0x00,0x00,0x00,0x00,0x00} },
    { 0x045Eu, 2u, {0xd0,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x045Fu, 2u, {0xd0,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0461u, 2u, {0xd1,0xa0,0x00,0x00,0x00,0x00,0x00} },
    { 0x0463u, 2u, {0xd1,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x0465u, 2u, {0xd1,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x0467u, 2u, {0xd1,0xa6,0x00,0x00,0x00,0x00,0x00} },
    { 0x0469u, 2u, {0xd1,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x046Bu, 2u, {0xd1,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x046Du, 2u, {0xd1,0xac,0x00,0x00,0x00,0x00,0x00} },
    { 0x046Fu, 2u, {0xd1,0xae,0x00,0x00,0x00,0x00,0x00} }, { 0x0471u, 2u, {0xd1,0xb0,0x00,0x00,0x00,0x00,0x00} }, { 0x0473u, 2u, {0xd1,0xb2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0475u, 2u, {0xd1,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x0477u, 2u, {0xd1,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x0479u, 2u, {0xd1,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x047Bu, 2u, {0xd1,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x047Du, 2u, {0xd1,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x047Fu, 2u, {0xd1,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x0481u, 2u, {0xd2,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x048Bu, 2u, {0xd2,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x048Du, 2u, {0xd2,0x8c,0x00,0x00,0x00,0x00,0x00} },
    { 0x048Fu, 2u, {0xd2,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x0491u, 2u, {0xd2,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x0493u, 2u, {0xd2,0x92,0x00,0x00,0x00,0x00,0x00} },
    { 0x0495u, 2u, {0xd2,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x0497u, 2u, {0xd2,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x0499u, 2u, {0xd2,0x98,0x00,0x00,0x00,0x00,0x00} },
    { 0x049Bu, 2u, {0xd2,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x049Du, 2u, {0xd2,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x049Fu, 2u, {0xd2,0x9e,0x00,0x00,0x00,0x00,0x00} },
    { 0x04A1u, 2u, {0xd2,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x04A3u, 2u, {0xd2,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x04A5u, 2u, {0xd2,0xa4,0x00,0x00,0x00,0x00,0x00} },
    { 0x04A7u, 2u, {0xd2,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x04A9u, 2u, {0xd2,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x04ABu, 2u, {0xd2,0xaa,0x00,0x00,0x00,0x00,0x00} },
    { 0x04ADu, 2u, {0xd2,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x04AFu, 2u, {0xd2,0xae,0x00,0x00,0x00,0x00,0x00} }, { 0x04B1u, 2u, {0xd2,0xb0,0x00,0x00,0x00,0x00,0x00} },
    { 0x04B3u, 2u, {0xd2,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x04B5u, 2u, {0xd2,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x04B7u, 2u, {0xd2,0xb6,0x00,0x00,0x00,0x00,0x00} },
    { 0x04B9u, 2u, {0xd2,0xb8,0x00,0x00,0x00,0x00,0x00} }, { 0x04BBu, 2u, {0xd2,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x04BDu, 2u, {0xd2,0xbc,0x00,0x00,0x00,0x00,0x00} },
    { 0x04BFu, 2u, {0xd2,0xbe,0x00,0x00,0x00,0x00,0x00} }, { 0x04C2u, 2u, {0xd3,0x81,0x00,0x00,0x00,0x00,0x00} }, { 0x04C4u, 2u, {0xd3,0x83,0x00,0x00,0x00,0x00,0x00} },
    { 0x04C6u, 2u, {0xd3,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x04C8u, 2u, {0xd3,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x04CAu, 2u, {0xd3,0x89,0x00,0x00,0x00,0x00,0x00} },
    { 0x04CCu, 2u, {0xd3,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x04CEu, 2u, {0xd3,0x8d,0x00,0x00,0x00,0x00,0x00} }, { 0x04CFu, 2u, {0xd3,0x80,0x00,0x00,0x00,0x00,0x00} },
    { 0x04D1u, 2u, {0xd3,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x04D3u, 2u, {0xd3,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x04D5u, 2u, {0xd3,0x94,0x00,0x00,0x00,0x00,0x00} },
    { 0x04D7u, 2u, {0xd3,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x04D9u, 2u, {0xd3,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x04DBu, 2u, {0xd3,0x9a,0x00,0x00,0x00,0x00,0x00} },
    { 0x04DDu, 2u, {0xd3,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x04DFu, 2u, {0xd3,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x04E1u, 2u, {0xd3,0xa0,0x00,0x00,0x00,0x00,0x00} },
    { 0x04E3u, 2u, {0xd3,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x04E5u, 2u, {0xd3,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x04E7u, 2u, {0xd3,0xa6,0x00,0x00,0x00,0x00,0x00} },
    { 0x04E9u, 2u, {0xd3,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x04EBu, 2u, {0xd3,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x04EDu, 2u, {0xd3,0xac,0x00,0x00,0x00,0x00,0x00} },
    { 0x04EFu, 2u, {0xd3,0xae,0x00,0x00,0x00,0x00,0x00} }, { 0x04F1u, 2u, {0xd3,0xb0,0x00,0x00,0x00,0x00,0x00} }, { 0x04F3u, 2u, {0xd3,0xb2,0x00,0x00,0x00,0x00,0x00} },
    { 0x04F5u, 2u, {0xd3,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x04F7u, 2u, {0xd3,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x04F9u, 2u, {0xd3,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x04FBu, 2u, {0xd3,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x04FDu, 2u, {0xd3,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x04FFu, 2u, {0xd3,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x0501u, 2u, {0xd4,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0503u, 2u, {0xd4,0x82,0x00,0x00,0x00,0x00,0x00} }, { 0x0505u, 2u, {0xd4,0x84,0x00,0x00,0x00,0x00,0x00} },
    { 0x0507u, 2u, {0xd4,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0509u, 2u, {0xd4,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x050Bu, 2u, {0xd4,0x8a,0x00,0x00,0x00,0x00,0x00} },
    { 0x050Du, 2u, {0xd4,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x050Fu, 2u, {0xd4,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x0511u, 2u, {0xd4,0x90,0x00,0x00,0x00,0x00,0x00} },
    { 0x0513u, 2u, {0xd4,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x0515u, 2u, {0xd4,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x0517u, 2u, {0xd4,0x96,0x00,0x00,0x00,0x00,0x00} },
    { 0x0519u, 2u, {0xd4,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x051Bu, 2u, {0xd4,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x051Du, 2u, {0xd4,0x9c,0x00,0x00,0x00,0x00,0x00} },
    { 0x051Fu, 2u, {0xd4,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x0521u, 2u, {0xd4,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x0523u, 2u, {0xd4,0xa2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0525u, 2u, {0xd4,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x0527u, 2u, {0xd4,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x0529u, 2u, {0xd4,0xa8,0x00,0x00,0x00,0x00,0x00} },
    { 0x052Bu, 2u, {0xd4,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x052Du, 2u, {0xd4,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x052Fu, 2u, {0xd4,0xae,0x00,0x00,0x00,0x00,0x00} },
    { 0x0561u, 2u, {0xd4,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x0562u, 2u, {0xd4,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x0563u, 2u, {0xd4,0xb3,0x00,0x00,0x00,0x00,0x00} },
    { 0x0564u, 2u, {0xd4,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x0565u, 2u, {0xd4,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x0566u, 2u, {0xd4,0xb6,0x00,0x00,0x00,0x00,0x00} },
    { 0x0567u, 2u, {0xd4,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x0568u, 2u, {0xd4,0xb8,0x00,0x00,0x00,0x00,0x00} }, { 0x0569u, 2u, {0xd4,0xb9,0x00,0x00,0x00,0x00,0x00} },
    { 0x056Au, 2u, {0xd4,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x056Bu, 2u, {0xd4,0xbb,0x00,0x00,0x00,0x00,0x00} }, { 0x056Cu, 2u, {0xd4,0xbc,0x00,0x00,0x00,0x00,0x00} },
    { 0x056Du, 2u, {0xd4,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x056Eu, 2u, {0xd4,0xbe,0x00,0x00,0x00,0x00,0x00} }, { 0x056Fu, 2u, {0xd4,0xbf,0x00,0x00,0x00,0x00,0x00} },
    { 0x0570u, 2u, {0xd5,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0571u, 2u, {0xd5,0x81,0x00,0x00,0x00,0x00,0x00} }, { 0x0572u, 2u, {0xd5,0x82,0x00,0x00,0x00,0x00,0x00} },
    { 0x0573u, 2u, {0xd5,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0574u, 2u, {0xd5,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x0575u, 2u, {0xd5,0x85,0x00,0x00,0x00,0x00,0x00} },
    { 0x0576u, 2u, {0xd5,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0577u, 2u, {0xd5,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x0578u, 2u, {0xd5,0x88,0x00,0x00,0x00,0x00,0x00} },
    { 0x0579u, 2u, {0xd5,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x057Au, 2u, {0xd5,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x057Bu, 2u, {0xd5,0x8b,0x00,0x00,0x00,0x00,0x00} },
    { 0x057Cu, 2u, {0xd5,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x057Du, 2u, {0xd5,0x8d,0x00,0x00,0x00,0x00,0x00} }, { 0x057Eu, 2u, {0xd5,0x8e,0x00,0x00,0x00,0x00,0x00} },
    { 0x057Fu, 2u, {0xd5,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0580u, 2u, {0xd5,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x0581u, 2u, {0xd5,0x91,0x00,0x00,0x00,0x00,0x00} },
    { 0x0582u, 2u, {0xd5,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x0583u, 2u, {0xd5,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x0584u, 2u, {0xd5,0x94,0x00,0x00,0x00,0x00,0x00} },
    { 0x0585u, 2u, {0xd5,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x0586u, 2u, {0xd5,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x0587u, 4u, {0xd4,0xb5,0xd5,0x92,0x00,0x00,0x00} },
    { 0x10D0u, 3u, {0xe1,0xb2,0x90,0x00,0x00,0x00,0x00} }, { 0x10D1u, 3u, {0xe1,0xb2,0x91,0x00,0x00,0x00,0x00} }, { 0x10D2u, 3u, {0xe1,0xb2,0x92,0x00,0x00,0x00,0x00} },
    { 0x10D3u, 3u, {0xe1,0xb2,0x93,0x00,0x00,0x00,0x00} }, { 0x10D4u, 3u, {0xe1,0xb2,0x94,0x00,0x00,0x00,0x00} }, { 0x10D5u, 3u, {0xe1,0xb2,0x95,0x00,0x00,0x00,0x00} },
    { 0x10D6u, 3u, {0xe1,0xb2,0x96,0x00,0x00,0x00,0x00} }, { 0x10D7u, 3u, {0xe1,0xb2,0x97,0x00,0x00,0x00,0x00} }, { 0x10D8u, 3u, {0xe1,0xb2,0x98,0x00,0x00,0x00,0x00} },
    { 0x10D9u, 3u, {0xe1,0xb2,0x99,0x00,0x00,0x00,0x00} }, { 0x10DAu, 3u, {0xe1,0xb2,0x9a,0x00,0x00,0x00,0x00} }, { 0x10DBu, 3u, {0xe1,0xb2,0x9b,0x00,0x00,0x00,0x00} },
    { 0x10DCu, 3u, {0xe1,0xb2,0x9c,0x00,0x00,0x00,0x00} }, { 0x10DDu, 3u, {0xe1,0xb2,0x9d,0x00,0x00,0x00,0x00} }, { 0x10DEu, 3u, {0xe1,0xb2,0x9e,0x00,0x00,0x00,0x00} },
    { 0x10DFu, 3u, {0xe1,0xb2,0x9f,0x00,0x00,0x00,0x00} }, { 0x10E0u, 3u, {0xe1,0xb2,0xa0,0x00,0x00,0x00,0x00} }, { 0x10E1u, 3u, {0xe1,0xb2,0xa1,0x00,0x00,0x00,0x00} },
    { 0x10E2u, 3u, {0xe1,0xb2,0xa2,0x00,0x00,0x00,0x00} }, { 0x10E3u, 3u, {0xe1,0xb2,0xa3,0x00,0x00,0x00,0x00} }, { 0x10E4u, 3u, {0xe1,0xb2,0xa4,0x00,0x00,0x00,0x00} },
    { 0x10E5u, 3u, {0xe1,0xb2,0xa5,0x00,0x00,0x00,0x00} }, { 0x10E6u, 3u, {0xe1,0xb2,0xa6,0x00,0x00,0x00,0x00} }, { 0x10E7u, 3u, {0xe1,0xb2,0xa7,0x00,0x00,0x00,0x00} },
    { 0x10E8u, 3u, {0xe1,0xb2,0xa8,0x00,0x00,0x00,0x00} }, { 0x10E9u, 3u, {0xe1,0xb2,0xa9,0x00,0x00,0x00,0x00} }, { 0x10EAu, 3u, {0xe1,0xb2,0xaa,0x00,0x00,0x00,0x00} },
    { 0x10EBu, 3u, {0xe1,0xb2,0xab,0x00,0x00,0x00,0x00} }, { 0x10ECu, 3u, {0xe1,0xb2,0xac,0x00,0x00,0x00,0x00} }, { 0x10EDu, 3u, {0xe1,0xb2,0xad,0x00,0x00,0x00,0x00} },
    { 0x10EEu, 3u, {0xe1,0xb2,0xae,0x00,0x00,0x00,0x00} }, { 0x10EFu, 3u, {0xe1,0xb2,0xaf,0x00,0x00,0x00,0x00} }, { 0x10F0u, 3u, {0xe1,0xb2,0xb0,0x00,0x00,0x00,0x00} },
    { 0x10F1u, 3u, {0xe1,0xb2,0xb1,0x00,0x00,0x00,0x00} }, { 0x10F2u, 3u, {0xe1,0xb2,0xb2,0x00,0x00,0x00,0x00} }, { 0x10F3u, 3u, {0xe1,0xb2,0xb3,0x00,0x00,0x00,0x00} },
    { 0x10F4u, 3u, {0xe1,0xb2,0xb4,0x00,0x00,0x00,0x00} }, { 0x10F5u, 3u, {0xe1,0xb2,0xb5,0x00,0x00,0x00,0x00} }, { 0x10F6u, 3u, {0xe1,0xb2,0xb6,0x00,0x00,0x00,0x00} },
    { 0x10F7u, 3u, {0xe1,0xb2,0xb7,0x00,0x00,0x00,0x00} }, { 0x10F8u, 3u, {0xe1,0xb2,0xb8,0x00,0x00,0x00,0x00} }, { 0x10F9u, 3u, {0xe1,0xb2,0xb9,0x00,0x00,0x00,0x00} },
    { 0x10FAu, 3u, {0xe1,0xb2,0xba,0x00,0x00,0x00,0x00} }, { 0x10FDu, 3u, {0xe1,0xb2,0xbd,0x00,0x00,0x00,0x00} }, { 0x10FEu, 3u, {0xe1,0xb2,0xbe,0x00,0x00,0x00,0x00} },
    { 0x10FFu, 3u, {0xe1,0xb2,0xbf,0x00,0x00,0x00,0x00} }, { 0x13F8u, 3u, {0xe1,0x8f,0xb0,0x00,0x00,0x00,0x00} }, { 0x13F9u, 3u, {0xe1,0x8f,0xb1,0x00,0x00,0x00,0x00} },
    { 0x13FAu, 3u, {0xe1,0x8f,0xb2,0x00,0x00,0x00,0x00} }, { 0x13FBu, 3u, {0xe1,0x8f,0xb3,0x00,0x00,0x00,0x00} }, { 0x13FCu, 3u, {0xe1,0x8f,0xb4,0x00,0x00,0x00,0x00} },
    { 0x13FDu, 3u, {0xe1,0x8f,0xb5,0x00,0x00,0x00,0x00} }, { 0x1C80u, 2u, {0xd0,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x1C81u, 2u, {0xd0,0x94,0x00,0x00,0x00,0x00,0x00} },
    { 0x1C82u, 2u, {0xd0,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x1C83u, 2u, {0xd0,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x1C84u, 2u, {0xd0,0xa2,0x00,0x00,0x00,0x00,0x00} },
    { 0x1C85u, 2u, {0xd0,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x1C86u, 2u, {0xd0,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x1C87u, 2u, {0xd1,0xa2,0x00,0x00,0x00,0x00,0x00} },
    { 0x1C88u, 3u, {0xea,0x99,0x8a,0x00,0x00,0x00,0x00} }, { 0x1C8Au, 3u, {0xe1,0xb2,0x89,0x00,0x00,0x00,0x00} }, { 0x1D79u, 3u, {0xea,0x9d,0xbd,0x00,0x00,0x00,0x00} },
    { 0x1D7Du, 3u, {0xe2,0xb1,0xa3,0x00,0x00,0x00,0x00} }, { 0x1D8Eu, 3u, {0xea,0x9f,0x86,0x00,0x00,0x00,0x00} }, { 0x1E01u, 3u, {0xe1,0xb8,0x80,0x00,0x00,0x00,0x00} },
    { 0x1E03u, 3u, {0xe1,0xb8,0x82,0x00,0x00,0x00,0x00} }, { 0x1E05u, 3u, {0xe1,0xb8,0x84,0x00,0x00,0x00,0x00} }, { 0x1E07u, 3u, {0xe1,0xb8,0x86,0x00,0x00,0x00,0x00} },
    { 0x1E09u, 3u, {0xe1,0xb8,0x88,0x00,0x00,0x00,0x00} }, { 0x1E0Bu, 3u, {0xe1,0xb8,0x8a,0x00,0x00,0x00,0x00} }, { 0x1E0Du, 3u, {0xe1,0xb8,0x8c,0x00,0x00,0x00,0x00} },
    { 0x1E0Fu, 3u, {0xe1,0xb8,0x8e,0x00,0x00,0x00,0x00} }, { 0x1E11u, 3u, {0xe1,0xb8,0x90,0x00,0x00,0x00,0x00} }, { 0x1E13u, 3u, {0xe1,0xb8,0x92,0x00,0x00,0x00,0x00} },
    { 0x1E15u, 3u, {0xe1,0xb8,0x94,0x00,0x00,0x00,0x00} }, { 0x1E17u, 3u, {0xe1,0xb8,0x96,0x00,0x00,0x00,0x00} }, { 0x1E19u, 3u, {0xe1,0xb8,0x98,0x00,0x00,0x00,0x00} },
    { 0x1E1Bu, 3u, {0xe1,0xb8,0x9a,0x00,0x00,0x00,0x00} }, { 0x1E1Du, 3u, {0xe1,0xb8,0x9c,0x00,0x00,0x00,0x00} }, { 0x1E1Fu, 3u, {0xe1,0xb8,0x9e,0x00,0x00,0x00,0x00} },
    { 0x1E21u, 3u, {0xe1,0xb8,0xa0,0x00,0x00,0x00,0x00} }, { 0x1E23u, 3u, {0xe1,0xb8,0xa2,0x00,0x00,0x00,0x00} }, { 0x1E25u, 3u, {0xe1,0xb8,0xa4,0x00,0x00,0x00,0x00} },
    { 0x1E27u, 3u, {0xe1,0xb8,0xa6,0x00,0x00,0x00,0x00} }, { 0x1E29u, 3u, {0xe1,0xb8,0xa8,0x00,0x00,0x00,0x00} }, { 0x1E2Bu, 3u, {0xe1,0xb8,0xaa,0x00,0x00,0x00,0x00} },
    { 0x1E2Du, 3u, {0xe1,0xb8,0xac,0x00,0x00,0x00,0x00} }, { 0x1E2Fu, 3u, {0xe1,0xb8,0xae,0x00,0x00,0x00,0x00} }, { 0x1E31u, 3u, {0xe1,0xb8,0xb0,0x00,0x00,0x00,0x00} },
    { 0x1E33u, 3u, {0xe1,0xb8,0xb2,0x00,0x00,0x00,0x00} }, { 0x1E35u, 3u, {0xe1,0xb8,0xb4,0x00,0x00,0x00,0x00} }, { 0x1E37u, 3u, {0xe1,0xb8,0xb6,0x00,0x00,0x00,0x00} },
    { 0x1E39u, 3u, {0xe1,0xb8,0xb8,0x00,0x00,0x00,0x00} }, { 0x1E3Bu, 3u, {0xe1,0xb8,0xba,0x00,0x00,0x00,0x00} }, { 0x1E3Du, 3u, {0xe1,0xb8,0xbc,0x00,0x00,0x00,0x00} },
    { 0x1E3Fu, 3u, {0xe1,0xb8,0xbe,0x00,0x00,0x00,0x00} }, { 0x1E41u, 3u, {0xe1,0xb9,0x80,0x00,0x00,0x00,0x00} }, { 0x1E43u, 3u, {0xe1,0xb9,0x82,0x00,0x00,0x00,0x00} },
    { 0x1E45u, 3u, {0xe1,0xb9,0x84,0x00,0x00,0x00,0x00} }, { 0x1E47u, 3u, {0xe1,0xb9,0x86,0x00,0x00,0x00,0x00} }, { 0x1E49u, 3u, {0xe1,0xb9,0x88,0x00,0x00,0x00,0x00} },
    { 0x1E4Bu, 3u, {0xe1,0xb9,0x8a,0x00,0x00,0x00,0x00} }, { 0x1E4Du, 3u, {0xe1,0xb9,0x8c,0x00,0x00,0x00,0x00} }, { 0x1E4Fu, 3u, {0xe1,0xb9,0x8e,0x00,0x00,0x00,0x00} },
    { 0x1E51u, 3u, {0xe1,0xb9,0x90,0x00,0x00,0x00,0x00} }, { 0x1E53u, 3u, {0xe1,0xb9,0x92,0x00,0x00,0x00,0x00} }, { 0x1E55u, 3u, {0xe1,0xb9,0x94,0x00,0x00,0x00,0x00} },
    { 0x1E57u, 3u, {0xe1,0xb9,0x96,0x00,0x00,0x00,0x00} }, { 0x1E59u, 3u, {0xe1,0xb9,0x98,0x00,0x00,0x00,0x00} }, { 0x1E5Bu, 3u, {0xe1,0xb9,0x9a,0x00,0x00,0x00,0x00} },
    { 0x1E5Du, 3u, {0xe1,0xb9,0x9c,0x00,0x00,0x00,0x00} }, { 0x1E5Fu, 3u, {0xe1,0xb9,0x9e,0x00,0x00,0x00,0x00} }, { 0x1E61u, 3u, {0xe1,0xb9,0xa0,0x00,0x00,0x00,0x00} },
    { 0x1E63u, 3u, {0xe1,0xb9,0xa2,0x00,0x00,0x00,0x00} }, { 0x1E65u, 3u, {0xe1,0xb9,0xa4,0x00,0x00,0x00,0x00} }, { 0x1E67u, 3u, {0xe1,0xb9,0xa6,0x00,0x00,0x00,0x00} },
    { 0x1E69u, 3u, {0xe1,0xb9,0xa8,0x00,0x00,0x00,0x00} }, { 0x1E6Bu, 3u, {0xe1,0xb9,0xaa,0x00,0x00,0x00,0x00} }, { 0x1E6Du, 3u, {0xe1,0xb9,0xac,0x00,0x00,0x00,0x00} },
    { 0x1E6Fu, 3u, {0xe1,0xb9,0xae,0x00,0x00,0x00,0x00} }, { 0x1E71u, 3u, {0xe1,0xb9,0xb0,0x00,0x00,0x00,0x00} }, { 0x1E73u, 3u, {0xe1,0xb9,0xb2,0x00,0x00,0x00,0x00} },
    { 0x1E75u, 3u, {0xe1,0xb9,0xb4,0x00,0x00,0x00,0x00} }, { 0x1E77u, 3u, {0xe1,0xb9,0xb6,0x00,0x00,0x00,0x00} }, { 0x1E79u, 3u, {0xe1,0xb9,0xb8,0x00,0x00,0x00,0x00} },
    { 0x1E7Bu, 3u, {0xe1,0xb9,0xba,0x00,0x00,0x00,0x00} }, { 0x1E7Du, 3u, {0xe1,0xb9,0xbc,0x00,0x00,0x00,0x00} }, { 0x1E7Fu, 3u, {0xe1,0xb9,0xbe,0x00,0x00,0x00,0x00} },
    { 0x1E81u, 3u, {0xe1,0xba,0x80,0x00,0x00,0x00,0x00} }, { 0x1E83u, 3u, {0xe1,0xba,0x82,0x00,0x00,0x00,0x00} }, { 0x1E85u, 3u, {0xe1,0xba,0x84,0x00,0x00,0x00,0x00} },
    { 0x1E87u, 3u, {0xe1,0xba,0x86,0x00,0x00,0x00,0x00} }, { 0x1E89u, 3u, {0xe1,0xba,0x88,0x00,0x00,0x00,0x00} }, { 0x1E8Bu, 3u, {0xe1,0xba,0x8a,0x00,0x00,0x00,0x00} },
    { 0x1E8Du, 3u, {0xe1,0xba,0x8c,0x00,0x00,0x00,0x00} }, { 0x1E8Fu, 3u, {0xe1,0xba,0x8e,0x00,0x00,0x00,0x00} }, { 0x1E91u, 3u, {0xe1,0xba,0x90,0x00,0x00,0x00,0x00} },
    { 0x1E93u, 3u, {0xe1,0xba,0x92,0x00,0x00,0x00,0x00} }, { 0x1E95u, 3u, {0xe1,0xba,0x94,0x00,0x00,0x00,0x00} }, { 0x1E96u, 3u, {0x48,0xcc,0xb1,0x00,0x00,0x00,0x00} },
    { 0x1E97u, 3u, {0x54,0xcc,0x88,0x00,0x00,0x00,0x00} }, { 0x1E98u, 3u, {0x57,0xcc,0x8a,0x00,0x00,0x00,0x00} }, { 0x1E99u, 3u, {0x59,0xcc,0x8a,0x00,0x00,0x00,0x00} },
    { 0x1E9Au, 3u, {0x41,0xca,0xbe,0x00,0x00,0x00,0x00} }, { 0x1E9Bu, 3u, {0xe1,0xb9,0xa0,0x00,0x00,0x00,0x00} }, { 0x1EA1u, 3u, {0xe1,0xba,0xa0,0x00,0x00,0x00,0x00} },
    { 0x1EA3u, 3u, {0xe1,0xba,0xa2,0x00,0x00,0x00,0x00} }, { 0x1EA5u, 3u, {0xe1,0xba,0xa4,0x00,0x00,0x00,0x00} }, { 0x1EA7u, 3u, {0xe1,0xba,0xa6,0x00,0x00,0x00,0x00} },
    { 0x1EA9u, 3u, {0xe1,0xba,0xa8,0x00,0x00,0x00,0x00} }, { 0x1EABu, 3u, {0xe1,0xba,0xaa,0x00,0x00,0x00,0x00} }, { 0x1EADu, 3u, {0xe1,0xba,0xac,0x00,0x00,0x00,0x00} },
    { 0x1EAFu, 3u, {0xe1,0xba,0xae,0x00,0x00,0x00,0x00} }, { 0x1EB1u, 3u, {0xe1,0xba,0xb0,0x00,0x00,0x00,0x00} }, { 0x1EB3u, 3u, {0xe1,0xba,0xb2,0x00,0x00,0x00,0x00} },
    { 0x1EB5u, 3u, {0xe1,0xba,0xb4,0x00,0x00,0x00,0x00} }, { 0x1EB7u, 3u, {0xe1,0xba,0xb6,0x00,0x00,0x00,0x00} }, { 0x1EB9u, 3u, {0xe1,0xba,0xb8,0x00,0x00,0x00,0x00} },
    { 0x1EBBu, 3u, {0xe1,0xba,0xba,0x00,0x00,0x00,0x00} }, { 0x1EBDu, 3u, {0xe1,0xba,0xbc,0x00,0x00,0x00,0x00} }, { 0x1EBFu, 3u, {0xe1,0xba,0xbe,0x00,0x00,0x00,0x00} },
    { 0x1EC1u, 3u, {0xe1,0xbb,0x80,0x00,0x00,0x00,0x00} }, { 0x1EC3u, 3u, {0xe1,0xbb,0x82,0x00,0x00,0x00,0x00} }, { 0x1EC5u, 3u, {0xe1,0xbb,0x84,0x00,0x00,0x00,0x00} },
    { 0x1EC7u, 3u, {0xe1,0xbb,0x86,0x00,0x00,0x00,0x00} }, { 0x1EC9u, 3u, {0xe1,0xbb,0x88,0x00,0x00,0x00,0x00} }, { 0x1ECBu, 3u, {0xe1,0xbb,0x8a,0x00,0x00,0x00,0x00} },
    { 0x1ECDu, 3u, {0xe1,0xbb,0x8c,0x00,0x00,0x00,0x00} }, { 0x1ECFu, 3u, {0xe1,0xbb,0x8e,0x00,0x00,0x00,0x00} }, { 0x1ED1u, 3u, {0xe1,0xbb,0x90,0x00,0x00,0x00,0x00} },
    { 0x1ED3u, 3u, {0xe1,0xbb,0x92,0x00,0x00,0x00,0x00} }, { 0x1ED5u, 3u, {0xe1,0xbb,0x94,0x00,0x00,0x00,0x00} }, { 0x1ED7u, 3u, {0xe1,0xbb,0x96,0x00,0x00,0x00,0x00} },
    { 0x1ED9u, 3u, {0xe1,0xbb,0x98,0x00,0x00,0x00,0x00} }, { 0x1EDBu, 3u, {0xe1,0xbb,0x9a,0x00,0x00,0x00,0x00} }, { 0x1EDDu, 3u, {0xe1,0xbb,0x9c,0x00,0x00,0x00,0x00} },
    { 0x1EDFu, 3u, {0xe1,0xbb,0x9e,0x00,0x00,0x00,0x00} }, { 0x1EE1u, 3u, {0xe1,0xbb,0xa0,0x00,0x00,0x00,0x00} }, { 0x1EE3u, 3u, {0xe1,0xbb,0xa2,0x00,0x00,0x00,0x00} },
    { 0x1EE5u, 3u, {0xe1,0xbb,0xa4,0x00,0x00,0x00,0x00} }, { 0x1EE7u, 3u, {0xe1,0xbb,0xa6,0x00,0x00,0x00,0x00} }, { 0x1EE9u, 3u, {0xe1,0xbb,0xa8,0x00,0x00,0x00,0x00} },
    { 0x1EEBu, 3u, {0xe1,0xbb,0xaa,0x00,0x00,0x00,0x00} }, { 0x1EEDu, 3u, {0xe1,0xbb,0xac,0x00,0x00,0x00,0x00} }, { 0x1EEFu, 3u, {0xe1,0xbb,0xae,0x00,0x00,0x00,0x00} },
    { 0x1EF1u, 3u, {0xe1,0xbb,0xb0,0x00,0x00,0x00,0x00} }, { 0x1EF3u, 3u, {0xe1,0xbb,0xb2,0x00,0x00,0x00,0x00} }, { 0x1EF5u, 3u, {0xe1,0xbb,0xb4,0x00,0x00,0x00,0x00} },
    { 0x1EF7u, 3u, {0xe1,0xbb,0xb6,0x00,0x00,0x00,0x00} }, { 0x1EF9u, 3u, {0xe1,0xbb,0xb8,0x00,0x00,0x00,0x00} }, { 0x1EFBu, 3u, {0xe1,0xbb,0xba,0x00,0x00,0x00,0x00} },
    { 0x1EFDu, 3u, {0xe1,0xbb,0xbc,0x00,0x00,0x00,0x00} }, { 0x1EFFu, 3u, {0xe1,0xbb,0xbe,0x00,0x00,0x00,0x00} }, { 0x1F00u, 3u, {0xe1,0xbc,0x88,0x00,0x00,0x00,0x00} },
    { 0x1F01u, 3u, {0xe1,0xbc,0x89,0x00,0x00,0x00,0x00} }, { 0x1F02u, 3u, {0xe1,0xbc,0x8a,0x00,0x00,0x00,0x00} }, { 0x1F03u, 3u, {0xe1,0xbc,0x8b,0x00,0x00,0x00,0x00} },
    { 0x1F04u, 3u, {0xe1,0xbc,0x8c,0x00,0x00,0x00,0x00} }, { 0x1F05u, 3u, {0xe1,0xbc,0x8d,0x00,0x00,0x00,0x00} }, { 0x1F06u, 3u, {0xe1,0xbc,0x8e,0x00,0x00,0x00,0x00} },
    { 0x1F07u, 3u, {0xe1,0xbc,0x8f,0x00,0x00,0x00,0x00} }, { 0x1F10u, 3u, {0xe1,0xbc,0x98,0x00,0x00,0x00,0x00} }, { 0x1F11u, 3u, {0xe1,0xbc,0x99,0x00,0x00,0x00,0x00} },
    { 0x1F12u, 3u, {0xe1,0xbc,0x9a,0x00,0x00,0x00,0x00} }, { 0x1F13u, 3u, {0xe1,0xbc,0x9b,0x00,0x00,0x00,0x00} }, { 0x1F14u, 3u, {0xe1,0xbc,0x9c,0x00,0x00,0x00,0x00} },
    { 0x1F15u, 3u, {0xe1,0xbc,0x9d,0x00,0x00,0x00,0x00} }, { 0x1F20u, 3u, {0xe1,0xbc,0xa8,0x00,0x00,0x00,0x00} }, { 0x1F21u, 3u, {0xe1,0xbc,0xa9,0x00,0x00,0x00,0x00} },
    { 0x1F22u, 3u, {0xe1,0xbc,0xaa,0x00,0x00,0x00,0x00} }, { 0x1F23u, 3u, {0xe1,0xbc,0xab,0x00,0x00,0x00,0x00} }, { 0x1F24u, 3u, {0xe1,0xbc,0xac,0x00,0x00,0x00,0x00} },
    { 0x1F25u, 3u, {0xe1,0xbc,0xad,0x00,0x00,0x00,0x00} }, { 0x1F26u, 3u, {0xe1,0xbc,0xae,0x00,0x00,0x00,0x00} }, { 0x1F27u, 3u, {0xe1,0xbc,0xaf,0x00,0x00,0x00,0x00} },
    { 0x1F30u, 3u, {0xe1,0xbc,0xb8,0x00,0x00,0x00,0x00} }, { 0x1F31u, 3u, {0xe1,0xbc,0xb9,0x00,0x00,0x00,0x00} }, { 0x1F32u, 3u, {0xe1,0xbc,0xba,0x00,0x00,0x00,0x00} },
    { 0x1F33u, 3u, {0xe1,0xbc,0xbb,0x00,0x00,0x00,0x00} }, { 0x1F34u, 3u, {0xe1,0xbc,0xbc,0x00,0x00,0x00,0x00} }, { 0x1F35u, 3u, {0xe1,0xbc,0xbd,0x00,0x00,0x00,0x00} },
    { 0x1F36u, 3u, {0xe1,0xbc,0xbe,0x00,0x00,0x00,0x00} }, { 0x1F37u, 3u, {0xe1,0xbc,0xbf,0x00,0x00,0x00,0x00} }, { 0x1F40u, 3u, {0xe1,0xbd,0x88,0x00,0x00,0x00,0x00} },
    { 0x1F41u, 3u, {0xe1,0xbd,0x89,0x00,0x00,0x00,0x00} }, { 0x1F42u, 3u, {0xe1,0xbd,0x8a,0x00,0x00,0x00,0x00} }, { 0x1F43u, 3u, {0xe1,0xbd,0x8b,0x00,0x00,0x00,0x00} },
    { 0x1F44u, 3u, {0xe1,0xbd,0x8c,0x00,0x00,0x00,0x00} }, { 0x1F45u, 3u, {0xe1,0xbd,0x8d,0x00,0x00,0x00,0x00} }, { 0x1F50u, 4u, {0xce,0xa5,0xcc,0x93,0x00,0x00,0x00} },
    { 0x1F51u, 3u, {0xe1,0xbd,0x99,0x00,0x00,0x00,0x00} }, { 0x1F52u, 6u, {0xce,0xa5,0xcc,0x93,0xcc,0x80,0x00} }, { 0x1F53u, 3u, {0xe1,0xbd,0x9b,0x00,0x00,0x00,0x00} },
    { 0x1F54u, 6u, {0xce,0xa5,0xcc,0x93,0xcc,0x81,0x00} }, { 0x1F55u, 3u, {0xe1,0xbd,0x9d,0x00,0x00,0x00,0x00} }, { 0x1F56u, 6u, {0xce,0xa5,0xcc,0x93,0xcd,0x82,0x00} },
    { 0x1F57u, 3u, {0xe1,0xbd,0x9f,0x00,0x00,0x00,0x00} }, { 0x1F60u, 3u, {0xe1,0xbd,0xa8,0x00,0x00,0x00,0x00} }, { 0x1F61u, 3u, {0xe1,0xbd,0xa9,0x00,0x00,0x00,0x00} },
    { 0x1F62u, 3u, {0xe1,0xbd,0xaa,0x00,0x00,0x00,0x00} }, { 0x1F63u, 3u, {0xe1,0xbd,0xab,0x00,0x00,0x00,0x00} }, { 0x1F64u, 3u, {0xe1,0xbd,0xac,0x00,0x00,0x00,0x00} },
    { 0x1F65u, 3u, {0xe1,0xbd,0xad,0x00,0x00,0x00,0x00} }, { 0x1F66u, 3u, {0xe1,0xbd,0xae,0x00,0x00,0x00,0x00} }, { 0x1F67u, 3u, {0xe1,0xbd,0xaf,0x00,0x00,0x00,0x00} },
    { 0x1F70u, 3u, {0xe1,0xbe,0xba,0x00,0x00,0x00,0x00} }, { 0x1F71u, 3u, {0xe1,0xbe,0xbb,0x00,0x00,0x00,0x00} }, { 0x1F72u, 3u, {0xe1,0xbf,0x88,0x00,0x00,0x00,0x00} },
    { 0x1F73u, 3u, {0xe1,0xbf,0x89,0x00,0x00,0x00,0x00} }, { 0x1F74u, 3u, {0xe1,0xbf,0x8a,0x00,0x00,0x00,0x00} }, { 0x1F75u, 3u, {0xe1,0xbf,0x8b,0x00,0x00,0x00,0x00} },
    { 0x1F76u, 3u, {0xe1,0xbf,0x9a,0x00,0x00,0x00,0x00} }, { 0x1F77u, 3u, {0xe1,0xbf,0x9b,0x00,0x00,0x00,0x00} }, { 0x1F78u, 3u, {0xe1,0xbf,0xb8,0x00,0x00,0x00,0x00} },
    { 0x1F79u, 3u, {0xe1,0xbf,0xb9,0x00,0x00,0x00,0x00} }, { 0x1F7Au, 3u, {0xe1,0xbf,0xaa,0x00,0x00,0x00,0x00} }, { 0x1F7Bu, 3u, {0xe1,0xbf,0xab,0x00,0x00,0x00,0x00} },
    { 0x1F7Cu, 3u, {0xe1,0xbf,0xba,0x00,0x00,0x00,0x00} }, { 0x1F7Du, 3u, {0xe1,0xbf,0xbb,0x00,0x00,0x00,0x00} }, { 0x1F80u, 5u, {0xe1,0xbc,0x88,0xce,0x99,0x00,0x00} },
    { 0x1F81u, 5u, {0xe1,0xbc,0x89,0xce,0x99,0x00,0x00} }, { 0x1F82u, 5u, {0xe1,0xbc,0x8a,0xce,0x99,0x00,0x00} }, { 0x1F83u, 5u, {0xe1,0xbc,0x8b,0xce,0x99,0x00,0x00} },
    { 0x1F84u, 5u, {0xe1,0xbc,0x8c,0xce,0x99,0x00,0x00} }, { 0x1F85u, 5u, {0xe1,0xbc,0x8d,0xce,0x99,0x00,0x00} }, { 0x1F86u, 5u, {0xe1,0xbc,0x8e,0xce,0x99,0x00,0x00} },
    { 0x1F87u, 5u, {0xe1,0xbc,0x8f,0xce,0x99,0x00,0x00} }, { 0x1F88u, 5u, {0xe1,0xbc,0x88,0xce,0x99,0x00,0x00} }, { 0x1F89u, 5u, {0xe1,0xbc,0x89,0xce,0x99,0x00,0x00} },
    { 0x1F8Au, 5u, {0xe1,0xbc,0x8a,0xce,0x99,0x00,0x00} }, { 0x1F8Bu, 5u, {0xe1,0xbc,0x8b,0xce,0x99,0x00,0x00} }, { 0x1F8Cu, 5u, {0xe1,0xbc,0x8c,0xce,0x99,0x00,0x00} },
    { 0x1F8Du, 5u, {0xe1,0xbc,0x8d,0xce,0x99,0x00,0x00} }, { 0x1F8Eu, 5u, {0xe1,0xbc,0x8e,0xce,0x99,0x00,0x00} }, { 0x1F8Fu, 5u, {0xe1,0xbc,0x8f,0xce,0x99,0x00,0x00} },
    { 0x1F90u, 5u, {0xe1,0xbc,0xa8,0xce,0x99,0x00,0x00} }, { 0x1F91u, 5u, {0xe1,0xbc,0xa9,0xce,0x99,0x00,0x00} }, { 0x1F92u, 5u, {0xe1,0xbc,0xaa,0xce,0x99,0x00,0x00} },
    { 0x1F93u, 5u, {0xe1,0xbc,0xab,0xce,0x99,0x00,0x00} }, { 0x1F94u, 5u, {0xe1,0xbc,0xac,0xce,0x99,0x00,0x00} }, { 0x1F95u, 5u, {0xe1,0xbc,0xad,0xce,0x99,0x00,0x00} },
    { 0x1F96u, 5u, {0xe1,0xbc,0xae,0xce,0x99,0x00,0x00} }, { 0x1F97u, 5u, {0xe1,0xbc,0xaf,0xce,0x99,0x00,0x00} }, { 0x1F98u, 5u, {0xe1,0xbc,0xa8,0xce,0x99,0x00,0x00} },
    { 0x1F99u, 5u, {0xe1,0xbc,0xa9,0xce,0x99,0x00,0x00} }, { 0x1F9Au, 5u, {0xe1,0xbc,0xaa,0xce,0x99,0x00,0x00} }, { 0x1F9Bu, 5u, {0xe1,0xbc,0xab,0xce,0x99,0x00,0x00} },
    { 0x1F9Cu, 5u, {0xe1,0xbc,0xac,0xce,0x99,0x00,0x00} }, { 0x1F9Du, 5u, {0xe1,0xbc,0xad,0xce,0x99,0x00,0x00} }, { 0x1F9Eu, 5u, {0xe1,0xbc,0xae,0xce,0x99,0x00,0x00} },
    { 0x1F9Fu, 5u, {0xe1,0xbc,0xaf,0xce,0x99,0x00,0x00} }, { 0x1FA0u, 5u, {0xe1,0xbd,0xa8,0xce,0x99,0x00,0x00} }, { 0x1FA1u, 5u, {0xe1,0xbd,0xa9,0xce,0x99,0x00,0x00} },
    { 0x1FA2u, 5u, {0xe1,0xbd,0xaa,0xce,0x99,0x00,0x00} }, { 0x1FA3u, 5u, {0xe1,0xbd,0xab,0xce,0x99,0x00,0x00} }, { 0x1FA4u, 5u, {0xe1,0xbd,0xac,0xce,0x99,0x00,0x00} },
    { 0x1FA5u, 5u, {0xe1,0xbd,0xad,0xce,0x99,0x00,0x00} }, { 0x1FA6u, 5u, {0xe1,0xbd,0xae,0xce,0x99,0x00,0x00} }, { 0x1FA7u, 5u, {0xe1,0xbd,0xaf,0xce,0x99,0x00,0x00} },
    { 0x1FA8u, 5u, {0xe1,0xbd,0xa8,0xce,0x99,0x00,0x00} }, { 0x1FA9u, 5u, {0xe1,0xbd,0xa9,0xce,0x99,0x00,0x00} }, { 0x1FAAu, 5u, {0xe1,0xbd,0xaa,0xce,0x99,0x00,0x00} },
    { 0x1FABu, 5u, {0xe1,0xbd,0xab,0xce,0x99,0x00,0x00} }, { 0x1FACu, 5u, {0xe1,0xbd,0xac,0xce,0x99,0x00,0x00} }, { 0x1FADu, 5u, {0xe1,0xbd,0xad,0xce,0x99,0x00,0x00} },
    { 0x1FAEu, 5u, {0xe1,0xbd,0xae,0xce,0x99,0x00,0x00} }, { 0x1FAFu, 5u, {0xe1,0xbd,0xaf,0xce,0x99,0x00,0x00} }, { 0x1FB0u, 3u, {0xe1,0xbe,0xb8,0x00,0x00,0x00,0x00} },
    { 0x1FB1u, 3u, {0xe1,0xbe,0xb9,0x00,0x00,0x00,0x00} }, { 0x1FB2u, 5u, {0xe1,0xbe,0xba,0xce,0x99,0x00,0x00} }, { 0x1FB3u, 4u, {0xce,0x91,0xce,0x99,0x00,0x00,0x00} },
    { 0x1FB4u, 4u, {0xce,0x86,0xce,0x99,0x00,0x00,0x00} }, { 0x1FB6u, 4u, {0xce,0x91,0xcd,0x82,0x00,0x00,0x00} }, { 0x1FB7u, 6u, {0xce,0x91,0xcd,0x82,0xce,0x99,0x00} },
    { 0x1FBCu, 4u, {0xce,0x91,0xce,0x99,0x00,0x00,0x00} }, { 0x1FBEu, 2u, {0xce,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x1FC2u, 5u, {0xe1,0xbf,0x8a,0xce,0x99,0x00,0x00} },
    { 0x1FC3u, 4u, {0xce,0x97,0xce,0x99,0x00,0x00,0x00} }, { 0x1FC4u, 4u, {0xce,0x89,0xce,0x99,0x00,0x00,0x00} }, { 0x1FC6u, 4u, {0xce,0x97,0xcd,0x82,0x00,0x00,0x00} },
    { 0x1FC7u, 6u, {0xce,0x97,0xcd,0x82,0xce,0x99,0x00} }, { 0x1FCCu, 4u, {0xce,0x97,0xce,0x99,0x00,0x00,0x00} }, { 0x1FD0u, 3u, {0xe1,0xbf,0x98,0x00,0x00,0x00,0x00} },
    { 0x1FD1u, 3u, {0xe1,0xbf,0x99,0x00,0x00,0x00,0x00} }, { 0x1FD2u, 6u, {0xce,0x99,0xcc,0x88,0xcc,0x80,0x00} }, { 0x1FD3u, 6u, {0xce,0x99,0xcc,0x88,0xcc,0x81,0x00} },
    { 0x1FD6u, 4u, {0xce,0x99,0xcd,0x82,0x00,0x00,0x00} }, { 0x1FD7u, 6u, {0xce,0x99,0xcc,0x88,0xcd,0x82,0x00} }, { 0x1FE0u, 3u, {0xe1,0xbf,0xa8,0x00,0x00,0x00,0x00} },
    { 0x1FE1u, 3u, {0xe1,0xbf,0xa9,0x00,0x00,0x00,0x00} }, { 0x1FE2u, 6u, {0xce,0xa5,0xcc,0x88,0xcc,0x80,0x00} }, { 0x1FE3u, 6u, {0xce,0xa5,0xcc,0x88,0xcc,0x81,0x00} },
    { 0x1FE4u, 4u, {0xce,0xa1,0xcc,0x93,0x00,0x00,0x00} }, { 0x1FE5u, 3u, {0xe1,0xbf,0xac,0x00,0x00,0x00,0x00} }, { 0x1FE6u, 4u, {0xce,0xa5,0xcd,0x82,0x00,0x00,0x00} },
    { 0x1FE7u, 6u, {0xce,0xa5,0xcc,0x88,0xcd,0x82,0x00} }, { 0x1FF2u, 5u, {0xe1,0xbf,0xba,0xce,0x99,0x00,0x00} }, { 0x1FF3u, 4u, {0xce,0xa9,0xce,0x99,0x00,0x00,0x00} },
    { 0x1FF4u, 4u, {0xce,0x8f,0xce,0x99,0x00,0x00,0x00} }, { 0x1FF6u, 4u, {0xce,0xa9,0xcd,0x82,0x00,0x00,0x00} }, { 0x1FF7u, 6u, {0xce,0xa9,0xcd,0x82,0xce,0x99,0x00} },
    { 0x1FFCu, 4u, {0xce,0xa9,0xce,0x99,0x00,0x00,0x00} }, { 0x214Eu, 3u, {0xe2,0x84,0xb2,0x00,0x00,0x00,0x00} }, { 0x2170u, 3u, {0xe2,0x85,0xa0,0x00,0x00,0x00,0x00} },
    { 0x2171u, 3u, {0xe2,0x85,0xa1,0x00,0x00,0x00,0x00} }, { 0x2172u, 3u, {0xe2,0x85,0xa2,0x00,0x00,0x00,0x00} }, { 0x2173u, 3u, {0xe2,0x85,0xa3,0x00,0x00,0x00,0x00} },
    { 0x2174u, 3u, {0xe2,0x85,0xa4,0x00,0x00,0x00,0x00} }, { 0x2175u, 3u, {0xe2,0x85,0xa5,0x00,0x00,0x00,0x00} }, { 0x2176u, 3u, {0xe2,0x85,0xa6,0x00,0x00,0x00,0x00} },
    { 0x2177u, 3u, {0xe2,0x85,0xa7,0x00,0x00,0x00,0x00} }, { 0x2178u, 3u, {0xe2,0x85,0xa8,0x00,0x00,0x00,0x00} }, { 0x2179u, 3u, {0xe2,0x85,0xa9,0x00,0x00,0x00,0x00} },
    { 0x217Au, 3u, {0xe2,0x85,0xaa,0x00,0x00,0x00,0x00} }, { 0x217Bu, 3u, {0xe2,0x85,0xab,0x00,0x00,0x00,0x00} }, { 0x217Cu, 3u, {0xe2,0x85,0xac,0x00,0x00,0x00,0x00} },
    { 0x217Du, 3u, {0xe2,0x85,0xad,0x00,0x00,0x00,0x00} }, { 0x217Eu, 3u, {0xe2,0x85,0xae,0x00,0x00,0x00,0x00} }, { 0x217Fu, 3u, {0xe2,0x85,0xaf,0x00,0x00,0x00,0x00} },
    { 0x2184u, 3u, {0xe2,0x86,0x83,0x00,0x00,0x00,0x00} }, { 0x24D0u, 3u, {0xe2,0x92,0xb6,0x00,0x00,0x00,0x00} }, { 0x24D1u, 3u, {0xe2,0x92,0xb7,0x00,0x00,0x00,0x00} },
    { 0x24D2u, 3u, {0xe2,0x92,0xb8,0x00,0x00,0x00,0x00} }, { 0x24D3u, 3u, {0xe2,0x92,0xb9,0x00,0x00,0x00,0x00} }, { 0x24D4u, 3u, {0xe2,0x92,0xba,0x00,0x00,0x00,0x00} },
    { 0x24D5u, 3u, {0xe2,0x92,0xbb,0x00,0x00,0x00,0x00} }, { 0x24D6u, 3u, {0xe2,0x92,0xbc,0x00,0x00,0x00,0x00} }, { 0x24D7u, 3u, {0xe2,0x92,0xbd,0x00,0x00,0x00,0x00} },
    { 0x24D8u, 3u, {0xe2,0x92,0xbe,0x00,0x00,0x00,0x00} }, { 0x24D9u, 3u, {0xe2,0x92,0xbf,0x00,0x00,0x00,0x00} }, { 0x24DAu, 3u, {0xe2,0x93,0x80,0x00,0x00,0x00,0x00} },
    { 0x24DBu, 3u, {0xe2,0x93,0x81,0x00,0x00,0x00,0x00} }, { 0x24DCu, 3u, {0xe2,0x93,0x82,0x00,0x00,0x00,0x00} }, { 0x24DDu, 3u, {0xe2,0x93,0x83,0x00,0x00,0x00,0x00} },
    { 0x24DEu, 3u, {0xe2,0x93,0x84,0x00,0x00,0x00,0x00} }, { 0x24DFu, 3u, {0xe2,0x93,0x85,0x00,0x00,0x00,0x00} }, { 0x24E0u, 3u, {0xe2,0x93,0x86,0x00,0x00,0x00,0x00} },
    { 0x24E1u, 3u, {0xe2,0x93,0x87,0x00,0x00,0x00,0x00} }, { 0x24E2u, 3u, {0xe2,0x93,0x88,0x00,0x00,0x00,0x00} }, { 0x24E3u, 3u, {0xe2,0x93,0x89,0x00,0x00,0x00,0x00} },
    { 0x24E4u, 3u, {0xe2,0x93,0x8a,0x00,0x00,0x00,0x00} }, { 0x24E5u, 3u, {0xe2,0x93,0x8b,0x00,0x00,0x00,0x00} }, { 0x24E6u, 3u, {0xe2,0x93,0x8c,0x00,0x00,0x00,0x00} },
    { 0x24E7u, 3u, {0xe2,0x93,0x8d,0x00,0x00,0x00,0x00} }, { 0x24E8u, 3u, {0xe2,0x93,0x8e,0x00,0x00,0x00,0x00} }, { 0x24E9u, 3u, {0xe2,0x93,0x8f,0x00,0x00,0x00,0x00} },
    { 0x2C30u, 3u, {0xe2,0xb0,0x80,0x00,0x00,0x00,0x00} }, { 0x2C31u, 3u, {0xe2,0xb0,0x81,0x00,0x00,0x00,0x00} }, { 0x2C32u, 3u, {0xe2,0xb0,0x82,0x00,0x00,0x00,0x00} },
    { 0x2C33u, 3u, {0xe2,0xb0,0x83,0x00,0x00,0x00,0x00} }, { 0x2C34u, 3u, {0xe2,0xb0,0x84,0x00,0x00,0x00,0x00} }, { 0x2C35u, 3u, {0xe2,0xb0,0x85,0x00,0x00,0x00,0x00} },
    { 0x2C36u, 3u, {0xe2,0xb0,0x86,0x00,0x00,0x00,0x00} }, { 0x2C37u, 3u, {0xe2,0xb0,0x87,0x00,0x00,0x00,0x00} }, { 0x2C38u, 3u, {0xe2,0xb0,0x88,0x00,0x00,0x00,0x00} },
    { 0x2C39u, 3u, {0xe2,0xb0,0x89,0x00,0x00,0x00,0x00} }, { 0x2C3Au, 3u, {0xe2,0xb0,0x8a,0x00,0x00,0x00,0x00} }, { 0x2C3Bu, 3u, {0xe2,0xb0,0x8b,0x00,0x00,0x00,0x00} },
    { 0x2C3Cu, 3u, {0xe2,0xb0,0x8c,0x00,0x00,0x00,0x00} }, { 0x2C3Du, 3u, {0xe2,0xb0,0x8d,0x00,0x00,0x00,0x00} }, { 0x2C3Eu, 3u, {0xe2,0xb0,0x8e,0x00,0x00,0x00,0x00} },
    { 0x2C3Fu, 3u, {0xe2,0xb0,0x8f,0x00,0x00,0x00,0x00} }, { 0x2C40u, 3u, {0xe2,0xb0,0x90,0x00,0x00,0x00,0x00} }, { 0x2C41u, 3u, {0xe2,0xb0,0x91,0x00,0x00,0x00,0x00} },
    { 0x2C42u, 3u, {0xe2,0xb0,0x92,0x00,0x00,0x00,0x00} }, { 0x2C43u, 3u, {0xe2,0xb0,0x93,0x00,0x00,0x00,0x00} }, { 0x2C44u, 3u, {0xe2,0xb0,0x94,0x00,0x00,0x00,0x00} },
    { 0x2C45u, 3u, {0xe2,0xb0,0x95,0x00,0x00,0x00,0x00} }, { 0x2C46u, 3u, {0xe2,0xb0,0x96,0x00,0x00,0x00,0x00} }, { 0x2C47u, 3u, {0xe2,0xb0,0x97,0x00,0x00,0x00,0x00} },
    { 0x2C48u, 3u, {0xe2,0xb0,0x98,0x00,0x00,0x00,0x00} }, { 0x2C49u, 3u, {0xe2,0xb0,0x99,0x00,0x00,0x00,0x00} }, { 0x2C4Au, 3u, {0xe2,0xb0,0x9a,0x00,0x00,0x00,0x00} },
    { 0x2C4Bu, 3u, {0xe2,0xb0,0x9b,0x00,0x00,0x00,0x00} }, { 0x2C4Cu, 3u, {0xe2,0xb0,0x9c,0x00,0x00,0x00,0x00} }, { 0x2C4Du, 3u, {0xe2,0xb0,0x9d,0x00,0x00,0x00,0x00} },
    { 0x2C4Eu, 3u, {0xe2,0xb0,0x9e,0x00,0x00,0x00,0x00} }, { 0x2C4Fu, 3u, {0xe2,0xb0,0x9f,0x00,0x00,0x00,0x00} }, { 0x2C50u, 3u, {0xe2,0xb0,0xa0,0x00,0x00,0x00,0x00} },
    { 0x2C51u, 3u, {0xe2,0xb0,0xa1,0x00,0x00,0x00,0x00} }, { 0x2C52u, 3u, {0xe2,0xb0,0xa2,0x00,0x00,0x00,0x00} }, { 0x2C53u, 3u, {0xe2,0xb0,0xa3,0x00,0x00,0x00,0x00} },
    { 0x2C54u, 3u, {0xe2,0xb0,0xa4,0x00,0x00,0x00,0x00} }, { 0x2C55u, 3u, {0xe2,0xb0,0xa5,0x00,0x00,0x00,0x00} }, { 0x2C56u, 3u, {0xe2,0xb0,0xa6,0x00,0x00,0x00,0x00} },
    { 0x2C57u, 3u, {0xe2,0xb0,0xa7,0x00,0x00,0x00,0x00} }, { 0x2C58u, 3u, {0xe2,0xb0,0xa8,0x00,0x00,0x00,0x00} }, { 0x2C59u, 3u, {0xe2,0xb0,0xa9,0x00,0x00,0x00,0x00} },
    { 0x2C5Au, 3u, {0xe2,0xb0,0xaa,0x00,0x00,0x00,0x00} }, { 0x2C5Bu, 3u, {0xe2,0xb0,0xab,0x00,0x00,0x00,0x00} }, { 0x2C5Cu, 3u, {0xe2,0xb0,0xac,0x00,0x00,0x00,0x00} },
    { 0x2C5Du, 3u, {0xe2,0xb0,0xad,0x00,0x00,0x00,0x00} }, { 0x2C5Eu, 3u, {0xe2,0xb0,0xae,0x00,0x00,0x00,0x00} }, { 0x2C5Fu, 3u, {0xe2,0xb0,0xaf,0x00,0x00,0x00,0x00} },
    { 0x2C61u, 3u, {0xe2,0xb1,0xa0,0x00,0x00,0x00,0x00} }, { 0x2C65u, 2u, {0xc8,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x2C66u, 2u, {0xc8,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x2C68u, 3u, {0xe2,0xb1,0xa7,0x00,0x00,0x00,0x00} }, { 0x2C6Au, 3u, {0xe2,0xb1,0xa9,0x00,0x00,0x00,0x00} }, { 0x2C6Cu, 3u, {0xe2,0xb1,0xab,0x00,0x00,0x00,0x00} },
    { 0x2C73u, 3u, {0xe2,0xb1,0xb2,0x00,0x00,0x00,0x00} }, { 0x2C76u, 3u, {0xe2,0xb1,0xb5,0x00,0x00,0x00,0x00} }, { 0x2C81u, 3u, {0xe2,0xb2,0x80,0x00,0x00,0x00,0x00} },
    { 0x2C83u, 3u, {0xe2,0xb2,0x82,0x00,0x00,0x00,0x00} }, { 0x2C85u, 3u, {0xe2,0xb2,0x84,0x00,0x00,0x00,0x00} }, { 0x2C87u, 3u, {0xe2,0xb2,0x86,0x00,0x00,0x00,0x00} },
    { 0x2C89u, 3u, {0xe2,0xb2,0x88,0x00,0x00,0x00,0x00} }, { 0x2C8Bu, 3u, {0xe2,0xb2,0x8a,0x00,0x00,0x00,0x00} }, { 0x2C8Du, 3u, {0xe2,0xb2,0x8c,0x00,0x00,0x00,0x00} },
    { 0x2C8Fu, 3u, {0xe2,0xb2,0x8e,0x00,0x00,0x00,0x00} }, { 0x2C91u, 3u, {0xe2,0xb2,0x90,0x00,0x00,0x00,0x00} }, { 0x2C93u, 3u, {0xe2,0xb2,0x92,0x00,0x00,0x00,0x00} },
    { 0x2C95u, 3u, {0xe2,0xb2,0x94,0x00,0x00,0x00,0x00} }, { 0x2C97u, 3u, {0xe2,0xb2,0x96,0x00,0x00,0x00,0x00} }, { 0x2C99u, 3u, {0xe2,0xb2,0x98,0x00,0x00,0x00,0x00} },
    { 0x2C9Bu, 3u, {0xe2,0xb2,0x9a,0x00,0x00,0x00,0x00} }, { 0x2C9Du, 3u, {0xe2,0xb2,0x9c,0x00,0x00,0x00,0x00} }, { 0x2C9Fu, 3u, {0xe2,0xb2,0x9e,0x00,0x00,0x00,0x00} },
    { 0x2CA1u, 3u, {0xe2,0xb2,0xa0,0x00,0x00,0x00,0x00} }, { 0x2CA3u, 3u, {0xe2,0xb2,0xa2,0x00,0x00,0x00,0x00} }, { 0x2CA5u, 3u, {0xe2,0xb2,0xa4,0x00,0x00,0x00,0x00} },
    { 0x2CA7u, 3u, {0xe2,0xb2,0xa6,0x00,0x00,0x00,0x00} }, { 0x2CA9u, 3u, {0xe2,0xb2,0xa8,0x00,0x00,0x00,0x00} }, { 0x2CABu, 3u, {0xe2,0xb2,0xaa,0x00,0x00,0x00,0x00} },
    { 0x2CADu, 3u, {0xe2,0xb2,0xac,0x00,0x00,0x00,0x00} }, { 0x2CAFu, 3u, {0xe2,0xb2,0xae,0x00,0x00,0x00,0x00} }, { 0x2CB1u, 3u, {0xe2,0xb2,0xb0,0x00,0x00,0x00,0x00} },
    { 0x2CB3u, 3u, {0xe2,0xb2,0xb2,0x00,0x00,0x00,0x00} }, { 0x2CB5u, 3u, {0xe2,0xb2,0xb4,0x00,0x00,0x00,0x00} }, { 0x2CB7u, 3u, {0xe2,0xb2,0xb6,0x00,0x00,0x00,0x00} },
    { 0x2CB9u, 3u, {0xe2,0xb2,0xb8,0x00,0x00,0x00,0x00} }, { 0x2CBBu, 3u, {0xe2,0xb2,0xba,0x00,0x00,0x00,0x00} }, { 0x2CBDu, 3u, {0xe2,0xb2,0xbc,0x00,0x00,0x00,0x00} },
    { 0x2CBFu, 3u, {0xe2,0xb2,0xbe,0x00,0x00,0x00,0x00} }, { 0x2CC1u, 3u, {0xe2,0xb3,0x80,0x00,0x00,0x00,0x00} }, { 0x2CC3u, 3u, {0xe2,0xb3,0x82,0x00,0x00,0x00,0x00} },
    { 0x2CC5u, 3u, {0xe2,0xb3,0x84,0x00,0x00,0x00,0x00} }, { 0x2CC7u, 3u, {0xe2,0xb3,0x86,0x00,0x00,0x00,0x00} }, { 0x2CC9u, 3u, {0xe2,0xb3,0x88,0x00,0x00,0x00,0x00} },
    { 0x2CCBu, 3u, {0xe2,0xb3,0x8a,0x00,0x00,0x00,0x00} }, { 0x2CCDu, 3u, {0xe2,0xb3,0x8c,0x00,0x00,0x00,0x00} }, { 0x2CCFu, 3u, {0xe2,0xb3,0x8e,0x00,0x00,0x00,0x00} },
    { 0x2CD1u, 3u, {0xe2,0xb3,0x90,0x00,0x00,0x00,0x00} }, { 0x2CD3u, 3u, {0xe2,0xb3,0x92,0x00,0x00,0x00,0x00} }, { 0x2CD5u, 3u, {0xe2,0xb3,0x94,0x00,0x00,0x00,0x00} },
    { 0x2CD7u, 3u, {0xe2,0xb3,0x96,0x00,0x00,0x00,0x00} }, { 0x2CD9u, 3u, {0xe2,0xb3,0x98,0x00,0x00,0x00,0x00} }, { 0x2CDBu, 3u, {0xe2,0xb3,0x9a,0x00,0x00,0x00,0x00} },
    { 0x2CDDu, 3u, {0xe2,0xb3,0x9c,0x00,0x00,0x00,0x00} }, { 0x2CDFu, 3u, {0xe2,0xb3,0x9e,0x00,0x00,0x00,0x00} }, { 0x2CE1u, 3u, {0xe2,0xb3,0xa0,0x00,0x00,0x00,0x00} },
    { 0x2CE3u, 3u, {0xe2,0xb3,0xa2,0x00,0x00,0x00,0x00} }, { 0x2CECu, 3u, {0xe2,0xb3,0xab,0x00,0x00,0x00,0x00} }, { 0x2CEEu, 3u, {0xe2,0xb3,0xad,0x00,0x00,0x00,0x00} },
    { 0x2CF3u, 3u, {0xe2,0xb3,0xb2,0x00,0x00,0x00,0x00} }, { 0x2D00u, 3u, {0xe1,0x82,0xa0,0x00,0x00,0x00,0x00} }, { 0x2D01u, 3u, {0xe1,0x82,0xa1,0x00,0x00,0x00,0x00} },
    { 0x2D02u, 3u, {0xe1,0x82,0xa2,0x00,0x00,0x00,0x00} }, { 0x2D03u, 3u, {0xe1,0x82,0xa3,0x00,0x00,0x00,0x00} }, { 0x2D04u, 3u, {0xe1,0x82,0xa4,0x00,0x00,0x00,0x00} },
    { 0x2D05u, 3u, {0xe1,0x82,0xa5,0x00,0x00,0x00,0x00} }, { 0x2D06u, 3u, {0xe1,0x82,0xa6,0x00,0x00,0x00,0x00} }, { 0x2D07u, 3u, {0xe1,0x82,0xa7,0x00,0x00,0x00,0x00} },
    { 0x2D08u, 3u, {0xe1,0x82,0xa8,0x00,0x00,0x00,0x00} }, { 0x2D09u, 3u, {0xe1,0x82,0xa9,0x00,0x00,0x00,0x00} }, { 0x2D0Au, 3u, {0xe1,0x82,0xaa,0x00,0x00,0x00,0x00} },
    { 0x2D0Bu, 3u, {0xe1,0x82,0xab,0x00,0x00,0x00,0x00} }, { 0x2D0Cu, 3u, {0xe1,0x82,0xac,0x00,0x00,0x00,0x00} }, { 0x2D0Du, 3u, {0xe1,0x82,0xad,0x00,0x00,0x00,0x00} },
    { 0x2D0Eu, 3u, {0xe1,0x82,0xae,0x00,0x00,0x00,0x00} }, { 0x2D0Fu, 3u, {0xe1,0x82,0xaf,0x00,0x00,0x00,0x00} }, { 0x2D10u, 3u, {0xe1,0x82,0xb0,0x00,0x00,0x00,0x00} },
    { 0x2D11u, 3u, {0xe1,0x82,0xb1,0x00,0x00,0x00,0x00} }, { 0x2D12u, 3u, {0xe1,0x82,0xb2,0x00,0x00,0x00,0x00} }, { 0x2D13u, 3u, {0xe1,0x82,0xb3,0x00,0x00,0x00,0x00} },
    { 0x2D14u, 3u, {0xe1,0x82,0xb4,0x00,0x00,0x00,0x00} }, { 0x2D15u, 3u, {0xe1,0x82,0xb5,0x00,0x00,0x00,0x00} }, { 0x2D16u, 3u, {0xe1,0x82,0xb6,0x00,0x00,0x00,0x00} },
    { 0x2D17u, 3u, {0xe1,0x82,0xb7,0x00,0x00,0x00,0x00} }, { 0x2D18u, 3u, {0xe1,0x82,0xb8,0x00,0x00,0x00,0x00} }, { 0x2D19u, 3u, {0xe1,0x82,0xb9,0x00,0x00,0x00,0x00} },
    { 0x2D1Au, 3u, {0xe1,0x82,0xba,0x00,0x00,0x00,0x00} }, { 0x2D1Bu, 3u, {0xe1,0x82,0xbb,0x00,0x00,0x00,0x00} }, { 0x2D1Cu, 3u, {0xe1,0x82,0xbc,0x00,0x00,0x00,0x00} },
    { 0x2D1Du, 3u, {0xe1,0x82,0xbd,0x00,0x00,0x00,0x00} }, { 0x2D1Eu, 3u, {0xe1,0x82,0xbe,0x00,0x00,0x00,0x00} }, { 0x2D1Fu, 3u, {0xe1,0x82,0xbf,0x00,0x00,0x00,0x00} },
    { 0x2D20u, 3u, {0xe1,0x83,0x80,0x00,0x00,0x00,0x00} }, { 0x2D21u, 3u, {0xe1,0x83,0x81,0x00,0x00,0x00,0x00} }, { 0x2D22u, 3u, {0xe1,0x83,0x82,0x00,0x00,0x00,0x00} },
    { 0x2D23u, 3u, {0xe1,0x83,0x83,0x00,0x00,0x00,0x00} }, { 0x2D24u, 3u, {0xe1,0x83,0x84,0x00,0x00,0x00,0x00} }, { 0x2D25u, 3u, {0xe1,0x83,0x85,0x00,0x00,0x00,0x00} },
    { 0x2D27u, 3u, {0xe1,0x83,0x87,0x00,0x00,0x00,0x00} }, { 0x2D2Du, 3u, {0xe1,0x83,0x8d,0x00,0x00,0x00,0x00} }, { 0xA641u, 3u, {0xea,0x99,0x80,0x00,0x00,0x00,0x00} },
    { 0xA643u, 3u, {0xea,0x99,0x82,0x00,0x00,0x00,0x00} }, { 0xA645u, 3u, {0xea,0x99,0x84,0x00,0x00,0x00,0x00} }, { 0xA647u, 3u, {0xea,0x99,0x86,0x00,0x00,0x00,0x00} },
    { 0xA649u, 3u, {0xea,0x99,0x88,0x00,0x00,0x00,0x00} }, { 0xA64Bu, 3u, {0xea,0x99,0x8a,0x00,0x00,0x00,0x00} }, { 0xA64Du, 3u, {0xea,0x99,0x8c,0x00,0x00,0x00,0x00} },
    { 0xA64Fu, 3u, {0xea,0x99,0x8e,0x00,0x00,0x00,0x00} }, { 0xA651u, 3u, {0xea,0x99,0x90,0x00,0x00,0x00,0x00} }, { 0xA653u, 3u, {0xea,0x99,0x92,0x00,0x00,0x00,0x00} },
    { 0xA655u, 3u, {0xea,0x99,0x94,0x00,0x00,0x00,0x00} }, { 0xA657u, 3u, {0xea,0x99,0x96,0x00,0x00,0x00,0x00} }, { 0xA659u, 3u, {0xea,0x99,0x98,0x00,0x00,0x00,0x00} },
    { 0xA65Bu, 3u, {0xea,0x99,0x9a,0x00,0x00,0x00,0x00} }, { 0xA65Du, 3u, {0xea,0x99,0x9c,0x00,0x00,0x00,0x00} }, { 0xA65Fu, 3u, {0xea,0x99,0x9e,0x00,0x00,0x00,0x00} },
    { 0xA661u, 3u, {0xea,0x99,0xa0,0x00,0x00,0x00,0x00} }, { 0xA663u, 3u, {0xea,0x99,0xa2,0x00,0x00,0x00,0x00} }, { 0xA665u, 3u, {0xea,0x99,0xa4,0x00,0x00,0x00,0x00} },
    { 0xA667u, 3u, {0xea,0x99,0xa6,0x00,0x00,0x00,0x00} }, { 0xA669u, 3u, {0xea,0x99,0xa8,0x00,0x00,0x00,0x00} }, { 0xA66Bu, 3u, {0xea,0x99,0xaa,0x00,0x00,0x00,0x00} },
    { 0xA66Du, 3u, {0xea,0x99,0xac,0x00,0x00,0x00,0x00} }, { 0xA681u, 3u, {0xea,0x9a,0x80,0x00,0x00,0x00,0x00} }, { 0xA683u, 3u, {0xea,0x9a,0x82,0x00,0x00,0x00,0x00} },
    { 0xA685u, 3u, {0xea,0x9a,0x84,0x00,0x00,0x00,0x00} }, { 0xA687u, 3u, {0xea,0x9a,0x86,0x00,0x00,0x00,0x00} }, { 0xA689u, 3u, {0xea,0x9a,0x88,0x00,0x00,0x00,0x00} },
    { 0xA68Bu, 3u, {0xea,0x9a,0x8a,0x00,0x00,0x00,0x00} }, { 0xA68Du, 3u, {0xea,0x9a,0x8c,0x00,0x00,0x00,0x00} }, { 0xA68Fu, 3u, {0xea,0x9a,0x8e,0x00,0x00,0x00,0x00} },
    { 0xA691u, 3u, {0xea,0x9a,0x90,0x00,0x00,0x00,0x00} }, { 0xA693u, 3u, {0xea,0x9a,0x92,0x00,0x00,0x00,0x00} }, { 0xA695u, 3u, {0xea,0x9a,0x94,0x00,0x00,0x00,0x00} },
    { 0xA697u, 3u, {0xea,0x9a,0x96,0x00,0x00,0x00,0x00} }, { 0xA699u, 3u, {0xea,0x9a,0x98,0x00,0x00,0x00,0x00} }, { 0xA69Bu, 3u, {0xea,0x9a,0x9a,0x00,0x00,0x00,0x00} },
    { 0xA723u, 3u, {0xea,0x9c,0xa2,0x00,0x00,0x00,0x00} }, { 0xA725u, 3u, {0xea,0x9c,0xa4,0x00,0x00,0x00,0x00} }, { 0xA727u, 3u, {0xea,0x9c,0xa6,0x00,0x00,0x00,0x00} },
    { 0xA729u, 3u, {0xea,0x9c,0xa8,0x00,0x00,0x00,0x00} }, { 0xA72Bu, 3u, {0xea,0x9c,0xaa,0x00,0x00,0x00,0x00} }, { 0xA72Du, 3u, {0xea,0x9c,0xac,0x00,0x00,0x00,0x00} },
    { 0xA72Fu, 3u, {0xea,0x9c,0xae,0x00,0x00,0x00,0x00} }, { 0xA733u, 3u, {0xea,0x9c,0xb2,0x00,0x00,0x00,0x00} }, { 0xA735u, 3u, {0xea,0x9c,0xb4,0x00,0x00,0x00,0x00} },
    { 0xA737u, 3u, {0xea,0x9c,0xb6,0x00,0x00,0x00,0x00} }, { 0xA739u, 3u, {0xea,0x9c,0xb8,0x00,0x00,0x00,0x00} }, { 0xA73Bu, 3u, {0xea,0x9c,0xba,0x00,0x00,0x00,0x00} },
    { 0xA73Du, 3u, {0xea,0x9c,0xbc,0x00,0x00,0x00,0x00} }, { 0xA73Fu, 3u, {0xea,0x9c,0xbe,0x00,0x00,0x00,0x00} }, { 0xA741u, 3u, {0xea,0x9d,0x80,0x00,0x00,0x00,0x00} },
    { 0xA743u, 3u, {0xea,0x9d,0x82,0x00,0x00,0x00,0x00} }, { 0xA745u, 3u, {0xea,0x9d,0x84,0x00,0x00,0x00,0x00} }, { 0xA747u, 3u, {0xea,0x9d,0x86,0x00,0x00,0x00,0x00} },
    { 0xA749u, 3u, {0xea,0x9d,0x88,0x00,0x00,0x00,0x00} }, { 0xA74Bu, 3u, {0xea,0x9d,0x8a,0x00,0x00,0x00,0x00} }, { 0xA74Du, 3u, {0xea,0x9d,0x8c,0x00,0x00,0x00,0x00} },
    { 0xA74Fu, 3u, {0xea,0x9d,0x8e,0x00,0x00,0x00,0x00} }, { 0xA751u, 3u, {0xea,0x9d,0x90,0x00,0x00,0x00,0x00} }, { 0xA753u, 3u, {0xea,0x9d,0x92,0x00,0x00,0x00,0x00} },
    { 0xA755u, 3u, {0xea,0x9d,0x94,0x00,0x00,0x00,0x00} }, { 0xA757u, 3u, {0xea,0x9d,0x96,0x00,0x00,0x00,0x00} }, { 0xA759u, 3u, {0xea,0x9d,0x98,0x00,0x00,0x00,0x00} },
    { 0xA75Bu, 3u, {0xea,0x9d,0x9a,0x00,0x00,0x00,0x00} }, { 0xA75Du, 3u, {0xea,0x9d,0x9c,0x00,0x00,0x00,0x00} }, { 0xA75Fu, 3u, {0xea,0x9d,0x9e,0x00,0x00,0x00,0x00} },
    { 0xA761u, 3u, {0xea,0x9d,0xa0,0x00,0x00,0x00,0x00} }, { 0xA763u, 3u, {0xea,0x9d,0xa2,0x00,0x00,0x00,0x00} }, { 0xA765u, 3u, {0xea,0x9d,0xa4,0x00,0x00,0x00,0x00} },
    { 0xA767u, 3u, {0xea,0x9d,0xa6,0x00,0x00,0x00,0x00} }, { 0xA769u, 3u, {0xea,0x9d,0xa8,0x00,0x00,0x00,0x00} }, { 0xA76Bu, 3u, {0xea,0x9d,0xaa,0x00,0x00,0x00,0x00} },
    { 0xA76Du, 3u, {0xea,0x9d,0xac,0x00,0x00,0x00,0x00} }, { 0xA76Fu, 3u, {0xea,0x9d,0xae,0x00,0x00,0x00,0x00} }, { 0xA77Au, 3u, {0xea,0x9d,0xb9,0x00,0x00,0x00,0x00} },
    { 0xA77Cu, 3u, {0xea,0x9d,0xbb,0x00,0x00,0x00,0x00} }, { 0xA77Fu, 3u, {0xea,0x9d,0xbe,0x00,0x00,0x00,0x00} }, { 0xA781u, 3u, {0xea,0x9e,0x80,0x00,0x00,0x00,0x00} },
    { 0xA783u, 3u, {0xea,0x9e,0x82,0x00,0x00,0x00,0x00} }, { 0xA785u, 3u, {0xea,0x9e,0x84,0x00,0x00,0x00,0x00} }, { 0xA787u, 3u, {0xea,0x9e,0x86,0x00,0x00,0x00,0x00} },
    { 0xA78Cu, 3u, {0xea,0x9e,0x8b,0x00,0x00,0x00,0x00} }, { 0xA791u, 3u, {0xea,0x9e,0x90,0x00,0x00,0x00,0x00} }, { 0xA793u, 3u, {0xea,0x9e,0x92,0x00,0x00,0x00,0x00} },
    { 0xA794u, 3u, {0xea,0x9f,0x84,0x00,0x00,0x00,0x00} }, { 0xA797u, 3u, {0xea,0x9e,0x96,0x00,0x00,0x00,0x00} }, { 0xA799u, 3u, {0xea,0x9e,0x98,0x00,0x00,0x00,0x00} },
    { 0xA79Bu, 3u, {0xea,0x9e,0x9a,0x00,0x00,0x00,0x00} }, { 0xA79Du, 3u, {0xea,0x9e,0x9c,0x00,0x00,0x00,0x00} }, { 0xA79Fu, 3u, {0xea,0x9e,0x9e,0x00,0x00,0x00,0x00} },
    { 0xA7A1u, 3u, {0xea,0x9e,0xa0,0x00,0x00,0x00,0x00} }, { 0xA7A3u, 3u, {0xea,0x9e,0xa2,0x00,0x00,0x00,0x00} }, { 0xA7A5u, 3u, {0xea,0x9e,0xa4,0x00,0x00,0x00,0x00} },
    { 0xA7A7u, 3u, {0xea,0x9e,0xa6,0x00,0x00,0x00,0x00} }, { 0xA7A9u, 3u, {0xea,0x9e,0xa8,0x00,0x00,0x00,0x00} }, { 0xA7B5u, 3u, {0xea,0x9e,0xb4,0x00,0x00,0x00,0x00} },
    { 0xA7B7u, 3u, {0xea,0x9e,0xb6,0x00,0x00,0x00,0x00} }, { 0xA7B9u, 3u, {0xea,0x9e,0xb8,0x00,0x00,0x00,0x00} }, { 0xA7BBu, 3u, {0xea,0x9e,0xba,0x00,0x00,0x00,0x00} },
    { 0xA7BDu, 3u, {0xea,0x9e,0xbc,0x00,0x00,0x00,0x00} }, { 0xA7BFu, 3u, {0xea,0x9e,0xbe,0x00,0x00,0x00,0x00} }, { 0xA7C1u, 3u, {0xea,0x9f,0x80,0x00,0x00,0x00,0x00} },
    { 0xA7C3u, 3u, {0xea,0x9f,0x82,0x00,0x00,0x00,0x00} }, { 0xA7C8u, 3u, {0xea,0x9f,0x87,0x00,0x00,0x00,0x00} }, { 0xA7CAu, 3u, {0xea,0x9f,0x89,0x00,0x00,0x00,0x00} },
    { 0xA7CDu, 3u, {0xea,0x9f,0x8c,0x00,0x00,0x00,0x00} }, { 0xA7D1u, 3u, {0xea,0x9f,0x90,0x00,0x00,0x00,0x00} }, { 0xA7D7u, 3u, {0xea,0x9f,0x96,0x00,0x00,0x00,0x00} },
    { 0xA7D9u, 3u, {0xea,0x9f,0x98,0x00,0x00,0x00,0x00} }, { 0xA7DBu, 3u, {0xea,0x9f,0x9a,0x00,0x00,0x00,0x00} }, { 0xA7F6u, 3u, {0xea,0x9f,0xb5,0x00,0x00,0x00,0x00} },
    { 0xAB53u, 3u, {0xea,0x9e,0xb3,0x00,0x00,0x00,0x00} }, { 0xAB70u, 3u, {0xe1,0x8e,0xa0,0x00,0x00,0x00,0x00} }, { 0xAB71u, 3u, {0xe1,0x8e,0xa1,0x00,0x00,0x00,0x00} },
    { 0xAB72u, 3u, {0xe1,0x8e,0xa2,0x00,0x00,0x00,0x00} }, { 0xAB73u, 3u, {0xe1,0x8e,0xa3,0x00,0x00,0x00,0x00} }, { 0xAB74u, 3u, {0xe1,0x8e,0xa4,0x00,0x00,0x00,0x00} },
    { 0xAB75u, 3u, {0xe1,0x8e,0xa5,0x00,0x00,0x00,0x00} }, { 0xAB76u, 3u, {0xe1,0x8e,0xa6,0x00,0x00,0x00,0x00} }, { 0xAB77u, 3u, {0xe1,0x8e,0xa7,0x00,0x00,0x00,0x00} },
    { 0xAB78u, 3u, {0xe1,0x8e,0xa8,0x00,0x00,0x00,0x00} }, { 0xAB79u, 3u, {0xe1,0x8e,0xa9,0x00,0x00,0x00,0x00} }, { 0xAB7Au, 3u, {0xe1,0x8e,0xaa,0x00,0x00,0x00,0x00} },
    { 0xAB7Bu, 3u, {0xe1,0x8e,0xab,0x00,0x00,0x00,0x00} }, { 0xAB7Cu, 3u, {0xe1,0x8e,0xac,0x00,0x00,0x00,0x00} }, { 0xAB7Du, 3u, {0xe1,0x8e,0xad,0x00,0x00,0x00,0x00} },
    { 0xAB7Eu, 3u, {0xe1,0x8e,0xae,0x00,0x00,0x00,0x00} }, { 0xAB7Fu, 3u, {0xe1,0x8e,0xaf,0x00,0x00,0x00,0x00} }, { 0xAB80u, 3u, {0xe1,0x8e,0xb0,0x00,0x00,0x00,0x00} },
    { 0xAB81u, 3u, {0xe1,0x8e,0xb1,0x00,0x00,0x00,0x00} }, { 0xAB82u, 3u, {0xe1,0x8e,0xb2,0x00,0x00,0x00,0x00} }, { 0xAB83u, 3u, {0xe1,0x8e,0xb3,0x00,0x00,0x00,0x00} },
    { 0xAB84u, 3u, {0xe1,0x8e,0xb4,0x00,0x00,0x00,0x00} }, { 0xAB85u, 3u, {0xe1,0x8e,0xb5,0x00,0x00,0x00,0x00} }, { 0xAB86u, 3u, {0xe1,0x8e,0xb6,0x00,0x00,0x00,0x00} },
    { 0xAB87u, 3u, {0xe1,0x8e,0xb7,0x00,0x00,0x00,0x00} }, { 0xAB88u, 3u, {0xe1,0x8e,0xb8,0x00,0x00,0x00,0x00} }, { 0xAB89u, 3u, {0xe1,0x8e,0xb9,0x00,0x00,0x00,0x00} },
    { 0xAB8Au, 3u, {0xe1,0x8e,0xba,0x00,0x00,0x00,0x00} }, { 0xAB8Bu, 3u, {0xe1,0x8e,0xbb,0x00,0x00,0x00,0x00} }, { 0xAB8Cu, 3u, {0xe1,0x8e,0xbc,0x00,0x00,0x00,0x00} },
    { 0xAB8Du, 3u, {0xe1,0x8e,0xbd,0x00,0x00,0x00,0x00} }, { 0xAB8Eu, 3u, {0xe1,0x8e,0xbe,0x00,0x00,0x00,0x00} }, { 0xAB8Fu, 3u, {0xe1,0x8e,0xbf,0x00,0x00,0x00,0x00} },
    { 0xAB90u, 3u, {0xe1,0x8f,0x80,0x00,0x00,0x00,0x00} }, { 0xAB91u, 3u, {0xe1,0x8f,0x81,0x00,0x00,0x00,0x00} }, { 0xAB92u, 3u, {0xe1,0x8f,0x82,0x00,0x00,0x00,0x00} },
    { 0xAB93u, 3u, {0xe1,0x8f,0x83,0x00,0x00,0x00,0x00} }, { 0xAB94u, 3u, {0xe1,0x8f,0x84,0x00,0x00,0x00,0x00} }, { 0xAB95u, 3u, {0xe1,0x8f,0x85,0x00,0x00,0x00,0x00} },
    { 0xAB96u, 3u, {0xe1,0x8f,0x86,0x00,0x00,0x00,0x00} }, { 0xAB97u, 3u, {0xe1,0x8f,0x87,0x00,0x00,0x00,0x00} }, { 0xAB98u, 3u, {0xe1,0x8f,0x88,0x00,0x00,0x00,0x00} },
    { 0xAB99u, 3u, {0xe1,0x8f,0x89,0x00,0x00,0x00,0x00} }, { 0xAB9Au, 3u, {0xe1,0x8f,0x8a,0x00,0x00,0x00,0x00} }, { 0xAB9Bu, 3u, {0xe1,0x8f,0x8b,0x00,0x00,0x00,0x00} },
    { 0xAB9Cu, 3u, {0xe1,0x8f,0x8c,0x00,0x00,0x00,0x00} }, { 0xAB9Du, 3u, {0xe1,0x8f,0x8d,0x00,0x00,0x00,0x00} }, { 0xAB9Eu, 3u, {0xe1,0x8f,0x8e,0x00,0x00,0x00,0x00} },
    { 0xAB9Fu, 3u, {0xe1,0x8f,0x8f,0x00,0x00,0x00,0x00} }, { 0xABA0u, 3u, {0xe1,0x8f,0x90,0x00,0x00,0x00,0x00} }, { 0xABA1u, 3u, {0xe1,0x8f,0x91,0x00,0x00,0x00,0x00} },
    { 0xABA2u, 3u, {0xe1,0x8f,0x92,0x00,0x00,0x00,0x00} }, { 0xABA3u, 3u, {0xe1,0x8f,0x93,0x00,0x00,0x00,0x00} }, { 0xABA4u, 3u, {0xe1,0x8f,0x94,0x00,0x00,0x00,0x00} },
    { 0xABA5u, 3u, {0xe1,0x8f,0x95,0x00,0x00,0x00,0x00} }, { 0xABA6u, 3u, {0xe1,0x8f,0x96,0x00,0x00,0x00,0x00} }, { 0xABA7u, 3u, {0xe1,0x8f,0x97,0x00,0x00,0x00,0x00} },
    { 0xABA8u, 3u, {0xe1,0x8f,0x98,0x00,0x00,0x00,0x00} }, { 0xABA9u, 3u, {0xe1,0x8f,0x99,0x00,0x00,0x00,0x00} }, { 0xABAAu, 3u, {0xe1,0x8f,0x9a,0x00,0x00,0x00,0x00} },
    { 0xABABu, 3u, {0xe1,0x8f,0x9b,0x00,0x00,0x00,0x00} }, { 0xABACu, 3u, {0xe1,0x8f,0x9c,0x00,0x00,0x00,0x00} }, { 0xABADu, 3u, {0xe1,0x8f,0x9d,0x00,0x00,0x00,0x00} },
    { 0xABAEu, 3u, {0xe1,0x8f,0x9e,0x00,0x00,0x00,0x00} }, { 0xABAFu, 3u, {0xe1,0x8f,0x9f,0x00,0x00,0x00,0x00} }, { 0xABB0u, 3u, {0xe1,0x8f,0xa0,0x00,0x00,0x00,0x00} },
    { 0xABB1u, 3u, {0xe1,0x8f,0xa1,0x00,0x00,0x00,0x00} }, { 0xABB2u, 3u, {0xe1,0x8f,0xa2,0x00,0x00,0x00,0x00} }, { 0xABB3u, 3u, {0xe1,0x8f,0xa3,0x00,0x00,0x00,0x00} },
    { 0xABB4u, 3u, {0xe1,0x8f,0xa4,0x00,0x00,0x00,0x00} }, { 0xABB5u, 3u, {0xe1,0x8f,0xa5,0x00,0x00,0x00,0x00} }, { 0xABB6u, 3u, {0xe1,0x8f,0xa6,0x00,0x00,0x00,0x00} },
    { 0xABB7u, 3u, {0xe1,0x8f,0xa7,0x00,0x00,0x00,0x00} }, { 0xABB8u, 3u, {0xe1,0x8f,0xa8,0x00,0x00,0x00,0x00} }, { 0xABB9u, 3u, {0xe1,0x8f,0xa9,0x00,0x00,0x00,0x00} },
    { 0xABBAu, 3u, {0xe1,0x8f,0xaa,0x00,0x00,0x00,0x00} }, { 0xABBBu, 3u, {0xe1,0x8f,0xab,0x00,0x00,0x00,0x00} }, { 0xABBCu, 3u, {0xe1,0x8f,0xac,0x00,0x00,0x00,0x00} },
    { 0xABBDu, 3u, {0xe1,0x8f,0xad,0x00,0x00,0x00,0x00} }, { 0xABBEu, 3u, {0xe1,0x8f,0xae,0x00,0x00,0x00,0x00} }, { 0xABBFu, 3u, {0xe1,0x8f,0xaf,0x00,0x00,0x00,0x00} },
    { 0xFB00u, 2u, {0x46,0x46,0x00,0x00,0x00,0x00,0x00} }, { 0xFB01u, 2u, {0x46,0x49,0x00,0x00,0x00,0x00,0x00} }, { 0xFB02u, 2u, {0x46,0x4c,0x00,0x00,0x00,0x00,0x00} },
    { 0xFB03u, 3u, {0x46,0x46,0x49,0x00,0x00,0x00,0x00} }, { 0xFB04u, 3u, {0x46,0x46,0x4c,0x00,0x00,0x00,0x00} }, { 0xFB05u, 2u, {0x53,0x54,0x00,0x00,0x00,0x00,0x00} },
    { 0xFB06u, 2u, {0x53,0x54,0x00,0x00,0x00,0x00,0x00} }, { 0xFB13u, 4u, {0xd5,0x84,0xd5,0x86,0x00,0x00,0x00} }, { 0xFB14u, 4u, {0xd5,0x84,0xd4,0xb5,0x00,0x00,0x00} },
    { 0xFB15u, 4u, {0xd5,0x84,0xd4,0xbb,0x00,0x00,0x00} }, { 0xFB16u, 4u, {0xd5,0x8e,0xd5,0x86,0x00,0x00,0x00} }, { 0xFB17u, 4u, {0xd5,0x84,0xd4,0xbd,0x00,0x00,0x00} },
    { 0xFF41u, 3u, {0xef,0xbc,0xa1,0x00,0x00,0x00,0x00} }, { 0xFF42u, 3u, {0xef,0xbc,0xa2,0x00,0x00,0x00,0x00} }, { 0xFF43u, 3u, {0xef,0xbc,0xa3,0x00,0x00,0x00,0x00} },
    { 0xFF44u, 3u, {0xef,0xbc,0xa4,0x00,0x00,0x00,0x00} }, { 0xFF45u, 3u, {0xef,0xbc,0xa5,0x00,0x00,0x00,0x00} }, { 0xFF46u, 3u, {0xef,0xbc,0xa6,0x00,0x00,0x00,0x00} },
    { 0xFF47u, 3u, {0xef,0xbc,0xa7,0x00,0x00,0x00,0x00} }, { 0xFF48u, 3u, {0xef,0xbc,0xa8,0x00,0x00,0x00,0x00} }, { 0xFF49u, 3u, {0xef,0xbc,0xa9,0x00,0x00,0x00,0x00} },
    { 0xFF4Au, 3u, {0xef,0xbc,0xaa,0x00,0x00,0x00,0x00} }, { 0xFF4Bu, 3u, {0xef,0xbc,0xab,0x00,0x00,0x00,0x00} }, { 0xFF4Cu, 3u, {0xef,0xbc,0xac,0x00,0x00,0x00,0x00} },
    { 0xFF4Du, 3u, {0xef,0xbc,0xad,0x00,0x00,0x00,0x00} }, { 0xFF4Eu, 3u, {0xef,0xbc,0xae,0x00,0x00,0x00,0x00} }, { 0xFF4Fu, 3u, {0xef,0xbc,0xaf,0x00,0x00,0x00,0x00} },
    { 0xFF50u, 3u, {0xef,0xbc,0xb0,0x00,0x00,0x00,0x00} }, { 0xFF51u, 3u, {0xef,0xbc,0xb1,0x00,0x00,0x00,0x00} }, { 0xFF52u, 3u, {0xef,0xbc,0xb2,0x00,0x00,0x00,0x00} },
    { 0xFF53u, 3u, {0xef,0xbc,0xb3,0x00,0x00,0x00,0x00} }, { 0xFF54u, 3u, {0xef,0xbc,0xb4,0x00,0x00,0x00,0x00} }, { 0xFF55u, 3u, {0xef,0xbc,0xb5,0x00,0x00,0x00,0x00} },
    { 0xFF56u, 3u, {0xef,0xbc,0xb6,0x00,0x00,0x00,0x00} }, { 0xFF57u, 3u, {0xef,0xbc,0xb7,0x00,0x00,0x00,0x00} }, { 0xFF58u, 3u, {0xef,0xbc,0xb8,0x00,0x00,0x00,0x00} },
    { 0xFF59u, 3u, {0xef,0xbc,0xb9,0x00,0x00,0x00,0x00} }, { 0xFF5Au, 3u, {0xef,0xbc,0xba,0x00,0x00,0x00,0x00} }, { 0x10428u, 4u, {0xf0,0x90,0x90,0x80,0x00,0x00,0x00} },
    { 0x10429u, 4u, {0xf0,0x90,0x90,0x81,0x00,0x00,0x00} }, { 0x1042Au, 4u, {0xf0,0x90,0x90,0x82,0x00,0x00,0x00} }, { 0x1042Bu, 4u, {0xf0,0x90,0x90,0x83,0x00,0x00,0x00} },
    { 0x1042Cu, 4u, {0xf0,0x90,0x90,0x84,0x00,0x00,0x00} }, { 0x1042Du, 4u, {0xf0,0x90,0x90,0x85,0x00,0x00,0x00} }, { 0x1042Eu, 4u, {0xf0,0x90,0x90,0x86,0x00,0x00,0x00} },
    { 0x1042Fu, 4u, {0xf0,0x90,0x90,0x87,0x00,0x00,0x00} }, { 0x10430u, 4u, {0xf0,0x90,0x90,0x88,0x00,0x00,0x00} }, { 0x10431u, 4u, {0xf0,0x90,0x90,0x89,0x00,0x00,0x00} },
    { 0x10432u, 4u, {0xf0,0x90,0x90,0x8a,0x00,0x00,0x00} }, { 0x10433u, 4u, {0xf0,0x90,0x90,0x8b,0x00,0x00,0x00} }, { 0x10434u, 4u, {0xf0,0x90,0x90,0x8c,0x00,0x00,0x00} },
    { 0x10435u, 4u, {0xf0,0x90,0x90,0x8d,0x00,0x00,0x00} }, { 0x10436u, 4u, {0xf0,0x90,0x90,0x8e,0x00,0x00,0x00} }, { 0x10437u, 4u, {0xf0,0x90,0x90,0x8f,0x00,0x00,0x00} },
    { 0x10438u, 4u, {0xf0,0x90,0x90,0x90,0x00,0x00,0x00} }, { 0x10439u, 4u, {0xf0,0x90,0x90,0x91,0x00,0x00,0x00} }, { 0x1043Au, 4u, {0xf0,0x90,0x90,0x92,0x00,0x00,0x00} },
    { 0x1043Bu, 4u, {0xf0,0x90,0x90,0x93,0x00,0x00,0x00} }, { 0x1043Cu, 4u, {0xf0,0x90,0x90,0x94,0x00,0x00,0x00} }, { 0x1043Du, 4u, {0xf0,0x90,0x90,0x95,0x00,0x00,0x00} },
    { 0x1043Eu, 4u, {0xf0,0x90,0x90,0x96,0x00,0x00,0x00} }, { 0x1043Fu, 4u, {0xf0,0x90,0x90,0x97,0x00,0x00,0x00} }, { 0x10440u, 4u, {0xf0,0x90,0x90,0x98,0x00,0x00,0x00} },
    { 0x10441u, 4u, {0xf0,0x90,0x90,0x99,0x00,0x00,0x00} }, { 0x10442u, 4u, {0xf0,0x90,0x90,0x9a,0x00,0x00,0x00} }, { 0x10443u, 4u, {0xf0,0x90,0x90,0x9b,0x00,0x00,0x00} },
    { 0x10444u, 4u, {0xf0,0x90,0x90,0x9c,0x00,0x00,0x00} }, { 0x10445u, 4u, {0xf0,0x90,0x90,0x9d,0x00,0x00,0x00} }, { 0x10446u, 4u, {0xf0,0x90,0x90,0x9e,0x00,0x00,0x00} },
    { 0x10447u, 4u, {0xf0,0x90,0x90,0x9f,0x00,0x00,0x00} }, { 0x10448u, 4u, {0xf0,0x90,0x90,0xa0,0x00,0x00,0x00} }, { 0x10449u, 4u, {0xf0,0x90,0x90,0xa1,0x00,0x00,0x00} },
    { 0x1044Au, 4u, {0xf0,0x90,0x90,0xa2,0x00,0x00,0x00} }, { 0x1044Bu, 4u, {0xf0,0x90,0x90,0xa3,0x00,0x00,0x00} }, { 0x1044Cu, 4u, {0xf0,0x90,0x90,0xa4,0x00,0x00,0x00} },
    { 0x1044Du, 4u, {0xf0,0x90,0x90,0xa5,0x00,0x00,0x00} }, { 0x1044Eu, 4u, {0xf0,0x90,0x90,0xa6,0x00,0x00,0x00} }, { 0x1044Fu, 4u, {0xf0,0x90,0x90,0xa7,0x00,0x00,0x00} },
    { 0x104D8u, 4u, {0xf0,0x90,0x92,0xb0,0x00,0x00,0x00} }, { 0x104D9u, 4u, {0xf0,0x90,0x92,0xb1,0x00,0x00,0x00} }, { 0x104DAu, 4u, {0xf0,0x90,0x92,0xb2,0x00,0x00,0x00} },
    { 0x104DBu, 4u, {0xf0,0x90,0x92,0xb3,0x00,0x00,0x00} }, { 0x104DCu, 4u, {0xf0,0x90,0x92,0xb4,0x00,0x00,0x00} }, { 0x104DDu, 4u, {0xf0,0x90,0x92,0xb5,0x00,0x00,0x00} },
    { 0x104DEu, 4u, {0xf0,0x90,0x92,0xb6,0x00,0x00,0x00} }, { 0x104DFu, 4u, {0xf0,0x90,0x92,0xb7,0x00,0x00,0x00} }, { 0x104E0u, 4u, {0xf0,0x90,0x92,0xb8,0x00,0x00,0x00} },
    { 0x104E1u, 4u, {0xf0,0x90,0x92,0xb9,0x00,0x00,0x00} }, { 0x104E2u, 4u, {0xf0,0x90,0x92,0xba,0x00,0x00,0x00} }, { 0x104E3u, 4u, {0xf0,0x90,0x92,0xbb,0x00,0x00,0x00} },
    { 0x104E4u, 4u, {0xf0,0x90,0x92,0xbc,0x00,0x00,0x00} }, { 0x104E5u, 4u, {0xf0,0x90,0x92,0xbd,0x00,0x00,0x00} }, { 0x104E6u, 4u, {0xf0,0x90,0x92,0xbe,0x00,0x00,0x00} },
    { 0x104E7u, 4u, {0xf0,0x90,0x92,0xbf,0x00,0x00,0x00} }, { 0x104E8u, 4u, {0xf0,0x90,0x93,0x80,0x00,0x00,0x00} }, { 0x104E9u, 4u, {0xf0,0x90,0x93,0x81,0x00,0x00,0x00} },
    { 0x104EAu, 4u, {0xf0,0x90,0x93,0x82,0x00,0x00,0x00} }, { 0x104EBu, 4u, {0xf0,0x90,0x93,0x83,0x00,0x00,0x00} }, { 0x104ECu, 4u, {0xf0,0x90,0x93,0x84,0x00,0x00,0x00} },
    { 0x104EDu, 4u, {0xf0,0x90,0x93,0x85,0x00,0x00,0x00} }, { 0x104EEu, 4u, {0xf0,0x90,0x93,0x86,0x00,0x00,0x00} }, { 0x104EFu, 4u, {0xf0,0x90,0x93,0x87,0x00,0x00,0x00} },
    { 0x104F0u, 4u, {0xf0,0x90,0x93,0x88,0x00,0x00,0x00} }, { 0x104F1u, 4u, {0xf0,0x90,0x93,0x89,0x00,0x00,0x00} }, { 0x104F2u, 4u, {0xf0,0x90,0x93,0x8a,0x00,0x00,0x00} },
    { 0x104F3u, 4u, {0xf0,0x90,0x93,0x8b,0x00,0x00,0x00} }, { 0x104F4u, 4u, {0xf0,0x90,0x93,0x8c,0x00,0x00,0x00} }, { 0x104F5u, 4u, {0xf0,0x90,0x93,0x8d,0x00,0x00,0x00} },
    { 0x104F6u, 4u, {0xf0,0x90,0x93,0x8e,0x00,0x00,0x00} }, { 0x104F7u, 4u, {0xf0,0x90,0x93,0x8f,0x00,0x00,0x00} }, { 0x104F8u, 4u, {0xf0,0x90,0x93,0x90,0x00,0x00,0x00} },
    { 0x104F9u, 4u, {0xf0,0x90,0x93,0x91,0x00,0x00,0x00} }, { 0x104FAu, 4u, {0xf0,0x90,0x93,0x92,0x00,0x00,0x00} }, { 0x104FBu, 4u, {0xf0,0x90,0x93,0x93,0x00,0x00,0x00} },
    { 0x10597u, 4u, {0xf0,0x90,0x95,0xb0,0x00,0x00,0x00} }, { 0x10598u, 4u, {0xf0,0x90,0x95,0xb1,0x00,0x00,0x00} }, { 0x10599u, 4u, {0xf0,0x90,0x95,0xb2,0x00,0x00,0x00} },
    { 0x1059Au, 4u, {0xf0,0x90,0x95,0xb3,0x00,0x00,0x00} }, { 0x1059Bu, 4u, {0xf0,0x90,0x95,0xb4,0x00,0x00,0x00} }, { 0x1059Cu, 4u, {0xf0,0x90,0x95,0xb5,0x00,0x00,0x00} },
    { 0x1059Du, 4u, {0xf0,0x90,0x95,0xb6,0x00,0x00,0x00} }, { 0x1059Eu, 4u, {0xf0,0x90,0x95,0xb7,0x00,0x00,0x00} }, { 0x1059Fu, 4u, {0xf0,0x90,0x95,0xb8,0x00,0x00,0x00} },
    { 0x105A0u, 4u, {0xf0,0x90,0x95,0xb9,0x00,0x00,0x00} }, { 0x105A1u, 4u, {0xf0,0x90,0x95,0xba,0x00,0x00,0x00} }, { 0x105A3u, 4u, {0xf0,0x90,0x95,0xbc,0x00,0x00,0x00} },
    { 0x105A4u, 4u, {0xf0,0x90,0x95,0xbd,0x00,0x00,0x00} }, { 0x105A5u, 4u, {0xf0,0x90,0x95,0xbe,0x00,0x00,0x00} }, { 0x105A6u, 4u, {0xf0,0x90,0x95,0xbf,0x00,0x00,0x00} },
    { 0x105A7u, 4u, {0xf0,0x90,0x96,0x80,0x00,0x00,0x00} }, { 0x105A8u, 4u, {0xf0,0x90,0x96,0x81,0x00,0x00,0x00} }, { 0x105A9u, 4u, {0xf0,0x90,0x96,0x82,0x00,0x00,0x00} },
    { 0x105AAu, 4u, {0xf0,0x90,0x96,0x83,0x00,0x00,0x00} }, { 0x105ABu, 4u, {0xf0,0x90,0x96,0x84,0x00,0x00,0x00} }, { 0x105ACu, 4u, {0xf0,0x90,0x96,0x85,0x00,0x00,0x00} },
    { 0x105ADu, 4u, {0xf0,0x90,0x96,0x86,0x00,0x00,0x00} }, { 0x105AEu, 4u, {0xf0,0x90,0x96,0x87,0x00,0x00,0x00} }, { 0x105AFu, 4u, {0xf0,0x90,0x96,0x88,0x00,0x00,0x00} },
    { 0x105B0u, 4u, {0xf0,0x90,0x96,0x89,0x00,0x00,0x00} }, { 0x105B1u, 4u, {0xf0,0x90,0x96,0x8a,0x00,0x00,0x00} }, { 0x105B3u, 4u, {0xf0,0x90,0x96,0x8c,0x00,0x00,0x00} },
    { 0x105B4u, 4u, {0xf0,0x90,0x96,0x8d,0x00,0x00,0x00} }, { 0x105B5u, 4u, {0xf0,0x90,0x96,0x8e,0x00,0x00,0x00} }, { 0x105B6u, 4u, {0xf0,0x90,0x96,0x8f,0x00,0x00,0x00} },
    { 0x105B7u, 4u, {0xf0,0x90,0x96,0x90,0x00,0x00,0x00} }, { 0x105B8u, 4u, {0xf0,0x90,0x96,0x91,0x00,0x00,0x00} }, { 0x105B9u, 4u, {0xf0,0x90,0x96,0x92,0x00,0x00,0x00} },
    { 0x105BBu, 4u, {0xf0,0x90,0x96,0x94,0x00,0x00,0x00} }, { 0x105BCu, 4u, {0xf0,0x90,0x96,0x95,0x00,0x00,0x00} }, { 0x10CC0u, 4u, {0xf0,0x90,0xb2,0x80,0x00,0x00,0x00} },
    { 0x10CC1u, 4u, {0xf0,0x90,0xb2,0x81,0x00,0x00,0x00} }, { 0x10CC2u, 4u, {0xf0,0x90,0xb2,0x82,0x00,0x00,0x00} }, { 0x10CC3u, 4u, {0xf0,0x90,0xb2,0x83,0x00,0x00,0x00} },
    { 0x10CC4u, 4u, {0xf0,0x90,0xb2,0x84,0x00,0x00,0x00} }, { 0x10CC5u, 4u, {0xf0,0x90,0xb2,0x85,0x00,0x00,0x00} }, { 0x10CC6u, 4u, {0xf0,0x90,0xb2,0x86,0x00,0x00,0x00} },
    { 0x10CC7u, 4u, {0xf0,0x90,0xb2,0x87,0x00,0x00,0x00} }, { 0x10CC8u, 4u, {0xf0,0x90,0xb2,0x88,0x00,0x00,0x00} }, { 0x10CC9u, 4u, {0xf0,0x90,0xb2,0x89,0x00,0x00,0x00} },
    { 0x10CCAu, 4u, {0xf0,0x90,0xb2,0x8a,0x00,0x00,0x00} }, { 0x10CCBu, 4u, {0xf0,0x90,0xb2,0x8b,0x00,0x00,0x00} }, { 0x10CCCu, 4u, {0xf0,0x90,0xb2,0x8c,0x00,0x00,0x00} },
    { 0x10CCDu, 4u, {0xf0,0x90,0xb2,0x8d,0x00,0x00,0x00} }, { 0x10CCEu, 4u, {0xf0,0x90,0xb2,0x8e,0x00,0x00,0x00} }, { 0x10CCFu, 4u, {0xf0,0x90,0xb2,0x8f,0x00,0x00,0x00} },
    { 0x10CD0u, 4u, {0xf0,0x90,0xb2,0x90,0x00,0x00,0x00} }, { 0x10CD1u, 4u, {0xf0,0x90,0xb2,0x91,0x00,0x00,0x00} }, { 0x10CD2u, 4u, {0xf0,0x90,0xb2,0x92,0x00,0x00,0x00} },
    { 0x10CD3u, 4u, {0xf0,0x90,0xb2,0x93,0x00,0x00,0x00} }, { 0x10CD4u, 4u, {0xf0,0x90,0xb2,0x94,0x00,0x00,0x00} }, { 0x10CD5u, 4u, {0xf0,0x90,0xb2,0x95,0x00,0x00,0x00} },
    { 0x10CD6u, 4u, {0xf0,0x90,0xb2,0x96,0x00,0x00,0x00} }, { 0x10CD7u, 4u, {0xf0,0x90,0xb2,0x97,0x00,0x00,0x00} }, { 0x10CD8u, 4u, {0xf0,0x90,0xb2,0x98,0x00,0x00,0x00} },
    { 0x10CD9u, 4u, {0xf0,0x90,0xb2,0x99,0x00,0x00,0x00} }, { 0x10CDAu, 4u, {0xf0,0x90,0xb2,0x9a,0x00,0x00,0x00} }, { 0x10CDBu, 4u, {0xf0,0x90,0xb2,0x9b,0x00,0x00,0x00} },
    { 0x10CDCu, 4u, {0xf0,0x90,0xb2,0x9c,0x00,0x00,0x00} }, { 0x10CDDu, 4u, {0xf0,0x90,0xb2,0x9d,0x00,0x00,0x00} }, { 0x10CDEu, 4u, {0xf0,0x90,0xb2,0x9e,0x00,0x00,0x00} },
    { 0x10CDFu, 4u, {0xf0,0x90,0xb2,0x9f,0x00,0x00,0x00} }, { 0x10CE0u, 4u, {0xf0,0x90,0xb2,0xa0,0x00,0x00,0x00} }, { 0x10CE1u, 4u, {0xf0,0x90,0xb2,0xa1,0x00,0x00,0x00} },
    { 0x10CE2u, 4u, {0xf0,0x90,0xb2,0xa2,0x00,0x00,0x00} }, { 0x10CE3u, 4u, {0xf0,0x90,0xb2,0xa3,0x00,0x00,0x00} }, { 0x10CE4u, 4u, {0xf0,0x90,0xb2,0xa4,0x00,0x00,0x00} },
    { 0x10CE5u, 4u, {0xf0,0x90,0xb2,0xa5,0x00,0x00,0x00} }, { 0x10CE6u, 4u, {0xf0,0x90,0xb2,0xa6,0x00,0x00,0x00} }, { 0x10CE7u, 4u, {0xf0,0x90,0xb2,0xa7,0x00,0x00,0x00} },
    { 0x10CE8u, 4u, {0xf0,0x90,0xb2,0xa8,0x00,0x00,0x00} }, { 0x10CE9u, 4u, {0xf0,0x90,0xb2,0xa9,0x00,0x00,0x00} }, { 0x10CEAu, 4u, {0xf0,0x90,0xb2,0xaa,0x00,0x00,0x00} },
    { 0x10CEBu, 4u, {0xf0,0x90,0xb2,0xab,0x00,0x00,0x00} }, { 0x10CECu, 4u, {0xf0,0x90,0xb2,0xac,0x00,0x00,0x00} }, { 0x10CEDu, 4u, {0xf0,0x90,0xb2,0xad,0x00,0x00,0x00} },
    { 0x10CEEu, 4u, {0xf0,0x90,0xb2,0xae,0x00,0x00,0x00} }, { 0x10CEFu, 4u, {0xf0,0x90,0xb2,0xaf,0x00,0x00,0x00} }, { 0x10CF0u, 4u, {0xf0,0x90,0xb2,0xb0,0x00,0x00,0x00} },
    { 0x10CF1u, 4u, {0xf0,0x90,0xb2,0xb1,0x00,0x00,0x00} }, { 0x10CF2u, 4u, {0xf0,0x90,0xb2,0xb2,0x00,0x00,0x00} }, { 0x10D70u, 4u, {0xf0,0x90,0xb5,0x90,0x00,0x00,0x00} },
    { 0x10D71u, 4u, {0xf0,0x90,0xb5,0x91,0x00,0x00,0x00} }, { 0x10D72u, 4u, {0xf0,0x90,0xb5,0x92,0x00,0x00,0x00} }, { 0x10D73u, 4u, {0xf0,0x90,0xb5,0x93,0x00,0x00,0x00} },
    { 0x10D74u, 4u, {0xf0,0x90,0xb5,0x94,0x00,0x00,0x00} }, { 0x10D75u, 4u, {0xf0,0x90,0xb5,0x95,0x00,0x00,0x00} }, { 0x10D76u, 4u, {0xf0,0x90,0xb5,0x96,0x00,0x00,0x00} },
    { 0x10D77u, 4u, {0xf0,0x90,0xb5,0x97,0x00,0x00,0x00} }, { 0x10D78u, 4u, {0xf0,0x90,0xb5,0x98,0x00,0x00,0x00} }, { 0x10D79u, 4u, {0xf0,0x90,0xb5,0x99,0x00,0x00,0x00} },
    { 0x10D7Au, 4u, {0xf0,0x90,0xb5,0x9a,0x00,0x00,0x00} }, { 0x10D7Bu, 4u, {0xf0,0x90,0xb5,0x9b,0x00,0x00,0x00} }, { 0x10D7Cu, 4u, {0xf0,0x90,0xb5,0x9c,0x00,0x00,0x00} },
    { 0x10D7Du, 4u, {0xf0,0x90,0xb5,0x9d,0x00,0x00,0x00} }, { 0x10D7Eu, 4u, {0xf0,0x90,0xb5,0x9e,0x00,0x00,0x00} }, { 0x10D7Fu, 4u, {0xf0,0x90,0xb5,0x9f,0x00,0x00,0x00} },
    { 0x10D80u, 4u, {0xf0,0x90,0xb5,0xa0,0x00,0x00,0x00} }, { 0x10D81u, 4u, {0xf0,0x90,0xb5,0xa1,0x00,0x00,0x00} }, { 0x10D82u, 4u, {0xf0,0x90,0xb5,0xa2,0x00,0x00,0x00} },
    { 0x10D83u, 4u, {0xf0,0x90,0xb5,0xa3,0x00,0x00,0x00} }, { 0x10D84u, 4u, {0xf0,0x90,0xb5,0xa4,0x00,0x00,0x00} }, { 0x10D85u, 4u, {0xf0,0x90,0xb5,0xa5,0x00,0x00,0x00} },
    { 0x118C0u, 4u, {0xf0,0x91,0xa2,0xa0,0x00,0x00,0x00} }, { 0x118C1u, 4u, {0xf0,0x91,0xa2,0xa1,0x00,0x00,0x00} }, { 0x118C2u, 4u, {0xf0,0x91,0xa2,0xa2,0x00,0x00,0x00} },
    { 0x118C3u, 4u, {0xf0,0x91,0xa2,0xa3,0x00,0x00,0x00} }, { 0x118C4u, 4u, {0xf0,0x91,0xa2,0xa4,0x00,0x00,0x00} }, { 0x118C5u, 4u, {0xf0,0x91,0xa2,0xa5,0x00,0x00,0x00} },
    { 0x118C6u, 4u, {0xf0,0x91,0xa2,0xa6,0x00,0x00,0x00} }, { 0x118C7u, 4u, {0xf0,0x91,0xa2,0xa7,0x00,0x00,0x00} }, { 0x118C8u, 4u, {0xf0,0x91,0xa2,0xa8,0x00,0x00,0x00} },
    { 0x118C9u, 4u, {0xf0,0x91,0xa2,0xa9,0x00,0x00,0x00} }, { 0x118CAu, 4u, {0xf0,0x91,0xa2,0xaa,0x00,0x00,0x00} }, { 0x118CBu, 4u, {0xf0,0x91,0xa2,0xab,0x00,0x00,0x00} },
    { 0x118CCu, 4u, {0xf0,0x91,0xa2,0xac,0x00,0x00,0x00} }, { 0x118CDu, 4u, {0xf0,0x91,0xa2,0xad,0x00,0x00,0x00} }, { 0x118CEu, 4u, {0xf0,0x91,0xa2,0xae,0x00,0x00,0x00} },
    { 0x118CFu, 4u, {0xf0,0x91,0xa2,0xaf,0x00,0x00,0x00} }, { 0x118D0u, 4u, {0xf0,0x91,0xa2,0xb0,0x00,0x00,0x00} }, { 0x118D1u, 4u, {0xf0,0x91,0xa2,0xb1,0x00,0x00,0x00} },
    { 0x118D2u, 4u, {0xf0,0x91,0xa2,0xb2,0x00,0x00,0x00} }, { 0x118D3u, 4u, {0xf0,0x91,0xa2,0xb3,0x00,0x00,0x00} }, { 0x118D4u, 4u, {0xf0,0x91,0xa2,0xb4,0x00,0x00,0x00} },
    { 0x118D5u, 4u, {0xf0,0x91,0xa2,0xb5,0x00,0x00,0x00} }, { 0x118D6u, 4u, {0xf0,0x91,0xa2,0xb6,0x00,0x00,0x00} }, { 0x118D7u, 4u, {0xf0,0x91,0xa2,0xb7,0x00,0x00,0x00} },
    { 0x118D8u, 4u, {0xf0,0x91,0xa2,0xb8,0x00,0x00,0x00} }, { 0x118D9u, 4u, {0xf0,0x91,0xa2,0xb9,0x00,0x00,0x00} }, { 0x118DAu, 4u, {0xf0,0x91,0xa2,0xba,0x00,0x00,0x00} },
    { 0x118DBu, 4u, {0xf0,0x91,0xa2,0xbb,0x00,0x00,0x00} }, { 0x118DCu, 4u, {0xf0,0x91,0xa2,0xbc,0x00,0x00,0x00} }, { 0x118DDu, 4u, {0xf0,0x91,0xa2,0xbd,0x00,0x00,0x00} },
    { 0x118DEu, 4u, {0xf0,0x91,0xa2,0xbe,0x00,0x00,0x00} }, { 0x118DFu, 4u, {0xf0,0x91,0xa2,0xbf,0x00,0x00,0x00} }, { 0x16E60u, 4u, {0xf0,0x96,0xb9,0x80,0x00,0x00,0x00} },
    { 0x16E61u, 4u, {0xf0,0x96,0xb9,0x81,0x00,0x00,0x00} }, { 0x16E62u, 4u, {0xf0,0x96,0xb9,0x82,0x00,0x00,0x00} }, { 0x16E63u, 4u, {0xf0,0x96,0xb9,0x83,0x00,0x00,0x00} },
    { 0x16E64u, 4u, {0xf0,0x96,0xb9,0x84,0x00,0x00,0x00} }, { 0x16E65u, 4u, {0xf0,0x96,0xb9,0x85,0x00,0x00,0x00} }, { 0x16E66u, 4u, {0xf0,0x96,0xb9,0x86,0x00,0x00,0x00} },
    { 0x16E67u, 4u, {0xf0,0x96,0xb9,0x87,0x00,0x00,0x00} }, { 0x16E68u, 4u, {0xf0,0x96,0xb9,0x88,0x00,0x00,0x00} }, { 0x16E69u, 4u, {0xf0,0x96,0xb9,0x89,0x00,0x00,0x00} },
    { 0x16E6Au, 4u, {0xf0,0x96,0xb9,0x8a,0x00,0x00,0x00} }, { 0x16E6Bu, 4u, {0xf0,0x96,0xb9,0x8b,0x00,0x00,0x00} }, { 0x16E6Cu, 4u, {0xf0,0x96,0xb9,0x8c,0x00,0x00,0x00} },
    { 0x16E6Du, 4u, {0xf0,0x96,0xb9,0x8d,0x00,0x00,0x00} }, { 0x16E6Eu, 4u, {0xf0,0x96,0xb9,0x8e,0x00,0x00,0x00} }, { 0x16E6Fu, 4u, {0xf0,0x96,0xb9,0x8f,0x00,0x00,0x00} },
    { 0x16E70u, 4u, {0xf0,0x96,0xb9,0x90,0x00,0x00,0x00} }, { 0x16E71u, 4u, {0xf0,0x96,0xb9,0x91,0x00,0x00,0x00} }, { 0x16E72u, 4u, {0xf0,0x96,0xb9,0x92,0x00,0x00,0x00} },
    { 0x16E73u, 4u, {0xf0,0x96,0xb9,0x93,0x00,0x00,0x00} }, { 0x16E74u, 4u, {0xf0,0x96,0xb9,0x94,0x00,0x00,0x00} }, { 0x16E75u, 4u, {0xf0,0x96,0xb9,0x95,0x00,0x00,0x00} },
    { 0x16E76u, 4u, {0xf0,0x96,0xb9,0x96,0x00,0x00,0x00} }, { 0x16E77u, 4u, {0xf0,0x96,0xb9,0x97,0x00,0x00,0x00} }, { 0x16E78u, 4u, {0xf0,0x96,0xb9,0x98,0x00,0x00,0x00} },
    { 0x16E79u, 4u, {0xf0,0x96,0xb9,0x99,0x00,0x00,0x00} }, { 0x16E7Au, 4u, {0xf0,0x96,0xb9,0x9a,0x00,0x00,0x00} }, { 0x16E7Bu, 4u, {0xf0,0x96,0xb9,0x9b,0x00,0x00,0x00} },
    { 0x16E7Cu, 4u, {0xf0,0x96,0xb9,0x9c,0x00,0x00,0x00} }, { 0x16E7Du, 4u, {0xf0,0x96,0xb9,0x9d,0x00,0x00,0x00} }, { 0x16E7Eu, 4u, {0xf0,0x96,0xb9,0x9e,0x00,0x00,0x00} },
    { 0x16E7Fu, 4u, {0xf0,0x96,0xb9,0x9f,0x00,0x00,0x00} }, { 0x1E922u, 4u, {0xf0,0x9e,0xa4,0x80,0x00,0x00,0x00} }, { 0x1E923u, 4u, {0xf0,0x9e,0xa4,0x81,0x00,0x00,0x00} },
    { 0x1E924u, 4u, {0xf0,0x9e,0xa4,0x82,0x00,0x00,0x00} }, { 0x1E925u, 4u, {0xf0,0x9e,0xa4,0x83,0x00,0x00,0x00} }, { 0x1E926u, 4u, {0xf0,0x9e,0xa4,0x84,0x00,0x00,0x00} },
    { 0x1E927u, 4u, {0xf0,0x9e,0xa4,0x85,0x00,0x00,0x00} }, { 0x1E928u, 4u, {0xf0,0x9e,0xa4,0x86,0x00,0x00,0x00} }, { 0x1E929u, 4u, {0xf0,0x9e,0xa4,0x87,0x00,0x00,0x00} },
    { 0x1E92Au, 4u, {0xf0,0x9e,0xa4,0x88,0x00,0x00,0x00} }, { 0x1E92Bu, 4u, {0xf0,0x9e,0xa4,0x89,0x00,0x00,0x00} }, { 0x1E92Cu, 4u, {0xf0,0x9e,0xa4,0x8a,0x00,0x00,0x00} },
    { 0x1E92Du, 4u, {0xf0,0x9e,0xa4,0x8b,0x00,0x00,0x00} }, { 0x1E92Eu, 4u, {0xf0,0x9e,0xa4,0x8c,0x00,0x00,0x00} }, { 0x1E92Fu, 4u, {0xf0,0x9e,0xa4,0x8d,0x00,0x00,0x00} },
    { 0x1E930u, 4u, {0xf0,0x9e,0xa4,0x8e,0x00,0x00,0x00} }, { 0x1E931u, 4u, {0xf0,0x9e,0xa4,0x8f,0x00,0x00,0x00} }, { 0x1E932u, 4u, {0xf0,0x9e,0xa4,0x90,0x00,0x00,0x00} },
    { 0x1E933u, 4u, {0xf0,0x9e,0xa4,0x91,0x00,0x00,0x00} }, { 0x1E934u, 4u, {0xf0,0x9e,0xa4,0x92,0x00,0x00,0x00} }, { 0x1E935u, 4u, {0xf0,0x9e,0xa4,0x93,0x00,0x00,0x00} },
    { 0x1E936u, 4u, {0xf0,0x9e,0xa4,0x94,0x00,0x00,0x00} }, { 0x1E937u, 4u, {0xf0,0x9e,0xa4,0x95,0x00,0x00,0x00} }, { 0x1E938u, 4u, {0xf0,0x9e,0xa4,0x96,0x00,0x00,0x00} },
    { 0x1E939u, 4u, {0xf0,0x9e,0xa4,0x97,0x00,0x00,0x00} }, { 0x1E93Au, 4u, {0xf0,0x9e,0xa4,0x98,0x00,0x00,0x00} }, { 0x1E93Bu, 4u, {0xf0,0x9e,0xa4,0x99,0x00,0x00,0x00} },
    { 0x1E93Cu, 4u, {0xf0,0x9e,0xa4,0x9a,0x00,0x00,0x00} }, { 0x1E93Du, 4u, {0xf0,0x9e,0xa4,0x9b,0x00,0x00,0x00} }, { 0x1E93Eu, 4u, {0xf0,0x9e,0xa4,0x9c,0x00,0x00,0x00} },
    { 0x1E93Fu, 4u, {0xf0,0x9e,0xa4,0x9d,0x00,0x00,0x00} }, { 0x1E940u, 4u, {0xf0,0x9e,0xa4,0x9e,0x00,0x00,0x00} }, { 0x1E941u, 4u, {0xf0,0x9e,0xa4,0x9f,0x00,0x00,0x00} },
    { 0x1E942u, 4u, {0xf0,0x9e,0xa4,0xa0,0x00,0x00,0x00} }, { 0x1E943u, 4u, {0xf0,0x9e,0xa4,0xa1,0x00,0x00,0x00} },
};
static const syntra_case_map_t SYNTRA_UNICODE_LOWER[1434] = {
    { 0x00C0u, 2u, {0xc3,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x00C1u, 2u, {0xc3,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x00C2u, 2u, {0xc3,0xa2,0x00,0x00,0x00,0x00,0x00} },
    { 0x00C3u, 2u, {0xc3,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x00C4u, 2u, {0xc3,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x00C5u, 2u, {0xc3,0xa5,0x00,0x00,0x00,0x00,0x00} },
    { 0x00C6u, 2u, {0xc3,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0x00C7u, 2u, {0xc3,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x00C8u, 2u, {0xc3,0xa8,0x00,0x00,0x00,0x00,0x00} },
    { 0x00C9u, 2u, {0xc3,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x00CAu, 2u, {0xc3,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x00CBu, 2u, {0xc3,0xab,0x00,0x00,0x00,0x00,0x00} },
    { 0x00CCu, 2u, {0xc3,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x00CDu, 2u, {0xc3,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x00CEu, 2u, {0xc3,0xae,0x00,0x00,0x00,0x00,0x00} },
    { 0x00CFu, 2u, {0xc3,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x00D0u, 2u, {0xc3,0xb0,0x00,0x00,0x00,0x00,0x00} }, { 0x00D1u, 2u, {0xc3,0xb1,0x00,0x00,0x00,0x00,0x00} },
    { 0x00D2u, 2u, {0xc3,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x00D3u, 2u, {0xc3,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x00D4u, 2u, {0xc3,0xb4,0x00,0x00,0x00,0x00,0x00} },
    { 0x00D5u, 2u, {0xc3,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x00D6u, 2u, {0xc3,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x00D8u, 2u, {0xc3,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x00D9u, 2u, {0xc3,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x00DAu, 2u, {0xc3,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x00DBu, 2u, {0xc3,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x00DCu, 2u, {0xc3,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x00DDu, 2u, {0xc3,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x00DEu, 2u, {0xc3,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x0100u, 2u, {0xc4,0x81,0x00,0x00,0x00,0x00,0x00} }, { 0x0102u, 2u, {0xc4,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0104u, 2u, {0xc4,0x85,0x00,0x00,0x00,0x00,0x00} },
    { 0x0106u, 2u, {0xc4,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x0108u, 2u, {0xc4,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x010Au, 2u, {0xc4,0x8b,0x00,0x00,0x00,0x00,0x00} },
    { 0x010Cu, 2u, {0xc4,0x8d,0x00,0x00,0x00,0x00,0x00} }, { 0x010Eu, 2u, {0xc4,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0110u, 2u, {0xc4,0x91,0x00,0x00,0x00,0x00,0x00} },
    { 0x0112u, 2u, {0xc4,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x0114u, 2u, {0xc4,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x0116u, 2u, {0xc4,0x97,0x00,0x00,0x00,0x00,0x00} },
    { 0x0118u, 2u, {0xc4,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x011Au, 2u, {0xc4,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x011Cu, 2u, {0xc4,0x9d,0x00,0x00,0x00,0x00,0x00} },
    { 0x011Eu, 2u, {0xc4,0x9f,0x00,0x00,0x00,0x00,0x00} }, { 0x0120u, 2u, {0xc4,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x0122u, 2u, {0xc4,0xa3,0x00,0x00,0x00,0x00,0x00} },
    { 0x0124u, 2u, {0xc4,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x0126u, 2u, {0xc4,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x0128u, 2u, {0xc4,0xa9,0x00,0x00,0x00,0x00,0x00} },
    { 0x012Au, 2u, {0xc4,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x012Cu, 2u, {0xc4,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x012Eu, 2u, {0xc4,0xaf,0x00,0x00,0x00,0x00,0x00} },
    { 0x0130u, 3u, {0x69,0xcc,0x87,0x00,0x00,0x00,0x00} }, { 0x0132u, 2u, {0xc4,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x0134u, 2u, {0xc4,0xb5,0x00,0x00,0x00,0x00,0x00} },
    { 0x0136u, 2u, {0xc4,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x0139u, 2u, {0xc4,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x013Bu, 2u, {0xc4,0xbc,0x00,0x00,0x00,0x00,0x00} },
    { 0x013Du, 2u, {0xc4,0xbe,0x00,0x00,0x00,0x00,0x00} }, { 0x013Fu, 2u, {0xc5,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0141u, 2u, {0xc5,0x82,0x00,0x00,0x00,0x00,0x00} },
    { 0x0143u, 2u, {0xc5,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x0145u, 2u, {0xc5,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0147u, 2u, {0xc5,0x88,0x00,0x00,0x00,0x00,0x00} },
    { 0x014Au, 2u, {0xc5,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x014Cu, 2u, {0xc5,0x8d,0x00,0x00,0x00,0x00,0x00} }, { 0x014Eu, 2u, {0xc5,0x8f,0x00,0x00,0x00,0x00,0x00} },
    { 0x0150u, 2u, {0xc5,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x0152u, 2u, {0xc5,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x0154u, 2u, {0xc5,0x95,0x00,0x00,0x00,0x00,0x00} },
    { 0x0156u, 2u, {0xc5,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x0158u, 2u, {0xc5,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x015Au, 2u, {0xc5,0x9b,0x00,0x00,0x00,0x00,0x00} },
    { 0x015Cu, 2u, {0xc5,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x015Eu, 2u, {0xc5,0x9f,0x00,0x00,0x00,0x00,0x00} }, { 0x0160u, 2u, {0xc5,0xa1,0x00,0x00,0x00,0x00,0x00} },
    { 0x0162u, 2u, {0xc5,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x0164u, 2u, {0xc5,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x0166u, 2u, {0xc5,0xa7,0x00,0x00,0x00,0x00,0x00} },
    { 0x0168u, 2u, {0xc5,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x016Au, 2u, {0xc5,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x016Cu, 2u, {0xc5,0xad,0x00,0x00,0x00,0x00,0x00} },
    { 0x016Eu, 2u, {0xc5,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x0170u, 2u, {0xc5,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x0172u, 2u, {0xc5,0xb3,0x00,0x00,0x00,0x00,0x00} },
    { 0x0174u, 2u, {0xc5,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x0176u, 2u, {0xc5,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x0178u, 2u, {0xc3,0xbf,0x00,0x00,0x00,0x00,0x00} },
    { 0x0179u, 2u, {0xc5,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x017Bu, 2u, {0xc5,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x017Du, 2u, {0xc5,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x0181u, 2u, {0xc9,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x0182u, 2u, {0xc6,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0184u, 2u, {0xc6,0x85,0x00,0x00,0x00,0x00,0x00} },
    { 0x0186u, 2u, {0xc9,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x0187u, 2u, {0xc6,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x0189u, 2u, {0xc9,0x96,0x00,0x00,0x00,0x00,0x00} },
    { 0x018Au, 2u, {0xc9,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x018Bu, 2u, {0xc6,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x018Eu, 2u, {0xc7,0x9d,0x00,0x00,0x00,0x00,0x00} },
    { 0x018Fu, 2u, {0xc9,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x0190u, 2u, {0xc9,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x0191u, 2u, {0xc6,0x92,0x00,0x00,0x00,0x00,0x00} },
    { 0x0193u, 2u, {0xc9,0xa0,0x00,0x00,0x00,0x00,0x00} }, { 0x0194u, 2u, {0xc9,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x0196u, 2u, {0xc9,0xa9,0x00,0x00,0x00,0x00,0x00} },
    { 0x0197u, 2u, {0xc9,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x0198u, 2u, {0xc6,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x019Cu, 2u, {0xc9,0xaf,0x00,0x00,0x00,0x00,0x00} },
    { 0x019Du, 2u, {0xc9,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x019Fu, 2u, {0xc9,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x01A0u, 2u, {0xc6,0xa1,0x00,0x00,0x00,0x00,0x00} },
    { 0x01A2u, 2u, {0xc6,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x01A4u, 2u, {0xc6,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x01A6u, 2u, {0xca,0x80,0x00,0x00,0x00,0x00,0x00} },
    { 0x01A7u, 2u, {0xc6,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x01A9u, 2u, {0xca,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x01ACu, 2u, {0xc6,0xad,0x00,0x00,0x00,0x00,0x00} },
    { 0x01AEu, 2u, {0xca,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x01AFu, 2u, {0xc6,0xb0,0x00,0x00,0x00,0x00,0x00} }, { 0x01B1u, 2u, {0xca,0x8a,0x00,0x00,0x00,0x00,0x00} },
    { 0x01B2u, 2u, {0xca,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x01B3u, 2u, {0xc6,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x01B5u, 2u, {0xc6,0xb6,0x00,0x00,0x00,0x00,0x00} },
    { 0x01B7u, 2u, {0xca,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x01B8u, 2u, {0xc6,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x01BCu, 2u, {0xc6,0xbd,0x00,0x00,0x00,0x00,0x00} },
    { 0x01C4u, 2u, {0xc7,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x01C5u, 2u, {0xc7,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x01C7u, 2u, {0xc7,0x89,0x00,0x00,0x00,0x00,0x00} },
    { 0x01C8u, 2u, {0xc7,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x01CAu, 2u, {0xc7,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x01CBu, 2u, {0xc7,0x8c,0x00,0x00,0x00,0x00,0x00} },
    { 0x01CDu, 2u, {0xc7,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x01CFu, 2u, {0xc7,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x01D1u, 2u, {0xc7,0x92,0x00,0x00,0x00,0x00,0x00} },
    { 0x01D3u, 2u, {0xc7,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x01D5u, 2u, {0xc7,0x96,0x00,0x00,0x00,0x00,0x00} }, { 0x01D7u, 2u, {0xc7,0x98,0x00,0x00,0x00,0x00,0x00} },
    { 0x01D9u, 2u, {0xc7,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x01DBu, 2u, {0xc7,0x9c,0x00,0x00,0x00,0x00,0x00} }, { 0x01DEu, 2u, {0xc7,0x9f,0x00,0x00,0x00,0x00,0x00} },
    { 0x01E0u, 2u, {0xc7,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x01E2u, 2u, {0xc7,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x01E4u, 2u, {0xc7,0xa5,0x00,0x00,0x00,0x00,0x00} },
    { 0x01E6u, 2u, {0xc7,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x01E8u, 2u, {0xc7,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x01EAu, 2u, {0xc7,0xab,0x00,0x00,0x00,0x00,0x00} },
    { 0x01ECu, 2u, {0xc7,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x01EEu, 2u, {0xc7,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x01F1u, 2u, {0xc7,0xb3,0x00,0x00,0x00,0x00,0x00} },
    { 0x01F2u, 2u, {0xc7,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x01F4u, 2u, {0xc7,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x01F6u, 2u, {0xc6,0x95,0x00,0x00,0x00,0x00,0x00} },
    { 0x01F7u, 2u, {0xc6,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x01F8u, 2u, {0xc7,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x01FAu, 2u, {0xc7,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x01FCu, 2u, {0xc7,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x01FEu, 2u, {0xc7,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x0200u, 2u, {0xc8,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x0202u, 2u, {0xc8,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0204u, 2u, {0xc8,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x0206u, 2u, {0xc8,0x87,0x00,0x00,0x00,0x00,0x00} },
    { 0x0208u, 2u, {0xc8,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x020Au, 2u, {0xc8,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x020Cu, 2u, {0xc8,0x8d,0x00,0x00,0x00,0x00,0x00} },
    { 0x020Eu, 2u, {0xc8,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0210u, 2u, {0xc8,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x0212u, 2u, {0xc8,0x93,0x00,0x00,0x00,0x00,0x00} },
    { 0x0214u, 2u, {0xc8,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x0216u, 2u, {0xc8,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x0218u, 2u, {0xc8,0x99,0x00,0x00,0x00,0x00,0x00} },
    { 0x021Au, 2u, {0xc8,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x021Cu, 2u, {0xc8,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x021Eu, 2u, {0xc8,0x9f,0x00,0x00,0x00,0x00,0x00} },
    { 0x0220u, 2u, {0xc6,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x0222u, 2u, {0xc8,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x0224u, 2u, {0xc8,0xa5,0x00,0x00,0x00,0x00,0x00} },
    { 0x0226u, 2u, {0xc8,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x0228u, 2u, {0xc8,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x022Au, 2u, {0xc8,0xab,0x00,0x00,0x00,0x00,0x00} },
    { 0x022Cu, 2u, {0xc8,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x022Eu, 2u, {0xc8,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x0230u, 2u, {0xc8,0xb1,0x00,0x00,0x00,0x00,0x00} },
    { 0x0232u, 2u, {0xc8,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x023Au, 3u, {0xe2,0xb1,0xa5,0x00,0x00,0x00,0x00} }, { 0x023Bu, 2u, {0xc8,0xbc,0x00,0x00,0x00,0x00,0x00} },
    { 0x023Du, 2u, {0xc6,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x023Eu, 3u, {0xe2,0xb1,0xa6,0x00,0x00,0x00,0x00} }, { 0x0241u, 2u, {0xc9,0x82,0x00,0x00,0x00,0x00,0x00} },
    { 0x0243u, 2u, {0xc6,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0244u, 2u, {0xca,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x0245u, 2u, {0xca,0x8c,0x00,0x00,0x00,0x00,0x00} },
    { 0x0246u, 2u, {0xc9,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x0248u, 2u, {0xc9,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x024Au, 2u, {0xc9,0x8b,0x00,0x00,0x00,0x00,0x00} },
    { 0x024Cu, 2u, {0xc9,0x8d,0x00,0x00,0x00,0x00,0x00} }, { 0x024Eu, 2u, {0xc9,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0370u, 2u, {0xcd,0xb1,0x00,0x00,0x00,0x00,0x00} },
    { 0x0372u, 2u, {0xcd,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x0376u, 2u, {0xcd,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x037Fu, 2u, {0xcf,0xb3,0x00,0x00,0x00,0x00,0x00} },
    { 0x0386u, 2u, {0xce,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0x0388u, 2u, {0xce,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x0389u, 2u, {0xce,0xae,0x00,0x00,0x00,0x00,0x00} },
    { 0x038Au, 2u, {0xce,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x038Cu, 2u, {0xcf,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x038Eu, 2u, {0xcf,0x8d,0x00,0x00,0x00,0x00,0x00} },
    { 0x038Fu, 2u, {0xcf,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x0391u, 2u, {0xce,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x0392u, 2u, {0xce,0xb2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0393u, 2u, {0xce,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x0394u, 2u, {0xce,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x0395u, 2u, {0xce,0xb5,0x00,0x00,0x00,0x00,0x00} },
    { 0x0396u, 2u, {0xce,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x0397u, 2u, {0xce,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x0398u, 2u, {0xce,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x0399u, 2u, {0xce,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x039Au, 2u, {0xce,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x039Bu, 2u, {0xce,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x039Cu, 2u, {0xce,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x039Du, 2u, {0xce,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x039Eu, 2u, {0xce,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x039Fu, 2u, {0xce,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x03A0u, 2u, {0xcf,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x03A1u, 2u, {0xcf,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x03A3u, 2u, {0xcf,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x03A4u, 2u, {0xcf,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x03A5u, 2u, {0xcf,0x85,0x00,0x00,0x00,0x00,0x00} },
    { 0x03A6u, 2u, {0xcf,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x03A7u, 2u, {0xcf,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x03A8u, 2u, {0xcf,0x88,0x00,0x00,0x00,0x00,0x00} },
    { 0x03A9u, 2u, {0xcf,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x03AAu, 2u, {0xcf,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x03ABu, 2u, {0xcf,0x8b,0x00,0x00,0x00,0x00,0x00} },
    { 0x03CFu, 2u, {0xcf,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x03D8u, 2u, {0xcf,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x03DAu, 2u, {0xcf,0x9b,0x00,0x00,0x00,0x00,0x00} },
    { 0x03DCu, 2u, {0xcf,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x03DEu, 2u, {0xcf,0x9f,0x00,0x00,0x00,0x00,0x00} }, { 0x03E0u, 2u, {0xcf,0xa1,0x00,0x00,0x00,0x00,0x00} },
    { 0x03E2u, 2u, {0xcf,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x03E4u, 2u, {0xcf,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x03E6u, 2u, {0xcf,0xa7,0x00,0x00,0x00,0x00,0x00} },
    { 0x03E8u, 2u, {0xcf,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x03EAu, 2u, {0xcf,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x03ECu, 2u, {0xcf,0xad,0x00,0x00,0x00,0x00,0x00} },
    { 0x03EEu, 2u, {0xcf,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x03F4u, 2u, {0xce,0xb8,0x00,0x00,0x00,0x00,0x00} }, { 0x03F7u, 2u, {0xcf,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x03F9u, 2u, {0xcf,0xb2,0x00,0x00,0x00,0x00,0x00} }, { 0x03FAu, 2u, {0xcf,0xbb,0x00,0x00,0x00,0x00,0x00} }, { 0x03FDu, 2u, {0xcd,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x03FEu, 2u, {0xcd,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x03FFu, 2u, {0xcd,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x0400u, 2u, {0xd1,0x90,0x00,0x00,0x00,0x00,0x00} },
    { 0x0401u, 2u, {0xd1,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x0402u, 2u, {0xd1,0x92,0x00,0x00,0x00,0x00,0x00} }, { 0x0403u, 2u, {0xd1,0x93,0x00,0x00,0x00,0x00,0x00} },
    { 0x0404u, 2u, {0xd1,0x94,0x00,0x00,0x00,0x00,0x00} }, { 0x0405u, 2u, {0xd1,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x0406u, 2u, {0xd1,0x96,0x00,0x00,0x00,0x00,0x00} },
    { 0x0407u, 2u, {0xd1,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x0408u, 2u, {0xd1,0x98,0x00,0x00,0x00,0x00,0x00} }, { 0x0409u, 2u, {0xd1,0x99,0x00,0x00,0x00,0x00,0x00} },
    { 0x040Au, 2u, {0xd1,0x9a,0x00,0x00,0x00,0x00,0x00} }, { 0x040Bu, 2u, {0xd1,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x040Cu, 2u, {0xd1,0x9c,0x00,0x00,0x00,0x00,0x00} },
    { 0x040Du, 2u, {0xd1,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x040Eu, 2u, {0xd1,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0x040Fu, 2u, {0xd1,0x9f,0x00,0x00,0x00,0x00,0x00} },
    { 0x0410u, 2u, {0xd0,0xb0,0x00,0x00,0x00,0x00,0x00} }, { 0x0411u, 2u, {0xd0,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x0412u, 2u, {0xd0,0xb2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0413u, 2u, {0xd0,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x0414u, 2u, {0xd0,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x0415u, 2u, {0xd0,0xb5,0x00,0x00,0x00,0x00,0x00} },
    { 0x0416u, 2u, {0xd0,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x0417u, 2u, {0xd0,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x0418u, 2u, {0xd0,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x0419u, 2u, {0xd0,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x041Au, 2u, {0xd0,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x041Bu, 2u, {0xd0,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x041Cu, 2u, {0xd0,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x041Du, 2u, {0xd0,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x041Eu, 2u, {0xd0,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x041Fu, 2u, {0xd0,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x0420u, 2u, {0xd1,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0421u, 2u, {0xd1,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x0422u, 2u, {0xd1,0x82,0x00,0x00,0x00,0x00,0x00} }, { 0x0423u, 2u, {0xd1,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0424u, 2u, {0xd1,0x84,0x00,0x00,0x00,0x00,0x00} },
    { 0x0425u, 2u, {0xd1,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x0426u, 2u, {0xd1,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x0427u, 2u, {0xd1,0x87,0x00,0x00,0x00,0x00,0x00} },
    { 0x0428u, 2u, {0xd1,0x88,0x00,0x00,0x00,0x00,0x00} }, { 0x0429u, 2u, {0xd1,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x042Au, 2u, {0xd1,0x8a,0x00,0x00,0x00,0x00,0x00} },
    { 0x042Bu, 2u, {0xd1,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x042Cu, 2u, {0xd1,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x042Du, 2u, {0xd1,0x8d,0x00,0x00,0x00,0x00,0x00} },
    { 0x042Eu, 2u, {0xd1,0x8e,0x00,0x00,0x00,0x00,0x00} }, { 0x042Fu, 2u, {0xd1,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0460u, 2u, {0xd1,0xa1,0x00,0x00,0x00,0x00,0x00} },
    { 0x0462u, 2u, {0xd1,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x0464u, 2u, {0xd1,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x0466u, 2u, {0xd1,0xa7,0x00,0x00,0x00,0x00,0x00} },
    { 0x0468u, 2u, {0xd1,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x046Au, 2u, {0xd1,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x046Cu, 2u, {0xd1,0xad,0x00,0x00,0x00,0x00,0x00} },
    { 0x046Eu, 2u, {0xd1,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x0470u, 2u, {0xd1,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x0472u, 2u, {0xd1,0xb3,0x00,0x00,0x00,0x00,0x00} },
    { 0x0474u, 2u, {0xd1,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x0476u, 2u, {0xd1,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x0478u, 2u, {0xd1,0xb9,0x00,0x00,0x00,0x00,0x00} },
    { 0x047Au, 2u, {0xd1,0xbb,0x00,0x00,0x00,0x00,0x00} }, { 0x047Cu, 2u, {0xd1,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x047Eu, 2u, {0xd1,0xbf,0x00,0x00,0x00,0x00,0x00} },
    { 0x0480u, 2u, {0xd2,0x81,0x00,0x00,0x00,0x00,0x00} }, { 0x048Au, 2u, {0xd2,0x8b,0x00,0x00,0x00,0x00,0x00} }, { 0x048Cu, 2u, {0xd2,0x8d,0x00,0x00,0x00,0x00,0x00} },
    { 0x048Eu, 2u, {0xd2,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0490u, 2u, {0xd2,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x0492u, 2u, {0xd2,0x93,0x00,0x00,0x00,0x00,0x00} },
    { 0x0494u, 2u, {0xd2,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x0496u, 2u, {0xd2,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x0498u, 2u, {0xd2,0x99,0x00,0x00,0x00,0x00,0x00} },
    { 0x049Au, 2u, {0xd2,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x049Cu, 2u, {0xd2,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x049Eu, 2u, {0xd2,0x9f,0x00,0x00,0x00,0x00,0x00} },
    { 0x04A0u, 2u, {0xd2,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x04A2u, 2u, {0xd2,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x04A4u, 2u, {0xd2,0xa5,0x00,0x00,0x00,0x00,0x00} },
    { 0x04A6u, 2u, {0xd2,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x04A8u, 2u, {0xd2,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x04AAu, 2u, {0xd2,0xab,0x00,0x00,0x00,0x00,0x00} },
    { 0x04ACu, 2u, {0xd2,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x04AEu, 2u, {0xd2,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x04B0u, 2u, {0xd2,0xb1,0x00,0x00,0x00,0x00,0x00} },
    { 0x04B2u, 2u, {0xd2,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x04B4u, 2u, {0xd2,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x04B6u, 2u, {0xd2,0xb7,0x00,0x00,0x00,0x00,0x00} },
    { 0x04B8u, 2u, {0xd2,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x04BAu, 2u, {0xd2,0xbb,0x00,0x00,0x00,0x00,0x00} }, { 0x04BCu, 2u, {0xd2,0xbd,0x00,0x00,0x00,0x00,0x00} },
    { 0x04BEu, 2u, {0xd2,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x04C0u, 2u, {0xd3,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x04C1u, 2u, {0xd3,0x82,0x00,0x00,0x00,0x00,0x00} },
    { 0x04C3u, 2u, {0xd3,0x84,0x00,0x00,0x00,0x00,0x00} }, { 0x04C5u, 2u, {0xd3,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x04C7u, 2u, {0xd3,0x88,0x00,0x00,0x00,0x00,0x00} },
    { 0x04C9u, 2u, {0xd3,0x8a,0x00,0x00,0x00,0x00,0x00} }, { 0x04CBu, 2u, {0xd3,0x8c,0x00,0x00,0x00,0x00,0x00} }, { 0x04CDu, 2u, {0xd3,0x8e,0x00,0x00,0x00,0x00,0x00} },
    { 0x04D0u, 2u, {0xd3,0x91,0x00,0x00,0x00,0x00,0x00} }, { 0x04D2u, 2u, {0xd3,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x04D4u, 2u, {0xd3,0x95,0x00,0x00,0x00,0x00,0x00} },
    { 0x04D6u, 2u, {0xd3,0x97,0x00,0x00,0x00,0x00,0x00} }, { 0x04D8u, 2u, {0xd3,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x04DAu, 2u, {0xd3,0x9b,0x00,0x00,0x00,0x00,0x00} },
    { 0x04DCu, 2u, {0xd3,0x9d,0x00,0x00,0x00,0x00,0x00} }, { 0x04DEu, 2u, {0xd3,0x9f,0x00,0x00,0x00,0x00,0x00} }, { 0x04E0u, 2u, {0xd3,0xa1,0x00,0x00,0x00,0x00,0x00} },
    { 0x04E2u, 2u, {0xd3,0xa3,0x00,0x00,0x00,0x00,0x00} }, { 0x04E4u, 2u, {0xd3,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x04E6u, 2u, {0xd3,0xa7,0x00,0x00,0x00,0x00,0x00} },
    { 0x04E8u, 2u, {0xd3,0xa9,0x00,0x00,0x00,0x00,0x00} }, { 0x04EAu, 2u, {0xd3,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x04ECu, 2u, {0xd3,0xad,0x00,0x00,0x00,0x00,0x00} },
    { 0x04EEu, 2u, {0xd3,0xaf,0x00,0x00,0x00,0x00,0x00} }, { 0x04F0u, 2u, {0xd3,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x04F2u, 2u, {0xd3,0xb3,0x00,0x00,0x00,0x00,0x00} },
    { 0x04F4u, 2u, {0xd3,0xb5,0x00,0x00,0x00,0x00,0x00} }, { 0x04F6u, 2u, {0xd3,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x04F8u, 2u, {0xd3,0xb9,0x00,0x00,0x00,0x00,0x00} },
    { 0x04FAu, 2u, {0xd3,0xbb,0x00,0x00,0x00,0x00,0x00} }, { 0x04FCu, 2u, {0xd3,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x04FEu, 2u, {0xd3,0xbf,0x00,0x00,0x00,0x00,0x00} },
    { 0x0500u, 2u, {0xd4,0x81,0x00,0x00,0x00,0x00,0x00} }, { 0x0502u, 2u, {0xd4,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0504u, 2u, {0xd4,0x85,0x00,0x00,0x00,0x00,0x00} },
    { 0x0506u, 2u, {0xd4,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0x0508u, 2u, {0xd4,0x89,0x00,0x00,0x00,0x00,0x00} }, { 0x050Au, 2u, {0xd4,0x8b,0x00,0x00,0x00,0x00,0x00} },
    { 0x050Cu, 2u, {0xd4,0x8d,0x00,0x00,0x00,0x00,0x00} }, { 0x050Eu, 2u, {0xd4,0x8f,0x00,0x00,0x00,0x00,0x00} }, { 0x0510u, 2u, {0xd4,0x91,0x00,0x00,0x00,0x00,0x00} },
    { 0x0512u, 2u, {0xd4,0x93,0x00,0x00,0x00,0x00,0x00} }, { 0x0514u, 2u, {0xd4,0x95,0x00,0x00,0x00,0x00,0x00} }, { 0x0516u, 2u, {0xd4,0x97,0x00,0x00,0x00,0x00,0x00} },
    { 0x0518u, 2u, {0xd4,0x99,0x00,0x00,0x00,0x00,0x00} }, { 0x051Au, 2u, {0xd4,0x9b,0x00,0x00,0x00,0x00,0x00} }, { 0x051Cu, 2u, {0xd4,0x9d,0x00,0x00,0x00,0x00,0x00} },
    { 0x051Eu, 2u, {0xd4,0x9f,0x00,0x00,0x00,0x00,0x00} }, { 0x0520u, 2u, {0xd4,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x0522u, 2u, {0xd4,0xa3,0x00,0x00,0x00,0x00,0x00} },
    { 0x0524u, 2u, {0xd4,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x0526u, 2u, {0xd4,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x0528u, 2u, {0xd4,0xa9,0x00,0x00,0x00,0x00,0x00} },
    { 0x052Au, 2u, {0xd4,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x052Cu, 2u, {0xd4,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x052Eu, 2u, {0xd4,0xaf,0x00,0x00,0x00,0x00,0x00} },
    { 0x0531u, 2u, {0xd5,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0x0532u, 2u, {0xd5,0xa2,0x00,0x00,0x00,0x00,0x00} }, { 0x0533u, 2u, {0xd5,0xa3,0x00,0x00,0x00,0x00,0x00} },
    { 0x0534u, 2u, {0xd5,0xa4,0x00,0x00,0x00,0x00,0x00} }, { 0x0535u, 2u, {0xd5,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x0536u, 2u, {0xd5,0xa6,0x00,0x00,0x00,0x00,0x00} },
    { 0x0537u, 2u, {0xd5,0xa7,0x00,0x00,0x00,0x00,0x00} }, { 0x0538u, 2u, {0xd5,0xa8,0x00,0x00,0x00,0x00,0x00} }, { 0x0539u, 2u, {0xd5,0xa9,0x00,0x00,0x00,0x00,0x00} },
    { 0x053Au, 2u, {0xd5,0xaa,0x00,0x00,0x00,0x00,0x00} }, { 0x053Bu, 2u, {0xd5,0xab,0x00,0x00,0x00,0x00,0x00} }, { 0x053Cu, 2u, {0xd5,0xac,0x00,0x00,0x00,0x00,0x00} },
    { 0x053Du, 2u, {0xd5,0xad,0x00,0x00,0x00,0x00,0x00} }, { 0x053Eu, 2u, {0xd5,0xae,0x00,0x00,0x00,0x00,0x00} }, { 0x053Fu, 2u, {0xd5,0xaf,0x00,0x00,0x00,0x00,0x00} },
    { 0x0540u, 2u, {0xd5,0xb0,0x00,0x00,0x00,0x00,0x00} }, { 0x0541u, 2u, {0xd5,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x0542u, 2u, {0xd5,0xb2,0x00,0x00,0x00,0x00,0x00} },
    { 0x0543u, 2u, {0xd5,0xb3,0x00,0x00,0x00,0x00,0x00} }, { 0x0544u, 2u, {0xd5,0xb4,0x00,0x00,0x00,0x00,0x00} }, { 0x0545u, 2u, {0xd5,0xb5,0x00,0x00,0x00,0x00,0x00} },
    { 0x0546u, 2u, {0xd5,0xb6,0x00,0x00,0x00,0x00,0x00} }, { 0x0547u, 2u, {0xd5,0xb7,0x00,0x00,0x00,0x00,0x00} }, { 0x0548u, 2u, {0xd5,0xb8,0x00,0x00,0x00,0x00,0x00} },
    { 0x0549u, 2u, {0xd5,0xb9,0x00,0x00,0x00,0x00,0x00} }, { 0x054Au, 2u, {0xd5,0xba,0x00,0x00,0x00,0x00,0x00} }, { 0x054Bu, 2u, {0xd5,0xbb,0x00,0x00,0x00,0x00,0x00} },
    { 0x054Cu, 2u, {0xd5,0xbc,0x00,0x00,0x00,0x00,0x00} }, { 0x054Du, 2u, {0xd5,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x054Eu, 2u, {0xd5,0xbe,0x00,0x00,0x00,0x00,0x00} },
    { 0x054Fu, 2u, {0xd5,0xbf,0x00,0x00,0x00,0x00,0x00} }, { 0x0550u, 2u, {0xd6,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x0551u, 2u, {0xd6,0x81,0x00,0x00,0x00,0x00,0x00} },
    { 0x0552u, 2u, {0xd6,0x82,0x00,0x00,0x00,0x00,0x00} }, { 0x0553u, 2u, {0xd6,0x83,0x00,0x00,0x00,0x00,0x00} }, { 0x0554u, 2u, {0xd6,0x84,0x00,0x00,0x00,0x00,0x00} },
    { 0x0555u, 2u, {0xd6,0x85,0x00,0x00,0x00,0x00,0x00} }, { 0x0556u, 2u, {0xd6,0x86,0x00,0x00,0x00,0x00,0x00} }, { 0x10A0u, 3u, {0xe2,0xb4,0x80,0x00,0x00,0x00,0x00} },
    { 0x10A1u, 3u, {0xe2,0xb4,0x81,0x00,0x00,0x00,0x00} }, { 0x10A2u, 3u, {0xe2,0xb4,0x82,0x00,0x00,0x00,0x00} }, { 0x10A3u, 3u, {0xe2,0xb4,0x83,0x00,0x00,0x00,0x00} },
    { 0x10A4u, 3u, {0xe2,0xb4,0x84,0x00,0x00,0x00,0x00} }, { 0x10A5u, 3u, {0xe2,0xb4,0x85,0x00,0x00,0x00,0x00} }, { 0x10A6u, 3u, {0xe2,0xb4,0x86,0x00,0x00,0x00,0x00} },
    { 0x10A7u, 3u, {0xe2,0xb4,0x87,0x00,0x00,0x00,0x00} }, { 0x10A8u, 3u, {0xe2,0xb4,0x88,0x00,0x00,0x00,0x00} }, { 0x10A9u, 3u, {0xe2,0xb4,0x89,0x00,0x00,0x00,0x00} },
    { 0x10AAu, 3u, {0xe2,0xb4,0x8a,0x00,0x00,0x00,0x00} }, { 0x10ABu, 3u, {0xe2,0xb4,0x8b,0x00,0x00,0x00,0x00} }, { 0x10ACu, 3u, {0xe2,0xb4,0x8c,0x00,0x00,0x00,0x00} },
    { 0x10ADu, 3u, {0xe2,0xb4,0x8d,0x00,0x00,0x00,0x00} }, { 0x10AEu, 3u, {0xe2,0xb4,0x8e,0x00,0x00,0x00,0x00} }, { 0x10AFu, 3u, {0xe2,0xb4,0x8f,0x00,0x00,0x00,0x00} },
    { 0x10B0u, 3u, {0xe2,0xb4,0x90,0x00,0x00,0x00,0x00} }, { 0x10B1u, 3u, {0xe2,0xb4,0x91,0x00,0x00,0x00,0x00} }, { 0x10B2u, 3u, {0xe2,0xb4,0x92,0x00,0x00,0x00,0x00} },
    { 0x10B3u, 3u, {0xe2,0xb4,0x93,0x00,0x00,0x00,0x00} }, { 0x10B4u, 3u, {0xe2,0xb4,0x94,0x00,0x00,0x00,0x00} }, { 0x10B5u, 3u, {0xe2,0xb4,0x95,0x00,0x00,0x00,0x00} },
    { 0x10B6u, 3u, {0xe2,0xb4,0x96,0x00,0x00,0x00,0x00} }, { 0x10B7u, 3u, {0xe2,0xb4,0x97,0x00,0x00,0x00,0x00} }, { 0x10B8u, 3u, {0xe2,0xb4,0x98,0x00,0x00,0x00,0x00} },
    { 0x10B9u, 3u, {0xe2,0xb4,0x99,0x00,0x00,0x00,0x00} }, { 0x10BAu, 3u, {0xe2,0xb4,0x9a,0x00,0x00,0x00,0x00} }, { 0x10BBu, 3u, {0xe2,0xb4,0x9b,0x00,0x00,0x00,0x00} },
    { 0x10BCu, 3u, {0xe2,0xb4,0x9c,0x00,0x00,0x00,0x00} }, { 0x10BDu, 3u, {0xe2,0xb4,0x9d,0x00,0x00,0x00,0x00} }, { 0x10BEu, 3u, {0xe2,0xb4,0x9e,0x00,0x00,0x00,0x00} },
    { 0x10BFu, 3u, {0xe2,0xb4,0x9f,0x00,0x00,0x00,0x00} }, { 0x10C0u, 3u, {0xe2,0xb4,0xa0,0x00,0x00,0x00,0x00} }, { 0x10C1u, 3u, {0xe2,0xb4,0xa1,0x00,0x00,0x00,0x00} },
    { 0x10C2u, 3u, {0xe2,0xb4,0xa2,0x00,0x00,0x00,0x00} }, { 0x10C3u, 3u, {0xe2,0xb4,0xa3,0x00,0x00,0x00,0x00} }, { 0x10C4u, 3u, {0xe2,0xb4,0xa4,0x00,0x00,0x00,0x00} },
    { 0x10C5u, 3u, {0xe2,0xb4,0xa5,0x00,0x00,0x00,0x00} }, { 0x10C7u, 3u, {0xe2,0xb4,0xa7,0x00,0x00,0x00,0x00} }, { 0x10CDu, 3u, {0xe2,0xb4,0xad,0x00,0x00,0x00,0x00} },
    { 0x13A0u, 3u, {0xea,0xad,0xb0,0x00,0x00,0x00,0x00} }, { 0x13A1u, 3u, {0xea,0xad,0xb1,0x00,0x00,0x00,0x00} }, { 0x13A2u, 3u, {0xea,0xad,0xb2,0x00,0x00,0x00,0x00} },
    { 0x13A3u, 3u, {0xea,0xad,0xb3,0x00,0x00,0x00,0x00} }, { 0x13A4u, 3u, {0xea,0xad,0xb4,0x00,0x00,0x00,0x00} }, { 0x13A5u, 3u, {0xea,0xad,0xb5,0x00,0x00,0x00,0x00} },
    { 0x13A6u, 3u, {0xea,0xad,0xb6,0x00,0x00,0x00,0x00} }, { 0x13A7u, 3u, {0xea,0xad,0xb7,0x00,0x00,0x00,0x00} }, { 0x13A8u, 3u, {0xea,0xad,0xb8,0x00,0x00,0x00,0x00} },
    { 0x13A9u, 3u, {0xea,0xad,0xb9,0x00,0x00,0x00,0x00} }, { 0x13AAu, 3u, {0xea,0xad,0xba,0x00,0x00,0x00,0x00} }, { 0x13ABu, 3u, {0xea,0xad,0xbb,0x00,0x00,0x00,0x00} },
    { 0x13ACu, 3u, {0xea,0xad,0xbc,0x00,0x00,0x00,0x00} }, { 0x13ADu, 3u, {0xea,0xad,0xbd,0x00,0x00,0x00,0x00} }, { 0x13AEu, 3u, {0xea,0xad,0xbe,0x00,0x00,0x00,0x00} },
    { 0x13AFu, 3u, {0xea,0xad,0xbf,0x00,0x00,0x00,0x00} }, { 0x13B0u, 3u, {0xea,0xae,0x80,0x00,0x00,0x00,0x00} }, { 0x13B1u, 3u, {0xea,0xae,0x81,0x00,0x00,0x00,0x00} },
    { 0x13B2u, 3u, {0xea,0xae,0x82,0x00,0x00,0x00,0x00} }, { 0x13B3u, 3u, {0xea,0xae,0x83,0x00,0x00,0x00,0x00} }, { 0x13B4u, 3u, {0xea,0xae,0x84,0x00,0x00,0x00,0x00} },
    { 0x13B5u, 3u, {0xea,0xae,0x85,0x00,0x00,0x00,0x00} }, { 0x13B6u, 3u, {0xea,0xae,0x86,0x00,0x00,0x00,0x00} }, { 0x13B7u, 3u, {0xea,0xae,0x87,0x00,0x00,0x00,0x00} },
    { 0x13B8u, 3u, {0xea,0xae,0x88,0x00,0x00,0x00,0x00} }, { 0x13B9u, 3u, {0xea,0xae,0x89,0x00,0x00,0x00,0x00} }, { 0x13BAu, 3u, {0xea,0xae,0x8a,0x00,0x00,0x00,0x00} },
    { 0x13BBu, 3u, {0xea,0xae,0x8b,0x00,0x00,0x00,0x00} }, { 0x13BCu, 3u, {0xea,0xae,0x8c,0x00,0x00,0x00,0x00} }, { 0x13BDu, 3u, {0xea,0xae,0x8d,0x00,0x00,0x00,0x00} },
    { 0x13BEu, 3u, {0xea,0xae,0x8e,0x00,0x00,0x00,0x00} }, { 0x13BFu, 3u, {0xea,0xae,0x8f,0x00,0x00,0x00,0x00} }, { 0x13C0u, 3u, {0xea,0xae,0x90,0x00,0x00,0x00,0x00} },
    { 0x13C1u, 3u, {0xea,0xae,0x91,0x00,0x00,0x00,0x00} }, { 0x13C2u, 3u, {0xea,0xae,0x92,0x00,0x00,0x00,0x00} }, { 0x13C3u, 3u, {0xea,0xae,0x93,0x00,0x00,0x00,0x00} },
    { 0x13C4u, 3u, {0xea,0xae,0x94,0x00,0x00,0x00,0x00} }, { 0x13C5u, 3u, {0xea,0xae,0x95,0x00,0x00,0x00,0x00} }, { 0x13C6u, 3u, {0xea,0xae,0x96,0x00,0x00,0x00,0x00} },
    { 0x13C7u, 3u, {0xea,0xae,0x97,0x00,0x00,0x00,0x00} }, { 0x13C8u, 3u, {0xea,0xae,0x98,0x00,0x00,0x00,0x00} }, { 0x13C9u, 3u, {0xea,0xae,0x99,0x00,0x00,0x00,0x00} },
    { 0x13CAu, 3u, {0xea,0xae,0x9a,0x00,0x00,0x00,0x00} }, { 0x13CBu, 3u, {0xea,0xae,0x9b,0x00,0x00,0x00,0x00} }, { 0x13CCu, 3u, {0xea,0xae,0x9c,0x00,0x00,0x00,0x00} },
    { 0x13CDu, 3u, {0xea,0xae,0x9d,0x00,0x00,0x00,0x00} }, { 0x13CEu, 3u, {0xea,0xae,0x9e,0x00,0x00,0x00,0x00} }, { 0x13CFu, 3u, {0xea,0xae,0x9f,0x00,0x00,0x00,0x00} },
    { 0x13D0u, 3u, {0xea,0xae,0xa0,0x00,0x00,0x00,0x00} }, { 0x13D1u, 3u, {0xea,0xae,0xa1,0x00,0x00,0x00,0x00} }, { 0x13D2u, 3u, {0xea,0xae,0xa2,0x00,0x00,0x00,0x00} },
    { 0x13D3u, 3u, {0xea,0xae,0xa3,0x00,0x00,0x00,0x00} }, { 0x13D4u, 3u, {0xea,0xae,0xa4,0x00,0x00,0x00,0x00} }, { 0x13D5u, 3u, {0xea,0xae,0xa5,0x00,0x00,0x00,0x00} },
    { 0x13D6u, 3u, {0xea,0xae,0xa6,0x00,0x00,0x00,0x00} }, { 0x13D7u, 3u, {0xea,0xae,0xa7,0x00,0x00,0x00,0x00} }, { 0x13D8u, 3u, {0xea,0xae,0xa8,0x00,0x00,0x00,0x00} },
    { 0x13D9u, 3u, {0xea,0xae,0xa9,0x00,0x00,0x00,0x00} }, { 0x13DAu, 3u, {0xea,0xae,0xaa,0x00,0x00,0x00,0x00} }, { 0x13DBu, 3u, {0xea,0xae,0xab,0x00,0x00,0x00,0x00} },
    { 0x13DCu, 3u, {0xea,0xae,0xac,0x00,0x00,0x00,0x00} }, { 0x13DDu, 3u, {0xea,0xae,0xad,0x00,0x00,0x00,0x00} }, { 0x13DEu, 3u, {0xea,0xae,0xae,0x00,0x00,0x00,0x00} },
    { 0x13DFu, 3u, {0xea,0xae,0xaf,0x00,0x00,0x00,0x00} }, { 0x13E0u, 3u, {0xea,0xae,0xb0,0x00,0x00,0x00,0x00} }, { 0x13E1u, 3u, {0xea,0xae,0xb1,0x00,0x00,0x00,0x00} },
    { 0x13E2u, 3u, {0xea,0xae,0xb2,0x00,0x00,0x00,0x00} }, { 0x13E3u, 3u, {0xea,0xae,0xb3,0x00,0x00,0x00,0x00} }, { 0x13E4u, 3u, {0xea,0xae,0xb4,0x00,0x00,0x00,0x00} },
    { 0x13E5u, 3u, {0xea,0xae,0xb5,0x00,0x00,0x00,0x00} }, { 0x13E6u, 3u, {0xea,0xae,0xb6,0x00,0x00,0x00,0x00} }, { 0x13E7u, 3u, {0xea,0xae,0xb7,0x00,0x00,0x00,0x00} },
    { 0x13E8u, 3u, {0xea,0xae,0xb8,0x00,0x00,0x00,0x00} }, { 0x13E9u, 3u, {0xea,0xae,0xb9,0x00,0x00,0x00,0x00} }, { 0x13EAu, 3u, {0xea,0xae,0xba,0x00,0x00,0x00,0x00} },
    { 0x13EBu, 3u, {0xea,0xae,0xbb,0x00,0x00,0x00,0x00} }, { 0x13ECu, 3u, {0xea,0xae,0xbc,0x00,0x00,0x00,0x00} }, { 0x13EDu, 3u, {0xea,0xae,0xbd,0x00,0x00,0x00,0x00} },
    { 0x13EEu, 3u, {0xea,0xae,0xbe,0x00,0x00,0x00,0x00} }, { 0x13EFu, 3u, {0xea,0xae,0xbf,0x00,0x00,0x00,0x00} }, { 0x13F0u, 3u, {0xe1,0x8f,0xb8,0x00,0x00,0x00,0x00} },
    { 0x13F1u, 3u, {0xe1,0x8f,0xb9,0x00,0x00,0x00,0x00} }, { 0x13F2u, 3u, {0xe1,0x8f,0xba,0x00,0x00,0x00,0x00} }, { 0x13F3u, 3u, {0xe1,0x8f,0xbb,0x00,0x00,0x00,0x00} },
    { 0x13F4u, 3u, {0xe1,0x8f,0xbc,0x00,0x00,0x00,0x00} }, { 0x13F5u, 3u, {0xe1,0x8f,0xbd,0x00,0x00,0x00,0x00} }, { 0x1C89u, 3u, {0xe1,0xb2,0x8a,0x00,0x00,0x00,0x00} },
    { 0x1C90u, 3u, {0xe1,0x83,0x90,0x00,0x00,0x00,0x00} }, { 0x1C91u, 3u, {0xe1,0x83,0x91,0x00,0x00,0x00,0x00} }, { 0x1C92u, 3u, {0xe1,0x83,0x92,0x00,0x00,0x00,0x00} },
    { 0x1C93u, 3u, {0xe1,0x83,0x93,0x00,0x00,0x00,0x00} }, { 0x1C94u, 3u, {0xe1,0x83,0x94,0x00,0x00,0x00,0x00} }, { 0x1C95u, 3u, {0xe1,0x83,0x95,0x00,0x00,0x00,0x00} },
    { 0x1C96u, 3u, {0xe1,0x83,0x96,0x00,0x00,0x00,0x00} }, { 0x1C97u, 3u, {0xe1,0x83,0x97,0x00,0x00,0x00,0x00} }, { 0x1C98u, 3u, {0xe1,0x83,0x98,0x00,0x00,0x00,0x00} },
    { 0x1C99u, 3u, {0xe1,0x83,0x99,0x00,0x00,0x00,0x00} }, { 0x1C9Au, 3u, {0xe1,0x83,0x9a,0x00,0x00,0x00,0x00} }, { 0x1C9Bu, 3u, {0xe1,0x83,0x9b,0x00,0x00,0x00,0x00} },
    { 0x1C9Cu, 3u, {0xe1,0x83,0x9c,0x00,0x00,0x00,0x00} }, { 0x1C9Du, 3u, {0xe1,0x83,0x9d,0x00,0x00,0x00,0x00} }, { 0x1C9Eu, 3u, {0xe1,0x83,0x9e,0x00,0x00,0x00,0x00} },
    { 0x1C9Fu, 3u, {0xe1,0x83,0x9f,0x00,0x00,0x00,0x00} }, { 0x1CA0u, 3u, {0xe1,0x83,0xa0,0x00,0x00,0x00,0x00} }, { 0x1CA1u, 3u, {0xe1,0x83,0xa1,0x00,0x00,0x00,0x00} },
    { 0x1CA2u, 3u, {0xe1,0x83,0xa2,0x00,0x00,0x00,0x00} }, { 0x1CA3u, 3u, {0xe1,0x83,0xa3,0x00,0x00,0x00,0x00} }, { 0x1CA4u, 3u, {0xe1,0x83,0xa4,0x00,0x00,0x00,0x00} },
    { 0x1CA5u, 3u, {0xe1,0x83,0xa5,0x00,0x00,0x00,0x00} }, { 0x1CA6u, 3u, {0xe1,0x83,0xa6,0x00,0x00,0x00,0x00} }, { 0x1CA7u, 3u, {0xe1,0x83,0xa7,0x00,0x00,0x00,0x00} },
    { 0x1CA8u, 3u, {0xe1,0x83,0xa8,0x00,0x00,0x00,0x00} }, { 0x1CA9u, 3u, {0xe1,0x83,0xa9,0x00,0x00,0x00,0x00} }, { 0x1CAAu, 3u, {0xe1,0x83,0xaa,0x00,0x00,0x00,0x00} },
    { 0x1CABu, 3u, {0xe1,0x83,0xab,0x00,0x00,0x00,0x00} }, { 0x1CACu, 3u, {0xe1,0x83,0xac,0x00,0x00,0x00,0x00} }, { 0x1CADu, 3u, {0xe1,0x83,0xad,0x00,0x00,0x00,0x00} },
    { 0x1CAEu, 3u, {0xe1,0x83,0xae,0x00,0x00,0x00,0x00} }, { 0x1CAFu, 3u, {0xe1,0x83,0xaf,0x00,0x00,0x00,0x00} }, { 0x1CB0u, 3u, {0xe1,0x83,0xb0,0x00,0x00,0x00,0x00} },
    { 0x1CB1u, 3u, {0xe1,0x83,0xb1,0x00,0x00,0x00,0x00} }, { 0x1CB2u, 3u, {0xe1,0x83,0xb2,0x00,0x00,0x00,0x00} }, { 0x1CB3u, 3u, {0xe1,0x83,0xb3,0x00,0x00,0x00,0x00} },
    { 0x1CB4u, 3u, {0xe1,0x83,0xb4,0x00,0x00,0x00,0x00} }, { 0x1CB5u, 3u, {0xe1,0x83,0xb5,0x00,0x00,0x00,0x00} }, { 0x1CB6u, 3u, {0xe1,0x83,0xb6,0x00,0x00,0x00,0x00} },
    { 0x1CB7u, 3u, {0xe1,0x83,0xb7,0x00,0x00,0x00,0x00} }, { 0x1CB8u, 3u, {0xe1,0x83,0xb8,0x00,0x00,0x00,0x00} }, { 0x1CB9u, 3u, {0xe1,0x83,0xb9,0x00,0x00,0x00,0x00} },
    { 0x1CBAu, 3u, {0xe1,0x83,0xba,0x00,0x00,0x00,0x00} }, { 0x1CBDu, 3u, {0xe1,0x83,0xbd,0x00,0x00,0x00,0x00} }, { 0x1CBEu, 3u, {0xe1,0x83,0xbe,0x00,0x00,0x00,0x00} },
    { 0x1CBFu, 3u, {0xe1,0x83,0xbf,0x00,0x00,0x00,0x00} }, { 0x1E00u, 3u, {0xe1,0xb8,0x81,0x00,0x00,0x00,0x00} }, { 0x1E02u, 3u, {0xe1,0xb8,0x83,0x00,0x00,0x00,0x00} },
    { 0x1E04u, 3u, {0xe1,0xb8,0x85,0x00,0x00,0x00,0x00} }, { 0x1E06u, 3u, {0xe1,0xb8,0x87,0x00,0x00,0x00,0x00} }, { 0x1E08u, 3u, {0xe1,0xb8,0x89,0x00,0x00,0x00,0x00} },
    { 0x1E0Au, 3u, {0xe1,0xb8,0x8b,0x00,0x00,0x00,0x00} }, { 0x1E0Cu, 3u, {0xe1,0xb8,0x8d,0x00,0x00,0x00,0x00} }, { 0x1E0Eu, 3u, {0xe1,0xb8,0x8f,0x00,0x00,0x00,0x00} },
    { 0x1E10u, 3u, {0xe1,0xb8,0x91,0x00,0x00,0x00,0x00} }, { 0x1E12u, 3u, {0xe1,0xb8,0x93,0x00,0x00,0x00,0x00} }, { 0x1E14u, 3u, {0xe1,0xb8,0x95,0x00,0x00,0x00,0x00} },
    { 0x1E16u, 3u, {0xe1,0xb8,0x97,0x00,0x00,0x00,0x00} }, { 0x1E18u, 3u, {0xe1,0xb8,0x99,0x00,0x00,0x00,0x00} }, { 0x1E1Au, 3u, {0xe1,0xb8,0x9b,0x00,0x00,0x00,0x00} },
    { 0x1E1Cu, 3u, {0xe1,0xb8,0x9d,0x00,0x00,0x00,0x00} }, { 0x1E1Eu, 3u, {0xe1,0xb8,0x9f,0x00,0x00,0x00,0x00} }, { 0x1E20u, 3u, {0xe1,0xb8,0xa1,0x00,0x00,0x00,0x00} },
    { 0x1E22u, 3u, {0xe1,0xb8,0xa3,0x00,0x00,0x00,0x00} }, { 0x1E24u, 3u, {0xe1,0xb8,0xa5,0x00,0x00,0x00,0x00} }, { 0x1E26u, 3u, {0xe1,0xb8,0xa7,0x00,0x00,0x00,0x00} },
    { 0x1E28u, 3u, {0xe1,0xb8,0xa9,0x00,0x00,0x00,0x00} }, { 0x1E2Au, 3u, {0xe1,0xb8,0xab,0x00,0x00,0x00,0x00} }, { 0x1E2Cu, 3u, {0xe1,0xb8,0xad,0x00,0x00,0x00,0x00} },
    { 0x1E2Eu, 3u, {0xe1,0xb8,0xaf,0x00,0x00,0x00,0x00} }, { 0x1E30u, 3u, {0xe1,0xb8,0xb1,0x00,0x00,0x00,0x00} }, { 0x1E32u, 3u, {0xe1,0xb8,0xb3,0x00,0x00,0x00,0x00} },
    { 0x1E34u, 3u, {0xe1,0xb8,0xb5,0x00,0x00,0x00,0x00} }, { 0x1E36u, 3u, {0xe1,0xb8,0xb7,0x00,0x00,0x00,0x00} }, { 0x1E38u, 3u, {0xe1,0xb8,0xb9,0x00,0x00,0x00,0x00} },
    { 0x1E3Au, 3u, {0xe1,0xb8,0xbb,0x00,0x00,0x00,0x00} }, { 0x1E3Cu, 3u, {0xe1,0xb8,0xbd,0x00,0x00,0x00,0x00} }, { 0x1E3Eu, 3u, {0xe1,0xb8,0xbf,0x00,0x00,0x00,0x00} },
    { 0x1E40u, 3u, {0xe1,0xb9,0x81,0x00,0x00,0x00,0x00} }, { 0x1E42u, 3u, {0xe1,0xb9,0x83,0x00,0x00,0x00,0x00} }, { 0x1E44u, 3u, {0xe1,0xb9,0x85,0x00,0x00,0x00,0x00} },
    { 0x1E46u, 3u, {0xe1,0xb9,0x87,0x00,0x00,0x00,0x00} }, { 0x1E48u, 3u, {0xe1,0xb9,0x89,0x00,0x00,0x00,0x00} }, { 0x1E4Au, 3u, {0xe1,0xb9,0x8b,0x00,0x00,0x00,0x00} },
    { 0x1E4Cu, 3u, {0xe1,0xb9,0x8d,0x00,0x00,0x00,0x00} }, { 0x1E4Eu, 3u, {0xe1,0xb9,0x8f,0x00,0x00,0x00,0x00} }, { 0x1E50u, 3u, {0xe1,0xb9,0x91,0x00,0x00,0x00,0x00} },
    { 0x1E52u, 3u, {0xe1,0xb9,0x93,0x00,0x00,0x00,0x00} }, { 0x1E54u, 3u, {0xe1,0xb9,0x95,0x00,0x00,0x00,0x00} }, { 0x1E56u, 3u, {0xe1,0xb9,0x97,0x00,0x00,0x00,0x00} },
    { 0x1E58u, 3u, {0xe1,0xb9,0x99,0x00,0x00,0x00,0x00} }, { 0x1E5Au, 3u, {0xe1,0xb9,0x9b,0x00,0x00,0x00,0x00} }, { 0x1E5Cu, 3u, {0xe1,0xb9,0x9d,0x00,0x00,0x00,0x00} },
    { 0x1E5Eu, 3u, {0xe1,0xb9,0x9f,0x00,0x00,0x00,0x00} }, { 0x1E60u, 3u, {0xe1,0xb9,0xa1,0x00,0x00,0x00,0x00} }, { 0x1E62u, 3u, {0xe1,0xb9,0xa3,0x00,0x00,0x00,0x00} },
    { 0x1E64u, 3u, {0xe1,0xb9,0xa5,0x00,0x00,0x00,0x00} }, { 0x1E66u, 3u, {0xe1,0xb9,0xa7,0x00,0x00,0x00,0x00} }, { 0x1E68u, 3u, {0xe1,0xb9,0xa9,0x00,0x00,0x00,0x00} },
    { 0x1E6Au, 3u, {0xe1,0xb9,0xab,0x00,0x00,0x00,0x00} }, { 0x1E6Cu, 3u, {0xe1,0xb9,0xad,0x00,0x00,0x00,0x00} }, { 0x1E6Eu, 3u, {0xe1,0xb9,0xaf,0x00,0x00,0x00,0x00} },
    { 0x1E70u, 3u, {0xe1,0xb9,0xb1,0x00,0x00,0x00,0x00} }, { 0x1E72u, 3u, {0xe1,0xb9,0xb3,0x00,0x00,0x00,0x00} }, { 0x1E74u, 3u, {0xe1,0xb9,0xb5,0x00,0x00,0x00,0x00} },
    { 0x1E76u, 3u, {0xe1,0xb9,0xb7,0x00,0x00,0x00,0x00} }, { 0x1E78u, 3u, {0xe1,0xb9,0xb9,0x00,0x00,0x00,0x00} }, { 0x1E7Au, 3u, {0xe1,0xb9,0xbb,0x00,0x00,0x00,0x00} },
    { 0x1E7Cu, 3u, {0xe1,0xb9,0xbd,0x00,0x00,0x00,0x00} }, { 0x1E7Eu, 3u, {0xe1,0xb9,0xbf,0x00,0x00,0x00,0x00} }, { 0x1E80u, 3u, {0xe1,0xba,0x81,0x00,0x00,0x00,0x00} },
    { 0x1E82u, 3u, {0xe1,0xba,0x83,0x00,0x00,0x00,0x00} }, { 0x1E84u, 3u, {0xe1,0xba,0x85,0x00,0x00,0x00,0x00} }, { 0x1E86u, 3u, {0xe1,0xba,0x87,0x00,0x00,0x00,0x00} },
    { 0x1E88u, 3u, {0xe1,0xba,0x89,0x00,0x00,0x00,0x00} }, { 0x1E8Au, 3u, {0xe1,0xba,0x8b,0x00,0x00,0x00,0x00} }, { 0x1E8Cu, 3u, {0xe1,0xba,0x8d,0x00,0x00,0x00,0x00} },
    { 0x1E8Eu, 3u, {0xe1,0xba,0x8f,0x00,0x00,0x00,0x00} }, { 0x1E90u, 3u, {0xe1,0xba,0x91,0x00,0x00,0x00,0x00} }, { 0x1E92u, 3u, {0xe1,0xba,0x93,0x00,0x00,0x00,0x00} },
    { 0x1E94u, 3u, {0xe1,0xba,0x95,0x00,0x00,0x00,0x00} }, { 0x1E9Eu, 2u, {0xc3,0x9f,0x00,0x00,0x00,0x00,0x00} }, { 0x1EA0u, 3u, {0xe1,0xba,0xa1,0x00,0x00,0x00,0x00} },
    { 0x1EA2u, 3u, {0xe1,0xba,0xa3,0x00,0x00,0x00,0x00} }, { 0x1EA4u, 3u, {0xe1,0xba,0xa5,0x00,0x00,0x00,0x00} }, { 0x1EA6u, 3u, {0xe1,0xba,0xa7,0x00,0x00,0x00,0x00} },
    { 0x1EA8u, 3u, {0xe1,0xba,0xa9,0x00,0x00,0x00,0x00} }, { 0x1EAAu, 3u, {0xe1,0xba,0xab,0x00,0x00,0x00,0x00} }, { 0x1EACu, 3u, {0xe1,0xba,0xad,0x00,0x00,0x00,0x00} },
    { 0x1EAEu, 3u, {0xe1,0xba,0xaf,0x00,0x00,0x00,0x00} }, { 0x1EB0u, 3u, {0xe1,0xba,0xb1,0x00,0x00,0x00,0x00} }, { 0x1EB2u, 3u, {0xe1,0xba,0xb3,0x00,0x00,0x00,0x00} },
    { 0x1EB4u, 3u, {0xe1,0xba,0xb5,0x00,0x00,0x00,0x00} }, { 0x1EB6u, 3u, {0xe1,0xba,0xb7,0x00,0x00,0x00,0x00} }, { 0x1EB8u, 3u, {0xe1,0xba,0xb9,0x00,0x00,0x00,0x00} },
    { 0x1EBAu, 3u, {0xe1,0xba,0xbb,0x00,0x00,0x00,0x00} }, { 0x1EBCu, 3u, {0xe1,0xba,0xbd,0x00,0x00,0x00,0x00} }, { 0x1EBEu, 3u, {0xe1,0xba,0xbf,0x00,0x00,0x00,0x00} },
    { 0x1EC0u, 3u, {0xe1,0xbb,0x81,0x00,0x00,0x00,0x00} }, { 0x1EC2u, 3u, {0xe1,0xbb,0x83,0x00,0x00,0x00,0x00} }, { 0x1EC4u, 3u, {0xe1,0xbb,0x85,0x00,0x00,0x00,0x00} },
    { 0x1EC6u, 3u, {0xe1,0xbb,0x87,0x00,0x00,0x00,0x00} }, { 0x1EC8u, 3u, {0xe1,0xbb,0x89,0x00,0x00,0x00,0x00} }, { 0x1ECAu, 3u, {0xe1,0xbb,0x8b,0x00,0x00,0x00,0x00} },
    { 0x1ECCu, 3u, {0xe1,0xbb,0x8d,0x00,0x00,0x00,0x00} }, { 0x1ECEu, 3u, {0xe1,0xbb,0x8f,0x00,0x00,0x00,0x00} }, { 0x1ED0u, 3u, {0xe1,0xbb,0x91,0x00,0x00,0x00,0x00} },
    { 0x1ED2u, 3u, {0xe1,0xbb,0x93,0x00,0x00,0x00,0x00} }, { 0x1ED4u, 3u, {0xe1,0xbb,0x95,0x00,0x00,0x00,0x00} }, { 0x1ED6u, 3u, {0xe1,0xbb,0x97,0x00,0x00,0x00,0x00} },
    { 0x1ED8u, 3u, {0xe1,0xbb,0x99,0x00,0x00,0x00,0x00} }, { 0x1EDAu, 3u, {0xe1,0xbb,0x9b,0x00,0x00,0x00,0x00} }, { 0x1EDCu, 3u, {0xe1,0xbb,0x9d,0x00,0x00,0x00,0x00} },
    { 0x1EDEu, 3u, {0xe1,0xbb,0x9f,0x00,0x00,0x00,0x00} }, { 0x1EE0u, 3u, {0xe1,0xbb,0xa1,0x00,0x00,0x00,0x00} }, { 0x1EE2u, 3u, {0xe1,0xbb,0xa3,0x00,0x00,0x00,0x00} },
    { 0x1EE4u, 3u, {0xe1,0xbb,0xa5,0x00,0x00,0x00,0x00} }, { 0x1EE6u, 3u, {0xe1,0xbb,0xa7,0x00,0x00,0x00,0x00} }, { 0x1EE8u, 3u, {0xe1,0xbb,0xa9,0x00,0x00,0x00,0x00} },
    { 0x1EEAu, 3u, {0xe1,0xbb,0xab,0x00,0x00,0x00,0x00} }, { 0x1EECu, 3u, {0xe1,0xbb,0xad,0x00,0x00,0x00,0x00} }, { 0x1EEEu, 3u, {0xe1,0xbb,0xaf,0x00,0x00,0x00,0x00} },
    { 0x1EF0u, 3u, {0xe1,0xbb,0xb1,0x00,0x00,0x00,0x00} }, { 0x1EF2u, 3u, {0xe1,0xbb,0xb3,0x00,0x00,0x00,0x00} }, { 0x1EF4u, 3u, {0xe1,0xbb,0xb5,0x00,0x00,0x00,0x00} },
    { 0x1EF6u, 3u, {0xe1,0xbb,0xb7,0x00,0x00,0x00,0x00} }, { 0x1EF8u, 3u, {0xe1,0xbb,0xb9,0x00,0x00,0x00,0x00} }, { 0x1EFAu, 3u, {0xe1,0xbb,0xbb,0x00,0x00,0x00,0x00} },
    { 0x1EFCu, 3u, {0xe1,0xbb,0xbd,0x00,0x00,0x00,0x00} }, { 0x1EFEu, 3u, {0xe1,0xbb,0xbf,0x00,0x00,0x00,0x00} }, { 0x1F08u, 3u, {0xe1,0xbc,0x80,0x00,0x00,0x00,0x00} },
    { 0x1F09u, 3u, {0xe1,0xbc,0x81,0x00,0x00,0x00,0x00} }, { 0x1F0Au, 3u, {0xe1,0xbc,0x82,0x00,0x00,0x00,0x00} }, { 0x1F0Bu, 3u, {0xe1,0xbc,0x83,0x00,0x00,0x00,0x00} },
    { 0x1F0Cu, 3u, {0xe1,0xbc,0x84,0x00,0x00,0x00,0x00} }, { 0x1F0Du, 3u, {0xe1,0xbc,0x85,0x00,0x00,0x00,0x00} }, { 0x1F0Eu, 3u, {0xe1,0xbc,0x86,0x00,0x00,0x00,0x00} },
    { 0x1F0Fu, 3u, {0xe1,0xbc,0x87,0x00,0x00,0x00,0x00} }, { 0x1F18u, 3u, {0xe1,0xbc,0x90,0x00,0x00,0x00,0x00} }, { 0x1F19u, 3u, {0xe1,0xbc,0x91,0x00,0x00,0x00,0x00} },
    { 0x1F1Au, 3u, {0xe1,0xbc,0x92,0x00,0x00,0x00,0x00} }, { 0x1F1Bu, 3u, {0xe1,0xbc,0x93,0x00,0x00,0x00,0x00} }, { 0x1F1Cu, 3u, {0xe1,0xbc,0x94,0x00,0x00,0x00,0x00} },
    { 0x1F1Du, 3u, {0xe1,0xbc,0x95,0x00,0x00,0x00,0x00} }, { 0x1F28u, 3u, {0xe1,0xbc,0xa0,0x00,0x00,0x00,0x00} }, { 0x1F29u, 3u, {0xe1,0xbc,0xa1,0x00,0x00,0x00,0x00} },
    { 0x1F2Au, 3u, {0xe1,0xbc,0xa2,0x00,0x00,0x00,0x00} }, { 0x1F2Bu, 3u, {0xe1,0xbc,0xa3,0x00,0x00,0x00,0x00} }, { 0x1F2Cu, 3u, {0xe1,0xbc,0xa4,0x00,0x00,0x00,0x00} },
    { 0x1F2Du, 3u, {0xe1,0xbc,0xa5,0x00,0x00,0x00,0x00} }, { 0x1F2Eu, 3u, {0xe1,0xbc,0xa6,0x00,0x00,0x00,0x00} }, { 0x1F2Fu, 3u, {0xe1,0xbc,0xa7,0x00,0x00,0x00,0x00} },
    { 0x1F38u, 3u, {0xe1,0xbc,0xb0,0x00,0x00,0x00,0x00} }, { 0x1F39u, 3u, {0xe1,0xbc,0xb1,0x00,0x00,0x00,0x00} }, { 0x1F3Au, 3u, {0xe1,0xbc,0xb2,0x00,0x00,0x00,0x00} },
    { 0x1F3Bu, 3u, {0xe1,0xbc,0xb3,0x00,0x00,0x00,0x00} }, { 0x1F3Cu, 3u, {0xe1,0xbc,0xb4,0x00,0x00,0x00,0x00} }, { 0x1F3Du, 3u, {0xe1,0xbc,0xb5,0x00,0x00,0x00,0x00} },
    { 0x1F3Eu, 3u, {0xe1,0xbc,0xb6,0x00,0x00,0x00,0x00} }, { 0x1F3Fu, 3u, {0xe1,0xbc,0xb7,0x00,0x00,0x00,0x00} }, { 0x1F48u, 3u, {0xe1,0xbd,0x80,0x00,0x00,0x00,0x00} },
    { 0x1F49u, 3u, {0xe1,0xbd,0x81,0x00,0x00,0x00,0x00} }, { 0x1F4Au, 3u, {0xe1,0xbd,0x82,0x00,0x00,0x00,0x00} }, { 0x1F4Bu, 3u, {0xe1,0xbd,0x83,0x00,0x00,0x00,0x00} },
    { 0x1F4Cu, 3u, {0xe1,0xbd,0x84,0x00,0x00,0x00,0x00} }, { 0x1F4Du, 3u, {0xe1,0xbd,0x85,0x00,0x00,0x00,0x00} }, { 0x1F59u, 3u, {0xe1,0xbd,0x91,0x00,0x00,0x00,0x00} },
    { 0x1F5Bu, 3u, {0xe1,0xbd,0x93,0x00,0x00,0x00,0x00} }, { 0x1F5Du, 3u, {0xe1,0xbd,0x95,0x00,0x00,0x00,0x00} }, { 0x1F5Fu, 3u, {0xe1,0xbd,0x97,0x00,0x00,0x00,0x00} },
    { 0x1F68u, 3u, {0xe1,0xbd,0xa0,0x00,0x00,0x00,0x00} }, { 0x1F69u, 3u, {0xe1,0xbd,0xa1,0x00,0x00,0x00,0x00} }, { 0x1F6Au, 3u, {0xe1,0xbd,0xa2,0x00,0x00,0x00,0x00} },
    { 0x1F6Bu, 3u, {0xe1,0xbd,0xa3,0x00,0x00,0x00,0x00} }, { 0x1F6Cu, 3u, {0xe1,0xbd,0xa4,0x00,0x00,0x00,0x00} }, { 0x1F6Du, 3u, {0xe1,0xbd,0xa5,0x00,0x00,0x00,0x00} },
    { 0x1F6Eu, 3u, {0xe1,0xbd,0xa6,0x00,0x00,0x00,0x00} }, { 0x1F6Fu, 3u, {0xe1,0xbd,0xa7,0x00,0x00,0x00,0x00} }, { 0x1F88u, 3u, {0xe1,0xbe,0x80,0x00,0x00,0x00,0x00} },
    { 0x1F89u, 3u, {0xe1,0xbe,0x81,0x00,0x00,0x00,0x00} }, { 0x1F8Au, 3u, {0xe1,0xbe,0x82,0x00,0x00,0x00,0x00} }, { 0x1F8Bu, 3u, {0xe1,0xbe,0x83,0x00,0x00,0x00,0x00} },
    { 0x1F8Cu, 3u, {0xe1,0xbe,0x84,0x00,0x00,0x00,0x00} }, { 0x1F8Du, 3u, {0xe1,0xbe,0x85,0x00,0x00,0x00,0x00} }, { 0x1F8Eu, 3u, {0xe1,0xbe,0x86,0x00,0x00,0x00,0x00} },
    { 0x1F8Fu, 3u, {0xe1,0xbe,0x87,0x00,0x00,0x00,0x00} }, { 0x1F98u, 3u, {0xe1,0xbe,0x90,0x00,0x00,0x00,0x00} }, { 0x1F99u, 3u, {0xe1,0xbe,0x91,0x00,0x00,0x00,0x00} },
    { 0x1F9Au, 3u, {0xe1,0xbe,0x92,0x00,0x00,0x00,0x00} }, { 0x1F9Bu, 3u, {0xe1,0xbe,0x93,0x00,0x00,0x00,0x00} }, { 0x1F9Cu, 3u, {0xe1,0xbe,0x94,0x00,0x00,0x00,0x00} },
    { 0x1F9Du, 3u, {0xe1,0xbe,0x95,0x00,0x00,0x00,0x00} }, { 0x1F9Eu, 3u, {0xe1,0xbe,0x96,0x00,0x00,0x00,0x00} }, { 0x1F9Fu, 3u, {0xe1,0xbe,0x97,0x00,0x00,0x00,0x00} },
    { 0x1FA8u, 3u, {0xe1,0xbe,0xa0,0x00,0x00,0x00,0x00} }, { 0x1FA9u, 3u, {0xe1,0xbe,0xa1,0x00,0x00,0x00,0x00} }, { 0x1FAAu, 3u, {0xe1,0xbe,0xa2,0x00,0x00,0x00,0x00} },
    { 0x1FABu, 3u, {0xe1,0xbe,0xa3,0x00,0x00,0x00,0x00} }, { 0x1FACu, 3u, {0xe1,0xbe,0xa4,0x00,0x00,0x00,0x00} }, { 0x1FADu, 3u, {0xe1,0xbe,0xa5,0x00,0x00,0x00,0x00} },
    { 0x1FAEu, 3u, {0xe1,0xbe,0xa6,0x00,0x00,0x00,0x00} }, { 0x1FAFu, 3u, {0xe1,0xbe,0xa7,0x00,0x00,0x00,0x00} }, { 0x1FB8u, 3u, {0xe1,0xbe,0xb0,0x00,0x00,0x00,0x00} },
    { 0x1FB9u, 3u, {0xe1,0xbe,0xb1,0x00,0x00,0x00,0x00} }, { 0x1FBAu, 3u, {0xe1,0xbd,0xb0,0x00,0x00,0x00,0x00} }, { 0x1FBBu, 3u, {0xe1,0xbd,0xb1,0x00,0x00,0x00,0x00} },
    { 0x1FBCu, 3u, {0xe1,0xbe,0xb3,0x00,0x00,0x00,0x00} }, { 0x1FC8u, 3u, {0xe1,0xbd,0xb2,0x00,0x00,0x00,0x00} }, { 0x1FC9u, 3u, {0xe1,0xbd,0xb3,0x00,0x00,0x00,0x00} },
    { 0x1FCAu, 3u, {0xe1,0xbd,0xb4,0x00,0x00,0x00,0x00} }, { 0x1FCBu, 3u, {0xe1,0xbd,0xb5,0x00,0x00,0x00,0x00} }, { 0x1FCCu, 3u, {0xe1,0xbf,0x83,0x00,0x00,0x00,0x00} },
    { 0x1FD8u, 3u, {0xe1,0xbf,0x90,0x00,0x00,0x00,0x00} }, { 0x1FD9u, 3u, {0xe1,0xbf,0x91,0x00,0x00,0x00,0x00} }, { 0x1FDAu, 3u, {0xe1,0xbd,0xb6,0x00,0x00,0x00,0x00} },
    { 0x1FDBu, 3u, {0xe1,0xbd,0xb7,0x00,0x00,0x00,0x00} }, { 0x1FE8u, 3u, {0xe1,0xbf,0xa0,0x00,0x00,0x00,0x00} }, { 0x1FE9u, 3u, {0xe1,0xbf,0xa1,0x00,0x00,0x00,0x00} },
    { 0x1FEAu, 3u, {0xe1,0xbd,0xba,0x00,0x00,0x00,0x00} }, { 0x1FEBu, 3u, {0xe1,0xbd,0xbb,0x00,0x00,0x00,0x00} }, { 0x1FECu, 3u, {0xe1,0xbf,0xa5,0x00,0x00,0x00,0x00} },
    { 0x1FF8u, 3u, {0xe1,0xbd,0xb8,0x00,0x00,0x00,0x00} }, { 0x1FF9u, 3u, {0xe1,0xbd,0xb9,0x00,0x00,0x00,0x00} }, { 0x1FFAu, 3u, {0xe1,0xbd,0xbc,0x00,0x00,0x00,0x00} },
    { 0x1FFBu, 3u, {0xe1,0xbd,0xbd,0x00,0x00,0x00,0x00} }, { 0x1FFCu, 3u, {0xe1,0xbf,0xb3,0x00,0x00,0x00,0x00} }, { 0x2126u, 2u, {0xcf,0x89,0x00,0x00,0x00,0x00,0x00} },
    { 0x212Au, 1u, {0x6b,0x00,0x00,0x00,0x00,0x00,0x00} }, { 0x212Bu, 2u, {0xc3,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0x2132u, 3u, {0xe2,0x85,0x8e,0x00,0x00,0x00,0x00} },
    { 0x2160u, 3u, {0xe2,0x85,0xb0,0x00,0x00,0x00,0x00} }, { 0x2161u, 3u, {0xe2,0x85,0xb1,0x00,0x00,0x00,0x00} }, { 0x2162u, 3u, {0xe2,0x85,0xb2,0x00,0x00,0x00,0x00} },
    { 0x2163u, 3u, {0xe2,0x85,0xb3,0x00,0x00,0x00,0x00} }, { 0x2164u, 3u, {0xe2,0x85,0xb4,0x00,0x00,0x00,0x00} }, { 0x2165u, 3u, {0xe2,0x85,0xb5,0x00,0x00,0x00,0x00} },
    { 0x2166u, 3u, {0xe2,0x85,0xb6,0x00,0x00,0x00,0x00} }, { 0x2167u, 3u, {0xe2,0x85,0xb7,0x00,0x00,0x00,0x00} }, { 0x2168u, 3u, {0xe2,0x85,0xb8,0x00,0x00,0x00,0x00} },
    { 0x2169u, 3u, {0xe2,0x85,0xb9,0x00,0x00,0x00,0x00} }, { 0x216Au, 3u, {0xe2,0x85,0xba,0x00,0x00,0x00,0x00} }, { 0x216Bu, 3u, {0xe2,0x85,0xbb,0x00,0x00,0x00,0x00} },
    { 0x216Cu, 3u, {0xe2,0x85,0xbc,0x00,0x00,0x00,0x00} }, { 0x216Du, 3u, {0xe2,0x85,0xbd,0x00,0x00,0x00,0x00} }, { 0x216Eu, 3u, {0xe2,0x85,0xbe,0x00,0x00,0x00,0x00} },
    { 0x216Fu, 3u, {0xe2,0x85,0xbf,0x00,0x00,0x00,0x00} }, { 0x2183u, 3u, {0xe2,0x86,0x84,0x00,0x00,0x00,0x00} }, { 0x24B6u, 3u, {0xe2,0x93,0x90,0x00,0x00,0x00,0x00} },
    { 0x24B7u, 3u, {0xe2,0x93,0x91,0x00,0x00,0x00,0x00} }, { 0x24B8u, 3u, {0xe2,0x93,0x92,0x00,0x00,0x00,0x00} }, { 0x24B9u, 3u, {0xe2,0x93,0x93,0x00,0x00,0x00,0x00} },
    { 0x24BAu, 3u, {0xe2,0x93,0x94,0x00,0x00,0x00,0x00} }, { 0x24BBu, 3u, {0xe2,0x93,0x95,0x00,0x00,0x00,0x00} }, { 0x24BCu, 3u, {0xe2,0x93,0x96,0x00,0x00,0x00,0x00} },
    { 0x24BDu, 3u, {0xe2,0x93,0x97,0x00,0x00,0x00,0x00} }, { 0x24BEu, 3u, {0xe2,0x93,0x98,0x00,0x00,0x00,0x00} }, { 0x24BFu, 3u, {0xe2,0x93,0x99,0x00,0x00,0x00,0x00} },
    { 0x24C0u, 3u, {0xe2,0x93,0x9a,0x00,0x00,0x00,0x00} }, { 0x24C1u, 3u, {0xe2,0x93,0x9b,0x00,0x00,0x00,0x00} }, { 0x24C2u, 3u, {0xe2,0x93,0x9c,0x00,0x00,0x00,0x00} },
    { 0x24C3u, 3u, {0xe2,0x93,0x9d,0x00,0x00,0x00,0x00} }, { 0x24C4u, 3u, {0xe2,0x93,0x9e,0x00,0x00,0x00,0x00} }, { 0x24C5u, 3u, {0xe2,0x93,0x9f,0x00,0x00,0x00,0x00} },
    { 0x24C6u, 3u, {0xe2,0x93,0xa0,0x00,0x00,0x00,0x00} }, { 0x24C7u, 3u, {0xe2,0x93,0xa1,0x00,0x00,0x00,0x00} }, { 0x24C8u, 3u, {0xe2,0x93,0xa2,0x00,0x00,0x00,0x00} },
    { 0x24C9u, 3u, {0xe2,0x93,0xa3,0x00,0x00,0x00,0x00} }, { 0x24CAu, 3u, {0xe2,0x93,0xa4,0x00,0x00,0x00,0x00} }, { 0x24CBu, 3u, {0xe2,0x93,0xa5,0x00,0x00,0x00,0x00} },
    { 0x24CCu, 3u, {0xe2,0x93,0xa6,0x00,0x00,0x00,0x00} }, { 0x24CDu, 3u, {0xe2,0x93,0xa7,0x00,0x00,0x00,0x00} }, { 0x24CEu, 3u, {0xe2,0x93,0xa8,0x00,0x00,0x00,0x00} },
    { 0x24CFu, 3u, {0xe2,0x93,0xa9,0x00,0x00,0x00,0x00} }, { 0x2C00u, 3u, {0xe2,0xb0,0xb0,0x00,0x00,0x00,0x00} }, { 0x2C01u, 3u, {0xe2,0xb0,0xb1,0x00,0x00,0x00,0x00} },
    { 0x2C02u, 3u, {0xe2,0xb0,0xb2,0x00,0x00,0x00,0x00} }, { 0x2C03u, 3u, {0xe2,0xb0,0xb3,0x00,0x00,0x00,0x00} }, { 0x2C04u, 3u, {0xe2,0xb0,0xb4,0x00,0x00,0x00,0x00} },
    { 0x2C05u, 3u, {0xe2,0xb0,0xb5,0x00,0x00,0x00,0x00} }, { 0x2C06u, 3u, {0xe2,0xb0,0xb6,0x00,0x00,0x00,0x00} }, { 0x2C07u, 3u, {0xe2,0xb0,0xb7,0x00,0x00,0x00,0x00} },
    { 0x2C08u, 3u, {0xe2,0xb0,0xb8,0x00,0x00,0x00,0x00} }, { 0x2C09u, 3u, {0xe2,0xb0,0xb9,0x00,0x00,0x00,0x00} }, { 0x2C0Au, 3u, {0xe2,0xb0,0xba,0x00,0x00,0x00,0x00} },
    { 0x2C0Bu, 3u, {0xe2,0xb0,0xbb,0x00,0x00,0x00,0x00} }, { 0x2C0Cu, 3u, {0xe2,0xb0,0xbc,0x00,0x00,0x00,0x00} }, { 0x2C0Du, 3u, {0xe2,0xb0,0xbd,0x00,0x00,0x00,0x00} },
    { 0x2C0Eu, 3u, {0xe2,0xb0,0xbe,0x00,0x00,0x00,0x00} }, { 0x2C0Fu, 3u, {0xe2,0xb0,0xbf,0x00,0x00,0x00,0x00} }, { 0x2C10u, 3u, {0xe2,0xb1,0x80,0x00,0x00,0x00,0x00} },
    { 0x2C11u, 3u, {0xe2,0xb1,0x81,0x00,0x00,0x00,0x00} }, { 0x2C12u, 3u, {0xe2,0xb1,0x82,0x00,0x00,0x00,0x00} }, { 0x2C13u, 3u, {0xe2,0xb1,0x83,0x00,0x00,0x00,0x00} },
    { 0x2C14u, 3u, {0xe2,0xb1,0x84,0x00,0x00,0x00,0x00} }, { 0x2C15u, 3u, {0xe2,0xb1,0x85,0x00,0x00,0x00,0x00} }, { 0x2C16u, 3u, {0xe2,0xb1,0x86,0x00,0x00,0x00,0x00} },
    { 0x2C17u, 3u, {0xe2,0xb1,0x87,0x00,0x00,0x00,0x00} }, { 0x2C18u, 3u, {0xe2,0xb1,0x88,0x00,0x00,0x00,0x00} }, { 0x2C19u, 3u, {0xe2,0xb1,0x89,0x00,0x00,0x00,0x00} },
    { 0x2C1Au, 3u, {0xe2,0xb1,0x8a,0x00,0x00,0x00,0x00} }, { 0x2C1Bu, 3u, {0xe2,0xb1,0x8b,0x00,0x00,0x00,0x00} }, { 0x2C1Cu, 3u, {0xe2,0xb1,0x8c,0x00,0x00,0x00,0x00} },
    { 0x2C1Du, 3u, {0xe2,0xb1,0x8d,0x00,0x00,0x00,0x00} }, { 0x2C1Eu, 3u, {0xe2,0xb1,0x8e,0x00,0x00,0x00,0x00} }, { 0x2C1Fu, 3u, {0xe2,0xb1,0x8f,0x00,0x00,0x00,0x00} },
    { 0x2C20u, 3u, {0xe2,0xb1,0x90,0x00,0x00,0x00,0x00} }, { 0x2C21u, 3u, {0xe2,0xb1,0x91,0x00,0x00,0x00,0x00} }, { 0x2C22u, 3u, {0xe2,0xb1,0x92,0x00,0x00,0x00,0x00} },
    { 0x2C23u, 3u, {0xe2,0xb1,0x93,0x00,0x00,0x00,0x00} }, { 0x2C24u, 3u, {0xe2,0xb1,0x94,0x00,0x00,0x00,0x00} }, { 0x2C25u, 3u, {0xe2,0xb1,0x95,0x00,0x00,0x00,0x00} },
    { 0x2C26u, 3u, {0xe2,0xb1,0x96,0x00,0x00,0x00,0x00} }, { 0x2C27u, 3u, {0xe2,0xb1,0x97,0x00,0x00,0x00,0x00} }, { 0x2C28u, 3u, {0xe2,0xb1,0x98,0x00,0x00,0x00,0x00} },
    { 0x2C29u, 3u, {0xe2,0xb1,0x99,0x00,0x00,0x00,0x00} }, { 0x2C2Au, 3u, {0xe2,0xb1,0x9a,0x00,0x00,0x00,0x00} }, { 0x2C2Bu, 3u, {0xe2,0xb1,0x9b,0x00,0x00,0x00,0x00} },
    { 0x2C2Cu, 3u, {0xe2,0xb1,0x9c,0x00,0x00,0x00,0x00} }, { 0x2C2Du, 3u, {0xe2,0xb1,0x9d,0x00,0x00,0x00,0x00} }, { 0x2C2Eu, 3u, {0xe2,0xb1,0x9e,0x00,0x00,0x00,0x00} },
    { 0x2C2Fu, 3u, {0xe2,0xb1,0x9f,0x00,0x00,0x00,0x00} }, { 0x2C60u, 3u, {0xe2,0xb1,0xa1,0x00,0x00,0x00,0x00} }, { 0x2C62u, 2u, {0xc9,0xab,0x00,0x00,0x00,0x00,0x00} },
    { 0x2C63u, 3u, {0xe1,0xb5,0xbd,0x00,0x00,0x00,0x00} }, { 0x2C64u, 2u, {0xc9,0xbd,0x00,0x00,0x00,0x00,0x00} }, { 0x2C67u, 3u, {0xe2,0xb1,0xa8,0x00,0x00,0x00,0x00} },
    { 0x2C69u, 3u, {0xe2,0xb1,0xaa,0x00,0x00,0x00,0x00} }, { 0x2C6Bu, 3u, {0xe2,0xb1,0xac,0x00,0x00,0x00,0x00} }, { 0x2C6Du, 2u, {0xc9,0x91,0x00,0x00,0x00,0x00,0x00} },
    { 0x2C6Eu, 2u, {0xc9,0xb1,0x00,0x00,0x00,0x00,0x00} }, { 0x2C6Fu, 2u, {0xc9,0x90,0x00,0x00,0x00,0x00,0x00} }, { 0x2C70u, 2u, {0xc9,0x92,0x00,0x00,0x00,0x00,0x00} },
    { 0x2C72u, 3u, {0xe2,0xb1,0xb3,0x00,0x00,0x00,0x00} }, { 0x2C75u, 3u, {0xe2,0xb1,0xb6,0x00,0x00,0x00,0x00} }, { 0x2C7Eu, 2u, {0xc8,0xbf,0x00,0x00,0x00,0x00,0x00} },
    { 0x2C7Fu, 2u, {0xc9,0x80,0x00,0x00,0x00,0x00,0x00} }, { 0x2C80u, 3u, {0xe2,0xb2,0x81,0x00,0x00,0x00,0x00} }, { 0x2C82u, 3u, {0xe2,0xb2,0x83,0x00,0x00,0x00,0x00} },
    { 0x2C84u, 3u, {0xe2,0xb2,0x85,0x00,0x00,0x00,0x00} }, { 0x2C86u, 3u, {0xe2,0xb2,0x87,0x00,0x00,0x00,0x00} }, { 0x2C88u, 3u, {0xe2,0xb2,0x89,0x00,0x00,0x00,0x00} },
    { 0x2C8Au, 3u, {0xe2,0xb2,0x8b,0x00,0x00,0x00,0x00} }, { 0x2C8Cu, 3u, {0xe2,0xb2,0x8d,0x00,0x00,0x00,0x00} }, { 0x2C8Eu, 3u, {0xe2,0xb2,0x8f,0x00,0x00,0x00,0x00} },
    { 0x2C90u, 3u, {0xe2,0xb2,0x91,0x00,0x00,0x00,0x00} }, { 0x2C92u, 3u, {0xe2,0xb2,0x93,0x00,0x00,0x00,0x00} }, { 0x2C94u, 3u, {0xe2,0xb2,0x95,0x00,0x00,0x00,0x00} },
    { 0x2C96u, 3u, {0xe2,0xb2,0x97,0x00,0x00,0x00,0x00} }, { 0x2C98u, 3u, {0xe2,0xb2,0x99,0x00,0x00,0x00,0x00} }, { 0x2C9Au, 3u, {0xe2,0xb2,0x9b,0x00,0x00,0x00,0x00} },
    { 0x2C9Cu, 3u, {0xe2,0xb2,0x9d,0x00,0x00,0x00,0x00} }, { 0x2C9Eu, 3u, {0xe2,0xb2,0x9f,0x00,0x00,0x00,0x00} }, { 0x2CA0u, 3u, {0xe2,0xb2,0xa1,0x00,0x00,0x00,0x00} },
    { 0x2CA2u, 3u, {0xe2,0xb2,0xa3,0x00,0x00,0x00,0x00} }, { 0x2CA4u, 3u, {0xe2,0xb2,0xa5,0x00,0x00,0x00,0x00} }, { 0x2CA6u, 3u, {0xe2,0xb2,0xa7,0x00,0x00,0x00,0x00} },
    { 0x2CA8u, 3u, {0xe2,0xb2,0xa9,0x00,0x00,0x00,0x00} }, { 0x2CAAu, 3u, {0xe2,0xb2,0xab,0x00,0x00,0x00,0x00} }, { 0x2CACu, 3u, {0xe2,0xb2,0xad,0x00,0x00,0x00,0x00} },
    { 0x2CAEu, 3u, {0xe2,0xb2,0xaf,0x00,0x00,0x00,0x00} }, { 0x2CB0u, 3u, {0xe2,0xb2,0xb1,0x00,0x00,0x00,0x00} }, { 0x2CB2u, 3u, {0xe2,0xb2,0xb3,0x00,0x00,0x00,0x00} },
    { 0x2CB4u, 3u, {0xe2,0xb2,0xb5,0x00,0x00,0x00,0x00} }, { 0x2CB6u, 3u, {0xe2,0xb2,0xb7,0x00,0x00,0x00,0x00} }, { 0x2CB8u, 3u, {0xe2,0xb2,0xb9,0x00,0x00,0x00,0x00} },
    { 0x2CBAu, 3u, {0xe2,0xb2,0xbb,0x00,0x00,0x00,0x00} }, { 0x2CBCu, 3u, {0xe2,0xb2,0xbd,0x00,0x00,0x00,0x00} }, { 0x2CBEu, 3u, {0xe2,0xb2,0xbf,0x00,0x00,0x00,0x00} },
    { 0x2CC0u, 3u, {0xe2,0xb3,0x81,0x00,0x00,0x00,0x00} }, { 0x2CC2u, 3u, {0xe2,0xb3,0x83,0x00,0x00,0x00,0x00} }, { 0x2CC4u, 3u, {0xe2,0xb3,0x85,0x00,0x00,0x00,0x00} },
    { 0x2CC6u, 3u, {0xe2,0xb3,0x87,0x00,0x00,0x00,0x00} }, { 0x2CC8u, 3u, {0xe2,0xb3,0x89,0x00,0x00,0x00,0x00} }, { 0x2CCAu, 3u, {0xe2,0xb3,0x8b,0x00,0x00,0x00,0x00} },
    { 0x2CCCu, 3u, {0xe2,0xb3,0x8d,0x00,0x00,0x00,0x00} }, { 0x2CCEu, 3u, {0xe2,0xb3,0x8f,0x00,0x00,0x00,0x00} }, { 0x2CD0u, 3u, {0xe2,0xb3,0x91,0x00,0x00,0x00,0x00} },
    { 0x2CD2u, 3u, {0xe2,0xb3,0x93,0x00,0x00,0x00,0x00} }, { 0x2CD4u, 3u, {0xe2,0xb3,0x95,0x00,0x00,0x00,0x00} }, { 0x2CD6u, 3u, {0xe2,0xb3,0x97,0x00,0x00,0x00,0x00} },
    { 0x2CD8u, 3u, {0xe2,0xb3,0x99,0x00,0x00,0x00,0x00} }, { 0x2CDAu, 3u, {0xe2,0xb3,0x9b,0x00,0x00,0x00,0x00} }, { 0x2CDCu, 3u, {0xe2,0xb3,0x9d,0x00,0x00,0x00,0x00} },
    { 0x2CDEu, 3u, {0xe2,0xb3,0x9f,0x00,0x00,0x00,0x00} }, { 0x2CE0u, 3u, {0xe2,0xb3,0xa1,0x00,0x00,0x00,0x00} }, { 0x2CE2u, 3u, {0xe2,0xb3,0xa3,0x00,0x00,0x00,0x00} },
    { 0x2CEBu, 3u, {0xe2,0xb3,0xac,0x00,0x00,0x00,0x00} }, { 0x2CEDu, 3u, {0xe2,0xb3,0xae,0x00,0x00,0x00,0x00} }, { 0x2CF2u, 3u, {0xe2,0xb3,0xb3,0x00,0x00,0x00,0x00} },
    { 0xA640u, 3u, {0xea,0x99,0x81,0x00,0x00,0x00,0x00} }, { 0xA642u, 3u, {0xea,0x99,0x83,0x00,0x00,0x00,0x00} }, { 0xA644u, 3u, {0xea,0x99,0x85,0x00,0x00,0x00,0x00} },
    { 0xA646u, 3u, {0xea,0x99,0x87,0x00,0x00,0x00,0x00} }, { 0xA648u, 3u, {0xea,0x99,0x89,0x00,0x00,0x00,0x00} }, { 0xA64Au, 3u, {0xea,0x99,0x8b,0x00,0x00,0x00,0x00} },
    { 0xA64Cu, 3u, {0xea,0x99,0x8d,0x00,0x00,0x00,0x00} }, { 0xA64Eu, 3u, {0xea,0x99,0x8f,0x00,0x00,0x00,0x00} }, { 0xA650u, 3u, {0xea,0x99,0x91,0x00,0x00,0x00,0x00} },
    { 0xA652u, 3u, {0xea,0x99,0x93,0x00,0x00,0x00,0x00} }, { 0xA654u, 3u, {0xea,0x99,0x95,0x00,0x00,0x00,0x00} }, { 0xA656u, 3u, {0xea,0x99,0x97,0x00,0x00,0x00,0x00} },
    { 0xA658u, 3u, {0xea,0x99,0x99,0x00,0x00,0x00,0x00} }, { 0xA65Au, 3u, {0xea,0x99,0x9b,0x00,0x00,0x00,0x00} }, { 0xA65Cu, 3u, {0xea,0x99,0x9d,0x00,0x00,0x00,0x00} },
    { 0xA65Eu, 3u, {0xea,0x99,0x9f,0x00,0x00,0x00,0x00} }, { 0xA660u, 3u, {0xea,0x99,0xa1,0x00,0x00,0x00,0x00} }, { 0xA662u, 3u, {0xea,0x99,0xa3,0x00,0x00,0x00,0x00} },
    { 0xA664u, 3u, {0xea,0x99,0xa5,0x00,0x00,0x00,0x00} }, { 0xA666u, 3u, {0xea,0x99,0xa7,0x00,0x00,0x00,0x00} }, { 0xA668u, 3u, {0xea,0x99,0xa9,0x00,0x00,0x00,0x00} },
    { 0xA66Au, 3u, {0xea,0x99,0xab,0x00,0x00,0x00,0x00} }, { 0xA66Cu, 3u, {0xea,0x99,0xad,0x00,0x00,0x00,0x00} }, { 0xA680u, 3u, {0xea,0x9a,0x81,0x00,0x00,0x00,0x00} },
    { 0xA682u, 3u, {0xea,0x9a,0x83,0x00,0x00,0x00,0x00} }, { 0xA684u, 3u, {0xea,0x9a,0x85,0x00,0x00,0x00,0x00} }, { 0xA686u, 3u, {0xea,0x9a,0x87,0x00,0x00,0x00,0x00} },
    { 0xA688u, 3u, {0xea,0x9a,0x89,0x00,0x00,0x00,0x00} }, { 0xA68Au, 3u, {0xea,0x9a,0x8b,0x00,0x00,0x00,0x00} }, { 0xA68Cu, 3u, {0xea,0x9a,0x8d,0x00,0x00,0x00,0x00} },
    { 0xA68Eu, 3u, {0xea,0x9a,0x8f,0x00,0x00,0x00,0x00} }, { 0xA690u, 3u, {0xea,0x9a,0x91,0x00,0x00,0x00,0x00} }, { 0xA692u, 3u, {0xea,0x9a,0x93,0x00,0x00,0x00,0x00} },
    { 0xA694u, 3u, {0xea,0x9a,0x95,0x00,0x00,0x00,0x00} }, { 0xA696u, 3u, {0xea,0x9a,0x97,0x00,0x00,0x00,0x00} }, { 0xA698u, 3u, {0xea,0x9a,0x99,0x00,0x00,0x00,0x00} },
    { 0xA69Au, 3u, {0xea,0x9a,0x9b,0x00,0x00,0x00,0x00} }, { 0xA722u, 3u, {0xea,0x9c,0xa3,0x00,0x00,0x00,0x00} }, { 0xA724u, 3u, {0xea,0x9c,0xa5,0x00,0x00,0x00,0x00} },
    { 0xA726u, 3u, {0xea,0x9c,0xa7,0x00,0x00,0x00,0x00} }, { 0xA728u, 3u, {0xea,0x9c,0xa9,0x00,0x00,0x00,0x00} }, { 0xA72Au, 3u, {0xea,0x9c,0xab,0x00,0x00,0x00,0x00} },
    { 0xA72Cu, 3u, {0xea,0x9c,0xad,0x00,0x00,0x00,0x00} }, { 0xA72Eu, 3u, {0xea,0x9c,0xaf,0x00,0x00,0x00,0x00} }, { 0xA732u, 3u, {0xea,0x9c,0xb3,0x00,0x00,0x00,0x00} },
    { 0xA734u, 3u, {0xea,0x9c,0xb5,0x00,0x00,0x00,0x00} }, { 0xA736u, 3u, {0xea,0x9c,0xb7,0x00,0x00,0x00,0x00} }, { 0xA738u, 3u, {0xea,0x9c,0xb9,0x00,0x00,0x00,0x00} },
    { 0xA73Au, 3u, {0xea,0x9c,0xbb,0x00,0x00,0x00,0x00} }, { 0xA73Cu, 3u, {0xea,0x9c,0xbd,0x00,0x00,0x00,0x00} }, { 0xA73Eu, 3u, {0xea,0x9c,0xbf,0x00,0x00,0x00,0x00} },
    { 0xA740u, 3u, {0xea,0x9d,0x81,0x00,0x00,0x00,0x00} }, { 0xA742u, 3u, {0xea,0x9d,0x83,0x00,0x00,0x00,0x00} }, { 0xA744u, 3u, {0xea,0x9d,0x85,0x00,0x00,0x00,0x00} },
    { 0xA746u, 3u, {0xea,0x9d,0x87,0x00,0x00,0x00,0x00} }, { 0xA748u, 3u, {0xea,0x9d,0x89,0x00,0x00,0x00,0x00} }, { 0xA74Au, 3u, {0xea,0x9d,0x8b,0x00,0x00,0x00,0x00} },
    { 0xA74Cu, 3u, {0xea,0x9d,0x8d,0x00,0x00,0x00,0x00} }, { 0xA74Eu, 3u, {0xea,0x9d,0x8f,0x00,0x00,0x00,0x00} }, { 0xA750u, 3u, {0xea,0x9d,0x91,0x00,0x00,0x00,0x00} },
    { 0xA752u, 3u, {0xea,0x9d,0x93,0x00,0x00,0x00,0x00} }, { 0xA754u, 3u, {0xea,0x9d,0x95,0x00,0x00,0x00,0x00} }, { 0xA756u, 3u, {0xea,0x9d,0x97,0x00,0x00,0x00,0x00} },
    { 0xA758u, 3u, {0xea,0x9d,0x99,0x00,0x00,0x00,0x00} }, { 0xA75Au, 3u, {0xea,0x9d,0x9b,0x00,0x00,0x00,0x00} }, { 0xA75Cu, 3u, {0xea,0x9d,0x9d,0x00,0x00,0x00,0x00} },
    { 0xA75Eu, 3u, {0xea,0x9d,0x9f,0x00,0x00,0x00,0x00} }, { 0xA760u, 3u, {0xea,0x9d,0xa1,0x00,0x00,0x00,0x00} }, { 0xA762u, 3u, {0xea,0x9d,0xa3,0x00,0x00,0x00,0x00} },
    { 0xA764u, 3u, {0xea,0x9d,0xa5,0x00,0x00,0x00,0x00} }, { 0xA766u, 3u, {0xea,0x9d,0xa7,0x00,0x00,0x00,0x00} }, { 0xA768u, 3u, {0xea,0x9d,0xa9,0x00,0x00,0x00,0x00} },
    { 0xA76Au, 3u, {0xea,0x9d,0xab,0x00,0x00,0x00,0x00} }, { 0xA76Cu, 3u, {0xea,0x9d,0xad,0x00,0x00,0x00,0x00} }, { 0xA76Eu, 3u, {0xea,0x9d,0xaf,0x00,0x00,0x00,0x00} },
    { 0xA779u, 3u, {0xea,0x9d,0xba,0x00,0x00,0x00,0x00} }, { 0xA77Bu, 3u, {0xea,0x9d,0xbc,0x00,0x00,0x00,0x00} }, { 0xA77Du, 3u, {0xe1,0xb5,0xb9,0x00,0x00,0x00,0x00} },
    { 0xA77Eu, 3u, {0xea,0x9d,0xbf,0x00,0x00,0x00,0x00} }, { 0xA780u, 3u, {0xea,0x9e,0x81,0x00,0x00,0x00,0x00} }, { 0xA782u, 3u, {0xea,0x9e,0x83,0x00,0x00,0x00,0x00} },
    { 0xA784u, 3u, {0xea,0x9e,0x85,0x00,0x00,0x00,0x00} }, { 0xA786u, 3u, {0xea,0x9e,0x87,0x00,0x00,0x00,0x00} }, { 0xA78Bu, 3u, {0xea,0x9e,0x8c,0x00,0x00,0x00,0x00} },
    { 0xA78Du, 2u, {0xc9,0xa5,0x00,0x00,0x00,0x00,0x00} }, { 0xA790u, 3u, {0xea,0x9e,0x91,0x00,0x00,0x00,0x00} }, { 0xA792u, 3u, {0xea,0x9e,0x93,0x00,0x00,0x00,0x00} },
    { 0xA796u, 3u, {0xea,0x9e,0x97,0x00,0x00,0x00,0x00} }, { 0xA798u, 3u, {0xea,0x9e,0x99,0x00,0x00,0x00,0x00} }, { 0xA79Au, 3u, {0xea,0x9e,0x9b,0x00,0x00,0x00,0x00} },
    { 0xA79Cu, 3u, {0xea,0x9e,0x9d,0x00,0x00,0x00,0x00} }, { 0xA79Eu, 3u, {0xea,0x9e,0x9f,0x00,0x00,0x00,0x00} }, { 0xA7A0u, 3u, {0xea,0x9e,0xa1,0x00,0x00,0x00,0x00} },
    { 0xA7A2u, 3u, {0xea,0x9e,0xa3,0x00,0x00,0x00,0x00} }, { 0xA7A4u, 3u, {0xea,0x9e,0xa5,0x00,0x00,0x00,0x00} }, { 0xA7A6u, 3u, {0xea,0x9e,0xa7,0x00,0x00,0x00,0x00} },
    { 0xA7A8u, 3u, {0xea,0x9e,0xa9,0x00,0x00,0x00,0x00} }, { 0xA7AAu, 2u, {0xc9,0xa6,0x00,0x00,0x00,0x00,0x00} }, { 0xA7ABu, 2u, {0xc9,0x9c,0x00,0x00,0x00,0x00,0x00} },
    { 0xA7ACu, 2u, {0xc9,0xa1,0x00,0x00,0x00,0x00,0x00} }, { 0xA7ADu, 2u, {0xc9,0xac,0x00,0x00,0x00,0x00,0x00} }, { 0xA7AEu, 2u, {0xc9,0xaa,0x00,0x00,0x00,0x00,0x00} },
    { 0xA7B0u, 2u, {0xca,0x9e,0x00,0x00,0x00,0x00,0x00} }, { 0xA7B1u, 2u, {0xca,0x87,0x00,0x00,0x00,0x00,0x00} }, { 0xA7B2u, 2u, {0xca,0x9d,0x00,0x00,0x00,0x00,0x00} },
    { 0xA7B3u, 3u, {0xea,0xad,0x93,0x00,0x00,0x00,0x00} }, { 0xA7B4u, 3u, {0xea,0x9e,0xb5,0x00,0x00,0x00,0x00} }, { 0xA7B6u, 3u, {0xea,0x9e,0xb7,0x00,0x00,0x00,0x00} },
    { 0xA7B8u, 3u, {0xea,0x9e,0xb9,0x00,0x00,0x00,0x00} }, { 0xA7BAu, 3u, {0xea,0x9e,0xbb,0x00,0x00,0x00,0x00} }, { 0xA7BCu, 3u, {0xea,0x9e,0xbd,0x00,0x00,0x00,0x00} },
    { 0xA7BEu, 3u, {0xea,0x9e,0xbf,0x00,0x00,0x00,0x00} }, { 0xA7C0u, 3u, {0xea,0x9f,0x81,0x00,0x00,0x00,0x00} }, { 0xA7C2u, 3u, {0xea,0x9f,0x83,0x00,0x00,0x00,0x00} },
    { 0xA7C4u, 3u, {0xea,0x9e,0x94,0x00,0x00,0x00,0x00} }, { 0xA7C5u, 2u, {0xca,0x82,0x00,0x00,0x00,0x00,0x00} }, { 0xA7C6u, 3u, {0xe1,0xb6,0x8e,0x00,0x00,0x00,0x00} },
    { 0xA7C7u, 3u, {0xea,0x9f,0x88,0x00,0x00,0x00,0x00} }, { 0xA7C9u, 3u, {0xea,0x9f,0x8a,0x00,0x00,0x00,0x00} }, { 0xA7CBu, 2u, {0xc9,0xa4,0x00,0x00,0x00,0x00,0x00} },
    { 0xA7CCu, 3u, {0xea,0x9f,0x8d,0x00,0x00,0x00,0x00} }, { 0xA7D0u, 3u, {0xea,0x9f,0x91,0x00,0x00,0x00,0x00} }, { 0xA7D6u, 3u, {0xea,0x9f,0x97,0x00,0x00,0x00,0x00} },
    { 0xA7D8u, 3u, {0xea,0x9f,0x99,0x00,0x00,0x00,0x00} }, { 0xA7DAu, 3u, {0xea,0x9f,0x9b,0x00,0x00,0x00,0x00} }, { 0xA7DCu, 2u, {0xc6,0x9b,0x00,0x00,0x00,0x00,0x00} },
    { 0xA7F5u, 3u, {0xea,0x9f,0xb6,0x00,0x00,0x00,0x00} }, { 0xFF21u, 3u, {0xef,0xbd,0x81,0x00,0x00,0x00,0x00} }, { 0xFF22u, 3u, {0xef,0xbd,0x82,0x00,0x00,0x00,0x00} },
    { 0xFF23u, 3u, {0xef,0xbd,0x83,0x00,0x00,0x00,0x00} }, { 0xFF24u, 3u, {0xef,0xbd,0x84,0x00,0x00,0x00,0x00} }, { 0xFF25u, 3u, {0xef,0xbd,0x85,0x00,0x00,0x00,0x00} },
    { 0xFF26u, 3u, {0xef,0xbd,0x86,0x00,0x00,0x00,0x00} }, { 0xFF27u, 3u, {0xef,0xbd,0x87,0x00,0x00,0x00,0x00} }, { 0xFF28u, 3u, {0xef,0xbd,0x88,0x00,0x00,0x00,0x00} },
    { 0xFF29u, 3u, {0xef,0xbd,0x89,0x00,0x00,0x00,0x00} }, { 0xFF2Au, 3u, {0xef,0xbd,0x8a,0x00,0x00,0x00,0x00} }, { 0xFF2Bu, 3u, {0xef,0xbd,0x8b,0x00,0x00,0x00,0x00} },
    { 0xFF2Cu, 3u, {0xef,0xbd,0x8c,0x00,0x00,0x00,0x00} }, { 0xFF2Du, 3u, {0xef,0xbd,0x8d,0x00,0x00,0x00,0x00} }, { 0xFF2Eu, 3u, {0xef,0xbd,0x8e,0x00,0x00,0x00,0x00} },
    { 0xFF2Fu, 3u, {0xef,0xbd,0x8f,0x00,0x00,0x00,0x00} }, { 0xFF30u, 3u, {0xef,0xbd,0x90,0x00,0x00,0x00,0x00} }, { 0xFF31u, 3u, {0xef,0xbd,0x91,0x00,0x00,0x00,0x00} },
    { 0xFF32u, 3u, {0xef,0xbd,0x92,0x00,0x00,0x00,0x00} }, { 0xFF33u, 3u, {0xef,0xbd,0x93,0x00,0x00,0x00,0x00} }, { 0xFF34u, 3u, {0xef,0xbd,0x94,0x00,0x00,0x00,0x00} },
    { 0xFF35u, 3u, {0xef,0xbd,0x95,0x00,0x00,0x00,0x00} }, { 0xFF36u, 3u, {0xef,0xbd,0x96,0x00,0x00,0x00,0x00} }, { 0xFF37u, 3u, {0xef,0xbd,0x97,0x00,0x00,0x00,0x00} },
    { 0xFF38u, 3u, {0xef,0xbd,0x98,0x00,0x00,0x00,0x00} }, { 0xFF39u, 3u, {0xef,0xbd,0x99,0x00,0x00,0x00,0x00} }, { 0xFF3Au, 3u, {0xef,0xbd,0x9a,0x00,0x00,0x00,0x00} },
    { 0x10400u, 4u, {0xf0,0x90,0x90,0xa8,0x00,0x00,0x00} }, { 0x10401u, 4u, {0xf0,0x90,0x90,0xa9,0x00,0x00,0x00} }, { 0x10402u, 4u, {0xf0,0x90,0x90,0xaa,0x00,0x00,0x00} },
    { 0x10403u, 4u, {0xf0,0x90,0x90,0xab,0x00,0x00,0x00} }, { 0x10404u, 4u, {0xf0,0x90,0x90,0xac,0x00,0x00,0x00} }, { 0x10405u, 4u, {0xf0,0x90,0x90,0xad,0x00,0x00,0x00} },
    { 0x10406u, 4u, {0xf0,0x90,0x90,0xae,0x00,0x00,0x00} }, { 0x10407u, 4u, {0xf0,0x90,0x90,0xaf,0x00,0x00,0x00} }, { 0x10408u, 4u, {0xf0,0x90,0x90,0xb0,0x00,0x00,0x00} },
    { 0x10409u, 4u, {0xf0,0x90,0x90,0xb1,0x00,0x00,0x00} }, { 0x1040Au, 4u, {0xf0,0x90,0x90,0xb2,0x00,0x00,0x00} }, { 0x1040Bu, 4u, {0xf0,0x90,0x90,0xb3,0x00,0x00,0x00} },
    { 0x1040Cu, 4u, {0xf0,0x90,0x90,0xb4,0x00,0x00,0x00} }, { 0x1040Du, 4u, {0xf0,0x90,0x90,0xb5,0x00,0x00,0x00} }, { 0x1040Eu, 4u, {0xf0,0x90,0x90,0xb6,0x00,0x00,0x00} },
    { 0x1040Fu, 4u, {0xf0,0x90,0x90,0xb7,0x00,0x00,0x00} }, { 0x10410u, 4u, {0xf0,0x90,0x90,0xb8,0x00,0x00,0x00} }, { 0x10411u, 4u, {0xf0,0x90,0x90,0xb9,0x00,0x00,0x00} },
    { 0x10412u, 4u, {0xf0,0x90,0x90,0xba,0x00,0x00,0x00} }, { 0x10413u, 4u, {0xf0,0x90,0x90,0xbb,0x00,0x00,0x00} }, { 0x10414u, 4u, {0xf0,0x90,0x90,0xbc,0x00,0x00,0x00} },
    { 0x10415u, 4u, {0xf0,0x90,0x90,0xbd,0x00,0x00,0x00} }, { 0x10416u, 4u, {0xf0,0x90,0x90,0xbe,0x00,0x00,0x00} }, { 0x10417u, 4u, {0xf0,0x90,0x90,0xbf,0x00,0x00,0x00} },
    { 0x10418u, 4u, {0xf0,0x90,0x91,0x80,0x00,0x00,0x00} }, { 0x10419u, 4u, {0xf0,0x90,0x91,0x81,0x00,0x00,0x00} }, { 0x1041Au, 4u, {0xf0,0x90,0x91,0x82,0x00,0x00,0x00} },
    { 0x1041Bu, 4u, {0xf0,0x90,0x91,0x83,0x00,0x00,0x00} }, { 0x1041Cu, 4u, {0xf0,0x90,0x91,0x84,0x00,0x00,0x00} }, { 0x1041Du, 4u, {0xf0,0x90,0x91,0x85,0x00,0x00,0x00} },
    { 0x1041Eu, 4u, {0xf0,0x90,0x91,0x86,0x00,0x00,0x00} }, { 0x1041Fu, 4u, {0xf0,0x90,0x91,0x87,0x00,0x00,0x00} }, { 0x10420u, 4u, {0xf0,0x90,0x91,0x88,0x00,0x00,0x00} },
    { 0x10421u, 4u, {0xf0,0x90,0x91,0x89,0x00,0x00,0x00} }, { 0x10422u, 4u, {0xf0,0x90,0x91,0x8a,0x00,0x00,0x00} }, { 0x10423u, 4u, {0xf0,0x90,0x91,0x8b,0x00,0x00,0x00} },
    { 0x10424u, 4u, {0xf0,0x90,0x91,0x8c,0x00,0x00,0x00} }, { 0x10425u, 4u, {0xf0,0x90,0x91,0x8d,0x00,0x00,0x00} }, { 0x10426u, 4u, {0xf0,0x90,0x91,0x8e,0x00,0x00,0x00} },
    { 0x10427u, 4u, {0xf0,0x90,0x91,0x8f,0x00,0x00,0x00} }, { 0x104B0u, 4u, {0xf0,0x90,0x93,0x98,0x00,0x00,0x00} }, { 0x104B1u, 4u, {0xf0,0x90,0x93,0x99,0x00,0x00,0x00} },
    { 0x104B2u, 4u, {0xf0,0x90,0x93,0x9a,0x00,0x00,0x00} }, { 0x104B3u, 4u, {0xf0,0x90,0x93,0x9b,0x00,0x00,0x00} }, { 0x104B4u, 4u, {0xf0,0x90,0x93,0x9c,0x00,0x00,0x00} },
    { 0x104B5u, 4u, {0xf0,0x90,0x93,0x9d,0x00,0x00,0x00} }, { 0x104B6u, 4u, {0xf0,0x90,0x93,0x9e,0x00,0x00,0x00} }, { 0x104B7u, 4u, {0xf0,0x90,0x93,0x9f,0x00,0x00,0x00} },
    { 0x104B8u, 4u, {0xf0,0x90,0x93,0xa0,0x00,0x00,0x00} }, { 0x104B9u, 4u, {0xf0,0x90,0x93,0xa1,0x00,0x00,0x00} }, { 0x104BAu, 4u, {0xf0,0x90,0x93,0xa2,0x00,0x00,0x00} },
    { 0x104BBu, 4u, {0xf0,0x90,0x93,0xa3,0x00,0x00,0x00} }, { 0x104BCu, 4u, {0xf0,0x90,0x93,0xa4,0x00,0x00,0x00} }, { 0x104BDu, 4u, {0xf0,0x90,0x93,0xa5,0x00,0x00,0x00} },
    { 0x104BEu, 4u, {0xf0,0x90,0x93,0xa6,0x00,0x00,0x00} }, { 0x104BFu, 4u, {0xf0,0x90,0x93,0xa7,0x00,0x00,0x00} }, { 0x104C0u, 4u, {0xf0,0x90,0x93,0xa8,0x00,0x00,0x00} },
    { 0x104C1u, 4u, {0xf0,0x90,0x93,0xa9,0x00,0x00,0x00} }, { 0x104C2u, 4u, {0xf0,0x90,0x93,0xaa,0x00,0x00,0x00} }, { 0x104C3u, 4u, {0xf0,0x90,0x93,0xab,0x00,0x00,0x00} },
    { 0x104C4u, 4u, {0xf0,0x90,0x93,0xac,0x00,0x00,0x00} }, { 0x104C5u, 4u, {0xf0,0x90,0x93,0xad,0x00,0x00,0x00} }, { 0x104C6u, 4u, {0xf0,0x90,0x93,0xae,0x00,0x00,0x00} },
    { 0x104C7u, 4u, {0xf0,0x90,0x93,0xaf,0x00,0x00,0x00} }, { 0x104C8u, 4u, {0xf0,0x90,0x93,0xb0,0x00,0x00,0x00} }, { 0x104C9u, 4u, {0xf0,0x90,0x93,0xb1,0x00,0x00,0x00} },
    { 0x104CAu, 4u, {0xf0,0x90,0x93,0xb2,0x00,0x00,0x00} }, { 0x104CBu, 4u, {0xf0,0x90,0x93,0xb3,0x00,0x00,0x00} }, { 0x104CCu, 4u, {0xf0,0x90,0x93,0xb4,0x00,0x00,0x00} },
    { 0x104CDu, 4u, {0xf0,0x90,0x93,0xb5,0x00,0x00,0x00} }, { 0x104CEu, 4u, {0xf0,0x90,0x93,0xb6,0x00,0x00,0x00} }, { 0x104CFu, 4u, {0xf0,0x90,0x93,0xb7,0x00,0x00,0x00} },
    { 0x104D0u, 4u, {0xf0,0x90,0x93,0xb8,0x00,0x00,0x00} }, { 0x104D1u, 4u, {0xf0,0x90,0x93,0xb9,0x00,0x00,0x00} }, { 0x104D2u, 4u, {0xf0,0x90,0x93,0xba,0x00,0x00,0x00} },
    { 0x104D3u, 4u, {0xf0,0x90,0x93,0xbb,0x00,0x00,0x00} }, { 0x10570u, 4u, {0xf0,0x90,0x96,0x97,0x00,0x00,0x00} }, { 0x10571u, 4u, {0xf0,0x90,0x96,0x98,0x00,0x00,0x00} },
    { 0x10572u, 4u, {0xf0,0x90,0x96,0x99,0x00,0x00,0x00} }, { 0x10573u, 4u, {0xf0,0x90,0x96,0x9a,0x00,0x00,0x00} }, { 0x10574u, 4u, {0xf0,0x90,0x96,0x9b,0x00,0x00,0x00} },
    { 0x10575u, 4u, {0xf0,0x90,0x96,0x9c,0x00,0x00,0x00} }, { 0x10576u, 4u, {0xf0,0x90,0x96,0x9d,0x00,0x00,0x00} }, { 0x10577u, 4u, {0xf0,0x90,0x96,0x9e,0x00,0x00,0x00} },
    { 0x10578u, 4u, {0xf0,0x90,0x96,0x9f,0x00,0x00,0x00} }, { 0x10579u, 4u, {0xf0,0x90,0x96,0xa0,0x00,0x00,0x00} }, { 0x1057Au, 4u, {0xf0,0x90,0x96,0xa1,0x00,0x00,0x00} },
    { 0x1057Cu, 4u, {0xf0,0x90,0x96,0xa3,0x00,0x00,0x00} }, { 0x1057Du, 4u, {0xf0,0x90,0x96,0xa4,0x00,0x00,0x00} }, { 0x1057Eu, 4u, {0xf0,0x90,0x96,0xa5,0x00,0x00,0x00} },
    { 0x1057Fu, 4u, {0xf0,0x90,0x96,0xa6,0x00,0x00,0x00} }, { 0x10580u, 4u, {0xf0,0x90,0x96,0xa7,0x00,0x00,0x00} }, { 0x10581u, 4u, {0xf0,0x90,0x96,0xa8,0x00,0x00,0x00} },
    { 0x10582u, 4u, {0xf0,0x90,0x96,0xa9,0x00,0x00,0x00} }, { 0x10583u, 4u, {0xf0,0x90,0x96,0xaa,0x00,0x00,0x00} }, { 0x10584u, 4u, {0xf0,0x90,0x96,0xab,0x00,0x00,0x00} },
    { 0x10585u, 4u, {0xf0,0x90,0x96,0xac,0x00,0x00,0x00} }, { 0x10586u, 4u, {0xf0,0x90,0x96,0xad,0x00,0x00,0x00} }, { 0x10587u, 4u, {0xf0,0x90,0x96,0xae,0x00,0x00,0x00} },
    { 0x10588u, 4u, {0xf0,0x90,0x96,0xaf,0x00,0x00,0x00} }, { 0x10589u, 4u, {0xf0,0x90,0x96,0xb0,0x00,0x00,0x00} }, { 0x1058Au, 4u, {0xf0,0x90,0x96,0xb1,0x00,0x00,0x00} },
    { 0x1058Cu, 4u, {0xf0,0x90,0x96,0xb3,0x00,0x00,0x00} }, { 0x1058Du, 4u, {0xf0,0x90,0x96,0xb4,0x00,0x00,0x00} }, { 0x1058Eu, 4u, {0xf0,0x90,0x96,0xb5,0x00,0x00,0x00} },
    { 0x1058Fu, 4u, {0xf0,0x90,0x96,0xb6,0x00,0x00,0x00} }, { 0x10590u, 4u, {0xf0,0x90,0x96,0xb7,0x00,0x00,0x00} }, { 0x10591u, 4u, {0xf0,0x90,0x96,0xb8,0x00,0x00,0x00} },
    { 0x10592u, 4u, {0xf0,0x90,0x96,0xb9,0x00,0x00,0x00} }, { 0x10594u, 4u, {0xf0,0x90,0x96,0xbb,0x00,0x00,0x00} }, { 0x10595u, 4u, {0xf0,0x90,0x96,0xbc,0x00,0x00,0x00} },
    { 0x10C80u, 4u, {0xf0,0x90,0xb3,0x80,0x00,0x00,0x00} }, { 0x10C81u, 4u, {0xf0,0x90,0xb3,0x81,0x00,0x00,0x00} }, { 0x10C82u, 4u, {0xf0,0x90,0xb3,0x82,0x00,0x00,0x00} },
    { 0x10C83u, 4u, {0xf0,0x90,0xb3,0x83,0x00,0x00,0x00} }, { 0x10C84u, 4u, {0xf0,0x90,0xb3,0x84,0x00,0x00,0x00} }, { 0x10C85u, 4u, {0xf0,0x90,0xb3,0x85,0x00,0x00,0x00} },
    { 0x10C86u, 4u, {0xf0,0x90,0xb3,0x86,0x00,0x00,0x00} }, { 0x10C87u, 4u, {0xf0,0x90,0xb3,0x87,0x00,0x00,0x00} }, { 0x10C88u, 4u, {0xf0,0x90,0xb3,0x88,0x00,0x00,0x00} },
    { 0x10C89u, 4u, {0xf0,0x90,0xb3,0x89,0x00,0x00,0x00} }, { 0x10C8Au, 4u, {0xf0,0x90,0xb3,0x8a,0x00,0x00,0x00} }, { 0x10C8Bu, 4u, {0xf0,0x90,0xb3,0x8b,0x00,0x00,0x00} },
    { 0x10C8Cu, 4u, {0xf0,0x90,0xb3,0x8c,0x00,0x00,0x00} }, { 0x10C8Du, 4u, {0xf0,0x90,0xb3,0x8d,0x00,0x00,0x00} }, { 0x10C8Eu, 4u, {0xf0,0x90,0xb3,0x8e,0x00,0x00,0x00} },
    { 0x10C8Fu, 4u, {0xf0,0x90,0xb3,0x8f,0x00,0x00,0x00} }, { 0x10C90u, 4u, {0xf0,0x90,0xb3,0x90,0x00,0x00,0x00} }, { 0x10C91u, 4u, {0xf0,0x90,0xb3,0x91,0x00,0x00,0x00} },
    { 0x10C92u, 4u, {0xf0,0x90,0xb3,0x92,0x00,0x00,0x00} }, { 0x10C93u, 4u, {0xf0,0x90,0xb3,0x93,0x00,0x00,0x00} }, { 0x10C94u, 4u, {0xf0,0x90,0xb3,0x94,0x00,0x00,0x00} },
    { 0x10C95u, 4u, {0xf0,0x90,0xb3,0x95,0x00,0x00,0x00} }, { 0x10C96u, 4u, {0xf0,0x90,0xb3,0x96,0x00,0x00,0x00} }, { 0x10C97u, 4u, {0xf0,0x90,0xb3,0x97,0x00,0x00,0x00} },
    { 0x10C98u, 4u, {0xf0,0x90,0xb3,0x98,0x00,0x00,0x00} }, { 0x10C99u, 4u, {0xf0,0x90,0xb3,0x99,0x00,0x00,0x00} }, { 0x10C9Au, 4u, {0xf0,0x90,0xb3,0x9a,0x00,0x00,0x00} },
    { 0x10C9Bu, 4u, {0xf0,0x90,0xb3,0x9b,0x00,0x00,0x00} }, { 0x10C9Cu, 4u, {0xf0,0x90,0xb3,0x9c,0x00,0x00,0x00} }, { 0x10C9Du, 4u, {0xf0,0x90,0xb3,0x9d,0x00,0x00,0x00} },
    { 0x10C9Eu, 4u, {0xf0,0x90,0xb3,0x9e,0x00,0x00,0x00} }, { 0x10C9Fu, 4u, {0xf0,0x90,0xb3,0x9f,0x00,0x00,0x00} }, { 0x10CA0u, 4u, {0xf0,0x90,0xb3,0xa0,0x00,0x00,0x00} },
    { 0x10CA1u, 4u, {0xf0,0x90,0xb3,0xa1,0x00,0x00,0x00} }, { 0x10CA2u, 4u, {0xf0,0x90,0xb3,0xa2,0x00,0x00,0x00} }, { 0x10CA3u, 4u, {0xf0,0x90,0xb3,0xa3,0x00,0x00,0x00} },
    { 0x10CA4u, 4u, {0xf0,0x90,0xb3,0xa4,0x00,0x00,0x00} }, { 0x10CA5u, 4u, {0xf0,0x90,0xb3,0xa5,0x00,0x00,0x00} }, { 0x10CA6u, 4u, {0xf0,0x90,0xb3,0xa6,0x00,0x00,0x00} },
    { 0x10CA7u, 4u, {0xf0,0x90,0xb3,0xa7,0x00,0x00,0x00} }, { 0x10CA8u, 4u, {0xf0,0x90,0xb3,0xa8,0x00,0x00,0x00} }, { 0x10CA9u, 4u, {0xf0,0x90,0xb3,0xa9,0x00,0x00,0x00} },
    { 0x10CAAu, 4u, {0xf0,0x90,0xb3,0xaa,0x00,0x00,0x00} }, { 0x10CABu, 4u, {0xf0,0x90,0xb3,0xab,0x00,0x00,0x00} }, { 0x10CACu, 4u, {0xf0,0x90,0xb3,0xac,0x00,0x00,0x00} },
    { 0x10CADu, 4u, {0xf0,0x90,0xb3,0xad,0x00,0x00,0x00} }, { 0x10CAEu, 4u, {0xf0,0x90,0xb3,0xae,0x00,0x00,0x00} }, { 0x10CAFu, 4u, {0xf0,0x90,0xb3,0xaf,0x00,0x00,0x00} },
    { 0x10CB0u, 4u, {0xf0,0x90,0xb3,0xb0,0x00,0x00,0x00} }, { 0x10CB1u, 4u, {0xf0,0x90,0xb3,0xb1,0x00,0x00,0x00} }, { 0x10CB2u, 4u, {0xf0,0x90,0xb3,0xb2,0x00,0x00,0x00} },
    { 0x10D50u, 4u, {0xf0,0x90,0xb5,0xb0,0x00,0x00,0x00} }, { 0x10D51u, 4u, {0xf0,0x90,0xb5,0xb1,0x00,0x00,0x00} }, { 0x10D52u, 4u, {0xf0,0x90,0xb5,0xb2,0x00,0x00,0x00} },
    { 0x10D53u, 4u, {0xf0,0x90,0xb5,0xb3,0x00,0x00,0x00} }, { 0x10D54u, 4u, {0xf0,0x90,0xb5,0xb4,0x00,0x00,0x00} }, { 0x10D55u, 4u, {0xf0,0x90,0xb5,0xb5,0x00,0x00,0x00} },
    { 0x10D56u, 4u, {0xf0,0x90,0xb5,0xb6,0x00,0x00,0x00} }, { 0x10D57u, 4u, {0xf0,0x90,0xb5,0xb7,0x00,0x00,0x00} }, { 0x10D58u, 4u, {0xf0,0x90,0xb5,0xb8,0x00,0x00,0x00} },
    { 0x10D59u, 4u, {0xf0,0x90,0xb5,0xb9,0x00,0x00,0x00} }, { 0x10D5Au, 4u, {0xf0,0x90,0xb5,0xba,0x00,0x00,0x00} }, { 0x10D5Bu, 4u, {0xf0,0x90,0xb5,0xbb,0x00,0x00,0x00} },
    { 0x10D5Cu, 4u, {0xf0,0x90,0xb5,0xbc,0x00,0x00,0x00} }, { 0x10D5Du, 4u, {0xf0,0x90,0xb5,0xbd,0x00,0x00,0x00} }, { 0x10D5Eu, 4u, {0xf0,0x90,0xb5,0xbe,0x00,0x00,0x00} },
    { 0x10D5Fu, 4u, {0xf0,0x90,0xb5,0xbf,0x00,0x00,0x00} }, { 0x10D60u, 4u, {0xf0,0x90,0xb6,0x80,0x00,0x00,0x00} }, { 0x10D61u, 4u, {0xf0,0x90,0xb6,0x81,0x00,0x00,0x00} },
    { 0x10D62u, 4u, {0xf0,0x90,0xb6,0x82,0x00,0x00,0x00} }, { 0x10D63u, 4u, {0xf0,0x90,0xb6,0x83,0x00,0x00,0x00} }, { 0x10D64u, 4u, {0xf0,0x90,0xb6,0x84,0x00,0x00,0x00} },
    { 0x10D65u, 4u, {0xf0,0x90,0xb6,0x85,0x00,0x00,0x00} }, { 0x118A0u, 4u, {0xf0,0x91,0xa3,0x80,0x00,0x00,0x00} }, { 0x118A1u, 4u, {0xf0,0x91,0xa3,0x81,0x00,0x00,0x00} },
    { 0x118A2u, 4u, {0xf0,0x91,0xa3,0x82,0x00,0x00,0x00} }, { 0x118A3u, 4u, {0xf0,0x91,0xa3,0x83,0x00,0x00,0x00} }, { 0x118A4u, 4u, {0xf0,0x91,0xa3,0x84,0x00,0x00,0x00} },
    { 0x118A5u, 4u, {0xf0,0x91,0xa3,0x85,0x00,0x00,0x00} }, { 0x118A6u, 4u, {0xf0,0x91,0xa3,0x86,0x00,0x00,0x00} }, { 0x118A7u, 4u, {0xf0,0x91,0xa3,0x87,0x00,0x00,0x00} },
    { 0x118A8u, 4u, {0xf0,0x91,0xa3,0x88,0x00,0x00,0x00} }, { 0x118A9u, 4u, {0xf0,0x91,0xa3,0x89,0x00,0x00,0x00} }, { 0x118AAu, 4u, {0xf0,0x91,0xa3,0x8a,0x00,0x00,0x00} },
    { 0x118ABu, 4u, {0xf0,0x91,0xa3,0x8b,0x00,0x00,0x00} }, { 0x118ACu, 4u, {0xf0,0x91,0xa3,0x8c,0x00,0x00,0x00} }, { 0x118ADu, 4u, {0xf0,0x91,0xa3,0x8d,0x00,0x00,0x00} },
    { 0x118AEu, 4u, {0xf0,0x91,0xa3,0x8e,0x00,0x00,0x00} }, { 0x118AFu, 4u, {0xf0,0x91,0xa3,0x8f,0x00,0x00,0x00} }, { 0x118B0u, 4u, {0xf0,0x91,0xa3,0x90,0x00,0x00,0x00} },
    { 0x118B1u, 4u, {0xf0,0x91,0xa3,0x91,0x00,0x00,0x00} }, { 0x118B2u, 4u, {0xf0,0x91,0xa3,0x92,0x00,0x00,0x00} }, { 0x118B3u, 4u, {0xf0,0x91,0xa3,0x93,0x00,0x00,0x00} },
    { 0x118B4u, 4u, {0xf0,0x91,0xa3,0x94,0x00,0x00,0x00} }, { 0x118B5u, 4u, {0xf0,0x91,0xa3,0x95,0x00,0x00,0x00} }, { 0x118B6u, 4u, {0xf0,0x91,0xa3,0x96,0x00,0x00,0x00} },
    { 0x118B7u, 4u, {0xf0,0x91,0xa3,0x97,0x00,0x00,0x00} }, { 0x118B8u, 4u, {0xf0,0x91,0xa3,0x98,0x00,0x00,0x00} }, { 0x118B9u, 4u, {0xf0,0x91,0xa3,0x99,0x00,0x00,0x00} },
    { 0x118BAu, 4u, {0xf0,0x91,0xa3,0x9a,0x00,0x00,0x00} }, { 0x118BBu, 4u, {0xf0,0x91,0xa3,0x9b,0x00,0x00,0x00} }, { 0x118BCu, 4u, {0xf0,0x91,0xa3,0x9c,0x00,0x00,0x00} },
    { 0x118BDu, 4u, {0xf0,0x91,0xa3,0x9d,0x00,0x00,0x00} }, { 0x118BEu, 4u, {0xf0,0x91,0xa3,0x9e,0x00,0x00,0x00} }, { 0x118BFu, 4u, {0xf0,0x91,0xa3,0x9f,0x00,0x00,0x00} },
    { 0x16E40u, 4u, {0xf0,0x96,0xb9,0xa0,0x00,0x00,0x00} }, { 0x16E41u, 4u, {0xf0,0x96,0xb9,0xa1,0x00,0x00,0x00} }, { 0x16E42u, 4u, {0xf0,0x96,0xb9,0xa2,0x00,0x00,0x00} },
    { 0x16E43u, 4u, {0xf0,0x96,0xb9,0xa3,0x00,0x00,0x00} }, { 0x16E44u, 4u, {0xf0,0x96,0xb9,0xa4,0x00,0x00,0x00} }, { 0x16E45u, 4u, {0xf0,0x96,0xb9,0xa5,0x00,0x00,0x00} },
    { 0x16E46u, 4u, {0xf0,0x96,0xb9,0xa6,0x00,0x00,0x00} }, { 0x16E47u, 4u, {0xf0,0x96,0xb9,0xa7,0x00,0x00,0x00} }, { 0x16E48u, 4u, {0xf0,0x96,0xb9,0xa8,0x00,0x00,0x00} },
    { 0x16E49u, 4u, {0xf0,0x96,0xb9,0xa9,0x00,0x00,0x00} }, { 0x16E4Au, 4u, {0xf0,0x96,0xb9,0xaa,0x00,0x00,0x00} }, { 0x16E4Bu, 4u, {0xf0,0x96,0xb9,0xab,0x00,0x00,0x00} },
    { 0x16E4Cu, 4u, {0xf0,0x96,0xb9,0xac,0x00,0x00,0x00} }, { 0x16E4Du, 4u, {0xf0,0x96,0xb9,0xad,0x00,0x00,0x00} }, { 0x16E4Eu, 4u, {0xf0,0x96,0xb9,0xae,0x00,0x00,0x00} },
    { 0x16E4Fu, 4u, {0xf0,0x96,0xb9,0xaf,0x00,0x00,0x00} }, { 0x16E50u, 4u, {0xf0,0x96,0xb9,0xb0,0x00,0x00,0x00} }, { 0x16E51u, 4u, {0xf0,0x96,0xb9,0xb1,0x00,0x00,0x00} },
    { 0x16E52u, 4u, {0xf0,0x96,0xb9,0xb2,0x00,0x00,0x00} }, { 0x16E53u, 4u, {0xf0,0x96,0xb9,0xb3,0x00,0x00,0x00} }, { 0x16E54u, 4u, {0xf0,0x96,0xb9,0xb4,0x00,0x00,0x00} },
    { 0x16E55u, 4u, {0xf0,0x96,0xb9,0xb5,0x00,0x00,0x00} }, { 0x16E56u, 4u, {0xf0,0x96,0xb9,0xb6,0x00,0x00,0x00} }, { 0x16E57u, 4u, {0xf0,0x96,0xb9,0xb7,0x00,0x00,0x00} },
    { 0x16E58u, 4u, {0xf0,0x96,0xb9,0xb8,0x00,0x00,0x00} }, { 0x16E59u, 4u, {0xf0,0x96,0xb9,0xb9,0x00,0x00,0x00} }, { 0x16E5Au, 4u, {0xf0,0x96,0xb9,0xba,0x00,0x00,0x00} },
    { 0x16E5Bu, 4u, {0xf0,0x96,0xb9,0xbb,0x00,0x00,0x00} }, { 0x16E5Cu, 4u, {0xf0,0x96,0xb9,0xbc,0x00,0x00,0x00} }, { 0x16E5Du, 4u, {0xf0,0x96,0xb9,0xbd,0x00,0x00,0x00} },
    { 0x16E5Eu, 4u, {0xf0,0x96,0xb9,0xbe,0x00,0x00,0x00} }, { 0x16E5Fu, 4u, {0xf0,0x96,0xb9,0xbf,0x00,0x00,0x00} }, { 0x1E900u, 4u, {0xf0,0x9e,0xa4,0xa2,0x00,0x00,0x00} },
    { 0x1E901u, 4u, {0xf0,0x9e,0xa4,0xa3,0x00,0x00,0x00} }, { 0x1E902u, 4u, {0xf0,0x9e,0xa4,0xa4,0x00,0x00,0x00} }, { 0x1E903u, 4u, {0xf0,0x9e,0xa4,0xa5,0x00,0x00,0x00} },
    { 0x1E904u, 4u, {0xf0,0x9e,0xa4,0xa6,0x00,0x00,0x00} }, { 0x1E905u, 4u, {0xf0,0x9e,0xa4,0xa7,0x00,0x00,0x00} }, { 0x1E906u, 4u, {0xf0,0x9e,0xa4,0xa8,0x00,0x00,0x00} },
    { 0x1E907u, 4u, {0xf0,0x9e,0xa4,0xa9,0x00,0x00,0x00} }, { 0x1E908u, 4u, {0xf0,0x9e,0xa4,0xaa,0x00,0x00,0x00} }, { 0x1E909u, 4u, {0xf0,0x9e,0xa4,0xab,0x00,0x00,0x00} },
    { 0x1E90Au, 4u, {0xf0,0x9e,0xa4,0xac,0x00,0x00,0x00} }, { 0x1E90Bu, 4u, {0xf0,0x9e,0xa4,0xad,0x00,0x00,0x00} }, { 0x1E90Cu, 4u, {0xf0,0x9e,0xa4,0xae,0x00,0x00,0x00} },
    { 0x1E90Du, 4u, {0xf0,0x9e,0xa4,0xaf,0x00,0x00,0x00} }, { 0x1E90Eu, 4u, {0xf0,0x9e,0xa4,0xb0,0x00,0x00,0x00} }, { 0x1E90Fu, 4u, {0xf0,0x9e,0xa4,0xb1,0x00,0x00,0x00} },
    { 0x1E910u, 4u, {0xf0,0x9e,0xa4,0xb2,0x00,0x00,0x00} }, { 0x1E911u, 4u, {0xf0,0x9e,0xa4,0xb3,0x00,0x00,0x00} }, { 0x1E912u, 4u, {0xf0,0x9e,0xa4,0xb4,0x00,0x00,0x00} },
    { 0x1E913u, 4u, {0xf0,0x9e,0xa4,0xb5,0x00,0x00,0x00} }, { 0x1E914u, 4u, {0xf0,0x9e,0xa4,0xb6,0x00,0x00,0x00} }, { 0x1E915u, 4u, {0xf0,0x9e,0xa4,0xb7,0x00,0x00,0x00} },
    { 0x1E916u, 4u, {0xf0,0x9e,0xa4,0xb8,0x00,0x00,0x00} }, { 0x1E917u, 4u, {0xf0,0x9e,0xa4,0xb9,0x00,0x00,0x00} }, { 0x1E918u, 4u, {0xf0,0x9e,0xa4,0xba,0x00,0x00,0x00} },
    { 0x1E919u, 4u, {0xf0,0x9e,0xa4,0xbb,0x00,0x00,0x00} }, { 0x1E91Au, 4u, {0xf0,0x9e,0xa4,0xbc,0x00,0x00,0x00} }, { 0x1E91Bu, 4u, {0xf0,0x9e,0xa4,0xbd,0x00,0x00,0x00} },
    { 0x1E91Cu, 4u, {0xf0,0x9e,0xa4,0xbe,0x00,0x00,0x00} }, { 0x1E91Du, 4u, {0xf0,0x9e,0xa4,0xbf,0x00,0x00,0x00} }, { 0x1E91Eu, 4u, {0xf0,0x9e,0xa5,0x80,0x00,0x00,0x00} },
    { 0x1E91Fu, 4u, {0xf0,0x9e,0xa5,0x81,0x00,0x00,0x00} }, { 0x1E920u, 4u, {0xf0,0x9e,0xa5,0x82,0x00,0x00,0x00} }, { 0x1E921u, 4u, {0xf0,0x9e,0xa5,0x83,0x00,0x00,0x00} },
};
static const syntra_cp_range_t SYNTRA_UNICODE_CASED_RANGES[159] = {
    {0x0041u,0x005Au}, {0x0061u,0x007Au}, {0x00AAu,0x00AAu}, {0x00B5u,0x00B5u}, {0x00BAu,0x00BAu}, {0x00C0u,0x00D6u},
    {0x00D8u,0x00F6u}, {0x00F8u,0x01BAu}, {0x01BCu,0x01BFu}, {0x01C4u,0x0293u}, {0x0295u,0x02B8u}, {0x02C0u,0x02C1u},
    {0x02E0u,0x02E4u}, {0x0345u,0x0345u}, {0x0370u,0x0373u}, {0x0376u,0x0377u}, {0x037Au,0x037Du}, {0x037Fu,0x037Fu},
    {0x0386u,0x0386u}, {0x0388u,0x038Au}, {0x038Cu,0x038Cu}, {0x038Eu,0x03A1u}, {0x03A3u,0x03F5u}, {0x03F7u,0x0481u},
    {0x048Au,0x052Fu}, {0x0531u,0x0556u}, {0x0560u,0x0588u}, {0x10A0u,0x10C5u}, {0x10C7u,0x10C7u}, {0x10CDu,0x10CDu},
    {0x10D0u,0x10FAu}, {0x10FCu,0x10FFu}, {0x13A0u,0x13F5u}, {0x13F8u,0x13FDu}, {0x1C80u,0x1C8Au}, {0x1C90u,0x1CBAu},
    {0x1CBDu,0x1CBFu}, {0x1D00u,0x1DBFu}, {0x1E00u,0x1F15u}, {0x1F18u,0x1F1Du}, {0x1F20u,0x1F45u}, {0x1F48u,0x1F4Du},
    {0x1F50u,0x1F57u}, {0x1F59u,0x1F59u}, {0x1F5Bu,0x1F5Bu}, {0x1F5Du,0x1F5Du}, {0x1F5Fu,0x1F7Du}, {0x1F80u,0x1FB4u},
    {0x1FB6u,0x1FBCu}, {0x1FBEu,0x1FBEu}, {0x1FC2u,0x1FC4u}, {0x1FC6u,0x1FCCu}, {0x1FD0u,0x1FD3u}, {0x1FD6u,0x1FDBu},
    {0x1FE0u,0x1FECu}, {0x1FF2u,0x1FF4u}, {0x1FF6u,0x1FFCu}, {0x2071u,0x2071u}, {0x207Fu,0x207Fu}, {0x2090u,0x209Cu},
    {0x2102u,0x2102u}, {0x2107u,0x2107u}, {0x210Au,0x2113u}, {0x2115u,0x2115u}, {0x2119u,0x211Du}, {0x2124u,0x2124u},
    {0x2126u,0x2126u}, {0x2128u,0x2128u}, {0x212Au,0x212Du}, {0x212Fu,0x2134u}, {0x2139u,0x2139u}, {0x213Cu,0x213Fu},
    {0x2145u,0x2149u}, {0x214Eu,0x214Eu}, {0x2160u,0x217Fu}, {0x2183u,0x2184u}, {0x24B6u,0x24E9u}, {0x2C00u,0x2CE4u},
    {0x2CEBu,0x2CEEu}, {0x2CF2u,0x2CF3u}, {0x2D00u,0x2D25u}, {0x2D27u,0x2D27u}, {0x2D2Du,0x2D2Du}, {0xA640u,0xA66Du},
    {0xA680u,0xA69Du}, {0xA722u,0xA787u}, {0xA78Bu,0xA78Eu}, {0xA790u,0xA7CDu}, {0xA7D0u,0xA7D1u}, {0xA7D3u,0xA7D3u},
    {0xA7D5u,0xA7DCu}, {0xA7F2u,0xA7F6u}, {0xA7F8u,0xA7FAu}, {0xAB30u,0xAB5Au}, {0xAB5Cu,0xAB69u}, {0xAB70u,0xABBFu},
    {0xFB00u,0xFB06u}, {0xFB13u,0xFB17u}, {0xFF21u,0xFF3Au}, {0xFF41u,0xFF5Au}, {0x10400u,0x1044Fu}, {0x104B0u,0x104D3u},
    {0x104D8u,0x104FBu}, {0x10570u,0x1057Au}, {0x1057Cu,0x1058Au}, {0x1058Cu,0x10592u}, {0x10594u,0x10595u}, {0x10597u,0x105A1u},
    {0x105A3u,0x105B1u}, {0x105B3u,0x105B9u}, {0x105BBu,0x105BCu}, {0x10780u,0x10780u}, {0x10783u,0x10785u}, {0x10787u,0x107B0u},
    {0x107B2u,0x107BAu}, {0x10C80u,0x10CB2u}, {0x10CC0u,0x10CF2u}, {0x10D50u,0x10D65u}, {0x10D70u,0x10D85u}, {0x118A0u,0x118DFu},
    {0x16E40u,0x16E7Fu}, {0x1D400u,0x1D454u}, {0x1D456u,0x1D49Cu}, {0x1D49Eu,0x1D49Fu}, {0x1D4A2u,0x1D4A2u}, {0x1D4A5u,0x1D4A6u},
    {0x1D4A9u,0x1D4ACu}, {0x1D4AEu,0x1D4B9u}, {0x1D4BBu,0x1D4BBu}, {0x1D4BDu,0x1D4C3u}, {0x1D4C5u,0x1D505u}, {0x1D507u,0x1D50Au},
    {0x1D50Du,0x1D514u}, {0x1D516u,0x1D51Cu}, {0x1D51Eu,0x1D539u}, {0x1D53Bu,0x1D53Eu}, {0x1D540u,0x1D544u}, {0x1D546u,0x1D546u},
    {0x1D54Au,0x1D550u}, {0x1D552u,0x1D6A5u}, {0x1D6A8u,0x1D6C0u}, {0x1D6C2u,0x1D6DAu}, {0x1D6DCu,0x1D6FAu}, {0x1D6FCu,0x1D714u},
    {0x1D716u,0x1D734u}, {0x1D736u,0x1D74Eu}, {0x1D750u,0x1D76Eu}, {0x1D770u,0x1D788u}, {0x1D78Au,0x1D7A8u}, {0x1D7AAu,0x1D7C2u},
    {0x1D7C4u,0x1D7CBu}, {0x1DF00u,0x1DF09u}, {0x1DF0Bu,0x1DF1Eu}, {0x1DF25u,0x1DF2Au}, {0x1E030u,0x1E06Du}, {0x1E900u,0x1E943u},
    {0x1F130u,0x1F149u}, {0x1F150u,0x1F169u}, {0x1F170u,0x1F189u},
};


static uint32_t syntra_utf8_decode_scalar(const unsigned char* bytes, size_t width) {
    if (width == 1) return (uint32_t)bytes[0];
    if (width == 2) return ((uint32_t)(bytes[0] & 0x1Fu) << 6) | (uint32_t)(bytes[1] & 0x3Fu);
    if (width == 3) {
        return ((uint32_t)(bytes[0] & 0x0Fu) << 12)
            | ((uint32_t)(bytes[1] & 0x3Fu) << 6)
            | (uint32_t)(bytes[2] & 0x3Fu);
    }
    return ((uint32_t)(bytes[0] & 0x07u) << 18)
        | ((uint32_t)(bytes[1] & 0x3Fu) << 12)
        | ((uint32_t)(bytes[2] & 0x3Fu) << 6)
        | (uint32_t)(bytes[3] & 0x3Fu);
}

static int syntra_unicode_is_cased(uint32_t cp) {
    size_t lo = 0;
    size_t hi = sizeof(SYNTRA_UNICODE_CASED_RANGES) / sizeof(SYNTRA_UNICODE_CASED_RANGES[0]);
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        if (cp < SYNTRA_UNICODE_CASED_RANGES[mid].start) {
            hi = mid;
        } else if (cp > SYNTRA_UNICODE_CASED_RANGES[mid].end) {
            lo = mid + 1;
        } else {
            return 1;
        }
    }
    return 0;
}

static const syntra_case_map_t* syntra_case_lookup(
    const syntra_case_map_t* table,
    size_t count,
    uint32_t cp
) {
    size_t lo = 0;
    size_t hi = count;
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        uint32_t cur = table[mid].cp;
        if (cp < cur) {
            hi = mid;
        } else if (cp > cur) {
            lo = mid + 1;
        } else {
            return &table[mid];
        }
    }
    return NULL;
}

static char* syntra_str_convert_case(const char* s, int to_upper) {
    if (__builtin_expect(!s || s[0] == '\0', 0)) return (char*)(s ? s : "");
    size_t len = syntra_fast_str_len(s);
    if (len == 0) return (char*)s;

    int has_non_ascii = 0;
    int has_ascii_change = 0;
    const unsigned char* p = (const unsigned char*)s;
    size_t i = 0;
    // 8-byte SWAR fast scan for pure ASCII + case-change detection
    while (i + 8 <= len) {
        uint64_t w;
        memcpy(&w, p + i, sizeof(w));
        if (__builtin_expect((w & UINT64_C(0x8080808080808080)) != 0, 0)) {
            has_non_ascii = 1;
            break;
        }
        if (!has_ascii_change) {
            // Detect bytes in ['a'..'z'] (0x61..0x7A) or ['A'..'Z'] (0x41..0x5A)
            uint64_t lo = to_upper ? UINT64_C(0x6161616161616161) : UINT64_C(0x4141414141414141);
            uint64_t hi = to_upper ? UINT64_C(0x7B7B7B7B7B7B7B7B) : UINT64_C(0x5B5B5B5B5B5B5B5B);
            uint64_t ge_lo = (w + (UINT64_C(0x8080808080808080) - lo));
            uint64_t lt_hi = (w + (UINT64_C(0x8080808080808080) - hi));
            if (((ge_lo & ~lt_hi) & UINT64_C(0x8080808080808080)) != 0) {
                has_ascii_change = 1;
            }
        }
        i += 8;
    }
    if (!has_non_ascii) {
        while (i < len) {
            unsigned char c = p[i];
            if (__builtin_expect(c >= 0x80u, 0)) {
                has_non_ascii = 1;
                break;
            }
            if (to_upper ? (c >= 'a' && c <= 'z') : (c >= 'A' && c <= 'Z')) {
                has_ascii_change = 1;
            }
            i++;
        }
    }

    if (__builtin_expect(!has_non_ascii, 1)) {
        if (!has_ascii_change) return (char*)s;
        if (len < UINT32_MAX - 1) {
            syntra_gc_maybe_collect_for_pressure();
            size_t needed = len + 1;
            size_t init_cap = (needed <= 64) ? 128 : ((needed <= 256) ? 1024 : needed);
            syntra_str_hdr_t* hdr = syntra_str_pool_pop(needed);
            if (!hdr) {
                hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + init_cap);
                if (!hdr) {
                    syntra_set_error("string case conversion allocation failed");
                    return (char*)"";
                }
                hdr->cap = (uint32_t)init_cap;
            }
            hdr->magic = SYNTRA_STR_MAGIC;
            hdr->len = (uint32_t)len;
            hdr->flags = SYNTRA_STR_FLAG_ASCII;
            char* res = (char*)(hdr + 1);
            if (to_upper) {
                for (size_t k = 0; k < len; k++) {
                    unsigned char c = p[k];
                    res[k] = (char)(c - ((unsigned char)(c >= 'a' && c <= 'z') << 5));
                }
            } else {
                for (size_t k = 0; k < len; k++) {
                    unsigned char c = p[k];
                    res[k] = (char)(c + ((unsigned char)(c >= 'A' && c <= 'Z') << 5));
                }
            }
            res[len] = '\0';
            syntra_string_registry_register(hdr);
            syntra_tl_last_str_set(hdr);
            return res;
        }
    }

    if (len > SIZE_MAX / 4 - 16) {
        syntra_set_error("string case conversion exceeds size bounds");
        return (char*)"";
    }
    size_t cap = len * 2 + 16;
    char* out = (char*)malloc(cap);
    if (!out) {
        syntra_set_error("string case conversion allocation failed");
        return (char*)"";
    }

    size_t out_len = 0;
    int prev_cased = 0;
    size_t offset = 0;
    const size_t table_count = to_upper
        ? (sizeof(SYNTRA_UNICODE_UPPER) / sizeof(SYNTRA_UNICODE_UPPER[0]))
        : (sizeof(SYNTRA_UNICODE_LOWER) / sizeof(SYNTRA_UNICODE_LOWER[0]));
    const syntra_case_map_t* table = to_upper ? SYNTRA_UNICODE_UPPER : SYNTRA_UNICODE_LOWER;

    while (offset < len) {
        size_t w = syntra_utf8_scalar_width((const unsigned char*)s + offset, len - offset);
        if (w == 0) {
            // Preserve invalid byte untouched
            if (out_len + 2 > cap) {
                size_t next_cap = cap * 2;
                char* grown = (char*)realloc(out, next_cap);
                if (!grown) { free(out); syntra_set_error("string case conversion allocation failed"); return (char*)""; }
                out = grown;
                cap = next_cap;
            }
            out[out_len++] = s[offset++];
            prev_cased = 0;
            continue;
        }

        if (out_len + 8 > cap) {
            size_t next_cap = cap * 2;
            char* grown = (char*)realloc(out, next_cap);
            if (!grown) { free(out); syntra_set_error("string case conversion allocation failed"); return (char*)""; }
            out = grown;
            cap = next_cap;
        }

        uint32_t cp = syntra_utf8_decode_scalar((const unsigned char*)s + offset, w);
        if (cp < 0x80u) {
            unsigned char c = (unsigned char)cp;
            if (to_upper && c >= 'a' && c <= 'z') {
                out[out_len++] = (char)(c - 32u);
            } else if (!to_upper && c >= 'A' && c <= 'Z') {
                out[out_len++] = (char)(c + 32u);
            } else {
                out[out_len++] = (char)c;
            }
            prev_cased = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z');
        } else if (!to_upper && cp == 0x03A3u) {
            // Contextual Greek final sigma (U+03A3 -> U+03C2 'ς' at end of cased word, else U+03C3 'σ')
            int next_cased = 0;
            if (offset + w < len) {
                size_t nw = syntra_utf8_scalar_width((const unsigned char*)s + offset + w, len - (offset + w));
                if (nw > 0) {
                    uint32_t ncp = syntra_utf8_decode_scalar((const unsigned char*)s + offset + w, nw);
                    next_cased = syntra_unicode_is_cased(ncp);
                }
            }
            out[out_len++] = (char)0xCF;
            out[out_len++] = (prev_cased && !next_cased) ? (char)0x82 : (char)0x83;
            prev_cased = 1;
        } else {
            const syntra_case_map_t* mapped = syntra_case_lookup(table, table_count, cp);
            if (mapped) {
                memcpy(out + out_len, mapped->utf8, mapped->len);
                out_len += mapped->len;
                prev_cased = 1;
            } else {
                memcpy(out + out_len, s + offset, w);
                out_len += w;
                prev_cased = syntra_unicode_is_cased(cp);
            }
        }
        offset += w;
    }

    if (out_len == len && memcmp(out, s, len) == 0) {
        free(out);
        return (char*)s;
    }
    out[out_len] = '\0';
    return syntra_owned_string_register(out);
}

char* syntra_str_to_upper(const char* s) {
    return syntra_str_convert_case(s, 1);
}

char* syntra_str_to_lower(const char* s) {
    return syntra_str_convert_case(s, 0);
}

char* syntra_str_trim(const char* s) {
    if (__builtin_expect(!s || s[0] == '\0', 0)) return (char*)"";
    size_t orig_len = syntra_fast_str_len(s);
    const char* start = s;
    const char* end = s + orig_len;
    while (start < end && isspace((unsigned char)*start)) start++;
    if (start == end) return (char*)"";
    while (end > start && isspace((unsigned char)*(end - 1))) end--;
    size_t len = (size_t)(end - start);
    if (start == s && len == orig_len) {
        return (char*)s;
    }
    if (len < UINT32_MAX - 1) {
        syntra_gc_maybe_collect_for_pressure();
        size_t needed = len + 1;
        size_t init_cap = (needed <= 64) ? 128 : ((needed <= 256) ? 1024 : needed);
        syntra_str_hdr_t* hdr = syntra_str_pool_pop(needed);
        if (!hdr) {
            hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + init_cap);
            if (!hdr) {
                syntra_set_error("string trim allocation failed");
                return (char*)"";
            }
            hdr->cap = (uint32_t)init_cap;
        }
        hdr->magic = SYNTRA_STR_MAGIC;
        hdr->len = (uint32_t)len;
        char* res = (char*)(hdr + 1);
        memcpy(res, start, len);
        res[len] = '\0';
        hdr->flags = syntra_bytes_are_ascii(res, len) ? SYNTRA_STR_FLAG_ASCII : 0;
        syntra_string_registry_register(hdr);
        syntra_tl_last_str_set(hdr);
        return res;
    }
    char* res = (char*)malloc(len + 1);
    if (!res) {
        syntra_set_error("string trim allocation failed");
        return (char*)"";
    }
    memcpy(res, start, len);
    res[len] = '\0';
    return syntra_owned_string_register(res);
}

typedef struct {
    const char* ptr;
    size_t byte_len;
    int is_ascii;
    uint64_t epoch;
} syntra_utf8_cache_entry_t;

static __thread syntra_utf8_cache_entry_t tl_utf8_cache[4];
static __thread unsigned int tl_utf8_cache_idx = 0;

static inline int syntra_is_ephemeral_str_buf(const char* s) {
    (void)s;
    return 0;
}

static int syntra_utf8_probe_ascii(const char* s, size_t* out_byte_len) {
    if (__builtin_expect(!s, 0)) {
        if (out_byte_len) *out_byte_len = 0;
        return 1;
    }
    syntra_str_hdr_t* last = syntra_tl_last_str_get(s);
    if (last && (last->flags & SYNTRA_STR_FLAG_ASCII)) {
        if (out_byte_len) *out_byte_len = (size_t)last->len;
        return 1;
    }
    uint64_t epoch = syntra_str_mutation_epoch_load();
    int cacheable = !syntra_is_ephemeral_str_buf(s);
    if (cacheable) {
        for (int i = 0; i < 4; i++) {
            if (tl_utf8_cache[i].ptr == s && tl_utf8_cache[i].epoch == epoch) {
                if (out_byte_len) *out_byte_len = tl_utf8_cache[i].byte_len;
                return tl_utf8_cache[i].is_ascii;
            }
        }
    }
    size_t len = syntra_fast_str_len(s);
    int is_ascii = syntra_bytes_are_ascii(s, len);
    if (cacheable) {
        syntra_utf8_cache_entry_t* slot = &tl_utf8_cache[(tl_utf8_cache_idx++) & 3];
        slot->ptr = s;
        slot->byte_len = len;
        slot->is_ascii = is_ascii;
        slot->epoch = epoch;
    }
    if (out_byte_len) *out_byte_len = len;
    return is_ascii;
}

static int syntra_str_slice_bounds(
    const char* s,
    int64_t start,
    int64_t end,
    size_t* out_start_byte,
    size_t* out_slice_len
) {
    if (!s) return 0;
    if (start < 0) start = 0;
    if (end < 0) end = 0;
    if (start >= end) return 0;

    size_t byte_len = 0;
    if (__builtin_expect(syntra_utf8_probe_ascii(s, &byte_len), 1)) {
        if ((uint64_t)start >= (uint64_t)byte_len) return 0;
        size_t s_byte = (size_t)start;
        size_t e_byte = ((uint64_t)end > (uint64_t)byte_len) ? byte_len : (size_t)end;
        if (e_byte <= s_byte) return 0;
        *out_start_byte = s_byte;
        *out_slice_len = e_byte - s_byte;
        return 1;
    }

    size_t start_byte = 0;
    size_t first_width = 0;
    if (!syntra_utf8_scalar_bounds(s, start, &start_byte, &first_width)) {
        return 0;
    }
    size_t offset = start_byte + first_width;
    int64_t scalar = start + 1;
    while (offset < byte_len && scalar < end) {
        size_t width = syntra_utf8_scalar_width((const unsigned char*)s + offset, byte_len - offset);
        if (width == 0) return 0;
        offset += width;
        scalar++;
    }
    if (offset < start_byte) return 0;
    *out_start_byte = start_byte;
    *out_slice_len = offset - start_byte;
    return 1;
}

char* syntra_str_slice(const char* s, int64_t start, int64_t end) {
    syntra_gc_maybe_collect_for_pressure();
    size_t start_byte = 0;
    size_t slice_len = 0;
    if (!syntra_str_slice_bounds(s, start, end, &start_byte, &slice_len)) {
        return (char*)"";
    }
    if (slice_len > UINT32_MAX || slice_len > SIZE_MAX - sizeof(syntra_str_hdr_t) - 1) {
        syntra_set_error("String slice is too large");
        return (char*)"";
    }

    syntra_str_hdr_t* hdr = syntra_str_pool_pop(slice_len + 1);
    if (!hdr) {
        size_t init_cap = (slice_len < 32) ? 32 : slice_len;
        hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + init_cap + 1);
        if (__builtin_expect(!hdr, 0)) return (char*)"";
        hdr->cap = (uint32_t)init_cap;
        hdr->flags = 0;
    }

    hdr->magic = SYNTRA_STR_MAGIC;
    hdr->len = (uint32_t)slice_len;

    char* res = (char*)(hdr + 1);
    memcpy(res, s + start_byte, slice_len);
    res[slice_len] = '\0';
    hdr->flags = syntra_bytes_are_ascii(res, slice_len) ? SYNTRA_STR_FLAG_ASCII : 0;
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return res;
}

static pthread_once_t s_ascii_table_once = PTHREAD_ONCE_INIT;

static void syntra_init_ascii_table(void) {
    for (int i = 0; i < 256; i++) {
        s_ascii_table[i][0] = (char)i;
        s_ascii_table[i][1] = '\0';
    }
}

static char* syntra_str_copy_scalar(const char* source, size_t width) {
    syntra_str_hdr_t* hdr = syntra_str_pool_pop(width + 1);
    if (!hdr) {
        hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + width + 1);
        if (!hdr) {
            syntra_set_error("string character allocation failed");
            return (char*)"";
        }
        hdr->cap = (uint32_t)(width + 1);
        hdr->flags = 0;
    }
    hdr->magic = SYNTRA_STR_MAGIC;
    hdr->len = (uint32_t)width;
    char* result = (char*)(hdr + 1);
    memcpy(result, source, width);
    result[width] = '\0';
    syntra_string_registry_register(hdr);
    return result;
}

char* syntra_str_char_at(const char* s, int64_t index) {
    if (!s) return "";
    size_t start = 0;
    size_t width = 0;
    if (!syntra_utf8_scalar_bounds(s, index, &start, &width)) return "";
    if (width == 1) {
        pthread_once(&s_ascii_table_once, syntra_init_ascii_table);
        return s_ascii_table[(unsigned char)s[start]];
    }
    return syntra_str_copy_scalar(s + start, width);
}

char* syntra_str_index(const char* s, int64_t index) {
    size_t start = 0;
    size_t width = 0;
    if (!syntra_utf8_scalar_bounds(s, index, &start, &width)) {
        syntra_set_error("String index is outside the valid range");
        return (char*)"";
    }
    if (width == 1) {
        pthread_once(&s_ascii_table_once, syntra_init_ascii_table);
        return s_ascii_table[(unsigned char)s[start]];
    }
    return syntra_str_copy_scalar(s + start, width);
}

int64_t syntra_str_char_code_at(const char* s, int64_t index) {
    if (__builtin_expect(!s || index < 0, 0)) return -1;
    size_t byte_len = 0;
    if (__builtin_expect(syntra_utf8_probe_ascii(s, &byte_len), 1)) {
        if ((uint64_t)index >= (uint64_t)byte_len) return -1;
        return (int64_t)(unsigned char)s[(size_t)index];
    }
    size_t start = 0;
    size_t width = 0;
    if (!syntra_utf8_scalar_bounds(s, index, &start, &width)) return -1;
    const unsigned char* bytes = (const unsigned char*)s + start;
    if (width == 1) return (int64_t)bytes[0];
    if (width == 2) {
        return (int64_t)(((uint32_t)(bytes[0] & 0x1F) << 6) |
                         (uint32_t)(bytes[1] & 0x3F));
    }
    if (width == 3) {
        return (int64_t)(((uint32_t)(bytes[0] & 0x0F) << 12) |
                         ((uint32_t)(bytes[1] & 0x3F) << 6) |
                         (uint32_t)(bytes[2] & 0x3F));
    }
    if (width == 4) {
        return (int64_t)(((uint32_t)(bytes[0] & 0x07) << 18) |
                         ((uint32_t)(bytes[1] & 0x3F) << 12) |
                         ((uint32_t)(bytes[2] & 0x3F) << 6) |
                         (uint32_t)(bytes[3] & 0x3F));
    }
    return -1;
}

int64_t syntra_str_eq(const char* a, const char* b) {
    if (a == b) return 1;
    if (__builtin_expect((uintptr_t)a < 4096u || (uintptr_t)b < 4096u, 0)) return 0;
    if (a[0] != b[0]) return 0;
    return strcmp(a, b) == 0 ? 1 : 0;
}

int64_t syntra_any_str_eq(const char* s, int64_t other) {
    uintptr_t u = (uintptr_t)other;
    if (u < 4096u) return 0;
    if ((const char*)u == s) return 1;
    // Reject non-string GC objects/arrays/maps so comparing `str == any_obj` never reads object memory as C string.
    int is_gc_obj = 0;
    syntra_gc_lock_acquire(NULL);
    if (g_gc_live_obj_count > 0 && u >= g_gc_obj_min_addr && u <= g_gc_obj_max_addr) {
        syntra_gc_header_t** link = syntra_gc_registry_link_locked((void*)u);
        if (link && *link && (*link)->magic == SYNTRA_GC_MAGIC) {
            is_gc_obj = 1;
        }
    }
    syntra_gc_lock_release();
    if (is_gc_obj) return 0;
    return syntra_str_eq(s, (const char*)u);
}

void* syntra_str_to_chars(const char* s) {
    if (!s || s[0] == '\0') return syntra_alloc_array(0);
    size_t byte_len = strlen(s);
    size_t scalar_count = 0;
    size_t off = 0;
    while (off < byte_len) {
        size_t w = syntra_utf8_scalar_width((const unsigned char*)s + off, byte_len - off);
        if (w == 0) w = 1;
        off += w;
        scalar_count++;
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)scalar_count);
    if (!arr || !arr->elements) return arr;
    pthread_once(&s_ascii_table_once, syntra_init_ascii_table);
    off = 0;
    size_t idx = 0;
    while (off < byte_len && idx < scalar_count) {
        size_t w = syntra_utf8_scalar_width((const unsigned char*)s + off, byte_len - off);
        if (w == 0) w = 1;
        if (w == 1) {
            arr->elements[idx++] = (int64_t)(uintptr_t)s_ascii_table[(unsigned char)s[off]];
        } else {
            arr->elements[idx++] = (int64_t)(uintptr_t)syntra_str_copy_scalar(s + off, w);
        }
        off += w;
    }
    return arr;
}

char* syntra_readln(void) {
    size_t cap = 128;
    size_t len = 0;
    char* buf = (char*)malloc(cap);
    if (!buf) {
        syntra_set_error("readln allocation failed");
        return (char*)"";
    }
    int ch;
    while ((ch = fgetc(stdin)) != EOF) {
        if (ch == '\n') break;
        if (len + 2 >= cap) {
            if (cap > (size_t)(64u * 1024u * 1024u)) {
                free(buf);
                syntra_set_error("readln line exceeds maximum supported length");
                return (char*)"";
            }
            size_t next_cap = cap * 2;
            char* grown = (char*)realloc(buf, next_cap);
            if (!grown) {
                free(buf);
                syntra_set_error("readln allocation failed");
                return (char*)"";
            }
            buf = grown;
            cap = next_cap;
        }
        buf[len++] = (char)ch;
    }
    if (len > 0 && buf[len - 1] == '\r') {
        len--;
    }
    buf[len] = '\0';
    return syntra_owned_string_register(buf);
}

char* syntra_str_replace(const char* s, const char* target, const char* repl) {
    if (!s) return syntra_owned_string_register(strdup(""));
    if (!target || *target == '\0') return syntra_owned_string_register(strdup(s));
    const char* r = repl ? repl : "";
    size_t s_len = strlen(s);
    size_t target_len = strlen(target);
    size_t repl_len = strlen(r);

    size_t count = 0;
    const char* p = s;
    while ((p = strstr(p, target)) != NULL) {
        count++;
        p += target_len;
    }
    if (count == 0) return syntra_owned_string_register(strdup(s));

    size_t new_len = s_len;
    if (repl_len >= target_len) {
        size_t diff = repl_len - target_len;
        if (diff > 0 && count > (SIZE_MAX - s_len - 1u) / diff) {
            syntra_set_error("string replace result exceeds maximum supported size");
            return (char*)"";
        }
        new_len = s_len + count * diff;
    } else {
        size_t diff = target_len - repl_len;
        new_len = s_len - count * diff;
    }
    char* result = (char*)malloc(new_len + 1u);
    if (!result) {
        syntra_set_error("string replace allocation failed");
        return (char*)"";
    }

    char* out = result;
    p = s;
    const char* match;
    while ((match = strstr(p, target)) != NULL) {
        size_t chunk = (size_t)(match - p);
        if (chunk > 0) {
            memcpy(out, p, chunk);
            out += chunk;
        }
        if (repl_len > 0) {
            memcpy(out, r, repl_len);
            out += repl_len;
        }
        p = match + target_len;
    }
    size_t tail_len = strlen(p);
    memcpy(out, p, tail_len + 1u);
    return syntra_owned_string_register(result);
}

void* syntra_str_split(const char* s, const char* delim) {
    if (!s) return syntra_alloc_array(0);
    if (!delim || *delim == '\0') {
        // Match interpreter semantics: split into Unicode scalar strings.
        size_t byte_len = strlen(s);
        size_t scalar_count = 0;
        size_t off = 0;
        while (off < byte_len) {
            size_t w = syntra_utf8_scalar_width((const unsigned char*)s + off, byte_len - off);
            if (w == 0) w = 1;
            off += w;
            scalar_count++;
        }
        syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)scalar_count);
        if (!arr || !arr->elements) return arr;
        off = 0;
        size_t idx = 0;
        while (off < byte_len && idx < scalar_count) {
            size_t w = syntra_utf8_scalar_width((const unsigned char*)s + off, byte_len - off);
            if (w == 0) w = 1;
            char* c_str = (char*)malloc(w + 1u);
            if (!c_str) {
                syntra_set_error("string split allocation failed");
                return arr;
            }
            memcpy(c_str, s + off, w);
            c_str[w] = '\0';
            arr->elements[idx++] = (int64_t)syntra_owned_string_register(c_str);
            off += w;
        }
        return arr;
    }

    size_t delim_len = strlen(delim);
    size_t count = 1;
    const char* p = s;
    while ((p = strstr(p, delim)) != NULL) {
        count++;
        p += delim_len;
    }

    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)count);
    if (!arr || !arr->elements) return arr;
    p = s;
    const char* match;
    size_t idx = 0;
    while ((match = strstr(p, delim)) != NULL) {
        size_t chunk = (size_t)(match - p);
        char* token = (char*)malloc(chunk + 1u);
        if (!token) {
            syntra_set_error("string split allocation failed");
            return arr;
        }
        if (chunk > 0) memcpy(token, p, chunk);
        token[chunk] = '\0';
        arr->elements[idx++] = (int64_t)syntra_owned_string_register(token);
        p = match + delim_len;
    }
    size_t tail_len = strlen(p);
    char* tail = (char*)malloc(tail_len + 1u);
    if (!tail) {
        syntra_set_error("string split allocation failed");
        return arr;
    }
    memcpy(tail, p, tail_len + 1u);
    arr->elements[idx] = (int64_t)syntra_owned_string_register(tail);
    return arr;
}

int64_t syntra_str_to_int(const char* s) {
    if (!s) return 0;
    while (*s == ' ' || *s == '\t' || *s == '\r' || *s == '\n') s++;
    if (*s == '\0') return 0;
    errno = 0;
    char* end = NULL;
    long long v = strtoll(s, &end, 10);
    if (end == s || errno == ERANGE) return 0;
    while (*end == ' ' || *end == '\t' || *end == '\r' || *end == '\n') end++;
    if (*end != '\0') return 0;
    return (int64_t)v;
}

char* syntra_array_join(void* array_ptr, const char* sep) {
    if (!array_ptr) return (char*)"";
    syntra_gc_maybe_collect_for_pressure();
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length <= 0 || !arr->elements) return (char*)"";
    const char* s = sep ? sep : "";
    size_t sep_len = syntra_fast_str_len(s);

    size_t count = (size_t)arr->length;
    size_t stack_lens[64];
    size_t* elem_lens = stack_lens;
    if (count > 64) {
        if (count > SIZE_MAX / sizeof(size_t)) {
            syntra_set_error("array join exceeds the supported string size");
            return (char*)"";
        }
        elem_lens = (size_t*)malloc(count * sizeof(size_t));
        if (!elem_lens) {
            syntra_set_error("array join allocation failed");
            return (char*)"";
        }
    }

    size_t total_len = 0;
    for (size_t i = 0; i < count; i++) {
        const char* str_elem = (const char*)arr->elements[i];
        size_t el = str_elem ? syntra_fast_str_len(str_elem) : 0;
        size_t add = el + ((i > 0) ? sep_len : 0);
        if (el >= UINT32_MAX || add >= UINT32_MAX || total_len > (size_t)UINT32_MAX - add - 1) {
            if (elem_lens != stack_lens) free(elem_lens);
            syntra_set_error("array join exceeds the supported string size");
            return (char*)"";
        }
        elem_lens[i] = el;
        total_len += add;
    }

    size_t needed = total_len + 1;
    size_t init_cap = (needed <= 64) ? 128 : ((needed <= 256) ? 1024 : ((needed <= 2048) ? 2048 : (needed * 2)));
    if (init_cap < needed || init_cap > UINT32_MAX || init_cap > SIZE_MAX - sizeof(syntra_str_hdr_t)) {
        init_cap = needed;
    }

    syntra_str_hdr_t* hdr = syntra_str_pool_pop(needed);
    if (!hdr) {
        hdr = (syntra_str_hdr_t*)malloc(sizeof(syntra_str_hdr_t) + init_cap);
        if (!hdr) {
            if (elem_lens != stack_lens) free(elem_lens);
            syntra_set_error("array join allocation failed");
            return (char*)"";
        }
        hdr->cap = (uint32_t)init_cap;
        hdr->flags = 0;
    }

    hdr->magic = SYNTRA_STR_MAGIC;
    hdr->len = (uint32_t)total_len;

    char* result = (char*)(hdr + 1);
    char* out = result;
    for (size_t i = 0; i < count; i++) {
        if (i > 0 && sep_len > 0) {
            memcpy(out, s, sep_len);
            out += sep_len;
        }
        const char* str_elem = (const char*)arr->elements[i];
        size_t el = elem_lens[i];
        if (str_elem && el > 0) {
            memcpy(out, str_elem, el);
            out += el;
        }
    }
    *out = '\0';
    hdr->flags = syntra_bytes_are_ascii(result, total_len) ? SYNTRA_STR_FLAG_ASCII : 0;
    if (elem_lens != stack_lens) free(elem_lens);
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return result;
}

// ==========================================
// File I/O Standard Subsystem
// ==========================================

int64_t syntra_int_div(int64_t dividend, int64_t divisor) {
    if (divisor == 0) {
        syntra_set_typed_error("DivisionByZeroError", "E_DIV_ZERO", "Division by zero");
        return 0;
    }
    if (dividend == INT64_MIN && divisor == -1) return INT64_MIN;
    return dividend / divisor;
}

int64_t syntra_int_rem(int64_t dividend, int64_t divisor) {
    if (divisor == 0) {
        syntra_set_typed_error("DivisionByZeroError", "E_MOD_ZERO", "Modulo by zero");
        return 0;
    }
    if (dividend == INT64_MIN && divisor == -1) return 0;
    return dividend % divisor;
}

static char* syntra_file_read_error(const char* message) {
    syntra_set_error(message);
    return NULL;
}

static int syntra_file_bytes_are_utf8(const unsigned char* bytes, size_t length) {
    size_t i = 0;
    while (i < length) {
        unsigned char first = bytes[i++];
        if (first <= 0x7F) continue;

        size_t continuation_count;
        unsigned char second_min = 0x80;
        unsigned char second_max = 0xBF;
        if (first >= 0xC2 && first <= 0xDF) {
            continuation_count = 1;
        } else if (first == 0xE0) {
            continuation_count = 2;
            second_min = 0xA0;
        } else if ((first >= 0xE1 && first <= 0xEC) || (first >= 0xEE && first <= 0xEF)) {
            continuation_count = 2;
        } else if (first == 0xED) {
            continuation_count = 2;
            second_max = 0x9F;
        } else if (first == 0xF0) {
            continuation_count = 3;
            second_min = 0x90;
        } else if (first >= 0xF1 && first <= 0xF3) {
            continuation_count = 3;
        } else if (first == 0xF4) {
            continuation_count = 3;
            second_max = 0x8F;
        } else {
            return 0;
        }

        if (continuation_count > length - i) return 0;
        unsigned char second = bytes[i++];
        if (second < second_min || second > second_max) return 0;
        for (size_t j = 1; j < continuation_count; j++) {
            unsigned char next = bytes[i++];
            if (next < 0x80 || next > 0xBF) return 0;
        }
    }
    return 1;
}

int64_t syntra_file_exists(const char* path) {
    if (!path) return 0;
    return syntra_access(path, 0) == 0 ? 1 : 0;
}

char* syntra_file_canonical_path(const char* path) {
    if (path && path[0] != '\0') {
#ifdef _WIN32
        if (syntra_access(path, 0) == 0) {
            char* resolved = _fullpath(NULL, path, 0);
            if (resolved) {
                return syntra_owned_string_register(resolved);
            }
        }
#else
        char* resolved = realpath(path, NULL);
        if (resolved) {
            return syntra_owned_string_register(resolved);
        }
#endif
    }
    char* empty = (char*)malloc(1);
    if (!empty) return "";
    empty[0] = '\0';
    return syntra_owned_string_register(empty);
}

char* syntra_file_read_text(const char* path) {
    if (!path) return syntra_file_read_error("File.readText requires a path");
    FILE* f = fopen(path, "rb");
    if (!f) {
        char msg[512];
        snprintf(msg, sizeof(msg), "File.readText could not open '%s': %s", path, strerror(errno));
        syntra_set_typed_error("IoError", "E_IO_OPEN", msg);
        return NULL;
    }
    if (fseek(f, 0, SEEK_END) != 0) {
        fclose(f);
        return syntra_file_read_error("File.readText could not seek to the end of the file");
    }
    long sz = ftell(f);
    if (sz < 0 || (uintmax_t)sz > (uintmax_t)SIZE_MAX - 1) {
        fclose(f);
        return syntra_file_read_error("File.readText could not determine a safe file size");
    }
    if (fseek(f, 0, SEEK_SET) != 0) {
        fclose(f);
        return syntra_file_read_error("File.readText could not seek to the start of the file");
    }
    char* buf = (char*)malloc((size_t)sz + 1);
    if (!buf) {
        fclose(f);
        return syntra_file_read_error("File.readText could not allocate the file buffer");
    }
    size_t read_bytes = fread(buf, 1, (size_t)sz, f);
    if (read_bytes != (size_t)sz || ferror(f)) {
        free(buf);
        fclose(f);
        return syntra_file_read_error("File.readText failed while reading the file");
    }
    if (memchr(buf, '\0', read_bytes) != NULL) {
        free(buf);
        fclose(f);
        return syntra_file_read_error("File.readText cannot represent embedded NUL bytes");
    }
    if (!syntra_file_bytes_are_utf8((const unsigned char*)buf, read_bytes)) {
        free(buf);
        fclose(f);
        return syntra_file_read_error("File.readText encountered invalid UTF-8");
    }
    buf[read_bytes] = '\0';
    fclose(f);
    return syntra_owned_string_register(buf);
}

int64_t syntra_file_write_text(const char* path, const char* content) {
    if (!path) return 0;
    FILE* f = fopen(path, "wb");
    if (!f) return 0;
    if (content) {
        size_t len = strlen(content);
        if (len > 0) {
            size_t written = fwrite(content, 1, len, f);
            fclose(f);
            return written == len ? 1 : 0;
        }
    }
    fclose(f);
    return 1;
}

int64_t syntra_file_append_text(const char* path, const char* content) {
    if (!path) return 0;
    FILE* f = fopen(path, "ab");
    if (!f) return 0;
    if (content) {
        size_t len = strlen(content);
        if (len > 0) {
            size_t written = fwrite(content, 1, len, f);
            fclose(f);
            return written == len ? 1 : 0;
        }
    }
    fclose(f);
    return 1;
}

int64_t syntra_file_delete(const char* path) {
    if (!path) return 0;
    return remove(path) == 0 ? 1 : 0;
}

int64_t syntra_file_size(const char* path) {
    if (!path) return -1;
    FILE* f = fopen(path, "rb");
    if (!f) return -1;
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fclose(f);
    return (int64_t)sz;
}

void* syntra_file_read_lines(const char* path) {
    char* text = syntra_file_read_text(path);
    if (!text) return syntra_alloc_array(0);
    void* arr = syntra_str_split(text, "\n");
    if (syntra_owned_string_forget(text)) free(text);
    return arr;
}

void* syntra_file_read_bytes(const char* path) {
    if (!path || path[0] == '\0') {
        syntra_set_error("File.readBytes requires a non-empty path");
        return syntra_alloc_array(0);
    }
    FILE* f = fopen(path, "rb");
    if (!f) {
        char msg[512];
        snprintf(msg, sizeof(msg), "File.readBytes failed to open file '%s': %s", path, strerror(errno));
        syntra_set_typed_error("IoError", "E_IO_OPEN", msg);
        return syntra_alloc_array(0);
    }
    if (fseek(f, 0, SEEK_END) != 0) {
        fclose(f);
        syntra_set_error("File.readBytes seek failed");
        return syntra_alloc_array(0);
    }
    long sz = ftell(f);
    if (sz < 0 || (uint64_t)sz > (uint64_t)(64u * 1024u * 1024u)) {
        fclose(f);
        syntra_set_error("File.readBytes exceeds 64 MiB limit or failed to determine size");
        return syntra_alloc_array(0);
    }
    rewind(f);
    size_t len = (size_t)sz;
    unsigned char* buf = len > 0 ? (unsigned char*)malloc(len) : NULL;
    if (len > 0 && !buf) {
        fclose(f);
        syntra_set_error("File.readBytes allocation failed");
        return syntra_alloc_array(0);
    }
    size_t got = len > 0 ? fread(buf, 1, len, f) : 0;
    int had_err = ferror(f);
    fclose(f);
    if (had_err || got != len) {
        free(buf);
        syntra_set_error("File.readBytes read failed");
        return syntra_alloc_array(0);
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)len);
    if (arr && arr->elements) {
        for (size_t i = 0; i < len; i++) {
            arr->elements[i] = (int64_t)buf[i];
        }
    }
    free(buf);
    return arr ? (void*)arr : syntra_alloc_array(0);
}

int64_t syntra_file_write_bytes(const char* path, void* arr_ptr) {
    if (!path || path[0] == '\0' || !arr_ptr) {
        syntra_set_error("File.writeBytes requires a valid path and byte array");
        return 0;
    }
    syntra_array_t* arr = (syntra_array_t*)arr_ptr;
    if (arr->length < 0 || (uint64_t)arr->length > (uint64_t)(64u * 1024u * 1024u)) {
        syntra_set_error("File.writeBytes exceeds 64 MiB limit");
        return 0;
    }
    size_t len = (size_t)arr->length;
    unsigned char* buf = len > 0 ? (unsigned char*)malloc(len) : NULL;
    if (len > 0 && !buf) {
        syntra_set_error("File.writeBytes allocation failed");
        return 0;
    }
    for (size_t i = 0; i < len; i++) {
        buf[i] = (unsigned char)(arr->elements[i] & 0xFF);
    }
    FILE* f = fopen(path, "wb");
    if (!f) {
        free(buf);
        char msg[512];
        snprintf(msg, sizeof(msg), "File.writeBytes failed to open file '%s': %s", path, strerror(errno));
        syntra_set_typed_error("IoError", "E_IO_OPEN", msg);
        return 0;
    }
    size_t wrote = len > 0 ? fwrite(buf, 1, len, f) : 0;
    int close_rc = fclose(f);
    free(buf);
    if (wrote != len || close_rc != 0) {
        syntra_set_error("File.writeBytes write failed");
        return 0;
    }
    return 1;
}

int64_t syntra_file_is_file(const char* path) {
    if (!path || path[0] == '\0') return 0;
    struct stat st;
    if (stat(path, &st) != 0) return 0;
    return S_ISREG(st.st_mode) ? 1 : 0;
}

int64_t syntra_file_is_dir(const char* path) {
    if (!path || path[0] == '\0') return 0;
    struct stat st;
    if (stat(path, &st) != 0) return 0;
    return S_ISDIR(st.st_mode) ? 1 : 0;
}

int64_t syntra_file_modified_ms(const char* path) {
    if (!path || path[0] == '\0') return -1;
    struct stat st;
    if (stat(path, &st) != 0) return -1;
    return (int64_t)st.st_mtime * INT64_C(1000);
}

int64_t syntra_dir_exists(const char* path) {
    return syntra_file_is_dir(path);
}

int64_t syntra_dir_create(const char* path) {
    if (!path || path[0] == '\0') {
        syntra_set_error("Dir.create requires a non-empty path");
        return 0;
    }
    size_t len = strlen(path);
    if (len >= 4096) {
        syntra_set_error("Dir.create path too long");
        return 0;
    }
    char tmp[4096];
    memcpy(tmp, path, len + 1);
    while (len > 1 && (tmp[len - 1] == '/' || tmp[len - 1] == '\\')) {
        tmp[--len] = '\0';
    }
    for (size_t i = 1; i < len; i++) {
        if (tmp[i] == '/' || tmp[i] == '\\') {
            char saved = tmp[i];
            tmp[i] = '\0';
#ifdef _WIN32
            (void)_mkdir(tmp);
#else
            (void)mkdir(tmp, 0755);
#endif
            tmp[i] = saved;
        }
    }
#ifdef _WIN32
    int rc = _mkdir(tmp);
#else
    int rc = mkdir(tmp, 0755);
#endif
    if (rc != 0 && errno != EEXIST) {
        char msg[512];
        snprintf(msg, sizeof(msg), "Dir.create failed for '%s': %s", path, strerror(errno));
        syntra_set_typed_error("IoError", "E_IO_MKDIR", msg);
        return 0;
    }
    return syntra_file_is_dir(tmp);
}

static int syntra_cstr_cmp(const void* a, const void* b) {
    const char* sa = *(const char* const*)a;
    const char* sb = *(const char* const*)b;
    return strcmp(sa, sb);
}

void* syntra_dir_list(const char* path) {
    if (!path || path[0] == '\0') {
        syntra_set_error("Dir.list requires a non-empty path");
        return syntra_alloc_array(0);
    }
#ifdef _WIN32
    DWORD attrs = GetFileAttributesA(path);
    if (attrs == INVALID_FILE_ATTRIBUTES || (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        syntra_set_error("Dir.list failed to open directory");
        return syntra_alloc_array(0);
    }
    size_t plen = strlen(path);
    if (plen > 32000u) {
        syntra_set_error("Dir.list path too long");
        return syntra_alloc_array(0);
    }
    char* pattern = (char*)malloc(plen + 3u);
    if (!pattern) {
        syntra_set_error("Dir.list allocation failed");
        return syntra_alloc_array(0);
    }
    memcpy(pattern, path, plen);
    if (path[plen - 1u] == '/' || path[plen - 1u] == '\\') {
        pattern[plen] = '*';
        pattern[plen + 1u] = '\0';
    } else {
        pattern[plen] = '\\';
        pattern[plen + 1u] = '*';
        pattern[plen + 2u] = '\0';
    }
    WIN32_FIND_DATAA ffd;
    HANDLE hfind = FindFirstFileA(pattern, &ffd);
    free(pattern);
    if (hfind == INVALID_HANDLE_VALUE) {
        if (GetLastError() == ERROR_FILE_NOT_FOUND) {
            return syntra_alloc_array(0);
        }
        syntra_set_error("Dir.list failed to open directory");
        return syntra_alloc_array(0);
    }
    size_t cap = 32, count = 0;
    char** names = (char**)malloc(cap * sizeof(char*));
    if (!names) {
        FindClose(hfind);
        syntra_set_error("Dir.list allocation failed");
        return syntra_alloc_array(0);
    }
    do {
        if (strcmp(ffd.cFileName, ".") == 0 || strcmp(ffd.cFileName, "..") == 0) continue;
        if (count == cap) {
            size_t next_cap = cap * 2u;
            char** grown = (char**)realloc(names, next_cap * sizeof(char*));
            if (!grown) break;
            names = grown;
            cap = next_cap;
        }
        char* copy = strdup(ffd.cFileName);
        if (!copy) break;
        names[count++] = copy;
    } while (FindNextFileA(hfind, &ffd) != 0);
    FindClose(hfind);
    if (count > 1) {
        qsort(names, count, sizeof(char*), syntra_cstr_cmp);
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)count);
    for (size_t i = 0; i < count; i++) {
        if (arr && arr->elements) {
            arr->elements[i] = (int64_t)(uintptr_t)syntra_owned_string_register(names[i]);
        } else {
            free(names[i]);
        }
    }
    free(names);
    return arr ? (void*)arr : syntra_alloc_array(0);
#else
    DIR* dir = opendir(path);
    if (!dir) {
        char msg[512];
        snprintf(msg, sizeof(msg), "Dir.list failed to open directory '%s': %s", path, strerror(errno));
        syntra_set_typed_error("IoError", "E_IO_OPENDIR", msg);
        return syntra_alloc_array(0);
    }
    size_t cap = 32, count = 0;
    char** names = (char**)malloc(cap * sizeof(char*));
    if (!names) {
        closedir(dir);
        syntra_set_error("Dir.list allocation failed");
        return syntra_alloc_array(0);
    }
    struct dirent* ent;
    while ((ent = readdir(dir)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        if (count == cap) {
            size_t next_cap = cap * 2u;
            char** grown = (char**)realloc(names, next_cap * sizeof(char*));
            if (!grown) break;
            names = grown;
            cap = next_cap;
        }
        char* copy = strdup(ent->d_name);
        if (!copy) break;
        names[count++] = copy;
    }
    closedir(dir);
    if (count > 1) {
        qsort(names, count, sizeof(char*), syntra_cstr_cmp);
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)count);
    for (size_t i = 0; i < count; i++) {
        if (arr && arr->elements) {
            arr->elements[i] = (int64_t)(uintptr_t)syntra_owned_string_register(names[i]);
        } else {
            free(names[i]);
        }
    }
    free(names);
    return arr ? (void*)arr : syntra_alloc_array(0);
#endif
}

int64_t syntra_dir_remove(const char* path) {
    if (!path || path[0] == '\0') return 0;
#ifdef _WIN32
    return (_rmdir(path) == 0) ? 1 : 0;
#else
    return (rmdir(path) == 0) ? 1 : 0;
#endif
}

static volatile sig_atomic_t g_syntra_shutdown_requested = 0;

static void syntra_shutdown_signal_handler(int sig) {
    (void)sig;
    g_syntra_shutdown_requested = 1;
}

void syntra_signal_trap_shutdown(void) {
#ifdef _WIN32
    signal(SIGINT, syntra_shutdown_signal_handler);
    signal(SIGTERM, syntra_shutdown_signal_handler);
#else
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = syntra_shutdown_signal_handler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = 0;
    (void)sigaction(SIGINT, &sa, NULL);
    (void)sigaction(SIGTERM, &sa, NULL);
#endif
}

int64_t syntra_signal_should_shutdown(void) {
    return g_syntra_shutdown_requested ? 1 : 0;
}

void syntra_signal_reset(void) {
    g_syntra_shutdown_requested = 0;
}

// Built-in class File runtime bindings (GC-managed to prevent leaks)
void* File_new(const char* path) {
    char** obj = (char**)syntra_alloc((int64_t)sizeof(char*));
    if (obj) {
        char* dup = path ? strdup(path) : strdup("");
        *obj = dup ? syntra_owned_string_register(dup) : (char*)"";
    }
    return obj;
}

char* File_readText(void* this_ptr) {
    if (!this_ptr) return syntra_file_read_error("File.readText requires a valid File object");
    const char* path = *(const char**)this_ptr;
    return syntra_file_read_text(path);
}

int64_t File_writeText(void* this_ptr, const char* content) {
    if (!this_ptr) return 0;
    const char* path = *(const char**)this_ptr;
    return syntra_file_write_text(path, content);
}

int64_t File_appendText(void* this_ptr, const char* content) {
    if (!this_ptr) return 0;
    const char* path = *(const char**)this_ptr;
    return syntra_file_append_text(path, content);
}

int64_t File_exists(void* this_ptr) {
    if (!this_ptr) return 0;
    const char* path = *(const char**)this_ptr;
    return syntra_file_exists(path);
}

int64_t File_delete(void* this_ptr) {
    if (!this_ptr) return 0;
    const char* path = *(const char**)this_ptr;
    return syntra_file_delete(path);
}

int64_t File_size(void* this_ptr) {
    if (!this_ptr) return -1;
    const char* path = *(const char**)this_ptr;
    return syntra_file_size(path);
}

char* File_getPath(void* this_ptr) {
    if (!this_ptr) return syntra_owned_string_register(strdup(""));
    const char* path = *(const char**)this_ptr;
    return syntra_owned_string_register(path ? strdup(path) : strdup(""));
}

void* File_readLines(void* this_ptr) {
    if (!this_ptr) {
        syntra_set_error("File.readLines requires a valid File object");
        return syntra_alloc_array(0);
    }
    const char* path = *(const char**)this_ptr;
    return syntra_file_read_lines(path);
}

// CLI Arguments capture
static int g_syntra_argc = 0;
static char** g_syntra_argv = NULL;

#if defined(_MSC_VER) && !defined(__clang__)
static void __cdecl syntra_capture_cli_args_win(void) {
    g_syntra_argc = __argc;
    g_syntra_argv = __argv;
    if (_fileno(stdout) >= 0) (void)_setmode(_fileno(stdout), _O_BINARY);
    if (_fileno(stderr) >= 0) (void)_setmode(_fileno(stderr), _O_BINARY);
    syntra_gc_init_stack_base();
}
#pragma section(".CRT$XCU", read)
__declspec(allocate(".CRT$XCU")) void (__cdecl *syntra_capture_cli_args_ctor)(void) = syntra_capture_cli_args_win;
#elif defined(_WIN32)
__attribute__((constructor))
static void syntra_capture_cli_args(void) {
    g_syntra_argc = __argc;
    g_syntra_argv = __argv;
    if (_fileno(stdout) >= 0) (void)_setmode(_fileno(stdout), _O_BINARY);
    if (_fileno(stderr) >= 0) (void)_setmode(_fileno(stderr), _O_BINARY);
    syntra_gc_init_stack_base();
}
#else
__attribute__((constructor))
static void syntra_capture_cli_args(int argc, char** argv) {
    g_syntra_argc = argc;
    g_syntra_argv = argv;
    syntra_gc_init_stack_base();
}
#endif

void* syntra_system_args(void) {
    if (g_syntra_argc <= 1 || !g_syntra_argv) {
        return syntra_alloc_array(0);
    }
    int64_t count = (int64_t)(g_syntra_argc - 1);
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array(count);
    if (!arr) return NULL;
    for (int64_t i = 0; i < count; i++) {
        arr->elements[i] = (int64_t)syntra_owned_string_register(strdup(g_syntra_argv[i + 1]));
    }
    return arr;
}

void syntra_system_exit(int64_t code) {
    exit((int)code);
}

int64_t syntra_system_exec(const char* cmd) {
    if (!cmd) return -1;
    syntra_gc_safe_region_enter();
    int status = system(cmd);
    syntra_gc_safe_region_exit();
    if (status == -1) return -1;
#if !defined(_WIN32)
    if (WIFEXITED(status)) return (int64_t)WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return (int64_t)(128 + WTERMSIG(status));
#endif
    return (int64_t)status;
}

int64_t syntra_system_exec_args(const char* program, void* arguments_ptr) {
    if (!program || !*program || !arguments_ptr) {
        syntra_set_error("System.execArgs requires a program and string[] arguments");
        return -1;
    }
    syntra_array_t* arguments = (syntra_array_t*)arguments_ptr;
    if (arguments->length < 0 || arguments->length > 4096) {
        syntra_set_error("System.execArgs argument count exceeds the 4096 item limit");
        return -1;
    }
    size_t count = (size_t)arguments->length;
    if (count > (SIZE_MAX / sizeof(char*)) - 2) {
        syntra_set_error("System.execArgs argument list is too large");
        return -1;
    }
    char** argv = (char**)calloc(count + 2, sizeof(char*));
    if (!argv) {
        syntra_set_error("System.execArgs could not allocate the argument vector");
        return -1;
    }
    argv[0] = (char*)program;
    for (size_t i = 0; i < count; i++) {
        const char* value = (const char*)(intptr_t)arguments->elements[i];
        if (!value) {
            free(argv);
            syntra_set_error("System.execArgs received a null argument");
            return -1;
        }
        argv[i + 1] = (char*)value;
    }
    argv[count + 1] = NULL;

#ifdef _WIN32
    intptr_t result = _spawnvp(_P_WAIT, program, (const char* const*)argv);
    free(argv);
    if (result == -1) {
        syntra_set_error("System.execArgs could not start the requested program");
        return -1;
    }
    return (int64_t)result;
#else
    extern char** environ;
    pid_t child = 0;
    int spawn_error = posix_spawnp(&child, program, NULL, NULL, argv, environ);
    free(argv);
    if (spawn_error != 0) {
        syntra_set_error("System.execArgs could not start the requested program");
        return -1;
    }
    int status = 0;
    pid_t waited;
    do {
        waited = waitpid(child, &status, 0);
    } while (waited < 0 && errno == EINTR);
    if (waited < 0) {
        syntra_set_error("System.execArgs could not collect the child process status");
        return -1;
    }
    if (WIFEXITED(status)) return (int64_t)WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return (int64_t)(128 + WTERMSIG(status));
    return -1;
#endif
}

char* syntra_string_from_char_code(int64_t code) {
    if (code < 0 || code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF)) {
        syntra_set_error("String.fromCharCode expects a Unicode scalar value");
        return syntra_owned_string_register(strdup(""));
    }
    size_t length = code <= 0x7F ? 1 : (code <= 0x7FF ? 2 : (code <= 0xFFFF ? 3 : 4));
    char* s = (char*)malloc(length + 1);
    if (!s) {
        syntra_set_error("String.fromCharCode allocation failed");
        return syntra_owned_string_register(strdup(""));
    }
    if (length == 1) {
        s[0] = (char)code;
    } else if (length == 2) {
        s[0] = (char)(0xC0 | (code >> 6));
        s[1] = (char)(0x80 | (code & 0x3F));
    } else if (length == 3) {
        s[0] = (char)(0xE0 | (code >> 12));
        s[1] = (char)(0x80 | ((code >> 6) & 0x3F));
        s[2] = (char)(0x80 | (code & 0x3F));
    } else {
        s[0] = (char)(0xF0 | (code >> 18));
        s[1] = (char)(0x80 | ((code >> 12) & 0x3F));
        s[2] = (char)(0x80 | ((code >> 6) & 0x3F));
        s[3] = (char)(0x80 | (code & 0x3F));
    }
    s[length] = '\0';
    return syntra_owned_string_register(s);
}

char* syntra_system_getenv(const char* key) {
    if (!key) return syntra_owned_string_register(strdup(""));
    char* val = getenv(key);
    return syntra_owned_string_register(val ? strdup(val) : strdup(""));
}

char* syntra_system_getenv_or_null(const char* key) {
    if (!key) return NULL;
    char* val = getenv(key);
    return val ? syntra_owned_string_register(strdup(val)) : NULL;
}

char* syntra_system_arch(void) {
#if defined(__aarch64__) || defined(_M_ARM64)
    return syntra_owned_string_register(strdup("aarch64"));
#elif defined(__x86_64__) || defined(_M_X64)
    return syntra_owned_string_register(strdup("x86_64"));
#elif defined(__arm__)
    return syntra_owned_string_register(strdup("arm"));
#elif defined(__i386__) || defined(_M_IX86)
    return syntra_owned_string_register(strdup("x86"));
#else
    return syntra_owned_string_register(strdup("unknown"));
#endif
}

#ifdef _WIN32
#include <windows.h>
int64_t syntra_system_time_ms(void) {
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    ULARGE_INTEGER uli;
    uli.LowPart = ft.dwLowDateTime;
    uli.HighPart = ft.dwHighDateTime;
    return (int64_t)((uli.QuadPart - 116444736000000000ULL) / 10000ULL);
}
#else
#include <sys/time.h>
int64_t syntra_system_time_ms(void) {
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return ((int64_t)tv.tv_sec) * 1000 + ((int64_t)tv.tv_usec) / 1000;
}
#endif

int64_t syntra_system_monotonic_ms(void) {
#ifdef _WIN32
    LARGE_INTEGER counter;
    LARGE_INTEGER frequency;
    if (!QueryPerformanceCounter(&counter) ||
        !QueryPerformanceFrequency(&frequency) || frequency.QuadPart <= 0 ||
        counter.QuadPart < 0) {
        syntra_set_error("monotonic clock query failed");
        return 0;
    }
    uint64_t ticks = (uint64_t)counter.QuadPart;
    uint64_t rate = (uint64_t)frequency.QuadPart;
    uint64_t whole_seconds = ticks / rate;
    if (whole_seconds > (uint64_t)INT64_MAX / 1000U) {
        syntra_set_error("monotonic clock value is out of range");
        return 0;
    }
    uint64_t remainder_ms = (uint64_t)(((long double)(ticks % rate) * 1000.0L) / (long double)rate);
    return (int64_t)(whole_seconds * 1000U + remainder_ms);
#elif defined(__APPLE__)
    mach_timebase_info_data_t timebase;
    if (mach_timebase_info(&timebase) != KERN_SUCCESS || timebase.denom == 0) {
        syntra_set_error("monotonic clock query failed");
        return 0;
    }
    uint64_t ticks = mach_absolute_time();
    __uint128_t nanoseconds = ((__uint128_t)ticks * timebase.numer) / timebase.denom;
    __uint128_t milliseconds = nanoseconds / 1000000U;
    if (milliseconds > INT64_MAX) {
        syntra_set_error("monotonic clock value is out of range");
        return 0;
    }
    return (int64_t)milliseconds;
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0 || ts.tv_sec < 0) {
        syntra_set_error("monotonic clock query failed");
        return 0;
    }
    if ((uint64_t)ts.tv_sec > (uint64_t)INT64_MAX / 1000U) {
        syntra_set_error("monotonic clock value is out of range");
        return 0;
    }
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
#endif
}

// Error handling runtime (implemented after RTTI & class layout subsystem)
static __thread char* g_syntra_last_error = NULL;
static __thread int tl_in_error_alloc = 0;

static inline void* syntra_tl_get_active_error(void) {
    return tl_gc_thread ? tl_gc_thread->active_error : tl_fallback_active_error;
}

static inline void syntra_tl_set_active_error(void* err) {
    if (tl_gc_thread) {
        tl_gc_thread->active_error = err;
    } else {
        tl_fallback_active_error = err;
    }
}

void syntra_array_set_len(void* array_ptr, int64_t len) {
    if (!array_ptr) {
        syntra_set_error("cannot set the length of a null array");
        return;
    }
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (len < 0 || len > SYNTRA_ARRAY_MAX_ELEMENTS) {
        syntra_set_error("array length is outside the supported range");
        return;
    }
    if (!syntra_array_reserve(arr, len)) return;
    arr->length = len;
}

// Map Runtime Subsystem — Resizing Open-Addressed Hash Table with SSO
#define SYNTRA_MAP_INLINE_CAP 8
#define SYNTRA_MAP_SSO_LEN 24
#define SYNTRA_MAP_SSO_VAL_LEN 32
#define SYNTRA_MAP_POOL_CAP 8
#define SYNTRA_MAP_SLOT_EMPTY 0
#define SYNTRA_MAP_SLOT_OCCUPIED 1
#define SYNTRA_MAP_SLOT_TOMBSTONE 2

typedef struct syntra_map_entry {
    uint64_t hash;
    char* key;
    int64_t value;
    int val_type; // 0 = integer, 1 = string, 2 = owned map, 3 = bool, 4 = null, 5 = float, 6 = borrowed reference
    uint8_t state;
    uint8_t key_heap;
    uint8_t val_inline;
    uint8_t val_owned_dup;
    uint16_t key_len; // exact length when < 0xFFFF, else 0xFFFF
    char inline_key[SYNTRA_MAP_SSO_LEN];
    char inline_val[SYNTRA_MAP_SSO_VAL_LEN];
} syntra_map_entry_t;

#define SYNTRA_MAP_REGISTRY_BUCKETS 1024

typedef struct syntra_map {
    int64_t size;
    int64_t capacity;
    int64_t tombstones;
    syntra_map_entry_t* entries;
    uint64_t mutation_gen;
    uint32_t magic;
    uint8_t json_owned;
    uint8_t uses_heap_entries;
    uint8_t gc_marked;
    struct syntra_map* registry_prev;
    struct syntra_map* registry_next;
    struct syntra_map* bucket_next;
    syntra_map_entry_t inline_entries[SYNTRA_MAP_INLINE_CAP];
} syntra_map_t;

#define SYNTRA_MAP_MAGIC UINT32_C(0x53594D50)

typedef struct syntra_json_array_meta {
    syntra_array_t* arr;
    uint8_t* elem_types;
    size_t count;
    struct syntra_json_array_meta* next;
} syntra_json_array_meta_t;

static pthread_mutex_t g_heap_map_registry_lock = PTHREAD_MUTEX_INITIALIZER;
static syntra_map_t* g_heap_map_registry = NULL;
static syntra_map_t* g_heap_map_buckets[SYNTRA_MAP_REGISTRY_BUCKETS];
static syntra_json_array_meta_t* g_json_array_meta_registry = NULL;
static __thread syntra_map_t* tl_map_pool[SYNTRA_MAP_POOL_CAP];
static __thread int tl_map_pool_count = 0;
static __thread const syntra_map_t* tl_last_map = NULL;
static __thread const char* tl_last_map_key = NULL;
static __thread char tl_last_map_key_buf[32];
static __thread size_t tl_last_map_key_len = 0;
static __thread int64_t tl_last_map_val = 0;
static __thread uint64_t tl_last_map_gen = 0;
static __thread uint64_t tl_last_map_epoch = 0;
static __thread uint64_t tl_last_map_str_epoch = 0;

static inline size_t syntra_map_registry_bucket(const void* value) {
    uintptr_t key = (uintptr_t)value >> 4;
    key ^= key >> 11;
    key ^= key >> 21;
    return (size_t)(key & (SYNTRA_MAP_REGISTRY_BUCKETS - 1));
}

static inline syntra_map_t** syntra_map_bucket_link_locked(const void* value) {
    syntra_map_t** link = &g_heap_map_buckets[syntra_map_registry_bucket(value)];
    while (*link && (const void*)(*link) != value) {
        link = &(*link)->bucket_next;
    }
    return link;
}

static inline uint64_t syntra_hash_str_len(const char* str, size_t* out_len) {
    if (!str) {
        if (out_len) *out_len = 0;
        return 0;
    }
    uint64_t h = UINT64_C(14695981039346656037);
    const unsigned char* p = (const unsigned char*)str;
    while (*p) {
        h ^= (uint64_t)(*p++);
        h *= UINT64_C(1099511628211);
    }
    h ^= h >> 33;
    h *= UINT64_C(0xff51afd7ed558ccd);
    h ^= h >> 33;
    if (out_len) *out_len = (size_t)(p - (const unsigned char*)str);
    return h;
}

static inline int syntra_map_key_equals(
    const syntra_map_entry_t* e,
    uint64_t hash,
    const char* key,
    size_t klen
) {
    if (e->hash != hash) return 0;
    if (klen < 0xFFFFu) {
        if ((size_t)e->key_len != klen) return 0;
        return memcmp(e->key, key, klen) == 0;
    }
    if (e->key_len != 0xFFFFu) return 0;
    return strcmp(e->key, key) == 0;
}

void syntra_map_clear(void* map_ptr);
int syntra_try_free_pooled_map(void* ptr);
static void syntra_map_release_owned_value(int64_t value, int val_type);

static void syntra_json_array_meta_register(
    syntra_array_t* arr,
    uint8_t* elem_types,
    size_t count
) {
    if (!arr) return;
    syntra_json_array_meta_t* meta =
        (syntra_json_array_meta_t*)malloc(sizeof(syntra_json_array_meta_t));
    if (!meta) return;
    meta->arr = arr;
    meta->elem_types = elem_types;
    meta->count = count;
    SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
    meta->next = g_json_array_meta_registry;
    g_json_array_meta_registry = meta;
    SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
}

static void syntra_gc_map_registry_lock_if_mt(void) {
    pthread_mutex_lock(&g_heap_map_registry_lock);
}

static void syntra_gc_map_registry_unlock_if_mt(void) {
    pthread_mutex_unlock(&g_heap_map_registry_lock);
}

static const syntra_json_array_meta_t* syntra_json_array_meta_find_locked(
    const syntra_array_t* arr
) {
    for (const syntra_json_array_meta_t* cur = g_json_array_meta_registry; cur; cur = cur->next) {
        if (cur->arr == arr) return cur;
    }
    return NULL;
}

static syntra_json_array_meta_t* syntra_json_array_meta_take(const syntra_array_t* arr) {
    if (!arr) return NULL;
    SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
    syntra_json_array_meta_t** link = &g_json_array_meta_registry;
    while (*link && (*link)->arr != arr) link = &(*link)->next;
    syntra_json_array_meta_t* found = *link;
    if (found) *link = found->next;
    SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
    return found;
}

static void syntra_json_array_meta_free_for_ptr(const void* arr_ptr) {
    if (!arr_ptr) return;
    syntra_json_array_meta_t* meta = syntra_json_array_meta_take((const syntra_array_t*)arr_ptr);
    if (meta) {
        free(meta->elem_types);
        free(meta);
    }
}

static int syntra_is_registered_map(const void* ptr, int* out_json_owned) {
    if (!ptr) return 0;
    SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
    syntra_map_t* found = *syntra_map_bucket_link_locked(ptr);
    int owned = (found && found->json_owned) ? 1 : 0;
    SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
    if (out_json_owned) *out_json_owned = owned;
    return found != NULL ? 1 : 0;
}

static void syntra_gc_enqueue_ptr(uintptr_t ptr);

static int syntra_gc_try_mark_map_locked(uintptr_t ptr) {
    syntra_map_t* map = *syntra_map_bucket_link_locked((const void*)ptr);
    if (!map || map->magic != SYNTRA_MAP_MAGIC) return 0;
    if (map->gc_marked != 0) return 1;
    map->gc_marked = 1; // gray (marked, awaiting child scan)
    return 2;
}

static void syntra_gc_scan_map_entries_locked(syntra_map_t* map) {
    map->gc_marked = 2; // black (scanned)
    if (map->entries && map->capacity > 0) {
        for (int64_t i = 0; i < map->capacity; i++) {
            const syntra_map_entry_t* e = &map->entries[i];
            if (e->state != SYNTRA_MAP_SLOT_OCCUPIED) continue;
            if (!e->val_inline && !e->val_owned_dup && e->value != 0) {
                if (e->val_type == 1 || e->val_type == 2 || e->val_type == 6
                    || e->val_type == 7 || e->val_type >= 100) {
                    syntra_gc_enqueue_ptr((uintptr_t)e->value);
                }
            }
        }
    }
}

static int syntra_gc_scan_map_if_gray_locked(uintptr_t ptr) {
    syntra_map_t* map = *syntra_map_bucket_link_locked((const void*)ptr);
    if (!map || map->magic != SYNTRA_MAP_MAGIC || map->gc_marked != 1) return 0;
    syntra_gc_scan_map_entries_locked(map);
    return 1;
}

static void syntra_gc_collect_map_spans_locked(void) {
    for (syntra_map_t* map = g_heap_map_registry; map; map = map->registry_next) {
        if (map->magic != SYNTRA_MAP_MAGIC) continue;
        uintptr_t base = (uintptr_t)map;
        syntra_gc_span_push_locked(base, base + sizeof(syntra_map_t), map, SYNTRA_SPAN_MAP);
        if (map->uses_heap_entries && map->entries && map->capacity > 0) {
            uintptr_t es = (uintptr_t)map->entries;
            syntra_gc_span_push_locked(
                es,
                es + (size_t)map->capacity * sizeof(syntra_map_entry_t),
                map,
                SYNTRA_SPAN_MAP
            );
        }
    }
}

static void syntra_gc_drain_tl_map_pool(void) {
    while (tl_map_pool_count > 0) {
        syntra_map_t* m = tl_map_pool[--tl_map_pool_count];
        tl_map_pool[tl_map_pool_count] = NULL;
        if (m) free(m);
    }
    tl_last_map = NULL;
    tl_last_map_key = NULL;
}

static void syntra_gc_rescan_gray_maps_locked(void) {
    for (syntra_map_t* map = g_heap_map_registry; map; map = map->registry_next) {
        if (map->gc_marked == 1) {
            syntra_gc_scan_map_entries_locked(map);
        }
    }
}

static syntra_map_t* syntra_gc_sweep_maps_locked(size_t* out_freed_bytes, size_t* out_freed_count) {
    syntra_map_t* dead = NULL;
    size_t freed_bytes = 0;
    size_t freed_count = 0;
    syntra_map_t* cur = g_heap_map_registry;
    while (cur) {
        syntra_map_t* next = cur->registry_next;
        if (!cur->gc_marked) {
            if (cur->registry_prev) {
                cur->registry_prev->registry_next = next;
            } else {
                g_heap_map_registry = next;
            }
            if (next) {
                next->registry_prev = cur->registry_prev;
            }
            syntra_map_t** blink = syntra_map_bucket_link_locked(cur);
            if (*blink == cur) {
                *blink = cur->bucket_next;
            }
            cur->bucket_next = NULL;
            cur->registry_prev = NULL;
            cur->registry_next = dead;
            dead = cur;
            size_t mbytes = sizeof(syntra_map_t)
                + (cur->uses_heap_entries && cur->capacity > 0
                    ? (size_t)cur->capacity * sizeof(syntra_map_entry_t)
                    : 0);
            freed_bytes += mbytes;
            freed_count++;
        } else {
            cur->gc_marked = 0;
        }
        cur = next;
    }
    if (freed_count > 0) {
        if (syntra_is_multithreaded()) {
            __atomic_add_fetch(&g_gc_map_sweep_epoch, 1, __ATOMIC_RELEASE);
        } else {
            g_gc_map_sweep_epoch++;
        }
    }
    if (out_freed_bytes) *out_freed_bytes = freed_bytes;
    if (out_freed_count) *out_freed_count = freed_count;
    return dead;
}

static void syntra_map_sweep_release_deferred(syntra_map_t* dead_list) {
    while (dead_list) {
        syntra_map_t* map = dead_list;
        dead_list = map->registry_next;
        map->registry_next = NULL;
        if (tl_last_map == map) {
            tl_last_map = NULL;
            tl_last_map_key = NULL;
        }
        if (map->entries && map->capacity > 0) {
            for (int64_t i = 0; i < map->capacity; i++) {
                syntra_map_entry_t* e = &map->entries[i];
                if (e->state != SYNTRA_MAP_SLOT_OCCUPIED) continue;
                if (e->key_heap && e->key) {
                    free(e->key);
                }
                if (!e->val_inline && e->val_owned_dup && e->value != 0) {
                    free((void*)e->value);
                }
            }
        }
        if (map->uses_heap_entries && map->entries) {
            free(map->entries);
            map->entries = map->inline_entries;
            map->uses_heap_entries = 0;
            map->capacity = SYNTRA_MAP_INLINE_CAP;
        }
        memset(map->inline_entries, 0, sizeof(map->inline_entries));
        map->size = 0;
        map->tombstones = 0;
        map->json_owned = 0;
        map->gc_marked = 0;
        map->mutation_gen++;
        map->magic = 0;
        if (tl_map_pool_count < SYNTRA_MAP_POOL_CAP) {
            tl_map_pool[tl_map_pool_count++] = map;
        } else {
            free(map);
        }
    }
}

static void syntra_map_release_owned_value(int64_t value, int val_type) {
    if (val_type == 1) {
        syntra_str_hdr_t* string_header = syntra_string_registry_take((const char*)value);
        if (string_header) {
            if (!syntra_str_pool_push(string_header)) {
                string_header->magic = 0;
                free(string_header);
            }
            return;
        }
        if (syntra_owned_string_release((void*)value)) return;
        free((void*)value);
    } else if (val_type == 2) {
        int json_owned = 0;
        if (syntra_is_registered_map((const void*)value, &json_owned) && json_owned) {
            syntra_try_free_pooled_map((void*)value);
        }
    } else if (val_type == 7) {
        syntra_array_t* arr = (syntra_array_t*)value;
        syntra_json_array_meta_t* meta = syntra_json_array_meta_take(arr);
        if (meta) {
            size_t bound = (arr && arr->length >= 0 && (size_t)arr->length < meta->count)
                ? (size_t)arr->length
                : meta->count;
            if (arr && arr->elements && meta->elem_types) {
                for (size_t i = 0; i < bound; i++) {
                    syntra_map_release_owned_value(arr->elements[i], (int)meta->elem_types[i]);
                }
            }
            free(meta->elem_types);
            free(meta);
        }
        if (arr) {
            syntra_free(arr);
        }
    }
}

void* syntra_map_new(void) {
    syntra_gc_maybe_collect_for_pressure();
    syntra_map_t* map = NULL;
    if (tl_map_pool_count > 0) {
        map = tl_map_pool[--tl_map_pool_count];
        map->size = 0;
        map->tombstones = 0;
        map->capacity = SYNTRA_MAP_INLINE_CAP;
        map->entries = map->inline_entries;
        map->uses_heap_entries = 0;
        map->json_owned = 0;
        map->gc_marked = 0;
        map->mutation_gen++;
        map->magic = SYNTRA_MAP_MAGIC;
    } else {
        map = (syntra_map_t*)calloc(1, sizeof(syntra_map_t));
        if (!map) {
            syntra_set_error("map allocation failed");
            return NULL;
        }
        map->capacity = SYNTRA_MAP_INLINE_CAP;
        map->entries = map->inline_entries;
        map->uses_heap_entries = 0;
        map->gc_marked = 0;
        map->mutation_gen = 1;
        map->magic = SYNTRA_MAP_MAGIC;
    }
    size_t b = syntra_map_registry_bucket(map);
    SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
    uintptr_t maddr = (uintptr_t)map;
    if (maddr < g_gc_map_min_addr) g_gc_map_min_addr = maddr;
    if (maddr > g_gc_map_max_addr) g_gc_map_max_addr = maddr;
    map->registry_prev = NULL;
    map->registry_next = g_heap_map_registry;
    if (g_heap_map_registry) {
        g_heap_map_registry->registry_prev = map;
    }
    g_heap_map_registry = map;
    map->bucket_next = g_heap_map_buckets[b];
    g_heap_map_buckets[b] = map;
    SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
    syntra_gc_add_map_bytes(sizeof(syntra_map_t), 1);
    return map;
}

static int syntra_try_free_head_map_fast(void* ptr) {
    if (g_heap_map_registry != ptr) return 0;
    return syntra_try_free_pooled_map(ptr);
}

int syntra_try_free_pooled_map(void* ptr) {
    if (!ptr) return 0;
    SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
    syntra_map_t** blink = syntra_map_bucket_link_locked(ptr);
    syntra_map_t* map = *blink;
    if (map) {
        *blink = map->bucket_next;
        map->bucket_next = NULL;
        if (map->registry_prev) {
            map->registry_prev->registry_next = map->registry_next;
        } else {
            g_heap_map_registry = map->registry_next;
        }
        if (map->registry_next) {
            map->registry_next->registry_prev = map->registry_prev;
        }
        map->registry_prev = NULL;
        map->registry_next = NULL;
    }
    SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
    if (!map) return 0;

    size_t freed_bytes = sizeof(syntra_map_t)
        + (map->uses_heap_entries && map->capacity > 0
            ? (size_t)map->capacity * sizeof(syntra_map_entry_t)
            : 0);
    syntra_gc_sub_map_bytes(freed_bytes, 1);

    if (tl_last_map == map) {
        tl_last_map = NULL;
        tl_last_map_key = NULL;
        tl_last_map_key_len = 0;
    }
    syntra_bump_map_epoch();
    map->mutation_gen++;
    syntra_map_clear(map);
    if (map->uses_heap_entries && map->entries) {
        free(map->entries);
        map->entries = map->inline_entries;
        map->uses_heap_entries = 0;
        map->capacity = SYNTRA_MAP_INLINE_CAP;
        memset(map->inline_entries, 0, sizeof(map->inline_entries));
    }
    map->magic = 0;
    map->gc_marked = 0;
    if (tl_map_pool_count < SYNTRA_MAP_POOL_CAP) {
        tl_map_pool[tl_map_pool_count++] = map;
    } else {
        free(map);
    }
    return 1;
}

static inline void syntra_map_release_entry_value(const syntra_map_entry_t* e) {
    if (e->val_inline) return;
    // Only free private val_owned_dup buffers that are never aliased by Syntra user variables.
    // GC-managed strings, nested maps, and JSON arrays are reclaimed safely by GC sweep once unreachable.
    if (e->val_owned_dup && e->value != 0) {
        free((void*)e->value);
    }
}

static int syntra_map_rehash(syntra_map_t* map, int64_t new_cap) {
    if (new_cap < SYNTRA_MAP_INLINE_CAP || (new_cap & (new_cap - 1)) != 0) return 0;
    syntra_map_entry_t* new_entries =
        (syntra_map_entry_t*)calloc((size_t)new_cap, sizeof(syntra_map_entry_t));
    if (!new_entries) {
        syntra_set_error("map resize allocation failed");
        return 0;
    }
    size_t mask = (size_t)(new_cap - 1);
    syntra_map_entry_t* old_entries = map->entries;
    int64_t old_cap = map->capacity;
    for (int64_t i = 0; i < old_cap; i++) {
        syntra_map_entry_t* src = &old_entries[i];
        if (src->state != SYNTRA_MAP_SLOT_OCCUPIED) continue;
        size_t idx = (size_t)src->hash & mask;
        while (new_entries[idx].state == SYNTRA_MAP_SLOT_OCCUPIED) {
            idx = (idx + 1) & mask;
        }
        syntra_map_entry_t* dst = &new_entries[idx];
        dst->hash = src->hash;
        dst->val_type = src->val_type;
        dst->state = SYNTRA_MAP_SLOT_OCCUPIED;
        dst->key_heap = src->key_heap;
        dst->val_inline = src->val_inline;
        dst->val_owned_dup = src->val_owned_dup;
        dst->key_len = src->key_len;
        if (src->key_heap) {
            dst->key = src->key;
        } else {
            memcpy(dst->inline_key, src->inline_key, (size_t)src->key_len + 1);
            dst->key = dst->inline_key;
        }
        if (src->val_inline) {
            memcpy(dst->inline_val, src->inline_val, SYNTRA_MAP_SSO_VAL_LEN);
            dst->value = (int64_t)dst->inline_val;
        } else {
            dst->value = src->value;
        }
    }
    size_t old_heap_bytes = map->uses_heap_entries
        ? (size_t)old_cap * sizeof(syntra_map_entry_t)
        : 0;
    size_t new_heap_bytes = (size_t)new_cap * sizeof(syntra_map_entry_t);
    int had_heap_entries = map->uses_heap_entries;
    syntra_gc_rt_lock_enter();
    map->entries = new_entries;
    map->capacity = new_cap;
    map->tombstones = 0;
    map->uses_heap_entries = 1;
    map->mutation_gen++;
    syntra_gc_rt_lock_exit();
    if (had_heap_entries) {
        free(old_entries);
    }
    if (new_heap_bytes > old_heap_bytes) {
        syntra_gc_add_map_bytes(new_heap_bytes - old_heap_bytes, 0);
    } else if (old_heap_bytes > new_heap_bytes) {
        syntra_gc_sub_map_bytes(old_heap_bytes - new_heap_bytes, 0);
    }
    return 1;
}

static syntra_map_entry_t* syntra_map_upsert_slot(
    syntra_map_t* map,
    const char* key,
    int* out_existed
) {
    if ((map->size + map->tombstones + 1) * 4 >= map->capacity * 3) {
        int64_t target_cap = (map->size * 2 < map->capacity) ? map->capacity : (map->capacity * 2);
        if (!syntra_map_rehash(map, target_cap)) {
            return NULL;
        }
    }
    size_t klen = 0;
    uint64_t h = syntra_hash_str_len(key, &klen);
    size_t mask = (size_t)(map->capacity - 1);
    size_t idx = (size_t)h & mask;
    syntra_map_entry_t* first_tombstone = NULL;

    for (;;) {
        syntra_map_entry_t* e = &map->entries[idx];
        if (e->state == SYNTRA_MAP_SLOT_EMPTY) {
            syntra_map_entry_t* dst = first_tombstone ? first_tombstone : e;
            if (dst->state == SYNTRA_MAP_SLOT_TOMBSTONE) {
                map->tombstones--;
            }
            if (klen < SYNTRA_MAP_SSO_LEN) {
                memcpy(dst->inline_key, key, klen + 1);
                dst->key = dst->inline_key;
                dst->key_heap = 0;
            } else {
                char* heap_key = (char*)malloc(klen + 1);
                if (!heap_key) {
                    syntra_set_error("map key allocation failed");
                    return NULL;
                }
                memcpy(heap_key, key, klen + 1);
                dst->key = heap_key;
                dst->key_heap = 1;
            }
            dst->hash = h;
            dst->key_len = (klen < 0xFFFFu) ? (uint16_t)klen : 0xFFFFu;
            dst->state = SYNTRA_MAP_SLOT_OCCUPIED;
            map->size++;
            map->mutation_gen++;
            *out_existed = 0;
            return dst;
        }
        if (e->state == SYNTRA_MAP_SLOT_OCCUPIED) {
            if (syntra_map_key_equals(e, h, key, klen)) {
                map->mutation_gen++;
                *out_existed = 1;
                return e;
            }
        } else if (!first_tombstone) {
            first_tombstone = e;
        }
        idx = (idx + 1) & mask;
    }
}

void syntra_map_set_typed(void* map_ptr, const char* key, int64_t val, int val_type) {
    if (!map_ptr || !key) return;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    int existed = 0;
    syntra_map_entry_t* e = syntra_map_upsert_slot(map, key, &existed);
    if (!e) return;
    if (existed && (e->val_type != val_type || e->value != val || e->val_inline)) {
        syntra_map_release_entry_value(e);
    }
    e->value = val;
    e->val_type = val_type;
    e->val_inline = 0;
    e->val_owned_dup = 0;
}

void syntra_map_set(void* map_ptr, const char* key, int64_t val) {
    syntra_map_set_typed(map_ptr, key, val, 0);
}

static void syntra_map_set_string_bytes(void* map_ptr, const char* key, const char* src, size_t len) {
    if (!map_ptr || !key) return;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    if (len < SYNTRA_MAP_SSO_VAL_LEN) {
        // Copy into stack scratch first so self-aliasing (src pointing into e->value) cannot UAF.
        char tmp_sso[SYNTRA_MAP_SSO_VAL_LEN];
        if (len > 0 && src) {
            memcpy(tmp_sso, src, len);
        }
        tmp_sso[len] = '\0';
        int existed = 0;
        syntra_map_entry_t* e = syntra_map_upsert_slot(map, key, &existed);
        if (!e) return;
        if (existed) {
            syntra_map_release_entry_value(e);
        }
        memcpy(e->inline_val, tmp_sso, len + 1u);
        e->value = (int64_t)e->inline_val;
        e->val_type = 1;
        e->val_inline = 1;
        e->val_owned_dup = 0;
        return;
    }
    char* owned_value = (char*)malloc(len + 1u);
    if (!owned_value) {
        syntra_set_error("map string value allocation failed");
        return;
    }
    if (len > 0 && src) {
        memcpy(owned_value, src, len);
    }
    owned_value[len] = '\0';
    int existed = 0;
    syntra_map_entry_t* e = syntra_map_upsert_slot(map, key, &existed);
    if (!e) {
        free(owned_value);
        return;
    }
    if (existed) {
        syntra_map_release_entry_value(e);
    }
    e->value = (int64_t)owned_value;
    e->val_type = 1;
    e->val_inline = 0;
    e->val_owned_dup = 1;
}

void syntra_map_set_string(void* map_ptr, const char* key, const char* value) {
    if (!map_ptr || !key) return;
    const char* s = value ? value : "";
    syntra_map_set_string_bytes(map_ptr, key, s, syntra_fast_str_len(s));
}

void syntra_map_set_string_slice(
    void* map_ptr,
    const char* key,
    const char* source,
    int64_t start,
    int64_t end
) {
    if (!map_ptr || !key) return;
    size_t start_byte = 0;
    size_t slice_len = 0;
    if (!syntra_str_slice_bounds(source, start, end, &start_byte, &slice_len)) {
        syntra_map_set_string_bytes(map_ptr, key, "", 0);
        return;
    }
    syntra_map_set_string_bytes(map_ptr, key, source + start_byte, slice_len);
}

void syntra_map_set_float(void* map_ptr, const char* key, double value) {
    int64_t bits = 0;
    memcpy(&bits, &value, sizeof(value));
    syntra_map_set_typed(map_ptr, key, bits, 5);
}

void syntra_map_set_bool(void* map_ptr, const char* key, int64_t value) {
    syntra_map_set_typed(map_ptr, key, value != 0, 3);
}

void syntra_map_set_reference(void* map_ptr, const char* key, void* value) {
    syntra_map_set_typed(map_ptr, key, (int64_t)value, 6);
}

void syntra_map_set_map(void* map_ptr, const char* key, void* value) {
    syntra_map_set_typed(map_ptr, key, (int64_t)value, 2);
}

void syntra_map_set_array(void* map_ptr, const char* key, void* value, int64_t elem_kind) {
    int vt = (elem_kind >= 0 && elem_kind <= 7) ? (100 + (int)elem_kind) : 6;
    syntra_map_set_typed(map_ptr, key, (int64_t)value, vt);
}

int64_t syntra_map_get(void* map_ptr, const char* key) {
    if (!map_ptr || !key) return 0;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    if (map->size == 0) return 0;
    uint64_t map_epoch = syntra_is_multithreaded()
        ? __atomic_load_n(&g_gc_map_sweep_epoch, __ATOMIC_ACQUIRE)
        : g_gc_map_sweep_epoch;
    uint64_t str_epoch = syntra_is_multithreaded()
        ? __atomic_load_n(&g_gc_str_sweep_epoch, __ATOMIC_ACQUIRE)
        : g_gc_str_sweep_epoch;
    if (tl_last_map == map
        && tl_last_map_epoch == map_epoch
        && tl_last_map_str_epoch == str_epoch
        && tl_last_map_key == key
        && tl_last_map_gen == map->mutation_gen
        && tl_last_map_key_len < sizeof(tl_last_map_key_buf)
        && memcmp(key, tl_last_map_key_buf, tl_last_map_key_len + 1u) == 0) {
        return tl_last_map_val;
    }
    size_t klen = 0;
    uint64_t h = syntra_hash_str_len(key, &klen);
    size_t mask = (size_t)(map->capacity - 1);
    size_t idx = (size_t)h & mask;
    for (;;) {
        const syntra_map_entry_t* e = &map->entries[idx];
        if (e->state == SYNTRA_MAP_SLOT_EMPTY) return 0;
        if (e->state == SYNTRA_MAP_SLOT_OCCUPIED && syntra_map_key_equals(e, h, key, klen)) {
            if (__builtin_expect(e->val_type == 1 && (e->val_inline || e->val_owned_dup) && e->value != 0, 0)) {
                char* owned_copy = strdup((const char*)e->value);
                if (!owned_copy) {
                    syntra_set_error("map string value copy failed");
                    return 0;
                }
                return (int64_t)(uintptr_t)syntra_owned_string_register(owned_copy);
            }
            return e->value;
        }
        idx = (idx + 1) & mask;
    }
}

char* syntra_map_get_string(void* map_ptr, const char* key) {
    if (!map_ptr || !key) return NULL;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    if (map->size == 0) return NULL;
    size_t klen = 0;
    uint64_t h = syntra_hash_str_len(key, &klen);
    size_t mask = (size_t)(map->capacity - 1);
    size_t idx = (size_t)h & mask;
    for (;;) {
        const syntra_map_entry_t* e = &map->entries[idx];
        if (e->state == SYNTRA_MAP_SLOT_EMPTY) return NULL;
        if (e->state == SYNTRA_MAP_SLOT_OCCUPIED && syntra_map_key_equals(e, h, key, klen)) {
            if (e->val_type != 1 || e->value == 0) return NULL;
            const char* stored_value = (const char*)e->value;
            char* owned_copy = strdup(stored_value);
            if (!owned_copy) {
                syntra_set_error("map string value copy failed");
                return NULL;
            }
            return syntra_owned_string_register(owned_copy);
        }
        idx = (idx + 1) & mask;
    }
}

double syntra_map_get_float(void* map_ptr, const char* key) {
    int64_t bits = syntra_map_get(map_ptr, key);
    double value = 0.0;
    memcpy(&value, &bits, sizeof(value));
    return value;
}

int64_t syntra_map_has(void* map_ptr, const char* key) {
    if (!map_ptr || !key) return 0;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    if (map->size == 0) return 0;
    size_t klen = 0;
    uint64_t h = syntra_hash_str_len(key, &klen);
    size_t mask = (size_t)(map->capacity - 1);
    size_t idx = (size_t)h & mask;
    for (;;) {
        const syntra_map_entry_t* e = &map->entries[idx];
        if (e->state == SYNTRA_MAP_SLOT_EMPTY) return 0;
        if (e->state == SYNTRA_MAP_SLOT_OCCUPIED && syntra_map_key_equals(e, h, key, klen)) {
            if (klen < sizeof(tl_last_map_key_buf) &&
                !(e->val_type == 1 && (e->val_inline || e->val_owned_dup))) {
                tl_last_map = map;
                tl_last_map_key = key;
                memcpy(tl_last_map_key_buf, key, klen + 1u);
                tl_last_map_key_len = klen;
                tl_last_map_val = e->value;
                tl_last_map_gen = map->mutation_gen;
                tl_last_map_epoch = syntra_is_multithreaded()
                    ? __atomic_load_n(&g_gc_map_sweep_epoch, __ATOMIC_ACQUIRE)
                    : g_gc_map_sweep_epoch;
                tl_last_map_str_epoch = syntra_is_multithreaded()
                    ? __atomic_load_n(&g_gc_str_sweep_epoch, __ATOMIC_ACQUIRE)
                    : g_gc_str_sweep_epoch;
            }
            return 1;
        }
        idx = (idx + 1) & mask;
    }
}

int64_t syntra_map_remove(void* map_ptr, const char* key) {
    if (!map_ptr || !key) return 0;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    if (map->size == 0) return 0;
    size_t klen = 0;
    uint64_t h = syntra_hash_str_len(key, &klen);
    size_t mask = (size_t)(map->capacity - 1);
    size_t idx = (size_t)h & mask;
    for (;;) {
        syntra_map_entry_t* e = &map->entries[idx];
        if (e->state == SYNTRA_MAP_SLOT_EMPTY) return 0;
        if (e->state == SYNTRA_MAP_SLOT_OCCUPIED && syntra_map_key_equals(e, h, key, klen)) {
            syntra_map_entry_t old_entry = *e;
            if (e->key_heap) {
                free(e->key);
            }
            e->key = NULL;
            e->value = 0;
            e->val_type = 0;
            e->key_heap = 0;
            e->val_inline = 0;
            e->val_owned_dup = 0;
            e->key_len = 0;
            e->state = SYNTRA_MAP_SLOT_TOMBSTONE;
            map->size--;
            map->tombstones++;
            map->mutation_gen++;
            syntra_map_release_entry_value(&old_entry);
            return 1;
        }
        idx = (idx + 1) & mask;
    }
}

int64_t syntra_map_len(void* map_ptr) {
    if (!map_ptr) return 0;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    return map->size;
}

static char* syntra_map_dup_owned_str(const char* s) {
    char* copy = strdup(s ? s : "");
    if (!copy) {
        syntra_set_error("map string copy allocation failed");
        return (char*)"";
    }
    return syntra_owned_string_register(copy);
}

void* syntra_map_keys(void* map_ptr) {
    if (!map_ptr) return syntra_alloc_array(0);
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array(map->size);
    if (!arr) return NULL;
    int64_t idx = 0;
    for (int64_t i = 0; i < map->capacity; i++) {
        const syntra_map_entry_t* cur = &map->entries[i];
        if (cur->state == SYNTRA_MAP_SLOT_OCCUPIED) {
            arr->elements[idx++] = (int64_t)syntra_map_dup_owned_str(cur->key);
        }
    }
    return arr;
}

void* syntra_map_values(void* map_ptr) {
    if (!map_ptr) return syntra_alloc_array(0);
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array(map->size);
    if (!arr) return NULL;
    int64_t idx = 0;
    for (int64_t i = 0; i < map->capacity; i++) {
        const syntra_map_entry_t* cur = &map->entries[i];
        if (cur->state == SYNTRA_MAP_SLOT_OCCUPIED) {
            if (cur->val_type == 1) {
                arr->elements[idx++] = (int64_t)syntra_map_dup_owned_str((const char*)cur->value);
            } else {
                arr->elements[idx++] = cur->value;
            }
        }
    }
    return arr;
}

void syntra_map_clear(void* map_ptr) {
    if (!map_ptr) return;
    syntra_map_t* map = (syntra_map_t*)map_ptr;
    if (map->size == 0 && map->tombstones == 0) {
        return;
    }
    map->mutation_gen++;
    for (int64_t i = 0; i < map->capacity; i++) {
        syntra_map_entry_t* cur = &map->entries[i];
        if (cur->state == SYNTRA_MAP_SLOT_OCCUPIED) {
            syntra_map_entry_t old_entry = *cur;
            if (cur->key_heap) {
                free(cur->key);
            }
            cur->key = NULL;
            cur->value = 0;
            cur->val_type = 0;
            cur->key_heap = 0;
            cur->val_inline = 0;
            cur->val_owned_dup = 0;
            cur->key_len = 0;
            cur->state = SYNTRA_MAP_SLOT_EMPTY;
            syntra_map_release_entry_value(&old_entry);
        } else if (cur->state == SYNTRA_MAP_SLOT_TOMBSTONE) {
            cur->state = SYNTRA_MAP_SLOT_EMPTY;
        }
    }
    map->size = 0;
    map->tombstones = 0;
}

// JSON Subsystem
#define SYNTRA_JSON_MAX_BYTES (16u * 1024u * 1024u)
#define SYNTRA_JSON_MAX_DEPTH 128
#define SYNTRA_JSON_MAX_VALUES 262144u
#define SYNTRA_JSON_MAX_KEY_BYTES 16384u

#ifdef _WIN32
static _locale_t g_syntra_c_locale = NULL;
static int g_syntra_c_locale_ready = 0;
static double syntra_json_parse_c_double(const char* str, char** endptr) {
    if (!g_syntra_c_locale_ready) {
        g_syntra_c_locale = _create_locale(LC_NUMERIC, "C");
        g_syntra_c_locale_ready = 1;
    }
    if (g_syntra_c_locale) {
        return _strtod_l(str, endptr, g_syntra_c_locale);
    }
    return strtod(str, endptr);
}
#else
static locale_t g_syntra_c_locale = (locale_t)0;
static pthread_once_t g_syntra_c_locale_once = PTHREAD_ONCE_INIT;
static void syntra_init_c_locale(void) {
    g_syntra_c_locale = newlocale(LC_NUMERIC_MASK, "C", (locale_t)0);
}
static double syntra_json_parse_c_double(const char* str, char** endptr) {
    pthread_once(&g_syntra_c_locale_once, syntra_init_c_locale);
    if (g_syntra_c_locale) {
        return strtod_l(str, endptr, g_syntra_c_locale);
    }
    return strtod(str, endptr);
}
#endif

typedef struct {
    const unsigned char* cursor;
    const unsigned char* end;
    size_t values;
    int failed;
} syntra_json_parser_t;

static void syntra_json_skip_ws(syntra_json_parser_t* parser) {
    while (parser->cursor < parser->end &&
           (*parser->cursor == ' ' || *parser->cursor == '\t' ||
            *parser->cursor == '\r' || *parser->cursor == '\n')) {
        parser->cursor++;
    }
}

static int syntra_json_fail(syntra_json_parser_t* parser, const char* message) {
    if (!parser->failed) syntra_set_error(message);
    parser->failed = 1;
    return 0;
}

static int syntra_json_hex_value(unsigned char value) {
    if (value >= '0' && value <= '9') return value - '0';
    if (value >= 'a' && value <= 'f') return value - 'a' + 10;
    if (value >= 'A' && value <= 'F') return value - 'A' + 10;
    return -1;
}

static int syntra_json_read_hex4(syntra_json_parser_t* parser, uint32_t* value) {
    if ((size_t)(parser->end - parser->cursor) < 4) return 0;
    uint32_t result = 0;
    for (int i = 0; i < 4; i++) {
        int digit = syntra_json_hex_value(parser->cursor[i]);
        if (digit < 0) return 0;
        result = (result << 4) | (uint32_t)digit;
    }
    parser->cursor += 4;
    *value = result;
    return 1;
}

static size_t syntra_json_encode_scalar(uint32_t scalar, unsigned char* output) {
    if (scalar == 0 || scalar > 0x10FFFF || (scalar >= 0xD800 && scalar <= 0xDFFF)) return 0;
    if (scalar <= 0x7F) {
        output[0] = (unsigned char)scalar;
        return 1;
    }
    if (scalar <= 0x7FF) {
        output[0] = (unsigned char)(0xC0 | (scalar >> 6));
        output[1] = (unsigned char)(0x80 | (scalar & 0x3F));
        return 2;
    }
    if (scalar <= 0xFFFF) {
        output[0] = (unsigned char)(0xE0 | (scalar >> 12));
        output[1] = (unsigned char)(0x80 | ((scalar >> 6) & 0x3F));
        output[2] = (unsigned char)(0x80 | (scalar & 0x3F));
        return 3;
    }
    output[0] = (unsigned char)(0xF0 | (scalar >> 18));
    output[1] = (unsigned char)(0x80 | ((scalar >> 12) & 0x3F));
    output[2] = (unsigned char)(0x80 | ((scalar >> 6) & 0x3F));
    output[3] = (unsigned char)(0x80 | (scalar & 0x3F));
    return 4;
}

static char* syntra_json_parse_string(syntra_json_parser_t* parser) {
    if (parser->cursor >= parser->end || *parser->cursor != '"') {
        syntra_json_fail(parser, "Json.parse expected a string");
        return NULL;
    }
    parser->cursor++;
    size_t cap = 64u;
    char* result = (char*)malloc(cap);
    if (!result) {
        syntra_json_fail(parser, "Json.parse string allocation failed");
        return NULL;
    }
    size_t output_length = 0;
    while (parser->cursor < parser->end) {
        if (output_length + 8u >= cap) {
            size_t next_cap = cap * 2u;
            if (next_cap > SYNTRA_JSON_MAX_BYTES + 16u) {
                next_cap = SYNTRA_JSON_MAX_BYTES + 16u;
            }
            if (output_length + 8u >= next_cap) {
                free(result);
                syntra_json_fail(parser, "Json.parse string exceeds maximum supported size");
                return NULL;
            }
            char* grown = (char*)realloc(result, next_cap);
            if (!grown) {
                free(result);
                syntra_json_fail(parser, "Json.parse string allocation failed");
                return NULL;
            }
            result = grown;
            cap = next_cap;
        }
        unsigned char current = *parser->cursor++;
        if (current == '"') {
            result[output_length] = '\0';
            if (cap > output_length + 64u) {
                char* shrunk = (char*)realloc(result, output_length + 1u);
                if (shrunk) result = shrunk;
            }
            return result;
        }
        if (current < 0x20) {
            free(result);
            syntra_json_fail(parser, "Json.parse string contains an unescaped control byte");
            return NULL;
        }
        if (current == '\\') {
            if (parser->cursor >= parser->end) break;
            unsigned char escaped = *parser->cursor++;
            switch (escaped) {
                case '"': result[output_length++] = '"'; break;
                case '\\': result[output_length++] = '\\'; break;
                case '/': result[output_length++] = '/'; break;
                case 'b': result[output_length++] = '\b'; break;
                case 'f': result[output_length++] = '\f'; break;
                case 'n': result[output_length++] = '\n'; break;
                case 'r': result[output_length++] = '\r'; break;
                case 't': result[output_length++] = '\t'; break;
                case 'u': {
                    uint32_t scalar;
                    if (!syntra_json_read_hex4(parser, &scalar)) goto invalid_escape;
                    if (scalar >= 0xD800 && scalar <= 0xDBFF) {
                        uint32_t low;
                        if ((size_t)(parser->end - parser->cursor) < 6 ||
                            parser->cursor[0] != '\\' || parser->cursor[1] != 'u') goto invalid_escape;
                        parser->cursor += 2;
                        if (!syntra_json_read_hex4(parser, &low) || low < 0xDC00 || low > 0xDFFF) {
                            goto invalid_escape;
                        }
                        scalar = 0x10000 + ((scalar - 0xD800) << 10) + (low - 0xDC00);
                    } else if (scalar >= 0xDC00 && scalar <= 0xDFFF) {
                        goto invalid_escape;
                    }
                    size_t width = syntra_json_encode_scalar(scalar, (unsigned char*)result + output_length);
                    if (width == 0) goto invalid_escape;
                    output_length += width;
                    break;
                }
                default: goto invalid_escape;
            }
        } else if (current < 0x80) {
            result[output_length++] = (char)current;
        } else {
            parser->cursor--;
            size_t width = syntra_utf8_scalar_width(
                parser->cursor,
                (size_t)(parser->end - parser->cursor)
            );
            if (width == 0) {
                free(result);
                syntra_json_fail(parser, "Json.parse string is not valid UTF-8");
                return NULL;
            }
            memcpy(result + output_length, parser->cursor, width);
            parser->cursor += width;
            output_length += width;
        }
    }
    free(result);
    syntra_json_fail(parser, "Json.parse found an unterminated string");
    return NULL;

invalid_escape:
    free(result);
    syntra_json_fail(parser, "Json.parse found an invalid string escape");
    return NULL;
}

static int syntra_json_key_exists(const syntra_map_t* map, const char* key) {
    return (int)syntra_map_has((void*)map, key);
}

static int syntra_json_parse_value(
    syntra_json_parser_t* parser,
    size_t depth,
    int* value_type,
    int64_t* value
);

static syntra_map_t* syntra_json_parse_object(syntra_json_parser_t* parser, size_t depth) {
    if (depth >= SYNTRA_JSON_MAX_DEPTH || parser->cursor >= parser->end || *parser->cursor != '{') {
        syntra_json_fail(parser, "Json.parse expected an object within the supported depth");
        return NULL;
    }
    parser->cursor++;
    syntra_map_t* map = (syntra_map_t*)syntra_map_new();
    if (!map) {
        syntra_json_fail(parser, "Json.parse could not allocate an object");
        return NULL;
    }
    if (depth > 0) {
        map->json_owned = 1;
    }
    syntra_json_skip_ws(parser);
    if (parser->cursor < parser->end && *parser->cursor == '}') {
        parser->cursor++;
        return map;
    }

    while (!parser->failed) {
        char* key = syntra_json_parse_string(parser);
        if (!key) break;
        if (strlen(key) > SYNTRA_JSON_MAX_KEY_BYTES) {
            free(key);
            syntra_json_fail(parser, "Json.parse object key exceeds the 16384-byte limit");
            break;
        }
        if (syntra_json_key_exists(map, key)) {
            free(key);
            syntra_json_fail(parser, "Json.parse rejects duplicate object keys");
            break;
        }
        syntra_json_skip_ws(parser);
        if (parser->cursor >= parser->end || *parser->cursor++ != ':') {
            free(key);
            syntra_json_fail(parser, "Json.parse expected a colon after an object key");
            break;
        }
        syntra_json_skip_ws(parser);
        int value_type = 0;
        int64_t value = 0;
        if (!syntra_json_parse_value(parser, depth + 1, &value_type, &value)) {
            free(key);
            break;
        }
        int64_t old_size = map->size;
        syntra_map_set_typed(map, key, value, value_type);
        free(key);
        if (map->size != old_size + 1) {
            syntra_map_release_owned_value(value, value_type);
            syntra_json_fail(parser, "Json.parse could not store an object member");
            break;
        }
        syntra_json_skip_ws(parser);
        if (parser->cursor < parser->end && *parser->cursor == ',') {
            parser->cursor++;
            syntra_json_skip_ws(parser);
            continue;
        }
        if (parser->cursor < parser->end && *parser->cursor == '}') {
            parser->cursor++;
            return map;
        }
        syntra_json_fail(parser, "Json.parse expected a comma or closing brace");
        break;
    }
    syntra_try_free_pooled_map(map);
    return NULL;
}

static int syntra_json_parse_array(
    syntra_json_parser_t* parser,
    size_t depth,
    syntra_array_t** out_arr,
    uint8_t** out_types,
    size_t* out_count
) {
    if (depth >= SYNTRA_JSON_MAX_DEPTH || parser->cursor >= parser->end || *parser->cursor != '[') {
        syntra_json_fail(parser, "Json.parse expected an array within the supported depth");
        return 0;
    }
    parser->cursor++;
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array(0);
    if (!arr) {
        syntra_json_fail(parser, "Json.parse could not allocate an array");
        return 0;
    }
    size_t cap = 8;
    size_t count = 0;
    uint8_t* types = (uint8_t*)malloc(cap);
    if (!types) {
        syntra_free(arr);
        syntra_json_fail(parser, "Json.parse could not allocate array element metadata");
        return 0;
    }
    syntra_json_skip_ws(parser);
    if (parser->cursor < parser->end && *parser->cursor == ']') {
        parser->cursor++;
        *out_arr = arr;
        *out_types = types;
        *out_count = 0;
        return 1;
    }

    while (!parser->failed) {
        int value_type = 0;
        int64_t value = 0;
        if (!syntra_json_parse_value(parser, depth + 1, &value_type, &value)) {
            break;
        }
        if (count >= cap) {
            size_t next_cap = cap * 2;
            uint8_t* grown = (uint8_t*)realloc(types, next_cap);
            if (!grown) {
                syntra_map_release_owned_value(value, value_type);
                syntra_json_fail(parser, "Json.parse array metadata allocation failed");
                break;
            }
            types = grown;
            cap = next_cap;
        }
        syntra_array_push(arr, value);
        if (syntra_has_error()) {
            syntra_map_release_owned_value(value, value_type);
            syntra_json_fail(parser, "Json.parse could not push array element");
            break;
        }
        types[count++] = (uint8_t)value_type;
        syntra_json_skip_ws(parser);
        if (parser->cursor < parser->end && *parser->cursor == ',') {
            parser->cursor++;
            syntra_json_skip_ws(parser);
            continue;
        }
        if (parser->cursor < parser->end && *parser->cursor == ']') {
            parser->cursor++;
            *out_arr = arr;
            *out_types = types;
            *out_count = count;
            return 1;
        }
        syntra_json_fail(parser, "Json.parse expected a comma or closing bracket");
        break;
    }

    for (size_t i = 0; i < count && arr->elements; i++) {
        syntra_map_release_owned_value(arr->elements[i], (int)types[i]);
    }
    free(types);
    syntra_free(arr);
    return 0;
}

static int syntra_json_parse_value(
    syntra_json_parser_t* parser,
    size_t depth,
    int* value_type,
    int64_t* value
) {
    if (++parser->values > SYNTRA_JSON_MAX_VALUES || parser->cursor >= parser->end) {
        return syntra_json_fail(parser, "Json.parse found a missing value or exceeded its value-count limit");
    }
    unsigned char current = *parser->cursor;
    if (current == '"') {
        char* string = syntra_json_parse_string(parser);
        if (!string) return 0;
        *value_type = 1;
        *value = (int64_t)syntra_owned_string_register(string);
        return 1;
    }
    if (current == '{') {
        syntra_map_t* nested = syntra_json_parse_object(parser, depth);
        if (!nested) return 0;
        *value_type = 2;
        *value = (int64_t)nested;
        return 1;
    }
    if (current == '[') {
        syntra_array_t* arr = NULL;
        uint8_t* elem_types = NULL;
        size_t elem_count = 0;
        if (!syntra_json_parse_array(parser, depth, &arr, &elem_types, &elem_count)) {
            return 0;
        }
        syntra_json_array_meta_register(arr, elem_types, elem_count);
        *value_type = 7;
        *value = (int64_t)arr;
        return 1;
    }
    if (current == 't' && (size_t)(parser->end - parser->cursor) >= 4 &&
        memcmp(parser->cursor, "true", 4) == 0) {
        parser->cursor += 4;
        *value_type = 3;
        *value = 1;
        return 1;
    }
    if (current == 'f' && (size_t)(parser->end - parser->cursor) >= 5 &&
        memcmp(parser->cursor, "false", 5) == 0) {
        parser->cursor += 5;
        *value_type = 3;
        *value = 0;
        return 1;
    }
    if (current == 'n' && (size_t)(parser->end - parser->cursor) >= 4 &&
        memcmp(parser->cursor, "null", 4) == 0) {
        parser->cursor += 4;
        *value_type = 4;
        *value = 0;
        return 1;
    }
    if (current == '-' || (current >= '0' && current <= '9')) {
        const unsigned char* start = parser->cursor;
        if (*parser->cursor == '-') parser->cursor++;
        if (parser->cursor >= parser->end) return syntra_json_fail(parser, "Json.parse found an incomplete number");
        if (*parser->cursor == '0') {
            parser->cursor++;
            if (parser->cursor < parser->end && *parser->cursor >= '0' && *parser->cursor <= '9') {
                return syntra_json_fail(parser, "Json.parse rejects leading zeroes in numbers");
            }
        } else if (*parser->cursor >= '1' && *parser->cursor <= '9') {
            while (parser->cursor < parser->end && *parser->cursor >= '0' && *parser->cursor <= '9') {
                parser->cursor++;
            }
        } else {
            return syntra_json_fail(parser, "Json.parse found an invalid number");
        }
        int is_float = 0;
        if (parser->cursor < parser->end && *parser->cursor == '.') {
            is_float = 1;
            parser->cursor++;
            if (parser->cursor >= parser->end || *parser->cursor < '0' || *parser->cursor > '9') {
                return syntra_json_fail(parser, "Json.parse found an invalid fractional number");
            }
            while (parser->cursor < parser->end && *parser->cursor >= '0' && *parser->cursor <= '9') {
                parser->cursor++;
            }
        }
        if (parser->cursor < parser->end && (*parser->cursor == 'e' || *parser->cursor == 'E')) {
            is_float = 1;
            parser->cursor++;
            if (parser->cursor < parser->end && (*parser->cursor == '+' || *parser->cursor == '-')) {
                parser->cursor++;
            }
            if (parser->cursor >= parser->end || *parser->cursor < '0' || *parser->cursor > '9') {
                return syntra_json_fail(parser, "Json.parse found an invalid exponent");
            }
            while (parser->cursor < parser->end && *parser->cursor >= '0' && *parser->cursor <= '9') {
                parser->cursor++;
            }
        }
        size_t length = (size_t)(parser->cursor - start);
        char number[129];
        if (length == 0 || length >= sizeof(number)) {
            return syntra_json_fail(parser, "Json.parse number token exceeds the 128-byte limit");
        }
        memcpy(number, start, length);
        number[length] = '\0';
        errno = 0;
        char* end = NULL;
        if (is_float) {
            double parsed = syntra_json_parse_c_double(number, &end);
            if (errno == ERANGE || end != number + length || !isfinite(parsed)) {
                return syntra_json_fail(parser, "Json.parse float is outside the supported finite range");
            }
            int64_t bits = 0;
            memcpy(&bits, &parsed, sizeof(parsed));
            *value_type = 5;
            *value = bits;
            return 1;
        }
        long long parsed = strtoll(number, &end, 10);
        if (errno == ERANGE && end == number + length) {
            errno = 0;
            char* fend = NULL;
            double fparsed = syntra_json_parse_c_double(number, &fend);
            if (errno == ERANGE || fend != number + length || !isfinite(fparsed)) {
                return syntra_json_fail(parser, "Json.parse integer is outside the supported range");
            }
            int64_t bits = 0;
            memcpy(&bits, &fparsed, sizeof(fparsed));
            *value_type = 5;
            *value = bits;
            return 1;
        }
        if (errno == ERANGE || end != number + length) {
            return syntra_json_fail(parser, "Json.parse integer is outside the supported range");
        }
        *value_type = 0;
        *value = (int64_t)parsed;
        return 1;
    }
    return syntra_json_fail(parser, "Json.parse found an unsupported or malformed value");
}

void* syntra_json_parse(const char* json_str) {
    if (!json_str) {
        syntra_set_error("Json.parse requires a JSON object string");
        return NULL;
    }
    size_t length = strlen(json_str);
    if (length > SYNTRA_JSON_MAX_BYTES) {
        syntra_set_error("Json.parse input exceeds the 16 MiB limit");
        return NULL;
    }
    syntra_json_parser_t parser = {
        (const unsigned char*)json_str,
        (const unsigned char*)json_str + length,
        1,
        0
    };
    syntra_json_skip_ws(&parser);
    syntra_map_t* map = syntra_json_parse_object(&parser, 0);
    if (!map) return NULL;
    syntra_json_skip_ws(&parser);
    if (parser.failed || parser.cursor != parser.end) {
        syntra_try_free_pooled_map(map);
        syntra_set_error("Json.parse requires one complete object with no trailing data");
        return NULL;
    }
    return map;
}

void* syntra_json_parse_array_root(const char* json_str) {
    if (!json_str) {
        syntra_set_error("Json.parseArray requires a JSON array string");
        return NULL;
    }
    size_t length = strlen(json_str);
    if (length > SYNTRA_JSON_MAX_BYTES) {
        syntra_set_error("Json.parseArray input exceeds the 16 MiB limit");
        return NULL;
    }
    syntra_json_parser_t parser = {
        (const unsigned char*)json_str,
        (const unsigned char*)json_str + length,
        1,
        0
    };
    syntra_json_skip_ws(&parser);
    syntra_array_t* arr = NULL;
    uint8_t* elem_types = NULL;
    size_t elem_count = 0;
    if (!syntra_json_parse_array(&parser, 0, &arr, &elem_types, &elem_count)) {
        return NULL;
    }
    syntra_json_skip_ws(&parser);
    if (parser.failed || parser.cursor != parser.end) {
        for (size_t i = 0; i < elem_count && arr->elements; i++) {
            syntra_map_release_owned_value(arr->elements[i], (int)elem_types[i]);
        }
        free(elem_types);
        syntra_free(arr);
        syntra_set_error("Json.parseArray requires one complete JSON array with no trailing data");
        return NULL;
    }
    syntra_json_array_meta_register(arr, elem_types, elem_count);
    return arr;
}

void* syntra_json_parse_value_root(const char* json_str) {
    if (!json_str) {
        syntra_set_error("Json.parseValue requires a JSON string");
        return NULL;
    }
    size_t length = strlen(json_str);
    if (length > SYNTRA_JSON_MAX_BYTES) {
        syntra_set_error("Json.parseValue input exceeds the 16 MiB limit");
        return NULL;
    }
    syntra_json_parser_t parser = {
        (const unsigned char*)json_str,
        (const unsigned char*)json_str + length,
        0,
        0
    };
    syntra_json_skip_ws(&parser);
    int value_type = 0;
    int64_t value = 0;
    if (!syntra_json_parse_value(&parser, 0, &value_type, &value)) {
        return NULL;
    }
    syntra_json_skip_ws(&parser);
    if (parser.failed || parser.cursor != parser.end) {
        syntra_map_release_owned_value(value, value_type);
        syntra_set_error("Json.parseValue requires one complete JSON value with no trailing data");
        return NULL;
    }
    syntra_map_t* envelope = (syntra_map_t*)syntra_map_new();
    if (!envelope) {
        syntra_map_release_owned_value(value, value_type);
        syntra_set_error("Json.parseValue could not allocate result envelope");
        return NULL;
    }
    const char* kind = "null";
    if (value_type == 0) kind = "int";
    else if (value_type == 1) kind = "string";
    else if (value_type == 2) kind = "object";
    else if (value_type == 3) kind = "bool";
    else if (value_type == 4) kind = "null";
    else if (value_type == 5) kind = "float";
    else if (value_type == 7) kind = "array";
    syntra_map_set_string(envelope, "kind", kind);
    syntra_map_set_typed(envelope, "value", value, value_type);
    return envelope;
}

typedef struct {
    char* data;
    size_t length;
    size_t capacity;
} syntra_json_builder_t;

static int syntra_json_builder_reserve(syntra_json_builder_t* builder, size_t extra) {
    if (builder->length > SYNTRA_JSON_MAX_BYTES ||
        extra > SYNTRA_JSON_MAX_BYTES - builder->length) return 0;
    size_t required = builder->length + extra + 1;
    if (required <= builder->capacity) return 1;

    size_t capacity = builder->capacity ? builder->capacity : 64u;
    while (capacity < required) {
        if (capacity > SYNTRA_JSON_MAX_BYTES / 2) {
            capacity = SYNTRA_JSON_MAX_BYTES + 1;
            break;
        }
        capacity *= 2;
    }
    if (capacity < required || capacity > SYNTRA_JSON_MAX_BYTES + 1) return 0;
    char* grown = (char*)realloc(builder->data, capacity);
    if (!grown) return 0;
    builder->data = grown;
    builder->capacity = capacity;
    return 1;
}

static int syntra_json_builder_append(
    syntra_json_builder_t* builder,
    const char* bytes,
    size_t length
) {
    if (!syntra_json_builder_reserve(builder, length)) return 0;
    if (length > 0) memcpy(builder->data + builder->length, bytes, length);
    builder->length += length;
    builder->data[builder->length] = '\0';
    return 1;
}

static int syntra_json_builder_char(syntra_json_builder_t* builder, char value) {
    return syntra_json_builder_append(builder, &value, 1);
}

static int syntra_json_append_string(syntra_json_builder_t* builder, const char* value) {
    if (!value || !syntra_json_builder_char(builder, '"')) return 0;
    const unsigned char* bytes = (const unsigned char*)value;
    size_t length = strlen(value);
    for (size_t offset = 0; offset < length;) {
        unsigned char current = bytes[offset];
        const char* escaped = NULL;
        switch (current) {
            case '"': escaped = "\\\""; break;
            case '\\': escaped = "\\\\"; break;
            case '\b': escaped = "\\b"; break;
            case '\f': escaped = "\\f"; break;
            case '\n': escaped = "\\n"; break;
            case '\r': escaped = "\\r"; break;
            case '\t': escaped = "\\t"; break;
            default: break;
        }
        if (escaped) {
            if (!syntra_json_builder_append(builder, escaped, 2)) return 0;
            offset++;
        } else if (current < 0x20) {
            static const char hex[] = "0123456789abcdef";
            char encoded[6] = {'\\', 'u', '0', '0', hex[current >> 4], hex[current & 0x0F]};
            if (!syntra_json_builder_append(builder, encoded, sizeof(encoded))) return 0;
            offset++;
        } else if (current < 0x80) {
            if (!syntra_json_builder_char(builder, (char)current)) return 0;
            offset++;
        } else {
            size_t width = syntra_utf8_scalar_width(bytes + offset, length - offset);
            if (width == 0 || !syntra_json_builder_append(builder, (const char*)bytes + offset, width)) {
                return 0;
            }
            offset += width;
        }
    }
    return syntra_json_builder_char(builder, '"');
}

static int syntra_json_append_map(
    syntra_json_builder_t* builder,
    const syntra_map_t* map,
    const void** ancestors,
    size_t depth
);
static int syntra_json_append_array_with_kind(
    syntra_json_builder_t* builder,
    const syntra_array_t* arr,
    int elem_kind,
    const void** ancestors,
    size_t depth
);
static int syntra_json_append_object_ref(
    syntra_json_builder_t* builder,
    const void* obj,
    const void** ancestors,
    size_t depth
);

static int syntra_json_append_typed_value(
    syntra_json_builder_t* builder,
    int val_type,
    int64_t value,
    const void** ancestors,
    size_t depth
) {
    if (depth >= SYNTRA_JSON_MAX_DEPTH) return 0;
    if (val_type == 1) {
        if (value == 0) {
            return syntra_json_builder_append(builder, "null", 4);
        }
        return syntra_json_append_string(builder, (const char*)value);
    }
    if (val_type == 3) {
        const char* boolean = value ? "true" : "false";
        return syntra_json_builder_append(builder, boolean, strlen(boolean));
    }
    if (val_type == 4) {
        return syntra_json_builder_append(builder, "null", 4);
    }
    if (val_type == 5) {
        double number_value = 0.0;
        memcpy(&number_value, &value, sizeof(number_value));
        if (!isfinite(number_value)) return 0;
        char* formatted = syntra_float_to_str(number_value);
        int ok = formatted && syntra_json_builder_append(builder, formatted, strlen(formatted));
        if (formatted) syntra_owned_string_release(formatted);
        return ok;
    }
    if (val_type == 2) {
        return syntra_json_append_map(
            builder,
            (const syntra_map_t*)value,
            ancestors,
            depth
        );
    }
    if (val_type == 6) {
        return syntra_json_append_object_ref(
            builder,
            (const void*)value,
            ancestors,
            depth
        );
    }
    if (val_type >= 100) {
        return syntra_json_append_array_with_kind(
            builder,
            (const syntra_array_t*)value,
            val_type - 100,
            ancestors,
            depth
        );
    }
    if (val_type == 0) {
        char number[32];
        int written = snprintf(number, sizeof(number), "%lld", (long long)value);
        return written > 0 && (size_t)written < sizeof(number) &&
            syntra_json_builder_append(builder, number, (size_t)written);
    }
    if (val_type == 7) {
        const syntra_array_t* arr = (const syntra_array_t*)value;
        if (!arr) return syntra_json_builder_append(builder, "null", 4);
        for (size_t i = 0; i < depth; i++) {
            if (ancestors[i] == (const void*)arr) return 0;
        }
        ancestors[depth] = (const void*)arr;
        SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
        const syntra_json_array_meta_t* meta = syntra_json_array_meta_find_locked(arr);
        if (!meta || !meta->elem_types || arr->length < 0 || (size_t)arr->length > SYNTRA_JSON_MAX_VALUES) {
            SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
            return 0;
        }
        size_t len = (size_t)arr->length;
        size_t meta_count = meta->count;
        uint8_t* elem_types_copy = len > 0 ? (uint8_t*)malloc(len) : NULL;
        if (len > 0 && !elem_types_copy) {
            SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
            return 0;
        }
        size_t copy_n = len < meta_count ? len : meta_count;
        if (copy_n > 0) memcpy(elem_types_copy, meta->elem_types, copy_n);
        uint8_t inferred_tail = 0;
        if (len > meta_count && meta_count > 0) {
            uint8_t first_t = meta->elem_types[0];
            int all_same = 1;
            for (size_t j = 1; j < meta_count; j++) {
                if (meta->elem_types[j] != first_t) {
                    all_same = 0;
                    break;
                }
            }
            if (all_same) inferred_tail = first_t;
        }
        SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
        for (size_t j = copy_n; j < len; j++) {
            elem_types_copy[j] = inferred_tail;
        }

        int ok = syntra_json_builder_char(builder, '[');
        for (size_t i = 0; ok && i < len; i++) {
            if (i > 0 && !syntra_json_builder_char(builder, ',')) {
                ok = 0;
                break;
            }
            if (!syntra_json_append_typed_value(
                    builder,
                    (int)elem_types_copy[i],
                    arr->elements[i],
                    ancestors,
                    depth + 1
                )) {
                ok = 0;
                break;
            }
        }
        free(elem_types_copy);
        return ok && syntra_json_builder_char(builder, ']');
    }
    return 0;
}

static int syntra_cmp_map_entry_ptr(const void* a, const void* b) {
    const syntra_map_entry_t* ea = *(const syntra_map_entry_t* const*)a;
    const syntra_map_entry_t* eb = *(const syntra_map_entry_t* const*)b;
    const char* ka = (ea && ea->key) ? ea->key : "";
    const char* kb = (eb && eb->key) ? eb->key : "";
    return strcmp(ka, kb);
}

static int syntra_json_append_map(
    syntra_json_builder_t* builder,
    const syntra_map_t* map,
    const void** ancestors,
    size_t depth
) {
    if (!map || depth >= SYNTRA_JSON_MAX_DEPTH) return 0;
    for (size_t i = 0; i < depth; i++) {
        if (ancestors[i] == (const void*)map) return 0;
    }
    ancestors[depth] = (const void*)map;
    if (!syntra_json_builder_char(builder, '{')) return 0;

    size_t count = map->size > 0 ? (size_t)map->size : 0;
    if (count > SYNTRA_JSON_MAX_VALUES) return 0;
    const syntra_map_entry_t* stack_entries[32];
    const syntra_map_entry_t** entries = stack_entries;
    if (count > 32) {
        entries = (const syntra_map_entry_t**)malloc(count * sizeof(const syntra_map_entry_t*));
        if (!entries) return 0;
    }
    size_t filled = 0;
    for (int64_t i = 0; i < map->capacity; i++) {
        const syntra_map_entry_t* entry = &map->entries[i];
        if (entry->state == SYNTRA_MAP_SLOT_OCCUPIED && filled < count) {
            entries[filled++] = entry;
        }
    }
    if (filled > 1) {
        qsort(entries, filled, sizeof(const syntra_map_entry_t*), syntra_cmp_map_entry_ptr);
    }

    int ok = 1;
    for (size_t i = 0; i < filled; i++) {
        const syntra_map_entry_t* entry = entries[i];
        if (i > 0 && !syntra_json_builder_char(builder, ',')) {
            ok = 0;
            break;
        }
        if (!syntra_json_append_string(builder, entry->key) ||
            !syntra_json_builder_char(builder, ':') ||
            !syntra_json_append_typed_value(
                builder,
                entry->val_type,
                entry->value,
                ancestors,
                depth + 1
            )) {
            ok = 0;
            break;
        }
    }
    if (entries != stack_entries) free(entries);
    return ok && syntra_json_builder_char(builder, '}');
}

typedef struct {
    char* name;
    int kind;
    int elem_kind;
    size_t offset;
} SyntraJsonFieldDesc;

typedef struct {
    uint32_t type_id;
    uint32_t parent_type_id;
    char* name;
    SyntraJsonFieldDesc* fields;
    int field_count;
} SyntraClassLayoutDesc;

static pthread_mutex_t g_class_layout_lock = PTHREAD_MUTEX_INITIALIZER;
static SyntraClassLayoutDesc* g_class_layouts = NULL;
static int g_class_layout_count = 0;
static int g_builtin_error_rtti_ready = 0;

static int syntra_gc_lookup_meta(
    const void* obj,
    uint32_t* out_type_id,
    uint32_t* out_flags,
    size_t* out_size
) {
    if (!obj) return 0;
    syntra_gc_lock_acquire(NULL);
    syntra_gc_header_t** link = syntra_gc_registry_link_locked(obj);
    syntra_gc_header_t* hdr = *link;
    if (!hdr || hdr->magic != SYNTRA_GC_MAGIC) {
        syntra_gc_lock_release();
        return 0;
    }
    if (out_type_id) *out_type_id = hdr->type_id;
    if (out_flags) *out_flags = hdr->flags;
    if (out_size) *out_size = hdr->size;
    syntra_gc_lock_release();
    return 1;
}

static uint32_t syntra_class_layout_find_or_create_id_locked(const char* name) {
    if (!name || name[0] == '\0') return 0;
    for (int i = 0; i < g_class_layout_count; i++) {
        if (strcmp(g_class_layouts[i].name, name) == 0) {
            return g_class_layouts[i].type_id;
        }
    }
    SyntraClassLayoutDesc* grown = (SyntraClassLayoutDesc*)realloc(
        g_class_layouts,
        sizeof(SyntraClassLayoutDesc) * (size_t)(g_class_layout_count + 1)
    );
    if (!grown) return 0;
    g_class_layouts = grown;
    SyntraClassLayoutDesc* entry = &g_class_layouts[g_class_layout_count];
    memset(entry, 0, sizeof(*entry));
    entry->type_id = (uint32_t)(g_class_layout_count + 1);
    entry->name = strdup(name);
    if (!entry->name) return 0;
    g_class_layout_count++;
    return entry->type_id;
}

void syntra_class_layout_register(const char* name, const char* spec) {
    if (!name || name[0] == '\0' || !spec) return;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_class_layout_lock);
    uint32_t tid = syntra_class_layout_find_or_create_id_locked(name);
    if (tid == 0) {
        pthread_mutex_unlock(&g_class_layout_lock);
        syntra_gc_rt_lock_exit();
        return;
    }
    SyntraClassLayoutDesc* desc = &g_class_layouts[tid - 1];
    for (int i = 0; i < desc->field_count; i++) {
        free(desc->fields[i].name);
    }
    free(desc->fields);
    desc->fields = NULL;
    desc->field_count = 0;

    const char* cur = spec;
    while (*cur && desc->field_count < (int)SYNTRA_JSON_MAX_VALUES) {
        const char* semi = strchr(cur, ';');
        size_t seg_len = semi ? (size_t)(semi - cur) : strlen(cur);
        if (seg_len > 0) {
            char* seg = (char*)malloc(seg_len + 1);
            if (!seg) break;
            memcpy(seg, cur, seg_len);
            seg[seg_len] = '\0';
            char* c1 = strchr(seg, ':');
            char* c2 = c1 ? strchr(c1 + 1, ':') : NULL;
            char* c3 = c2 ? strchr(c2 + 1, ':') : NULL;
            if (c1 && c2 && c3) {
                *c1 = '\0';
                *c2 = '\0';
                *c3 = '\0';
                int kind = atoi(c1 + 1);
                int elem_kind = atoi(c2 + 1);
                unsigned long long off_u = strtoull(c3 + 1, NULL, 10);
                SyntraJsonFieldDesc* f_grown = (SyntraJsonFieldDesc*)realloc(
                    desc->fields,
                    sizeof(SyntraJsonFieldDesc) * (size_t)(desc->field_count + 1)
                );
                if (f_grown) {
                    desc->fields = f_grown;
                    desc->fields[desc->field_count].name = strdup(seg);
                    desc->fields[desc->field_count].kind = kind;
                    desc->fields[desc->field_count].elem_kind = elem_kind;
                    desc->fields[desc->field_count].offset = (size_t)off_u;
                    desc->field_count++;
                }
            }
            free(seg);
        }
        if (!semi) break;
        cur = semi + 1;
    }
    pthread_mutex_unlock(&g_class_layout_lock);
    syntra_gc_rt_lock_exit();
}

// Thread-local cache mapping immutable class-name literal pointers to their append-only type_id.
// Eliminates g_class_layout_lock contention and linear strcmp scans on every object construction.
#define SYNTRA_TYPE_ID_CACHE_SIZE 16
typedef struct {
    const char* name_ptr;
    uint32_t type_id;
} syntra_type_id_cache_entry_t;
static __thread syntra_type_id_cache_entry_t tl_type_id_cache[SYNTRA_TYPE_ID_CACHE_SIZE];
static __thread uint32_t tl_type_id_cache_next = 0;

void syntra_obj_set_type(void* obj, const char* class_name) {
    if (!obj || !class_name || class_name[0] == '\0') return;
    uint32_t tid = 0;
    for (int i = 0; i < SYNTRA_TYPE_ID_CACHE_SIZE; i++) {
        if (tl_type_id_cache[i].name_ptr == class_name && tl_type_id_cache[i].type_id != 0) {
            tid = tl_type_id_cache[i].type_id;
            break;
        }
    }
    if (tid == 0) {
        syntra_gc_rt_lock_enter();
        pthread_mutex_lock(&g_class_layout_lock);
        tid = syntra_class_layout_find_or_create_id_locked(class_name);
        pthread_mutex_unlock(&g_class_layout_lock);
        syntra_gc_rt_lock_exit();
        if (tid == 0) return;
        uint32_t slot = tl_type_id_cache_next++ & (SYNTRA_TYPE_ID_CACHE_SIZE - 1u);
        tl_type_id_cache[slot].name_ptr = class_name;
        tl_type_id_cache[slot].type_id = tid;
    }

    syntra_gc_lock_acquire(NULL);
    uintptr_t addr = (uintptr_t)obj;
    if (g_gc_live_obj_count > 0 && addr >= g_gc_obj_min_addr && addr <= g_gc_obj_max_addr) {
        syntra_gc_header_t** link = syntra_gc_registry_link_locked(obj);
        syntra_gc_header_t* hdr = *link;
        if (hdr && hdr->magic == SYNTRA_GC_MAGIC) {
            hdr->type_id = tid;
        }
    }
    syntra_gc_lock_release();
}

const char* syntra_obj_get_type(void* obj) {
    if (!obj || (uintptr_t)obj < 4096u) return "";
    uint32_t tid = 0;
    syntra_gc_lock_acquire(NULL);
    uintptr_t addr = (uintptr_t)obj;
    if (g_gc_live_obj_count > 0 && addr >= g_gc_obj_min_addr && addr <= g_gc_obj_max_addr) {
        syntra_gc_header_t** link = syntra_gc_registry_link_locked(obj);
        syntra_gc_header_t* hdr = *link;
        if (hdr && hdr->magic == SYNTRA_GC_MAGIC) {
            tid = hdr->type_id;
        }
    }
    syntra_gc_lock_release();
    if (tid == 0) return "";
    const char* name = "";
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_class_layout_lock);
    if ((int)tid <= g_class_layout_count && g_class_layouts[tid - 1].name) {
        name = g_class_layouts[tid - 1].name;
    }
    pthread_mutex_unlock(&g_class_layout_lock);
    syntra_gc_rt_lock_exit();
    return name;
}

// ─── Class Hierarchy RTTI & Structured Error Runtime ──────────────────────────

static void syntra_ensure_builtin_error_rtti_locked(void) {
    if (g_builtin_error_rtti_ready) return;
    g_builtin_error_rtti_ready = 1;
    (void)syntra_class_layout_find_or_create_id_locked("StackFrame");
    uint32_t error_tid = syntra_class_layout_find_or_create_id_locked("Error");
    static const char* const k_builtin_subclasses[] = {
        "NullReferenceError",
        "IndexOutOfBoundsError",
        "DivisionByZeroError",
        "ValueError",
        "IoError",
        "NetworkError",
        "TimeoutError",
        "DatabaseError"
    };
    for (size_t i = 0; i < sizeof(k_builtin_subclasses) / sizeof(k_builtin_subclasses[0]); i++) {
        uint32_t sub_tid = syntra_class_layout_find_or_create_id_locked(k_builtin_subclasses[i]);
        if (sub_tid > 0 && (int)sub_tid <= g_class_layout_count && error_tid > 0) {
            g_class_layouts[sub_tid - 1].parent_type_id = error_tid;
        }
    }
}

void syntra_class_register_parent(const char* child_name, const char* parent_name) {
    if (!child_name || child_name[0] == '\0' || !parent_name || parent_name[0] == '\0') return;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_class_layout_lock);
    syntra_ensure_builtin_error_rtti_locked();
    uint32_t child_tid = syntra_class_layout_find_or_create_id_locked(child_name);
    uint32_t parent_tid = syntra_class_layout_find_or_create_id_locked(parent_name);
    if (child_tid > 0 && parent_tid > 0 && (int)child_tid <= g_class_layout_count) {
        g_class_layouts[child_tid - 1].parent_type_id = parent_tid;
    }
    pthread_mutex_unlock(&g_class_layout_lock);
    syntra_gc_rt_lock_exit();
}

int64_t syntra_obj_is_instance(void* obj, const char* target_class) {
    if (!obj || (uintptr_t)obj < 4096u || !target_class || target_class[0] == '\0') return 0;
    uint32_t tid = 0;
    syntra_gc_lock_acquire(NULL);
    uintptr_t addr = (uintptr_t)obj;
    if (g_gc_live_obj_count > 0 && addr >= g_gc_obj_min_addr && addr <= g_gc_obj_max_addr) {
        syntra_gc_header_t** link = syntra_gc_registry_link_locked(obj);
        syntra_gc_header_t* hdr = *link;
        if (hdr && hdr->magic == SYNTRA_GC_MAGIC) {
            tid = hdr->type_id;
        }
    }
    syntra_gc_lock_release();
    if (tid == 0) return 0;

    int64_t matched = 0;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_class_layout_lock);
    syntra_ensure_builtin_error_rtti_locked();
    uint32_t target_tid = 0;
    for (int i = 0; i < g_class_layout_count; i++) {
        if (g_class_layouts[i].name && strcmp(g_class_layouts[i].name, target_class) == 0) {
            target_tid = g_class_layouts[i].type_id;
            break;
        }
    }
    if (target_tid != 0) {
        uint32_t cur = tid;
        for (int depth = 0; depth < 64 && cur != 0 && (int)cur <= g_class_layout_count; depth++) {
            if (cur == target_tid) {
                matched = 1;
                break;
            }
            cur = g_class_layouts[cur - 1].parent_type_id;
        }
    }
    pthread_mutex_unlock(&g_class_layout_lock);
    syntra_gc_rt_lock_exit();
    return matched;
}

typedef struct {
    char* function;
    char* file;
    int64_t line;
    int64_t column;
} syntra_stack_frame_obj_t;

typedef struct syntra_error_obj {
    char* name;
    char* message;
    char* code;
    char* stack;
    void* frames;
    struct syntra_error_obj* cause;
} syntra_error_obj_t;

typedef struct {
    char* data;
    size_t len;
    size_t cap;
} syntra_err_sbuf_t;

static int syntra_err_sbuf_reserve(syntra_err_sbuf_t* sb, size_t extra) {
    if (extra > SIZE_MAX - sb->len - 1u) return 0;
    size_t need = sb->len + extra + 1u;
    if (need <= sb->cap) return 1;
    size_t new_cap = sb->cap ? sb->cap : 128u;
    while (new_cap < need) {
        if (new_cap > SIZE_MAX / 2u) {
            new_cap = need;
            break;
        }
        new_cap *= 2u;
    }
    char* grown = (char*)realloc(sb->data, new_cap);
    if (!grown) return 0;
    sb->data = grown;
    sb->cap = new_cap;
    return 1;
}

static void syntra_err_sbuf_append_n(syntra_err_sbuf_t* sb, const char* s, size_t n) {
    if (!s || n == 0) return;
    if (!syntra_err_sbuf_reserve(sb, n)) return;
    memcpy(sb->data + sb->len, s, n);
    sb->len += n;
    sb->data[sb->len] = '\0';
}

static void syntra_err_sbuf_append(syntra_err_sbuf_t* sb, const char* s) {
    if (!s) return;
    syntra_err_sbuf_append_n(sb, s, strlen(s));
}

static void syntra_err_sbuf_append_spaces(syntra_err_sbuf_t* sb, size_t count) {
    if (count == 0) return;
    if (!syntra_err_sbuf_reserve(sb, count)) return;
    memset(sb->data + sb->len, ' ', count);
    sb->len += count;
    sb->data[sb->len] = '\0';
}

static char* syntra_dup_owned_str(const char* s) {
    const char* src = s ? s : "";
    size_t len = strlen(src);
    char* copy = (char*)malloc(len + 1u);
    if (!copy) return (char*)"";
    memcpy(copy, src, len + 1u);
    return syntra_owned_string_register(copy);
}

static int syntra_contains_ascii_ci(const char* haystack, const char* needle) {
    if (!haystack || !needle || needle[0] == '\0') return 0;
    size_t nlen = strlen(needle);
    for (const char* p = haystack; *p != '\0'; p++) {
        size_t i = 0;
        while (i < nlen && p[i] != '\0') {
            int c1 = tolower((unsigned char)p[i]);
            int c2 = tolower((unsigned char)needle[i]);
            if (c1 != c2) break;
            i++;
        }
        if (i == nlen) return 1;
    }
    return 0;
}

static const char* syntra_classify_error_class(const char* msg) {
    if (!msg) return "Error";
    if (syntra_contains_ascii_ci(msg, "division by zero") || syntra_contains_ascii_ci(msg, "modulo by zero")) {
        return "DivisionByZeroError";
    }
    if (syntra_contains_ascii_ci(msg, "out of bounds")
        || syntra_contains_ascii_ci(msg, "outside length")
        || syntra_contains_ascii_ci(msg, "outside the valid range")
        || syntra_contains_ascii_ci(msg, "out of range")) {
        return "IndexOutOfBoundsError";
    }
    if (syntra_contains_ascii_ci(msg, "null")) {
        return "NullReferenceError";
    }
    if (syntra_contains_ascii_ci(msg, "timeout") || syntra_contains_ascii_ci(msg, "timed out")) {
        return "TimeoutError";
    }
    if (syntra_contains_ascii_ci(msg, "sqlite")
        || syntra_contains_ascii_ci(msg, "postgres")
        || syntra_contains_ascii_ci(msg, "mysql")
        || syntra_contains_ascii_ci(msg, "database")
        || syntra_contains_ascii_ci(msg, "sql ")) {
        return "DatabaseError";
    }
    if (syntra_contains_ascii_ci(msg, "tcp")
        || syntra_contains_ascii_ci(msg, "tls")
        || syntra_contains_ascii_ci(msg, "http")
        || syntra_contains_ascii_ci(msg, "websocket")
        || syntra_contains_ascii_ci(msg, "smtp")
        || syntra_contains_ascii_ci(msg, "socket")
        || syntra_contains_ascii_ci(msg, "connect")
        || syntra_contains_ascii_ci(msg, "iopoller")
        || syntra_contains_ascii_ci(msg, "kqueue")
        || syntra_contains_ascii_ci(msg, "epoll")
        || syntra_contains_ascii_ci(msg, "iocp")) {
        return "NetworkError";
    }
    if (syntra_contains_ascii_ci(msg, "json")
        || syntra_contains_ascii_ci(msg, "regex")
        || syntra_contains_ascii_ci(msg, "parse")
        || syntra_contains_ascii_ci(msg, "invalid")) {
        return "ValueError";
    }
    if (syntra_contains_ascii_ci(msg, "file")
        || syntra_contains_ascii_ci(msg, "dir")
        || syntra_contains_ascii_ci(msg, "no such file")
        || syntra_contains_ascii_ci(msg, "permission denied")) {
        return "IoError";
    }
    return "Error";
}

static char* syntra_format_frames_array(void* frames_ptr) {
    if (!frames_ptr) return syntra_dup_owned_str("");
    syntra_array_t* arr = (syntra_array_t*)frames_ptr;
    if (arr->length <= 0 || !arr->elements) return syntra_dup_owned_str("");

    size_t max_fn_len = 0;
    int64_t count = arr->length > 128 ? 128 : arr->length;
    for (int64_t i = 0; i < count; i++) {
        syntra_stack_frame_obj_t* fr = (syntra_stack_frame_obj_t*)(intptr_t)arr->elements[i];
        if (!fr) continue;
        const char* fn = fr->function ? fr->function : "<unknown>";
        size_t flen = strlen(fn);
        if (flen > max_fn_len) max_fn_len = flen;
    }
    if (max_fn_len > 36u) max_fn_len = 36u;

    syntra_err_sbuf_t sb = { NULL, 0, 0 };
    for (int64_t i = 0; i < count; i++) {
        syntra_stack_frame_obj_t* fr = (syntra_stack_frame_obj_t*)(intptr_t)arr->elements[i];
        if (!fr) continue;
        if (sb.len > 0) syntra_err_sbuf_append(&sb, "\n");
        const char* fn = fr->function ? fr->function : "<unknown>";
        const char* file = fr->file ? fr->file : "<unknown>";
        size_t flen = strlen(fn);
        size_t pad = (max_fn_len > flen) ? (max_fn_len - flen) : 0u;
        syntra_err_sbuf_append(&sb, "  at ");
        syntra_err_sbuf_append(&sb, fn);
        syntra_err_sbuf_append_spaces(&sb, pad);
        char loc_buf[64];
        snprintf(loc_buf, sizeof(loc_buf), ":%lld:%lld)", (long long)fr->line, (long long)fr->column);
        syntra_err_sbuf_append(&sb, " (");
        syntra_err_sbuf_append(&sb, file);
        syntra_err_sbuf_append(&sb, loc_buf);
    }
    if (!sb.data) return syntra_dup_owned_str("");
    return syntra_owned_string_register(sb.data);
}

static void syntra_error_ensure_fields(syntra_error_obj_t* err) {
    if (!err) return;
    if (!err->name || err->name[0] == '\0') {
        const char* ty = syntra_obj_get_type(err);
        err->name = syntra_dup_owned_str((ty && ty[0] != '\0') ? ty : "Error");
    }
    if (!err->message) err->message = syntra_dup_owned_str("");
    if (!err->code) err->code = syntra_dup_owned_str("");
    if (!err->stack) err->stack = syntra_dup_owned_str("");
    if (!err->frames) err->frames = syntra_alloc_array(0);
}

void* syntra_error_new(const char* class_name, const char* message) {
    const char* cls = (class_name && class_name[0] != '\0') ? class_name : "Error";
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_class_layout_lock);
    syntra_ensure_builtin_error_rtti_locked();
    pthread_mutex_unlock(&g_class_layout_lock);
    syntra_gc_rt_lock_exit();

    syntra_error_obj_t* err = (syntra_error_obj_t*)syntra_alloc((int64_t)sizeof(syntra_error_obj_t));
    if (!err) return NULL;
    memset(err, 0, sizeof(*err));
    syntra_obj_set_type(err, cls);
    err->name = syntra_dup_owned_str(cls);
    err->message = syntra_dup_owned_str(message ? message : "");
    err->code = syntra_dup_owned_str("");
    err->stack = syntra_dup_owned_str("");
    err->frames = syntra_alloc_array(0);
    err->cause = NULL;
    return err;
}

void* syntra_error_with_code(void* err_obj, const char* code) {
    if (!err_obj) return NULL;
    syntra_error_obj_t* err = (syntra_error_obj_t*)err_obj;
    err->code = syntra_dup_owned_str(code ? code : "");
    return err_obj;
}

void* syntra_error_with_cause(void* err_obj, void* cause_obj) {
    if (!err_obj) return NULL;
    syntra_error_obj_t* err = (syntra_error_obj_t*)err_obj;
    err->cause = (syntra_error_obj_t*)cause_obj;
    return err_obj;
}

int64_t syntra_error_has_cause(void* err_obj) {
    if (!err_obj) return 0;
    syntra_error_obj_t* err = (syntra_error_obj_t*)err_obj;
    return err->cause != NULL ? 1 : 0;
}

void* syntra_error_wrap(const char* message, void* cause_obj) {
    void* err = syntra_error_new("Error", message ? message : "");
    if (err) {
        ((syntra_error_obj_t*)err)->cause = (syntra_error_obj_t*)cause_obj;
    }
    return err;
}

char* syntra_stack_frame_to_string(void* frame_obj) {
    if (!frame_obj) return syntra_dup_owned_str("at <unknown> (<unknown>:0:0)");
    syntra_stack_frame_obj_t* fr = (syntra_stack_frame_obj_t*)frame_obj;
    const char* fn = fr->function ? fr->function : "<unknown>";
    const char* file = fr->file ? fr->file : "<unknown>";
    syntra_err_sbuf_t sb = { NULL, 0, 0 };
    char loc_buf[64];
    snprintf(loc_buf, sizeof(loc_buf), ":%lld:%lld)", (long long)fr->line, (long long)fr->column);
    syntra_err_sbuf_append(&sb, "at ");
    syntra_err_sbuf_append(&sb, fn);
    syntra_err_sbuf_append(&sb, " (");
    syntra_err_sbuf_append(&sb, file);
    syntra_err_sbuf_append(&sb, loc_buf);
    if (!sb.data) return syntra_dup_owned_str("");
    return syntra_owned_string_register(sb.data);
}

static void syntra_format_error_chain_buf(
    syntra_err_sbuf_t* sb,
    const syntra_error_obj_t* err,
    int unhandled_prefix,
    const void** visited,
    int* visited_count,
    int depth
) {
    if (!err) return;
    if (depth >= 16) {
        syntra_err_sbuf_append(sb, "[circular cause]");
        return;
    }
    for (int i = 0; i < *visited_count; i++) {
        if (visited[i] == (const void*)err) {
            syntra_err_sbuf_append(sb, "[circular cause]");
            return;
        }
    }
    if (*visited_count < 17) {
        visited[(*visited_count)++] = (const void*)err;
    }

    const char* name = (err->name && err->name[0] != '\0') ? err->name : "Error";
    const char* code = err->code ? err->code : "";
    const char* msg = err->message ? err->message : "";
    const char* stack = err->stack ? err->stack : "";

    if (unhandled_prefix && depth == 0) {
        syntra_err_sbuf_append(sb, "Unhandled ");
    }
    syntra_err_sbuf_append(sb, name);
    if (code[0] != '\0') {
        syntra_err_sbuf_append(sb, " [");
        syntra_err_sbuf_append(sb, code);
        syntra_err_sbuf_append(sb, "]");
    }
    syntra_err_sbuf_append(sb, ": ");
    syntra_err_sbuf_append(sb, msg);

    if (stack[0] != '\0') {
        if (unhandled_prefix && depth == 0) {
            syntra_err_sbuf_append(sb, "\nStack trace (most recent call first):\n");
        } else {
            syntra_err_sbuf_append(sb, "\n");
        }
        syntra_err_sbuf_append(sb, stack);
    }

    if (err->cause) {
        syntra_err_sbuf_append(sb, "\n\nCaused by: ");
        syntra_format_error_chain_buf(sb, err->cause, 0, visited, visited_count, depth + 1);
    }
}

char* syntra_error_to_string(void* err_obj) {
    if (!err_obj) return syntra_dup_owned_str("Error: ");
    syntra_error_obj_t* err = (syntra_error_obj_t*)err_obj;
    syntra_error_ensure_fields(err);
    syntra_err_sbuf_t sb = { NULL, 0, 0 };
    const void* visited[17];
    int visited_count = 0;
    syntra_format_error_chain_buf(&sb, err, 0, visited, &visited_count, 0);
    if (!sb.data) return syntra_dup_owned_str("");
    return syntra_owned_string_register(sb.data);
}

void syntra_set_typed_error(const char* class_name, const char* code, const char* msg) {
    const char* safe_msg = msg ? msg : "Runtime error";
    const char* safe_cls = (class_name && class_name[0] != '\0') ? class_name : "Error";
    if (g_syntra_last_error) {
        free(g_syntra_last_error);
    }
    g_syntra_last_error = strdup(safe_msg);

    if (tl_in_error_alloc) return;
    tl_in_error_alloc = 1;
    void* err = syntra_error_new(safe_cls, safe_msg);
    if (err && code && code[0] != '\0') {
        ((syntra_error_obj_t*)err)->code = syntra_dup_owned_str(code);
    }
    syntra_tl_set_active_error(err);
    tl_in_error_alloc = 0;
}

void syntra_set_error(const char* msg) {
    const char* safe_msg = msg ? msg : "Runtime error";
    const char* cls = syntra_classify_error_class(safe_msg);
    syntra_set_typed_error(cls, "", safe_msg);
}

void* syntra_get_error_obj(void) {
    void* err = syntra_tl_get_active_error();
    if (err) return err;
    if (g_syntra_last_error && !tl_in_error_alloc) {
        tl_in_error_alloc = 1;
        const char* cls = syntra_classify_error_class(g_syntra_last_error);
        err = syntra_error_new(cls, g_syntra_last_error);
        syntra_tl_set_active_error(err);
        tl_in_error_alloc = 0;
        return err;
    }
    return NULL;
}

char* syntra_get_error(void) {
    void* err_ptr = syntra_tl_get_active_error();
    if (err_ptr) {
        syntra_error_obj_t* err = (syntra_error_obj_t*)err_ptr;
        if (err->message) {
            return syntra_dup_owned_str(err->message);
        }
    }
    return syntra_dup_owned_str(g_syntra_last_error ? g_syntra_last_error : "");
}

int64_t syntra_has_error(void) {
    return (syntra_tl_get_active_error() != NULL || g_syntra_last_error != NULL) ? 1 : 0;
}

void syntra_clear_error(void) {
    syntra_tl_set_active_error(NULL);
    if (g_syntra_last_error) {
        free(g_syntra_last_error);
        g_syntra_last_error = NULL;
    }
}

void syntra_trace_push(const char* fn, const char* file, int64_t line, int64_t col) {
    if (tl_in_error_alloc) return;
    syntra_error_obj_t* err = (syntra_error_obj_t*)syntra_get_error_obj();
    if (!err) return;
    tl_in_error_alloc = 1;
    syntra_error_ensure_fields(err);
    syntra_array_t* arr = (syntra_array_t*)err->frames;
    if (arr && arr->length < 128) {
        syntra_stack_frame_obj_t* frame = (syntra_stack_frame_obj_t*)syntra_alloc((int64_t)sizeof(syntra_stack_frame_obj_t));
        if (frame) {
            memset(frame, 0, sizeof(*frame));
            syntra_obj_set_type(frame, "StackFrame");
            frame->function = syntra_dup_owned_str((fn && fn[0] != '\0') ? fn : "<unknown>");
            frame->file = syntra_dup_owned_str((file && file[0] != '\0') ? file : "<unknown>");
            frame->line = line;
            frame->column = col;
            syntra_array_push(arr, (int64_t)(intptr_t)frame);
            err->stack = syntra_format_frames_array(arr);
        }
    }
    tl_in_error_alloc = 0;
}

void syntra_throw_error(void* err_obj, const char* fn, const char* file, int64_t line, int64_t col) {
    if (!err_obj) {
        syntra_set_typed_error("Error", "", "Runtime error");
        syntra_trace_push(fn, file, line, col);
        return;
    }
    syntra_error_obj_t* err = (syntra_error_obj_t*)err_obj;
    if (!tl_in_error_alloc) {
        tl_in_error_alloc = 1;
        syntra_error_ensure_fields(err);
        tl_in_error_alloc = 0;
    }
    syntra_tl_set_active_error(err);
    if (g_syntra_last_error) {
        free(g_syntra_last_error);
    }
    g_syntra_last_error = strdup(err->message ? err->message : "Runtime error");
    syntra_array_t* arr = (syntra_array_t*)err->frames;
    if (!arr || arr->length == 0) {
        syntra_trace_push(fn, file, line, col);
    }
}

void syntra_rethrow_error(void* err_obj) {
    if (!err_obj) {
        syntra_set_typed_error("Error", "", "Bare 'throw;' executed outside of a 'catch' block");
        return;
    }
    syntra_error_obj_t* err = (syntra_error_obj_t*)err_obj;
    syntra_tl_set_active_error(err);
    if (g_syntra_last_error) {
        free(g_syntra_last_error);
    }
    g_syntra_last_error = strdup(err->message ? err->message : "Runtime error");
}

void syntra_print_unhandled_error(void* err_obj) {
    syntra_error_obj_t* err = (syntra_error_obj_t*)(err_obj ? err_obj : syntra_get_error_obj());
    if (!err) {
        fprintf(stderr, "Unhandled Error: %s\n", g_syntra_last_error ? g_syntra_last_error : "Runtime error");
        fflush(stderr);
        return;
    }
    syntra_err_sbuf_t sb = { NULL, 0, 0 };
    const void* visited[17];
    int visited_count = 0;
    syntra_format_error_chain_buf(&sb, err, 1, visited, &visited_count, 0);
    if (sb.data) {
        fprintf(stderr, "%s\n", sb.data);
        free(sb.data);
    } else {
        fprintf(stderr, "Unhandled Error: %s\n", err->message ? err->message : "Runtime error");
    }
    fflush(stderr);
}

char* syntra_obj_to_str(void* obj) {
    if (!obj) {
        return syntra_owned_string_register(strdup("null"));
    }
    if (syntra_obj_is_instance(obj, "Error")) {
        return syntra_error_to_string(obj);
    }
    if (syntra_obj_is_instance(obj, "StackFrame")) {
        return syntra_stack_frame_to_string(obj);
    }
    const char* ty = syntra_obj_get_type(obj);
    if (ty && ty[0] != '\0') {
        size_t n = strlen(ty) + 12;
        char* buf = (char*)malloc(n);
        if (!buf) return (char*)"[Object]";
        snprintf(buf, n, "[Object %s]", ty);
        return syntra_owned_string_register(buf);
    }
    return syntra_owned_string_register(strdup("[Object]"));
}

static int syntra_is_tracked_string_ptr(const void* ptr) {
    if (!ptr) return 0;
    uintptr_t addr = (uintptr_t)ptr;
    if (addr < 4096u) return 0;
    if (syntra_is_small_int_str((const char*)ptr)) return 1;
    uintptr_t ascii_start = (uintptr_t)s_ascii_table;
    if (addr >= ascii_start && addr - ascii_start < sizeof(s_ascii_table)) return 1;

    int found = 0;
    SYNTRA_LOCK_IF_MT(&g_syntra_string_registry_lock);
    if (g_gc_str_hdr_count > 0 && addr >= g_gc_str_min_addr && addr <= g_gc_str_max_addr) {
        syntra_str_hdr_t* hdr = *syntra_string_registry_link_locked((const char*)ptr);
        if (hdr && hdr->magic == SYNTRA_STR_MAGIC) {
            found = 1;
        }
    }
    if (!found && g_gc_owned_str_count > 0 && addr >= g_gc_owned_min_addr && addr <= g_gc_owned_max_addr) {
        size_t ob = syntra_string_registry_bucket((const char*)ptr);
        for (syntra_owned_string_node_t* node = g_syntra_owned_strings[ob]; node; node = node->next) {
            if (node->value == (char*)ptr) {
                found = 1;
                break;
            }
        }
    }
    SYNTRA_UNLOCK_IF_MT(&g_syntra_string_registry_lock);
    return found;
}

char* syntra_any_to_str(int64_t val) {
    if (val == 0) {
        return syntra_int_to_str(0);
    }
    const void* ptr = (const void*)(uintptr_t)val;
    if (syntra_is_tracked_string_ptr(ptr)) {
        return (char*)ptr;
    }
    if ((uintptr_t)val >= 4096u) {
        if (syntra_is_registered_map(ptr, NULL)) {
            return syntra_owned_string_register(strdup("[Map]"));
        }
        uint32_t type_id = 0;
        uint32_t flags = 0;
        size_t obj_size = 0;
        if (syntra_gc_lookup_meta(ptr, &type_id, &flags, &obj_size)) {
            if (flags & SYNTRA_GC_FLAG_ARRAY) {
                return syntra_owned_string_register(strdup("[Array]"));
            }
            return syntra_obj_to_str((void*)ptr);
        }
    }
    return syntra_int_to_str(val);
}

static int syntra_json_append_array_with_kind(
    syntra_json_builder_t* builder,
    const syntra_array_t* arr,
    int elem_kind,
    const void** ancestors,
    size_t depth
) {
    if (!arr) return syntra_json_builder_append(builder, "null", 4);
    if (depth >= SYNTRA_JSON_MAX_DEPTH) return 0;
    if (elem_kind < 0 || arr->length < 0 || (size_t)arr->length > SYNTRA_JSON_MAX_VALUES) {
        return 0;
    }
    for (size_t i = 0; i < depth; i++) {
        if (ancestors[i] == (const void*)arr) return 0;
    }
    ancestors[depth] = (const void*)arr;
    int ok = syntra_json_builder_char(builder, '[');
    for (int64_t i = 0; ok && i < arr->length; i++) {
        if (i > 0 && !syntra_json_builder_char(builder, ',')) {
            ok = 0;
            break;
        }
        if (!syntra_json_append_typed_value(
                builder,
                elem_kind,
                arr->elements[i],
                ancestors,
                depth + 1
            )) {
            ok = 0;
            break;
        }
    }
    return ok && syntra_json_builder_char(builder, ']');
}

static int syntra_json_append_object_ref(
    syntra_json_builder_t* builder,
    const void* obj,
    const void** ancestors,
    size_t depth
) {
    if (!obj) return syntra_json_builder_append(builder, "null", 4);
    if (depth >= SYNTRA_JSON_MAX_DEPTH) return 0;
    if (syntra_is_registered_map(obj, NULL)) {
        return syntra_json_append_map(builder, (const syntra_map_t*)obj, ancestors, depth);
    }

    uint32_t type_id = 0;
    uint32_t flags = 0;
    size_t obj_size = 0;
    if (!syntra_gc_lookup_meta(obj, &type_id, &flags, &obj_size)) {
        return 0;
    }
    if (flags & SYNTRA_GC_FLAG_ARRAY) {
        SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
        int has_meta = syntra_json_array_meta_find_locked((const syntra_array_t*)obj) != NULL;
        SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
        if (has_meta) {
            return syntra_json_append_typed_value(builder, 7, (int64_t)obj, ancestors, depth);
        }
        return 0;
    }
    if (type_id == 0) return 0;

    for (size_t i = 0; i < depth; i++) {
        if (ancestors[i] == obj) return 0;
    }
    ancestors[depth] = obj;

    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_class_layout_lock);
    if (type_id > (uint32_t)g_class_layout_count) {
        pthread_mutex_unlock(&g_class_layout_lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    const SyntraClassLayoutDesc* desc = &g_class_layouts[type_id - 1];
    int field_count = desc->field_count;
    SyntraJsonFieldDesc* fields_copy = field_count > 0
        ? (SyntraJsonFieldDesc*)malloc(sizeof(SyntraJsonFieldDesc) * (size_t)field_count)
        : NULL;
    if (field_count > 0 && !fields_copy) {
        pthread_mutex_unlock(&g_class_layout_lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    for (int i = 0; i < field_count; i++) {
        fields_copy[i].name = desc->fields[i].name ? strdup(desc->fields[i].name) : NULL;
        fields_copy[i].kind = desc->fields[i].kind;
        fields_copy[i].elem_kind = desc->fields[i].elem_kind;
        fields_copy[i].offset = desc->fields[i].offset;
    }
    pthread_mutex_unlock(&g_class_layout_lock);
    syntra_gc_rt_lock_exit();

    const char* bytes = (const char*)obj;
    int ok = syntra_json_builder_char(builder, '{');
    for (int i = 0; ok && i < field_count; i++) {
        if (i > 0 && !syntra_json_builder_char(builder, ',')) {
            ok = 0;
            break;
        }
        const char* fname = fields_copy[i].name ? fields_copy[i].name : "";
        if (!syntra_json_append_string(builder, fname) ||
            !syntra_json_builder_char(builder, ':')) {
            ok = 0;
            break;
        }
        size_t off = fields_copy[i].offset;
        int fkind = fields_copy[i].kind;
        size_t need = (fkind == 3) ? 1 : 8;
        if (off > obj_size || need > obj_size - off) {
            ok = 0;
            break;
        }
        if (fkind == 0) {
            int64_t v = 0;
            memcpy(&v, bytes + off, sizeof(v));
            ok = syntra_json_append_typed_value(builder, 0, v, ancestors, depth + 1);
        } else if (fkind == 1) {
            const char* s = NULL;
            memcpy(&s, bytes + off, sizeof(s));
            ok = syntra_json_append_typed_value(builder, 1, (int64_t)s, ancestors, depth + 1);
        } else if (fkind == 2) {
            const void* m = NULL;
            memcpy(&m, bytes + off, sizeof(m));
            ok = m
                ? syntra_json_append_map(builder, (const syntra_map_t*)m, ancestors, depth + 1)
                : syntra_json_builder_append(builder, "null", 4);
        } else if (fkind == 3) {
            uint8_t b = 0;
            memcpy(&b, bytes + off, 1);
            ok = syntra_json_append_typed_value(builder, 3, b ? 1 : 0, ancestors, depth + 1);
        } else if (fkind == 5) {
            int64_t bits = 0;
            memcpy(&bits, bytes + off, sizeof(bits));
            ok = syntra_json_append_typed_value(builder, 5, bits, ancestors, depth + 1);
        } else if (fkind == 6) {
            const void* sub = NULL;
            memcpy(&sub, bytes + off, sizeof(sub));
            ok = syntra_json_append_object_ref(builder, sub, ancestors, depth + 1);
        } else if (fkind == 8) {
            const void* arr = NULL;
            memcpy(&arr, bytes + off, sizeof(arr));
            if (!arr) {
                ok = syntra_json_builder_append(builder, "null", 4);
            } else {
                uint32_t aflags = 0;
                if (!syntra_gc_lookup_meta(arr, NULL, &aflags, NULL) ||
                    !(aflags & SYNTRA_GC_FLAG_ARRAY)) {
                    ok = 0;
                } else {
                    ok = syntra_json_append_array_with_kind(
                        builder,
                        (const syntra_array_t*)arr,
                        fields_copy[i].elem_kind,
                        ancestors,
                        depth + 1
                    );
                }
            }
        } else {
            ok = 0;
        }
    }
    for (int i = 0; i < field_count; i++) {
        free(fields_copy[i].name);
    }
    free(fields_copy);
    return ok && syntra_json_builder_char(builder, '}');
}

char* syntra_json_stringify_object(void* obj_ptr) {
    if (!obj_ptr) return syntra_owned_string_register(strdup("null"));
    syntra_json_builder_t builder = {0};
    builder.capacity = 128;
    builder.data = (char*)malloc(builder.capacity);
    if (!builder.data) {
        syntra_set_error("Json.stringify could not allocate its output buffer");
        return NULL;
    }
    builder.data[0] = '\0';
    const void* ancestors[SYNTRA_JSON_MAX_DEPTH];
    if (!syntra_json_append_object_ref(&builder, obj_ptr, ancestors, 0)) {
        free(builder.data);
        syntra_set_error("Json.stringify encountered an unsupported field, invalid UTF-8, cyclic reference, or limit");
        return NULL;
    }
    return syntra_owned_string_register(builder.data);
}

char* syntra_json_stringify(void* map_ptr) {
    if (!map_ptr) return syntra_owned_string_register(strdup("null"));
    SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
    int is_json_arr = syntra_json_array_meta_find_locked((const syntra_array_t*)map_ptr) != NULL;
    SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);
    if (is_json_arr) {
        extern char* syntra_json_stringify_array(void* array_ptr, int64_t elem_kind);
        return syntra_json_stringify_array(map_ptr, -1);
    }
    syntra_json_builder_t builder = {0};
    builder.capacity = 128;
    builder.data = (char*)malloc(builder.capacity);
    if (!builder.data) {
        syntra_set_error("Json.stringify could not allocate its output buffer");
        return NULL;
    }
    builder.data[0] = '\0';
    const void* ancestors[SYNTRA_JSON_MAX_DEPTH];
    if (!syntra_json_append_object_ref(
        &builder,
        map_ptr,
        ancestors,
        0
    )) {
        free(builder.data);
        syntra_set_error("Json.stringify encountered an unsupported value, invalid UTF-8, a cyclic reference, or an output limit");
        return NULL;
    }
    return syntra_owned_string_register(builder.data);
}

char* syntra_json_stringify_int(int64_t v) {
    char buf[32];
    snprintf(buf, sizeof(buf), "%lld", (long long)v);
    char* res = strdup(buf);
    if (!res) {
        syntra_set_error("Json.stringify allocation failed");
        return NULL;
    }
    return syntra_owned_string_register(res);
}

char* syntra_json_stringify_float(double v) {
    if (!isfinite(v)) {
        syntra_set_error("JSON cannot represent a non-finite number");
        return NULL;
    }
    char* formatted = syntra_float_to_str(v);
    char* copy = strdup(formatted ? formatted : "0");
    if (formatted) syntra_owned_string_release(formatted);
    if (!copy) {
        syntra_set_error("Json.stringify allocation failed");
        return NULL;
    }
    return syntra_owned_string_register(copy);
}

char* syntra_json_stringify_bool(int64_t v) {
    char* copy = strdup(v ? "true" : "false");
    if (!copy) {
        syntra_set_error("Json.stringify allocation failed");
        return NULL;
    }
    return syntra_owned_string_register(copy);
}

char* syntra_json_stringify_str(const char* s) {
    syntra_json_builder_t builder = {0};
    builder.capacity = 64;
    builder.data = (char*)malloc(builder.capacity);
    if (!builder.data) {
        syntra_set_error("Json.stringify allocation failed");
        return NULL;
    }
    builder.data[0] = '\0';
    if (!syntra_json_append_string(&builder, s ? s : "")) {
        free(builder.data);
        syntra_set_error("Json.stringify string encoding failed or exceeded limit");
        return NULL;
    }
    return syntra_owned_string_register(builder.data);
}

char* syntra_json_stringify_array(void* array_ptr, int64_t elem_kind) {
    if (!array_ptr) return syntra_owned_string_register(strdup("[]"));
    const syntra_array_t* arr = (const syntra_array_t*)array_ptr;
    syntra_json_builder_t builder = {0};
    builder.capacity = 128;
    builder.data = (char*)malloc(builder.capacity);
    if (!builder.data) {
        syntra_set_error("Json.stringify array allocation failed");
        return NULL;
    }
    builder.data[0] = '\0';
    const void* ancestors[SYNTRA_JSON_MAX_DEPTH];

    SYNTRA_LOCK_IF_MT(&g_heap_map_registry_lock);
    const syntra_json_array_meta_t* meta = syntra_json_array_meta_find_locked(arr);
    int has_meta = (meta != NULL);
    int mutated_grown = (meta != NULL && arr->length > (int64_t)meta->count);
    SYNTRA_UNLOCK_IF_MT(&g_heap_map_registry_lock);

    if (has_meta && !(mutated_grown && elem_kind >= 0)) {
        if (!syntra_json_append_typed_value(&builder, 7, (int64_t)arr, ancestors, 0)) {
            free(builder.data);
            syntra_set_error("Json.stringify encountered an unsupported value, invalid UTF-8, or limit");
            return NULL;
        }
        return syntra_owned_string_register(builder.data);
    }

    if (!syntra_json_append_array_with_kind(&builder, arr, (int)elem_kind, ancestors, 0)) {
        free(builder.data);
        syntra_set_error("Json.stringify encountered an unsupported value, invalid UTF-8, a cyclic reference, or an output limit");
        return NULL;
    }
    return syntra_owned_string_register(builder.data);
}

char* syntra_json_stringify_unsupported(void) {
    syntra_set_error("Json.stringify does not support non-Map class objects or functions in native execution");
    return NULL;
}

// OpenAPI Schema Registry
typedef struct {
    char* name;
    char* schema_json;
} SyntraSchemaEntry;

static pthread_mutex_t g_syntra_schema_lock = PTHREAD_MUTEX_INITIALIZER;
static SyntraSchemaEntry* g_syntra_schemas = NULL;
static int g_syntra_schema_count = 0;

void syntra_schema_register(const char* name, const char* schema_json) {
    if (!name || !schema_json) return;
    SYNTRA_LOCK_IF_MT(&g_syntra_schema_lock);
    SyntraSchemaEntry* grown = (SyntraSchemaEntry*)realloc(
        g_syntra_schemas,
        sizeof(SyntraSchemaEntry) * (size_t)(g_syntra_schema_count + 1)
    );
    if (!grown) {
        SYNTRA_UNLOCK_IF_MT(&g_syntra_schema_lock);
        syntra_set_error("schema registry allocation failed");
        return;
    }
    g_syntra_schemas = grown;
    char* name_dup = strdup(name);
    char* json_dup = strdup(schema_json);
    if (!name_dup || !json_dup) {
        free(name_dup);
        free(json_dup);
        SYNTRA_UNLOCK_IF_MT(&g_syntra_schema_lock);
        syntra_set_error("schema registry string allocation failed");
        return;
    }
    g_syntra_schemas[g_syntra_schema_count].name = name_dup;
    g_syntra_schemas[g_syntra_schema_count].schema_json = json_dup;
    g_syntra_schema_count++;
    SYNTRA_UNLOCK_IF_MT(&g_syntra_schema_lock);
}

char* syntra_schema_describe(const char* name) {
    if (!name) {
        return syntra_owned_string_register(strdup("{\"type\":\"object\",\"properties\":{}}"));
    }
    SYNTRA_LOCK_IF_MT(&g_syntra_schema_lock);
    for (int i = 0; i < g_syntra_schema_count; i++) {
        if (strcmp(g_syntra_schemas[i].name, name) == 0) {
            char* copy = strdup(g_syntra_schemas[i].schema_json);
            SYNTRA_UNLOCK_IF_MT(&g_syntra_schema_lock);
            return syntra_owned_string_register(copy ? copy : strdup("{\"type\":\"object\",\"properties\":{}}"));
        }
    }
    SYNTRA_UNLOCK_IF_MT(&g_syntra_schema_lock);
    return syntra_owned_string_register(strdup("{\"type\":\"object\",\"properties\":{}}"));
}

int64_t syntra_f64_to_bits(double v) {
    int64_t bits = 0;
    memcpy(&bits, &v, sizeof(bits));
    return bits;
}

double syntra_bits_to_f64(int64_t bits) {
    double v = 0.0;
    memcpy(&v, &bits, sizeof(v));
    return v;
}

int64_t syntra_bool_to_i64(int64_t v) {
    return v ? 1 : 0;
}

#define SYNTRA_CLOSURE_MAGIC UINT64_C(0x53434C53594E5452)

typedef struct {
    uint64_t magic;
    void* fn;
    void* env;
} syntra_closure_t;

void* syntra_closure_new(void* fn, void* env) {
    if (!fn) {
        syntra_set_error("cannot construct a closure with a null function pointer");
        return NULL;
    }
    syntra_closure_t* c = (syntra_closure_t*)syntra_alloc((int64_t)sizeof(syntra_closure_t));
    if (!c) {
        syntra_set_error("failed to allocate closure");
        return NULL;
    }
    c->magic = SYNTRA_CLOSURE_MAGIC;
    c->fn = fn;
    c->env = env;
    return c;
}

// Concurrency Subsystem: Tasks & Threads (GC-managed, zero leaks for fire-and-forget tasks)
typedef struct syntra_task {
    pthread_t thread;
    int has_thread;
    void* fn;
    void* arg;
    void* env;
    int64_t has_env;
    char* error_msg;
    void* error_obj;
    int64_t argc;
    int64_t args[8];
    int64_t result;
    int joined;
    int completed;
    int gc_registered;
    int sync_initialized;
    struct syntra_task* gc_prev;
    struct syntra_task* gc_next;
    pthread_mutex_t completion_lock;
    pthread_cond_t completion_cond;
} syntra_task_t;

static pthread_mutex_t g_active_task_lock = PTHREAD_MUTEX_INITIALIZER;
static syntra_task_t* g_active_task_list = NULL;

static void syntra_task_gc_register(syntra_task_t* task) {
    if (!task) return;
    SYNTRA_LOCK_IF_MT(&g_active_task_lock);
    task->gc_prev = NULL;
    task->gc_next = g_active_task_list;
    if (g_active_task_list) g_active_task_list->gc_prev = task;
    g_active_task_list = task;
    task->gc_registered = 1;
    SYNTRA_UNLOCK_IF_MT(&g_active_task_lock);
}

static void syntra_task_gc_unregister(syntra_task_t* task) {
    if (!task) return;
    SYNTRA_LOCK_IF_MT(&g_active_task_lock);
    if (task->gc_registered) {
        if (task->gc_prev) {
            task->gc_prev->gc_next = task->gc_next;
        } else {
            g_active_task_list = task->gc_next;
        }
        if (task->gc_next) {
            task->gc_next->gc_prev = task->gc_prev;
        }
        task->gc_prev = NULL;
        task->gc_next = NULL;
        task->gc_registered = 0;
    }
    SYNTRA_UNLOCK_IF_MT(&g_active_task_lock);
}

static void syntra_task_gc_finalize(void* task_ptr) {
    if (!task_ptr) return;
    syntra_task_t* task = (syntra_task_t*)task_ptr;
    syntra_task_gc_unregister(task);
    if (task->has_thread && !task->joined) {
        pthread_detach(task->thread);
        task->joined = 1;
        task->has_thread = 0;
    }
    if (task->error_msg) {
        free(task->error_msg);
        task->error_msg = NULL;
    }
    if (task->sync_initialized) {
        pthread_mutex_destroy(&task->completion_lock);
        pthread_cond_destroy(&task->completion_cond);
        task->sync_initialized = 0;
    }
}

static void syntra_task_gc_scan_children_locked(void* task_ptr) {
    if (!task_ptr) return;
    syntra_task_t* t = (syntra_task_t*)task_ptr;
    if (t->env) syntra_gc_enqueue_ptr((uintptr_t)t->env);
    if (t->arg) syntra_gc_enqueue_ptr((uintptr_t)t->arg);
    int64_t n = t->argc;
    if (n < 0) n = 0;
    if (n > 8) n = 8;
    for (int64_t i = 0; i < n; i++) {
        syntra_gc_enqueue_ptr((uintptr_t)t->args[i]);
    }
    syntra_gc_enqueue_ptr((uintptr_t)t->result);
    if (t->error_obj) syntra_gc_enqueue_ptr((uintptr_t)t->error_obj);
}

static void syntra_gc_mark_active_tasks_locked(void) {
    int mt = syntra_is_multithreaded();
    if (mt) pthread_mutex_lock(&g_active_task_lock);
    for (syntra_task_t* t = g_active_task_list; t; t = t->gc_next) {
        // Keep in-flight tasks (and their arguments/closures) rooted until worker completes.
        // Once completed, unreachable fire-and-forget tasks are collected & finalized cleanly!
        if (!__atomic_load_n(&t->completed, __ATOMIC_ACQUIRE)) {
            syntra_gc_enqueue_ptr((uintptr_t)t);
            if (t->env) syntra_gc_enqueue_ptr((uintptr_t)t->env);
            if (t->arg) syntra_gc_enqueue_ptr((uintptr_t)t->arg);
            int64_t n = t->argc;
            if (n < 0) n = 0;
            if (n > 8) n = 8;
            for (int64_t i = 0; i < n; i++) {
                syntra_gc_enqueue_ptr((uintptr_t)t->args[i]);
            }
            syntra_gc_enqueue_ptr((uintptr_t)t->result);
            if (t->error_obj) syntra_gc_enqueue_ptr((uintptr_t)t->error_obj);
        }
    }
    if (mt) pthread_mutex_unlock(&g_active_task_lock);
}

static char* syntra_dup_cstr_local(const char* s) {
    if (!s) return NULL;
    size_t len = strlen(s);
    char* copy = (char*)malloc(len + 1);
    if (!copy) return NULL;
    memcpy(copy, s, len + 1);
    return copy;
}

static void* syntra_task_runner(void* arg) {
    syntra_task_t* task = (syntra_task_t*)arg;
    syntra_clear_error();
    int64_t res = 0;
    if (task->has_env) {
        if (task->argc == 1) {
            int64_t (*f)(void*, int64_t) = (int64_t (*)(void*, int64_t))task->fn;
            res = f(task->env, task->args[0]);
        } else {
            int64_t (*f)(void*) = (int64_t (*)(void*))task->fn;
            res = f(task->env);
        }
    } else {
        switch (task->argc) {
            case 0: {
                int64_t (*f)(void) = (int64_t (*)(void))task->fn;
                res = f();
                break;
            }
            case 1: {
                int64_t (*f)(int64_t) = (int64_t (*)(int64_t))task->fn;
                res = f(task->args[0]);
                break;
            }
            case 2: {
                int64_t (*f)(int64_t, int64_t) = (int64_t (*)(int64_t, int64_t))task->fn;
                res = f(task->args[0], task->args[1]);
                break;
            }
            case 3: {
                int64_t (*f)(int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t))task->fn;
                res = f(task->args[0], task->args[1], task->args[2]);
                break;
            }
            case 4: {
                int64_t (*f)(int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t, int64_t))task->fn;
                res = f(task->args[0], task->args[1], task->args[2], task->args[3]);
                break;
            }
            case 5: {
                int64_t (*f)(int64_t, int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t))task->fn;
                res = f(task->args[0], task->args[1], task->args[2], task->args[3], task->args[4]);
                break;
            }
            case 6: {
                int64_t (*f)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))task->fn;
                res = f(task->args[0], task->args[1], task->args[2], task->args[3], task->args[4], task->args[5]);
                break;
            }
            default: {
                int64_t (*f)(int64_t) = (int64_t (*)(int64_t))task->fn;
                res = f(task->args[0]);
                break;
            }
        }
    }
    if (syntra_has_error()) {
        void* err_obj = syntra_get_error_obj();
        task->error_obj = err_obj;
        if (!err_obj) {
            char* err = syntra_get_error();
            if (err && err[0] != '\0') {
                task->error_msg = syntra_dup_cstr_local(err);
            } else {
                task->error_msg = syntra_dup_cstr_local("Async task failed");
            }
            syntra_free(err);
        }
        syntra_clear_error();
    }
    task->result = res;
    // Release closure environment and call arguments immediately once task execution ends
    // so joined Task handles or pending sweeps never retain request-scoped graphs.
    task->env = NULL;
    task->arg = NULL;
    memset(task->args, 0, sizeof(task->args));
    task->argc = 0;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&task->completion_lock);
    __atomic_store_n(&task->completed, 1, __ATOMIC_RELEASE);
    pthread_cond_broadcast(&task->completion_cond);
    pthread_mutex_unlock(&task->completion_lock);
    syntra_gc_rt_lock_exit();
    syntra_task_gc_unregister(task);
    return (void*)res;
}

static void* syntra_task_thread_entry(void* arg) {
    syntra_gc_register_current_thread();
    void* out = syntra_task_runner(arg);
    syntra_gc_unregister_current_thread();
    return out;
}

static syntra_closure_t* syntra_unwrap_closure(void* callable) {
    if (!callable) {
        syntra_set_error("attempted to invoke a null callable");
        return NULL;
    }
    syntra_closure_t* c = (syntra_closure_t*)callable;
    if (c->magic != SYNTRA_CLOSURE_MAGIC || !c->fn) {
        syntra_set_error("invalid callable reference");
        return NULL;
    }
    return c;
}

int64_t syntra_invoke_fn0(void* fn) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    if (c->env) {
        int64_t (*f)(void*) = (int64_t (*)(void*))c->fn;
        return f(c->env);
    }
    int64_t (*f)(void) = (int64_t (*)(void))c->fn;
    return f();
}

int64_t syntra_invoke_fn1(void* fn, int64_t a) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    if (c->env) {
        int64_t (*f)(void*, int64_t) = (int64_t (*)(void*, int64_t))c->fn;
        return f(c->env, a);
    }
    int64_t (*f)(int64_t) = (int64_t (*)(int64_t))c->fn;
    return f(a);
}

int64_t syntra_invoke_fn2(void* fn, int64_t a, int64_t b) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    if (c->env) {
        int64_t (*f)(void*, int64_t, int64_t) = (int64_t (*)(void*, int64_t, int64_t))c->fn;
        return f(c->env, a, b);
    }
    int64_t (*f)(int64_t, int64_t) = (int64_t (*)(int64_t, int64_t))c->fn;
    return f(a, b);
}

int64_t syntra_invoke_fn3(void* fn, int64_t a, int64_t b, int64_t d) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    if (c->env) {
        int64_t (*f)(void*, int64_t, int64_t, int64_t) = (int64_t (*)(void*, int64_t, int64_t, int64_t))c->fn;
        return f(c->env, a, b, d);
    }
    int64_t (*f)(int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t))c->fn;
    return f(a, b, d);
}

int64_t syntra_invoke_fn4(void* fn, int64_t a, int64_t b, int64_t d, int64_t e) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    if (c->env) {
        int64_t (*f)(void*, int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t))c->fn;
        return f(c->env, a, b, d, e);
    }
    int64_t (*f)(int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t, int64_t))c->fn;
    return f(a, b, d, e);
}

int64_t syntra_invoke_fn5(void* fn, int64_t a, int64_t b, int64_t d, int64_t e, int64_t g) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    if (c->env) {
        int64_t (*f)(void*, int64_t, int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn;
        return f(c->env, a, b, d, e, g);
    }
    int64_t (*f)(int64_t, int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t))c->fn;
    return f(a, b, d, e, g);
}

int64_t syntra_invoke_fn6(void* fn, int64_t a, int64_t b, int64_t d, int64_t e, int64_t g, int64_t h) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    if (c->env) {
        int64_t (*f)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn;
        return f(c->env, a, b, d, e, g, h);
    }
    int64_t (*f)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t) = (int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn;
    return f(a, b, d, e, g, h);
}

int64_t syntra_invoke_fn_var(void* fn, void* args_arr) {
    syntra_closure_t* c = syntra_unwrap_closure(fn);
    if (!c) return 0;
    syntra_array_t* arr = (syntra_array_t*)args_arr;
    int64_t argc = arr ? arr->length : 0;
    int64_t* a = (arr && arr->elements) ? arr->elements : NULL;
    if (argc < 0 || argc > 16 || (argc > 0 && !a)) {
        syntra_set_error("callable invocation supports at most 16 arguments");
        return 0;
    }
    if (c->env) {
        switch (argc) {
            case 0: return ((int64_t (*)(void*))c->fn)(c->env);
            case 1: return ((int64_t (*)(void*, int64_t))c->fn)(c->env, a[0]);
            case 2: return ((int64_t (*)(void*, int64_t, int64_t))c->fn)(c->env, a[0], a[1]);
            case 3: return ((int64_t (*)(void*, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2]);
            case 4: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3]);
            case 5: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4]);
            case 6: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5]);
            case 7: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6]);
            case 8: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
            case 9: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8]);
            case 10: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9]);
            case 11: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10]);
            case 12: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11]);
            case 13: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12]);
            case 14: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13]);
            case 15: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13], a[14]);
            case 16: return ((int64_t (*)(void*, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(c->env, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13], a[14], a[15]);
            default: return 0;
        }
    }
    switch (argc) {
        case 0: return ((int64_t (*)(void))c->fn)();
        case 1: return ((int64_t (*)(int64_t))c->fn)(a[0]);
        case 2: return ((int64_t (*)(int64_t, int64_t))c->fn)(a[0], a[1]);
        case 3: return ((int64_t (*)(int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2]);
        case 4: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3]);
        case 5: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4]);
        case 6: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5]);
        case 7: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6]);
        case 8: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
        case 9: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8]);
        case 10: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9]);
        case 11: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10]);
        case 12: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11]);
        case 13: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12]);
        case 14: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13]);
        case 15: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13], a[14]);
        case 16: return ((int64_t (*)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t))c->fn)(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13], a[14], a[15]);
        default: return 0;
    }
}

static syntra_task_t* syntra_task_alloc_new(void) {
    syntra_task_t* task = (syntra_task_t*)syntra_alloc((int64_t)sizeof(syntra_task_t));
    if (!task) {
        syntra_set_error("task allocation failed");
        return NULL;
    }
    pthread_mutex_init(&task->completion_lock, NULL);
    pthread_cond_init(&task->completion_cond, NULL);
    task->sync_initialized = 1;
    syntra_gc_header_t* hdr = ((syntra_gc_header_t*)task) - 1;
    syntra_gc_lock_acquire(NULL);
    hdr->flags |= SYNTRA_GC_FLAG_TASK;
    syntra_gc_lock_release();
    return task;
}

void* syntra_task_spawn_n(void* fn_ptr, int64_t argc, int64_t a0, int64_t a1, int64_t a2, int64_t a3, int64_t a4, int64_t a5) {
    if (!fn_ptr) return NULL;
    syntra_task_t* task = syntra_task_alloc_new();
    if (!task) return NULL;
    task->fn = fn_ptr;
    task->argc = argc;
    task->args[0] = a0;
    task->args[1] = a1;
    task->args[2] = a2;
    task->args[3] = a3;
    task->args[4] = a4;
    task->args[5] = a5;
    task->arg = (argc > 0) ? (void*)(intptr_t)a0 : NULL;
    task->result = 0;
    task->joined = 0;
    task->completed = 0;
    task->has_thread = 1;
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, 8 * 1024 * 1024);
    syntra_task_gc_register(task);
    syntra_mark_multithreaded();
    int rc = pthread_create(&task->thread, &attr, syntra_task_thread_entry, task);
    pthread_attr_destroy(&attr);
    if (rc != 0) {
        task->has_thread = 0;
        __atomic_store_n(&task->completed, 1, __ATOMIC_RELEASE);
        syntra_task_gc_unregister(task);
        syntra_set_error("Task.spawn failed to create OS thread");
        return NULL;
    }
    return task;
}

void* syntra_task_spawn_closure(void* closure_ptr, int64_t has_arg, int64_t user_arg) {
    syntra_closure_t* c = syntra_unwrap_closure(closure_ptr);
    if (!c) return NULL;
    syntra_task_t* task = syntra_task_alloc_new();
    if (!task) return NULL;
    task->fn = c->fn;
    task->env = c->env;
    task->has_env = c->env != NULL ? 1 : 0;
    task->argc = has_arg ? 1 : 0;
    task->args[0] = user_arg;
    task->arg = (void*)user_arg;
    task->has_thread = 1;
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, 8 * 1024 * 1024);
    syntra_task_gc_register(task);
    syntra_mark_multithreaded();
    int rc = pthread_create(&task->thread, &attr, syntra_task_thread_entry, task);
    pthread_attr_destroy(&attr);
    if (rc != 0) {
        task->has_thread = 0;
        __atomic_store_n(&task->completed, 1, __ATOMIC_RELEASE);
        syntra_task_gc_unregister(task);
        syntra_set_error("Task.spawn failed to create OS thread");
        return NULL;
    }
    return task;
}

void* syntra_task_spawn(void* fn_ptr, void* arg) {
    return syntra_task_spawn_n(fn_ptr, 1, (int64_t)(intptr_t)arg, 0, 0, 0, 0, 0);
}

int64_t syntra_task_join(void* task_ptr) {
    if (!task_ptr) return 0;
    syntra_task_t* task = (syntra_task_t*)task_ptr;
    if (!task->joined) {
        if (task->has_thread) {
            syntra_gc_safe_region_enter();
            pthread_join(task->thread, NULL);
            syntra_gc_safe_region_exit();
            task->has_thread = 0;
        } else {
            syntra_gc_rt_lock_enter();
            pthread_mutex_lock(&task->completion_lock);
            while (!__atomic_load_n(&task->completed, __ATOMIC_ACQUIRE)) {
                syntra_gc_cond_wait_safe(&task->completion_cond, &task->completion_lock);
            }
            pthread_mutex_unlock(&task->completion_lock);
            syntra_gc_rt_lock_exit();
        }
        task->joined = 1;
    }
    int64_t res = task->result;
    syntra_task_gc_unregister(task);
    if (task->error_obj) {
        syntra_rethrow_error(task->error_obj);
        return 0;
    }
    if (task->error_msg) {
        syntra_set_error(task->error_msg);
        return 0;
    }
    return res;
}

int64_t syntra_task_is_done(void* task_ptr) {
    if (!task_ptr) return 1;
    syntra_task_t* task = (syntra_task_t*)task_ptr;
    return __atomic_load_n(&task->completed, __ATOMIC_ACQUIRE) ? 1 : 0;
}

void syntra_task_sleep(int64_t ms) {
    if (ms <= 0) return;
    syntra_gc_safe_region_enter();
#ifdef _WIN32
    Sleep((DWORD)ms);
#else
    struct timespec req;
    req.tv_sec = (time_t)(ms / 1000);
    req.tv_nsec = (long)((ms % 1000) * 1000000L);
    struct timespec rem;
    while (nanosleep(&req, &rem) == -1 && errno == EINTR) {
        req = rem;
    }
#endif
    syntra_gc_safe_region_exit();
}

// Thread Pool Subsystem (bounded queue with backpressure, GC-safe locking)
typedef struct syntra_tp_job {
    syntra_task_t* task;
    struct syntra_tp_job* next;
} syntra_tp_job_t;

typedef struct {
    pthread_mutex_t lock;
    pthread_cond_t cond;
    pthread_cond_t not_full;
    pthread_t* workers;
    int64_t worker_count;
    syntra_tp_job_t* job_head;
    syntra_tp_job_t* job_tail;
    int64_t job_count;
    int64_t max_queue;
    int shutdown;
} syntra_threadpool_t;

static void* syntra_tp_worker_fn(void* arg) {
    syntra_gc_register_current_thread();
    syntra_threadpool_t* pool = (syntra_threadpool_t*)arg;
    while (1) {
        syntra_gc_rt_lock_enter();
        pthread_mutex_lock(&pool->lock);
        while (pool->job_head == NULL && !pool->shutdown) {
            syntra_gc_cond_wait_safe(&pool->cond, &pool->lock);
        }
        if (pool->shutdown && pool->job_head == NULL) {
            pthread_mutex_unlock(&pool->lock);
            syntra_gc_rt_lock_exit();
            break;
        }
        syntra_tp_job_t* job = pool->job_head;
        pool->job_head = job->next;
        if (!pool->job_head) pool->job_tail = NULL;
        if (pool->job_count > 0) pool->job_count--;
        pthread_cond_signal(&pool->not_full);
        pthread_mutex_unlock(&pool->lock);
        syntra_gc_rt_lock_exit();

        // Run the task
        syntra_task_t* task = job->task;
        syntra_task_runner(task);
        free(job);
    }
    syntra_gc_unregister_current_thread();
    return NULL;
}

void* syntra_threadpool_new(int64_t workers) {
    if (workers <= 0) workers = 4;
    if (workers > 256) workers = 256;
    syntra_threadpool_t* pool = (syntra_threadpool_t*)calloc(1, sizeof(syntra_threadpool_t));
    if (!pool) {
        syntra_set_error("ThreadPool allocation failed");
        return NULL;
    }
    pthread_mutex_init(&pool->lock, NULL);
    pthread_cond_init(&pool->cond, NULL);
    pthread_cond_init(&pool->not_full, NULL);
    pool->max_queue = workers * 64;
    if (pool->max_queue < 64) pool->max_queue = 64;
    pool->workers = (pthread_t*)calloc((size_t)workers, sizeof(pthread_t));
    if (!pool->workers) {
        pthread_mutex_destroy(&pool->lock);
        pthread_cond_destroy(&pool->cond);
        pthread_cond_destroy(&pool->not_full);
        free(pool);
        syntra_set_error("ThreadPool worker array allocation failed");
        return NULL;
    }
    syntra_mark_multithreaded();
    int64_t started = 0;
    for (int64_t i = 0; i < workers; i++) {
        if (pthread_create(&pool->workers[i], NULL, syntra_tp_worker_fn, pool) != 0) {
            break;
        }
        started++;
    }
    pool->worker_count = started;
    if (started == 0) {
        free(pool->workers);
        pthread_mutex_destroy(&pool->lock);
        pthread_cond_destroy(&pool->cond);
        pthread_cond_destroy(&pool->not_full);
        free(pool);
        syntra_set_error("ThreadPool failed to create worker threads");
        return NULL;
    }
    return pool;
}

static void* syntra_threadpool_enqueue_task(syntra_threadpool_t* pool, syntra_task_t* task) {
    syntra_tp_job_t* job = (syntra_tp_job_t*)malloc(sizeof(syntra_tp_job_t));
    if (!job) {
        __atomic_store_n(&task->completed, 1, __ATOMIC_RELEASE);
        syntra_set_error("ThreadPool job allocation failed");
        return NULL;
    }
    job->task = task;
    job->next = NULL;

    syntra_task_gc_register(task);
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&pool->lock);
    while (!pool->shutdown && pool->job_count >= pool->max_queue) {
        syntra_gc_cond_wait_safe(&pool->not_full, &pool->lock);
    }
    if (pool->shutdown) {
        pthread_mutex_unlock(&pool->lock);
        syntra_gc_rt_lock_exit();
        __atomic_store_n(&task->completed, 1, __ATOMIC_RELEASE);
        syntra_task_gc_unregister(task);
        free(job);
        return NULL;
    }
    if (pool->job_tail) {
        pool->job_tail->next = job;
        pool->job_tail = job;
    } else {
        pool->job_head = job;
        pool->job_tail = job;
    }
    pool->job_count++;
    pthread_cond_signal(&pool->cond);
    pthread_mutex_unlock(&pool->lock);
    syntra_gc_rt_lock_exit();
    return task;
}

void* syntra_threadpool_submit_closure(void* pool_ptr, void* closure_ptr, int64_t has_arg, int64_t user_arg) {
    if (!pool_ptr) return NULL;
    syntra_closure_t* c = syntra_unwrap_closure(closure_ptr);
    if (!c) return NULL;
    syntra_threadpool_t* pool = (syntra_threadpool_t*)pool_ptr;
    syntra_task_t* task = syntra_task_alloc_new();
    if (!task) return NULL;
    task->has_thread = 0;
    task->fn = c->fn;
    task->env = c->env;
    task->has_env = c->env != NULL ? 1 : 0;
    task->arg = (void*)user_arg;
    task->argc = has_arg ? 1 : 0;
    task->args[0] = user_arg;
    return syntra_threadpool_enqueue_task(pool, task);
}

void* syntra_threadpool_submit(void* pool_ptr, void* fn_ptr, void* arg) {
    if (!pool_ptr || !fn_ptr) return NULL;
    syntra_threadpool_t* pool = (syntra_threadpool_t*)pool_ptr;
    syntra_task_t* task = syntra_task_alloc_new();
    if (!task) return NULL;
    task->has_thread = 0;
    task->fn = (void* (*)(void*))fn_ptr;
    task->arg = arg;
    task->argc = 1;
    task->args[0] = (int64_t)arg;
    return syntra_threadpool_enqueue_task(pool, task);
}

void syntra_threadpool_shutdown(void* pool_ptr) {
    if (!pool_ptr) return;
    syntra_threadpool_t* pool = (syntra_threadpool_t*)pool_ptr;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&pool->lock);
    pool->shutdown = 1;
    pthread_cond_broadcast(&pool->cond);
    pthread_cond_broadcast(&pool->not_full);
    pthread_mutex_unlock(&pool->lock);
    syntra_gc_rt_lock_exit();
    for (int64_t i = 0; i < pool->worker_count; i++) {
        syntra_gc_safe_region_enter();
        pthread_join(pool->workers[i], NULL);
        syntra_gc_safe_region_exit();
    }
    free(pool->workers);
    pthread_mutex_destroy(&pool->lock);
    pthread_cond_destroy(&pool->cond);
    pthread_cond_destroy(&pool->not_full);
    free(pool);
}

int64_t syntra_threadpool_workers(void* pool_ptr) {
    if (!pool_ptr) return 0;
    syntra_threadpool_t* pool = (syntra_threadpool_t*)pool_ptr;
    return pool->worker_count;
}

int64_t syntra_threadpool_try_submit_closure(
    void* pool_ptr,
    void* closure_ptr,
    int64_t has_arg,
    int64_t user_arg
) {
    if (!pool_ptr) return 0;
    syntra_closure_t* c = syntra_unwrap_closure(closure_ptr);
    if (!c) return 0;
    syntra_threadpool_t* pool = (syntra_threadpool_t*)pool_ptr;
    syntra_task_t* task = syntra_task_alloc_new();
    if (!task) return 0;
    task->has_thread = 0;
    task->fn = c->fn;
    task->env = c->env;
    task->has_env = c->env != NULL ? 1 : 0;
    task->arg = (void*)user_arg;
    task->argc = has_arg ? 1 : 0;
    task->args[0] = user_arg;

    syntra_tp_job_t* job = (syntra_tp_job_t*)malloc(sizeof(syntra_tp_job_t));
    if (!job) {
        __atomic_store_n(&task->completed, 1, __ATOMIC_RELEASE);
        return 0;
    }
    job->task = task;
    job->next = NULL;

    syntra_task_gc_register(task);
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&pool->lock);
    if (pool->shutdown || pool->job_count >= pool->max_queue) {
        pthread_mutex_unlock(&pool->lock);
        syntra_gc_rt_lock_exit();
        __atomic_store_n(&task->completed, 1, __ATOMIC_RELEASE);
        syntra_task_gc_unregister(task);
        free(job);
        return 0;
    }
    if (pool->job_tail) {
        pool->job_tail->next = job;
        pool->job_tail = job;
    } else {
        pool->job_head = job;
        pool->job_tail = job;
    }
    pool->job_count++;
    pthread_cond_signal(&pool->cond);
    pthread_mutex_unlock(&pool->lock);
    syntra_gc_rt_lock_exit();
    return 1;
}

// ============================================================================
// User-Facing Synchronization Primitives: Mutex & AtomicInt
// ============================================================================
typedef struct {
    pthread_mutex_t lock;
    int sync_initialized;
} syntra_user_mutex_t;

static void syntra_mutex_gc_finalize(void* mtx_ptr) {
    if (!mtx_ptr) return;
    syntra_user_mutex_t* m = (syntra_user_mutex_t*)mtx_ptr;
    if (m->sync_initialized) {
        pthread_mutex_destroy(&m->lock);
        m->sync_initialized = 0;
    }
}

void* syntra_mutex_new(void) {
    syntra_user_mutex_t* m = (syntra_user_mutex_t*)syntra_alloc((int64_t)sizeof(syntra_user_mutex_t));
    if (!m) {
        syntra_set_error("Mutex allocation failed");
        return NULL;
    }
    pthread_mutex_init(&m->lock, NULL);
    m->sync_initialized = 1;
    syntra_gc_header_t* hdr = ((syntra_gc_header_t*)m) - 1;
    syntra_gc_lock_acquire(NULL);
    hdr->flags |= SYNTRA_GC_FLAG_MUTEX;
    syntra_gc_lock_release();
    syntra_mark_multithreaded();
    return m;
}

void syntra_mutex_lock(void* mtx_ptr) {
    if (!mtx_ptr) {
        syntra_set_error("Cannot lock null Mutex");
        return;
    }
    syntra_user_mutex_t* m = (syntra_user_mutex_t*)mtx_ptr;
    syntra_gc_safe_region_enter();
    pthread_mutex_lock(&m->lock);
    syntra_gc_safe_region_exit();
}

void syntra_mutex_unlock(void* mtx_ptr) {
    if (!mtx_ptr) {
        syntra_set_error("Cannot unlock null Mutex");
        return;
    }
    syntra_user_mutex_t* m = (syntra_user_mutex_t*)mtx_ptr;
    pthread_mutex_unlock(&m->lock);
}

int64_t syntra_mutex_try_lock(void* mtx_ptr) {
    if (!mtx_ptr) {
        syntra_set_error("Cannot tryLock null Mutex");
        return 0;
    }
    syntra_user_mutex_t* m = (syntra_user_mutex_t*)mtx_ptr;
    return (pthread_mutex_trylock(&m->lock) == 0) ? 1 : 0;
}

void* syntra_atomic_new(int64_t initial) {
    int64_t* cell = (int64_t*)syntra_alloc((int64_t)sizeof(int64_t));
    if (!cell) return NULL;
    __atomic_store_n(cell, initial, __ATOMIC_SEQ_CST);
    return cell;
}

int64_t syntra_atomic_load(void* ptr) {
    if (!ptr) {
        syntra_set_error("Cannot load null AtomicInt");
        return 0;
    }
    return __atomic_load_n((int64_t*)ptr, __ATOMIC_SEQ_CST);
}

void syntra_atomic_store(void* ptr, int64_t val) {
    if (!ptr) {
        syntra_set_error("Cannot store null AtomicInt");
        return;
    }
    __atomic_store_n((int64_t*)ptr, val, __ATOMIC_SEQ_CST);
}

int64_t syntra_atomic_fetch_add(void* ptr, int64_t delta) {
    if (!ptr) {
        syntra_set_error("Cannot fetchAdd null AtomicInt");
        return 0;
    }
    return __atomic_fetch_add((int64_t*)ptr, delta, __ATOMIC_SEQ_CST);
}

int64_t syntra_atomic_fetch_sub(void* ptr, int64_t delta) {
    if (!ptr) {
        syntra_set_error("Cannot fetchSub null AtomicInt");
        return 0;
    }
    return __atomic_fetch_sub((int64_t*)ptr, delta, __ATOMIC_SEQ_CST);
}

int64_t syntra_atomic_compare_exchange(void* ptr, int64_t expected, int64_t desired) {
    if (!ptr) {
        syntra_set_error("Cannot compareExchange null AtomicInt");
        return 0;
    }
    int64_t exp = expected;
    return __atomic_compare_exchange_n(
        (int64_t*)ptr, &exp, desired, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST) ? 1 : 0;
}

// Concurrency Subsystem: Thread-Safe GC-Managed Channels
typedef struct syntra_chan_node {
    int64_t val;
    struct syntra_chan_node* next;
} syntra_chan_node_t;

typedef struct syntra_channel {
    pthread_mutex_t lock;
    pthread_cond_t not_empty;
    pthread_cond_t not_full;
    syntra_chan_node_t* head;
    syntra_chan_node_t* tail;
    int64_t size;
    int64_t capacity; // 0 = unbounded
    int closed;
    int sync_initialized;
    struct syntra_channel* gc_next;
} syntra_channel_t;

static void syntra_channel_gc_scan_children_locked(void* ch_ptr) {
    if (!ch_ptr) return;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    int mt = syntra_is_multithreaded();
    if (mt) pthread_mutex_lock(&ch->lock);
    for (syntra_chan_node_t* n = ch->head; n; n = n->next) {
        syntra_gc_enqueue_ptr((uintptr_t)n->val);
    }
    if (mt) pthread_mutex_unlock(&ch->lock);
}

static void syntra_channel_gc_finalize(void* ch_ptr) {
    if (!ch_ptr) return;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    syntra_chan_node_t* cur = ch->head;
    while (cur) {
        syntra_chan_node_t* next = cur->next;
        free(cur);
        cur = next;
    }
    ch->head = NULL;
    ch->tail = NULL;
    ch->size = 0;
    if (ch->sync_initialized) {
        pthread_mutex_destroy(&ch->lock);
        pthread_cond_destroy(&ch->not_empty);
        pthread_cond_destroy(&ch->not_full);
        ch->sync_initialized = 0;
    }
}

static void syntra_gc_mark_active_channels_locked(void) {
    // Reachable channels now mark their queued node payloads directly via
    // syntra_channel_gc_scan_children_locked() during GC transitive graph traversal,
    // allowing unreachable channels to be swept and finalized cleanly with zero leaks.
}

void* syntra_channel_new(int64_t capacity) {
    if (capacity > 65536) capacity = 65536;
    syntra_channel_t* ch = (syntra_channel_t*)syntra_alloc((int64_t)sizeof(syntra_channel_t));
    if (!ch) {
        syntra_set_error("Channel allocation failed");
        return NULL;
    }
    pthread_mutex_init(&ch->lock, NULL);
    pthread_cond_init(&ch->not_empty, NULL);
    pthread_cond_init(&ch->not_full, NULL);
    ch->sync_initialized = 1;
    ch->head = NULL;
    ch->tail = NULL;
    ch->size = 0;
    ch->capacity = capacity > 0 ? capacity : 0;
    ch->closed = 0;
    syntra_gc_header_t* hdr = ((syntra_gc_header_t*)ch) - 1;
    syntra_gc_lock_acquire(NULL);
    hdr->flags |= SYNTRA_GC_FLAG_CHANNEL;
    syntra_gc_lock_release();
    return ch;
}

void syntra_channel_send(void* ch_ptr, int64_t val) {
    if (!ch_ptr) return;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&ch->lock);
    if (ch->closed) {
        pthread_mutex_unlock(&ch->lock);
        syntra_gc_rt_lock_exit();
        return;
    }
    while (ch->capacity > 0 && ch->size >= ch->capacity && !ch->closed) {
        syntra_gc_cond_wait_safe(&ch->not_full, &ch->lock);
    }
    if (ch->closed) {
        pthread_mutex_unlock(&ch->lock);
        syntra_gc_rt_lock_exit();
        return;
    }
    syntra_chan_node_t* node = (syntra_chan_node_t*)malloc(sizeof(syntra_chan_node_t));
    if (!node) {
        pthread_mutex_unlock(&ch->lock);
        syntra_gc_rt_lock_exit();
        syntra_set_error("channel node allocation failed");
        return;
    }
    node->val = val;
    node->next = NULL;
    if (ch->tail) {
        ch->tail->next = node;
        ch->tail = node;
    } else {
        ch->head = node;
        ch->tail = node;
    }
    ch->size++;
    pthread_cond_signal(&ch->not_empty);
    pthread_mutex_unlock(&ch->lock);
    syntra_gc_rt_lock_exit();
}

int64_t syntra_channel_recv(void* ch_ptr) {
    if (!ch_ptr) return 0;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&ch->lock);
    while (ch->size == 0 && !ch->closed) {
        syntra_gc_cond_wait_safe(&ch->not_empty, &ch->lock);
    }
    if (ch->size == 0 && ch->closed) {
        pthread_mutex_unlock(&ch->lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    syntra_chan_node_t* node = ch->head;
    int64_t val = node->val;
    ch->head = node->next;
    if (!ch->head) ch->tail = NULL;
    ch->size--;
    free(node);
    pthread_cond_signal(&ch->not_full);
    pthread_mutex_unlock(&ch->lock);
    syntra_gc_rt_lock_exit();
    return val;
}

void syntra_channel_close(void* ch_ptr) {
    if (!ch_ptr) return;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&ch->lock);
    ch->closed = 1;
    pthread_cond_broadcast(&ch->not_empty);
    pthread_cond_broadcast(&ch->not_full);
    pthread_mutex_unlock(&ch->lock);
    syntra_gc_rt_lock_exit();
}

int64_t syntra_channel_len(void* ch_ptr) {
    if (!ch_ptr) return 0;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&ch->lock);
    int64_t sz = ch->size;
    pthread_mutex_unlock(&ch->lock);
    syntra_gc_rt_lock_exit();
    return sz;
}

int64_t syntra_channel_try_recv(void* ch_ptr) {
    if (!ch_ptr) return 0;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&ch->lock);
    if (ch->size == 0) {
        pthread_mutex_unlock(&ch->lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    syntra_chan_node_t* node = ch->head;
    int64_t val = node->val;
    ch->head = node->next;
    if (!ch->head) ch->tail = NULL;
    ch->size--;
    free(node);
    pthread_cond_signal(&ch->not_full);
    pthread_mutex_unlock(&ch->lock);
    syntra_gc_rt_lock_exit();
    return val;
}

int64_t syntra_channel_try_send(void* ch_ptr, int64_t val) {
    if (!ch_ptr) return 0;
    syntra_channel_t* ch = (syntra_channel_t*)ch_ptr;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&ch->lock);
    if (ch->closed || (ch->capacity > 0 && ch->size >= ch->capacity)) {
        pthread_mutex_unlock(&ch->lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    syntra_chan_node_t* node = (syntra_chan_node_t*)malloc(sizeof(syntra_chan_node_t));
    if (!node) {
        pthread_mutex_unlock(&ch->lock);
        syntra_gc_rt_lock_exit();
        syntra_set_error("channel node allocation failed");
        return 0;
    }
    node->val = val;
    node->next = NULL;
    if (ch->tail) {
        ch->tail->next = node;
        ch->tail = node;
    } else {
        ch->head = node;
        ch->tail = node;
    }
    ch->size++;
    pthread_cond_signal(&ch->not_empty);
    pthread_mutex_unlock(&ch->lock);
    syntra_gc_rt_lock_exit();
    return 1;
}

int64_t syntra_channel_select(void* array_ptr) {
    if (!array_ptr) return -1;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length <= 0 || !arr->elements) return -1;

    while (1) {
        for (int64_t i = 0; i < arr->length; i++) {
            syntra_channel_t* ch = (syntra_channel_t*)arr->elements[i];
            if (!ch) continue;
            syntra_gc_rt_lock_enter();
            pthread_mutex_lock(&ch->lock);
            if (ch->size > 0 || ch->closed) {
                pthread_mutex_unlock(&ch->lock);
                syntra_gc_rt_lock_exit();
                return i;
            }
            pthread_mutex_unlock(&ch->lock);
            syntra_gc_rt_lock_exit();
        }
        syntra_gc_safe_region_enter();
#ifdef _WIN32
        Sleep(1);
#else
        usleep(1000);
#endif
        syntra_gc_safe_region_exit();
    }
    return -1;
}

// Networking Subsystem: Cross-Platform Sockets (POSIX + Windows Winsock2) & Verified TLS
#ifdef _WIN32
typedef SOCKET syntra_sock_t;
#define SYNTRA_INVALID_SOCK INVALID_SOCKET
static inline int syntra_sock_valid(syntra_sock_t s) { return s != INVALID_SOCKET; }
static inline void syntra_sock_close(syntra_sock_t s) {
    if (s != INVALID_SOCKET) closesocket(s);
}
static inline int syntra_sock_is_eintr(void) { return WSAGetLastError() == WSAEINTR; }
static inline int syntra_sock_is_wouldblock(void) {
    int e = WSAGetLastError();
    return e == WSAEWOULDBLOCK || e == WSAETIMEDOUT;
}
static void syntra_sock_set_timeout_ms(syntra_sock_t s, int opt, int ms) {
    DWORD tv = (ms > 0) ? (DWORD)ms : 0;
    (void)setsockopt(s, SOL_SOCKET, opt, (const char*)&tv, sizeof(tv));
}
static INIT_ONCE g_syntra_wsa_once = INIT_ONCE_STATIC_INIT;
static int g_syntra_wsa_ok = 0;
static BOOL CALLBACK syntra_wsa_init_cb(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once;
    (void)param;
    (void)ctx;
    WSADATA wsa;
    g_syntra_wsa_ok = (WSAStartup(MAKEWORD(2, 2), &wsa) == 0) ? 1 : 0;
    return TRUE;
}
static int syntra_net_ensure_init(void) {
    InitOnceExecuteOnce(&g_syntra_wsa_once, syntra_wsa_init_cb, NULL, NULL);
    return g_syntra_wsa_ok;
}
#else
typedef int syntra_sock_t;
#define SYNTRA_INVALID_SOCK (-1)
static inline int syntra_sock_valid(syntra_sock_t s) { return s >= 0; }
static inline void syntra_sock_close(syntra_sock_t s) {
    if (s >= 0) close(s);
}
static inline int syntra_sock_is_eintr(void) { return errno == EINTR; }
static inline int syntra_sock_is_wouldblock(void) {
    return errno == EAGAIN || errno == EWOULDBLOCK;
}
static void syntra_sock_set_timeout_ms(syntra_sock_t s, int opt, int ms) {
    struct timeval tv;
    tv.tv_sec = ms / 1000;
    tv.tv_usec = (ms % 1000) * 1000;
    (void)setsockopt(s, SOL_SOCKET, opt, (const char*)&tv, sizeof(tv));
}
static inline int syntra_net_ensure_init(void) { return 1; }
#endif

static inline void syntra_sock_shutdown_both(syntra_sock_t s) {
#ifdef _WIN32
    if (s != INVALID_SOCKET) (void)shutdown(s, SD_BOTH);
#else
    if (s >= 0) (void)shutdown(s, SHUT_RDWR);
#endif
}

typedef struct {
    syntra_sock_t fd;
    int port;
    void* tls_server_ctx;
    uint32_t gen;
    int in_use;
    int closing;
} syntra_tcp_listener_t;

typedef struct {
    syntra_sock_t fd;
    void* tls;
    uint32_t gen;
    int in_use;
    int closing;
    int last_read_timed_out;
    int last_tls_interest;
    pthread_mutex_t* io_write_lock;
} syntra_tcp_stream_t;

#ifdef SYNTRA_ENABLE_TLS
typedef struct syntra_tls_conn syntra_tls_conn_t;
typedef struct syntra_tls_server_ctx syntra_tls_server_ctx_t;
syntra_tls_conn_t* syntra_tls_connect_fd(
    intptr_t fd,
    const char* host,
    const char* ca_pem_path,
    char* err_buf,
    size_t err_cap
);
syntra_tls_server_ctx_t* syntra_tls_server_ctx_new(
    const char* cert_pem_path,
    const char* key_pem_path,
    char* err_buf,
    size_t err_cap
);
void syntra_tls_server_ctx_free(syntra_tls_server_ctx_t* server_ctx);
syntra_tls_conn_t* syntra_tls_accept_fd(
    syntra_tls_server_ctx_t* server_ctx,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
);
int syntra_tls_read(
    syntra_tls_conn_t* conn,
    char* buf,
    size_t cap,
    char* err_buf,
    size_t err_cap
);
int syntra_tls_write(
    syntra_tls_conn_t* conn,
    const char* buf,
    size_t len,
    char* err_buf,
    size_t err_cap
);
void syntra_tls_close(syntra_tls_conn_t* conn);
syntra_tls_conn_t* syntra_tls_accept_nb_begin(
    syntra_tls_server_ctx_t* server_ctx,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
);
int syntra_tls_handshake_step(
    syntra_tls_conn_t* conn,
    char* err_buf,
    size_t err_cap
);
int syntra_tls_try_read(
    syntra_tls_conn_t* conn,
    char* buf,
    size_t cap,
    char* err_buf,
    size_t err_cap
);
int syntra_tls_try_write(
    syntra_tls_conn_t* conn,
    const char* buf,
    size_t len,
    char* err_buf,
    size_t err_cap
);
#endif

#ifdef SYNTRA_ENABLE_IO
typedef struct syntra_io_poller syntra_io_poller_t;
const char* syntra_io_poller_backend(void);
syntra_io_poller_t* syntra_io_poller_create(char* err_buf, size_t err_cap);
void syntra_io_poller_destroy(syntra_io_poller_t* p);
int syntra_io_poller_register(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    int is_listener,
    char* err_buf,
    size_t err_cap
);
int syntra_io_poller_modify(
    syntra_io_poller_t* p,
    intptr_t fd,
    int64_t token,
    int interest,
    char* err_buf,
    size_t err_cap
);
int syntra_io_poller_deregister(
    syntra_io_poller_t* p,
    intptr_t fd,
    char* err_buf,
    size_t err_cap
);
int syntra_io_poller_wake(syntra_io_poller_t* p, char* err_buf, size_t err_cap);
int syntra_io_poller_poll(
    syntra_io_poller_t* p,
    int64_t* out_tokens,
    int64_t* out_flags,
    int max_events,
    int timeout_ms,
    char* err_buf,
    size_t err_cap
);
int syntra_io_set_nonblocking(intptr_t fd, int enabled, char* err_buf, size_t err_cap);
#endif

typedef struct {
    void* poller;
    uint32_t gen;
    int in_use;
    int closing;
} syntra_io_poller_slot_t;

// Opaque, generation-checked, reference-pinned handle tables for TCP streams, listeners, and pollers.
// Eliminates double-free on repeated close() and UAF on concurrent read/write/close.
static pthread_mutex_t g_net_table_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_net_table_cond = PTHREAD_COND_INITIALIZER;
static syntra_tcp_stream_t* g_net_streams = NULL;
static size_t g_net_streams_cap = 0;
static syntra_tcp_listener_t* g_net_listeners = NULL;
static size_t g_net_listeners_cap = 0;
#ifdef SYNTRA_ENABLE_IO
static syntra_io_poller_slot_t* g_net_pollers = NULL;
static size_t g_net_pollers_cap = 0;
#endif
static uint32_t g_net_next_gen = 1;

#define SYNTRA_NET_TAG_STREAM    UINT64_C(1)
#define SYNTRA_NET_TAG_LISTENER  UINT64_C(2)
#define SYNTRA_NET_TAG_POLLER    UINT64_C(3)
#define SYNTRA_NET_MAX_STREAMS   131072u
#define SYNTRA_NET_MAX_LISTENERS 4096u
#define SYNTRA_NET_MAX_POLLERS   1024u

static inline void* syntra_net_encode_handle(uint64_t tag, size_t idx, uint32_t gen) {
    uint64_t h = ((uint64_t)gen << 24) | ((tag & 0xFu) << 20) | (((uint64_t)(idx + 1u) & 0x7FFFFu) << 1) | 1u;
    return (void*)(uintptr_t)h;
}

static inline int syntra_net_decode_handle(const void* ptr, uint64_t expected_tag, size_t* out_idx, uint32_t* out_gen) {
    uintptr_t raw = (uintptr_t)ptr;
    if (raw == 0 || (raw & 1u) == 0) return 0;
    uint64_t h = (uint64_t)raw;
    uint64_t tag = (h >> 20) & 0xFu;
    if (tag != expected_tag) return 0;
    size_t enc_idx = (size_t)((h >> 1) & 0x7FFFFu);
    uint32_t gen = (uint32_t)(h >> 24);
    if (enc_idx == 0 || gen == 0) return 0;
    *out_idx = enc_idx - 1u;
    *out_gen = gen;
    return 1;
}

static void* syntra_net_stream_alloc(syntra_sock_t fd, void* tls) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    size_t found = SIZE_MAX;
    for (size_t i = 0; i < g_net_streams_cap; i++) {
        if (g_net_streams[i].gen == 0 && g_net_streams[i].in_use == 0) {
            found = i;
            break;
        }
    }
    if (found == SIZE_MAX) {
        size_t new_cap = g_net_streams_cap ? (g_net_streams_cap * 2u) : 256u;
        if (new_cap > SYNTRA_NET_MAX_STREAMS) new_cap = SYNTRA_NET_MAX_STREAMS;
        if (new_cap > g_net_streams_cap) {
            syntra_tcp_stream_t* grown = (syntra_tcp_stream_t*)realloc(
                g_net_streams,
                new_cap * sizeof(syntra_tcp_stream_t)
            );
            if (grown) {
                memset(grown + g_net_streams_cap, 0, (new_cap - g_net_streams_cap) * sizeof(syntra_tcp_stream_t));
                for (size_t i = g_net_streams_cap; i < new_cap; i++) {
                    grown[i].fd = SYNTRA_INVALID_SOCK;
                }
                found = g_net_streams_cap;
                g_net_streams = grown;
                g_net_streams_cap = new_cap;
            }
        }
    }
    if (found == SIZE_MAX) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return NULL;
    }
    uint32_t gen = g_net_next_gen++;
    if (gen == 0) gen = g_net_next_gen++;
    g_net_streams[found].fd = fd;
    g_net_streams[found].tls = tls;
    g_net_streams[found].gen = gen;
    g_net_streams[found].in_use = 0;
    g_net_streams[found].closing = 0;
    g_net_streams[found].last_read_timed_out = 0;
    g_net_streams[found].last_tls_interest = 0;
    pthread_mutex_t* wl = (pthread_mutex_t*)malloc(sizeof(pthread_mutex_t));
    if (wl) {
        pthread_mutex_init(wl, NULL);
    }
    g_net_streams[found].io_write_lock = wl;
    void* handle = syntra_net_encode_handle(SYNTRA_NET_TAG_STREAM, found, gen);
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return handle;
}

#ifdef SYNTRA_TESTING
void* syntra_tcp_test_wrap_fd(int fd) {
    return syntra_net_stream_alloc((syntra_sock_t)fd, NULL);
}
#endif

static int syntra_net_stream_pin(const void* ptr, size_t* out_idx, syntra_sock_t* out_fd, void** out_tls) {
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(ptr, SYNTRA_NET_TAG_STREAM, &idx, &gen)) return 0;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx >= g_net_streams_cap
        || g_net_streams[idx].gen != gen
        || g_net_streams[idx].closing
        || !syntra_sock_valid(g_net_streams[idx].fd)) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    g_net_streams[idx].in_use++;
    if (out_idx) *out_idx = idx;
    if (out_fd) *out_fd = g_net_streams[idx].fd;
    if (out_tls) *out_tls = g_net_streams[idx].tls;
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return 1;
}

static void syntra_net_stream_unpin(size_t idx) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx < g_net_streams_cap && g_net_streams[idx].in_use > 0) {
        g_net_streams[idx].in_use--;
        if (g_net_streams[idx].in_use == 0) {
            pthread_cond_broadcast(&g_net_table_cond);
        }
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
}

static void* syntra_net_listener_alloc(syntra_sock_t fd, int port, void* tls_server_ctx) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    size_t found = SIZE_MAX;
    for (size_t i = 0; i < g_net_listeners_cap; i++) {
        if (g_net_listeners[i].gen == 0 && g_net_listeners[i].in_use == 0) {
            found = i;
            break;
        }
    }
    if (found == SIZE_MAX) {
        size_t new_cap = g_net_listeners_cap ? (g_net_listeners_cap * 2u) : 64u;
        if (new_cap > SYNTRA_NET_MAX_LISTENERS) new_cap = SYNTRA_NET_MAX_LISTENERS;
        if (new_cap > g_net_listeners_cap) {
            syntra_tcp_listener_t* grown = (syntra_tcp_listener_t*)realloc(
                g_net_listeners,
                new_cap * sizeof(syntra_tcp_listener_t)
            );
            if (grown) {
                memset(grown + g_net_listeners_cap, 0, (new_cap - g_net_listeners_cap) * sizeof(syntra_tcp_listener_t));
                for (size_t i = g_net_listeners_cap; i < new_cap; i++) {
                    grown[i].fd = SYNTRA_INVALID_SOCK;
                }
                found = g_net_listeners_cap;
                g_net_listeners = grown;
                g_net_listeners_cap = new_cap;
            }
        }
    }
    if (found == SIZE_MAX) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return NULL;
    }
    uint32_t gen = g_net_next_gen++;
    if (gen == 0) gen = g_net_next_gen++;
    g_net_listeners[found].fd = fd;
    g_net_listeners[found].port = port;
    g_net_listeners[found].tls_server_ctx = tls_server_ctx;
    g_net_listeners[found].gen = gen;
    g_net_listeners[found].in_use = 0;
    g_net_listeners[found].closing = 0;
    void* handle = syntra_net_encode_handle(SYNTRA_NET_TAG_LISTENER, found, gen);
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return handle;
}

static int syntra_net_listener_pin(const void* ptr, size_t* out_idx, syntra_sock_t* out_fd, int* out_port, void** out_tls_ctx) {
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(ptr, SYNTRA_NET_TAG_LISTENER, &idx, &gen)) return 0;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx >= g_net_listeners_cap
        || g_net_listeners[idx].gen != gen
        || g_net_listeners[idx].closing
        || !syntra_sock_valid(g_net_listeners[idx].fd)) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    g_net_listeners[idx].in_use++;
    if (out_idx) *out_idx = idx;
    if (out_fd) *out_fd = g_net_listeners[idx].fd;
    if (out_port) *out_port = g_net_listeners[idx].port;
    if (out_tls_ctx) *out_tls_ctx = g_net_listeners[idx].tls_server_ctx;
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return 1;
}

static void syntra_net_listener_unpin(size_t idx) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx < g_net_listeners_cap && g_net_listeners[idx].in_use > 0) {
        g_net_listeners[idx].in_use--;
        if (g_net_listeners[idx].in_use == 0) {
            pthread_cond_broadcast(&g_net_table_cond);
        }
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
}

#ifdef SYNTRA_ENABLE_TLS
// Cached server TLS contexts for syntra_tcp_accept_tls to avoid reloading PEM files per connection.
#define SYNTRA_TLS_SCTX_CACHE_CAP 16
typedef struct {
    char* cert_path;
    char* key_path;
    syntra_tls_server_ctx_t* ctx;
} syntra_tls_sctx_cache_entry_t;

static syntra_tls_sctx_cache_entry_t g_tls_sctx_cache[SYNTRA_TLS_SCTX_CACHE_CAP];
static size_t g_tls_sctx_cache_len = 0;

static syntra_tls_server_ctx_t* syntra_tls_get_cached_server_ctx(
    const char* cert_pem_path,
    const char* key_pem_path,
    char* err_buf,
    size_t err_cap
) {
    if (!cert_pem_path || !key_pem_path) return NULL;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    for (size_t i = 0; i < g_tls_sctx_cache_len; i++) {
        if (strcmp(g_tls_sctx_cache[i].cert_path, cert_pem_path) == 0
            && strcmp(g_tls_sctx_cache[i].key_path, key_pem_path) == 0) {
            syntra_tls_server_ctx_t* found = g_tls_sctx_cache[i].ctx;
            pthread_mutex_unlock(&g_net_table_lock);
            syntra_gc_rt_lock_exit();
            return found;
        }
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();

    syntra_tls_server_ctx_t* created =
        syntra_tls_server_ctx_new(cert_pem_path, key_pem_path, err_buf, err_cap);
    if (!created) return NULL;

    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    for (size_t i = 0; i < g_tls_sctx_cache_len; i++) {
        if (strcmp(g_tls_sctx_cache[i].cert_path, cert_pem_path) == 0
            && strcmp(g_tls_sctx_cache[i].key_path, key_pem_path) == 0) {
            syntra_tls_server_ctx_t* existing = g_tls_sctx_cache[i].ctx;
            pthread_mutex_unlock(&g_net_table_lock);
            syntra_gc_rt_lock_exit();
            syntra_tls_server_ctx_free(created);
            return existing;
        }
    }
    if (g_tls_sctx_cache_len < SYNTRA_TLS_SCTX_CACHE_CAP) {
        char* cp = strdup(cert_pem_path);
        char* kp = strdup(key_pem_path);
        if (cp && kp) {
            g_tls_sctx_cache[g_tls_sctx_cache_len].cert_path = cp;
            g_tls_sctx_cache[g_tls_sctx_cache_len].key_path = kp;
            g_tls_sctx_cache[g_tls_sctx_cache_len].ctx = created;
            g_tls_sctx_cache_len++;
        } else {
            free(cp);
            free(kp);
        }
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return created;
}
#endif

static void syntra_tcp_configure_no_sigpipe(syntra_sock_t fd) {
#if !defined(_WIN32) && defined(SO_NOSIGPIPE)
    int enabled = 1;
    (void)setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &enabled, sizeof(enabled));
#else
    (void)fd;
#endif
}

static void* syntra_tcp_bind_internal(const char* host, int64_t port, void* tls_server_ctx) {
    if (!syntra_net_ensure_init()) {
        syntra_set_error("network subsystem initialization failed");
        return NULL;
    }
    if (port < 0 || port > 65535) {
        syntra_set_error("TCP listener port must be between 0 and 65535");
        return NULL;
    }
    const char* bind_host = (host && host[0] != '\0') ? host : "0.0.0.0";
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%lld", (long long)port);

    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_PASSIVE;

    struct addrinfo* res = NULL;
    if (getaddrinfo(bind_host, port_str, &hints, &res) != 0 || !res) {
        syntra_set_error("TCP bind address resolution failed");
        return NULL;
    }

    syntra_sock_t fd = SYNTRA_INVALID_SOCK;
    for (struct addrinfo* p = res; p != NULL; p = p->ai_next) {
        syntra_sock_t s = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (!syntra_sock_valid(s)) continue;
        int opt = 1;
        (void)setsockopt(s, SOL_SOCKET, SO_REUSEADDR, (const char*)&opt, sizeof(opt));
#if !defined(_WIN32) && defined(SO_REUSEPORT)
        (void)setsockopt(s, SOL_SOCKET, SO_REUSEPORT, (const char*)&opt, sizeof(opt));
#endif
        if (p->ai_family == AF_INET6 && strcmp(bind_host, "::") == 0) {
            int v6only = 0;
            (void)setsockopt(s, IPPROTO_IPV6, IPV6_V6ONLY, (const char*)&v6only, sizeof(v6only));
        }
        int buf_size = 131072;
        (void)setsockopt(s, SOL_SOCKET, SO_RCVBUF, (const char*)&buf_size, sizeof(buf_size));
        (void)setsockopt(s, SOL_SOCKET, SO_SNDBUF, (const char*)&buf_size, sizeof(buf_size));

        if (bind(s, p->ai_addr, (socklen_t)p->ai_addrlen) == 0 && listen(s, 4096) == 0) {
            fd = s;
            break;
        }
        syntra_sock_close(s);
    }
    freeaddrinfo(res);

    if (!syntra_sock_valid(fd)) {
        syntra_set_error("TCP listener bind/listen failed");
        return NULL;
    }

    struct sockaddr_storage ss;
    socklen_t sslen = (socklen_t)sizeof(ss);
    if (getsockname(fd, (struct sockaddr*)&ss, &sslen) == 0) {
        if (ss.ss_family == AF_INET) {
            port = ntohs(((struct sockaddr_in*)&ss)->sin_port);
        } else if (ss.ss_family == AF_INET6) {
            port = ntohs(((struct sockaddr_in6*)&ss)->sin6_port);
        }
    }

    void* listener = syntra_net_listener_alloc(fd, (int)port, tls_server_ctx);
    if (!listener) {
        syntra_sock_close(fd);
        syntra_set_error("TCP listener handle table limit reached");
        return NULL;
    }
    return listener;
}

void* syntra_tcp_listen(int64_t port) {
    return syntra_tcp_bind_internal("0.0.0.0", port, NULL);
}

void* syntra_tcp_bind(const char* host, int64_t port) {
    return syntra_tcp_bind_internal(host, port, NULL);
}

void* syntra_tcp_bind_tls(const char* host, int64_t port, const char* cert_pem_path, const char* key_pem_path) {
#ifdef SYNTRA_ENABLE_TLS
    if (!cert_pem_path || cert_pem_path[0] == '\0' || !key_pem_path || key_pem_path[0] == '\0') {
        syntra_set_error("TLS listener requires non-empty certificate and private key PEM paths");
        return NULL;
    }
    char tls_err[512] = {0};
    syntra_tls_server_ctx_t* sctx =
        syntra_tls_server_ctx_new(cert_pem_path, key_pem_path, tls_err, sizeof(tls_err));
    if (!sctx) {
        syntra_set_error(tls_err[0] ? tls_err : "failed to initialize TLS server context");
        return NULL;
    }
    void* listener = syntra_tcp_bind_internal(host, port, sctx);
    if (!listener) {
        syntra_tls_server_ctx_free(sctx);
        return NULL;
    }
    return listener;
#else
    (void)host; (void)port; (void)cert_pem_path; (void)key_pem_path;
    syntra_set_error("TLS server transport is unavailable in this build configuration");
    return NULL;
#endif
}

void* syntra_tcp_listen_tls(int64_t port, const char* cert_pem_path, const char* key_pem_path) {
    return syntra_tcp_bind_tls("0.0.0.0", port, cert_pem_path, key_pem_path);
}

static void* syntra_tcp_accept_internal(void* listener_ptr, int perform_tls) {
    size_t lidx = 0;
    syntra_sock_t lfd = SYNTRA_INVALID_SOCK;
    void* tls_server_ctx = NULL;
    if (!syntra_net_listener_pin(listener_ptr, &lidx, &lfd, NULL, &tls_server_ctx)) {
        syntra_set_error("cannot accept from a null or closed TCP listener");
        return NULL;
    }
    struct sockaddr_storage client_addr;
    socklen_t client_len = (socklen_t)sizeof(client_addr);
    syntra_gc_safe_region_enter();
    syntra_sock_t client_fd = accept(lfd, (struct sockaddr*)&client_addr, &client_len);
    syntra_gc_safe_region_exit();
    if (!syntra_sock_valid(client_fd)) {
        syntra_net_listener_unpin(lidx);
        syntra_set_error("TCP accept failed");
        return NULL;
    }
    syntra_tcp_configure_no_sigpipe(client_fd);

    int nodelay = 1;
    (void)setsockopt(client_fd, IPPROTO_TCP, TCP_NODELAY, (const char*)&nodelay, sizeof(nodelay));

    int buf_size = 131072;
    (void)setsockopt(client_fd, SOL_SOCKET, SO_RCVBUF, (const char*)&buf_size, sizeof(buf_size));
    (void)setsockopt(client_fd, SOL_SOCKET, SO_SNDBUF, (const char*)&buf_size, sizeof(buf_size));

    void* tls_conn = NULL;
#ifdef SYNTRA_ENABLE_TLS
    if (perform_tls && tls_server_ctx) {
        syntra_sock_set_timeout_ms(client_fd, SO_RCVTIMEO, 10000);
        syntra_sock_set_timeout_ms(client_fd, SO_SNDTIMEO, 10000);
        char tls_err[512] = {0};
        syntra_gc_safe_region_enter();
        tls_conn = syntra_tls_accept_fd(
            (syntra_tls_server_ctx_t*)tls_server_ctx,
            (intptr_t)client_fd,
            tls_err,
            sizeof(tls_err)
        );
        syntra_gc_safe_region_exit();
        if (!tls_conn) {
            syntra_net_listener_unpin(lidx);
            syntra_sock_close(client_fd);
            syntra_set_error(tls_err[0] ? tls_err : "TLS server handshake failed");
            return NULL;
        }
    }
#else
    (void)perform_tls;
#endif
    syntra_net_listener_unpin(lidx);

    syntra_sock_set_timeout_ms(client_fd, SO_RCVTIMEO, 2000);
    syntra_sock_set_timeout_ms(client_fd, SO_SNDTIMEO, 5000);

    void* stream = syntra_net_stream_alloc(client_fd, tls_conn);
    if (!stream) {
#ifdef SYNTRA_ENABLE_TLS
        if (tls_conn) syntra_tls_close((syntra_tls_conn_t*)tls_conn);
#endif
        syntra_sock_close(client_fd);
        syntra_set_error("TCP stream handle table limit reached");
        return NULL;
    }
    return stream;
}

void* syntra_tcp_accept(void* listener_ptr) {
    return syntra_tcp_accept_internal(listener_ptr, 1);
}

void* syntra_tcp_accept_raw(void* listener_ptr) {
    return syntra_tcp_accept_internal(listener_ptr, 0);
}

void syntra_tcp_set_read_timeout(void* stream_ptr, int64_t ms) {
    if (ms < 0 || ms > INT64_C(86400000)) {
        syntra_set_error("TCP read timeout must be between 0 and 86400000 ms");
        return;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        syntra_set_error("cannot set read timeout on a null or closed TCP stream");
        return;
    }
    syntra_sock_set_timeout_ms(sfd, SO_RCVTIMEO, (int)ms);
    syntra_net_stream_unpin(sidx);
}

void syntra_tcp_set_write_timeout(void* stream_ptr, int64_t ms) {
    if (ms < 0 || ms > INT64_C(86400000)) {
        syntra_set_error("TCP write timeout must be between 0 and 86400000 ms");
        return;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        syntra_set_error("cannot set write timeout on a null or closed TCP stream");
        return;
    }
    syntra_sock_set_timeout_ms(sfd, SO_SNDTIMEO, (int)ms);
    syntra_net_stream_unpin(sidx);
}

static char* syntra_tcp_format_sockaddr(const struct sockaddr_storage* ss) {
    char ip[INET6_ADDRSTRLEN] = {0};
    char out[INET6_ADDRSTRLEN + 16] = {0};
    if (ss->ss_family == AF_INET) {
        const struct sockaddr_in* s4 = (const struct sockaddr_in*)ss;
        if (inet_ntop(AF_INET, &s4->sin_addr, ip, sizeof(ip))) {
            snprintf(out, sizeof(out), "%s:%u", ip, (unsigned)ntohs(s4->sin_port));
        }
    } else if (ss->ss_family == AF_INET6) {
        const struct sockaddr_in6* s6 = (const struct sockaddr_in6*)ss;
        if (inet_ntop(AF_INET6, &s6->sin6_addr, ip, sizeof(ip))) {
            snprintf(out, sizeof(out), "[%s]:%u", ip, (unsigned)ntohs(s6->sin6_port));
        }
    }
    return syntra_owned_string_register(strdup(out));
}

char* syntra_tcp_peer_addr(void* stream_ptr) {
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        return syntra_owned_string_register(strdup(""));
    }
    struct sockaddr_storage ss;
    socklen_t len = (socklen_t)sizeof(ss);
    int rc = getpeername(sfd, (struct sockaddr*)&ss, &len);
    syntra_net_stream_unpin(sidx);
    if (rc != 0) return syntra_owned_string_register(strdup(""));
    return syntra_tcp_format_sockaddr(&ss);
}

char* syntra_tcp_local_addr(void* stream_ptr) {
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        return syntra_owned_string_register(strdup(""));
    }
    struct sockaddr_storage ss;
    socklen_t len = (socklen_t)sizeof(ss);
    int rc = getsockname(sfd, (struct sockaddr*)&ss, &len);
    syntra_net_stream_unpin(sidx);
    if (rc != 0) return syntra_owned_string_register(strdup(""));
    return syntra_tcp_format_sockaddr(&ss);
}

int64_t syntra_tcp_last_read_timed_out(void* stream_ptr) {
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(stream_ptr, SYNTRA_NET_TAG_STREAM, &idx, &gen)) return 0;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    int flag = 0;
    if (idx < g_net_streams_cap && g_net_streams[idx].gen == gen) {
        flag = g_net_streams[idx].last_read_timed_out;
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return flag ? 1 : 0;
}

static void syntra_net_stream_set_timed_out(size_t idx, int flag) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx < g_net_streams_cap) {
        g_net_streams[idx].last_read_timed_out = flag ? 1 : 0;
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
}

char* syntra_tcp_read(void* stream_ptr, int64_t max_len) {
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("cannot read from a null or closed TCP stream");
        return syntra_owned_string_register(strdup(""));
    }
    if (max_len <= 0) max_len = 65536;
    if (max_len > INT64_C(16777216)) max_len = INT64_C(16777216);
    char* buf = (char*)malloc((size_t)max_len + 1);
    if (!buf) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TCP read buffer allocation failed");
        return syntra_owned_string_register(strdup(""));
    }
#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256] = {0};
        syntra_gc_safe_region_enter();
        int tn = syntra_tls_read(
            (syntra_tls_conn_t*)stls,
            buf,
            (size_t)max_len,
            tls_err,
            sizeof(tls_err)
        );
        syntra_gc_safe_region_exit();
        syntra_net_stream_set_timed_out(sidx, tn == -2 ? 1 : 0);
        syntra_net_stream_unpin(sidx);
        if (tn == -2) {
            free(buf);
            return syntra_owned_string_register(strdup(""));
        }
        if (tn < 0) {
            free(buf);
            syntra_set_error(tls_err[0] ? tls_err : "TLS read failed");
            return syntra_owned_string_register(strdup(""));
        }
        buf[tn] = '\0';
        return syntra_owned_string_register(buf);
    }
#endif
    int64_t n = 0;
    syntra_gc_safe_region_enter();
    do {
#ifdef _WIN32
        int req = (max_len > INT_MAX) ? INT_MAX : (int)max_len;
        n = (int64_t)recv(sfd, buf, req, 0);
#else
        n = (int64_t)recv(sfd, buf, (size_t)max_len, 0);
#endif
    } while (n < 0 && syntra_sock_is_eintr());
    int is_timeout = (n < 0 && syntra_sock_is_wouldblock());
    syntra_gc_safe_region_exit();
    syntra_net_stream_set_timed_out(sidx, is_timeout ? 1 : 0);
    syntra_net_stream_unpin(sidx);
    if (n < 0 && !is_timeout) {
        free(buf);
        syntra_set_error("TCP read failed");
        return syntra_owned_string_register(strdup(""));
    }
    if (n < 0) n = 0;
    buf[n] = '\0';
    return syntra_owned_string_register(buf);
}

int64_t syntra_tcp_write(void* stream_ptr, const char* data) {
    if (!data) {
        syntra_set_error("cannot write through a null data pointer");
        return 0;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("cannot write to a null or closed TCP stream");
        return 0;
    }
    size_t len = strlen(data);
    if (len > (size_t)INT64_C(16777216)) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TCP write exceeds the 16 MiB per-call limit");
        return 0;
    }
#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256] = {0};
        syntra_gc_safe_region_enter();
        int written = syntra_tls_write(
            (syntra_tls_conn_t*)stls,
            data,
            len,
            tls_err,
            sizeof(tls_err)
        );
        syntra_gc_safe_region_exit();
        syntra_net_stream_unpin(sidx);
        if (written == -2) {
            syntra_set_error(tls_err[0] ? tls_err : "TLS write timed out");
            return 0;
        }
        if (written < 0) {
            syntra_set_error(tls_err[0] ? tls_err : "TLS write failed");
            return 0;
        }
        return (int64_t)written;
    }
#endif
    size_t sent = 0;
    int flags = 0;
#if !defined(_WIN32) && defined(MSG_NOSIGNAL)
    flags |= MSG_NOSIGNAL;
#endif
    syntra_gc_safe_region_enter();
    while (sent < len) {
#ifdef _WIN32
        size_t rem = len - sent;
        int chunk = (rem > (size_t)INT_MAX) ? INT_MAX : (int)rem;
        int64_t n = (int64_t)send(sfd, data + sent, chunk, flags);
#else
        int64_t n = (int64_t)send(sfd, data + sent, len - sent, flags);
#endif
        if (n < 0 && syntra_sock_is_eintr()) continue;
        if (n <= 0) {
            syntra_gc_safe_region_exit();
            syntra_net_stream_unpin(sidx);
            syntra_set_error("TCP write failed");
            return 0;
        }
        sent += (size_t)n;
    }
    syntra_gc_safe_region_exit();
    syntra_net_stream_unpin(sidx);
    return (int64_t)sent;
}

void* syntra_tcp_read_bytes(void* stream_ptr, int64_t max_len) {
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("cannot read from a null or closed TCP stream");
        return syntra_alloc_array(0);
    }
    if (max_len <= 0) max_len = 65536;
    if (max_len > INT64_C(16777216)) max_len = INT64_C(16777216);
    unsigned char* buf = (unsigned char*)malloc((size_t)max_len);
    if (!buf) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TCP readBytes buffer allocation failed");
        return syntra_alloc_array(0);
    }
    int64_t n = 0;
#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256] = {0};
        syntra_gc_safe_region_enter();
        int got = syntra_tls_read(
            (syntra_tls_conn_t*)stls,
            (char*)buf,
            (size_t)max_len,
            tls_err,
            sizeof(tls_err)
        );
        syntra_gc_safe_region_exit();
        syntra_net_stream_set_timed_out(sidx, got == -2 ? 1 : 0);
        syntra_net_stream_unpin(sidx);
        if (got == -2) {
            free(buf);
            return syntra_alloc_array(0);
        }
        if (got < 0) {
            free(buf);
            syntra_set_error(tls_err[0] ? tls_err : "TLS readBytes failed");
            return syntra_alloc_array(0);
        }
        n = (int64_t)got;
    } else
#endif
    {
        syntra_gc_safe_region_enter();
        do {
#ifdef _WIN32
            int chunk = (max_len > (int64_t)INT_MAX) ? INT_MAX : (int)max_len;
            n = (int64_t)recv(sfd, (char*)buf, chunk, 0);
#else
            n = (int64_t)recv(sfd, buf, (size_t)max_len, 0);
#endif
        } while (n < 0 && syntra_sock_is_eintr());
        int is_timeout = (n < 0 && syntra_sock_is_wouldblock());
        syntra_gc_safe_region_exit();
        syntra_net_stream_set_timed_out(sidx, is_timeout ? 1 : 0);
        syntra_net_stream_unpin(sidx);
        if (n < 0 && !is_timeout) {
            free(buf);
            syntra_set_error("TCP readBytes failed");
            return syntra_alloc_array(0);
        }
        if (n < 0) n = 0;
    }

    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array(n);
    if (arr && arr->elements) {
        for (int64_t i = 0; i < n; i++) {
            arr->elements[i] = (int64_t)buf[i];
        }
    }
    free(buf);
    return arr ? (void*)arr : syntra_alloc_array(0);
}

int64_t syntra_tcp_write_bytes(void* stream_ptr, void* array_ptr) {
    if (!array_ptr) {
        syntra_set_error("cannot writeBytes through a null byte array");
        return 0;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("cannot writeBytes to a null or closed TCP stream");
        return 0;
    }
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (arr->length <= 0) {
        syntra_net_stream_unpin(sidx);
        return 0;
    }
    if (arr->length > INT64_C(16777216)) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TCP writeBytes exceeds the 16 MiB per-call limit");
        return 0;
    }
    size_t len = (size_t)arr->length;
    unsigned char* raw = (unsigned char*)malloc(len);
    if (!raw) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TCP writeBytes buffer allocation failed");
        return 0;
    }
    for (size_t i = 0; i < len; i++) {
        raw[i] = (unsigned char)(arr->elements[i] & 0xFF);
    }
#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256] = {0};
        syntra_gc_safe_region_enter();
        int written = syntra_tls_write(
            (syntra_tls_conn_t*)stls,
            (const char*)raw,
            len,
            tls_err,
            sizeof(tls_err)
        );
        syntra_gc_safe_region_exit();
        syntra_net_stream_unpin(sidx);
        free(raw);
        if (written < 0) {
            syntra_set_error(tls_err[0] ? tls_err : "TLS writeBytes failed");
            return 0;
        }
        return (int64_t)written;
    }
#endif
    size_t sent = 0;
    int flags = 0;
#if !defined(_WIN32) && defined(MSG_NOSIGNAL)
    flags |= MSG_NOSIGNAL;
#endif
    syntra_gc_safe_region_enter();
    while (sent < len) {
#ifdef _WIN32
        size_t rem = len - sent;
        int chunk = (rem > (size_t)INT_MAX) ? INT_MAX : (int)rem;
        int64_t n = (int64_t)send(sfd, (const char*)(raw + sent), chunk, flags);
#else
        int64_t n = (int64_t)send(sfd, raw + sent, len - sent, flags);
#endif
        if (n < 0 && syntra_sock_is_eintr()) continue;
        if (n <= 0) {
            syntra_gc_safe_region_exit();
            syntra_net_stream_unpin(sidx);
            free(raw);
            syntra_set_error("TCP writeBytes failed");
            return 0;
        }
        sent += (size_t)n;
    }
    syntra_gc_safe_region_exit();
    syntra_net_stream_unpin(sidx);
    free(raw);
    return (int64_t)sent;
}

int64_t syntra_tcp_listener_port(void* listener_ptr) {
    size_t lidx = 0;
    int port = 0;
    if (!syntra_net_listener_pin(listener_ptr, &lidx, NULL, &port, NULL)) return 0;
    syntra_net_listener_unpin(lidx);
    return (int64_t)port;
}

void syntra_tcp_close(void* ptr) {
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(ptr, SYNTRA_NET_TAG_STREAM, &idx, &gen)) return;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx >= g_net_streams_cap || g_net_streams[idx].gen != gen || g_net_streams[idx].closing) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return; // Safe idempotent double-close
    }
    g_net_streams[idx].closing = 1;
    syntra_sock_t wake_fd = g_net_streams[idx].fd;
    if (syntra_sock_valid(wake_fd)) {
        syntra_sock_shutdown_both(wake_fd);
    }
    while (g_net_streams[idx].in_use > 0) {
        syntra_gc_cond_wait_safe(&g_net_table_cond, &g_net_table_lock);
    }
    void* tls = g_net_streams[idx].tls;
    syntra_sock_t fd = g_net_streams[idx].fd;
    pthread_mutex_t* wl = g_net_streams[idx].io_write_lock;
    g_net_streams[idx].tls = NULL;
    g_net_streams[idx].fd = SYNTRA_INVALID_SOCK;
    g_net_streams[idx].io_write_lock = NULL;
    g_net_streams[idx].last_read_timed_out = 0;
    g_net_streams[idx].gen = 0;
    g_net_streams[idx].closing = 0;
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    if (wl) {
        pthread_mutex_destroy(wl);
        free(wl);
    }

#ifdef SYNTRA_ENABLE_TLS
    if (tls) {
        syntra_tls_close((syntra_tls_conn_t*)tls);
    }
#else
    (void)tls;
#endif
    if (syntra_sock_valid(fd)) {
        syntra_sock_close(fd);
    }
}

void syntra_tcp_listener_close(void* ptr) {
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(ptr, SYNTRA_NET_TAG_LISTENER, &idx, &gen)) return;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx >= g_net_listeners_cap || g_net_listeners[idx].gen != gen || g_net_listeners[idx].closing) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return; // Safe idempotent double-close
    }
    g_net_listeners[idx].closing = 1;
    syntra_sock_t wake_fd = g_net_listeners[idx].fd;
    if (syntra_sock_valid(wake_fd)) {
        syntra_sock_shutdown_both(wake_fd);
    }
    while (g_net_listeners[idx].in_use > 0) {
        syntra_gc_cond_wait_safe(&g_net_table_cond, &g_net_table_lock);
    }
    void* sctx = g_net_listeners[idx].tls_server_ctx;
    syntra_sock_t fd = g_net_listeners[idx].fd;
    g_net_listeners[idx].tls_server_ctx = NULL;
    g_net_listeners[idx].fd = SYNTRA_INVALID_SOCK;
    g_net_listeners[idx].gen = 0;
    g_net_listeners[idx].closing = 0;
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();

#ifdef SYNTRA_ENABLE_TLS
    if (sctx) {
        syntra_tls_server_ctx_free((syntra_tls_server_ctx_t*)sctx);
    }
#else
    (void)sctx;
#endif
    if (syntra_sock_valid(fd)) {
        syntra_sock_close(fd);
    }
}

static int syntra_tcp_connect_with_timeout(
    syntra_sock_t fd,
    const struct sockaddr* addr,
    int addrlen,
    int timeout_ms
) {
#ifdef _WIN32
    u_long nb = 1;
    if (ioctlsocket(fd, FIONBIO, &nb) != 0) {
        return connect(fd, addr, addrlen) == 0;
    }
    int rc = connect(fd, addr, addrlen);
    int ok = 0;
    if (rc == 0) {
        ok = 1;
    } else if (WSAGetLastError() == WSAEWOULDBLOCK) {
        fd_set wfds, efds;
        FD_ZERO(&wfds);
        FD_ZERO(&efds);
        FD_SET(fd, &wfds);
        FD_SET(fd, &efds);
        struct timeval tv;
        tv.tv_sec = timeout_ms / 1000;
        tv.tv_usec = (timeout_ms % 1000) * 1000;
        int sel = select(0, NULL, &wfds, &efds, &tv);
        if (sel > 0) {
            int so_err = 0;
            int so_len = (int)sizeof(so_err);
            if (getsockopt(fd, SOL_SOCKET, SO_ERROR, (char*)&so_err, &so_len) == 0 && so_err == 0) {
                ok = 1;
            }
        }
    }
    nb = 0;
    (void)ioctlsocket(fd, FIONBIO, &nb);
    return ok;
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) {
        return connect(fd, addr, (socklen_t)addrlen) == 0;
    }
    int rc = connect(fd, addr, (socklen_t)addrlen);
    int ok = 0;
    if (rc == 0) {
        ok = 1;
    } else if (errno == EINPROGRESS) {
        for (;;) {
            struct pollfd pfd;
            pfd.fd = fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            int prc = poll(&pfd, 1, timeout_ms);
            if (prc < 0 && errno == EINTR) continue;
            if (prc > 0) {
                int so_err = 0;
                socklen_t so_len = (socklen_t)sizeof(so_err);
                if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_err, &so_len) == 0 && so_err == 0) {
                    ok = 1;
                }
            }
            break;
        }
    }
    (void)fcntl(fd, F_SETFL, flags);
    return ok;
#endif
}

static syntra_sock_t syntra_tcp_open_connected_fd(const char* host, int64_t port) {
    if (!syntra_net_ensure_init()) {
        syntra_set_error("network subsystem initialization failed");
        return SYNTRA_INVALID_SOCK;
    }
    if (port < 1 || port > 65535) {
        syntra_set_error("TCP destination port must be between 1 and 65535");
        return SYNTRA_INVALID_SOCK;
    }
    if (!host || host[0] == '\0') {
        syntra_set_error("TCP destination host cannot be empty");
        return SYNTRA_INVALID_SOCK;
    }

    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%lld", (long long)port);
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo* res = NULL;
    syntra_gc_safe_region_enter();
    int gai_rc = getaddrinfo(host, port_str, &hints, &res);
    syntra_gc_safe_region_exit();
    if (gai_rc != 0 || !res) {
        syntra_set_error("TCP host name lookup failed");
        return SYNTRA_INVALID_SOCK;
    }

    syntra_sock_t fd = SYNTRA_INVALID_SOCK;
    for (struct addrinfo* it = res; it; it = it->ai_next) {
        syntra_sock_t candidate = socket(it->ai_family, it->ai_socktype, it->ai_protocol);
        if (!syntra_sock_valid(candidate)) continue;
        syntra_tcp_configure_no_sigpipe(candidate);
        syntra_gc_safe_region_enter();
        int conn_ok = syntra_tcp_connect_with_timeout(
            candidate,
            it->ai_addr,
            (int)it->ai_addrlen,
            10000
        );
        syntra_gc_safe_region_exit();
        if (conn_ok) {
            fd = candidate;
            break;
        }
        syntra_sock_close(candidate);
    }
    freeaddrinfo(res);

    if (!syntra_sock_valid(fd)) {
        syntra_set_error("TCP connection failed");
        return SYNTRA_INVALID_SOCK;
    }
    int nodelay = 1;
    (void)setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, (const char*)&nodelay, sizeof(nodelay));
    return fd;
}

void* syntra_tcp_connect(const char* host, int64_t port) {
    syntra_sock_t fd = syntra_tcp_open_connected_fd(host ? host : "127.0.0.1", port);
    if (!syntra_sock_valid(fd)) return NULL;
    syntra_sock_set_timeout_ms(fd, SO_RCVTIMEO, 15000);
    syntra_sock_set_timeout_ms(fd, SO_SNDTIMEO, 15000);
    void* stream = syntra_net_stream_alloc(fd, NULL);
    if (!stream) {
        syntra_sock_close(fd);
        syntra_set_error("TCP stream handle table limit reached");
        return NULL;
    }
    return stream;
}

void* syntra_tcp_connect_tls_ca(const char* host, int64_t port, const char* ca_pem_path) {
#ifdef SYNTRA_ENABLE_TLS
    if (!host || host[0] == '\0') {
        syntra_set_error("verified TLS requires a non-empty hostname");
        return NULL;
    }
    syntra_sock_t fd = syntra_tcp_open_connected_fd(host, port);
    if (!syntra_sock_valid(fd)) return NULL;

    syntra_sock_set_timeout_ms(fd, SO_RCVTIMEO, 15000);
    syntra_sock_set_timeout_ms(fd, SO_SNDTIMEO, 15000);

    char tls_err[512] = {0};
    const char* ca_opt = (ca_pem_path && ca_pem_path[0] != '\0') ? ca_pem_path : NULL;
    syntra_gc_safe_region_enter();
    syntra_tls_conn_t* tls =
        syntra_tls_connect_fd((intptr_t)fd, host, ca_opt, tls_err, sizeof(tls_err));
    syntra_gc_safe_region_exit();
    if (!tls) {
        syntra_sock_close(fd);
        syntra_set_error(tls_err[0] ? tls_err : "TLS certificate or hostname verification failed");
        return NULL;
    }

    void* stream = syntra_net_stream_alloc(fd, tls);
    if (!stream) {
        syntra_tls_close(tls);
        syntra_sock_close(fd);
        syntra_set_error("TLS stream handle table limit reached");
        return NULL;
    }
    return stream;
#else
    (void)host;
    (void)port;
    (void)ca_pem_path;
    syntra_set_error("verified TLS transport is unavailable in this build configuration");
    return NULL;
#endif
}

void* syntra_tcp_connect_tls(const char* host, int64_t port) {
    return syntra_tcp_connect_tls_ca(host, port, NULL);
}

void syntra_tcp_start_tls_ca(void* stream_ptr, const char* host, const char* ca_pem_path) {
#ifdef SYNTRA_ENABLE_TLS
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("TcpStream.startTls called on closed stream");
        return;
    }
    if (stls) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TcpStream is already upgraded to TLS");
        return;
    }
    if (!host || host[0] == '\0') {
        syntra_net_stream_unpin(sidx);
        syntra_tcp_close(stream_ptr);
        syntra_set_error("verified TLS requires a non-empty hostname");
        return;
    }

    syntra_sock_set_timeout_ms(sfd, SO_RCVTIMEO, 15000);
    syntra_sock_set_timeout_ms(sfd, SO_SNDTIMEO, 15000);

    char tls_err[512] = {0};
    const char* ca_opt = (ca_pem_path && ca_pem_path[0] != '\0') ? ca_pem_path : NULL;
    syntra_gc_safe_region_enter();
    syntra_tls_conn_t* tls =
        syntra_tls_connect_fd((intptr_t)sfd, host, ca_opt, tls_err, sizeof(tls_err));
    syntra_gc_safe_region_exit();
    if (!tls) {
        syntra_net_stream_unpin(sidx);
        syntra_tcp_close(stream_ptr);
        syntra_set_error(tls_err[0] ? tls_err : "TLS certificate or hostname verification failed");
        return;
    }
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    g_net_streams[sidx].tls = tls;
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    syntra_net_stream_unpin(sidx);
#else
    (void)stream_ptr;
    (void)host;
    (void)ca_pem_path;
    syntra_set_error("verified TLS transport is unavailable in this build configuration");
#endif
}

void syntra_tcp_start_tls(void* stream_ptr, const char* host) {
    syntra_tcp_start_tls_ca(stream_ptr, host, NULL);
}

void syntra_tcp_accept_tls(void* stream_ptr, const char* cert_pem_path, const char* key_pem_path) {
#ifdef SYNTRA_ENABLE_TLS
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("TcpStream.acceptTls called on closed stream");
        return;
    }
    if (stls) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TcpStream is already upgraded to TLS");
        return;
    }
    char tls_err[512] = {0};
    syntra_tls_server_ctx_t* sctx =
        syntra_tls_get_cached_server_ctx(cert_pem_path, key_pem_path, tls_err, sizeof(tls_err));
    if (!sctx) {
        syntra_net_stream_unpin(sidx);
        syntra_tcp_close(stream_ptr);
        syntra_set_error(tls_err[0] ? tls_err : "failed to initialize TLS server context");
        return;
    }
    syntra_sock_set_timeout_ms(sfd, SO_RCVTIMEO, 10000);
    syntra_sock_set_timeout_ms(sfd, SO_SNDTIMEO, 10000);
    syntra_gc_safe_region_enter();
    syntra_tls_conn_t* tls =
        syntra_tls_accept_fd(sctx, (intptr_t)sfd, tls_err, sizeof(tls_err));
    syntra_gc_safe_region_exit();
    if (!tls) {
        syntra_net_stream_unpin(sidx);
        syntra_tcp_close(stream_ptr);
        syntra_set_error(tls_err[0] ? tls_err : "TLS server handshake failed");
        return;
    }
    syntra_sock_set_timeout_ms(sfd, SO_RCVTIMEO, 2000);
    syntra_sock_set_timeout_ms(sfd, SO_SNDTIMEO, 5000);
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    g_net_streams[sidx].tls = tls;
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    syntra_net_stream_unpin(sidx);
#else
    (void)stream_ptr;
    (void)cert_pem_path;
    (void)key_pem_path;
    syntra_set_error("TLS server transport is unavailable in this build configuration");
#endif
}

// ─── RFC 6455 WebSocket Native Protocols & Cryptography ───────────────────────

static int syntra_stream_recv_exact(syntra_sock_t sfd, void* stls, uint8_t* buf, size_t len) {
    if (!syntra_sock_valid(sfd)) return 0;
    size_t total = 0;
#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256];
        while (total < len) {
            tls_err[0] = '\0';
            syntra_gc_safe_region_enter();
            int n = syntra_tls_read(
                (syntra_tls_conn_t*)stls,
                (char*)(buf + total),
                len - total,
                tls_err,
                sizeof(tls_err)
            );
            syntra_gc_safe_region_exit();
            if (n <= 0) {
                if (n == -2) {
                    syntra_set_error("TLS WebSocket read timed out");
                } else if (n < 0) {
                    syntra_set_error(tls_err[0] ? tls_err : "TLS WebSocket read failed");
                }
                return 0;
            }
            total += (size_t)n;
        }
        return 1;
    }
#else
    (void)stls;
#endif
    syntra_gc_safe_region_enter();
    while (total < len) {
#ifdef _WIN32
        size_t rem = len - total;
        int chunk = (rem > (size_t)INT_MAX) ? INT_MAX : (int)rem;
        int64_t n = (int64_t)recv(sfd, (char*)(buf + total), chunk, 0);
#else
        int64_t n = (int64_t)recv(sfd, buf + total, len - total, 0);
#endif
        if (n < 0 && syntra_sock_is_eintr()) continue;
        if (n <= 0) {
            syntra_gc_safe_region_exit();
            return 0;
        }
        total += (size_t)n;
    }
    syntra_gc_safe_region_exit();
    return 1;
}

static int syntra_stream_send_exact(syntra_sock_t sfd, void* stls, const uint8_t* buf, size_t len) {
    if (!syntra_sock_valid(sfd)) return 0;
    size_t total = 0;
#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256];
        while (total < len) {
            tls_err[0] = '\0';
            syntra_gc_safe_region_enter();
            int n = syntra_tls_write(
                (syntra_tls_conn_t*)stls,
                (const char*)(buf + total),
                len - total,
                tls_err,
                sizeof(tls_err)
            );
            syntra_gc_safe_region_exit();
            if (n <= 0) {
                syntra_set_error(tls_err[0] ? tls_err : "TLS WebSocket write failed");
                return 0;
            }
            total += (size_t)n;
        }
        return 1;
    }
#else
    (void)stls;
#endif
    int flags = 0;
#if !defined(_WIN32) && defined(MSG_NOSIGNAL)
    flags |= MSG_NOSIGNAL;
#endif
    syntra_gc_safe_region_enter();
    while (total < len) {
#ifdef _WIN32
        size_t rem = len - total;
        int chunk = (rem > (size_t)INT_MAX) ? INT_MAX : (int)rem;
        int64_t n = (int64_t)send(sfd, (const char*)(buf + total), chunk, flags);
#else
        int64_t n = (int64_t)send(sfd, buf + total, len - total, flags);
#endif
        if (n < 0 && syntra_sock_is_eintr()) continue;
        if (n <= 0) {
            syntra_gc_safe_region_exit();
            return 0;
        }
        total += (size_t)n;
    }
    syntra_gc_safe_region_exit();
    return 1;
}

static inline uint32_t syntra_rol32(uint32_t val, int bits) {
    return (val << bits) | (val >> (32 - bits));
}

static void syntra_sha1(const uint8_t* data, size_t len, uint8_t hash[20]) {
    memset(hash, 0, 20);
    uint32_t h0 = 0x67452301;
    uint32_t h1 = 0xEFCDAB89;
    uint32_t h2 = 0x98BADCFE;
    uint32_t h3 = 0x10325476;
    uint32_t h4 = 0xC3D2E1F0;

    uint64_t bit_len = (uint64_t)len * 8;
    size_t padded_len = ((len + 8 + 64) / 64) * 64;
    uint8_t* msg = (uint8_t*)calloc(padded_len, 1);
    if (!msg) return;
    memcpy(msg, data, len);
    msg[len] = 0x80;

    for (int i = 0; i < 8; i++) {
        msg[padded_len - 8 + i] = (uint8_t)(bit_len >> (56 - i * 8));
    }

    for (size_t chunk = 0; chunk < padded_len; chunk += 64) {
        uint32_t w[80];
        for (int i = 0; i < 16; i++) {
            size_t off = chunk + i * 4;
            w[i] = ((uint32_t)msg[off] << 24) |
                   ((uint32_t)msg[off + 1] << 16) |
                   ((uint32_t)msg[off + 2] << 8) |
                   ((uint32_t)msg[off + 3]);
        }
        for (int i = 16; i < 80; i++) {
            w[i] = syntra_rol32(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
        }

        uint32_t a = h0, b = h1, c = h2, d = h3, e = h4;
        for (int i = 0; i < 80; i++) {
            uint32_t f, k;
            if (i < 20) {
                f = (b & c) | ((~b) & d);
                k = 0x5A827999;
            } else if (i < 40) {
                f = b ^ c ^ d;
                k = 0x6ED9EBA1;
            } else if (i < 60) {
                f = (b & c) | (b & d) | (c & d);
                k = 0x8F1BBCDC;
            } else {
                f = b ^ c ^ d;
                k = 0xCA62C1D6;
            }
            uint32_t temp = syntra_rol32(a, 5) + f + e + k + w[i];
            e = d;
            d = c;
            c = syntra_rol32(b, 30);
            b = a;
            a = temp;
        }

        h0 += a;
        h1 += b;
        h2 += c;
        h3 += d;
        h4 += e;
    }
    free(msg);

    uint32_t hs[5] = {h0, h1, h2, h3, h4};
    for (int i = 0; i < 5; i++) {
        hash[i * 4] = (uint8_t)(hs[i] >> 24);
        hash[i * 4 + 1] = (uint8_t)(hs[i] >> 16);
        hash[i * 4 + 2] = (uint8_t)(hs[i] >> 8);
        hash[i * 4 + 3] = (uint8_t)(hs[i]);
    }
}

static const char BASE64_CHARS[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

static char* syntra_base64_encode(const uint8_t* data, size_t len) {
    size_t out_len = 4 * ((len + 2) / 3);
    char* out = (char*)malloc(out_len + 1);
    if (!out) return strdup("");

    size_t i = 0, j = 0;
    while (i < len) {
        uint32_t b0 = data[i];
        uint32_t b1 = (i + 1 < len) ? data[i + 1] : 0;
        uint32_t b2 = (i + 2 < len) ? data[i + 2] : 0;

        uint32_t triple = (b0 << 16) | (b1 << 8) | b2;

        out[j++] = BASE64_CHARS[(triple >> 18) & 0x3F];
        out[j++] = BASE64_CHARS[(triple >> 12) & 0x3F];
        out[j++] = (i + 1 < len) ? BASE64_CHARS[(triple >> 6) & 0x3F] : '=';
        out[j++] = (i + 2 < len) ? BASE64_CHARS[triple & 0x3F] : '=';

        i += 3;
    }
    out[out_len] = '\0';
    return out;
}

char* syntra_ws_compute_accept(const char* client_key) {
    if (!client_key) {
        return syntra_owned_string_register(strdup("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
    }
    while (*client_key == ' ' || *client_key == '\t' || *client_key == '\r' || *client_key == '\n') client_key++;
    size_t klen = strlen(client_key);
    while (klen > 0 && (client_key[klen - 1] == ' ' || client_key[klen - 1] == '\t' || client_key[klen - 1] == '\r' || client_key[klen - 1] == '\n')) {
        klen--;
    }
    const char* guid = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    size_t guid_len = strlen(guid);
    size_t comb_len = klen + guid_len;
    char* comb = (char*)malloc(comb_len + 1);
    if (!comb) return syntra_owned_string_register(strdup(""));
    memcpy(comb, client_key, klen);
    memcpy(comb + klen, guid, guid_len);
    comb[comb_len] = '\0';

    uint8_t hash[20];
    syntra_sha1((const uint8_t*)comb, comb_len, hash);
    free(comb);

    return syntra_owned_string_register(syntra_base64_encode(hash, 20));
}

#define SYNTRA_WS_MAX_MESSAGE_SIZE (16u * 1024u * 1024u)

static int syntra_ws_valid_close_status(uint16_t status) {
    return ((status >= 1000 && status <= 1014) &&
            status != 1004 && status != 1005 && status != 1006) ||
        (status >= 3000 && status <= 4999);
}

static int syntra_ws_valid_utf8(const uint8_t* bytes, size_t length) {
    size_t offset = 0;
    while (offset < length) {
        size_t width = syntra_utf8_scalar_width(bytes + offset, length - offset);
        if (width == 0) return 0;
        offset += width;
    }
    return 1;
}

#ifdef _WIN32
#ifdef SYNTRA_TESTING
static uint8_t syntra_ws_test_random_next = 0;
static int syntra_ws_test_random_enabled = 0;

void syntra_ws_test_random_enable(int enabled) {
    syntra_ws_test_random_next = 0;
    syntra_ws_test_random_enabled = enabled;
}
#endif

static int syntra_ws_secure_random(uint8_t* output, size_t length) {
#ifdef SYNTRA_TESTING
    if (syntra_ws_test_random_enabled) {
        for (size_t i = 0; i < length; i++) {
            output[i] = syntra_ws_test_random_next++;
        }
        return 1;
    }
#endif
    while (length > 0) {
        ULONG chunk = length > ULONG_MAX ? ULONG_MAX : (ULONG)length;
        NTSTATUS status = BCryptGenRandom(
            NULL,
            output,
            chunk,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG
        );
        if (status < 0) return 0;
        output += chunk;
        length -= chunk;
    }
    return 1;
}
#else
#ifdef SYNTRA_TESTING
static uint8_t syntra_ws_test_random_next = 0;
static int syntra_ws_test_random_enabled = 0;

void syntra_ws_test_random_enable(int enabled) {
    syntra_ws_test_random_next = 0;
    syntra_ws_test_random_enabled = enabled;
}
#endif

static int syntra_ws_secure_random(uint8_t* output, size_t length) {
#ifdef SYNTRA_TESTING
    if (syntra_ws_test_random_enabled) {
        for (size_t i = 0; i < length; i++) {
            output[i] = syntra_ws_test_random_next++;
        }
        return 1;
    }
#endif
#ifdef __APPLE__
    arc4random_buf(output, length);
    return 1;
#elif defined(__linux__)
    size_t offset = 0;
    while (offset < length) {
        ssize_t count = getrandom(output + offset, length - offset, 0);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return 0;
        offset += (size_t)count;
    }
    return 1;
#else
    int fd = open("/dev/urandom", O_RDONLY);
    if (fd < 0) return 0;
    size_t offset = 0;
    while (offset < length) {
        ssize_t count = read(fd, output + offset, length - offset);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) {
            close(fd);
            return 0;
        }
        offset += (size_t)count;
    }
    close(fd);
    return 1;
#endif
}
#endif

static void syntra_rt_zeroize_mem(void* ptr, size_t len) {
    if (!ptr || len == 0) return;
    volatile uint8_t* p = (volatile uint8_t*)ptr;
    for (size_t i = 0; i < len; i++) {
        p[i] = 0;
    }
#if defined(__GNUC__) || defined(__clang__)
    __asm__ __volatile__("" : : "r"(ptr) : "memory");
#endif
}

void* syntra_crypto_secure_random(int64_t count) {
    const int64_t max_bytes = INT64_C(1048576);
    if (count < 0 || count > max_bytes) {
        syntra_set_error("SecureRandom byte count must be between 0 and 1048576");
        return NULL;
    }
    syntra_array_t* result = (syntra_array_t*)syntra_alloc_array(count);
    if (!result) return NULL;

    uint8_t random_block[4096];
    int64_t offset = 0;
    while (offset < count) {
        size_t chunk = (size_t)((count - offset) < (int64_t)sizeof(random_block)
            ? (count - offset)
            : (int64_t)sizeof(random_block));
        if (!syntra_ws_secure_random(random_block, chunk)) {
            syntra_rt_zeroize_mem(random_block, sizeof(random_block));
            syntra_set_error("operating system random source failed");
            return NULL;
        }
        for (size_t i = 0; i < chunk; i++) {
            result->elements[offset + (int64_t)i] = (int64_t)random_block[i];
        }
        offset += (int64_t)chunk;
    }
    syntra_rt_zeroize_mem(random_block, sizeof(random_block));
    return result;
}

char* syntra_crypto_secure_random_hex(int64_t count) {
    const int64_t max_bytes = INT64_C(1048576);
    if (count < 0 || count > max_bytes) {
        syntra_set_error("SecureRandom byte count must be between 0 and 1048576");
        return NULL;
    }
    size_t hex_len = (size_t)count * 2u;
    syntra_str_hdr_t* hdr = syntra_alloc_str_hdr_bytes(hex_len + 1u);
    if (!hdr) {
        syntra_set_error("out of memory allocating SecureRandom hex string");
        return NULL;
    }
    char* out = (char*)(hdr + 1);
    static const char hex_chars[] = "0123456789abcdef";
    uint8_t random_block[4096];
    int64_t offset = 0;
    while (offset < count) {
        size_t chunk = (size_t)((count - offset) < (int64_t)sizeof(random_block)
            ? (count - offset)
            : (int64_t)sizeof(random_block));
        if (!syntra_ws_secure_random(random_block, chunk)) {
            syntra_rt_zeroize_mem(random_block, sizeof(random_block));
            free(hdr);
            syntra_set_error("operating system random source failed");
            return NULL;
        }
        size_t dst = (size_t)offset * 2u;
        for (size_t i = 0; i < chunk; i++) {
            out[dst + i * 2u] = hex_chars[random_block[i] >> 4];
            out[dst + i * 2u + 1u] = hex_chars[random_block[i] & 0x0F];
        }
        offset += (int64_t)chunk;
    }
    syntra_rt_zeroize_mem(random_block, sizeof(random_block));
    out[hex_len] = '\0';
    hdr->len = (uint32_t)hex_len;
    hdr->flags = SYNTRA_STR_FLAG_ASCII;
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return out;
}

static pthread_mutex_t* syntra_ws_acquire_write_lock(size_t sidx) {
    pthread_mutex_t* wl = NULL;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (sidx < g_net_streams_cap) {
        wl = g_net_streams[sidx].io_write_lock;
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    if (wl) {
        syntra_gc_safe_region_enter();
        pthread_mutex_lock(wl);
        syntra_gc_safe_region_exit();
    }
    return wl;
}

static int64_t syntra_ws_send_raw_frame(
    size_t sidx,
    syntra_sock_t sfd,
    void* stls,
    uint8_t opcode,
    int masked,
    const uint8_t* data,
    size_t len
) {
    if (len > SYNTRA_WS_MAX_MESSAGE_SIZE) {
        syntra_set_error("WebSocket outbound frame exceeds 16 MiB limit");
        return 0;
    }
    uint8_t hdr[14];
    size_t hdr_len = 0;
    hdr[0] = (uint8_t)(0x80u | (opcode & 0x0Fu));
    uint8_t mask_bit = masked ? 0x80u : 0x00u;
    if (len < 126u) {
        hdr[1] = (uint8_t)(mask_bit | (uint8_t)len);
        hdr_len = 2;
    } else if (len <= 0xFFFFu) {
        hdr[1] = (uint8_t)(mask_bit | 126u);
        hdr[2] = (uint8_t)(len >> 8);
        hdr[3] = (uint8_t)(len & 0xFFu);
        hdr_len = 4;
    } else {
        hdr[1] = (uint8_t)(mask_bit | 127u);
        for (int i = 0; i < 8; i++) {
            hdr[2 + i] = (uint8_t)(len >> (56 - i * 8));
        }
        hdr_len = 10;
    }

    uint8_t mask[4] = {0, 0, 0, 0};
    if (masked) {
        if (!syntra_ws_secure_random(mask, sizeof(mask))) {
            syntra_set_error("WebSocket CSPRNG mask generation failed");
            return 0;
        }
        memcpy(hdr + hdr_len, mask, 4u);
        hdr_len += 4u;
    }

    pthread_mutex_t* wl = syntra_ws_acquire_write_lock(sidx);
    int ok = syntra_stream_send_exact(sfd, stls, hdr, hdr_len);
    if (ok && len > 0 && data) {
        if (!masked) {
            size_t off = 0;
            while (off < len) {
                size_t chunk = len - off;
                if (chunk > 8192u) chunk = 8192u;
                if (!syntra_stream_send_exact(sfd, stls, data + off, chunk)) {
                    ok = 0;
                    break;
                }
                off += chunk;
            }
        } else {
            uint8_t masked_chunk[8192];
            size_t off = 0;
            while (off < len) {
                size_t chunk = len - off;
                if (chunk > sizeof(masked_chunk)) chunk = sizeof(masked_chunk);
                for (size_t i = 0; i < chunk; i++) {
                    masked_chunk[i] = (uint8_t)(data[off + i] ^ mask[(off + i) % 4u]);
                }
                if (!syntra_stream_send_exact(sfd, stls, masked_chunk, chunk)) {
                    ok = 0;
                    break;
                }
                off += chunk;
            }
        }
    }
    if (wl) pthread_mutex_unlock(wl);
    return ok ? (int64_t)(hdr_len + len) : 0;
}

static void syntra_ws_send_error_close(size_t sidx, syntra_sock_t sfd, void* stls, uint16_t code, int client_mode) {
    uint8_t body[2];
    body[0] = (uint8_t)(code >> 8);
    body[1] = (uint8_t)(code & 0xFFu);
    (void)syntra_ws_send_raw_frame(sidx, sfd, stls, 0x08u, client_mode, body, 2u);
}

// Returns: 1 on complete message (*out_data allocated), 0 on clean close/EOF, -1 on protocol error (error set).
static int syntra_ws_read_message_internal(
    void* stream_ptr,
    int expect_masked,
    int expect_binary,
    uint8_t** out_data,
    size_t* out_len
) {
    *out_data = NULL;
    *out_len = 0;
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        return 0;
    }

    int client_mode = expect_masked ? 0 : 1;
    int control_frames = 0;
    int empty_cont_frames = 0;
    int total_frag_frames = 0;
    uint8_t* frag_buf = NULL;
    size_t frag_len = 0;
    size_t frag_cap = 0;
    uint8_t frag_opcode = 0;

    while (1) {
        uint8_t header[2];
        if (!syntra_stream_recv_exact(sfd, stls, header, 2)) {
            free(frag_buf);
            syntra_net_stream_unpin(sidx);
            return 0;
        }

        int fin = (header[0] & 0x80) != 0;
        uint8_t opcode = header[0] & 0x0F;
        if ((header[0] & 0x70) != 0) {
            free(frag_buf);
            syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
            syntra_net_stream_unpin(sidx);
            syntra_set_error("WebSocket RSV bits require an unnegotiated extension");
            return -1;
        }
        int masked = (header[1] & 0x80) != 0;
        if (expect_masked && !masked) {
            free(frag_buf);
            syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
            syntra_net_stream_unpin(sidx);
            syntra_set_error("incoming client WebSocket frames must be masked");
            return -1;
        }
        if (!expect_masked && masked) {
            free(frag_buf);
            syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
            syntra_net_stream_unpin(sidx);
            syntra_set_error("incoming server WebSocket frames must not be masked");
            return -1;
        }

        uint64_t payload_len = header[1] & 0x7F;
        if (payload_len == 126) {
            uint8_t ext[2];
            if (!syntra_stream_recv_exact(sfd, stls, ext, 2)) {
                free(frag_buf);
                syntra_net_stream_unpin(sidx);
                return 0;
            }
            payload_len = ((uint64_t)ext[0] << 8) | ext[1];
            if (payload_len < 126) {
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("non-canonical WebSocket payload length");
                return -1;
            }
        } else if (payload_len == 127) {
            uint8_t ext[8];
            if (!syntra_stream_recv_exact(sfd, stls, ext, 8)) {
                free(frag_buf);
                syntra_net_stream_unpin(sidx);
                return 0;
            }
            payload_len = 0;
            for (int i = 0; i < 8; i++) {
                payload_len = (payload_len << 8) | ext[i];
            }
            if ((payload_len & (UINT64_C(1) << 63)) != 0 || payload_len < 65536) {
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("invalid or non-canonical 64-bit WebSocket payload length");
                return -1;
            }
        }

        if (payload_len > SYNTRA_WS_MAX_MESSAGE_SIZE || payload_len > SIZE_MAX - 1u) {
            free(frag_buf);
            syntra_ws_send_error_close(sidx, sfd, stls, 1009u, client_mode);
            syntra_net_stream_unpin(sidx);
            syntra_set_error("WebSocket frame exceeds 16 MiB limit");
            return -1;
        }
        int is_control = (opcode & 0x08) != 0;
        if (is_control && (!fin || payload_len > 125)) {
            free(frag_buf);
            syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
            syntra_net_stream_unpin(sidx);
            syntra_set_error("WebSocket control frames must be final and <= 125 bytes");
            return -1;
        }
        if (opcode != 0x00 && opcode != 0x01 && opcode != 0x02 &&
            opcode != 0x08 && opcode != 0x09 && opcode != 0x0A) {
            free(frag_buf);
            syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
            syntra_net_stream_unpin(sidx);
            syntra_set_error("unknown WebSocket opcode");
            return -1;
        }
        if (opcode == 0x08 && payload_len == 1) {
            free(frag_buf);
            syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
            syntra_net_stream_unpin(sidx);
            syntra_set_error("WebSocket close payload cannot be 1 byte");
            return -1;
        }

        uint8_t mask[4] = {0, 0, 0, 0};
        if (masked) {
            if (!syntra_stream_recv_exact(sfd, stls, mask, 4)) {
                free(frag_buf);
                syntra_net_stream_unpin(sidx);
                return 0;
            }
        }

        uint8_t* payload = NULL;
        if (payload_len <= 65536u) {
            payload = (uint8_t*)malloc((size_t)payload_len + 1u);
            if (!payload) {
                free(frag_buf);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("WebSocket payload allocation failed");
                return -1;
            }
            if (payload_len > 0) {
                if (!syntra_stream_recv_exact(sfd, stls, payload, (size_t)payload_len)) {
                    free(payload);
                    free(frag_buf);
                    syntra_net_stream_unpin(sidx);
                    return 0;
                }
            }
        } else {
            // Read large frames incrementally in 64 KiB chunks so an unauthenticated header
            // claiming 16 MiB followed by EOF cannot trigger an upfront 16 MiB allocation.
            size_t cap = 65536u;
            size_t got = 0;
            payload = (uint8_t*)malloc(cap + 1u);
            if (!payload) {
                free(frag_buf);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("WebSocket payload allocation failed");
                return -1;
            }
            while (got < (size_t)payload_len) {
                size_t want = (size_t)payload_len - got;
                if (want > 65536u) want = 65536u;
                if (got + want > cap) {
                    size_t next_cap = cap * 2u;
                    if (next_cap > (size_t)payload_len) next_cap = (size_t)payload_len;
                    if (next_cap < got + want) next_cap = got + want;
                    uint8_t* grown = (uint8_t*)realloc(payload, next_cap + 1u);
                    if (!grown) {
                        free(payload);
                        free(frag_buf);
                        syntra_net_stream_unpin(sidx);
                        syntra_set_error("WebSocket payload allocation failed");
                        return -1;
                    }
                    payload = grown;
                    cap = next_cap;
                }
                if (!syntra_stream_recv_exact(sfd, stls, payload + got, want)) {
                    free(payload);
                    free(frag_buf);
                    syntra_net_stream_unpin(sidx);
                    return 0;
                }
                got += want;
            }
        }
        if (masked) {
            for (size_t i = 0; i < (size_t)payload_len; i++) {
                payload[i] ^= mask[i % 4u];
            }
        }

        if (opcode == 0x09) { // Ping -> Auto-Pong under write lock
            if (++control_frames > 16) {
                free(payload);
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("WebSocket control frame flood limit exceeded");
                return -1;
            }
            (void)syntra_ws_send_raw_frame(sidx, sfd, stls, 0x0Au, client_mode, payload, (size_t)payload_len);
            free(payload);
            continue;
        } else if (opcode == 0x0A) { // Pong
            free(payload);
            if (++control_frames > 16) {
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("WebSocket control frame flood limit exceeded");
                return -1;
            }
            continue;
        } else if (opcode == 0x08) { // Close
            if (payload_len >= 2) {
                uint16_t close_status = (uint16_t)(((uint16_t)payload[0] << 8) | payload[1]);
                if (!syntra_ws_valid_close_status(close_status) ||
                    !syntra_ws_valid_utf8(payload + 2, (size_t)payload_len - 2u)) {
                    free(payload);
                    free(frag_buf);
                    syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                    syntra_net_stream_unpin(sidx);
                    syntra_set_error("invalid WebSocket close status or UTF-8 reason");
                    return -1;
                }
            }
            (void)syntra_ws_send_raw_frame(sidx, sfd, stls, 0x08u, client_mode, payload, (size_t)payload_len);
            free(payload);
            free(frag_buf);
            syntra_net_stream_unpin(sidx);
            return 0;
        }

        // Data frame: reset consecutive control counter
        control_frames = 0;

        if (opcode == 0x01 || opcode == 0x02) {
            if (frag_opcode != 0) {
                free(payload);
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("new WebSocket data frame arrived before fragmented message completed");
                return -1;
            }
            if ((expect_binary && opcode != 0x02) || (!expect_binary && opcode != 0x01)) {
                free(payload);
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1003u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error(expect_binary
                    ? "expected binary WebSocket frame"
                    : "binary WebSocket messages are not supported by the text API");
                return -1;
            }
            if (fin) {
                if (!expect_binary && !syntra_ws_valid_utf8(payload, (size_t)payload_len)) {
                    free(payload);
                    syntra_ws_send_error_close(sidx, sfd, stls, 1007u, client_mode);
                    syntra_net_stream_unpin(sidx);
                    syntra_set_error("WebSocket text payload is not valid UTF-8");
                    return -1;
                }
                payload[payload_len] = '\0';
                *out_data = payload;
                *out_len = (size_t)payload_len;
                syntra_net_stream_unpin(sidx);
                return 1;
            }
            frag_opcode = opcode;
            frag_buf = payload;
            frag_len = (size_t)payload_len;
            frag_cap = (size_t)payload_len + 1u;
        } else if (opcode == 0x00) { // Continuation
            if (frag_opcode == 0) {
                free(payload);
                syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("WebSocket continuation frame has no initial data frame");
                return -1;
            }
            if (payload_len == 0) {
                if (++empty_cont_frames > 64) {
                    free(payload);
                    free(frag_buf);
                    syntra_ws_send_error_close(sidx, sfd, stls, 1002u, client_mode);
                    syntra_net_stream_unpin(sidx);
                    syntra_set_error("WebSocket empty continuation frame flood limit exceeded");
                    return -1;
                }
            } else {
                empty_cont_frames = 0;
            }
            if (++total_frag_frames > 4096) {
                free(payload);
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1009u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("WebSocket fragment count limit exceeded");
                return -1;
            }
            if (payload_len > SYNTRA_WS_MAX_MESSAGE_SIZE - frag_len) {
                free(payload);
                free(frag_buf);
                syntra_ws_send_error_close(sidx, sfd, stls, 1009u, client_mode);
                syntra_net_stream_unpin(sidx);
                syntra_set_error("fragmented WebSocket message exceeds 16 MiB limit");
                return -1;
            }
            size_t needed = frag_len + (size_t)payload_len + 1u;
            if (needed > frag_cap) {
                size_t new_cap = frag_cap ? (frag_cap * 2u) : 256u;
                while (new_cap < needed) new_cap *= 2u;
                uint8_t* grown = (uint8_t*)realloc(frag_buf, new_cap);
                if (!grown) {
                    free(payload);
                    free(frag_buf);
                    syntra_net_stream_unpin(sidx);
                    syntra_set_error("fragmented WebSocket message allocation failed");
                    return -1;
                }
                frag_buf = grown;
                frag_cap = new_cap;
            }
            if (payload_len > 0) {
                memcpy(frag_buf + frag_len, payload, (size_t)payload_len);
                frag_len += (size_t)payload_len;
            }
            free(payload);
            if (fin) {
                if (!expect_binary && !syntra_ws_valid_utf8(frag_buf, frag_len)) {
                    free(frag_buf);
                    syntra_ws_send_error_close(sidx, sfd, stls, 1007u, client_mode);
                    syntra_net_stream_unpin(sidx);
                    syntra_set_error("WebSocket text payload is not valid UTF-8");
                    return -1;
                }
                frag_buf[frag_len] = '\0';
                *out_data = frag_buf;
                *out_len = frag_len;
                syntra_net_stream_unpin(sidx);
                return 1;
            }
        }
    }
}

char* syntra_tcp_read_ws_frame(void* stream_ptr) {
    uint8_t* data = NULL;
    size_t len = 0;
    int rc = syntra_ws_read_message_internal(stream_ptr, 1, 0, &data, &len);
    if (rc == 1 && data) {
        return syntra_owned_string_register((char*)data);
    }
    return syntra_owned_string_register(strdup(""));
}

char* syntra_tcp_read_ws_client_frame(void* stream_ptr) {
    uint8_t* data = NULL;
    size_t len = 0;
    int rc = syntra_ws_read_message_internal(stream_ptr, 0, 0, &data, &len);
    if (rc == 1 && data) {
        return syntra_owned_string_register((char*)data);
    }
    return syntra_owned_string_register(strdup(""));
}

void* syntra_tcp_read_ws_binary_frame(void* stream_ptr) {
    uint8_t* data = NULL;
    size_t len = 0;
    int rc = syntra_ws_read_message_internal(stream_ptr, 1, 1, &data, &len);
    if (rc != 1 || !data) {
        return syntra_alloc_array(0);
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)len);
    if (arr && arr->elements) {
        for (size_t i = 0; i < len; i++) {
            arr->elements[i] = (int64_t)data[i];
        }
    }
    free(data);
    return arr ? (void*)arr : syntra_alloc_array(0);
}

void* syntra_tcp_read_ws_client_binary_frame(void* stream_ptr) {
    uint8_t* data = NULL;
    size_t len = 0;
    int rc = syntra_ws_read_message_internal(stream_ptr, 0, 1, &data, &len);
    if (rc != 1 || !data) {
        return syntra_alloc_array(0);
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)len);
    if (arr && arr->elements) {
        for (size_t i = 0; i < len; i++) {
            arr->elements[i] = (int64_t)data[i];
        }
    }
    free(data);
    return arr ? (void*)arr : syntra_alloc_array(0);
}

int64_t syntra_tcp_write_ws_frame(void* stream_ptr, const char* data) {
    if (!data) return 0;
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) return 0;
    int64_t n = syntra_ws_send_raw_frame(sidx, sfd, stls, 0x01u, 0, (const uint8_t*)data, strlen(data));
    syntra_net_stream_unpin(sidx);
    return n;
}

int64_t syntra_tcp_write_ws_client_frame(void* stream_ptr, const char* data) {
    if (!data) return 0;
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) return 0;
    int64_t n = syntra_ws_send_raw_frame(sidx, sfd, stls, 0x01u, 1, (const uint8_t*)data, strlen(data));
    syntra_net_stream_unpin(sidx);
    return n;
}

static int64_t syntra_tcp_write_ws_binary_common(void* stream_ptr, void* arr_ptr, int masked) {
    if (!arr_ptr) return 0;
    syntra_array_t* arr = (syntra_array_t*)arr_ptr;
    if (arr->length < 0 || (uint64_t)arr->length > (uint64_t)SYNTRA_WS_MAX_MESSAGE_SIZE) {
        syntra_set_error("WebSocket binary frame length out of bounds");
        return 0;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) return 0;
    size_t len = (size_t)arr->length;
    uint8_t* raw = len > 0 ? (uint8_t*)malloc(len) : NULL;
    if (len > 0 && !raw) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("WebSocket binary frame allocation failed");
        return 0;
    }
    for (size_t i = 0; i < len; i++) {
        raw[i] = (uint8_t)(arr->elements[i] & 0xFF);
    }
    int64_t n = syntra_ws_send_raw_frame(sidx, sfd, stls, 0x02u, masked, raw, len);
    free(raw);
    syntra_net_stream_unpin(sidx);
    return n;
}

int64_t syntra_tcp_write_ws_binary_frame(void* stream_ptr, void* arr_ptr) {
    return syntra_tcp_write_ws_binary_common(stream_ptr, arr_ptr, 0);
}

int64_t syntra_tcp_write_ws_client_binary_frame(void* stream_ptr, void* arr_ptr) {
    return syntra_tcp_write_ws_binary_common(stream_ptr, arr_ptr, 1);
}

int64_t syntra_tcp_write_ws_ping(void* stream_ptr, const char* data) {
    const char* payload = data ? data : "";
    size_t len = strlen(payload);
    if (len > 125u) {
        syntra_set_error("WebSocket ping payload must be <= 125 bytes");
        return 0;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) return 0;
    int64_t n = syntra_ws_send_raw_frame(sidx, sfd, stls, 0x09u, 0, (const uint8_t*)payload, len);
    syntra_net_stream_unpin(sidx);
    return n;
}

int64_t syntra_tcp_write_ws_pong(void* stream_ptr, const char* data) {
    const char* payload = data ? data : "";
    size_t len = strlen(payload);
    if (len > 125u) {
        syntra_set_error("WebSocket pong payload must be <= 125 bytes");
        return 0;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) return 0;
    int64_t n = syntra_ws_send_raw_frame(sidx, sfd, stls, 0x0Au, 0, (const uint8_t*)payload, len);
    syntra_net_stream_unpin(sidx);
    return n;
}

int64_t syntra_tcp_write_ws_close(void* stream_ptr, int64_t code, const char* reason) {
    if (code < 1000 || code > 4999 || !syntra_ws_valid_close_status((uint16_t)code)) {
        syntra_set_error("invalid WebSocket close status code");
        return 0;
    }
    const char* r = reason ? reason : "";
    size_t rlen = strlen(r);
    if (rlen > 123u) rlen = 123u;
    uint8_t body[125];
    body[0] = (uint8_t)((code >> 8) & 0xFF);
    body[1] = (uint8_t)(code & 0xFF);
    if (rlen > 0) memcpy(body + 2, r, rlen);
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) return 0;
    int64_t n = syntra_ws_send_raw_frame(sidx, sfd, stls, 0x08u, 0, body, 2u + rlen);
    syntra_net_stream_unpin(sidx);
    return n;
}

// ─── Native HTTP Reactor (Fail-Closed Until Callback Dispatch Exists) ─────────

static int syntra_sock_set_nb_local(syntra_sock_t fd, int enabled) {
#ifdef SYNTRA_ENABLE_IO
    char err_buf[128] = {0};
    return syntra_io_set_nonblocking((intptr_t)fd, enabled, err_buf, sizeof(err_buf));
#elif defined(_WIN32)
    u_long mode = enabled ? 1UL : 0UL;
    return ioctlsocket(fd, FIONBIO, &mode) == 0 ? 0 : -1;
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) return -1;
    int next = enabled ? (flags | O_NONBLOCK) : (flags & ~O_NONBLOCK);
    if (next != flags && fcntl(fd, F_SETFL, next) < 0) return -1;
    return 0;
#endif
}

static void syntra_net_stream_set_tls_interest(size_t idx, int interest) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx < g_net_streams_cap) {
        g_net_streams[idx].last_tls_interest = interest;
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
}

void syntra_tcp_listener_set_nonblocking(void* listener_ptr, int64_t enabled) {
    size_t lidx = 0;
    syntra_sock_t lfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_listener_pin(listener_ptr, &lidx, &lfd, NULL, NULL)) {
        syntra_set_error("TcpListener.setNonBlocking called on null or closed listener");
        return;
    }
    int rc = syntra_sock_set_nb_local(lfd, enabled != 0 ? 1 : 0);
    syntra_net_listener_unpin(lidx);
    if (rc != 0) {
        syntra_set_error("TcpListener.setNonBlocking failed");
    }
}

void* syntra_tcp_try_accept(void* listener_ptr) {
    size_t lidx = 0;
    syntra_sock_t lfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_listener_pin(listener_ptr, &lidx, &lfd, NULL, NULL)) {
        syntra_set_error("TcpListener.tryAccept called on null or closed listener");
        return NULL;
    }
    struct sockaddr_storage client_addr;
    socklen_t client_len = (socklen_t)sizeof(client_addr);
    syntra_sock_t client_fd = accept(lfd, (struct sockaddr*)&client_addr, &client_len);
    syntra_net_listener_unpin(lidx);
    if (!syntra_sock_valid(client_fd)) {
        if (syntra_sock_is_wouldblock() || syntra_sock_is_eintr()) {
            return NULL; /* Clean EAGAIN -> Syntra null without setting error */
        }
        syntra_set_error("TcpListener.tryAccept failed");
        return NULL;
    }
    syntra_tcp_configure_no_sigpipe(client_fd);
    int nodelay = 1;
    (void)setsockopt(client_fd, IPPROTO_TCP, TCP_NODELAY, (const char*)&nodelay, sizeof(nodelay));
    int buf_size = 131072;
    (void)setsockopt(client_fd, SOL_SOCKET, SO_RCVBUF, (const char*)&buf_size, sizeof(buf_size));
    (void)setsockopt(client_fd, SOL_SOCKET, SO_SNDBUF, (const char*)&buf_size, sizeof(buf_size));
    (void)syntra_sock_set_nb_local(client_fd, 1);
    void* stream = syntra_net_stream_alloc(client_fd, NULL);
    if (!stream) {
        syntra_sock_close(client_fd);
        syntra_set_error("TCP stream handle table limit reached");
        return NULL;
    }
    return stream;
}

void syntra_tcp_set_nonblocking(void* stream_ptr, int64_t enabled) {
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        syntra_set_error("TcpStream.setNonBlocking called on null or closed stream");
        return;
    }
    int rc = syntra_sock_set_nb_local(sfd, enabled != 0 ? 1 : 0);
    syntra_net_stream_unpin(sidx);
    if (rc != 0) {
        syntra_set_error("TcpStream.setNonBlocking failed");
    }
}

void* syntra_tcp_try_read_bytes(void* stream_ptr, int64_t max_len) {
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("TcpStream.tryReadBytes called on null or closed stream");
        return NULL;
    }
    if (max_len <= 0) max_len = 65536;
    if (max_len > INT64_C(16777216)) max_len = INT64_C(16777216);
    uint8_t stack_buf[8192];
    uint8_t* buf = stack_buf;
    if ((size_t)max_len > sizeof(stack_buf)) {
        buf = (uint8_t*)malloc((size_t)max_len);
        if (!buf) {
            syntra_net_stream_unpin(sidx);
            syntra_set_error("out of memory in TcpStream.tryReadBytes");
            return NULL;
        }
    }

#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256] = {0};
        int n = syntra_tls_try_read(
            (syntra_tls_conn_t*)stls,
            (char*)buf,
            (size_t)max_len,
            tls_err,
            sizeof(tls_err)
        );
        if (n == -3 || n == -4) {
            syntra_net_stream_set_tls_interest(sidx, n == -4 ? 2 : 1);
            syntra_net_stream_unpin(sidx);
            if (buf != stack_buf) free(buf);
            return NULL; /* WANT_READ / WANT_WRITE -> Syntra null */
        }
        syntra_net_stream_set_tls_interest(sidx, 0);
        syntra_net_stream_unpin(sidx);
        if (n < 0) {
            if (buf != stack_buf) free(buf);
            syntra_set_error(tls_err[0] ? tls_err : "non-blocking TLS read failed");
            return NULL;
        }
        syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)n);
        if (arr) {
            for (int i = 0; i < n; i++) arr->elements[i] = (int64_t)buf[i];
        }
        if (buf != stack_buf) free(buf);
        return arr;
    }
#endif

#ifdef _WIN32
    int64_t got = (int64_t)recv(sfd, (char*)buf, (int)max_len, 0);
#else
    int64_t got = (int64_t)recv(sfd, buf, (size_t)max_len, 0);
#endif
    if (got < 0) {
        if (syntra_sock_is_wouldblock() || syntra_sock_is_eintr()) {
            syntra_net_stream_set_tls_interest(sidx, 0);
            syntra_net_stream_unpin(sidx);
            if (buf != stack_buf) free(buf);
            return NULL; /* EAGAIN -> Syntra null */
        }
        syntra_net_stream_unpin(sidx);
        if (buf != stack_buf) free(buf);
        syntra_set_error("TcpStream.tryReadBytes failed");
        return NULL;
    }
    syntra_net_stream_set_tls_interest(sidx, 0);
    syntra_net_stream_unpin(sidx);
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array(got);
    if (arr) {
        for (int64_t i = 0; i < got; i++) arr->elements[i] = (int64_t)buf[i];
    }
    if (buf != stack_buf) free(buf);
    return arr;
}

static int64_t syntra_tcp_try_write_raw_slice(void* stream_ptr, const uint8_t* ptr, size_t len) {
    if (len == 0) return 0;
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("TcpStream.tryWrite called on null or closed stream");
        return -1;
    }
    if (len > (size_t)16777216u) len = (size_t)16777216u;

#ifdef SYNTRA_ENABLE_TLS
    if (stls) {
        char tls_err[256] = {0};
        int n = syntra_tls_try_write(
            (syntra_tls_conn_t*)stls,
            (const char*)ptr,
            len,
            tls_err,
            sizeof(tls_err)
        );
        if (n == -3 || n == -4) {
            syntra_net_stream_set_tls_interest(sidx, n == -4 ? 2 : 1);
            syntra_net_stream_unpin(sidx);
            return 0;
        }
        syntra_net_stream_set_tls_interest(sidx, 0);
        syntra_net_stream_unpin(sidx);
        if (n < 0) {
            syntra_set_error(tls_err[0] ? tls_err : "non-blocking TLS write failed");
            return -1;
        }
        return (int64_t)n;
    }
#endif

    int flags = 0;
#if !defined(_WIN32) && defined(MSG_NOSIGNAL)
    flags |= MSG_NOSIGNAL;
#endif
#ifdef _WIN32
    int64_t n = (int64_t)send(sfd, (const char*)ptr, (int)len, flags);
#else
    int64_t n = (int64_t)send(sfd, ptr, len, flags);
#endif
    if (n < 0) {
        if (syntra_sock_is_wouldblock() || syntra_sock_is_eintr()) {
            syntra_net_stream_set_tls_interest(sidx, 0);
            syntra_net_stream_unpin(sidx);
            return 0;
        }
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TcpStream.tryWrite failed");
        return -1;
    }
    syntra_net_stream_set_tls_interest(sidx, 0);
    syntra_net_stream_unpin(sidx);
    return n;
}

int64_t syntra_tcp_try_write_bytes(void* stream_ptr, void* array_ptr, int64_t offset, int64_t len) {
    if (!array_ptr) return 0;
    syntra_array_t* arr = (syntra_array_t*)array_ptr;
    if (offset < 0) offset = 0;
    if (offset >= arr->length) return 0;
    int64_t avail = arr->length - offset;
    int64_t take = (len <= 0 || len > avail) ? avail : len;
    if (take > INT64_C(16777216)) take = INT64_C(16777216);
    if (take == 0) return 0;
    uint8_t stack_buf[8192];
    uint8_t* raw = stack_buf;
    if ((size_t)take > sizeof(stack_buf)) {
        raw = (uint8_t*)malloc((size_t)take);
        if (!raw) {
            syntra_set_error("out of memory in TcpStream.tryWriteBytes");
            return -1;
        }
    }
    for (int64_t i = 0; i < take; i++) {
        raw[i] = (uint8_t)(arr->elements[offset + i] & 0xFF);
    }
    int64_t written = syntra_tcp_try_write_raw_slice(stream_ptr, raw, (size_t)take);
    if (raw != stack_buf) free(raw);
    return written;
}

int64_t syntra_tcp_try_write(void* stream_ptr, const char* data, int64_t offset) {
    if (!data) return 0;
    size_t total = strlen(data);
    if (offset < 0) offset = 0;
    if ((size_t)offset >= total) return 0;
    return syntra_tcp_try_write_raw_slice(
        stream_ptr,
        (const uint8_t*)(data + (size_t)offset),
        total - (size_t)offset
    );
}

int64_t syntra_tcp_start_accept_tls(void* stream_ptr, const char* cert_pem_path, const char* key_pem_path) {
#ifdef SYNTRA_ENABLE_TLS
    if (!cert_pem_path || cert_pem_path[0] == '\0' || !key_pem_path || key_pem_path[0] == '\0') {
        syntra_set_error("TcpStream.startAcceptTls requires non-empty cert and key PEM paths");
        return -1;
    }
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* existing_tls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &existing_tls)) {
        syntra_set_error("TcpStream.startAcceptTls called on null or closed stream");
        return -1;
    }
    if (existing_tls) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TcpStream is already upgraded to TLS");
        return -1;
    }
    char tls_err[512] = {0};
    syntra_tls_server_ctx_t* sctx =
        syntra_tls_get_cached_server_ctx(cert_pem_path, key_pem_path, tls_err, sizeof(tls_err));
    if (!sctx) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error(tls_err[0] ? tls_err : "failed to load TLS server context");
        return -1;
    }
    (void)syntra_sock_set_nb_local(sfd, 1);
    syntra_tls_conn_t* tls = syntra_tls_accept_nb_begin(sctx, (intptr_t)sfd, tls_err, sizeof(tls_err));
    if (!tls) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error(tls_err[0] ? tls_err : "non-blocking TLS server init failed");
        return -1;
    }
    int step = syntra_tls_handshake_step(tls, tls_err, sizeof(tls_err));
    if (step < 0) {
        syntra_tls_close(tls);
        syntra_net_stream_unpin(sidx);
        syntra_set_error(tls_err[0] ? tls_err : "non-blocking TLS server handshake failed");
        return -1;
    }
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (sidx < g_net_streams_cap && !g_net_streams[sidx].closing && g_net_streams[sidx].tls == NULL) {
        g_net_streams[sidx].tls = tls;
        g_net_streams[sidx].last_tls_interest = step;
    } else {
        syntra_tls_close(tls);
        step = -1;
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    syntra_net_stream_unpin(sidx);
    if (step < 0) {
        syntra_set_error("TcpStream closed during startAcceptTls");
    }
    return (int64_t)step;
#else
    (void)stream_ptr;
    (void)cert_pem_path;
    (void)key_pem_path;
    syntra_set_error("TLS server support is not enabled in this build");
    return -1;
#endif
}

int64_t syntra_tcp_step_tls_handshake(void* stream_ptr) {
#ifdef SYNTRA_ENABLE_TLS
    size_t sidx = 0;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    void* stls = NULL;
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, &stls)) {
        syntra_set_error("TcpStream.stepTlsHandshake called on null or closed stream");
        return -1;
    }
    if (!stls) {
        syntra_net_stream_unpin(sidx);
        syntra_set_error("TcpStream is not in a TLS handshake state");
        return -1;
    }
    char tls_err[512] = {0};
    int step = syntra_tls_handshake_step((syntra_tls_conn_t*)stls, tls_err, sizeof(tls_err));
    if (step >= 0) {
        syntra_net_stream_set_tls_interest(sidx, step);
    } else {
        syntra_net_stream_set_tls_interest(sidx, 0);
        syntra_set_error(tls_err[0] ? tls_err : "non-blocking TLS server handshake failed");
    }
    syntra_net_stream_unpin(sidx);
    return (int64_t)step;
#else
    (void)stream_ptr;
    syntra_set_error("TLS server support is not enabled in this build");
    return -1;
#endif
}

int64_t syntra_tcp_tls_pending_interest(void* stream_ptr) {
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(stream_ptr, SYNTRA_NET_TAG_STREAM, &idx, &gen)) return 0;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    int v = 0;
    if (idx < g_net_streams_cap && g_net_streams[idx].gen == gen) {
        v = g_net_streams[idx].last_tls_interest;
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return (int64_t)v;
}

#ifdef SYNTRA_ENABLE_IO
static void* syntra_net_poller_alloc(void* poller_obj) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    size_t found = SIZE_MAX;
    for (size_t i = 0; i < g_net_pollers_cap; i++) {
        if (g_net_pollers[i].gen == 0 && g_net_pollers[i].in_use == 0) {
            found = i;
            break;
        }
    }
    if (found == SIZE_MAX) {
        size_t new_cap = g_net_pollers_cap ? (g_net_pollers_cap * 2u) : 16u;
        if (new_cap > SYNTRA_NET_MAX_POLLERS) new_cap = SYNTRA_NET_MAX_POLLERS;
        if (new_cap > g_net_pollers_cap) {
            syntra_io_poller_slot_t* grown = (syntra_io_poller_slot_t*)realloc(
                g_net_pollers,
                new_cap * sizeof(syntra_io_poller_slot_t)
            );
            if (grown) {
                memset(grown + g_net_pollers_cap, 0, (new_cap - g_net_pollers_cap) * sizeof(syntra_io_poller_slot_t));
                found = g_net_pollers_cap;
                g_net_pollers = grown;
                g_net_pollers_cap = new_cap;
            }
        }
    }
    if (found == SIZE_MAX) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return NULL;
    }
    uint32_t gen = g_net_next_gen++;
    if (gen == 0) gen = g_net_next_gen++;
    g_net_pollers[found].poller = poller_obj;
    g_net_pollers[found].gen = gen;
    g_net_pollers[found].in_use = 0;
    g_net_pollers[found].closing = 0;
    void* handle = syntra_net_encode_handle(SYNTRA_NET_TAG_POLLER, found, gen);
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return handle;
}

static int syntra_net_poller_pin(const void* ptr, size_t* out_idx, void** out_poller) {
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(ptr, SYNTRA_NET_TAG_POLLER, &idx, &gen)) return 0;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx >= g_net_pollers_cap
        || g_net_pollers[idx].gen != gen
        || g_net_pollers[idx].closing
        || g_net_pollers[idx].poller == NULL) {
        pthread_mutex_unlock(&g_net_table_lock);
        syntra_gc_rt_lock_exit();
        return 0;
    }
    g_net_pollers[idx].in_use++;
    if (out_idx) *out_idx = idx;
    if (out_poller) *out_poller = g_net_pollers[idx].poller;
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    return 1;
}

static void syntra_net_poller_unpin(size_t idx) {
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx < g_net_pollers_cap && g_net_pollers[idx].in_use > 0) {
        g_net_pollers[idx].in_use--;
        if (g_net_pollers[idx].in_use == 0 && g_net_pollers[idx].closing) {
            pthread_cond_broadcast(&g_net_table_cond);
        }
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
}
#endif

void* syntra_iopoller_new(void) {
#ifdef SYNTRA_ENABLE_IO
    if (!syntra_net_ensure_init()) {
        syntra_set_error("IoPoller network subsystem initialization failed");
        return NULL;
    }
    char err_buf[256] = {0};
    syntra_io_poller_t* p = syntra_io_poller_create(err_buf, sizeof(err_buf));
    if (!p) {
        syntra_set_error(err_buf[0] ? err_buf : "IoPoller creation failed");
        return NULL;
    }
    void* handle = syntra_net_poller_alloc(p);
    if (!handle) {
        syntra_io_poller_destroy(p);
        syntra_set_error("IoPoller handle table limit reached");
        return NULL;
    }
    return handle;
#else
    syntra_set_error("IoPoller is not enabled in this runtime build");
    return NULL;
#endif
}

char* syntra_iopoller_backend(void* poller_ptr) {
    (void)poller_ptr;
#ifdef SYNTRA_ENABLE_IO
    const char* name = syntra_io_poller_backend();
    return syntra_owned_string_register(strdup(name ? name : "unsupported"));
#else
    return syntra_owned_string_register(strdup("unsupported"));
#endif
}

void syntra_iopoller_register_listener(void* poller_ptr, void* listener_ptr, int64_t token, int64_t interest) {
#ifdef SYNTRA_ENABLE_IO
    size_t pidx = 0, lidx = 0;
    void* p = NULL;
    syntra_sock_t lfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_poller_pin(poller_ptr, &pidx, &p)) {
        syntra_set_error("IoPoller.registerListener called on closed IoPoller");
        return;
    }
    if (!syntra_net_listener_pin(listener_ptr, &lidx, &lfd, NULL, NULL)) {
        syntra_net_poller_unpin(pidx);
        syntra_set_error("IoPoller.registerListener called on closed TcpListener");
        return;
    }
    char err_buf[256] = {0};
    int rc = syntra_io_poller_register((syntra_io_poller_t*)p, (intptr_t)lfd, token, (int)interest, 1, err_buf, sizeof(err_buf));
    syntra_net_listener_unpin(lidx);
    syntra_net_poller_unpin(pidx);
    if (rc != 0) {
        syntra_set_error(err_buf[0] ? err_buf : "IoPoller.registerListener failed");
    }
#else
    (void)poller_ptr; (void)listener_ptr; (void)token; (void)interest;
    syntra_set_error("IoPoller is not enabled in this runtime build");
#endif
}

void syntra_iopoller_register_stream(void* poller_ptr, void* stream_ptr, int64_t token, int64_t interest) {
#ifdef SYNTRA_ENABLE_IO
    size_t pidx = 0, sidx = 0;
    void* p = NULL;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_poller_pin(poller_ptr, &pidx, &p)) {
        syntra_set_error("IoPoller.registerStream called on closed IoPoller");
        return;
    }
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        syntra_net_poller_unpin(pidx);
        syntra_set_error("IoPoller.registerStream called on closed TcpStream");
        return;
    }
    char err_buf[256] = {0};
    int rc = syntra_io_poller_register((syntra_io_poller_t*)p, (intptr_t)sfd, token, (int)interest, 0, err_buf, sizeof(err_buf));
    syntra_net_stream_unpin(sidx);
    syntra_net_poller_unpin(pidx);
    if (rc != 0) {
        syntra_set_error(err_buf[0] ? err_buf : "IoPoller.registerStream failed");
    }
#else
    (void)poller_ptr; (void)stream_ptr; (void)token; (void)interest;
    syntra_set_error("IoPoller is not enabled in this runtime build");
#endif
}

void syntra_iopoller_modify_stream(void* poller_ptr, void* stream_ptr, int64_t token, int64_t interest) {
#ifdef SYNTRA_ENABLE_IO
    size_t pidx = 0, sidx = 0;
    void* p = NULL;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_poller_pin(poller_ptr, &pidx, &p)) {
        syntra_set_error("IoPoller.modifyStream called on closed IoPoller");
        return;
    }
    if (!syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        syntra_net_poller_unpin(pidx);
        syntra_set_error("IoPoller.modifyStream called on closed TcpStream");
        return;
    }
    char err_buf[256] = {0};
    int rc = syntra_io_poller_modify((syntra_io_poller_t*)p, (intptr_t)sfd, token, (int)interest, err_buf, sizeof(err_buf));
    syntra_net_stream_unpin(sidx);
    syntra_net_poller_unpin(pidx);
    if (rc != 0) {
        syntra_set_error(err_buf[0] ? err_buf : "IoPoller.modifyStream failed");
    }
#else
    (void)poller_ptr; (void)stream_ptr; (void)token; (void)interest;
    syntra_set_error("IoPoller is not enabled in this runtime build");
#endif
}

void syntra_iopoller_deregister_listener(void* poller_ptr, void* listener_ptr) {
#ifdef SYNTRA_ENABLE_IO
    size_t pidx = 0, lidx = 0;
    void* p = NULL;
    syntra_sock_t lfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_poller_pin(poller_ptr, &pidx, &p)) return;
    if (syntra_net_listener_pin(listener_ptr, &lidx, &lfd, NULL, NULL)) {
        char err_buf[128] = {0};
        (void)syntra_io_poller_deregister((syntra_io_poller_t*)p, (intptr_t)lfd, err_buf, sizeof(err_buf));
        syntra_net_listener_unpin(lidx);
    }
    syntra_net_poller_unpin(pidx);
#else
    (void)poller_ptr; (void)listener_ptr;
#endif
}

void syntra_iopoller_deregister_stream(void* poller_ptr, void* stream_ptr) {
#ifdef SYNTRA_ENABLE_IO
    size_t pidx = 0, sidx = 0;
    void* p = NULL;
    syntra_sock_t sfd = SYNTRA_INVALID_SOCK;
    if (!syntra_net_poller_pin(poller_ptr, &pidx, &p)) return;
    if (syntra_net_stream_pin(stream_ptr, &sidx, &sfd, NULL)) {
        char err_buf[128] = {0};
        (void)syntra_io_poller_deregister((syntra_io_poller_t*)p, (intptr_t)sfd, err_buf, sizeof(err_buf));
        syntra_net_stream_unpin(sidx);
    }
    syntra_net_poller_unpin(pidx);
#else
    (void)poller_ptr; (void)stream_ptr;
#endif
}

void* syntra_iopoller_poll(void* poller_ptr, int64_t max_events, int64_t timeout_ms) {
#ifdef SYNTRA_ENABLE_IO
    size_t pidx = 0;
    void* p = NULL;
    if (!syntra_net_poller_pin(poller_ptr, &pidx, &p)) {
        syntra_set_error("IoPoller.poll called on closed IoPoller");
        return syntra_alloc_array(0);
    }
    int cap = (max_events <= 0) ? 256 : (max_events > 4096 ? 4096 : (int)max_events);
    int tms = (timeout_ms > (int64_t)INT_MAX) ? INT_MAX : (timeout_ms < -1 ? -1 : (int)timeout_ms);
    int64_t stack_tokens[256];
    int64_t stack_flags[256];
    int64_t* tokens = stack_tokens;
    int64_t* flags = stack_flags;
    if (cap > 256) {
        tokens = (int64_t*)malloc((size_t)cap * sizeof(int64_t));
        flags = (int64_t*)malloc((size_t)cap * sizeof(int64_t));
        if (!tokens || !flags) {
            free(tokens);
            free(flags);
            syntra_net_poller_unpin(pidx);
            syntra_set_error("out of memory in IoPoller.poll");
            return syntra_alloc_array(0);
        }
    }
    char err_buf[256] = {0};
    syntra_gc_safe_region_enter();
    int n = syntra_io_poller_poll((syntra_io_poller_t*)p, tokens, flags, cap, tms, err_buf, sizeof(err_buf));
    syntra_gc_safe_region_exit();
    syntra_net_poller_unpin(pidx);
    if (n < 0) {
        if (tokens != stack_tokens) {
            free(tokens);
            free(flags);
        }
        syntra_set_error(err_buf[0] ? err_buf : "IoPoller.poll failed");
        return syntra_alloc_array(0);
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)n * 2);
    if (arr) {
        for (int i = 0; i < n; i++) {
            arr->elements[(size_t)i * 2u] = tokens[i];
            arr->elements[(size_t)i * 2u + 1u] = flags[i];
        }
    }
    if (tokens != stack_tokens) {
        free(tokens);
        free(flags);
    }
    return arr;
#else
    (void)poller_ptr; (void)max_events; (void)timeout_ms;
    syntra_set_error("IoPoller is not enabled in this runtime build");
    return syntra_alloc_array(0);
#endif
}

void syntra_iopoller_wake(void* poller_ptr) {
#ifdef SYNTRA_ENABLE_IO
    size_t pidx = 0;
    void* p = NULL;
    if (!syntra_net_poller_pin(poller_ptr, &pidx, &p)) return;
    char err_buf[128] = {0};
    (void)syntra_io_poller_wake((syntra_io_poller_t*)p, err_buf, sizeof(err_buf));
    syntra_net_poller_unpin(pidx);
#else
    (void)poller_ptr;
#endif
}

void syntra_iopoller_close(void* poller_ptr) {
#ifdef SYNTRA_ENABLE_IO
    size_t idx = 0;
    uint32_t gen = 0;
    if (!syntra_net_decode_handle(poller_ptr, SYNTRA_NET_TAG_POLLER, &idx, &gen)) return;
    void* p_to_destroy = NULL;
    syntra_gc_rt_lock_enter();
    pthread_mutex_lock(&g_net_table_lock);
    if (idx < g_net_pollers_cap && g_net_pollers[idx].gen == gen && !g_net_pollers[idx].closing) {
        g_net_pollers[idx].closing = 1;
        void* p = g_net_pollers[idx].poller;
        if (p) {
            char wake_err[64] = {0};
            (void)syntra_io_poller_wake((syntra_io_poller_t*)p, wake_err, sizeof(wake_err));
        }
        while (g_net_pollers[idx].in_use > 0) {
            pthread_cond_wait(&g_net_table_cond, &g_net_table_lock);
        }
        p_to_destroy = g_net_pollers[idx].poller;
        g_net_pollers[idx].poller = NULL;
        g_net_pollers[idx].gen = 0;
        g_net_pollers[idx].closing = 0;
    }
    pthread_mutex_unlock(&g_net_table_lock);
    syntra_gc_rt_lock_exit();
    if (p_to_destroy) {
        syntra_io_poller_destroy((syntra_io_poller_t*)p_to_destroy);
    }
#else
    (void)poller_ptr;
#endif
}

int64_t syntra_http_serve_reactor(int64_t port, int64_t workers) {
#if (!defined(__APPLE__) && !defined(__linux__)) || defined(SYNTRA_FORCE_NO_HTTP_REACTOR)
    (void)port;
    (void)workers;
    syntra_set_error("HTTP reactor is currently supported only on macOS (kqueue) and Linux (epoll)");
    return -1;
#else
    if (port < 1 || port > 65535 || workers < 1 || workers > 64) {
        syntra_set_error("HTTP reactor requires a valid port and between 1 and 64 workers");
        return -1;
    }
    syntra_set_error("TcpListener.serveReactor is disabled because it lacks user handler dispatch; use App.listenConcurrent instead");
    return -1;
#endif
}

// =========================================================================
// Safe Bounded C FFI Runtime Bridge (SYNTRA_ENABLE_FFI)
// =========================================================================
char* syntra_ffi_cstr_to_string(const char* s) {
    if (!s) return syntra_owned_string_register(strdup(""));
    char* copy = strdup(s);
    if (!copy) {
        syntra_set_error("FFI string copy allocation failed");
        return syntra_owned_string_register(strdup(""));
    }
    return syntra_owned_string_register(copy);
}

#ifdef SYNTRA_ENABLE_FFI
extern void* syntra_ffi_resolve_symbol(
    const char* library,
    const char* symbol,
    char* err_buf,
    size_t err_cap
);
extern int syntra_ffi_invoke_raw(
    void* fn_ptr,
    int argc,
    uint32_t f64_mask,
    int ret_kind,
    const int64_t* i_args,
    const double* f_args,
    int64_t* out_i64,
    double* out_f64,
    char* err_buf,
    size_t err_cap
);

static int syntra_ffi_dispatch_common(
    const char* lib,
    const char* sym,
    int64_t argc,
    int64_t f64_mask,
    int ret_kind,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7,
    int64_t* out_i64,
    double* out_f64
) {
    char err_buf[512];
    err_buf[0] = '\0';
    void* fn_ptr = syntra_ffi_resolve_symbol(lib, sym, err_buf, sizeof(err_buf));
    if (!fn_ptr) {
        syntra_set_error(err_buf[0] ? err_buf : "FFI symbol resolution failed");
        return 0;
    }
    int64_t i_args[8] = { a0, a1, a2, a3, a4, a5, a6, a7 };
    double f_args[8] = { 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0 };
    uint32_t mask = (uint32_t)f64_mask;
    for (int i = 0; i < 8; i++) {
        if ((mask & (1u << i)) != 0) {
            memcpy(&f_args[i], &i_args[i], sizeof(double));
        }
    }
    syntra_gc_safe_region_enter();
    int ok = syntra_ffi_invoke_raw(
        fn_ptr,
        (int)argc,
        mask,
        ret_kind,
        i_args,
        f_args,
        out_i64,
        out_f64,
        err_buf,
        sizeof(err_buf)
    );
    syntra_gc_safe_region_exit();
    if (!ok) {
        syntra_set_error(err_buf[0] ? err_buf : "FFI call failed");
        return 0;
    }
    return 1;
}

int64_t syntra_ffi_call_i64(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    int64_t res = 0;
    (void)syntra_ffi_dispatch_common(
        lib, sym, argc, f64_mask, 1, a0, a1, a2, a3, a4, a5, a6, a7, &res, NULL
    );
    return res;
}

double syntra_ffi_call_f64(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    double res = 0.0;
    (void)syntra_ffi_dispatch_common(
        lib, sym, argc, f64_mask, 2, a0, a1, a2, a3, a4, a5, a6, a7, NULL, &res
    );
    return res;
}

char* syntra_ffi_call_str(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    int64_t raw = 0;
    if (!syntra_ffi_dispatch_common(
            lib, sym, argc, f64_mask, 6, a0, a1, a2, a3, a4, a5, a6, a7, &raw, NULL)) {
        return syntra_owned_string_register(strdup(""));
    }
    return syntra_ffi_cstr_to_string((const char*)(uintptr_t)raw);
}

int64_t syntra_ffi_call_bool(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    int64_t raw = 0;
    if (!syntra_ffi_dispatch_common(
            lib, sym, argc, f64_mask, 5, a0, a1, a2, a3, a4, a5, a6, a7, &raw, NULL)) {
        return 0;
    }
    return raw ? 1 : 0;
}

int64_t syntra_ffi_call_i32(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    int64_t res = 0;
    (void)syntra_ffi_dispatch_common(
        lib, sym, argc, f64_mask, 3, a0, a1, a2, a3, a4, a5, a6, a7, &res, NULL
    );
    return res;
}

int64_t syntra_ffi_call_u32(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    int64_t res = 0;
    (void)syntra_ffi_dispatch_common(
        lib, sym, argc, f64_mask, 4, a0, a1, a2, a3, a4, a5, a6, a7, &res, NULL
    );
    return res;
}

double syntra_ffi_call_f32(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    double res = 0.0;
    (void)syntra_ffi_dispatch_common(
        lib, sym, argc, f64_mask, 7, a0, a1, a2, a3, a4, a5, a6, a7, NULL, &res
    );
    return res;
}

void syntra_ffi_call_void(
    const char* lib, const char* sym, int64_t argc, int64_t f64_mask,
    int64_t a0, int64_t a1, int64_t a2, int64_t a3,
    int64_t a4, int64_t a5, int64_t a6, int64_t a7
) {
    (void)syntra_ffi_dispatch_common(
        lib, sym, argc, f64_mask, 0, a0, a1, a2, a3, a4, a5, a6, a7, NULL, NULL
    );
}
#endif

// =========================================================================
// Native SQLite3 Database Driver Bridge (SYNTRA_ENABLE_DB)
// =========================================================================
#ifdef SYNTRA_ENABLE_DB
extern void syntra_db_sqlite_free_buf(void* p);
extern int64_t syntra_db_sqlite_open_raw(const char* path, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_close_raw(int64_t conn_h, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_exec_raw(int64_t conn_h, const char* sql, char* err_buf, size_t err_cap);
extern int64_t syntra_db_sqlite_changes_raw(int64_t conn_h, char* err_buf, size_t err_cap);
extern int64_t syntra_db_sqlite_last_insert_rowid_ex_raw(int64_t conn_h, int* out_ok, char* err_buf, size_t err_cap);
extern int64_t syntra_db_sqlite_prepare_raw(int64_t conn_h, const char* sql, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_int_raw(int64_t stmt_h, int64_t idx, int64_t val, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_float_raw(int64_t stmt_h, int64_t idx, double val, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_text_raw(int64_t stmt_h, int64_t idx, const char* val, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_blob_raw(int64_t stmt_h, int64_t idx, const uint8_t* data, size_t len, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_bind_null_raw(int64_t stmt_h, int64_t idx, char* err_buf, size_t err_cap);
extern int64_t syntra_db_sqlite_step_raw(int64_t stmt_h, char* err_buf, size_t err_cap);
extern int64_t syntra_db_sqlite_column_count_raw(int64_t stmt_h);
extern char* syntra_db_sqlite_column_name_dup_raw(int64_t stmt_h, int64_t col);
extern int64_t syntra_db_sqlite_column_type_raw(int64_t stmt_h, int64_t col);
extern int64_t syntra_db_sqlite_column_int_raw(int64_t stmt_h, int64_t col);
extern double syntra_db_sqlite_column_float_raw(int64_t stmt_h, int64_t col);
extern char* syntra_db_sqlite_column_text_dup_raw(int64_t stmt_h, int64_t col, size_t* out_len);
extern uint8_t* syntra_db_sqlite_column_blob_dup_raw(int64_t stmt_h, int64_t col, size_t* out_len);
extern void syntra_db_sqlite_free_buf(void* p);
extern int syntra_db_sqlite_reset_raw(int64_t stmt_h, char* err_buf, size_t err_cap);
extern int syntra_db_sqlite_finalize_raw(int64_t stmt_h, char* err_buf, size_t err_cap);

int64_t syntra_sqlite_open(const char* path) {
    char err[512];
    err[0] = '\0';
    syntra_gc_safe_region_enter();
    int64_t h = syntra_db_sqlite_open_raw(path, err, sizeof(err));
    syntra_gc_safe_region_exit();
    if (h < 0) {
        syntra_set_error(err[0] ? err : "SQLite open failed");
    }
    return h;
}

void syntra_sqlite_close(int64_t conn_h) {
    char err[512];
    err[0] = '\0';
    syntra_gc_safe_region_enter();
    int ok = syntra_db_sqlite_close_raw(conn_h, err, sizeof(err));
    syntra_gc_safe_region_exit();
    if (!ok) {
        syntra_set_error(err[0] ? err : "SQLite close failed");
    }
}

void syntra_sqlite_exec(int64_t conn_h, const char* sql) {
    char err[512];
    err[0] = '\0';
    syntra_gc_safe_region_enter();
    int ok = syntra_db_sqlite_exec_raw(conn_h, sql, err, sizeof(err));
    syntra_gc_safe_region_exit();
    if (!ok) {
        syntra_set_error(err[0] ? err : "SQLite exec failed");
    }
}

int64_t syntra_sqlite_changes(int64_t conn_h) {
    char err[512];
    err[0] = '\0';
    int64_t n = syntra_db_sqlite_changes_raw(conn_h, err, sizeof(err));
    if (n < 0) {
        syntra_set_error(err[0] ? err : "SQLite changes failed");
        return 0;
    }
    return n;
}

int64_t syntra_sqlite_last_insert_rowid(int64_t conn_h) {
    char err[512];
    err[0] = '\0';
    int ok = 0;
    int64_t id = syntra_db_sqlite_last_insert_rowid_ex_raw(conn_h, &ok, err, sizeof(err));
    if (!ok) {
        syntra_set_error(err[0] ? err : "SQLite last_insert_rowid failed");
        return 0;
    }
    return id;
}

int64_t syntra_sqlite_prepare(int64_t conn_h, const char* sql) {
    char err[512];
    err[0] = '\0';
    syntra_gc_safe_region_enter();
    int64_t sh = syntra_db_sqlite_prepare_raw(conn_h, sql, err, sizeof(err));
    syntra_gc_safe_region_exit();
    if (sh < 0) {
        syntra_set_error(err[0] ? err : "SQLite prepare failed");
    }
    return sh;
}

void syntra_sqlite_bind_int(int64_t stmt_h, int64_t idx, int64_t val) {
    char err[512];
    err[0] = '\0';
    if (!syntra_db_sqlite_bind_int_raw(stmt_h, idx, val, err, sizeof(err))) {
        syntra_set_error(err[0] ? err : "SQLite bindInt failed");
    }
}

void syntra_sqlite_bind_float(int64_t stmt_h, int64_t idx, double val) {
    char err[512];
    err[0] = '\0';
    if (!syntra_db_sqlite_bind_float_raw(stmt_h, idx, val, err, sizeof(err))) {
        syntra_set_error(err[0] ? err : "SQLite bindFloat failed");
    }
}

void syntra_sqlite_bind_text(int64_t stmt_h, int64_t idx, const char* val) {
    char err[512];
    err[0] = '\0';
    if (!syntra_db_sqlite_bind_text_raw(stmt_h, idx, val, err, sizeof(err))) {
        syntra_set_error(err[0] ? err : "SQLite bindText failed");
    }
}

void syntra_sqlite_bind_blob(int64_t stmt_h, int64_t idx, void* arr_ptr) {
    char err[512];
    err[0] = '\0';
    if (!arr_ptr) {
        syntra_set_error("SQLite bindBlob requires a non-null int[] array");
        return;
    }
    syntra_array_t* arr = (syntra_array_t*)arr_ptr;
    if (arr->length < 0 || (uint64_t)arr->length > (uint64_t)(64u * 1024u * 1024u)) {
        syntra_set_error("SQLite bindBlob array length out of bounds");
        return;
    }
    size_t len = (size_t)arr->length;
    uint8_t* raw = len > 0 ? (uint8_t*)malloc(len) : NULL;
    if (len > 0 && !raw) {
        syntra_set_error("SQLite bindBlob buffer allocation failed");
        return;
    }
    for (size_t i = 0; i < len; i++) {
        raw[i] = (uint8_t)(arr->elements[i] & 0xFF);
    }
    int ok = syntra_db_sqlite_bind_blob_raw(stmt_h, idx, raw, len, err, sizeof(err));
    free(raw);
    if (!ok) {
        syntra_set_error(err[0] ? err : "SQLite bindBlob failed");
    }
}

void syntra_sqlite_bind_null(int64_t stmt_h, int64_t idx) {
    char err[512];
    err[0] = '\0';
    if (!syntra_db_sqlite_bind_null_raw(stmt_h, idx, err, sizeof(err))) {
        syntra_set_error(err[0] ? err : "SQLite bindNull failed");
    }
}

int64_t syntra_sqlite_step(int64_t stmt_h) {
    char err[512];
    err[0] = '\0';
    syntra_gc_safe_region_enter();
    int64_t r = syntra_db_sqlite_step_raw(stmt_h, err, sizeof(err));
    syntra_gc_safe_region_exit();
    if (r < 0) {
        syntra_set_error(err[0] ? err : "SQLite step failed");
    }
    return r;
}

int64_t syntra_sqlite_column_count(int64_t stmt_h) {
    return syntra_db_sqlite_column_count_raw(stmt_h);
}

char* syntra_sqlite_column_name(int64_t stmt_h, int64_t col) {
    char* dup = syntra_db_sqlite_column_name_dup_raw(stmt_h, col);
    if (!dup) return syntra_owned_string_register(strdup(""));
    return syntra_owned_string_register(dup);
}

int64_t syntra_sqlite_column_type(int64_t stmt_h, int64_t col) {
    return syntra_db_sqlite_column_type_raw(stmt_h, col);
}

int64_t syntra_sqlite_column_int(int64_t stmt_h, int64_t col) {
    return syntra_db_sqlite_column_int_raw(stmt_h, col);
}

double syntra_sqlite_column_float(int64_t stmt_h, int64_t col) {
    return syntra_db_sqlite_column_float_raw(stmt_h, col);
}

char* syntra_sqlite_column_text(int64_t stmt_h, int64_t col) {
    size_t len = 0;
    char* dup = syntra_db_sqlite_column_text_dup_raw(stmt_h, col, &len);
    if (!dup) return syntra_owned_string_register(strdup(""));
    return syntra_owned_string_register(dup);
}

void* syntra_sqlite_column_blob(int64_t stmt_h, int64_t col) {
    size_t len = 0;
    uint8_t* raw = syntra_db_sqlite_column_blob_dup_raw(stmt_h, col, &len);
    if (!raw || len == 0) {
        if (raw) syntra_db_sqlite_free_buf(raw);
        return syntra_alloc_array(0);
    }
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)len);
    if (arr && arr->elements) {
        for (size_t i = 0; i < len; i++) {
            arr->elements[i] = (int64_t)raw[i];
        }
    }
    syntra_db_sqlite_free_buf(raw);
    return arr ? (void*)arr : syntra_alloc_array(0);
}

void syntra_sqlite_reset(int64_t stmt_h) {
    char err[512];
    err[0] = '\0';
    if (!syntra_db_sqlite_reset_raw(stmt_h, err, sizeof(err))) {
        syntra_set_error(err[0] ? err : "SQLite reset failed");
    }
}

void syntra_sqlite_finalize(int64_t stmt_h) {
    char err[512];
    err[0] = '\0';
    syntra_gc_safe_region_enter();
    int ok = syntra_db_sqlite_finalize_raw(stmt_h, err, sizeof(err));
    syntra_gc_safe_region_exit();
    if (!ok) {
        syntra_set_error(err[0] ? err : "SQLite finalize failed");
    }
}
#endif

// ============================================================================
// Native Constant-Time Cryptographic Bridge (SYNTRA_ENABLE_CRYPTO)
// ============================================================================
#ifdef SYNTRA_ENABLE_CRYPTO
extern void syntra_crypto_zeroize_buf(void* ptr, size_t len);
extern int syntra_crypto_ct_memeq(const uint8_t* a, size_t a_len, const uint8_t* b, size_t b_len);
extern int64_t syntra_crypto_ct_select_i64(int64_t cond, int64_t if_true, int64_t if_false);
extern void syntra_crypto_sha256_raw(const uint8_t* data, size_t len, uint8_t out32[32]);
extern void syntra_crypto_sha512_raw(const uint8_t* data, size_t len, uint8_t out64[64]);
extern void syntra_crypto_hmac_sha256_raw(
    const uint8_t* key, size_t key_len,
    const uint8_t* msg, size_t msg_len,
    uint8_t out32[32]);
extern int syntra_crypto_pbkdf2_hmac_sha256_raw(
    const uint8_t* password, size_t password_len,
    const uint8_t* salt, size_t salt_len,
    uint32_t iterations,
    uint8_t* out, size_t dk_len);
extern void syntra_crypto_hkdf_extract_raw(
    const uint8_t* salt, size_t salt_len,
    const uint8_t* ikm, size_t ikm_len,
    uint8_t prk32[32]);
extern int syntra_crypto_hkdf_expand_raw(
    const uint8_t* prk, size_t prk_len,
    const uint8_t* info, size_t info_len,
    uint8_t* okm, size_t okm_len);
extern int syntra_crypto_chacha20poly1305_seal_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len,
    const uint8_t* pt, size_t pt_len,
    uint8_t* ct_out, uint8_t tag16_out[16]);
extern int syntra_crypto_chacha20poly1305_open_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len,
    const uint8_t* ct, size_t ct_len,
    const uint8_t tag16[16], uint8_t* pt_out);
extern int syntra_crypto_aes256gcm_seal_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len,
    const uint8_t* pt, size_t pt_len,
    uint8_t* ct_out, uint8_t tag16_out[16]);
extern int syntra_crypto_aes256gcm_open_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len,
    const uint8_t* ct, size_t ct_len,
    const uint8_t tag16[16], uint8_t* pt_out);
extern int syntra_crypto_ed25519_public_key_raw(const uint8_t seed32[32], uint8_t pub32_out[32]);
extern int syntra_crypto_ed25519_sign_raw(
    const uint8_t seed32[32], const uint8_t* msg, size_t msg_len, uint8_t sig64_out[64]);
extern int syntra_crypto_ed25519_verify_raw(
    const uint8_t pub32[32], const uint8_t* msg, size_t msg_len, const uint8_t sig64[64]);
extern void syntra_crypto_hmac_sha512_raw(
    const uint8_t* key, size_t key_len, const uint8_t* msg, size_t msg_len, uint8_t out64[64]);
extern int syntra_crypto_rsa_sha256_verify_raw(
    const uint8_t* n_bytes, size_t n_len,
    const uint8_t* e_bytes, size_t e_len,
    const uint8_t* msg, size_t msg_len,
    const uint8_t* sig, size_t sig_len);
extern int syntra_crypto_ecdsa_p256_public_key_raw(
    const uint8_t priv32[32], uint8_t pub_x32_out[32], uint8_t pub_y32_out[32]);
extern int syntra_crypto_ecdsa_p256_sign_raw(
    const uint8_t priv32[32], const uint8_t* msg, size_t msg_len, uint8_t sig64_out[64]);
extern int syntra_crypto_ecdsa_p256_verify_raw(
    const uint8_t pub_x32[32], const uint8_t pub_y32[32],
    const uint8_t* msg, size_t msg_len, const uint8_t sig64[64]);

static int syntra_crypto_extract_bytes(
    void* arr_ptr,
    uint8_t** out_buf,
    size_t* out_len,
    size_t max_len,
    const char* err_ctx
) {
    *out_buf = NULL;
    *out_len = 0;
    if (!arr_ptr) {
        syntra_set_error(err_ctx ? err_ctx : "Crypto byte array is null");
        return 0;
    }
    syntra_array_t* arr = (syntra_array_t*)arr_ptr;
    if (arr->length < 0 || (uint64_t)arr->length > (uint64_t)max_len) {
        syntra_set_error(err_ctx ? err_ctx : "Crypto byte array length out of bounds");
        return 0;
    }
    size_t len = (size_t)arr->length;
    *out_len = len;
    if (len == 0) return 1;
    uint8_t* buf = (uint8_t*)malloc(len);
    if (!buf) {
        syntra_set_error("Crypto buffer allocation failed");
        return 0;
    }
    for (size_t i = 0; i < len; i++) {
        buf[i] = (uint8_t)(arr->elements[i] & 0xFF);
    }
    *out_buf = buf;
    return 1;
}

/* Non-throwing byte extractor for signature verification paths (returns 0 without setting thread error on invalid/oversized input, matching Rust interpreter parity). */
static int syntra_crypto_try_extract_bytes(
    void* arr_ptr,
    uint8_t** out_buf,
    size_t* out_len,
    size_t max_len
) {
    *out_buf = NULL;
    *out_len = 0;
    if (!arr_ptr) {
        return 0;
    }
    syntra_array_t* arr = (syntra_array_t*)arr_ptr;
    if (arr->length < 0 || (uint64_t)arr->length > (uint64_t)max_len) {
        return 0;
    }
    size_t len = (size_t)arr->length;
    *out_len = len;
    if (len == 0) return 1;
    uint8_t* buf = (uint8_t*)malloc(len);
    if (!buf) {
        syntra_set_error("Crypto buffer allocation failed");
        return 0;
    }
    for (size_t i = 0; i < len; i++) {
        buf[i] = (uint8_t)(arr->elements[i] & 0xFF);
    }
    *out_buf = buf;
    return 1;
}

static void* syntra_crypto_bytes_to_array(const uint8_t* data, size_t len) {
    syntra_array_t* arr = (syntra_array_t*)syntra_alloc_array((int64_t)len);
    if (!arr) return NULL;
    for (size_t i = 0; i < len; i++) {
        arr->elements[i] = (int64_t)data[i];
    }
    return arr;
}

int64_t syntra_crypto_ct_eq(void* a_ptr, void* b_ptr) {
    uint8_t* a = NULL; size_t a_len = 0;
    uint8_t* b = NULL; size_t b_len = 0;
    if (!syntra_crypto_extract_bytes(a_ptr, &a, &a_len, 16u * 1024u * 1024u, "ConstantTime.equals: null/oversized left array")) {
        return 0;
    }
    if (!syntra_crypto_extract_bytes(b_ptr, &b, &b_len, 16u * 1024u * 1024u, "ConstantTime.equals: null/oversized right array")) {
        if (a) { syntra_crypto_zeroize_buf(a, a_len); free(a); }
        return 0;
    }
    int eq = syntra_crypto_ct_memeq(a, a_len, b, b_len);
    if (a) { syntra_crypto_zeroize_buf(a, a_len); free(a); }
    if (b) { syntra_crypto_zeroize_buf(b, b_len); free(b); }
    return eq ? 1 : 0;
}

int64_t syntra_crypto_ct_eq_str(const char* a, const char* b) {
    if (!a || !b) return (!a && !b) ? 1 : 0;
    size_t a_len = strlen(a);
    size_t b_len = strlen(b);
    return syntra_crypto_ct_memeq((const uint8_t*)a, a_len, (const uint8_t*)b, b_len) ? 1 : 0;
}

int64_t syntra_crypto_ct_select(int64_t cond, int64_t if_true, int64_t if_false) {
    return syntra_crypto_ct_select_i64(cond, if_true, if_false);
}

void syntra_crypto_zeroize(void* arr_ptr) {
    if (!arr_ptr) return;
    syntra_array_t* arr = (syntra_array_t*)arr_ptr;
    if (arr->elements && arr->length > 0) {
        syntra_crypto_zeroize_buf(arr->elements, (size_t)arr->length * sizeof(int64_t));
    }
}

void* syntra_crypto_sha256_bytes(void* data_ptr) {
    uint8_t* data = NULL; size_t len = 0;
    if (!syntra_crypto_extract_bytes(data_ptr, &data, &len, 64u * 1024u * 1024u, "Sha256.digest: invalid input")) {
        return NULL;
    }
    uint8_t out[32];
    syntra_crypto_sha256_raw(data, len, out);
    if (data) { syntra_crypto_zeroize_buf(data, len); free(data); }
    void* res = syntra_crypto_bytes_to_array(out, 32u);
    syntra_crypto_zeroize_buf(out, sizeof(out));
    return res;
}

void* syntra_crypto_sha512_bytes(void* data_ptr) {
    uint8_t* data = NULL; size_t len = 0;
    if (!syntra_crypto_extract_bytes(data_ptr, &data, &len, 64u * 1024u * 1024u, "Sha512.digest: invalid input")) {
        return NULL;
    }
    uint8_t out[64];
    syntra_crypto_sha512_raw(data, len, out);
    if (data) { syntra_crypto_zeroize_buf(data, len); free(data); }
    void* res = syntra_crypto_bytes_to_array(out, 64u);
    syntra_crypto_zeroize_buf(out, sizeof(out));
    return res;
}

char* syntra_crypto_sha512_str(const char* input) {
    if (!input) input = "";
    size_t len = strlen(input);
    uint8_t out[64];
    syntra_crypto_sha512_raw((const uint8_t*)input, len, out);
    static const char hex[] = "0123456789abcdef";
    syntra_str_hdr_t* hdr = syntra_alloc_str_hdr_bytes(129u);
    if (!hdr) {
        syntra_crypto_zeroize_buf(out, sizeof(out));
        syntra_set_error("out of memory allocating SHA-512 hex string");
        return NULL;
    }
    char* s = (char*)(hdr + 1);
    for (size_t i = 0; i < 64u; i++) {
        s[i * 2u] = hex[out[i] >> 4];
        s[i * 2u + 1u] = hex[out[i] & 0x0Fu];
    }
    s[128] = '\0';
    hdr->len = 128u;
    hdr->flags = SYNTRA_STR_FLAG_ASCII;
    syntra_crypto_zeroize_buf(out, sizeof(out));
    syntra_string_registry_register(hdr);
    syntra_tl_last_str_set(hdr);
    return s;
}

void* syntra_crypto_hmac_sha256(void* key_ptr, void* msg_ptr) {
    uint8_t* key = NULL; size_t key_len = 0;
    uint8_t* msg = NULL; size_t msg_len = 0;
    if (!syntra_crypto_extract_bytes(key_ptr, &key, &key_len, 16u * 1024u * 1024u, "HmacSha256: invalid key")) {
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(msg_ptr, &msg, &msg_len, 64u * 1024u * 1024u, "HmacSha256: invalid message")) {
        if (key) { syntra_crypto_zeroize_buf(key, key_len); free(key); }
        return NULL;
    }
    uint8_t out[32];
    syntra_crypto_hmac_sha256_raw(key, key_len, msg, msg_len, out);
    if (key) { syntra_crypto_zeroize_buf(key, key_len); free(key); }
    if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
    void* res = syntra_crypto_bytes_to_array(out, 32u);
    syntra_crypto_zeroize_buf(out, sizeof(out));
    return res;
}

void* syntra_crypto_pbkdf2_sha256(void* pw_ptr, void* salt_ptr, int64_t iterations, int64_t dk_len) {
    if (iterations < 1 || iterations > 10000000) {
        syntra_set_error("PBKDF2 iterations must be in 1..=10000000");
        return NULL;
    }
    if (dk_len < 1 || dk_len > 1048576) {
        syntra_set_error("PBKDF2 dkLen must be in 1..=1048576");
        return NULL;
    }
    uint8_t* pw = NULL; size_t pw_len = 0;
    uint8_t* salt = NULL; size_t salt_len = 0;
    if (!syntra_crypto_extract_bytes(pw_ptr, &pw, &pw_len, 1048576u, "PBKDF2: invalid password")) {
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(salt_ptr, &salt, &salt_len, 1048576u, "PBKDF2: invalid salt")) {
        if (pw) { syntra_crypto_zeroize_buf(pw, pw_len); free(pw); }
        return NULL;
    }
    uint8_t* out = (uint8_t*)malloc((size_t)dk_len);
    if (!out) {
        if (pw) { syntra_crypto_zeroize_buf(pw, pw_len); free(pw); }
        if (salt) { syntra_crypto_zeroize_buf(salt, salt_len); free(salt); }
        syntra_set_error("PBKDF2 output allocation failed");
        return NULL;
    }
    syntra_gc_safe_region_enter();
    int rc = syntra_crypto_pbkdf2_hmac_sha256_raw(
        pw, pw_len, salt, salt_len, (uint32_t)iterations, out, (size_t)dk_len);
    syntra_gc_safe_region_exit();
    if (pw) { syntra_crypto_zeroize_buf(pw, pw_len); free(pw); }
    if (salt) { syntra_crypto_zeroize_buf(salt, salt_len); free(salt); }
    if (rc != 0) {
        syntra_crypto_zeroize_buf(out, (size_t)dk_len);
        free(out);
        syntra_set_error("PBKDF2-HMAC-SHA256 derivation failed");
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(out, (size_t)dk_len);
    syntra_crypto_zeroize_buf(out, (size_t)dk_len);
    free(out);
    return res;
}

void* syntra_crypto_hkdf_extract(void* salt_ptr, void* ikm_ptr) {
    uint8_t* salt = NULL; size_t salt_len = 0;
    uint8_t* ikm = NULL; size_t ikm_len = 0;
    if (!syntra_crypto_extract_bytes(salt_ptr, &salt, &salt_len, 1048576u, "HKDF extract: invalid salt")) {
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(ikm_ptr, &ikm, &ikm_len, 1048576u, "HKDF extract: invalid ikm")) {
        if (salt) { syntra_crypto_zeroize_buf(salt, salt_len); free(salt); }
        return NULL;
    }
    uint8_t prk[32];
    syntra_crypto_hkdf_extract_raw(salt, salt_len, ikm, ikm_len, prk);
    if (salt) { syntra_crypto_zeroize_buf(salt, salt_len); free(salt); }
    if (ikm) { syntra_crypto_zeroize_buf(ikm, ikm_len); free(ikm); }
    void* res = syntra_crypto_bytes_to_array(prk, 32u);
    syntra_crypto_zeroize_buf(prk, sizeof(prk));
    return res;
}

void* syntra_crypto_hkdf_expand(void* prk_ptr, void* info_ptr, int64_t okm_len) {
    if (okm_len < 1 || okm_len > 255 * 32) {
        syntra_set_error("HKDF output length must be in 1..=8160");
        return NULL;
    }
    uint8_t* prk = NULL; size_t prk_len = 0;
    uint8_t* info = NULL; size_t info_len = 0;
    if (!syntra_crypto_extract_bytes(prk_ptr, &prk, &prk_len, 1048576u, "HKDF expand: invalid prk")) {
        return NULL;
    }
    if (prk_len < 32u) {
        if (prk) { syntra_crypto_zeroize_buf(prk, prk_len); free(prk); }
        syntra_set_error("HKDF PRK must be at least 32 bytes");
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(info_ptr, &info, &info_len, 1048576u, "HKDF expand: invalid info")) {
        syntra_crypto_zeroize_buf(prk, prk_len); free(prk);
        return NULL;
    }
    uint8_t* out = (uint8_t*)malloc((size_t)okm_len);
    if (!out) {
        syntra_crypto_zeroize_buf(prk, prk_len); free(prk);
        if (info) { syntra_crypto_zeroize_buf(info, info_len); free(info); }
        syntra_set_error("HKDF output allocation failed");
        return NULL;
    }
    int rc = syntra_crypto_hkdf_expand_raw(prk, prk_len, info, info_len, out, (size_t)okm_len);
    syntra_crypto_zeroize_buf(prk, prk_len); free(prk);
    if (info) { syntra_crypto_zeroize_buf(info, info_len); free(info); }
    if (rc != 0) {
        syntra_crypto_zeroize_buf(out, (size_t)okm_len); free(out);
        syntra_set_error("HKDF-SHA256 expand failed");
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(out, (size_t)okm_len);
    syntra_crypto_zeroize_buf(out, (size_t)okm_len); free(out);
    return res;
}

static void* syntra_crypto_aead_seal_common(
    int is_aes, void* key_ptr, void* nonce_ptr, void* aad_ptr, void* pt_ptr
) {
    uint8_t *key = NULL, *nonce = NULL, *aad = NULL, *pt = NULL;
    size_t key_len = 0, nonce_len = 0, aad_len = 0, pt_len = 0;
    const char* name = is_aes ? "AES-256-GCM" : "ChaCha20-Poly1305";
    if (!syntra_crypto_extract_bytes(key_ptr, &key, &key_len, 64u, "AEAD invalid key") || key_len != 32u) {
        if (key) { syntra_crypto_zeroize_buf(key, key_len); free(key); }
        syntra_set_error(is_aes ? "AES-256-GCM key must be 32 bytes" : "ChaCha20-Poly1305 key must be 32 bytes");
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(nonce_ptr, &nonce, &nonce_len, 64u, "AEAD invalid nonce") || nonce_len != 12u) {
        syntra_crypto_zeroize_buf(key, key_len); free(key);
        if (nonce) { syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce); }
        syntra_set_error(is_aes ? "AES-256-GCM nonce must be 12 bytes" : "ChaCha20-Poly1305 nonce must be 12 bytes");
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(aad_ptr, &aad, &aad_len, 16u * 1024u * 1024u, "AEAD invalid aad") ||
        !syntra_crypto_extract_bytes(pt_ptr, &pt, &pt_len, 64u * 1024u * 1024u, "AEAD invalid plaintext")) {
        syntra_crypto_zeroize_buf(key, key_len); free(key);
        syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce);
        if (aad) { syntra_crypto_zeroize_buf(aad, aad_len); free(aad); }
        if (pt) { syntra_crypto_zeroize_buf(pt, pt_len); free(pt); }
        return NULL;
    }
    uint8_t* out = (uint8_t*)malloc(pt_len + 16u);
    if (!out) {
        syntra_crypto_zeroize_buf(key, key_len); free(key);
        syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce);
        if (aad) { syntra_crypto_zeroize_buf(aad, aad_len); free(aad); }
        if (pt) { syntra_crypto_zeroize_buf(pt, pt_len); free(pt); }
        syntra_set_error("AEAD output allocation failed");
        return NULL;
    }
    int rc = is_aes
        ? syntra_crypto_aes256gcm_seal_raw(key, nonce, aad, aad_len, pt, pt_len, out, out + pt_len)
        : syntra_crypto_chacha20poly1305_seal_raw(key, nonce, aad, aad_len, pt, pt_len, out, out + pt_len);
    syntra_crypto_zeroize_buf(key, key_len); free(key);
    syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce);
    if (aad) { syntra_crypto_zeroize_buf(aad, aad_len); free(aad); }
    if (pt) { syntra_crypto_zeroize_buf(pt, pt_len); free(pt); }
    if (rc != 0) {
        syntra_crypto_zeroize_buf(out, pt_len + 16u); free(out);
        syntra_set_error(name);
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(out, pt_len + 16u);
    syntra_crypto_zeroize_buf(out, pt_len + 16u); free(out);
    return res;
}

static void* syntra_crypto_aead_open_common(
    int is_aes, void* key_ptr, void* nonce_ptr, void* aad_ptr, void* ct_tag_ptr
) {
    uint8_t *key = NULL, *nonce = NULL, *aad = NULL, *ct_tag = NULL;
    size_t key_len = 0, nonce_len = 0, aad_len = 0, ct_tag_len = 0;
    if (!syntra_crypto_extract_bytes(key_ptr, &key, &key_len, 64u, "AEAD invalid key") || key_len != 32u) {
        if (key) { syntra_crypto_zeroize_buf(key, key_len); free(key); }
        syntra_set_error(is_aes ? "AES-256-GCM key must be 32 bytes" : "ChaCha20-Poly1305 key must be 32 bytes");
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(nonce_ptr, &nonce, &nonce_len, 64u, "AEAD invalid nonce") || nonce_len != 12u) {
        syntra_crypto_zeroize_buf(key, key_len); free(key);
        if (nonce) { syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce); }
        syntra_set_error(is_aes ? "AES-256-GCM nonce must be 12 bytes" : "ChaCha20-Poly1305 nonce must be 12 bytes");
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(aad_ptr, &aad, &aad_len, 16u * 1024u * 1024u, "AEAD invalid aad") ||
        !syntra_crypto_extract_bytes(ct_tag_ptr, &ct_tag, &ct_tag_len, 64u * 1024u * 1024u + 16u, "AEAD invalid ciphertext")) {
        syntra_crypto_zeroize_buf(key, key_len); free(key);
        syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce);
        if (aad) { syntra_crypto_zeroize_buf(aad, aad_len); free(aad); }
        if (ct_tag) { syntra_crypto_zeroize_buf(ct_tag, ct_tag_len); free(ct_tag); }
        return NULL;
    }
    if (ct_tag_len < 16u) {
        syntra_crypto_zeroize_buf(key, key_len); free(key);
        syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce);
        if (aad) { syntra_crypto_zeroize_buf(aad, aad_len); free(aad); }
        if (ct_tag) { syntra_crypto_zeroize_buf(ct_tag, ct_tag_len); free(ct_tag); }
        syntra_set_error("AEAD ciphertext too short (missing 16-byte tag)");
        return NULL;
    }
    size_t ct_len = ct_tag_len - 16u;
    uint8_t* pt = ct_len > 0 ? (uint8_t*)malloc(ct_len) : NULL;
    if (ct_len > 0 && !pt) {
        syntra_crypto_zeroize_buf(key, key_len); free(key);
        syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce);
        if (aad) { syntra_crypto_zeroize_buf(aad, aad_len); free(aad); }
        syntra_crypto_zeroize_buf(ct_tag, ct_tag_len); free(ct_tag);
        syntra_set_error("AEAD plaintext allocation failed");
        return NULL;
    }
    int rc = is_aes
        ? syntra_crypto_aes256gcm_open_raw(key, nonce, aad, aad_len, ct_tag, ct_len, ct_tag + ct_len, pt)
        : syntra_crypto_chacha20poly1305_open_raw(key, nonce, aad, aad_len, ct_tag, ct_len, ct_tag + ct_len, pt);
    syntra_crypto_zeroize_buf(key, key_len); free(key);
    syntra_crypto_zeroize_buf(nonce, nonce_len); free(nonce);
    if (aad) { syntra_crypto_zeroize_buf(aad, aad_len); free(aad); }
    syntra_crypto_zeroize_buf(ct_tag, ct_tag_len); free(ct_tag);
    if (rc != 0) {
        if (pt) { syntra_crypto_zeroize_buf(pt, ct_len); free(pt); }
        syntra_set_error(is_aes
            ? "AES-256-GCM authentication tag verification failed"
            : "ChaCha20-Poly1305 authentication tag verification failed");
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(pt, ct_len);
    if (pt) { syntra_crypto_zeroize_buf(pt, ct_len); free(pt); }
    return res;
}

void* syntra_crypto_chacha20poly1305_seal(void* key_ptr, void* nonce_ptr, void* aad_ptr, void* pt_ptr) {
    return syntra_crypto_aead_seal_common(0, key_ptr, nonce_ptr, aad_ptr, pt_ptr);
}

void* syntra_crypto_chacha20poly1305_open(void* key_ptr, void* nonce_ptr, void* aad_ptr, void* ct_tag_ptr) {
    return syntra_crypto_aead_open_common(0, key_ptr, nonce_ptr, aad_ptr, ct_tag_ptr);
}

void* syntra_crypto_aes256gcm_seal(void* key_ptr, void* nonce_ptr, void* aad_ptr, void* pt_ptr) {
    return syntra_crypto_aead_seal_common(1, key_ptr, nonce_ptr, aad_ptr, pt_ptr);
}

void* syntra_crypto_aes256gcm_open(void* key_ptr, void* nonce_ptr, void* aad_ptr, void* ct_tag_ptr) {
    return syntra_crypto_aead_open_common(1, key_ptr, nonce_ptr, aad_ptr, ct_tag_ptr);
}

void* syntra_crypto_ed25519_public_key(void* seed_ptr) {
    uint8_t* seed = NULL; size_t seed_len = 0;
    if (!syntra_crypto_extract_bytes(seed_ptr, &seed, &seed_len, 64u, "Ed25519 invalid seed") || seed_len != 32u) {
        if (seed) { syntra_crypto_zeroize_buf(seed, seed_len); free(seed); }
        syntra_set_error("Ed25519 seed must be 32 bytes");
        return NULL;
    }
    uint8_t pub[32];
    int rc = syntra_crypto_ed25519_public_key_raw(seed, pub);
    syntra_crypto_zeroize_buf(seed, seed_len); free(seed);
    if (rc != 0) {
        syntra_set_error("Ed25519 public key derivation failed");
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(pub, 32u);
    syntra_crypto_zeroize_buf(pub, sizeof(pub));
    return res;
}

void* syntra_crypto_ed25519_sign(void* seed_ptr, void* msg_ptr) {
    uint8_t* seed = NULL; size_t seed_len = 0;
    uint8_t* msg = NULL; size_t msg_len = 0;
    if (!syntra_crypto_extract_bytes(seed_ptr, &seed, &seed_len, 64u, "Ed25519 invalid seed") || seed_len != 32u) {
        if (seed) { syntra_crypto_zeroize_buf(seed, seed_len); free(seed); }
        syntra_set_error("Ed25519 seed must be 32 bytes");
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(msg_ptr, &msg, &msg_len, 64u * 1024u * 1024u, "Ed25519 invalid message")) {
        syntra_crypto_zeroize_buf(seed, seed_len); free(seed);
        return NULL;
    }
    uint8_t sig[64];
    int rc = syntra_crypto_ed25519_sign_raw(seed, msg, msg_len, sig);
    syntra_crypto_zeroize_buf(seed, seed_len); free(seed);
    if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
    if (rc != 0) {
        syntra_set_error("Ed25519 signing failed");
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(sig, 64u);
    syntra_crypto_zeroize_buf(sig, sizeof(sig));
    return res;
}

int64_t syntra_crypto_ed25519_verify(void* pub_ptr, void* msg_ptr, void* sig_ptr) {
    uint8_t* pub = NULL; size_t pub_len = 0;
    uint8_t* msg = NULL; size_t msg_len = 0;
    uint8_t* sig = NULL; size_t sig_len = 0;
    if (!syntra_crypto_extract_bytes(pub_ptr, &pub, &pub_len, 64u, "Ed25519 invalid public key") || pub_len != 32u) {
        if (pub) { syntra_crypto_zeroize_buf(pub, pub_len); free(pub); }
        syntra_set_error("Ed25519 public key must be 32 bytes");
        return 0;
    }
    if (!syntra_crypto_extract_bytes(msg_ptr, &msg, &msg_len, 64u * 1024u * 1024u, "Ed25519 invalid message")) {
        syntra_crypto_zeroize_buf(pub, pub_len); free(pub);
        return 0;
    }
    if (!syntra_crypto_extract_bytes(sig_ptr, &sig, &sig_len, 128u, "Ed25519 invalid signature") || sig_len != 64u) {
        syntra_crypto_zeroize_buf(pub, pub_len); free(pub);
        if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
        if (sig) { syntra_crypto_zeroize_buf(sig, sig_len); free(sig); }
        syntra_set_error("Ed25519 signature must be 64 bytes");
        return 0;
    }
    int ok = syntra_crypto_ed25519_verify_raw(pub, msg, msg_len, sig);
    syntra_crypto_zeroize_buf(pub, pub_len); free(pub);
    if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
    syntra_crypto_zeroize_buf(sig, sig_len); free(sig);
    return ok ? 1 : 0;
}

void* syntra_crypto_hmac_sha512(void* key_ptr, void* msg_ptr) {
    uint8_t* key = NULL; size_t key_len = 0;
    uint8_t* msg = NULL; size_t msg_len = 0;
    if (!syntra_crypto_extract_bytes(key_ptr, &key, &key_len, 1024u * 1024u, "HMAC-SHA512 invalid key")) {
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(msg_ptr, &msg, &msg_len, 64u * 1024u * 1024u, "HMAC-SHA512 invalid message")) {
        if (key) { syntra_crypto_zeroize_buf(key, key_len); free(key); }
        return NULL;
    }
    uint8_t out[64];
    syntra_crypto_hmac_sha512_raw(key, key_len, msg, msg_len, out);
    if (key) { syntra_crypto_zeroize_buf(key, key_len); free(key); }
    if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
    void* res = syntra_crypto_bytes_to_array(out, 64u);
    syntra_crypto_zeroize_buf(out, sizeof(out));
    return res;
}

int64_t syntra_crypto_rsa_sha256_verify(void* n_ptr, void* e_ptr, void* msg_ptr, void* sig_ptr) {
    uint8_t* n_buf = NULL; size_t n_len = 0;
    uint8_t* e_buf = NULL; size_t e_len = 0;
    uint8_t* msg = NULL; size_t msg_len = 0;
    uint8_t* sig = NULL; size_t sig_len = 0;
    if (!syntra_crypto_try_extract_bytes(n_ptr, &n_buf, &n_len, 1024u)) {
        return 0;
    }
    if (!syntra_crypto_try_extract_bytes(e_ptr, &e_buf, &e_len, 1024u)) {
        if (n_buf) { syntra_crypto_zeroize_buf(n_buf, n_len); free(n_buf); }
        return 0;
    }
    if (!syntra_crypto_try_extract_bytes(msg_ptr, &msg, &msg_len, 64u * 1024u * 1024u)) {
        if (n_buf) { syntra_crypto_zeroize_buf(n_buf, n_len); free(n_buf); }
        if (e_buf) { syntra_crypto_zeroize_buf(e_buf, e_len); free(e_buf); }
        return 0;
    }
    if (!syntra_crypto_try_extract_bytes(sig_ptr, &sig, &sig_len, 512u)) {
        if (n_buf) { syntra_crypto_zeroize_buf(n_buf, n_len); free(n_buf); }
        if (e_buf) { syntra_crypto_zeroize_buf(e_buf, e_len); free(e_buf); }
        if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
        return 0;
    }
    int ok = syntra_crypto_rsa_sha256_verify_raw(n_buf, n_len, e_buf, e_len, msg, msg_len, sig, sig_len);
    if (n_buf) { syntra_crypto_zeroize_buf(n_buf, n_len); free(n_buf); }
    if (e_buf) { syntra_crypto_zeroize_buf(e_buf, e_len); free(e_buf); }
    if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
    if (sig) { syntra_crypto_zeroize_buf(sig, sig_len); free(sig); }
    return ok ? 1 : 0;
}

void* syntra_crypto_ecdsa_p256_public_key(void* priv_ptr) {
    uint8_t* priv = NULL; size_t priv_len = 0;
    if (!syntra_crypto_extract_bytes(priv_ptr, &priv, &priv_len, 64u, "ECDSA P-256 invalid private key") || priv_len != 32u) {
        if (priv) { syntra_crypto_zeroize_buf(priv, priv_len); free(priv); }
        syntra_set_error("ECDSA P-256 private key must be 32 bytes");
        return NULL;
    }
    uint8_t pub64[64];
    int rc = syntra_crypto_ecdsa_p256_public_key_raw(priv, pub64, pub64 + 32u);
    syntra_crypto_zeroize_buf(priv, priv_len); free(priv);
    if (rc != 0) {
        syntra_crypto_zeroize_buf(pub64, sizeof(pub64));
        syntra_set_error("ECDSA P-256 private key out of range [1, n-1]");
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(pub64, 64u);
    syntra_crypto_zeroize_buf(pub64, sizeof(pub64));
    return res;
}

void* syntra_crypto_ecdsa_p256_sign(void* priv_ptr, void* msg_ptr) {
    uint8_t* priv = NULL; size_t priv_len = 0;
    uint8_t* msg = NULL; size_t msg_len = 0;
    if (!syntra_crypto_extract_bytes(priv_ptr, &priv, &priv_len, 64u, "ECDSA P-256 invalid private key") || priv_len != 32u) {
        if (priv) { syntra_crypto_zeroize_buf(priv, priv_len); free(priv); }
        syntra_set_error("ECDSA P-256 private key must be 32 bytes");
        return NULL;
    }
    if (!syntra_crypto_extract_bytes(msg_ptr, &msg, &msg_len, 64u * 1024u * 1024u, "ECDSA P-256 invalid message")) {
        syntra_crypto_zeroize_buf(priv, priv_len); free(priv);
        return NULL;
    }
    uint8_t sig[64];
    int rc = syntra_crypto_ecdsa_p256_sign_raw(priv, msg, msg_len, sig);
    syntra_crypto_zeroize_buf(priv, priv_len); free(priv);
    if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
    if (rc != 0) {
        syntra_crypto_zeroize_buf(sig, sizeof(sig));
        syntra_set_error("ECDSA P-256 signing failed");
        return NULL;
    }
    void* res = syntra_crypto_bytes_to_array(sig, 64u);
    syntra_crypto_zeroize_buf(sig, sizeof(sig));
    return res;
}

int64_t syntra_crypto_ecdsa_p256_verify(void* pub_x_ptr, void* pub_y_ptr, void* msg_ptr, void* sig_ptr) {
    uint8_t* px = NULL; size_t px_len = 0;
    uint8_t* py = NULL; size_t py_len = 0;
    uint8_t* msg = NULL; size_t msg_len = 0;
    uint8_t* sig = NULL; size_t sig_len = 0;
    if (!syntra_crypto_try_extract_bytes(pub_x_ptr, &px, &px_len, 32u) || px_len != 32u) {
        if (px) { syntra_crypto_zeroize_buf(px, px_len); free(px); }
        return 0;
    }
    if (!syntra_crypto_try_extract_bytes(pub_y_ptr, &py, &py_len, 32u) || py_len != 32u) {
        syntra_crypto_zeroize_buf(px, px_len); free(px);
        if (py) { syntra_crypto_zeroize_buf(py, py_len); free(py); }
        return 0;
    }
    if (!syntra_crypto_try_extract_bytes(msg_ptr, &msg, &msg_len, 64u * 1024u * 1024u)) {
        syntra_crypto_zeroize_buf(px, px_len); free(px);
        syntra_crypto_zeroize_buf(py, py_len); free(py);
        return 0;
    }
    if (!syntra_crypto_try_extract_bytes(sig_ptr, &sig, &sig_len, 64u) || sig_len != 64u) {
        syntra_crypto_zeroize_buf(px, px_len); free(px);
        syntra_crypto_zeroize_buf(py, py_len); free(py);
        if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
        if (sig) { syntra_crypto_zeroize_buf(sig, sig_len); free(sig); }
        return 0;
    }
    int ok = syntra_crypto_ecdsa_p256_verify_raw(px, py, msg, msg_len, sig);
    syntra_crypto_zeroize_buf(px, px_len); free(px);
    syntra_crypto_zeroize_buf(py, py_len); free(py);
    if (msg) { syntra_crypto_zeroize_buf(msg, msg_len); free(msg); }
    syntra_crypto_zeroize_buf(sig, sig_len); free(sig);
    return ok ? 1 : 0;
}
#endif






