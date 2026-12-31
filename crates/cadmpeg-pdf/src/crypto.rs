// SPDX-License-Identifier: Apache-2.0
//! Pure-Rust cryptographic primitives required for ISO 32000 PDF decryption:
//! MD5 (RFC 1321), RC4 (RFC 6229), and AES-128 / AES-256 (FIPS 197).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// MD5 digest length in bytes.
pub(crate) const MD5_DIGEST_LEN: usize = 16;

/// AES block length in bytes.
pub(crate) const AES_BLOCK_LEN: usize = 16;

/// Computes the MD5 digest of `parts` concatenated in order.
pub(crate) fn md5_parts(parts: &[&[u8]]) -> [u8; MD5_DIGEST_LEN] {
    let mut state = Md5::new();
    for part in parts {
        state.update(part);
    }
    state.finalize()
}

/// Computes the MD5 digest of `data`.
pub(crate) fn md5(data: &[u8]) -> [u8; MD5_DIGEST_LEN] {
    let mut state = Md5::new();
    state.update(data);
    state.finalize()
}

const MD5_SHIFTS: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

struct Md5 {
    state: [u32; 4],
    total_bits: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Md5 {
    const fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            total_bits: 0,
            buf: [0; 64],
            buf_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        let bit_add = u64::try_from(data.len())
            .unwrap_or(0)
            // wrapping-exception: MD5 tracks message bit length modulo 2^64 per RFC 1321
            .wrapping_mul(8);
        // wrapping-exception: MD5 tracks message bit length modulo 2^64 per RFC 1321
        self.total_bits = self.total_bits.wrapping_add(bit_add);

        if self.buf_len > 0 {
            let need = 64_usize.abs_diff(self.buf_len);
            let take = need.min(data.len());
            if let (Some(dst), Some(src)) = (
                self.buf
                    .get_mut(self.buf_len..)
                    .and_then(|s| s.get_mut(..take)),
                data.get(..take),
            ) {
                dst.copy_from_slice(src);
                self.buf_len = self.buf_len.checked_add(take).unwrap_or(64);
                data = data.get(take..).unwrap_or(&[]);
            }
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }

        while let Some(chunk) = data.get(..64) {
            let mut block = [0_u8; 64];
            block.copy_from_slice(chunk);
            self.compress(&block);
            data = data.get(64..).unwrap_or(&[]);
        }

        if !data.is_empty() {
            if let Some(dst) = self.buf.get_mut(..data.len()) {
                dst.copy_from_slice(data);
                self.buf_len = data.len();
            }
        }
    }

