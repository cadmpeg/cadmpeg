// SPDX-License-Identifier: Apache-2.0
//! Transfer bounded patches as sheet components with shared native edges.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
    PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::roster::BodyRoots;
use crate::assemble::{annotate, cgm_source};
use crate::families::FamilyEntityAdmission;
use crate::loss::CatiaLossCode;
use crate::nurbs::LaneRefusals;

use super::curve_gauge::CurveGauge;
use super::{
    curve_point, edge_alignment, interval_parameter, trimmed_face, Patch, SheetSurfaceFit, Use,
    GAP_MM,
};

const EDGE_SAMPLES: u32 = 40;
// resource-cap: MAX_SHARED_EDGE_SEED_GAP_MM = N
const MAX_SHARED_EDGE_SEED_GAP_MM: f64 = 0.005;
// resource-cap: MAX_CORROBORATED_VERTEX_GAP_MM = N
pub(super) const MAX_CORROBORATED_VERTEX_GAP_MM: f64 = 0.005;
const MIN_CLOSED_SOLID_VOLUME_MM3: f64 = 1.0e-3;
const VOLUME_EDGE_STEPS: u32 = 4;
type AdmittedEdges = BTreeMap<usize, (usize, usize, usize)>;

#[derive(Clone, Copy)]
struct ComponentOutcome {
    appended: bool,
    closed_solid: bool,
}

fn closed_shell_signed_volume(patches: &[&Patch]) -> Option<f64> {
    let mut sum = [0.0_f64; 3];
    let mut vertex_count = 0_usize;
    for patch in patches {
        for side in &patch.sides {
            for (_, p) in side.vertices {
                sum[0] += p.x;
                sum[1] += p.y;
                sum[2] += p.z;
                vertex_count += 1;
            }
        }
    }
    let count = u32::try_from(vertex_count).ok()?;
    if count == 0 {
        return None;
    }
    let inv = f64::from(count).recip();
    let origin = Point3::new(sum[0] * inv, sum[1] * inv, sum[2] * inv);
    let mut six_volume = 0.0_f64;
    for patch in patches {
        let mut start = 0;
        let ends = patch
            .inner_starts
            .iter()
            .copied()
            .chain([patch.sides.len()]);
        let mut face_anchor = None;
        for end in ends {
            let sides = &patch.sides[start..end];
            start = end;
            let mut ring = Vec::new();
            for side in sides {
                let [lo, hi] = side.curve.full_knot_endpoints().endpoints();
                for step in 0..VOLUME_EDGE_STEPS {
                    let fraction = f64::from(step) / f64::from(VOLUME_EDGE_STEPS);
                    let f = if side.forward {
                        fraction
                    } else {
                        1.0 - fraction
                    };
                    let p = curve_point(&side.curve, interval_parameter([lo, hi], f))?;
                    ring.push(p.vector_from(origin));
                }
            }
            if ring.len() < 3 {
                return None;
            }
            let anchor = *face_anchor.get_or_insert(ring[0]);
            for index in 0..ring.len() {
                let a = ring[index] - anchor;
                let b = ring[(index + 1) % ring.len()] - anchor;
                six_volume += anchor.dot(a.cross(b));
            }
        }
    }
    six_volume.is_finite().then_some(six_volume / 6.0)
}

#[derive(Clone, Copy, Default)]
struct Reconciliation {
    vertex_repair: Option<f64>,
    seed_alignment: Option<f64>,
    retry: Option<f64>,
    replaced_edge: Option<f64>,
}

fn edge_discrepancy(a: &Use, b: &Use) -> f64 {
    let Some(same) = edge_alignment::edge_relation(a, b) else {
        return 0.0;
    };
    (0..=EDGE_SAMPLES)
        .filter_map(|step| {
            let fraction = f64::from(step) / f64::from(EDGE_SAMPLES);
            let a = curve_point(
                &a.curve,
                interval_parameter(a.curve.full_knot_endpoints().endpoints(), fraction),
            )?;
            let b = curve_point(
                &b.curve,
                interval_parameter(
                    b.curve.full_knot_endpoints().endpoints(),
                    if same { fraction } else { 1.0 - fraction },
                ),
            )?;
            Some(a.distance(b))
        })
        .fold(0.0, f64::max)
}

fn matches_edge(a: &Use, b: &Use) -> Option<bool> {
    matches_edge_within(a, b, GAP_MM)
}

fn matches_edge_within(a: &Use, b: &Use, tolerance: f64) -> Option<bool> {
    let same = edge_alignment::edge_relation(a, b)?;
    let [first, second] = [a, b].map(|side| CurveGauge::new(&side.curve));
    let at =
        |side: &Use, f: f64| interval_parameter(side.curve.full_knot_endpoints().endpoints(), f);
    (0..=EDGE_SAMPLES)
        .all(|step| {
            let f = f64::from(step) / f64::from(EDGE_SAMPLES);
            let g = if same { f } else { 1.0 - f };
            first.meets(at(a, f), &second, at(b, g), tolerance)
        })
        .then_some(same)
}

pub(super) struct TransferOutcome {
    pub(super) loss: Option<LossNote>,
    pub(super) complete_exact: bool,
}

pub(super) struct TransferInput<'a> {
    pub(super) patches: Vec<Patch>,
    pub(super) wires: Vec<super::wire_body::WireBody>,
    pub(super) body_roots: &'a BodyRoots,
    pub(super) containers: &'a BTreeMap<(usize, usize), (usize, usize)>,
    pub(super) tags: &'a BTreeMap<(usize, usize), u32>,
    pub(super) selected_face_count: usize,
    pub(super) selected_wire_count: usize,
    pub(super) unresolved_selected_groups: usize,
    pub(super) hidden_source: Option<usize>,
}

