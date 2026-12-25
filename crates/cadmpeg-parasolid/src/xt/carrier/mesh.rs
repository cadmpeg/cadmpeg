// SPDX-License-Identifier: Apache-2.0
//! Parasolid mesh surfaces.
//!
//! A MESH record states its facets through a PSM mesh: a position pool, a
//! triangle position-index pool, and an optional affine placement. The PSM mesh
//! is embedded in the transmit stream, or it is received from the `MESH FILE`
//! sequence that follows the stream. The reader resolves the linked nodes by
//! their schema field names and returns millimetre-space polygonal surfaces.
//! A PSM mesh with per-vertex normals whose normal indices repeat its position
//! indices also returns one placed normal per position.
//! Refusals carry the record offset and a fixed cause a host reports.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{ShadedVertex, Tessellation, TessellationId, TessellationMesh};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use super::linked;
use crate::records::primary::Node;
use crate::records::PrimaryRecords;

const MESH: u16 = 201;
const PSM_MESH: u16 = 189;
const VECTOR_COMB: u16 = 193;
const VECTOR_TOOTH: u16 = 192;
const INTEGER_COMB: u16 = 191;
const INTEGER_TOOTH: u16 = 190;
const TRANSFORM: u16 = 100;
const POINTER_LIS_BLOCK: u16 = 74;
const NULL_XMT: u32 = 1;
const DOUBLE_PRECISION: u8 = 1;
const VERTEX_NORMALS: u8 = 2;
const POSITION_COMPONENTS: usize = 3;
const TRIANGLE_INDICES: usize = 3;
const MILLIMETRES_PER_METRE: f64 = 1000.0;
/// The row-major identity rotation of an unplaced mesh.
const IDENTITY_ROTATION: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

pub(crate) const SOURCE_CHORDAL_DEFLECTION: f64 = 0.0;

pub(crate) struct MeshSurface {
    pub(crate) xmt: u32,
    pub(crate) pos: usize,
    pub(crate) vertices: Vec<FinitePoint3>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) normals: Option<Vec<FiniteVector3>>,
    pub(crate) received: bool,
}

pub(crate) struct ShadedMesh {
    pub(crate) surface: SurfaceId,
    pub(crate) id: TessellationId,
    pub(crate) vertices: Vec<FinitePoint3>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) normals: Vec<FiniteVector3>,
}

pub(crate) struct MeshRefusal {
    pub(crate) pos: usize,
    pub(crate) cause: &'static str,
}

#[derive(Default)]
pub(crate) struct Parsed {
    pub(crate) surfaces: Vec<MeshSurface>,
    pub(crate) refusals: Vec<MeshRefusal>,
}

struct Received<'a> {
    /// Framed nodes by encoded index.
    nodes: BTreeMap<u32, Node<'a>>,
    /// Encoded `PSM_MESH` indices; receive index `k` names entry `k - 1`.
    meshes: Vec<u32>,
}

impl<'a> Received<'a> {
    fn read(records: &'a PrimaryRecords<'a>) -> Option<Self> {
        let nodes: BTreeMap<u32, Node<'a>> =
            records.nodes().map(|node| (node.index(), node)).collect();
        let mut block = records
            .nodes()
            .next()
            .filter(|node| node.kind() == POINTER_LIS_BLOCK)?;
        let mut meshes = Vec::new();
        for _ in 0..nodes.len() {
            let count = usize::try_from(block.integer("n_entries")?).ok()?;
            let entries = block.pointer_list("entries")?;
            meshes.extend(entries.get(..count)?);
            match block.pointer("next_block")? {
                NULL_XMT => return Some(Self { nodes, meshes }),
                next => {
                    block = nodes
                        .get(&next)
                        .copied()
                        .filter(|node| node.kind() == POINTER_LIS_BLOCK)?;
                }
            }
        }
        None
    }
}

