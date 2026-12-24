// SPDX-License-Identifier: Apache-2.0
//! Root `Attachments` stream (`docs/formats/solidedge.md` §9.3): external
//! document monikers and site identifiers, walked deterministically across
//! per-occurrence records.

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::transform::Transform;

use crate::layout::{attachments_header, file_moniker};

/// Root stream path in an assembly document.
pub(super) const STREAM: &str = "Attachments";

const VERSION_FIVE: u32 = 5;
const VERSION_SEVEN: u32 = 7;
const EMPTY_VERSION_FIVE_LEN: usize = 72;
const EMPTY_VERSION_SEVEN_LEN: usize = 76;
const MONIKER_SEPARATOR: u32 = 1;
const SITE_TAG: u32 = 8;
const REFERENCES_TAG: u32 = 2;
const REFERENCES_TEXT: &str = "References";
const MATRIX_LEN: usize = 16 * 8;
const BOUNDS_LEN: usize = 6 * 8;
const OCC_TAIL_WORDS: u32 = 4;
const OCC_TAIL_V5_LEN: usize = 36;
const OCC_TAIL_V7_LEN: usize = 40;
const NAMED_OCC_TAIL_TAG: u32 = 0x8000_001E;
const NAMED_OCC_TAIL_LEN: usize = 32;
const MIN_SITE_LEN: usize = 16 + MATRIX_LEN + BOUNDS_LEN + 16 + OCC_TAIL_V5_LEN;
const EPS_HOMO: f64 = 1e-9;

/// Parsed site paths from an assembly `Attachments` stream.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Attachments {
    paths: BTreeMap<u32, NonBlankString>,
}

impl Attachments {
    /// The absolute path stored for `site`, if present.
    pub(super) fn path(&self, site: u32) -> Option<&NonBlankString> {
        self.paths.get(&site)
    }
}

/// Validate a 4×4 row-major homogeneous rigid placement (`p * R + t`,
/// translation in metres in row 3) at `at` and return the offset after it.
fn valid_homogeneous_placement(bytes: &[u8], at: usize) -> Option<usize> {
    let m = View::finite_f64s_le_at::<16>(bytes, at)?;
    if m[3].abs() > EPS_HOMO
        || m[7].abs() > EPS_HOMO
        || m[11].abs() > EPS_HOMO
        || (m[15] - 1.0).abs() > EPS_HOMO
    {
        return None;
    }
    // CADIR rows are the columns of the stored rotation (§9.2).
    let rows = std::array::from_fn(|j| [m[j], m[4 + j], m[8 + j], m[12 + j]]);
    super::rigid(Transform::affine(rows)?)?;
    at.checked_add(MATRIX_LEN)
}

/// Validate an axis-aligned bounding box (`min`, then `max`) in metres at `at`
/// and return the offset after it.
fn valid_bounds(bytes: &[u8], at: usize) -> Option<usize> {
    let b = View::finite_f64s_le_at::<6>(bytes, at)?;
    if !(0..3).all(|k| b[k] <= b[k + 3] + EPS_HOMO) {
        return None;
    }
    at.checked_add(BOUNDS_LEN)
}

/// Validate a length-prefixed UTF-16LE block (`u32` outer length, `u32` byte
/// length, UTF-16LE bytes), optionally checking its exact text, and return
/// `(outer, end)`.
fn utf16_block(bytes: &[u8], at: usize, expected: Option<&str>) -> Option<(u32, usize)> {
    let outer = View::u32_le_at(bytes, at)?;
    let byte_len = usize::try_from(View::u32_le_at(bytes, at.checked_add(4)?)?).ok()?;
    if byte_len % 2 != 0 {
        return None;
    }
    let start = at.checked_add(8)?;
    let end = start.checked_add(byte_len)?;
    let raw = bytes.get(start..end)?;
    let units = raw
        .chunks_exact(2)
        .filter_map(|pair| View::u16_le_at(pair, 0));
    if let Some(want) = expected {
        if !char::decode_utf16(units).eq(want.chars().map(Ok)) {
            return None;
        }
    } else if char::decode_utf16(units).any(|ch| ch.is_err()) {
        return None;
    }
    Some((outer, end))
}

fn skip_references_block(bytes: &[u8], at: usize) -> Option<usize> {
    let (outer, end) = utf16_block(bytes, at, Some(REFERENCES_TEXT))?;
    (outer == REFERENCES_TAG).then_some(end)
}

