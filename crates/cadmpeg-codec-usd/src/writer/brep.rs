// SPDX-License-Identifier: Apache-2.0
//! The mesh of a B-rep body with no tessellation of its own.

use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Body;

use cadmpeg_tessellate::{FaceBatch, FaceMesh, Refusal};

pub(super) type FaceMeshes = std::collections::BTreeMap<FaceId, Result<FaceMesh, Refusal>>;

const MESHES_PER_WORKER: usize = 8;

pub(super) fn pcurve_options(
    index: &ModelIndex<'_>,
    display: cadmpeg_tessellate::Options,
) -> cadmpeg_tessellate::Options {
    cadmpeg_tessellate::Options {
        pcurve_tolerance: Some(index.ir().tolerances.linear.get() / 2.0),
        ..display
    }
}

pub(super) type FaceTriangles = (FaceId, std::ops::Range<usize>);

#[derive(Debug, Default)]
pub(super) struct FaceFaults {
    pub(super) unmeshed: Vec<String>,
    pub(super) refusal: Option<cadmpeg_core::decode::ResourceLimit>,
    pub(super) coarse: Vec<String>,
    pub(super) fallback_normals: Vec<String>,
    pub(super) sense_reversed: Vec<String>,
}

pub(super) fn mesh(
    body: &Body,
    faces: &[&FaceId],
    tessellator: &mut FaceBatch<'_, '_>,
    mut meshed: FaceMeshes,
) -> (Option<(Tessellation, Vec<FaceTriangles>)>, FaceFaults) {
    let mut ranges = Vec::new();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut triangles = Vec::new();
    let mut faults = FaceFaults::default();
    let mut renumbered = Vec::new();
    let mut kept = std::collections::BTreeSet::new();
    let batch = MESHES_PER_WORKER * cadmpeg_core::parallelism();
    let mut fresh = Vec::new().into_iter();
    for (at, face) in faces.iter().enumerate() {
        if at % batch == 0 {
            let missing: Vec<&FaceId> = faces[at..]
                .iter()
                .take(batch)
                .copied()
                .filter(|face| !(meshed.contains_key(*face) && kept.insert(*face)))
                .collect();
            fresh = tessellator.faces(&missing).into_iter();
        }
        let Some(tessellated) = meshed.remove(*face).or_else(|| fresh.next()) else {
            continue;
        };
        let mesh = match tessellated {
            Ok(mesh) => mesh,
            Err(refusal) => {
                faults.unmeshed.push(format!("{face}: {refusal}"));
                continue;
            }
        };
        if mesh.refinement_exhausted {
            faults.coarse.push(face.to_string());
        }
        if mesh.fallback_normals {
            faults.fallback_normals.push(face.to_string());
        }
        if mesh.sense_reversed {
            faults.sense_reversed.push(face.to_string());
        }
        let first = triangles.len();
        renumbered.clear();
        renumbered.resize(mesh.positions.len(), None);
        for corners in &mesh.triangles {
            let mut triangle = [0_u32; 3];
            for (slot, corner) in triangle.iter_mut().zip(corners) {
                if let Some(index) = renumbered[*corner] {
                    *slot = index;
                    continue;
                }
                let Ok(index) = u32::try_from(positions.len()) else {
                    faults
                        .unmeshed
                        .push(format!("{face}: the mesh exceeds the u32 index range"));
                    return (None, faults);
                };
                renumbered[*corner] = Some(index);
                positions.push(mesh.positions[*corner]);
                normals.push(mesh.normals[*corner]);
                *slot = index;
            }
            triangles.push(triangle);
        }
        if triangles.len() > first {
            ranges.push(((*face).clone(), first..triangles.len()));
        }
    }
    if triangles.is_empty() {
        return (None, faults);
    }
    let tessellation = TessellationMesh::from_list_lanes(positions, triangles, Some(normals))
        .map_err(|error| error.to_string())
        .and_then(|lanes| {
            Tessellation::new(
                crate::ids::tessellation(body.id.as_str()),
                lanes,
                Vec::new(),
            )
            .map_err(|error| error.to_string())
        });
    match tessellation {
        Ok(tessellation) => (
            Some((
                tessellation.with_of(cadmpeg_ir::tessellation::Meshed::Body {
                    body: body.id.clone(),
                    faces: Vec::new(),
                }),
                ranges,
            )),
            faults,
        ),
        Err(reason) => {
            faults.unmeshed.push(format!("{}: {reason}", body.id));
            (None, faults)
        }
    }
}

#[cfg(test)]
mod tests;
