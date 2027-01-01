// SPDX-License-Identifier: Apache-2.0
//! Triangle meshes from plain (`172`) and compressed (`173`) tessellations.
//!
//! Both reduce to positions, triangles with a face number each, a normal per
//! corner, and optional texture coordinates and colours per corner.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, FaceId, TessellationId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{
    fan_indices, strip_indices, ColorAddressing, MeshColors, ShadedTriangle, ShadedVertex,
    StripSwap, Tessellation, TessellationMesh, TessellationTriangleGroup,
    TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::Color;

use crate::bits::BitError;
use crate::loss::PrcLossCode;
use crate::model::tess::{Tess3d, Tess3dCompressed, VertexColors};
use crate::read::tess::{
    compute_face_starts, decode_compressed_tess, parse_face_primitives, FacePrimitiveShape,
    FACE_WIRE_IS_CLOSING, FACE_WIRE_IS_NOT_DRAWN, MISSING_UV_INDEX,
};

use super::normals::compute_crease_normals;

/// Why one tessellation entry has no mesh.
#[derive(Debug)]
pub(crate) enum MeshError {
    Invalid(String),
    Limit(CodecError),
}

impl From<BitError> for MeshError {
    fn from(err: BitError) -> Self {
        match err {
            BitError::Limit(err) => Self::Limit(err),
            other => Self::Invalid(other.to_string()),
        }
    }
}

impl From<CodecError> for MeshError {
    fn from(err: CodecError) -> Self {
        Self::Limit(err)
    }
}

impl From<cadmpeg_ir::tessellation::TessellationError> for MeshError {
    fn from(err: cadmpeg_ir::tessellation::TessellationError) -> Self {
        Self::Invalid(err.to_string())
    }
}

fn invalid(detail: impl Into<String>) -> MeshError {
    MeshError::Invalid(detail.into())
}

/// White, for corners of a coloured mesh that the source leaves uncoloured.
const UNSTATED_COLOR: [u8; 4] = [255; 4];

/// A mesh before it has an identity. All lanes but `points` and `normals` are
/// per triangle.
#[derive(Debug, Default)]
pub(super) struct Built {
    points: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    faces: Vec<u32>,
    normals: Vec<[f64; 3]>,
    corner_normals: Vec<[u32; 3]>,
    /// One list of corner values per texture channel.
    uvs: Vec<Vec<[[f64; 2]; 3]>>,
    colors: Vec<[[u8; 4]; 3]>,
    /// Face boundary segments the source marks as drawn.
    edges: Vec<[u32; 2]>,
    face_count: usize,
    /// Whether the source states `face_count`. Without the statement, faces
    /// after the last face with a triangle are not counted.
    face_count_is_stated: bool,
}

impl Built {
    pub(super) fn face_count(&self) -> usize {
        self.face_count
    }

    pub(super) fn face_count_is_stated(&self) -> bool {
        self.face_count_is_stated
    }

