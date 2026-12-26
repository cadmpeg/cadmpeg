// SPDX-License-Identifier: Apache-2.0
//! Classic MFC binary `SketchUp` header, `CVersionMap`, and `CDib` preview reader.

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};
use cadmpeg_ir::codec::Confidence;

use crate::mfc::{read_mfc_utf16_string, MfcStringOutcome};
use crate::thumbnail::{MAX_THUMBNAIL_BYTES, PNG_SIGNATURE};

pub(crate) const VERSION_MAP_MARKER: [u8; 17] = [
    0xFF, 0xFF, 0x00, 0x00, 0x0B, 0x00, b'C', b'V', b'e', b'r', b's', b'i', b'o', b'n', b'M', b'a',
    b'p',
];

pub(crate) const VERSION_MAP_TERMINATOR: &str = "End-Of-Version-Map";

pub(crate) const CDIB_MARKER: [u8; 10] =
    [0xFF, 0xFF, 0x03, 0x00, 0x04, 0x00, b'C', b'D', b'i', b'b'];

const CDIB_FORMAT_PNG: u32 = 4;

// resource-cap: MAX_PATH_STRING_CHARS = 2
const MAX_PATH_STRING_CHARS: usize = 4096;

// resource-cap: MAX_CLASS_NAME_CHARS = 2
const MAX_CLASS_NAME_CHARS: usize = 256;

