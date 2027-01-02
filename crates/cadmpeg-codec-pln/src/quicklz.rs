// SPDX-License-Identifier: Apache-2.0
//! Bounded pure-Rust `QuickLZ` 1.5.0 level-1 decompressor for `ROF FDB ` streams.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

const MIN_END_LITERALS: usize = 11;

/// Failure returned by [`decompress_level1`].
#[derive(Debug)]
pub(crate) enum QlzError {
    Truncated,
    UnsupportedLevel(u8),
    InvalidSize {
        compressed: usize,
        decompressed: usize,
    },
    InvalidMatch {
        offset: usize,
        length: usize,
        out_pos: usize,
        out_len: usize,
    },
    OutputLimitExceeded {
        declared: usize,
        limit: u64,
    },
    Context(CodecError),
}

impl std::fmt::Display for QlzError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("QuickLZ stream truncated"),
            Self::UnsupportedLevel(lvl) => {
                write!(f, "unsupported QuickLZ compression level {lvl}")
            }
            Self::InvalidSize {
                compressed,
                decompressed,
            } => write!(
                f,
                "invalid QuickLZ sizes (compressed={compressed}, decompressed={decompressed})"
            ),
            Self::InvalidMatch {
                offset,
                length,
                out_pos,
                out_len,
            } => write!(
                f,
                "invalid QuickLZ match (offset={offset}, length={length}, pos={out_pos}/{out_len})"
            ),
            Self::OutputLimitExceeded { declared, limit } => write!(
                f,
                "QuickLZ declared output {declared} exceeds limit {limit}"
            ),
            Self::Context(err) => write!(f, "{err}"),
        }
    }
}

/// Parsed `QuickLZ` stream header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QlzHeader {
    pub(crate) header_len: usize,
    pub(crate) compressed: bool,
    pub(crate) level: u8,
    pub(crate) compressed_size: usize,
    pub(crate) decompressed_size: usize,
}

/// Parses a `QuickLZ` 1.5.0 frame header without decompressing the body.
pub(crate) fn parse_header(src: &[u8]) -> Result<QlzHeader, QlzError> {
    let flags = *src.first().ok_or(QlzError::Truncated)?;
    let level = (flags >> 2) & 0x03;
    let compressed = (flags & 0x01) != 0;
    if (flags & 0x02) != 0 {
        let csize = index_from_u32(View::u32_le_at(src, 1).ok_or(QlzError::Truncated)?);
        let dsize = index_from_u32(View::u32_le_at(src, 5).ok_or(QlzError::Truncated)?);
        Ok(QlzHeader {
            header_len: 9,
            compressed,
            level,
            compressed_size: csize,
            decompressed_size: dsize,
        })
    } else {
        let csize = usize::from(*src.get(1).ok_or(QlzError::Truncated)?);
        let dsize = usize::from(*src.get(2).ok_or(QlzError::Truncated)?);
        Ok(QlzHeader {
            header_len: 3,
            compressed,
            level,
            compressed_size: csize,
            decompressed_size: dsize,
        })
    }
}

#[inline]
fn hash_triplet(dst: &[u8], pos: usize) -> Option<usize> {
    let end = pos.checked_add(3)?;
    let tri: [u8; 3] = dst.get(pos..end)?.try_into().ok()?;
    let [b0, b1, b2] = tri;
    let v = u32::from(b0) | (u32::from(b1) << 8) | (u32::from(b2) << 16);
    Some(index_from_u32(((v >> 12) ^ v) & 0x0FFF))
}

