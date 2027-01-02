// SPDX-License-Identifier: Apache-2.0
//! Strict sequential parser for Solid Edge `Display/Cache<n>` `Info` and
//! `L<k>-T1` display-mesh streams (`docs/formats/solidedge.md` §16.3).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::tessellation::{strip_indices, StripSwap};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::text::decimal_number;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::tessellation::{ShadedVertex, Strip};

use super::{read_f32, read_u32};
use crate::layout::{
    display_cache_face_header as face_hdr, display_cache_info_header as info_hdr,
    display_cache_level_header as level_hdr, display_cache_mesh_header as mesh_hdr,
};
use crate::units::MM_PER_M;

const FACE_HDR_TAG: u32 = 0x46;
const RECORD_END: u8 = 0xED;
pub(crate) const VERTEX_FORMAT_UV: u8 = 0x52;
pub(crate) const VERTEX_FORMAT_COLOR: u8 = 0x92;
/// Strip-end sentinel written in the position coordinates.
const STRIP_END_SENTINEL: f64 = f64::MAX;
/// `f1` flag bit indicating the extra per-vertex `u32` lane in mesh version 3
/// (and the overstated `mesh_sz` quirk in mesh version 1).
const FLAG_EXTRA_U32: u8 = 0x02;
const MIN_INFO_LEN: usize = info_hdr::LEN + 1;
const INFO_MAGIC_END: usize = info_hdr::MAGIC + 2;
const MIN_LEVEL_LEN: usize = level_hdr::LEN + 1;
const LEVEL_MAGIC_END: usize = level_hdr::MAGIC + 2;
const FACE_MAGIC_END: usize = face_hdr::MAGIC + 2;
const MESH_MAGIC_END: usize = mesh_hdr::MAGIC + 2;
const MESH_F1_OFFSET: usize = mesh_hdr::FLAGS + 1;

fn field_at(base: usize, offset: usize) -> Result<usize, String> {
    base.checked_add(offset)
        .ok_or_else(|| format!("cache offset overflow at {base}"))
}

pub(crate) type FaceGroups = BTreeMap<u32, (Vec<u32>, Option<u32>)>;

pub(crate) struct ParsedLevel {
    pub(crate) strips: Vec<Strip<ShadedVertex<Point3, Vector3>>>,
    pub(crate) uvs: Vec<FinitePoint2>,
    pub(crate) all_have_uv: bool,
    pub(crate) uv_faces: usize,
    pub(crate) grouped: FaceGroups,
    pub(crate) owner_ids: BTreeSet<u32>,
    pub(crate) all_have_owner_id: bool,
    /// Whether a face states the style key that it inherits from its body.
    pub(crate) inherits_body_style: bool,
    pub(crate) overstated_faces: usize,
    pub(crate) color_lane_faces: usize,
    pub(crate) skipped_strips: usize,
    /// The vertices whose stored normal has no direction.
    pub(crate) computed_normals: usize,
    /// The faces that do not read and the first reason.
    pub(crate) unread: Option<(usize, String)>,
}

pub(crate) fn parse_info(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < MIN_INFO_LEN
        || bytes.get(info_hdr::MAGIC..INFO_MAGIC_END) != Some(&info_hdr::MAGIC_VALUE)
        || !matches!(bytes.get(info_hdr::FLAG), Some(1 | 2))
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
    let last = expected
        .checked_sub(1)
        .ok_or_else(|| "cache Info length overflow".to_owned())?;
    if bytes.len() != expected || bytes.get(last) != Some(&RECORD_END) {
        return Err(format!(
            "cache Info length {} does not match declared {expected}",
            bytes.len()
        ));
    }
    for index in 0..6_usize {
        let delta = index
            .checked_mul(8)
            .ok_or_else(|| "cache Info offset overflow".to_owned())?;
        let offset = field_at(info_hdr::LEN, delta)?;
        let _coord = read_f64(bytes, offset)?;
    }
    Ok(())
}

pub(crate) fn t1_level_number(name: &str) -> Option<u32> {
    decimal_number(name.strip_prefix('L')?.strip_suffix("-T1")?)
}

