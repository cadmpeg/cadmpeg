// SPDX-License-Identifier: Apache-2.0
//! Bounded decoder for the historical Unix `compress` (`.Z`) LZW stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::layout::unix_compress_header as unix_compress;
use cadmpeg_core::decode::{
    u64_from_index, DecodeContext, ExpandSpec, LimitScope, ResourceDimension, ResourceLimit,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;

pub(crate) const UNIX_COMPRESS_MAGIC: &[u8] = &unix_compress::MAGIC_VALUE;

const BLOCK_MODE: u8 = 0x80;
const CLEAR: u16 = 256;

// resource-cap: MAX_EXPANDED_SECTION = 2
const MAX_EXPANDED_SECTION: usize = 256 * 1024 * 1024;

pub(crate) struct SectionExpansionLoss {
    pub(crate) section_offset: usize,
    pub(crate) message: String,
    pub(crate) cause: Cause,
}

impl SectionExpansionLoss {
    pub(crate) fn omitted(
        name: &str,
        section_offset: usize,
        payload_offset: usize,
        payload: &[u8],
        (cause, reason): (Cause, String),
    ) -> Self {
        let stored = payload.len();
        Self {
            section_offset,
            message: format!(
                "section `{name}` at offset {payload_offset}, {stored} stored bytes: \
                 {reason}; expansion omitted; source bytes retained"
            ),
            cause,
        }
    }
}

/// Expands the Unix-compress `payload` of one section. The inner error is the
/// reason to keep the stored bytes instead.
pub(crate) fn expand_lzw_section(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    expected_length: Option<usize>,
) -> Result<Result<Vec<u8>, (Cause, String)>, CodecError> {
    let refusal = match ctx.run_part(|| decode(ctx, payload, expected_length))? {
        Ok(Some(expanded)) => return Ok(Ok(expanded)),
        Ok(None) => (
            Cause::Unreadable,
            "invalid or incomplete LZW framing".to_owned(),
        ),
        Err(CodecError::Malformed(reason)) => (Cause::Unreadable, reason),
        Err(CodecError::ResourceLimit(limit)) => {
            let expansion = expected_length.map_or("expansion".to_owned(), |length| {
                format!("declared expansion of {length} bytes")
            });
            (
                Cause::Undecoded,
                format!("{expansion} exceeds the limit of {} bytes", limit.limit),
            )
        }
        Err(error) => return Err(error),
    };
    Ok(Err(refusal))
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    expected_length: Option<usize>,
) -> Result<Option<Vec<u8>>, CodecError> {
    if data.get(unix_compress::MAGIC..unix_compress::FLAGS) != Some(&[0x1f, 0x9d]) {
        return Ok(None);
    }
    let Some(&flags) = data.get(unix_compress::FLAGS) else {
        return Ok(None);
    };
    let Some(rest) = data.get(unix_compress::LEN..) else {
        return Ok(None);
    };
    let max_bits = usize::from(flags & 0x1f);
    if !(9..=16).contains(&max_bits) || flags & !(BLOCK_MODE | 0x1f) != 0 {
        return Ok(None);
    }
    admit_length(expected_length.unwrap_or(0))?;
    let block_mode = flags & BLOCK_MODE != 0;
    let Ok(max_bits_u32) = u32::try_from(max_bits) else {
        return Ok(None);
    };
    let Some(dictionary_limit) = 1_usize.checked_shl(max_bits_u32) else {
        return Ok(None);
    };
    let mut output = ctx.begin_expand(expected_length.map_or(ExpandSpec::Unknown, |length| {
        ExpandSpec::Exact(u64_from_index(length))
    }))?;
    let mut prefix = ctx.alloc_filled(dictionary_limit, 0u16, "creo LZW prefix slots")?;
    let mut suffix = ctx.alloc_filled(dictionary_limit, 0u8, "creo LZW suffix slots")?;
    for (value, slot) in suffix.iter_mut().take(256).enumerate() {
        let Ok(value) = u8::try_from(value) else {
            return Ok(None);
        };
        *slot = value;
    }

    let mut reader = CodeReader::new(rest, max_bits);
    let mut free_entry = if block_mode { 257usize } else { 256usize };
    let Some(first) = reader.next(free_entry, false) else {
        return Ok(None);
    };
    let first = usize::from(first);
    if first >= 256 {
        return Ok(None);
    }
    let mut old_code = first;
    let Ok(mut final_byte) = u8::try_from(first) else {
        return Ok(None);
    };
    if expected_length == Some(0) {
        return Ok(None);
    }
    output.write(&[final_byte])?;
    let mut written: usize = 1;
    let mut stack = Vec::new();

    while let Some(raw_code) = reader.next(free_entry, false) {
        if block_mode && raw_code == CLEAR {
            free_entry = 257;
            let Some(code) = reader.next(free_entry, true) else {
                return Err(CodecError::malformed(
                    "Creo LZW clear code has no following literal",
                ));
            };
            let code = usize::from(code);
            if code >= 256 {
                return Err(CodecError::malformed(
                    "Creo LZW clear code is followed by a nonliteral",
                ));
            }
            old_code = code;
            let Ok(byte) = u8::try_from(code) else {
                return Ok(None);
            };
            final_byte = byte;
            written = written
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("Creo LZW expansion length overflows"))?;
            if expected_length.is_some_and(|expected| written > expected) {
                return Err(CodecError::malformed(
                    "Creo LZW expansion exceeds its TOC length",
                ));
            }
            admit_length(written)?;
            output.write(&[final_byte])?;
            continue;
        }

        let input_code = usize::from(raw_code);
        let mut code = input_code;
        if code >= free_entry {
            if code != free_entry {
                return Err(CodecError::malformed(
                    "Creo LZW stream contains an undefined code",
                ));
            }
            if stack.len() == dictionary_limit {
                return Ok(None);
            }
            stack.push(final_byte);
            code = old_code;
        }
        while code >= 256 {
            if code >= free_entry || code >= dictionary_limit {
                return Ok(None);
            }
            if stack.len() == dictionary_limit {
                return Ok(None);
            }
            stack.push(suffix[code]);
            code = usize::from(prefix[code]);
        }
        let Ok(byte) = u8::try_from(code) else {
            return Ok(None);
        };
        final_byte = byte;
        let Some(next_written) = written
            .checked_add(1)
            .and_then(|value| value.checked_add(stack.len()))
        else {
            return Ok(None);
        };
        if expected_length.is_some_and(|expected| next_written > expected) {
            return Err(CodecError::malformed(
                "Creo LZW expansion exceeds its TOC length",
            ));
        }
        admit_length(next_written)?;
        output.write(&[final_byte])?;
        stack.reverse();
        output.write(&stack)?;
        stack.clear();
        written = next_written;

        if free_entry < dictionary_limit {
            let Ok(previous) = u16::try_from(old_code) else {
                return Ok(None);
            };
            prefix[free_entry] = previous;
            suffix[free_entry] = final_byte;
            free_entry = free_entry
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("Creo LZW dictionary index overflow"))?;
        }
        old_code = input_code;
    }

    if expected_length.is_some_and(|expected| written != expected) {
        return Err(CodecError::malformed(
            "Creo LZW expansion does not equal its TOC length",
        ));
    }
    if !reader.padding_is_zero() {
        return Err(CodecError::malformed(
            "Creo LZW stream has invalid final padding",
        ));
    }
    output.finalize_owned().map(Some)
}

