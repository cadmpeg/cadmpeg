// SPDX-License-Identifier: Apache-2.0
//! Packed Solid Edge display streams (`docs/formats/solidedge.md` §16.1).
//!
//! Each packed stream holds repeated blocks of `(u32 plain_len, u32 packed_len)`
//! followed by a zlib member of `packed_len` bytes, terminated by `(0, 0)` and
//! four `0xED` bytes.

use cadmpeg_container::compression::inflate_zlib_member_owned;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

/// Maximum uncompressed byte length of one packed block stated by the format.
// resource-cap: MAX_PACKED_BLOCK_BYTES = 1
const MAX_PACKED_BLOCK_BYTES: usize = 0x1_0000;
/// Trailer byte sequence that closes a packed stream after `(0, 0)`.
const TRAILER_BYTE: u8 = 0xED;
/// Required number of closing trailer bytes.
const TRAILER_LEN: usize = 4;

/// A decoded packed stream and whether its trailer held extra `0xED` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackedStream {
    pub(crate) bytes: Vec<u8>,
    pub(crate) extra_trailer_bytes: usize,
}

/// Failure reading a packed stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PackedError {
    Truncated,
    BlockTooLarge(u32),
    ZeroLengthBlock,
    LengthMismatch { declared: usize, actual: usize },
    BadTrailer,
    Inflate(String),
}

impl std::fmt::Display for PackedError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => formatter.write_str("packed stream is truncated"),
            Self::BlockTooLarge(size) => {
                write!(formatter, "packed block declares {size} uncompressed bytes")
            }
            Self::ZeroLengthBlock => formatter.write_str("packed block has one zero length field"),
            Self::LengthMismatch { declared, actual } => {
                write!(
                    formatter,
                    "packed block length mismatch (declared {declared}, actual {actual})"
                )
            }
            Self::BadTrailer => formatter.write_str("packed stream has an invalid trailer"),
            Self::Inflate(message) => write!(formatter, "packed block inflate failed: {message}"),
        }
    }
}

/// Inflate a packed stream from `source` to its closing trailer.
///
/// Propagates [`CodecError::ResourceLimit`] so session budgets still abort.
pub(crate) fn decode_packed(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
) -> Result<Result<PackedStream, PackedError>, CodecError> {
    let mut pos = 0usize;
    let total = source.window().len();
    let mut out = Vec::new();
    loop {
        if pos.checked_add(8).is_none_or(|end| end > total) {
            return Ok(Err(PackedError::Truncated));
        }
        let Some(plain_len) = View::u32_le_at(source.window(), pos) else {
            return Ok(Err(PackedError::Truncated));
        };
        let Some(packed_len) = View::u32_le_at(source.window(), pos + 4) else {
            return Ok(Err(PackedError::Truncated));
        };
        pos += 8;
        if plain_len == 0 && packed_len == 0 {
            let trailer = &source.window()[pos..];
            if trailer.len() < TRAILER_LEN
                || !trailer[..TRAILER_LEN]
                    .iter()
                    .all(|&byte| byte == TRAILER_BYTE)
            {
                return Ok(Err(PackedError::BadTrailer));
            }
            return Ok(Ok(PackedStream {
                bytes: out,
                extra_trailer_bytes: trailer.len() - TRAILER_LEN,
            }));
        }
        if plain_len == 0 || packed_len == 0 {
            return Ok(Err(PackedError::ZeroLengthBlock));
        }
        let Ok(plain_usize) = usize::try_from(plain_len) else {
            return Ok(Err(PackedError::BlockTooLarge(plain_len)));
        };
        if plain_usize > MAX_PACKED_BLOCK_BYTES {
            return Ok(Err(PackedError::BlockTooLarge(plain_len)));
        }
        let Ok(packed_usize) = usize::try_from(packed_len) else {
            return Ok(Err(PackedError::Truncated));
        };
        let Some(block_end) = pos.checked_add(packed_usize) else {
            return Ok(Err(PackedError::Truncated));
        };
        if block_end > total {
            return Ok(Err(PackedError::Truncated));
        }
        let block_view = View::over_retained(&source.window()[pos..block_end]);
        let (mut chunk, consumed) = match inflate_zlib_member_owned(
            ctx,
            block_view,
            ExpandSpec::Exact(u64::from(plain_len)),
        ) {
            Ok(pair) => pair,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => return Ok(Err(PackedError::Inflate(error.to_string()))),
        };
        if consumed != packed_usize {
            return Ok(Err(PackedError::LengthMismatch {
                declared: packed_usize,
                actual: consumed,
            }));
        }
        if chunk.len() != plain_usize {
            return Ok(Err(PackedError::LengthMismatch {
                declared: plain_usize,
                actual: chunk.len(),
            }));
        }
        out.append(&mut chunk);
        pos = block_end;
    }
}

