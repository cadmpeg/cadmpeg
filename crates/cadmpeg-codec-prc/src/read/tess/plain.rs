// SPDX-License-Identifier: Apache-2.0
//! Readers for `ContentBaseTessData`, `PRC_TYPE_TESS_3D` (`172`),
//! `PRC_TYPE_TESS_Face` (`174`), and `VertexColors`, plus face primitive layout
//! decoding across all twelve triangle, strip, and fan flag combinations.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::tess::{ContentBaseTessData, Tess3d, TessFace, VertexColors};
use crate::read::common::expect_tag;
use crate::read::common::ReadCtx;

/// Authoring version that introduced `has_loops` in `PRC_TYPE_TESS_3D`.
const VERSION_HAS_LOOPS: u32 = 7039;
/// Authoring version that introduced `must_calculate_normals` in `PRC_TYPE_TESS_3D`.
const VERSION_MUST_CALC_NORMALS: u32 = 7047;

/// Bit masks for `PRC_TYPE_TESS_Face.used_entities_flag`.
pub(crate) const TRIANGLE_KINDS: u32 = 0x0002 | 0x0020 | 0x0200 | 0x2000;
pub(crate) const FAN_KINDS: u32 = 0x0004 | 0x0040 | 0x0400 | 0x4000;
pub(crate) const ONE_NORMAL_KINDS: u32 = 0x00F0 | 0xF000;
pub(crate) const TEXTURED_KINDS: u32 = 0xFF00;
/// Reserved polyface primitive bits (`0x1111`).
pub(crate) const POLYFACE_KINDS: u32 = 0x1111;
/// Set on a fan or strip point count when the entire primitive shares one normal.
pub(crate) const SINGLE_NORMAL_FLAG: u32 = 0x4000_0000;
/// Mask extracting the point count from a fan or strip size word.
pub(crate) const POINT_COUNT_MASK: u32 = 0x3FFF_FFFF;

/// Flag bits on `PRC_TYPE_TESS_Face.sizes_wire` entries.
pub(crate) const FACE_WIRE_IS_NOT_DRAWN: u32 = 0x4000;
pub(crate) const FACE_WIRE_IS_CLOSING: u32 = 0x8000;

/// Geometric shape of one primitive inside a `PRC_TYPE_TESS_Face`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FacePrimitiveShape {
    Triangle,
    Fan,
    Strip,
}

/// Decoded layout of one primitive inside `triangulated_index_array`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FacePrimitive {
    pub(crate) shape: FacePrimitiveShape,
    pub(crate) point_count: usize,
    pub(crate) start: usize,
    /// Offset of the shared normal index when the primitive has one normal for
    /// all its points and normals are stored.
    pub(crate) shared_normal: Option<usize>,
    pub(crate) first_point: usize,
    /// Number of index entries per point: `(normal? + texture_indices + point)`.
    pub(crate) stride: usize,
    pub(crate) normal_per_point: bool,
    /// When true, a fan or strip flagged `OneNormal` without `SINGLE_NORMAL_FLAG`
    /// stores one normal index per triangle at the triangle's first point slot.
    pub(crate) normal_per_triangle: bool,
    pub(crate) texture_indices: usize,
    pub(crate) index_count: usize,
}

impl FacePrimitive {
    /// Number of triangles expanded from this primitive.
    pub(crate) const fn triangle_count(&self) -> usize {
        match self.shape {
            FacePrimitiveShape::Triangle => 1,
            FacePrimitiveShape::Fan | FacePrimitiveShape::Strip => {
                if self.point_count >= 2 {
                    match self.point_count.checked_sub(2) {
                        Some(n) => n,
                        None => 0,
                    }
                } else {
                    0
                }
            }
        }
    }
}

/// Reads `ContentBaseTessData`.
pub(crate) fn read_content_base_tess_data(
    reader: &mut BitReader<'_>,
    ctx: &ReadCtx<'_, '_>,
) -> Result<ContentBaseTessData, BitError> {
    let is_calculated = reader.read_bool()?;
    let count = reader.read_length(2)?;
    let mut coordinates = ctx.alloc_vec(count, "PRC tessellation coordinates")?;
    for _ in 0..count {
        coordinates.push(reader.read_double()?);
    }
    Ok(ContentBaseTessData {
        is_calculated,
        coordinates,
    })
}

