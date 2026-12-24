// SPDX-License-Identifier: Apache-2.0
//! Resolve unbounded circular and elliptic edge intervals from incident
//! revolution-surface boundary loops, complementary two-edge circular loops,
//! and unambiguous face-box evidence.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, EllipseCurve};
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::math::Vector3;

use crate::families::standard::records::{
    StandardCurveGeometry, StandardCurveSupport, StandardFaceBounds,
};
use crate::families::standard::topology::StandardTopology;

use super::arc_bounds;
use super::loop_winding::{
    arcs_to_turn, sample_curve_uv, Flip, LoopEdge, RevolutionChart, DOCUMENT_WINDING, ROW_WINDING,
};
use super::{
    analytic_surface_uv, ordered_range, rational_pcurve_arc, standard_analytic_curve_angle,
    standard_circle_axis_from_carrier, unwrap_angle, witness_arc_end, CadIr, CurveGeometry,
    CurveId, DecodeContext, HashMap, Point3, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry, SurfaceId, ANALYTIC_CURVE_ENDPOINT_TOLERANCE, CYLINDER_PLANE_CONIC_TOLERANCE,
    EPS_STANDARD_DECODE_GEOMETRY,
};
use crate::families::standard::decode::sphere_charts;

const AZIMUTH_ENDPOINT_MARGIN_RAD: f64 = 1.0e-3;
pub(super) const AXIS_PARALLEL_TOLERANCE: f64 = 1.0e-4;
const BOX_DISAMBIGUATION_RATIO: f64 = 10.0;
const BOX_MAX_EXCESS_FRACTION: f64 = 0.05;
const BOX_MAX_EXCESS_MM: f64 = 0.5;

pub(in crate::families::standard::decode) struct CylindricalArcInputs<'a> {
    pub(in crate::families::standard::decode) ir: &'a CadIr,
    pub(in crate::families::standard::decode) bindings: &'a [(SurfaceId, bool, usize)],
    pub(in crate::families::standard::decode) surface_indices: &'a HashMap<SurfaceId, usize>,
    pub(in crate::families::standard::decode) curve_indices: &'a HashMap<CurveId, usize>,
    pub(in crate::families::standard::decode) supports: &'a [StandardCurveSupport],
    pub(in crate::families::standard::decode) face_bounds: &'a [Option<StandardFaceBounds>],
    pub(in crate::families::standard::decode) topology: &'a StandardTopology,
    /// Rows whose stored display samples selected the interval. No pass or
    /// repair replaces it.
    pub(in crate::families::standard::decode) sampled: &'a [bool],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::families::standard::decode) struct RecoveredArc {
    pub(in crate::families::standard::decode) range: [f64; 2],
    pub(in crate::families::standard::decode) bounds_excess: Option<f64>,
    pub(in crate::families::standard::decode) antipodal_inferred: bool,
}

pub(in crate::families::standard::decode) fn ranges(
    ctx: &DecodeContext<'_>,
    inputs: &CylindricalArcInputs<'_>,
    endpoints: impl Fn(usize) -> [Point3; 2],
    vertex_position: impl Fn(usize) -> Point3,
) -> Result<BTreeMap<usize, Option<RecoveredArc>>, cadmpeg_core::CodecError> {
    let CylindricalArcInputs {
        ir,
        bindings,
        surface_indices,
        curve_indices,
        supports,
        face_bounds,
        topology,
        sampled,
    } = *inputs;
    let is_sampled = |row: usize| sampled.get(row).copied().unwrap_or(false);
    let mut recovered = BTreeMap::<usize, Option<RecoveredArc>>::new();
    let mut active_ranges = BTreeMap::<usize, [f64; 2]>::new();
    let mut conflicted = BTreeSet::<usize>::new();
    for (row, edge) in ir.geometry.edges.iter().enumerate() {
        if let Some(range) = edge.param_range() {
            active_ranges.insert(row, range.get());
        }
    }

    let mut edge_incident_faces = vec![BTreeSet::<usize>::new(); ir.geometry.edges.len()];
    for (face_idx, face_topology) in topology.faces().iter().enumerate() {
        for boundary in face_topology.boundaries() {
            for cu in boundary.coedges() {
                if let Some(slot) = edge_incident_faces.get_mut(cu.edge_row) {
                    slot.insert(face_idx);
                }
            }
        }
    }
    for (row, support) in supports.iter().enumerate() {
        if let Some(slot) = edge_incident_faces.get_mut(row) {
            slot.insert(support.faces[0]);
            slot.insert(support.faces[1]);
        }
    }

    let edge_curve_geom = |row: usize| -> Option<&CurveGeometry> {
        let curve = ir.geometry.edges.get(row)?.curve()?;
        Some(&ir.geometry.curves[*curve_indices.get(curve)?].geometry)
    };
    let edge_circle = |row: usize| -> Option<&CircleCurve> {
        match edge_curve_geom(row)? {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => Some(circle),
            _ => None,
        }
    };
    let edge_ellipse = |row: usize| -> Option<&EllipseCurve> {
        match edge_curve_geom(row)? {
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)) => Some(ellipse),
            _ => None,
        }
    };

    // Pre-pass: invalidate pre-assigned circular arc ranges that contradict
    // topology so the fixed-point solver below can re-assign consistent arcs:
    //  1) Two-edge circular loops where both edges chose the SAME overlapping
    //     arc instead of complementary arcs (degenerate zero-area loop).
    //  2) Coaxial circular edges on a revolution-surface loop that strictly
    //     contain another vertex of a co-circular edge on the same circle.
    let mut invalidated = BTreeSet::<usize>::new();
    for face_topology in topology.faces() {
        for boundary in face_topology.boundaries() {
            let [u0, u1] = boundary.coedges() else {
                continue;
            };
            let (e0, e1) = (u0.edge_row, u1.edge_row);
            if e0 == e1 {
                continue;
            }
            let (Some(&r0), Some(&r1)) = (active_ranges.get(&e0), active_ranges.get(&e1)) else {
                continue;
            };
            let (Some(c0), Some(c1)) = (edge_circle(e0), edge_circle(e1)) else {
                continue;
            };
            if !same_circle_carrier(c0, c1)
                || !same_distinct_unordered_pair(endpoints(e0), endpoints(e1))
            {
                continue;
            }
            if circles_overlap_same_arc(c0, r0, c1, r1) {
                invalidated.insert(e0);
                invalidated.insert(e1);
            }
        }
    }
    for (face, face_topology) in topology.faces().iter().enumerate() {
        let Some(surface) = bindings
            .get(face)
            .and_then(|(id, _, _)| surface_indices.get(id))
            .and_then(|&idx| ir.geometry.surfaces.get(idx))
            .map(|s| &s.geometry)
        else {
            continue;
        };
        if !matches!(
            surface,
            SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Cylinder(_)
                    | SolvedSurfaceGeometry::Cone(_)
                    | SolvedSurfaceGeometry::Torus(_)
                    | SolvedSurfaceGeometry::Sphere(_)
            )
        ) {
            continue;
        }
        for boundary in face_topology.boundaries() {
            let coedges = boundary.coedges();
            for cu in coedges {
                let row = cu.edge_row;
                let (Some(&range), Some(circle)) = (active_ranges.get(&row), edge_circle(row))
                else {
                    continue;
                };
                let ends = endpoints(row);
                if ends[0].distance(ends[1]) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
                    continue;
                }
                let center = circle.center().get();
                let reference = *circle.frame().reference().as_raw();
                let tangent = circle.frame().axis().as_raw().cross(reference);
                let overlaps_cocircular = coedges.iter().any(|other| {
                    let other_row = other.edge_row;
                    if other_row == row {
                        return false;
                    }
                    let Some(other_circle) = edge_circle(other_row) else {
                        return false;
                    };
                    if !same_circle_carrier(circle, other_circle) {
                        return false;
                    }
                    let other_ends = endpoints(other_row);
                    other_ends.into_iter().any(|pt| {
                        if pt.distance(ends[0]) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                            || pt.distance(ends[1]) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                        {
                            return false;
                        }
                        let v = pt.vector_from(center);
                        let theta = v.dot(tangent).atan2(v.dot(reference));
                        theta.is_finite() && angle_strictly_in_periodic_arc(theta, range)
                    })
                });
                if overlaps_cocircular {
                    invalidated.insert(row);
                }
            }
        }
    }
    for row in invalidated {
        if is_sampled(row) {
            continue;
        }
        active_ranges.remove(&row);
    }

    let commit_proposals = |proposals: BTreeMap<usize, Option<RecoveredArc>>,
                            recovered: &mut BTreeMap<usize, Option<RecoveredArc>>,
                            active_ranges: &mut BTreeMap<usize, [f64; 2]>,
                            conflicted: &mut BTreeSet<usize>|
     -> bool {
        let mut changed = false;
        for (row, arc) in proposals {
            if active_ranges.contains_key(&row) || conflicted.contains(&row) {
                continue;
            }
            match arc {
                Some(arc) => {
                    let directed = arc.range;
                    let ordered = if directed[0] <= directed[1] {
                        directed
                    } else {
                        [directed[1], directed[0]]
                    };
                    active_ranges.insert(row, ordered);
                    recovered.insert(row, Some(arc));
                    changed = true;
                }
                None => {
                    conflicted.insert(row);
                    recovered.insert(row, None);
                }
            }
        }
        changed
    };

    loop {
        // Pass 1: Coaxial cylinder/cone/torus boundary loop witnesses
        // (covers both 4-edge generator-checked cylinder strips and multi-edge
        // curved faces, for circles and oblique cylinder-plane ellipses).
        let mut proposals = BTreeMap::<usize, Option<RecoveredArc>>::new();
        for (face, face_topology) in topology.faces().iter().enumerate() {
            let Some(surface) = bindings
                .get(face)
                .and_then(|(id, _, _)| surface_indices.get(id))
                .and_then(|&idx| ir.geometry.surfaces.get(idx))
                .map(|s| &s.geometry)
            else {
                continue;
            };
            // A sphere states no axis, so azimuth on it is not a boundary relation.
            let SurfaceGeometry::Solved(solved) = surface else {
                continue;
            };
            let Some((surf_origin, surf_axis)) = solved.revolution_axis() else {
                continue;
            };
            let (surf_origin, surf_axis) = (surf_origin.get(), *surf_axis.as_raw());
            let cyl_ref = match solved {
                SolvedSurfaceGeometry::Cylinder(cylinder) => Some(cylinder),
                _ => None,
            };
            for boundary in face_topology.boundaries() {
                let coedges = boundary.coedges();
                if let (Some(cylinder), [a, b, c, d]) = (cyl_ref, coedges) {
                    let is_line = |edge: usize| {
                        matches!(supports[edge].geometry, StandardCurveGeometry::Line)
                    };
                    let strip_pair = if is_line(b.edge_row) && is_line(d.edge_row) {
                        Some(([a.edge_row, c.edge_row], [b.edge_row, d.edge_row]))
                    } else if is_line(a.edge_row) && is_line(c.edge_row) {
                        Some(([b.edge_row, d.edge_row], [a.edge_row, c.edge_row]))
                    } else {
                        None
                    };
                    if let Some(([first, second], generators)) = strip_pair {
                        if edge_circle(first).is_some() && edge_circle(second).is_some() {
                            if generators.into_iter().any(|edge| {
                                let [start, end] = endpoints(edge);
                                end.vector_from(start)
                                    .cross(*cylinder.frame().axis().as_raw())
                                    .norm()
                                    > ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                            }) {
                                for edge in [first, second] {
                                    if !active_ranges.contains_key(&edge) {
                                        proposals.insert(edge, None);
                                    }
                                }
                                continue;
                            }
                            let (target, witness, range) =
                                match [active_ranges.get(&first), active_ranges.get(&second)] {
                                    [None, Some(&range)] => (first, second, range),
                                    [Some(&range), None] => (second, first, range),
                                    _ => continue,
                                };
                            if conflicted.contains(&target) {
                                continue;
                            }
                            if let (Some(target_circle), Some(witness_circle)) =
                                (edge_circle(target), edge_circle(witness))
                            {
                                if let Some(range) = translated_range(
                                    surface,
                                    target_circle,
                                    endpoints(target),
                                    witness_circle,
                                    endpoints(witness),
                                    range,
                                ) {
                                    merge_proposal(&mut proposals, target, range);
                                }
                            }
                            continue;
                        }
                    }
                }
                let mut unranged_targets = Vec::new();
                for cu in coedges {
                    let row = cu.edge_row;
                    if active_ranges.contains_key(&row) || conflicted.contains(&row) {
                        continue;
                    }
                    if edge_circle(row).is_some()
                        || (cyl_ref.is_some() && edge_ellipse(row).is_some())
                    {
                        unranged_targets.push(row);
                    }
                }
                if unranged_targets.is_empty() {
                    continue;
                }
                let witnesses = collect_loop_witness_points(
                    ctx,
                    coedges,
                    &active_ranges,
                    &edge_curve_geom,
                    &endpoints,
                )?;
                if witnesses.is_empty() {
                    continue;
                }
                for target in unranged_targets {
                    let target_ends = endpoints(target);
                    if target_ends[0].distance(target_ends[1]) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                    {
                        continue;
                    }
                    let proposed = if let Some(circle) = edge_circle(target) {
                        let witnesses = witnesses
                            .iter()
                            .map(|&(row, point)| ArcWitness {
                                point,
                                beside: row != target
                                    && edge_circle(row)
                                        .is_some_and(|other| same_circle_carrier(circle, other)),
                            })
                            .collect::<Vec<_>>();
                        circle_range_from_revolution_witnesses(
                            surf_origin,
                            surf_axis,
                            circle,
                            target_ends,
                            &witnesses,
                        )
                    } else if let (Some(cylinder), Some(ellipse)) = (cyl_ref, edge_ellipse(target))
                    {
                        let witnesses = witnesses
                            .iter()
                            .map(|&(_, point)| point)
                            .collect::<Vec<_>>();
                        ellipse_range_from_cylinder_witnesses(
                            cylinder,
                            ellipse,
                            target_ends,
                            &witnesses,
                        )
                    } else {
                        None
                    };
                    if let Some(range) = proposed {
                        merge_proposal(&mut proposals, target, range);
                    }
                }
            }
        }
        if commit_proposals(
            proposals,
            &mut recovered,
            &mut active_ranges,
            &mut conflicted,
        ) {
            continue;
        }

        // Pass 2: Complementary 2-edge circular loops where one edge is ranged
        // and the other shares the same circle and endpoints.
        let mut proposals = BTreeMap::<usize, Option<RecoveredArc>>::new();
        for face_topology in topology.faces() {
            for boundary in face_topology.boundaries() {
                let [u0, u1] = boundary.coedges() else {
                    continue;
                };
                let (e0, e1) = (u0.edge_row, u1.edge_row);
                if e0 == e1 {
                    continue;
                }
                let (Some(c0), Some(c1)) = (edge_circle(e0), edge_circle(e1)) else {
                    continue;
                };
                if !same_circle_carrier(c0, c1) {
                    continue;
                }
                let (known_row, known_circle, known_range, target_row, target_circle) =
                    match (active_ranges.get(&e0), active_ranges.get(&e1)) {
                        (Some(&r), None) => (e0, c0, r, e1, c1),
                        (None, Some(&r)) => (e1, c1, r, e0, c0),
                        _ => continue,
                    };
                if conflicted.contains(&target_row) {
                    continue;
                }
                let known_ends = endpoints(known_row);
                let target_ends = endpoints(target_row);
                if !same_distinct_unordered_pair(known_ends, target_ends) {
                    continue;
                }
                if let Some(range) = complementary_circle_range(
                    known_circle,
                    known_range,
                    target_circle,
                    target_ends,
                ) {
                    merge_proposal(&mut proposals, target_row, range);
                }
            }
        }
        if commit_proposals(
            proposals,
            &mut recovered,
            &mut active_ranges,
            &mut conflicted,
        ) {
            continue;
        }

        // Pass 3: Unambiguous face-box disambiguation for unranged circular and
        // elliptic edges where tessellation box shortfall prevented exact-zero
        // fitting.
        let mut proposals = BTreeMap::<usize, Option<RecoveredArc>>::new();
        for (row, incident_faces) in edge_incident_faces.iter().enumerate() {
            if active_ranges.contains_key(&row) || conflicted.contains(&row) {
                continue;
            }
            let ends = endpoints(row);
            if ends[0].distance(ends[1]) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
                continue;
            }
            let bounds = incident_bounds(incident_faces, face_bounds);
            let proposed = if let Some(circle) = edge_circle(row) {
                unambiguous_box_circle_range(circle, ends, &bounds)
            } else if let Some(ellipse) = edge_ellipse(row) {
                unambiguous_box_ellipse_range(ellipse, ends, &bounds).map(|range| (range, None))
            } else {
                None
            };
            if let Some((range, bounds_excess)) = proposed {
                merge_proposal_with_excess(&mut proposals, row, range, bounds_excess);
            }
        }
        if commit_proposals(
            proposals,
            &mut recovered,
            &mut active_ranges,
            &mut conflicted,
        ) {
            continue;
        }

        // Pass 4: Complementary 2-edge circular loop pair breaking where both
        // edges remain unranged (antipodal semicircles or non-antipodal
        // complementary arcs invalidated by overlap). Resolves one pair at a
        // time and re-enters Pass 1 so cylinder/cone walls propagate the
        // choice consistently to the opposite rim.
        let mut broke_pair = false;
        'pair_search: for (face_idx, face_topology) in topology.faces().iter().enumerate() {
            for boundary in face_topology.boundaries() {
                let [u0, u1] = boundary.coedges() else {
                    continue;
                };
                let (e0, e1) = (u0.edge_row, u1.edge_row);
                if e0 == e1
                    || active_ranges.contains_key(&e0)
                    || active_ranges.contains_key(&e1)
                    || conflicted.contains(&e0)
                    || conflicted.contains(&e1)
                {
                    continue;
                }
                let (Some(c0), Some(c1)) = (edge_circle(e0), edge_circle(e1)) else {
                    continue;
                };
                if !same_circle_carrier(c0, c1) {
                    continue;
                }
                let ends0 = endpoints(e0);
                let ends1 = endpoints(e1);
                if !same_distinct_unordered_pair(ends0, ends1) {
                    continue;
                }
                let Some(AntipodalAssignment {
                    ranges: [r0, r1],
                    inferred,
                }) = assign_antipodal_semicircle_pair(
                    face_idx,
                    (e0, c0, ends0),
                    (e1, c1, ends1),
                    supports,
                    face_bounds,
                )
                else {
                    continue;
                };
                let mut proposals = BTreeMap::new();
                proposals.insert(
                    e0,
                    Some(RecoveredArc {
                        range: r0,
                        bounds_excess: None,
                        antipodal_inferred: inferred,
                    }),
                );
                proposals.insert(
                    e1,
                    Some(RecoveredArc {
                        range: r1,
                        bounds_excess: None,
                        antipodal_inferred: inferred,
                    }),
                );
                if commit_proposals(
                    proposals,
                    &mut recovered,
                    &mut active_ranges,
                    &mut conflicted,
                ) {
                    broke_pair = true;
                    break 'pair_search;
                }
            }
        }
        if !broke_pair {
            break;
        }
    }

    repair_revolution_single_wire_winding(
        ctx,
        &WindingRepairInputs {
            ir,
            bindings,
            surface_indices,
            edge_incident_faces: &edge_incident_faces,
            face_bounds,
            topology,
            sampled,
        },
        &edge_curve_geom,
        &edge_circle,
        (&endpoints, &vertex_position),
        &mut active_ranges,
        &mut recovered,
    )?;

    Ok(recovered)
}