#[cfg(test)]
pub(super) fn append(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    patches: Vec<Patch>,
    refusal: &mut LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
    body_roots: &BodyRoots,
    (selected_face_count, unresolved_selected_groups): (usize, usize),
) -> Result<TransferOutcome, CodecError> {
    let empty_containers = BTreeMap::new();
    let no_tags = BTreeMap::new();
    append_with_wires(
        ir,
        annotations,
        TransferInput {
            patches,
            wires: Vec::new(),
            body_roots,
            containers: &empty_containers,
            tags: &no_tags,
            selected_face_count,
            selected_wire_count: 0,
            unresolved_selected_groups,
            hidden_source: None,
        },
        refusal,
        admission,
    )
}

pub(super) fn append_with_wires(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    input: TransferInput<'_>,
    refusal: &mut LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<TransferOutcome, CodecError> {
    let TransferInput {
        patches,
        wires,
        body_roots,
        containers,
        tags,
        selected_face_count,
        selected_wire_count,
        unresolved_selected_groups,
        hidden_source,
    } = input;
    let mut by_body = BTreeMap::<_, Vec<_>>::new();
    for patch in patches {
        by_body.entry(patch.body).or_default().push(patch);
    }
    let mut ordered_bodies = by_body.into_iter().collect::<Vec<_>>();
    ordered_bodies.sort_by_key(|((source, body), _)| {
        containers
            .get(&(*source, *body))
            .map_or((*source, *body, 0, *body), |&(container, order)| {
                (*source, container, order, *body)
            })
    });
    let mut count = 0;
    let mut closed_solids = 0;
    let mut inferred_senses = 0;
    let mut boundary_recovery = [(0_usize, 0.0_f64); 5];
    let mut reconciled = [0; 4];
    let mut max_discrepancy_mm = 0.0_f64;
    let (mut rolling_ball, mut offset, mut ruled, mut extrusion) = (0, 0, 0, 0);
    let (mut adjusted, mut max_shift_mm) = (0, 0.0_f64);
    for ((source, body), mut patches) in ordered_bodies {
        let roots = body_roots
            .get(&(source, body))
            .cloned()
            .unwrap_or_else(|| BTreeSet::from([body]));
        let mut edge_spans = BTreeMap::<usize, f64>::new();
        for patch in &patches {
            for side in &patch.sides {
                let span = side.vertices[0].1.distance(side.vertices[1].1);
                edge_spans
                    .entry(side.edge)
                    .and_modify(|maximum| *maximum = maximum.max(span))
                    .or_insert(span);
            }
        }
        let collapsed = |patch: &Patch| {
            patch.sides.iter().any(|side| {
                let span = side.vertices[0].1.distance(side.vertices[1].1);
                span <= GAP_MM && edge_spans[&side.edge] > span + GAP_MM
            })
        };
        patches.sort_by_key(|patch| (collapsed(patch), patch.priority));
        let mut reconciliations = BTreeMap::new();
        let selected = compatible_patches(&mut patches, &mut reconciliations);
        for &index in &selected {
            let gap = patches[index].recovery.endpoint_vertex_shift;
            if gap > 0.0 {
                let record = reconciliations.entry(index).or_default();
                record.vertex_repair = Some(record.vertex_repair.unwrap_or(0.0).max(gap));
            }
        }
        let mut by_edge = BTreeMap::<_, Vec<_>>::new();
        for &index in &selected {
            for side in &patches[index].sides {
                by_edge.entry(side.edge).or_default().push(index);
            }
        }
        let mut pending = selected;
        while let Some(start) = pending.pop_first() {
            let mut component = vec![start];
            let mut next = 0;
            while let Some(&index) = component.get(next) {
                next += 1;
                for side in &patches[index].sides {
                    for &neighbor in &by_edge[&side.edge] {
                        if pending.remove(&neighbor) {
                            component.push(neighbor);
                        }
                    }
                }
            }
            component.sort_unstable();
            let patches = component.iter().map(|&i| &patches[i]).collect::<Vec<_>>();
            for &root in &roots {
                let outcome = append_component(
                    ir,
                    annotations,
                    ComponentPlacement {
                        source,
                        root,
                        body,
                        container: containers.get(&(source, body)).map(|&(c, _)| c),
                        hidden: hidden_source == Some(source),
                    },
                    &patches,
                    tags,
                    admission,
                )?;
                if outcome.appended {
                    count += patches.len();
                    if outcome.closed_solid {
                        closed_solids += 1;
                    }
                    for index in &component {
                        if let Some(record) = reconciliations.get(index) {
                            for (count, gap) in reconciled.iter_mut().zip([
                                record.vertex_repair,
                                record.seed_alignment,
                                record.retry,
                                record.replaced_edge,
                            ]) {
                                if let Some(gap) = gap {
                                    *count += 1;
                                    max_discrepancy_mm = max_discrepancy_mm.max(gap);
                                }
                            }
                        }
                    }
                    for patch in &patches {
                        if let Some(extension) = patch.recovery.ruled_extension {
                            refusal.push_ruled_sheet_extension(
                                patch.face,
                                extension.original_v,
                                extension.recovered_v,
                                extension.max_extension_mm,
                                extension.from_face_bounds,
                            );
                        }
                        if !outcome.closed_solid {
                            if let Some(bounds) = patch.recovery.untransferred_plane_bounds {
                                refusal.push_plane_bounds_not_transferred(patch.face, bounds);
                            }
                        }
                        let accuracy_gap = patch
                            .sides
                            .iter()
                            .map(|side| side.lift_error_mm)
                            .filter(|&gap| gap > GAP_MM)
                            .fold(0.0_f64, f64::max);
                        for ((faces, largest), gap) in boundary_recovery.iter_mut().zip([
                            patch.recovery.rolling_extension_mm,
                            patch.recovery.affine_vertex_shift_mm,
                            accuracy_gap,
                            patch.recovery.spherical_station_shift_mm,
                            patch.recovery.spline_endpoint_shift_mm,
                        ]) {
                            if gap > 0.0 {
                                *faces += 1;
                                *largest = largest.max(gap);
                            }
                        }
                    }
                    inferred_senses += patches.iter().filter(|patch| patch.sense_inferred).count();
                    for fit in patches.iter().filter_map(|patch| patch.surface_fit) {
                        match fit {
                            SheetSurfaceFit::RollingBall { max_rail_shift_mm } => {
                                rolling_ball += 1;
                                adjusted += usize::from(max_rail_shift_mm > 0.0);
                                max_shift_mm = max_shift_mm.max(max_rail_shift_mm);
                            }
                            SheetSurfaceFit::Offset => offset += 1,
                            SheetSurfaceFit::Ruled => ruled += 1,
                            SheetSurfaceFit::Extrusion => extrusion += 1,
                        }
                    }
                }
            }
        }
    }
    if reconciled.iter().any(|&count| count != 0) {
        refusal.push_shared_boundary_reconciled(reconciled, max_discrepancy_mm);
    }
    for (code, (faces, gap)) in [
        CatiaLossCode::GeometryRollingSheetExtended,
        CatiaLossCode::TopologyAffineVertexReconciled,
        CatiaLossCode::GeometryParameterMapAccuracyInferred,
        CatiaLossCode::GeometrySphericalStationReadingInferred,
        CatiaLossCode::GeometrySplineEndpointReadingInferred,
    ]
    .into_iter()
    .zip(boundary_recovery)
    {
        if faces > 0 {
            refusal.push_sheet_boundary_recovery(code, faces, gap);
        }
    }
    if inferred_senses != 0 {
        refusal.push_owned_patch_sense_inferred(inferred_senses);
    }
    if closed_solids != 0 {
        refusal.push_closed_shell_solid_inferred(closed_solids);
    }
    if rolling_ball + offset + ruled + extrusion != 0 {
        refusal.push_sheet_surface_fitted(rolling_ball, offset, ruled, extrusion);
    }
    if adjusted != 0 {
        refusal.push_rolling_ball_rails_adjusted(adjusted, max_shift_mm);
    }
    let mut emitted_wire_count = 0usize;
    for wire in wires {
        if append_wire_body(
            ir,
            annotations,
            &wire,
            admission,
            hidden_source == Some(wire.source),
        )? {
            emitted_wire_count += 1;
        }
    }
    let complete_exact = (selected_face_count > 0 || selected_wire_count > 0)
        && unresolved_selected_groups == 0
        && closed_solids == 0
        && count == selected_face_count
        && emitted_wire_count == selected_wire_count
        && inferred_senses == 0
        && rolling_ball + offset + ruled + extrusion == 0
        && reconciled == [0; 4]
        && boundary_recovery.iter().all(|&(faces, _)| faces == 0);
    let loss = (!complete_exact && count != 0).then(|| {
        CatiaLossCode::TopologyOwnedPatchSubset.note(format!(
            "Transferred {count} bounded faces as sheet subsets of their native body rosters. The complete native body is retained."
        ))
    });
    Ok(TransferOutcome {
        loss,
        complete_exact,
    })
}

// Use the admitted vertex when a geometrically matching occurrence of the
// same edge corroborates it. Retain the independently fitted curve endpoints.
fn repair_corroborated_vertices(
    patch: &mut Patch,
    prior: &[Patch],
    vertices: &BTreeMap<usize, Point3>,
    edges: &AdmittedEdges,
    retry: bool,
) -> f64 {
    let mut repairs = BTreeMap::new();
    for side in &patch.sides {
        for &(vertex, point) in &side.vertices {
            let Some(&anchor) = vertices.get(&vertex) else {
                continue;
            };
            let gap = anchor.distance(point);
            if gap <= GAP_MM || gap > MAX_CORROBORATED_VERTEX_GAP_MM {
                continue;
            }
            let witnessed = patch.sides.iter().any(|witness| {
                let Some(&(1, face, edge)) = edges.get(&witness.edge) else {
                    return false;
                };
                let prior = &prior[face].sides[edge];
                let incoming = witness
                    .vertices
                    .iter()
                    .any(|&(id, point)| id == vertex && point.distance(anchor) <= GAP_MM);
                let inherited = retry
                    && prior
                        .vertices
                        .iter()
                        .zip(prior.curve.full_knot_endpoints().endpoints())
                        .any(|(&(id, point), parameter)| {
                            id == vertex
                                && point.distance(anchor) <= GAP_MM
                                && curve_point(&prior.curve, parameter).is_some_and(|end| {
                                    let gap = end.distance(anchor);
                                    gap > GAP_MM && gap <= MAX_CORROBORATED_VERTEX_GAP_MM
                                })
                        });
                (incoming || inherited) && matches_edge(prior, witness).is_some()
            });
            if witnessed {
                repairs.insert(vertex, anchor);
            }
        }
    }
    let mut max_gap_mm = 0.0_f64;
    for side in &mut patch.sides {
        for (vertex, point) in &mut side.vertices {
            if let Some(&anchor) = repairs.get(vertex) {
                let gap = point.distance(anchor);
                if gap <= MAX_CORROBORATED_VERTEX_GAP_MM {
                    max_gap_mm = max_gap_mm.max(gap);
                    *point = anchor;
                }
            }
        }
    }
    max_gap_mm
}

struct TrimEndpoint {
    face: usize,
    edge: usize,
    point: Point3,
}

fn endpoint_witnesses(patches: &[Patch]) -> BTreeMap<usize, Vec<TrimEndpoint>> {
    let mut witnesses = BTreeMap::<_, Vec<_>>::new();
    for patch in patches {
        for side in &patch.sides {
            for (&(vertex, _), parameter) in side
                .vertices
                .iter()
                .zip(side.curve.full_knot_endpoints().endpoints())
            {
                if let Some(point) = curve_point(&side.curve, parameter) {
                    witnesses.entry(vertex).or_default().push(TrimEndpoint {
                        face: patch.face,
                        edge: side.edge,
                        point,
                    });
                }
            }
        }
    }
    witnesses
}

fn has_trim_witnesses(
    face: usize,
    side: &Use,
    witnesses: &BTreeMap<usize, Vec<TrimEndpoint>>,
) -> bool {
    side.vertices
        .iter()
        .zip(side.curve.full_knot_endpoints().endpoints())
        .all(|(&(vertex, anchor), parameter)| {
            curve_point(&side.curve, parameter).is_some_and(|point| {
                point.distance(anchor) <= GAP_MM
                    || witnesses.get(&vertex).is_some_and(|ends| {
                        ends.iter().any(|end| {
                            end.face != face
                                && end.edge != side.edge
                                && end.point.distance(point) <= GAP_MM
                        })
                    })
            })
        })
}

fn compatible_patches(
    patches: &mut Vec<Patch>,
    reconciliations: &mut BTreeMap<usize, Reconciliation>,
) -> BTreeSet<usize> {
    let mut admitted = BTreeSet::<usize>::new();
    let mut vertices = BTreeMap::<usize, Point3>::new();
    let mut edges = AdmittedEdges::new();
    let witnesses = endpoint_witnesses(patches);
    // Keep the native candidate intact if admission fails after a partial repair.
    // The partially aligned reading remains available only as a deferred retry.
    let mut deferred = BTreeMap::new();
    for index in 0..patches.len() {
        let (prior, rest) = patches.split_at_mut(index);
        let mut candidate = rest[0].clone();
        let patch = &mut candidate;
        let rolling_boundary_retry =
            patch.priority == super::sheet_group::ROLLING_BOUNDARY_RETRY_PRIORITY;
        if rolling_boundary_retry && admitted.iter().any(|&i| prior[i].face == patch.face) {
            continue;
        }
        let vertex_gap = repair_corroborated_vertices(patch, prior, &vertices, &edges, false);
        let repaired_vertices = vertex_gap > 0.0;
        let mut local = BTreeMap::<usize, Point3>::new();
        let mut replacements = Vec::new();
        if !patch.sides.iter_mut().all(|side| {
            side.vertices.iter().all(|&(vertex, point)| {
                let existing = *local
                    .entry(vertex)
                    .or_insert_with(|| *vertices.get(&vertex).unwrap_or(&point));
                point.distance(existing) <= GAP_MM
            }) && match edges.get(&side.edge) {
                Some(&(1, face, side_index)) => {
                    let first = &prior[face].sides[side_index];
                    let native_bound = first
                        .inferred_accuracy
                        .iter()
                        .chain(&side.inferred_accuracy)
                        .map(|accuracy| accuracy.bound_mm)
                        .fold(0.0_f64, f64::max);
                    if matches_edge(first, side).is_some()
                        || edge_alignment::align(first, side, &patch.surface).is_some()
                    {
                        true
                    } else if native_bound > 0.0
                        && matches_edge_within(first, side, native_bound + GAP_MM).is_some()
                    {
                        if let Some(reprojected) =
                            edge_alignment::reproject(first, side, &patch.surface)
                        {
                            *side = reprojected;
                            true
                        } else if let Some(reprojected) =
                            edge_alignment::reproject(side, first, &prior[face].surface)
                        {
                            replacements.push((face, side_index, reprojected, None));
                            true
                        } else {
                            false
                        }
                    } else if rolling_boundary_retry || repaired_vertices {
                        false
                    } else {
                        let mut aligned = first.clone();
                        let surface = &prior[face].surface;
                        let ordinary = edge_alignment::align(side, &mut aligned, surface).is_some();
                        let seeded = !ordinary
                            && has_trim_witnesses(patch.face, side, &witnesses)
                            && edge_alignment::align_seed(side, &mut aligned, surface).is_some();
                        let closed = ordinary || seeded;
                        if closed {
                            replacements.push((
                                face,
                                side_index,
                                aligned,
                                seeded.then(|| edge_discrepancy(first, side)),
                            ));
                        }
                        closed
                    }
                }
                None => true,
                Some(_) => false,
            }
        }) {
            deferred.insert(index, (candidate, vertex_gap));
            continue;
        }
        if repaired_vertices {
            reconciliations.entry(index).or_default().vertex_repair = Some(vertex_gap);
        }
        for (face, side, aligned, gap) in replacements {
            prior[face].sides[side] = aligned;
            if let Some(gap) = gap {
                let admission = reconciliations.entry(index).or_default();
                admission.seed_alignment = Some(admission.seed_alignment.unwrap_or(0.0).max(gap));
                let changed = reconciliations.entry(face).or_default();
                changed.replaced_edge = Some(changed.replaced_edge.unwrap_or(0.0).max(gap));
            }
        }
        admitted.insert(index);
        vertices.extend(local);
        for (side_index, side) in patch.sides.iter().enumerate() {
            edges
                .entry(side.edge)
                .and_modify(|(count, _, _)| *count += 1)
                .or_insert((1, index, side_index));
        }
        rest[0] = candidate;
    }
    let mut admitted_faces = admitted
        .iter()
        .map(|&i| patches[i].face)
        .collect::<BTreeSet<_>>();
    let mut incident = BTreeMap::<usize, Vec<usize>>::new();
    for &index in &admitted {
        for side in &patches[index].sides {
            for &(id, _) in &side.vertices {
                incident.entry(id).or_default().push(index);
            }
        }
    }
    let mut pending: Vec<_> = (0..patches.len()).collect();
    loop {
        let before = admitted.len();
        let mut remaining = Vec::new();
        for index in pending {
            let patch = &patches[index];
            if admitted_faces.contains(&patch.face) {
                continue;
            }
            let retry = deferred
                .get(&index)
                .and_then(|(candidate, gap)| {
                    retry_shared_boundary(candidate, patches, &vertices, &edges, *gap)
                })
                .or_else(|| retry_shared_boundary(patch, patches, &vertices, &edges, 0.0))
                .or_else(|| {
                    let (centered, gap) = centered_candidate(patch, patches, &incident, &vertices)?;
                    retry_shared_boundary(&centered, patches, &vertices, &edges, gap)
                });
            let Some((retry, record)) = retry else {
                remaining.push(index);
                continue;
            };
            let index = patches.len();
            reconciliations.insert(index, record);
            for (side_index, side) in retry.sides.iter().enumerate() {
                for &(id, point) in &side.vertices {
                    incident.entry(id).or_default().push(index);
                    vertices.entry(id).or_insert(point);
                }
                edges
                    .entry(side.edge)
                    .and_modify(|(count, _, _)| *count += 1)
                    .or_insert((1, index, side_index));
            }
            admitted.insert(index);
            admitted_faces.insert(retry.face);
            patches.push(retry);
        }
        if admitted.len() == before || remaining.is_empty() {
            break;
        }
        pending = remaining;
    }
    reconcile_admitted_vertices(patches, &admitted, reconciliations);
    admitted
}

// The representative must satisfy each independently fitted endpoint at GAP_MM.
// A midpoint is admitted only after checking the entire incident set.
fn common_vertex_center(points: &[Point3]) -> Option<Point3> {
    let anchor = *points.first()?;
    if points.iter().all(|point| point.distance(anchor) <= GAP_MM) {
        return None;
    }
    let (a, b) = points
        .iter()
        .enumerate()
        .flat_map(|(i, a)| points[i + 1..].iter().map(move |b| (a, b)))
        .max_by(|(a, b), (c, d)| a.distance(**b).total_cmp(&c.distance(**d)))?;
    let center = Point3::new(a.x.midpoint(b.x), a.y.midpoint(b.y), a.z.midpoint(b.z));
    points
        .iter()
        .all(|point| point.distance(center) <= GAP_MM)
        .then_some(center)
}

fn centered_candidate(
    patch: &Patch,
    patches: &[Patch],
    incident: &BTreeMap<usize, Vec<usize>>,
    vertices: &BTreeMap<usize, Point3>,
) -> Option<(Patch, f64)> {
    let mut sites = patch
        .sides
        .iter()
        .flat_map(|side| side.vertices)
        .filter_map(|(id, point)| {
            let &anchor = vertices.get(&id)?;
            (point.distance(anchor) > GAP_MM).then_some((id, vec![anchor]))
        })
        .collect::<BTreeMap<_, _>>();
    if sites.is_empty() {
        return None;
    }
    let neighbors = sites
        .keys()
        .filter_map(|id| incident.get(id))
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>();
    for candidate in neighbors
        .into_iter()
        .map(|index| &patches[index])
        .chain([patch])
    {
        for side in &candidate.sides {
            for (&(id, point), t) in side
                .vertices
                .iter()
                .zip(side.curve.full_knot_endpoints().endpoints())
            {
                if let Some(sites) = sites.get_mut(&id) {
                    sites.push(point);
                    sites.push(curve_point(&side.curve, t)?);
                }
            }
        }
    }
    let centers = sites
        .into_iter()
        .filter_map(|(id, points)| common_vertex_center(&points).map(|point| (id, point)))
        .collect::<BTreeMap<_, _>>();
    let mut candidate = patch.clone();
    let mut gap = 0.0_f64;
    for side in &mut candidate.sides {
        for (id, point) in &mut side.vertices {
            if let Some(&center) = centers.get(id) {
                gap = gap.max(point.distance(center));
                *point = center;
            }
        }
    }
    (gap > 0.0).then_some((candidate, gap))
}

fn reconcile_admitted_vertices(
    patches: &mut [Patch],
    admitted: &BTreeSet<usize>,
    reconciliations: &mut BTreeMap<usize, Reconciliation>,
) {
    let mut sites = BTreeMap::<usize, Vec<Point3>>::new();
    for &index in admitted {
        for side in &patches[index].sides {
            for (&(vertex, point), parameter) in side
                .vertices
                .iter()
                .zip(side.curve.full_knot_endpoints().endpoints())
            {
                let sites = sites.entry(vertex).or_default();
                sites.push(point);
                if let Some(endpoint) = curve_point(&side.curve, parameter) {
                    sites.push(endpoint);
                }
            }
        }
    }
    let centers = sites
        .into_iter()
        .filter_map(|(vertex, points)| common_vertex_center(&points).map(|center| (vertex, center)))
        .collect::<BTreeMap<_, _>>();
    for &index in admitted {
        for side in &mut patches[index].sides {
            for (vertex, point) in &mut side.vertices {
                if let Some(&center) = centers.get(vertex) {
                    let gap = point.distance(center);
                    if gap > 0.0 {
                        let record = reconciliations.entry(index).or_default();
                        record.vertex_repair = Some(record.vertex_repair.unwrap_or(0.0).max(gap));
                        *point = center;
                    }
                }
            }
        }
    }
}

fn retry_shared_boundary(
    patch: &Patch,
    admitted: &[Patch],
    vertices: &BTreeMap<usize, Point3>,
    edges: &AdmittedEdges,
    seed_vertex_gap: f64,
) -> Option<(Patch, Reconciliation)> {
    let mut retry = Patch {
        sides: patch.sides.clone(),
        inner_starts: patch.inner_starts.clone(),
        surface: patch.surface.clone(),
        ..*patch
    };
    let vertex_gap = repair_corroborated_vertices(&mut retry, admitted, vertices, edges, true)
        .max(seed_vertex_gap);
    let mut record = Reconciliation {
        vertex_repair: (vertex_gap > 0.0).then_some(vertex_gap),
        ..Reconciliation::default()
    };
    let mut max_gap_mm = vertex_gap;
    let mut modified = vertex_gap > 0.0;
    for side in &mut retry.sides {
        match edges.get(&side.edge) {
            Some(&(1, face, edge)) => {
                let prior = &admitted[face].sides[edge];
                if matches_edge(prior, side).is_none() {
                    if edge_alignment::align(prior, side, &retry.surface).is_none() {
                        max_gap_mm = max_gap_mm.max(edge_discrepancy(prior, side));
                        matches_edge_within(prior, side, MAX_SHARED_EDGE_SEED_GAP_MM)?;
                        *side =
                            edge_alignment::reproject_corroborated(prior, side, &retry.surface)?;
                    }
                    modified = true;
                }
            }
            None => (),
            Some(_) => return None,
        }
    }
    let aligned_vertex_gap =
        repair_corroborated_vertices(&mut retry, admitted, vertices, edges, true);
    if aligned_vertex_gap > 0.0 {
        record.vertex_repair = Some(vertex_gap.max(aligned_vertex_gap));
        max_gap_mm = max_gap_mm.max(aligned_vertex_gap);
        modified = true;
    }
    let mut local = BTreeMap::new();
    for side in &retry.sides {
        for &(id, point) in &side.vertices {
            let existing = *local
                .entry(id)
                .or_insert_with(|| *vertices.get(&id).unwrap_or(&point));
            if point.distance(existing) > GAP_MM {
                return None;
            }
        }
    }
    if !modified {
        return None;
    }
    record.retry = Some(max_gap_mm);
    trimmed_face::holes_are_contained(&retry)?.then_some((retry, record))
}

#[derive(Clone, Copy)]
struct ComponentPlacement {
    source: usize,
    root: usize,
    body: usize,
    container: Option<usize>,
    hidden: bool,
}

fn append_component(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    placement: ComponentPlacement,
    patches: &[&Patch],
    tags: &BTreeMap<(usize, usize), u32>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<ComponentOutcome, CodecError> {
    let ComponentPlacement {
        source,
        root,
        body,
        container,
        hidden,
    } = placement;
    let rejected = ComponentOutcome {
        appended: false,
        closed_solid: false,
    };
    let mut vertices = BTreeMap::new();
    let mut vertex_gaps = BTreeMap::<usize, f64>::new();
    let mut edges = BTreeMap::<usize, Vec<(usize, &Use)>>::new();
    let mut orders = BTreeMap::new();
    for patch in patches {
        for side in &patch.sides {
            let parameters = side.curve.full_knot_endpoints().endpoints();
            for (&(vertex, point), parameter) in side.vertices.iter().zip(parameters) {
                let representative = vertices.entry(vertex).or_insert(point);
                if point.distance(*representative) > GAP_MM {
                    return Ok(rejected);
                }
                let Some(on_curve) = curve_point(&side.curve, parameter) else {
                    return Ok(rejected);
                };
                let gap = representative.distance(on_curve);
                vertex_gaps
                    .entry(vertex)
                    .and_modify(|old| *old = old.max(gap))
                    .or_insert(gap);
            }
            let uses = edges.entry(side.edge).or_default();
            let same = match uses.as_slice() {
                [] => true,
                [(_, first)] => {
                    let Some(same) = matches_edge(first, side) else {
                        return Ok(rejected);
                    };
                    same
                }
                _ => return Ok(rejected),
            };
            orders.insert((patch.face, side.edge), same);
            uses.push((patch.face, side));
        }
    }
    let manifold_closed = !edges.is_empty()
        && edges.values().all(|uses| {
            if let [(face_a, side_a), (face_b, side_b)] = uses.as_slice() {
                (side_a.forward == orders[&(*face_a, side_a.edge)])
                    != (side_b.forward == orders[&(*face_b, side_b.edge)])
            } else {
                false
            }
        });
    let signed_volume = if manifold_closed {
        closed_shell_signed_volume(patches)
    } else {
        None
    };
    let closed_solid =
        signed_volume.is_some_and(|volume| volume.abs() > MIN_CLOSED_SOLID_VOLUME_MM3);
    let affine_vertices = patches
        .iter()
        .filter(|patch| patch.recovery.affine_vertex_shift_mm > 0.0)
        .flat_map(|patch| &patch.sides)
        .flat_map(|side| side.vertices.map(|(id, _)| id))
        .collect::<BTreeSet<_>>();
    let mut inferred_fields = Vec::new();
    let first = patches[0].face;
    macro_rules! id {
        ($kind:ty, $label:literal, $offset:expr) => {
            <$kind>::mint(format!(
                concat!("catia:owned-patch:", $label, "#{}:{}:{}:{}:{}"),
                source, root, body, first, $offset
            ))
            .map_err(CodecError::malformed)?
        };
    }
    let mut admit = |key: cadmpeg_ir::annotations::AnnotationKey, offset: usize, role: &str| {
        admission.charge()?;
        annotate(
            annotations,
            key,
            "consolidated_owned_face",
            u64_from_index(offset),
            role,
            Exactness::Derived,
        )
    };
    let body_id = BodyId::mint(format!("catia:owned-patch:body#{source}:{root}"))
        .map_err(CodecError::malformed)?;
    let shell = id!(ShellId, "shell", body);
    let new_body = !ir
        .geometry
        .bodies
        .iter()
        .any(|candidate| candidate.id == body_id);
    let region = if let Some(container_pos) = container {
        RegionId::mint(format!(
            "catia:owned-patch:region#{source}:{root}:{container_pos}"
        ))
        .map_err(CodecError::malformed)?
    } else if closed_solid && !new_body {
        id!(RegionId, "region", body)
    } else {
        RegionId::mint(format!("catia:owned-patch:region#{source}:{root}"))
            .map_err(CodecError::malformed)?
    };
    let new_region = !ir
        .geometry
        .regions
        .iter()
        .any(|candidate| candidate.id == region);
    // Keep the first (exterior) shell of a region outward-oriented and any
    // subsequent (void/cavity) shells in the same class-60 container inward.
    let flip_shell = match signed_volume {
        Some(volume) if volume > MIN_CLOSED_SOLID_VOLUME_MM3 => !new_region,
        Some(volume) if volume < -MIN_CLOSED_SOLID_VOLUME_MM3 => new_region,
        _ => false,
    };
    if new_body {
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
            root,
            "bounded_face_subset",
        )?;
    }
    if new_region {
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&region),
            container.unwrap_or(if new_body { root } else { body }),
            "bounded_face_subset",
        )?;
    }
    admit(
        cadmpeg_ir::annotations::AnnotationKey::from(&shell),
        body,
        "bounded_face_subset",
    )?;
    let tolerance = cadmpeg_ir::scalar::PositiveLength::new(GAP_MM);
    for (vertex, point) in vertices {
        let point_id = id!(PointId, "point", vertex);
        let vertex_id = id!(VertexId, "vertex", vertex);
        let point = FinitePoint3::new(point)
            .ok_or_else(|| CodecError::malformed("CATIA patch vertex is non-finite"))?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&point_id),
            vertex,
            "lifted_boundary_vertex",
        )?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&vertex_id),
            vertex,
            "boundary_vertex",
        )?;
        if affine_vertices.contains(&vertex) {
            inferred_fields.push((
                cadmpeg_ir::annotations::AnnotationKey::from(&point_id),
                "position",
            ));
        }
        ir.geometry
            .points
            .push(Point::new(point_id.clone(), point, None));
        ir.geometry.vertices.push(Vertex {
            id: vertex_id,
            point: point_id,
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(vertex_gaps[&vertex].max(GAP_MM)),
        });
    }
    for (&edge, uses) in &edges {
        let side = uses[0].1;
        let curve = id!(CurveId, "curve", edge);
        let edge_id = id!(EdgeId, "edge", edge);
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&curve),
            edge,
            "fitted_boundary_curve",
        )?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&edge_id),
            edge,
            "boundary_edge",
        )?;
        let mut edge_accuracy_mm = GAP_MM;
        for (_, occurrence) in uses {
            if occurrence.lift_error_mm > GAP_MM {
                let accuracy = occurrence.inferred_accuracy.ok_or_else(|| {
                    CodecError::malformed("CATIA repaired edge has no inferred accuracy")
                })?;
                edge_accuracy_mm = edge_accuracy_mm.max(accuracy.bound_mm + GAP_MM);
                admit(
                    cadmpeg_ir::annotations::AnnotationKey::from(&edge_id),
                    accuracy.source,
                    "parameter_map_accuracy",
                )?;
            }
        }
        let tolerance = cadmpeg_ir::scalar::PositiveLength::new(edge_accuracy_mm);
        if edge_accuracy_mm > GAP_MM {
            inferred_fields.push((
                cadmpeg_ir::annotations::AnnotationKey::from(&edge_id),
                "tolerance",
            ));
        }
        ir.geometry.curves.push(Curve {
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(side.curve.clone())),
            parameter_range: None,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id,
            carrier: EdgeCarrier::new(
                Some(curve),
                Some(side.curve.full_knot_endpoints().endpoints()),
            )
            .map_err(CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id!(VertexId, "vertex", side.vertices[0].0),
                id!(VertexId, "vertex", side.vertices[1].0),
            )),
            tolerance,
        });
    }
    let mut faces = Vec::new();
    for patch in patches {
        let face = id!(FaceId, "face", patch.face);
        let ring = id!(LoopId, "loop", patch.face);
        let surface = id!(SurfaceId, "surface", patch.face);
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&face),
            patch.face,
            "roster_face",
        )?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&ring),
            patch.face,
            "outer_boundary",
        )?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&surface),
            patch.face,
            "face_surface",
        )?;
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(patch.surface.clone()),
            source_object: tags
                .get(&(source, patch.face))
                .map(|tag| cgm_source("face", *tag))
                .transpose()?,
        });
        let outer = ring.clone();
        let mut inner_rings = Vec::new();
        let mut start = 0;
        let ends = patch
            .inner_starts
            .iter()
            .copied()
            .chain([patch.sides.len()]);
        for (index, end) in ends.enumerate() {
            let sides = &patch.sides[start..end];
            start = end;
            let ring = if index != 0 {
                let id = id!(LoopId, "inner-loop", format_args!("{}:{index}", patch.face));
                admit(
                    cadmpeg_ir::annotations::AnnotationKey::from(&id),
                    patch.face,
                    "inner_boundary",
                )?;
                inner_rings.push(id.clone());
                id
            } else {
                outer.clone()
            };
            let mut coedges = Vec::new();
            for side in sides {
                let id = id!(
                    CoedgeId,
                    "coedge",
                    format_args!("{}:{}", patch.face, side.edge)
                );
                let neighbor = edges[&side.edge]
                    .iter()
                    .find(|(other, _)| *other != patch.face);
                let radial_next = if let Some((other, _)) = neighbor {
                    id!(CoedgeId, "coedge", format_args!("{}:{}", other, side.edge))
                } else {
                    id.clone()
                };
                admit(
                    cadmpeg_ir::annotations::AnnotationKey::from(&id),
                    side.edge,
                    "boundary_occurrence",
                )?;
                let pcurve = id!(
                    PcurveId,
                    "pcurve",
                    format_args!("{}:{}", patch.face, side.edge)
                );
                admit(
                    cadmpeg_ir::annotations::AnnotationKey::from(&pcurve),
                    side.edge,
                    "boundary_surface_curve",
                )?;
                ir.geometry.pcurves.push(Pcurve {
                    id: pcurve.clone(),
                    geometry: side.pcurve.clone(),
                    metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
                });
                let [lo, hi] = side.curve.full_knot_endpoints().endpoints();
                let range = if orders[&(patch.face, side.edge)] {
                    [lo, hi]
                } else {
                    [hi, lo]
                };
                let range = DirectedParameterRange::new(range).map_err(CodecError::malformed)?;
                coedges.push(id.clone());
                ir.geometry.coedges.push(Coedge {
                    id,
                    owner_loop: ring.clone(),
                    edge: id!(EdgeId, "edge", side.edge),
                    radial_next,
                    sense: sense((side.forward == orders[&(patch.face, side.edge)]) != flip_shell),
                    pcurves: vec![PcurveUse {
                        pcurve,
                        isoparametric: None,
                        parameter_range: Some(range),
                    }],
                    use_curve: None,
                });
            }
            if flip_shell {
                coedges.reverse();
            }
            ir.geometry.loops.push(Loop {
                id: ring.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(
                    LoopRing::new(coedges, Vec::new()).map_err(CodecError::malformed)?,
                ),
            });
        }
        ir.geometry.faces.push(Face {
            id: face.clone(),
            shell: shell.clone(),
            surface,
            sense: sense(patch.forward != flip_shell),
            loops: FaceLoops::classified(outer, inner_rings),
            name: None,
            color: None,
            tolerance,
        });
        faces.push(face);
    }
    for (id, field) in inferred_fields {
        annotations.field_exactness(id, field, Exactness::Inferred)?;
    }
    for (face, patch) in faces.iter().zip(patches) {
        if patch.sense_inferred {
            annotations.field_exactness(face, "sense", Exactness::Inferred)?;
        }
    }
    if faces.is_empty() {
        return Err(CodecError::malformed(
            cadmpeg_ir::members::BodySelectionError::Empty,
        ));
    }
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    if let Some(owner) = ir
        .geometry
        .regions
        .iter_mut()
        .find(|owner| owner.id == region)
    {
        owner.push_shell(shell);
    } else {
        ir.geometry
            .regions
            .push(Region::new(region, body_id.clone(), vec![shell]));
    }
    if new_body {
        if hidden {
            annotations.field_exactness(&body_id, "visible", Exactness::Derived)?;
        }
        ir.geometry.bodies.push(Body {
            id: body_id,
            kind: if closed_solid {
                BodyKind::Solid
            } else {
                BodyKind::Sheet
            },
            transform: None,
            name: None,
            color: None,
            visible: hidden.then_some(false),
            unstated: None,
        });
    } else if !closed_solid {
        if let Some(existing) = ir
            .geometry
            .bodies
            .iter_mut()
            .find(|existing| existing.id == body_id)
        {
            existing.kind = BodyKind::Sheet;
        }
    }
    Ok(ComponentOutcome {
        appended: true,
        closed_solid,
    })
}