fn admit_length(length: usize) -> Result<(), CodecError> {
    if length <= MAX_EXPANDED_SECTION {
        return Ok(());
    }
    Err(ResourceLimit::budget_exceeded(
        ResourceDimension::DecompressedBytes,
        u64_from_index(MAX_EXPANDED_SECTION),
        0,
        u64_from_index(length),
        "creo LZW section",
    )
    .with_scope(LimitScope::Part)
    .into())
}

struct CodeReader<'a> {
    data: &'a [u8],
    cursor: usize,
    block: &'a [u8],
    bit_offset: usize,
    start_limit: usize,
    width: usize,
    max_bits: usize,
}

impl<'a> CodeReader<'a> {
    fn new(data: &'a [u8], max_bits: usize) -> Self {
        Self {
            data,
            cursor: 0,
            block: &[],
            bit_offset: 0,
            start_limit: 0,
            width: 9,
            max_bits,
        }
    }

    fn padding_is_zero(&self) -> bool {
        if self.cursor != self.data.len() {
            return false;
        }
        let Some(bits) = self.block.len().checked_mul(8) else {
            return false;
        };
        if self.bit_offset > bits
            || bits
                .checked_sub(self.bit_offset)
                .is_none_or(|rem| rem >= self.width)
        {
            return false;
        }
        (self.bit_offset..bits).all(|bit| {
            u32::try_from(bit % 8)
                .ok()
                .and_then(|shift| self.block.get(bit / 8)?.checked_shr(shift))
                .is_some_and(|byte| (byte & 1) == 0)
        })
    }

