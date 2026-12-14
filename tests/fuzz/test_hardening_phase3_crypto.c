/*
 * Official RFC / NIST Cryptographic Test Vector & Sanitizer Suite
 * for crates/runtime/native/syntra_crypto.c
 */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../../crates/runtime/native/syntra_crypto.c"

static void from_hex(const char* hex, uint8_t* out, size_t expected_len) {
    size_t n = strlen(hex);
    assert(n == expected_len * 2);
    for (size_t i = 0; i < expected_len; i++) {
        unsigned int hi = 0, lo = 0;
        char c1 = hex[2 * i], c2 = hex[2 * i + 1];
        if (c1 >= '0' && c1 <= '9') hi = (unsigned int)(c1 - '0');
        else if (c1 >= 'a' && c1 <= 'f') hi = (unsigned int)(c1 - 'a' + 10);
        else if (c1 >= 'A' && c1 <= 'F') hi = (unsigned int)(c1 - 'A' + 10);
        else abort();
        if (c2 >= '0' && c2 <= '9') lo = (unsigned int)(c2 - '0');
        else if (c2 >= 'a' && c2 <= 'f') lo = (unsigned int)(c2 - 'a' + 10);
        else if (c2 >= 'A' && c2 <= 'F') lo = (unsigned int)(c2 - 'A' + 10);
        else abort();
        out[i] = (uint8_t)((hi << 4) | lo);
    }
}

static void assert_hex_eq(const char* label, const uint8_t* actual, size_t len, const char* expected_hex) {
    uint8_t exp[128];
    assert(len <= sizeof(exp));
    from_hex(expected_hex, exp, len);
    if (memcmp(actual, exp, len) != 0) {
        fprintf(stderr, "VECTOR MISMATCH: %s\n  actual:   ", label);
        for (size_t i = 0; i < len; i++) fprintf(stderr, "%02x", actual[i]);
        fprintf(stderr, "\n  expected: %s\n", expected_hex);
        abort();
    }
}

static void test_ct_and_zeroize(void) {
    uint8_t a[4] = {1, 2, 3, 4};
    uint8_t b[4] = {1, 2, 3, 4};
    uint8_t c[4] = {1, 2, 3, 5};
    assert(syntra_crypto_ct_memeq(a, 4, b, 4) == 1);
    assert(syntra_crypto_ct_memeq(a, 4, c, 4) == 0);
    assert(syntra_crypto_ct_memeq(a, 4, b, 3) == 0);
    assert(syntra_crypto_ct_select_i64(1, 42, -9) == 42);
    assert(syntra_crypto_ct_select_i64(0, 42, -9) == -9);
    assert(syntra_crypto_ct_select_i64(-7, 100, 200) == 100);
    syntra_crypto_zeroize_buf(a, sizeof(a));
    for (int i = 0; i < 4; i++) assert(a[i] == 0);
}

