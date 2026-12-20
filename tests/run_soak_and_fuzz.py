#!/usr/bin/env python3
"""
Production Phase 2 Verification Suite:
  1. All 4 C runtime fuzz harnesses under ASan + UBSan (default 50,000 mutated inputs each)
  2. Multithreaded concurrency + STW GC stress binary under ThreadSanitizer (TSan)
  3. Sustained Zero-Leak Soak Test (single-threaded + 4-thread concurrent, zero System.free())
     sampling live resident memory (RSS) at 25%, 50%, 75%, and 100% checkpoints and asserting
     flat bounded RSS (zero leak slope).

Usage:
  python3 tests/run_soak_and_fuzz.py [--fuzz-iters 50000] [--skip-tsan]
"""

import argparse
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RT_DIR = ROOT / "crates" / "runtime" / "native"
RT_C = RT_DIR / "syntra_rt.c"
CRYPTO_C = RT_DIR / "syntra_crypto.c"
TLS_C = RT_DIR / "syntra_tls.c"
DB_C = RT_DIR / "syntra_db.c"
FFI_C = RT_DIR / "syntra_ffi.c"
JIT_C = RT_DIR / "syntra_jit.c"
FUZZ_DIR = ROOT / "tests" / "fuzz"


def link_flags():
    flags = ["-lm", "-lpthread"]
    if platform.system() == "Linux":
        flags.append("-ldl")
    return flags


def run_checked(cmd, env=None, label=""):
    t0 = time.perf_counter()
    res = subprocess.run(cmd, env=env, capture_output=True, text=True)
    dt = time.perf_counter() - t0
    if res.returncode != 0:
        print(f"FAIL [{label}] (exit={res.returncode}, {dt:.2f}s)", file=sys.stderr)
        if res.stdout:
            print("STDOUT:\n" + res.stdout, file=sys.stderr)
        if res.stderr:
            print("STDERR:\n" + res.stderr, file=sys.stderr)
        sys.exit(1)
    return res.stdout, res.stderr, dt


def run_asan_ubsan_fuzzers(tmp: Path, fuzz_iters: int):
    print(f"=== [1/4] C Runtime & Crypto Fuzzers under ASan + UBSan ({fuzz_iters} inputs each) ===")
    rt_targets = ["fuzz_json.c", "fuzz_strings.c", "fuzz_http_ws.c", "fuzz_map_gc.c"]
    env = os.environ.copy()
    env["ASAN_OPTIONS"] = "detect_leaks=0:abort_on_error=1:detect_stack_use_after_return=0"
    env["UBSAN_OPTIONS"] = "print_stacktrace=1:halt_on_error=1"

    total_inputs = 0
    for target in rt_targets:
        src = FUZZ_DIR / target
        bin_path = tmp / target.replace(".c", "_asan")
        run_checked(
            [
                "clang",
                "-O1",
                "-g",
                "-Wall",
                "-Wextra",
                "-DSYNTRA_FUZZ_STANDALONE",
                "-fsanitize=address,undefined",
                "-fno-sanitize-recover=all",
                "-fno-omit-frame-pointer",
                str(src),
                str(RT_C),
                "-o",
                str(bin_path),
            ]
            + link_flags(),
            label=f"compile {target}",
        )
        out, _, dt = run_checked([str(bin_path), str(fuzz_iters)], env=env, label=f"run {target}")
        total_inputs += fuzz_iters
        print(f"  PASS {target:16s} ({fuzz_iters:,} inputs, {dt:.2f}s) | {out.strip()}")

    # Phase 5A native crypto fuzzer (AEAD ChaCha20-Poly1305, AES-256-GCM, Ed25519, HKDF, PBKDF2, SHA-256/512)
    crypto_fuzz = FUZZ_DIR / "fuzz_crypto.c"
    if crypto_fuzz.exists():
        bin_path = tmp / "fuzz_crypto_asan"
        run_checked(
            [
                "clang",
                "-O2",
                "-g",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-DSYNTRA_FUZZ_STANDALONE",
                "-fsanitize=address,undefined",
                "-fno-sanitize-recover=all",
                "-fno-omit-frame-pointer",
                str(crypto_fuzz),
                str(CRYPTO_C),
                "-o",
                str(bin_path),
            ]
            + link_flags(),
            label="compile fuzz_crypto.c",
        )
        out, _, dt = run_checked([str(bin_path), str(fuzz_iters)], env=env, label="run fuzz_crypto.c")
        total_inputs += fuzz_iters
        print(f"  PASS {'fuzz_crypto.c':16s} ({fuzz_iters:,} inputs, {dt:.2f}s) | {out.strip()}")

    # Phase 3E native constant-time crypto vectors under ASan + UBSan (default + portable SHA-256 fallback)
    crypto_test = FUZZ_DIR / "test_hardening_phase3_crypto.c"
    if crypto_test.exists():
        for tag, extra_defs in [("p3_crypto_vec", []), ("p3_crypto_fb", ["-DSYNTRA_FORCE_SHA256_FALLBACK"])]:
            crypto_bin = tmp / f"{tag}_asan"
            run_checked(
                [
                    "clang",
                    "-O2",
                    "-g",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    *extra_defs,
                    "-fsanitize=address,undefined",
                    "-fno-sanitize-recover=all",
                    "-fno-omit-frame-pointer",
                    str(crypto_test),
                    "-o",
                    str(crypto_bin),
                ]
                + link_flags(),
                label=f"compile {tag}",
            )
            out, _, dt = run_checked([str(crypto_bin)], env=env, label=f"run {tag}")
            print(f"  PASS {tag:16s} (RFC/NIST vectors, {dt:.2f}s) | {out.strip()}")

    print(f"  Total ASan+UBSan mutated inputs passed: {total_inputs:,} (0 findings)\n")


