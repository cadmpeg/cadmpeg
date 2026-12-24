// SPDX-License-Identifier: Apache-2.0
//! Strict sequential parser for Solid Edge `Display/Cache<n>` `Info` and
//! `L<k>-T1` display-mesh streams (`docs/formats/solidedge.md` §16.3).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::tessellation::{ShadedVertex, Strip};
use cadmpeg_ir::units::FinitePoint2;

use crate::layout::{
    display_cache_face_header as face_hdr, display_cache_info_header as info_hdr,
    display_cache_level_header as level_hdr, display_cache_mesh_header as mesh_hdr,
};

/// Constant word at the start of every face header payload.
const FACE_HDR_TAG: u32 = 0x46;
/// Closing byte for mesh, face, level, and info records.
const RECORD_END: u8 = 0xED;
/// Vertex format flag carrying positions, normals, UVs, and one flag byte (`45 B`).
pub(crate) const VERTEX_FORMAT_UV: u8 = 0x52;
/// Vertex format flag carrying positions, normals, per-vertex `u32`, and one flag byte (`41 B`).
pub(crate) const VERTEX_FORMAT_COLOR: u8 = 0x92;
/// Strip-end sentinel written in the position coordinates.
const STRIP_END_SENTINEL: f64 = f64::MAX;
/// `f1` flag bit indicating the extra per-vertex `u32` lane in mesh version 3
/// (and the overstated `mesh_sz` quirk in mesh version 1).
const FLAG_EXTRA_U32: u8 = 0x02;
/// Scale converting stored metres to IR millimetres.
const MM_PER_METRE: f64 = 1000.0;

/// Triangle indices and optional face `style_word` grouped by `face_num`.
pub(crate) type FaceGroups = BTreeMap<u32, (Vec<u32>, Option<u32>)>;

/// Decoded `L<k>-T1` display-mesh level built in a single pass directly into
/// IR strip vertices (positions in millimetres).
pub(crate) struct ParsedLevel {
    pub(crate) strips: Vec<Strip<ShadedVertex<Point3, Vector3>>>,
    pub(crate) uvs: Vec<FinitePoint2>,
    pub(crate) all_have_uv: bool,
    pub(crate) uv_faces: usize,
    pub(crate) grouped: FaceGroups,
    pub(crate) owner_ids: BTreeSet<u32>,
    pub(crate) all_have_owner_id: bool,
    pub(crate) overstated_faces: usize,
    pub(crate) color_lane_faces: usize,
    pub(crate) skipped_strips: usize,
}

/// Validate an unpacked `Display/Cache<n>/Info` stream strictly to exact EOF.
pub(crate) fn parse_info(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < info_hdr::LEN + 1
        || bytes[info_hdr::MAGIC..info_hdr::MAGIC + 2] != info_hdr::MAGIC_VALUE
        || !matches!(bytes[info_hdr::FLAG], 1 | 2)
    {
        return Err("invalid cache Info header".to_owned());
    }
    let size = usize::try_from(read_u32(bytes, info_hdr::SIZE)?)
        .map_err(|_| "cache Info size overflow".to_owned())?;
    if !matches!(size, 81 | 85) {
        return Err(format!("unexpected cache Info size {size}"));
    }
    let expected = info_hdr::LEN
        .checked_add(size)
        .ok_or_else(|| "cache Info length overflow".to_owned())?;
    if bytes.len() != expected || bytes[expected - 1] != RECORD_END {
        return Err(format!(
            "cache Info length {} does not match declared {expected}",
            bytes.len()
        ));
    }
    // Validate the 6 bounding-box coordinates are readable.
    for index in 0..6 {
        let offset = info_hdr::LEN + index * 8;
        let _coord = read_f64(bytes, offset)?;
    }
    Ok(())
}

/// Select the finest `L<k>-T1` level name (lowest numeric `k`) from level names.
pub(crate) fn finest_t1_level<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    names
        .into_iter()
        .filter_map(|name| {
            let level = parse_t1_level_number(name)?;
            Some((level, name))
        })
        .min_by_key(|(level, _)| *level)
        .map(|(_, name)| name)
}

