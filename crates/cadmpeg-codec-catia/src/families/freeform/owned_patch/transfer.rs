// SPDX-License-Identifier: Apache-2.0
//! Transfer bounded patches as sheet components with shared native edges.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod component;
mod shell_nesting;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::insert_unique;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::roster::BodyRoots;
use crate::admission::FamilyEntityAdmission;
use crate::assemble::{annotate, cgm_source};
use crate::loss::CatiaLossCode;
use crate::nurbs::LaneRefusals;

use self::component::Component;
use super::curve_gauge::CurveGauge;
use super::{
    curve_point, edge_alignment, interval_parameter, midpoint_of_ends, trimmed_face, Patch,
    SheetSurfaceFit, Use, GAP_MM,
};

const EDGE_SAMPLES: u32 = 40;
// resource-cap: MAX_SHARED_EDGE_SEED_GAP_MM = N
const MAX_SHARED_EDGE_SEED_GAP_MM: f64 = 0.005;
// resource-cap: MAX_CORROBORATED_VERTEX_GAP_MM = N
pub(super) const MAX_CORROBORATED_VERTEX_GAP_MM: f64 = 0.005;
/// The face and side that admitted each edge. `None` is an edge that two sides
/// use.
type AdmittedEdges = BTreeMap<usize, Option<(usize, usize)>>;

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
                interval_parameter(a.curve.full_knot_endpoints(), fraction),
            )?;
            let b = curve_point(
                &b.curve,
                interval_parameter(
                    b.curve.full_knot_endpoints(),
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
    let at = |side: &Use, f: f64| interval_parameter(side.curve.full_knot_endpoints(), f);
    (0..=EDGE_SAMPLES)
        .all(|step| {
            let f = f64::from(step) / f64::from(EDGE_SAMPLES);
            let g = if same { f } else { 1.0 - f };
            first.meets(at(a, f), &second, at(b, g), tolerance)
        })
        .then_some(same)
}

/// A component that is ready for its transfer.
struct ReadComponent<'p> {
    source: usize,
    body: usize,
    roots: BTreeSet<usize>,
    container: Option<usize>,
    component: Component<'p>,
    reconciliations: Vec<Reconciliation>,
}

