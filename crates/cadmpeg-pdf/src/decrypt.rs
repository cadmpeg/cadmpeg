// SPDX-License-Identifier: Apache-2.0
//! ISO 32000-1 / ISO 32000-2 Standard Security Handler decryption with the
//! empty user password (RC4 40–128 bit, AES-128 `AESV2`, AES-256 `AESV3` R5/R6,
//! `Identity` crypt filters, and `/EncryptMetadata false`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::crypto::{
    aes_cbc_decrypt_with_iv, md5, md5_parts, rc4_apply, rc4_transform, AesKey, AES_BLOCK_LEN,
};
use crate::object::{PdfDict, PdfObj, PdfObjId};

/// ISO 32000-1 §7.6.3.3 password padding string (32 bytes).
const PASSWORD_PADDING: [u8; 32] = [
    0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08,
    0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
];

/// Cipher used by a PDF crypt filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CryptMethod {
    Identity,
    Rc4,
    AesV2,
    AesV3,
}

/// Errors encountered while initializing or applying PDF decryption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DecryptError {
    PasswordRequired,
    UnsupportedHandler(String),
    Malformed(String),
}

/// Active Standard Security Handler state.
#[derive(Debug, Clone)]
pub(crate) struct Decryptor {
    file_key: Vec<u8>,
    stream_method: CryptMethod,
    string_method: CryptMethod,
    embedded_file_method: CryptMethod,
    encrypt_metadata: bool,
    pub(crate) encrypt_obj_id: Option<PdfObjId>,
    named_filters: BTreeMap<Vec<u8>, CryptMethod>,
}

