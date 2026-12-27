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
}
