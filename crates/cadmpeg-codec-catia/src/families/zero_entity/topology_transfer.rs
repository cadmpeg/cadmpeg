// SPDX-License-Identifier: Apache-2.0
//! Lower complete zero-entity endpoint relations into neutral B-rep topology.

use cadmpeg_core::decode::{u64_from_index, WorkBudget};
use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::end_order::{EndMisses, EndOrder};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, Face, Loop, PcurveUse, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::admission::FamilyEntityAdmission;
use crate::assemble::annotate;
use crate::nurbs::canonical_model_curve_range;

use super::allocation::AllocationTopology;
use super::records::{ZeroEntityLoopClass, ZeroEntityOwnershipRoot, ZeroEntitySupportRun};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

const MODEL_POINT_TOLERANCE: cadmpeg_ir::scalar::PositiveLength =
    match cadmpeg_ir::scalar::PositiveLength::new(2e-3) {
        Some(tolerance) => tolerance,
        None => panic!("zero-entity point tolerance must be positive and finite"),
    };

// resource-cap: MAX_ZERO_ENTITY_TOPOLOGY_OPERATIONS = 4
const MAX_ZERO_ENTITY_TOPOLOGY_OPERATIONS: usize = 1_000_000;
// resource-cap: MAX_ZERO_ENTITY_TOPOLOGY_OPERATIONS_PER_SUPPORT = 4
const MAX_ZERO_ENTITY_TOPOLOGY_OPERATIONS_PER_SUPPORT: usize = 256;

fn push_vertex_point(
    contributors: &mut Vec<FinitePoint3>,
    point: FinitePoint3,
    budget: &WorkBudget,
) -> Option<bool> {
    for existing in contributors.iter() {
        if !budget.charge() {
            return None;
        }
        if existing.get().distance(point.get()) > MODEL_POINT_TOLERANCE.get() {
            return Some(false);
        }
    }
    contributors.push(point);
    Some(true)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::families::zero_entity) struct ZeroEntityTopologyCounts {
    pub(super) bodies: usize,
    pub(super) faces: usize,
    pub(super) loops: usize,
    pub(super) coedges: usize,
    pub(super) edges: usize,
    pub(super) vertices: usize,
    pub(super) points: usize,
    pub(super) pcurves: usize,
}

#[derive(Debug, Clone)]
struct OrientedCurve {
    id: CurveId,
    parameter_range: [f64; 2],
    /// Whether the curve still has a geometry that the range can address.
    placed: bool,
}

#[derive(Debug, Clone)]
struct Occurrence {
    support_record_ordinal: u32,
    support_pos: usize,
    face_record_ordinal: u32,
    forward: bool,
    raw_endpoints: [FinitePoint3; 2],
    oriented_endpoints: [FinitePoint3; 2],
    model_parameters: Option<[f64; 2]>,
    curve: CurveId,
    oriented_curve: Option<OrientedCurve>,
    pcurve: Option<OccurrencePcurve>,
}

#[derive(Debug, Clone)]
struct OccurrencePcurve {
    id: PcurveId,
    geometry: PcurveGeometry,
    parameter_range: [f64; 2],
}

#[derive(Clone, Copy)]
pub(super) struct ZeroEntityClosedTopology<'a> {
    pub(super) allocation_topology: &'a AllocationTopology,
    pub(super) support_runs: &'a [ZeroEntitySupportRun],
    pub(super) surface_ids_by_position: &'a HashMap<usize, SurfaceId>,
    pub(super) support_curve_ids: &'a HashMap<u32, CurveId>,
    pub(super) ownership_root: Option<&'a ZeroEntityOwnershipRoot>,
}