    fn next(&mut self, free_entry: usize, clear: bool) -> Option<u16> {
        let max_code = 1_usize
            .checked_shl(u32::try_from(self.width).ok()?)?
            .checked_sub(1)?;
        if clear {
            self.width = 9;
            self.block = &[];
            self.bit_offset = 0;
            self.start_limit = 0;
        } else if free_entry > max_code && self.width < self.max_bits {
            self.width = self.width.checked_add(1)?;
            self.block = &[];
            self.bit_offset = 0;
            self.start_limit = 0;
        }
        if self.bit_offset >= self.start_limit {
            if self.cursor >= self.data.len() {
                return None;
            }
            let end = self.cursor.checked_add(self.width)?.min(self.data.len());
            self.block = self.data.get(self.cursor..end)?;
            self.cursor = end;
            self.bit_offset = 0;
            self.start_limit = self
                .block
                .len()
                .checked_mul(8)?
                .checked_sub(self.width.checked_sub(1)?)?;
            if self.start_limit == 0 {
                return None;
            }
        }
        let mut code = 0_u16;
        for bit in 0..self.width {
            let source = self.bit_offset.checked_add(bit)?;
            let value = self
                .block
                .get(source / 8)?
                .checked_shr(u32::try_from(source % 8).ok()?)?
                & 1;
            code |= u16::from(value).checked_shl(u32::try_from(bit).ok()?)?;
        }
        self.bit_offset = self.bit_offset.checked_add(self.width)?;
        Some(code)
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::nine_bit_codes;

    use super::CLEAR;

    fn decode(data: &[u8], expected_length: usize) -> Option<Vec<u8>> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
            .expect("test stream is admitted");
        match super::decode(&ctx, data, Some(expected_length)) {
            Ok(value) => value,
            Err(cadmpeg_core::CodecError::Malformed(_)) => None,
            Err(error) => panic!("test stream resource refusal: {error}"),
        }
    }

    #[test]
    fn toc_expansions_share_the_cumulative_limit() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
        use cadmpeg_core::CodecError;

