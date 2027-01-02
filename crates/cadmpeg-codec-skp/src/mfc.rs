// SPDX-License-Identifier: Apache-2.0
//! MFC `CString` text: a UTF-16LE marker, a prefixed length, and UTF-16LE
//! code units.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{utf16le, View};
use cadmpeg_core::mfc_string;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MfcStringOutcome {
    Ok(String),
    Truncated,
    Malformed,
}

pub(crate) fn read_mfc_utf16_string(view: &mut View<'_>, max_chars: usize) -> MfcStringOutcome {
    let Some(marker) = view.array::<3>() else {
        return MfcStringOutcome::Truncated;
    };
    if marker != mfc_string::MARKER {
        return MfcStringOutcome::Malformed;
    }
    let Ok(count) = mfc_string::unit_count(view) else {
        return MfcStringOutcome::Truncated;
    };
    let Ok(char_count) = usize::try_from(count) else {
        return MfcStringOutcome::Malformed;
    };
    if char_count > max_chars {
        return MfcStringOutcome::Malformed;
    }
    let Some(byte_len) = char_count.checked_mul(2) else {
        return MfcStringOutcome::Malformed;
    };
    let Some(text) = view.take(byte_len) else {
        return MfcStringOutcome::Truncated;
    };
    utf16le(text).map_or(MfcStringOutcome::Malformed, MfcStringOutcome::Ok)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{read_mfc_utf16_string, MfcStringOutcome};
    use crate::test_support::push_mfc_utf16;

    #[test]
    fn reads_short_and_extended_mfc_utf16_strings() {
        let mut bytes = Vec::new();
        push_mfc_utf16(&mut bytes, "SketchUp");
        let mut view = View::over_retained(&bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut view, 64),
            MfcStringOutcome::Ok("SketchUp".to_owned())
        );

        let long = "a".repeat(300);
        let mut long_bytes = Vec::new();
        push_mfc_utf16(&mut long_bytes, &long);
        let mut long_view = View::over_retained(&long_bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut long_view, 512),
            MfcStringOutcome::Ok(long)
        );
    }

    #[test]
    fn rejects_invalid_and_oversized_mfc_strings() {
        let bytes = [0xFF, 0xFE, 0xFF, 0x05, b'A', 0x00];
        let mut truncated = View::over_retained(&bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut truncated, 16),
            MfcStringOutcome::Truncated
        );

        let bad_marker = [0x00, 0x01, 0x02, 0x01, b'A', 0x00];
        let mut malformed = View::over_retained(&bad_marker);
        assert_eq!(
            read_mfc_utf16_string(&mut malformed, 16),
            MfcStringOutcome::Malformed
        );

        let mut capped_bytes = Vec::new();
        push_mfc_utf16(&mut capped_bytes, "12345");
        let mut capped = View::over_retained(&capped_bytes);
        assert_eq!(
            read_mfc_utf16_string(&mut capped, 4),
            MfcStringOutcome::Malformed
        );
    }
}
