//! Safe Rust FFI bridge to `native/syntra_crypto.c`.
//! Used by the Syntra interpreter (`eval.rs`) so interpreter and native AOT
//! binaries execute the exact same constant-time C cryptographic primitives.

use std::ffi::c_int;

unsafe extern "C" {
    fn syntra_crypto_zeroize_buf(ptr: *mut u8, len: usize);
    fn syntra_crypto_ct_memeq(a: *const u8, a_len: usize, b: *const u8, b_len: usize) -> c_int;
    fn syntra_crypto_ct_select_i64(cond: i64, if_true: i64, if_false: i64) -> i64;
    fn syntra_crypto_sha256_raw(data: *const u8, len: usize, out32: *mut u8);
    fn syntra_crypto_sha512_raw(data: *const u8, len: usize, out64: *mut u8);
    fn syntra_crypto_hmac_sha256_raw(
        key: *const u8,
        key_len: usize,
        msg: *const u8,
        msg_len: usize,
        out32: *mut u8,
    );
    fn syntra_crypto_pbkdf2_hmac_sha256_raw(
        password: *const u8,
        password_len: usize,
        salt: *const u8,
        salt_len: usize,
        iterations: u32,
        out: *mut u8,
        dk_len: usize,
    ) -> c_int;
    fn syntra_crypto_hkdf_extract_raw(
        salt: *const u8,
        salt_len: usize,
        ikm: *const u8,
        ikm_len: usize,
        prk32: *mut u8,
    );
    fn syntra_crypto_hkdf_expand_raw(
        prk: *const u8,
        prk_len: usize,
        info: *const u8,
        info_len: usize,
        okm: *mut u8,
        okm_len: usize,
    ) -> c_int;
    fn syntra_crypto_chacha20poly1305_seal_raw(
        key32: *const u8,
        nonce12: *const u8,
        aad: *const u8,
        aad_len: usize,
        pt: *const u8,
        pt_len: usize,
        ct_out: *mut u8,
        tag16_out: *mut u8,
    ) -> c_int;
    fn syntra_crypto_chacha20poly1305_open_raw(
        key32: *const u8,
        nonce12: *const u8,
        aad: *const u8,
        aad_len: usize,
        ct: *const u8,
        ct_len: usize,
        tag16: *const u8,
        pt_out: *mut u8,
    ) -> c_int;
    fn syntra_crypto_aes256gcm_seal_raw(
        key32: *const u8,
        nonce12: *const u8,
        aad: *const u8,
        aad_len: usize,
        pt: *const u8,
        pt_len: usize,
        ct_out: *mut u8,
        tag16_out: *mut u8,
    ) -> c_int;
    fn syntra_crypto_aes256gcm_open_raw(
        key32: *const u8,
        nonce12: *const u8,
        aad: *const u8,
        aad_len: usize,
        ct: *const u8,
        ct_len: usize,
        tag16: *const u8,
        pt_out: *mut u8,
    ) -> c_int;
    fn syntra_crypto_ed25519_public_key_raw(seed32: *const u8, pub32_out: *mut u8) -> c_int;
    fn syntra_crypto_ed25519_sign_raw(
        seed32: *const u8,
        msg: *const u8,
        msg_len: usize,
        sig64_out: *mut u8,
    ) -> c_int;
    fn syntra_crypto_ed25519_verify_raw(
        pub32: *const u8,
        msg: *const u8,
        msg_len: usize,
        sig64: *const u8,
    ) -> c_int;
    fn syntra_crypto_hmac_sha512_raw(
        key: *const u8,
        key_len: usize,
        msg: *const u8,
        msg_len: usize,
        out64: *mut u8,
    );
    fn syntra_crypto_rsa_sha256_verify_raw(
        n_bytes: *const u8,
        n_len: usize,
        e_bytes: *const u8,
        e_len: usize,
        msg: *const u8,
        msg_len: usize,
        sig: *const u8,
        sig_len: usize,
    ) -> c_int;
    fn syntra_crypto_ecdsa_p256_public_key_raw(
        priv32: *const u8,
        pub_x32_out: *mut u8,
        pub_y32_out: *mut u8,
    ) -> c_int;
    fn syntra_crypto_ecdsa_p256_sign_raw(
        priv32: *const u8,
        msg: *const u8,
        msg_len: usize,
        sig64_out: *mut u8,
    ) -> c_int;
    fn syntra_crypto_ecdsa_p256_verify_raw(
        pub_x32: *const u8,
        pub_y32: *const u8,
        msg: *const u8,
        msg_len: usize,
        sig64: *const u8,
    ) -> c_int;
}