fn parse_t1_level_number(name: &str) -> Option<u32> {
    let rest = name.strip_prefix('L')?.strip_suffix("-T1")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

/// Parse an unpacked `L<k>-T1` level stream strictly to exact EOF directly into
/// IR strip vertices and per-face triangle groups.
pub(crate) fn parse_level(bytes: &[u8]) -> Result<ParsedLevel, String> {
    if bytes.len() < level_hdr::LEN + 1
        || bytes[level_hdr::MAGIC..level_hdr::MAGIC + 2] != level_hdr::MAGIC_VALUE
        || !matches!(bytes[level_hdr::FLAG], 1 | 2)
    {
        return Err("invalid cache level header".to_owned());
    }
    let mut pos = level_hdr::LEN;
    let mut next_tri = 0u32;
    let mut out = ParsedLevel {
        strips: Vec::new(),
        uvs: Vec::new(),
        all_have_uv: true,
        uv_faces: 0,
        grouped: BTreeMap::new(),
        owner_ids: BTreeSet::new(),
        all_have_owner_id: true,
        overstated_faces: 0,
        color_lane_faces: 0,
        skipped_strips: 0,
    };
    while pos < bytes.len() && bytes[pos] != RECORD_END {
        pos = parse_face(bytes, pos, &mut out, &mut next_tri)?;
    }
    if bytes.get(pos) != Some(&RECORD_END) {
        return Err(format!("missing level closing byte at {pos}"));
    }
    if pos + 1 != bytes.len() {
        return Err(format!(
            "trailing bytes after level close ({} vs {})",
            pos + 1,
            bytes.len()
        ));
    }
    Ok(out)
}

fn parse_face(
    bytes: &[u8],
    start: usize,
    out: &mut ParsedLevel,
    next_tri: &mut u32,
) -> Result<usize, String> {
    let hdr_end = start
        .checked_add(face_hdr::LEN)
        .ok_or("face header overflow")?;
    let hdr_head = bytes
        .get(start..hdr_end)
        .ok_or_else(|| format!("truncated face header at {start}"))?;
    if hdr_head[face_hdr::MAGIC..face_hdr::MAGIC + 2] != face_hdr::MAGIC_VALUE
        || !matches!(hdr_head[face_hdr::FLAG], 1 | 2)
    {
        return Err(format!("invalid face header magic at {start}"));
    }
    let hdr_size = usize::try_from(read_u32(bytes, start + face_hdr::HDR_SIZE)?)
        .map_err(|_| format!("face header size overflow at {start}"))?;
    if !matches!(hdr_size, 57 | 61 | 65 | 69) {
        return Err(format!(
            "unsupported face header size {hdr_size} at {start}"
        ));
    }
    let payload_start = hdr_end;
    let payload_len = hdr_size - 1;
    let mesh_start = payload_start
        .checked_add(payload_len)
        .ok_or_else(|| format!("face payload overflow at {start}"))?;
    if mesh_start > bytes.len() {
        return Err(format!("truncated face payload at {start}"));
    }
    let tag = read_u32(bytes, payload_start)?;
    if tag != FACE_HDR_TAG {
        return Err(format!("unexpected face tag {tag:#x} at {payload_start}"));
    }
    let face_num = read_u32(bytes, payload_start + 4)?;
    let (style_word, owner_id) = match hdr_size {
        57 => (None, None),
        61 => (None, Some(read_u32(bytes, payload_start + 8)?)),
        65 => {
            let sw = read_u32(bytes, payload_start + 8)?;
            let oid = read_u32(bytes, payload_start + 12)?;
            ((sw != 0).then_some(sw), Some(oid))
        }
        69 => {
            let sw = read_u32(bytes, payload_start + 12)?;
            let oid = read_u32(bytes, payload_start + 16)?;
            ((sw != 0).then_some(sw), Some(oid))
        }
        other => return Err(format!("unsupported face header size {other} at {start}")),
    };

    // Child mesh record: [0x02, 0x00, mver, mb3], u32 mesh_sz, payload, 0xED.
    let m_end = mesh_start
        .checked_add(mesh_hdr::LEN)
        .ok_or("mesh header overflow")?;
    let m_head = bytes
        .get(mesh_start..m_end)
        .ok_or_else(|| format!("truncated mesh header at {mesh_start}"))?;
    if m_head[mesh_hdr::MAGIC..mesh_hdr::MAGIC + 2] != mesh_hdr::MAGIC_VALUE
        || !matches!(m_head[mesh_hdr::FLAG], 1 | 2)
    {
        return Err(format!("invalid mesh header magic at {mesh_start}"));
    }
    let mver = m_head[mesh_hdr::VERSION];
    let declared_size = usize::try_from(read_u32(bytes, mesh_start + mesh_hdr::MESH_SIZE)?)
        .map_err(|_| format!("mesh size overflow at {mesh_start}"))?;
    let vertex_count = usize::try_from(read_u32(bytes, mesh_start + mesh_hdr::VERTEX_COUNT)?)
        .map_err(|_| format!("mesh vertex count overflow at {mesh_start}"))?;
    let format = m_head[mesh_hdr::FLAGS];
    let f1 = m_head[mesh_hdr::FLAGS + 1];
    let has_per_vertex_colors = match format {
        VERTEX_FORMAT_UV => false,
        VERTEX_FORMAT_COLOR => true,
        other => {
            return Err(format!(
                "unsupported mesh vertex format {other:#x} at {mesh_start}"
            ))
        }
    };
    let tail_len = match mver {
        0 | 1 => 0usize,
        3 => 51usize,
        other => return Err(format!("unsupported mesh version {other} at {mesh_start}")),
    };
    let extra_u32_lane = mver == 3 && (f1 & FLAG_EXTRA_U32) != 0;
    let pos_bytes = vertex_count
        .checked_mul(24)
        .ok_or("position lane overflow")?;
    let norm_bytes = vertex_count.checked_mul(12).ok_or("normal lane overflow")?;
    let mid_bytes = vertex_count
        .checked_mul(if has_per_vertex_colors { 4 } else { 8 })
        .ok_or("uv/color lane overflow")?;
    let flag_bytes = vertex_count;
    let extra_bytes = if extra_u32_lane {
        vertex_count.checked_mul(4).ok_or("extra lane overflow")?
    } else {
        0
    };
    let actual_size = 12usize
        .checked_add(pos_bytes)
        .and_then(|v| v.checked_add(norm_bytes))
        .and_then(|v| v.checked_add(mid_bytes))
        .and_then(|v| v.checked_add(flag_bytes))
        .and_then(|v| v.checked_add(extra_bytes))
        .and_then(|v| v.checked_add(tail_len))
        .and_then(|v| v.checked_add(1))
        .ok_or("mesh byte length overflow")?;
    let overstated_len = actual_size
        .checked_add(
            vertex_count
                .checked_mul(4)
                .ok_or("overstated size overflow")?,
        )
        .ok_or("overstated size overflow")?;
    let size_overstated = if declared_size == actual_size {
        false
    } else if mver == 1 && (f1 & FLAG_EXTRA_U32) != 0 && declared_size == overstated_len {
        true
    } else {
        return Err(format!(
            "mesh size mismatch at {mesh_start}: declared {declared_size}, actual {actual_size}"
        ));
    };

    let body_start = mesh_start + 8;
    let mesh_end = body_start
        .checked_add(actual_size)
        .ok_or("mesh end overflow")?;
    if mesh_end > bytes.len() {
        return Err(format!("truncated mesh payload at {mesh_start}"));
    }
    if bytes[mesh_end - 1] != RECORD_END {
        return Err(format!("missing mesh closing byte at {}", mesh_end - 1));
    }
    if bytes.get(mesh_end) != Some(&RECORD_END) {
        return Err(format!("missing face closing byte at {mesh_end}"));
    }

    match owner_id {
        Some(oid) => {
            out.owner_ids.insert(oid);
        }
        None => {
            out.all_have_owner_id = false;
        }
    }
    if size_overstated {
        out.overstated_faces += 1;
    }
    if has_per_vertex_colors {
        out.color_lane_faces += 1;
    } else {
        out.uv_faces += 1;
    }

    let pos_at = body_start + 12;
    let norm_at = pos_at + pos_bytes;
    let mid_at = norm_at + norm_bytes;
    if has_per_vertex_colors {
        out.all_have_uv = false;
        out.uvs.clear();
    }
    let uv_at = (!has_per_vertex_colors && out.all_have_uv).then_some(mid_at);
    read_strips_into(
        bytes,
        vertex_count,
        (pos_at, norm_at, uv_at),
        (face_num, style_word),
        out,
        next_tri,
    )?;
    Ok(mesh_end + 1)
}

fn flush_strip(
    vertices: &mut Vec<ShadedVertex<Point3, Vector3>>,
    strip_uvs: &mut Vec<FinitePoint2>,
    valid: &mut bool,
    (face_num, style_word): (u32, Option<u32>),
    out: &mut ParsedLevel,
    next_tri: &mut u32,
) {
    if !*valid {
        out.skipped_strips += 1;
        vertices.clear();
        strip_uvs.clear();
        *valid = true;
        return;
    }
    let taken = std::mem::take(vertices);
    let Some(built) = Strip::new(taken) else {
        strip_uvs.clear();
        return;
    };
    let Ok(tri_count) = u32::try_from(built.triangle_count()) else {
        out.skipped_strips += 1;
        strip_uvs.clear();
        return;
    };
    let Some(tri_end) = next_tri.checked_add(tri_count) else {
        out.skipped_strips += 1;
        strip_uvs.clear();
        return;
    };
    if out.all_have_uv {
        if strip_uvs.len() == built.vertices().len() {
            out.uvs.append(strip_uvs);
        } else {
            out.all_have_uv = false;
            out.uvs.clear();
            strip_uvs.clear();
        }
    } else {
        strip_uvs.clear();
    }
    out.strips.push(built);
    let entry = out
        .grouped
        .entry(face_num)
        .or_insert_with(|| (Vec::new(), None));
    entry.0.extend(*next_tri..tri_end);
    if entry.1.is_none() {
        entry.1 = style_word;
    }
    *next_tri = tri_end;
}

fn read_strips_into(
    bytes: &[u8],
    vertex_count: usize,
    (pos_at, norm_at, uv_at): (usize, usize, Option<usize>),
    face_meta: (u32, Option<u32>),
    out: &mut ParsedLevel,
    next_tri: &mut u32,
) -> Result<(), String> {
    let mut vertices: Vec<ShadedVertex<Point3, Vector3>> = Vec::new();
    let mut strip_uvs: Vec<FinitePoint2> = Vec::new();
    let mut valid = true;

    for index in 0..vertex_count {
        let p_off = pos_at + index * 24;
        let px = read_f64(bytes, p_off)?;
        if px == STRIP_END_SENTINEL {
            flush_strip(
                &mut vertices,
                &mut strip_uvs,
                &mut valid,
                face_meta,
                out,
                next_tri,
            );
            continue;
        }
        if !valid {
            continue;
        }
        let py = read_f64(bytes, p_off + 8)?;
        let pz = read_f64(bytes, p_off + 16)?;
        let n_off = norm_at + index * 12;
        let nx = f64::from(read_f32(bytes, n_off)?);
        let ny = f64::from(read_f32(bytes, n_off + 4)?);
        let nz = f64::from(read_f32(bytes, n_off + 8)?);
        let position = Point3 {
            x: px * MM_PER_METRE,
            y: py * MM_PER_METRE,
            z: pz * MM_PER_METRE,
        };
        let normal = Vector3 {
            x: nx,
            y: ny,
            z: nz,
        };
        let norm_sq = normal.x * normal.x + normal.y * normal.y + normal.z * normal.z;
        if !position.x.is_finite()
            || !position.y.is_finite()
            || !position.z.is_finite()
            || !normal.x.is_finite()
            || !normal.y.is_finite()
            || !normal.z.is_finite()
            || norm_sq == 0.0
        {
            valid = false;
            continue;
        }
        vertices.push(ShadedVertex { position, normal });
        if out.all_have_uv {
            if let Some(base) = uv_at {
                let u_off = base + index * 8;
                let u = f64::from(read_f32(bytes, u_off)?);
                let v = f64::from(read_f32(bytes, u_off + 4)?);
                if let Some(pt) = FinitePoint2::new(Point2 { u, v }) {
                    strip_uvs.push(pt);
                } else {
                    out.all_have_uv = false;
                    out.uvs.clear();
                    strip_uvs.clear();
                }
            }
        }
    }
    if !vertices.is_empty() || !valid {
        flush_strip(
            &mut vertices,
            &mut strip_uvs,
            &mut valid,
            face_meta,
            out,
            next_tri,
        );
    }
    Ok(())
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    View::u32_le_at(bytes, at).ok_or_else(|| format!("truncated u32 at {at}"))
}

fn read_f32(bytes: &[u8], at: usize) -> Result<f32, String> {
    Ok(f32::from_bits(read_u32(bytes, at)?))
}

fn read_f64(bytes: &[u8], at: usize) -> Result<f64, String> {
    View::f64_le_at(bytes, at).ok_or_else(|| format!("truncated f64 at {at}"))
}

#[cfg(test)]
pub(crate) struct SyntheticFace {
    pub(crate) face_num: u32,
    pub(crate) owner_id: Option<u32>,
    pub(crate) style_word: Option<u32>,
    pub(crate) format: u8,
    pub(crate) overstate: bool,
}

#[cfg(test)]
pub(crate) fn synthetic_level(faces: &[SyntheticFace]) -> Vec<u8> {
    let mut out = vec![0x04, 0x00, 1, 2];
    for face in faces {
        let SyntheticFace {
            face_num,
            owner_id,
            style_word,
            format,
            overstate,
        } = *face;
        let mver = u8::from(overstate);
        let f1 = if overstate { FLAG_EXTRA_U32 } else { 0u8 };
        let hdr_size = match (owner_id, style_word) {
            (None, None) => 57u32,
            (Some(_), None) => 61u32,
            (Some(_), Some(_)) => 65u32,
            (None, Some(_)) => 65u32,
        };
        out.extend_from_slice(&[0x03, 0x00, 1, 2]);
        out.extend_from_slice(&hdr_size.to_le_bytes());
        out.extend_from_slice(&FACE_HDR_TAG.to_le_bytes());
        out.extend_from_slice(&face_num.to_le_bytes());
        if let Some(style) = style_word {
            out.extend_from_slice(&style.to_le_bytes());
        }
        if owner_id.is_some() || style_word.is_some() {
            out.extend_from_slice(&owner_id.unwrap_or(1).to_le_bytes());
        }
        for _ in 0..6 {
            out.extend_from_slice(&0.0f64.to_le_bytes());
        }

        // 4 vertices: one triangle + strip-end sentinel
        let n = 4u32;
        let per_v = if format == VERTEX_FORMAT_COLOR {
            41u32
        } else {
            45u32
        };
        let actual_size = 12 + n * per_v + 1;
        let declared_size = if overstate {
            actual_size + n * 4
        } else {
            actual_size
        };
        out.extend_from_slice(&[0x02, 0x00, mver, 2]);
        out.extend_from_slice(&declared_size.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&[format, f1, 0, 0]);
        let pts = [
            [0.0f64, 0.0, 0.0],
            [0.01, 0.0, 0.0],
            [0.0, 0.01, 0.0],
            [f64::MAX, f64::MAX, f64::MAX],
        ];
        for p in pts {
            for c in p {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        for _ in 0..4 {
            for c in [0.0f32, 0.0, 1.0] {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        if format == VERTEX_FORMAT_COLOR {
            for _ in 0..4 {
                out.extend_from_slice(&0x00ff_8800u32.to_le_bytes());
            }
        } else {
            for _ in 0..4 {
                out.extend_from_slice(&0.25f32.to_le_bytes());
                out.extend_from_slice(&0.75f32.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0u8; 4]);
        out.push(RECORD_END);
        out.push(RECORD_END);
    }
    out.push(RECORD_END);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_finest_t1_level() {
        assert_eq!(
            finest_t1_level(["L2-T1", "L0-T0", "L1-T1", "Info"]),
            Some("L1-T1")
        );
        assert_eq!(finest_t1_level(["L10-T1", "L2-T1"]), Some("L2-T1"));
        assert_eq!(finest_t1_level(["L0-T0", "Info"]), None);
    }

    #[test]
    fn parses_info_exact_eof() {
        let mut bytes = vec![0x05, 0x00, 2, 2];
        bytes.extend_from_slice(&85u32.to_le_bytes());
        for v in [0.0f64, 0.0, 0.0, 0.1, 0.2, 0.3, 1.0, 1.0, 12.0, 12.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(RECORD_END);
        parse_info(&bytes).unwrap();
    }

    #[test]
    fn parses_all_header_sizes_and_quirks() {
        let bytes = synthetic_level(&[
            SyntheticFace {
                face_num: 10,
                owner_id: None,
                style_word: None,
                format: VERTEX_FORMAT_UV,
                overstate: false,
            },
            SyntheticFace {
                face_num: 20,
                owner_id: Some(1),
                style_word: None,
                format: VERTEX_FORMAT_UV,
                overstate: true,
            },
            SyntheticFace {
                face_num: 30,
                owner_id: Some(1),
                style_word: Some(0x8000_0007),
                format: VERTEX_FORMAT_COLOR,
                overstate: false,
            },
        ]);
        let level = parse_level(&bytes).unwrap();
        assert_eq!(level.grouped.len(), 3);
        assert!(!level.all_have_owner_id);
        assert_eq!(level.owner_ids.into_iter().collect::<Vec<_>>(), vec![1]);
        assert_eq!(level.overstated_faces, 1);
        assert_eq!(level.color_lane_faces, 1);
        assert_eq!(level.grouped[&30].1, Some(0x8000_0007));
        assert_eq!(level.strips.len(), 3);
        assert_eq!(level.strips[0].vertices().len(), 3);
        assert!(!level.all_have_uv);
        assert!(level.uvs.is_empty());
    }
}