    fn finalize(mut self) -> [u8; MD5_DIGEST_LEN] {
        let bit_len = self.total_bits;
        if let Some(slot) = self.buf.get_mut(self.buf_len) {
            *slot = 0x80;
            self.buf_len = self.buf_len.checked_add(1).unwrap_or(64);
        }
        if self.buf_len > 56 {
            if let Some(tail) = self.buf.get_mut(self.buf_len..) {
                tail.fill(0);
            }
            let block = self.buf;
            self.compress(&block);
            self.buf = [0; 64];
            self.buf_len = 0;
        }
        if let Some(tail) = self.buf.get_mut(self.buf_len..56) {
            tail.fill(0);
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_le_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = [0_u8; MD5_DIGEST_LEN];
        for (i, word) in self.state.iter().enumerate() {
            if let Some(start) = i.checked_mul(4) {
                if let Some(dst) = out.get_mut(start..).and_then(|s| s.get_mut(..4)) {
                    dst.copy_from_slice(&word.to_le_bytes());
                }
            }
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut words = [0_u32; 16];
        for (i, slot) in words.iter_mut().enumerate() {
            if let Some(start) = i.checked_mul(4) {
                if let Some(slice) = block.get(start..).and_then(|s| s.get(..4)) {
                    let arr = [slice[0], slice[1], slice[2], slice[3]];
                    // endian-exception: reconstructed-scalar
                    *slot = u32::from_le_bytes(arr);
                }
            }
        }
        let [mut a, mut b, mut c, mut d] = self.state;
        for round in 0_usize..64 {
            let (mixed, word_index) = if round < 16 {
                ((b & c) | ((!b) & d), round)
            } else if round < 32 {
                (
                    (d & b) | ((!d) & c),
                    (round & 15)
                        .checked_mul(5)
                        .and_then(|v| v.checked_add(1))
                        .unwrap_or(0)
                        & 15,
                )
            } else if round < 48 {
                (
                    b ^ c ^ d,
                    (round & 15)
                        .checked_mul(3)
                        .and_then(|v| v.checked_add(5))
                        .unwrap_or(0)
                        & 15,
                )
            } else {
                (
                    c ^ (b | (!d)),
                    (round & 15).checked_mul(7).unwrap_or(0) & 15,
                )
            };
            let constant = MD5_K[round];
            let shift = MD5_SHIFTS[round];
            let word = words[word_index];
            // wrapping-exception: MD5 round addition is modulo 2^32 per RFC 1321
            let sum = a.wrapping_add(mixed);
            // wrapping-exception: MD5 round addition is modulo 2^32 per RFC 1321
            let sum = sum.wrapping_add(constant);
            // wrapping-exception: MD5 round addition is modulo 2^32 per RFC 1321
            let sum = sum.wrapping_add(word);
            // wrapping-exception: MD5 round addition is modulo 2^32 per RFC 1321
            let next_b = b.wrapping_add(sum.rotate_left(shift));
            let old_d = d;
            d = c;
            c = b;
            b = next_b;
            a = old_d;
        }
        // wrapping-exception: MD5 state update is modulo 2^32 per RFC 1321
        self.state[0] = self.state[0].wrapping_add(a);
        // wrapping-exception: MD5 state update is modulo 2^32 per RFC 1321
        self.state[1] = self.state[1].wrapping_add(b);
        // wrapping-exception: MD5 state update is modulo 2^32 per RFC 1321
        self.state[2] = self.state[2].wrapping_add(c);
        // wrapping-exception: MD5 state update is modulo 2^32 per RFC 1321
        self.state[3] = self.state[3].wrapping_add(d);
    }
}

/// Applies RC4 stream cipher (symmetric encrypt/decrypt) in place.
pub(crate) fn rc4_apply(key: &[u8], data: &mut [u8]) {
    if key.is_empty() {
        return;
    }
    let mut s = [0_u8; 256];
    for (i, slot) in s.iter_mut().enumerate() {
        *slot = u8::try_from(i).unwrap_or(0);
    }
    let mut j: u8 = 0;
    for (i, &key_byte) in (0_usize..256).zip(key.iter().cycle()) {
        // wrapping-exception: RC4 KSA index wraps modulo 256
        let j1 = j.wrapping_add(s[i]);
        // wrapping-exception: RC4 KSA index wraps modulo 256
        j = j1.wrapping_add(key_byte);
        s.swap(i, usize::from(j));
    }
    let mut i: u8 = 0;
    let mut j: u8 = 0;
    for byte in data {
        // wrapping-exception: RC4 PRGA index wraps modulo 256
        i = i.wrapping_add(1);
        // wrapping-exception: RC4 PRGA index wraps modulo 256
        j = j.wrapping_add(s[usize::from(i)]);
        s.swap(usize::from(i), usize::from(j));
        // wrapping-exception: RC4 PRGA keystream index wraps modulo 256
        let idx = s[usize::from(i)].wrapping_add(s[usize::from(j)]);
        *byte ^= s[usize::from(idx)];
    }
}

/// Returns RC4-transformed copy of `data`.
pub(crate) fn rc4_transform(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    rc4_apply(key, &mut out);
    out
}

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

const fn xtime(a: u8) -> u8 {
    let shifted = a << 1;
    if (a & 0x80) != 0 {
        shifted ^ 0x1b
    } else {
        shifted
    }
}

const fn mul2(a: u8) -> u8 {
    xtime(a)
}

const fn mul3(a: u8) -> u8 {
    xtime(a) ^ a
}

const fn mul9(a: u8) -> u8 {
    xtime(xtime(xtime(a))) ^ a
}

const fn mul11(a: u8) -> u8 {
    xtime(xtime(xtime(a))) ^ xtime(a) ^ a
}

const fn mul13(a: u8) -> u8 {
    xtime(xtime(xtime(a))) ^ xtime(xtime(a)) ^ a
}

const fn mul14(a: u8) -> u8 {
    xtime(xtime(xtime(a))) ^ xtime(xtime(a)) ^ xtime(a)
}

const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];

/// Expanded AES-128 or AES-256 key schedule (FIPS 197).
pub(crate) struct AesKey {
    rounds: usize,
    round_keys: [[u8; AES_BLOCK_LEN]; 15],
}

impl AesKey {
    /// Expands a 16-byte (AES-128) or 32-byte (AES-256) key.
    pub(crate) fn new(key: &[u8]) -> Option<Self> {
        let (nk, rounds) = match key.len() {
            16 => (4_usize, 10_usize),
            32 => (8_usize, 14_usize),
            _ => return None,
        };
        let total_words = rounds.checked_add(1)?.checked_mul(4)?;
        let mut words = [[0_u8; 4]; 60];
        for (word, bytes) in words.iter_mut().zip(key.chunks_exact(4)) {
            word.copy_from_slice(bytes);
        }
        for i in nk..total_words {
            let prev = i.checked_sub(1)?;
            let base = i.checked_sub(nk)?;
            let mut temp = words[prev];
            if i.checked_rem(nk) == Some(0) {
                let rcon_idx = i.checked_div(nk)?.checked_sub(1)?;
                let rcon = *RCON.get(rcon_idx)?;
                temp = [
                    SBOX[usize::from(temp[1])] ^ rcon,
                    SBOX[usize::from(temp[2])],
                    SBOX[usize::from(temp[3])],
                    SBOX[usize::from(temp[0])],
                ];
            } else if nk == 8 && i.checked_rem(nk) == Some(4) {
                temp = [
                    SBOX[usize::from(temp[0])],
                    SBOX[usize::from(temp[1])],
                    SBOX[usize::from(temp[2])],
                    SBOX[usize::from(temp[3])],
                ];
            }
            for byte_idx in 0..4 {
                words[i][byte_idx] = words[base][byte_idx] ^ temp[byte_idx];
            }
        }
        let mut round_keys = [[0_u8; AES_BLOCK_LEN]; 15];
        let used_words = words.get(..total_words)?;
        for (round_key, columns) in round_keys.iter_mut().zip(used_words.chunks_exact(4)) {
            for (out, word) in round_key.chunks_exact_mut(4).zip(columns) {
                out.copy_from_slice(word);
            }
        }
        Some(Self { rounds, round_keys })
    }