/// Walk the per-occurrence tail that follows a `References` label.
fn skip_occ_tail(bytes: &[u8], at: usize, version: u32) -> Option<usize> {
    let word = View::u32_le_at(bytes, at)?;
    if word == OCC_TAIL_WORDS {
        let len = if version == VERSION_FIVE {
            OCC_TAIL_V5_LEN
        } else {
            OCC_TAIL_V7_LEN
        };
        let end = at.checked_add(len)?;
        return (end <= bytes.len()).then_some(end);
    }
    if version != VERSION_SEVEN || word == 0 {
        return None;
    }
    let len = usize::try_from(word).ok()?;
    let text_start = at.checked_add(4)?;
    let text_end = text_start.checked_add(len)?;
    let (terminator, text) = bytes.get(text_start..text_end)?.split_last()?;
    if *terminator != 0 || !text.iter().all(|&b| (0x20..0x7f).contains(&b)) {
        return None;
    }
    if View::u32_le_at(bytes, text_end)? != NAMED_OCC_TAIL_TAG {
        return None;
    }
    let end = text_end.checked_add(NAMED_OCC_TAIL_LEN)?;
    (end <= bytes.len()).then_some(end)
}

fn skip_occurrence(bytes: &[u8], at: usize, version: u32) -> Option<usize> {
    let after_matrix = valid_homogeneous_placement(bytes, at)?;
    let after_bounds = valid_bounds(bytes, after_matrix)?;
    let (_, after_name) = utf16_block(bytes, after_bounds, None)?;
    let after_refs = skip_references_block(bytes, after_name)?;
    skip_occ_tail(bytes, after_refs, version)
}

fn parse_site(
    bytes: &[u8],
    at: usize,
    version: u32,
) -> Option<(u32, usize, NonBlankString, usize)> {
    let abs = super::moniker(bytes, at, false)?;
    // A fallback stops at 0xDEAD, so the fields that follow cannot align.
    if abs.short_assumed || View::u32_le_at(bytes, abs.end)? != MONIKER_SEPARATOR {
        return None;
    }
    let rel = super::moniker(bytes, abs.end.checked_add(4)?, true)?;
    if rel.short_assumed {
        return None;
    }
    let after_rel = rel.end;
    let abs_path = abs.path;
    let occ_count = usize::try_from(View::u32_le_at(bytes, after_rel)?).ok()?;
    if occ_count == 0 || View::u32_le_at(bytes, after_rel.checked_add(4)?)? != SITE_TAG {
        return None;
    }
    let site = View::u32_le_at(bytes, after_rel.checked_add(8)?)?;
    let _flags = View::u32_le_at(bytes, after_rel.checked_add(12)?)?;
    let mut cursor = after_rel.checked_add(16)?;
    let room = bytes.len().checked_sub(cursor)? / (MATRIX_LEN + BOUNDS_LEN + 16 + OCC_TAIL_V5_LEN);
    if occ_count > room {
        return None;
    }
    for _ in 0..occ_count {
        cursor = skip_occurrence(bytes, cursor, version)?;
    }
    Some((site, occ_count, abs_path, cursor))
}