impl Decryptor {
    /// Initializes decryption from the `/Encrypt` dictionary and trailer `/ID[0]`
    /// using the empty user password.
    pub(crate) fn from_encrypt_dict(
        encrypt: &PdfDict,
        file_id: &[u8],
        encrypt_obj_id: Option<PdfObjId>,
    ) -> Result<Self, DecryptError> {
        let filter = encrypt
            .get(b"Filter".as_slice())
            .and_then(PdfObj::as_name)
            .unwrap_or(b"Standard");
        if filter != b"Standard" {
            return Err(DecryptError::UnsupportedHandler(
                String::from_utf8_lossy(filter).into_owned(),
            ));
        }
        let version = encrypt
            .get(b"V".as_slice())
            .and_then(PdfObj::as_u32)
            .unwrap_or(0);
        let revision = encrypt
            .get(b"R".as_slice())
            .and_then(PdfObj::as_u32)
            .ok_or_else(|| DecryptError::Malformed("missing /R in /Encrypt".into()))?;
        let permissions = encrypt
            .get(b"P".as_slice())
            .and_then(PdfObj::as_int)
            .ok_or_else(|| DecryptError::Malformed("missing /P in /Encrypt".into()))?;
        // PDF /P is a signed 32-bit integer stored in two's complement little-endian.
        let p_bits = u32::try_from(permissions).unwrap_or_else(|_| {
            let [b0, b1, b2, b3, ..] = permissions.to_le_bytes();
            // endian-exception: reconstructed-scalar
            u32::from_le_bytes([b0, b1, b2, b3])
        });
        let owner_bytes = encrypt
            .get(b"O".as_slice())
            .and_then(PdfObj::as_str_bytes)
            .ok_or_else(|| DecryptError::Malformed("missing /O in /Encrypt".into()))?;
        let user_bytes = encrypt
            .get(b"U".as_slice())
            .and_then(PdfObj::as_str_bytes)
            .ok_or_else(|| DecryptError::Malformed("missing /U in /Encrypt".into()))?;
        let mut encrypt_metadata = encrypt
            .get(b"EncryptMetadata".as_slice())
            .and_then(PdfObj::as_bool)
            .unwrap_or(true);

        let mut named_filters = BTreeMap::new();
        named_filters.insert(b"Identity".to_vec(), CryptMethod::Identity);

        let (stream_method, string_method, embedded_file_method, key_len) = match version {
            1 => (
                CryptMethod::Rc4,
                CryptMethod::Rc4,
                CryptMethod::Rc4,
                5_usize,
            ),
            2 | 3 => {
                let bits = encrypt
                    .get(b"Length".as_slice())
                    .and_then(PdfObj::as_u32)
                    .unwrap_or(40);
                let len = normalize_key_bytes(bits, false)?;
                if !(5..=16).contains(&len) {
                    return Err(DecryptError::Malformed(format!(
                        "invalid RC4 key length {len} bytes"
                    )));
                }
                (CryptMethod::Rc4, CryptMethod::Rc4, CryptMethod::Rc4, len)
            }
            4 | 5 => {
                let default_bits = if version == 5 { 256 } else { 128 };
                let top_bits = encrypt
                    .get(b"Length".as_slice())
                    .and_then(PdfObj::as_u32)
                    .unwrap_or(default_bits);
                if let Some(cf_dict) = encrypt.get(b"CF".as_slice()).and_then(PdfObj::as_dict) {
                    for (name, val) in cf_dict {
                        if let Some(fd) = val.as_dict() {
                            let cfm = fd
                                .get(b"CFM".as_slice())
                                .and_then(PdfObj::as_name)
                                .unwrap_or(b"None");
                            let method = match cfm {
                                b"None" => CryptMethod::Identity,
                                b"V2" => CryptMethod::Rc4,
                                b"AESV2" => CryptMethod::AesV2,
                                b"AESV3" => CryptMethod::AesV3,
                                other => {
                                    return Err(DecryptError::UnsupportedHandler(format!(
                                        "CFM/{}",
                                        String::from_utf8_lossy(other)
                                    )));
                                }
                            };
                            named_filters.insert(name.clone(), method);
                        }
                    }
                }
                let stmf_name = encrypt
                    .get(b"StmF".as_slice())
                    .and_then(PdfObj::as_name)
                    .unwrap_or(b"Identity");
                let strf_name = encrypt
                    .get(b"StrF".as_slice())
                    .and_then(PdfObj::as_name)
                    .unwrap_or(b"Identity");
                let eff_name = encrypt
                    .get(b"EFF".as_slice())
                    .and_then(PdfObj::as_name)
                    .unwrap_or(stmf_name);
                let stmf = named_filters
                    .get(stmf_name)
                    .copied()
                    .unwrap_or(CryptMethod::Identity);
                let strf = named_filters
                    .get(strf_name)
                    .copied()
                    .unwrap_or(CryptMethod::Identity);
                let eff = named_filters.get(eff_name).copied().unwrap_or(stmf);

                let filter_len_raw = encrypt
                    .get(b"CF".as_slice())
                    .and_then(PdfObj::as_dict)
                    .and_then(|cf| cf.get(stmf_name).or_else(|| cf.get(strf_name)))
                    .and_then(PdfObj::as_dict)
                    .and_then(|fd| fd.get(b"Length".as_slice()))
                    .and_then(PdfObj::as_u32);
                let len = if version == 5 {
                    32
                } else if let Some(fl) = filter_len_raw {
                    normalize_key_bytes(fl, true)?
                } else {
                    normalize_key_bytes(top_bits, false)?
                };
                (stmf, strf, eff, len)
            }
            other => {
                return Err(DecryptError::UnsupportedHandler(format!(
                    "encryption version /V {other}"
                )));
            }
        };

        if stream_method == CryptMethod::Identity
            && string_method == CryptMethod::Identity
            && embedded_file_method == CryptMethod::Identity
        {
            return Ok(Self {
                file_key: Vec::new(),
                stream_method,
                string_method,
                embedded_file_method,
                encrypt_metadata,
                encrypt_obj_id,
                named_filters,
            });
        }

        let file_key = if revision >= 5 {
            derive_file_key_v5(encrypt, user_bytes, revision, &mut encrypt_metadata)?
        } else {
            derive_file_key_v1_to_v4(
                owner_bytes,
                user_bytes,
                p_bits,
                file_id,
                revision,
                key_len,
                encrypt_metadata,
            )?
        };

        Ok(Self {
            file_key,
            stream_method,
            string_method,
            embedded_file_method,
            encrypt_metadata,
            encrypt_obj_id,
            named_filters,
        })
    }

