// SPDX-License-Identifier: Apache-2.0
//! `SmartPaint` material appearances and display facet meshes from
//! `Public Access Data` (`ironcad.md` §3.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{bounded_len, u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, TessellationId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::tessellation::{Meshed, ShadedVertex, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::container::{self, Spare};
use crate::loss::IronCadLossCode;
use crate::placement::M_TO_MM;

pub(crate) const PUBLIC_ACCESS_DATA: &str = "Public Access Data";

/// `SmartPaint` surface-finish GUID `{00028F53-0000-0000-C000-000000000046}`.
const SMARTPAINT_GUID: [u8; 16] = [
    0x53, 0x8f, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// Display facet mesh GUID `{00028F47-0000-0000-C000-000000000046}`.
const FACET_MESH_GUID: [u8; 16] = [
    0x47, 0x8f, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

const DATA_RECORD_MARKER: [u8; 4] = [0xfc, 0xff, 0xff, 0xff];
const SMARTPAINT_RECORD_LEN: usize = 297;
const LEGACY_SMARTPAINT_RECORD_LEN: usize = 185;
const FACET_RECORD_HEADER_OFFSET: usize = 24;
const FACET_TABLE_TAG: u32 = 3;
const FACET_MESH_COUNT: u32 = 1;
const FACET_HEADER_PREFIX_LEN: usize = 16;
const FACET_FACE_HEADER_LEN: usize = 32;
const FACET_VERTEX_LEN: usize = 24;
const FACET_EDGE_LEN: usize = 32;
const FACET_FACE_VERSION: u32 = 1;
const FACET_FACE_FLAGS: u32 = 0x0900;
const FACET_INDEX_MASK: u32 = 0x3fff_ffff;
const FACET_POLY_HEADER_BITS: u32 = 0xc000_0000;
const FACET_STRIP_TRIANGLE_OP: u32 = 0x11;
const LEGACY_FACET_TABLE_MARKER: i32 = -3;
const LEGACY_FACE_TABLE_MARKER: i32 = -2;
const LEGACY_FACET_TABLE_VERSION: u32 = 7;
const LEGACY_FACET_TABLE_KIND: u32 = 10;
const LEGACY_FACET_HEADER_LEN: usize = 36;
const LEGACY_FACET_FACE_FLAGS: u32 = 0x0500;
const LEGACY_FACET_EDGE_LEN: usize = 28;
const LEGACY_FACET_POLY_HEADER_BITS: u16 = 0xc000;
const LEGACY_FACET_INDEX_MASK: u16 = 0x3fff;
const LEGACY_FACET_OFFSET_ENTRY_LEN: usize = 6;
const EAR_EPS: f64 = 1.0e-12;

// Offsets inside a 297-byte SmartPaint record (starting at SMARTPAINT_GUID).
const DIFFUSE_RGB_OFFSET: usize = 20;
const SHININESS_OFFSET: usize = 92;
const DIFFUSE_INTENSITY_OFFSET: usize = 100;
const SPECULAR_INTENSITY_OFFSET: usize = 108;
const TRANSPARENCY_OFFSET: usize = 116;
const IOR_OFFSET: usize = 140;

// resource-cap: MAX_TREE_DEPTH = 1
const MAX_TREE_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SmartPaint {
    pub(crate) color: Color,
    /// The record states a transparency outside 0 to 1; `color` is opaque.
    pub(crate) transparency_refused: bool,
    pub(crate) shininess: Option<FiniteReal>,
    pub(crate) diffuse_intensity: Option<FiniteReal>,
    pub(crate) specular_intensity: Option<FiniteReal>,
    pub(crate) ior: Option<FiniteReal>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FacetMesh {
    pub(crate) vertices: Vec<ShadedVertex>,
    pub(crate) triangles: Vec<[u32; 3]>,
}

struct PartData {
    paint: SmartPaint,
    facet: Option<FacetMesh>,
}

/// Extracts part-result `SmartPaint` appearances and display facet meshes from
/// `Public Access Data`, binding each part's decoded bodies under the remaining
/// optional budget. Feature-level records, edge topology records, display strip
/// caches, and the scene highlight record stay charged.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    result_bodies: &[Vec<BodyId>],
    ir: &mut CadIr,
    spare: &mut Spare,
) -> Result<(), CodecError> {
    let mut refused = Vec::new();
    container::partial_stream(ctx, snapshot, PUBLIC_ACCESS_DATA, spare, |stream| {
        let binding_count: usize = result_bodies.iter().map(Vec::len).sum();
        if binding_count == 0 {
            return Ok(Err(
                "no part result has a body for its appearances".to_owned()
            ));
        }
        let payload = match container::unframed(ctx, stream)? {
            Ok(decoded) => decoded.payload,
            Err(reason) => return Ok(Err(reason)),
        };
        let Some(parts) = parse_part_data(payload.window()) else {
            return Ok(Err("its node tree does not read".to_owned()));
        };
        if parts.len() != result_bodies.len() {
            return Ok(Err(format!(
                "it holds {} part appearance(s) for {} part result(s)",
                parts.len(),
                result_bodies.len()
            )));
        }
        let mut unique: Vec<SmartPaint> = Vec::new();
        let mut part_appearance_index: Vec<usize> = Vec::with_capacity(parts.len());
        let mut facets: Vec<Option<FacetMesh>> = Vec::with_capacity(parts.len());
        for part in parts {
            if let Some(existing) = unique.iter().position(|other| other == &part.paint) {
                part_appearance_index.push(existing);
            } else {
                part_appearance_index.push(unique.len());
                unique.push(part.paint);
            }
            facets.push(part.facet);
        }
        let entities = u64_from_index(unique.len())
            .checked_add(u64_from_index(binding_count))
            .ok_or_else(|| CodecError::Malformed("appearance entity count overflows".into()))?;
        if let Err(limit) = ctx.admit_optional(0, entities, "admit IronCAD SmartPaint appearances")
        {
            return Ok(Err(container::unheld(&limit, "the appearances")));
        }
        bind(
            unique,
            &part_appearance_index,
            result_bodies,
            ir,
            &mut refused,
        );
        admit_facets(ctx, facets, result_bodies, ir);
        Ok(Ok(()))
    })?;
    spare.losses.append(&mut refused);
    Ok(())
}

fn admit_facets(
    ctx: &DecodeContext<'_>,
    facets: Vec<Option<FacetMesh>>,
    result_bodies: &[Vec<BodyId>],
    ir: &mut CadIr,
) {
    for (part_index, (facet, bodies)) in facets.into_iter().zip(result_bodies).enumerate() {
        let (Some(facet), [body_id]) = (facet, bodies.as_slice()) else {
            continue;
        };
        if facet.triangles.is_empty() {
            continue;
        }
        let Some(bytes) = facet
            .vertices
            .len()
            .checked_mul(std::mem::size_of::<ShadedVertex>())
            .and_then(|vbytes| {
                let tbytes = facet
                    .triangles
                    .len()
                    .checked_mul(std::mem::size_of::<[u32; 3]>())?;
                vbytes.checked_add(tbytes)
            })
        else {
            break;
        };
        if ctx
            .admit_optional(u64_from_index(bytes), 1, "admit IronCAD display facet mesh")
            .is_err()
        {
            break;
        }
        let id = TessellationId::compose(
            &cadmpeg_ir::identity_namespace!("ironcad", "model", "tessellation"),
            u64_from_index(part_index),
        );
        let mesh = TessellationMesh::ShadedList {
            vertices: facet.vertices,
            triangles: facet.triangles,
        };
        if let Ok(tessellation) = Tessellation::new(id, mesh, Vec::new()) {
            ir.model
                .tessellations
                .push(tessellation.with_of(Meshed::Body {
                    body: body_id.clone(),
                    faces: Vec::new(),
                }));
        }
    }
}

/// States the appearances `paints` and binds the bodies of each part result to
/// the one that `of_part` names.
fn bind(
    paints: Vec<SmartPaint>,
    of_part: &[usize],
    result_bodies: &[Vec<BodyId>],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let refused = paints
        .iter()
        .filter(|paint| paint.transparency_refused)
        .count();
    if refused != 0 {
        losses.push(IronCadLossCode::PaintValueRefused.note(format!(
            "{refused} SmartPaint record(s) state a transparency outside 0 to 1; the color is opaque"
        )));
    }
    let appearance_ids: Vec<AppearanceId> = paints
        .into_iter()
        .enumerate()
        .map(|(index, paint)| {
            let id = AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("ironcad", "model", "appearance"),
                u64_from_index(index),
            );
            let mut properties = BTreeMap::new();
            for (name, value) in [
                ("shininess", paint.shininess),
                ("diffuse_intensity", paint.diffuse_intensity),
                ("specular_intensity", paint.specular_intensity),
                ("ior", paint.ior),
            ] {
                if let (Some(key), Some(val)) = (NonBlankString::new(name), value) {
                    properties.insert(key, val);
                }
            }
            let mut appearance =
                Appearance::of_color(id.clone(), "IronCAD SmartPaint", paint.color);
            appearance.properties = properties;
            ir.model.appearances.push(appearance);
            id
        })
        .collect();

    let mut binding_ordinal = 0usize;
    for (bodies, &app_idx) in result_bodies.iter().zip(of_part) {
        let appearance_id = &appearance_ids[app_idx];
        for body_id in bodies {
            let id = AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("ironcad", "model", "appearance-binding"),
                u64_from_index(binding_ordinal),
            );
            binding_ordinal = match binding_ordinal.checked_add(1) {
                Some(next) => next,
                None => return,
            };
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                id,
                AppearanceTarget::Body(body_id.clone()),
                appearance_id.clone(),
            ));
        }
    }
}

