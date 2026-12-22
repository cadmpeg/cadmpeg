// SPDX-License-Identifier: Apache-2.0
//! Mesh bodies of the transmit writer.
//!
//! An XT BODY holds its topology in regions, and a mesh surface is a MESH
//! record that a FACE names. [`mesh_bodies`] states each body that has no
//! region and that a tessellation names as one region, one shell, and one
//! loopless face per tessellation on a polygonal surface with the
//! tessellation's vertices and triangles. The tessellation then names that
//! face, so the transmit writer states its per-vertex normals in the MESH
//! record. The body states the kind that its faces give a reader: solid when
//! every mesh is a closed triangle set, and sheet otherwise.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationId, TessellationMesh};
use cadmpeg_ir::topology::{BodyKind, Face, FaceLoops, Region, Sense, Shell};

/// The chordal deflection of a stated mesh surface: a MESH record states its
/// facets without a deviation.
const MESH_CHORDAL_DEFLECTION: f64 = 0.0;

/// The identity namespace of the records a mesh body adds.
const IDENTITY_PREFIX: &str = "xt:mesh-body";

/// A tessellation property that a MESH record does not state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MeshDetail {
    /// Shading normals per triangle corner.
    CornerNormals,
    /// The partition of the vertices into triangle strips.
    Strips,
    /// The source chordal deflection.
    ChordalDeflection,
    /// The native source-object association.
    SourceObject,
    /// Undirected feature edges.
    FeatureEdges,
    /// Source face or region groups of the triangles.
    TriangleGroups,
    /// Texture assignments to triangles.
    TextureAssignments,
    /// Texture-coordinate sets.
    TextureCoordinates,
    /// Additional per-vertex or per-facet data channels.
    Channels,
}

impl MeshDetail {
    /// The property name a report states.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::CornerNormals => "corner normals",
            Self::Strips => "strip partition",
            Self::ChordalDeflection => "chordal deflection",
            Self::SourceObject => "source object",
            Self::FeatureEdges => "feature edges",
            Self::TriangleGroups => "triangle groups",
            Self::TextureAssignments => "texture assignments",
            Self::TextureCoordinates => "texture coordinates",
            Self::Channels => "channels",
        }
    }
}

/// A mesh body whose stated kind differs from its source kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestatedBodyKind {
    /// The body.
    pub(crate) body: BodyId,
    /// The kind of the source body.
    pub source: BodyKind,
    /// The kind the stream states.
    pub stated: BodyKind,
}

/// The model with its mesh bodies stated as faces.
pub struct MeshBodies<'a> {
    /// The model to write.
    pub ir: Cow<'a, CadIr>,
    /// The properties of each stated tessellation that the MESH record does
    /// not state.
    pub unstated: BTreeMap<MeshDetail, Vec<TessellationId>>,
    /// The stated tessellations whose triangle set is open or non-manifold:
    /// some triangle side does not join exactly two triangles. Each is a
    /// loopless face.
    pub open: Vec<TessellationId>,
    /// The mesh bodies whose stated kind differs from the source kind.
    pub restated_kinds: Vec<RestatedBodyKind>,
}