    /// Returns whether metadata streams (`/Type /Metadata`) are encrypted.
    pub(crate) const fn encrypt_metadata(&self) -> bool {
        self.encrypt_metadata
    }

    /// Decrypts a PDF string belonging to indirect object `obj_id`.
    pub(crate) fn decrypt_string(
        &self,
        obj_id: PdfObjId,
        data: &[u8],
    ) -> Result<Vec<u8>, DecryptError> {
        if self.encrypt_obj_id == Some(obj_id) || data.is_empty() {
            return Ok(data.to_vec());
        }
        self.decrypt_with_method(self.string_method, obj_id, data)
    }

    /// Decrypts a PDF stream belonging to indirect object `obj_id`.
    pub(crate) fn decrypt_stream(
        &self,
        obj_id: PdfObjId,
        dict: &PdfDict,
        data: &[u8],
    ) -> Result<Vec<u8>, DecryptError> {
        // Cross-reference streams are never encrypted per ISO 32000-1 §7.5.8.2.
        if dict.get(b"Type".as_slice()).and_then(PdfObj::as_name) == Some(b"XRef") {
            return Ok(data.to_vec());
        }
        if !self.encrypt_metadata
            && dict.get(b"Type".as_slice()).and_then(PdfObj::as_name) == Some(b"Metadata")
        {
            return Ok(data.to_vec());
        }
        let is_embedded =
            dict.get(b"Type".as_slice()).and_then(PdfObj::as_name) == Some(b"EmbeddedFile");
        let method = if let Some(custom) = find_crypt_filter_name(dict) {
            if custom == b"Identity" {
                CryptMethod::Identity
            } else {
                self.named_filters.get(custom).copied().ok_or_else(|| {
                    DecryptError::UnsupportedHandler(format!(
                        "unknown /Crypt filter {}",
                        String::from_utf8_lossy(custom)
                    ))
                })?
            }
        } else if is_embedded {
            self.embedded_file_method
        } else {
            self.stream_method
        };
        if data.is_empty() {
            return Ok(Vec::new());
        }
        self.decrypt_with_method(method, obj_id, data)
    }

    /// Decrypts a short prefix of a stream for fast format detection.
    pub(crate) fn decrypt_stream_prefix(
        &self,
        obj_id: PdfObjId,
        dict: &PdfDict,
        data: &[u8],
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        if dict.get(b"Type".as_slice()).and_then(PdfObj::as_name) == Some(b"XRef") {
            return Some(data.get(..data.len().min(max_bytes))?.to_vec());
        }
        if !self.encrypt_metadata
            && dict.get(b"Type".as_slice()).and_then(PdfObj::as_name) == Some(b"Metadata")
        {
            return Some(data.get(..data.len().min(max_bytes))?.to_vec());
        }
        let method = if let Some(custom) = find_crypt_filter_name(dict) {
            if custom == b"Identity" {
                CryptMethod::Identity
            } else {
                *self.named_filters.get(custom)?
            }
        } else if dict.get(b"Type".as_slice()).and_then(PdfObj::as_name) == Some(b"EmbeddedFile") {
            self.embedded_file_method
        } else {
            self.stream_method
        };
        match method {
            CryptMethod::Identity => Some(data.get(..data.len().min(max_bytes))?.to_vec()),
            CryptMethod::Rc4 => {
                let take = data.len().min(max_bytes);
                let obj_key = derive_object_key(&self.file_key, obj_id, false);
                Some(rc4_transform(&obj_key, data.get(..take)?))
            }
            CryptMethod::AesV2 | CryptMethod::AesV3 => {
                let iv_slice = data.get(..AES_BLOCK_LEN)?;
                let rem_blocks = data.get(AES_BLOCK_LEN..)?.len() / AES_BLOCK_LEN;
                let need_blocks = max_bytes.checked_add(AES_BLOCK_LEN.abs_diff(1))? / AES_BLOCK_LEN;
                let take_blocks = rem_blocks.min(need_blocks);
                if take_blocks == 0 {
                    return Some(Vec::new());
                }
                let take_bytes = take_blocks.checked_mul(AES_BLOCK_LEN)?;
                let obj_key = if method == CryptMethod::AesV3 {
                    self.file_key.clone()
                } else {
                    derive_object_key(&self.file_key, obj_id, true)
                };
                let aes = AesKey::new(&obj_key)?;
                let mut iv = [0_u8; AES_BLOCK_LEN];
                iv.copy_from_slice(iv_slice);
                let mut buf = data.get(AES_BLOCK_LEN..)?.get(..take_bytes)?.to_vec();
                aes.decrypt_cbc_raw(&iv, &mut buf).then_some(buf)
            }
        }
    }