struct WindingRepairInputs<'a> {
    ir: &'a CadIr,
    bindings: &'a [(SurfaceId, bool, usize)],
    surface_indices: &'a HashMap<SurfaceId, usize>,
    edge_incident_faces: &'a [BTreeSet<usize>],
    face_bounds: &'a [Option<StandardFaceBounds>],
    topology: &'a StandardTopology,
    sampled: &'a [bool],
}

fn repair_revolution_single_wire_winding<'a>(
    ctx: &DecodeContext<'_>,
    inputs: &WindingRepairInputs<'_>,
    edge_curve_geom: &impl Fn(usize) -> Option<&'a CurveGeometry>,
    edge_circle: &impl Fn(usize) -> Option<&'a CircleCurve>,
    (endpoints, vertex_position): (&impl Fn(usize) -> [Point3; 2], &impl Fn(usize) -> Point3),
    active_ranges: &mut BTreeMap<usize, [f64; 2]>,
    recovered: &mut BTreeMap<usize, Option<RecoveredArc>>,
) -> Result<(), cadmpeg_core::CodecError> {
    use std::f64::consts::TAU;

    let WindingRepairInputs {
        ir,
        bindings,
        surface_indices,
        edge_incident_faces,
        face_bounds,
        topology,
        sampled,
    } = *inputs;
    let is_sampled = |row: usize| sampled.get(row).copied().unwrap_or(false);
    let bounds_of = |row: usize| incident_bounds(&edge_incident_faces[row], face_bounds);

    let mut flipped_edges = BTreeSet::<usize>::new();

    for (face, face_topology) in topology.faces().iter().enumerate() {
        let [boundary] = face_topology.boundaries() else {
            continue;
        };
        let Some(chart) = bindings
            .get(face)
            .and_then(|(id, _, _)| surface_indices.get(id))
            .and_then(|&idx| ir.geometry.surfaces.get(idx))
            .and_then(|s| RevolutionChart::of(&s.geometry))
        else {
            continue;
        };

        let coedges = boundary.coedges();
        if coedges.len() < 3 {
            continue;
        }

        let mut loop_edges = Vec::with_capacity(coedges.len());
        let mut complete = true;
        for cu in coedges {
            let row = cu.edge_row;
            let fixed = is_sampled(row);
            let raw_ends = endpoints(row);
            let open_ends = raw_ends[0].distance(raw_ends[1]) > ANALYTIC_CURVE_ENDPOINT_TOLERANCE;
            let p_start = vertex_position(cu.start_vertex);
            let p_end = vertex_position(cu.end_vertex);
            let (Some(uv0), Some(uv1)) = (chart.uv(p_start), chart.uv(p_end)) else {
                complete = false;
                break;
            };
            let Some(curve) = edge_curve_geom(row) else {
                complete = false;
                break;
            };
            let solved = match curve {
                CurveGeometry::Solved(s) => Some(s),
                CurveGeometry::Procedural { cache: Some(s), .. } => Some(s),
                CurveGeometry::Procedural { cache: None, .. } => None,
            };
            match solved {
                Some(SolvedCurveGeometry::Line(_)) => {
                    loop_edges.push(LoopEdge::line(row, uv0, uv1));
                }
                Some(SolvedCurveGeometry::Circle(circle)) => {
                    let default_range = active_ranges.get(&row).copied().or_else(|| {
                        open_ends
                            .then(|| circle_directed_arcs(circle, raw_ends))
                            .flatten()
                            .map(shorter_arc)
                    });
                    let Some(range) = default_range else {
                        complete = false;
                        break;
                    };
                    if chart.is_coaxial(circle) && open_ends {
                        let du = chart.coaxial_turn(circle, range, p_start);
                        let flip = circle_directed_arcs(circle, raw_ends)
                            .filter(|_| !fixed)
                            .map(|arcs| {
                                let turned = other_arc(arcs, range);
                                let flipped_du = if du > 0.0 { du - TAU } else { du + TAU };
                                let bounds = bounds_of(row);
                                Flip {
                                    range: turned,
                                    du: flipped_du,
                                    pts: vec![[0.0, uv0[1]], [flipped_du, uv1[1]]],
                                    box_gap: [
                                        circle_bounds_excess(circle, range, &bounds),
                                        circle_bounds_excess(
                                            circle,
                                            ordered_range(turned),
                                            &bounds,
                                        ),
                                    ],
                                }
                            });
                        loop_edges.push(LoopEdge {
                            flip,
                            ..LoopEdge::straight(row, du, uv0, uv1)
                        });
                    } else {
                        let Some(path) = sample_curve_uv(ctx, curve, range, p_start, &chart)?
                        else {
                            complete = false;
                            break;
                        };
                        loop_edges.push(LoopEdge::sampled(row, path));
                    }
                }
                Some(SolvedCurveGeometry::Ellipse(ellipse)) => {
                    let default_range = active_ranges.get(&row).copied().or_else(|| {
                        open_ends
                            .then(|| ellipse_directed_arcs(ellipse, raw_ends))
                            .flatten()
                            .map(shorter_arc)
                    });
                    let Some(range) = default_range else {
                        complete = false;
                        break;
                    };
                    let Some(path) = sample_curve_uv(ctx, curve, range, p_start, &chart)? else {
                        complete = false;
                        break;
                    };
                    let mut edge = LoopEdge::sampled(row, path);
                    if chart.is_cylinder && !fixed && open_ends {
                        if let Some(arcs) = ellipse_directed_arcs(ellipse, raw_ends) {
                            let turned = other_arc(arcs, range);
                            let turned_range = ordered_range(turned);
                            if let Some((du, pts)) =
                                sample_curve_uv(ctx, curve, turned_range, p_start, &chart)?
                            {
                                let bounds = bounds_of(row);
                                edge.flip = Some(Flip {
                                    range: turned,
                                    du,
                                    pts,
                                    box_gap: [
                                        ellipse_bounds_excess(ellipse, range, &bounds),
                                        ellipse_bounds_excess(ellipse, turned_range, &bounds),
                                    ],
                                });
                            }
                        }
                    }
                    loop_edges.push(edge);
                }
                other => {
                    let range = match (active_ranges.get(&row), other) {
                        (Some(&range), _) => range,
                        (None, Some(SolvedCurveGeometry::Nurbs(nurbs))) => {
                            nurbs.full_knot_endpoints().endpoints()
                        }
                        (None, _) => {
                            complete = false;
                            break;
                        }
                    };
                    let Some(path) = sample_curve_uv(ctx, curve, range, p_start, &chart)? else {
                        complete = false;
                        break;
                    };
                    loop_edges.push(LoopEdge::sampled(row, path));
                }
            }
        }
        if !complete {
            continue;
        }

        for idx in arcs_to_turn(&loop_edges, &ROW_WINDING)
            .into_iter()
            .flatten()
        {
            let row = loop_edges[idx].edge;
            let Some(flip) = &loop_edges[idx].flip else {
                continue;
            };
            let ordered = ordered_range(flip.range);
            active_ranges.insert(row, ordered);
            let row_bounds = bounds_of(row);
            let bounds_excess = match edge_curve_geom(row) {
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))) => {
                    let (raw, adm) = circle_bounds_gaps(circle, ordered, &row_bounds);
                    (adm > 0.0).then_some(raw)
                }
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse))) => {
                    let (raw, adm) = ellipse_bounds_gaps(ellipse, ordered, &row_bounds);
                    (adm > 0.0).then_some(raw)
                }
                _ => None,
            };
            recovered.insert(
                row,
                Some(RecoveredArc {
                    range: flip.range,
                    bounds_excess,
                    antipodal_inferred: false,
                }),
            );
            flipped_edges.insert(row);
        }
    }

    // Keep any 2-edge complementary circle loop partner synchronized if one edge
    // was flipped above.
    if !flipped_edges.is_empty() {
        for face_topology in topology.faces() {
            for boundary in face_topology.boundaries() {
                let [u0, u1] = boundary.coedges() else {
                    continue;
                };
                let (e0, e1) = (u0.edge_row, u1.edge_row);
                if e0 == e1 {
                    continue;
                }
                let (known, target) =
                    match (flipped_edges.contains(&e0), flipped_edges.contains(&e1)) {
                        (true, false) => (e0, e1),
                        (false, true) => (e1, e0),
                        _ => continue,
                    };
                if is_sampled(target) {
                    continue;
                }
                let (Some(&r_known), Some(&r_target)) =
                    (active_ranges.get(&known), active_ranges.get(&target))
                else {
                    continue;
                };
                let (Some(c_known), Some(c_target)) = (edge_circle(known), edge_circle(target))
                else {
                    continue;
                };
                if let Some(comp) = overlapping_partner_range(
                    (c_known, r_known, endpoints(known)),
                    (c_target, r_target, endpoints(target)),
                ) {
                    active_ranges.insert(target, ordered_range(comp));
                    recovered.insert(
                        target,
                        Some(RecoveredArc {
                            range: comp,
                            bounds_excess: None,
                            antipodal_inferred: false,
                        }),
                    );
                }
            }
        }
    }

    Ok(())
}