    /// The IR mesh, with positions that no triangle or edge uses left out.
    pub(super) fn finish(
        mut self,
        id: TessellationId,
        link: Option<(BodyId, Vec<Option<FaceId>>)>,
    ) -> Result<Tessellation, MeshError> {
        self.drop_unused_points()?;
        let finite_point = |p: [f64; 3]| {
            FinitePoint3::new(Point3::new(p[0], p[1], p[2]))
                .ok_or_else(|| invalid("a vertex position is not finite"))
        };
        let normal = |index: u32| -> Result<FiniteVector3, MeshError> {
            let n = usize::try_from(index)
                .ok()
                .and_then(|i| self.normals.get(i))
                .ok_or_else(|| invalid("a normal index is out of range"))?;
            FiniteVector3::new(Vector3::new(n[0], n[1], n[2]))
                .ok_or_else(|| invalid("a normal is not finite"))
        };

        // One normal per vertex where the corners around each vertex agree.
        let mut at_vertex: Vec<Option<u32>> = vec![None; self.points.len()];
        let mut shared = true;
        for (triangle, normals) in self.triangles.iter().zip(&self.corner_normals) {
            for (&point, &n) in triangle.iter().zip(normals) {
                let Some(slot) = usize::try_from(point)
                    .ok()
                    .and_then(|i| at_vertex.get_mut(i))
                else {
                    return Err(invalid("a point index is out of range"));
                };
                match *slot {
                    Some(seen) if seen != n => shared = false,
                    _ => *slot = Some(n),
                }
            }
        }
        // Vertices that only an edge uses have no normal of their own.
        let shared = shared && at_vertex.iter().all(Option::is_some);

        let mesh = if shared {
            let mut vertices = Vec::with_capacity(self.points.len());
            for (&point, n) in self.points.iter().zip(&at_vertex) {
                vertices.push(ShadedVertex {
                    position: finite_point(point)?,
                    normal: normal(n.unwrap_or_default())?,
                });
            }
            TessellationMesh::ShadedList {
                vertices,
                triangles: std::mem::take(&mut self.triangles),
            }
        } else {
            let vertices = self
                .points
                .iter()
                .map(|&p| finite_point(p))
                .collect::<Result<Vec<_>, _>>()?;
            let mut triangles = Vec::with_capacity(self.triangles.len());
            for (&corners, n) in self.triangles.iter().zip(&self.corner_normals) {
                triangles.push(ShadedTriangle {
                    corners,
                    normals: [normal(n[0])?, normal(n[1])?, normal(n[2])?],
                });
            }
            TessellationMesh::CornerShadedList {
                vertices,
                triangles,
            }
        };

        let mut groups = BTreeMap::<u32, Vec<u32>>::new();
        for (ordinal, &face) in self.faces.iter().enumerate() {
            let ordinal = u32::try_from(ordinal).map_err(|_| invalid("too many triangles"))?;
            groups.entry(face).or_default().push(ordinal);
        }
        let (link, linked) = match link {
            Some((body, faces)) => {
                let present: Vec<FaceId> = faces.iter().flatten().cloned().collect();
                (Some((body, present)), faces)
            }
            None => (None, Vec::new()),
        };
        let groups = groups
            .into_iter()
            .map(|(face, triangles)| {
                let group = TessellationTriangleGroup::new(Some(format!("face:{face}")), triangles);
                match usize::try_from(face).ok().and_then(|i| linked.get(i)) {
                    Some(Some(id)) => group.with_face(id.clone()),
                    _ => group,
                }
            })
            .collect();

        for edge in &mut self.edges {
            edge.sort_unstable();
        }
        self.edges.sort_unstable();
        self.edges.dedup();
        let mut tess = Tessellation::from_parts(id, mesh, Vec::new())?
            .with_of(super::owner_of(link))
            .with_feature_edges(self.edges)?
            .with_triangle_groups(groups)?;

        let mut sets = Vec::with_capacity(self.uvs.len());
        for (channel, corners) in self.uvs.iter().enumerate() {
            let name = NonBlankString::new(format!("uv{channel}"))
                .ok_or_else(|| invalid("blank texture channel name"))?;
            let mut values = Vec::new();
            for &[u, v] in corners.iter().flatten() {
                values.push(
                    FinitePoint2::new(Point2::new(u, v))
                        .ok_or_else(|| invalid("a texture coordinate is not finite"))?,
                );
            }
            sets.push(TextureCoordinates {
                values,
                ..TextureCoordinates::new(name, TextureCoordinateAddressing::Corner)
            });
        }
        tess = tess.with_texture_coordinates(sets)?;

        if !self.colors.is_empty() {
            tess = tess.with_colors(Some(MeshColors {
                values: self
                    .colors
                    .iter()
                    .flatten()
                    .map(|&[r, g, b, a]| Color::from_rgba8(r, g, b, a))
                    .collect(),
                ..MeshColors::new(ColorAddressing::Corner)
            }))?;
        }
        Ok(tess)
    }

    fn drop_unused_points(&mut self) -> Result<(), MeshError> {
        const UNUSED: u32 = u32::MAX;
        let mut renamed = vec![UNUSED; self.points.len()];
        for &point in self
            .triangles
            .iter()
            .flatten()
            .chain(self.edges.iter().flatten())
        {
            let slot = usize::try_from(point)
                .ok()
                .and_then(|i| renamed.get_mut(i))
                .ok_or_else(|| invalid("a point index is out of range"))?;
            *slot = 0;
        }
        let mut kept = 0u32;
        let mut points = Vec::new();
        for (slot, &point) in renamed.iter_mut().zip(&self.points) {
            if *slot != UNUSED {
                *slot = kept;
                kept = kept
                    .checked_add(1)
                    .ok_or_else(|| invalid("too many points"))?;
                points.push(point);
            }
        }
        for point in self
            .triangles
            .iter_mut()
            .flatten()
            .chain(self.edges.iter_mut().flatten())
        {
            if let Some(&new) = usize::try_from(*point).ok().and_then(|i| renamed.get(i)) {
                *point = new;
            }
        }
        self.points = points;
        Ok(())
    }
}

