// SPDX-License-Identifier: Apache-2.0
//! MFC `CString` text: a UTF-16LE marker, a prefixed length, and UTF-16LE
//! code units.

use cadmpeg_core::decode::{index_from_u32, View};

pub(crate) const MFC_UTF16_MARKER: [u8; 3] = [0xFF, 0xFE, 0xFF];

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
    if marker != MFC_UTF16_MARKER {
        return MfcStringOutcome::Malformed;
    }
    let Some(len_u8) = view.u8() else {
        return MfcStringOutcome::Truncated;
    };
    let char_count = if len_u8 < 0xFF {
        usize::from(len_u8)
    } else {
        let Some(len_u16) = view.u16_le() else {
            return MfcStringOutcome::Truncated;
        };
        if len_u16 < 0xFFFF {
            usize::from(len_u16)
        } else {
            let Some(len_u32) = view.u32_le() else {
                return MfcStringOutcome::Truncated;
            };
            index_from_u32(len_u32)
        }
    };
    if char_count > max_chars {
        return MfcStringOutcome::Malformed;
    }
    let Some(byte_len) = char_count.checked_mul(2) else {
        return MfcStringOutcome::Malformed;
    };
    if view.remaining() < byte_len {
        return MfcStringOutcome::Truncated;
    }
    let mut units = Vec::with_capacity(char_count);
    for _ in 0..char_count {
        let Some(unit) = view.u16_le() else {
            return MfcStringOutcome::Truncated;
        };
        units.push(unit);
    }
    match String::from_utf16(&units) {
        Ok(text) => MfcStringOutcome::Ok(text),
        Err(_) => MfcStringOutcome::Malformed,
    }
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