/// Post-attachment winding repair on single-wire `Cylinder` and `Cone` faces in
/// the assembled `CadIr`, after `bind_journal_standard_surfaces` and
/// `weighted_edges::attach` have resolved freeform surfaces and `BSpline` edges.
/// The interval of an edge in `sampled` stays.
pub(in crate::families::standard::decode) fn repair_ir_revolution_winding(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    sampled: &BTreeSet<EdgeId>,
    annotations: &mut cadmpeg_ir::AnnotationBuilder<
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<usize, cadmpeg_core::CodecError> {
    use cadmpeg_ir::topology::{PcurveUse, Sense};
    use std::f64::consts::TAU;

    let surfaces: HashMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.clone(), i))
        .collect();
    let curves: HashMap<_, _> = ir
        .geometry
        .curves
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), i))
        .collect();
    let loops: HashMap<_, _> = ir
        .geometry
        .loops
        .iter()
        .enumerate()
        .map(|(i, l)| (l.id.clone(), i))
        .collect();
    let coedges: HashMap<_, _> = ir
        .geometry
        .coedges
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.clone(), i))
        .collect();
    let edges: HashMap<_, _> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    let point_pos: HashMap<_, _> = ir
        .geometry
        .points
        .iter()
        .map(|p| (p.id.clone(), p.position().get()))
        .collect();
    let vertex_pos: HashMap<_, _> = ir
        .geometry
        .vertices
        .iter()
        .filter_map(|v| Some((v.id.clone(), *point_pos.get(&v.point)?)))
        .collect();

    let mut coedges_by_edge: Vec<Vec<usize>> = vec![Vec::new(); ir.geometry.edges.len()];
    for (ci, coedge) in ir.geometry.coedges.iter().enumerate() {
        if let Some(&ei) = edges.get(&coedge.edge) {
            coedges_by_edge[ei].push(ci);
        }
    }

    let mut flipped_edges = BTreeMap::<usize, [f64; 2]>::new();

    for face in &ir.geometry.faces {
        let Some(boundary) = face.loops.boundary().filter(|loops| loops.len() == 1) else {
            continue;
        };
        let Some(loop_id) = boundary.into_iter().next() else {
            continue;
        };
        let Some(&loop_idx) = loops.get(loop_id) else {
            continue;
        };
        let Some(&surf_idx) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(chart) = RevolutionChart::of(&ir.geometry.surfaces[surf_idx].geometry) else {
            continue;
        };

        let loop_coedges = ir.geometry.loops[loop_idx].coedges();
        if loop_coedges.len() < 3 {
            continue;
        }

        let mut loop_edges = Vec::with_capacity(loop_coedges.len());
        let mut complete = true;
        for coedge_id in loop_coedges {
            let Some(&ci) = coedges.get(coedge_id) else {
                complete = false;
                break;
            };
            let coedge = &ir.geometry.coedges[ci];
            let Some(&ei) = edges.get(&coedge.edge) else {
                complete = false;
                break;
            };
            if flipped_edges.contains_key(&ei) {
                complete = false;
                break;
            }
            let edge = &ir.geometry.edges[ei];
            let fixed = sampled.contains(&edge.id);
            let Some(ends) = &edge.ends else {
                complete = false;
                break;
            };
            let (v_start, v_end) = if coedge.sense == Sense::Reversed {
                (&ends.end, &ends.start)
            } else {
                (&ends.start, &ends.end)
            };
            let (Some(&p_start), Some(&p_end)) = (vertex_pos.get(v_start), vertex_pos.get(v_end))
            else {
                complete = false;
                break;
            };
            let (Some(uv0), Some(uv1)) = (chart.uv(p_start), chart.uv(p_end)) else {
                complete = false;
                break;
            };
            let Some(curve) = edge
                .curve()
                .and_then(|id| curves.get(id))
                .and_then(|&idx| ir.geometry.curves.get(idx))
                .map(|c| &c.geometry)
            else {
                complete = false;
                break;
            };
            let solved = match curve {
                CurveGeometry::Solved(s) => Some(s),
                CurveGeometry::Procedural { cache: Some(s), .. } => Some(s),
                CurveGeometry::Procedural { cache: None, .. } => None,
            };
            match solved {
                Some(SolvedCurveGeometry::Line(_)) => {
                    loop_edges.push(LoopEdge::line(ei, uv0, uv1));
                }
                Some(SolvedCurveGeometry::Circle(circle)) => {
                    let circle_angle = |pt: Point3| -> Option<f64> {
                        let reference = *circle.frame().reference().as_raw();
                        let tangent = circle.frame().axis().as_raw().cross(reference);
                        let offset = pt.vector_from(circle.center().get());
                        let u = offset.dot(reference);
                        let v = offset.dot(tangent);
                        (u.hypot(v) > ANALYTIC_CURVE_ENDPOINT_TOLERANCE).then(|| v.atan2(u))
                    };
                    let default_range = edge
                        .param_range()
                        .map(cadmpeg_ir::units::FiniteVector::get)
                        .or_else(|| {
                            let p_edge_start = *vertex_pos.get(&ends.start)?;
                            let p_edge_end = *vertex_pos.get(&ends.end)?;
                            if p_edge_start.distance(p_edge_end)
                                <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                            {
                                return None;
                            }
                            counterclockwise_arc(
                                circle_angle(p_edge_start)?,
                                circle_angle(p_edge_end)?,
                            )
                        });
                    let Some([lo, hi]) = default_range else {
                        complete = false;
                        break;
                    };
                    let sweep = hi - lo;
                    if sweep <= MIN_ARC_SWEEP
                        && p_start.distance(p_end) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                    {
                        loop_edges.push(LoopEdge::sampled(ei, (0.0, vec![[0.0, uv0[1]]])));
                        continue;
                    }
                    if chart.is_coaxial(circle)
                        && p_start.distance(p_end) > ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                        && is_partial_turn(sweep)
                    {
                        let du = chart.coaxial_turn(circle, [lo, hi], p_start);
                        let flipped_du = if du > 0.0 { du - TAU } else { du + TAU };
                        loop_edges.push(LoopEdge {
                            flip: (!fixed).then(|| Flip {
                                range: complement_from_end([lo, hi]),
                                du: flipped_du,
                                pts: vec![[0.0, uv0[1]], [flipped_du, uv1[1]]],
                                box_gap: [0.0; 2],
                            }),
                            ..LoopEdge::straight(ei, du, uv0, uv1)
                        });
                    } else {
                        let Some(path) = sample_curve_uv(ctx, curve, [lo, hi], p_start, &chart)?
                        else {
                            complete = false;
                            break;
                        };
                        loop_edges.push(LoopEdge::sampled(ei, path));
                    }
                }
                Some(SolvedCurveGeometry::Ellipse(_)) => {
                    let default_range = edge
                        .param_range()
                        .map(cadmpeg_ir::units::FiniteVector::get)
                        .or_else(|| {
                            let p_edge_start = *vertex_pos.get(&ends.start)?;
                            let p_edge_end = *vertex_pos.get(&ends.end)?;
                            if p_edge_start.distance(p_edge_end)
                                <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                            {
                                return None;
                            }
                            counterclockwise_arc(
                                standard_analytic_curve_angle(curve, p_edge_start)?,
                                standard_analytic_curve_angle(curve, p_edge_end)?,
                            )
                        });
                    let Some([lo, hi]) = default_range else {
                        complete = false;
                        break;
                    };
                    let Some(path) = sample_curve_uv(ctx, curve, [lo, hi], p_start, &chart)? else {
                        complete = false;
                        break;
                    };
                    let mut loop_edge = LoopEdge::sampled(ei, path);
                    if chart.is_cylinder
                        && !fixed
                        && p_start.distance(p_end) > ANALYTIC_CURVE_ENDPOINT_TOLERANCE
                        && is_partial_turn(hi - lo)
                    {
                        let range = complement_from_end([lo, hi]);
                        loop_edge.flip = sample_curve_uv(ctx, curve, range, p_start, &chart)?.map(
                            |(du, pts)| Flip {
                                range,
                                du,
                                pts,
                                box_gap: [0.0; 2],
                            },
                        );
                    }
                    loop_edges.push(loop_edge);
                }
                Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                    let [lo, hi] = edge.param_range().map_or_else(
                        || nurbs.full_knot_endpoints().endpoints(),
                        cadmpeg_ir::units::FiniteVector::get,
                    );
                    let Some(path) = sample_curve_uv(ctx, curve, [lo, hi], p_start, &chart)? else {
                        complete = false;
                        break;
                    };
                    loop_edges.push(LoopEdge::sampled(ei, path));
                }
                _ => {
                    complete = false;
                    break;
                }
            }
        }
        if !complete {
            continue;
        }

        for idx in arcs_to_turn(&loop_edges, &DOCUMENT_WINDING)
            .into_iter()
            .flatten()
        {
            if let Some(flip) = &loop_edges[idx].flip {
                flipped_edges.insert(loop_edges[idx].edge, flip.range);
            }
        }
    }

    // Keep any 2-edge complementary circle cap partner synchronized when a
    // revolution-face edge flips after attachment.
    synchronize_ir_complementary_cap_arcs(
        ir,
        &IrTopologyLookup {
            loops: &loops,
            coedges: &coedges,
            edges: &edges,
            curves: &curves,
            vertex_pos: &vertex_pos,
        },
        sampled,
        &mut flipped_edges,
    );

    let mut face_by_coedge = vec![None; ir.geometry.coedges.len()];
    for (fi, face) in ir.geometry.faces.iter().enumerate() {
        let Some(boundary) = face.loops.boundary() else {
            continue;
        };
        for loop_id in boundary {
            let Some(&li) = loops.get(loop_id) else {
                continue;
            };
            for coedge_id in ir.geometry.loops[li].coedges() {
                if let Some(&ci) = coedges.get(coedge_id) {
                    face_by_coedge[ci] = Some(fi);
                }
            }
        }
    }
    let mut pcurve_use_count: HashMap<cadmpeg_ir::ids::PcurveId, usize> = HashMap::new();
    for coedge in &ir.geometry.coedges {
        for usage in &coedge.pcurves {
            *pcurve_use_count.entry(usage.pcurve.clone()).or_insert(0) += 1;
        }
    }
    let pcurve_idx_by_id: HashMap<cadmpeg_ir::ids::PcurveId, usize> = ir
        .geometry
        .pcurves
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();

    let mut applied = 0usize;
    let mut removed_pcurves = BTreeSet::new();
    let mut dropped_pcurve_uses = 0usize;
    for (ei, range) in flipped_edges {
        let ordered = crate::assemble::ordered_range(range);
        let curve_geom = ir.geometry.edges[ei]
            .curve()
            .and_then(|id| curves.get(id))
            .and_then(|&idx| ir.geometry.curves.get(idx))
            .map(|c| &c.geometry);
        let start_pt_at_lo = match curve_geom {
            Some(c) => {
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, c, ordered[0]),
                )?)?
                .map(cadmpeg_ir::units::FinitePoint3::get)
            }
            None => None,
        };
        let circle_opt = match curve_geom {
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(c))) => Some(*c),
            _ => None,
        };
        let edge = &mut ir.geometry.edges[ei];
        let had_range = edge.param_range().is_some();
        let Ok(carrier) =
            cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some(ordered))
        else {
            continue;
        };
        edge.carrier = carrier;
        if !had_range {
            annotations.derived(&edge.id, "carrier.param_range")?;
        }
        let need_swap = match (&edge.ends, start_pt_at_lo) {
            (Some(ends), Some(p_lo)) => {
                match (vertex_pos.get(&ends.start), vertex_pos.get(&ends.end)) {
                    (Some(&ps), Some(&pe)) => p_lo.distance(pe) < p_lo.distance(ps),
                    _ => true,
                }
            }
            _ => true,
        };
        if need_swap {
            if let Some(ends) = &mut edge.ends {
                std::mem::swap(&mut ends.start, &mut ends.end);
            }
        }
        for &ci in &coedges_by_edge[ei] {
            let coedge = &mut ir.geometry.coedges[ci];
            if need_swap {
                coedge.sense = coedge.sense.reversed();
            }
            coedge.use_curve = None;
            if coedge.pcurves.is_empty() {
                continue;
            }
            let carriers = face_by_coedge
                .get(ci)
                .copied()
                .flatten()
                .and_then(|fi| surfaces.get(&ir.geometry.faces[fi].surface).copied())
                .and_then(|si| ir.geometry.surfaces.get(si))
                .zip(circle_opt);
            let rebuilt = match carriers {
                Some((surf, circle)) => {
                    match rebuild_flipped_planar_circle_pcurve(
                        &surf.geometry,
                        &circle,
                        ordered,
                        refusal,
                    ) {
                        Some((geometry, range)) => Some((geometry, range, None, Some(false))),
                        None => sphere_charts::circle_image(
                            ctx,
                            &surf.geometry,
                            &circle,
                            ordered,
                            refusal,
                        )?
                        .map(|image| {
                            (
                                image.geometry,
                                sphere_charts::CircleImage::RANGE,
                                image.fit_tolerance,
                                None,
                            )
                        }),
                    }
                }
                None => None,
            };
            let mut kept_pcurves = Vec::new();
            let against = coedge.sense == Sense::Reversed;
            for usage in coedge.pcurves.drain(..) {
                if let Some((ref geom, range, fit_tolerance, isoparametric)) = rebuilt {
                    if pcurve_use_count.get(&usage.pcurve).copied() == Some(1) {
                        if let Some(&pi) = pcurve_idx_by_id.get(&usage.pcurve) {
                            let param_meta = cadmpeg_ir::units::FiniteVector::new(range)
                                .ok_or(
                                    cadmpeg_ir::geometry::pcurve::PcurveMetadata::NON_FINITE_PARAMETER_RANGE,
                                )
                                .map_err(cadmpeg_core::CodecError::malformed)?;
                            ir.geometry.pcurves[pi].geometry = geom.clone();
                            ir.geometry.pcurves[pi].metadata =
                                cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                                    None,
                                    Some(param_meta),
                                    fit_tolerance,
                                );
                            annotations.derived(&usage.pcurve, "geometry")?;
                            kept_pcurves.push(PcurveUse {
                                isoparametric,
                                ..PcurveUse::over(usage.pcurve, range, against)
                                    .map_err(cadmpeg_core::CodecError::malformed)?
                            });
                            continue;
                        }
                    }
                }
                dropped_pcurve_uses += 1;
                removed_pcurves.insert(usage.pcurve);
            }
            coedge.pcurves = kept_pcurves;
        }
        applied += 1;
    }

    if dropped_pcurve_uses > 0 {
        refusal.push_revolution_winding_pcurves_dropped(dropped_pcurve_uses);
    }

    if !removed_pcurves.is_empty() {
        let mut still_used = BTreeSet::new();
        for coedge in &ir.geometry.coedges {
            for usage in &coedge.pcurves {
                if removed_pcurves.contains(&usage.pcurve) {
                    still_used.insert(usage.pcurve.clone());
                }
            }
        }
        for id in &removed_pcurves {
            if !still_used.contains(id) {
                annotations.remove_entity(id.as_str());
            }
        }
        ir.geometry
            .pcurves
            .retain(|p| !removed_pcurves.contains(&p.id) || still_used.contains(&p.id));
    }

    Ok(applied)
}