pub(super) fn transfer_closed_face_topology(
    admission: &mut FamilyEntityAdmission<'_, '_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    solved: ZeroEntityClosedTopology<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<ZeroEntityTopologyCounts>, cadmpeg_core::CodecError> {
    (|| -> Option<Result<ZeroEntityTopologyCounts, cadmpeg_core::CodecError>> {
        macro_rules! admitted {
            ($value:expr) => {
                match $value {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error)),
                }
            };
        }
        macro_rules! copied_id {
            ($value:expr, $kind:ident) => {
                ($value).clone()
            };
        }
        let ZeroEntityClosedTopology {
            allocation_topology,
            support_runs,
            surface_ids_by_position,
            support_curve_ids,
            ownership_root,
        } = solved;
        if support_runs.is_empty() || support_runs.iter().any(|run| run.face.is_none()) {
            return None;
        }
        if let Some(ownership_root) = ownership_root {
            if ownership_root.face_slots.len() != support_runs.len()
                || !ownership_root
                    .face_slots
                    .iter()
                    .copied()
                    .eq((1..=u32::try_from(support_runs.len()).ok()?).rev())
            {
                return None;
            }
        }

        let mut occurrences = Vec::new();
        let mut occurrence_by_support = HashMap::<u32, usize>::new();
        let mut face_ids = Vec::new();

        let mut face_ordinals = HashSet::new();

        let mut surfaces = HashMap::new();
        for surface in &ir.geometry.surfaces {
            surfaces
                .entry(surface.id.as_str())
                .or_insert(&surface.geometry);
        }
        let mut curves = HashMap::new();
        for (index, curve) in ir.geometry.curves.iter().enumerate() {
            curves.entry(curve.id.as_str().to_owned()).or_insert(index);
        }
        // Stored curves that have no orientation on their coedge.
        let mut withdrawn = Vec::new();
        let mut unreversed = 0_usize;
        let mut constructions = HashMap::new();
        for (index, construction) in ir.geometry.procedural_curves.iter().enumerate() {
            constructions
                .entry(construction.id.clone())
                .or_insert(index);
        }
        for run in support_runs {
            let face = run.face.as_ref()?;
            let surface_id = surface_ids_by_position.get(&run.carrier_pos)?;
            let surface_geometry = *surfaces.get(surface_id.as_str())?;
            let face_id = admitted!(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-face"),
                face.record_ordinal,
                FaceId::mint
            ));
            let inserted = face_ordinals.insert(face.record_ordinal);
            if !inserted {
                return None;
            }
            face_ids.push(face_id);

            let mut supports_by_ordinal = HashMap::new();
            for support in &run.supports {
                supports_by_ordinal.insert(support.record_ordinal, support);
            }
            for loop_record in face.loops.iter().flatten() {
                if loop_record.support_record_ordinals.len() != loop_record.forward_senses.len()
                    || loop_record.support_record_ordinals.len()
                        != loop_record.oriented_model_endpoints.len()
                    || loop_record.support_record_ordinals.is_empty()
                {
                    return None;
                }
                for (member_index, support_record_ordinal) in loop_record
                    .support_record_ordinals
                    .iter()
                    .copied()
                    .enumerate()
                {
                    let support = *supports_by_ordinal.get(&support_record_ordinal)?;
                    let curve =
                        copied_id!(support_curve_ids.get(&support_record_ordinal)?, CurveId);
                    if !curves.contains_key(curve.as_str()) {
                        return None;
                    }
                    let raw_endpoints = support.model_endpoints?;
                    let oriented_endpoints = loop_record.oriented_model_endpoints[member_index];
                    let pcurve = match support.pcurve.as_ref() {
                        Some(pcurve) => {
                            let geometry = super::records::zero_entity_neutral_pcurve(
                                surface_geometry,
                                pcurve,
                                &format_args!(
                                    "zero-entity support record #{support_record_ordinal}"
                                ),
                                refusal,
                            )?;
                            let parameter_range = pcurve_parameter_range(&geometry)?;
                            Some(OccurrencePcurve {
                                id: admitted!(crate::resource::compose_u32_id(
                                    &cadmpeg_ir::identity_namespace!(
                                        "catia",
                                        "zero-entity",
                                        "topology-pcurve"
                                    ),
                                    support_record_ordinal,
                                    PcurveId::mint
                                )),
                                geometry,
                                parameter_range,
                            })
                        }
                        None => None,
                    };
                    let occurrence_index = occurrences.len();
                    let inserted =
                        occurrence_by_support.insert(support_record_ordinal, occurrence_index);
                    if inserted.is_some() {
                        return None;
                    }
                    let occurrence = Occurrence {
                        support_record_ordinal,
                        support_pos: support.pos,
                        face_record_ordinal: face.record_ordinal,
                        forward: loop_record.forward_senses[member_index],
                        raw_endpoints,
                        oriented_endpoints,
                        model_parameters: support
                            .model_parameters
                            .map(|parameters| parameters.map(FiniteReal::get)),
                        curve,
                        oriented_curve: None,
                        pcurve,
                    };
                    occurrences.push(occurrence);
                }
            }
        }

        // One vertex owner for both uses is a closed edge.
        let closed_supports = allocation_topology
            .edges
            .iter()
            .filter(|edge| edge.uses[0].vertex_record_ordinal == edge.uses[1].vertex_record_ordinal)
            .flat_map(|edge| edge.uses.map(|side| side.support_record_ordinal))
            .collect::<HashSet<_>>();

        for occurrence in &mut occurrences {
            let closed = closed_supports.contains(&occurrence.support_record_ordinal);
            let curve_index = *curves.get(occurrence.curve.as_str())?;
            let curve_geometry = &ir.geometry.curves[curve_index].geometry;
            let source_range = occurrence
                .model_parameters
                .and_then(increasing_range)
                .or_else(|| {
                    occurrence
                        .pcurve
                        .as_ref()
                        .map(|pcurve| pcurve.parameter_range)
                });
            let source_range = match source_range {
                Some(range) => canonical_model_curve_range(
                    curve_geometry,
                    range,
                    refusal,
                    "zero-entity edge curve source parameter range",
                ),
                None => None,
            };
            let raw_indices = if occurrence.forward { [0, 1] } else { [1, 0] };
            for (oriented, raw) in occurrence
                .oriented_endpoints
                .into_iter()
                .zip(raw_indices.map(|i| occurrence.raw_endpoints[i]))
            {
                if oriented.get().distance(raw.get()) > MODEL_POINT_TOLERANCE.get() {
                    return None;
                }
            }
            let construction = match curve_geometry {
                CurveGeometry::Procedural { construction, .. } => {
                    Some(*constructions.get(construction)?)
                }
                CurveGeometry::Solved(_) => None,
            };
            let runs_backwards = occurrence
                .model_parameters
                .is_some_and(|[start, end]| end < start);
            let direct_orientation = if closed {
                // The ends of a closed curve meet in both orders, so the stored
                // parameters state its direction.
                let order = match curve_orientation(
                    admission.context(),
                    curve_geometry,
                    source_range?,
                    occurrence.raw_endpoints.map(FinitePoint3::get),
                ) {
                    Ok(order) => order,
                    Err(error) => return Some(Err(error)),
                };
                if order != Some(EndOrder::Either) {
                    return None;
                }
                source_range.map(|range| (range, runs_backwards))
            } else if construction.is_some() {
                source_range.map(|range| (range, runs_backwards))
            } else {
                match source_range {
                    Some(range) => match curve_orientation(
                        admission.context(),
                        curve_geometry,
                        range,
                        occurrence.raw_endpoints.map(FinitePoint3::get),
                    ) {
                        Ok(order) => order
                            .and_then(EndOrder::sense)
                            .map(|sense| (range, sense == Sense::Reversed)),
                        Err(error) => return Some(Err(error)),
                    },
                    None => None,
                }
            };
            let raw_is_oriented = raw_indices == [0, 1];
            let (parameter_range, placed) = if let Some((parameter_range, reversed)) =
                direct_orientation
            {
                let needs_reverse = reversed == raw_is_oriented;
                if needs_reverse {
                    let reversed_range = reverse_support_curve(
                        ir,
                        curve_index,
                        construction,
                        parameter_range,
                        refusal,
                    );
                    if reversed_range.is_none() {
                        unreversed = unreversed.checked_add(1)?;
                        if let Some(index) = construction {
                            withdrawn.push(ir.geometry.procedural_curves[index].id.clone());
                        }
                        ir.geometry.curves[curve_index].geometry =
                            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
                    }
                    admitted!(annotations
                        .derived(&occurrence.curve, "geometry")
                        .map(|_| ())
                        .map_err(cadmpeg_core::CodecError::from));
                    (
                        reversed_range.unwrap_or(parameter_range),
                        reversed_range.is_some(),
                    )
                } else {
                    (parameter_range, true)
                }
            } else {
                let parameter_range = source_range.or_else(|| {
                    occurrence
                        .pcurve
                        .as_ref()
                        .map(|pcurve| pcurve.parameter_range)
                })?;
                let curve = &mut ir.geometry.curves[curve_index];
                let stated = !matches!(
                    curve.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
                );
                if construction.is_none() && stated {
                    unreversed = unreversed.checked_add(1)?;
                    curve.geometry =
                        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
                }
                admitted!(annotations
                    .derived(&occurrence.curve, "geometry")
                    .map(|_| ())
                    .map_err(cadmpeg_core::CodecError::from));
                (parameter_range, construction.is_some())
            };
            occurrence.oriented_curve = Some(OrientedCurve {
                id: copied_id!(occurrence.curve, CurveId),
                parameter_range,
                placed,
            });
        }

        let support_count = support_runs
            .iter()
            .map(|run| run.supports.len())
            .sum::<usize>();
        if support_count != occurrences.len() {
            return None;
        }

        let geometry_limit = support_count
            .checked_mul(MAX_ZERO_ENTITY_TOPOLOGY_OPERATIONS_PER_SUPPORT)
            .unwrap_or(support_count)
            .max(MAX_ZERO_ENTITY_TOPOLOGY_OPERATIONS);
        let geometry_budget = WorkBudget::new(geometry_limit);
        let allocation_edges = &allocation_topology.edges;
        if allocation_edges.len().checked_mul(2)? != occurrences.len() {
            return None;
        }
        let mut edge_for_support = HashMap::<u32, usize>::new();
        let mut vertex_points = HashMap::<u32, Vec<FinitePoint3>>::new();
        for (edge_index, edge) in allocation_edges.iter().enumerate() {
            let vertices = edge.uses.map(|side| side.vertex_record_ordinal);
            for side in edge.uses {
                let occurrence =
                    &occurrences[*occurrence_by_support.get(&side.support_record_ordinal)?];
                if occurrence.face_record_ordinal != side.face_record_ordinal {
                    return None;
                }
                if edge_for_support
                    .insert(side.support_record_ordinal, edge_index)
                    .is_some()
                {
                    return None;
                }
                for (vertex, point) in vertices.into_iter().zip(occurrence.raw_endpoints) {
                    vertex_points.entry(vertex).or_default();
                    let contributors = vertex_points.get_mut(&vertex)?;
                    match push_vertex_point(contributors, point, &geometry_budget) {
                        Some(true) => {}
                        Some(false) => return None,
                        None => {
                            refusal.push_zero_entity_candidates_bounded(geometry_limit);
                            return None;
                        }
                    }
                }
            }
        }
        if edge_for_support.len() != occurrences.len()
            || vertex_points.len() != allocation_topology.vertices.len()
        {
            return None;
        }
        let mut vertex_index_by_ordinal = HashMap::new();
        let mut vertex_positions = Vec::new();
        for (index, vertex) in allocation_topology.vertices.iter().enumerate() {
            if vertex_index_by_ordinal
                .insert(vertex.record_ordinal, index)
                .is_some()
            {
                return None;
            }
            let point = *vertex_points.get(&vertex.record_ordinal)?.first()?;
            vertex_positions.push(point);
        }

        let first_face = support_runs.first()?.face.as_ref()?;
        let body_id = if let Some(root) = ownership_root {
            admitted!(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-body"),
                admitted!(root.body_record_ordinal()),
                BodyId::mint
            ))
        } else {
            admitted!(BodyId::mint(format!(
                "catia:zero-entity:topology-body#inferred-{}-{}",
                first_face.record_ordinal,
                support_runs.len()
            ))
            .map_err(cadmpeg_core::CodecError::malformed))
        };
        let region_id = if let Some(root) = ownership_root {
            admitted!(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-region"),
                admitted!(root.body_record_ordinal()),
                RegionId::mint
            ))
        } else {
            admitted!(RegionId::mint(format!(
                "catia:zero-entity:topology-region#inferred-{}-{}",
                first_face.record_ordinal,
                support_runs.len()
            ))
            .map_err(cadmpeg_core::CodecError::malformed))
        };
        let shell_id = if let Some(root) = ownership_root {
            admitted!(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-shell"),
                admitted!(root.shell_record_ordinal()),
                ShellId::mint
            ))
        } else {
            admitted!(ShellId::mint(format!(
                "catia:zero-entity:topology-shell#inferred-{}-{}",
                first_face.record_ordinal,
                support_runs.len()
            ))
            .map_err(cadmpeg_core::CodecError::malformed))
        };

        let mut point_ids = Vec::new();
        let mut vertex_ids = Vec::new();
        for vertex in &allocation_topology.vertices {
            let point_id = admitted!(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-point"),
                vertex.record_ordinal,
                PointId::mint
            ));
            let vertex_id = admitted!(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-vertex"),
                vertex.record_ordinal,
                VertexId::mint
            ));
            point_ids.push(point_id);
            vertex_ids.push(vertex_id);
        }

        for (index, locus) in vertex_positions.iter().enumerate() {
            let vertex_pos = allocation_topology.vertices[index].pos;
            admitted!(annotate(
                annotations,
                &point_ids[index],
                "zero_entity_a9_03",
                u64_from_index(vertex_pos),
                "allocation_vertex_point",
                Exactness::Derived
            ));
            admitted!(annotations
                .derived(&point_ids[index], "position")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            ir.geometry.points.push(Point::new(
                copied_id!(point_ids[index], PointId),
                *locus,
                None,
            ));
            admitted!(annotate(
                annotations,
                &vertex_ids[index],
                "zero_entity_a9_03",
                u64_from_index(vertex_pos),
                "allocation_vertex",
                Exactness::Derived
            ));
            admitted!(annotations
                .derived(&vertex_ids[index], "point")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            let vertex = Vertex {
                tolerance: Some(MODEL_POINT_TOLERANCE),
                ..Vertex::new(
                    copied_id!(vertex_ids[index], VertexId),
                    copied_id!(point_ids[index], PointId),
                )
            };
            ir.geometry.vertices.push(vertex);
        }

        for occurrence in &occurrences {
            let Some(pcurve) = &occurrence.pcurve else {
                continue;
            };
            admitted!(annotate(
                annotations,
                &pcurve.id,
                "zero_entity_a9_03",
                u64_from_index(occurrence.support_pos),
                "topology_pcurve",
                Exactness::Derived
            ));
            admitted!(annotations
                .derived(&pcurve.id, "geometry")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            let pcurve = Pcurve {
                id: copied_id!(pcurve.id, PcurveId),
                geometry: pcurve.geometry.clone(),
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                    None,
                    Some(cadmpeg_ir::scalar::FiniteVector::new(
                        pcurve.parameter_range,
                    )?),
                    None,
                ),
            };
            ir.geometry.pcurves.push(pcurve);
        }

        let mut occurrence_vertex_pairs = Vec::new();
        for occurrence in &occurrences {
            let edge_index = *edge_for_support.get(&occurrence.support_record_ordinal)?;
            let edge = &allocation_edges[edge_index];
            let raw_indices = [
                *vertex_index_by_ordinal.get(&edge.uses[0].vertex_record_ordinal)?,
                *vertex_index_by_ordinal.get(&edge.uses[1].vertex_record_ordinal)?,
            ];
            let oriented_indices = if occurrence.forward {
                raw_indices
            } else {
                [raw_indices[1], raw_indices[0]]
            };
            let pair = [
                copied_id!(vertex_ids[oriented_indices[0]], VertexId),
                copied_id!(vertex_ids[oriented_indices[1]], VertexId),
            ];
            occurrence_vertex_pairs.push(pair);
        }

        let mut edge_ids = Vec::new();

        for candidate in allocation_edges {
            let first_occurrence = &occurrences
                [*occurrence_by_support.get(&candidate.uses[0].support_record_ordinal)?];
            let edge_id = admitted!(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-edge"),
                candidate.record_ordinal,
                EdgeId::mint
            ));
            let oriented_curve = first_occurrence.oriented_curve.as_ref()?;
            let param_range = oriented_curve
                .placed
                .then_some(oriented_curve.parameter_range);
            let oriented_vertices = &occurrence_vertex_pairs
                [*occurrence_by_support.get(&candidate.uses[0].support_record_ordinal)?];
            admitted!(annotate(
                annotations,
                &edge_id,
                "zero_entity_a9_03",
                u64_from_index(candidate.pos),
                "topology_physical_edge",
                Exactness::Derived
            ));
            admitted!(annotations
                .derived(&edge_id, "carrier.curve")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            admitted!(annotations
                .derived(&edge_id, "ends.start")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            admitted!(annotations
                .derived(&edge_id, "ends.end")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            if param_range.is_some() {
                admitted!(annotations
                    .derived(&edge_id, "carrier.param_range")
                    .map(|_| ())
                    .map_err(cadmpeg_core::CodecError::from));
            }
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            let edge = Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    copied_id!(oriented_vertices[0], VertexId),
                    copied_id!(oriented_vertices[1], VertexId),
                )),
                tolerance: Some(MODEL_POINT_TOLERANCE),
                ..Edge::new(
                    copied_id!(edge_id, EdgeId),
                    cadmpeg_ir::topology::EdgeCarrier::new(
                        Some(copied_id!(oriented_curve.id, CurveId)),
                        param_range,
                    )
                    .ok()?,
                )
            };
            ir.geometry.edges.push(edge);
            edge_ids.push(edge_id);
        }

        let first_coedge = ir.geometry.coedges.len();
        for (run_index, run) in support_runs.iter().enumerate() {
            let face = run.face.as_ref()?;
            let face_id = &face_ids[run_index];
            let mut loop_ids = Vec::new();
            for loop_record in face.loops.iter().flatten() {
                let id = admitted!(crate::resource::compose_u32_id(
                    &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-loop"),
                    loop_record.record_ordinal,
                    LoopId::mint
                ));
                loop_ids.push(id);
            }
            let outer_sense = match face
                .loops
                .as_ref()
                .and_then(|loops| loops.first())?
                .loop_class
            {
                ZeroEntityLoopClass::Outer41 => Sense::Forward,
                ZeroEntityLoopClass::ReversedC1 => Sense::Reversed,
                ZeroEntityLoopClass::Bound50 => return None,
            };
            admitted!(annotate(
                annotations,
                face_id,
                "zero_entity_a9_03",
                u64_from_index(face.pos),
                "topology_face",
                Exactness::Derived
            ));
            admitted!(annotations
                .derived(face_id, "shell")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            admitted!(annotations
                .derived(face_id, "surface")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            admitted!(annotations
                .derived(face_id, "sense")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            admitted!(annotations
                .derived(face_id, "loops")
                .map(|_| ())
                .map_err(cadmpeg_core::CodecError::from));
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            let face_record = Face::new(
                copied_id!(face_id, FaceId),
                copied_id!(shell_id, ShellId),
                copied_id!(surface_ids_by_position[&run.carrier_pos], SurfaceId),
                outer_sense,
                match loop_ids.split_first() {
                    Some((outer, inner)) => {
                        let inner = inner.to_vec();
                        cadmpeg_ir::topology::FaceLoops::classified(
                            copied_id!(outer, LoopId),
                            inner,
                        )
                    }
                    None => cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
                },
            );
            ir.geometry.faces.push(face_record);

            for (loop_index, loop_record) in face.loops.iter().flatten().enumerate() {
                let loop_id = &loop_ids[loop_index];
                let mut coedge_ids = Vec::new();
                for support_record_ordinal in &loop_record.support_record_ordinals {
                    let id = admitted!(crate::resource::compose_u32_id(
                        &cadmpeg_ir::identity_namespace!("catia", "zero-entity", "topology-coedge"),
                        allocation_edges[*edge_for_support.get(support_record_ordinal)?]
                            .uses
                            .iter()
                            .find(|side| side.support_record_ordinal == *support_record_ordinal)?
                            .use_record_ordinal,
                        CoedgeId::mint
                    ));
                    coedge_ids.push(id);
                }
                admitted!(annotate(
                    annotations,
                    loop_id,
                    "zero_entity_a9_03",
                    u64_from_index(loop_record.pos),
                    "topology_loop",
                    Exactness::Derived
                ));
                admitted!(annotations
                    .derived(loop_id, "face")
                    .map(|_| ())
                    .map_err(cadmpeg_core::CodecError::from));
                admitted!(annotations
                    .derived(loop_id, "boundary.coedges")
                    .map(|_| ())
                    .map_err(cadmpeg_core::CodecError::from));
                let ring =
                    cadmpeg_ir::topology::LoopRing::new(coedge_ids.clone(), Vec::new()).ok()?;
                if let Err(error) = admission.charge() {
                    return Some(Err(error));
                }
                let loop_entity = Loop {
                    id: copied_id!(loop_id, LoopId),
                    face: copied_id!(face_id, FaceId),
                    boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
                };
                ir.geometry.loops.push(loop_entity);

                for (member_index, support_record_ordinal) in loop_record
                    .support_record_ordinals
                    .iter()
                    .copied()
                    .enumerate()
                {
                    let occurrence_index = *occurrence_by_support.get(&support_record_ordinal)?;
                    let occurrence = &occurrences[occurrence_index];
                    let edge_index = *edge_for_support.get(&support_record_ordinal)?;
                    let oriented_vertices = &occurrence_vertex_pairs[occurrence_index];
                    let edge = &allocation_edges[edge_index];
                    let first_occurrence = &occurrences
                        [*occurrence_by_support.get(&edge.uses[0].support_record_ordinal)?];
                    let first_oriented_vertices = &occurrence_vertex_pairs
                        [*occurrence_by_support.get(&edge.uses[0].support_record_ordinal)?];
                    let sense = if edge.uses[0].vertex_record_ordinal
                        == edge.uses[1].vertex_record_ordinal
                    {
                        // One vertex states no direction; the tangents there do.
                        let [first, other] = [first_occurrence, occurrence].map(|occurrence| {
                            let curve = occurrence.oriented_curve.as_ref()?;
                            let index = *curves.get(curve.id.as_str())?;
                            Some((
                                &ir.geometry.curves[index].geometry,
                                curve.placed.then_some(curve.parameter_range)?,
                            ))
                        });
                        match closed_use_sense(admission.context(), first?, other?) {
                            Ok(sense) => sense?,
                            Err(error) => return Some(Err(error)),
                        }
                    } else if oriented_vertices == first_oriented_vertices {
                        Sense::Forward
                    } else if oriented_vertices[0] == first_oriented_vertices[1]
                        && oriented_vertices[1] == first_oriented_vertices[0]
                    {
                        Sense::Reversed
                    } else {
                        return None;
                    };
                    let curve = occurrence.oriented_curve.as_ref()?;
                    let first_curve = first_occurrence.oriented_curve.as_ref()?;
                    let use_curve = if curve.id == first_curve.id {
                        None
                    } else {
                        Some(cadmpeg_ir::topology::CoedgeUseCurve {
                            curve: copied_id!(curve.id, CurveId),
                            parameter_range: cadmpeg_ir::scalar::ParameterInterval::new(
                                curve.parameter_range,
                            )
                            .ok()?,
                        })
                    };
                    let mut pcurves = Vec::new();
                    if let Some(pcurve) = occurrence.pcurve.as_ref() {
                        pcurves.push(
                            PcurveUse::over(
                                copied_id!(pcurve.id, PcurveId),
                                pcurve.parameter_range,
                                !occurrence.forward,
                            )
                            .ok()?,
                        );
                    }
                    let coedge_id = copied_id!(coedge_ids[member_index], CoedgeId);
                    admitted!(annotate(
                        annotations,
                        &coedge_id,
                        "zero_entity_a9_03",
                        u64_from_index(
                            edge.uses
                                .iter()
                                .find(|side| side.support_record_ordinal == support_record_ordinal)?
                                .use_pos
                        ),
                        "topology_coedge",
                        Exactness::Derived
                    ));
                    admitted!(annotations
                        .derived(&coedge_id, "owner_loop")
                        .map(|_| ())
                        .map_err(cadmpeg_core::CodecError::from));
                    admitted!(annotations
                        .derived(&coedge_id, "edge")
                        .map(|_| ())
                        .map_err(cadmpeg_core::CodecError::from));
                    admitted!(annotations
                        .derived(&coedge_id, "radial_next")
                        .map(|_| ())
                        .map_err(cadmpeg_core::CodecError::from));
                    admitted!(annotations
                        .derived(&coedge_id, "sense")
                        .map(|_| ())
                        .map_err(cadmpeg_core::CodecError::from));
                    admitted!(annotations
                        .derived(&coedge_id, "pcurves")
                        .map(|_| ())
                        .map_err(cadmpeg_core::CodecError::from));
                    if use_curve.is_some() {
                        admitted!(annotations
                            .derived(&coedge_id, "use_curve")
                            .map(|_| ())
                            .map_err(cadmpeg_core::CodecError::from));
                    }
                    if let Err(error) = admission.charge() {
                        return Some(Err(error));
                    }
                    let coedge = Coedge {
                        pcurves,
                        use_curve,
                        ..Coedge::new(
                            copied_id!(coedge_id, CoedgeId),
                            copied_id!(loop_id, LoopId),
                            copied_id!(edge_ids[edge_index], EdgeId),
                            coedge_id,
                            sense,
                        )
                    };
                    ir.geometry.coedges.push(coedge);
                }
            }
        }

        radial_rings::link(&mut ir.geometry.coedges[first_coedge..]);

        admitted!(annotate(
            annotations,
            &body_id,
            "zero_entity_a9_03",
            u64_from_index(ownership_root.map_or(first_face.pos, |root| root.body_pos)),
            "topology_body",
            Exactness::Derived
        ));
        admitted!(annotations
            .derived(&body_id, "kind")
            .map(|_| ())
            .map_err(cadmpeg_core::CodecError::from));
        if let Err(error) = admission.charge() {
            return Some(Err(error));
        }
        let body = Body::new(copied_id!(body_id, BodyId), BodyKind::Solid);
        ir.geometry.bodies.push(body);
        admitted!(annotate(
            annotations,
            &region_id,
            "zero_entity_a9_03",
            u64_from_index(ownership_root.map_or(first_face.pos, |root| root.shell_pos)),
            "topology_region",
            Exactness::Derived
        ));
        admitted!(annotations
            .derived(&region_id, "body")
            .map(|_| ())
            .map_err(cadmpeg_core::CodecError::from));
        admitted!(annotations
            .derived(&region_id, "shells")
            .map(|_| ())
            .map_err(cadmpeg_core::CodecError::from));
        if let Err(error) = admission.charge() {
            return Some(Err(error));
        }
        let shells = vec![copied_id!(shell_id, ShellId)];
        let region = Region::new(copied_id!(region_id, RegionId), body_id, shells);
        ir.geometry.regions.push(region);
        admitted!(annotate(
            annotations,
            &shell_id,
            "zero_entity_a9_03",
            u64_from_index(ownership_root.map_or(first_face.pos, |root| root.shell_pos)),
            "topology_shell",
            Exactness::Derived
        ));
        admitted!(annotations
            .derived(&shell_id, "region")
            .map(|_| ())
            .map_err(cadmpeg_core::CodecError::from));
        if let Err(error) = admission.charge() {
            return Some(Err(error));
        }
        if face_ids.is_empty() {
            return None;
        }
        let shell = Shell::new(shell_id, region_id);
        ir.geometry.shells.push(shell);
        for construction in &withdrawn {
            annotations.remove_entity(construction.as_str());
        }
        ir.geometry
            .procedural_curves
            .retain(|curve| !withdrawn.contains(&curve.id));
        refusal.push_edge_curves_unreversed(unreversed);
        refusal.push_zero_entity_closed_edges_assumed(closed_supports.len() / 2);

        Some(Ok(ZeroEntityTopologyCounts {
            bodies: 1,
            faces: support_runs.len(),
            loops: support_runs
                .iter()
                .map(|run| {
                    run.face
                        .as_ref()
                        .map_or(0, |face| face.loops.as_ref().map_or(0, Vec::len))
                })
                .sum(),
            coedges: occurrences.len(),
            edges: allocation_edges.len(),
            vertices: vertex_positions.len(),
            points: vertex_positions.len(),
            pcurves: occurrences
                .iter()
                .filter(|occurrence| occurrence.pcurve.is_some())
                .count(),
        }))
    })()
    .transpose()
}

fn pcurve_parameter_range(pcurve: &PcurveGeometry) -> Option<[f64; 2]> {
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return None;
    };
    nurbs_domain_knots(nurbs.degree(), nurbs.knots(), nurbs.pole_rows().count())
        .filter(|[lower, upper]| lower < upper)
}

