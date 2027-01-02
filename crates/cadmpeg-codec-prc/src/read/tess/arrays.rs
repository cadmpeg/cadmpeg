// SPDX-License-Identifier: Apache-2.0
//! Unsigned and signed Huffman-coded arrays, compressed integer arrays, and
//! delta-encoded index arrays for ISO 14739-1 tessellation streams.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};

use crate::bits::{BitError, BitReader, MAX_ZERO_BIT_ELEMENTS};

/// LSB-first cursor over a Huffman block stored as 32-bit words.
struct LsbReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
    total_bits: usize,
}

impl<'a> LsbReader<'a> {
    fn new(data: &'a [u8], total_bits: usize) -> Self {
        let cap = data.len().checked_mul(8).unwrap_or(total_bits);
        Self {
            data,
            bit_pos: 0,
            total_bits: total_bits.min(cap),
        }
    }

    fn read(&mut self, count: u32) -> Result<u32, BitError> {
        if count == 0 {
            return Ok(0);
        }
        if count > 32 {
            return Err(BitError::invalid(
                self.bit_pos,
                format!("Huffman bit width {count} exceeds 32"),
            ));
        }
        let count_usize = usize::try_from(count)
            .map_err(|_| BitError::invalid(self.bit_pos, "Huffman width overflows usize"))?;
        let end = self
            .bit_pos
            .checked_add(count_usize)
            .ok_or_else(|| BitError::truncated(self.bit_pos, "Huffman cursor overflow"))?;
        if end > self.total_bits {
            return Err(BitError::truncated(
                self.bit_pos,
                "Huffman LSB block truncated",
            ));
        }
        let mut out: u32 = 0;
        let mut shift: u32 = 0;
        let mut rem = count_usize;
        let mut pos = self.bit_pos;
        while rem > 0 {
            let bi = pos >> 3;
            let bo = pos & 7;
            let avail = 8usize
                .checked_sub(bo)
                .ok_or_else(|| BitError::invalid(pos, "bit offset overflow"))?;
            let take = rem.min(avail);
            let mask_u64 = 1u64
                .checked_shl(u32::try_from(take).unwrap_or(0))
                .and_then(|v| v.checked_sub(1))
                .ok_or_else(|| BitError::invalid(pos, "mask shift overflow"))?;
            let mask = u32::try_from(mask_u64)
                .map_err(|_| BitError::invalid(pos, "mask overflows u32"))?;
            let Some(&byte) = self.data.get(bi) else {
                return Err(BitError::truncated(pos, "Huffman byte index out of range"));
            };
            let bits = (u32::from(byte) >> bo) & mask;
            out |= bits << shift;
            pos = pos
                .checked_add(take)
                .ok_or_else(|| BitError::truncated(pos, "Huffman cursor overflow"))?;
            let take_u32 = u32::try_from(take)
                .map_err(|_| BitError::invalid(pos, "chunk width overflows u32"))?;
            shift = shift
                .checked_add(take_u32)
                .ok_or_else(|| BitError::invalid(pos, "shift overflow"))?;
            rem = rem
                .checked_sub(take)
                .ok_or_else(|| BitError::invalid(pos, "remaining bit underflow"))?;
        }
        self.bit_pos = pos;
        Ok(out)
    }
}

/// Reads an array of unsigned 8-bit symbols (plain or Huffman-coded).
pub(crate) fn read_unsigned_u8_array(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
    has_compressed_bit: bool,
    bits_per_element: u32,
    default_compressed: bool,
) -> Result<Vec<u8>, BitError> {
    let raw = read_raw_unsigned_elements(
        reader,
        ctx,
        has_compressed_bit,
        bits_per_element,
        default_compressed,
        false,
    )?;
    let mut out = Vec::new();
    out.try_reserve_exact(raw.len())
        .map_err(|_| BitError::invalid(reader.bit_pos(), "u8 array allocation failed"))?;
    for v in raw {
        out.push(
            u8::try_from(v).map_err(|_| {
                BitError::invalid(reader.bit_pos(), format!("symbol {v} exceeds u8"))
            })?,
        );
    }
    Ok(out)
}

