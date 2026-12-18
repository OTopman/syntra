use sha2::{Digest, Sha512};

const MASK51: u64 = (1u64 << 51) - 1;

/// Curve order L = 2^252 + 27742317777372353535851937790883648493 (little-endian).
const L_BYTES: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

/// Field element in GF(2^255 - 19) stored in 5 radix-2^51 limbs.
#[derive(Clone, Copy)]
struct Fe([u64; 5]);

impl Fe {
    const ZERO: Self = Self([0, 0, 0, 0, 0]);
    const ONE: Self = Self([1, 0, 0, 0, 0]);
    // d = -121665 / 121666 mod p
    const D: Self = Self([
        0x00034dca135978a3,
        0x0001a8283b156ebd,
        0x0005e7a26001c029,
        0x000739c663a03cbb,
        0x00052036cee2b6ff,
    ]);
    // sqrt(-1) mod p = 2^((p - 1) / 4) mod p
    const SQRT_M1: Self = Self([
        0x00061b274a0ea0b0,
        0x0000d5a5fc8f189d,
        0x0007ef5e9cbd0c60,
        0x00078595a6804c9e,
        0x0002b8324804fc1d,
    ]);

    fn reduce_limbs(mut l: [u64; 5]) -> Self {
        for _ in 0..2 {
            let c0 = l[0] >> 51;
            l[0] &= MASK51;
            l[1] += c0;
            let c1 = l[1] >> 51;
            l[1] &= MASK51;
            l[2] += c1;
            let c2 = l[2] >> 51;
            l[2] &= MASK51;
            l[3] += c2;
            let c3 = l[3] >> 51;
            l[3] &= MASK51;
            l[4] += c3;
            let c4 = l[4] >> 51;
            l[4] &= MASK51;
            l[0] += c4 * 19;
        }
        Self(l)
    }

    fn canonical(self) -> Self {
        let mut r = Self::reduce_limbs(self.0).0;
        // Propagate any residual carry from the final *19 wrap so every limb is < 2^51.
        let c0 = r[0] >> 51;
        r[0] &= MASK51;
        r[1] += c0;
        let c1 = r[1] >> 51;
        r[1] &= MASK51;
        r[2] += c1;
        let c2 = r[2] >> 51;
        r[2] &= MASK51;
        r[3] += c2;
        let c3 = r[3] >> 51;
        r[3] &= MASK51;
        r[4] += c3;

        // Branchless constant-time subtraction q = r - p (p = 2^255 - 19).
        let mut q = [0u64; 5];
        let mut borrow = 0u64;
        for i in 0..5 {
            let p_limb = if i == 0 { MASK51 - 18 } else { MASK51 };
            let diff = r[i].wrapping_sub(p_limb).wrapping_sub(borrow);
            borrow = diff >> 63;
            q[i] = diff & MASK51;
        }
        let use_q = std::hint::black_box((borrow ^ 1).wrapping_neg());
        let use_r = !use_q;
        for i in 0..5 {
            r[i] = (q[i] & use_q) | (r[i] & use_r);
        }
        Self(r)
    }

    fn from_bytes(bytes: &[u8; 32]) -> Self {
        let mut l = [0u64; 5];
        let mut bit_pos = 0usize;
        for &b in bytes {
            for b_bit in 0..8 {
                let limb_idx = bit_pos / 51;
                let limb_shift = bit_pos % 51;
                if (b >> b_bit) & 1 == 1 {
                    l[limb_idx] |= 1u64 << limb_shift;
                }
                bit_pos += 1;
                if bit_pos == 255 {
                    break;
                }
            }
            if bit_pos == 255 {
                break;
            }
        }
        Self(l)
    }

    fn to_bytes(self) -> [u8; 32] {
        let c = self.canonical().0;
        let mut out = [0u8; 32];
        for bit_pos in 0..255usize {
            let limb_idx = bit_pos / 51;
            let limb_shift = bit_pos % 51;
            let bit = ((c[limb_idx] >> limb_shift) & 1) as u8;
            out[bit_pos / 8] |= bit << (bit_pos % 8);
        }
        out
    }

