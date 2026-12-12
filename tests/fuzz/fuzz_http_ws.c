#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

#ifndef _WIN32
#include <sys/socket.h>
#include <unistd.h>
#endif

typedef struct {
    int fd;
    void* tls;
} fuzz_tcp_stream_t;

char* syntra_ws_compute_accept(const char* client_key);
char* syntra_tcp_read_ws_frame(void* stream_ptr);
int64_t syntra_tcp_write_ws_frame(void* stream_ptr, const char* data);
void syntra_clear_error(void);
void syntra_gc_collect(void);
void syntra_gc_set_threshold(int64_t threshold_bytes);

static uint64_t g_http_ws_fuzz_iters = 0;

int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    if (g_http_ws_fuzz_iters == 0) {
        syntra_gc_set_threshold(128 * 1024);
    }
    g_http_ws_fuzz_iters++;

    // 1. Fuzz WebSocket Sec-WebSocket-Accept computation on arbitrary client key strings
    size_t key_len = size > 256 ? 256 : size;
    char* key = (char*)malloc(key_len + 1);
    if (key) {
        if (key_len > 0) memcpy(key, data, key_len);
        key[key_len] = '\0';
        (void)syntra_ws_compute_accept(key);
        free(key);
    }

#ifndef _WIN32
    // 2. Fuzz syntra_tcp_read_ws_frame directly using a non-network local socketpair
    int fds[2] = { -1, -1 };
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, fds) == 0) {
        size_t wire_len = size > 2048 ? 2048 : size;
        if (wire_len > 0) {
            ssize_t w = send(fds[0], data, wire_len, 0);
            (void)w;
        }
        shutdown(fds[0], SHUT_WR);

        fuzz_tcp_stream_t stream;
        stream.fd = fds[1];
        stream.tls = NULL;
        (void)syntra_tcp_read_ws_frame(&stream);

        // Drain any pong/close response written back to fds[0]
        uint8_t sink[256];
        (void)recv(fds[0], sink, sizeof(sink), MSG_DONTWAIT);

        close(fds[0]);
        close(fds[1]);
    }
#endif

    syntra_clear_error();
    if ((g_http_ws_fuzz_iters & 255u) == 0) {
        syntra_gc_collect();
    }
    return 0;
}

#ifdef SYNTRA_FUZZ_STANDALONE
#include "fuzz_standalone_main.h"

int main(int argc, char** argv) {
    static const char* const SEEDS[] = {
        "dGhlIHNhbXBsZSBub25jZQ==",
        // Valid masked text frame: FIN=1, op=1, MASK=1, len=2, mask=0x11223344, payload="hi"^mask
        "\x81\x82\x11\x22\x33\x44\x79\x4B",
        // Masked Ping frame (op=9, len=0)
        "\x89\x80\x01\x02\x03\x04",
        // Masked Close frame with status 1000 (0x03E8)
        "\x88\x82\x00\x00\x00\x00\x03\xE8",
        // Masked Close frame with invalid status 1005
        "\x88\x82\x00\x00\x00\x00\x03\xED",
        // Truncated 16-bit extended length frame
        "\x81\xFE\x00\x7E",
        // Non-canonical 64-bit extended length frame
        "\x81\xFF\x80\x00\x00\x00\x00\x00\x00\x01",
        // Unmasked frame (must be rejected)
        "\x81\x02hi"
    };
    int rc = syntra_fuzz_run_standalone(
        "fuzz_http_ws",
        argc,
        argv,
        SEEDS,
        sizeof(SEEDS) / sizeof(SEEDS[0])
    );
    syntra_gc_collect();
    return rc;
}
#endif