/// Walks the `u64`-length node tree of `Public Access Data` and returns the
/// `SmartPaint` material of each part result record in stored order.
#[cfg(test)]
pub(crate) fn parse_part_paints(payload: &[u8]) -> Option<Vec<SmartPaint>> {
    Some(
        parse_part_data(payload)?
            .into_iter()
            .map(|part| part.paint)
            .collect(),
    )
}

/// Walks the `u64`-length node tree of `Public Access Data` and returns the
/// `SmartPaint` material and optional display facet mesh of each part result
/// record in stored order.
fn parse_part_data(payload: &[u8]) -> Option<Vec<PartData>> {
    let root_len = usize::try_from(View::u64_le_at(payload, 0)?).ok()?;
    if root_len < 8 || root_len.checked_add(SMARTPAINT_RECORD_LEN)? != payload.len() {
        return None;
    }
    if payload.get(root_len..root_len.checked_add(SMARTPAINT_GUID.len())?)
        != Some(SMARTPAINT_GUID.as_slice())
    {
        return None;
    }
    let mut parts = Vec::new();
    let _has_record = walk_node(payload, 8, root_len, 0, false, &mut parts)?;
    Some(parts)
}

fn walk_node(
    payload: &[u8],
    mut pos: usize,
    end: usize,
    depth: usize,
    inside_part: bool,
    parts: &mut Vec<PartData>,
) -> Option<bool> {
    if depth >= MAX_TREE_DEPTH {
        return None;
    }
    let mut after_nonempty_node = false;
    let mut has_record = false;
    while pos < end {
        if let Some(hdr_end) = pos.checked_add(8) {
            if hdr_end <= end {
                let w0 = View::u32_le_at(payload, pos)?;
                let w1 = View::u32_le_at(payload, pos.checked_add(4)?)?;
                let node_len = usize::try_from(w0).ok()?;
                if w1 == 0 && node_len >= 8 {
                    let child_end = pos.checked_add(node_len)?;
                    if child_end <= end {
                        let child_has = walk_node(
                            payload,
                            hdr_end,
                            child_end,
                            depth.checked_add(1)?,
                            inside_part,
                            parts,
                        )?;
                        if child_has {
                            has_record = true;
                            after_nonempty_node = true;
                        } else {
                            after_nonempty_node = false;
                        }
                        pos = child_end;
                        continue;
                    }
                }
            }
        }
        if payload.get(pos..pos.checked_add(4)?) == Some(DATA_RECORD_MARKER.as_slice()) {
            let sp = find_from(payload, &SMARTPAINT_GUID, pos)?;
            let rec_end = sp.checked_add(SMARTPAINT_RECORD_LEN)?;
            if rec_end > end {
                return None;
            }
            if after_nonempty_node && !inside_part {
                let paint = parse_smartpaint(payload, sp)?;
                let facet = parse_record_facet_mesh(payload, pos, sp);
                parts.push(PartData { paint, facet });
            }
            has_record = true;
            after_nonempty_node = false;
            pos = rec_end;
        } else if depth == 0
            && payload.get(pos..pos.checked_add(SMARTPAINT_GUID.len())?)
                == Some(SMARTPAINT_GUID.as_slice())
        {
            // Scene-level ambient SmartPaint record before the root's trailing nodes.
            let rec_end = pos.checked_add(SMARTPAINT_RECORD_LEN)?;
            if rec_end > end {
                return None;
            }
            pos = rec_end;
        } else {
            return None;
        }
    }
    Some(has_record)
}

fn parse_record_facet_mesh(payload: &[u8], start: usize, end: usize) -> Option<FacetMesh> {
    let record = payload.get(start..end)?;
    if View::u32_le_at(record, FACET_RECORD_HEADER_OFFSET)? != FACET_TABLE_TAG
        || View::u32_le_at(record, FACET_RECORD_HEADER_OFFSET.checked_add(4)?)? != FACET_MESH_COUNT
    {
        return None;
    }
    let face_count = usize::try_from(View::u32_le_at(
        record,
        FACET_RECORD_HEADER_OFFSET.checked_add(8)?,
    )?)
    .ok()?;
    let ids_start = FACET_RECORD_HEADER_OFFSET.checked_add(16)?;
    let ids_bytes = face_count.checked_mul(4)?;
    let header_at = ids_start.checked_add(ids_bytes)?;
    // Verify each stored face identifier fits before the mesh header.
    record.get(ids_start..header_at)?;
    let byte_len = usize::try_from(View::u32_le_at(record, header_at)?).ok()?;
    if View::u32_le_at(record, header_at.checked_add(4)?)? != 0
        || View::u32_le_at(record, header_at.checked_add(8)?)? != 0
    {
        return None;
    }
    let last_face = usize::try_from(View::u32_le_at(record, header_at.checked_add(12)?)?).ok()?;
    if last_face.checked_add(1)? != face_count {
        return None;
    }
    let guid_at = header_at.checked_add(FACET_HEADER_PREFIX_LEN)?;
    let body_start = guid_at.checked_add(FACET_MESH_GUID.len())?;
    if record.get(guid_at..body_start)? != FACET_MESH_GUID.as_slice() {
        return None;
    }
    let mesh_end = header_at.checked_add(byte_len)?;
    let mesh_bytes = record.get(body_start..mesh_end)?;
    parse_facet_mesh(mesh_bytes, face_count)
}