TSAN_HARNESS_C = r"""
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern void* syntra_alloc(int64_t size);
extern void syntra_free(void* ptr);
extern void* syntra_alloc_array(int64_t cap);
extern void syntra_array_push(void* arr, int64_t val);
extern int64_t syntra_array_get(void* arr, int64_t idx);
extern void* syntra_arena_create(int64_t initial_capacity);
extern void* syntra_arena_alloc(void* arena, int64_t size);
extern void syntra_arena_destroy(void* arena);
extern char* syntra_concat_str_new(const char* a, const char* b);
extern char* syntra_int_to_str(int64_t val);
extern int64_t syntra_str_len(const char* s);
extern void* syntra_map_new(void);
extern void syntra_map_set_string(void* map, const char* k, const char* v);
extern char* syntra_map_get_string(void* map, const char* k);
extern void* syntra_json_parse(const char* s);
extern char* syntra_json_stringify(void* v);
extern void syntra_gc_set_threshold(int64_t bytes);
extern void syntra_gc_collect(void);
extern int64_t syntra_gc_total_collections(void);
extern void* syntra_task_spawn(void* fn_ptr, void* arg);
extern void* syntra_task_spawn_n(void* fn_ptr, int64_t argc, int64_t a0, int64_t a1, int64_t a2, int64_t a3, int64_t a4, int64_t a5);
extern int64_t syntra_task_join(void* task_ptr);
extern int64_t syntra_task_is_done(void* task_ptr);
extern void* syntra_threadpool_new(int64_t workers);
extern void* syntra_threadpool_submit(void* pool_ptr, void* fn_ptr, void* arg);
extern void syntra_threadpool_shutdown(void* pool_ptr);
extern void* syntra_channel_new(int64_t capacity);
extern void syntra_channel_send(void* ch_ptr, int64_t val);
extern int64_t syntra_channel_recv(void* ch_ptr);
extern void syntra_channel_close(void* ch_ptr);
extern int64_t syntra_channel_len(void* ch_ptr);

static int64_t tsan_worker(int64_t wid) {
    int64_t* root = (int64_t*)syntra_alloc(64);
    root[0] = 60000 + wid;
    char* tag = syntra_concat_str_new("tsan_", syntra_int_to_str(wid));
    void* m = syntra_map_new();
    syntra_map_set_string(m, "tag", tag);
    void* arena = syntra_arena_create(4096);
    int64_t* slot = (int64_t*)syntra_arena_alloc(arena, 64);
    if (slot) slot[0] = (int64_t)(intptr_t)root;

    int64_t acc = 0;
    for (int i = 0; i < 1000; i++) {
        int64_t* obj = (int64_t*)syntra_alloc(64);
        obj[0] = wid + i;
        char* s = syntra_concat_str_new("tsan_str_", syntra_int_to_str(i));
        acc += syntra_str_len(s) + obj[0];
        void* tmp = syntra_map_new();
        syntra_map_set_string(tmp, "k", s);
        if ((i % 50) == 0) {
            void* j = syntra_json_parse("{\"x\":[1,2,3],\"y\":\"ok\"}");
            if (j) {
                char* out = syntra_json_stringify(j);
                if (out) acc += syntra_str_len(out);
            }
        }
        if ((i % 9) == 0) {
            syntra_free(obj);
            syntra_free(tmp);
        }
    }
    syntra_arena_destroy(arena);
    if (root[0] != 60000 + wid) return -1;
    char* got = syntra_map_get_string(m, "tag");
    if (!got || strcmp(got, tag) != 0) return -2;
    return acc;
}

static int64_t pool_job(void* arg) {
    int64_t id = (int64_t)(intptr_t)arg;
    void* arr = syntra_alloc_array(4);
    for (int i = 0; i < 16; i++) syntra_array_push(arr, id * 100 + i);
    char* s = syntra_concat_str_new("job_", syntra_int_to_str(id));
    return syntra_array_get(arr, 15) + syntra_str_len(s);
}

static int64_t prod(int64_t ch_raw) {
    void* ch = (void*)ch_raw;
    for (int i = 0; i < 96; i++) {
        int64_t* msg = (int64_t*)syntra_alloc(64);
        msg[0] = 9000 + i;
        syntra_channel_send(ch, (int64_t)msg);
    }
    return 96;
}

int main(void) {
    syntra_gc_set_threshold(24576);
    void* ch = syntra_channel_new(8);
    void* t0 = syntra_task_spawn_n((void*)tsan_worker, 1, 1, 0, 0, 0, 0, 0);
    void* t1 = syntra_task_spawn_n((void*)tsan_worker, 1, 2, 0, 0, 0, 0, 0);
    void* t2 = syntra_task_spawn_n((void*)tsan_worker, 1, 3, 0, 0, 0, 0, 0);
    void* t3 = syntra_task_spawn_n((void*)tsan_worker, 1, 4, 0, 0, 0, 0, 0);
    void* tp = syntra_task_spawn_n((void*)prod, 1, (int64_t)ch, 0, 0, 0, 0, 0);
    void* pool = syntra_threadpool_new(4);
    void* jobs[24];
    for (int i = 0; i < 24; i++) {
        jobs[i] = syntra_threadpool_submit(pool, (void*)pool_job, (void*)(intptr_t)(i + 1));
    }
    for (int i = 0; i < 96; i++) {
        int64_t* msg = (int64_t*)syntra_channel_recv(ch);
        if (!msg || msg[0] != 9000 + i) return 10;
        if ((i % 16) == 0) {
            (void)syntra_task_is_done(t0);
            syntra_gc_collect();
        }
    }
    (void)syntra_channel_len(ch);
    syntra_channel_close(ch);
    for (int i = 0; i < 24; i++) {
        if (syntra_task_join(jobs[i]) <= 0) return 11;
    }
    syntra_threadpool_shutdown(pool);
    if (syntra_task_join(t0) <= 0 || syntra_task_join(t1) <= 0
        || syntra_task_join(t2) <= 0 || syntra_task_join(t3) <= 0
        || syntra_task_join(tp) != 96) {
        return 12;
    }
    syntra_gc_collect();
    printf("TSAN_OK collections=%lld\n", (long long)syntra_gc_total_collections());
    return syntra_gc_total_collections() > 0 ? 0 : 13;
}
"""