    /// Encrypts one 16-byte block in place.
    pub(crate) fn encrypt_block(&self, state: &mut [u8; AES_BLOCK_LEN]) {
        xor_block(state, &self.round_keys[0]);
        for round in 1..self.rounds {
            sub_bytes(state);
            shift_rows(state);
            mix_columns(state);
            xor_block(state, &self.round_keys[round]);
        }
        sub_bytes(state);
        shift_rows(state);
        xor_block(state, &self.round_keys[self.rounds]);
    }

    /// Decrypts one 16-byte block in place.
    pub(crate) fn decrypt_block(&self, state: &mut [u8; AES_BLOCK_LEN]) {
        xor_block(state, &self.round_keys[self.rounds]);
        let mut round = self.rounds;
        while round > 1 {
            round = round.abs_diff(1);
            inv_shift_rows(state);
            inv_sub_bytes(state);
            xor_block(state, &self.round_keys[round]);
            inv_mix_columns(state);
        }
        inv_shift_rows(state);
        inv_sub_bytes(state);
        xor_block(state, &self.round_keys[0]);
    }

    /// Decrypts CBC ciphertext (without IV prefix) in place with no unpadding.
    pub(crate) fn decrypt_cbc_raw(&self, iv: &[u8; AES_BLOCK_LEN], data: &mut [u8]) -> bool {
        if !data.len().is_multiple_of(AES_BLOCK_LEN) {
            return false;
        }
        let mut prev = *iv;
        for chunk in data.chunks_exact_mut(AES_BLOCK_LEN) {
            let mut block = [0_u8; AES_BLOCK_LEN];
            block.copy_from_slice(chunk);
            let next_prev = block;
            self.decrypt_block(&mut block);
            xor_block(&mut block, &prev);
            chunk.copy_from_slice(&block);
            prev = next_prev;
        }
        true
    }