/// State each region-free body that a tessellation names as a mesh body.
///
/// A tessellation is stated when it names such a body, names no face, and has
/// at least three vertices and one triangle.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when an added identity or polygonal
/// surface is not admissible.
pub fn mesh_bodies(ir: &CadIr) -> Result<MeshBodies<'_>, CodecError> {
    let region_owners: BTreeSet<&BodyId> = ir
        .geometry
        .regions
        .iter()
        .map(|region| &region.body)
        .collect();
    let region_free: BTreeSet<&BodyId> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !region_owners.contains(&body.id))
        .map(|body| &body.id)
        .collect();
    let stated_indices: Vec<usize> = ir
        .model
        .tessellations
        .iter()
        .enumerate()
        .filter(|(_, tessellation)| {
            matches!(&tessellation.of, Meshed::Body { body, faces }
                if region_free.contains(body) && faces.is_empty())
                && tessellation.vertex_count() >= 3
                && tessellation.triangle_count() > 0
        })
        .map(|(index, _)| index)
        .collect();
    if stated_indices.is_empty() {
        return Ok(MeshBodies {
            ir: Cow::Borrowed(ir),
            unstated: BTreeMap::new(),
            open: Vec::new(),
            restated_kinds: Vec::new(),
        });
    }
    let mut owned = ir.clone();
    let mut shells: BTreeMap<BodyId, (ShellId, Vec<FaceId>)> = BTreeMap::new();
    let mut unstated: BTreeMap<MeshDetail, Vec<TessellationId>> = BTreeMap::new();
    let mut open = Vec::new();
    let mut open_bodies: BTreeSet<BodyId> = BTreeSet::new();
    for (ordinal, index) in stated_indices.into_iter().enumerate() {
        let tessellation = &owned.model.tessellations[index];
        let Meshed::Body { body, .. } = &tessellation.of else {
            continue;
        };
        let body = body.clone();
        for detail in unstated_details(tessellation) {
            unstated
                .entry(detail)
                .or_default()
                .push(tessellation.id.clone());
        }
        let surface_id: SurfaceId = identity("surf", ordinal)?;
        let face_id: FaceId = identity("face", ordinal)?;
        let polygonal = PolygonalSurface::new(
            tessellation
                .vertices()
                .iter()
                .map(|vertex| vertex.get())
                .collect(),
            tessellation.triangles(),
            MESH_CHORDAL_DEFLECTION,
        )
        .map_err(|error| CodecError::malformed(format!("XT mesh body surface: {error}")))?;
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal));
        if !crate::xt::project::closed_surface(&geometry) {
            open.push(tessellation.id.clone());
            open_bodies.insert(body.clone());
        }
        let shell_count = shells.len();
        let (shell_id, faces) = match shells.entry(body.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert((identity("shell", shell_count)?, Vec::new()))
            }
        };
        faces.push(face_id.clone());
        owned.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry,
            source_object: None,
        });
        owned.geometry.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: face_id.clone(),
            shell: shell_id.clone(),
            surface: surface_id,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        let tessellation = owned.model.tessellations[index].clone();
        owned.model.tessellations[index] = tessellation.with_of(Meshed::Body {
            body: body.clone(),
            faces: vec![face_id],
        });
    }
    let mut restated_kinds = Vec::new();
    for (ordinal, (body, (shell_id, faces))) in shells.into_iter().enumerate() {
        let region_id: RegionId = identity("region", ordinal)?;
        if faces.is_empty() {
            return Err(CodecError::malformed(
                "XT mesh body shell: body selection set must not be empty",
            ));
        }
        owned
            .geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        owned
            .geometry
            .regions
            .push(Region::new(region_id, body.clone(), vec![shell_id]));
        if let Some(owner) = owned
            .geometry
            .bodies
            .iter_mut()
            .find(|item| item.id == body)
        {
            let stated = if open_bodies.contains(&body) {
                BodyKind::Sheet
            } else {
                BodyKind::Solid
            };
            if owner.kind != stated {
                restated_kinds.push(RestatedBodyKind {
                    body: body.clone(),
                    source: owner.kind,
                    stated,
                });
                owner.kind = stated;
            }
        }
    }
    Ok(MeshBodies {
        ir: Cow::Owned(owned),
        unstated,
        open,
        restated_kinds,
    })
}

/// One identity of the records a mesh body adds.
fn identity<T: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>>(
    kind: &str,
    ordinal: usize,
) -> Result<T, CodecError> {
    T::try_from(format!("{IDENTITY_PREFIX}:{kind}#{ordinal}")).map_err(CodecError::malformed)
}

/// The properties of `tessellation` that a MESH record does not state.
fn unstated_details(tessellation: &Tessellation) -> Vec<MeshDetail> {
    let mut details = Vec::new();
    match tessellation.mesh() {
        TessellationMesh::CornerShadedList { .. } => details.push(MeshDetail::CornerNormals),
        TessellationMesh::Strips { .. } | TessellationMesh::ShadedStrips { .. } => {
            details.push(MeshDetail::Strips);
        }
        TessellationMesh::List { .. } | TessellationMesh::ShadedList { .. } => {}
    }
    let present = [
        (
            tessellation.chordal_deflection().is_some(),
            MeshDetail::ChordalDeflection,
        ),
        (
            tessellation.source_object.is_some(),
            MeshDetail::SourceObject,
        ),
        (
            !tessellation.feature_edges().is_empty(),
            MeshDetail::FeatureEdges,
        ),
        (
            !tessellation.triangle_groups().is_empty(),
            MeshDetail::TriangleGroups,
        ),
        (
            !tessellation.texture_assignments().is_empty(),
            MeshDetail::TextureAssignments,
        ),
        (
            !tessellation.texture_coordinates().is_empty(),
            MeshDetail::TextureCoordinates,
        ),
        (!tessellation.channels().is_empty(), MeshDetail::Channels),
    ];
    details.extend(
        present
            .into_iter()
            .filter(|(present, _)| *present)
            .map(|(_, detail)| detail),
    );
    details
}

#[cfg(test)]
mod tests;