    fn decrypt_with_method(
        &self,
        method: CryptMethod,
        obj_id: PdfObjId,
        data: &[u8],
    ) -> Result<Vec<u8>, DecryptError> {
        match method {
            CryptMethod::Identity => Ok(data.to_vec()),
            CryptMethod::Rc4 => {
                let obj_key = derive_object_key(&self.file_key, obj_id, false);
                Ok(rc4_transform(&obj_key, data))
            }
            CryptMethod::AesV2 => {
                let obj_key = derive_object_key(&self.file_key, obj_id, true);
                aes_cbc_decrypt_with_iv(&obj_key, data).ok_or_else(|| {
                    DecryptError::Malformed("invalid AESV2 ciphertext or padding".into())
                })
            }
            CryptMethod::AesV3 => aes_cbc_decrypt_with_iv(&self.file_key, data).ok_or_else(|| {
                DecryptError::Malformed("invalid AESV3 ciphertext or padding".into())
            }),
        }
    }
}

fn find_crypt_filter_name(dict: &PdfDict) -> Option<&[u8]> {
    let filter_obj = dict.get(b"Filter".as_slice())?;
    let parms_obj = dict.get(b"DecodeParms".as_slice());
    match filter_obj {
        PdfObj::Name(n) if n == b"Crypt" => parms_obj
            .and_then(PdfObj::as_dict)
            .and_then(|d| d.get(b"Name".as_slice()))
            .and_then(PdfObj::as_name),
        PdfObj::Array(filters) => {
            let idx = filters.iter().position(|f| f.as_name() == Some(b"Crypt"))?;
            parms_obj
                .and_then(PdfObj::as_array)
                .and_then(|arr| arr.get(idx))
                .and_then(PdfObj::as_dict)
                .and_then(|d| d.get(b"Name".as_slice()))
                .and_then(PdfObj::as_name)
        }
        _ => None,
    }
}

fn normalize_key_bytes(raw: u32, cf_entry: bool) -> Result<usize, DecryptError> {
    let bytes = if cf_entry && raw <= 32 {
        usize::try_from(raw)
            .map_err(|_| DecryptError::Malformed("crypt filter /Length overflow".into()))?
    } else if raw >= 40 && raw.is_multiple_of(8) {
        usize::try_from(raw / 8)
            .map_err(|_| DecryptError::Malformed("encryption /Length overflow".into()))?
    } else if raw <= 32 && raw > 0 {
        usize::try_from(raw)
            .map_err(|_| DecryptError::Malformed("encryption /Length overflow".into()))?
    } else {
        return Err(DecryptError::Malformed(format!(
            "unsupported encryption /Length {raw}"
        )));
    };
    Ok(bytes)
}

fn derive_object_key(file_key: &[u8], obj_id: PdfObjId, aes_salt: bool) -> Vec<u8> {
    let [o0, o1, o2, _] = obj_id.0.to_le_bytes();
    let [g0, g1, ..] = obj_id.1.to_le_bytes();
    let suffix: &[u8] = if aes_salt { b"sAlT" } else { b"" };
    let digest = md5_parts(&[file_key, &[o0, o1, o2], &[g0, g1], suffix]);
    let take = file_key.len().checked_add(5).unwrap_or(16).min(16);
    digest.get(..take).unwrap_or(&digest).to_vec()
}