struct IrTopologyLookup<'a> {
    loops: &'a HashMap<cadmpeg_ir::ids::LoopId, usize>,
    coedges: &'a HashMap<cadmpeg_ir::ids::CoedgeId, usize>,
    edges: &'a HashMap<cadmpeg_ir::ids::EdgeId, usize>,
    curves: &'a HashMap<CurveId, usize>,
    vertex_pos: &'a HashMap<cadmpeg_ir::ids::VertexId, Point3>,
}

fn synchronize_ir_complementary_cap_arcs(
    ir: &CadIr,
    lookup: &IrTopologyLookup<'_>,
    sampled: &BTreeSet<EdgeId>,
    flipped_edges: &mut BTreeMap<usize, [f64; 2]>,
) {
    let IrTopologyLookup {
        loops,
        coedges,
        edges,
        curves,
        vertex_pos,
    } = *lookup;
    let circle_of = |ei: usize| -> Option<&CircleCurve> {
        let id = ir.geometry.edges[ei].curve()?;
        let &ci = curves.get(id)?;
        match &ir.geometry.curves.get(ci)?.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(c)) => Some(c),
            _ => None,
        }
    };
    let ends_of = |ei: usize| -> Option<[Point3; 2]> {
        let ends = ir.geometry.edges[ei].ends.as_ref()?;
        Some([*vertex_pos.get(&ends.start)?, *vertex_pos.get(&ends.end)?])
    };
    loop {
        let mut added = false;
        for face in &ir.geometry.faces {
            let Some(boundary) = face.loops.boundary() else {
                continue;
            };
            for loop_id in boundary {
                let Some(&li) = loops.get(loop_id) else {
                    continue;
                };
                let [c0_id, c1_id] = ir.geometry.loops[li].coedges() else {
                    continue;
                };
                let (Some(&ci0), Some(&ci1)) = (coedges.get(c0_id), coedges.get(c1_id)) else {
                    continue;
                };
                let (Some(&e0), Some(&e1)) = (
                    edges.get(&ir.geometry.coedges[ci0].edge),
                    edges.get(&ir.geometry.coedges[ci1].edge),
                ) else {
                    continue;
                };
                if e0 == e1 {
                    continue;
                }
                let (known, target) = match (
                    flipped_edges.contains_key(&e0),
                    flipped_edges.contains_key(&e1),
                ) {
                    (true, false) => (e0, e1),
                    (false, true) => (e1, e0),
                    _ => continue,
                };
                if sampled.contains(&ir.geometry.edges[target].id) {
                    continue;
                }
                let (Some(c_known), Some(c_target)) = (circle_of(known), circle_of(target)) else {
                    continue;
                };
                let (Some(ends_known), Some(ends_target)) = (ends_of(known), ends_of(target))
                else {
                    continue;
                };
                let r_known = ordered_range(flipped_edges[&known]);
                let Some(r_target) = ir.geometry.edges[target]
                    .param_range()
                    .map(cadmpeg_ir::units::FiniteVector::get)
                    .or_else(|| {
                        let geom = CurveGeometry::Solved(SolvedCurveGeometry::Circle(*c_target));
                        counterclockwise_arc(
                            standard_analytic_curve_angle(&geom, ends_target[0])?,
                            standard_analytic_curve_angle(&geom, ends_target[1])?,
                        )
                    })
                else {
                    continue;
                };
                if let Some(comp) = overlapping_partner_range(
                    (c_known, r_known, ends_known),
                    (c_target, r_target, ends_target),
                ) {
                    flipped_edges.insert(target, comp);
                    added = true;
                }
            }
        }
        if !added {
            break;
        }
    }
}

fn rebuild_flipped_planar_circle_pcurve(
    surface: &SurfaceGeometry,
    circle: &CircleCurve,
    ordered: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(cadmpeg_ir::geometry::pcurve::PcurveGeometry, [f64; 2])> {
    const PLANE_CIRCLE_TOL: f64 = 2.0e-3;
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
        return None;
    };
    let normal = *plane.frame().axis().as_raw();
    let center = circle.center().get();
    if circle.frame().axis().as_raw().cross(normal).norm() > PLANE_CIRCLE_TOL
        || center.vector_from(plane.origin().get()).dot(normal).abs() > PLANE_CIRCLE_TOL
    {
        return None;
    }
    let center_uv = analytic_surface_uv(surface, center)?;
    let p_lo = circle_point_at(circle, ordered[0]);
    let p_mid = circle_point_at(circle, 0.5 * (ordered[0] + ordered[1]));
    let lo_uv = analytic_surface_uv(surface, p_lo)?;
    let mid_uv = analytic_surface_uv(surface, p_mid)?;
    let a0 = (lo_uv.v - center_uv.v).atan2(lo_uv.u - center_uv.u);
    let a_mid = unwrap_angle((mid_uv.v - center_uv.v).atan2(mid_uv.u - center_uv.u), a0);
    let sweep = ordered[1] - ordered[0];
    if !sweep.is_finite() || sweep <= 0.0 {
        return None;
    }
    let (plane_range, reverse_2d) = if a_mid >= a0 {
        ([a0, a0 + sweep], false)
    } else {
        ([a0 - sweep, a0], true)
    };
    let mut geometry = rational_pcurve_arc(
        [center_uv.u, center_uv.v],
        circle.radius().get(),
        plane_range,
        refusal,
        "repaired planar circle pcurve",
    )?;
    if reverse_2d {
        geometry = crate::nurbs::reverse_pcurve_geometry(
            &geometry,
            plane_range,
            refusal,
            "repaired planar circle pcurve",
        )?;
    }
    Some((geometry, plane_range))
}

