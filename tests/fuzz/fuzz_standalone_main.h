#ifndef SYNTRA_FUZZ_STANDALONE_MAIN_H
#define SYNTRA_FUZZ_STANDALONE_MAIN_H

#ifdef SYNTRA_FUZZ_STANDALONE
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size);

static uint64_t syntra_fuzz_rng_state = UINT64_C(0x9E3779B97F4A7C15);

static inline uint64_t syntra_fuzz_next_u64(void) {
    uint64_t x = syntra_fuzz_rng_state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    syntra_fuzz_rng_state = x;
    return x;
}

static size_t syntra_fuzz_mutate(
    uint8_t* buf,
    size_t len,
    size_t max_len,
    const char* const* seeds,
    size_t seed_count
) {
    uint64_t r = syntra_fuzz_next_u64();
    unsigned op = (unsigned)(r & 7u);

    if (len == 0 || (op == 0 && seed_count > 0)) {
        const char* s = seeds[(size_t)(syntra_fuzz_next_u64() % seed_count)];
        size_t slen = strlen(s);
        if (slen > max_len) slen = max_len;
        memcpy(buf, s, slen);
        return slen;
    }

    if (op == 1) {
        // Flip random bit
        size_t pos = (size_t)(syntra_fuzz_next_u64() % len);
        buf[pos] ^= (uint8_t)(1u << (syntra_fuzz_next_u64() & 7u));
    } else if (op == 2) {
        // Overwrite with interesting boundary byte
        static const uint8_t interesting[] = {
            0x00, 0x01, 0x0A, 0x0D, 0x20, 0x22, 0x25, 0x2F, 0x5B, 0x5C, 0x5D,
            0x7B, 0x7D, 0x7F, 0x80, 0x81, 0x88, 0x89, 0x8A, 0xC0, 0xC2, 0xE0,
            0xED, 0xF0, 0xF4, 0xFE, 0xFF
        };
        size_t pos = (size_t)(syntra_fuzz_next_u64() % len);
        buf[pos] = interesting[(size_t)(syntra_fuzz_next_u64() % sizeof(interesting))];
    } else if (op == 3 && len < max_len) {
        // Insert byte
        size_t pos = (size_t)(syntra_fuzz_next_u64() % (len + 1));
        memmove(buf + pos + 1, buf + pos, len - pos);
        buf[pos] = (uint8_t)(syntra_fuzz_next_u64() & 0xFFu);
        len++;
    } else if (op == 4 && len > 1) {
        // Delete slice
        size_t pos = (size_t)(syntra_fuzz_next_u64() % len);
        size_t del = 1 + (size_t)(syntra_fuzz_next_u64() % (len - pos));
        if (del > 16) del = 16;
        memmove(buf + pos, buf + pos + del, len - (pos + del));
        len -= del;
    } else if (op == 5 && seed_count > 0) {
        // Splice a seed fragment into current buffer
        const char* s = seeds[(size_t)(syntra_fuzz_next_u64() % seed_count)];
        size_t slen = strlen(s);
        if (slen > 0) {
            size_t take = 1 + (size_t)(syntra_fuzz_next_u64() % slen);
            if (take > 64) take = 64;
            if (len + take <= max_len) {
                size_t pos = (size_t)(syntra_fuzz_next_u64() % (len + 1));
                memmove(buf + pos + take, buf + pos, len - pos);
                memcpy(buf + pos, s, take);
                len += take;
            }
        }
    } else if (op == 6) {
        // Randomize small chunk
        size_t new_len = (size_t)(syntra_fuzz_next_u64() % (max_len < 256 ? max_len : 256));
        for (size_t i = 0; i < new_len; i++) {
            buf[i] = (uint8_t)(syntra_fuzz_next_u64() & 0xFFu);
        }
        len = new_len;
    } else {
        // Duplicate a small substring (great for testing nesting & length bounds)
        if (len > 0 && len * 2 <= max_len) {
            size_t chunk = len > 32 ? 32 : len;
            memcpy(buf + len, buf, chunk);
            len += chunk;
        }
    }
    return len;
}

static int syntra_fuzz_run_standalone(
    const char* target_name,
    int argc,
    char** argv,
    const char* const* seeds,
    size_t seed_count
) {
    size_t iterations = 10000;
    uint64_t seed = UINT64_C(0x51A7A5EED2026);
    if (argc >= 2) {
        long long parsed = strtoll(argv[1], NULL, 10);
        if (parsed > 0) iterations = (size_t)parsed;
    }
    if (argc >= 3) {
        seed = (uint64_t)strtoull(argv[2], NULL, 10);
        if (seed == 0) seed = 1;
    }
    syntra_fuzz_rng_state = seed;

    // 1. Always execute all fixed seeds verbatim first
    for (size_t i = 0; i < seed_count; i++) {
        const uint8_t* s = (const uint8_t*)seeds[i];
        LLVMFuzzerTestOneInput(s, strlen(seeds[i]));
    }
    // Empty input edge case
    LLVMFuzzerTestOneInput((const uint8_t*)"", 0);

    // 2. Deterministic mutation campaign
    const size_t max_len = 2048;
    uint8_t* buf = (uint8_t*)malloc(max_len);
    if (!buf) return 1;
    size_t cur_len = 0;

    for (size_t iter = 0; iter < iterations; iter++) {
        if ((iter & 31u) == 0 && seed_count > 0) {
            const char* s = seeds[iter % seed_count];
            cur_len = strlen(s);
            if (cur_len > max_len) cur_len = max_len;
            memcpy(buf, s, cur_len);
        }
        cur_len = syntra_fuzz_mutate(buf, cur_len, max_len, seeds, seed_count);
        LLVMFuzzerTestOneInput(buf, cur_len);
    }

    free(buf);
    printf("[FUZZ OK] %s: %zu mutated inputs passed (seed=%llu)\n",
           target_name, iterations, (unsigned long long)seed);
    return 0;
}
#endif // SYNTRA_FUZZ_STANDALONE

#endif // SYNTRA_FUZZ_STANDALONE_MAIN_H