#[must_use]
pub(crate) fn parse(records: &PrimaryRecords<'_>, mesh_file: Option<&[u8]>) -> Parsed {
    if !records.nodes().any(|node| node.kind() == MESH) {
        return Parsed::default();
    }
    let nodes: BTreeMap<u32, Node<'_>> = records.nodes().map(|node| (node.index(), node)).collect();
    let mesh_records = mesh_file.and_then(|bytes| PrimaryRecords::read_mesh_file(bytes).ok()?);
    let received = mesh_records.as_ref().and_then(Received::read);
    let mut parsed = Parsed::default();
    for mesh in records.nodes().filter(|node| node.kind() == MESH) {
        match surface(&mesh, &nodes, received.as_ref()) {
            Ok(surface) => parsed.surfaces.push(surface),
            Err(cause) => parsed.refusals.push(MeshRefusal {
                pos: mesh.range().start,
                cause,
            }),
        }
    }
    parsed
}

pub(crate) fn tessellations(
    model: &Topology,
    shaded: Vec<ShadedMesh>,
) -> Result<Vec<Tessellation>, CodecError> {
    if shaded.is_empty() {
        return Ok(Vec::new());
    }
    let mut faces: BTreeMap<&SurfaceId, Vec<FaceId>> = BTreeMap::new();
    for face in &model.faces {
        faces
            .entry(&face.surface)
            .or_default()
            .push(face.id.clone());
    }
    let shells: BTreeMap<_, _> = model
        .shells
        .iter()
        .map(|shell| (&shell.id, &shell.region))
        .collect();
    let regions: BTreeMap<_, _> = model
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect();
    let shell_of: BTreeMap<_, _> = model
        .faces
        .iter()
        .map(|face| (&face.id, &face.shell))
        .collect();
    let mut tessellations = Vec::new();
    for mesh in shaded {
        let owners = faces.get(&mesh.surface).cloned().unwrap_or_default();
        let body = owners
            .first()
            .and_then(|face| shell_of.get(face))
            .and_then(|shell| shells.get(shell))
            .and_then(|region| regions.get(region))
            .map(|body| (*body).clone());
        let vertices = mesh
            .vertices
            .into_iter()
            .zip(mesh.normals)
            .map(|(position, normal)| ShadedVertex { position, normal })
            .collect();
        let tessellation = Tessellation::from_parts(
            mesh.id,
            TessellationMesh::ShadedList {
                vertices,
                triangles: mesh.triangles,
            },
            Vec::new(),
        )
        .map_err(|error| CodecError::malformed(format!("XT mesh tessellation: {error}")))?;
        let tessellation = match body {
            Some(body) => tessellation.with_of(cadmpeg_ir::tessellation::Meshed::Body {
                body,
                faces: owners,
            }),
            None => tessellation,
        };
        tessellations.push(tessellation);
    }
    Ok(tessellations)
}

fn surface(
    mesh: &Node<'_>,
    nodes: &BTreeMap<u32, Node<'_>>,
    received: Option<&Received<'_>>,
) -> Result<MeshSurface, &'static str> {
    let embedded = mesh.pointer("psm_imesh").filter(|index| *index != NULL_XMT);
    let (psm, pools) = match embedded {
        Some(index) => (
            linked(nodes, Some(index), PSM_MESH, "names a missing PSM mesh")?,
            nodes,
        ),
        None => {
            let receive_index = mesh
                .integer("rcv_index")
                .filter(|index| *index != 0)
                .ok_or("states no embedded PSM mesh and no receive index")?;
            let received = received.ok_or("states a receive index and no MESH FILE follows")?;
            let entry = usize::try_from(receive_index - 1)
                .ok()
                .and_then(|entry| received.meshes.get(entry).copied())
                .ok_or("states a receive index outside its MESH FILE")?;
            (
                linked(
                    &received.nodes,
                    Some(entry),
                    PSM_MESH,
                    "names a missing received PSM mesh",
                )?,
                &received.nodes,
            )
        }
    };
    if psm.byte("precision") != Some(DOUBLE_PRECISION) {
        return Err("states a mesh precision other than double");
    }
    let position_pool = linked(
        pools,
        psm.pointer("position_pool"),
        VECTOR_COMB,
        "names no position pool",
    )?;
    let position_indices = linked(
        pools,
        psm.pointer("position_indices"),
        INTEGER_COMB,
        "names no position indices",
    )?;
    let components = vector_pool(&position_pool, pools)?;
    let indices = integer_pool(&position_indices, pools)?;
    let placement = placement(mesh, nodes)?;
    let mut vertices = Vec::new();
    vertices
        .try_reserve_exact(components.len() / POSITION_COMPONENTS)
        .map_err(|_| "states more positions than memory admits")?;
    for point in components.chunks_exact(POSITION_COMPONENTS) {
        let placed = placement.apply([point[0], point[1], point[2]]);
        let vertex = FinitePoint3::new(Point3::new(
            placed[0] * MILLIMETRES_PER_METRE,
            placed[1] * MILLIMETRES_PER_METRE,
            placed[2] * MILLIMETRES_PER_METRE,
        ))
        .ok_or("states a non-finite position")?;
        vertices.push(vertex);
    }
    let vertex_count = u32::try_from(vertices.len()).map_err(|_| "states too many positions")?;
    let mut triangles = triangles(&indices, vertex_count)?;
    if placement.turns_triangles() {
        for [_, second, third] in &mut triangles {
            std::mem::swap(second, third);
        }
    }
    let normals = vertex_normals(&psm, pools, &indices, vertices.len(), &placement);
    Ok(MeshSurface {
        xmt: mesh.index(),
        pos: mesh.range().start,
        vertices,
        triangles,
        normals,
        received: embedded.is_none(),
    })
}