fn reverse_support_curve(
    ir: &mut CadIr,
    curve: usize,
    construction: Option<usize>,
    range: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<[f64; 2]> {
    if let Some(construction) = construction {
        let construction = &mut ir.geometry.procedural_curves[construction];
        let (definition, range) = crate::nurbs::reverse_procedural_definition(
            construction.definition(),
            range,
            refusal,
            "zero-entity procedural edge curve reversed onto its coedge",
        )?;
        construction.replace_definition(definition);
        return Some(range);
    }
    let curve = &mut ir.geometry.curves[curve];
    let (geometry, range) = crate::nurbs::reverse_curve_geometry(
        &curve.geometry,
        range,
        refusal,
        "zero-entity edge curve reversed onto its coedge",
    )?;
    let range = canonical_model_curve_range(
        &geometry,
        range,
        refusal,
        "zero-entity edge curve reversed parameter range",
    )?;
    curve.geometry = geometry;
    Some(range)
}

fn curve_orientation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &CurveGeometry,
    parameter_range: [f64; 2],
    endpoints: [Point3; 2],
) -> Result<Option<EndOrder>, cadmpeg_core::CodecError> {
    let Some(start) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter_range[0]),
        )?)?
    else {
        return Ok(None);
    };
    let Some(end) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter_range[1]),
    )?)?
    else {
        return Ok(None);
    };
    Ok(EndMisses::new([start.get(), end.get()], endpoints).within(MODEL_POINT_TOLERANCE.get()))
}