fn derive_file_key_v1_to_v4(
    owner_bytes: &[u8],
    user_bytes: &[u8],
    p_bits: u32,
    file_id: &[u8],
    revision: u32,
    key_len: usize,
    encrypt_metadata: bool,
) -> Result<Vec<u8>, DecryptError> {
    let p_le = p_bits.to_le_bytes();
    let meta_flag: &[u8] = if revision >= 4 && !encrypt_metadata {
        &[0xff, 0xff, 0xff, 0xff]
    } else {
        &[]
    };
    let mut digest = md5_parts(&[&PASSWORD_PADDING, owner_bytes, &p_le, file_id, meta_flag]);
    let safe_len = key_len.min(digest.len());
    if revision >= 3 {
        for _ in 0..50 {
            digest = md5(digest.get(..safe_len).unwrap_or(&digest));
        }
    }
    let file_key = digest.get(..safe_len).unwrap_or(&digest).to_vec();

    if revision == 2 {
        let test = rc4_transform(&file_key, &PASSWORD_PADDING);
        if user_bytes
            .get(..16)
            .is_none_or(|expected| test.get(..16) != Some(expected))
        {
            return Err(DecryptError::PasswordRequired);
        }
    } else {
        let mut test = md5_parts(&[&PASSWORD_PADDING, file_id]);
        rc4_apply(&file_key, &mut test);
        let mut tmp_key = [0_u8; 16];
        let tmp_slice = tmp_key
            .get_mut(..safe_len)
            .ok_or_else(|| DecryptError::Malformed("RC4 key length exceeds 16 bytes".into()))?;
        for i in 1_u8..=19 {
            for (dst, &src) in tmp_slice.iter_mut().zip(file_key.iter()) {
                *dst = src ^ i;
            }
            rc4_apply(tmp_slice, &mut test);
        }
        if user_bytes
            .get(..16)
            .is_none_or(|expected| test.get(..16) != Some(expected))
        {
            return Err(DecryptError::PasswordRequired);
        }
    }

    Ok(file_key)
}

fn derive_file_key_v5(
    encrypt: &PdfDict,
    user_bytes: &[u8],
    revision: u32,
    encrypt_metadata: &mut bool,
) -> Result<Vec<u8>, DecryptError> {
    let u_hash = user_bytes
        .get(..32)
        .ok_or_else(|| DecryptError::Malformed("/U shorter than 32 bytes".into()))?;
    let validation_salt = user_bytes
        .get(32..40)
        .ok_or_else(|| DecryptError::Malformed("/U missing validation salt".into()))?;
    let key_salt = user_bytes
        .get(40..48)
        .ok_or_else(|| DecryptError::Malformed("/U missing key salt".into()))?;
    let ue = encrypt
        .get(b"UE".as_slice())
        .and_then(PdfObj::as_str_bytes)
        .and_then(|b| b.get(..32))
        .ok_or_else(|| DecryptError::Malformed("missing or short /UE in /Encrypt".into()))?;

    let computed_u = if revision >= 6 {
        revision6_hash(b"", validation_salt, None)?
    } else {
        let mut h = Sha256::new();
        h.update(validation_salt);
        let out: [u8; 32] = h.finalize().into();
        out
    };
    if computed_u.as_slice() != u_hash {
        return Err(DecryptError::PasswordRequired);
    }

    let intermediate = if revision >= 6 {
        revision6_hash(b"", key_salt, None)?
    } else {
        let mut h = Sha256::new();
        h.update(key_salt);
        let out: [u8; 32] = h.finalize().into();
        out
    };
    let aes = AesKey::new(&intermediate)
        .ok_or_else(|| DecryptError::Malformed("invalid AES-256 intermediate key".into()))?;
    let mut file_key = ue.to_vec();
    if !aes.decrypt_cbc_raw(&[0_u8; AES_BLOCK_LEN], &mut file_key) {
        return Err(DecryptError::Malformed("failed to decrypt /UE".into()));
    }

    // Per ISO 32000-2 §7.6.4.4.11, verify /Perms when present to refine EncryptMetadata.
    if let Some(perms_raw) = encrypt
        .get(b"Perms".as_slice())
        .and_then(PdfObj::as_str_bytes)
    {
        if let Some(perms_slice) = perms_raw.get(..16) {
            if let Some(key_aes) = AesKey::new(&file_key) {
                let mut block = [0_u8; 16];
                block.copy_from_slice(perms_slice);
                key_aes.decrypt_block(&mut block);
                if block.get(9..12) == Some(b"adb".as_slice()) {
                    *encrypt_metadata = block.get(8).copied() != Some(b'F');
                }
            }
        }
    }

    Ok(file_key)
}