/// Reads an array of unsigned 16-bit symbols (plain or Huffman-coded), keeping
/// the full `0..=65535` range.
pub(crate) fn read_unsigned_u16_array(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
    has_compressed_bit: bool,
    bits_per_element: u32,
    default_compressed: bool,
) -> Result<Vec<u16>, BitError> {
    read_raw_unsigned_elements(
        reader,
        ctx,
        has_compressed_bit,
        bits_per_element,
        default_compressed,
        true,
    )
}

/// Reads an array of signed symbols of width `bits_per_element` (`1..=16`),
/// stored as bytes when uncompressed.
pub(crate) fn read_signed_i8_array(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
    has_compressed_bit: bool,
    bits_per_element: u32,
    default_compressed: bool,
) -> Result<Vec<i8>, BitError> {
    let start = reader.bit_pos();
    let compressed = if has_compressed_bit {
        reader.read_bool()?
    } else {
        default_compressed
    };
    if !compressed {
        let count = reader.read_length(8)?;
        charge(ctx, count, "PRC signed byte array")?;
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| BitError::invalid(start, "signed byte array allocation failed"))?;
        for _ in 0..count {
            out.push(i8::from_ne_bytes([reader.read_u8()?]));
        }
        return Ok(out);
    }
    let raw = read_huffman_block_u16(reader, ctx, bits_per_element)?;
    let mut out = Vec::new();
    out.try_reserve_exact(raw.len())
        .map_err(|_| BitError::invalid(start, "signed Huffman array allocation failed"))?;
    let shift = 32u32
        .checked_sub(bits_per_element)
        .ok_or_else(|| BitError::invalid(start, "invalid signed symbol width"))?;
    for sym in raw {
        let extended = i32::from_ne_bytes((u32::from(sym) << shift).to_ne_bytes()) >> shift;
        out.push(i8::try_from(extended).map_err(|_| {
            BitError::invalid(start, format!("signed symbol {extended} out of i8 range"))
        })?);
    }
    Ok(out)
}

fn read_raw_unsigned_elements(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
    has_compressed_bit: bool,
    bits_per_element: u32,
    default_compressed: bool,
    wide: bool,
) -> Result<Vec<u16>, BitError> {
    let start = reader.bit_pos();
    let compressed = if has_compressed_bit {
        reader.read_bool()?
    } else {
        default_compressed
    };
    if !compressed {
        let min_bits = if wide { 16 } else { 8 };
        let count = reader.read_length(min_bits)?;
        charge(ctx, count, "PRC plain unsigned array")?;
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| BitError::invalid(start, "plain array allocation failed"))?;
        for _ in 0..count {
            let value = if wide {
                reader.read_u16_le()?
            } else {
                u16::from(reader.read_u8()?)
            };
            out.push(value);
        }
        return Ok(out);
    }
    read_huffman_block_u16(reader, ctx, bits_per_element)
}

fn read_huffman_block_u16(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
    bits_per_element: u32,
) -> Result<Vec<u16>, BitError> {
    let start = reader.bit_pos();
    let word_count = reader.read_length(32)?;
    if word_count == 0 {
        return Ok(Vec::new());
    }
    let byte_count = word_count
        .checked_mul(4)
        .ok_or_else(|| BitError::truncated(start, "Huffman word count overflow"))?;
    let block = reader.read_bytes(ctx, byte_count)?;
    let bits_last = reader.read_u32()?;
    if bits_last > 32 {
        return Err(BitError::invalid(
            reader.bit_pos(),
            format!("Huffman bits_in_last_word {bits_last} exceeds 32"),
        ));
    }
    let block_bits = byte_count
        .checked_mul(8)
        .ok_or_else(|| BitError::truncated(start, "Huffman block bit length overflow"))?;
    let bits_last_usize = usize::try_from(bits_last)
        .map_err(|_| BitError::invalid(start, "bits_in_last_word overflows usize"))?;
    let total_bits = block_bits
        .checked_sub(32)
        .and_then(|v| v.checked_add(bits_last_usize))
        .ok_or_else(|| BitError::invalid(start, "Huffman total bit length overflow"))?;
    decode_huffman_u16(&block, total_bits, bits_per_element, ctx)
}

