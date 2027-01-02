// SPDX-License-Identifier: Apache-2.0
//! The packed form of the payload of a model cache.
//!
//! The packed bytes are the length of the copies (eight bytes, little-endian),
//! the copies, and the plain bytes. A copy is three numbers: the count of the
//! plain bytes before it, the count of the bytes that it repeats, and the
//! distance back to the first of them. Each number is in groups of seven
//! bits, the lowest group first, and the high bit of a byte is set when
//! another group follows. The plain bytes that no copy precedes end the data.

use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

fn number(bytes: &mut &[u8]) -> Option<usize> {
    let mut value = 0_usize;
    let mut shift = 0_u32;
    loop {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let group = usize::from(byte & 0x7f);
        let placed = group.checked_shl(shift)?;
        if placed.checked_shr(shift)? != group {
            return None;
        }
        value |= placed;
        if byte < 0x80 {
            return Some(value);
        }
        shift = shift.checked_add(7)?;
    }
}

fn unpacked(mut packed: View<'_>, length: usize) -> Option<Vec<u8>> {
    let copies_length = usize::try_from(packed.u64_le()?).ok()?;
    let mut copies = packed.take(copies_length)?;
    let mut plain = packed.take(packed.remaining())?;
    let mut data = Vec::new();
    data.try_reserve_exact(length).ok()?;
    while !copies.is_empty() {
        let before = number(&mut copies)?;
        let count = number(&mut copies)?;
        let back = number(&mut copies)?;
        let now = plain.get(..before)?;
        plain = plain.get(before..)?;
        let room = length.checked_sub(data.len())?;
        if count == 0 || now.len().checked_add(count)? > room || back == 0 {
            return None;
        }
        data.extend_from_slice(now);
        let from = data.len().checked_sub(back)?;
        // A copy can repeat the bytes that it writes.
        let mut left = count;
        while left > 0 {
            let step = left.min(data.len().checked_sub(from)?);
            data.extend_from_within(from..from.checked_add(step)?);
            left = left.checked_sub(step)?;
        }
    }
    if plain.len() != length.checked_sub(data.len())? {
        return None;
    }
    data.extend_from_slice(plain);
    Some(data)
}

/// The `length` bytes that `packed` is the packed form of.
pub(super) fn unpack<'a>(
    ctx: &DecodeContext<'a>,
    packed: View<'_>,
    length: usize,
) -> Result<View<'a>, CodecError> {
    let exact = u64::try_from(length).map_err(|_| super::malformed("the unpacked length"))?;
    let mut writer = ctx.begin_expand(ExpandSpec::Exact(exact))?;
    let data = unpacked(packed, length).ok_or_else(|| super::malformed("the packed payload"))?;
    writer.write(&data)?;
    writer.finalize()
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    fn unpacked(packed: &[u8], length: usize) -> Option<Vec<u8>> {
        super::unpacked(View::over_retained(packed), length)
    }

    fn packed(copies: &[u8], plain: &[u8]) -> Vec<u8> {
        let mut bytes = u64::try_from(copies.len()).unwrap().to_le_bytes().to_vec();
        bytes.extend_from_slice(copies);
        bytes.extend_from_slice(plain);
        bytes
    }

    #[test]
    fn a_copy_repeats_earlier_bytes_and_can_run_into_its_own() {
        // "abc", then nine bytes from three back, then "z".
        assert_eq!(
            unpacked(&packed(&[3, 9, 3], b"abcz"), 13).as_deref(),
            Some(&b"abcabcabcabcz"[..])
        );
        assert_eq!(
            unpacked(&packed(&[], b"plain"), 5).as_deref(),
            Some(&b"plain"[..])
        );
        // A number of two groups: 200 bytes of one value.
        assert_eq!(
            unpacked(&packed(&[1, 0xc7, 0x01, 1], &[9]), 200),
            Some(vec![9; 200])
        );
    }

    #[test]
    fn data_that_is_not_the_packed_form_of_the_length_is_refused() {
        let good = packed(&[3, 9, 3], b"abcz");
        for length in [0, 12, 14] {
            assert_eq!(unpacked(&good, length), None);
        }
        // A copy from before the data, an empty copy, and a cut number.
        assert_eq!(unpacked(&packed(&[3, 9, 4], b"abcz"), 13), None);
        assert_eq!(unpacked(&packed(&[3, 0, 3], b"abcz"), 4), None);
        assert_eq!(unpacked(&packed(&[3, 9, 0x83], b"abcz"), 13), None);
        assert_eq!(unpacked(&packed(&[3, 9, 0], b"abcz"), 13), None);
        assert_eq!(unpacked(&[1, 0, 0], 0), None);
        assert_eq!(unpacked(&u64::MAX.to_le_bytes(), 0), None);
    }
}
