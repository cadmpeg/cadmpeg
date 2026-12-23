// SPDX-License-Identifier: Apache-2.0
//! Stored surfaces of the faces that name a freeform carrier by its tag.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::Sense;

use super::analytic::{normal_of, CARRIER_TOL};
use super::{area_vector, dot, point_run_id, PointRunModel, Triangle};
use crate::families::standard::records::StandardSurfaceRecord;
use crate::surface_distance::{on_surface, vertex_rounding};

/// A face without a surface.
#[derive(Clone)]
pub(in crate::families::standard) struct FreeformFace {
    /// The ordinal of the face in the model.
    pub(super) ordinal: usize,
    pub(super) record: StandardSurfaceRecord,
    pub(super) triangles: Vec<Triangle>,
    pub(super) sag: f64,
}

impl PointRunModel {
    /// The surface records of the faces without a surface.
    pub(in crate::families::standard) fn freeform_records(&self) -> Vec<StandardSurfaceRecord> {
        self.freeform.iter().map(|face| face.record).collect()
    }

    /// Give each freeform face the surface that its tag names, when that
    /// surface holds every vertex of the display triangles of the face.
    pub(in crate::families::standard) fn bind_freeform(
        &mut self,
        ctx: &DecodeContext<'_>,
        surfaces: &HashMap<u32, SurfaceGeometry>,
    ) -> Result<(), CodecError> {
        let geometry = &mut self.ir.geometry;
        let mut surface_of = HashMap::new();
        for surface in &mut geometry.surfaces {
            surface_of.insert(surface.id.clone(), &mut surface.geometry);
        }
        let mut sense_of = HashMap::new();
        for item in &mut geometry.faces {
            sense_of.insert(item.id.clone(), &mut item.sense);
        }
        let mut unbound = Vec::new();
        for face in std::mem::take(&mut self.freeform) {
            let StandardSurfaceRecord::Freeform { tag, .. } = face.record else {
                continue;
            };
            let bound = match surfaces.get(&tag) {
                Some(geometry) => orientation(ctx, geometry, &face)?.map(|area| (geometry, area)),
                None => None,
            };
            let Some((geometry, area)) = bound else {
                unbound.push(face);
                continue;
            };
            let surface_id = point_run_id::<SurfaceId>("surface", face.ordinal)?;
            if let Some(surface) = surface_of.get_mut(&surface_id) {
                **surface = geometry.clone();
            }
            let face_id = point_run_id::<FaceId>("face", face.ordinal)?;
            if let Some(sense) = sense_of.get_mut(&face_id) {
                **sense = if area > 0.0 {
                    Sense::Forward
                } else {
                    Sense::Reversed
                };
            }
        }
        self.freeform = unbound;
        Ok(())
    }
}

/// The triangle area that agrees with the normal of `geometry`, less the area
/// that opposes it, or `None` when a triangle corner leaves the surface.
fn orientation(
    ctx: &DecodeContext<'_>,
    geometry: &SurfaceGeometry,
    face: &FreeformFace,
) -> Result<Option<f64>, CodecError> {
    let allowance = CARRIER_TOL.max(face.sag);
    let Some(solved) = geometry.solved() else {
        return Ok(None);
    };
    let mut parameters: Option<Point2> = None;
    let mut held = HashMap::<[u64; 3], Option<Point2>>::new();
    let mut agreement = 0.0;
    for triangle in &face.triangles {
        for corner in triangle {
            let key = corner.map(f64::to_bits);
            if let Some(at) = held.get(&key) {
                parameters = *at;
                continue;
            }
            let point = Point3::new(corner[0], corner[1], corner[2]);
            let allowance = allowance + vertex_rounding(point);
            if !on_surface(ctx, solved, point, allowance, &mut parameters)? {
                return Ok(None);
            }
            held.insert(key, parameters);
        }
        let normal = match (geometry.solved(), parameters) {
            (Some(SolvedSurfaceGeometry::Nurbs(nurbs)), Some(at)) => {
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_surface_partials(
                    ctx, nurbs, at.u, at.v,
                ))?
                .map(|partials| {
                    let raw = partials.into_raw();
                    let normal = raw.du.cross(raw.dv);
                    [normal.x, normal.y, normal.z]
                })
            }
            _ => normal_of(triangle[2], geometry),
        };
        if let Some(normal) = normal {
            agreement += dot(area_vector(triangle), normal);
        }
    }
    Ok((agreement != 0.0 && agreement.is_finite()).then_some(agreement))
}

#[cfg(test)]
mod tests;