pub(super) fn circle_point_at(circle: &CircleCurve, angle: f64) -> Point3 {
    let center = circle.center().get();
    let reference = *circle.frame().reference().as_raw();
    let tangent = circle.frame().axis().as_raw().cross(reference);
    let r = circle.radius().get();
    Point3::new(
        center.x + r * (angle.cos() * reference.x + angle.sin() * tangent.x),
        center.y + r * (angle.cos() * reference.y + angle.sin() * tangent.y),
        center.z + r * (angle.cos() * reference.z + angle.sin() * tangent.z),
    )
}

/// The sweep below which, and the distance from a whole turn below which, an
/// arc between two points is not a part of its circle.
const MIN_ARC_SWEEP: f64 = 1.0e-5;

fn is_partial_turn(sweep: f64) -> bool {
    sweep > MIN_ARC_SWEEP && sweep < std::f64::consts::TAU - MIN_ARC_SWEEP
}

/// The arc from the angle `start` to the angle `end` in increasing angle.
fn counterclockwise_arc(start: f64, end: f64) -> Option<[f64; 2]> {
    let sweep = (end - start).rem_euclid(std::f64::consts::TAU);
    is_partial_turn(sweep).then_some([start, start + sweep])
}

/// The rest of the circle of the arc `[lo, hi]`, in increasing angle.
fn complement_from_end([lo, hi]: [f64; 2]) -> [f64; 2] {
    let start = hi.rem_euclid(std::f64::consts::TAU);
    [start, start + (std::f64::consts::TAU - (hi - lo))]
}

/// The shorter of the two directed arcs between two points, as an interval.
fn shorter_arc((forward, backward): ([f64; 2], [f64; 2])) -> [f64; 2] {
    let forward = ordered_range(forward);
    let backward = ordered_range(backward);
    if forward[1] - forward[0] <= backward[1] - backward[0] {
        forward
    } else {
        backward
    }
}

/// The directed arc that does not hold the middle of `range`.
fn other_arc((forward, backward): ([f64; 2], [f64; 2]), [lo, hi]: [f64; 2]) -> [f64; 2] {
    if angle_strictly_in_periodic_arc(lo.midpoint(hi), forward) {
        backward
    } else {
        forward
    }
}

/// The interval that an edge takes where it closes a two-edge loop with the
/// known edge but holds the same arc: the other arc of their circle. Each edge
/// is its circle, its interval and its end points.
fn overlapping_partner_range(
    (known, known_range, known_ends): (&CircleCurve, [f64; 2], [Point3; 2]),
    (target, target_range, target_ends): (&CircleCurve, [f64; 2], [Point3; 2]),
) -> Option<[f64; 2]> {
    if !same_circle_carrier(known, target)
        || !same_distinct_unordered_pair(known_ends, target_ends)
        || !circles_overlap_same_arc(known, known_range, target, target_range)
    {
        return None;
    }
    complementary_circle_range(known, known_range, target, target_ends)
}

fn incident_bounds(
    faces: &BTreeSet<usize>,
    face_bounds: &[Option<StandardFaceBounds>],
) -> Vec<StandardFaceBounds> {
    faces
        .iter()
        .filter_map(|&face| face_bounds.get(face).and_then(|bounds| *bounds))
        .collect()
}

fn ellipse_directed_arcs(
    ellipse: &EllipseCurve,
    ends: [Point3; 2],
) -> Option<([f64; 2], [f64; 2])> {
    let geom = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(*ellipse));
    let a0 = standard_analytic_curve_angle(&geom, ends[0])?;
    let a1 = standard_analytic_curve_angle(&geom, ends[1])?;
    let sweep_pos = (a1 - a0).rem_euclid(std::f64::consts::TAU);
    let sweep_neg = (a0 - a1).rem_euclid(std::f64::consts::TAU);
    if sweep_pos <= EPS_STANDARD_DECODE_GEOMETRY || sweep_neg <= EPS_STANDARD_DECODE_GEOMETRY {
        return None;
    }
    let pos = crate::nurbs::canonical_periodic_range([a0, a0 + sweep_pos])?;
    let neg_ordered = crate::nurbs::canonical_periodic_range([a1, a1 + sweep_neg])?;
    Some((pos, [neg_ordered[1], neg_ordered[0]]))
}

fn circle_bounds_gaps(
    circle: &CircleCurve,
    ordered: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> (f64, f64) {
    let center = circle.center().get();
    let r = circle.radius().get();
    let reference = *circle.frame().reference().as_raw();
    let tangent = circle.frame().axis().as_raw().cross(reference);
    arc_bounds::branch_bounds_gaps(
        center,
        reference.scale(r),
        tangent.scale(r),
        ordered,
        bounds,
    )
}

fn circle_bounds_excess(
    circle: &CircleCurve,
    ordered: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> f64 {
    circle_bounds_gaps(circle, ordered, bounds).0
}

fn ellipse_bounds_gaps(
    ellipse: &EllipseCurve,
    ordered: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> (f64, f64) {
    let center = ellipse.center().get();
    let reference = *ellipse.frame().reference().as_raw();
    let tangent = ellipse.frame().axis().as_raw().cross(reference);
    let cosine = reference.scale(ellipse.major_radius().get());
    let sine = tangent.scale(ellipse.minor_radius().get());
    arc_bounds::branch_bounds_gaps(center, cosine, sine, ordered, bounds)
}

fn ellipse_bounds_excess(
    ellipse: &EllipseCurve,
    ordered: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> f64 {
    ellipse_bounds_gaps(ellipse, ordered, bounds).0
}

fn merge_proposal(
    proposals: &mut BTreeMap<usize, Option<RecoveredArc>>,
    row: usize,
    range: [f64; 2],
) {
    merge_proposal_with_excess(proposals, row, range, None);
}

fn merge_proposal_with_excess(
    proposals: &mut BTreeMap<usize, Option<RecoveredArc>>,
    row: usize,
    range: [f64; 2],
    bounds_excess: Option<f64>,
) {
    proposals
        .entry(row)
        .and_modify(|prior| {
            if let Some(prev) = prior {
                if prev
                    .range
                    .into_iter()
                    .zip(range)
                    .any(|(a, b)| (a - b).abs() > EPS_STANDARD_DECODE_GEOMETRY)
                {
                    *prior = None;
                } else if let Some(gap) = bounds_excess {
                    prev.bounds_excess = Some(prev.bounds_excess.map_or(gap, |g| g.max(gap)));
                }
            }
        })
        .or_insert(Some(RecoveredArc {
            range,
            bounds_excess,
            antipodal_inferred: false,
        }));
}

/// A point of a boundary loop that constrains one arc of that loop.
struct ArcWitness {
    point: Point3,
    /// The point belongs to another edge on the same circle, so the arc
    /// excludes its azimuth. Any other point lies at an azimuth of the arc.
    beside: bool,
}

fn collect_loop_witness_points<'a>(
    ctx: &DecodeContext<'_>,
    coedges: &[crate::families::standard::topology::CoedgeUse],
    active_ranges: &BTreeMap<usize, [f64; 2]>,
    edge_curve_geom: &impl Fn(usize) -> Option<&'a CurveGeometry>,
    endpoints: &impl Fn(usize) -> [Point3; 2],
) -> Result<Vec<(usize, Point3)>, cadmpeg_core::CodecError> {
    let mut points = Vec::new();
    let mut seen_edges = BTreeSet::new();
    for cu in coedges {
        let row = cu.edge_row;
        if !seen_edges.insert(row) {
            continue;
        }
        let ends = endpoints(row);
        points.extend(ends.map(|point| (row, point)));
        let Some(&[lo, hi]) = active_ranges.get(&row) else {
            continue;
        };
        let Some(curve) = edge_curve_geom(row) else {
            continue;
        };
        if matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Line(_))) {
            continue;
        }
        if let Some(mid) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, curve, lo.midpoint(hi)),
            )?)?
        {
            points.push((row, mid.get()));
        }
    }
    Ok(points)
}

fn circle_directed_arcs(circle: &CircleCurve, ends: [Point3; 2]) -> Option<([f64; 2], [f64; 2])> {
    let center = circle.center().get();
    let reference = *circle.frame().reference().as_raw();
    let tangent = circle.frame().axis().as_raw().cross(reference);
    let angle = |p: Point3| {
        let v = p.vector_from(center);
        v.dot(tangent).atan2(v.dot(reference))
    };
    let a0 = angle(ends[0]);
    let a1 = angle(ends[1]);
    if !a0.is_finite() || !a1.is_finite() {
        return None;
    }
    let sweep_pos = (a1 - a0).rem_euclid(std::f64::consts::TAU);
    let sweep_neg = (a0 - a1).rem_euclid(std::f64::consts::TAU);
    if sweep_pos <= EPS_STANDARD_DECODE_GEOMETRY || sweep_neg <= EPS_STANDARD_DECODE_GEOMETRY {
        return None;
    }
    let pos = crate::nurbs::canonical_periodic_range([a0, a0 + sweep_pos])?;
    let neg_ordered = crate::nurbs::canonical_periodic_range([a1, a1 + sweep_neg])?;
    Some((pos, [neg_ordered[1], neg_ordered[0]]))
}

fn angle_strictly_in_periodic_arc(angle: f64, range: [f64; 2]) -> bool {
    let lo = range[0].min(range[1]);
    let hi = range[0].max(range[1]);
    let span = hi - lo;
    let delta = (angle - lo).rem_euclid(std::f64::consts::TAU);
    delta > AZIMUTH_ENDPOINT_MARGIN_RAD && delta < span - AZIMUTH_ENDPOINT_MARGIN_RAD
}

fn circle_range_from_revolution_witnesses(
    surf_origin: Point3,
    surf_axis: Vector3,
    circle: &CircleCurve,
    ends: [Point3; 2],
    witnesses: &[ArcWitness],
) -> Option<[f64; 2]> {
    let c_axis = *circle.frame().axis().as_raw();
    if c_axis.cross(surf_axis).norm() > AXIS_PARALLEL_TOLERANCE {
        return None;
    }
    let center_offset = circle.center().get().vector_from(surf_origin);
    if center_offset.cross(surf_axis).norm() > ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
        return None;
    }
    let (pos, neg) = circle_directed_arcs(circle, ends)?;
    let reference = *circle.frame().reference().as_raw();
    let tangent = c_axis.cross(reference);
    let mut saw_pos = false;
    let mut saw_neg = false;
    for &ArcWitness { point, beside } in witnesses {
        let offset = point.vector_from(surf_origin);
        let radial = offset - surf_axis.scale(offset.dot(surf_axis));
        if radial.norm() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
            continue;
        }
        let theta = radial.dot(tangent).atan2(radial.dot(reference));
        if !theta.is_finite() {
            continue;
        }
        let in_pos = angle_strictly_in_periodic_arc(theta, pos);
        let in_neg = angle_strictly_in_periodic_arc(theta, neg);
        if in_pos == in_neg {
            continue;
        }
        if in_pos == beside {
            saw_neg = true;
        } else {
            saw_pos = true;
        }
    }
    match (saw_pos, saw_neg) {
        (true, false) => Some(pos),
        (false, true) => Some(neg),
        _ => None,
    }
}