/// Decodes an LSB-first Huffman block of unsigned `bits_per_element` symbols,
/// including single-symbol zero-length code tables.
pub(crate) fn decode_huffman_u16(
    block: &[u8],
    total_bits: usize,
    bits_per_element: u32,
    ctx: Option<&DecodeContext<'_>>,
) -> Result<Vec<u16>, BitError> {
    if bits_per_element == 0 || bits_per_element > 16 {
        return Err(BitError::invalid(
            0,
            format!("Huffman symbol width {bits_per_element} out of 1..=16"),
        ));
    }
    let mut br = LsbReader::new(block, total_bits);
    let leaf_count_width = bits_per_element
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(0, "leaf count width overflow"))?;
    let leaf_count_u32 = br.read(leaf_count_width)?;
    if leaf_count_u32 == 0 {
        return Ok(Vec::new());
    }
    let leaf_count = usize::try_from(leaf_count_u32)
        .map_err(|_| BitError::invalid(br.bit_pos, "Huffman leaf count overflows usize"))?;
    let max_code_len = br.read(8)?;
    if max_code_len == 0 || max_code_len > 32 {
        return Err(BitError::invalid(
            br.bit_pos,
            format!("Huffman max code length {max_code_len} out of 1..=32"),
        ));
    }

    let mut tree: Vec<i32> = vec![0, 0];
    let mut symbols = Vec::new();
    symbols
        .try_reserve_exact(leaf_count)
        .map_err(|_| BitError::invalid(br.bit_pos, "Huffman symbol table allocation failed"))?;
    let mut sole_leaf: Option<usize> = None;

    for leaf in 0..leaf_count {
        let leaf_i32 = i32::try_from(leaf)
            .map_err(|_| BitError::invalid(br.bit_pos, "Huffman leaf index overflows i32"))?;
        let sym = u16::try_from(br.read(bits_per_element)?)
            .map_err(|_| BitError::invalid(br.bit_pos, "Huffman symbol exceeds u16"))?;
        symbols.push(sym);

        let code_len = br.read(max_code_len)?;
        if code_len > 32 {
            return Err(BitError::invalid(
                br.bit_pos,
                format!("Huffman code length {code_len} exceeds 32"),
            ));
        }
        if code_len == 0 {
            if leaf_count != 1 {
                return Err(BitError::invalid(
                    br.bit_pos,
                    "zero-length Huffman code beside other leaves",
                ));
            }
            sole_leaf = Some(leaf);
            continue;
        }
        let code = br.read(code_len)?;
        let mut node: usize = 0;
        let mut b_idx = code_len;
        while b_idx > 0 {
            b_idx = b_idx
                .checked_sub(1)
                .ok_or_else(|| BitError::invalid(br.bit_pos, "bit index underflow"))?;
            let bit = usize::try_from((code >> b_idx) & 1)
                .map_err(|_| BitError::invalid(br.bit_pos, "bit conversion failed"))?;
            let slot = node
                .checked_mul(2)
                .and_then(|n| n.checked_add(bit))
                .ok_or_else(|| BitError::invalid(br.bit_pos, "Huffman tree index overflow"))?;
            let &cur = tree
                .get(slot)
                .ok_or_else(|| BitError::invalid(br.bit_pos, "Huffman tree slot out of bounds"))?;
            if b_idx == 0 {
                if cur != 0 {
                    return Err(BitError::invalid(br.bit_pos, "Huffman code collision"));
                }
                if let Some(cell) = tree.get_mut(slot) {
                    *cell = !leaf_i32;
                }
            } else {
                if cur < 0 {
                    return Err(BitError::invalid(br.bit_pos, "Huffman prefix collision"));
                }
                if cur == 0 {
                    let next_node = tree
                        .len()
                        .checked_div(2)
                        .ok_or_else(|| BitError::invalid(br.bit_pos, "Huffman node overflow"))?;
                    let next_i32 = i32::try_from(next_node).map_err(|_| {
                        BitError::invalid(br.bit_pos, "Huffman node index overflows i32")
                    })?;
                    if let Some(cell) = tree.get_mut(slot) {
                        *cell = next_i32;
                    }
                    tree.push(0);
                    tree.push(0);
                    node = next_node;
                } else {
                    node = usize::try_from(cur)
                        .map_err(|_| BitError::invalid(br.bit_pos, "Huffman node negative"))?;
                }
            }
        }
    }

    let element_count_u32 = br.read(32)?;
    let element_count = usize::try_from(element_count_u32)
        .map_err(|_| BitError::invalid(br.bit_pos, "Huffman element count overflows usize"))?;
    let max_allowed = if sole_leaf.is_some() {
        MAX_ZERO_BIT_ELEMENTS
    } else {
        total_bits
    };
    if element_count > max_allowed {
        return Err(BitError::invalid(
            br.bit_pos,
            format!("Huffman element count {element_count} exceeds {max_allowed}"),
        ));
    }
    charge(ctx, element_count, "PRC Huffman output array")?;
    if let Some(leaf) = sole_leaf {
        let &sym = symbols
            .get(leaf)
            .ok_or_else(|| BitError::invalid(br.bit_pos, "Huffman sole leaf missing"))?;
        if let Some(decode_ctx) = ctx {
            return decode_ctx
                .alloc_filled(element_count, sym, "PRC Huffman output array")
                .map_err(BitError::Limit);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(element_count)
            .map_err(|_| BitError::invalid(br.bit_pos, "Huffman output allocation failed"))?;
        out.extend((0..element_count).map(|_| sym));
        return Ok(out);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(element_count)
        .map_err(|_| BitError::invalid(br.bit_pos, "Huffman output allocation failed"))?;

    for _ in 0..element_count {
        let mut node: usize = 0;
        loop {
            let bit = usize::try_from(br.read(1)?)
                .map_err(|_| BitError::invalid(br.bit_pos, "bit conversion failed"))?;
            let slot = node
                .checked_mul(2)
                .and_then(|n| n.checked_add(bit))
                .ok_or_else(|| BitError::invalid(br.bit_pos, "Huffman decode slot overflow"))?;
            let &next = tree.get(slot).ok_or_else(|| {
                BitError::invalid(br.bit_pos, "Huffman decode slot out of bounds")
            })?;
            if next < 0 {
                let leaf = usize::try_from(!next)
                    .map_err(|_| BitError::invalid(br.bit_pos, "Huffman leaf negative"))?;
                let &sym = symbols
                    .get(leaf)
                    .ok_or_else(|| BitError::invalid(br.bit_pos, "Huffman symbol missing"))?;
                out.push(sym);
                break;
            }
            if next == 0 {
                return Err(BitError::invalid(br.bit_pos, "Huffman unknown code"));
            }
            node = usize::try_from(next)
                .map_err(|_| BitError::invalid(br.bit_pos, "Huffman node negative"))?;
        }
    }
    Ok(out)
}

/// Reads a compressed signed integer array (6-bit Huffman widths followed by
/// sign-magnitude variable-bit integers).
pub(crate) fn read_compressed_int_array(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
) -> Result<Vec<i32>, BitError> {
    let widths = read_signed_i8_array(reader, ctx, true, 6, true)?;
    let mut out = Vec::new();
    out.try_reserve_exact(widths.len())
        .map_err(|_| BitError::invalid(reader.bit_pos(), "compressed int allocation failed"))?;
    for w in widths {
        let width_u32 = u32::try_from(w)
            .ok()
            .filter(|&v| v > 0 && v <= 32)
            .ok_or_else(|| {
                BitError::invalid(
                    reader.bit_pos(),
                    format!("invalid compressed int width {w}"),
                )
            })?;
        out.push(reader.read_i32_varbits(width_u32)?);
    }
    Ok(out)
}

/// Reads a delta-encoded compressed index array (6-bit Huffman width steps
/// followed by delta-encoded sign-magnitude variable-bit integers).
pub(crate) fn read_compressed_index_array(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
    has_compressed_bit: bool,
    default_compressed: bool,
) -> Result<Vec<u32>, BitError> {
    let steps = read_signed_i8_array(reader, ctx, has_compressed_bit, 6, default_compressed)?;
    let mut out = Vec::new();
    out.try_reserve_exact(steps.len())
        .map_err(|_| BitError::invalid(reader.bit_pos(), "compressed index allocation failed"))?;
    let mut width: i32 = 0;
    let mut prev: i64 = 0;
    for step in steps {
        width = width
            .checked_add(i32::from(step))
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "index width overflow"))?;
        let width_u32 = u32::try_from(width)
            .ok()
            .filter(|&v| v > 0 && v <= 32)
            .ok_or_else(|| {
                BitError::invalid(
                    reader.bit_pos(),
                    format!("invalid compressed index width {width}"),
                )
            })?;
        let delta = i64::from(reader.read_i32_varbits(width_u32)?);
        let value = prev
            .checked_add(delta)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "compressed index overflow"))?;
        let value_u32 = u32::try_from(value).map_err(|_| {
            BitError::invalid(
                reader.bit_pos(),
                format!("negative or overflowing compressed index {value}"),
            )
        })?;
        out.push(value_u32);
        prev = value;
    }
    Ok(out)
}

