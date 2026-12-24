// SPDX-License-Identifier: Apache-2.0
//! Root `Attachments` stream (`docs/formats/solidedge.md` §9.3): external
//! document monikers, site identifiers, 4×4 placement matrices, and bounding
//! boxes.

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::transform::Transform;

use crate::extents::MM_PER_M;
use crate::layout::file_moniker;

/// Root stream path in an assembly document.
pub(super) const STREAM: &str = "Attachments";

/// Fixed stream header identifier (§9.3).
const GUID: [u8; 16] = [
    0xb0, 0x9d, 0xd8, 0xde, 0xb6, 0x45, 0xce, 0x11, 0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a, 0x1e, 0x02,
];
const VERSION_OFFSET: usize = 16;
const SITE_COUNT_OFFSET: usize = 20;
const HEADER_LEN: usize = 48;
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
const MIN_SITE_LEN: usize = 16 + MATRIX_LEN + BOUNDS_LEN + 16;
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

/// Parse a 4×4 row-major homogeneous rigid placement (`p * R + t`, translation
/// in metres in row 3) at `at`.
fn homogeneous_placement(bytes: &[u8], at: usize) -> Option<(Transform, usize)> {
    let m = View::finite_f64s_le_at::<16>(bytes, at)?;
    if m[3].abs() > EPS_HOMO
        || m[7].abs() > EPS_HOMO
        || m[11].abs() > EPS_HOMO
        || (m[15] - 1.0).abs() > EPS_HOMO
    {
        return None;
    }
    let r = [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]];
    if !super::proper_rotation(&r) {
        return None;
    }
    let t = [m[12], m[13], m[14]];
    let rows = std::array::from_fn(|j| [r[0][j], r[1][j], r[2][j], t[j] * MM_PER_M]);
    let transform = Transform::affine(rows)?;
    Some((transform, at.checked_add(MATRIX_LEN)?))
}

/// Parse an axis-aligned bounding box (`min`, then `max`) in metres at `at`.
fn bounds(bytes: &[u8], at: usize) -> Option<([f64; 3], [f64; 3], usize)> {
    let b = View::finite_f64s_le_at::<6>(bytes, at)?;
    let min = [b[0], b[1], b[2]];
    let max = [b[3], b[4], b[5]];
    if !(0..3).all(|k| min[k] <= max[k] + EPS_HOMO) {
        return None;
    }
    Some((min, max, at.checked_add(BOUNDS_LEN)?))
}

/// Parse a length-prefixed UTF-16LE block (`u32` outer length, `u32` byte
/// length, UTF-16LE bytes).
fn utf16_block(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let _outer = View::u32_le_at(bytes, at)?;
    let byte_len = usize::try_from(View::u32_le_at(bytes, at.checked_add(4)?)?).ok()?;
    if byte_len % 2 != 0 {
        return None;
    }
    let start = at.checked_add(8)?;
    let end = start.checked_add(byte_len)?;
    let raw = bytes.get(start..end)?;
    let units: Vec<u16> = raw
        .chunks_exact(2)
        .filter_map(|pair| View::u16_le_at(pair, 0))
        .collect();
    let text = String::from_utf16(&units).ok()?;
    Some((text, end))
}

fn parse_site(bytes: &[u8], at: usize) -> Option<(u32, NonBlankString, usize)> {
    let (abs_path, after_abs) = super::moniker(bytes, at, false)?;
    if View::u32_le_at(bytes, after_abs)? != MONIKER_SEPARATOR {
        return None;
    }
    let (_, after_rel) = super::moniker(bytes, after_abs.checked_add(4)?, true)?;
    let occ_count = View::u32_le_at(bytes, after_rel)?;
    if occ_count == 0 || View::u32_le_at(bytes, after_rel.checked_add(4)?)? != SITE_TAG {
        return None;
    }
    let site = View::u32_le_at(bytes, after_rel.checked_add(8)?)?;
    let _flags = View::u32_le_at(bytes, after_rel.checked_add(12)?)?;
    let (_, after_matrix) = homogeneous_placement(bytes, after_rel.checked_add(16)?)?;
    let (_, _, after_bounds) = bounds(bytes, after_matrix)?;
    let (_, after_name) = utf16_block(bytes, after_bounds)?;
    if View::u32_le_at(bytes, after_name)? != REFERENCES_TAG {
        return None;
    }
    let (label, after_refs) = utf16_block(bytes, after_name)?;
    if label != REFERENCES_TEXT {
        return None;
    }
    Some((site, abs_path, after_refs))
}