/// Reads `VertexColors` for either a `PRC_TYPE_TESS_Face` (`inside_wire = false`)
/// or a `PRC_TYPE_TESS_3D_Wire` (`inside_wire = true`).
pub(crate) fn read_vertex_colors(
    reader: &mut BitReader<'_>,
    ctx: &ReadCtx<'_, '_>,
    count: usize,
    inside_wire: bool,
) -> Result<(VertexColors, Option<bool>), BitError> {
    let start = reader.bit_pos();
    let is_rgba = reader.read_bool()?;
    let is_segment_color = if inside_wire {
        Some(reader.read_bool()?)
    } else {
        None
    };
    let is_optimized = reader.read_bool()?;
    if is_optimized {
        return Ok((
            VertexColors {
                is_rgba,
                is_segment_color,
                is_optimized: true,
                bytes: Vec::new(),
            },
            is_segment_color,
        ));
    }
    let ch: usize = if is_rgba { 4 } else { 3 };
    if count == 0 {
        return Ok((
            VertexColors {
                is_rgba,
                is_segment_color,
                is_optimized: false,
                bytes: Vec::new(),
            },
            is_segment_color,
        ));
    }
    let total_bytes = count
        .checked_mul(ch)
        .ok_or_else(|| BitError::invalid(start, "vertex color byte count overflow"))?;
    let mut bytes = ctx.alloc_vec(total_bytes, "PRC vertex colors")?;
    let mut current = [0u8; 4];
    for slot in current.iter_mut().take(ch) {
        *slot = reader.read_u8()?;
    }
    bytes.extend_from_slice(current.get(..ch).unwrap_or(&[]));
    let rest = count
        .checked_sub(1)
        .ok_or_else(|| BitError::invalid(start, "vertex color count underflow"))?;
    for _ in 0..rest {
        let same = reader.read_bool()?;
        if !same {
            for slot in current.iter_mut().take(ch) {
                *slot = reader.read_u8()?;
            }
        }
        bytes.extend_from_slice(current.get(..ch).unwrap_or(&[]));
    }
    Ok((
        VertexColors {
            is_rgba,
            is_segment_color,
            is_optimized: false,
            bytes,
        },
        is_segment_color,
    ))
}

/// Counts vertex references described by `used_entities_flag` and
/// `triangulated_data`. Returns `Err` when reserved polyface bits are set or
/// `triangulated_data` is truncated.
pub(crate) fn face_point_reference_count(
    used_entities_flag: u32,
    triangulated_data: &[u32],
    bit_pos: usize,
) -> Result<usize, BitError> {
    let mut total: usize = 0;
    let mut at: usize = 0;
    for bit in 0..16u32 {
        let kind = 1u32 << bit;
        if (used_entities_flag & kind) == 0 {
            continue;
        }
        if (kind & POLYFACE_KINDS) != 0 {
            return Err(BitError::unsupported(
                bit_pos,
                format!("reserved polyface primitive flag 0x{kind:x} in PRC_TYPE_TESS_Face"),
            ));
        }
        let &count_u32 = triangulated_data.get(at).ok_or_else(|| {
            BitError::invalid(bit_pos, "face triangulated_data truncated at count")
        })?;
        at = at
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(bit_pos, "face triangulated_data cursor overflow"))?;
        let count = usize::try_from(count_u32)
            .map_err(|_| BitError::invalid(bit_pos, "primitive count overflows usize"))?;
        if (kind & TRIANGLE_KINDS) != 0 {
            let add = count
                .checked_mul(3)
                .ok_or_else(|| BitError::invalid(bit_pos, "triangle vertex count overflow"))?;
            total = total
                .checked_add(add)
                .ok_or_else(|| BitError::invalid(bit_pos, "face vertex reference overflow"))?;
        } else {
            for _ in 0..count {
                let &sz = triangulated_data.get(at).ok_or_else(|| {
                    BitError::invalid(bit_pos, "face triangulated_data truncated at run size")
                })?;
                at = at.checked_add(1).ok_or_else(|| {
                    BitError::invalid(bit_pos, "face triangulated_data cursor overflow")
                })?;
                let pts = usize::try_from(sz & POINT_COUNT_MASK)
                    .map_err(|_| BitError::invalid(bit_pos, "run point count overflows usize"))?;
                total = total
                    .checked_add(pts)
                    .ok_or_else(|| BitError::invalid(bit_pos, "face vertex reference overflow"))?;
            }
        }
    }
    Ok(total)
}