pub fn zeroize_bytes(buf: &mut [u8]) {
    if !buf.is_empty() {
        unsafe { syntra_crypto_zeroize_buf(buf.as_mut_ptr(), buf.len()) };
    }
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    unsafe { syntra_crypto_ct_memeq(a.as_ptr(), a.len(), b.as_ptr(), b.len()) == 1 }
}

pub fn ct_select(cond: i64, if_true: i64, if_false: i64) -> i64 {
    unsafe { syntra_crypto_ct_select_i64(cond, if_true, if_false) }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    unsafe { syntra_crypto_sha256_raw(data.as_ptr(), data.len(), out.as_mut_ptr()) };
    out
}

pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    unsafe { syntra_crypto_sha512_raw(data.as_ptr(), data.len(), out.as_mut_ptr()) };
    out
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    unsafe {
        syntra_crypto_hmac_sha256_raw(
            key.as_ptr(),
            key.len(),
            msg.as_ptr(),
            msg.len(),
            out.as_mut_ptr(),
        );
    }
    out
}

pub fn pbkdf2_hmac_sha256(
    password: &[u8],
    salt: &[u8],
    iterations: i64,
    dk_len: i64,
) -> Result<Vec<u8>, String> {
    if !(1..=10_000_000).contains(&iterations) {
        return Err(format!(
            "PBKDF2 iterations must be in 1..=10000000, got {iterations}"
        ));
    }
    if !(1..=1_048_576).contains(&dk_len) {
        return Err(format!("PBKDF2 dkLen must be in 1..=1048576, got {dk_len}"));
    }
    let mut out = vec![0u8; dk_len as usize];
    let rc = unsafe {
        syntra_crypto_pbkdf2_hmac_sha256_raw(
            password.as_ptr(),
            password.len(),
            salt.as_ptr(),
            salt.len(),
            iterations as u32,
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc != 0 {
        return Err("PBKDF2-HMAC-SHA256 derivation failed".to_string());
    }
    Ok(out)
}

pub fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> [u8; 32] {
    let mut prk = [0u8; 32];
    unsafe {
        syntra_crypto_hkdf_extract_raw(
            salt.as_ptr(),
            salt.len(),
            ikm.as_ptr(),
            ikm.len(),
            prk.as_mut_ptr(),
        );
    }
    prk
}

pub fn hkdf_expand(prk: &[u8], info: &[u8], okm_len: i64) -> Result<Vec<u8>, String> {
    if prk.len() < 32 {
        return Err(format!(
            "HKDF PRK must be at least 32 bytes, got {}",
            prk.len()
        ));
    }
    if !(1..=255 * 32).contains(&okm_len) {
        return Err(format!(
            "HKDF output length must be in 1..=8160, got {okm_len}"
        ));
    }
    let mut out = vec![0u8; okm_len as usize];
    let rc = unsafe {
        syntra_crypto_hkdf_expand_raw(
            prk.as_ptr(),
            prk.len(),
            info.as_ptr(),
            info.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if rc != 0 {
        return Err("HKDF-SHA256 expand failed".to_string());
    }
    Ok(out)
}

pub fn chacha20poly1305_seal(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    pt: &[u8],
) -> Result<Vec<u8>, String> {
    if key.len() != 32 {
        return Err(format!(
            "ChaCha20-Poly1305 key must be 32 bytes, got {}",
            key.len()
        ));
    }
    if nonce.len() != 12 {
        return Err(format!(
            "ChaCha20-Poly1305 nonce must be 12 bytes, got {}",
            nonce.len()
        ));
    }
    let mut out = vec![0u8; pt.len() + 16];
    let (ct_slice, tag_slice) = out.split_at_mut(pt.len());
    let rc = unsafe {
        syntra_crypto_chacha20poly1305_seal_raw(
            key.as_ptr(),
            nonce.as_ptr(),
            aad.as_ptr(),
            aad.len(),
            pt.as_ptr(),
            pt.len(),
            ct_slice.as_mut_ptr(),
            tag_slice.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return Err("ChaCha20-Poly1305 seal failed".to_string());
    }
    Ok(out)
}

pub fn chacha20poly1305_open(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    ct_and_tag: &[u8],
) -> Result<Vec<u8>, String> {
    if key.len() != 32 {
        return Err(format!(
            "ChaCha20-Poly1305 key must be 32 bytes, got {}",
            key.len()
        ));
    }
    if nonce.len() != 12 {
        return Err(format!(
            "ChaCha20-Poly1305 nonce must be 12 bytes, got {}",
            nonce.len()
        ));
    }
    if ct_and_tag.len() < 16 {
        return Err("ChaCha20-Poly1305 ciphertext too short (missing 16-byte tag)".to_string());
    }
    let ct_len = ct_and_tag.len() - 16;
    let (ct, tag) = ct_and_tag.split_at(ct_len);
    let mut pt = vec![0u8; ct_len];
    let rc = unsafe {
        syntra_crypto_chacha20poly1305_open_raw(
            key.as_ptr(),
            nonce.as_ptr(),
            aad.as_ptr(),
            aad.len(),
            ct.as_ptr(),
            ct.len(),
            tag.as_ptr(),
            pt.as_mut_ptr(),
        )
    };
    if rc != 0 {
        zeroize_bytes(&mut pt);
        return Err("ChaCha20-Poly1305 authentication tag verification failed".to_string());
    }
    Ok(pt)
}

pub fn aes256gcm_seal(key: &[u8], nonce: &[u8], aad: &[u8], pt: &[u8]) -> Result<Vec<u8>, String> {
    if key.len() != 32 {
        return Err(format!(
            "AES-256-GCM key must be 32 bytes, got {}",
            key.len()
        ));
    }
    if nonce.len() != 12 {
        return Err(format!(
            "AES-256-GCM nonce must be 12 bytes, got {}",
            nonce.len()
        ));
    }
    let mut out = vec![0u8; pt.len() + 16];
    let (ct_slice, tag_slice) = out.split_at_mut(pt.len());
    let rc = unsafe {
        syntra_crypto_aes256gcm_seal_raw(
            key.as_ptr(),
            nonce.as_ptr(),
            aad.as_ptr(),
            aad.len(),
            pt.as_ptr(),
            pt.len(),
            ct_slice.as_mut_ptr(),
            tag_slice.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return Err("AES-256-GCM seal failed".to_string());
    }
    Ok(out)
}

pub fn aes256gcm_open(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    ct_and_tag: &[u8],
) -> Result<Vec<u8>, String> {
    if key.len() != 32 {
        return Err(format!(
            "AES-256-GCM key must be 32 bytes, got {}",
            key.len()
        ));
    }
    if nonce.len() != 12 {
        return Err(format!(
            "AES-256-GCM nonce must be 12 bytes, got {}",
            nonce.len()
        ));
    }
    if ct_and_tag.len() < 16 {
        return Err("AES-256-GCM ciphertext too short (missing 16-byte tag)".to_string());
    }
    let ct_len = ct_and_tag.len() - 16;
    let (ct, tag) = ct_and_tag.split_at(ct_len);
    let mut pt = vec![0u8; ct_len];
    let rc = unsafe {
        syntra_crypto_aes256gcm_open_raw(
            key.as_ptr(),
            nonce.as_ptr(),
            aad.as_ptr(),
            aad.len(),
            ct.as_ptr(),
            ct.len(),
            tag.as_ptr(),
            pt.as_mut_ptr(),
        )
    };
    if rc != 0 {
        zeroize_bytes(&mut pt);
        return Err("AES-256-GCM authentication tag verification failed".to_string());
    }
    Ok(pt)
}

pub fn ed25519_public_key(seed: &[u8]) -> Result<[u8; 32], String> {
    if seed.len() != 32 {
        return Err(format!("Ed25519 seed must be 32 bytes, got {}", seed.len()));
    }
    let mut pubkey = [0u8; 32];
    let rc = unsafe { syntra_crypto_ed25519_public_key_raw(seed.as_ptr(), pubkey.as_mut_ptr()) };
    if rc != 0 {
        return Err("Ed25519 public key derivation failed".to_string());
    }
    Ok(pubkey)
}

pub fn ed25519_sign(seed: &[u8], msg: &[u8]) -> Result<[u8; 64], String> {
    if seed.len() != 32 {
        return Err(format!("Ed25519 seed must be 32 bytes, got {}", seed.len()));
    }
    let mut sig = [0u8; 64];
    let rc = unsafe {
        syntra_crypto_ed25519_sign_raw(seed.as_ptr(), msg.as_ptr(), msg.len(), sig.as_mut_ptr())
    };
    if rc != 0 {
        return Err("Ed25519 signing failed".to_string());
    }
    Ok(sig)
}

pub fn ed25519_verify(pubkey: &[u8], msg: &[u8], sig: &[u8]) -> Result<bool, String> {
    if pubkey.len() != 32 {
        return Err(format!(
            "Ed25519 public key must be 32 bytes, got {}",
            pubkey.len()
        ));
    }
    if sig.len() != 64 {
        return Err(format!(
            "Ed25519 signature must be 64 bytes, got {}",
            sig.len()
        ));
    }
    let ok = unsafe {
        syntra_crypto_ed25519_verify_raw(pubkey.as_ptr(), msg.as_ptr(), msg.len(), sig.as_ptr())
    };
    Ok(ok == 1)
}

pub fn hmac_sha512(key: &[u8], msg: &[u8]) -> [u8; 64] {
    let mut out = [0u8; 64];
    unsafe {
        syntra_crypto_hmac_sha512_raw(
            key.as_ptr(),
            key.len(),
            msg.as_ptr(),
            msg.len(),
            out.as_mut_ptr(),
        );
    }
    out
}

pub fn rsa_sha256_verify(n_bytes: &[u8], e_bytes: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let ok = unsafe {
        syntra_crypto_rsa_sha256_verify_raw(
            n_bytes.as_ptr(),
            n_bytes.len(),
            e_bytes.as_ptr(),
            e_bytes.len(),
            msg.as_ptr(),
            msg.len(),
            sig.as_ptr(),
            sig.len(),
        )
    };
    ok == 1
}

pub fn ecdsa_p256_public_key(priv32: &[u8]) -> Result<[u8; 64], String> {
    if priv32.len() != 32 {
        return Err(format!(
            "ECDSA P-256 private key must be 32 bytes, got {}",
            priv32.len()
        ));
    }
    let mut pub64 = [0u8; 64];
    let rc = unsafe {
        syntra_crypto_ecdsa_p256_public_key_raw(
            priv32.as_ptr(),
            pub64.as_mut_ptr(),
            pub64.as_mut_ptr().add(32),
        )
    };
    if rc != 0 {
        return Err("ECDSA P-256 private key out of range [1, n-1]".to_string());
    }
    Ok(pub64)
}

pub fn ecdsa_p256_sign(priv32: &[u8], msg: &[u8]) -> Result<[u8; 64], String> {
    if priv32.len() != 32 {
        return Err(format!(
            "ECDSA P-256 private key must be 32 bytes, got {}",
            priv32.len()
        ));
    }
    let mut sig = [0u8; 64];
    let rc = unsafe {
        syntra_crypto_ecdsa_p256_sign_raw(
            priv32.as_ptr(),
            msg.as_ptr(),
            msg.len(),
            sig.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return Err("ECDSA P-256 signing failed".to_string());
    }
    Ok(sig)
}

pub fn ecdsa_p256_verify(pub_x: &[u8], pub_y: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    if pub_x.len() != 32 || pub_y.len() != 32 || sig.len() != 64 {
        return false;
    }
    let ok = unsafe {
        syntra_crypto_ecdsa_p256_verify_raw(
            pub_x.as_ptr(),
            pub_y.as_ptr(),
            msg.as_ptr(),
            msg.len(),
            sig.as_ptr(),
        )
    };
    ok == 1
}