/// Read site document paths from a root `Attachments` stream. Returns `None`
/// where the header, version, counts, or any site record does not validate.
pub(super) fn read(bytes: &[u8]) -> Option<Attachments> {
    if bytes.get(..GUID.len())? != GUID {
        return None;
    }
    let version = View::u32_le_at(bytes, VERSION_OFFSET)?;
    let empty_len = match version {
        VERSION_FIVE => EMPTY_VERSION_FIVE_LEN,
        VERSION_SEVEN => EMPTY_VERSION_SEVEN_LEN,
        _ => return None,
    };
    let site_count = usize::try_from(View::u32_le_at(bytes, SITE_COUNT_OFFSET)?).ok()?;
    if site_count == 0 {
        return (bytes.len() == empty_len).then(|| Attachments {
            paths: BTreeMap::new(),
        });
    }
    let room = bytes.len().checked_sub(HEADER_LEN)? / MIN_SITE_LEN;
    if site_count > room {
        return None;
    }
    let mut at = HEADER_LEN;
    let mut paths = BTreeMap::new();
    for index in 0..site_count {
        let (site, path, after_refs) = parse_site(bytes, at)?;
        paths.entry(site).or_insert(path);
        if index + 1 < site_count {
            let found = bytes
                .get(after_refs..)?
                .windows(file_moniker::CLSID_VALUE.len())
                .position(|window| window == file_moniker::CLSID_VALUE)?;
            at = after_refs.checked_add(found)?;
        }
    }
    Some(Attachments { paths })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{bounds, homogeneous_placement, read, GUID};
    use crate::layout::{file_moniker, file_moniker_extension};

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

    struct SiteSpec<'a> {
        site: u32,
        ansi: &'a [u8],
        end_word: u16,
        uni: Option<&'a str>,
        up_level: u16,
        rel_ansi: &'a [u8],
        rel_uni: Option<&'a str>,
        mat: [f64; 16],
        bb: [f64; 6],
    }

    fn site_entry(spec: &SiteSpec<'_>) -> Vec<u8> {
        let mut out = Vec::new();
        push_moniker(&mut out, 0, spec.ansi, spec.end_word, spec.uni);
        out.extend_from_slice(&1_u32.to_le_bytes());
        push_moniker(&mut out, spec.up_level, spec.rel_ansi, 0xFFFF, spec.rel_uni);
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&8_u32.to_le_bytes());
        out.extend_from_slice(&spec.site.to_le_bytes());
        out.extend_from_slice(&0xA000_0016_u32.to_le_bytes());
        for val in spec.mat {
            out.extend_from_slice(&val.to_le_bytes());
        }
        for val in spec.bb {
            out.extend_from_slice(&val.to_le_bytes());
        }
        push_utf16_block(&mut out, 0x60, "part.par:1\0");
        push_utf16_block(&mut out, 2, "References");
        out.extend_from_slice(&4_u32.to_le_bytes());
        out.extend_from_slice(&[0_u8; 36]);
        out
    }

    fn stream(version: u32, entries: &[Vec<u8>]) -> Vec<u8> {
        let count = u32::try_from(entries.len()).unwrap();
        let mut out = GUID.to_vec();
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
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
        out
    }

    #[test]
    fn empty_streams_match_version_five_and_seven_sizes() {
        assert!(read(&stream(5, &[])).is_some());
        assert!(read(&stream(7, &[])).is_some());
        assert!(read(&stream(6, &[])).is_none());
        let mut short = stream(7, &[]);
        short.pop();
        assert!(read(&short).is_none());
        let mut bad_guid = stream(5, &[]);
        bad_guid[0] ^= 1;
        assert!(read(&bad_guid).is_none());
    }

    #[test]
    fn reads_unicode_non_ascii_unc_and_nested_relative_sites() {
        let rot_z = [
            0.0, 1.0, 0.0, 0.0, //
            -1.0, 0.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.02, -0.01, 0.03, 1.0,
        ];
        let bb = [-0.1, -0.2, 0.0, 0.1, 0.2, 0.3];
        let first = site_entry(&SiteSpec {
            site: 42,
            ansi: b"C:\\dir\\pe\xe7a.par",
            end_word: 0xFFFF,
            uni: Some("C:\\dir\\peça.par"),
            up_level: 2,
            rel_ansi: b"sub\\pe\xe7a.par",
            rel_uni: Some("sub\\peça.par"),
            mat: rot_z,
            bb,
        });
        let unc = b"\\\\server\\share\\dir\\part.par";
        let second = site_entry(&SiteSpec {
            site: 43,
            ansi: unc,
            end_word: 15,
            uni: Some("\\\\server\\share\\dir\\part.par"),
            up_level: 1,
            rel_ansi: b"part.par",
            rel_uni: None,
            mat: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
            bb,
        });
        let data = stream(7, &[first, second]);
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
        let (xform, end) = homogeneous_placement(&mat_bytes, 0).unwrap();
        assert_eq!(end, 128);
        let rows = xform.affine_rows();
        assert!((rows[0][1] + 1.0).abs() < 1e-9);
        assert!((rows[1][0] - 1.0).abs() < 1e-9);
        assert!((rows[0][3] - 20.0).abs() < 1e-9);
        assert!((rows[1][3] + 10.0).abs() < 1e-9);
        assert!((rows[2][3] - 30.0).abs() < 1e-9);

        let mut bad_mat = mat_bytes;
        bad_mat[15 * 8..16 * 8].copy_from_slice(&2.0_f64.to_le_bytes());
        assert!(homogeneous_placement(&bad_mat, 0).is_none());

        let mut bb_bytes = Vec::new();
        for val in bb {
            bb_bytes.extend_from_slice(&val.to_le_bytes());
        }
        assert!(bounds(&bb_bytes, 0).is_some());
        bb_bytes[0..8].copy_from_slice(&0.5_f64.to_le_bytes());
        assert!(bounds(&bb_bytes, 0).is_none());
    }
}