    fn add(self, rhs: Self) -> Self {
        Self::reduce_limbs([
            self.0[0] + rhs.0[0],
            self.0[1] + rhs.0[1],
            self.0[2] + rhs.0[2],
            self.0[3] + rhs.0[3],
            self.0[4] + rhs.0[4],
        ])
    }

    fn sub(self, rhs: Self) -> Self {
        let r = Self::reduce_limbs(rhs.0).0;
        Self::reduce_limbs([
            self.0[0] + (2 * (MASK51 - 18)) - r[0],
            self.0[1] + (2 * MASK51) - r[1],
            self.0[2] + (2 * MASK51) - r[2],
            self.0[3] + (2 * MASK51) - r[3],
            self.0[4] + (2 * MASK51) - r[4],
        ])
    }

    fn neg(self) -> Self {
        Self::ZERO.sub(self)
    }

    fn mul(self, rhs: Self) -> Self {
        let a = self.0;
        let b = rhs.0;
        let a0 = a[0] as u128;
        let a1 = a[1] as u128;
        let a2 = a[2] as u128;
        let a3 = a[3] as u128;
        let a4 = a[4] as u128;
        let b0 = b[0] as u128;
        let b1 = b[1] as u128;
        let b2 = b[2] as u128;
        let b3 = b[3] as u128;
        let b4 = b[4] as u128;
        let b1_19 = b1 * 19;
        let b2_19 = b2 * 19;
        let b3_19 = b3 * 19;
        let b4_19 = b4 * 19;

        let mut t0 = a0 * b0 + a1 * b4_19 + a2 * b3_19 + a3 * b2_19 + a4 * b1_19;
        let mut t1 = a0 * b1 + a1 * b0 + a2 * b4_19 + a3 * b3_19 + a4 * b2_19;
        let mut t2 = a0 * b2 + a1 * b1 + a2 * b0 + a3 * b4_19 + a4 * b3_19;
        let mut t3 = a0 * b3 + a1 * b2 + a2 * b1 + a3 * b0 + a4 * b4_19;
        let mut t4 = a0 * b4 + a1 * b3 + a2 * b2 + a3 * b1 + a4 * b0;

        t1 += t0 >> 51;
        t0 &= MASK51 as u128;
        t2 += t1 >> 51;
        t1 &= MASK51 as u128;
        t3 += t2 >> 51;
        t2 &= MASK51 as u128;
        t4 += t3 >> 51;
        t3 &= MASK51 as u128;
        t0 += (t4 >> 51) * 19;
        t4 &= MASK51 as u128;
        t1 += t0 >> 51;
        t0 &= MASK51 as u128;

        Self([t0 as u64, t1 as u64, t2 as u64, t3 as u64, t4 as u64])
    }

    fn sq(self) -> Self {
        self.mul(self)
    }

    fn pow_bits(self, exp_be: &[u8; 32]) -> Self {
        let mut res = Self::ONE;
        for &byte in exp_be {
            for bit in (0..8).rev() {
                res = res.sq();
                if (byte >> bit) & 1 == 1 {
                    res = res.mul(self);
                }
            }
        }
        res
    }

    /// Modular inverse: x^(p - 2) mod p
    fn invert(self) -> Self {
        // p - 2 = 2^255 - 21 = 0x7fff...ffeb
        let mut exp = [0xffu8; 32];
        exp[0] = 0x7f;
        exp[31] = 0xeb;
        self.pow_bits(&exp)
    }

    fn is_zero(self) -> bool {
        self.canonical().0 == [0, 0, 0, 0, 0]
    }

    fn cswap(a: &mut Self, b: &mut Self, swap: u8) {
        let mask = std::hint::black_box((u64::from(swap & 1)).wrapping_neg());
        for i in 0..5 {
            let diff = mask & (a.0[i] ^ b.0[i]);
            a.0[i] ^= diff;
            b.0[i] ^= diff;
        }
    }