fn add(a: usize, b: usize) -> Result<usize, MeshError> {
    a.checked_add(b)
        .ok_or_else(|| invalid("a mesh count overflows"))
}

fn triples(values: &[f64], scale: f64, what: &str) -> Result<Vec<[f64; 3]>, MeshError> {
    if !values.len().is_multiple_of(3) {
        return Err(invalid(format!("the {what} array does not hold triples")));
    }
    Ok(values
        .chunks_exact(3)
        .map(|v| [v[0] * scale, v[1] * scale, v[2] * scale])
        .collect())
}

/// The element an index into a flat array of `width`-long elements names.
fn element(index: Option<u32>, width: u32, count: usize) -> Result<u32, MeshError> {
    let index = index.ok_or_else(|| invalid("the index array ends early"))?;
    if !index.is_multiple_of(width) {
        return Err(invalid(format!("index {index} is not at an element start")));
    }
    let element = index
        .checked_div(width)
        .ok_or_else(|| invalid("an element has no width"))?;
    if usize::try_from(element).map_or(true, |e| e >= count) {
        return Err(invalid(format!(
            "index {index} is past the end of its array"
        )));
    }
    Ok(element)
}

/// The points of one primitive, with the other index lanes of its corners.
#[derive(Default)]
struct Corners {
    points: Vec<u32>,
    normals: Vec<u32>,
    uvs: Vec<Vec<[f64; 2]>>,
    colors: Vec<[u8; 4]>,
}