static void test_sha_hmac_pbkdf2_hkdf(void) {
    uint8_t out32[32], out64[64];
    syntra_crypto_sha256_raw((const uint8_t*)"abc", 3, out32);
    assert_hex_eq("SHA-256('abc')", out32, 32,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");

    syntra_crypto_sha512_raw((const uint8_t*)"abc", 3, out64);
    assert_hex_eq("SHA-512('abc')", out64, 64,
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a"
        "2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f");

    /* RFC 4231 Test Case 2 */
    syntra_crypto_hmac_sha256_raw((const uint8_t*)"Jefe", 4,
        (const uint8_t*)"what do ya want for nothing?", 28, out32);
    assert_hex_eq("HMAC-SHA256 RFC4231 TC2", out32, 32,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");

    /* PBKDF2-HMAC-SHA256 (password="password", salt="salt", c=4096, dkLen=32) */
    assert(syntra_crypto_pbkdf2_hmac_sha256_raw(
        (const uint8_t*)"password", 8, (const uint8_t*)"salt", 4, 4096, out32, 32) == 0);
    assert_hex_eq("PBKDF2-HMAC-SHA256 c=4096", out32, 32,
        "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a");

    /* RFC 5869 HKDF-SHA256 Test Case 1 */
    uint8_t ikm[22], salt[13], info[10], prk[32], okm[42];
    from_hex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b", ikm, 22);
    from_hex("000102030405060708090a0b0c", salt, 13);
    from_hex("f0f1f2f3f4f5f6f7f8f9", info, 10);
    syntra_crypto_hkdf_extract_raw(salt, 13, ikm, 22, prk);
    assert_hex_eq("HKDF-SHA256 TC1 PRK", prk, 32,
        "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5");
    assert(syntra_crypto_hkdf_expand_raw(prk, 32, info, 10, okm, 42) == 0);
    assert_hex_eq("HKDF-SHA256 TC1 OKM", okm, 42,
        "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865");
}

static void test_chacha20_poly1305_rfc8439(void) {
    /* RFC 8439 Section 2.8.2 */
    uint8_t key[32], nonce[12], aad[12];
    from_hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f", key, 32);
    from_hex("070000004041424344454647", nonce, 12);
    from_hex("50515253c0c1c2c3c4c5c6c7", aad, 12);
    const char* pt_str = "Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    size_t pt_len = strlen(pt_str);
    assert(pt_len == 114);

    uint8_t ct[114], tag[16], dec[114];
    assert(syntra_crypto_chacha20poly1305_seal_raw(key, nonce, aad, 12, (const uint8_t*)pt_str, pt_len, ct, tag) == 0);
    assert_hex_eq("RFC8439 CT", ct, 114,
        "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d6"
        "3dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b36"
        "92ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc"
        "3ff4def08e4b7a9de576d26586cec64b6116");
    assert_hex_eq("RFC8439 Tag", tag, 16, "1ae10b594f09e26a7e902ecbd0600691");

    assert(syntra_crypto_chacha20poly1305_open_raw(key, nonce, aad, 12, ct, 114, tag, dec) == 0);
    assert(memcmp(dec, pt_str, 114) == 0);

    /* Tamper test: flip 1 bit in tag -> must fail and zeroize dec */
    tag[0] ^= 1;
    assert(syntra_crypto_chacha20poly1305_open_raw(key, nonce, aad, 12, ct, 114, tag, dec) == -1);
    for (size_t i = 0; i < 114; i++) assert(dec[i] == 0);
}

static void test_aes256_gcm_nist(void) {
    /* NIST SP 800-38D Test Case 13 (empty PT & AAD) */
    uint8_t key[32] = {0}, nonce[12] = {0}, tag[16];
    assert(syntra_crypto_aes256gcm_seal_raw(key, nonce, NULL, 0, NULL, 0, NULL, tag) == 0);
    assert_hex_eq("AES-256-GCM NIST TC13 Tag", tag, 16, "530f8afbc74536b9a963b4f1c4cb738b");
    assert(syntra_crypto_aes256gcm_open_raw(key, nonce, NULL, 0, NULL, 0, tag, NULL) == 0);

    /* NIST SP 800-38D Test Case 16 (60-byte PT + 20-byte AAD) */
    uint8_t key16[32], iv16[12], pt16[60], aad16[20], ct16[60], dec16[60];
    from_hex("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308", key16, 32);
    from_hex("cafebabefacedbaddecaf888", iv16, 12);
    from_hex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72"
             "1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39", pt16, 60);
    from_hex("feedfacedeadbeeffeedfacedeadbeefabaddad2", aad16, 20);
    assert(syntra_crypto_aes256gcm_seal_raw(key16, iv16, aad16, 20, pt16, 60, ct16, tag) == 0);
    assert_hex_eq("AES-256-GCM NIST TC16 CT", ct16, 60,
        "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa"
        "8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662");
    assert_hex_eq("AES-256-GCM NIST TC16 Tag", tag, 16, "76fc6ece0f4e1768cddf8853bb2d551b");
    assert(syntra_crypto_aes256gcm_open_raw(key16, iv16, aad16, 20, ct16, 60, tag, dec16) == 0);
    assert(memcmp(dec16, pt16, 60) == 0);

    /* Tamper AAD -> must fail and zeroize dec16 */
    aad16[5] ^= 0x80;
    assert(syntra_crypto_aes256gcm_open_raw(key16, iv16, aad16, 20, ct16, 60, tag, dec16) == -1);
    for (size_t i = 0; i < 60; i++) assert(dec16[i] == 0);
}

static void test_ed25519_rfc8032(void) {
    /* RFC 8032 Section 7.1 TEST 1 (empty message) */
    uint8_t seed1[32], pub1[32], sig1[64];
    from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60", seed1, 32);
    assert(syntra_crypto_ed25519_public_key_raw(seed1, pub1) == 0);
    assert_hex_eq("Ed25519 RFC8032 T1 Pub", pub1, 32,
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    assert(syntra_crypto_ed25519_sign_raw(seed1, NULL, 0, sig1) == 0);
    assert_hex_eq("Ed25519 RFC8032 T1 Sig", sig1, 64,
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b");
    assert(syntra_crypto_ed25519_verify_raw(pub1, NULL, 0, sig1) == 1);

    /* RFC 8032 Section 7.1 TEST 2 (msg = 0x72) */
    uint8_t seed2[32], pub2[32], sig2[64];
    uint8_t msg2[1] = {0x72};
    from_hex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb", seed2, 32);
    assert(syntra_crypto_ed25519_public_key_raw(seed2, pub2) == 0);
    assert_hex_eq("Ed25519 RFC8032 T2 Pub", pub2, 32,
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
    assert(syntra_crypto_ed25519_sign_raw(seed2, msg2, 1, sig2) == 0);
    assert_hex_eq("Ed25519 RFC8032 T2 Sig", sig2, 64,
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
        "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00");
    assert(syntra_crypto_ed25519_verify_raw(pub2, msg2, 1, sig2) == 1);

    /* Reject tampered msg and non-canonical S >= L */
    msg2[0] = 0x73;
    assert(syntra_crypto_ed25519_verify_raw(pub2, msg2, 1, sig2) == 0);
    msg2[0] = 0x72;
    uint8_t malleable[64];
    memcpy(malleable, sig2, 64);
    /* Add L to S (making S >= L) */
    uint64_t carry = 0;
    for (int i = 0; i < 32; i++) {
        uint64_t sum = (uint64_t)malleable[32 + i] + SC_L[i] + carry;
        malleable[32 + i] = (uint8_t)(sum & 0xff);
        carry = sum >> 8;
    }
    assert(syntra_crypto_ed25519_verify_raw(pub2, msg2, 1, malleable) == 0);
}

int main(void) {
    test_ct_and_zeroize();
    test_sha_hmac_pbkdf2_hkdf();
    test_chacha20_poly1305_rfc8439();
    test_aes256_gcm_nist();
    test_ed25519_rfc8032();
    printf("ALL PHASE 3 CRYPTO VECTORS PASSED (ASan+UBSan clean)\n");
    return 0;
}