    /// Encrypts CBC plaintext in place with no padding (caller ensures block alignment).
    pub(crate) fn encrypt_cbc_nopad(&self, iv: &[u8; AES_BLOCK_LEN], data: &mut [u8]) -> bool {
        if !data.len().is_multiple_of(AES_BLOCK_LEN) {
            return false;
        }
        let mut prev = *iv;
        for chunk in data.chunks_exact_mut(AES_BLOCK_LEN) {
            let mut block = [0_u8; AES_BLOCK_LEN];
            block.copy_from_slice(chunk);
            xor_block(&mut block, &prev);
            self.encrypt_block(&mut block);
            chunk.copy_from_slice(&block);
            prev = block;
        }
        true
    }
}

/// Decrypts an AES-CBC payload whose first 16 bytes carry the IV and strips
/// PKCS#7 padding. Returns `None` on malformed length or invalid padding.
pub(crate) fn aes_cbc_decrypt_with_iv(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() {
        return Some(Vec::new());
    }
    let iv_slice = data.get(..AES_BLOCK_LEN)?;
    let body = data.get(AES_BLOCK_LEN..)?;
    if body.is_empty() {
        return Some(Vec::new());
    }
    if !body.len().is_multiple_of(AES_BLOCK_LEN) {
        return None;
    }
    let aes = AesKey::new(key)?;
    let mut iv = [0_u8; AES_BLOCK_LEN];
    iv.copy_from_slice(iv_slice);
    let mut out = body.to_vec();
    if !aes.decrypt_cbc_raw(&iv, &mut out) {
        return None;
    }
    let pad = usize::from(*out.last()?);
    if pad == 0 || pad > AES_BLOCK_LEN || pad > out.len() {
        return None;
    }
    let pad_start = out.len().checked_sub(pad)?;
    if out.get(pad_start..)?.iter().any(|&b| usize::from(b) != pad) {
        return None;
    }
    out.truncate(pad_start);
    Some(out)
}

fn xor_block(state: &mut [u8; AES_BLOCK_LEN], rhs: &[u8; AES_BLOCK_LEN]) {
    for (s, r) in state.iter_mut().zip(rhs.iter()) {
        *s ^= *r;
    }
}

fn sub_bytes(state: &mut [u8; AES_BLOCK_LEN]) {
    for b in state {
        *b = SBOX[usize::from(*b)];
    }
}

fn inv_sub_bytes(state: &mut [u8; AES_BLOCK_LEN]) {
    for b in state {
        *b = INV_SBOX[usize::from(*b)];
    }
}

fn shift_rows(s: &mut [u8; AES_BLOCK_LEN]) {
    let t = *s;
    s[1] = t[5];
    s[5] = t[9];
    s[9] = t[13];
    s[13] = t[1];

    s[2] = t[10];
    s[6] = t[14];
    s[10] = t[2];
    s[14] = t[6];

    s[3] = t[15];
    s[7] = t[3];
    s[11] = t[7];
    s[15] = t[11];
}

fn inv_shift_rows(s: &mut [u8; AES_BLOCK_LEN]) {
    let t = *s;
    s[1] = t[13];
    s[5] = t[1];
    s[9] = t[5];
    s[13] = t[9];

    s[2] = t[10];
    s[6] = t[14];
    s[10] = t[2];
    s[14] = t[6];

    s[3] = t[7];
    s[7] = t[11];
    s[11] = t[15];
    s[15] = t[3];
}

fn mix_columns(s: &mut [u8; AES_BLOCK_LEN]) {
    for col in s.chunks_exact_mut(4) {
        let [a0, a1, a2, a3] = [col[0], col[1], col[2], col[3]];
        col[0] = mul2(a0) ^ mul3(a1) ^ a2 ^ a3;
        col[1] = a0 ^ mul2(a1) ^ mul3(a2) ^ a3;
        col[2] = a0 ^ a1 ^ mul2(a2) ^ mul3(a3);
        col[3] = mul3(a0) ^ a1 ^ a2 ^ mul2(a3);
    }
}

fn inv_mix_columns(s: &mut [u8; AES_BLOCK_LEN]) {
    for col in s.chunks_exact_mut(4) {
        let [a0, a1, a2, a3] = [col[0], col[1], col[2], col[3]];
        col[0] = mul14(a0) ^ mul11(a1) ^ mul13(a2) ^ mul9(a3);
        col[1] = mul9(a0) ^ mul14(a1) ^ mul11(a2) ^ mul13(a3);
        col[2] = mul13(a0) ^ mul9(a1) ^ mul14(a2) ^ mul11(a3);
        col[3] = mul11(a0) ^ mul13(a1) ^ mul9(a2) ^ mul14(a3);
    }
}

#[cfg(test)]
mod tests {
    use super::{aes_cbc_decrypt_with_iv, md5, rc4_transform, AesKey};