fn vertex_normals(
    psm: &Node<'_>,
    pools: &BTreeMap<u32, Node<'_>>,
    position_indices: &[u32],
    vertex_count: usize,
    placement: &Placement,
) -> Option<Vec<FiniteVector3>> {
    if psm.byte("normal_type")? != VERTEX_NORMALS {
        return None;
    }
    let pool = linked(
        pools,
        psm.pointer("normal_pool"),
        VECTOR_COMB,
        "names no normal pool",
    )
    .ok()?;
    let indices = linked(
        pools,
        psm.pointer("normal_indices"),
        INTEGER_COMB,
        "names no normal indices",
    )
    .ok()?;
    let components = vector_pool(&pool, pools).ok()?;
    if components.len() / POSITION_COMPONENTS != vertex_count
        || integer_pool(&indices, pools).ok()? != position_indices
    {
        return None;
    }
    components
        .chunks_exact(POSITION_COMPONENTS)
        .map(|normal| {
            let [x, y, z] = placement.orient([normal[0], normal[1], normal[2]]);
            FiniteVector3::new(Vector3::new(x, y, z))
        })
        .collect()
}

fn triangles(indices: &[u32], vertex_count: u32) -> Result<Vec<[u32; 3]>, &'static str> {
    if indices.is_empty() || !indices.len().is_multiple_of(TRIANGLE_INDICES) {
        return Err("states a position-index count that is not a whole number of triangles");
    }
    let mut triangles = Vec::new();
    triangles
        .try_reserve_exact(indices.len() / TRIANGLE_INDICES)
        .map_err(|_| "states more triangles than memory admits")?;
    for triangle in indices.chunks_exact(TRIANGLE_INDICES) {
        let mut corners = [0_u32; 3];
        for (corner, index) in corners.iter_mut().zip(triangle) {
            let index = index
                .checked_sub(1)
                .filter(|index| *index < vertex_count)
                .ok_or("states a position index outside its pool")?;
            *corner = index;
        }
        triangles.push(corners);
    }
    Ok(triangles)
}

fn vector_pool(comb: &Node<'_>, nodes: &BTreeMap<u32, Node<'_>>) -> Result<Vec<f64>, &'static str> {
    let count = comb
        .integer("n_vectors")
        .and_then(|count| usize::try_from(count).ok())
        .ok_or("states no position count")?;
    let mut values = Vec::new();
    for index in teeth(comb)? {
        let tooth = linked(
            nodes,
            Some(index),
            VECTOR_TOOTH,
            "names a missing vector tooth",
        )?;
        values.extend(
            tooth
                .reals("values")
                .ok_or("states a vector tooth without values")?,
        );
    }
    let needed = count
        .checked_mul(POSITION_COMPONENTS)
        .ok_or("states a position count that overflows")?;
    if values.len() < needed {
        return Err("states more positions than its teeth carry");
    }
    values.truncate(needed);
    Ok(values)
}

