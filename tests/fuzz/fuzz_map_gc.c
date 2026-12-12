#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

void* syntra_alloc(int64_t size);
void* syntra_alloc_array(int64_t length);
int64_t syntra_array_push(void* array_ptr, int64_t val);
int64_t syntra_array_get_checked(void* array_ptr, int64_t index);
void syntra_array_set(void* array_ptr, int64_t index, int64_t val);
void* syntra_map_new(void);
void syntra_map_set(void* map_ptr, const char* key, int64_t val);
void syntra_map_set_string(void* map_ptr, const char* key, const char* value);
void syntra_map_set_string_slice(void* map_ptr, const char* key, const char* src, int64_t start, int64_t end);
char* syntra_map_get_string(void* map_ptr, const char* key);
int64_t syntra_map_has(void* map_ptr, const char* key);
int64_t syntra_map_remove(void* map_ptr, const char* key);
void syntra_map_clear(void* map_ptr);
char* syntra_concat_str_new(const char* a, const char* b);
void syntra_free(void* ptr);
void syntra_clear_error(void);
void syntra_gc_collect(void);
void syntra_gc_set_threshold(int64_t threshold_bytes);

static uint64_t g_map_gc_fuzz_iters = 0;

int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    if (g_map_gc_fuzz_iters == 0) {
        syntra_gc_set_threshold(64 * 1024);
    }
    g_map_gc_fuzz_iters++;

    void* maps[4] = { NULL, NULL, NULL, NULL };
    void* arrs[4] = { NULL, NULL, NULL, NULL };
    void* objs[4] = { NULL, NULL, NULL, NULL };
    char* strs[4] = { NULL, NULL, NULL, NULL };

    static const char* const KEYS[8] = {
        "k0", "k1", "user_id", "session", "long_key_exceeding_sso_threshold_0123456789",
        "path", "role", "meta"
    };
    static const char* const VALS[4] = {
        "short",
        "medium_value_1234567890",
        "long_value_that_exceeds_32_byte_inline_sso_storage_buffer_completely",
        "/api/v1/organizations/acme/teams/core"
    };

    size_t steps = size > 128 ? 128 : size;
    for (size_t i = 0; i < steps; i++) {
        uint8_t op = data[i];
        unsigned slot = (op >> 4) & 3u;
        unsigned kidx = (op >> 2) & 7u;
        switch (op & 15u) {
            case 0:
                maps[slot] = syntra_map_new();
                break;
            case 1:
                if (maps[slot]) {
                    syntra_map_set_string(maps[slot], KEYS[kidx], VALS[i & 3u]);
                }
                break;
            case 2:
                if (maps[slot]) {
                    syntra_map_set_string_slice(
                        maps[slot],
                        KEYS[kidx],
                        VALS[3],
                        (int64_t)(i & 15u),
                        (int64_t)((i & 15u) + 12u)
                    );
                }
                break;
            case 3:
                if (maps[slot]) {
                    if (syntra_map_has(maps[slot], KEYS[kidx])) {
                        strs[slot] = syntra_map_get_string(maps[slot], KEYS[kidx]);
                    }
                }
                break;
            case 4:
                if (maps[slot]) {
                    (void)syntra_map_remove(maps[slot], KEYS[kidx]);
                }
                break;
            case 5:
                if (maps[slot]) {
                    syntra_map_clear(maps[slot]);
                }
                break;
            case 6:
                if (maps[slot]) {
                    syntra_free(maps[slot]);
                    maps[slot] = NULL;
                }
                break;
            case 7:
                arrs[slot] = syntra_alloc_array(0);
                break;
            case 8:
                if (arrs[slot]) {
                    (void)syntra_array_push(arrs[slot], (int64_t)(i * 17));
                }
                break;
            case 9:
                if (arrs[slot]) {
                    (void)syntra_array_get_checked(arrs[slot], (int64_t)(i & 7u));
                }
                break;
            case 10:
                if (arrs[slot]) {
                    syntra_array_set(arrs[slot], (int64_t)(i & 3u), (int64_t)i);
                }
                break;
            case 11:
                objs[slot] = syntra_alloc(64);
                if (objs[slot]) {
                    ((int64_t*)objs[slot])[0] = (int64_t)strs[slot];
                    ((int64_t*)objs[slot])[1] = (int64_t)maps[slot];
                }
                break;
            case 12:
                strs[slot] = syntra_concat_str_new(VALS[i & 3u], KEYS[kidx]);
                break;
            case 13:
                if (strs[slot]) {
                    syntra_free(strs[slot]);
                    strs[slot] = NULL;
                }
                break;
            case 14:
                if (objs[slot]) {
                    syntra_free(objs[slot]);
                    objs[slot] = NULL;
                }
                break;
            case 15:
                syntra_gc_collect();
                break;
        }
        syntra_clear_error();
    }

    if ((g_map_gc_fuzz_iters & 63u) == 0) {
        syntra_gc_collect();
    }
    return 0;
}

#ifdef SYNTRA_FUZZ_STANDALONE
#include "fuzz_standalone_main.h"

int main(int argc, char** argv) {
    static const char* const SEEDS[] = {
        "\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0A\x0B\x0C\x0D\x0E\x0F",
        "\x00\x01\x10\x11\x20\x22\x30\x31\x0F\x03\x13\x23\x33\x06\x16\x26\x36",
        "\x0C\x1C\x2C\x3C\x0B\x1B\x0F\x0D\x1D\x0E\x0F",
        "\x07\x08\x08\x08\x09\x0A\x0F\x08\x09"
    };
    int rc = syntra_fuzz_run_standalone(
        "fuzz_map_gc",
        argc,
        argv,
        SEEDS,
        sizeof(SEEDS) / sizeof(SEEDS[0])
    );
    syntra_gc_collect();
    return rc;
}
#endif
