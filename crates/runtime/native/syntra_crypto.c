/*
 * Syntra Native Cryptographic Module (syntra_crypto.c)
 *
 * Self-contained, zero-external-dependency, constant-time C11 cryptography:
 *  - Secure memory zeroization (syntra_crypto_zeroize_buf)
 *  - Constant-time equality & branchless select
 *  - SHA-256 & SHA-512 (FIPS 180-4)
 *  - HMAC-SHA256 (RFC 2104), PBKDF2-HMAC-SHA256 (RFC 2898/6070), HKDF-SHA256 (RFC 5869)
 *  - ChaCha20-Poly1305 AEAD (RFC 8439)
 *  - Constant-time bitsliced AES-256-GCM AEAD (NIST SP 800-38D, zero S-box tables)
 *  - Constant-time Ed25519 Digital Signatures (RFC 8032, canonical S < L)
 *
 * Linked identically into both the Rust interpreter (via build.rs) and
 * native AOT binaries (Cranelift & LLVM -O3 ThinLTO) for bit-for-bit parity.
 */

#include <stdint.h>
#include <stddef.h>
#include <string.h>

#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#elif defined(__APPLE__)
#include <string.h>
#endif

/* ============================================================================
 * 1. Secure Zeroize & Constant-Time Primitives
 * ============================================================================ */

void syntra_crypto_zeroize_buf(void* ptr, size_t len) {
    if (!ptr || len == 0) {
        return;
    }
#if defined(_WIN32)
    SecureZeroMemory(ptr, len);
#else
    volatile uint8_t* p = (volatile uint8_t*)ptr;
    for (size_t i = 0; i < len; i++) {
        p[i] = 0;
    }
#if defined(__GNUC__) || defined(__clang__)
    __asm__ __volatile__("" : : "r"(ptr) : "memory");
#endif
#endif
}

int syntra_crypto_ct_memeq(
    const uint8_t* a,
    size_t a_len,
    const uint8_t* b,
    size_t b_len
) {
    if (!a || !b) {
        return (a_len == 0 && b_len == 0) ? 1 : 0;
    }
    size_t n = (a_len < b_len) ? a_len : b_len;
    volatile uint8_t diff = (a_len == b_len) ? 0u : 1u;
    for (size_t i = 0; i < n; i++) {
        diff |= (uint8_t)(a[i] ^ b[i]);
    }
    uint32_t d = (uint32_t)diff;
    uint32_t is_zero = ((d | (0u - d)) >> 31) ^ 1u;
    return (int)is_zero;
}

int64_t syntra_crypto_ct_select_i64(int64_t cond, int64_t if_true, int64_t if_false) {
    uint64_t u = (uint64_t)cond;
    uint64_t nz = (u | (0ull - u)) >> 63;
    uint64_t mask = 0ull - nz;
    uint64_t res = ((uint64_t)if_true & mask) | ((uint64_t)if_false & ~mask);
    return (int64_t)res;
}

static inline uint32_t sc_load32_be(const uint8_t* p) {
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) |
           ((uint32_t)p[2] << 8)  | ((uint32_t)p[3]);
}

static inline void sc_store32_be(uint8_t* p, uint32_t v) {
    p[0] = (uint8_t)(v >> 24);
    p[1] = (uint8_t)(v >> 16);
    p[2] = (uint8_t)(v >> 8);
    p[3] = (uint8_t)(v);
}