// resource-cap: MAX_VERSION_MAP_ENTRIES = 4
pub(crate) const MAX_VERSION_MAP_ENTRIES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassicHeader {
    pub(crate) model_guid: [u8; 16],
    pub(crate) saved_path: String,
    pub(crate) saved_timestamp: u32,
    pub(crate) version_map_offset: usize,
    pub(crate) version_map_entries_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VersionMapSummary {
    pub(crate) entry_count: usize,
    pub(crate) byte_len: usize,
    pub(crate) terminated: bool,
    pub(crate) capped: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ClassicThumbnail<'a> {
    Absent,
    Png(View<'a>),
    Unreadable(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ClassicStructure<'a> {
    pub(crate) version_map: VersionMapSummary,
    pub(crate) thumbnail: ClassicThumbnail<'a>,
    pub(crate) model_offset: usize,
}

pub(crate) fn detect_prefix(after_preamble: View<'_>) -> Confidence {
    let mut cursor = after_preamble;
    if cursor.array::<16>().is_none() {
        return Confidence::Medium;
    }
    match read_mfc_utf16_string(&mut cursor, MAX_PATH_STRING_CHARS) {
        MfcStringOutcome::Ok(_) => {}
        MfcStringOutcome::Truncated => return Confidence::Medium,
        MfcStringOutcome::Malformed => return Confidence::No,
    }
    if cursor.u32_le().is_none() {
        return Confidence::Medium;
    }
    let remaining = cursor.unread();
    if remaining.len() < VERSION_MAP_MARKER.len() {
        if VERSION_MAP_MARKER.starts_with(remaining) {
            return Confidence::Medium;
        }
        return Confidence::No;
    }
    if remaining.starts_with(&VERSION_MAP_MARKER) {
        Confidence::High
    } else {
        Confidence::No
    }
}

pub(crate) fn parse_header(after_preamble: View<'_>) -> Option<ClassicHeader> {
    let mut cursor = after_preamble;
    let model_guid = cursor.array::<16>()?;
    let saved_path = match read_mfc_utf16_string(&mut cursor, MAX_PATH_STRING_CHARS) {
        MfcStringOutcome::Ok(path) => path,
        MfcStringOutcome::Truncated | MfcStringOutcome::Malformed => return None,
    };
    let saved_timestamp = cursor.u32_le()?;
    let version_map_offset = cursor.position();
    let marker = cursor.array::<17>()?;
    if marker != VERSION_MAP_MARKER {
        return None;
    }
    let version_map_entries_offset = cursor.position();
    Some(ClassicHeader {
        model_guid,
        saved_path,
        saved_timestamp,
        version_map_offset,
        version_map_entries_offset,
    })
}

pub(crate) fn scan_structure<'a>(root: View<'a>, header: &ClassicHeader) -> ClassicStructure<'a> {
    let Some(mut cursor) = root.child(header.version_map_entries_offset, root.end()) else {
        return ClassicStructure {
            version_map: VersionMapSummary {
                entry_count: 0,
                byte_len: 0,
                terminated: false,
                capped: false,
            },
            thumbnail: ClassicThumbnail::Absent,
            model_offset: header.version_map_entries_offset,
        };
    };

    let budget = WorkBudget::new(MAX_VERSION_MAP_ENTRIES);
    let mut entry_count = 0usize;
    let mut terminated = false;
    let mut capped = false;

    loop {
        if !budget.charge() {
            capped = true;
            break;
        }
        let class_name = match read_mfc_utf16_string(&mut cursor, MAX_CLASS_NAME_CHARS) {
            MfcStringOutcome::Ok(name) => name,
            MfcStringOutcome::Truncated | MfcStringOutcome::Malformed => break,
        };
        if cursor.u32_le().is_none() {
            break;
        }
        if class_name == VERSION_MAP_TERMINATOR {
            terminated = true;
            break;
        }
        let Some(next) = entry_count.checked_add(1) else {
            capped = true;
            break;
        };
        entry_count = next;
    }

    let after_cvm = cursor.position();
    let byte_len = after_cvm.abs_diff(header.version_map_offset);
    let version_map = VersionMapSummary {
        entry_count,
        byte_len,
        terminated,
        capped,
    };

    if !terminated {
        return ClassicStructure {
            version_map,
            thumbnail: ClassicThumbnail::Absent,
            model_offset: after_cvm,
        };
    }

    let (thumbnail, model_offset) = probe_cdib_thumbnail(root, after_cvm);
    ClassicStructure {
        version_map,
        thumbnail,
        model_offset,
    }
}

fn probe_cdib_thumbnail(root: View<'_>, after_cvm: usize) -> (ClassicThumbnail<'_>, usize) {
    let Some(mut cursor) = root.child(after_cvm, root.end()) else {
        return (ClassicThumbnail::Absent, after_cvm);
    };
    if cursor.u32_le().is_none() || cursor.u32_le().is_none() {
        return (ClassicThumbnail::Absent, after_cvm);
    }
    let Some(thumbnail_flag) = cursor.u32_le() else {
        return (ClassicThumbnail::Absent, after_cvm);
    };
    if thumbnail_flag == 0 {
        return (ClassicThumbnail::Absent, cursor.position());
    }

    let mut candidate = cursor;
    let found_marker = (candidate.unread().starts_with(&CDIB_MARKER)
        || (candidate.u64_le().is_some() && candidate.unread().starts_with(&CDIB_MARKER)))
        && candidate.skip(CDIB_MARKER.len()).is_some();
    if !found_marker {
        return (ClassicThumbnail::Absent, cursor.position());
    }

    let Some(image_format) = candidate.u32_le() else {
        return (
            ClassicThumbnail::Unreadable("classic CDib header truncated before image format"),
            cursor.position(),
        );
    };
    let Some(image_len_u32) = candidate.u32_le() else {
        return (
            ClassicThumbnail::Unreadable("classic CDib header truncated before image byte length"),
            cursor.position(),
        );
    };
    if image_format != CDIB_FORMAT_PNG {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview uses a non-PNG image format"),
            cursor.position(),
        );
    }
    if u64::from(image_len_u32) > MAX_THUMBNAIL_BYTES {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview exceeds maximum thumbnail size"),
            cursor.position(),
        );
    }
    let image_len = index_from_u32(image_len_u32);
    let start = candidate.position();
    let Some(end) = start.checked_add(image_len) else {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview length overflows stream position"),
            cursor.position(),
        );
    };
    let Some(png_view) = root.child(start, end) else {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview extends past end of file"),
            cursor.position(),
        );
    };
    if !png_view.window().starts_with(&PNG_SIGNATURE) {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview payload lacks PNG signature"),
            end,
        );
    }
    (ClassicThumbnail::Png(png_view), end)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{parse_header, scan_structure, ClassicThumbnail};
    use crate::container::{parse_preamble, PreambleOutcome};
    use crate::test_support::{build_classic_skp, minimal_png, ClassicFixture};

    #[test]
    fn parses_classic_header_version_map_and_v20_thumbnail() {
        let png = minimal_png();
        let bytes = build_classic_skp(&ClassicFixture {
            version: "20.2.160",
            saved_path: "model.skp",
            timestamp: 1_600_000_000,
            class_entries: &[("CArcCurve", 3), ("CFace", 4)],
            include_terminator: true,
            include_v18_prefix: true,
            thumbnail_format: Some(4),
            thumbnail_bytes: Some(&png),
            trailing_bytes: &[1, 2, 3, 4],
        });
        let root = View::over_retained(&bytes);
        let PreambleOutcome::Ok(preamble) = parse_preamble(root) else {
            panic!("preamble should parse");
        };
        let after = root.child(preamble.body_offset, root.end()).unwrap();
        let header = parse_header(after).expect("classic header parses");
        assert_eq!(header.saved_path, "model.skp");
        assert_eq!(header.saved_timestamp, 1_600_000_000);

        let scanned = scan_structure(root, &header);
        assert_eq!(scanned.version_map.entry_count, 2);
        assert!(scanned.version_map.terminated);
        assert!(!scanned.version_map.capped);
        let ClassicThumbnail::Png(extracted) = scanned.thumbnail else {
            panic!("expected PNG thumbnail");
        };
        assert_eq!(extracted.window(), png.as_slice());
        assert_eq!(bytes.len() - scanned.model_offset, 4);
    }
}