pub(super) fn plain(
    ctx: &DecodeContext<'_>,
    tess: &Tess3d,
    unit_mm: f64,
    owner: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Built>, MeshError> {
    let points = triples(&tess.base.coordinates, unit_mm, "coordinate")?;
    let stored = !tess.must_calculate_normals;
    let normals = triples(&tess.normal_coordinates, 1.0, "normal")?;
    if !tess.texture_coordinates.len().is_multiple_of(2) {
        return Err(invalid("the texture coordinate array does not hold pairs"));
    }
    let pairs: Vec<[f64; 2]> = tess
        .texture_coordinates
        .chunks_exact(2)
        .map(|v| [v[0], v[1]])
        .collect();
    let channels = tess
        .faces
        .iter()
        .map(|f| f.number_of_textured_coordinate_indices)
        .max()
        .unwrap_or(0);
    let channels = usize::try_from(channels).map_err(|_| invalid("too many texture channels"))?;
    // Every corner of a textured face spends one index per channel.
    if channels > tess.triangulated_indices.len() {
        return Err(invalid("more texture channels than indices"));
    }
    let colored = tess.faces.iter().any(|f| {
        f.vertex_colors
            .as_ref()
            .is_some_and(|c| !c.bytes.is_empty())
    });

    let mut built = Built {
        points,
        normals,
        face_count: tess.faces.len(),
        face_count_is_stated: true,
        uvs: ctx.alloc_filled(channels, Vec::new(), "PRC texture channels")?,
        ..Built::default()
    };
    let mut untextured = 0usize;
    let mut uncolored_faces = 0usize;
    let mut optimized = 0usize;
    let starts = compute_face_starts(tess)?;
    let index_at = |at: usize| tess.triangulated_indices.get(at).copied();
    let mut corner_total = 0usize;

    for (face_index, (face, &start)) in tess.faces.iter().zip(&starts).enumerate() {
        let face_number = u32::try_from(face_index).map_err(|_| invalid("too many faces"))?;
        let primitives = parse_face_primitives(
            face.used_entities_flag,
            &face.triangulated_data,
            start,
            stored,
            usize::try_from(face.number_of_textured_coordinate_indices)
                .map_err(|_| invalid("too many texture channels"))?,
        )?;
        let colors = face.vertex_colors.as_ref().and_then(rgba);
        if face.vertex_colors.as_ref().is_some_and(|c| c.is_optimized) {
            optimized = add(optimized, 1)?;
        }
        if colored && colors.is_none() {
            uncolored_faces = add(uncolored_faces, 1)?;
        }
        let mut color_at = 0usize;

        for primitive in primitives {
            // Faces may share indices, so the count of corners, not the index
            // array, bounds the work.
            corner_total = add(corner_total, primitive.point_count)?;
            ctx.charge_entities(u64_from_index(primitive.point_count), "PRC mesh corners")?;
            if add(primitive.start, primitive.index_count)? > tess.triangulated_indices.len() {
                return Err(invalid("a primitive runs past the index array"));
            }
            let shared = match primitive.shared_normal {
                Some(at) => Some(element(index_at(at), 3, built.normals.len())?),
                None => None,
            };
            let mut corners = Corners::default();
            for k in 0..primitive.point_count {
                // Inside the primitive's span, which was checked above.
                let mut at = k
                    .checked_mul(primitive.stride)
                    .and_then(|step| primitive.first_point.checked_add(step))
                    .ok_or_else(|| invalid("a primitive runs past the index array"))?;
                if primitive.normal_per_point {
                    corners
                        .normals
                        .push(element(index_at(at), 3, built.normals.len())?);
                    at = add(at, 1)?;
                } else if let Some(shared) = shared {
                    corners.normals.push(shared);
                }
                let mut uvs = Vec::with_capacity(primitive.texture_indices);
                for _ in 0..primitive.texture_indices {
                    let index = index_at(at);
                    // A negative index states that the corner has no value.
                    if index.is_some_and(|i| i & 0x8000_0000 != 0) {
                        untextured = add(untextured, 1)?;
                        uvs.push([0.0, 0.0]);
                    } else {
                        let pair = element(index, 2, pairs.len())?;
                        uvs.push(
                            usize::try_from(pair)
                                .ok()
                                .and_then(|p| pairs.get(p))
                                .copied()
                                .unwrap_or_default(),
                        );
                    }
                    at = add(at, 1)?;
                }
                corners.uvs.push(uvs);
                corners
                    .points
                    .push(element(index_at(at), 3, built.points.len())?);
                if colored {
                    let color = match &colors {
                        Some(colors) => *colors
                            .get(color_at)
                            .ok_or_else(|| invalid("fewer vertex colours than corners"))?,
                        None => UNSTATED_COLOR,
                    };
                    corners.colors.push(color);
                    color_at = add(color_at, 1)?;
                }
            }

            // One triangle is the fan of its three corners.
            let strip = matches!(primitive.shape, FacePrimitiveShape::Strip);
            let rim = 0..add(primitive.triangle_count(), 2)?;
            let triangles = strip
                .then(|| strip_indices(rim.clone(), StripSwap::Leading))
                .into_iter()
                .flatten()
                .chain((!strip).then(|| fan_indices(rim)).into_iter().flatten());
            for (t, picks) in triangles.enumerate() {
                let pick = |values: &[u32], i: usize| {
                    values
                        .get(i)
                        .copied()
                        .ok_or_else(|| invalid("a primitive has too few corners"))
                };
                let triangle = [
                    pick(&corners.points, picks[0])?,
                    pick(&corners.points, picks[1])?,
                    pick(&corners.points, picks[2])?,
                ];
                built.triangles.push(triangle);
                built.faces.push(face_number);
                if stored {
                    let at = if primitive.normal_per_triangle {
                        [t; 3]
                    } else {
                        picks
                    };
                    built.corner_normals.push([
                        pick(&corners.normals, at[0])?,
                        pick(&corners.normals, at[1])?,
                        pick(&corners.normals, at[2])?,
                    ]);
                }
                for (channel, lane) in built.uvs.iter_mut().enumerate() {
                    lane.push(picks.map(|i| {
                        corners
                            .uvs
                            .get(i)
                            .and_then(|uvs| uvs.get(channel))
                            .copied()
                            .unwrap_or_default()
                    }));
                }
                if colored {
                    built.colors.push(
                        picks.map(|i| corners.colors.get(i).copied().unwrap_or(UNSTATED_COLOR)),
                    );
                }
            }
        }

        face_edges(tess, face, built.points.len(), &mut built.edges)?;
    }

    if built.triangles.is_empty() {
        return Ok(None);
    }
    if !stored {
        let crease = tess.crease_angle.unwrap_or(0.0);
        let computed = compute_crease_normals(&built.points, &built.triangles, crease);
        built.normals = computed.normals;
        built.corner_normals = computed.corner_normals;
    }
    if untextured > 0 {
        losses.push(PrcLossCode::TessellationTextureIncomplete.note(format!(
            "{owner}: {untextured} corners have no texture coordinate and are written as (0, 0)"
        )));
    }
    if optimized > 0 {
        losses.push(
            PrcLossCode::TessellationVertexColorsUnsupported.note(format!(
                "{owner}: {optimized} faces use the reserved optimized colour form"
            )),
        );
    }
    if uncolored_faces > 0 {
        losses.push(
            PrcLossCode::TessellationVertexColorsUnsupported.note(format!(
                "{owner}: {uncolored_faces} faces of a mesh with vertex colours have none and are \
             written white"
            )),
        );
    }
    Ok(Some(built))
}

/// Adds the drawn boundary segments of one face. Each size word counts the
/// points of one polyline, read from `wire_indices` at the face's offset. The
/// closing flag marks the polyline that ends a loop; it adds no segment.
fn face_edges(
    tess: &Tess3d,
    face: &crate::model::tess::TessFace,
    point_count: usize,
    edges: &mut Vec<[u32; 2]>,
) -> Result<(), MeshError> {
    let mut at = usize::try_from(face.start_of_wire_data)
        .map_err(|_| invalid("the wire offset is out of range"))?;
    for &word in &face.sizes_wire {
        let count = usize::try_from(word & !(FACE_WIRE_IS_NOT_DRAWN | FACE_WIRE_IS_CLOSING))
            .map_err(|_| invalid("a wire size is out of range"))?;
        let end = at
            .checked_add(count)
            .ok_or_else(|| invalid("a wire size is out of range"))?;
        let indices = tess
            .wire_indices
            .get(at..end)
            .ok_or_else(|| invalid("a face wire runs past the wire indices"))?;
        at = end;
        if word & FACE_WIRE_IS_NOT_DRAWN != 0 {
            continue;
        }
        let points = indices
            .iter()
            .map(|&i| element(Some(i), 3, point_count))
            .collect::<Result<Vec<_>, _>>()?;
        for pair in points.windows(2) {
            if pair[0] != pair[1] {
                edges.push([pair[0], pair[1]]);
            }
        }
    }
    Ok(())
}

/// The colour of each corner, in the order the primitives visit them.
fn rgba(colors: &VertexColors) -> Option<Vec<[u8; 4]>> {
    let width = if colors.is_rgba { 4 } else { 3 };
    if colors.bytes.is_empty() {
        return None;
    }
    Some(
        colors
            .bytes
            .chunks_exact(width)
            .map(|c| [c[0], c[1], c[2], c.get(3).copied().unwrap_or(255)])
            .collect(),
    )
}

pub(super) fn compressed(
    ctx: &DecodeContext<'_>,
    tess: &Tess3dCompressed,
    unit_mm: f64,
    owner: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Built>, MeshError> {
    ctx.charge_entities(
        u64_from_index(tess.triangle_faces.len()),
        "PRC compressed mesh triangles",
    )?;
    let geometry = decode_compressed_tess(tess)?;
    if geometry.triangles.is_empty() {
        return Ok(None);
    }
    let points: Vec<[f64; 3]> = geometry
        .points
        .iter()
        .map(|p| p.map(|v| v * unit_mm))
        .collect();
    let (normals, corner_normals) = if tess.must_recalculate_normals {
        let crease = tess.crease_angle.unwrap_or(0.0);
        let computed = compute_crease_normals(&points, &geometry.triangles, crease);
        (computed.normals, computed.corner_normals)
    } else {
        (geometry.normals, geometry.corner_normals)
    };
    let uvs = if geometry.corner_uvs.is_empty() {
        Vec::new()
    } else {
        vec![geometry
            .corner_uvs
            .iter()
            .map(|corners| {
                corners.map(|index| {
                    if index == MISSING_UV_INDEX {
                        return [0.0, 0.0];
                    }
                    usize::try_from(index)
                        .ok()
                        .and_then(|i| geometry.uvs.get(i))
                        .copied()
                        .unwrap_or_default()
                })
            })
            .collect()]
    };
    if geometry.texture_incomplete {
        losses.push(PrcLossCode::TessellationTextureIncomplete.note(format!(
            "{owner}: the texture bit stream ends early and the remaining corners are untextured"
        )));
    }
    if geometry.colors_dropped {
        losses.push(
            PrcLossCode::TessellationVertexColorsUnsupported.note(format!(
                "{owner}: the point colour array does not match the coloured corners"
            )),
        );
    }
    let face_count = match geometry.face_of_triangle.iter().max() {
        Some(&last) => add(
            usize::try_from(last).map_err(|_| invalid("too many faces"))?,
            1,
        )?,
        None => 0,
    };
    Ok(Some(Built {
        points,
        triangles: geometry.triangles,
        faces: geometry.face_of_triangle,
        normals,
        corner_normals,
        uvs,
        colors: geometry.corner_colors,
        edges: Vec::new(),
        face_count,
        face_count_is_stated: false,
    }))
}