#[cfg(test)]
pub(crate) fn encode_packed_stored(plain: &[u8]) -> Vec<u8> {
    fn adler32(bytes: &[u8]) -> u32 {
        let mut s1: u32 = 1;
        let mut s2: u32 = 0;
        for &byte in bytes {
            s1 = (s1 + u32::from(byte)) % 65_521;
            s2 = (s2 + s1) % 65_521;
        }
        (s2 << 16) | s1
    }

    fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let mut chunks = data.chunks(0xffff).peekable();
        if data.is_empty() {
            out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
        }
        while let Some(chunk) = chunks.next() {
            let final_flag = u8::from(chunks.peek().is_none());
            let len = u16::try_from(chunk.len()).unwrap();
            let nlen = !len;
            out.push(final_flag);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&nlen.to_le_bytes());
            out.extend_from_slice(chunk);
        }
        out.extend_from_slice(&adler32(data).to_be_bytes());
        out
    }

    let mut out = Vec::new();
    for chunk in plain.chunks(MAX_PACKED_BLOCK_BYTES) {
        let packed = zlib_stored(chunk);
        out.extend_from_slice(&u32::try_from(chunk.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&u32::try_from(packed.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&packed);
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&[TRAILER_BYTE; TRAILER_LEN]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    fn with_ctx<T>(input_len: usize, f: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let ctx =
            DecodeContext::for_loaded_input(&arena, &policy, u64::try_from(input_len).unwrap())
                .unwrap();
        f(&ctx)
    }

    #[test]
    fn decodes_multi_block_packed_stream() {
        let mut data = Vec::new();
        for index in 0..70_000u32 {
            data.push(u8::try_from(index % 251).unwrap());
        }
        let encoded = encode_packed_stored(&data);
        let decoded = with_ctx(encoded.len(), |ctx| {
            decode_packed(ctx, View::over_retained(&encoded))
                .unwrap()
                .unwrap()
        });
        assert_eq!(decoded.bytes, data);
        assert_eq!(decoded.extra_trailer_bytes, 0);
    }

    #[test]
    fn tolerates_extra_ed_trailer_byte_and_reports_count() {
        let mut encoded = encode_packed_stored(b"hello");
        encoded.push(TRAILER_BYTE);
        let decoded = with_ctx(encoded.len(), |ctx| {
            decode_packed(ctx, View::over_retained(&encoded))
                .unwrap()
                .unwrap()
        });
        assert_eq!(decoded.bytes, b"hello");
        assert_eq!(decoded.extra_trailer_bytes, 1);
    }

    #[test]
    fn rejects_bad_trailer_and_oversized_block() {
        let mut bad = encode_packed_stored(b"hello");
        *bad.last_mut().unwrap() = 0x00;
        let err = with_ctx(bad.len(), |ctx| {
            decode_packed(ctx, View::over_retained(&bad)).unwrap()
        });
        assert_eq!(err, Err(PackedError::BadTrailer));

        let mut big = Vec::new();
        big.extend_from_slice(&(u32::try_from(MAX_PACKED_BLOCK_BYTES).unwrap() + 1).to_le_bytes());
        big.extend_from_slice(&4u32.to_le_bytes());
        big.extend_from_slice(&[0; 4]);
        let err = with_ctx(big.len(), |ctx| {
            decode_packed(ctx, View::over_retained(&big)).unwrap()
        });
        assert_eq!(err, Err(PackedError::BlockTooLarge(0x1_0001)));
    }
}
