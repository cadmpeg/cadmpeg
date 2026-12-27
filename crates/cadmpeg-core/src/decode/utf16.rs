// SPDX-License-Identifier: Apache-2.0
//! UTF-16LE text decoding.

use crate::CodecError;

use super::{DecodeContext, View};

/// The UTF-16LE code units of `bytes`. An odd last byte belongs to no unit.
pub fn utf16le_units(bytes: &[u8]) -> impl Iterator<Item = u16> + '_ {
    let mut view = View::over_retained(bytes);
    std::iter::from_fn(move || view.u16_le())
}

fn strict(units: impl Iterator<Item = u16>) -> Option<String> {
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

fn lossy(units: impl Iterator<Item = u16>) -> String {
    char::decode_utf16(units)
        .map(|character| character.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// The UTF-16LE text of `bytes`. `None` for an odd byte count or an unpaired
/// surrogate.
pub fn utf16le(bytes: &[u8]) -> Option<String> {
    bytes
        .len()
        .is_multiple_of(2)
        .then(|| strict(utf16le_units(bytes)))
        .flatten()
}

/// The UTF-16LE text of `bytes`, with U+FFFD for each unpaired surrogate.
pub fn utf16le_lossy(bytes: &[u8]) -> String {
    lossy(utf16le_units(bytes))
}

impl DecodeContext<'_> {
    /// Decodes `units` UTF-16LE code units, rejecting unpaired surrogates.
    pub fn utf16le_text(
        &self,
        bytes: &[u8],
        units: usize,
        trim_nul: bool,
        _operation: &'static str,
    ) -> Result<String, CodecError> {
        strict(counted_units(bytes, units, trim_nul)?)
            .ok_or_else(|| CodecError::malformed("invalid UTF-16LE surrogate sequence"))
    }

    /// Decodes `units` UTF-16LE code units, replacing unpaired surrogates with
    /// U+FFFD.
    pub fn utf16le_lossy_text(
        &self,
        bytes: &[u8],
        units: usize,
        trim_nul: bool,
        _operation: &'static str,
    ) -> Result<String, CodecError> {
        counted_units(bytes, units, trim_nul).map(lossy)
    }
}

fn counted_units(
    bytes: &[u8],
    units: usize,
    trim_nul: bool,
) -> Result<impl Iterator<Item = u16> + '_, CodecError> {
    let byte_len = units
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("UTF-16LE byte length overflow"))?;
    let bytes = bytes
        .get(..byte_len)
        .ok_or_else(|| CodecError::malformed("truncated UTF-16LE text"))?;
    Ok(utf16le_units(bytes).take_while(move |unit| !trim_nul || *unit != 0))
}

#[cfg(test)]
mod tests {
    use crate::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use crate::CodecError;

    #[test]
    fn an_odd_byte_and_an_unpaired_surrogate_are_refused_or_replaced() {
        let text = [0x41, 0, 0x3d, 0xd8, 0, 0xde];
        assert_eq!(super::utf16le(&text).as_deref(), Some("A\u{1f600}"));
        assert_eq!(super::utf16le_lossy(&text), "A\u{1f600}");
        assert_eq!(super::utf16le(&text[..5]), None);
        assert_eq!(super::utf16le(&text[..4]), None);
        assert_eq!(super::utf16le_lossy(&text[..5]), "A\u{fffd}");
    }

    #[test]
    fn utf16le_lossy_text_trims_first_nul() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
            .expect("empty root");
        assert_eq!(
            ctx.utf16le_lossy_text(&[0, 0xd8, 0, 0, 0, 0xdc], 3, true, "replacement test")
                .expect("terminated replacement text"),
            "�"
        );
    }

    #[test]
    fn utf16le_text_rejects_odd_byte_window() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &DecodePolicy::default())
            .expect("empty root context");
        assert!(matches!(
            ctx.utf16le_text(&[0x41], 1, false, "UTF-16 test"),
            Err(CodecError::Malformed(_))
        ));
        assert!(matches!(
            ctx.utf16le_text(&[], usize::MAX, false, "UTF-16 test"),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn utf16le_text_rejects_invalid_surrogates() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &DecodePolicy::default())
            .expect("empty root context");
        for bytes in [&[0, 0xd8][..], &[0, 0xdc][..], &[0, 0xd8, 0x41, 0][..]] {
            assert!(matches!(
                ctx.utf16le_text(bytes, bytes.len() / 2, false, "UTF-16 test"),
                Err(CodecError::Malformed(_))
            ));
        }
    }

    #[test]
    fn old_and_new_utf16_agree() {
        use super::{utf16le, utf16le_lossy};
        use crate::decode::View;
        let units = |bytes: &[u8]| -> Vec<u16> {
            (0..bytes.len() / 2)
                .filter_map(|index| View::u16_le_at(bytes, index * 2))
                .collect()
        };
        let old_printable = |bytes: &[u8]| -> Option<String> {
            let units: Vec<u16> = units(bytes)
                .into_iter()
                .take_while(|unit| *unit != 0)
                .collect();
            let mut out = String::new();
            for ch in char::decode_utf16(units) {
                let ch = ch.ok()?;
                if ch < ' ' {
                    return None;
                }
                out.push(ch);
            }
            let trimmed = out.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let new_printable = |bytes: &[u8]| -> Option<String> {
            let end = super::utf16le_units(bytes)
                .take_while(|unit| *unit != 0)
                .count()
                * 2;
            let text = utf16le(bytes.get(..end)?)?;
            if text.chars().any(|character| character < ' ') {
                return None;
            }
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let old_terminated = |bytes: &[u8], length: usize| -> Option<String> {
            let units: Vec<u16> = (0..length / 2)
                .map(|index| View::u16_le_at(bytes, 2 * index))
                .collect::<Option<_>>()?;
            let (&last, text) = units.split_last()?;
            (last == 0).then_some(())?;
            String::from_utf16(text).ok()
        };
        let new_terminated = |bytes: &[u8], length: usize| -> Option<String> {
            utf16le(bytes.get(..length & !1)?.strip_suffix(&[0, 0])?)
        };
        let table = [
            0_u16, 0, 9, 0x20, 0x20, 0x41, 0x7f, 0xe9, 0x4e2d, 0xd83d, 0xde00, 0xffff,
        ];
        let mut state = 7_u64;
        let mut next = |below: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 40).unwrap() % below
        };
        let mut texts = 0;
        for _ in 0..200_000 {
            let mut bytes: Vec<u8> = (0..next(7))
                .flat_map(|_| table[next(table.len())].to_le_bytes())
                .collect();
            if next(6) == 0 {
                bytes.push(0);
            }
            let even = bytes.len() % 2 == 0;
            let strict = String::from_utf16(&units(&bytes)).ok();
            texts += usize::from(strict.is_some());
            assert_eq!(utf16le(&bytes), strict.filter(|_| even));
            assert_eq!(
                utf16le_lossy(&bytes),
                String::from_utf16_lossy(&units(&bytes))
            );
            assert_eq!(new_printable(&bytes), old_printable(&bytes));
            let length = next(16);
            assert_eq!(
                new_terminated(&bytes, length),
                old_terminated(&bytes, length)
            );
        }
        assert!(texts > 1_000);
    }
}