pub(crate) fn parse_facet_mesh(bytes: &[u8], face_count: usize) -> Option<FacetMesh> {
    let face_count = bounded_len(u64_from_index(face_count), 4, bytes.len())?;
    let mut pos = 0_usize;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();

    for _ in 0..face_count {
        let ver = View::u32_le_at(bytes, pos)?;
        if ver == 0 {
            pos = pos.checked_add(4)?;
            continue;
        }
        if ver != FACET_FACE_VERSION {
            return None;
        }
        let header = bytes.get(pos..pos.checked_add(FACET_FACE_HEADER_LEN)?)?;
        let flags = View::u32_le_at(header, 4)?;
        let n_vertices = usize::try_from(View::u32_le_at(header, 12)?).ok()?;
        let n_polys = usize::try_from(View::u32_le_at(header, 16)?).ok()?;
        let n_poly_words = usize::try_from(View::u32_le_at(header, 20)?).ok()?;
        let zero = View::u32_le_at(header, 28)?;
        if flags != FACET_FACE_FLAGS || zero != 0 {
            return None;
        }
        pos = pos.checked_add(FACET_FACE_HEADER_LEN)?;

        let vertex_bytes = n_vertices.checked_mul(FACET_VERTEX_LEN)?;
        let vertex_slice = bytes.get(pos..pos.checked_add(vertex_bytes)?)?;
        let base_vertex = u32::try_from(vertices.len()).ok()?;
        let face_verts = parse_facet_vertices(vertex_slice, n_vertices)?;
        pos = pos.checked_add(vertex_bytes)?;

        // Validate the display triangle-strip cache without decoding it.
        let strip_words = usize::try_from(View::u32_le_at(bytes, pos)?).ok()?;
        pos = pos.checked_add(4)?;
        let strip_bytes = strip_words.checked_mul(4)?;
        let strip_slice = bytes.get(pos..pos.checked_add(strip_bytes)?)?;
        validate_strip_cache(strip_slice, n_vertices)?;
        pos = pos.checked_add(strip_bytes)?;

        // Polygon and trailing edge topology block.
        let poly_block_len = usize::try_from(View::u32_le_at(bytes, pos)?).ok()?;
        pos = pos.checked_add(4)?;
        let poly_block = bytes.get(pos..pos.checked_add(poly_block_len)?)?;
        let poly_words_bytes = n_poly_words.checked_mul(4)?;
        let offsets_offset = poly_words_bytes.checked_add(n_poly_words)?;
        let offsets_bytes = n_polys.checked_add(1)?.checked_mul(2)?;
        let edge_count_offset = offsets_offset.checked_add(offsets_bytes)?;
        let edge_count = usize::try_from(View::u32_le_at(poly_block, edge_count_offset)?).ok()?;
        let edge_end = edge_count_offset
            .checked_add(4)?
            .checked_add(edge_count.checked_mul(FACET_EDGE_LEN)?)?;
        if edge_end != poly_block.len() {
            return None;
        }

        let poly_words = poly_block.get(..poly_words_bytes)?;
        let mut cursor = 0_usize;
        let mut polys_seen = 0_usize;
        while cursor < n_poly_words {
            let header = View::u32_le_at(poly_words, cursor.checked_mul(4)?)?;
            if (header & FACET_POLY_HEADER_BITS) != FACET_POLY_HEADER_BITS {
                return None;
            }
            let arity = usize::try_from(header & FACET_INDEX_MASK).ok()?;
            if arity < 3 {
                return None;
            }
            let next = cursor.checked_add(1)?.checked_add(arity)?;
            if next > n_poly_words {
                return None;
            }
            let mut polygon = Vec::with_capacity(arity);
            let slot_start = cursor.checked_add(1)?;
            for slot in slot_start..next {
                let raw = View::u32_le_at(poly_words, slot.checked_mul(4)?)?;
                let index = usize::try_from(raw & FACET_INDEX_MASK).ok()?;
                if index >= n_vertices {
                    return None;
                }
                polygon.push(index);
            }
            for [a, b, c] in ear_clip_polygon(&face_verts, &polygon) {
                let i0 = base_vertex.checked_add(u32::try_from(a).ok()?)?;
                let i1 = base_vertex.checked_add(u32::try_from(b).ok()?)?;
                let i2 = base_vertex.checked_add(u32::try_from(c).ok()?)?;
                triangles.push([i0, i1, i2]);
            }
            cursor = next;
            polys_seen = polys_seen.checked_add(1)?;
        }
        if polys_seen != n_polys {
            return None;
        }
        let flag_bytes = poly_block.get(poly_words_bytes..offsets_offset)?;
        if flag_bytes.iter().any(|&flag| flag > 1) {
            return None;
        }
        if n_polys > 0 {
            let offsets = poly_block.get(offsets_offset..edge_count_offset)?;
            let mut prev = 0_usize;
            for (index, entry) in offsets.chunks_exact(2).enumerate() {
                let offset = usize::from(View::u16_le_at(entry, 0)?);
                if (index == 0 && offset != 0) || offset < prev || offset > n_poly_words {
                    return None;
                }
                prev = offset;
            }
            if prev != n_poly_words {
                return None;
            }
        }
        vertices.extend(face_verts);
        pos = pos.checked_add(poly_block_len)?;
    }

    (pos == bytes.len()).then_some(FacetMesh {
        vertices,
        triangles,
    })
}

fn parse_facet_vertices(vertex_slice: &[u8], n_vertices: usize) -> Option<Vec<ShadedVertex>> {
    let mut face_verts = Vec::with_capacity(n_vertices);
    for chunk in vertex_slice.chunks_exact(FACET_VERTEX_LEN) {
        let px = f64::from(View::f32_le_at(chunk, 0)?) * M_TO_MM;
        let py = f64::from(View::f32_le_at(chunk, 4)?) * M_TO_MM;
        let pz = f64::from(View::f32_le_at(chunk, 8)?) * M_TO_MM;
        let nx = f64::from(View::f32_le_at(chunk, 12)?);
        let ny = f64::from(View::f32_le_at(chunk, 16)?);
        let nz = f64::from(View::f32_le_at(chunk, 20)?);
        if !(px.is_finite()
            && py.is_finite()
            && pz.is_finite()
            && nx.is_finite()
            && ny.is_finite()
            && nz.is_finite())
        {
            return None;
        }
        face_verts.push(ShadedVertex {
            position: Point3::new(px, py, pz),
            normal: Vector3::new(nx, ny, nz),
        });
    }
    Some(face_verts)
}