/// ISO 32000-2 Algorithm 2.B hash for revision 6 password handling.
pub(crate) fn revision6_hash(
    password: &[u8],
    salt: &[u8],
    user_key: Option<&[u8]>,
) -> Result<[u8; 32], DecryptError> {
    let u_vec = user_key.and_then(|u| u.get(..48)).unwrap_or(&[]);
    let mut hasher = Sha256::new();
    hasher.update(password);
    hasher.update(salt);
    hasher.update(u_vec);
    let mut k: Vec<u8> = hasher.finalize().to_vec();
    let mut round: usize = 0;

    loop {
        let unit_len = password
            .len()
            .checked_add(k.len())
            .and_then(|v| v.checked_add(u_vec.len()))
            .ok_or_else(|| DecryptError::Malformed("revision 6 hash input overflow".into()))?;
        let total_len = unit_len
            .checked_mul(64)
            .ok_or_else(|| DecryptError::Malformed("revision 6 hash buffer overflow".into()))?;
        let mut buf = Vec::new();
        buf.try_reserve_exact(total_len).map_err(|_| {
            DecryptError::Malformed("revision 6 hash buffer allocation failed".into())
        })?;
        for _ in 0..64 {
            buf.extend_from_slice(password);
            buf.extend_from_slice(&k);
            buf.extend_from_slice(u_vec);
        }
        let aes_key_bytes = k.get(..16).ok_or_else(|| {
            DecryptError::Malformed("revision 6 key shorter than 16 bytes".into())
        })?;
        let aes = AesKey::new(aes_key_bytes)
            .ok_or_else(|| DecryptError::Malformed("revision 6 AES-128 key init failed".into()))?;
        let iv_bytes = k
            .get(16..32)
            .ok_or_else(|| DecryptError::Malformed("revision 6 IV shorter than 16 bytes".into()))?;
        let mut iv = [0_u8; 16];
        iv.copy_from_slice(iv_bytes);
        if !aes.encrypt_cbc_nopad(&iv, &mut buf) {
            return Err(DecryptError::Malformed(
                "revision 6 AES-128-CBC block alignment failed".into(),
            ));
        }
        let first_16: [u8; 16] =
            buf.get(..16)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| {
                    DecryptError::Malformed("revision 6 output shorter than 16 bytes".into())
                })?;
        // endian-exception: reconstructed-scalar
        let rem = u128::from_be_bytes(first_16) % 3;
        k = match rem {
            0 => Sha256::digest(&buf).to_vec(),
            1 => Sha384::digest(&buf).to_vec(),
            _ => Sha512::digest(&buf).to_vec(),
        };
        let last_byte = buf.last().copied().unwrap_or(0);
        round = round
            .checked_add(1)
            .ok_or_else(|| DecryptError::Malformed("revision 6 round overflow".into()))?;
        if round >= 64 && usize::from(last_byte) <= round.abs_diff(32) {
            break;
        }
        if round > 10_000 {
            return Err(DecryptError::Malformed(
                "revision 6 hash exceeded iteration cap".into(),
            ));
        }
    }

    let mut out = [0_u8; 32];
    let slice = k
        .get(..32)
        .ok_or_else(|| DecryptError::Malformed("revision 6 digest shorter than 32 bytes".into()))?;
    out.copy_from_slice(slice);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        derive_file_key_v1_to_v4, revision6_hash, DecryptError, Decryptor, PASSWORD_PADDING,
    };
    use crate::crypto::{md5_parts, rc4_apply, rc4_transform, AesKey};
    use crate::object::{PdfDict, PdfObj};

    #[test]
    fn rc4_128_rev3_empty_password_roundtrip_and_wrong_password_error() {
        let file_id = b"\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f\x10";
        let owner_val = [0xaa_u8; 32];
        let p_bits = u32::MAX; // -1
        let mut digest = md5_parts(&[
            &PASSWORD_PADDING,
            &owner_val,
            &p_bits.to_le_bytes(),
            file_id,
        ]);
        for _ in 0..50 {
            digest = crate::crypto::md5(&digest);
        }
        let mut u_val = md5_parts(&[&PASSWORD_PADDING, file_id]);
        rc4_apply(&digest, &mut u_val);
        for i in 1_u8..=19 {
            let mut k = digest;
            for b in &mut k {
                *b ^= i;
            }
            rc4_apply(&k, &mut u_val);
        }
        let mut u_full = u_val.to_vec();
        u_full.extend_from_slice(&[0_u8; 16]);

        let key =
            derive_file_key_v1_to_v4(&owner_val, &u_full, p_bits, file_id, 3, 16, true).unwrap();
        assert_eq!(key.as_slice(), digest.as_slice());

        // Corrupt /U to simulate a real password requirement.
        let mut bad_u = u_full;
        bad_u[0] ^= 0xff;
        assert_eq!(
            derive_file_key_v1_to_v4(&owner_val, &bad_u, p_bits, file_id, 3, 16, true),
            Err(DecryptError::PasswordRequired)
        );
    }

    #[test]
    fn aes256_rev6_empty_password_roundtrip() {
        let file_key = [0x42_u8; 32];
        let val_salt = [0x11_u8; 8];
        let key_salt = [0x22_u8; 8];
        let u_hash = revision6_hash(b"", &val_salt, None).unwrap();
        let mut u_val = Vec::with_capacity(48);
        u_val.extend_from_slice(&u_hash);
        u_val.extend_from_slice(&val_salt);
        u_val.extend_from_slice(&key_salt);

        let intermediate = revision6_hash(b"", &key_salt, None).unwrap();
        let mut ue = file_key.to_vec();
        let inter_aes = AesKey::new(&intermediate).unwrap();
        assert!(inter_aes.encrypt_cbc_nopad(&[0_u8; 16], &mut ue));

        let mut cf_std = PdfDict::new();
        cf_std.insert(b"CFM".to_vec(), PdfObj::Name(b"AESV3".to_vec()));
        let mut cf = PdfDict::new();
        cf.insert(b"StdCF".to_vec(), PdfObj::Dict(cf_std));
        let mut enc = PdfDict::new();
        enc.insert(b"Filter".to_vec(), PdfObj::Name(b"Standard".to_vec()));
        enc.insert(b"V".to_vec(), PdfObj::Int(5));
        enc.insert(b"R".to_vec(), PdfObj::Int(6));
        enc.insert(b"P".to_vec(), PdfObj::Int(-1));
        enc.insert(b"O".to_vec(), PdfObj::Str(vec![0; 48]));
        enc.insert(b"U".to_vec(), PdfObj::Str(u_val));
        enc.insert(b"UE".to_vec(), PdfObj::Str(ue));
        enc.insert(b"StmF".to_vec(), PdfObj::Name(b"StdCF".to_vec()));
        enc.insert(b"StrF".to_vec(), PdfObj::Name(b"StdCF".to_vec()));
        enc.insert(b"CF".to_vec(), PdfObj::Dict(cf));

        let dec = Decryptor::from_encrypt_dict(&enc, b"", Some((99, 0))).unwrap();
        let iv = [7_u8; 16];
        let mut pt = b"PRC\0test".to_vec();
        pt.extend_from_slice(&[8_u8; 8]); // PKCS#7 pad
        let key_aes = AesKey::new(&file_key).unwrap();
        assert!(key_aes.encrypt_cbc_nopad(&iv, &mut pt));
        let mut ct = iv.to_vec();
        ct.extend_from_slice(&pt);
        let out = dec.decrypt_stream((5, 0), &PdfDict::new(), &ct).unwrap();
        assert_eq!(out, b"PRC\0test");

        // Verify RC4 prefix helper stays consistent too.
        let sample = rc4_transform(b"key", b"hello");
        assert_eq!(rc4_transform(b"key", &sample), b"hello");
    }
}
