#if defined(_WIN32)
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#if defined(__APPLE__)
#define _DARWIN_C_SOURCE 1
#else
#define _GNU_SOURCE 1
#endif
#include <dlfcn.h>
#include <pthread.h>
#endif

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SYNTRA_FFI_CACHE_CAP 512

typedef struct {
    char* library;
    char* symbol;
    void* fn_ptr;
} syntra_ffi_cache_entry_t;

static syntra_ffi_cache_entry_t g_ffi_cache[SYNTRA_FFI_CACHE_CAP];
static size_t g_ffi_cache_len = 0;

#if defined(_WIN32)
static SRWLOCK g_ffi_lock = SRWLOCK_INIT;
static void syntra_ffi_lock(void) { AcquireSRWLockExclusive(&g_ffi_lock); }
static void syntra_ffi_unlock(void) { ReleaseSRWLockExclusive(&g_ffi_lock); }
#else
static pthread_mutex_t g_ffi_lock = PTHREAD_MUTEX_INITIALIZER;
static void syntra_ffi_lock(void) { pthread_mutex_lock(&g_ffi_lock); }
static void syntra_ffi_unlock(void) { pthread_mutex_unlock(&g_ffi_lock); }
#endif

static void syntra_ffi_set_err(char* err_buf, size_t err_cap, const char* msg) {
    if (!err_buf || err_cap == 0) return;
    snprintf(err_buf, err_cap, "%s", msg ? msg : "FFI error");
}

static int syntra_ffi_valid_symbol(const char* sym) {
    if (!sym || sym[0] == '\0') return 0;
    size_t len = strlen(sym);
    if (len > 256) return 0;
    for (size_t i = 0; i < len; i++) {
        unsigned char c = (unsigned char)sym[i];
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
            || (c >= '0' && c <= '9') || c == '_';
        if (!ok) return 0;
    }
    return 1;
}

static int syntra_ffi_valid_library(const char* lib) {
    if (!lib || lib[0] == '\0') return 1;
    size_t len = strlen(lib);
    if (len > 256) return 0;
    if (strstr(lib, "..") != NULL) return 0;
    for (size_t i = 0; i < len; i++) {
        unsigned char c = (unsigned char)lib[i];
        if (c < 0x20 || c > 0x7E || c == '/' || c == '\\') return 0;
    }
    return 1;
}

typedef struct {
    char* path;
    void* handle;
} syntra_ffi_lib_entry_t;

#define SYNTRA_FFI_LIB_CACHE_CAP 64
static syntra_ffi_lib_entry_t g_ffi_lib_cache[SYNTRA_FFI_LIB_CACHE_CAP];
static size_t g_ffi_lib_cache_len = 0;

static void syntra_ffi_close_lib_handle(void* handle) {
    if (!handle) return;
#if defined(_WIN32)
    FreeLibrary((HMODULE)handle);
#else
    dlclose(handle);
#endif
}