/// The region that took a component, for the shells inside it.
struct PlacedShell {
    region: RegionId,
    cavity: bool,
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
    let mut components = Vec::new();
    let mut count = 0_usize;
    let mut closed_solids = 0_usize;
    let mut inferred_senses = 0_usize;
    let mut boundary_recovery = [(0_usize, 0.0_f64); 5];
    let mut reconciled = [0_usize; 4];
    let mut max_discrepancy_mm = 0.0_f64;
    let (mut rolling_ball, mut offset, mut ruled, mut extrusion) =
        (0_usize, 0_usize, 0_usize, 0_usize);
    let (mut adjusted, mut max_shift_mm) = (0_usize, 0.0_f64);
    for ((source, body), patches) in &mut ordered_bodies {
        let (source, body) = (*source, *body);
        let roots = body_roots
            .get(&(source, body))
            .cloned()
            .unwrap_or_else(|| BTreeSet::from([body]));
        let alternates = patches
            .extract_if(.., |p| p.recovery.full_rolling_retry)
            .collect::<Vec<_>>();
        let mut edge_spans = BTreeMap::<usize, f64>::new();
        for patch in patches.iter() {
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
        let mut selected = compatible_patches(patches, &mut reconciliations);
        recover_rolling_neighbors(patches, &mut selected, alternates, &mut reconciliations);
        for &index in &selected {
            let gap = patches[index].recovery.endpoint_vertex_shift;
            if gap > 0.0 {
                let record = reconciliations.entry(index).or_default();
                record.vertex_repair = Some(record.vertex_repair.unwrap_or(0.0).max(gap));
            }
        }
        let patches = &*patches;
        let selected = selected.into_iter().collect::<Vec<_>>();
        let uses = selected.iter().enumerate().flat_map(|(position, &index)| {
            patches[index]
                .sides
                .iter()
                .map(move |side| (position, side.edge))
        });
        let labels = disjoint_set::labels(selected.len(), uses);
        for component in disjoint_set::groups(&labels) {
            let component = component
                .into_iter()
                .map(|position| selected[position])
                .collect::<Vec<_>>();
            let members = component.iter().map(|&i| &patches[i]).collect();
            let Some(read) = Component::read(members)? else {
                continue;
            };
            components.push(ReadComponent {
                source,
                body,
                roots: roots.clone(),
                container: containers.get(&(source, body)).map(|&(c, _)| c),
                component: read,
                reconciliations: component
                    .iter()
                    .filter_map(|index| reconciliations.remove(index))
                    .collect(),
            });
        }
    }
    let around = shells_around_components(&components)?;
    let mut placed = BTreeMap::<(usize, usize), PlacedShell>::new();
    for index in outer_first(&around) {
        let read = &components[index];
        let patches = &read.component.patches;
        let closed_solid = read.component.volume.is_some();
        for &root in &read.roots {
            let cavity_of = around[index]
                .iter()
                .find_map(|&outer| placed.get(&(outer, root)))
                .filter(|outer| !outer.cavity)
                .map(|outer| outer.region.clone());
            let cavity = cavity_of.is_some();
            let region = append_component(
                ir,
                annotations,
                ComponentPlacement {
                    source: read.source,
                    root,
                    body: read.body,
                    container: read.container,
                    cavity_of,
                    hidden: hidden_source == Some(read.source),
                },
                &read.component,
                tags,
                admission,
            )?;
            placed.insert((index, root), PlacedShell { region, cavity });
            count = count
                .checked_add(patches.len())
                .ok_or_else(|| CodecError::malformed("CATIA transferred patch count overflow"))?;
            if closed_solid {
                closed_solids = closed_solids
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("CATIA closed solid count overflow"))?;
            }
            for record in &read.reconciliations {
                for (count, gap) in reconciled.iter_mut().zip([
                    record.vertex_repair,
                    record.seed_alignment,
                    record.retry,
                    record.replaced_edge,
                ]) {
                    if let Some(gap) = gap {
                        *count = count.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("CATIA reconciliation count overflow")
                        })?;
                        max_discrepancy_mm = max_discrepancy_mm.max(gap);
                    }
                }
            }
            for patch in patches {
                if let Some(extension) = patch.recovery.ruled_extension {
                    refusal.push_ruled_sheet_extension(
                        patch.face,
                        extension.original_v,
                        extension.recovered_v,
                        extension.max_extension_mm,
                        extension.from_face_bounds,
                    );
                }
                if !closed_solid {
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
                        *faces = faces.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("CATIA boundary recovery count overflow")
                        })?;
                        *largest = largest.max(gap);
                    }
                }
            }
            inferred_senses = inferred_senses
                .checked_add(patches.iter().filter(|patch| patch.sense_inferred).count())
                .ok_or_else(|| CodecError::malformed("CATIA inferred sense count overflow"))?;
            for fit in patches.iter().filter_map(|patch| patch.surface_fit) {
                match fit {
                    SheetSurfaceFit::RollingBall { max_rail_shift_mm } => {
                        rolling_ball = rolling_ball.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("CATIA rolling-ball fit count overflow")
                        })?;
                        if max_rail_shift_mm > 0.0 {
                            adjusted = adjusted.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("CATIA adjusted rail count overflow")
                            })?;
                        }
                        max_shift_mm = max_shift_mm.max(max_rail_shift_mm);
                    }
                    SheetSurfaceFit::Offset => {
                        offset = offset.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("CATIA offset fit count overflow")
                        })?;
                    }
                    SheetSurfaceFit::Ruled => {
                        ruled = ruled.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("CATIA ruled fit count overflow")
                        })?;
                    }
                    SheetSurfaceFit::Extrusion => {
                        extrusion = extrusion.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("CATIA extrusion fit count overflow")
                        })?;
                    }
                }
            }
        }
    }
    if reconciled.iter().any(|&count| count != 0) {
        let [vertex, seed, retry, replaced] = reconciled;
        refusal.push_note(
            CatiaLossCode::TopologySharedBoundaryReconciled,
            format!(
                "Chose reconciled native shared-boundary readings for emitted faces with vertex repair on {vertex} faces, seed alignment on {seed} faces, and shared-edge retry on {retry} faces. Replaced shared curves on {replaced} previously admitted faces. Largest discrepancy was {max_discrepancy_mm:.9} mm. Faces can occur in more than one path count."
            ),
        );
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
    let fitted_count = rolling_ball
        .checked_add(offset)
        .and_then(|n| n.checked_add(ruled))
        .and_then(|n| n.checked_add(extrusion))
        .ok_or_else(|| CodecError::malformed("CATIA fitted surface count overflow"))?;
    if fitted_count != 0 {
        refusal.push_sheet_surface_fitted(rolling_ball, offset, ruled, extrusion);
    }
    if adjusted != 0 {
        refusal.push_rolling_ball_rails_adjusted(adjusted, max_shift_mm);
    }
    let mut emitted_wire_count = 0_usize;
    for wire in wires {
        if append_wire_body(
            ir,
            annotations,
            &wire,
            admission,
            hidden_source == Some(wire.source),
        )? {
            emitted_wire_count = emitted_wire_count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("CATIA emitted wire count overflow"))?;
        }
    }
    let complete_exact = (selected_face_count > 0 || selected_wire_count > 0)
        && unresolved_selected_groups == 0
        && closed_solids == 0
        && count == selected_face_count
        && emitted_wire_count == selected_wire_count
        && inferred_senses == 0
        && fitted_count == 0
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