/// Reads an uncompressed array of `count` boolean bits.
pub(crate) fn read_uncompressed_bool_array(
    reader: &mut BitReader<'_>,
    ctx: Option<&DecodeContext<'_>>,
    count: usize,
) -> Result<Vec<bool>, BitError> {
    if count > reader.bits_left() {
        return Err(BitError::truncated(
            reader.bit_pos(),
            format!(
                "bool array count {count} exceeds {} bits left",
                reader.bits_left()
            ),
        ));
    }
    charge(ctx, count, "PRC bool array")?;
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| BitError::invalid(reader.bit_pos(), "bool array allocation failed"))?;
    for _ in 0..count {
        out.push(reader.read_bool()?);
    }
    Ok(out)
}

fn charge(
    ctx: Option<&DecodeContext<'_>>,
    count: usize,
    label: &'static str,
) -> Result<(), BitError> {
    if let Some(c) = ctx {
        c.charge_entities(u64_from_index(count), label)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_unsigned_u16_above_i16_max() {
        // 16-bit symbol width: leaf_count=1, max_code_len=1, symbol=50000, code_len=0, count=3.
        let mut bits: Vec<u8> = Vec::new();
        let mut acc: u64 = 0;
        let mut nbits: u32 = 0;
        let mut push = |val: u64, width: u32| {
            acc |= val << nbits;
            nbits += width;
            while nbits >= 8 {
                bits.push(u8::try_from(acc & 0xFF).unwrap_or(0));
                acc >>= 8;
                nbits -= 8;
            }
        };
        push(1, 17);
        push(1, 8);
        push(50_000, 16);
        push(0, 1);
        push(3, 32);
        if nbits > 0 {
            bits.push(u8::try_from(acc & 0xFF).unwrap_or(0));
        }
        while !bits.len().is_multiple_of(4) {
            bits.push(0);
        }
        let decoded = decode_huffman_u16(&bits, bits.len() * 8, 16, None).expect("decode");
        assert_eq!(decoded, vec![50_000, 50_000, 50_000]);
    }
}