fn integer_pool(
    comb: &Node<'_>,
    nodes: &BTreeMap<u32, Node<'_>>,
) -> Result<Vec<u32>, &'static str> {
    let count = comb
        .integer("n_integers")
        .and_then(|count| usize::try_from(count).ok())
        .ok_or("states no index count")?;
    let mut values = Vec::new();
    for index in teeth(comb)? {
        let tooth = linked(
            nodes,
            Some(index),
            INTEGER_TOOTH,
            "names a missing integer tooth",
        )?;
        values.extend(
            tooth
                .integers("values")
                .ok_or("states an integer tooth without values")?,
        );
    }
    if values.len() < count {
        return Err("states more indices than its teeth carry");
    }
    values.truncate(count);
    Ok(values)
}

fn teeth(comb: &Node<'_>) -> Result<Vec<u32>, &'static str> {
    let mut teeth = comb.pointer_list("teeth").ok_or("states no tooth array")?;
    teeth.retain(|index| *index != NULL_XMT);
    Ok(teeth)
}

struct Placement {
    /// Row-major rotation matrix.
    rotation: [f64; 9],
    /// Translation in Parasolid metres.
    translation: [f64; 3],
    /// Uniform scale.
    scale: f64,
}

impl Placement {
    fn apply(&self, point: [f64; 3]) -> [f64; 3] {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.rotation;
        [
            self.scale * (m0 * point[0] + m1 * point[1] + m2 * point[2] + self.translation[0]),
            self.scale * (m3 * point[0] + m4 * point[1] + m5 * point[2] + self.translation[1]),
            self.scale * (m6 * point[0] + m7 * point[1] + m8 * point[2] + self.translation[2]),
        ]
    }

    /// Whether the placed corners of a triangle wind against its placed
    /// normal: `(s·R·a) × (s·R·b) = det(R) · s² · R·(a × b)`, and
    /// [`Self::orient`] places the normal as `sign(s) · R · n`.
    fn turns_triangles(&self) -> bool {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.rotation;
        let [x, y, z] = cadmpeg_ir::math::array::cross([m3, m4, m5], [m6, m7, m8]);
        (m0 * x + m1 * y + m2 * z) * self.scale.signum() < 0.0
    }

    /// Applies the placement to one normal: `sign(scale) · R · n`. An
    /// identity rotation under a positive scale keeps every component bit,
    /// the sign of a zero included.
    fn orient(&self, normal: [f64; 3]) -> [f64; 3] {
        if self.rotation == IDENTITY_ROTATION && self.scale > 0.0 {
            return normal;
        }
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.rotation;
        let sign = self.scale.signum();
        [
            sign * (m0 * normal[0] + m1 * normal[1] + m2 * normal[2]),
            sign * (m3 * normal[0] + m4 * normal[1] + m5 * normal[2]),
            sign * (m6 * normal[0] + m7 * normal[1] + m8 * normal[2]),
        ]
    }
}

fn placement(mesh: &Node<'_>, nodes: &BTreeMap<u32, Node<'_>>) -> Result<Placement, &'static str> {
    let Some(transform) = mesh.pointer("transform").filter(|index| *index != NULL_XMT) else {
        return Ok(Placement {
            rotation: IDENTITY_ROTATION,
            translation: [0.0; 3],
            scale: 1.0,
        });
    };
    let node = linked(
        nodes,
        Some(transform),
        TRANSFORM,
        "names a missing transform",
    )?;
    let rotation = node
        .real_array::<9>("rotation_matrix")
        .ok_or("states a transform without a rotation matrix")?;
    let translation = node
        .vector("translation_vector")
        .ok_or("states a transform without a translation")?;
    let scale = node
        .real("scale")
        .ok_or("states a transform without a scale")?;
    if !scale.is_finite() || scale == 0.0 {
        return Err("states a transform with a non-finite or zero scale");
    }
    Ok(Placement {
        rotation,
        translation,
        scale,
    })
}

#[cfg(test)]
mod tests;
