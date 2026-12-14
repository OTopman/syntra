/*
 * Dual libFuzzer + Standalone ASan/UBSan Fuzzer for crates/runtime/native/syntra_crypto.c
 *
 * Exercises constant-time primitives, SHA-256/512, HMAC-SHA256, HKDF-SHA256,
 * PBKDF2-HMAC-SHA256, ChaCha20-Poly1305 AEAD, AES-256-GCM AEAD, and Ed25519
 * (including malformed public keys/signatures and single-bit tamper rejection).
 */
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

void syntra_crypto_zeroize_buf(void* ptr, size_t len);
int syntra_crypto_ct_memeq(const uint8_t* a, size_t a_len, const uint8_t* b, size_t b_len);
int64_t syntra_crypto_ct_select_i64(int64_t cond, int64_t if_true, int64_t if_false);
void syntra_crypto_sha256_raw(const uint8_t* data, size_t len, uint8_t out32[32]);
void syntra_crypto_sha512_raw(const uint8_t* data, size_t len, uint8_t out64[64]);
void syntra_crypto_hmac_sha256_raw(
    const uint8_t* key, size_t key_len, const uint8_t* msg, size_t msg_len, uint8_t out32[32]);
int syntra_crypto_pbkdf2_hmac_sha256_raw(
    const uint8_t* pass, size_t pass_len, const uint8_t* salt, size_t salt_len,
    uint32_t iterations, uint8_t* out, size_t out_len);
void syntra_crypto_hkdf_extract_raw(
    const uint8_t* salt, size_t salt_len, const uint8_t* ikm, size_t ikm_len, uint8_t prk32[32]);
int syntra_crypto_hkdf_expand_raw(
    const uint8_t* prk, size_t prk_len, const uint8_t* info, size_t info_len,
    uint8_t* okm, size_t okm_len);
int syntra_crypto_chacha20poly1305_seal_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len, const uint8_t* pt, size_t pt_len,
    uint8_t* ct_out, uint8_t tag16_out[16]);
int syntra_crypto_chacha20poly1305_open_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len, const uint8_t* ct, size_t ct_len,
    const uint8_t tag16[16], uint8_t* pt_out);
int syntra_crypto_aes256gcm_seal_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len, const uint8_t* pt, size_t pt_len,
    uint8_t* ct_out, uint8_t tag16_out[16]);
int syntra_crypto_aes256gcm_open_raw(
    const uint8_t key32[32], const uint8_t nonce12[12],
    const uint8_t* aad, size_t aad_len, const uint8_t* ct, size_t ct_len,
    const uint8_t tag16[16], uint8_t* pt_out);
int syntra_crypto_ed25519_public_key_raw(const uint8_t seed32[32], uint8_t pub32_out[32]);
int syntra_crypto_ed25519_sign_raw(
    const uint8_t seed32[32], const uint8_t* msg, size_t msg_len, uint8_t sig64_out[64]);
int syntra_crypto_ed25519_verify_raw(
    const uint8_t pub32[32], const uint8_t* msg, size_t msg_len, const uint8_t sig64[64]);

static void fill_from_fuzz(const uint8_t* data, size_t size, size_t offset, uint8_t* dst, size_t dst_len) {
    for (size_t i = 0; i < dst_len; i++) {
        dst[i] = size > 0 ? data[(offset + i) % size] : (uint8_t)(i * 37u + 13u);
    }
}