fn ellipse_range_from_cylinder_witnesses(
    cylinder: &CylinderSurface,
    ellipse: &EllipseCurve,
    ends: [Point3; 2],
    witnesses: &[Point3],
) -> Option<[f64; 2]> {
    let cyl_axis = *cylinder.frame().axis().as_raw();
    let cyl_origin = cylinder.origin().get();
    let cyl_radius = cylinder.radius().get();
    let normal = *ellipse.frame().axis().as_raw();
    let axis_dot_normal = cyl_axis.dot(normal);
    if !axis_dot_normal.is_finite() || axis_dot_normal.abs() <= CYLINDER_PLANE_CONIC_TOLERANCE {
        return None;
    }
    let geom = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(*ellipse));
    let a0 = standard_analytic_curve_angle(&geom, ends[0])?;
    let a1 = standard_analytic_curve_angle(&geom, ends[1])?;
    let sweep_pos = (a1 - a0).rem_euclid(std::f64::consts::TAU);
    let sweep_neg = (a0 - a1).rem_euclid(std::f64::consts::TAU);
    if sweep_pos <= EPS_STANDARD_DECODE_GEOMETRY || sweep_neg <= EPS_STANDARD_DECODE_GEOMETRY {
        return None;
    }
    let pos = crate::nurbs::canonical_periodic_range([a0, a0 + sweep_pos])?;
    let neg_ordered = crate::nurbs::canonical_periodic_range([a1, a1 + sweep_neg])?;
    let neg = [neg_ordered[1], neg_ordered[0]];

    let mut saw_pos = false;
    let mut saw_neg = false;
    for &w in witnesses {
        let offset = w.vector_from(cyl_origin);
        let radial = offset - cyl_axis.scale(offset.dot(cyl_axis));
        let norm = radial.norm();
        if !norm.is_finite() || norm <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
            continue;
        }
        let radial_point = cyl_origin.translated(radial.scale(cyl_radius / norm), 1.0);
        let axial = ellipse.center().get().vector_from(radial_point).dot(normal) / axis_dot_normal;
        if !axial.is_finite() {
            continue;
        }
        let projected = radial_point.translated(cyl_axis, axial);
        let Some(theta) = standard_analytic_curve_angle(&geom, projected) else {
            continue;
        };
        let in_pos = angle_strictly_in_periodic_arc(theta, pos);
        let in_neg = angle_strictly_in_periodic_arc(theta, neg);
        if in_pos && !in_neg {
            saw_pos = true;
        } else if in_neg && !in_pos {
            saw_neg = true;
        }
    }
    match (saw_pos, saw_neg) {
        (true, false) => Some(pos),
        (false, true) => Some(neg),
        _ => None,
    }
}

fn same_circle_carrier(left: &CircleCurve, right: &CircleCurve) -> bool {
    left.center().get().distance(right.center().get()) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
        && (left.radius().get() - right.radius().get()).abs() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
        && left
            .frame()
            .axis()
            .as_raw()
            .cross(*right.frame().axis().as_raw())
            .norm()
            <= AXIS_PARALLEL_TOLERANCE
}

fn same_distinct_unordered_pair(a: [Point3; 2], b: [Point3; 2]) -> bool {
    let tol = ANALYTIC_CURVE_ENDPOINT_TOLERANCE;
    if a[0].distance(a[1]) <= tol || b[0].distance(b[1]) <= tol {
        return false;
    }
    (a[0].distance(b[0]) <= tol && a[1].distance(b[1]) <= tol)
        || (a[0].distance(b[1]) <= tol && a[1].distance(b[0]) <= tol)
}

/// The angle on `target` that faces the midpoint of `range` on `known`.
fn facing_angle(known: &CircleCurve, range: [f64; 2], target: &CircleCurve) -> f64 {
    let mid_angle = range[0].midpoint(range[1]);
    let known_ref = *known.frame().reference().as_raw();
    let known_tan = known.frame().axis().as_raw().cross(known_ref);
    let mid_dir = known_ref.scale(mid_angle.cos()) + known_tan.scale(mid_angle.sin());

    let target_ref = *target.frame().reference().as_raw();
    let target_tan = target.frame().axis().as_raw().cross(target_ref);
    mid_dir.dot(target_tan).atan2(mid_dir.dot(target_ref))
}

fn circles_overlap_same_arc(
    c0: &CircleCurve,
    r0: [f64; 2],
    c1: &CircleCurve,
    r1: [f64; 2],
) -> bool {
    let theta1 = facing_angle(c0, r0, c1);
    theta1.is_finite() && angle_strictly_in_periodic_arc(theta1, r1)
}

fn complementary_circle_range(
    known: &CircleCurve,
    known_range: [f64; 2],
    target: &CircleCurve,
    target_ends: [Point3; 2],
) -> Option<[f64; 2]> {
    let (pos, neg) = circle_directed_arcs(target, target_ends)?;
    let mid_theta = facing_angle(known, known_range, target);
    if !mid_theta.is_finite() {
        return None;
    }
    let in_pos = angle_strictly_in_periodic_arc(mid_theta, pos);
    let in_neg = angle_strictly_in_periodic_arc(mid_theta, neg);
    match (in_pos, in_neg) {
        (true, false) => Some(neg),
        (false, true) => Some(pos),
        _ => None,
    }
}

fn unambiguous_box_circle_range(
    circle: &CircleCurve,
    ends: [Point3; 2],
    bounds: &[StandardFaceBounds],
) -> Option<([f64; 2], Option<f64>)> {
    if bounds.is_empty() {
        return None;
    }
    let (pos, neg) = circle_directed_arcs(circle, ends)?;
    let radius = circle.radius().get();
    let center = circle.center().get();
    let reference = *circle.frame().reference().as_raw();
    let tangent = circle.frame().axis().as_raw().cross(reference);
    let cosine = reference.scale(radius);
    let sine = tangent.scale(radius);

    let max_gap = |ordered: [f64; 2]| -> (f64, f64) {
        arc_bounds::branch_bounds_gaps(center, cosine, sine, ordered, bounds)
    };
    let (pos_gap, pos_admitted) = max_gap(pos);
    let (neg_gap, neg_admitted) = max_gap([neg[1], neg[0]]);
    if !pos_gap.is_finite() || !neg_gap.is_finite() {
        return None;
    }
    let max_allowed = (BOX_MAX_EXCESS_FRACTION * radius).min(BOX_MAX_EXCESS_MM);
    let min_other = BOX_MAX_EXCESS_FRACTION * radius;
    if pos_gap <= max_allowed
        && neg_gap >= min_other
        && neg_gap >= BOX_DISAMBIGUATION_RATIO * pos_gap.max(ANALYTIC_CURVE_ENDPOINT_TOLERANCE)
    {
        return Some((pos, (pos_admitted > 0.0).then_some(pos_gap)));
    }
    if neg_gap <= max_allowed
        && pos_gap >= min_other
        && pos_gap >= BOX_DISAMBIGUATION_RATIO * neg_gap.max(ANALYTIC_CURVE_ENDPOINT_TOLERANCE)
    {
        return Some((neg, (neg_admitted > 0.0).then_some(neg_gap)));
    }
    None
}

struct AntipodalAssignment {
    ranges: [[f64; 2]; 2],
    inferred: bool,
}

fn unambiguous_box_ellipse_range(
    ellipse: &EllipseCurve,
    ends: [Point3; 2],
    bounds: &[StandardFaceBounds],
) -> Option<[f64; 2]> {
    if bounds.is_empty() {
        return None;
    }
    let geom = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(*ellipse));
    let a0 = standard_analytic_curve_angle(&geom, ends[0])?;
    let a1 = standard_analytic_curve_angle(&geom, ends[1])?;
    let sweep_pos = (a1 - a0).rem_euclid(std::f64::consts::TAU);
    let sweep_neg = (a0 - a1).rem_euclid(std::f64::consts::TAU);
    if sweep_pos <= EPS_STANDARD_DECODE_GEOMETRY || sweep_neg <= EPS_STANDARD_DECODE_GEOMETRY {
        return None;
    }
    let pos = crate::nurbs::canonical_periodic_range([a0, a0 + sweep_pos])?;
    let neg_ordered = crate::nurbs::canonical_periodic_range([a1, a1 + sweep_neg])?;
    let neg = [neg_ordered[1], neg_ordered[0]];

    let center = ellipse.center().get();
    let reference = *ellipse.frame().reference().as_raw();
    let tangent = ellipse.frame().axis().as_raw().cross(reference);
    let cosine = reference.scale(ellipse.major_radius().get());
    let sine = tangent.scale(ellipse.minor_radius().get());
    let scale = ellipse.minor_radius().get();
    let min_other = BOX_MAX_EXCESS_FRACTION * scale;
    let select_branch = |cand: [f64; 2], other: [f64; 2]| -> bool {
        let mut cand_max_raw = 0.0_f64;
        let mut other_max_raw = 0.0_f64;
        for b in bounds {
            let (cand_raw, cand_admitted) =
                arc_bounds::branch_bounds_gap(center, cosine, sine, cand, b);
            let (other_raw, _) = arc_bounds::branch_bounds_gap(center, cosine, sine, other, b);
            if !cand_raw.is_finite()
                || !other_raw.is_finite()
                || cand_admitted > 0.0
                || cand_raw >= other_raw
            {
                return false;
            }
            cand_max_raw = cand_max_raw.max(cand_raw);
            other_max_raw = other_max_raw.max(other_raw);
        }
        other_max_raw >= min_other
            && other_max_raw
                >= BOX_DISAMBIGUATION_RATIO * cand_max_raw.max(ANALYTIC_CURVE_ENDPOINT_TOLERANCE)
    };
    if select_branch(pos, neg_ordered) {
        return Some(pos);
    }
    if select_branch(neg_ordered, pos) {
        return Some(neg);
    }
    None
}

fn assign_antipodal_semicircle_pair(
    loop_face: usize,
    (e0, c0, ends0): (usize, &CircleCurve, [Point3; 2]),
    (e1, c1, ends1): (usize, &CircleCurve, [Point3; 2]),
    supports: &[StandardCurveSupport],
    face_bounds: &[Option<StandardFaceBounds>],
) -> Option<AntipodalAssignment> {
    let (pos0, neg0) = circle_directed_arcs(c0, ends0)?;
    let other_face = |row: usize| -> Option<usize> {
        let faces = supports.get(row)?.faces;
        if faces[0] == loop_face {
            Some(faces[1])
        } else if faces[1] == loop_face {
            Some(faces[0])
        } else {
            None
        }
    };
    let pick_from_center = |circle: &CircleCurve, pos: [f64; 2], neg: [f64; 2], face: usize| {
        let b = (*face_bounds.get(face)?)?;
        let center = Point3::new(
            b.aabb_center[0].get(),
            b.aabb_center[1].get(),
            b.aabb_center[2].get(),
        );
        let offset = center.vector_from(circle.center().get());
        let axis = *circle.frame().axis().as_raw();
        let radial = offset - axis.scale(offset.dot(axis));
        if radial.norm() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
            return None;
        }
        let reference = *circle.frame().reference().as_raw();
        let tangent = axis.cross(reference);
        let theta = radial.dot(tangent).atan2(radial.dot(reference));
        let in_pos = angle_strictly_in_periodic_arc(theta, pos);
        let in_neg = angle_strictly_in_periodic_arc(theta, neg);
        match (in_pos, in_neg) {
            (true, false) => Some(pos),
            (false, true) => Some(neg),
            _ => None,
        }
    };

    if let (Some(f0), Some(f1)) = (other_face(e0), other_face(e1)) {
        if f0 != f1 {
            let (pos1, neg1) = circle_directed_arcs(c1, ends1)?;
            if let (Some(r0), Some(r1)) = (
                pick_from_center(c0, pos0, neg0, f0),
                pick_from_center(c1, pos1, neg1, f1),
            ) {
                let comp1 = complementary_circle_range(
                    c0,
                    [r0[0].min(r0[1]), r0[0].max(r0[1])],
                    c1,
                    ends1,
                )?;
                if (comp1[0] - r1[0]).abs() <= EPS_STANDARD_DECODE_GEOMETRY
                    && (comp1[1] - r1[1]).abs() <= EPS_STANDARD_DECODE_GEOMETRY
                {
                    return Some(AntipodalAssignment {
                        ranges: [r0, r1],
                        inferred: false,
                    });
                }
            }
        }
    }
    let chosen1 =
        complementary_circle_range(c0, [pos0[0].min(pos0[1]), pos0[0].max(pos0[1])], c1, ends1)?;
    Some(AntipodalAssignment {
        ranges: [pos0, chosen1],
        inferred: true,
    })
}