static void* syntra_ffi_open_lib_cached(const char* name, int* out_from_cache) {
    if (out_from_cache) *out_from_cache = 0;
    if (!name || name[0] == '\0') return NULL;
    syntra_ffi_lock();
    for (size_t i = 0; i < g_ffi_lib_cache_len; i++) {
        if (strcmp(g_ffi_lib_cache[i].path, name) == 0) {
            void* h = g_ffi_lib_cache[i].handle;
            syntra_ffi_unlock();
            if (out_from_cache) *out_from_cache = 1;
            return h;
        }
    }
    syntra_ffi_unlock();
#if defined(_WIN32)
    return (void*)LoadLibraryExA(name, NULL, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
#else
    return dlopen(name, RTLD_LAZY | RTLD_LOCAL);
#endif
}

static void syntra_ffi_cache_lib_handle(const char* name, void* handle) {
    if (!name || !handle) return;
    syntra_ffi_lock();
    for (size_t i = 0; i < g_ffi_lib_cache_len; i++) {
        if (strcmp(g_ffi_lib_cache[i].path, name) == 0) {
            syntra_ffi_unlock();
            syntra_ffi_close_lib_handle(handle);
            return;
        }
    }
    if (g_ffi_lib_cache_len < SYNTRA_FFI_LIB_CACHE_CAP) {
        char* p = (char*)malloc(strlen(name) + 1u);
        if (p) {
            memcpy(p, name, strlen(name) + 1u);
            g_ffi_lib_cache[g_ffi_lib_cache_len].path = p;
            g_ffi_lib_cache[g_ffi_lib_cache_len].handle = handle;
            g_ffi_lib_cache_len++;
            syntra_ffi_unlock();
            return;
        }
    }
    syntra_ffi_unlock();
}

static void* syntra_ffi_lookup_in_handle(void* handle, const char* symbol) {
#if defined(_WIN32)
    if (!handle) return NULL;
    return (void*)GetProcAddress((HMODULE)handle, symbol);
#else
    return dlsym(handle, symbol);
#endif
}

void* syntra_ffi_resolve_symbol(
    const char* library,
    const char* symbol,
    char* err_buf,
    size_t err_cap
) {
    if (!syntra_ffi_valid_symbol(symbol)) {
        syntra_ffi_set_err(err_buf, err_cap, "Invalid FFI C symbol name");
        return NULL;
    }
    if (!syntra_ffi_valid_library(library)) {
        syntra_ffi_set_err(err_buf, err_cap, "Invalid FFI library name");
        return NULL;
    }
    const char* norm_lib = (library && library[0] != '\0') ? library : "";

    syntra_ffi_lock();
    for (size_t i = 0; i < g_ffi_cache_len; i++) {
        if (strcmp(g_ffi_cache[i].library, norm_lib) == 0
            && strcmp(g_ffi_cache[i].symbol, symbol) == 0) {
            void* cached = g_ffi_cache[i].fn_ptr;
            syntra_ffi_unlock();
            return cached;
        }
    }
    syntra_ffi_unlock();

    void* fn_ptr = NULL;
    if (norm_lib[0] == '\0') {
#if defined(_WIN32)
        const char* defaults[] = { NULL, "ucrtbase.dll", "msvcrt.dll", "kernel32.dll" };
        for (size_t i = 0; i < sizeof(defaults) / sizeof(defaults[0]) && !fn_ptr; i++) {
            HMODULE mod = defaults[i]
                ? LoadLibraryExA(defaults[i], NULL, LOAD_LIBRARY_SEARCH_SYSTEM32)
                : GetModuleHandleA(NULL);
            if (mod) fn_ptr = (void*)GetProcAddress(mod, symbol);
        }
#else
        fn_ptr = dlsym(RTLD_DEFAULT, symbol);
#endif
    } else {
        const char* candidates[8];
        char buf0[300];
        char buf1[300];
#if !defined(__APPLE__) && !defined(_WIN32)
        char buf2[300];
#endif
        size_t n = 0;
        if (strcmp(norm_lib, "libm") == 0 || strcmp(norm_lib, "m") == 0) {
#if defined(__APPLE__)
            candidates[n++] = "libSystem.B.dylib";
            candidates[n++] = "libm.dylib";
#elif defined(_WIN32)
            candidates[n++] = "ucrtbase.dll";
            candidates[n++] = "msvcrt.dll";
#else
            candidates[n++] = "libm.so.6";
            candidates[n++] = "libm.so";
#endif
        } else if (strcmp(norm_lib, "libc") == 0 || strcmp(norm_lib, "c") == 0) {
#if defined(__APPLE__)
            candidates[n++] = "libSystem.B.dylib";
#elif defined(_WIN32)
            candidates[n++] = "ucrtbase.dll";
            candidates[n++] = "msvcrt.dll";
#else
            candidates[n++] = "libc.so.6";
            candidates[n++] = "libc.so";
#endif
        } else {
            candidates[n++] = norm_lib;
#if defined(__APPLE__)
            snprintf(buf0, sizeof(buf0), "lib%s.dylib", norm_lib);
            snprintf(buf1, sizeof(buf1), "%s.dylib", norm_lib);
            candidates[n++] = buf0;
            candidates[n++] = buf1;
#elif defined(_WIN32)
            snprintf(buf0, sizeof(buf0), "%s.dll", norm_lib);
            candidates[n++] = buf0;
#else
            snprintf(buf0, sizeof(buf0), "lib%s.so", norm_lib);
            snprintf(buf1, sizeof(buf1), "lib%s.so.0", norm_lib);
            snprintf(buf2, sizeof(buf2), "%s.so", norm_lib);
            candidates[n++] = buf0;
            candidates[n++] = buf1;
            candidates[n++] = buf2;
#endif
        }

        for (size_t i = 0; i < n && !fn_ptr; i++) {
            int from_cache = 0;
            void* handle = syntra_ffi_open_lib_cached(candidates[i], &from_cache);
            if (handle) {
                fn_ptr = syntra_ffi_lookup_in_handle(handle, symbol);
                if (fn_ptr) {
                    if (!from_cache) {
                        syntra_ffi_cache_lib_handle(candidates[i], handle);
                    }
                } else if (!from_cache) {
                    syntra_ffi_close_lib_handle(handle);
                }
            }
        }
    }

    if (!fn_ptr) {
        char msg[320];
        if (norm_lib[0] != '\0') {
            snprintf(msg, sizeof(msg), "FFI symbol '%s' not found in library '%s'", symbol, norm_lib);
        } else {
            snprintf(msg, sizeof(msg), "FFI symbol '%s' not found in process", symbol);
        }
        syntra_ffi_set_err(err_buf, err_cap, msg);
        return NULL;
    }

    syntra_ffi_lock();
    if (g_ffi_cache_len < SYNTRA_FFI_CACHE_CAP) {
        int exists = 0;
        for (size_t i = 0; i < g_ffi_cache_len; i++) {
            if (strcmp(g_ffi_cache[i].library, norm_lib) == 0
                && strcmp(g_ffi_cache[i].symbol, symbol) == 0) {
                exists = 1;
                break;
            }
        }
        if (!exists) {
            char* lc = (char*)malloc(strlen(norm_lib) + 1);
            char* sc = (char*)malloc(strlen(symbol) + 1);
            if (lc && sc) {
                memcpy(lc, norm_lib, strlen(norm_lib) + 1);
                memcpy(sc, symbol, strlen(symbol) + 1);
                g_ffi_cache[g_ffi_cache_len].library = lc;
                g_ffi_cache[g_ffi_cache_len].symbol = sc;
                g_ffi_cache[g_ffi_cache_len].fn_ptr = fn_ptr;
                g_ffi_cache_len++;
            } else {
                free(lc);
                free(sc);
            }
        }
    }
    syntra_ffi_unlock();
    return fn_ptr;
}

// ret_kind:
//   0 = void
//   1 = int64_t
//   2 = double
//   3 = int32_t (sign-extended to int64_t)
//   4 = uint32_t (zero-extended to int64_t)
//   5 = uint8_t / _Bool (masks low byte only, avoiding dirty upper bits in rax/x0)
//   6 = pointer / const char*
//   7 = float (widened to double)
#define SYNTRA_FFI_CALL_DISPATCH(RET_TY, OUT_PTR, SIG_PARAMS, CALL_ARGS)        \
    do {                                                                        \
        if (ret_kind == 2) {                                                    \
            double (*f) SIG_PARAMS;                                             \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            double r = f CALL_ARGS;                                             \
            if (out_f64) *out_f64 = r;                                          \
            return 1;                                                           \
        } else if (ret_kind == 7) {                                             \
            float (*f) SIG_PARAMS;                                              \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            float r = f CALL_ARGS;                                              \
            if (out_f64) *out_f64 = (double)r;                                  \
            return 1;                                                           \
        } else if (ret_kind == 0) {                                             \
            void (*f) SIG_PARAMS;                                               \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            f CALL_ARGS;                                                        \
            return 1;                                                           \
        } else if (ret_kind == 3) {                                             \
            int32_t (*f) SIG_PARAMS;                                            \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            int32_t r = f CALL_ARGS;                                            \
            if (out_i64) *out_i64 = (int64_t)r;                                 \
            return 1;                                                           \
        } else if (ret_kind == 4) {                                             \
            uint32_t (*f) SIG_PARAMS;                                           \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            uint32_t r = f CALL_ARGS;                                           \
            if (out_i64) *out_i64 = (int64_t)(uint64_t)r;                       \
            return 1;                                                           \
        } else if (ret_kind == 5) {                                             \
            uint8_t (*f) SIG_PARAMS;                                            \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            uint8_t r = f CALL_ARGS;                                            \
            if (out_i64) *out_i64 = (r != 0) ? 1 : 0;                           \
            return 1;                                                           \
        } else if (ret_kind == 6) {                                             \
            void* (*f) SIG_PARAMS;                                              \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            void* r = f CALL_ARGS;                                              \
            if (out_i64) *out_i64 = (int64_t)(uintptr_t)r;                      \
            return 1;                                                           \
        } else {                                                                \
            int64_t (*f) SIG_PARAMS;                                            \
            memcpy(&f, &fn_ptr, sizeof(f));                                     \
            int64_t r = f CALL_ARGS;                                            \
            if (out_i64) *out_i64 = r;                                          \
            return 1;                                                           \
        }                                                                       \
    } while (0)

#if defined(__clang__)
__attribute__((no_sanitize("function")))
#endif
int syntra_ffi_invoke_raw(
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
) {
    if (!fn_ptr) {
        syntra_ffi_set_err(err_buf, err_cap, "FFI target function pointer is null");
        return 0;
    }
    if (argc < 0 || argc > 8) {
        syntra_ffi_set_err(err_buf, err_cap, "FFI arity exceeds maximum of 8 arguments");
        return 0;
    }
    int64_t a[8] = {0, 0, 0, 0, 0, 0, 0, 0};
    double d[8] = {0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0};
    float fl[8] = {0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f};
    for (int i = 0; i < argc; i++) {
        if (i_args) a[i] = i_args[i];
        if (f_args) {
            d[i] = f_args[i];
            fl[i] = (float)f_args[i];
        }
    }

    // Parameter ABI encoding in f64_mask:
    //   bit i       (0..7):  floating-point slot (f64 unless bit 8+i is also set)
    //   bit 8 + i   (8..15): 32-bit IEEE-754 float (f32)
    uint32_t argc_mask = (argc == 0) ? 0u : ((1u << argc) - 1u);
    uint32_t m_f64 = f64_mask & argc_mask;
    uint32_t m_f32 = (f64_mask >> 8) & argc_mask;
    // Per-slot ternary tag: 0 = int64_t, 1 = double, 2 = float
    uint32_t k[8] = {0, 0, 0, 0, 0, 0, 0, 0};
    for (int i = 0; i < argc; i++) {
        if ((m_f32 & (1u << i)) != 0) k[i] = 2u;
        else if ((m_f64 & (1u << i)) != 0) k[i] = 1u;
        else k[i] = 0u;
    }

#define SYNTRA_FFI_T_0 int64_t
#define SYNTRA_FFI_T_1 double
#define SYNTRA_FFI_T_2 float
#define SYNTRA_FFI_V_0(idx) a[idx]
#define SYNTRA_FFI_V_1(idx) d[idx]
#define SYNTRA_FFI_V_2(idx) fl[idx]

#define SYNTRA_FFI_DISP_1(K0) \
    case (K0): SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (SYNTRA_FFI_T_##K0), (SYNTRA_FFI_V_##K0(0)))

#define SYNTRA_FFI_DISP_2(K0, K1) \
    case ((K0) + 3u * (K1)): SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, \
        (SYNTRA_FFI_T_##K0, SYNTRA_FFI_T_##K1), \
        (SYNTRA_FFI_V_##K0(0), SYNTRA_FFI_V_##K1(1)))

#define SYNTRA_FFI_DISP_2_ROW(K1) \
    SYNTRA_FFI_DISP_2(0, K1); SYNTRA_FFI_DISP_2(1, K1); SYNTRA_FFI_DISP_2(2, K1)

#define SYNTRA_FFI_DISP_3(K0, K1, K2) \
    case ((K0) + 3u * (K1) + 9u * (K2)): SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, \
        (SYNTRA_FFI_T_##K0, SYNTRA_FFI_T_##K1, SYNTRA_FFI_T_##K2), \
        (SYNTRA_FFI_V_##K0(0), SYNTRA_FFI_V_##K1(1), SYNTRA_FFI_V_##K2(2)))

#define SYNTRA_FFI_DISP_3_ROW(K1, K2) \
    SYNTRA_FFI_DISP_3(0, K1, K2); SYNTRA_FFI_DISP_3(1, K1, K2); SYNTRA_FFI_DISP_3(2, K1, K2)

#define SYNTRA_FFI_DISP_3_PLANE(K2) \
    SYNTRA_FFI_DISP_3_ROW(0, K2); SYNTRA_FFI_DISP_3_ROW(1, K2); SYNTRA_FFI_DISP_3_ROW(2, K2)

#define SYNTRA_FFI_DISP_4(K0, K1, K2, K3) \
    case ((K0) + 3u * (K1) + 9u * (K2) + 27u * (K3)): SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, \
        (SYNTRA_FFI_T_##K0, SYNTRA_FFI_T_##K1, SYNTRA_FFI_T_##K2, SYNTRA_FFI_T_##K3), \
        (SYNTRA_FFI_V_##K0(0), SYNTRA_FFI_V_##K1(1), SYNTRA_FFI_V_##K2(2), SYNTRA_FFI_V_##K3(3)))

#define SYNTRA_FFI_DISP_4_ROW(K1, K2, K3) \
    SYNTRA_FFI_DISP_4(0, K1, K2, K3); SYNTRA_FFI_DISP_4(1, K1, K2, K3); SYNTRA_FFI_DISP_4(2, K1, K2, K3)

#define SYNTRA_FFI_DISP_4_PLANE(K2, K3) \
    SYNTRA_FFI_DISP_4_ROW(0, K2, K3); SYNTRA_FFI_DISP_4_ROW(1, K2, K3); SYNTRA_FFI_DISP_4_ROW(2, K2, K3)

#define SYNTRA_FFI_DISP_4_CUBE(K3) \
    SYNTRA_FFI_DISP_4_PLANE(0, K3); SYNTRA_FFI_DISP_4_PLANE(1, K3); SYNTRA_FFI_DISP_4_PLANE(2, K3)

    switch (argc) {
    case 0:
        SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (void), ());
    case 1:
        switch (k[0]) {
        SYNTRA_FFI_DISP_1(0);
        SYNTRA_FFI_DISP_1(1);
        SYNTRA_FFI_DISP_1(2);
        default: break;
        }
        break;
    case 2:
        switch (k[0] + 3u * k[1]) {
        SYNTRA_FFI_DISP_2_ROW(0);
        SYNTRA_FFI_DISP_2_ROW(1);
        SYNTRA_FFI_DISP_2_ROW(2);
        default: break;
        }
        break;
    case 3:
        switch (k[0] + 3u * k[1] + 9u * k[2]) {
        SYNTRA_FFI_DISP_3_PLANE(0);
        SYNTRA_FFI_DISP_3_PLANE(1);
        SYNTRA_FFI_DISP_3_PLANE(2);
        default: break;
        }
        break;
    case 4:
        switch (k[0] + 3u * k[1] + 9u * k[2] + 27u * k[3]) {
        SYNTRA_FFI_DISP_4_CUBE(0);
        SYNTRA_FFI_DISP_4_CUBE(1);
        SYNTRA_FFI_DISP_4_CUBE(2);
        default: break;
        }
        break;
    case 5:
        if (m_f64 == 0 && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t), (a[0], a[1], a[2], a[3], a[4]));
        if (m_f64 == 0x1Fu && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (double, double, double, double, double), (d[0], d[1], d[2], d[3], d[4]));
        if (m_f32 == 0x1Fu) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (float, float, float, float, float), (fl[0], fl[1], fl[2], fl[3], fl[4]));
        break;
    case 6:
        if (m_f64 == 0 && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, int64_t), (a[0], a[1], a[2], a[3], a[4], a[5]));
        if (m_f64 == 0x3Fu && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (double, double, double, double, double, double), (d[0], d[1], d[2], d[3], d[4], d[5]));
        if (m_f32 == 0x3Fu) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (float, float, float, float, float, float), (fl[0], fl[1], fl[2], fl[3], fl[4], fl[5]));
        break;
    case 7:
        if (m_f64 == 0 && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t), (a[0], a[1], a[2], a[3], a[4], a[5], a[6]));
        if (m_f64 == 0x7Fu && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (double, double, double, double, double, double, double), (d[0], d[1], d[2], d[3], d[4], d[5], d[6]));
        if (m_f32 == 0x7Fu) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (float, float, float, float, float, float, float), (fl[0], fl[1], fl[2], fl[3], fl[4], fl[5], fl[6]));
        break;
    case 8:
        if (m_f64 == 0 && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t), (a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]));
        if (m_f64 == 0xFFu && m_f32 == 0) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (double, double, double, double, double, double, double, double), (d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]));
        if (m_f32 == 0xFFu) SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (float, float, float, float, float, float, float, float), (fl[0], fl[1], fl[2], fl[3], fl[4], fl[5], fl[6], fl[7]));
        break;
    default:
        break;
    }