static inline uint32_t sc_load32_le(const uint8_t* p) {
    return ((uint32_t)p[0])       | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static inline void sc_store32_le(uint8_t* p, uint32_t v) {
    p[0] = (uint8_t)(v);
    p[1] = (uint8_t)(v >> 8);
    p[2] = (uint8_t)(v >> 16);
    p[3] = (uint8_t)(v >> 24);
}

static inline uint64_t sc_load64_be(const uint8_t* p) {
    return ((uint64_t)p[0] << 56) | ((uint64_t)p[1] << 48) |
           ((uint64_t)p[2] << 40) | ((uint64_t)p[3] << 32) |
           ((uint64_t)p[4] << 24) | ((uint64_t)p[5] << 16) |
           ((uint64_t)p[6] << 8)  | ((uint64_t)p[7]);
}

static inline void sc_store64_be(uint8_t* p, uint64_t v) {
    p[0] = (uint8_t)(v >> 56);
    p[1] = (uint8_t)(v >> 48);
    p[2] = (uint8_t)(v >> 40);
    p[3] = (uint8_t)(v >> 32);
    p[4] = (uint8_t)(v >> 24);
    p[5] = (uint8_t)(v >> 16);
    p[6] = (uint8_t)(v >> 8);
    p[7] = (uint8_t)(v);
}

static inline void sc_store64_le(uint8_t* p, uint64_t v) {
    p[0] = (uint8_t)(v);
    p[1] = (uint8_t)(v >> 8);
    p[2] = (uint8_t)(v >> 16);
    p[3] = (uint8_t)(v >> 24);
    p[4] = (uint8_t)(v >> 32);
    p[5] = (uint8_t)(v >> 40);
    p[6] = (uint8_t)(v >> 48);
    p[7] = (uint8_t)(v >> 56);
}

static inline uint32_t sc_rotr32(uint32_t x, uint32_t n) {
    return (x >> n) | (x << (32u - n));
}

static inline uint32_t sc_rotl32(uint32_t x, uint32_t n) {
    return (x << n) | (x >> (32u - n));
}

static inline uint64_t sc_rotr64(uint64_t x, uint32_t n) {
    return (x >> n) | (x << (64u - n));
}

/* ============================================================================
 * 2. SHA-256 (FIPS 180-4)
 * ============================================================================ */

typedef struct {
    uint32_t h[8];
    uint8_t buf[64];
    size_t buf_len;
    uint64_t total_bytes;
} sc_sha256_ctx_t;

static const uint32_t SC_SHA256_K[64] = {
    0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u,
    0x3956c25bu, 0x59f111f1u, 0x923f82a4u, 0xab1c5ed5u,
    0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u,
    0x72be5d74u, 0x80deb1feu, 0x9bdc06a7u, 0xc19bf174u,
    0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu,
    0x2de92c6fu, 0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau,
    0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u,
    0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u,
    0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu, 0x53380d13u,
    0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u,
    0xa2bfe8a1u, 0xa81a664bu, 0xc24b8b70u, 0xc76c51a3u,
    0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u,
    0x19a4c116u, 0x1e376c08u, 0x2748774cu, 0x34b0bcb5u,
    0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,
    0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u,
    0x90befffau, 0xa4506cebu, 0xbef9a3f7u, 0xc67178f2u
};

static void sc_sha256_compress(uint32_t h[8], const uint8_t block[64]) {
    uint32_t w[64];
    for (int i = 0; i < 16; i++) {
        w[i] = sc_load32_be(block + (size_t)i * 4u);
    }
    for (int i = 16; i < 64; i++) {
        uint32_t s0 = sc_rotr32(w[i - 15], 7) ^ sc_rotr32(w[i - 15], 18) ^ (w[i - 15] >> 3);
        uint32_t s1 = sc_rotr32(w[i - 2], 17) ^ sc_rotr32(w[i - 2], 19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }

    uint32_t a = h[0], b = h[1], c = h[2], d = h[3];
    uint32_t e = h[4], f = h[5], g = h[6], hh = h[7];

    for (int i = 0; i < 64; i++) {
        uint32_t S1 = sc_rotr32(e, 6) ^ sc_rotr32(e, 11) ^ sc_rotr32(e, 25);
        uint32_t ch = (e & f) ^ ((~e) & g);
        uint32_t temp1 = hh + S1 + ch + SC_SHA256_K[i] + w[i];
        uint32_t S0 = sc_rotr32(a, 2) ^ sc_rotr32(a, 13) ^ sc_rotr32(a, 22);
        uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint32_t temp2 = S0 + maj;

        hh = g;
        g = f;
        f = e;
        e = d + temp1;
        d = c;
        c = b;
        b = a;
        a = temp1 + temp2;
    }

    h[0] += a; h[1] += b; h[2] += c; h[3] += d;
    h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
    syntra_crypto_zeroize_buf(w, sizeof(w));
}

static void sc_sha256_init(sc_sha256_ctx_t* ctx) {
    ctx->h[0] = 0x6a09e667u; ctx->h[1] = 0xbb67ae85u;
    ctx->h[2] = 0x3c6ef372u; ctx->h[3] = 0xa54ff53au;
    ctx->h[4] = 0x510e527fu; ctx->h[5] = 0x9b05688cu;
    ctx->h[6] = 0x1f83d9abu; ctx->h[7] = 0x5be0cd19u;
    ctx->buf_len = 0;
    ctx->total_bytes = 0;
}

static void sc_sha256_update(sc_sha256_ctx_t* ctx, const uint8_t* data, size_t len) {
    if (!data || len == 0) return;
    ctx->total_bytes += (uint64_t)len;
    size_t off = 0;
    if (ctx->buf_len > 0) {
        size_t take = 64u - ctx->buf_len;
        if (take > len) take = len;
        memcpy(ctx->buf + ctx->buf_len, data, take);
        ctx->buf_len += take;
        off += take;
        if (ctx->buf_len == 64u) {
            sc_sha256_compress(ctx->h, ctx->buf);
            ctx->buf_len = 0;
        }
    }
    while (off + 64u <= len) {
        sc_sha256_compress(ctx->h, data + off);
        off += 64u;
    }
    if (off < len) {
        ctx->buf_len = len - off;
        memcpy(ctx->buf, data + off, ctx->buf_len);
    }
}

static void sc_sha256_final(sc_sha256_ctx_t* ctx, uint8_t out[32]) {
    uint64_t total_bits = ctx->total_bytes * 8ull;
    ctx->buf[ctx->buf_len++] = 0x80u;
    if (ctx->buf_len > 56u) {
        memset(ctx->buf + ctx->buf_len, 0, 64u - ctx->buf_len);
        sc_sha256_compress(ctx->h, ctx->buf);
        ctx->buf_len = 0;
    }
    memset(ctx->buf + ctx->buf_len, 0, 56u - ctx->buf_len);
    sc_store64_be(ctx->buf + 56u, total_bits);
    sc_sha256_compress(ctx->h, ctx->buf);
    for (int i = 0; i < 8; i++) {
        sc_store32_be(out + (size_t)i * 4u, ctx->h[i]);
    }
    syntra_crypto_zeroize_buf(ctx, sizeof(*ctx));
}

void syntra_crypto_sha256_raw(const uint8_t* data, size_t len, uint8_t out32[32]) {
    sc_sha256_ctx_t ctx;
    sc_sha256_init(&ctx);
    sc_sha256_update(&ctx, data, len);
    sc_sha256_final(&ctx, out32);
}

/* ============================================================================
 * 3. SHA-512 (FIPS 180-4)
 * ============================================================================ */

typedef struct {
    uint64_t h[8];
    uint8_t buf[128];
    size_t buf_len;
    uint64_t total_lo;
    uint64_t total_hi;
} sc_sha512_ctx_t;

static const uint64_t SC_SHA512_K[80] = {
    0x428a2f98d728ae22ull, 0x7137449123ef65cdull, 0xb5c0fbcfec4d3b2full, 0xe9b5dba58189dbbcull,
    0x3956c25bf348b538ull, 0x59f111f1b605d019ull, 0x923f82a4af194f9bull, 0xab1c5ed5da6d8118ull,
    0xd807aa98a3030242ull, 0x12835b0145706fbeull, 0x243185be4ee4b28cull, 0x550c7dc3d5ffb4e2ull,
    0x72be5d74f27b896full, 0x80deb1fe3b1696b1ull, 0x9bdc06a725c71235ull, 0xc19bf174cf692694ull,
    0xe49b69c19ef14ad2ull, 0xefbe4786384f25e3ull, 0x0fc19dc68b8cd5b5ull, 0x240ca1cc77ac9c65ull,
    0x2de92c6f592b0275ull, 0x4a7484aa6ea6e483ull, 0x5cb0a9dcbd41fbd4ull, 0x76f988da831153b5ull,
    0x983e5152ee66dfabull, 0xa831c66d2db43210ull, 0xb00327c898fb213full, 0xbf597fc7beef0ee4ull,
    0xc6e00bf33da88fc2ull, 0xd5a79147930aa725ull, 0x06ca6351e003826full, 0x142929670a0e6e70ull,
    0x27b70a8546d22ffcull, 0x2e1b21385c26c926ull, 0x4d2c6dfc5ac42aedull, 0x53380d139d95b3dfull,
    0x650a73548baf63deull, 0x766a0abb3c77b2a8ull, 0x81c2c92e47edaee6ull, 0x92722c851482353bull,
    0xa2bfe8a14cf10364ull, 0xa81a664bbc423001ull, 0xc24b8b70d0f89791ull, 0xc76c51a30654be30ull,
    0xd192e819d6ef5218ull, 0xd69906245565a910ull, 0xf40e35855771202aull, 0x106aa07032bbd1b8ull,
    0x19a4c116b8d2d0c8ull, 0x1e376c085141ab53ull, 0x2748774cdf8eeb99ull, 0x34b0bcb5e19b48a8ull,
    0x391c0cb3c5c95a63ull, 0x4ed8aa4ae3418acbull, 0x5b9cca4f7763e373ull, 0x682e6ff3d6b2b8a3ull,
    0x748f82ee5defb2fcull, 0x78a5636f43172f60ull, 0x84c87814a1f0ab72ull, 0x8cc702081a6439ecull,
    0x90befffa23631e28ull, 0xa4506cebde82bde9ull, 0xbef9a3f7b2c67915ull, 0xc67178f2e372532bull,
    0xca273eceea26619cull, 0xd186b8c721c0c207ull, 0xeada7dd6cde0eb1eull, 0xf57d4f7fee6ed178ull,
    0x06f067aa72176fbaull, 0x0a637dc5a2c898a6ull, 0x113f9804bef90daeull, 0x1b710b35131c471bull,
    0x28db77f523047d84ull, 0x32caab7b40c72493ull, 0x3c9ebe0a15c9bebcull, 0x431d67c49c100d4cull,
    0x4cc5d4becb3e42b6ull, 0x597f299cfc657e2aull, 0x5fcb6fab3ad6faecull, 0x6c44198c4a475817ull
};

static void sc_sha512_compress(uint64_t h[8], const uint8_t block[128]) {
    uint64_t w[80];
    for (int i = 0; i < 16; i++) {
        w[i] = sc_load64_be(block + (size_t)i * 8u);
    }
    for (int i = 16; i < 80; i++) {
        uint64_t s0 = sc_rotr64(w[i - 15], 1) ^ sc_rotr64(w[i - 15], 8) ^ (w[i - 15] >> 7);
        uint64_t s1 = sc_rotr64(w[i - 2], 19) ^ sc_rotr64(w[i - 2], 61) ^ (w[i - 2] >> 6);
        w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }

    uint64_t a = h[0], b = h[1], c = h[2], d = h[3];
    uint64_t e = h[4], f = h[5], g = h[6], hh = h[7];

    for (int i = 0; i < 80; i++) {
        uint64_t S1 = sc_rotr64(e, 14) ^ sc_rotr64(e, 18) ^ sc_rotr64(e, 41);
        uint64_t ch = (e & f) ^ ((~e) & g);
        uint64_t temp1 = hh + S1 + ch + SC_SHA512_K[i] + w[i];
        uint64_t S0 = sc_rotr64(a, 28) ^ sc_rotr64(a, 34) ^ sc_rotr64(a, 39);
        uint64_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint64_t temp2 = S0 + maj;

        hh = g; g = f; f = e; e = d + temp1;
        d = c; c = b; b = a; a = temp1 + temp2;
    }

    h[0] += a; h[1] += b; h[2] += c; h[3] += d;
    h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
    syntra_crypto_zeroize_buf(w, sizeof(w));
}

static void sc_sha512_init(sc_sha512_ctx_t* ctx) {
    ctx->h[0] = 0x6a09e667f3bcc908ull; ctx->h[1] = 0xbb67ae8584caa73bull;
    ctx->h[2] = 0x3c6ef372fe94f82bull; ctx->h[3] = 0xa54ff53a5f1d36f1ull;
    ctx->h[4] = 0x510e527fade682d1ull; ctx->h[5] = 0x9b05688c2b3e6c1full;
    ctx->h[6] = 0x1f83d9abfb41bd6bull; ctx->h[7] = 0x5be0cd19137e2179ull;
    ctx->buf_len = 0;
    ctx->total_lo = 0;
    ctx->total_hi = 0;
}

static void sc_sha512_update(sc_sha512_ctx_t* ctx, const uint8_t* data, size_t len) {
    if (!data || len == 0) return;
    uint64_t prev = ctx->total_lo;
    ctx->total_lo += (uint64_t)len;
    if (ctx->total_lo < prev) ctx->total_hi += 1ull;

    size_t off = 0;
    if (ctx->buf_len > 0) {
        size_t take = 128u - ctx->buf_len;
        if (take > len) take = len;
        memcpy(ctx->buf + ctx->buf_len, data, take);
        ctx->buf_len += take;
        off += take;
        if (ctx->buf_len == 128u) {
            sc_sha512_compress(ctx->h, ctx->buf);
            ctx->buf_len = 0;
        }
    }
    while (off + 128u <= len) {
        sc_sha512_compress(ctx->h, data + off);
        off += 128u;
    }
    if (off < len) {
        ctx->buf_len = len - off;
        memcpy(ctx->buf, data + off, ctx->buf_len);
    }
}

static void sc_sha512_final(sc_sha512_ctx_t* ctx, uint8_t out[64]) {
    uint64_t bits_hi = (ctx->total_hi << 3) | (ctx->total_lo >> 61);
    uint64_t bits_lo = ctx->total_lo << 3;
    ctx->buf[ctx->buf_len++] = 0x80u;
    if (ctx->buf_len > 112u) {
        memset(ctx->buf + ctx->buf_len, 0, 128u - ctx->buf_len);
        sc_sha512_compress(ctx->h, ctx->buf);
        ctx->buf_len = 0;
    }
    memset(ctx->buf + ctx->buf_len, 0, 112u - ctx->buf_len);
    sc_store64_be(ctx->buf + 112u, bits_hi);
    sc_store64_be(ctx->buf + 120u, bits_lo);
    sc_sha512_compress(ctx->h, ctx->buf);
    for (int i = 0; i < 8; i++) {
        sc_store64_be(out + (size_t)i * 8u, ctx->h[i]);
    }
    syntra_crypto_zeroize_buf(ctx, sizeof(*ctx));
}

void syntra_crypto_sha512_raw(const uint8_t* data, size_t len, uint8_t out64[64]) {
    sc_sha512_ctx_t ctx;
    sc_sha512_init(&ctx);
    sc_sha512_update(&ctx, data, len);
    sc_sha512_final(&ctx, out64);
}

/* ============================================================================
 * 4. HMAC-SHA256, PBKDF2-HMAC-SHA256 & HKDF-SHA256
 * ============================================================================ */

static void sc_hmac_sha256_init_key(
    sc_sha256_ctx_t* ipad_ctx,
    sc_sha256_ctx_t* opad_ctx,
    const uint8_t* key,
    size_t key_len
) {
    uint8_t kblock[64];
    memset(kblock, 0, sizeof(kblock));
    if (key && key_len > 64u) {
        syntra_crypto_sha256_raw(key, key_len, kblock);
    } else if (key && key_len > 0) {
        memcpy(kblock, key, key_len);
    }

    uint8_t ipad[64];
    uint8_t opad[64];
    for (int i = 0; i < 64; i++) {
        ipad[i] = (uint8_t)(kblock[i] ^ 0x36u);
        opad[i] = (uint8_t)(kblock[i] ^ 0x5cu);
    }
    sc_sha256_init(ipad_ctx);
    sc_sha256_update(ipad_ctx, ipad, 64u);
    sc_sha256_init(opad_ctx);
    sc_sha256_update(opad_ctx, opad, 64u);

    syntra_crypto_zeroize_buf(kblock, sizeof(kblock));
    syntra_crypto_zeroize_buf(ipad, sizeof(ipad));
    syntra_crypto_zeroize_buf(opad, sizeof(opad));
}

void syntra_crypto_hmac_sha256_raw(
    const uint8_t* key,
    size_t key_len,
    const uint8_t* msg,
    size_t msg_len,
    uint8_t out32[32]
) {
    sc_sha256_ctx_t ipad_ctx, opad_ctx;
    sc_hmac_sha256_init_key(&ipad_ctx, &opad_ctx, key, key_len);
    sc_sha256_update(&ipad_ctx, msg, msg_len);
    uint8_t inner[32];
    sc_sha256_final(&ipad_ctx, inner);
    sc_sha256_update(&opad_ctx, inner, 32u);
    sc_sha256_final(&opad_ctx, out32);
    syntra_crypto_zeroize_buf(inner, sizeof(inner));
}

int syntra_crypto_pbkdf2_hmac_sha256_raw(
    const uint8_t* password,
    size_t password_len,
    const uint8_t* salt,
    size_t salt_len,
    uint32_t iterations,
    uint8_t* out,
    size_t dk_len
) {
    if (iterations == 0 || iterations > 10000000u || dk_len == 0 || dk_len > 1048576u || !out) {
        return -1;
    }
    sc_sha256_ctx_t base_ipad, base_opad;
    sc_hmac_sha256_init_key(&base_ipad, &base_opad, password, password_len);

    size_t blocks = (dk_len + 31u) / 32u;
    size_t written = 0;
    uint8_t u[32];
    uint8_t t[32];
    uint8_t inner[32];

    for (size_t b = 1; b <= blocks; b++) {
        uint8_t be_idx[4];
        sc_store32_be(be_idx, (uint32_t)b);

        sc_sha256_ctx_t ictx = base_ipad;
        sc_sha256_ctx_t octx = base_opad;
        sc_sha256_update(&ictx, salt, salt_len);
        sc_sha256_update(&ictx, be_idx, 4u);
        sc_sha256_final(&ictx, inner);
        sc_sha256_update(&octx, inner, 32u);
        sc_sha256_final(&octx, u);
        memcpy(t, u, 32u);

        for (uint32_t it = 1; it < iterations; it++) {
            ictx = base_ipad;
            octx = base_opad;
            sc_sha256_update(&ictx, u, 32u);
            sc_sha256_final(&ictx, inner);
            sc_sha256_update(&octx, inner, 32u);
            sc_sha256_final(&octx, u);
            for (int k = 0; k < 32; k++) {
                t[k] ^= u[k];
            }
        }

        size_t take = dk_len - written;
        if (take > 32u) take = 32u;
        memcpy(out + written, t, take);
        written += take;
    }

    syntra_crypto_zeroize_buf(&base_ipad, sizeof(base_ipad));
    syntra_crypto_zeroize_buf(&base_opad, sizeof(base_opad));
    syntra_crypto_zeroize_buf(u, sizeof(u));
    syntra_crypto_zeroize_buf(t, sizeof(t));
    syntra_crypto_zeroize_buf(inner, sizeof(inner));
    return 0;
}

void syntra_crypto_hkdf_extract_raw(
    const uint8_t* salt,
    size_t salt_len,
    const uint8_t* ikm,
    size_t ikm_len,
    uint8_t prk32[32]
) {
    static const uint8_t zero_salt[32] = {0};
    if (!salt || salt_len == 0) {
        syntra_crypto_hmac_sha256_raw(zero_salt, 32u, ikm, ikm_len, prk32);
    } else {
        syntra_crypto_hmac_sha256_raw(salt, salt_len, ikm, ikm_len, prk32);
    }
}

int syntra_crypto_hkdf_expand_raw(
    const uint8_t* prk,
    size_t prk_len,
    const uint8_t* info,
    size_t info_len,
    uint8_t* okm,
    size_t okm_len
) {
    if (!prk || prk_len < 32u || !okm || okm_len == 0 || okm_len > 255u * 32u) {
        return -1;
    }
    sc_sha256_ctx_t base_ipad, base_opad;
    sc_hmac_sha256_init_key(&base_ipad, &base_opad, prk, prk_len);

    uint8_t prev[32];
    uint8_t inner[32];
    size_t prev_len = 0;
    size_t written = 0;
    uint8_t counter = 1u;

    while (written < okm_len) {
        sc_sha256_ctx_t ictx = base_ipad;
        sc_sha256_ctx_t octx = base_opad;
        if (prev_len > 0) {
            sc_sha256_update(&ictx, prev, prev_len);
        }
        if (info && info_len > 0) {
            sc_sha256_update(&ictx, info, info_len);
        }
        sc_sha256_update(&ictx, &counter, 1u);
        sc_sha256_final(&ictx, inner);
        sc_sha256_update(&octx, inner, 32u);
        sc_sha256_final(&octx, prev);
        prev_len = 32u;

        size_t take = okm_len - written;
        if (take > 32u) take = 32u;
        memcpy(okm + written, prev, take);
        written += take;
        counter++;
    }

    syntra_crypto_zeroize_buf(&base_ipad, sizeof(base_ipad));
    syntra_crypto_zeroize_buf(&base_opad, sizeof(base_opad));
    syntra_crypto_zeroize_buf(prev, sizeof(prev));
    syntra_crypto_zeroize_buf(inner, sizeof(inner));
    return 0;
}

/* ============================================================================
 * 5. ChaCha20-Poly1305 AEAD (RFC 8439)
 * ============================================================================ */

#define SC_CHACHA_QR(a, b, c, d) \
    do {                         \
        a += b; d ^= a; d = sc_rotl32(d, 16); \
        c += d; b ^= c; b = sc_rotl32(b, 12); \
        a += b; d ^= a; d = sc_rotl32(d, 8);  \
        c += d; b ^= c; b = sc_rotl32(b, 7);  \
    } while (0)

static void sc_chacha20_block(
    const uint8_t key[32],
    uint32_t counter,
    const uint8_t nonce[12],
    uint8_t out[64]
) {
    uint32_t st[16];
    st[0]  = 0x61707865u; st[1]  = 0x3320646eu;
    st[2]  = 0x79622d32u; st[3]  = 0x6b206574u;
    st[4]  = sc_load32_le(key + 0);  st[5]  = sc_load32_le(key + 4);
    st[6]  = sc_load32_le(key + 8);  st[7]  = sc_load32_le(key + 12);
    st[8]  = sc_load32_le(key + 16); st[9]  = sc_load32_le(key + 20);
    st[10] = sc_load32_le(key + 24); st[11] = sc_load32_le(key + 28);
    st[12] = counter;
    st[13] = sc_load32_le(nonce + 0);
    st[14] = sc_load32_le(nonce + 4);
    st[15] = sc_load32_le(nonce + 8);

    uint32_t x[16];
    memcpy(x, st, sizeof(st));
    for (int i = 0; i < 10; i++) {
        SC_CHACHA_QR(x[0], x[4], x[8],  x[12]);
        SC_CHACHA_QR(x[1], x[5], x[9],  x[13]);
        SC_CHACHA_QR(x[2], x[6], x[10], x[14]);
        SC_CHACHA_QR(x[3], x[7], x[11], x[15]);
        SC_CHACHA_QR(x[0], x[5], x[10], x[15]);
        SC_CHACHA_QR(x[1], x[6], x[11], x[12]);
        SC_CHACHA_QR(x[2], x[7], x[8],  x[13]);
        SC_CHACHA_QR(x[3], x[4], x[9],  x[14]);
    }
    for (int i = 0; i < 16; i++) {
        sc_store32_le(out + (size_t)i * 4u, x[i] + st[i]);
    }
    syntra_crypto_zeroize_buf(st, sizeof(st));
    syntra_crypto_zeroize_buf(x, sizeof(x));
}

static void sc_chacha20_xor(
    const uint8_t key[32],
    uint32_t counter,
    const uint8_t nonce[12],
    const uint8_t* in,
    uint8_t* out,
    size_t len
) {
    uint8_t ks[64];
    size_t off = 0;
    while (off < len) {
        sc_chacha20_block(key, counter, nonce, ks);
        counter++;
        size_t take = len - off;
        if (take > 64u) take = 64u;
        for (size_t i = 0; i < take; i++) {
            out[off + i] = (uint8_t)(in[off + i] ^ ks[i]);
        }
        off += take;
    }
    syntra_crypto_zeroize_buf(ks, sizeof(ks));
}

/* Poly1305 (RFC 8439, constant-time 26-bit limbs) */
typedef struct {
    uint32_t r[5];
    uint32_t h[5];
    uint32_t pad[4];
    uint8_t buf[16];
    size_t buf_len;
} sc_poly1305_ctx_t;

static void sc_poly1305_init(sc_poly1305_ctx_t* st, const uint8_t key[32]) {
    st->r[0] = (sc_load32_le(key + 0)) & 0x3ffffffu;
    st->r[1] = (sc_load32_le(key + 3) >> 2) & 0x3ffff03u;
    st->r[2] = (sc_load32_le(key + 6) >> 4) & 0x3ffc0ffu;
    st->r[3] = (sc_load32_le(key + 9) >> 6) & 0x3f03fffu;
    st->r[4] = (sc_load32_le(key + 12) >> 8) & 0x00fffffu;

    st->h[0] = st->h[1] = st->h[2] = st->h[3] = st->h[4] = 0u;
    st->pad[0] = sc_load32_le(key + 16);
    st->pad[1] = sc_load32_le(key + 20);
    st->pad[2] = sc_load32_le(key + 24);
    st->pad[3] = sc_load32_le(key + 28);
    st->buf_len = 0;
}

static void sc_poly1305_block(sc_poly1305_ctx_t* st, const uint8_t m[16], uint32_t hibit) {
    uint32_t r0 = st->r[0], r1 = st->r[1], r2 = st->r[2], r3 = st->r[3], r4 = st->r[4];
    uint32_t s1 = r1 * 5u, s2 = r2 * 5u, s3 = r3 * 5u, s4 = r4 * 5u;

    uint32_t h0 = st->h[0] + ((sc_load32_le(m + 0)) & 0x3ffffffu);
    uint32_t h1 = st->h[1] + ((sc_load32_le(m + 3) >> 2) & 0x3ffffffu);
    uint32_t h2 = st->h[2] + ((sc_load32_le(m + 6) >> 4) & 0x3ffffffu);
    uint32_t h3 = st->h[3] + ((sc_load32_le(m + 9) >> 6) & 0x3ffffffu);
    uint32_t h4 = st->h[4] + ((sc_load32_le(m + 12) >> 8) | hibit);

    uint64_t d0 = (uint64_t)h0 * r0 + (uint64_t)h1 * s4 + (uint64_t)h2 * s3 + (uint64_t)h3 * s2 + (uint64_t)h4 * s1;
    uint64_t d1 = (uint64_t)h0 * r1 + (uint64_t)h1 * r0 + (uint64_t)h2 * s4 + (uint64_t)h3 * s3 + (uint64_t)h4 * s2;
    uint64_t d2 = (uint64_t)h0 * r2 + (uint64_t)h1 * r1 + (uint64_t)h2 * r0 + (uint64_t)h3 * s4 + (uint64_t)h4 * s3;
    uint64_t d3 = (uint64_t)h0 * r3 + (uint64_t)h1 * r2 + (uint64_t)h2 * r1 + (uint64_t)h3 * r0 + (uint64_t)h4 * s4;
    uint64_t d4 = (uint64_t)h0 * r4 + (uint64_t)h1 * r3 + (uint64_t)h2 * r2 + (uint64_t)h3 * r1 + (uint64_t)h4 * r0;

    uint32_t c;
    c = (uint32_t)(d0 >> 26); h0 = (uint32_t)d0 & 0x3ffffffu;
    d1 += c; c = (uint32_t)(d1 >> 26); h1 = (uint32_t)d1 & 0x3ffffffu;
    d2 += c; c = (uint32_t)(d2 >> 26); h2 = (uint32_t)d2 & 0x3ffffffu;
    d3 += c; c = (uint32_t)(d3 >> 26); h3 = (uint32_t)d3 & 0x3ffffffu;
    d4 += c; c = (uint32_t)(d4 >> 26); h4 = (uint32_t)d4 & 0x3ffffffu;
    h0 += c * 5u; c = h0 >> 26; h0 &= 0x3ffffffu;
    h1 += c;

    st->h[0] = h0; st->h[1] = h1; st->h[2] = h2; st->h[3] = h3; st->h[4] = h4;
}

static void sc_poly1305_update(sc_poly1305_ctx_t* st, const uint8_t* data, size_t len) {
    if (!data || len == 0) return;
    size_t off = 0;
    if (st->buf_len > 0) {
        size_t take = 16u - st->buf_len;
        if (take > len) take = len;
        memcpy(st->buf + st->buf_len, data, take);
        st->buf_len += take;
        off += take;
        if (st->buf_len == 16u) {
            sc_poly1305_block(st, st->buf, 1u << 24);
            st->buf_len = 0;
        }
    }
    while (off + 16u <= len) {
        sc_poly1305_block(st, data + off, 1u << 24);
        off += 16u;
    }
    if (off < len) {
        st->buf_len = len - off;
        memcpy(st->buf, data + off, st->buf_len);
    }
}

static void sc_poly1305_pad16(sc_poly1305_ctx_t* st, size_t len) {
    static const uint8_t zeros[16] = {0};
    size_t rem = len & 15u;
    if (rem != 0) {
        sc_poly1305_update(st, zeros, 16u - rem);
    }
}

static void sc_poly1305_final(sc_poly1305_ctx_t* st, uint8_t mac[16]) {
    if (st->buf_len > 0) {
        st->buf[st->buf_len++] = 1u;
        while (st->buf_len < 16u) {
            st->buf[st->buf_len++] = 0u;
        }
        sc_poly1305_block(st, st->buf, 0u);
    }

    uint32_t h0 = st->h[0], h1 = st->h[1], h2 = st->h[2], h3 = st->h[3], h4 = st->h[4];
    uint32_t c;
    c = h1 >> 26; h1 &= 0x3ffffffu;
    h2 += c; c = h2 >> 26; h2 &= 0x3ffffffu;
    h3 += c; c = h3 >> 26; h3 &= 0x3ffffffu;
    h4 += c; c = h4 >> 26; h4 &= 0x3ffffffu;
    h0 += c * 5u; c = h0 >> 26; h0 &= 0x3ffffffu;
    h1 += c;

    uint32_t g0 = h0 + 5u; c = g0 >> 26; g0 &= 0x3ffffffu;
    uint32_t g1 = h1 + c;  c = g1 >> 26; g1 &= 0x3ffffffu;
    uint32_t g2 = h2 + c;  c = g2 >> 26; g2 &= 0x3ffffffu;
    uint32_t g3 = h3 + c;  c = g3 >> 26; g3 &= 0x3ffffffu;
    uint32_t g4 = h4 + c - (1u << 26);

    uint32_t mask = (g4 >> 31) - 1u;
    g0 &= mask; g1 &= mask; g2 &= mask; g3 &= mask; g4 &= mask;
    mask = ~mask;
    h0 = (h0 & mask) | g0;
    h1 = (h1 & mask) | g1;
    h2 = (h2 & mask) | g2;
    h3 = (h3 & mask) | g3;
    h4 = (h4 & mask) | g4;

    h0 = ((h0)      | (h1 << 26)) & 0xffffffffu;
    h1 = ((h1 >> 6) | (h2 << 20)) & 0xffffffffu;
    h2 = ((h2 >> 12)| (h3 << 14)) & 0xffffffffu;
    h3 = ((h3 >> 18)| (h4 << 8))  & 0xffffffffu;

    uint64_t f;
    f = (uint64_t)h0 + st->pad[0];                h0 = (uint32_t)f;
    f = (uint64_t)h1 + st->pad[1] + (f >> 32);    h1 = (uint32_t)f;
    f = (uint64_t)h2 + st->pad[2] + (f >> 32);    h2 = (uint32_t)f;
    f = (uint64_t)h3 + st->pad[3] + (f >> 32);    h3 = (uint32_t)f;

    sc_store32_le(mac + 0, h0);
    sc_store32_le(mac + 4, h1);
    sc_store32_le(mac + 8, h2);
    sc_store32_le(mac + 12, h3);
    syntra_crypto_zeroize_buf(st, sizeof(*st));
}

static void sc_chacha20poly1305_mac(
    const uint8_t otk[32],
    const uint8_t* aad,
    size_t aad_len,
    const uint8_t* ct,
    size_t ct_len,
    uint8_t tag16[16]
) {
    sc_poly1305_ctx_t pctx;
    sc_poly1305_init(&pctx, otk);
    if (aad && aad_len > 0) {
        sc_poly1305_update(&pctx, aad, aad_len);
        sc_poly1305_pad16(&pctx, aad_len);
    }
    if (ct && ct_len > 0) {
        sc_poly1305_update(&pctx, ct, ct_len);
        sc_poly1305_pad16(&pctx, ct_len);
    }
    uint8_t lens[16];
    sc_store64_le(lens + 0, (uint64_t)aad_len);
    sc_store64_le(lens + 8, (uint64_t)ct_len);
    sc_poly1305_update(&pctx, lens, 16u);
    sc_poly1305_final(&pctx, tag16);
}

int syntra_crypto_chacha20poly1305_seal_raw(
    const uint8_t key32[32],
    const uint8_t nonce12[12],
    const uint8_t* aad,
    size_t aad_len,
    const uint8_t* pt,
    size_t pt_len,
    uint8_t* ct_out,
    uint8_t tag16_out[16]
) {
    // RFC 8439 Section 2.4: 32-bit block counter starts at 1, so max plaintext is (2^32 - 1) * 64 bytes.
    const uint64_t k_max_chacha_pt = UINT64_C(0xFFFFFFFE) * UINT64_C(64);
    if (!key32 || !nonce12 || !tag16_out
        || (aad_len > 0 && !aad)
        || (pt_len > 0 && (!pt || !ct_out))
        || (uint64_t)pt_len > k_max_chacha_pt) {
        return -1;
    }
    uint8_t block0[64];
    sc_chacha20_block(key32, 0u, nonce12, block0);
    if (pt_len > 0) {
        sc_chacha20_xor(key32, 1u, nonce12, pt, ct_out, pt_len);
    }
    sc_chacha20poly1305_mac(block0, aad, aad_len, ct_out, pt_len, tag16_out);
    syntra_crypto_zeroize_buf(block0, sizeof(block0));
    return 0;
}

int syntra_crypto_chacha20poly1305_open_raw(
    const uint8_t key32[32],
    const uint8_t nonce12[12],
    const uint8_t* aad,
    size_t aad_len,
    const uint8_t* ct,
    size_t ct_len,
    const uint8_t tag16[16],
    uint8_t* pt_out
) {
    const uint64_t k_max_chacha_pt = UINT64_C(0xFFFFFFFE) * UINT64_C(64);
    if (!key32 || !nonce12 || !tag16
        || (aad_len > 0 && !aad)
        || (ct_len > 0 && (!ct || !pt_out))
        || (uint64_t)ct_len > k_max_chacha_pt) {
        return -1;
    }
    uint8_t block0[64];
    uint8_t expected[16];
    sc_chacha20_block(key32, 0u, nonce12, block0);
    sc_chacha20poly1305_mac(block0, aad, aad_len, ct, ct_len, expected);
    syntra_crypto_zeroize_buf(block0, sizeof(block0));

    int ok = syntra_crypto_ct_memeq(expected, 16u, tag16, 16u);
    syntra_crypto_zeroize_buf(expected, sizeof(expected));
    if (!ok) {
        if (pt_out && ct_len > 0) {
            syntra_crypto_zeroize_buf(pt_out, ct_len);
        }
        return -1;
    }
    if (ct_len > 0) {
        sc_chacha20_xor(key32, 1u, nonce12, ct, pt_out, ct_len);
    }
    return 0;
}

/* ============================================================================
 * 6. Constant-Time Bitsliced AES-256-GCM (NIST SP 800-38D, Zero S-box Tables)
 * ============================================================================ */

/*
 * Constant-time AES SubBytes via Boyar-Peralta straight-line boolean circuit
 * operating on 8 bit-planes (16-bit vectors, one bit per state byte).
 * Zero memory lookups -> immune to cache-timing attacks.
 */
static void sc_aes_sbox_bitsliced(uint16_t q[8]) {
    uint16_t x0 = q[7], x1 = q[6], x2 = q[5], x3 = q[4];
    uint16_t x4 = q[3], x5 = q[2], x6 = q[1], x7 = q[0];

    /* Top linear transformation (Boyar-Peralta 2010) */
    uint16_t y14 = x3 ^ x5;
    uint16_t y13 = x0 ^ x6;
    uint16_t y9  = x0 ^ x3;
    uint16_t y8  = x0 ^ x5;
    uint16_t t0  = x1 ^ x2;
    uint16_t y1  = t0 ^ x7;
    uint16_t y4  = y1 ^ x3;
    uint16_t y12 = y13 ^ y14;
    uint16_t y2  = y1 ^ x0;
    uint16_t y5  = y1 ^ x6;
    uint16_t y3  = y5 ^ y8;
    uint16_t t1  = x4 ^ y12;
    uint16_t y15 = t1 ^ x5;
    uint16_t y20 = t1 ^ x1;
    uint16_t y6  = y15 ^ x7;
    uint16_t y10 = y15 ^ t0;
    uint16_t y11 = y20 ^ y9;
    uint16_t y7  = x7 ^ y11;
    uint16_t y17 = y10 ^ y11;
    uint16_t y19 = y10 ^ y8;
    uint16_t y16 = t0 ^ y11;
    uint16_t y21 = y13 ^ y16;
    uint16_t y18 = x0 ^ y16;

    /* Middle non-linear GF(2^8) inversion */
    uint16_t t2  = y12 & y15;
    uint16_t t3  = y3  & y6;
    uint16_t t4  = t3  ^ t2;
    uint16_t t5  = y4  & x7;
    uint16_t t6  = t5  ^ t2;
    uint16_t t7  = y13 & y16;
    uint16_t t8  = y5  & y1;
    uint16_t t9  = t8  ^ t7;
    uint16_t t10 = y2  & y7;
    uint16_t t11 = t10 ^ t7;
    uint16_t t12 = y9  & y11;
    uint16_t t13 = y14 & y17;
    uint16_t t14 = t13 ^ t12;
    uint16_t t15 = y8  & y10;
    uint16_t t16 = t15 ^ t12;
    uint16_t t17 = t4  ^ t14;
    uint16_t t18 = t6  ^ t16;
    uint16_t t19 = t9  ^ t14;
    uint16_t t20 = t11 ^ t16;
    uint16_t t21 = t17 ^ y20;
    uint16_t t22 = t18 ^ y19;
    uint16_t t23 = t19 ^ y21;
    uint16_t t24 = t20 ^ y18;

    uint16_t t25 = t21 ^ t22;
    uint16_t t26 = t21 & t23;
    uint16_t t27 = t24 ^ t26;
    uint16_t t28 = t25 & t27;
    uint16_t t29 = t28 ^ t22;
    uint16_t t30 = t23 ^ t24;
    uint16_t t31 = t22 ^ t26;
    uint16_t t32 = t31 & t30;
    uint16_t t33 = t32 ^ t24;
    uint16_t t34 = t23 ^ t33;
    uint16_t t35 = t27 ^ t33;
    uint16_t t36 = t24 & t35;
    uint16_t t37 = t36 ^ t34;
    uint16_t t38 = t27 ^ t36;
    uint16_t t39 = t29 & t38;
    uint16_t t40 = t25 ^ t39;

    uint16_t t41 = t40 ^ t37;
    uint16_t t42 = t29 ^ t33;
    uint16_t t43 = t29 ^ t40;
    uint16_t t44 = t33 ^ t37;
    uint16_t t45 = t42 ^ t41;
    uint16_t z0  = t44 & y15;
    uint16_t z1  = t37 & y6;
    uint16_t z2  = t33 & x7;
    uint16_t z3  = t43 & y16;
    uint16_t z4  = t40 & y1;
    uint16_t z5  = t29 & y7;
    uint16_t z6  = t42 & y11;
    uint16_t z7  = t45 & y17;
    uint16_t z8  = t41 & y10;
    uint16_t z9  = t44 & y12;
    uint16_t z10 = t37 & y3;
    uint16_t z11 = t33 & y4;
    uint16_t z12 = t43 & y13;
    uint16_t z13 = t40 & y5;
    uint16_t z14 = t29 & y2;
    uint16_t z15 = t42 & y9;
    uint16_t z16 = t45 & y14;
    uint16_t z17 = t41 & y8;

    /* Bottom linear transformation */
    uint16_t t46 = z15 ^ z16;
    uint16_t t47 = z10 ^ z11;
    uint16_t t48 = z5  ^ z13;
    uint16_t t49 = z9  ^ z10;
    uint16_t t50 = z2  ^ z12;
    uint16_t t51 = z2  ^ z5;
    uint16_t t52 = z7  ^ z8;
    uint16_t t53 = z0  ^ z3;
    uint16_t t54 = z6  ^ z7;
    uint16_t t55 = z16 ^ z17;
    uint16_t t56 = z12 ^ t48;
    uint16_t t57 = t50 ^ t53;
    uint16_t t58 = z4  ^ t46;
    uint16_t t59 = z3  ^ t54;
    uint16_t t60 = t46 ^ t57;
    uint16_t t61 = z14 ^ t57;
    uint16_t t62 = t52 ^ t58;
    uint16_t t63 = t49 ^ t58;
    uint16_t t64 = z4  ^ t59;
    uint16_t t65 = t61 ^ t62;
    uint16_t t66 = z1  ^ t63;
    uint16_t s0  = t59 ^ t63;
    uint16_t s6  = t56 ^ (~t62);
    uint16_t s7  = t48 ^ (~t60);
    uint16_t t67 = t64 ^ t65;
    uint16_t s3  = t53 ^ t66;
    uint16_t s4  = t51 ^ t66;
    uint16_t s5  = t47 ^ t65;
    uint16_t s1  = t64 ^ (~s3);
    uint16_t s2  = t55 ^ (~t67);

    q[7] = s0; q[6] = s1; q[5] = s2; q[4] = s3;
    q[3] = s4; q[2] = s5; q[1] = s6; q[0] = s7;
}

static void sc_aes_subbytes(uint8_t state[16]) {
    uint16_t q[8] = {0, 0, 0, 0, 0, 0, 0, 0};
    for (int i = 0; i < 16; i++) {
        uint8_t b = state[i];
        for (int bit = 0; bit < 8; bit++) {
            q[bit] |= (uint16_t)(((uint16_t)((b >> bit) & 1u)) << i);
        }
    }
    sc_aes_sbox_bitsliced(q);
    for (int i = 0; i < 16; i++) {
        uint8_t b = 0;
        for (int bit = 0; bit < 8; bit++) {
            b |= (uint8_t)(((q[bit] >> i) & 1u) << bit);
        }
        state[i] = b;
    }
}

static uint32_t sc_aes_subword(uint32_t w) {
    uint8_t buf[16];
    memset(buf, 0, sizeof(buf));
    sc_store32_be(buf, w);
    sc_aes_subbytes(buf);
    return sc_load32_be(buf);
}

static inline uint8_t sc_aes_xtime(uint8_t x) {
    return (uint8_t)((x << 1) ^ ((uint8_t)(0u - (x >> 7)) & 0x1bu));
}

typedef struct {
    uint8_t rk[15][16];
} sc_aes256_ctx_t;

static void sc_aes256_init(sc_aes256_ctx_t* ctx, const uint8_t key[32]) {
    static const uint32_t rcon[7] = {
        0x01000000u, 0x02000000u, 0x04000000u, 0x08000000u,
        0x10000000u, 0x20000000u, 0x40000000u
    };
    uint32_t w[60];
    for (int i = 0; i < 8; i++) {
        w[i] = sc_load32_be(key + (size_t)i * 4u);
    }
    for (int i = 8; i < 60; i++) {
        uint32_t temp = w[i - 1];
        if ((i % 8) == 0) {
            temp = sc_aes_subword(sc_rotl32(temp, 8)) ^ rcon[(i / 8) - 1];
        } else if ((i % 8) == 4) {
            temp = sc_aes_subword(temp);
        }
        w[i] = w[i - 8] ^ temp;
    }
    for (int r = 0; r < 15; r++) {
        for (int c = 0; c < 4; c++) {
            sc_store32_be(ctx->rk[r] + (size_t)c * 4u, w[r * 4 + c]);
        }
    }
    syntra_crypto_zeroize_buf(w, sizeof(w));
}

static void sc_aes256_encrypt_block(
    const sc_aes256_ctx_t* ctx,
    const uint8_t in[16],
    uint8_t out[16]
) {
    uint8_t s[16];
    for (int i = 0; i < 16; i++) {
        s[i] = (uint8_t)(in[i] ^ ctx->rk[0][i]);
    }
    for (int r = 1; r <= 14; r++) {
        sc_aes_subbytes(s);
        /* ShiftRows */
        uint8_t t;
        t = s[1]; s[1] = s[5]; s[5] = s[9]; s[9] = s[13]; s[13] = t;
        t = s[2]; s[2] = s[10]; s[10] = t; t = s[6]; s[6] = s[14]; s[14] = t;
        t = s[15]; s[15] = s[11]; s[11] = s[7]; s[7] = s[3]; s[3] = t;

        if (r < 14) {
            /* MixColumns */
            for (int c = 0; c < 4; c++) {
                int i = c * 4;
                uint8_t a0 = s[i], a1 = s[i + 1], a2 = s[i + 2], a3 = s[i + 3];
                uint8_t tm = (uint8_t)(a0 ^ a1 ^ a2 ^ a3);
                s[i]     = (uint8_t)(a0 ^ tm ^ sc_aes_xtime((uint8_t)(a0 ^ a1)));
                s[i + 1] = (uint8_t)(a1 ^ tm ^ sc_aes_xtime((uint8_t)(a1 ^ a2)));
                s[i + 2] = (uint8_t)(a2 ^ tm ^ sc_aes_xtime((uint8_t)(a2 ^ a3)));
                s[i + 3] = (uint8_t)(a3 ^ tm ^ sc_aes_xtime((uint8_t)(a3 ^ a0)));
            }
        }
        for (int i = 0; i < 16; i++) {
            s[i] ^= ctx->rk[r][i];
        }
    }
    memcpy(out, s, 16u);
    syntra_crypto_zeroize_buf(s, sizeof(s));
}

/* Constant-time GHASH multiplication in GF(2^128) (NIST SP 800-38D Algorithm 1) */
static void sc_ghash_mul(uint8_t x[16], const uint8_t h[16]) {
    uint64_t vh = sc_load64_be(h);
    uint64_t vl = sc_load64_be(h + 8);
    uint64_t zh = 0ull, zl = 0ull;

    for (int i = 0; i < 16; i++) {
        uint8_t xi = x[i];
        for (int bit = 7; bit >= 0; bit--) {
            uint64_t mask = 0ull - (uint64_t)((xi >> bit) & 1u);
            zh ^= vh & mask;
            zl ^= vl & mask;

            uint64_t lsb_mask = 0ull - (vl & 1ull);
            vl = (vl >> 1) | (vh << 63);
            vh = (vh >> 1) ^ (0xe100000000000000ull & lsb_mask);
        }
    }
    sc_store64_be(x, zh);
    sc_store64_be(x + 8, zl);
}

static void sc_ghash_update(
    uint8_t acc[16],
    const uint8_t h[16],
    const uint8_t* data,
    size_t len
) {
    if (!data || len == 0) return;
    size_t off = 0;
    while (off + 16u <= len) {
        for (int i = 0; i < 16; i++) acc[i] ^= data[off + (size_t)i];
        sc_ghash_mul(acc, h);
        off += 16u;
    }
    if (off < len) {
        size_t rem = len - off;
        for (size_t i = 0; i < rem; i++) acc[i] ^= data[off + i];
        sc_ghash_mul(acc, h);
    }
}

static void sc_gcm_inc32(uint8_t ctr[16]) {
    uint32_t v = sc_load32_be(ctr + 12) + 1u;
    sc_store32_be(ctr + 12, v);
}

static void sc_gcm_gctr(
    const sc_aes256_ctx_t* aes,
    const uint8_t icb[16],
    const uint8_t* in,
    uint8_t* out,
    size_t len
) {
    uint8_t ctr[16];
    uint8_t ks[16];
    memcpy(ctr, icb, 16u);
    size_t off = 0;
    while (off < len) {
        sc_aes256_encrypt_block(aes, ctr, ks);
        sc_gcm_inc32(ctr);
        size_t take = len - off;
        if (take > 16u) take = 16u;
        for (size_t i = 0; i < take; i++) {
            out[off + i] = (uint8_t)(in[off + i] ^ ks[i]);
        }
        off += take;
    }
    syntra_crypto_zeroize_buf(ctr, sizeof(ctr));
    syntra_crypto_zeroize_buf(ks, sizeof(ks));
}

static void sc_gcm_compute_tag(
    const sc_aes256_ctx_t* aes,
    const uint8_t h[16],
    const uint8_t j0[16],
    const uint8_t* aad,
    size_t aad_len,
    const uint8_t* ct,
    size_t ct_len,
    uint8_t tag[16]
) {
    uint8_t s[16];
    memset(s, 0, sizeof(s));
    sc_ghash_update(s, h, aad, aad_len);
    sc_ghash_update(s, h, ct, ct_len);

    uint8_t len_block[16];
    sc_store64_be(len_block, (uint64_t)aad_len * 8ull);
    sc_store64_be(len_block + 8, (uint64_t)ct_len * 8ull);
    sc_ghash_update(s, h, len_block, 16u);

    uint8_t ej0[16];
    sc_aes256_encrypt_block(aes, j0, ej0);
    for (int i = 0; i < 16; i++) {
        tag[i] = (uint8_t)(s[i] ^ ej0[i]);
    }
    syntra_crypto_zeroize_buf(s, sizeof(s));
    syntra_crypto_zeroize_buf(ej0, sizeof(ej0));
}

int syntra_crypto_aes256gcm_seal_raw(
    const uint8_t key32[32],
    const uint8_t nonce12[12],
    const uint8_t* aad,
    size_t aad_len,
    const uint8_t* pt,
    size_t pt_len,
    uint8_t* ct_out,
    uint8_t tag16_out[16]
) {
    // NIST SP 800-38D Section 5.2.1.1: P <= 2^39 - 256 bits (2^36 - 32 bytes), A <= 2^64 - 1 bits (2^61 - 1 bytes).
    const uint64_t k_max_gcm_pt = (UINT64_C(1) << 36) - UINT64_C(32);
    const uint64_t k_max_gcm_aad = (UINT64_C(1) << 61) - UINT64_C(1);
    if (!key32 || !nonce12 || !tag16_out
        || (aad_len > 0 && !aad)
        || (pt_len > 0 && (!pt || !ct_out))
        || (uint64_t)pt_len > k_max_gcm_pt
        || (uint64_t)aad_len > k_max_gcm_aad) {
        return -1;
    }
    sc_aes256_ctx_t aes;
    sc_aes256_init(&aes, key32);

    uint8_t zeros[16] = {0};
    uint8_t h[16];
    sc_aes256_encrypt_block(&aes, zeros, h);

    uint8_t j0[16];
    memcpy(j0, nonce12, 12u);
    j0[12] = 0; j0[13] = 0; j0[14] = 0; j0[15] = 1;

    if (pt_len > 0) {
        uint8_t icb[16];
        memcpy(icb, j0, 16u);
        sc_gcm_inc32(icb);
        sc_gcm_gctr(&aes, icb, pt, ct_out, pt_len);
        syntra_crypto_zeroize_buf(icb, sizeof(icb));
    }

    sc_gcm_compute_tag(&aes, h, j0, aad, aad_len, ct_out, pt_len, tag16_out);
    syntra_crypto_zeroize_buf(&aes, sizeof(aes));
    syntra_crypto_zeroize_buf(h, sizeof(h));
    syntra_crypto_zeroize_buf(j0, sizeof(j0));
    return 0;
}

int syntra_crypto_aes256gcm_open_raw(
    const uint8_t key32[32],
    const uint8_t nonce12[12],
    const uint8_t* aad,
    size_t aad_len,
    const uint8_t* ct,
    size_t ct_len,
    const uint8_t tag16[16],
    uint8_t* pt_out
) {
    const uint64_t k_max_gcm_pt = (UINT64_C(1) << 36) - UINT64_C(32);
    const uint64_t k_max_gcm_aad = (UINT64_C(1) << 61) - UINT64_C(1);
    if (!key32 || !nonce12 || !tag16
        || (aad_len > 0 && !aad)
        || (ct_len > 0 && (!ct || !pt_out))
        || (uint64_t)ct_len > k_max_gcm_pt
        || (uint64_t)aad_len > k_max_gcm_aad) {
        return -1;
    }
    sc_aes256_ctx_t aes;
    sc_aes256_init(&aes, key32);

    uint8_t zeros[16] = {0};
    uint8_t h[16];
    sc_aes256_encrypt_block(&aes, zeros, h);

    uint8_t j0[16];
    memcpy(j0, nonce12, 12u);
    j0[12] = 0; j0[13] = 0; j0[14] = 0; j0[15] = 1;

    uint8_t expected[16];
    sc_gcm_compute_tag(&aes, h, j0, aad, aad_len, ct, ct_len, expected);
    int ok = syntra_crypto_ct_memeq(expected, 16u, tag16, 16u);
    syntra_crypto_zeroize_buf(expected, sizeof(expected));

    if (!ok) {
        if (pt_out && ct_len > 0) {
            syntra_crypto_zeroize_buf(pt_out, ct_len);
        }
        syntra_crypto_zeroize_buf(&aes, sizeof(aes));
        syntra_crypto_zeroize_buf(h, sizeof(h));
        syntra_crypto_zeroize_buf(j0, sizeof(j0));
        return -1;
    }

    if (ct_len > 0) {
        uint8_t icb[16];
        memcpy(icb, j0, 16u);
        sc_gcm_inc32(icb);
        sc_gcm_gctr(&aes, icb, ct, pt_out, ct_len);
        syntra_crypto_zeroize_buf(icb, sizeof(icb));
    }

    syntra_crypto_zeroize_buf(&aes, sizeof(aes));
    syntra_crypto_zeroize_buf(h, sizeof(h));
    syntra_crypto_zeroize_buf(j0, sizeof(j0));
    return 0;
}

/* ============================================================================
 * 7. Constant-Time Ed25519 Digital Signatures (RFC 8032, TweetNaCl gf/ge)
 * ============================================================================ */

typedef int64_t sc_gf[16];

static const sc_gf SC_GF0 = {0};
static const sc_gf SC_GF1 = {1};
static const sc_gf SC_D   = {
    0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070,
    0xe898, 0x7779, 0x4079, 0x8cc7, 0xfe73, 0x2b6f, 0x6cee, 0x5203
};
static const sc_gf SC_D2  = {
    0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0,
    0xd130, 0xeef3, 0x80f2, 0x198e, 0xfce7, 0x56df, 0xd9dc, 0x2406
};
static const sc_gf SC_X   = {
    0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c,
    0xdc5c, 0xfdd6, 0xe231, 0xc0a4, 0x53fe, 0xcd6e, 0x36d3, 0x2169
};
static const sc_gf SC_Y   = {
    0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666,
    0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666
};
static const sc_gf SC_I   = {
    0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43,
    0xd7a7, 0x3dfb, 0x0099, 0x2b4d, 0xdf0b, 0x4fc1, 0x2480, 0x2b83
};

static void sc_set25519(sc_gf r, const sc_gf a) {
    for (int i = 0; i < 16; i++) r[i] = a[i];
}

static void sc_car25519(sc_gf o) {
    for (int i = 0; i < 16; i++) {
        o[i] += (1ll << 16);
        int64_t c = o[i] >> 16;
        o[(i + 1) * (i < 15)] += c - 1 + 37 * (c - 1) * (i == 15);
        o[i] -= c * (1ll << 16);
    }
}

static void sc_sel25519(sc_gf p, sc_gf q, int b) {
    int64_t c = ~(int64_t)(b - 1);
    for (int i = 0; i < 16; i++) {
        int64_t t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

static void sc_pack25519(uint8_t o[32], const sc_gf n) {
    sc_gf m, t;
    for (int i = 0; i < 16; i++) t[i] = n[i];
    sc_car25519(t);
    sc_car25519(t);
    sc_car25519(t);
    for (int j = 0; j < 2; j++) {
        m[0] = t[0] - 0xffed;
        for (int i = 1; i < 15; i++) {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        int b = (int)((m[15] >> 16) & 1);
        m[14] &= 0xffff;
        sc_sel25519(t, m, 1 - b);
    }
    for (int i = 0; i < 16; i++) {
        o[2 * i]     = (uint8_t)(t[i] & 0xff);
        o[2 * i + 1] = (uint8_t)(t[i] >> 8);
    }
}

static int sc_neq25519(const sc_gf a, const sc_gf b) {
    uint8_t c[32], d[32];
    sc_pack25519(c, a);
    sc_pack25519(d, b);
    return syntra_crypto_ct_memeq(c, 32u, d, 32u) ? 0 : 1;
}

static uint8_t sc_par25519(const sc_gf a) {
    uint8_t d[32];
    sc_pack25519(d, a);
    return (uint8_t)(d[0] & 1u);
}

static void sc_unpack25519(sc_gf o, const uint8_t n[32]) {
    for (int i = 0; i < 16; i++) {
        o[i] = (int64_t)n[2 * i] + ((int64_t)n[2 * i + 1] << 8);
    }
    o[15] &= 0x7fff;
}

static void sc_A(sc_gf o, const sc_gf a, const sc_gf b) {
    for (int i = 0; i < 16; i++) o[i] = a[i] + b[i];
}

static void sc_Z(sc_gf o, const sc_gf a, const sc_gf b) {
    for (int i = 0; i < 16; i++) o[i] = a[i] - b[i];
}

static void sc_M(sc_gf o, const sc_gf a, const sc_gf b) {
    int64_t t[31];
    for (int i = 0; i < 31; i++) t[i] = 0;
    for (int i = 0; i < 16; i++) {
        for (int j = 0; j < 16; j++) {
            t[i + j] += a[i] * b[j];
        }
    }
    for (int i = 0; i < 15; i++) {
        t[i] += 38 * t[i + 16];
    }
    for (int i = 0; i < 16; i++) o[i] = t[i];
    sc_car25519(o);
    sc_car25519(o);
}

static void sc_S(sc_gf o, const sc_gf a) {
    sc_M(o, a, a);
}

static void sc_inv25519(sc_gf o, const sc_gf i) {
    sc_gf c;
    sc_set25519(c, i);
    for (int a = 253; a >= 0; a--) {
        sc_S(c, c);
        if (a != 2 && a != 4) sc_M(c, c, i);
    }
    sc_set25519(o, c);
}

static void sc_pow2523(sc_gf o, const sc_gf i) {
    sc_gf c;
    sc_set25519(c, i);
    for (int a = 250; a >= 0; a--) {
        sc_S(c, c);
        if (a != 1) sc_M(c, c, i);
    }
    sc_set25519(o, c);
}

static void sc_ge_add(sc_gf p[4], sc_gf q[4]) {
    sc_gf a, b, c, d, t, e, f, g, h;
    sc_Z(a, p[1], p[0]);
    sc_Z(t, q[1], q[0]);
    sc_M(a, a, t);
    sc_A(b, p[0], p[1]);
    sc_A(t, q[0], q[1]);
    sc_M(b, b, t);
    sc_M(c, p[3], q[3]);
    sc_M(c, c, SC_D2);
    sc_M(d, p[2], q[2]);
    sc_A(d, d, d);
    sc_Z(e, b, a);
    sc_Z(f, d, c);
    sc_A(g, d, c);
    sc_A(h, b, a);
    sc_M(p[0], e, f);
    sc_M(p[1], h, g);
    sc_M(p[2], g, f);
    sc_M(p[3], e, h);
}

static void sc_cswap(sc_gf p[4], sc_gf q[4], uint8_t b) {
    for (int i = 0; i < 4; i++) {
        sc_sel25519(p[i], q[i], (int)b);
    }
}

static void sc_ge_pack(uint8_t r[32], sc_gf p[4]) {
    sc_gf tx, ty, zi;
    sc_inv25519(zi, p[2]);
    sc_M(tx, p[0], zi);
    sc_M(ty, p[1], zi);
    sc_pack25519(r, ty);
    r[31] ^= (uint8_t)(sc_par25519(tx) << 7);
}

static void sc_scalarmult(sc_gf p[4], sc_gf q[4], const uint8_t s[32]) {
    sc_set25519(p[0], SC_GF0);
    sc_set25519(p[1], SC_GF1);
    sc_set25519(p[2], SC_GF1);
    sc_set25519(p[3], SC_GF0);
    for (int i = 255; i >= 0; i--) {
        uint8_t b = (uint8_t)((s[i / 8] >> (i & 7)) & 1u);
        sc_cswap(p, q, b);
        sc_ge_add(q, p);
        sc_ge_add(p, p);
        sc_cswap(p, q, b);
    }
}

static void sc_scalarbase(sc_gf p[4], const uint8_t s[32]) {
    sc_gf q[4];
    sc_set25519(q[0], SC_X);
    sc_set25519(q[1], SC_Y);
    sc_set25519(q[2], SC_GF1);
    sc_M(q[3], SC_X, SC_Y);
    sc_scalarmult(p, q, s);
}

static const uint64_t SC_L[32] = {
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58,
    0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10
};

static void sc_modL(uint8_t r[32], int64_t x[64]) {
    for (int i = 63; i >= 32; i--) {
        int64_t carry = 0;
        for (int j = i - 32; j < i - 12; j++) {
            x[j] += carry - 16 * x[i] * (int64_t)SC_L[j - (i - 32)];
            carry = (x[j] + 128) >> 8;
            x[j] -= carry * 256;
        }
        x[i - 12] += carry;
        x[i] = 0;
    }
    int64_t carry = 0;
    for (int j = 0; j < 32; j++) {
        x[j] += carry - (x[31] >> 4) * (int64_t)SC_L[j];
        carry = x[j] >> 8;
        x[j] &= 255;
    }
    for (int j = 0; j < 32; j++) {
        x[j] -= carry * (int64_t)SC_L[j];
    }
    for (int i = 0; i < 32; i++) {
        x[i + 1] += x[i] >> 8;
        r[i] = (uint8_t)(x[i] & 255);
    }
}

static void sc_reduce64(uint8_t r[64]) {
    int64_t x[64];
    for (int i = 0; i < 64; i++) x[i] = (int64_t)r[i];
    for (int i = 0; i < 64; i++) r[i] = 0;
    sc_modL(r, x);
    syntra_crypto_zeroize_buf(x, sizeof(x));
}

/* Check canonical 0 <= s < L (RFC 8032 §5.1.7) */
static int sc_scalar_is_canonical(const uint8_t s[32]) {
    for (int i = 31; i >= 0; i--) {
        if ((uint64_t)s[i] < SC_L[i]) return 1;
        if ((uint64_t)s[i] > SC_L[i]) return 0;
    }
    return 0; /* s == L is non-canonical */
}

/* Check canonical encoded y < p = 2^255 - 19 */
static int sc_y_is_canonical(const uint8_t s[32]) {
    uint8_t top = (uint8_t)(s[31] & 0x7fu);
    if (top < 0x7fu) return 1;
    for (int i = 30; i >= 1; i--) {
        if (s[i] < 0xffu) return 1;
    }
    return (s[0] < 0xedu) ? 1 : 0;
}

static int sc_unpackneg(sc_gf r[4], const uint8_t p[32]) {
    if (!sc_y_is_canonical(p)) {
        return -1;
    }
    sc_gf t, chk, num, den, den2, den4, den6;
    sc_set25519(r[2], SC_GF1);
    sc_unpack25519(r[1], p);
    sc_S(num, r[1]);
    sc_M(den, num, SC_D);
    sc_Z(num, num, r[2]);
    sc_A(den, r[2], den);

    sc_S(den2, den);
    sc_S(den4, den2);
    sc_M(den6, den4, den2);
    sc_M(t, den6, num);
    sc_M(t, t, den);

    sc_pow2523(t, t);
    sc_M(t, t, num);
    sc_M(t, t, den);
    sc_M(t, t, den);
    sc_M(r[0], t, den);

    sc_S(chk, r[0]);
    sc_M(chk, chk, den);
    if (sc_neq25519(chk, num)) sc_M(r[0], r[0], SC_I);

    sc_S(chk, r[0]);
    sc_M(chk, chk, den);
    if (sc_neq25519(chk, num)) return -1;

    if (sc_par25519(r[0]) == ((p[31] >> 7) & 1u)) {
        sc_Z(r[0], SC_GF0, r[0]);
    }
    sc_M(r[3], r[0], r[1]);
    return 0;
}

int syntra_crypto_ed25519_public_key_raw(const uint8_t seed32[32], uint8_t pub32_out[32]) {
    if (!seed32 || !pub32_out) return -1;
    uint8_t d[64];
    sc_gf p[4];
    syntra_crypto_sha512_raw(seed32, 32u, d);
    d[0]  &= 248u;
    d[31] &= 127u;
    d[31] |= 64u;
    sc_scalarbase(p, d);
    sc_ge_pack(pub32_out, p);
    syntra_crypto_zeroize_buf(d, sizeof(d));
    syntra_crypto_zeroize_buf(p, sizeof(p));
    return 0;
}

int syntra_crypto_ed25519_sign_raw(
    const uint8_t seed32[32],
    const uint8_t* msg,
    size_t msg_len,
    uint8_t sig64_out[64]
) {
    if (!seed32 || !sig64_out || (msg_len > 0 && !msg)) return -1;

    uint8_t d[64];
    uint8_t pub[32];
    uint8_t r[64];
    uint8_t hram[64];
    sc_gf p[4];

    syntra_crypto_sha512_raw(seed32, 32u, d);
    d[0]  &= 248u;
    d[31] &= 127u;
    d[31] |= 64u;

    sc_scalarbase(p, d);
    sc_ge_pack(pub, p);

    /* r = SHA-512(d[32..64] || msg) mod L */
    sc_sha512_ctx_t ctx;
    sc_sha512_init(&ctx);
    sc_sha512_update(&ctx, d + 32u, 32u);
    sc_sha512_update(&ctx, msg, msg_len);
    sc_sha512_final(&ctx, r);
    sc_reduce64(r);

    /* R = [r]B */
    sc_scalarbase(p, r);
    sc_ge_pack(sig64_out, p);

    /* k = SHA-512(R || pub || msg) mod L */
    sc_sha512_init(&ctx);
    sc_sha512_update(&ctx, sig64_out, 32u);
    sc_sha512_update(&ctx, pub, 32u);
    sc_sha512_update(&ctx, msg, msg_len);
    sc_sha512_final(&ctx, hram);
    sc_reduce64(hram);

    /* S = (r + k * a) mod L */
    int64_t x[64];
    for (int i = 0; i < 32; i++) x[i] = (int64_t)r[i];
    for (int i = 32; i < 64; i++) x[i] = 0;
    for (int i = 0; i < 32; i++) {
        for (int j = 0; j < 32; j++) {
            x[i + j] += (int64_t)hram[i] * (int64_t)d[j];
        }
    }
    sc_modL(sig64_out + 32u, x);

    syntra_crypto_zeroize_buf(d, sizeof(d));
    syntra_crypto_zeroize_buf(r, sizeof(r));
    syntra_crypto_zeroize_buf(hram, sizeof(hram));
    syntra_crypto_zeroize_buf(x, sizeof(x));
    syntra_crypto_zeroize_buf(p, sizeof(p));
    return 0;
}

int syntra_crypto_ed25519_verify_raw(
    const uint8_t pub32[32],
    const uint8_t* msg,
    size_t msg_len,
    const uint8_t sig64[64]
) {
    if (!pub32 || !sig64 || (msg_len > 0 && !msg)) return 0;
    if (!sc_scalar_is_canonical(sig64 + 32u)) return 0;

    sc_gf p[4], q[4];
    if (sc_unpackneg(q, pub32) != 0) {
        return 0;
    }

    uint8_t h[64];
    sc_sha512_ctx_t ctx;
    sc_sha512_init(&ctx);
    sc_sha512_update(&ctx, sig64, 32u);
    sc_sha512_update(&ctx, pub32, 32u);
    sc_sha512_update(&ctx, msg, msg_len);
    sc_sha512_final(&ctx, h);
    sc_reduce64(h);

    sc_scalarmult(p, q, h);
    sc_scalarbase(q, sig64 + 32u);
    sc_ge_add(p, q);

    uint8_t t[32];
    sc_ge_pack(t, p);
    return syntra_crypto_ct_memeq(sig64, 32u, t, 32u);
}