    fn hex_decode(text: &str) -> Vec<u8> {
        let bytes = text.as_bytes();
        bytes
            .chunks_exact(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn md5_matches_rfc_1321_vectors() {
        assert_eq!(
            md5(b""),
            hex_decode("d41d8cd98f00b204e9800998ecf8427e").as_slice()
        );
        assert_eq!(
            md5(b"abc"),
            hex_decode("900150983cd24fb0d6963f7d28e17f72").as_slice()
        );
        assert_eq!(
            md5(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"),
            hex_decode("d174ab98d277d9f5a5611c2c9f419d9f").as_slice()
        );
    }

    #[test]
    fn rc4_matches_standard_vector() {
        let ct = rc4_transform(b"Key", b"Plaintext");
        assert_eq!(ct, hex_decode("bbf316e8d940af0ad3"));
        assert_eq!(rc4_transform(b"Key", &ct), b"Plaintext");
    }

    #[test]
    fn aes_128_and_256_match_fips_197_appendix_c() {
        let pt = hex_decode("00112233445566778899aabbccddeeff");
        let k128 = hex_decode("000102030405060708090a0b0c0d0e0f");
        let expected_128 = hex_decode("69c4e0d86a7b0430d8cdb78070b4c55a");
        let aes128 = AesKey::new(&k128).unwrap();
        let mut block: [u8; 16] = pt.clone().try_into().unwrap();
        aes128.encrypt_block(&mut block);
        assert_eq!(block.as_slice(), expected_128.as_slice());
        aes128.decrypt_block(&mut block);
        assert_eq!(block.as_slice(), pt.as_slice());

        let k256 = hex_decode("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let expected_256 = hex_decode("8ea2b7ca516745bfeafc49904b496089");
        let aes256 = AesKey::new(&k256).unwrap();
        let mut block256: [u8; 16] = pt.clone().try_into().unwrap();
        aes256.encrypt_block(&mut block256);
        assert_eq!(block256.as_slice(), expected_256.as_slice());
        aes256.decrypt_block(&mut block256);
        assert_eq!(block256.as_slice(), pt.as_slice());
    }

    #[test]
    fn aes_cbc_roundtrip_strips_pkcs7_padding() {
        let key = hex_decode("2b7e151628aed2a6abf7158809cf4f3c");
        let iv: [u8; 16] = [1; 16];
        let msg = b"hello pdf encryption!";
        let pad_len = 16 - (msg.len() % 16);
        let mut padded = msg.to_vec();
        padded.resize(msg.len() + pad_len, u8::try_from(pad_len).unwrap());
        let aes = AesKey::new(&key).unwrap();
        assert!(aes.encrypt_cbc_nopad(&iv, &mut padded));
        let mut framed = iv.to_vec();
        framed.extend_from_slice(&padded);
        assert_eq!(aes_cbc_decrypt_with_iv(&key, &framed).unwrap(), msg);
        // Corrupt final padding byte.
        let last = framed.len() - 1;
        framed[last] ^= 0x01;
        // Decryption either fails padding or changes output length; verify exact check runs.
        assert!(aes_cbc_decrypt_with_iv(&key, &framed).is_none());
    }
}