/// The sense of a use of a closed edge: whether its curve leaves the vertex along
/// the curve of the first use or against it.
fn closed_use_sense(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    first: (&CurveGeometry, [f64; 2]),
    other: (&CurveGeometry, [f64; 2]),
) -> Result<Option<Sense>, cadmpeg_core::CodecError> {
    // A step this far into the range stays on the side of the vertex.
    const STEP: f64 = 1.0 / 1024.0;
    let mut directions = [None, None];
    for (direction, (geometry, [start, end])) in directions.iter_mut().zip([first, other]) {
        let mut points = [None, None];
        for (point, parameter) in points.iter_mut().zip([start, start + (end - start) * STEP]) {
            *point = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter),
            )?)?;
        }
        if let [Some(vertex), Some(next)] = points {
            *direction = Some(next.get().vector_from(vertex.get()));
        }
    }
    let [Some(first), Some(other)] = directions else {
        return Ok(None);
    };
    let along =
        cadmpeg_ir::math::array::dot([first.x, first.y, first.z], [other.x, other.y, other.z]);
    Ok(if along > 0.0 {
        Some(Sense::Forward)
    } else if along < 0.0 {
        Some(Sense::Reversed)
    } else {
        None
    })
}

fn increasing_range(parameters: [f64; 2]) -> Option<[f64; 2]> {
    if !parameters.into_iter().all(f64::is_finite) || parameters[0] == parameters[1] {
        return None;
    }
    Some([
        parameters[0].min(parameters[1]),
        parameters[0].max(parameters[1]),
    ])
}