/// For each component, the closed shells of its container around it, the
/// smallest first.
fn shells_around_components(
    components: &[ReadComponent<'_>],
) -> Result<Vec<Vec<usize>>, CodecError> {
    let mut closed = BTreeMap::<_, Vec<usize>>::new();
    for (index, read) in components.iter().enumerate() {
        if let (Some(container), Some(_)) = (read.container, read.component.volume) {
            let shells = closed.entry((read.source, container)).or_default();
            shells.push(index);
        }
    }
    let mut around = vec![Vec::new(); components.len()];
    for shells in closed.values().filter(|shells| shells.len() > 1) {
        let patches = shells
            .iter()
            .map(|&index| components[index].component.patches.as_slice())
            .collect::<Vec<_>>();
        for (&index, outer) in shells.iter().zip(shell_nesting::shells_around(&patches)?) {
            around[index] = outer.into_iter().map(|place| shells[place]).collect();
        }
    }
    Ok(around)
}

/// The stored order, with the shells around a shell moved before it.
fn outer_first(around: &[Vec<usize>]) -> Vec<usize> {
    let mut order = Vec::new();
    let mut listed = vec![false; around.len()];
    for (index, outer) in around.iter().enumerate() {
        for &next in outer.iter().rev().chain([&index]) {
            if !std::mem::replace(&mut listed[next], true) {
                order.push(next);
            }
        }
    }
    order
}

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
                let Some(&Some((face, edge))) = edges.get(&witness.edge) else {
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
                        .zip(prior.curve.full_knot_endpoints())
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
            for (&(vertex, _), parameter) in
                side.vertices.iter().zip(side.curve.full_knot_endpoints())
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
        .zip(side.curve.full_knot_endpoints())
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

fn recover_rolling_neighbors(
    patches: &mut Vec<Patch>,
    selected: &mut BTreeSet<usize>,
    mut alternates: Vec<Patch>,
    reconciliations: &mut BTreeMap<usize, Reconciliation>,
) {
    if alternates.is_empty() {
        return;
    }
    let mut faces = BTreeSet::new();
    let mut live = AdmittedEdges::new();
    let mut vertices = BTreeMap::new();
    for &i in selected.iter() {
        let p = &patches[i];
        faces.insert(p.face);
        for (j, s) in p.sides.iter().enumerate() {
            insert_unique(&mut live, s.edge, (i, j));
            for (id, pt) in s.vertices {
                vertices.entry(id).or_insert(pt);
            }
        }
    }
    // Establish the best witnessed boundaries first. A newly admitted
    // neighbor may supply the missing trim of a smaller patch.
    alternates.sort_by_key(|p| {
        std::cmp::Reverse(
            p.sides
                .iter()
                .filter(|s| live.get(&s.edge).is_some_and(Option::is_some))
                .count(),
        )
    });
    for mut alt in alternates {
        if faces.contains(&alt.face) {
            continue;
        }
        let mut gap = 0.0_f64;
        let mut shared = BTreeSet::new();
        let mut replacements = Vec::new();
        let valid = alt.sides.iter_mut().all(|s| {
            if let Some(peer) = live.get(&s.edge) {
                let Some((i, j)) = *peer else {
                    return false;
                };
                let prior = &patches[i].sides[j];
                let discrepancy = edge_discrepancy(prior, s);
                gap = gap.max(discrepancy);
                if let Some(projected) = edge_alignment::reproject(prior, s, &alt.surface) {
                    *s = projected;
                } else if let Some((projected, restricted)) =
                    edge_alignment::recover_mapped(prior, s, &alt.surface, &patches[i].surface)
                {
                    if let Some(other) = restricted {
                        replacements.push((i, j, other, discrepancy));
                    }
                    *s = projected;
                } else if let Some(projected) =
                    edge_alignment::reproject(s, prior, &patches[i].surface)
                {
                    replacements.push((i, j, projected, discrepancy));
                } else {
                    return false;
                }
                if !shared.insert(s.edge) {
                    return false;
                }
            }
            (edge_alignment::fits_surface(s, &alt.surface)
                || (live.contains_key(&s.edge)
                    && s.lift_error_mm > GAP_MM
                    && s.inferred_accuracy
                        .is_some_and(|a| s.lift_error_mm <= a.bound_mm + GAP_MM)))
                && s.vertices
                    .iter()
                    .all(|(v, p)| vertices.get(v).is_some_and(|q| p.distance(*q) <= GAP_MM))
        });
        if !valid || shared.len() < 2 {
            continue;
        }
        if !preserves_holes(patches, &replacements) {
            continue;
        }
        for (i, j, other, discrepancy) in replacements {
            let record = reconciliations.entry(i).or_default();
            record.replaced_edge = Some(record.replaced_edge.unwrap_or_default().max(discrepancy));
            patches[i].sides[j] = other;
        }
        let i = patches.len();
        for (j, s) in alt.sides.iter().enumerate() {
            insert_unique(&mut live, s.edge, (i, j));
        }
        selected.insert(i);
        faces.insert(alt.face);
        reconciliations.entry(i).or_default().retry = Some(gap);
        patches.push(alt);
    }
}

fn compatible_patches(
    patches: &mut Vec<Patch>,
    reconciliations: &mut BTreeMap<usize, Reconciliation>,
) -> BTreeSet<usize> {
    let mut admitted = BTreeSet::<usize>::new();
    let mut admitted_faces = BTreeSet::new();
    let mut vertices = BTreeMap::<usize, Point3>::new();
    let mut edges = AdmittedEdges::new();
    let witnesses = endpoint_witnesses(patches);
    let mut deferred = BTreeMap::new();
    for index in 0..patches.len() {
        let (prior, rest) = patches.split_at_mut(index);
        let mut candidate = rest[0].clone();
        let patch = &mut candidate;
        let rolling_boundary_retry =
            patch.priority == super::sheet_group::ROLLING_BOUNDARY_RETRY_PRIORITY;
        if admitted_faces.contains(&patch.face) {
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
                Some(&Some((face, side_index))) => {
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
        admitted_faces.insert(patch.face);
        vertices.extend(local);
        for (side_index, side) in patch.sides.iter().enumerate() {
            insert_unique(&mut edges, side.edge, (index, side_index));
        }
        rest[0] = candidate;
    }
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
            let Some(BoundaryRetry {
                patch: retry,
                record,
                changes,
            }) = retry
            else {
                remaining.push(index);
                continue;
            };
            let index = patches.len();
            for (face, edge, side, gap) in changes {
                patches[face].sides[edge] = side;
                let r = reconciliations.entry(face).or_default();
                r.replaced_edge = Some(r.replaced_edge.unwrap_or_default().max(gap));
            }
            reconciliations.insert(index, record);
            for (side_index, side) in retry.sides.iter().enumerate() {
                for &(id, point) in &side.vertices {
                    incident.entry(id).or_default().push(index);
                    vertices.entry(id).or_insert(point);
                }
                insert_unique(&mut edges, side.edge, (index, side_index));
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
    fit_recovered_ends(patches, &admitted, reconciliations);
    admitted
}

/// A changed corner can also select another occurrence of an adjoining edge.
/// Use the same vertex representatives as transfer, and commit a replacement
/// only when every incident surface can carry the corrected curve.
fn fit_recovered_ends(
    patches: &mut [Patch],
    admitted: &BTreeSet<usize>,
    records: &mut BTreeMap<usize, Reconciliation>,
) {
    let affected = admitted
        .iter()
        .copied()
        .filter(|&i| {
            patches[i].recovery.endpoint_vertex_shift > 0.
                || patches[i].recovery.wide_edge
                || matches!(patches[i].surface_fit, Some(SheetSurfaceFit::Extrusion))
        })
        .flat_map(|i| &patches[i].sides)
        .flat_map(|side| side.vertices.map(|v| v.0))
        .collect::<BTreeSet<_>>();
    if affected.is_empty() {
        return;
    }
    let mut edges = BTreeMap::<_, Vec<_>>::new();
    let mut vertices = BTreeMap::new();
    for &i in admitted {
        for (j, side) in patches[i].sides.iter().enumerate() {
            for (id, pt) in side.vertices {
                vertices.entry(id).or_insert(pt);
            }
            if side.vertices.iter().any(|v| affected.contains(&v.0)) {
                edges.entry(side.edge).or_default().push((i, j));
            }
        }
    }
    for uses in edges.values() {
        let (i, j) = uses[0];
        let mut edge = patches[i].sides[j].clone();
        let ends = edge.vertices.map(|(id, _)| vertices[&id]);
        let Some((curve, gap)) = edge_alignment::at_vertices(&edge, ends) else {
            continue;
        };
        edge.curve = curve;
        let changes = uses
            .iter()
            .map(|&(a, b)| {
                let patch = &patches[a];
                edge_alignment::on_recovered_curve(&edge, &patch.sides[b], &patch.surface)
            })
            .collect::<Option<Vec<_>>>();
        if let Some(changes) = changes {
            for (&(a, b), next) in uses.iter().zip(changes) {
                patches[a].sides[b] = next;
                let r = records.entry(a).or_default();
                r.replaced_edge = Some(r.replaced_edge.unwrap_or_default().max(gap));
            }
        }
    }
}

fn common_vertex_center(points: &[Point3]) -> Option<Point3> {
    let anchor = *points.first()?;
    if points.iter().all(|point| point.distance(anchor) <= GAP_MM) {
        return None;
    }
    midpoint_of_ends(points)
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
            for (&(id, point), t) in side.vertices.iter().zip(side.curve.full_knot_endpoints()) {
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
            for (&(vertex, point), parameter) in
                side.vertices.iter().zip(side.curve.full_knot_endpoints())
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

struct BoundaryRetry {
    patch: Patch,
    record: Reconciliation,
    changes: Vec<(usize, usize, Use, f64)>,
}

fn retry_shared_boundary(
    patch: &Patch,
    admitted: &[Patch],
    vertices: &BTreeMap<usize, Point3>,
    edges: &AdmittedEdges,
    seed_vertex_gap: f64,
) -> Option<BoundaryRetry> {
    let mut changes = Vec::new();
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
            Some(&Some((face, edge))) => {
                let prior = &admitted[face].sides[edge];
                if matches_edge(prior, side).is_none() {
                    if edge_alignment::align(prior, side, &retry.surface).is_none() {
                        max_gap_mm = max_gap_mm.max(edge_discrepancy(prior, side));
                        if matches_edge_within(prior, side, MAX_SHARED_EDGE_SEED_GAP_MM).is_none() {
                            if !matches!(
                                retry.surface,
                                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(_)
                            ) || !prior.vertices.iter().all(|(id, p)| {
                                side.vertices
                                    .iter()
                                    .any(|(v, q)| id == v && p.distance(*q) <= GAP_MM)
                            }) {
                                return None;
                            }
                            *side = edge_alignment::reproject(prior, side, &retry.surface)?;
                            modified = true;
                            continue;
                        }
                        if let Some(projected) =
                            edge_alignment::reproject_corroborated(prior, side, &retry.surface)
                        {
                            *side = projected;
                        } else {
                            let (left, right) = edge_alignment::shared_center(
                                prior,
                                side,
                                &admitted[face].surface,
                                &retry.surface,
                            )?;
                            changes.push((face, edge, left, edge_discrepancy(prior, side)));
                            *side = right;
                        }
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
    if !trimmed_face::holes_are_contained(&retry) {
        return None;
    }
    preserves_holes(admitted, &changes).then_some(BoundaryRetry {
        patch: retry,
        record,
        changes,
    })
}

fn preserves_holes(admitted: &[Patch], changes: &[(usize, usize, Use, f64)]) -> bool {
    let mut affected = BTreeMap::new();
    for (face, edge, side, _) in changes {
        if !admitted[*face].inner_starts.is_empty() {
            let prior = affected
                .entry(*face)
                .or_insert_with(|| admitted[*face].clone());
            prior.sides[*edge] = side.clone();
        }
    }
    affected.values().all(trimmed_face::holes_are_contained)
}

struct ComponentPlacement {
    source: usize,
    root: usize,
    body: usize,
    container: Option<usize>,
    /// The region of the shell in which this closed shell is a cavity.
    cavity_of: Option<RegionId>,
    hidden: bool,
}

/// Returns the region that holds the shell of the component.
fn append_component(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    placement: ComponentPlacement,
    component: &Component<'_>,
    tags: &BTreeMap<(usize, usize), u32>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<RegionId, CodecError> {
    let ComponentPlacement {
        source,
        root,
        body,
        container,
        cavity_of,
        hidden,
    } = placement;
    let Component {
        patches,
        vertices,
        vertex_gaps,
        edges,
        orders,
        volume,
    } = component;
    let closed_solid = volume.is_some();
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
    let kind = if closed_solid {
        BodyKind::Solid
    } else {
        BodyKind::Sheet
    };
    let region_exists = |region: &RegionId| {
        let regions = &ir.geometry.regions;
        regions.iter().any(|candidate| candidate.id == *region)
    };
    let mut region = RegionId::mint(match container {
        Some(container) => format!("catia:owned-patch:region#{source}:{root}:{container}"),
        None => format!("catia:owned-patch:region#{source}:{root}"),
    })
    .map_err(CodecError::malformed)?;
    let cavity = cavity_of.is_some();
    if let Some(around) = cavity_of {
        region = around;
    } else if closed_solid && region_exists(&region) {
        region = id!(RegionId, "region", body);
    }
    let new_region = !region_exists(&region);
    let flip_shell = volume.is_some_and(|volume| (volume > 0.0) == cavity);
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
    for (&vertex, &point) in vertices {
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
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(vertex_gaps[&vertex].max(GAP_MM)),
            ..Vertex::new(vertex_id, point_id)
        });
    }
    let surfaces = patches
        .iter()
        .map(|p| (p.face, &p.surface))
        .collect::<BTreeMap<_, _>>();
    for (&edge, uses) in edges {
        let side = uses[0].1;
        let range = side.curve.full_knot_endpoints();
        let rail = uses.iter().find_map(|&(face, occurrence)| {
            let candidate = edge_alignment::tip_rail(
                occurrence,
                surfaces[&face],
                range,
                orders[&(face, edge)],
            )?;
            let (candidate, gap) =
                edge_alignment::pin_ends(&candidate, side.vertices.map(|(id, _)| vertices[&id]))?;
            if gap > GAP_MM {
                return None;
            }
            for &(other, prior) in uses {
                if !edge_alignment::rail_matches(
                    &candidate,
                    prior,
                    surfaces[&other],
                    orders[&(other, edge)],
                ) {
                    return None;
                }
            }
            Some(candidate)
        });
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
        ir.geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                rail.unwrap_or_else(|| side.curve.clone()),
            )),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id!(VertexId, "vertex", side.vertices[0].0),
                id!(VertexId, "vertex", side.vertices[1].0),
            )),
            tolerance,
            ..Edge::new(
                edge_id,
                EdgeCarrier::new(Some(curve), Some(side.curve.full_knot_endpoints()))
                    .map_err(CodecError::malformed)?,
            )
        });
    }
    let mut faces = Vec::new();
    let first_coedge = ir.geometry.coedges.len();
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
            source_object: tags
                .get(&(source, patch.face))
                .map(|tag| cgm_source("face", *tag))
                .transpose()?,
            ..Surface::new(
                surface.clone(),
                SurfaceGeometry::Solved(patch.surface.clone()),
            )
        });
        let outer = ring.clone();
        let mut inner_rings = Vec::new();
        for (index, sides) in patch.rings().enumerate() {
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
                let pcurve_use = PcurveUse::over(
                    pcurve,
                    side.curve.full_knot_endpoints(),
                    side.forward == flip_shell,
                )
                .map_err(CodecError::malformed)?;
                coedges.push(id.clone());
                ir.geometry.coedges.push(Coedge {
                    pcurves: vec![pcurve_use],
                    ..Coedge::new(
                        id.clone(),
                        ring.clone(),
                        id!(EdgeId, "edge", side.edge),
                        id,
                        sense((side.forward == orders[&(patch.face, side.edge)]) != flip_shell),
                    )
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
            tolerance,
            ..Face::new(
                face.clone(),
                shell.clone(),
                surface,
                sense(patch.forward != flip_shell),
                FaceLoops::classified(outer, inner_rings),
            )
        });
        faces.push(face);
    }
    radial_rings::link(&mut ir.geometry.coedges[first_coedge..]);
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
            .push(Region::new(region.clone(), body_id.clone(), vec![shell]));
    }
    if new_body {
        if hidden {
            annotations.field_exactness(&body_id, "visible", Exactness::Derived)?;
        }
        ir.geometry.bodies.push(Body {
            visible: hidden.then_some(false),
            ..Body::new(body_id, kind)
        });
    } else if let Some(existing) = ir
        .geometry
        .bodies
        .iter_mut()
        .find(|existing| existing.id == body_id && existing.kind != kind)
    {
        existing.kind = BodyKind::General;
    }
    Ok(region)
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
            Exactness::Derived,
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
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(vertex_gaps[&vid].max(GAP_MM)),
            ..Vertex::new(vertex_id, point_id)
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
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(edge.curve.clone())),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id!(VertexId, "vertex", edge.vertices[0].0),
                id!(VertexId, "vertex", edge.vertices[1].0),
            )),
            tolerance: cadmpeg_ir::scalar::PositiveLength::new(GAP_MM),
            ..Edge::new(
                edge_id.clone(),
                EdgeCarrier::new(Some(curve_id), Some(edge.curve.full_knot_endpoints()))
                    .map_err(CodecError::malformed)?,
            )
        });
        edge_ids.push(edge_id);
    }
    if hidden {
        annotations.field_exactness(&body_id, "visible", Exactness::Derived)?;
    }
    let ids = WireBodyIds {
        body: body_id,
        region: region_id,
        shell: shell_id,
    };
    if let Some(body) = ir.geometry.push_wire_body(ids, edge_ids, Vec::new()) {
        body.visible = hidden.then_some(false);
    }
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
