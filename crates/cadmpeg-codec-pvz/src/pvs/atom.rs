// SPDX-License-Identifier: Apache-2.0
//! ULEB128 values (§2.2), string atoms (§2.3), and the string pool (§3.5).

use std::rc::Rc;

use cadmpeg_core::decode::{index_from_u64, DecodeContext, View};
use cadmpeg_core::CodecError;

const ULEB_GROUP_BITS: u32 = 7;
/// Bit 7 of a ULEB128 byte: another byte follows.
const ULEB_CONTINUE: u8 = 0x80;
const ULEB_VALUE_BITS: u32 = 64;
const MIN_POOL_ENTRY_LEN: usize = 1;

pub(super) fn uleb128(view: &mut View<'_>) -> Result<u64, CodecError> {
    let start = view.position();
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let byte = view.req_u8()?;
        let group = u64::from(byte & !ULEB_CONTINUE);
        let shifted = group
            .checked_shl(shift)
            .filter(|shifted| shift < ULEB_VALUE_BITS && shifted.checked_shr(shift) == Some(group));
        let Some(shifted) = shifted else {
            return Err(CodecError::malformed(format_args!(
                "ULEB128 value at offset {start} exceeds 64 bits"
            )));
        };
        value |= shifted;
        if byte & ULEB_CONTINUE == 0 {
            return Ok(value);
        }
        shift = shift.checked_add(ULEB_GROUP_BITS).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "ULEB128 value at offset {start} exceeds 64 bits"
            ))
        })?;
    }
}

pub(super) fn uleb_index(view: &mut View<'_>) -> Result<usize, CodecError> {
    let start = view.position();
    let value = uleb128(view)?;
    index_from_u64(value).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "ULEB128 value {value} at offset {start} exceeds the address width"
        ))
    })
}

fn utf8(view: &mut View<'_>, len: usize) -> Result<Rc<str>, CodecError> {
    let start = view.position();
    let bytes = view.req_take(len)?;
    std::str::from_utf8(bytes).map(Rc::from).map_err(|_| {
        CodecError::malformed(format_args!("string at offset {start} is not valid UTF-8"))
    })
}

#[derive(Debug, Default)]
pub(crate) struct StringPool {
    entries: Vec<Rc<str>>,
}

impl StringPool {
    pub(crate) fn read(ctx: &DecodeContext<'_>, mut payload: View<'_>) -> Result<Self, CodecError> {
        let declared = uleb128(&mut payload)?;
        let count = payload
            .counted(declared, MIN_POOL_ENTRY_LEN)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "string pool declares {declared} entries in {} bytes",
                    payload.remaining()
                ))
            })?;
        let mut entries = ctx.alloc_filled_bounded(count, Rc::from(""), "PVZ string pool")?;
        for entry in &mut entries {
            let len = uleb_index(&mut payload)?;
            *entry = utf8(&mut payload, len)?;
        }
        if !payload.is_empty() {
            return Err(CodecError::malformed(format_args!(
                "string pool leaves {} bytes after its last entry",
                payload.remaining()
            )));
        }
        Ok(Self { entries })
    }

    pub(crate) fn atom(&self, view: &mut View<'_>) -> Result<Rc<str>, CodecError> {
        let start = view.position();
        let code = uleb128(view)?;
        if code % 2 == 0 {
            let len = index_from_u64(code / 2).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "inline atom at offset {start} is longer than the address width"
                ))
            })?;
            return utf8(view, len);
        }
        index_from_u64(code / 2)
            .and_then(|index| self.entries.get(index))
            .cloned()
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "atom at offset {start} names string-pool entry {} of {}",
                    code / 2,
                    self.entries.len()
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;
    use cadmpeg_test_support::bytes::uleb;

    use super::uleb128;

    #[test]
    fn uleb128_reads_seven_bits_per_byte_low_group_first() {
        for (bytes, value) in [
            (&[0x00][..], 0),
            (&[0x7f], 127),
            (&[0x80, 0x01], 128),
            (&[0xe5, 0x8e, 0x26], 624_485),
            (
                &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01],
                u64::MAX,
            ),
        ] {
            assert_eq!(uleb128(&mut View::over_retained(bytes)).unwrap(), value);
            assert_eq!(uleb(value), bytes);
        }
    }

    #[test]
    fn overlong_or_truncated_uleb128_is_refused() {
        for bytes in [
            &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02][..],
            &[0x80; 11],
            &[0x80],
        ] {
            assert!(
                uleb128(&mut View::over_retained(bytes)).is_err(),
                "{bytes:02x?}"
            );
        }
    }
}