/// Decompresses a single `QuickLZ` 1.5.0 level-1 frame under `ctx` expansion
/// ceilings and `max_out`.
pub(crate) fn decompress_level1(
    ctx: &DecodeContext<'_>,
    src: &[u8],
    max_out: usize,
) -> Result<Vec<u8>, QlzError> {
    let hdr = parse_header(src)?;
    if hdr.level != 1 {
        return Err(QlzError::UnsupportedLevel(hdr.level));
    }
    if hdr.compressed_size < hdr.header_len || hdr.compressed_size > src.len() {
        return Err(QlzError::InvalidSize {
            compressed: hdr.compressed_size,
            decompressed: hdr.decompressed_size,
        });
    }
    let cap = u64_from_index(max_out).min(ctx.per_expand_allowance());
    let declared_u64 = u64_from_index(hdr.decompressed_size);
    if declared_u64 > cap {
        return Err(QlzError::OutputLimitExceeded {
            declared: hdr.decompressed_size,
            limit: cap,
        });
    }

    let mut writer = ctx
        .begin_expand(ExpandSpec::Exact(declared_u64))
        .map_err(QlzError::Context)?;
    let frame = src.get(..hdr.compressed_size).ok_or(QlzError::Truncated)?;
    let dst = if hdr.compressed {
        decode_compressed_body(ctx, frame, hdr.header_len, hdr.decompressed_size)?
    } else {
        let body_end = hdr
            .header_len
            .checked_add(hdr.decompressed_size)
            .ok_or(QlzError::Truncated)?;
        let body = frame
            .get(hdr.header_len..body_end)
            .ok_or(QlzError::Truncated)?;
        body.to_vec()
    };
    writer.write(&dst).map_err(QlzError::Context)?;
    // discarded-value: finalize commits the expansion budget record; dst is returned directly
    let _ = writer.finalize().map_err(QlzError::Context)?;
    Ok(dst)
}