/// Whether a part's `kind = 10` span holds a face-identifier table and no
/// display facets (`ironcad.md` §3.4).
pub(crate) fn is_legacy_facet_table_without_mesh(
    shape_data: &[u8],
    span: &std::ops::Range<usize>,
) -> bool {
    let Some(record) = shape_data.get(span.clone()) else {
        return false;
    };
    let words = [
        (4, LEGACY_FACET_TABLE_VERSION),
        (8, LEGACY_FACET_TABLE_KIND),
        (12, 0),
        (16, 0),
        (20, 1),
        (24, 0),
    ];
    View::i32_le_at(record, 0) == Some(LEGACY_FACE_TABLE_MARKER)
        && words
            .into_iter()
            .all(|(at, word)| View::u32_le_at(record, at) == Some(word))
        && View::u32_le_at(record, 28)
            .and_then(|count| usize::try_from(count).ok())
            .and_then(|count| count.checked_mul(4))
            .and_then(|ids| ids.checked_add(LEGACY_FACET_HEADER_LEN))
            == Some(record.len())
}

/// Parses a legacy display facet mesh stored at a part's `Shape Contents` item
/// `kind = 10` span in `Shape Data` (`ironcad.md` §3.4).
pub(crate) fn parse_legacy_facet_mesh(
    shape_data: &[u8],
    span: std::ops::Range<usize>,
) -> Option<FacetMesh> {
    let record = shape_data.get(span)?;
    if record.len() < LEGACY_FACET_HEADER_LEN {
        return None;
    }
    if View::i32_le_at(record, 0)? != LEGACY_FACET_TABLE_MARKER
        || View::u32_le_at(record, 4)? != LEGACY_FACET_TABLE_VERSION
        || View::u32_le_at(record, 8)? != LEGACY_FACET_TABLE_KIND
        || View::u32_le_at(record, 12)? != 0
        || View::u32_le_at(record, 16)? != 0
        || View::u32_le_at(record, 20)? != 1
        || View::u32_le_at(record, 24)? != 1
    {
        return None;
    }
    let face_count = usize::try_from(View::u32_le_at(record, 28)?).ok()?;
    let ids_bytes = face_count.checked_mul(4)?;
    let tail_at = LEGACY_FACET_HEADER_LEN.checked_add(ids_bytes)?;
    record.get(LEGACY_FACET_HEADER_LEN..tail_at)?;
    let skipped = usize::try_from(View::u32_le_at(record, tail_at)?).ok()?;
    let last_face = usize::try_from(View::u32_le_at(record, tail_at.checked_add(4)?)?).ok()?;
    if skipped > face_count || last_face.checked_add(1)? != face_count {
        return None;
    }
    let guid_at = tail_at.checked_add(8)?;
    let body_start = guid_at.checked_add(FACET_MESH_GUID.len())?;
    if record.get(guid_at..body_start)? != FACET_MESH_GUID.as_slice() {
        return None;
    }
    parse_legacy_face_records(record.get(body_start..)?, face_count.checked_sub(skipped)?)
}

fn parse_legacy_face_records(bytes: &[u8], active_faces: usize) -> Option<FacetMesh> {
    let active_faces = bounded_len(u64_from_index(active_faces), 4, bytes.len())?;
    let mut pos = 0_usize;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();

    for _ in 0..active_faces {
        let ver = View::u32_le_at(bytes, pos)?;
        if ver == 0 {
            pos = pos.checked_add(4)?;
            continue;
        }
        if ver != FACET_FACE_VERSION {
            return None;
        }
        let header = bytes.get(pos..pos.checked_add(FACET_FACE_HEADER_LEN)?)?;
        let flags = View::u32_le_at(header, 4)?;
        let n_vertices = usize::try_from(View::u32_le_at(header, 12)?).ok()?;
        let n_polys = usize::try_from(View::u32_le_at(header, 16)?).ok()?;
        let n_poly_words = usize::try_from(View::u32_le_at(header, 20)?).ok()?;
        let zero = View::u32_le_at(header, 28)?;
        if flags != LEGACY_FACET_FACE_FLAGS || zero != 0 {
            return None;
        }
        pos = pos.checked_add(FACET_FACE_HEADER_LEN)?;

        let vertex_bytes = n_vertices.checked_mul(FACET_VERTEX_LEN)?;
        let vertex_slice = bytes.get(pos..pos.checked_add(vertex_bytes)?)?;
        let base_vertex = u32::try_from(vertices.len()).ok()?;
        let face_verts = parse_facet_vertices(vertex_slice, n_vertices)?;
        pos = pos.checked_add(vertex_bytes)?;

        let poly_words_bytes = n_poly_words.checked_mul(2)?;
        let poly_words = bytes.get(pos..pos.checked_add(poly_words_bytes)?)?;
        let mut cursor = 0_usize;
        let mut polys_seen = 0_usize;
        while cursor < n_poly_words {
            let word = View::u16_le_at(poly_words, cursor.checked_mul(2)?)?;
            if (word & LEGACY_FACET_POLY_HEADER_BITS) != LEGACY_FACET_POLY_HEADER_BITS {
                return None;
            }
            let arity = usize::from(word & LEGACY_FACET_INDEX_MASK);
            if arity < 3 {
                return None;
            }
            let next = cursor.checked_add(1)?.checked_add(arity)?;
            if next > n_poly_words {
                return None;
            }
            let mut polygon = Vec::with_capacity(arity);
            let slot_start = cursor.checked_add(1)?;
            for slot in slot_start..next {
                let raw = View::u16_le_at(poly_words, slot.checked_mul(2)?)?;
                let index = usize::from(raw & LEGACY_FACET_INDEX_MASK);
                if index >= n_vertices {
                    return None;
                }
                polygon.push(index);
            }
            for [a, b, c] in ear_clip_polygon(&face_verts, &polygon) {
                let i0 = base_vertex.checked_add(u32::try_from(a).ok()?)?;
                let i1 = base_vertex.checked_add(u32::try_from(b).ok()?)?;
                let i2 = base_vertex.checked_add(u32::try_from(c).ok()?)?;
                triangles.push([i0, i1, i2]);
            }
            cursor = next;
            polys_seen = polys_seen.checked_add(1)?;
        }
        if polys_seen != n_polys {
            return None;
        }
        pos = pos.checked_add(poly_words_bytes)?;

        // Flag bytes follow the polygon words, one byte per word (`0` or `1`).
        let flag_bytes = bytes.get(pos..pos.checked_add(n_poly_words)?)?;
        if flag_bytes.iter().any(|&flag| flag > 1) {
            return None;
        }
        pos = pos.checked_add(n_poly_words)?;

        // Offset table holds (n_polys + 1) six-byte triples (word_off, flag_off, 0).
        let table_bytes = n_polys
            .checked_add(1)?
            .checked_mul(LEGACY_FACET_OFFSET_ENTRY_LEN)?;
        let table = bytes.get(pos..pos.checked_add(table_bytes)?)?;
        if n_polys > 0 {
            let mut prev = 0_usize;
            for entry in table.chunks_exact(LEGACY_FACET_OFFSET_ENTRY_LEN) {
                let a = usize::from(View::u16_le_at(entry, 0)?);
                let b = usize::from(View::u16_le_at(entry, 2)?);
                let pad = View::u16_le_at(entry, 4)?;
                if a != b || pad != 0 || a < prev || a > n_poly_words {
                    return None;
                }
                prev = a;
            }
            if prev != n_poly_words {
                return None;
            }
        }
        pos = pos.checked_add(table_bytes)?;

        let edge_count = usize::try_from(View::u32_le_at(bytes, pos)?).ok()?;
        pos = pos.checked_add(4)?;
        let edge_bytes = edge_count.checked_mul(LEGACY_FACET_EDGE_LEN)?;
        bytes.get(pos..pos.checked_add(edge_bytes)?)?;
        pos = pos.checked_add(edge_bytes)?;

        vertices.extend(face_verts);
    }

    (pos == bytes.len()).then_some(FacetMesh {
        vertices,
        triangles,
    })
}

