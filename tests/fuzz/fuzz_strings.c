#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

int64_t syntra_str_len(const char* s);
int64_t syntra_str_char_code_at(const char* s, int64_t index);
char* syntra_str_char_at(const char* s, int64_t index);
char* syntra_str_slice(const char* s, int64_t start, int64_t end);
void* syntra_str_split(const char* s, const char* delim);
char* syntra_str_trim(const char* s);
char* syntra_str_to_upper(const char* s);
char* syntra_str_to_lower(const char* s);
char* syntra_str_replace(const char* s, const char* target, const char* repl);
char* syntra_concat_str_n(const char* const* parts, const int64_t* known_lens, int64_t count);
char* syntra_array_join(void* array_ptr, const char* sep);
char* syntra_crypto_sha256(const char* input);
int64_t syntra_str_to_int(const char* s);
void syntra_clear_error(void);
void syntra_gc_collect(void);
void syntra_gc_set_threshold(int64_t threshold_bytes);

static uint64_t g_str_fuzz_iters = 0;

int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    if (g_str_fuzz_iters == 0) {
        syntra_gc_set_threshold(128 * 1024);
    }
    g_str_fuzz_iters++;

    size_t capped = size > 1024 ? 1024 : size;
    char* s = (char*)malloc(capped + 1);
    if (!s) return 0;
    if (capped > 0) memcpy(s, data, capped);
    s[capped] = '\0';

    int64_t idx_a = (size >= 1) ? (int64_t)((int8_t)data[0]) : 0;
    int64_t idx_b = (size >= 2) ? (int64_t)((int8_t)data[1]) : 16;

    syntra_clear_error();
    int64_t len = syntra_str_len(s);
    (void)len;
    (void)syntra_str_char_code_at(s, idx_a);
    (void)syntra_str_char_at(s, idx_b);
    (void)syntra_str_slice(s, idx_a, idx_b);
    (void)syntra_str_slice(s, 0, len + 5);
    (void)syntra_str_trim(s);
    (void)syntra_str_to_upper(s);
    (void)syntra_str_to_lower(s);
    (void)syntra_str_to_int(s);
    (void)syntra_crypto_sha256(s);

    const char* delim = (size >= 3 && (data[2] & 1u)) ? "/" : ",";
    void* parts_arr = syntra_str_split(s, delim);
    if (parts_arr) {
        (void)syntra_array_join(parts_arr, "-");
    }

    if (capped < 256) {
        (void)syntra_str_replace(s, "a", "XY");
    }

    const char* cparts[3] = { "pre:", s, ":suf" };
    int64_t klens[3] = { (4 | ((int64_t)1 << 62)), -1, (4 | ((int64_t)1 << 62)) };
    (void)syntra_concat_str_n(cparts, klens, 3);

    syntra_clear_error();
    free(s);
    if ((g_str_fuzz_iters & 255u) == 0) {
        syntra_gc_collect();
    }
    return 0;
}

#ifdef SYNTRA_FUZZ_STANDALONE
#include "fuzz_standalone_main.h"

int main(int argc, char** argv) {
    static const char* const SEEDS[] = {
        "",
        "hello/world/syntra",
        "   trimmed   \t\r\n",
        "caf\xC3\xA9 na\xC3\xAFve \xC3\x9F \xF0\x9F\x9A\x80",
        "\xFF\xFE\xC0\xAF\xE0\x80\x80\xED\xA0\x80",
        "-9223372036854775808",
        "9223372036854775807",
        "a,b,c,d,e,f,g,h",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    };
    int rc = syntra_fuzz_run_standalone(
        "fuzz_strings",
        argc,
        argv,
        SEEDS,
        sizeof(SEEDS) / sizeof(SEEDS[0])
    );
    syntra_gc_collect();
    return rc;
}
#endif