fn append_wire_body(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    wire: &super::wire_body::WireBody,
    admission: &mut FamilyEntityAdmission<'_, '_>,
    hidden: bool,
) -> Result<bool, CodecError> {
    if wire.edges.is_empty() {
        return Ok(false);
    }
    macro_rules! id {
        ($ty:ident, $kind:literal, $part:expr) => {
            $ty::mint(format!(
                concat!("catia:owned-wire:", $kind, "#{}:{}:{}"),
                wire.source, wire.root, $part
            ))
            .map_err(CodecError::malformed)?
        };
    }
    let body_id = id!(BodyId, "body", wire.root);
    if ir.geometry.bodies.iter().any(|body| body.id == body_id) {
        return Ok(false);
    }
    let region_id = id!(RegionId, "region", wire.root);
    let shell_id = id!(ShellId, "shell", wire.root);
    let mut admit = |key: cadmpeg_ir::annotations::AnnotationKey, pos: usize, tag: &str| {
        admission.charge()?;
        annotate(
            annotations,
            key,
            "owned_wire",
            u64_from_index(pos),
            tag,
            Exactness::ByteExact,
        )
    };
    admit(
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        wire.root,
        "wire_body",
    )?;
    admit(
        cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
        wire.root,
        "wire_region",
    )?;
    admit(
        cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
        wire.root,
        "wire_shell",
    )?;
    let mut vertices = BTreeMap::<usize, Point3>::new();
    let mut vertex_gaps = BTreeMap::<usize, f64>::new();
    for edge in &wire.edges {
        for &(vid, point) in &edge.vertices {
            if let Some(&prior) = vertices.get(&vid) {
                let gap = prior.distance(point);
                vertex_gaps
                    .entry(vid)
                    .and_modify(|max_gap| *max_gap = max_gap.max(gap))
                    .or_insert(gap);
            } else {
                vertices.insert(vid, point);
                vertex_gaps.insert(vid, 0.0);
            }
        }
    }
    for (vid, point) in vertices {
        let point_id = id!(PointId, "point", vid);
        let vertex_id = id!(VertexId, "vertex", vid);
        let finite = FinitePoint3::new(point)
            .ok_or_else(|| CodecError::malformed("CATIA wire vertex is non-finite"))?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&point_id),
            vid,
            "wire_point",
        )?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&vertex_id),
            vid,
            "wire_vertex",
        )?;
        ir.geometry
            .points
            .push(Point::new(point_id.clone(), finite, None));
        ir.geometry.vertices.push(Vertex {
            id: vertex_id,
            point: point_id,
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(vertex_gaps[&vid].max(GAP_MM)),
        });
    }
    let mut edge_ids = Vec::new();
    for edge in &wire.edges {
        let curve_id = id!(CurveId, "curve", edge.edge);
        let edge_id = id!(EdgeId, "edge", edge.edge);
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&curve_id),
            edge.edge,
            "wire_curve",
        )?;
        admit(
            cadmpeg_ir::annotations::AnnotationKey::from(&edge_id),
            edge.edge,
            "wire_edge",
        )?;
        ir.geometry.curves.push(Curve {
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(edge.curve.clone())),
            parameter_range: None,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id.clone(),
            carrier: EdgeCarrier::new(
                Some(curve_id),
                Some(edge.curve.full_knot_endpoints().endpoints()),
            )
            .map_err(CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id!(VertexId, "vertex", edge.vertices[0].0),
                id!(VertexId, "vertex", edge.vertices[1].0),
            )),
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(GAP_MM),
        });
        edge_ids.push(edge_id);
    }
    ir.geometry.shells.push(Shell::with_members(
        shell_id.clone(),
        region_id.clone(),
        edge_ids,
        Vec::new(),
    ));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    if hidden {
        annotations.field_exactness(&body_id, "visible", Exactness::Derived)?;
    }
    ir.geometry.bodies.push(Body {
        id: body_id,
        kind: BodyKind::Wire,
        transform: None,
        name: None,
        color: None,
        visible: hidden.then_some(false),
        unstated: None,
    });
    Ok(true)
}

fn sense(forward: bool) -> Sense {
    if forward {
        Sense::Forward
    } else {
        Sense::Reversed
    }
}

#[cfg(test)]
mod tests;