fn validate_strip_cache(bytes: &[u8], n_vertices: usize) -> Option<()> {
    let mut pos = 0_usize;
    while pos < bytes.len() {
        let op = View::u32_le_at(bytes, pos)?;
        pos = pos.checked_add(4)?;
        if op == 0 {
            continue;
        }
        if op != FACET_STRIP_TRIANGLE_OP {
            return None;
        }
        let count = usize::try_from(View::u32_le_at(bytes, pos)?).ok()?;
        pos = pos.checked_add(4)?;
        let idx_bytes = count.checked_mul(4)?;
        let slice = bytes.get(pos..pos.checked_add(idx_bytes)?)?;
        for chunk in slice.chunks_exact(4) {
            let idx = usize::try_from(View::u32_le_at(chunk, 0)?).ok()?;
            if idx >= n_vertices {
                return None;
            }
        }
        pos = pos.checked_add(idx_bytes)?;
    }
    Some(())
}

/// Triangulates a simple polygon (convex or concave) by ear clipping projected
/// onto the dominant axis of its average vertex normal, preserving winding.
fn ear_clip_polygon(verts: &[ShadedVertex], polygon: &[usize]) -> Vec<[usize; 3]> {
    if polygon.len() < 3 {
        return Vec::new();
    }
    if polygon.len() == 3 {
        return vec![[polygon[0], polygon[1], polygon[2]]];
    }
    let (mut nx, mut ny, mut nz) = (0.0_f64, 0.0_f64, 0.0_f64);
    for &idx in polygon {
        let n = verts[idx].normal;
        nx += n.x;
        ny += n.y;
        nz += n.z;
    }
    let (ax, ay, az) = (nx.abs(), ny.abs(), nz.abs());
    let (axis, sign) = if ax >= ay && ax >= az {
        (0_u8, if nx >= 0.0 { 1.0_f64 } else { -1.0_f64 })
    } else if ay >= az {
        (1_u8, if ny >= 0.0 { 1.0_f64 } else { -1.0_f64 })
    } else {
        (2_u8, if nz >= 0.0 { 1.0_f64 } else { -1.0_f64 })
    };
    let project = |idx: usize| -> [f64; 2] {
        let p = verts[idx].position;
        match axis {
            0 => [p.y, p.z],
            1 => [p.z, p.x],
            _ => [p.x, p.y],
        }
    };
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let in_tri = |p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        cross(a, b, p) * sign >= -EAR_EPS
            && cross(b, c, p) * sign >= -EAR_EPS
            && cross(c, a, p) * sign >= -EAR_EPS
    };
    let mut rem = polygon.to_vec();
    let mut tris = Vec::with_capacity(polygon.get(2..).map_or(0, <[usize]>::len));
    let push_fan = |rem: &[usize], tris: &mut Vec<[usize; 3]>| {
        if let Some((&first, rest)) = rem.split_first() {
            for pair in rest.windows(2) {
                tris.push([first, pair[0], pair[1]]);
            }
        }
    };
    let Some(max_steps) = polygon.len().checked_mul(polygon.len()) else {
        push_fan(&rem, &mut tris);
        return tris;
    };
    let mut steps = 0_usize;
    while rem.len() > 3 && steps < max_steps {
        let Some(next_steps) = steps.checked_add(1) else {
            break;
        };
        steps = next_steps;
        let len = rem.len();
        let mut clipped = false;
        for k in 0..len {
            let prev = match k.checked_sub(1) {
                Some(p) => p,
                None => match len.checked_sub(1) {
                    Some(last) => last,
                    None => return tris,
                },
            };
            let next = match k.checked_add(1) {
                Some(n) if n < len => n,
                _ => 0,
            };
            let (ia, ib, ic) = (rem[prev], rem[k], rem[next]);
            let (a, b, c) = (project(ia), project(ib), project(ic));
            if cross(a, b, c) * sign <= EAR_EPS {
                continue;
            }
            let contains = (0..len)
                .filter(|&m| m != prev && m != k && m != next)
                .any(|m| in_tri(project(rem[m]), a, b, c));
            if contains {
                continue;
            }
            tris.push([ia, ib, ic]);
            rem.remove(k);
            clipped = true;
            break;
        }
        if !clipped {
            // Fall back to fan on degenerate near-collinear polygons.
            push_fan(&rem, &mut tris);
            return tris;
        }
    }
    if rem.len() == 3 {
        tris.push([rem[0], rem[1], rem[2]]);
    }
    tris
}

/// Parses a legacy 185-byte `SmartPaint` record stored at a part's
/// `Shape Contents` item `kind = 7` span in `Shape Data` (`ironcad.md` §3.4).
pub(crate) fn parse_legacy_smartpaint(
    shape_data: &[u8],
    span: std::ops::Range<usize>,
) -> Option<SmartPaint> {
    let record = shape_data.get(span)?;
    if record.len() != LEGACY_SMARTPAINT_RECORD_LEN
        || record.get(..SMARTPAINT_GUID.len()) != Some(SMARTPAINT_GUID.as_slice())
    {
        return None;
    }
    parse_smartpaint_fields(record, 0)
}

/// Projects deduplicated `SmartPaint` appearances extracted from legacy
/// `Shape Data` item `kind = 7` records and display facet meshes extracted from
/// item `kind = 10` records onto each part's decoded bodies under the remaining
/// optional budget.
pub(crate) fn project_legacy(
    ctx: &DecodeContext<'_>,
    paints: &[Option<SmartPaint>],
    facets: Vec<Option<FacetMesh>>,
    result_bodies: &[Vec<BodyId>],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    if paints.len() == result_bodies.len() {
        let mut unique: Vec<SmartPaint> = Vec::new();
        let mut binding_pairs: Vec<(Vec<BodyId>, usize)> = Vec::new();
        let mut binding_count = 0_usize;
        for (paint, bodies) in paints.iter().zip(result_bodies) {
            let Some(paint) = paint else {
                continue;
            };
            if bodies.is_empty() {
                continue;
            }
            let app_idx = if let Some(existing) = unique.iter().position(|other| other == paint) {
                existing
            } else {
                let idx = unique.len();
                unique.push(paint.clone());
                idx
            };
            binding_count = match binding_count.checked_add(bodies.len()) {
                Some(total) => total,
                None => return,
            };
            binding_pairs.push((bodies.clone(), app_idx));
        }
        if !unique.is_empty() && binding_count > 0 {
            if let Some(entities) =
                u64_from_index(unique.len()).checked_add(u64_from_index(binding_count))
            {
                if ctx
                    .admit_optional(0, entities, "admit IronCAD legacy SmartPaint appearances")
                    .is_ok()
                {
                    let bodies_per_part: Vec<Vec<BodyId>> = binding_pairs
                        .iter()
                        .map(|(bodies, _)| bodies.clone())
                        .collect();
                    let indices: Vec<usize> = binding_pairs.iter().map(|(_, idx)| *idx).collect();
                    bind(unique, &indices, &bodies_per_part, ir, losses);
                }
            }
        }
    }
    if facets.len() == result_bodies.len() {
        admit_facets(ctx, facets, result_bodies, ir);
    }
}