/// Expands one face's primitive descriptors starting at `start` in
/// `triangulated_index_array`.
pub(crate) fn parse_face_primitives(
    used_entities_flag: u32,
    triangulated_data: &[u32],
    start: usize,
    normals_stored: bool,
    texture_indices_per_point: usize,
) -> Result<Vec<FacePrimitive>, BitError> {
    let mut out = Vec::new();
    let mut at: usize = 0;
    let mut cursor = start;
    for bit in 0..16u32 {
        let kind = 1u32 << bit;
        if (used_entities_flag & kind) == 0 {
            continue;
        }
        if (kind & POLYFACE_KINDS) != 0 {
            return Err(BitError::unsupported(
                0,
                format!("reserved polyface primitive flag 0x{kind:x}"),
            ));
        }
        let &count_u32 = triangulated_data
            .get(at)
            .ok_or_else(|| BitError::invalid(0, "face triangulated_data truncated at count"))?;
        at = at
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(0, "face triangulated_data cursor overflow"))?;
        let is_triangle = (kind & TRIANGLE_KINDS) != 0;
        let is_fan = (kind & FAN_KINDS) != 0;
        let one_normal = (kind & ONE_NORMAL_KINDS) != 0;
        let tex_indices = if (kind & TEXTURED_KINDS) != 0 {
            texture_indices_per_point
        } else {
            0
        };
        for _ in 0..count_u32 {
            let (point_count, single) = if is_triangle {
                (3usize, one_normal)
            } else {
                let &sz = triangulated_data.get(at).ok_or_else(|| {
                    BitError::invalid(0, "face triangulated_data truncated at run size")
                })?;
                at = at.checked_add(1).ok_or_else(|| {
                    BitError::invalid(0, "face triangulated_data cursor overflow")
                })?;
                let pts = usize::try_from(sz & POINT_COUNT_MASK)
                    .map_err(|_| BitError::invalid(0, "run point count overflows usize"))?;
                (pts, one_normal && (sz & SINGLE_NORMAL_FLAG) != 0)
            };
            let shared_normal = if single && normals_stored {
                Some(cursor)
            } else {
                None
            };
            let normal_per_point = !single && normals_stored;
            let first_point = if shared_normal.is_some() {
                cursor
                    .checked_add(1)
                    .ok_or_else(|| BitError::invalid(0, "primitive first_point overflow"))?
            } else {
                cursor
            };
            let stride = usize::from(normal_per_point)
                .checked_add(tex_indices)
                .and_then(|v| v.checked_add(1))
                .ok_or_else(|| BitError::invalid(0, "primitive stride overflow"))?;
            let index_count = usize::from(shared_normal.is_some())
                .checked_add(
                    point_count
                        .checked_mul(stride)
                        .ok_or_else(|| BitError::invalid(0, "primitive index span overflow"))?,
                )
                .ok_or_else(|| BitError::invalid(0, "primitive index count overflow"))?;
            let shape = if is_triangle {
                FacePrimitiveShape::Triangle
            } else if is_fan {
                FacePrimitiveShape::Fan
            } else {
                FacePrimitiveShape::Strip
            };
            out.push(FacePrimitive {
                shape,
                point_count,
                start: cursor,
                shared_normal,
                first_point,
                stride,
                normal_per_point,
                normal_per_triangle: normal_per_point && one_normal,
                texture_indices: tex_indices,
                index_count,
            });
            cursor = cursor
                .checked_add(index_count)
                .ok_or_else(|| BitError::invalid(0, "face index cursor overflow"))?;
        }
    }
    Ok(out)
}

/// Computes each face's effective starting offset inside
/// `triangulated_indices`.
///
/// When `must_calculate_normals` is true, stored `start_triangulated` offsets
/// still assume normal indices were present; faces are therefore ordered by
/// stored `start_triangulated` and packed sequentially without normal slots.
pub(crate) fn compute_face_starts(tess: &Tess3d) -> Result<Vec<usize>, BitError> {
    let mut starts = Vec::new();
    starts
        .try_reserve_exact(tess.faces.len())
        .map_err(|_| BitError::invalid(0, "face starts allocation failed"))?;
    starts.extend((0..tess.faces.len()).map(|_| 0usize));
    if !tess.must_calculate_normals {
        for (slot, face) in starts.iter_mut().zip(&tess.faces) {
            *slot = usize::try_from(face.start_triangulated)
                .map_err(|_| BitError::invalid(0, "start_triangulated overflows usize"))?;
        }
        return Ok(starts);
    }
    let mut order: Vec<usize> = (0..tess.faces.len()).collect();
    order.sort_by_key(|&i| (tess.faces.get(i).map_or(0, |f| f.start_triangulated), i));
    let mut cursor: usize = 0;
    for fi in order {
        let Some(face) = tess.faces.get(fi) else {
            continue;
        };
        if let Some(slot) = starts.get_mut(fi) {
            *slot = cursor;
        }
        let tex_per = usize::try_from(face.number_of_textured_coordinate_indices)
            .map_err(|_| BitError::invalid(0, "texture index count overflows usize"))?;
        let prims = parse_face_primitives(
            face.used_entities_flag,
            &face.triangulated_data,
            0,
            false,
            tex_per,
        )?;
        for prim in prims {
            cursor = cursor
                .checked_add(prim.index_count)
                .ok_or_else(|| BitError::invalid(0, "adjusted face offset overflow"))?;
        }
    }
    Ok(starts)
}