def run_tsan_stress(tmp: Path):
    print("=== [2/4] Multithreaded Concurrency & STW GC under ThreadSanitizer (TSan) ===")
    src = tmp / "tsan_stress.c"
    bin_path = tmp / "tsan_stress"
    src.write_text(TSAN_HARNESS_C)
    run_checked(
        [
            "clang",
            "-O1",
            "-g",
            "-fsanitize=thread",
            "-fno-omit-frame-pointer",
            str(src),
            str(RT_C),
            "-o",
            str(bin_path),
        ]
        + link_flags(),
        label="compile TSan stress",
    )
    env = os.environ.copy()
    env["TSAN_OPTIONS"] = "halt_on_error=1:second_deadlock_stack=1"
    out, _, dt = run_checked([str(bin_path)], env=env, label="run TSan stress")
    print(f"  PASS TSan multithreaded concurrency + STW GC ({dt:.2f}s) | {out.strip()}\n")


SOAK_HARNESS_C = r"""
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(__APPLE__)
#include <mach/mach.h>
static double current_rss_mb(void) {
    mach_task_basic_info_data_t info;
    mach_msg_type_number_t count = MACH_TASK_BASIC_INFO_COUNT;
    if (task_info(mach_task_self(), MACH_TASK_BASIC_INFO, (task_info_t)&info, &count) == KERN_SUCCESS) {
        return (double)info.resident_size / (1024.0 * 1024.0);
    }
    return 0.0;
}
#elif defined(__linux__)
#include <unistd.h>
static double current_rss_mb(void) {
    FILE* f = fopen("/proc/self/statm", "r");
    if (!f) return 0.0;
    unsigned long size_pages = 0, rss_pages = 0;
    int ok = fscanf(f, "%lu %lu", &size_pages, &rss_pages);
    fclose(f);
    if (ok != 2) return 0.0;
    long page_size = sysconf(_SC_PAGESIZE);
    return ((double)rss_pages * (double)page_size) / (1024.0 * 1024.0);
}
#else
static double current_rss_mb(void) { return 0.0; }
#endif

extern void* syntra_alloc(int64_t size);
extern void* syntra_alloc_array(int64_t cap);
extern void syntra_array_push(void* arr, int64_t val);
extern char* syntra_concat_str_new(const char* a, const char* b);
extern char* syntra_int_to_str(int64_t val);
extern int64_t syntra_str_len(const char* s);
extern void* syntra_map_new(void);
extern void syntra_map_set_string(void* map, const char* k, const char* v);
extern char* syntra_map_get_string(void* map, const char* k);
extern void* syntra_json_parse(const char* s);
extern char* syntra_json_stringify(void* v);
extern void syntra_gc_collect(void);
extern int64_t syntra_gc_total_collections(void);
extern int64_t syntra_gc_total_live_bytes(void);
extern int64_t syntra_gc_live_strings(void);
extern int64_t syntra_gc_live_maps(void);
extern void* syntra_task_spawn_n(void* fn_ptr, int64_t argc, int64_t a0, int64_t a1, int64_t a2, int64_t a3, int64_t a4, int64_t a5);
extern int64_t syntra_task_join(void* task_ptr);

/* Zero syntra_free() calls anywhere in this soak binary — pure automatic GC reclamation! */

static int64_t run_single_threaded_soak(void) {
    int64_t* root_obj = (int64_t*)syntra_alloc(64);
    root_obj[0] = 0x51A7A2026LL;
    char* root_str = syntra_concat_str_new("soak_root_", "alive");
    void* root_map = syntra_map_new();
    syntra_map_set_string(root_map, "sentinel", root_str);

    const int TOTAL = 400000;
    double rss_cp[4] = {0, 0, 0, 0};
    int64_t checksum = 0;

    for (int i = 1; i <= TOTAL; i++) {
        char* s1 = syntra_concat_str_new("req_path_/api/v1/items/", syntra_int_to_str(i));
        char* s2 = syntra_concat_str_new(s1, "/details");
        checksum += syntra_str_len(s2);

        if ((i & 3) == 0) {
            void* m = syntra_map_new();
            syntra_map_set_string(m, "path", s2);
            syntra_map_set_string(m, "host", "api.syntra.dev");
            checksum += syntra_str_len(syntra_map_get_string(m, "path"));
        }
        if ((i & 15) == 0) {
            int64_t* o = (int64_t*)syntra_alloc(128);
            o[0] = i;
            void* arr = syntra_alloc_array(4);
            syntra_array_push(arr, i);
            syntra_array_push(arr, i + 1);
            checksum += o[0];
        }
        if ((i & 63) == 0) {
            void* parsed = syntra_json_parse("{\"ok\":true,\"items\":[1,2,3],\"msg\":\"hello\"}");
            if (parsed) {
                char* out = syntra_json_stringify(parsed);
                if (out) checksum += syntra_str_len(out);
            }
        }
        if (i == TOTAL / 4 || i == TOTAL / 2 || i == (TOTAL * 3) / 4 || i == TOTAL) {
            int idx = (i == TOTAL / 4) ? 0 : (i == TOTAL / 2) ? 1 : (i == (TOTAL * 3) / 4) ? 2 : 3;
            rss_cp[idx] = current_rss_mb();
        }
    }

    if (root_obj[0] != 0x51A7A2026LL) {
        fprintf(stderr, "SOAK_ST_FAIL: root_obj corrupted\n");
        return -1;
    }
    char* got = syntra_map_get_string(root_map, "sentinel");
    if (!got || strcmp(got, "soak_root_alive") != 0) {
        fprintf(stderr, "SOAK_ST_FAIL: root_map/root_str corrupted\n");
        return -2;
    }

    printf("SOAK_ST rss_25=%.2fMB rss_50=%.2fMB rss_75=%.2fMB rss_100=%.2fMB collections=%lld live_bytes=%lld checksum=%lld\n",
           rss_cp[0], rss_cp[1], rss_cp[2], rss_cp[3],
           (long long)syntra_gc_total_collections(),
           (long long)syntra_gc_total_live_bytes(),
           (long long)checksum);

    /* Assert flat bounded RSS: zero leak slope */
    double allowed = rss_cp[1] * 1.15 + 4.0;
    if (rss_cp[3] > allowed || rss_cp[3] > 64.0) {
        fprintf(stderr, "SOAK_ST_LEAK: rss_100=%.2fMB exceeded bound (allowed=%.2fMB, cap=64MB)\n",
                rss_cp[3], allowed);
        return -3;
    }
    return checksum;
}

static int64_t mt_soak_worker(int64_t wid) {
    int64_t* root = (int64_t*)syntra_alloc(64);
    root[0] = 880000 + wid;
    char* root_str = syntra_concat_str_new("mt_soak_root_", syntra_int_to_str(wid));
    void* root_map = syntra_map_new();
    syntra_map_set_string(root_map, "id", root_str);

    int64_t acc = 0;
    for (int i = 1; i <= 120000; i++) {
        char* s = syntra_concat_str_new("mt_req_", syntra_int_to_str(i));
        acc += syntra_str_len(s);
        if ((i & 3) == 0) {
            void* m = syntra_map_new();
            syntra_map_set_string(m, "v", s);
        }
        if ((i & 15) == 0) {
            int64_t* o = (int64_t*)syntra_alloc(96);
            o[0] = wid + i;
            acc += o[0];
        }
        if ((i & 63) == 0) {
            void* j = syntra_json_parse("{\"worker\":1,\"vals\":[10,20,30]}");
            if (j) {
                char* out = syntra_json_stringify(j);
                if (out) acc += syntra_str_len(out);
            }
        }
    }
    if (root[0] != 880000 + wid) return -1;
    char* got = syntra_map_get_string(root_map, "id");
    if (!got || strcmp(got, root_str) != 0) return -2;
    return acc;
}

static int run_multithreaded_soak(void) {
    double rss_cp[4] = {0, 0, 0, 0};
    for (int wave = 0; wave < 4; wave++) {
        void* t0 = syntra_task_spawn_n((void*)mt_soak_worker, 1, wave * 4 + 1, 0, 0, 0, 0, 0);
        void* t1 = syntra_task_spawn_n((void*)mt_soak_worker, 1, wave * 4 + 2, 0, 0, 0, 0, 0);
        void* t2 = syntra_task_spawn_n((void*)mt_soak_worker, 1, wave * 4 + 3, 0, 0, 0, 0, 0);
        void* t3 = syntra_task_spawn_n((void*)mt_soak_worker, 1, wave * 4 + 4, 0, 0, 0, 0, 0);
        int64_t r0 = syntra_task_join(t0);
        int64_t r1 = syntra_task_join(t1);
        int64_t r2 = syntra_task_join(t2);
        int64_t r3 = syntra_task_join(t3);
        if (r0 <= 0 || r1 <= 0 || r2 <= 0 || r3 <= 0) {
            fprintf(stderr, "SOAK_MT_FAIL wave=%d: %lld %lld %lld %lld\n",
                    wave, (long long)r0, (long long)r1, (long long)r2, (long long)r3);
            return 1;
        }
        syntra_gc_collect();
        rss_cp[wave] = current_rss_mb();
    }

    printf("SOAK_MT rss_25=%.2fMB rss_50=%.2fMB rss_75=%.2fMB rss_100=%.2fMB collections=%lld live_bytes=%lld live_strs=%lld live_maps=%lld\n",
           rss_cp[0], rss_cp[1], rss_cp[2], rss_cp[3],
           (long long)syntra_gc_total_collections(),
           (long long)syntra_gc_total_live_bytes(),
           (long long)syntra_gc_live_strings(),
           (long long)syntra_gc_live_maps());

    double allowed = rss_cp[1] * 1.15 + 4.0;
    if (rss_cp[3] > allowed || rss_cp[3] > 64.0) {
        fprintf(stderr, "SOAK_MT_LEAK: rss_100=%.2fMB exceeded bound (allowed=%.2fMB, cap=64MB)\n",
                rss_cp[3], allowed);
        return 2;
    }
    if (syntra_gc_total_collections() <= 0) {
        fprintf(stderr, "SOAK_MT_FAIL: expected GC collections > 0\n");
        return 3;
    }
    return 0;
}

int main(void) {
    if (run_single_threaded_soak() <= 0) return 1;
    if (run_multithreaded_soak() != 0) return 2;
    return 0;
}
"""