int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    size_t capped = size > 1024u ? 1024u : size;
    uint8_t mode = capped > 0 ? (uint8_t)(data[0] & 7u) : 0u;
    const uint8_t* payload = capped > 1u ? (data + 1u) : data;
    size_t payload_len = capped > 1u ? (capped - 1u) : 0u;

    uint8_t key32[32];
    uint8_t nonce12[12];
    fill_from_fuzz(data, capped, 1u, key32, sizeof(key32));
    fill_from_fuzz(data, capped, 33u, nonce12, sizeof(nonce12));

    switch (mode) {
        case 0: {
            uint8_t d32[32], d64[64], mac[32];
            syntra_crypto_sha256_raw(payload, payload_len, d32);
            syntra_crypto_sha512_raw(payload, payload_len, d64);
            syntra_crypto_hmac_sha256_raw(key32, sizeof(key32), payload, payload_len, mac);
            if (!syntra_crypto_ct_memeq(d32, 32u, d32, 32u)) abort();
            if (syntra_crypto_ct_select_i64(1, 11, 22) != 11) abort();
            if (syntra_crypto_ct_select_i64(0, 11, 22) != 22) abort();
            syntra_crypto_zeroize_buf(d32, sizeof(d32));
            syntra_crypto_zeroize_buf(d64, sizeof(d64));
            break;
        }
        case 1: {
            uint8_t prk[32];
            uint8_t okm[128];
            size_t salt_len = payload_len > 32u ? 32u : payload_len;
            const uint8_t* ikm = payload + salt_len;
            size_t ikm_len = payload_len - salt_len;
            syntra_crypto_hkdf_extract_raw(payload, salt_len, ikm, ikm_len, prk);
            size_t okm_len = (payload_len % sizeof(okm)) + 1u;
            if (syntra_crypto_hkdf_expand_raw(prk, 32u, payload, salt_len, okm, okm_len) != 0) {
                abort();
            }
            /* Also exercise bounded PBKDF2 iterations */
            uint8_t dk[32];
            uint32_t iters = (uint32_t)((payload_len & 3u) + 1u);
            if (syntra_crypto_pbkdf2_hmac_sha256_raw(payload, salt_len, ikm, ikm_len, iters, dk, sizeof(dk)) != 0) {
                abort();
            }
            syntra_crypto_zeroize_buf(prk, sizeof(prk));
            syntra_crypto_zeroize_buf(okm, sizeof(okm));
            syntra_crypto_zeroize_buf(dk, sizeof(dk));
            break;
        }
        case 2:
        case 3: {
            /* ChaCha20-Poly1305 AEAD seal/open roundtrip + tamper rejection */
            size_t aad_len = payload_len > 64u ? (payload_len % 65u) : (payload_len / 2u);
            const uint8_t* aad = payload;
            const uint8_t* pt = payload + aad_len;
            size_t pt_len = payload_len - aad_len;
            uint8_t ct[1024];
            uint8_t dec[1024];
            uint8_t tag[16];
            if (syntra_crypto_chacha20poly1305_seal_raw(
                    key32, nonce12, aad, aad_len, pt, pt_len, ct, tag) != 0) {
                abort();
            }
            if (syntra_crypto_chacha20poly1305_open_raw(
                    key32, nonce12, aad, aad_len, ct, pt_len, tag, dec) != 0) {
                abort();
            }
            if (pt_len > 0 && memcmp(dec, pt, pt_len) != 0) abort();
            /* Flip 1 bit in tag and verify fail-closed rejection + zeroized output */
            tag[0] ^= 0x01u;
            memset(dec, 0xA5, pt_len);
            if (syntra_crypto_chacha20poly1305_open_raw(
                    key32, nonce12, aad, aad_len, ct, pt_len, tag, dec) == 0) {
                abort();
            }
            for (size_t i = 0; i < pt_len; i++) {
                if (dec[i] != 0u) abort();
            }
            break;
        }
        case 4:
        case 5: {
            /* AES-256-GCM AEAD seal/open roundtrip + tamper rejection */
            size_t aad_len = payload_len > 64u ? (payload_len % 65u) : (payload_len / 2u);
            const uint8_t* aad = payload;
            const uint8_t* pt = payload + aad_len;
            size_t pt_len = payload_len - aad_len;
            uint8_t ct[1024];
            uint8_t dec[1024];
            uint8_t tag[16];
            if (syntra_crypto_aes256gcm_seal_raw(
                    key32, nonce12, aad, aad_len, pt, pt_len, ct, tag) != 0) {
                abort();
            }
            if (syntra_crypto_aes256gcm_open_raw(
                    key32, nonce12, aad, aad_len, ct, pt_len, tag, dec) != 0) {
                abort();
            }
            if (pt_len > 0 && memcmp(dec, pt, pt_len) != 0) abort();
            tag[15] ^= 0x80u;
            memset(dec, 0x5A, pt_len);
            if (syntra_crypto_aes256gcm_open_raw(
                    key32, nonce12, aad, aad_len, ct, pt_len, tag, dec) == 0) {
                abort();
            }
            for (size_t i = 0; i < pt_len; i++) {
                if (dec[i] != 0u) abort();
            }
            break;
        }
        case 6: {
            /* Arbitrary malformed Ed25519 public key + signature verification (must never UB/crash) */
            if (payload_len == 0u || (payload[0] & 7u) == 0u) {
                uint8_t pub[32];
                uint8_t sig[64];
                fill_from_fuzz(payload, payload_len, 0u, pub, sizeof(pub));
                fill_from_fuzz(payload, payload_len, 32u, sig, sizeof(sig));
                (void)syntra_crypto_ed25519_verify_raw(pub, payload, payload_len, sig);
            } else {
                /* Exercise AES-GCM & ChaCha20-Poly1305 on malformed/zero-length/edge AAD */
                uint8_t tag[16];
                uint8_t ct[64];
                size_t pt_len = payload_len > 64u ? 64u : payload_len;
                if (syntra_crypto_chacha20poly1305_seal_raw(key32, nonce12, payload, payload_len, payload, pt_len, ct, tag) != 0) abort();
                if (syntra_crypto_aes256gcm_seal_raw(key32, nonce12, payload, payload_len, payload, pt_len, ct, tag) != 0) abort();
            }
            break;
        }
        default: {
            /* Ed25519 keygen + sign + verify roundtrip + single-bit tamper rejection */
            if (payload_len <= 96u && (payload_len == 0u || (payload[0] & 15u) == 0u)) {
                uint8_t pub[32];
                uint8_t sig[64];
                if (syntra_crypto_ed25519_public_key_raw(key32, pub) != 0) abort();
                if (syntra_crypto_ed25519_sign_raw(key32, payload, payload_len, sig) != 0) abort();
                if (syntra_crypto_ed25519_verify_raw(pub, payload, payload_len, sig) != 1) abort();
                sig[63] ^= 0x01u;
                if (syntra_crypto_ed25519_verify_raw(pub, payload, payload_len, sig) != 0) abort();
            } else {
                uint8_t d32[32], d64[64];
                syntra_crypto_sha256_raw(payload, payload_len, d32);
                syntra_crypto_sha512_raw(payload, payload_len, d64);
                (void)syntra_crypto_ct_memeq(d32, 32u, d64, 32u);
            }
            break;
        }
    }

    syntra_crypto_zeroize_buf(key32, sizeof(key32));
    syntra_crypto_zeroize_buf(nonce12, sizeof(nonce12));
    return 0;
}

#ifdef SYNTRA_FUZZ_STANDALONE
#include "fuzz_standalone_main.h"

int main(int argc, char** argv) {
    static const char* const SEEDS[] = {
        "\x00" "hello world",
        "\x01" "salt_and_ikm_material_for_hkdf_and_pbkdf2_derivation",
        "\x02" "aad_header_bytes_and_chacha20_poly1305_plaintext_payload",
        "\x03",
        "\x04" "aad_header_bytes_and_aes256_gcm_plaintext_payload_1234567890",
        "\x05",
        "\x06\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff",
        "\x07" "ed25519_roundtrip_message"
    };
    return syntra_fuzz_run_standalone(
        "fuzz_crypto",
        argc,
        argv,
        SEEDS,
        sizeof(SEEDS) / sizeof(SEEDS[0])
    );
}
#endif
