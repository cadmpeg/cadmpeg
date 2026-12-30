// SPDX-License-Identifier: Apache-2.0
//! Content detection for standalone Siemens JT (`.jt`, ISO 14306) files.
//!
//! Because ASCII `Version ` alone is weak, detection validates the full
//! 105-byte (JT < 10) or 109-byte (JT >= 10) file header: 80-byte printable
//! ASCII version banner starting with `Version <u16>.<u16>`, byte-order flag
//! in `{0, 1}`, zero reserved word, `toc_offset >= header_byte_len`, and
//! (whenever the prefix reaches `toc_offset`) a nonzero table-of-contents count
//! with a plausible first entry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::codec::Confidence;
use cadmpeg_jt::container::parse_file_header;

pub(crate) fn confidence(prefix: &[u8]) -> Confidence {
    let Some(header) = parse_file_header(prefix) else {
        return Confidence::No;
    };
    let header_len_u64 = cadmpeg_core::decode::u64_from_index(header.header_byte_len);
    if header.toc_offset < header_len_u64 {
        return Confidence::No;
    }
    if let Ok(toc_start) = usize::try_from(header.toc_offset) {
        if let Some(toc_count) = header.byte_order.u32_at(prefix, toc_start) {
            if toc_count == 0 {
                return Confidence::No;
            }
            let entry_len = if header.version.major() < 10 {
                28usize
            } else {
                32usize
            };
            if let Some((entry_start, first_entry_end)) = toc_start
                .checked_add(4)
                .and_then(|start| start.checked_add(entry_len).map(|end| (start, end)))
            {
                if first_entry_end <= prefix.len() {
                    let seg_off_pos = entry_start.checked_add(16);
                    let seg_offset = if header.version.major() < 10 {
                        seg_off_pos
                            .and_then(|off| header.byte_order.u32_at(prefix, off))
                            .map(u64::from)
                    } else {
                        seg_off_pos.and_then(|off| header.byte_order.u64_at(prefix, off))
                    };
                    let seg_len_pos = if header.version.major() < 10 {
                        entry_start.checked_add(20)
                    } else {
                        entry_start.checked_add(24)
                    };
                    let seg_len = seg_len_pos.and_then(|off| header.byte_order.u32_at(prefix, off));
                    let Some((seg_offset, seg_len)) = seg_offset.zip(seg_len) else {
                        return Confidence::No;
                    };
                    if seg_offset < header_len_u64 || seg_len < 24 {
                        return Confidence::No;
                    }
                    return Confidence::High;
                }
            }
            return Confidence::High;
        }
    }
    if header.lsg_segment_id == [0u8; 16] {
        Confidence::Medium
    } else {
        Confidence::High
    }
}

#[cfg(test)]
mod tests {
    use super::confidence;
    use cadmpeg_ir::codec::Confidence;
    use cadmpeg_jt::container::ByteOrder;

    use crate::test_support::{minimal_jt10_document, minimal_jt9_document};

    #[test]
    fn valid_jt9_and_jt10_headers_detect_with_high_confidence() {
        let jt9 = minimal_jt9_document(&[], ByteOrder::Little);
        assert_eq!(confidence(&jt9), Confidence::High);

        let jt9_be = minimal_jt9_document(&[], ByteOrder::Big);
        assert_eq!(confidence(&jt9_be), Confidence::High);

        let jt10 = minimal_jt10_document(&[], ByteOrder::Little);
        assert_eq!(confidence(&jt10), Confidence::High);
    }

    #[test]
    fn non_jt_and_weak_version_banners_are_rejected() {
        assert_eq!(confidence(b""), Confidence::No);
        assert_eq!(confidence(b"Version 9.5 JT"), Confidence::No);
        assert_eq!(confidence(b"ISO-10303-21;\nHEADER;"), Confidence::No);

        // Synthetic text banner with wrong byte_order (newline) must not match.
        let mut fake = format!("{:<80}", "Version 10.0 JT").into_bytes();
        fake.extend_from_slice(b"\nSYNTHETIC HEADER-ONLY FIXTURE: NOT A VALID JT FILE");
        assert_eq!(confidence(&fake), Confidence::No);

        // Nonzero reserved field rejects.
        let mut bad_reserved = minimal_jt9_document(&[], ByteOrder::Little);
        bad_reserved[81] = 1;
        assert_eq!(confidence(&bad_reserved), Confidence::No);

        // TOC offset pointing inside header rejects.
        let mut bad_toc = minimal_jt9_document(&[], ByteOrder::Little);
        bad_toc[85..89].copy_from_slice(&50u32.to_le_bytes());
        assert_eq!(confidence(&bad_toc), Confidence::No);

        // Zero TOC count rejects when TOC is inside the prefix.
        let mut empty_toc = minimal_jt9_document(&[], ByteOrder::Little);
        let toc_off =
            usize::try_from(u32::from_le_bytes(empty_toc[85..89].try_into().unwrap())).unwrap();
        empty_toc[toc_off..toc_off + 4].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(confidence(&empty_toc), Confidence::No);
    }
}
