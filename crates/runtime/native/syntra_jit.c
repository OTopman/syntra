#ifndef _WIN32
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#ifndef _DEFAULT_SOURCE
#define _DEFAULT_SOURCE
#endif
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#ifndef MAP_ANON
#define MAP_ANON MAP_ANONYMOUS
#endif

#if defined(__APPLE__) && defined(__aarch64__)
#include <libkern/OSCacheControl.h>
#include <pthread.h>
#endif

static size_t syntra_jit_align_page(size_t len) {
    long pg = sysconf(_SC_PAGESIZE);
    size_t page_size = (pg > 0) ? (size_t)pg : 4096;
    if (len > SIZE_MAX - page_size) return 0;
    return ((len + page_size - 1) / page_size) * page_size;
}

void* syntra_jit_alloc_exec(const uint8_t* code, size_t len) {
    if (!code || len == 0 || len > (16u * 1024u * 1024u)) {
        return NULL;
    }
    size_t alloc_len = syntra_jit_align_page(len);
    if (alloc_len == 0) {
        return NULL;
    }

#if defined(__APPLE__) && defined(__aarch64__)
    void* mem = mmap(
        NULL,
        alloc_len,
        PROT_READ | PROT_WRITE | PROT_EXEC,
        MAP_PRIVATE | MAP_ANON | MAP_JIT,
        -1,
        0
    );
    if (mem == MAP_FAILED) {
        return NULL;
    }
    pthread_jit_write_protect_np(0);
    memcpy(mem, code, len);
    if (alloc_len > len) {
        memset((uint8_t*)mem + len, 0, alloc_len - len);
    }
    pthread_jit_write_protect_np(1);
    sys_icache_invalidate(mem, alloc_len);
    return mem;
#else
    /* Strict W^X: allocate RW only, copy machine code, then transition to RX only. */
    void* mem = mmap(NULL, alloc_len, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (mem == MAP_FAILED) {
        return NULL;
    }
    memcpy(mem, code, len);
    if (alloc_len > len) {
        memset((uint8_t*)mem + len, 0, alloc_len - len);
    }
    if (mprotect(mem, alloc_len, PROT_READ | PROT_EXEC) != 0) {
        munmap(mem, alloc_len);
        return NULL;
    }
#if defined(__GNUC__) || defined(__clang__)
    __builtin___clear_cache((char*)mem, (char*)mem + alloc_len);
#endif
    return mem;
#endif
}

void syntra_jit_free_exec(void* ptr, size_t len) {
    if (!ptr || len == 0) return;
    size_t alloc_len = syntra_jit_align_page(len);
    if (alloc_len > 0) {
        munmap(ptr, alloc_len);
    }
}
#else
#include <windows.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

static size_t syntra_jit_align_page_win(size_t len) {
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    size_t page_size = (si.dwPageSize > 0) ? (size_t)si.dwPageSize : 4096u;
    if (len > SIZE_MAX - page_size) return 0;
    return ((len + page_size - 1u) / page_size) * page_size;
}

void* syntra_jit_alloc_exec(const uint8_t* code, size_t len) {
    if (!code || len == 0 || len > (16u * 1024u * 1024u)) {
        return NULL;
    }
    size_t alloc_len = syntra_jit_align_page_win(len);
    if (alloc_len == 0) {
        return NULL;
    }
    void* mem = VirtualAlloc(NULL, alloc_len, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!mem) {
        return NULL;
    }
    memcpy(mem, code, len);
    if (alloc_len > len) {
        memset((uint8_t*)mem + len, 0, alloc_len - len);
    }
    DWORD old_protect = 0;
    if (!VirtualProtect(mem, alloc_len, PAGE_EXECUTE_READ, &old_protect)) {
        VirtualFree(mem, 0, MEM_RELEASE);
        return NULL;
    }
    FlushInstructionCache(GetCurrentProcess(), mem, alloc_len);
    return mem;
}

void syntra_jit_free_exec(void* ptr, size_t len) {
    (void)len;
    if (ptr) {
        VirtualFree(ptr, 0, MEM_RELEASE);
    }
}
#endif