def run_zero_leak_soak(tmp: Path):
    print("=== [3/4] Sustained Zero-Leak Soak Test (Single-Threaded + 4-Thread, Zero System.free()) ===")
    src = tmp / "soak_test.c"
    bin_path = tmp / "soak_test"
    src.write_text(SOAK_HARNESS_C)
    run_checked(
        [
            "clang",
            "-O2",
            str(src),
            str(RT_C),
            "-o",
            str(bin_path),
        ]
        + link_flags(),
        label="compile soak test",
    )
    out, _, dt = run_checked([str(bin_path)], label="run soak test")
    for line in out.strip().splitlines():
        print(f"  {line}")
    print(f"  PASS Sustained zero-leak soak test ({dt:.2f}s)\n")


def run_phase1_hardening_torture(tmp: Path, skip_tsan: bool):
    print("=== [4/4] Hardening Phase 1 C Adversarial Torture Suite (ASan+UBSan & TSan) ===")
    src = FUZZ_DIR / "test_hardening_phase1.c"
    c_sources = [str(src), str(RT_C), str(TLS_C), str(DB_C), str(FFI_C)]

    asan_bin = tmp / "test_hardening_phase1_asan"
    run_checked(
        [
            "clang",
            "-O1",
            "-g",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
            "-fno-omit-frame-pointer",
            *c_sources,
            "-o",
            str(asan_bin),
        ]
        + link_flags(),
        label="compile phase1 torture (ASan+UBSan)",
    )
    env_asan = os.environ.copy()
    env_asan["ASAN_OPTIONS"] = "detect_leaks=0:abort_on_error=1:detect_stack_use_after_return=0"
    env_asan["UBSAN_OPTIONS"] = "print_stacktrace=1:halt_on_error=1"
    out, _, dt = run_checked([str(asan_bin)], env=env_asan, label="run phase1 torture (ASan+UBSan)")
    print(f"  PASS Phase 1 C Torture under ASan+UBSan ({dt:.2f}s)")
    for line in out.strip().splitlines():
        if "[PASS]" in line:
            print(f"  {line}")

    if not skip_tsan:
        tsan_bin = tmp / "test_hardening_phase1_tsan"
        run_checked(
            [
                "clang",
                "-O1",
                "-g",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsanitize=thread",
                "-fno-omit-frame-pointer",
                *c_sources,
                "-o",
                str(tsan_bin),
            ]
            + link_flags(),
            label="compile phase1 torture (TSan)",
        )
        env_tsan = os.environ.copy()
        env_tsan["TSAN_OPTIONS"] = "halt_on_error=1:second_deadlock_stack=1"
        out, _, dt = run_checked([str(tsan_bin)], env=env_tsan, label="run phase1 torture (TSan)")
        print(f"  PASS Phase 1 C Torture under TSan ({dt:.2f}s)\n")


