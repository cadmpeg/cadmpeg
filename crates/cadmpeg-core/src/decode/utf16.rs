// SPDX-License-Identifier: Apache-2.0
//! UTF-16LE text decoding.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::CodecError;

use super::View;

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

/// The UTF-16LE text of `bytes`, and whether decoding replaced an odd trailing
/// byte or an unpaired surrogate with U+FFFD.
#[must_use]
pub fn utf16le_checked(bytes: &[u8]) -> (String, bool) {
    match utf16le(bytes) {
        Some(text) => (text, false),
        None => (utf16le_lossy(bytes), true),
    }
}

impl super::DecodeContext<'_> {
    /// Whether a text that [`Self::utf16le_kept`] or
    /// [`Self::utf16le_kept_text`] returned holds a replacement.
    #[must_use]
    pub fn replaced_text(&self) -> bool {
        self.replaced_text.get()
    }

    /// [`utf16le_checked`], with a replacement recorded in the session.
    pub fn utf16le_kept(&self, bytes: &[u8]) -> String {
        let (text, replaced) = utf16le_checked(bytes);
        self.replaced_text.set(self.replaced_text.get() || replaced);
        text
    }

    /// [`utf16le_lossy_text`], with a replacement recorded in the session.
    pub fn utf16le_kept_text(
        &self,
        bytes: &[u8],
        units: usize,
        trim_nul: bool,
    ) -> Result<String, CodecError> {
        let units: Vec<u16> = counted_units(bytes, units, trim_nul)?.collect();
        Ok(strict(units.iter().copied()).unwrap_or_else(|| {
            self.replaced_text.set(true);
            lossy(units.into_iter())
        }))
    }
}

/// Decodes `units` UTF-16LE code units, rejecting unpaired surrogates.
pub fn utf16le_text(bytes: &[u8], units: usize, trim_nul: bool) -> Result<String, CodecError> {
    strict(counted_units(bytes, units, trim_nul)?)
        .ok_or_else(|| CodecError::malformed("invalid UTF-16LE surrogate sequence"))
}

/// Reads a `u32` code-unit count followed by that many UTF-16LE code units,
/// rejecting unpaired surrogates and keeping any trailing NUL unit.
pub fn utf16le_counted(view: &mut View<'_>) -> Result<String, CodecError> {
    let count = view
        .u32_le()
        .ok_or_else(|| CodecError::malformed("truncated UTF-16LE unit count"))?;
    let (units, bytes) = view
        .take_counted(u64::from(count), 2)
        .ok_or_else(|| CodecError::malformed("UTF-16LE unit count exceeds its payload"))?;
    utf16le_text(bytes, units, false)
}

/// Decodes `units` UTF-16LE code units, replacing unpaired surrogates with
/// U+FFFD.
pub fn utf16le_lossy_text(
    bytes: &[u8],
    units: usize,
    trim_nul: bool,
) -> Result<String, CodecError> {
    counted_units(bytes, units, trim_nul).map(lossy)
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
    #[test]
    fn an_unpaired_surrogate_is_kept_and_recorded() {
        let arena = crate::decode::DecodeArena::new();
        let ctx = crate::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &crate::decode::DecodePolicy::default(),
        )
        .expect("empty input")
        .0;

        assert_eq!(ctx.utf16le_kept(&[b'a', 0]), "a");
        assert!(!ctx.replaced_text());
        assert_eq!(
            ctx.utf16le_kept_text(&[0x00, 0xd8], 1, false)
                .expect("counted units"),
            "\u{fffd}"
        );
        assert!(ctx.replaced_text());
    }

    use super::{utf16le_lossy_text, utf16le_text};
    use crate::CodecError;

    #[test]
    fn an_odd_byte_and_an_unpaired_surrogate_are_refused_or_replaced() {
        let text = [0x41, 0, 0x3d, 0xd8, 0, 0xde];
        assert_eq!(super::utf16le(&text).as_deref(), Some("A\u{1f600}"));
        assert_eq!(super::utf16le_lossy(&text), "A\u{1f600}");
        assert_eq!(super::utf16le(&text[..5]), None);
        assert_eq!(super::utf16le(&text[..4]), None);
        assert_eq!(super::utf16le_lossy(&text[..5]), "A\u{fffd}");
        assert_eq!(
            super::utf16le_checked(&text),
            ("A\u{1f600}".to_owned(), false)
        );
        assert_eq!(
            super::utf16le_checked(&text[..5]),
            ("A\u{fffd}".to_owned(), true)
        );
        assert_eq!(
            super::utf16le_checked(&text[..4]),
            ("A\u{fffd}".to_owned(), true)
        );
    }

    #[test]
    fn utf16le_lossy_text_trims_first_nul() {
        assert_eq!(
            utf16le_lossy_text(&[0, 0xd8, 0, 0, 0, 0xdc], 3, true)
                .expect("terminated replacement text"),
            "�"
        );
    }

    #[test]
    fn utf16le_text_rejects_odd_byte_window() {
        assert!(matches!(
            utf16le_text(&[0x41], 1, false),
            Err(CodecError::Malformed(_))
        ));
        assert!(matches!(
            utf16le_text(&[], usize::MAX, false),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn utf16le_text_rejects_invalid_surrogates() {
        for bytes in [&[0, 0xd8][..], &[0, 0xdc][..], &[0, 0xd8, 0x41, 0][..]] {
            assert!(matches!(
                utf16le_text(bytes, bytes.len() / 2, false),
                Err(CodecError::Malformed(_))
            ));
        }
    }
}