fn translated_range(
    surface: &SurfaceGeometry,
    target: &CircleCurve,
    endpoints: [Point3; 2],
    witness: &CircleCurve,
    witness_endpoints: [Point3; 2],
    range: [f64; 2],
) -> Option<[f64; 2]> {
    let tolerance = ANALYTIC_CURVE_ENDPOINT_TOLERANCE;
    for circle in [target, witness] {
        let axis = standard_circle_axis_from_carrier(
            circle.center().get(),
            circle.radius().get(),
            surface,
        )?;
        if axis.as_raw().cross(*circle.frame().axis().as_raw()).norm()
            > EPS_STANDARD_DECODE_GEOMETRY
        {
            return None;
        }
    }
    if target.center().get().distance(witness.center().get()) <= tolerance {
        return None;
    }
    let target_radials = endpoints.map(|point| point.vector_from(target.center().get()));
    let witness_radials = witness_endpoints.map(|point| point.vector_from(witness.center().get()));
    let matches = |other| {
        target_radials
            .into_iter()
            .zip(other)
            .all(|(a, b)| (a - b).norm() <= tolerance)
    };
    if !matches(witness_radials) && !matches([witness_radials[1], witness_radials[0]]) {
        return None;
    }
    let witness_reference = *witness.frame().reference().as_raw();
    let witness_tangent = witness.frame().axis().as_raw().cross(witness_reference);
    let midpoint = range[0].midpoint(range[1]);
    let radial = witness_reference.scale(midpoint.cos()) + witness_tangent.scale(midpoint.sin());
    let reference = *target.frame().reference().as_raw();
    let tangent = target.frame().axis().as_raw().cross(reference);
    let angle = |v: Vector3| v.dot(tangent).atan2(v.dot(reference));
    let [start, end] = target_radials.map(angle);
    let end = witness_arc_end(start, unwrap_angle(end, start), angle(radial))?;
    if start < end {
        crate::nurbs::canonical_periodic_range([start, end])
    } else {
        crate::nurbs::canonical_periodic_range([end, start]).map(|[lo, hi]| [hi, lo])
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{PI, TAU};

    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::math::Vector3;

    use super::*;

    #[test]
    fn opposite_cylinder_arc_selects_the_same_semicircle() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, axis, reference, 2.0).expect("cylinder"),
        ));
        let witness = CircleCurve::try_new(origin, axis, reference, 2.0).expect("circle");
        let target = CircleCurve::try_new(Point3::new(0.0, 0.0, 3.0), axis, reference, 2.0)
            .expect("translated circle");
        let ends = [Point3::new(2.0, 0.0, 0.0), Point3::new(-2.0, 0.0, 0.0)];
        let translated = ends.map(|point| point.translated(axis, 3.0));

        assert_eq!(
            translated_range(&surface, &target, translated, &witness, ends, [0.0, PI]),
            Some([0.0, PI])
        );
        assert_eq!(
            translated_range(&surface, &target, translated, &witness, ends, [PI, TAU]),
            Some([TAU, PI])
        );
        assert_eq!(
            translated_range(
                &surface,
                &target,
                [translated[0], Point3::new(0.0, 2.0, 3.0)],
                &witness,
                ends,
                [0.0, PI],
            ),
            None
        );
    }

    #[test]
    fn complementary_circle_range_selects_the_opposite_semicircle() {
        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(center, axis, reference, 2.0).expect("circle");
        let ends = [Point3::new(2.0, 0.0, 0.0), Point3::new(-2.0, 0.0, 0.0)];
        let comp = complementary_circle_range(&circle, [0.0, PI], &circle, ends)
            .expect("complementary semicircle");
        assert!((comp[0] - TAU).abs() < 1.0e-12);
        assert!((comp[1] - PI).abs() < 1.0e-12);
    }

    #[test]
    fn revolution_witnesses_resolve_multi_edge_cylinder_semicircle() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(origin, axis, reference, 2.0).expect("circle");
        let ends = [Point3::new(2.0, 0.0, 0.0), Point3::new(-2.0, 0.0, 0.0)];
        let witnesses = [
            Point3::new(2.0, 0.0, 5.0),
            Point3::new(0.0, -2.0, 5.0),
            Point3::new(-2.0, 0.0, 5.0),
        ]
        .map(|point| ArcWitness {
            point,
            beside: false,
        });
        let range = circle_range_from_revolution_witnesses(origin, axis, &circle, ends, &witnesses)
            .expect("lower semicircle selected by opposite-rim vertex");
        assert!((range[0] - TAU).abs() < 1.0e-12);
        assert!((range[1] - PI).abs() < 1.0e-12);
    }

    #[test]
    fn revolution_witness_on_the_same_circle_excludes_its_azimuth() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(origin, axis, reference, 2.0).expect("circle");
        let ends = [Point3::new(2.0, 0.0, 0.0), Point3::new(0.0, 2.0, 0.0)];
        let neighbor = ArcWitness {
            point: Point3::new(-2.0, 0.0, 0.0),
            beside: true,
        };
        let range =
            circle_range_from_revolution_witnesses(origin, axis, &circle, ends, &[neighbor])
                .expect("arc beside the neighbor");
        assert!(range[0].abs() < 1.0e-12);
        assert!((range[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    }

    #[test]
    fn box_circle_branch_reports_raw_excess_above_standard_allowance() {
        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(center, axis, reference, 10.0).expect("circle");
        let ends = [Point3::new(10.0, 0.0, 0.0), Point3::new(-10.0, 0.0, 0.0)];
        // Pos semicircle [0, PI] has +Y extreme at y=10.0. Set box Y to [-0.5, 9.9]
        // so pos_gap = 0.10 mm (> STANDARD_FACE_BOUNDS_TOLERANCE, <= 0.5 mm) and neg_gap = 9.5 mm.
        let bounds = StandardFaceBounds {
            aabb_center: [
                cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
                cadmpeg_ir::scalar::FiniteReal::new(4.7).unwrap(),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
            ],
            aabb_half_extents: [
                cadmpeg_ir::scalar::NonNegativeLength::new(10.0).unwrap(),
                cadmpeg_ir::scalar::NonNegativeLength::new(5.2).unwrap(),
                cadmpeg_ir::scalar::NonNegativeLength::new(1.0).unwrap(),
            ],
            sphere_center: [
                cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
                cadmpeg_ir::scalar::FiniteReal::new(4.7).unwrap(),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
            ],
            sphere_radius: cadmpeg_ir::scalar::NonNegativeLength::new(12.0).unwrap(),
        };
        let (range, excess) =
            unambiguous_box_circle_range(&circle, ends, &[bounds]).expect("circle branch");
        assert!((range[0] - 0.0).abs() < 1.0e-12);
        assert!((range[1] - PI).abs() < 1.0e-12);
        let gap = excess.expect("excess above standard allowance must be reported");
        assert!((gap - 0.1).abs() < 1.0e-6);
    }

    #[test]
    fn antipodal_semicircle_fallback_flags_inferred_when_face_centers_absent() {
        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(center, axis, reference, 5.0).expect("circle");
        let ends = [Point3::new(5.0, 0.0, 0.0), Point3::new(-5.0, 0.0, 0.0)];
        let supports = vec![
            StandardCurveSupport {
                pos: 100,
                tag: 1,
                faces: [0, 1],
                geometry: StandardCurveGeometry::Circle {
                    center: cadmpeg_ir::units::FinitePoint3::new(center).unwrap(),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
                },
            },
            StandardCurveSupport {
                pos: 200,
                tag: 2,
                faces: [0, 2],
                geometry: StandardCurveGeometry::Circle {
                    center: cadmpeg_ir::units::FinitePoint3::new(center).unwrap(),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap(),
                },
            },
        ];
        let assigned = assign_antipodal_semicircle_pair(
            0,
            (0, &circle, ends),
            (1, &circle, ends),
            &supports,
            &[None, None, None],
        )
        .expect("antipodal fallback");
        assert!(assigned.inferred);
    }

    #[test]
    fn unambiguous_box_ellipse_range_selects_branch_inside_face_bounds() {
        use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};

        let ellipse = EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            5.0,
        )
        .expect("ellipse");
        let ends = [Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 5.0, 0.0)];
        let center = [
            FiniteReal::new(5.0).expect("finite"),
            FiniteReal::new(2.5).expect("finite"),
            FiniteReal::new(0.0).expect("finite"),
        ];
        let bounds = StandardFaceBounds {
            aabb_center: center,
            aabb_half_extents: [
                NonNegativeLength::new(5.05).expect("non-negative"),
                NonNegativeLength::new(2.55).expect("non-negative"),
                NonNegativeLength::new(0.1).expect("non-negative"),
            ],
            sphere_center: center,
            sphere_radius: NonNegativeLength::new(6.0).expect("non-negative"),
        };
        let range = unambiguous_box_ellipse_range(&ellipse, ends, &[bounds])
            .expect("first-quadrant arc fits inside the face box");
        assert!(range[0].abs() < 1.0e-12);
        assert!((range[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    }

    #[test]
    fn unambiguous_box_ellipse_range_rejects_excess_and_requires_per_box_strict_win() {
        use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};

        let ellipse = EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            5.0,
        )
        .expect("ellipse");
        let ends = [Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 5.0, 0.0)];
        // Box falls short of Y=5.0 by 0.1 mm (> STANDARD_FACE_BOUNDS_TOLERANCE): must return None
        // so the deferred path charges GeometryConicBranchBoundsInferred.
        let excess_center = [
            FiniteReal::new(5.0).expect("finite"),
            FiniteReal::new(2.45).expect("finite"),
            FiniteReal::new(0.0).expect("finite"),
        ];
        let excess_box = StandardFaceBounds {
            aabb_center: excess_center,
            aabb_half_extents: [
                NonNegativeLength::new(5.0).expect("non-negative"),
                NonNegativeLength::new(2.45).expect("non-negative"),
                NonNegativeLength::new(0.1).expect("non-negative"),
            ],
            sphere_center: excess_center,
            sphere_radius: NonNegativeLength::new(6.0).expect("non-negative"),
        };
        assert!(unambiguous_box_ellipse_range(&ellipse, ends, &[excess_box]).is_none());

        // Two boxes covering the whole ellipse (so pos_raw == neg_raw == 0 in box_tie) and one box
        // favoring pos: per-box strict inequality rejects because pos_raw < neg_raw fails in box_tie.
        let box_pos = StandardFaceBounds {
            aabb_center: [
                FiniteReal::new(5.0).expect("finite"),
                FiniteReal::new(2.5).expect("finite"),
                FiniteReal::new(0.0).expect("finite"),
            ],
            aabb_half_extents: [
                NonNegativeLength::new(5.0).expect("non-negative"),
                NonNegativeLength::new(2.5).expect("non-negative"),
                NonNegativeLength::new(0.1).expect("non-negative"),
            ],
            sphere_center: excess_center,
            sphere_radius: NonNegativeLength::new(6.0).expect("non-negative"),
        };
        let box_tie = StandardFaceBounds {
            aabb_center: [
                FiniteReal::new(0.0).expect("finite"),
                FiniteReal::new(0.0).expect("finite"),
                FiniteReal::new(0.0).expect("finite"),
            ],
            aabb_half_extents: [
                NonNegativeLength::new(10.0).expect("non-negative"),
                NonNegativeLength::new(5.0).expect("non-negative"),
                NonNegativeLength::new(0.1).expect("non-negative"),
            ],
            sphere_center: excess_center,
            sphere_radius: NonNegativeLength::new(12.0).expect("non-negative"),
        };
        assert!(unambiguous_box_ellipse_range(&ellipse, ends, &[box_pos, box_tie]).is_none());
    }

    #[test]
    fn circles_overlap_same_arc_distinguishes_duplicate_from_complementary_arcs() {
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .expect("circle");
        assert!(circles_overlap_same_arc(
            &circle,
            [0.0, PI],
            &circle,
            [0.0, PI]
        ));
        assert!(!circles_overlap_same_arc(
            &circle,
            [0.0, PI],
            &circle,
            [PI, TAU]
        ));
    }

    #[test]
    fn repair_ir_revolution_winding_syncs_cap_rebuilds_plane_pcurve_and_charges_dropped() {
        use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey};
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
        use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};
        use cadmpeg_ir::ids::{
            CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ShellId, SurfaceId,
            VertexId,
        };
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::topology::{
            Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
            PcurveUse, Point, Sense, Vertex,
        };
        use cadmpeg_ir::units::FinitePoint3;
        use cadmpeg_ir::units::FiniteVector;
        use cadmpeg_ir::Exactness;

        fn add_circle(ir: &mut CadIr, idx: usize, z: f64, r: f64) -> CurveId {
            let cid = CurveId::mint(format!("catia:test:curve#{idx}")).expect("cid");
            ir.geometry.curves.push(Curve {
                id: cid.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    CircleCurve::try_new(
                        Point3::new(0.0, 0.0, z),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        r,
                    )
                    .expect("circle"),
                )),
                parameter_range: None,
                source_object: None,
            });
            cid
        }
        fn add_line(ir: &mut CadIr, idx: usize, p: Point3, dir: Vector3) -> CurveId {
            let cid = CurveId::mint(format!("catia:test:curve#{idx}")).expect("cid");
            ir.geometry.curves.push(Curve {
                id: cid.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(p, dir).expect("line"),
                )),
                parameter_range: None,
                source_object: None,
            });
            cid
        }

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut ir = CadIr::empty();
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();

        let r = 10.0_f64;
        let cyl_id = SurfaceId::mint("catia:test:surf#0").expect("surf0");
        let cap_id = SurfaceId::mint("catia:test:surf#1").expect("surf1");
        ir.geometry.surfaces.push(Surface {
            id: cyl_id.clone(),
            geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        r,
                    )
                    .expect("cylinder"),
                ),
            ),
            source_object: None,
        });
        ir.geometry.surfaces.push(Surface {
            id: cap_id.clone(),
            geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane"),
            )),
            source_object: None,
        });

        // Vertices: v0=(10,0,0), v1=(-10,0,0), v2=(-10,0,5), v3=(10,0,5)
        let coords = [
            Point3::new(r, 0.0, 0.0),
            Point3::new(-r, 0.0, 0.0),
            Point3::new(-r, 0.0, 5.0),
            Point3::new(r, 0.0, 5.0),
        ];
        let vids: Vec<_> = (0..4)
            .map(|i| {
                let pid = PointId::mint(format!("catia:test:pt#{i}")).expect("pid");
                ir.geometry.points.push(Point::new(
                    pid.clone(),
                    FinitePoint3::new(coords[i]).expect("pt"),
                    None,
                ));
                let vid = VertexId::mint(format!("catia:test:v#{i}")).expect("vid");
                ir.geometry.vertices.push(Vertex {
                    id: vid.clone(),
                    point: pid,
                    tolerance: None,
                });
                vid
            })
            .collect();

        // Curves: 0,1 = bottom/top horizontal circles (r=10), 2,3 = vertical seams, 4 = complementary cap half-circle
        let c0 = add_circle(&mut ir, 0, 0.0, r); // flipped edge: stored wrong complementary arc [PI, TAU] (wraps long way on cylinder)
        let c1 = add_circle(&mut ir, 1, 5.0, r);
        let c2 = add_line(&mut ir, 2, coords[1], Vector3::new(0.0, 0.0, 1.0));
        let c3 = add_line(&mut ir, 3, coords[3], Vector3::new(0.0, 0.0, -1.0));
        let c4 = add_circle(&mut ir, 4, 0.0, r); // partner cap arc currently [0, PI] -> overlaps [0, PI] once e0 flips!

        let eids: Vec<_> = (0..5)
            .map(|i| EdgeId::mint(format!("catia:test:edge#{i}")).expect("eid"))
            .collect();
        let ranges = [
            Some([PI, TAU]),
            Some([0.0, PI]),
            Some([0.0, 5.0]),
            Some([0.0, 5.0]),
            Some([0.0, PI]),
        ];
        let ends_idx = [(0, 1), (2, 3), (1, 2), (3, 0), (0, 1)];
        let curves_ref = [c0, c1, c2, c3, c4];
        for i in 0..5 {
            ir.geometry.edges.push(Edge {
                id: eids[i].clone(),
                carrier: EdgeCarrier::new(Some(curves_ref[i].clone()), ranges[i]).expect("carrier"),
                ends: Some(EdgeEnds::new(
                    vids[ends_idx[i].0].clone(),
                    vids[ends_idx[i].1].clone(),
                )),
                tolerance: None,
            });
        }

        // Pcurve on cylinder coedge for e0 (will be dropped + charged) and on plane cap coedge for e0 (will be rebuilt!).
        let pc_cyl = PcurveId::mint("catia:test:pc#cyl").expect("pc_cyl");
        let pc_cap = PcurveId::mint("catia:test:pc#cap").expect("pc_cap");
        let dummy_line =
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("line pcurve");
        for id in [&pc_cyl, &pc_cap] {
            ir.geometry.pcurves.push(Pcurve {
                id: id.clone(),
                geometry: PcurveGeometry::Line(dummy_line),
                metadata: PcurveMetadata::general(
                    None,
                    Some(FiniteVector::new([0.0, 1.0]).expect("meta")),
                    None,
                ),
            });
        }

        let shell_id = ShellId::mint("catia:test:shell#0").expect("shell");
        let face_cyl_id = FaceId::mint("catia:test:face#0").expect("f0");
        let face_cap_id = FaceId::mint("catia:test:face#1").expect("f1");
        let loop_cyl_id = LoopId::mint("catia:test:loop#0").expect("l0");
        let loop_cap_id = LoopId::mint("catia:test:loop#1").expect("l1");
        let co_ids: Vec<_> = (0..6)
            .map(|i| CoedgeId::mint(format!("catia:test:co#{i}")).expect("co"))
            .collect();

        // Cylinder wire loop (4 edges): e0(v0->v1, wrong PI..TAU!), e2(v1->v2), e1(v1->v0 rev -> v0..v3? Wait: e1 is v1->v0 so Forward walks u=PI->0 -> du=-PI; e2 is v1->v2 (du=0), e3 is v3->v0 (du=0)):
        // Wait: make e0 v0->v1 with Forward sense + [PI, TAU] -> u=0..PI? Wait: e0 has [PI, TAU] so its circle arc goes (-10,0)->(0,-10)->(10,0) = PI..2PI (`du = -PI` if Forward v0->v1!). e1 has [0, PI] from v1->v0 (Reverse along u = PI..0 -> du = -PI!).
        // Wait: e0 goes u=0 -> -PI (du=-PI) AND e1 goes u=PI -> 0 (du=-PI)? That gives net du = -TAU! Flipping e0 to [0, PI] makes e0 go 0 -> +PI (+PI) and e1 go PI -> 0 (-PI) -> net du = 0!
        // Look at exact orientations on cylinder:
        // co0: e0 Forward, v0(u=0,z=0) -> v1(u=PI,z=0) (range PI..TAU goes 2PI -> PI, du=-PI!)
        // co1: e2 Forward, v1(u=PI,z=0) -> v2(u=PI,z=5), du=0
        // co2: e1 Forward, v1..v0? No, v2(u=PI,z=5) -> v3(u=0,z=5): e1 ends=(1,0) so Forward is v2->v3, range [0, PI] goes from u=PI -> 0, du=-PI!
        // co3: e3 Forward, v3(u=0,z=5) -> v0(u=0,z=0), du=0
        let push_co = |ir: &mut CadIr,
                       idx: usize,
                       owner_loop: &LoopId,
                       edge: &EdgeId,
                       next: &CoedgeId,
                       sense: Sense,
                       pc: Option<PcurveId>| {
            ir.geometry.coedges.push(Coedge {
                id: co_ids[idx].clone(),
                owner_loop: owner_loop.clone(),
                edge: edge.clone(),
                radial_next: next.clone(),
                sense,
                pcurves: pc
                    .into_iter()
                    .map(|pcurve| PcurveUse {
                        pcurve,
                        isoparametric: None,
                        parameter_range: None,
                    })
                    .collect(),
                use_curve: None,
            });
        };
        push_co(
            &mut ir,
            0,
            &loop_cyl_id,
            &eids[0],
            &co_ids[1],
            Sense::Forward,
            Some(pc_cyl.clone()),
        );
        push_co(
            &mut ir,
            1,
            &loop_cyl_id,
            &eids[2],
            &co_ids[2],
            Sense::Forward,
            None,
        );
        push_co(
            &mut ir,
            2,
            &loop_cyl_id,
            &eids[1],
            &co_ids[3],
            Sense::Forward,
            None,
        );
        push_co(
            &mut ir,
            3,
            &loop_cyl_id,
            &eids[3],
            &co_ids[0],
            Sense::Forward,
            None,
        );
        // 2-edge planar cap on e0 + partner e4 (originally [0, PI], which overlaps flipped e0 = [0, PI]!)
        push_co(
            &mut ir,
            4,
            &loop_cap_id,
            &eids[0],
            &co_ids[5],
            Sense::Forward,
            Some(pc_cap.clone()),
        );
        push_co(
            &mut ir,
            5,
            &loop_cap_id,
            &eids[4],
            &co_ids[4],
            Sense::Forward,
            None,
        );

        ir.geometry.loops.push(Loop {
            id: loop_cyl_id.clone(),
            face: face_cyl_id.clone(),
            boundary: LoopBoundary::Ring(
                LoopRing::new(
                    vec![
                        co_ids[0].clone(),
                        co_ids[1].clone(),
                        co_ids[2].clone(),
                        co_ids[3].clone(),
                    ],
                    Vec::new(),
                )
                .expect("cyl ring"),
            ),
        });
        ir.geometry.loops.push(Loop {
            id: loop_cap_id.clone(),
            face: face_cap_id.clone(),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![co_ids[4].clone(), co_ids[5].clone()], Vec::new())
                    .expect("cap ring"),
            ),
        });
        ir.geometry.faces.push(Face {
            id: face_cyl_id,
            shell: shell_id.clone(),
            surface: cyl_id,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(vec![loop_cyl_id]),
            name: None,
            color: None,
            tolerance: None,
        });
        ir.geometry.faces.push(Face {
            id: face_cap_id,
            shell: shell_id,
            surface: cap_id,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(vec![loop_cap_id]),
            name: None,
            color: None,
            tolerance: None,
        });

        let sampled = BTreeSet::from([0, 1].map(|row| ir.geometry.edges[row].id.clone()));
        let kept =
            repair_ir_revolution_winding(&ctx, &mut ir, &sampled, &mut annotations, &mut refusal)
                .expect("winding repair succeeds");
        assert_eq!(kept, 0, "sampled intervals stay");

        let applied = repair_ir_revolution_winding(
            &ctx,
            &mut ir,
            &BTreeSet::new(),
            &mut annotations,
            &mut refusal,
        )
        .expect("winding repair succeeds");
        assert_eq!(
            applied, 2,
            "must flip cylinder edge and sync complementary cap edge"
        );
        assert_eq!(
            ir.geometry.edges[0].param_range().map(FiniteVector::get),
            Some([0.0, PI])
        );
        assert_eq!(
            ir.geometry.edges[4].param_range().map(FiniteVector::get),
            Some([PI, TAU])
        );
        // Non-planar cylinder pcurve must be dropped with dedicated loss code.
        assert!(ir.geometry.coedges[0].pcurves.is_empty());
        assert!(!ir.geometry.pcurves.iter().any(|p| p.id == pc_cyl));
        assert!(refusal.take_notes().iter().any(|n| n.code
            == crate::loss::CatiaLossCode::GeometryRevolutionWindingPcurvesDropped
                .note("")
                .code));
        // Coplanar planar cap pcurve must be rebuilt cleanly rather than dropped.
        assert_eq!(ir.geometry.coedges[4].pcurves.len(), 1);
        assert_eq!(
            crate::test_support::test_geometry::assert_pcurve_uses_follow_their_coedges(
                &ir.geometry,
                1.0e-9
            ),
            1
        );
        let rebuilt = ir
            .geometry
            .pcurves
            .iter()
            .find(|p| p.id == pc_cap)
            .expect("planar pcurve retained");
        assert!(matches!(rebuilt.geometry, PcurveGeometry::Nurbs { .. }));
        assert_eq!(
            annotations
                .annotations()
                .exactness()
                .get(&AnnotationKey::from(&pc_cap))
                .and_then(|note| note
                    .fields()
                    .get(&cadmpeg_ir::field_name!("geometry"))
                    .copied()),
            Some(Exactness::Derived)
        );
    }
}