def run_phase2_remediation_torture(tmp: Path, skip_tsan: bool):
    print("=== [5/5] Remediation Phase 2 C Adversarial Torture Suite (ASan+UBSan & TSan) ===")
    src = FUZZ_DIR / "test_remediation_phase2.c"
    c_sources = [str(src), str(RT_C), str(TLS_C), str(DB_C), str(CRYPTO_C), str(FFI_C), str(JIT_C)]

    asan_bin = tmp / "test_remediation_phase2_asan"
    run_checked(
        [
            "clang",
            "-O1",
            "-g",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
            "-fno-omit-frame-pointer",
            *c_sources,
            "-o",
            str(asan_bin),
        ]
        + link_flags(),
        label="compile phase2 torture (ASan+UBSan)",
    )
    env_asan = os.environ.copy()
    env_asan["ASAN_OPTIONS"] = "detect_leaks=0:abort_on_error=1:detect_stack_use_after_return=0"
    env_asan["UBSAN_OPTIONS"] = "print_stacktrace=1:halt_on_error=1"
    out, _, dt = run_checked([str(asan_bin)], env=env_asan, label="run phase2 torture (ASan+UBSan)")
    print(f"  PASS Phase 2 C Torture under ASan+UBSan ({dt:.2f}s)")
    for line in out.strip().splitlines():
        if "[PASS]" in line:
            print(f"  {line}")

    if not skip_tsan:
        tsan_bin = tmp / "test_remediation_phase2_tsan"
        run_checked(
            [
                "clang",
                "-O1",
                "-g",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsanitize=thread",
                "-fno-omit-frame-pointer",
                *c_sources,
                "-o",
                str(tsan_bin),
            ]
            + link_flags(),
            label="compile phase2 torture (TSan)",
        )
        env_tsan = os.environ.copy()
        env_tsan["TSAN_OPTIONS"] = "halt_on_error=1:second_deadlock_stack=1"
        out, _, dt = run_checked([str(tsan_bin)], env=env_tsan, label="run phase2 torture (TSan)")
        print(f"  PASS Phase 2 C Torture under TSan ({dt:.2f}s)\n")


def main():
    parser = argparse.ArgumentParser(description="Syntra Fuzzing, Sanitizer & Soak Suite")
    parser.add_argument("--fuzz-iters", type=int, default=50000, help="Mutated inputs per C fuzzer")
    parser.add_argument("--skip-tsan", action="store_true", help="Skip TSan step")
    args = parser.parse_args()

    if not shutil.which("clang"):
        print("ERROR: clang is required to run sanitizers and fuzzers", file=sys.stderr)
        sys.exit(1)

    with tempfile.TemporaryDirectory(prefix="syntra_p2_soak_fuzz_") as d:
        tmp = Path(d)
        run_asan_ubsan_fuzzers(tmp, args.fuzz_iters)
        if not args.skip_tsan:
            run_tsan_stress(tmp)
        run_zero_leak_soak(tmp)
        run_phase1_hardening_torture(tmp, args.skip_tsan)
        run_phase2_remediation_torture(tmp, args.skip_tsan)

    print("ALL FUZZING, SANITIZER, HARDENING, AND SOAK GATES PASSED.")


if __name__ == "__main__":
    main()