fn parse_smartpaint(payload: &[u8], at: usize) -> Option<SmartPaint> {
    let record = payload.get(at..at.checked_add(SMARTPAINT_RECORD_LEN)?)?;
    parse_smartpaint_fields(record, 0)
}

fn parse_smartpaint_fields(payload: &[u8], at: usize) -> Option<SmartPaint> {
    let field = |offset: usize| at.checked_add(offset);
    let r = View::f64_le_at(payload, field(DIFFUSE_RGB_OFFSET)?)?;
    let g = View::f64_le_at(payload, field(DIFFUSE_RGB_OFFSET)?.checked_add(8)?)?;
    let b = View::f64_le_at(payload, field(DIFFUSE_RGB_OFFSET)?.checked_add(16)?)?;
    let transparency = View::f64_le_at(payload, field(TRANSPARENCY_OFFSET)?)?;
    let (color, transparency_refused) = Color::with_alpha_or_opaque(r, g, b, 1.0 - transparency)?;
    let shininess = View::f64_le_at(payload, field(SHININESS_OFFSET)?).and_then(FiniteReal::new);
    let diffuse_intensity =
        View::f64_le_at(payload, field(DIFFUSE_INTENSITY_OFFSET)?).and_then(FiniteReal::new);
    let specular_intensity =
        View::f64_le_at(payload, field(SPECULAR_INTENSITY_OFFSET)?).and_then(FiniteReal::new);
    let ior = View::f64_le_at(payload, field(IOR_OFFSET)?).and_then(FiniteReal::new);
    Some(SmartPaint {
        color,
        transparency_refused,
        shininess,
        diffuse_intensity,
        specular_intensity,
        ior,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        parse_facet_mesh, parse_part_paints, DATA_RECORD_MARKER, DIFFUSE_INTENSITY_OFFSET,
        DIFFUSE_RGB_OFFSET, FACET_EDGE_LEN, FACET_FACE_FLAGS, FACET_FACE_VERSION,
        FACET_STRIP_TRIANGLE_OP, IOR_OFFSET, SHININESS_OFFSET, SMARTPAINT_GUID,
        SMARTPAINT_RECORD_LEN, SPECULAR_INTENSITY_OFFSET, TRANSPARENCY_OFFSET,
    };
    use crate::test_support::node;
    use cadmpeg_ir::CadIr;

    fn smartpaint(rgb: [f64; 3], transparency: f64, shininess: f64, ior: f64) -> Vec<u8> {
        let mut out = vec![0_u8; SMARTPAINT_RECORD_LEN];
        out[..16].copy_from_slice(&SMARTPAINT_GUID);
        for (i, channel) in rgb.into_iter().enumerate() {
            out[DIFFUSE_RGB_OFFSET + i * 8..DIFFUSE_RGB_OFFSET + (i + 1) * 8]
                .copy_from_slice(&channel.to_le_bytes());
        }
        out[SHININESS_OFFSET..SHININESS_OFFSET + 8].copy_from_slice(&shininess.to_le_bytes());
        out[DIFFUSE_INTENSITY_OFFSET..DIFFUSE_INTENSITY_OFFSET + 8]
            .copy_from_slice(&0.8_f64.to_le_bytes());
        out[SPECULAR_INTENSITY_OFFSET..SPECULAR_INTENSITY_OFFSET + 8]
            .copy_from_slice(&0.9_f64.to_le_bytes());
        out[TRANSPARENCY_OFFSET..TRANSPARENCY_OFFSET + 8]
            .copy_from_slice(&transparency.to_le_bytes());
        out[IOR_OFFSET..IOR_OFFSET + 8].copy_from_slice(&ior.to_le_bytes());
        out
    }

    fn data_record(rgb: [f64; 3]) -> Vec<u8> {
        let mut out = DATA_RECORD_MARKER.to_vec();
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&smartpaint(rgb, 0.0, 150.0, 1.5));
        out
    }

    fn facet_face(
        verts: &[([f32; 3], [f32; 3])],
        strips: &[u32],
        polys: &[&[u32]],
        edge_count: u32,
    ) -> Vec<u8> {
        let mut poly_words = Vec::new();
        let mut offsets = vec![0_u16];
        for poly in polys {
            poly_words.push(0xc000_0000 | u32::try_from(poly.len()).unwrap());
            poly_words.extend(poly.iter().map(|&idx| 0xc000_0000 | idx));
            offsets.push(u16::try_from(poly_words.len()).unwrap());
        }
        let first_arity = u32::try_from(polys[0].len()).unwrap();
        let mut out = Vec::new();
        for word in [
            FACET_FACE_VERSION,
            FACET_FACE_FLAGS,
            0x4000_0003,
            u32::try_from(verts.len()).unwrap(),
            u32::try_from(polys.len()).unwrap(),
            u32::try_from(poly_words.len()).unwrap(),
            first_arity,
            0,
        ] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for &(p, n) in verts {
            for c in p.into_iter().chain(n) {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        out.extend_from_slice(&u32::try_from(strips.len()).unwrap().to_le_bytes());
        for &w in strips {
            out.extend_from_slice(&w.to_le_bytes());
        }
        let mut poly_block = Vec::new();
        for w in &poly_words {
            poly_block.extend_from_slice(&w.to_le_bytes());
        }
        poly_block.resize(poly_block.len() + poly_words.len(), 0);
        for off in offsets {
            poly_block.extend_from_slice(&off.to_le_bytes());
        }
        poly_block.extend_from_slice(&edge_count.to_le_bytes());
        poly_block.resize(
            poly_block.len() + usize::try_from(edge_count).unwrap() * FACET_EDGE_LEN,
            0,
        );
        out.extend_from_slice(&u32::try_from(poly_block.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&poly_block);
        out
    }

    #[test]
    fn a_paint_with_a_bad_transparency_keeps_its_colour() {
        let mut record = DATA_RECORD_MARKER.to_vec();
        record.extend_from_slice(&16_u32.to_le_bytes());
        record.extend_from_slice(&smartpaint([0.9, 0.8, 0.7], 1.2, 150.0, 1.5));
        let part = [
            node(&[node(&[node(&[])]), data_record([0.1, 0.2, 0.3])]),
            record,
        ]
        .concat();
        let root = node(&[part, node(&[])]);
        let payload = [root, smartpaint([1.0, 0.0, 0.0], 0.0, 10.0, 1.0)].concat();
        let paints = parse_part_paints(&payload).expect("the tree reads");
        assert_eq!(paints.len(), 1);
        assert!((paints[0].color.r.get() - 0.9).abs() < 1e-12);
        assert!((paints[0].color.a.get() - 1.0).abs() < 1e-12);
        let mut losses = Vec::new();
        super::bind(paints, &[], &[], &mut CadIr::empty(), &mut losses);
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "appearance.paint-value-refused"));
    }

    #[test]
    fn part_result_smartpaint_colors_extract_in_order_skipping_feature_records() {
        let part0 = [
            node(&[node(&[node(&[])]), data_record([0.1, 0.2, 0.3])]),
            data_record([0.9, 0.8, 0.7]),
        ]
        .concat();
        let part1 = [
            node(&[node(&[node(&[])]), data_record([0.4, 0.5, 0.6])]),
            data_record([0.2, 0.3, 0.8]),
        ]
        .concat();
        let root = node(&[
            part0,
            part1,
            smartpaint([0.2, 0.2, 0.2], 0.0, 10.0, 1.0),
            node(&[]),
        ]);
        let payload = [root, smartpaint([1.0, 0.0, 0.0], 0.0, 10.0, 1.0)].concat();
        let paints = parse_part_paints(&payload).unwrap();
        assert_eq!(paints.len(), 2);
        assert!((paints[0].color.r.get() - 0.9).abs() < 1e-12);
        assert!((paints[1].color.b.get() - 0.8).abs() < 1e-12);
        assert_eq!(paints[0].shininess.unwrap().get(), 150.0);
        assert_eq!(paints[0].ior.unwrap().get(), 1.5);

        let truncated_ambient = node(&[SMARTPAINT_GUID.to_vec()]);
        let bad_payload = [
            truncated_ambient,
            smartpaint([1.0, 0.0, 0.0], 0.0, 10.0, 1.0),
        ]
        .concat();
        assert!(parse_part_paints(&bad_payload).is_none());

        let trailing_junk = node(&[
            smartpaint([0.2, 0.2, 0.2], 0.0, 10.0, 1.0),
            vec![0xaa, 0xbb, 0xcc, 0xdd],
        ]);
        let bad_tail = [trailing_junk, smartpaint([1.0, 0.0, 0.0], 0.0, 10.0, 1.0)].concat();
        assert!(parse_part_paints(&bad_tail).is_none());
    }

    #[test]
    fn facet_mesh_decodes_quad_concave_polygon_and_empty_slot_with_outward_winding() {
        // An L-shaped concave polygon on z = 0 with +Z normal.
        let l_verts = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.02, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.02, 0.01, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.01, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.02, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.02, 0.0], [0.0, 0.0, 1.0]),
        ];
        let mut bytes = facet_face(
            &l_verts,
            &[FACET_STRIP_TRIANGLE_OP, 4, 0, 1, 3, 2, 0],
            &[&[0, 1, 2, 3, 4, 5]],
            1,
        );
        // Empty face slot (u32 0).
        bytes.extend_from_slice(&0_u32.to_le_bytes());

        let mesh = parse_facet_mesh(&bytes, 2).expect("valid facet mesh");
        assert_eq!(mesh.vertices.len(), 6);
        assert_eq!(mesh.triangles.len(), 4);
        assert!((mesh.vertices[1].position.x - 20.0).abs() < 1e-5);
        for [i0, i1, i2] in &mesh.triangles {
            let (a, b, c) = (
                mesh.vertices[usize::try_from(*i0).unwrap()].position,
                mesh.vertices[usize::try_from(*i1).unwrap()].position,
                mesh.vertices[usize::try_from(*i2).unwrap()].position,
            );
            let e1 = b.vector_from(a);
            let e2 = c.vector_from(a);
            assert!(e1.cross(e2).z > 0.0, "expected +Z outward winding");
        }
    }

    #[test]
    fn facet_mesh_rejects_bad_version_oob_index_unknown_strip_and_trailing_bytes() {
        let quad = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.01, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.01, 0.0], [0.0, 0.0, 1.0]),
        ];
        let valid = facet_face(&quad, &[], &[&[0, 1, 2, 3]], 1);
        assert!(parse_facet_mesh(&valid, 1).is_some());

        let mut bad_ver = valid.clone();
        bad_ver[0] = 2;
        assert!(parse_facet_mesh(&bad_ver, 1).is_none());

        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(parse_facet_mesh(&trailing, 1).is_none());

        let oob_poly = facet_face(&quad, &[], &[&[0, 1, 2, 9]], 1);
        assert!(parse_facet_mesh(&oob_poly, 1).is_none());

        let bad_strip = facet_face(&quad, &[0x99, 3, 0, 1, 2], &[&[0, 1, 2, 3]], 1);
        assert!(parse_facet_mesh(&bad_strip, 1).is_none());

        let degenerate_arity = facet_face(&quad, &[], &[&[0, 1]], 1);
        assert!(parse_facet_mesh(&degenerate_arity, 1).is_none());

        let mut bad_poly_count = valid.clone();
        bad_poly_count[16..20].copy_from_slice(&2_u32.to_le_bytes());
        assert!(parse_facet_mesh(&bad_poly_count, 1).is_none());

        // Offset to flag bytes inside `valid`: 32 (header) + 4*24 (verts) + 4 (strip len) + 4 (poly_block_len) + 5*4 (poly words).
        let mut bad_flag = valid.clone();
        bad_flag[32 + 96 + 4 + 4 + 20] = 2;
        assert!(parse_facet_mesh(&bad_flag, 1).is_none());

        // Offset table immediately follows the 5 flag bytes.
        let mut bad_offset = valid.clone();
        bad_offset[32 + 96 + 4 + 4 + 25 + 2..32 + 96 + 4 + 4 + 25 + 4]
            .copy_from_slice(&4_u16.to_le_bytes());
        assert!(parse_facet_mesh(&bad_offset, 1).is_none());

        let truncated = &valid[..valid.len() - 4];
        assert!(parse_facet_mesh(truncated, 1).is_none());
    }

    #[test]
    fn part_data_extracts_facet_mesh_via_face_id_table_and_rejects_mismatched_count() {
        use super::{parse_part_data, FACET_MESH_COUNT, FACET_MESH_GUID, FACET_TABLE_TAG};

        let quad = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.01, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.01, 0.0], [0.0, 0.0, 1.0]),
        ];
        let body = facet_face(&quad, &[], &[&[0, 1, 2, 3]], 1);
        let byte_len = u32::try_from(16 + FACET_MESH_GUID.len() + body.len()).unwrap();
        let make_record = |last_face: u32| {
            let mut rec = DATA_RECORD_MARKER.to_vec();
            for word in [
                16_u32,
                7,
                10,
                0,
                0,
                FACET_TABLE_TAG,
                FACET_MESH_COUNT,
                1,
                1,
                1,
            ] {
                rec.extend_from_slice(&word.to_le_bytes());
            }
            for word in [byte_len, 0, 0, last_face] {
                rec.extend_from_slice(&word.to_le_bytes());
            }
            rec.extend_from_slice(&FACET_MESH_GUID);
            rec.extend_from_slice(&body);
            rec.extend_from_slice(&smartpaint([0.5, 0.4, 0.3], 0.0, 50.0, 1.4));
            rec
        };

        let wrap = |rec: Vec<u8>| {
            let part = [
                node(&[node(&[node(&[])]), data_record([0.1, 0.2, 0.3])]),
                rec,
            ]
            .concat();
            let root = node(&[part]);
            [root, smartpaint([1.0, 0.0, 0.0], 0.0, 10.0, 1.0)].concat()
        };

        let ok = parse_part_data(&wrap(make_record(0))).unwrap();
        assert_eq!(ok.len(), 1);
        let facet = ok[0].facet.as_ref().expect("expected facet mesh");
        assert_eq!(facet.vertices.len(), 4);
        assert_eq!(facet.triangles.len(), 2);

        let bad = parse_part_data(&wrap(make_record(1))).unwrap();
        assert_eq!(bad.len(), 1);
        assert!(bad[0].facet.is_none());
    }

    #[test]
    fn legacy_smartpaint_decodes_exact_185_byte_record_and_rejects_wrong_length_or_guid() {
        use super::{parse_legacy_smartpaint, LEGACY_SMARTPAINT_RECORD_LEN};

        let mut valid = smartpaint([0.25, 0.5, 0.75], 0.1, 120.0, 1.45);
        valid.truncate(LEGACY_SMARTPAINT_RECORD_LEN);
        let parsed = parse_legacy_smartpaint(&valid, 0..valid.len()).expect("valid legacy paint");
        assert!((parsed.color.r.get() - 0.25).abs() < 1e-12);
        assert!((parsed.color.g.get() - 0.5).abs() < 1e-12);
        assert!((parsed.color.b.get() - 0.75).abs() < 1e-12);
        assert!((parsed.color.a.get() - 0.9).abs() < 1e-12);
        assert_eq!(parsed.shininess.unwrap().get(), 120.0);
        assert_eq!(parsed.ior.unwrap().get(), 1.45);

        let mut wrong_guid = valid.clone();
        wrong_guid[0] ^= 0xff;
        assert!(parse_legacy_smartpaint(&wrong_guid, 0..wrong_guid.len()).is_none());

        assert!(parse_legacy_smartpaint(&valid, 0..valid.len() - 1).is_none());
        let extended = [valid.as_slice(), &[0]].concat();
        assert!(parse_legacy_smartpaint(&extended, 0..extended.len()).is_none());
    }

    fn legacy_facet_face(
        verts: &[([f32; 3], [f32; 3])],
        polys: &[&[u16]],
        edge_count: u32,
    ) -> Vec<u8> {
        let mut poly_words = Vec::<u16>::new();
        let mut offsets = Vec::<u16>::with_capacity(polys.len() + 1);
        for poly in polys {
            offsets.push(u16::try_from(poly_words.len()).unwrap());
            poly_words.push(0xc000 | u16::try_from(poly.len()).unwrap());
            for &idx in *poly {
                poly_words.push(0x8000 | idx);
            }
        }
        offsets.push(u16::try_from(poly_words.len()).unwrap());
        let n_poly_words = u32::try_from(poly_words.len()).unwrap();
        let first_arity = polys
            .first()
            .map_or(0, |poly| u32::try_from(poly.len()).unwrap());
        let mut out = Vec::new();
        for word in [
            1_u32,
            0x0500,
            3,
            u32::try_from(verts.len()).unwrap(),
            u32::try_from(polys.len()).unwrap(),
            n_poly_words,
            first_arity,
            0,
        ] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for (p, n) in verts {
            for &c in p {
                out.extend_from_slice(&c.to_le_bytes());
            }
            for &c in n {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        for word in &poly_words {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend(std::iter::repeat_n(0_u8, poly_words.len()));
        for off in offsets {
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
        }
        out.extend_from_slice(&edge_count.to_le_bytes());
        out.extend(std::iter::repeat_n(
            0_u8,
            usize::try_from(edge_count).unwrap() * 28,
        ));
        out
    }

    fn legacy_facet_record(face_count: u32, skipped: u32, body: &[u8]) -> Vec<u8> {
        let mut rec = Vec::new();
        rec.extend_from_slice(&(-3_i32).to_le_bytes());
        for word in [7_u32, 10, 0, 0, 1, 1, face_count, face_count] {
            rec.extend_from_slice(&word.to_le_bytes());
        }
        for id in 1..=face_count {
            rec.extend_from_slice(&id.to_le_bytes());
        }
        rec.extend_from_slice(&skipped.to_le_bytes());
        rec.extend_from_slice(&(face_count - 1).to_le_bytes());
        rec.extend_from_slice(&super::FACET_MESH_GUID);
        rec.extend_from_slice(body);
        rec
    }

    #[test]
    fn legacy_facet_mesh_decodes_quad_empty_slot_skipped_and_zero_poly_face() {
        use super::parse_legacy_facet_mesh;

        let quad = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.01, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.01, 0.0], [0.0, 0.0, 1.0]),
        ];
        let mut body = legacy_facet_face(&quad, &[&[0, 1, 2, 3]], 1);
        // Empty face slot.
        body.extend_from_slice(&0_u32.to_le_bytes());
        // Zero-polygon face with nonzero uninitialized trailing offset pad.
        let mut empty_poly = legacy_facet_face(&[], &[], 2);
        let pad_at = 32;
        empty_poly[pad_at..pad_at + 6].copy_from_slice(&[0x70, 0x00, 0x70, 0x00, 0x22, 0x00]);
        body.extend_from_slice(&empty_poly);

        // 4 face IDs with 1 skipped => 3 active face records.
        let rec = legacy_facet_record(4, 1, &body);
        let mesh = parse_legacy_facet_mesh(&rec, 0..rec.len()).expect("valid legacy mesh");
        assert_eq!(mesh.vertices.len(), 4);
        assert_eq!(mesh.triangles.len(), 2);
        assert!((mesh.vertices[1].position.x - 10.0).abs() < 1e-6);
    }

    #[test]
    fn legacy_facet_mesh_rejects_malformed_headers_indices_and_trailing_bytes() {
        use super::parse_legacy_facet_mesh;

        let quad = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.01, 0.01, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.01, 0.0], [0.0, 0.0, 1.0]),
        ];
        let body = legacy_facet_face(&quad, &[&[0, 1, 2, 3]], 1);
        let valid = legacy_facet_record(1, 0, &body);
        assert!(parse_legacy_facet_mesh(&valid, 0..valid.len()).is_some());

        // Wrong table marker.
        let mut bad_marker = valid.clone();
        bad_marker[0..4].copy_from_slice(&(-4_i32).to_le_bytes());
        assert!(parse_legacy_facet_mesh(&bad_marker, 0..bad_marker.len()).is_none());

        // Wrong table kind.
        let mut bad_kind = valid.clone();
        bad_kind[8..12].copy_from_slice(&11_u32.to_le_bytes());
        assert!(parse_legacy_facet_mesh(&bad_kind, 0..bad_kind.len()).is_none());

        // Skipped > face_count.
        let bad_skip = legacy_facet_record(1, 2, &body);
        assert!(parse_legacy_facet_mesh(&bad_skip, 0..bad_skip.len()).is_none());

        // Trailing byte.
        let trailing = [valid.as_slice(), &[0]].concat();
        assert!(parse_legacy_facet_mesh(&trailing, 0..trailing.len()).is_none());

        // Out-of-bounds polygon vertex index.
        let oob_body = legacy_facet_face(&quad, &[&[0, 1, 2, 9]], 1);
        let oob = legacy_facet_record(1, 0, &oob_body);
        assert!(parse_legacy_facet_mesh(&oob, 0..oob.len()).is_none());

        // Wrong face flags (modern 0x0900 in legacy u16 record).
        let mut bad_flags = body.clone();
        bad_flags[4..8].copy_from_slice(&0x0900_u32.to_le_bytes());
        let bad_flags_rec = legacy_facet_record(1, 0, &bad_flags);
        assert!(parse_legacy_facet_mesh(&bad_flags_rec, 0..bad_flags_rec.len()).is_none());

        // Invalid polygon flag byte (> 1).
        let mut bad_flag = body.clone();
        bad_flag[32 + 96 + 10] = 2;
        let bad_flag_rec = legacy_facet_record(1, 0, &bad_flag);
        assert!(parse_legacy_facet_mesh(&bad_flag_rec, 0..bad_flag_rec.len()).is_none());

        // Truncated.
        assert!(parse_legacy_facet_mesh(&valid, 0..valid.len() - 4).is_none());
    }
}
