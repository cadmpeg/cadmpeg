// SPDX-License-Identifier: Apache-2.0
//! Tangent continuity of the loop edges of preceding support faces.

use std::collections::BTreeSet;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::HistoricalFaceSurface;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::math::{Point3, Vector3};

use super::selection::EdgeContextIndex;
use super::topology_cache::TopologyQueryCache;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalFaceSupportContext;

const EPS_HISTORY_EDGE_TANGENT_NORMAL_SINE: f64 = 1.0e-9;

#[derive(Debug, Default, PartialEq)]
pub(super) struct BoundaryEdgeContinuities {
    pub(super) tangent: Vec<i64>,
    pub(super) undetermined: Vec<i64>,
}

pub(super) fn support_boundary_edge_continuities<'a, 'b>(
    contexts: impl IntoIterator<Item = &'b DesignHistoricalFaceSupportContext>,
    topology: &'a AsmHistoricalTopology,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Result<BoundaryEdgeContinuities, ResourceLimit> {
    let edges = contexts
        .into_iter()
        .flat_map(|context| &context.preceding_face_boundaries)
        .flat_map(|boundary| &boundary.loops)
        .flat_map(|loop_| loop_.boundary.coedges().map(|row| row.edge_slot))
        .collect::<BTreeSet<_>>();
    let mut continuities = BoundaryEdgeContinuities::default();
    if edges.is_empty() {
        return Ok(continuities);
    }
    let edge_contexts = topology_queries
        .edge_contexts
        .get(topology, EdgeContextIndex::new);
    let mut edge_samples: FastMap<i64, Option<Point3>> = FastMap::default();
    for sample in &topology.edge_samples {
        cadmpeg_core::collections::insert_consistent(
            &mut edge_samples,
            sample.edge,
            sample.interior,
        );
    }
    let mut face_samples: FastMap<i64, Option<&HistoricalFaceSurface>> = FastMap::default();
    for sample in &topology.face_samples {
        cadmpeg_core::collections::insert_consistent(
            &mut face_samples,
            sample.face,
            &sample.surface,
        );
    }
    let face_normal = |face: i64, point: Point3| -> Result<Option<Vector3>, ResourceLimit> {
        let Some(surface) = face_samples.get(&face).copied().flatten() else {
            return Ok(None);
        };
        if matches!(surface, HistoricalFaceSurface::Nurbs(_)) {
            return Ok(None);
        }
        let geometry = surface.to_solved();
        let Some(parameters) =
            cadmpeg_ir::eval::analytic_surface_parameters_solved(&geometry, point)
        else {
            return Ok(None);
        };
        let parameters = parameters.get();
        let Some(partials) = finite_or_refusal(cadmpeg_ir::eval::surface_partials(
            EvaluationAdmission::Standard,
            &geometry,
            parameters.u,
            parameters.v,
        ))?
        else {
            return Ok(None);
        };
        let partials = partials.into_raw();
        Ok(partials.du.cross(partials.dv).unit())
    };
    for edge in edges {
        let tangent = (|| -> Result<Option<bool>, ResourceLimit> {
            let Some((first_face, second_face)) = edge_contexts.incident_face_pair(edge) else {
                return Ok(None);
            };
            let Some(point) = edge_samples.get(&edge).copied().flatten() else {
                return Ok(None);
            };
            let (Some(first), Some(second)) = (
                face_normal(first_face, point)?,
                face_normal(second_face, point)?,
            ) else {
                return Ok(None);
            };
            Ok(Some(
                first.cross(second).norm() <= EPS_HISTORY_EDGE_TANGENT_NORMAL_SINE,
            ))
        })()?;
        match tangent {
            Some(true) => continuities.tangent.push(edge),
            Some(false) => {}
            None => continuities.undetermined.push(edge),
        }
    }
    Ok(continuities)
}

#[cfg(test)]
mod tests;
