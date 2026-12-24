// SPDX-License-Identifier: Apache-2.0
//! Vertex-layer transfer: endpoint gate residuals and the point/vertex emit
//! pass.

use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{PointId, VertexId};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::{Point, Vertex};
use cadmpeg_ir::units::COINCIDENCE_TOLERANCE;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::super::graph::{edge_pcurve_parameters, B5Graph};
use super::edges::SupportLifts;
use super::{B5SupportPlan, SurfacePlan, TransferPlan};
use crate::assemble::cgm_source;
use crate::math::distance;

const EPS_VERTEX_RESIDUAL_INCREMENT: f64 = 1.0e-9;

/// The largest distance of each vertex of an edge of `supports` from the
/// lifted ends of its edges' supports and from the graph's own lifted ends,
/// keyed by combined vertex index. The support gates read it as their radius.
pub(super) fn endpoint_gate_residuals(
    lifts: &SupportLifts<'_, '_>,
    graph: &B5Graph,
    supports: &B5SupportPlan,
) -> Result<BTreeMap<usize, PositiveReal>, cadmpeg_core::CodecError> {
    let mut tolerances = BTreeMap::new();
    for (&edge, supports) in supports {
        let Some(&vertices) = graph.vertices.edges().get(&edge) else {
            continue;
        };
        for vertex in vertices {
            let index = vertex.combined_index(graph.vertices.raw_points().len());
            if let Some(&tolerance) = graph.vertex_residuals.get(&index) {
                tolerances.entry(index).or_insert(tolerance);
            }
        }
        let Some(coordinates) = graph.vertices.edge_points(edge) else {
            continue;
        };
        for support in supports {
            let Some(lifted) = lifts.endpoints(support)? else {
                continue;
            };
            let forward = [
                distance(coordinates[0], lifted[0]),
                distance(coordinates[1], lifted[1]),
            ];
            let reverse = [
                distance(coordinates[1], lifted[0]),
                distance(coordinates[0], lifted[1]),
            ];
            let residuals = if forward[0].max(forward[1]) <= reverse[0].max(reverse[1]) {
                [(vertices[0], forward[0]), (vertices[1], forward[1])]
            } else {
                [(vertices[1], reverse[0]), (vertices[0], reverse[1])]
            };
            for (vertex, residual) in residuals {
                if residual <= EPS_VERTEX_RESIDUAL_INCREMENT {
                    continue;
                }
                let Some(candidate) = PositiveReal::new(residual + EPS_VERTEX_RESIDUAL_INCREMENT)
                else {
                    continue;
                };
                let index = vertex.combined_index(graph.vertices.raw_points().len());

                tolerances
                    .entry(index)
                    .and_modify(|tolerance| {
                        if candidate > *tolerance {
                            *tolerance = candidate;
                        }
                    })
                    .or_insert(candidate);
            }
        }
    }
    Ok(tolerances)
}

/// Whether the stations of each support reach the vertices of its edge within
/// the coincidence bound of the topology contract or the vertex gap. A support on a carrier
/// that is the cache of a construction is not compared.
pub(super) fn stations_reach_vertices(
    lifts: &SupportLifts<'_, '_>,
    graph: &B5Graph,
    supports: &B5SupportPlan,
    surfaces: &BTreeMap<u32, SurfacePlan>,
) -> Result<bool, cadmpeg_core::CodecError> {
    for (&edge, supports) in supports {
        let Some([start, end]) = graph.vertices.edge_points(edge) else {
            continue;
        };
        for support in supports {
            let (surface, pcurve, range) = support;
            let constructed = surfaces
                .get(surface)
                .is_none_or(|plan| plan.procedure.is_some())
                || graph
                    .canonical_surface_id(*surface)
                    .is_none_or(|id| graph.offset_surfaces.contains_key(&id));
            let at_stations = edge_pcurve_parameters(graph, edge, *pcurve)
                .is_some_and(|stations| stations == *range || stations == [range[1], range[0]]);
            if constructed || !at_stations {
                continue;
            }
            let Some([first, last]) = lifts.endpoints(support)? else {
                continue;
            };
            let miss = distance(first, start)
                .max(distance(last, end))
                .min(distance(first, end).max(distance(last, start)));
            if miss > COINCIDENCE_TOLERANCE.max(graph.edge_gap(edge)) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Emit the points and vertices for every endpoint used by a transferred edge.
pub(super) fn emit_vertices(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    plan: &TransferPlan,
    admission: &mut crate::families::FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let used_vertices = &plan.used_vertices;
    for (index, coordinates) in graph.vertices.raw_points().iter().enumerate() {
        if !used_vertices.contains(&index) {
            continue;
        }
        let point_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "point"),
            index,
            PointId::mint,
        )?;
        annotations.exactness(&point_id, Exactness::ByteExact);
        admission.charge()?;
        ir.geometry
            .points
            .push(Point::new(point_id.clone(), *coordinates, None));
        let vertex_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "vertex"),
            index,
            VertexId::mint,
        )?;
        annotations.exactness(&vertex_id, Exactness::ByteExact);
        annotations.derived(&vertex_id, "point")?;
        admission.charge()?;
        ir.geometry.vertices.push(Vertex {
            id: vertex_id,
            point: point_id,
            tolerance: None,
        });
    }
    for (rank, vertex) in graph.vertices.logical_vertices().iter().enumerate() {
        let index = graph.vertices.raw_points().len() + rank;
        if !used_vertices.contains(&index) {
            continue;
        }
        let point_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "point"),
            index,
            PointId::mint,
        )?;
        annotations.exactness(&point_id, Exactness::Derived);
        admission.charge()?;
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            vertex.point,
            Some(cgm_source("vertex", vertex.object_id)?),
        ));
        let vertex_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "vertex"),
            index,
            VertexId::mint,
        )?;
        annotations.exactness(&vertex_id, Exactness::ByteExact);
        annotations.derived(&vertex_id, "point")?;
        admission.charge()?;
        ir.geometry.vertices.push(Vertex {
            id: vertex_id,
            point: point_id,
            tolerance: graph.vertex_gaps.get(&vertex.object_id).copied(),
        });
    }
    Ok(())
}