    fn zeroize(&mut self) {
        for limb in &mut self.0 {
            unsafe {
                std::ptr::write_volatile(limb, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

/// Extended twisted Edwards point (X:Y:Z:T) where x = X/Z, y = Y/Z, x*y = T/Z.
#[derive(Clone, Copy)]
struct Point {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

impl Point {
    const IDENTITY: Self = Self {
        x: Fe::ZERO,
        y: Fe::ONE,
        z: Fe::ONE,
        t: Fe::ZERO,
    };

    fn basepoint() -> Self {
        let bx = Fe::from_bytes(&[
            0x1a, 0xd5, 0x25, 0x8f, 0x60, 0x2d, 0x56, 0xc9, 0xb2, 0xa7, 0x25, 0x95, 0x60, 0xc7,
            0x2c, 0x69, 0x5c, 0xdc, 0xd6, 0xfd, 0x31, 0xe2, 0xa4, 0xc0, 0xfe, 0x53, 0x6e, 0xcd,
            0xd3, 0x36, 0x69, 0x21,
        ]);
        let by = Fe::from_bytes(&[
            0x58, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
            0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
            0x66, 0x66, 0x66, 0x66,
        ]);
        Self {
            x: bx,
            y: by,
            z: Fe::ONE,
            t: bx.mul(by),
        }
    }

    fn add(self, other: Self) -> Self {
        // Explicit unified addition formula for a = -1 twisted Edwards curve (RFC 8032 §5.1.4)
        let a = self.y.sub(self.x).mul(other.y.sub(other.x));
        let b = self.y.add(self.x).mul(other.y.add(other.x));
        let c = self.t.mul(Fe::D.add(Fe::D)).mul(other.t);
        let d = self.z.mul(other.z);
        let d = d.add(d);
        let e = b.sub(a);
        let f = d.sub(c);
        let g = d.add(c);
        let h = b.add(a);
        Self {
            x: e.mul(f),
            y: g.mul(h),
            z: f.mul(g),
            t: e.mul(h),
        }
    }

    fn double(self) -> Self {
        self.add(self)
    }

    fn cswap(a: &mut Self, b: &mut Self, swap: u8) {
        Fe::cswap(&mut a.x, &mut b.x, swap);
        Fe::cswap(&mut a.y, &mut b.y, swap);
        Fe::cswap(&mut a.z, &mut b.z, swap);
        Fe::cswap(&mut a.t, &mut b.t, swap);
    }

    fn zeroize(&mut self) {
        self.x.zeroize();
        self.y.zeroize();
        self.z.zeroize();
        self.t.zeroize();
    }

    fn is_identity(self) -> bool {
        self.x.is_zero() && self.y.sub(self.z).is_zero()
    }

    fn is_small_order(self) -> bool {
        self.double().double().double().is_identity()
    }

    fn scalar_mul(self, scalar: &[u8; 32]) -> Self {
        // Branchless constant-time Montgomery ladder over all 256 bits
        let mut r0 = Self::IDENTITY;
        let mut r1 = self;
        for byte_idx in (0..32).rev() {
            for bit_idx in (0..8).rev() {
                let bit = (scalar[byte_idx] >> bit_idx) & 1;
                Self::cswap(&mut r0, &mut r1, bit);
                r1 = r0.add(r1);
                r0 = r0.double();
                Self::cswap(&mut r0, &mut r1, bit);
            }
        }
        r1.zeroize();
        r0
    }

    fn encode(self) -> [u8; 32] {
        let z_inv = self.z.invert();
        let x = self.x.mul(z_inv);
        let y = self.y.mul(z_inv);
        let x_bytes = x.to_bytes();
        let mut y_bytes = y.to_bytes();
        y_bytes[31] |= (x_bytes[0] & 1) << 7;
        y_bytes
    }

    fn decode(bytes: &[u8; 32]) -> Result<Self, String> {
        let sign = (bytes[31] >> 7) & 1;
        let mut y_raw = *bytes;
        y_raw[31] &= 0x7f;

        // Enforce canonical encoding y < p (RFC 8032 §5.1.3)
        let y = Fe::from_bytes(&y_raw);
        if y.to_bytes() != y_raw {
            return Err("non-canonical Ed25519 point encoding".to_string());
        }

        let y2 = y.sq();
        let u = y2.sub(Fe::ONE);
        let v = Fe::D.mul(y2).add(Fe::ONE);
        let uv3 = u.mul(v.sq()).mul(v);
        let uv7 = uv3.mul(v.sq().sq());
        // (p - 5) / 8 = 2^252 - 3 = 0x0fff...fffd
        let mut p5_8 = [0xffu8; 32];
        p5_8[0] = 0x0f;
        p5_8[31] = 0xfd;
        let x_cand = uv3.mul(uv7.pow_bits(&p5_8));
        let check = v.mul(x_cand.sq());
        let mut x = if check.sub(u).is_zero() {
            x_cand
        } else if check.add(u).is_zero() {
            x_cand.mul(Fe::SQRT_M1)
        } else {
            return Err("Ed25519 point is not on the curve".to_string());
        };

        if x.is_zero() && sign == 1 {
            return Err("non-canonical negative zero x coordinate in Ed25519 point".to_string());
        }
        if (x.to_bytes()[0] & 1) != sign {
            x = x.neg();
        }

        Ok(Self {
            x,
            y,
            z: Fe::ONE,
            t: x.mul(y),
        })
    }

    fn equals(self, other: Self) -> bool {
        // Check X1*Z2 == X2*Z1 and Y1*Z2 == Y2*Z1 without inversion
        let x_eq = self.x.mul(other.z).sub(other.x.mul(self.z)).is_zero();
        let y_eq = self.y.mul(other.z).sub(other.y.mul(self.z)).is_zero();
        x_eq && y_eq
    }
}

fn scalar_is_canonical(s: &[u8; 32]) -> bool {
    // Compare s < L_BYTES in big-endian index order (from MSB index 31 down to 0).
    for i in (0..32).rev() {
        if s[i] < L_BYTES[i] {
            return true;
        }
        if s[i] > L_BYTES[i] {
            return false;
        }
    }
    false
}

/// Constant-time reduction modulo L over a 512-bit little-endian integer.
/// Uses fixed-iteration branchless subtraction and conditional mask selection so neither
/// timing nor control flow depends on secret nonces `r` or secret scalars `s`.
fn scalar_reduce_512(input: &[u8; 64]) -> [u8; 32] {
    let mut rem = [0u8; 33]; // extra top byte so doubling never overflows 256 bits
    let mut cand = [0u8; 33];
    for byte_idx in (0..64).rev() {
        for bit_idx in (0..8).rev() {
            // rem = (rem << 1) | bit
            let mut carry = (input[byte_idx] >> bit_idx) & 1;
            for b in &mut rem {
                let next_carry = (*b >> 7) & 1;
                *b = (*b << 1) | carry;
                carry = next_carry;
            }
            // Branchless cand = rem - L; borrow == 0 iff rem >= L.
            let mut borrow: u16 = 0;
            for i in 0..33 {
                let l_b = if i < 32 { L_BYTES[i] as u16 } else { 0u16 };
                let sub = (rem[i] as u16).wrapping_sub(l_b).wrapping_sub(borrow);
                cand[i] = (sub & 0xFF) as u8;
                borrow = (sub >> 15) & 1;
            }
            let keep_cand = std::hint::black_box(((borrow as u8) ^ 1).wrapping_neg()); // 0xFF if rem >= L, else 0x00
            let keep_rem = !keep_cand;
            for i in 0..33 {
                rem[i] = (cand[i] & keep_cand) | (rem[i] & keep_rem);
            }
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&rem[..32]);
    zeroize_bytes(&mut rem);
    zeroize_bytes(&mut cand);
    out
}

fn zeroize_u16s(buf: &mut [u16]) {
    for v in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(v, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

fn scalar_mul_add_mod_l(a: &[u8; 32], b: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let mut prod = [0u16; 64];
    for (i, &ai) in a.iter().enumerate() {
        let mut carry = 0u32;
        for (j, &bj) in b.iter().enumerate() {
            let acc = (prod[i + j] as u32) + (ai as u32) * (bj as u32) + carry;
            prod[i + j] = (acc & 0xff) as u16;
            carry = acc >> 8;
        }
        prod[i + 32] += carry as u16;
    }
    // Add c
    let mut carry = 0u16;
    for i in 0..64 {
        let ci = if i < 32 { c[i] as u16 } else { 0 };
        let sum = prod[i] + ci + carry;
        prod[i] = sum & 0xff;
        carry = sum >> 8;
    }
    let mut wide = [0u8; 64];
    for i in 0..64 {
        wide[i] = prod[i] as u8;
    }
    let reduced = scalar_reduce_512(&wide);
    zeroize_u16s(&mut prod);
    zeroize_bytes(&mut wide);
    reduced
}

fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

fn expand_seed(seed: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let mut hasher = Sha512::new();
    hasher.update(seed);
    let mut digest: [u8; 64] = hasher.finalize_reset().into();
    // Overwrite internal SHA-512 compression buffer after expanding the secret seed.
    hasher.update([0u8; 128]);
    let _ = hasher.finalize();
    let mut s = [0u8; 32];
    let mut prefix = [0u8; 32];
    s.copy_from_slice(&digest[0..32]);
    prefix.copy_from_slice(&digest[32..64]);
    zeroize_bytes(&mut digest);
    s[0] &= 248;
    s[31] &= 63;
    s[31] |= 64;
    (s, prefix)
}

/// Ed25519 (RFC 8032) signing keypair derived from a 32-byte seed.
#[derive(Clone)]
pub struct Ed25519KeyPair {
    seed: [u8; 32],
    public_key: [u8; 32],
}

impl Drop for Ed25519KeyPair {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.seed);
    }
}

impl Ed25519KeyPair {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let (mut s, mut prefix) = expand_seed(&seed);
        let mut pub_pt = Point::basepoint().scalar_mul(&s);
        let public_key = pub_pt.encode();
        pub_pt.zeroize();
        zeroize_bytes(&mut s);
        zeroize_bytes(&mut prefix);
        Self { seed, public_key }
    }

    pub fn from_seed_hex(hex_str: &str) -> Result<Self, String> {
        let mut bytes = parse_fixed_hex::<32>(hex_str, "Ed25519 signing seed")?;
        let kp = Self::from_seed(bytes);
        zeroize_bytes(&mut bytes);
        Ok(kp)
    }

    pub fn public_key(&self) -> &[u8; 32] {
        &self.public_key
    }

    pub fn public_key_hex(&self) -> String {
        to_hex_bytes(&self.public_key)
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        let (mut s, mut prefix) = expand_seed(&self.seed);
        let mut r_hasher = Sha512::new();
        r_hasher.update(prefix);
        r_hasher.update(message);
        let mut r_digest: [u8; 64] = r_hasher.finalize_reset().into();
        // Overwrite internal SHA-512 state after finalizing nonce derivation.
        r_hasher.update([0u8; 128]);
        let _ = r_hasher.finalize();
        let mut r = scalar_reduce_512(&r_digest);
        let mut r_point = Point::basepoint().scalar_mul(&r);
        let r_encoded = r_point.encode();
        r_point.zeroize();

        let mut k_hasher = Sha512::new();
        k_hasher.update(r_encoded);
        k_hasher.update(self.public_key);
        k_hasher.update(message);
        let k_digest: [u8; 64] = k_hasher.finalize().into();
        let k = scalar_reduce_512(&k_digest);

        let sig_s = scalar_mul_add_mod_l(&k, &s, &r);
        zeroize_bytes(&mut s);
        zeroize_bytes(&mut prefix);
        zeroize_bytes(&mut r_digest);
        zeroize_bytes(&mut r);
        let mut sig = [0u8; 64];
        sig[..32].copy_from_slice(&r_encoded);
        sig[32..].copy_from_slice(&sig_s);
        sig
    }
}

pub fn verify_ed25519_signature(
    public_key: &[u8; 32],
    message: &[u8],
    signature: &[u8; 64],
) -> Result<(), String> {
    let a_pt = Point::decode(public_key)?;
    if a_pt.is_small_order() {
        return Err("small-order Ed25519 public key rejected".to_string());
    }
    let mut r_bytes = [0u8; 32];
    let mut s_bytes = [0u8; 32];
    r_bytes.copy_from_slice(&signature[..32]);
    s_bytes.copy_from_slice(&signature[32..]);

    if !scalar_is_canonical(&s_bytes) {
        return Err("non-canonical Ed25519 signature scalar S >= L".to_string());
    }
    let r_pt = Point::decode(&r_bytes)?;
    if r_pt.is_small_order() {
        return Err("small-order Ed25519 signature R point rejected".to_string());
    }

    let mut k_hasher = Sha512::new();
    k_hasher.update(r_bytes);
    k_hasher.update(public_key);
    k_hasher.update(message);
    let k_digest: [u8; 64] = k_hasher.finalize().into();
    let k = scalar_reduce_512(&k_digest);

    // Strict cofactorless verification: [S]B == R + [k]A (rejects small-order torsion malleability).
    let lhs = Point::basepoint().scalar_mul(&s_bytes);
    let rhs = r_pt.add(a_pt.scalar_mul(&k));
    if lhs.equals(rhs) {
        Ok(())
    } else {
        Err("Ed25519 manifest signature verification failed".to_string())
    }
}

pub fn parse_fixed_hex<const N: usize>(hex: &str, label: &str) -> Result<[u8; N], String> {
    let trimmed = hex.trim();
    if trimmed.len() != N * 2 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid {label}: expected {} hex characters, found {}",
            N * 2,
            trimmed.len()
        ));
    }
    let mut out = [0u8; N];
    for i in 0..N {
        out[i] = u8::from_str_radix(&trimmed[i * 2..i * 2 + 2], 16)
            .map_err(|_| format!("invalid hexadecimal byte in {label}"))?;
    }
    Ok(out)
}

pub fn to_hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_decode(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn rfc8032_test_vectors_sign_and_verify() {
        // RFC 8032 Section 7.1 TEST 1 (empty message)
        let sk1 = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
        let pk1 = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
        let sig1 = "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
                    5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
        let kp1 = Ed25519KeyPair::from_seed_hex(sk1).unwrap();
        assert_eq!(kp1.public_key_hex(), pk1);
        let got1 = kp1.sign(b"");
        assert_eq!(to_hex_bytes(&got1), sig1);
        verify_ed25519_signature(kp1.public_key(), b"", &got1).unwrap();

        // RFC 8032 Section 7.1 TEST 2 (1 byte 0x72)
        let sk2 = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb";
        let pk2 = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
        let sig2 = "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
                    085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00";
        let kp2 = Ed25519KeyPair::from_seed_hex(sk2).unwrap();
        assert_eq!(kp2.public_key_hex(), pk2);
        let got2 = kp2.sign(&[0x72]);
        assert_eq!(to_hex_bytes(&got2), sig2);
        verify_ed25519_signature(kp2.public_key(), &[0x72], &got2).unwrap();

        // RFC 8032 Section 7.1 TEST 3 (2 bytes 0xaf82)
        let sk3 = "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7";
        let pk3 = "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025";
        let sig3 = "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac\
                    18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a";
        let kp3 = Ed25519KeyPair::from_seed_hex(sk3).unwrap();
        assert_eq!(kp3.public_key_hex(), pk3);
        let msg3 = hex_decode("af82");
        let got3 = kp3.sign(&msg3);
        assert_eq!(to_hex_bytes(&got3), sig3);
        verify_ed25519_signature(kp3.public_key(), &msg3, &got3).unwrap();

        // Tamper detection & non-canonical S rejection
        let mut tampered_sig = got3;
        tampered_sig[0] ^= 1;
        assert!(verify_ed25519_signature(kp3.public_key(), &msg3, &tampered_sig).is_err());
        assert!(verify_ed25519_signature(kp3.public_key(), b"wrong", &got3).is_err());

        let mut malleable_sig = got1;
        malleable_sig[63] |= 0x80; // S >= L
        assert!(verify_ed25519_signature(kp1.public_key(), b"", &malleable_sig).is_err());

        // Small-order public key (identity point encoding [1, 0, ..., 0]) and small-order R must be rejected
        let mut id_point = [0u8; 32];
        id_point[0] = 1;
        let zero_sig = [0u8; 64];
        assert!(verify_ed25519_signature(&id_point, b"msg", &zero_sig).is_err());
        let mut small_r_sig = got1;
        small_r_sig[..32].copy_from_slice(&id_point);
        assert!(verify_ed25519_signature(kp1.public_key(), b"", &small_r_sig).is_err());

        // Signed +/- prefixes must not parse as valid hex bytes
        assert!(parse_fixed_hex::<2>("+10a", "signed hex").is_err());
        assert!(parse_fixed_hex::<2>("-10a", "signed hex").is_err());
    }
}