/// Read site document paths from a root `Attachments` stream. Returns `None`
/// where the header, version, counts, site records, or trailing occurrence
/// table do not validate.
pub(super) fn read(bytes: &[u8]) -> Option<Attachments> {
    if bytes.get(..attachments_header::GUID_VALUE.len())? != attachments_header::GUID_VALUE {
        return None;
    }
    let version = View::u32_le_at(bytes, attachments_header::VERSION)?;
    let empty_len = match version {
        VERSION_FIVE => EMPTY_VERSION_FIVE_LEN,
        VERSION_SEVEN => EMPTY_VERSION_SEVEN_LEN,
        _ => return None,
    };
    let site_count =
        usize::try_from(View::u32_le_at(bytes, attachments_header::SITE_COUNT)?).ok()?;
    let occ_count_total =
        usize::try_from(View::u32_le_at(bytes, attachments_header::OCC_COUNT)?).ok()?;
    let total_site_count = usize::try_from(View::u32_le_at(
        bytes,
        attachments_header::TOTAL_SITE_COUNT,
    )?)
    .ok()?;
    let total_occ_count =
        usize::try_from(View::u32_le_at(bytes, attachments_header::TOTAL_OCC_COUNT)?).ok()?;
    if site_count == 0 {
        return (occ_count_total == 0 && bytes.len() == empty_len).then(|| Attachments {
            paths: BTreeMap::new(),
        });
    }
    if site_count > occ_count_total
        || site_count > total_site_count
        || occ_count_total > total_occ_count
        || total_site_count > total_occ_count
    {
        return None;
    }
    let room = bytes.len().checked_sub(attachments_header::LEN)? / MIN_SITE_LEN;
    if site_count > room {
        return None;
    }
    let mut at = attachments_header::LEN;
    let mut sum_occs = 0_usize;
    let mut paths: BTreeMap<u32, NonBlankString> = BTreeMap::new();
    for index in 0..site_count {
        let (site, occ_count, path, next) = parse_site(bytes, at, version)?;
        sum_occs = sum_occs.checked_add(occ_count)?;
        match paths.get(&site) {
            Some(existing) if existing != &path => return None,
            Some(_) => {}
            None => {
                paths.insert(site, path);
            }
        }
        if index + 1 < site_count {
            let clsid_end = next.checked_add(file_moniker::CLSID_VALUE.len())?;
            if bytes.get(next..clsid_end)? != file_moniker::CLSID_VALUE {
                return None;
            }
        }
        at = next;
    }
    if sum_occs != occ_count_total {
        return None;
    }
    let footer_flag = View::u32_le_at(bytes, at)?;
    if footer_flag > 1 {
        return None;
    }
    let mut count_at = at.checked_add(4)?;
    if version == VERSION_SEVEN && footer_flag == 0 {
        count_at = count_at.checked_add(4)?;
    }
    let footer_occs = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    if footer_occs != occ_count_total {
        return None;
    }
    let ids_end = count_at
        .checked_add(4)?
        .checked_add(footer_occs.checked_mul(4)?)?;
    (ids_end <= bytes.len()).then_some(Attachments { paths })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{read, valid_bounds, valid_homogeneous_placement};
    use crate::layout::{attachments_header, file_moniker, file_moniker_extension};

    const IDENTITY: [f64; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    const BOUNDS: [f64; 6] = [-0.1, -0.2, 0.0, 0.1, 0.2, 0.3];

    fn push_moniker(
        out: &mut Vec<u8>,
        up_level: u16,
        ansi: &[u8],
        end_word: u16,
        uni: Option<&str>,
    ) {
        out.extend_from_slice(&file_moniker::CLSID_VALUE);
        out.extend_from_slice(&up_level.to_le_bytes());
        out.extend_from_slice(&u32::try_from(ansi.len() + 1).unwrap().to_le_bytes());
        out.extend_from_slice(ansi);
        out.push(0);
        out.extend_from_slice(&end_word.to_le_bytes());
        out.extend_from_slice(&0xDEAD_u16.to_le_bytes());
        out.extend_from_slice(&[0_u8; file_moniker_extension::SIZE]);
        if let Some(long) = uni {
            let units: Vec<u16> = long.encode_utf16().collect();
            let path_bytes = u32::try_from(units.len() * 2).unwrap();
            out.extend_from_slice(&(path_bytes + 6).to_le_bytes());
            out.extend_from_slice(&path_bytes.to_le_bytes());
            out.extend_from_slice(&3_u16.to_le_bytes());
            for unit in units {
                out.extend_from_slice(&unit.to_le_bytes());
            }
        } else {
            out.extend_from_slice(&0_u32.to_le_bytes());
        }
    }

    fn push_utf16_block(out: &mut Vec<u8>, outer: u32, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        out.extend_from_slice(&outer.to_le_bytes());
        out.extend_from_slice(&u32::try_from(units.len() * 2).unwrap().to_le_bytes());
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    }

    fn push_occ_tail(out: &mut Vec<u8>, version: u32, named: Option<&[u8]>) {
        if let Some(name) = named {
            out.extend_from_slice(&u32::try_from(name.len() + 1).unwrap().to_le_bytes());
            out.extend_from_slice(name);
            out.push(0);
            out.extend_from_slice(&0x8000_001E_u32.to_le_bytes());
            out.extend_from_slice(&[0_u8; 28]);
        } else {
            let len = if version == 5 { 36 } else { 40 };
            out.extend_from_slice(&4_u32.to_le_bytes());
            out.resize(out.len() + len - 4, 0);
        }
    }

    fn push_occ_body(
        out: &mut Vec<u8>,
        version: u32,
        mat: [f64; 16],
        bb: [f64; 6],
        named: Option<&[u8]>,
    ) {
        for val in mat {
            out.extend_from_slice(&val.to_le_bytes());
        }
        for val in bb {
            out.extend_from_slice(&val.to_le_bytes());
        }
        push_utf16_block(out, 0x60, "part.par:1\0");
        push_utf16_block(out, 2, "References");
        push_occ_tail(out, version, named);
    }

    struct SiteSpec<'a> {
        site: u32,
        occ_count: u32,
        ansi: &'a [u8],
        end_word: u16,
        uni: Option<&'a str>,
        up_level: u16,
        rel_ansi: &'a [u8],
        rel_uni: Option<&'a str>,
        mat: [f64; 16],
        bb: [f64; 6],
        named_tail: Option<&'a [u8]>,
    }

    fn site_entry(version: u32, spec: &SiteSpec<'_>) -> Vec<u8> {
        let mut out = Vec::new();
        push_moniker(&mut out, 0, spec.ansi, spec.end_word, spec.uni);
        out.extend_from_slice(&1_u32.to_le_bytes());
        push_moniker(&mut out, spec.up_level, spec.rel_ansi, 0xFFFF, spec.rel_uni);
        out.extend_from_slice(&spec.occ_count.to_le_bytes());
        out.extend_from_slice(&8_u32.to_le_bytes());
        out.extend_from_slice(&spec.site.to_le_bytes());
        out.extend_from_slice(&0xA000_0016_u32.to_le_bytes());
        for _ in 0..spec.occ_count {
            push_occ_body(&mut out, version, spec.mat, spec.bb, spec.named_tail);
        }
        out
    }

    fn stream(version: u32, total_occs: u32, footer_flag: u32, entries: &[Vec<u8>]) -> Vec<u8> {
        let count = u32::try_from(entries.len()).unwrap();
        let mut out = attachments_header::GUID_VALUE.to_vec();
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&total_occs.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&total_occs.to_le_bytes());
        let target = if entries.is_empty() {
            if version == 5 {
                72
            } else {
                76
            }
        } else {
            48
        };
        out.resize(target, 0);
        for entry in entries {
            out.extend_from_slice(entry);
        }
        if !entries.is_empty() {
            out.extend_from_slice(&footer_flag.to_le_bytes());
            if version == 7 && footer_flag == 0 {
                out.extend_from_slice(&1_u32.to_le_bytes());
            }
            out.extend_from_slice(&total_occs.to_le_bytes());
            for occ in 0..total_occs {
                out.extend_from_slice(&(100 + occ).to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn empty_streams_match_version_five_and_seven_sizes() {
        assert!(read(&stream(5, 0, 0, &[])).is_some());
        assert!(read(&stream(7, 0, 0, &[])).is_some());
        assert!(read(&stream(6, 0, 0, &[])).is_none());
        let mut short = stream(7, 0, 0, &[]);
        short.pop();
        assert!(read(&short).is_none());
        let mut bad_guid = stream(5, 0, 0, &[]);
        bad_guid[0] ^= 1;
        assert!(read(&bad_guid).is_none());
    }

    #[test]
    fn reads_unicode_non_ascii_unc_multi_occ_and_named_tail_sites() {
        let rot_z = [
            0.0, 1.0, 0.0, 0.0, //
            -1.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.02, -0.01, 0.03, 1.0,
        ];
        let first = site_entry(
            7,
            &SiteSpec {
                site: 42,
                occ_count: 2,
                ansi: b"C:\\dir\\pe\xe7a.par",
                end_word: 0xFFFF,
                uni: Some("C:\\dir\\peça.par"),
                up_level: 2,
                rel_ansi: b"sub\\pe\xe7a.par",
                rel_uni: Some("sub\\peça.par"),
                mat: rot_z,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        let unc = b"\\\\server\\share\\dir\\part.par";
        let second = site_entry(
            7,
            &SiteSpec {
                site: 43,
                occ_count: 1,
                ansi: unc,
                end_word: 15,
                uni: Some("\\\\server\\share\\dir\\part.par"),
                up_level: 1,
                rel_ansi: b"part.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: Some(b"part.par:1"),
            },
        );
        let mut data = stream(7, 3, 1, &[first, second]);
        // Trailing embedded relative moniker after the footer does not affect parsing.
        push_moniker(&mut data, 1, b"nested.par", 0xFFFF, None);
        let table = read(&data).unwrap();
        assert_eq!(
            table
                .path(42)
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("C:\\dir\\peça.par")
        );
        assert_eq!(
            table
                .path(43)
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("\\\\server\\share\\dir\\part.par")
        );
        assert!(table.path(99).is_none());

        let mut mat_bytes = Vec::new();
        for val in rot_z {
            mat_bytes.extend_from_slice(&val.to_le_bytes());
        }
        assert_eq!(valid_homogeneous_placement(&mat_bytes, 0), Some(128));
        mat_bytes[15 * 8..16 * 8].copy_from_slice(&2.0_f64.to_le_bytes());
        assert!(valid_homogeneous_placement(&mat_bytes, 0).is_none());

        let mut bb_bytes = Vec::new();
        for val in BOUNDS {
            bb_bytes.extend_from_slice(&val.to_le_bytes());
        }
        assert_eq!(valid_bounds(&bb_bytes, 0), Some(48));
        bb_bytes[0..8].copy_from_slice(&0.5_f64.to_le_bytes());
        assert!(valid_bounds(&bb_bytes, 0).is_none());
    }

    #[test]
    fn rejects_corrupt_tail_even_with_embedded_clsid_and_bad_counts() {
        let mut first = site_entry(
            5,
            &SiteSpec {
                site: 42,
                occ_count: 1,
                ansi: b"C:\\a.par",
                end_word: 0xFFFF,
                uni: None,
                up_level: 1,
                rel_ansi: b"a.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        let tail_start = first.len() - 36;
        // Replace the tail word with an unknown value and embed a moniker CLSID inside it.
        first[tail_start..tail_start + 4].copy_from_slice(&99_u32.to_le_bytes());
        first[tail_start + 4..tail_start + 20].copy_from_slice(&file_moniker::CLSID_VALUE);
        let second = site_entry(
            5,
            &SiteSpec {
                site: 43,
                occ_count: 1,
                ansi: b"C:\\b.par",
                end_word: 0xFFFF,
                uni: None,
                up_level: 1,
                rel_ansi: b"b.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        assert!(read(&stream(5, 2, 0, &[first, second])).is_none());

        // Header occurrence count mismatch is rejected.
        let one = site_entry(
            5,
            &SiteSpec {
                site: 42,
                occ_count: 1,
                ansi: b"C:\\a.par",
                end_word: 0xFFFF,
                uni: None,
                up_level: 1,
                rel_ansi: b"a.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        assert!(read(&stream(5, 2, 0, &[one])).is_none());

        // Conflicting duplicate site identifier is rejected.
        let dup_a = site_entry(
            5,
            &SiteSpec {
                site: 42,
                occ_count: 1,
                ansi: b"C:\\a.par",
                end_word: 0xFFFF,
                uni: None,
                up_level: 1,
                rel_ansi: b"a.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        let dup_b = site_entry(
            5,
            &SiteSpec {
                site: 42,
                occ_count: 1,
                ansi: b"C:\\b.par",
                end_word: 0xFFFF,
                uni: None,
                up_level: 1,
                rel_ansi: b"b.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        assert!(read(&stream(5, 2, 0, &[dup_a, dup_b])).is_none());
    }

    #[test]
    fn broken_extension_in_attachments_moniker_is_refused() {
        let mut bad_abs = site_entry(
            5,
            &SiteSpec {
                site: 42,
                occ_count: 1,
                ansi: b"C:\\a.par",
                end_word: 0xFFFF,
                uni: None,
                up_level: 1,
                rel_ansi: b"a.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        // Set the absolute moniker's extension size word to a disagreeing value.
        let size_at = 16 + 2 + 4 + b"C:\\a.par\0".len() + 2 + 2 + file_moniker_extension::SIZE;
        bad_abs[size_at..size_at + 4].copy_from_slice(&10_u32.to_le_bytes());
        assert!(read(&stream(5, 1, 0, &[bad_abs])).is_none());

        // Relative moniker with a broken 0xDEAD extension is also refused.
        let mut bad_rel = site_entry(
            5,
            &SiteSpec {
                site: 42,
                occ_count: 1,
                ansi: b"C:\\a.par",
                end_word: 0xFFFF,
                uni: None,
                up_level: 1,
                rel_ansi: b"a.par",
                rel_uni: None,
                mat: IDENTITY,
                bb: BOUNDS,
                named_tail: None,
            },
        );
        let rel_size_at = 16
            + 2
            + 4
            + b"C:\\a.par\0".len()
            + 2
            + 2
            + file_moniker_extension::PATH_BYTES
            + 4
            + 16
            + 2
            + 4
            + b"a.par\0".len()
            + 2
            + 2
            + file_moniker_extension::SIZE;
        bad_rel[rel_size_at..rel_size_at + 4].copy_from_slice(&10_u32.to_le_bytes());
        assert!(read(&stream(5, 1, 0, &[bad_rel])).is_none());
    }
}