/// Reads one `PRC_TYPE_TESS_Face` (`174`).
pub(crate) fn read_tess_face(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<TessFace, BitError> {
    let face_start = reader.bit_pos();
    expect_tag(reader, prc_type::TESS_FACE)?;
    let n_la = reader.read_length(1)?;
    let mut line_attributes = ctx.alloc_vec(n_la, "PRC face line attributes")?;
    for _ in 0..n_la {
        line_attributes.push(reader.read_u32()?);
    }
    let start_of_wire_data = reader.read_u32()?;
    let n_sw = reader.read_length(1)?;
    let mut sizes_wire = ctx.alloc_vec(n_sw, "PRC face wire sizes")?;
    for _ in 0..n_sw {
        sizes_wire.push(reader.read_u32()?);
    }
    let used_entities_flag = reader.read_u32()?;
    let start_triangulated = reader.read_u32()?;
    let n_tri = reader.read_length(1)?;
    let mut triangulated_data = ctx.alloc_vec(n_tri, "PRC face triangulated data")?;
    for _ in 0..n_tri {
        triangulated_data.push(reader.read_u32()?);
    }
    let number_of_textured_coordinate_indices = reader.read_u32()?;
    let has_vertex_colors = reader.read_bool()?;
    let vertex_colors = if has_vertex_colors {
        let count = face_point_reference_count(used_entities_flag, &triangulated_data, face_start)?;
        let (vc, _) = read_vertex_colors(reader, ctx, count, false)?;
        Some(vc)
    } else {
        None
    };
    let behavior = if line_attributes.is_empty() {
        None
    } else {
        Some(reader.read_u32()?)
    };
    ctx.eval_schema(reader, prc_type::TESS_FACE)?;
    Ok(TessFace {
        line_attributes,
        start_of_wire_data,
        sizes_wire,
        used_entities_flag,
        start_triangulated,
        triangulated_data,
        number_of_textured_coordinate_indices,
        vertex_colors,
        behavior,
    })
}

/// Reads one `PRC_TYPE_TESS_3D` (`172`).
pub(crate) fn read_tess_3d(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<Tess3d, BitError> {
    expect_tag(reader, prc_type::TESS_3D)?;
    let base = read_content_base_tess_data(reader, ctx)?;
    let has_faces = reader.read_bool()?;
    let has_loops = if ctx.authoring_version >= VERSION_HAS_LOOPS {
        reader.read_bool()?
    } else {
        false
    };
    let must_calculate_normals = if ctx.authoring_version >= VERSION_MUST_CALC_NORMALS {
        reader.read_bool()?
    } else {
        false
    };
    let normal_recalculation_flags = if must_calculate_normals {
        Some(reader.read_i8()?)
    } else {
        None
    };
    let crease_angle = if must_calculate_normals {
        Some(reader.read_double()?)
    } else {
        None
    };
    let n_norm = reader.read_length(2)?;
    let mut normal_coordinates = ctx.alloc_vec(n_norm, "PRC tessellation normals")?;
    for _ in 0..n_norm {
        normal_coordinates.push(reader.read_double()?);
    }
    let n_wire = reader.read_length(1)?;
    let mut wire_indices = ctx.alloc_vec(n_wire, "PRC tessellation wire indices")?;
    for _ in 0..n_wire {
        wire_indices.push(reader.read_u32()?);
    }
    let n_tri = reader.read_length(1)?;
    let mut triangulated_indices = ctx.alloc_vec(n_tri, "PRC tessellation triangle indices")?;
    for _ in 0..n_tri {
        triangulated_indices.push(reader.read_u32()?);
    }
    let n_faces = reader.read_length(9)?;
    let mut faces = ctx.alloc_vec(n_faces, "PRC tessellation faces")?;
    for _ in 0..n_faces {
        faces.push(read_tess_face(reader, ctx)?);
    }
    let n_tex = reader.read_length(2)?;
    let mut texture_coordinates = ctx.alloc_vec(n_tex, "PRC tessellation UVs")?;
    for _ in 0..n_tex {
        texture_coordinates.push(reader.read_double()?);
    }
    ctx.eval_schema(reader, prc_type::TESS_3D)?;
    Ok(Tess3d {
        base,
        has_faces,
        has_loops,
        must_calculate_normals,
        normal_recalculation_flags,
        crease_angle,
        normal_coordinates,
        wire_indices,
        triangulated_indices,
        faces,
        texture_coordinates,
    })
}