        let stream = [0x1f, 0x9d, 0x10, 0x41, 0x84, 0x0c, 0x01];
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_decompressed_bytes_total = 5;
        let (ctx, _) = DecodeContext::from_root_bytes(&stream, &arena, &policy)
            .expect("small compressed input is admitted");
        assert_eq!(
            super::decode(&ctx, &stream, Some(3)).expect("first section is admitted"),
            Some(b"ABC".to_vec())
        );
        let error = super::decode(&ctx, &stream, Some(3))
            .expect_err("second section exceeds the remaining two bytes");
        assert!(matches!(
            error,
            CodecError::ResourceLimit(limit)
                if limit.dimension == ResourceDimension::DecompressedBytes
                    && limit.operation == "begin_expand"
        ));
    }

    #[test]
    fn a_stream_without_a_declared_length_expands_to_its_last_code() {
        let stream = [0x1f, 0x9d, 0x10, 0x41, 0x84, 0x0c, 0x01];
        crate::decode::with_service_context(|ctx| {
            assert_eq!(
                super::decode(ctx, &stream, None).expect("bounded expansion"),
                Some(b"ABC".to_vec())
            );
        });
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_decompressed_bytes_per_expand = 2;
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
                .expect("small compressed input is admitted");
        assert!(matches!(
            super::decode(&ctx, &stream, None),
            Err(cadmpeg_core::CodecError::ResourceLimit(limit)) if limit.limit == 2
        ));
    }

    #[test]
    fn rejects_invalid_header_flags() {
        assert_eq!(decode(&[0x1f, 0x9d, 0x08], 0), None);
        assert_eq!(decode(&[0x1f, 0x9d, 0x30], 0), None);
    }

    #[test]
    fn rejects_truncated_code_block() {
        assert_eq!(decode(&[0x1f, 0x9d, 0x09, 0x00], 1), None);
    }

    #[test]
    fn non_block_mode_starts_with_literal_dictionary_slot_256() {
        let mut stream = vec![0x1f, 0x9d, 0x10];
        stream.extend(nine_bit_codes(&[u16::from(b'A'), u16::from(b'A'), 256]));
        assert_eq!(decode(&stream, 4), Some(b"AAAA".to_vec()));
    }

    #[test]
    fn non_block_mode_grows_width_after_filling_the_nine_bit_dictionary() {
        let values = std::iter::once(u16::from(b'A'))
            .chain(std::iter::repeat_n(u16::from(b'A'), 257))
            .collect::<Vec<_>>();
        let mut packed = Vec::new();
        for (width, block) in [(9, &values[..257]), (10, &values[257..])] {
            for chunk in block.chunks(8) {
                let block_offset = packed.len();
                let bytes = if width == 10 {
                    (chunk.len() * width).div_ceil(8)
                } else {
                    width
                };
                packed.resize(block_offset + bytes, 0);
                for (index, value) in chunk.iter().copied().enumerate() {
                    for bit in 0..width {
                        let bit_offset = index * width + bit;
                        packed[block_offset + bit_offset / 8] |= u8::try_from((value >> bit) & 1)
                            .expect("required invariant")
                            << (bit_offset % 8);
                    }
                }
            }
        }
        let mut stream = vec![0x1f, 0x9d, 0x10];
        stream.extend(packed);
        assert_eq!(
            decode(&stream, values.len()),
            Some(vec![b'A'; values.len()])
        );
    }

    #[test]
    fn decodes_block_mode_dictionary_references() {
        let stream = [
            0x1f, 0x9d, 0x90, 0x54, 0x9e, 0x08, 0x29, 0xf2, 0x44, 0x8a, 0x93, 0x27, 0x54, 0x02,
            0x0e, 0x2c, 0xa8, 0x90, 0xa0, 0x41, 0x84, 0x0a, 0x00,
        ];
        assert_eq!(
            decode(&stream, 25),
            Some(b"TOBEORNOTTOBEORTOBEORNOT\n".to_vec())
        );
    }

    #[test]
    fn block_mode_clear_reserves_the_clear_code() {
        let mut stream = vec![0x1f, 0x9d, 0x90];
        let mut first_block = nine_bit_codes(&[u16::from(b'A'), CLEAR]);
        first_block.resize(9, 0);
        stream.extend(first_block);
        stream.extend(nine_bit_codes(&[u16::from(b'B'), u16::from(b'C'), 257]));
        assert_eq!(decode(&stream, 5), Some(b"ABCBC".to_vec()));
    }
    #[test]
    fn lzw_rejects_output_after_declared_prefix() {
        let stream = [0x1f, 0x9d, 0x10, 0x41, 0x84, 0x0c, 0x01];
        crate::decode::with_service_context(|ctx| {
            assert!(matches!(
                super::decode(ctx, &stream, Some(1)),
                Err(cadmpeg_core::CodecError::Malformed(_))
            ));
        });
    }
}