pub(crate) fn parse_level(bytes: &[u8]) -> Result<ParsedLevel, String> {
    if bytes.len() < MIN_LEVEL_LEN
        || bytes.get(level_hdr::MAGIC..LEVEL_MAGIC_END) != Some(&level_hdr::MAGIC_VALUE)
        || !matches!(bytes.get(level_hdr::FLAG), Some(1 | 2))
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
        inherits_body_style: false,
        overstated_faces: 0,
        color_lane_faces: 0,
        skipped_strips: 0,
        computed_normals: 0,
        unread: None,
    };
    while bytes.get(pos).is_some_and(|&byte| byte != RECORD_END) {
        match parse_face(bytes, pos, &mut out, &mut next_tri) {
            Ok(next) => pos = next,
            Err(error) => {
                let unread = out.unread.get_or_insert((0, error));
                unread.0 = unread
                    .0
                    .checked_add(1)
                    .ok_or_else(|| "unread face count overflow".to_owned())?;
                let Some(next) = stated_face_end(bytes, pos) else {
                    break;
                };
                pos = next;
            }
        }
    }
    if out.unread.is_none() && pos.checked_add(1) != Some(bytes.len()) {
        out.unread = Some((0, format!("the level does not close at {pos}")));
    }
    match out.unread {
        Some((_, error)) if out.strips.is_empty() => Err(error),
        _ => Ok(out),
    }
}