#[cfg(test)]
mod tests {
    use crate::test_support::test_geometry::{line_curve, xy_plane};
    use cadmpeg_core::decode::WorkBudget;
    use std::collections::HashMap;

    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, Surface,
    };
    use cadmpeg_ir::math::{Point2, Vector3};

    use super::super::records::ZeroEntityLoopClass;
    use super::super::records::ZeroEntityOwnershipRoot;
    use super::super::records::ZeroEntitySupportOccurrence;
    use super::super::records::ZeroEntitySupportRun;
    use super::{transfer_closed_face_topology, ZeroEntityClosedTopology};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::BodyKind;
    use cadmpeg_ir::AnnotationBuilder;

    fn support(ordinal: u32, start: Point3, end: Point3) -> ZeroEntitySupportOccurrence {
        ZeroEntitySupportOccurrence {
            pos: cadmpeg_core::decode::index_from_u32(ordinal),
            record_ordinal: ordinal,
            tag: [0x21, 0x71],
            face_local_slot: ordinal,
            uv_endpoints: None,
            pcurve: None,
            model_curve: Some(line_curve(
                start,
                end.vector_from(start)
                    .unit()
                    .expect("non-degenerate test edge"),
            )),
            model_curve_construction: None,
            model_parameters: Some(crate::test_support::test_b5::finite_pair([
                0.0,
                end.distance(start),
            ])),
            model_midpoint: Some(finite(Point3::new(
                (start.x + end.x) * 0.5,
                (start.y + end.y) * 0.5,
                (start.z + end.z) * 0.5,
            ))),
            model_endpoints: Some([start, end].map(finite)),
        }
    }

    fn finite(point: Point3) -> FinitePoint3 {
        FinitePoint3::new(point).expect("finite test point")
    }

    fn run(
        face_ordinal: u32,
        support_base: u32,
        points: [Point3; 3],
        reversed: bool,
    ) -> ZeroEntitySupportRun {
        let order = if reversed {
            [
                (points[1], points[0]),
                (points[2], points[1]),
                (points[0], points[2]),
            ]
        } else {
            [
                (points[0], points[1]),
                (points[1], points[2]),
                (points[2], points[0]),
            ]
        };
        let supports = order
            .into_iter()
            .enumerate()
            .map(|(index, (start, end))| {
                support(
                    support_base + u32::try_from(index).expect("small test index"),
                    if reversed { end } else { start },
                    if reversed { start } else { end },
                )
            })
            .collect::<Vec<_>>();
        let support_record_ordinals = supports
            .iter()
            .map(|support| support.record_ordinal)
            .collect::<Vec<_>>();
        ZeroEntitySupportRun {
            carrier_pos: 100,
            carrier_record_ordinal: face_ordinal,
            face: Some(super::super::records::ZeroEntityFace {
                pos: cadmpeg_core::decode::index_from_u32(face_ordinal),
                record_ordinal: face_ordinal,
                tag: [0x5f, 0x0c],
                allocations: vec![10, 3],
                loops: Some(vec![super::super::records::ZeroEntityLoop {
                    pos: cadmpeg_core::decode::index_from_u32(face_ordinal) + 1,
                    record_ordinal: face_ordinal + 100,
                    tag: [0x62, 0x14],
                    members: crate::families::zero_entity::records::ZeroEntityLoopMembers::try_new(
                        7,
                        1,
                        std::num::NonZeroUsize::new(3).expect("nonzero loop member count"),
                    )
                    .expect("admitted loop member run"),
                    edge_stride_distances: vec![1, 2, 3],
                    support_record_ordinals,

                    loop_class: if reversed {
                        ZeroEntityLoopClass::ReversedC1
                    } else {
                        ZeroEntityLoopClass::Outer41
                    },
                    forward_senses: vec![!reversed; 3],
                    oriented_model_endpoints: order
                        .into_iter()
                        .map(|(start, end)| [start, end].map(finite))
                        .collect(),
                }]),
                terminal_control: if reversed {
                    crate::families::zero_entity::records::ZeroEntityFaceControl::Control03
                } else {
                    crate::families::zero_entity::records::ZeroEntityFaceControl::Control05
                },
            }),
            supports,
        }
    }

    fn allocation(runs: &[ZeroEntitySupportRun]) -> super::AllocationTopology {
        use super::super::allocation::{AllocationEdge, AllocationTopology, AllocationUse};
        let Some(second) = runs.get(1) else {
            return AllocationTopology {
                edges: Vec::new(),
                vertices: Vec::new(),
            };
        };
        let edges = (0..3)
            .map(|index| {
                let vertices = [
                    70 + u32::try_from(index).expect("triangle edge index"),
                    70 + u32::try_from((index + 1) % 3).expect("triangle vertex index"),
                ];
                let supports = [
                    runs[0].supports[index].record_ordinal,
                    second.supports[index].record_ordinal,
                ];
                AllocationEdge {
                    pos: 300 + index,
                    record_ordinal: 30 + u32::try_from(index).expect("triangle edge index"),
                    header_record_ordinal: 40 + u32::try_from(index).expect("triangle edge index"),
                    uses: [0, 1].map(|side| AllocationUse {
                        use_pos: 500 + 2 * index + side,
                        use_record_ordinal: 50
                            + 2 * u32::try_from(index).expect("triangle edge index")
                            + u32::try_from(side).expect("two side uses"),
                        support_record_ordinal: supports[side],
                        face_record_ordinal: runs[side]
                            .face
                            .as_ref()
                            .expect("fixture face")
                            .record_ordinal,
                        incidence_record_ordinal: vertices[side] - 1,
                        vertex_record_ordinal: vertices[side],
                    }),
                }
            })
            .collect();
        AllocationTopology {
            edges,
            vertices: [70, 71, 72]
                .map(|ordinal| super::super::allocation::AllocationVertex {
                    record_ordinal: ordinal,
                    pos: cadmpeg_core::decode::index_from_u32(ordinal) * 10,
                })
                .to_vec(),
        }
    }

    /// A face bounded by one circle that starts and ends at `end`.
    fn disk_run(
        face_ordinal: u32,
        support_ordinal: u32,
        end: Point3,
        reversed: bool,
    ) -> ZeroEntitySupportRun {
        let start = Point3::new(1.0, 0.0, 0.0);
        let mut disk = run(face_ordinal, support_ordinal, TRIANGLE, reversed);
        let mut support = support(support_ordinal, start, Point3::new(0.0, 1.0, 0.0));
        support.model_curve = Some(crate::test_support::test_geometry::circle_curve(
            Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            1.0,
        ));
        support.model_parameters = Some(crate::test_support::test_b5::finite_pair([
            0.0,
            std::f64::consts::TAU,
        ]));
        support.model_endpoints = Some([start, end].map(finite));
        disk.supports = vec![support];
        let loop_record = &mut disk
            .face
            .as_mut()
            .expect("fixture face")
            .loops
            .as_mut()
            .expect("fixture loops")[0];
        loop_record.members =
            crate::families::zero_entity::records::ZeroEntityLoopMembers::try_new(
                7,
                1,
                std::num::NonZeroUsize::MIN,
            )
            .expect("admitted loop member run");
        loop_record.edge_stride_distances = vec![1];
        loop_record.support_record_ordinals = vec![support_ordinal];
        loop_record.forward_senses = vec![!reversed];
        loop_record.oriented_model_endpoints = vec![[start, end].map(finite)];
        disk
    }

    fn one_vertex_allocation(runs: &[ZeroEntitySupportRun]) -> super::AllocationTopology {
        use super::super::allocation::{
            AllocationEdge, AllocationTopology, AllocationUse, AllocationVertex,
        };
        let uses = [0, 1].map(|side| AllocationUse {
            use_pos: 500 + side,
            use_record_ordinal: 50 + u32::try_from(side).expect("two side uses"),
            support_record_ordinal: runs[side].supports[0].record_ordinal,
            face_record_ordinal: runs[side]
                .face
                .as_ref()
                .expect("fixture face")
                .record_ordinal,
            incidence_record_ordinal: 69,
            vertex_record_ordinal: 70,
        });
        AllocationTopology {
            edges: vec![AllocationEdge {
                pos: 300,
                record_ordinal: 30,
                header_record_ordinal: 40,
                uses,
            }],
            vertices: vec![AllocationVertex {
                record_ordinal: 70,
                pos: 700,
            }],
        }
    }

    #[test]
    fn one_vertex_owner_for_both_uses_of_a_circle_is_a_closed_edge() {
        let vertex = Point3::new(1.0, 0.0, 0.0);
        let runs = vec![
            disk_run(10, 1, vertex, false),
            disk_run(11, 4, vertex, true),
        ];
        let mut ir = with_support_curves(&runs);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let counts =
            transfer_reporting(&mut ir, &runs, &one_vertex_allocation(&runs), &mut refusal)
                .expect("the closed edge transfers");
        assert!(refusal.take_notes().into_iter().any(|note| {
            note.code.local_code() == "topology.zero-entity-closed-edge-assumed"
                && note.count == Some(1)
        }));
        assert_eq!((counts.edges, counts.vertices, counts.coedges), (1, 1, 2));
        assert!(ir.geometry.edges[0].param_range().is_some());
        let senses: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .map(|coedge| coedge.sense)
            .collect();
        assert_eq!(
            senses,
            [
                cadmpeg_ir::topology::Sense::Forward,
                cadmpeg_ir::topology::Sense::Reversed
            ]
        );
    }

    #[test]
    fn one_vertex_owner_for_a_curve_whose_ends_do_not_meet_is_refused() {
        let elsewhere = Point3::new(0.0, 1.0, 0.0);
        let runs = vec![
            disk_run(10, 1, elsewhere, false),
            disk_run(11, 4, elsewhere, true),
        ];
        let mut ir = with_support_curves(&runs);
        let source = ir.clone();
        assert_eq!(
            transfer(&mut ir, &runs, &one_vertex_allocation(&runs)),
            None
        );
        assert_eq!(ir.geometry, source.geometry);
    }

    #[test]
    fn endpoint_geometry_budget_skips_without_appending_a_partial_contributor() {
        let origin = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite origin");
        let distant = FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("finite point");
        let mut points = vec![origin];
        assert_eq!(
            super::push_vertex_point(&mut points, origin, &WorkBudget::new(0)),
            None
        );
        assert_eq!(points, vec![origin]);
        assert_eq!(
            super::push_vertex_point(&mut points, origin, &WorkBudget::new(1)),
            Some(true)
        );
        assert_eq!(
            super::push_vertex_point(&mut points, distant, &WorkBudget::new(2)),
            Some(false)
        );
        assert_eq!(points, vec![origin, origin]);
    }

    #[test]
    fn complete_radial_pairs_lower_to_connected_face_topology() {
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ];
        let runs = vec![run(10, 1, points, false), run(11, 4, points, true)];
        let curve_ids = runs
            .iter()
            .flat_map(|run| run.supports.iter())
            .map(|support| {
                (
                    support.record_ordinal,
                    CurveId::mint(format!("catia:test:curve#{}", support.record_ordinal))
                        .expect("identity grammar"),
                )
            })
            .collect::<HashMap<_, _>>();
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            SurfaceId::mint("catia:test:surface#0").expect("identity grammar"),
            xy_plane(points[0]),
        ));
        for run in &runs {
            for support in &run.supports {
                let [start, end] = support
                    .model_endpoints
                    .expect("test endpoints")
                    .map(FinitePoint3::get);
                ir.geometry.curves.push(Curve::new(
                    curve_ids[&support.record_ordinal].clone(),
                    line_curve(
                        start,
                        end.vector_from(start)
                            .unit()
                            .expect("non-degenerate test edge"),
                    ),
                ));
            }
        }
        let mut contradictory = allocation(&runs);
        contradictory.edges[0].uses[0].vertex_record_ordinal = 72;
        let mut refused_ir = ir.clone();
        let refused = crate::test_support::with_service_context(|ctx| {
            transfer_closed_face_topology(
                &mut crate::admission::FamilyEntityAdmission::new(ctx),
                &mut refused_ir,
                &mut AnnotationBuilder::new(),
                ZeroEntityClosedTopology {
                    allocation_topology: &contradictory,
                    support_runs: &runs,
                    surface_ids_by_position: &HashMap::from([(
                        100,
                        SurfaceId::mint("catia:test:surface#0").expect("identity grammar"),
                    )]),
                    support_curve_ids: &curve_ids,
                    ownership_root: None,
                },
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service entity admission");
        assert!(
            refused.is_none(),
            "source vertex binding contradicts its coordinates"
        );
        assert!(refused_ir.geometry.edges.is_empty());
        assert!(refused_ir.geometry.vertices.is_empty());
        let mut no_root_ir = ir.clone();
        let mut no_root_annotations = AnnotationBuilder::new();
        let no_root_counts = crate::test_support::with_service_context(|ctx| {
            let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
            transfer_closed_face_topology(
                &mut admission,
                &mut no_root_ir,
                &mut no_root_annotations,
                ZeroEntityClosedTopology {
                    allocation_topology: &allocation(&runs),
                    support_runs: &runs,
                    surface_ids_by_position: &HashMap::from([(
                        100,
                        SurfaceId::mint("catia:test:surface#0").expect("identity grammar"),
                    )]),
                    support_curve_ids: &curve_ids,
                    ownership_root: None,
                },
                &mut crate::nurbs::LaneRefusals::new(),
            )
            .expect("transfer the closed face topology")
        })
        .expect("complete topology without native ownership root");
        assert_eq!(no_root_counts.faces, 2);
        assert_eq!(
            no_root_ir
                .geometry
                .edges
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            [
                "catia:zero-entity:topology-edge#30",
                "catia:zero-entity:topology-edge#31",
                "catia:zero-entity:topology-edge#32"
            ]
        );
        assert_eq!(
            no_root_ir
                .geometry
                .vertices
                .iter()
                .map(|v| v.id.as_str())
                .collect::<Vec<_>>(),
            [
                "catia:zero-entity:topology-vertex#70",
                "catia:zero-entity:topology-vertex#71",
                "catia:zero-entity:topology-vertex#72"
            ]
        );
        assert!(no_root_ir
            .geometry
            .coedges
            .iter()
            .all(|c| (50..56)
                .any(|u| c.id.as_str() == format!("catia:zero-entity:topology-coedge#{u}"))));

        assert_eq!(no_root_ir.geometry.bodies[0].kind, BodyKind::Solid);
        assert!(crate::assemble::neutral_model_is_admissible(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut no_root_ir,
            &[]
        )
        .expect("check that the neutral model is admissible"));
        let mut annotations = AnnotationBuilder::new();
        let root = ZeroEntityOwnershipRoot {
            face_roster_pos: 1,
            face_roster_record_ordinal: 20,
            face_slots: vec![2, 1],
            shell_pos: 2,
            body_pos: 3,
        };
        let counts = crate::test_support::with_service_context(|ctx| {
            let mut admission = crate::admission::FamilyEntityAdmission::new(ctx);
            transfer_closed_face_topology(
                &mut admission,
                &mut ir,
                &mut annotations,
                ZeroEntityClosedTopology {
                    allocation_topology: &allocation(&runs),
                    support_runs: &runs,
                    surface_ids_by_position: &HashMap::from([(
                        100,
                        SurfaceId::mint("catia:test:surface#0").expect("identity grammar"),
                    )]),
                    support_curve_ids: &curve_ids,
                    ownership_root: Some(&root),
                },
                &mut crate::nurbs::LaneRefusals::new(),
            )
            .expect("transfer the closed face topology")
        })
        .expect("complete topology");
        assert_eq!(counts.faces, 2);
        assert_eq!(counts.edges, 3);
        assert_eq!(counts.vertices, 3);
        assert_eq!(counts.coedges, 6);
        assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
        assert!(ir
            .geometry
            .loops
            .iter()
            .all(|loop_| loop_.anchored_vertex_uses().is_empty()));
        assert_eq!(
            ir.geometry
                .stated_shell_faces(&ir.geometry.shells[0].id)
                .count(),
            2
        );
        assert!(ir.geometry.coedges.iter().all(|coedge| {
            ir.geometry
                .coedges
                .iter()
                .any(|candidate| candidate.id == coedge.radial_next)
        }));
        assert!(crate::assemble::neutral_model_is_admissible(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut ir,
            &[]
        )
        .expect("check that the neutral model is admissible"));
    }

    const TRIANGLE: [Point3; 3] = [
        Point3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        Point3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        Point3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
    ];

    fn test_surface_id() -> SurfaceId {
        SurfaceId::mint("catia:test:surface#0").expect("identity grammar")
    }

    fn test_curve_id(ordinal: u32) -> CurveId {
        CurveId::mint(format!("catia:test:curve#{ordinal}")).expect("identity grammar")
    }

    fn against_coedge(
        carrier: &CurveGeometry,
        parameters: [f64; 2],
    ) -> (CadIr, Vec<ZeroEntitySupportRun>) {
        let mut runs = triangle_runs();
        runs[1].supports[1].model_curve = Some(carrier.clone());
        runs[1].supports[1].model_parameters =
            Some(crate::test_support::test_b5::finite_pair(parameters));
        (with_support_curves(&runs), runs)
    }

    fn triangle_runs() -> Vec<ZeroEntitySupportRun> {
        vec![run(10, 1, TRIANGLE, false), run(11, 4, TRIANGLE, true)]
    }

    fn with_support_curves(runs: &[ZeroEntitySupportRun]) -> CadIr {
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(Surface::new(test_surface_id(), xy_plane(TRIANGLE[0])));
        for support in runs.iter().flat_map(|run| &run.supports) {
            ir.geometry.curves.push(Curve::new(
                test_curve_id(support.record_ordinal),
                support.model_curve.clone().expect("fixture carrier"),
            ));
        }
        ir
    }

    fn transfer(
        ir: &mut CadIr,
        runs: &[ZeroEntitySupportRun],
        allocation: &super::AllocationTopology,
    ) -> Option<super::ZeroEntityTopologyCounts> {
        transfer_reporting(ir, runs, allocation, &mut crate::nurbs::LaneRefusals::new())
    }

    fn transfer_reporting(
        ir: &mut CadIr,
        runs: &[ZeroEntitySupportRun],
        allocation: &super::AllocationTopology,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Option<super::ZeroEntityTopologyCounts> {
        let curve_ids = runs
            .iter()
            .flat_map(|run| &run.supports)
            .map(|support| {
                (
                    support.record_ordinal,
                    test_curve_id(support.record_ordinal),
                )
            })
            .collect();
        crate::test_support::with_service_context(|ctx| {
            crate::assemble::try_topology(
                &mut crate::admission::FamilyEntityAdmission::new(ctx),
                ir,
                &mut AnnotationBuilder::new(),
                &[],
                |admission, trial, annotations| {
                    transfer_closed_face_topology(
                        admission,
                        trial,
                        annotations,
                        ZeroEntityClosedTopology {
                            allocation_topology: allocation,
                            support_runs: runs,
                            surface_ids_by_position: &HashMap::from([(100, test_surface_id())]),
                            support_curve_ids: &curve_ids,
                            ownership_root: None,
                        },
                        refusal,
                    )
                },
            )
        })
        .expect("transfer the closed face topology")
    }

    fn test_parabola() -> CurveGeometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
            cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
                TRIANGLE[1],
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(-1.0, 0.0, 0.0),
                0.25,
            )
            .expect("valid ParabolaCurve fixture"),
        ))
    }

    #[test]
    fn a_parabola_that_runs_against_its_coedge_is_reversed() {
        let (mut ir, runs) = against_coedge(&test_parabola(), [0.0, 2.0]);
        let counts =
            transfer(&mut ir, &runs, &allocation(&runs)).expect("topology remains transferable");

        assert_eq!(counts.edges, 3);
        let curve = &ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == test_curve_id(5))
            .expect("reversed carrier")
            .geometry;
        assert!(matches!(
            curve,
            CurveGeometry::Solved(SolvedCurveGeometry::Parabola(_))
        ));
        for (parameter, end) in [(-2.0, TRIANGLE[2]), (0.0, TRIANGLE[1])] {
            let on_curve = cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                curve,
                parameter,
            )
            .expect("a point of the parabola");
            assert!(on_curve.distance(end) < 1.0e-12);
        }
    }

    #[test]
    fn a_surface_curve_that_runs_against_its_coedge_is_reversed() {
        let construction_id = cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:construction#5")
            .expect("identity grammar");
        let carrier = CurveGeometry::Procedural {
            construction: construction_id.clone(),
            cache: None,
        };
        let (mut ir, runs) = against_coedge(&carrier, [3.0, 5.0]);
        let pcurve = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![3.0, 3.0, 5.0, 5.0],
                vec![Point2::new(1.0, 0.0), Point2::new(0.0, 1.0)],
                None,
                false,
            )
            .expect("valid pcurve fixture"),
        };
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            construction_id,
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context: IntcurveSupportContext::without_discontinuities(
                        [
                            IntcurveSupportSide {
                                surface: Some(test_surface_id()),
                                pcurve: Some(pcurve.into()),
                                ..IntcurveSupportSide::new()
                            },
                            IntcurveSupportSide::new(),
                        ],
                        [3.0, 5.0],
                    )
                    .expect("valid support context"),
                    tail: None,
                },
                fit_tolerance: None,
            },
        ));
        transfer(&mut ir, &runs, &allocation(&runs)).expect("topology remains transferable");

        let range = ir
            .geometry
            .coedges
            .iter()
            .find_map(|coedge| {
                let used = coedge.use_curve.as_ref()?;
                (used.curve == test_curve_id(5)).then(|| used.parameter_range.endpoints())
            })
            .expect("the coedge states its own curve");
        let ProceduralCurveDefinition::SurfaceCurve { family, .. } =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("the construction stays a surface curve")
        };
        let context = family.context();
        assert_eq!(context.parameter_range().endpoints(), range);
        let pcurve = context.sides()[0].pcurve.as_ref().expect("support pcurve");
        for (parameter, [u, v]) in [(range[0], [0.0, 1.0]), (range[1], [1.0, 0.0])] {
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve.geometry,
                parameter,
            )
            .expect("a point of the pcurve")
            .get();
            assert!((uv.u - u).abs() < 1.0e-12 && (uv.v - v).abs() < 1.0e-12);
        }
    }

    #[test]
    fn a_construction_that_cannot_be_reversed_leaves_that_curve_unknown() {
        use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
        let turn = [0.0, std::f64::consts::TAU];
        let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:construction#5")
            .expect("identity grammar");
        let carrier = CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        };
        let (mut ir, runs) = against_coedge(&carrier, turn);
        let helix = HelixCurveConstruction::try_new(
            turn,
            HelixFrame {
                center: Point3::new(0.0, 0.0, 0.0),
                major: Vector3::new(1.0, 0.0, 0.0),
                minor: Vector3::new(0.0, 1.0, 0.0),
                pitch: Vector3::new(0.0, 0.0, 1.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
            },
            -1.0,
            None,
        )
        .expect("valid helix fixture");
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::Helix(helix),
        ));
        assert!(transfer(&mut ir, &runs, &allocation(&runs)).is_some());
        assert_eq!(ir.geometry.faces.len(), 2);
        let stated = ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == test_curve_id(5))
            .expect("the curve of the support");
        assert_eq!(
            stated.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None })
        );
    }

    #[test]
    fn a_refused_transfer_keeps_the_support_curves() {
        let (mut ir, runs) = against_coedge(&test_parabola(), [0.0, 2.0]);
        let source = ir.clone();
        let mut incomplete = allocation(&runs);
        incomplete.edges.pop();
        assert_eq!(transfer(&mut ir, &runs, &incomplete), None);
        assert_eq!(ir.geometry, source.geometry);
    }

    #[test]
    fn an_edge_on_a_curve_that_becomes_unknown_has_no_parameter_range() {
        let far = CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
            cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(-1.0, 0.0, 0.0),
                0.25,
            )
            .expect("valid ParabolaCurve fixture"),
        ));
        for (run, support, on_edge) in [(1, 1, false), (0, 1, true)] {
            let mut runs = triangle_runs();
            runs[run].supports[support].model_curve = Some(far.clone());
            runs[run].supports[support].model_parameters =
                Some(crate::test_support::test_b5::finite_pair([0.0, 2.0]));
            let ordinal = runs[run].supports[support].record_ordinal;
            let mut ir = with_support_curves(&runs);
            let mut refusal = crate::nurbs::LaneRefusals::new();
            transfer_reporting(&mut ir, &runs, &allocation(&runs), &mut refusal)
                .expect("topology remains transferable");
            let reported: Vec<_> = refusal
                .take_notes()
                .into_iter()
                .filter(|note| note.code.local_code() == "geometry.edge-curve-not-transferred")
                .map(|note| note.count)
                .collect();
            assert_eq!(reported, [Some(1)]);

            let curve = ir
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id == test_curve_id(ordinal))
                .expect("the curve stays");
            assert!(matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None })
            ));
            let edges: Vec<_> = ir
                .geometry
                .edges
                .iter()
                .filter(|edge| edge.curve() == Some(&curve.id))
                .collect();
            assert_eq!(edges.len(), usize::from(on_edge));
            assert!(edges.iter().all(|edge| edge.param_range().is_none()));
            let uses = ir
                .geometry
                .coedges
                .iter()
                .filter_map(|coedge| coedge.use_curve.as_ref())
                .filter(|used| used.curve == curve.id)
                .count();
            assert_eq!(uses, usize::from(!on_edge));
        }
    }
}

#[cfg(test)]
mod orientation_admission_tests {
    use crate::test_support::test_geometry::line_curve;
    #[test]
    fn zero_entity_curve_orientation_propagates_caller_depth_refusal() {
        use cadmpeg_ir::math::{Point3, Vector3};
        let curve = line_curve(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0).unit().expect("unit direction"),
        );
        crate::test_support::with_depth_limit(0, |ctx| {
            let error = super::curve_orientation(
                ctx,
                &curve,
                [0.0, 1.0],
                [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            )
            .expect_err("caller depth refuses curve evaluation");
            let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
                panic!("resource refusal required")
            };
            assert_eq!(
                limit.dimension,
                cadmpeg_core::decode::ResourceDimension::RecursionDepth
            );
            assert_eq!(ctx.resource_refusal(), Some(limit));
        });
    }
}