#undef SYNTRA_FFI_DISP_4_CUBE
#undef SYNTRA_FFI_DISP_4_PLANE
#undef SYNTRA_FFI_DISP_4_ROW
#undef SYNTRA_FFI_DISP_4
#undef SYNTRA_FFI_DISP_3_PLANE
#undef SYNTRA_FFI_DISP_3_ROW
#undef SYNTRA_FFI_DISP_3
#undef SYNTRA_FFI_DISP_2_ROW
#undef SYNTRA_FFI_DISP_2
#undef SYNTRA_FFI_DISP_1
#undef SYNTRA_FFI_V_2
#undef SYNTRA_FFI_V_1
#undef SYNTRA_FFI_V_0
#undef SYNTRA_FFI_T_2
#undef SYNTRA_FFI_T_1
#undef SYNTRA_FFI_T_0

#if !defined(_WIN32)
    // On SysV x86-64 and ARM64 AAPCS64, integer and floating-point argument registers are
    // independent banks (up to 6 int / 8 double on x86-64, 8 int / 8 double on ARM64).
    // For argc in 5..=8, any interleaving of n_int int64_t and n_flt double arguments has
    // the exact same register and stack layout as (n_int ints..., n_flt doubles...).
    if (argc >= 5 && argc <= 8 && m_f32 == 0) {
        int64_t gi[8] = {0, 0, 0, 0, 0, 0, 0, 0};
        double gd[8] = {0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0};
        int ni = 0, nf = 0;
        for (int i = 0; i < argc; i++) {
            if ((m_f64 >> i) & 1u) {
                gd[nf++] = d[i];
            } else {
                gi[ni++] = a[i];
            }
        }
        int pair = ni * 10 + nf;
        switch (pair) {
        case 14: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, double, double, double, double), (gi[0], gd[0], gd[1], gd[2], gd[3]));
        case 23: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, double, double, double), (gi[0], gi[1], gd[0], gd[1], gd[2]));
        case 32: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, double, double), (gi[0], gi[1], gi[2], gd[0], gd[1]));
        case 41: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, double), (gi[0], gi[1], gi[2], gi[3], gd[0]));
        case 15: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, double, double, double, double, double), (gi[0], gd[0], gd[1], gd[2], gd[3], gd[4]));
        case 24: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, double, double, double, double), (gi[0], gi[1], gd[0], gd[1], gd[2], gd[3]));
        case 33: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, double, double, double), (gi[0], gi[1], gi[2], gd[0], gd[1], gd[2]));
        case 42: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, double, double), (gi[0], gi[1], gi[2], gi[3], gd[0], gd[1]));
        case 51: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, double), (gi[0], gi[1], gi[2], gi[3], gi[4], gd[0]));
        case 16: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, double, double, double, double, double, double), (gi[0], gd[0], gd[1], gd[2], gd[3], gd[4], gd[5]));
        case 25: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, double, double, double, double, double), (gi[0], gi[1], gd[0], gd[1], gd[2], gd[3], gd[4]));
        case 34: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, double, double, double, double), (gi[0], gi[1], gi[2], gd[0], gd[1], gd[2], gd[3]));
        case 43: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, double, double, double), (gi[0], gi[1], gi[2], gi[3], gd[0], gd[1], gd[2]));
        case 52: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, double, double), (gi[0], gi[1], gi[2], gi[3], gi[4], gd[0], gd[1]));
        case 61: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, double), (gi[0], gi[1], gi[2], gi[3], gi[4], gi[5], gd[0]));
        case 17: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, double, double, double, double, double, double, double), (gi[0], gd[0], gd[1], gd[2], gd[3], gd[4], gd[5], gd[6]));
        case 26: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, double, double, double, double, double, double), (gi[0], gi[1], gd[0], gd[1], gd[2], gd[3], gd[4], gd[5]));
        case 35: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, double, double, double, double, double), (gi[0], gi[1], gi[2], gd[0], gd[1], gd[2], gd[3], gd[4]));
        case 44: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, double, double, double, double), (gi[0], gi[1], gi[2], gi[3], gd[0], gd[1], gd[2], gd[3]));
        case 53: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, double, double, double), (gi[0], gi[1], gi[2], gi[3], gi[4], gd[0], gd[1], gd[2]));
        case 62: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, double, double), (gi[0], gi[1], gi[2], gi[3], gi[4], gi[5], gd[0], gd[1]));
        case 71: SYNTRA_FFI_CALL_DISPATCH(int64_t, out_i64, (int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, double), (gi[0], gi[1], gi[2], gi[3], gi[4], gi[5], gi[6], gd[0]));
        default: break;
        }
    }
#endif

    syntra_ffi_set_err(
        err_buf,
        err_cap,
        "Unsupported mixed int/float signature for dynamic FFI with >4 parameters (use direct linked extern \"C\" or <=4 mixed params)"
    );
    return 0;
}