fn decode_compressed_body(
    ctx: &DecodeContext<'_>,
    frame: &[u8],
    header_len: usize,
    dsize: usize,
) -> Result<Vec<u8>, QlzError> {
    if dsize == 0 {
        return Ok(Vec::new());
    }
    let mut dst = ctx
        .alloc_filled(dsize, 0_u8, "quicklz output")
        .map_err(QlzError::Context)?;
    let mut ht = ctx
        .alloc_filled(4096, 0_usize, "quicklz hash table")
        .map_err(QlzError::Context)?
        .into_boxed_slice();
    let mut sp = header_len;
    let mut dp = 0_usize;
    let mut cword_val: u32 = 1;
    let mut last_hashed: Option<usize> = None;
    let last_matchstart = dsize.checked_sub(MIN_END_LITERALS);

    loop {
        if cword_val == 1 {
            cword_val = View::u32_le_at(frame, sp).ok_or(QlzError::Truncated)?;
            sp = sp.checked_add(4).ok_or(QlzError::Truncated)?;
        }
        if (cword_val & 1) != 0 {
            cword_val >>= 1;
            let mut fetch_bytes = [0_u8; 4];
            if let Some(tail) = frame.get(sp..) {
                let copy_len = tail.len().min(4);
                if let (Some(dst_slice), Some(src_slice)) =
                    (fetch_bytes.get_mut(..copy_len), tail.get(..copy_len))
                {
                    dst_slice.copy_from_slice(src_slice);
                }
            }
            let fetch = View::u32_le_at(&fetch_bytes, 0).ok_or(QlzError::Truncated)?;
            // Masked to 12 bits (0..4096), matching the 4096-entry hash table.
            let hash_idx = index_from_u32((fetch >> 4) & 0x0FFF);
            let src_pos = ht.get(hash_idx).copied().ok_or(QlzError::InvalidMatch {
                offset: 0,
                length: 0,
                out_pos: dp,
                out_len: dsize,
            })?;
            let match_len = if (fetch & 0x0F) != 0 {
                sp = sp.checked_add(2).ok_or(QlzError::Truncated)?;
                let len_u32 = (fetch & 0x0F)
                    .checked_add(2)
                    .ok_or(QlzError::InvalidMatch {
                        offset: src_pos,
                        length: 0,
                        out_pos: dp,
                        out_len: dsize,
                    })?;
                index_from_u32(len_u32)
            } else {
                let len_off = sp.checked_add(2).ok_or(QlzError::Truncated)?;
                let len_byte = *frame.get(len_off).ok_or(QlzError::Truncated)?;
                sp = sp.checked_add(3).ok_or(QlzError::Truncated)?;
                usize::from(len_byte)
            };
            let match_end = dp.checked_add(match_len).ok_or(QlzError::InvalidMatch {
                offset: src_pos,
                length: match_len,
                out_pos: dp,
                out_len: dsize,
            })?;
            if match_len == 0 || src_pos > dp || match_end > dsize {
                return Err(QlzError::InvalidMatch {
                    offset: src_pos,
                    length: match_len,
                    out_pos: dp,
                    out_len: dsize,
                });
            }
            for i in 0..match_len {
                let src_i = src_pos.checked_add(i).ok_or(QlzError::InvalidMatch {
                    offset: src_pos,
                    length: match_len,
                    out_pos: dp,
                    out_len: dsize,
                })?;
                let dst_i = dp.checked_add(i).ok_or(QlzError::InvalidMatch {
                    offset: src_pos,
                    length: match_len,
                    out_pos: dp,
                    out_len: dsize,
                })?;
                let byte = *dst.get(src_i).ok_or(QlzError::InvalidMatch {
                    offset: src_pos,
                    length: match_len,
                    out_pos: dp,
                    out_len: dsize,
                })?;
                let slot = dst.get_mut(dst_i).ok_or(QlzError::InvalidMatch {
                    offset: src_pos,
                    length: match_len,
                    out_pos: dp,
                    out_len: dsize,
                })?;
                *slot = byte;
            }
            loop {
                let next = match last_hashed {
                    None => 0,
                    Some(prev) => {
                        let Some(n) = prev.checked_add(1) else {
                            break;
                        };
                        n
                    }
                };
                if next > dp {
                    break;
                }
                if let Some(next_hash_idx) = hash_triplet(&dst, next) {
                    if let Some(slot) = ht.get_mut(next_hash_idx) {
                        *slot = next;
                    }
                }
                last_hashed = Some(next);
            }
            dp = match_end;
            last_hashed = dp.checked_sub(1);
            if dp >= dsize {
                break;
            }
        } else if last_matchstart.is_some_and(|limit| dp <= limit) {
            cword_val >>= 1;
            let b = *frame.get(sp).ok_or(QlzError::Truncated)?;
            let slot = dst.get_mut(dp).ok_or(QlzError::Truncated)?;
            *slot = b;
            dp = dp.checked_add(1).ok_or(QlzError::Truncated)?;
            sp = sp.checked_add(1).ok_or(QlzError::Truncated)?;
            if let Some(limit) = dp.checked_sub(3) {
                loop {
                    let next = match last_hashed {
                        None => 0,
                        Some(prev) => {
                            let Some(n) = prev.checked_add(1) else {
                                break;
                            };
                            n
                        }
                    };
                    if next > limit {
                        break;
                    }
                    if let Some(next_hash_idx) = hash_triplet(&dst, next) {
                        if let Some(slot) = ht.get_mut(next_hash_idx) {
                            *slot = next;
                        }
                    }
                    last_hashed = Some(next);
                }
            }
            if dp >= dsize {
                break;
            }
        } else {
            while dp < dsize {
                if cword_val == 1 {
                    let next_sp = sp.checked_add(4).ok_or(QlzError::Truncated)?;
                    if next_sp > frame.len() {
                        return Err(QlzError::Truncated);
                    }
                    sp = next_sp;
                    cword_val = 0x8000_0000;
                }
                let b = *frame.get(sp).ok_or(QlzError::Truncated)?;
                let slot = dst.get_mut(dp).ok_or(QlzError::Truncated)?;
                *slot = b;
                dp = dp.checked_add(1).ok_or(QlzError::Truncated)?;
                sp = sp.checked_add(1).ok_or(QlzError::Truncated)?;
                cword_val >>= 1;
            }
            break;
        }
    }
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::{decompress_level1, QlzError};

    fn with_ctx<T>(f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
            .expect("decode context");
        let out = f(&ctx);
        ctx.finish_session().expect("finish session");
        out
    }

    #[test]
    fn decompresses_short_and_long_uncompressed_frames() {
        let payload = b"BL\x01\x00\x00\x00\x01\x00\x01\x00\x00\x00\x00\x00\x00\x00";
        let mut short = vec![
            0x44,
            u8::try_from(payload.len() + 3).unwrap(),
            u8::try_from(payload.len()).unwrap(),
        ];
        short.extend_from_slice(payload);

        let mut long = vec![0x46];
        long.extend_from_slice(&u32::try_from(payload.len() + 9).unwrap().to_le_bytes());
        long.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        long.extend_from_slice(payload);

        with_ctx(|ctx| {
            assert_eq!(decompress_level1(ctx, &short, 1024).unwrap(), payload);
            assert_eq!(decompress_level1(ctx, &long, 1024).unwrap(), payload);
        });
    }

    #[test]
    fn rejects_unsupported_level_and_output_limit() {
        let bad_level = [0x48, 3, 0];
        let mut oversized = vec![0x46];
        oversized.extend_from_slice(&9_u32.to_le_bytes());
        oversized.extend_from_slice(&(4096_u32).to_le_bytes());

        with_ctx(|ctx| {
            assert!(matches!(
                decompress_level1(ctx, &bad_level, 1024),
                Err(QlzError::UnsupportedLevel(2))
            ));
            assert!(matches!(
                decompress_level1(ctx, &oversized, 128),
                Err(QlzError::OutputLimitExceeded { .. })
            ));
        });
    }

    #[test]
    fn decompresses_compressed_frame_with_match() {
        // Emit 3 literal 'A' bytes (indexed at pos 0 -> hash("AAA")), then copy 10 bytes from hash("AAA").
        let dsize: u32 = 13;
        let hash_aaa = {
            let v: u32 = 0x41 | (0x41 << 8) | (0x41 << 16);
            u16::try_from(((v >> 12) ^ v) & 0x0FFF).unwrap()
        };
        // cword: bits 0,1,2 = 0 (literals), bit 3 = 1 (match), rest = 0.
        // Wait: match writes dst[3..13] overlapping with src_pos=0.
        let cword: u32 = 0x8000_0008;
        let match_tok: u16 = (hash_aaa << 4) | 8; // len = 8 + 2 = 10
        let mut frame = Vec::new();
        frame.push(0x47);
        frame.extend_from_slice(&0_u32.to_le_bytes());
        frame.extend_from_slice(&dsize.to_le_bytes());
        frame.extend_from_slice(&cword.to_le_bytes());
        frame.extend_from_slice(b"AAA");
        frame.extend_from_slice(&match_tok.to_le_bytes());
        let csize = u32::try_from(frame.len()).unwrap();
        frame[1..5].copy_from_slice(&csize.to_le_bytes());

        // Wait: last_matchstart = dsize - 11 = 2, so match at dp=3 works, and literal end copies remaining.
        with_ctx(|ctx| {
            let out = decompress_level1(ctx, &frame, 1024).unwrap();
            assert_eq!(out, vec![b'A'; 13]);
        });
    }

    #[test]
    fn rejects_truncated_uncompressed_and_short_tail_match_frames() {
        let short_uncompressed = [0x44, 5, 10, 0, 0];
        let zero_len_match = [0x45, 10, 12, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        let truncated_match = [0x45, 9, 12, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00];

        with_ctx(|ctx| {
            assert!(matches!(
                decompress_level1(ctx, &short_uncompressed, 1024),
                Err(QlzError::Truncated)
            ));
            assert!(matches!(
                decompress_level1(ctx, &zero_len_match, 1024),
                Err(QlzError::InvalidMatch { length: 0, .. })
            ));
            assert!(matches!(
                decompress_level1(ctx, &truncated_match, 1024),
                Err(QlzError::Truncated)
            ));
        });
    }
}
