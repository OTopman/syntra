#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

void* syntra_json_parse(const char* json_str);
char* syntra_json_stringify(void* map_ptr);
char* syntra_json_stringify_str(const char* s);
void syntra_clear_error(void);
void syntra_gc_collect(void);
void syntra_gc_set_threshold(int64_t threshold_bytes);

static uint64_t g_json_fuzz_iters = 0;

int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    if (g_json_fuzz_iters == 0) {
        syntra_gc_set_threshold(128 * 1024);
    }
    g_json_fuzz_iters++;

    size_t capped = size > 4096 ? 4096 : size;
    char* input = (char*)malloc(capped + 1);
    if (!input) return 0;
    if (capped > 0) memcpy(input, data, capped);
    input[capped] = '\0';

    syntra_clear_error();
    void* parsed = syntra_json_parse(input);
    if (parsed) {
        char* out = syntra_json_stringify(parsed);
        (void)out;
    }
    syntra_clear_error();

    char* quoted = syntra_json_stringify_str(input);
    (void)quoted;
    syntra_clear_error();

    free(input);
    if ((g_json_fuzz_iters & 255u) == 0) {
        syntra_gc_collect();
    }
    return 0;
}

#ifdef SYNTRA_FUZZ_STANDALONE
#include "fuzz_standalone_main.h"

int main(int argc, char** argv) {
    static const char* const SEEDS[] = {
        "{}",
        "{\"a\":1,\"b\":\"hello\",\"c\":true,\"d\":null,\"e\":[1,2,3]}",
        "{\"nested\":{\"x\":[{\"y\":-1.5e+20},{\"z\":\"\\u0041\\uD83D\\uDE00\"}]}}",
        "{\"bad_surrogate\":\"\\uD800\"}",
        "{\"dup\":1,\"dup\":2,\"esc\":\"\\\"\\\\\\n\\r\\t\\b\\f\"}",
        "[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]",
        "{\"overflow\":9999999999999999999999999999999999999999}",
        "{\"unterminated\":\"abc",
        "{\"trailing\":123}garbage",
        "\"just a string\"",
        "null",
        "true",
        "-0.0"
    };
    int rc = syntra_fuzz_run_standalone(
        "fuzz_json",
        argc,
        argv,
        SEEDS,
        sizeof(SEEDS) / sizeof(SEEDS[0])
    );
    syntra_gc_collect();
    return rc;
}
#endif