/// The offset after the face record at `start`, from its stated sizes, when
/// both closing bytes and the next record stand there.
fn stated_face_end(bytes: &[u8], start: usize) -> Option<usize> {
    let size_at = |at| usize::try_from(View::u32_le_at(bytes, at)?).ok();
    let mesh = start
        .checked_add(face_hdr::LEN)?
        .checked_add(size_at(start.checked_add(face_hdr::HDR_SIZE)?)?)?
        .checked_sub(1)?;
    let end = mesh
        .checked_add(mesh_hdr::VERTEX_COUNT)?
        .checked_add(size_at(mesh.checked_add(mesh_hdr::MESH_SIZE)?)?)?;
    let closes = bytes.get(end.checked_sub(1)?..=end)? == [RECORD_END; 2];
    let next = end.checked_add(1)?;
    let follows = bytes.get(next..)?;
    (closes && (follows == [RECORD_END] || follows.starts_with(&face_hdr::MAGIC_VALUE)))
        .then_some(next)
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
    if hdr_head.get(face_hdr::MAGIC..FACE_MAGIC_END) != Some(&face_hdr::MAGIC_VALUE)
        || !matches!(hdr_head.get(face_hdr::FLAG), Some(1 | 2))
    {
        return Err(format!("invalid face header magic at {start}"));
    }
    let hdr_size = usize::try_from(read_u32(bytes, field_at(start, face_hdr::HDR_SIZE)?)?)
        .map_err(|_| format!("face header size overflow at {start}"))?;
    if !matches!(hdr_size, 57 | 61 | 65 | 69) {
        return Err(format!(
            "unsupported face header size {hdr_size} at {start}"
        ));
    }
    let payload_start = hdr_end;
    let payload_len = hdr_size
        .checked_sub(1)
        .ok_or_else(|| format!("face header size overflow at {start}"))?;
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
    let face_num = read_u32(bytes, field_at(payload_start, 4)?)?;
    let mut inherits = false;
    let (style_word, owner_id) = match hdr_size {
        57 => (None, None),
        61 => (None, Some(read_u32(bytes, field_at(payload_start, 8)?)?)),
        65 => {
            let sw = read_u32(bytes, field_at(payload_start, 8)?)?;
            let oid = read_u32(bytes, field_at(payload_start, 12)?)?;
            ((sw != 0).then_some(sw), Some(oid))
        }
        69 => {
            inherits = read_u32(bytes, field_at(payload_start, 8)?)? != 0;
            let sw = read_u32(bytes, field_at(payload_start, 12)?)?;
            let oid = read_u32(bytes, field_at(payload_start, 16)?)?;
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
    if m_head.get(mesh_hdr::MAGIC..MESH_MAGIC_END) != Some(&mesh_hdr::MAGIC_VALUE)
        || !matches!(m_head.get(mesh_hdr::FLAG), Some(1 | 2))
    {
        return Err(format!("invalid mesh header magic at {mesh_start}"));
    }
    let Some(&mver) = m_head.get(mesh_hdr::VERSION) else {
        return Err(format!("truncated mesh header at {mesh_start}"));
    };
    let declared_size =
        usize::try_from(read_u32(bytes, field_at(mesh_start, mesh_hdr::MESH_SIZE)?)?)
            .map_err(|_| format!("mesh size overflow at {mesh_start}"))?;
    let vertex_count = usize::try_from(read_u32(
        bytes,
        field_at(mesh_start, mesh_hdr::VERTEX_COUNT)?,
    )?)
    .map_err(|_| format!("mesh vertex count overflow at {mesh_start}"))?;
    let (Some(&format), Some(&f1)) = (m_head.get(mesh_hdr::FLAGS), m_head.get(MESH_F1_OFFSET))
    else {
        return Err(format!("truncated mesh header at {mesh_start}"));
    };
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

    let body_start = field_at(mesh_start, 8)?;
    let mesh_end = body_start
        .checked_add(actual_size)
        .ok_or("mesh end overflow")?;
    if mesh_end > bytes.len() {
        return Err(format!("truncated mesh payload at {mesh_start}"));
    }
    let mesh_last = mesh_end.checked_sub(1).ok_or("mesh end overflow")?;
    if bytes.get(mesh_last) != Some(&RECORD_END) {
        return Err(format!("missing mesh closing byte at {mesh_last}"));
    }
    if bytes.get(mesh_end) != Some(&RECORD_END) {
        return Err(format!("missing face closing byte at {mesh_end}"));
    }

    out.inherits_body_style |= inherits;
    match owner_id {
        Some(oid) => {
            out.owner_ids.insert(oid);
        }
        None => {
            out.all_have_owner_id = false;
        }
    }
    if size_overstated {
        out.overstated_faces = out
            .overstated_faces
            .checked_add(1)
            .ok_or("overstated face count overflow")?;
    }
    if has_per_vertex_colors {
        out.color_lane_faces = out
            .color_lane_faces
            .checked_add(1)
            .ok_or("color lane face count overflow")?;
    } else {
        out.uv_faces = out
            .uv_faces
            .checked_add(1)
            .ok_or("uv face count overflow")?;
    }

    let pos_at = field_at(body_start, 12)?;
    let norm_at = field_at(pos_at, pos_bytes)?;
    let mid_at = field_at(norm_at, norm_bytes)?;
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
    field_at(mesh_end, 1)
}

fn flush_strip(
    vertices: &mut Vec<ShadedVertex<Point3, Vector3>>,
    strip_uvs: &mut Vec<FinitePoint2>,
    valid: &mut bool,
    (face_num, style_word): (u32, Option<u32>),
    out: &mut ParsedLevel,
    next_tri: &mut u32,
) -> Result<(), String> {
    if !*valid {
        out.skipped_strips = out
            .skipped_strips
            .checked_add(1)
            .ok_or("skipped strip count overflow")?;
        vertices.clear();
        strip_uvs.clear();
        *valid = true;
        return Ok(());
    }
    let Some(mut built) = Strip::new(std::mem::take(vertices)) else {
        strip_uvs.clear();
        return Ok(());
    };
    let Some(computed) = compute_missing_normals(built.vertices_mut()) else {
        out.skipped_strips = out
            .skipped_strips
            .checked_add(1)
            .ok_or("skipped strip count overflow")?;
        strip_uvs.clear();
        return Ok(());
    };
    out.computed_normals = out
        .computed_normals
        .checked_add(computed)
        .ok_or("computed normal count overflow")?;
    let Ok(tri_count) = u32::try_from(built.triangle_count()) else {
        out.skipped_strips = out
            .skipped_strips
            .checked_add(1)
            .ok_or("skipped strip count overflow")?;
        strip_uvs.clear();
        return Ok(());
    };
    let Some(tri_end) = next_tri.checked_add(tri_count) else {
        out.skipped_strips = out
            .skipped_strips
            .checked_add(1)
            .ok_or("skipped strip count overflow")?;
        strip_uvs.clear();
        return Ok(());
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
    Ok(())
}

/// Gives each vertex without a stored direction the normal of a triangle of
/// its strip, a triangle at the vertex first. Returns the count of these
/// vertices, or `None` when no triangle has a normal.
fn compute_missing_normals(vertices: &mut [ShadedVertex<Point3, Vector3>]) -> Option<usize> {
    let missing: Vec<usize> = vertices
        .iter()
        .enumerate()
        .filter_map(|(index, vertex)| vertex.normal.unit().is_none().then_some(index))
        .collect();
    if missing.is_empty() {
        return Some(0);
    }
    let triangles: Vec<[Point3; 3]> = strip_indices(
        vertices.iter().map(|vertex| vertex.position),
        StripSwap::Trailing,
    )
    .collect();
    let mut first_of_strip = None;
    for &index in &missing {
        let normal = |first: usize| {
            let [a, b, c] = *triangles.get(first)?;
            b.vector_from(a).cross(c.vector_from(a)).unit()
        };
        let own = (0..=2)
            .rev()
            .filter_map(|back| index.checked_sub(back))
            .find_map(normal);
        if own.is_none() && first_of_strip.is_none() {
            first_of_strip = Some((0..vertices.len()).find_map(normal)?);
        }
        if let Some(vertex) = vertices.get_mut(index) {
            vertex.normal = own.or(first_of_strip)?;
        }
    }
    Some(missing.len())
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
        let p_delta = index.checked_mul(24).ok_or("position offset overflow")?;
        let p_off = field_at(pos_at, p_delta)?;
        let px = read_f64(bytes, p_off)?;
        if px == STRIP_END_SENTINEL {
            flush_strip(
                &mut vertices,
                &mut strip_uvs,
                &mut valid,
                face_meta,
                out,
                next_tri,
            )?;
            continue;
        }
        if !valid {
            continue;
        }
        let py = read_f64(bytes, field_at(p_off, 8)?)?;
        let pz = read_f64(bytes, field_at(p_off, 16)?)?;
        let n_delta = index.checked_mul(12).ok_or("normal offset overflow")?;
        let n_off = field_at(norm_at, n_delta)?;
        let nx = f64::from(read_f32(bytes, n_off)?);
        let ny = f64::from(read_f32(bytes, field_at(n_off, 4)?)?);
        let nz = f64::from(read_f32(bytes, field_at(n_off, 8)?)?);
        let position = Point3 {
            x: px * MM_PER_M,
            y: py * MM_PER_M,
            z: pz * MM_PER_M,
        };
        let normal = Vector3 {
            x: nx,
            y: ny,
            z: nz,
        };
        if !position.is_finite() {
            valid = false;
            continue;
        }
        vertices.push(ShadedVertex { position, normal });
        if out.all_have_uv {
            if let Some(base) = uv_at {
                let u_delta = index.checked_mul(8).ok_or("uv offset overflow")?;
                let u_off = field_at(base, u_delta)?;
                let u = f64::from(read_f32(bytes, u_off)?);
                let v = f64::from(read_f32(bytes, field_at(u_off, 4)?)?);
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
        )?;
    }
    Ok(())
}

fn read_f64(bytes: &[u8], at: usize) -> Result<f64, String> {
    View::f64_le_at(bytes, at).ok_or_else(|| format!("truncated f64 at {at}"))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) struct SyntheticFace {
    pub(crate) face_num: u32,
    pub(crate) owner_id: Option<u32>,
    /// The body style key of a 69-byte header, which needs `style_word`.
    pub(crate) inherited: Option<u32>,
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
            inherited,
            style_word,
            format,
            overstate,
        } = *face;
        let mver = u8::from(overstate);
        let f1 = if overstate { FLAG_EXTRA_U32 } else { 0u8 };
        let hdr_size = match (owner_id, style_word) {
            (Some(_), Some(_)) if inherited.is_some() => 69u32,
            (None, None) => 57u32,
            (Some(_), None) => 61u32,
            (Some(_), Some(_)) => 65u32,
            (None, Some(_)) => 65u32,
        };
        out.extend_from_slice(&[0x03, 0x00, 1, 2]);
        out.extend_from_slice(&hdr_size.to_le_bytes());
        out.extend_from_slice(&FACE_HDR_TAG.to_le_bytes());
        out.extend_from_slice(&face_num.to_le_bytes());
        if let Some(key) = inherited {
            out.extend_from_slice(&key.to_le_bytes());
        }
        if let Some(style) = style_word {
            out.extend_from_slice(&style.to_le_bytes());
        }
        if owner_id.is_some() || style_word.is_some() {
            out.extend_from_slice(&owner_id.unwrap_or(1).to_le_bytes());
        }
        for _ in 0..6 {
            out.extend_from_slice(&0.0f64.to_le_bytes());
        }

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
