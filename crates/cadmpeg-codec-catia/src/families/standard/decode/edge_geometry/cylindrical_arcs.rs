// SPDX-License-Identifier: Apache-2.0
//! Resolve unbounded circular and elliptic edge intervals from incident
//! revolution-surface boundary loops, complementary two-edge circular loops,
//! and unambiguous face-box evidence.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::{analytic_surface_parameters, edge_range::conic_angle_within};
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, EllipseCurve};
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use crate::families::standard::records::{
    StandardCurveGeometry, StandardCurveSupport, StandardFaceBounds,
};
use crate::families::standard::topology::{FaceTopology, StandardTopology};

use super::arc_bounds;
use super::loop_winding::{
    arcs_to_turn, loop_edge, BoundaryArc, RevolutionChart, DOCUMENT_WINDING, ROW_WINDING,
};
use super::{
    ordered_range, rational_pcurve_arc, standard_circle_axis_from_carrier, unwrap_angle,
    witness_arc_end, CadIr, CurveGeometry, CurveId, DecodeContext, HashMap, Point3,
    SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry, SurfaceId,
    ANALYTIC_CURVE_ENDPOINT_TOLERANCE, EDGE_TOLERANCE_LIMIT_MM, EPS_STANDARD_DECODE_GEOMETRY,
};
use crate::families::standard::decode::face_carriers::StatedBounds;
use crate::families::standard::decode::sphere_charts;
use crate::places::Places;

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
        recovered.insert(row, None);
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
                    let bounds = incident_bounds(&edge_incident_faces[target], face_bounds);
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
                            &bounds,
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
                            &bounds,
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
                unambiguous_box_conic_range(circle, ends, &bounds)
            } else if let Some(ellipse) = edge_ellipse(row) {
                unambiguous_box_conic_range(ellipse, ends, &bounds)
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

        let mut broke_pair = false;
        for (face_idx, face_topology) in topology.faces().iter().enumerate() {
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

    let mut flipped_edges = BTreeMap::<usize, [f64; 2]>::new();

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
        for cu in coedges {
            let row = cu.edge_row;
            let Some(curve) = edge_curve_geom(row) else {
                break;
            };
            let arc = BoundaryArc {
                edge: row,
                curve,
                range: active_ranges.get(&row).copied(),
                ends: endpoints(row),
                walk: [cu.start_vertex, cu.end_vertex].map(vertex_position),
                fixed: is_sampled(row),
            };
            let Some(edge) = loop_edge(ctx, &chart, &arc, &bounds_of(row))? else {
                break;
            };
            loop_edges.push(edge);
        }
        if loop_edges.len() < coedges.len() {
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
                    let (raw, adm) = conic_bounds_gaps(circle, ordered, &row_bounds);
                    (adm > 0.0).then_some(raw)
                }
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse))) => {
                    let (raw, adm) = conic_bounds_gaps(ellipse, ordered, &row_bounds);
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
            flipped_edges.insert(row, flip.range);
        }
    }

    let pairs = topology
        .faces()
        .iter()
        .flat_map(FaceTopology::boundaries)
        .filter_map(|boundary| match boundary.coedges() {
            [first, second] => Some([first.edge_row, second.edge_row]),
            _ => None,
        })
        .collect::<Vec<_>>();
    let partners = turn_partners(&pairs, &mut flipped_edges, |row| {
        (!is_sampled(row)).then_some(())?;
        Some(PartnerArc {
            circle: edge_circle(row)?,
            range: active_ranges.get(&row).copied(),
            ends: endpoints(row),
        })
    });
    for (row, range) in partners {
        active_ranges.insert(row, ordered_range(range));
        recovered.insert(
            row,
            Some(RecoveredArc {
                range,
                bounds_excess: None,
                antipodal_inferred: false,
            }),
        );
    }

    Ok(())
}

pub(in crate::families::standard::decode) fn repair_ir_revolution_winding(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    places: &Places,
    face_bounds: &StatedBounds<'_>,
    sampled: &BTreeSet<EdgeId>,
    annotations: &mut cadmpeg_ir::AnnotationBuilder<
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<usize, cadmpeg_core::CodecError> {
    use cadmpeg_ir::topology::{PcurveUse, Sense};

    let mut coedges_by_edge: Vec<Vec<usize>> = vec![Vec::new(); ir.geometry.edges.len()];
    for (ci, coedge) in ir.geometry.coedges.iter().enumerate() {
        if let Some(&ei) = places.edges.get(&coedge.edge) {
            coedges_by_edge[ei].push(ci);
        }
    }

    let mut edge_bounds = vec![Vec::new(); ir.geometry.edges.len()];
    for face in &ir.geometry.faces {
        let Some(bounds) = face_bounds.of(face) else {
            continue;
        };
        let uses = face.loops.stated().filter_map(|id| places.uses(ir, id));
        let edges: BTreeSet<_> = uses.flatten().map(|(_, edge)| edge).collect();
        for edge in edges {
            edge_bounds[edge].push(bounds);
        }
    }

    let mut flipped_edges = BTreeMap::<usize, [f64; 2]>::new();

    for face in &ir.geometry.faces {
        let mut stated = face.loops.boundary().into_iter().flatten();
        let (Some(boundary), None) = (stated.next(), stated.next()) else {
            continue;
        };
        let Some(chart) = places
            .surface(ir, &face.surface)
            .and_then(RevolutionChart::of)
        else {
            continue;
        };
        let Some(uses) = places.uses(ir, boundary).filter(|uses| uses.len() >= 3) else {
            continue;
        };
        let mut loop_edges = Vec::with_capacity(uses.len());
        for &(coedge, edge) in &uses {
            if flipped_edges.contains_key(&edge) {
                break;
            }
            let (Some(curve), Some(ends)) =
                (places.edge_curve(ir, edge), places.edge_ends(ir, edge))
            else {
                break;
            };
            let [start, end] = ends;
            let arc = BoundaryArc {
                edge,
                curve,
                range: ir.geometry.edges[edge]
                    .param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get),
                ends,
                walk: coedge.sense.along([start, end]),
                fixed: sampled.contains(&ir.geometry.edges[edge].id),
            };
            let Some(edge) = loop_edge(ctx, &chart, &arc, &edge_bounds[edge])? else {
                break;
            };
            loop_edges.push(edge);
        }
        if loop_edges.len() < uses.len() {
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

    let pairs = ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| face.loops.boundary())
        .flatten()
        .filter_map(|id| match places.uses(ir, id)?.as_slice() {
            [(_, first), (_, second)] => Some([*first, *second]),
            _ => None,
        })
        .collect::<Vec<_>>();
    turn_partners(&pairs, &mut flipped_edges, |place| {
        let edge = &ir.geometry.edges[place];
        if sampled.contains(&edge.id) {
            return None;
        }
        let Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))) =
            places.edge_curve(ir, place)
        else {
            return None;
        };
        Some(PartnerArc {
            circle,
            range: edge
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            ends: places.edge_ends(ir, place)?,
        })
    });

    let mut surface_by_coedge = vec![None; ir.geometry.coedges.len()];
    for face in &ir.geometry.faces {
        let surface = places.surfaces.get(&face.surface).copied();
        for boundary in face.loops.boundary().into_iter().flatten() {
            let Some(&boundary) = places.loops.get(boundary) else {
                continue;
            };
            for coedge in ir.geometry.loops[boundary].coedges() {
                if let Some(&coedge) = places.coedges.get(coedge) {
                    surface_by_coedge[coedge] = surface;
                }
            }
        }
    }
    let once_used_pcurves = cadmpeg_core::decode::unique_keys(
        ir.geometry
            .coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .map(|usage| usage.pcurve.clone()),
    );

    let mut applied = 0usize;
    let mut removed_pcurves = BTreeSet::new();
    let mut dropped_pcurve_uses = 0usize;
    for (ei, range) in flipped_edges {
        let ordered = crate::assemble::ordered_range(range);
        let (Some(curve), Some([start, end])) =
            (places.edge_curve(ir, ei), places.edge_ends(ir, ei))
        else {
            continue;
        };
        let low = cadmpeg_ir::eval::decode::curve_point(ctx, curve, ordered[0]);
        let Some(low) = cadmpeg_ir::eval::finite_or_refusal(low)? else {
            continue;
        };
        let need_swap = low.get().distance(end) < low.get().distance(start);
        let circle_opt = match curve {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => Some(*circle),
            _ => None,
        };
        let edge = &mut ir.geometry.edges[ei];
        let Ok(had_range) = super::super::apply_edge_range(edge, ordered, need_swap) else {
            continue;
        };
        if !had_range {
            annotations.derived(&edge.id, "carrier.param_range")?;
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
            let carriers = surface_by_coedge[ci]
                .map(|surface: usize| &ir.geometry.surfaces[surface])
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
                    if once_used_pcurves.contains(&usage.pcurve) {
                        if let Some(&pi) = places.pcurves.get(&usage.pcurve) {
                            let param_meta = cadmpeg_ir::scalar::FiniteVector::new(range)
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
                dropped_pcurve_uses = dropped_pcurve_uses
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("dropped pcurve count overflow"))?;
                removed_pcurves.insert(usage.pcurve);
            }
            coedge.pcurves = kept_pcurves;
        }
        applied = applied
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("repaired winding edge count overflow"))?;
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
    if circle.frame().axis().as_raw().cross(normal).norm() * circle.radius().get()
        > PLANE_CIRCLE_TOL
        || center.vector_from(plane.origin().get()).dot(normal).abs() > PLANE_CIRCLE_TOL
    {
        return None;
    }
    let center_uv = analytic_surface_parameters(surface, center)?;
    let p_lo = circle_point_at(circle, ordered[0]);
    let p_mid = circle_point_at(circle, 0.5 * (ordered[0] + ordered[1]));
    let lo_uv = analytic_surface_parameters(surface, p_lo)?;
    let mid_uv = analytic_surface_parameters(surface, p_mid)?;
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

pub(super) use crate::math::circle_point as circle_point_at;

pub(super) fn shorter_arc((forward, backward): ([f64; 2], [f64; 2])) -> [f64; 2] {
    let forward = ordered_range(forward);
    let backward = ordered_range(backward);
    if forward[1] - forward[0] <= backward[1] - backward[0] {
        forward
    } else {
        backward
    }
}

pub(super) fn other_arc((forward, backward): ([f64; 2], [f64; 2]), [lo, hi]: [f64; 2]) -> [f64; 2] {
    if angle_strictly_in_periodic_arc(lo.midpoint(hi), forward) {
        backward
    } else {
        forward
    }
}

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

struct PartnerArc<'a> {
    circle: &'a CircleCurve,
    range: Option<[f64; 2]>,
    ends: [Point3; 2],
}

fn turn_partners<'a>(
    pairs: &[[usize; 2]],
    turned: &mut BTreeMap<usize, [f64; 2]>,
    arc_of: impl Fn(usize) -> Option<PartnerArc<'a>>,
) -> Vec<(usize, [f64; 2])> {
    let mut added = Vec::new();
    loop {
        let before = added.len();
        for &[first, second] in pairs {
            let (known, known_range, target) = match (turned.get(&first), turned.get(&second)) {
                (Some(range), None) => (first, ordered_range(*range), second),
                (None, Some(range)) => (second, ordered_range(*range), first),
                _ => continue,
            };
            let (Some(from), Some(to)) = (arc_of(known), arc_of(target)) else {
                continue;
            };
            let assumed = || circle_arcs(to.circle, to.ends).map(shorter_arc);
            let Some(range) = to.range.or_else(assumed) else {
                continue;
            };
            let other = overlapping_partner_range(
                (from.circle, known_range, from.ends),
                (to.circle, range, to.ends),
            );
            if let Some(range) = other {
                turned.insert(target, range);
                added.push((target, range));
            }
        }
        if added.len() == before {
            return added;
        }
    }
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

pub(super) fn conic_arcs(
    conic: &SolvedCurveGeometry,
    ends: [Point3; 2],
) -> Option<([f64; 2], [f64; 2])> {
    let angle = |point| conic_angle_within(conic, point, EDGE_TOLERANCE_LIMIT_MM);
    let [first, last] = [angle(ends[0])?, angle(ends[1])?];
    let forward = f64::rem_euclid(last - first, std::f64::consts::TAU);
    let backward = f64::rem_euclid(first - last, std::f64::consts::TAU);
    if forward.min(backward) <= EPS_STANDARD_DECODE_GEOMETRY {
        return None;
    }
    let forward = crate::nurbs::canonical_periodic_range([first, first + forward])?;
    let [low, high] = crate::nurbs::canonical_periodic_range([last, last + backward])?;
    Some((forward, [high, low]))
}

fn circle_arcs(circle: &CircleCurve, ends: [Point3; 2]) -> Option<([f64; 2], [f64; 2])> {
    conic_arcs(&SolvedCurveGeometry::Circle(*circle), ends)
}

fn scaled_frame_axes(
    center: Point3,
    frame: &cadmpeg_ir::scalar::OrthonormalFrame3,
    major: f64,
    minor: f64,
) -> (Point3, Vector3, Vector3, f64) {
    let reference = *frame.reference().as_raw();
    let tangent = frame.axis().as_raw().cross(reference);
    (center, reference.scale(major), tangent.scale(minor), minor)
}

trait ConicCurve {
    fn frame_axes(&self) -> (Point3, Vector3, Vector3, f64);
    fn arcs(&self, ends: [Point3; 2]) -> Option<([f64; 2], [f64; 2])>;
}

impl ConicCurve for CircleCurve {
    fn frame_axes(&self) -> (Point3, Vector3, Vector3, f64) {
        let r = self.radius().get();
        scaled_frame_axes(self.center().get(), self.frame(), r, r)
    }

    fn arcs(&self, ends: [Point3; 2]) -> Option<([f64; 2], [f64; 2])> {
        circle_arcs(self, ends)
    }
}

impl ConicCurve for EllipseCurve {
    fn frame_axes(&self) -> (Point3, Vector3, Vector3, f64) {
        scaled_frame_axes(
            self.center().get(),
            self.frame(),
            self.major_radius().get(),
            self.minor_radius().get(),
        )
    }

    fn arcs(&self, ends: [Point3; 2]) -> Option<([f64; 2], [f64; 2])> {
        conic_arcs(&SolvedCurveGeometry::Ellipse(*self), ends)
    }
}

fn conic_bounds_gaps<C: ConicCurve>(
    conic: &C,
    ordered: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> (f64, f64) {
    let (center, cosine, sine, _) = conic.frame_axes();
    arc_bounds::branch_bounds_gaps(center, cosine, sine, ordered, bounds)
}

pub(super) fn circle_bounds_excess(
    circle: &CircleCurve,
    ordered: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> f64 {
    conic_bounds_gaps(circle, ordered, bounds).0
}

pub(super) fn ellipse_bounds_excess(
    ellipse: &EllipseCurve,
    ordered: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> f64 {
    conic_bounds_gaps(ellipse, ordered, bounds).0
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

struct ArcWitness {
    point: Point3,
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

fn angle_strictly_in_periodic_arc(angle: f64, range: [f64; 2]) -> bool {
    let lo = range[0].min(range[1]);
    let hi = range[0].max(range[1]);
    let span = hi - lo;
    let delta = f64::rem_euclid(angle - lo, std::f64::consts::TAU);
    delta > AZIMUTH_ENDPOINT_MARGIN_RAD && delta < span - AZIMUTH_ENDPOINT_MARGIN_RAD
}

/// Returns `Some(true)` if `theta` lies strictly in `pos` only, `Some(false)`
/// if strictly in `neg` only, and `None` if ambiguous or on neither arc.
fn classify_periodic_angle(theta: f64, pos: [f64; 2], neg: [f64; 2]) -> Option<bool> {
    match (
        angle_strictly_in_periodic_arc(theta, pos),
        angle_strictly_in_periodic_arc(theta, neg),
    ) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

fn circle_range_from_revolution_witnesses(
    surf_origin: Point3,
    surf_axis: Vector3,
    circle: &CircleCurve,
    ends: [Point3; 2],
    witnesses: &[ArcWitness],
    bounds: &[StandardFaceBounds],
) -> Option<[f64; 2]> {
    let c_axis = *circle.frame().axis().as_raw();
    let (_, apart) = parallel::lines(
        (surf_origin, UnitVector3::normalized(surf_axis)?),
        (circle.center().get(), *circle.frame().axis()),
        AXIS_PARALLEL_TOLERANCE,
    )?;
    if apart > ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
        return None;
    }
    let (pos, neg) = circle_arcs(circle, ends)?;
    let reference = *circle.frame().reference().as_raw();
    let tangent = c_axis.cross(reference);
    let mut saw_pos = false;
    let mut saw_neg = false;
    for &ArcWitness { point, beside } in witnesses {
        let offset = point.vector_from(surf_origin);
        let axial_part = surf_axis.scale(offset.dot(surf_axis));
        let radial = Vector3::new(
            offset.x - axial_part.x,
            offset.y - axial_part.y,
            offset.z - axial_part.z,
        );
        if radial.norm() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
            continue;
        }
        let theta = radial.dot(tangent).atan2(radial.dot(reference));
        if !theta.is_finite() {
            continue;
        }
        let Some(in_pos) = classify_periodic_angle(theta, pos, neg) else {
            continue;
        };
        if in_pos == beside {
            saw_neg = true;
        } else {
            saw_pos = true;
        }
    }
    let (selected, other) = match (saw_pos, saw_neg) {
        (true, false) => (pos, neg),
        (false, true) => (neg, pos),
        _ => return None,
    };
    if !bounds.is_empty()
        && bounds_contradict_arc(
            circle_bounds_excess(circle, ordered_range(selected), bounds),
            circle_bounds_excess(circle, ordered_range(other), bounds),
            circle.radius().get(),
        )
    {
        return None;
    }
    Some(selected)
}

fn ellipse_range_from_cylinder_witnesses(
    cylinder: &CylinderSurface,
    ellipse: &EllipseCurve,
    ends: [Point3; 2],
    witnesses: &[Point3],
    bounds: &[StandardFaceBounds],
) -> Option<[f64; 2]> {
    let conic = SolvedCurveGeometry::Ellipse(*ellipse);
    let (pos, neg) = conic_arcs(&conic, ends)?;

    let mut saw_pos = false;
    let mut saw_neg = false;
    for &w in witnesses {
        let Some(projected) = super::arc_bounds::project_witness_to_cylinder_ellipse(
            w,
            cylinder,
            ellipse,
            ANALYTIC_CURVE_ENDPOINT_TOLERANCE,
        ) else {
            continue;
        };
        let Some(theta) = conic_angle_within(&conic, projected, ANALYTIC_CURVE_ENDPOINT_TOLERANCE)
        else {
            continue;
        };
        match classify_periodic_angle(theta, pos, neg) {
            Some(true) => saw_pos = true,
            Some(false) => saw_neg = true,
            None => {}
        }
    }
    let (selected, other) = match (saw_pos, saw_neg) {
        (true, false) => (pos, neg),
        (false, true) => (neg, pos),
        _ => return None,
    };
    if !bounds.is_empty()
        && bounds_contradict_arc(
            ellipse_bounds_excess(ellipse, ordered_range(selected), bounds),
            ellipse_bounds_excess(ellipse, ordered_range(other), bounds),
            ellipse.minor_radius().get(),
        )
    {
        return None;
    }
    Some(selected)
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

fn facing_angle(known: &CircleCurve, range: [f64; 2], target: &CircleCurve) -> f64 {
    let mid_angle = range[0].midpoint(range[1]);
    let known_ref = *known.frame().reference().as_raw();
    let known_tan = known.frame().axis().as_raw().cross(known_ref);
    let cos_part = known_ref.scale(mid_angle.cos());
    let sin_part = known_tan.scale(mid_angle.sin());
    let mid_dir = Vector3::new(
        cos_part.x + sin_part.x,
        cos_part.y + sin_part.y,
        cos_part.z + sin_part.z,
    );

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
    let (pos, neg) = circle_arcs(target, target_ends)?;
    let mid_theta = facing_angle(known, known_range, target);
    if !mid_theta.is_finite() {
        return None;
    }
    classify_periodic_angle(mid_theta, pos, neg).map(|in_pos| if in_pos { neg } else { pos })
}

/// True when the stored face boxes contradict `selected_excess` and satisfy
/// the pass 3 disambiguation test for `other_excess` at `scale`.
fn bounds_contradict_arc(selected_excess: f64, other_excess: f64, scale: f64) -> bool {
    if !selected_excess.is_finite() || !other_excess.is_finite() {
        return false;
    }
    let max_allowed = (BOX_MAX_EXCESS_FRACTION * scale).min(BOX_MAX_EXCESS_MM);
    let min_other = BOX_MAX_EXCESS_FRACTION * scale;
    other_excess <= max_allowed
        && selected_excess >= min_other
        && selected_excess
            >= BOX_DISAMBIGUATION_RATIO * other_excess.max(ANALYTIC_CURVE_ENDPOINT_TOLERANCE)
}

fn unambiguous_box_conic_range<C: ConicCurve>(
    conic: &C,
    ends: [Point3; 2],
    bounds: &[StandardFaceBounds],
) -> Option<([f64; 2], Option<f64>)> {
    if bounds.is_empty() {
        return None;
    }
    let (pos, neg) = conic.arcs(ends)?;
    let (center, cosine, sine, scale) = conic.frame_axes();
    let (pos_gap, pos_admitted) = arc_bounds::branch_bounds_gaps(center, cosine, sine, pos, bounds);
    let (neg_gap, neg_admitted) =
        arc_bounds::branch_bounds_gaps(center, cosine, sine, ordered_range(neg), bounds);
    if bounds_contradict_arc(neg_gap, pos_gap, scale) {
        return Some((pos, (pos_admitted > 0.0).then_some(pos_gap)));
    }
    if bounds_contradict_arc(pos_gap, neg_gap, scale) {
        return Some((neg, (neg_admitted > 0.0).then_some(neg_gap)));
    }
    None
}

struct AntipodalAssignment {
    ranges: [[f64; 2]; 2],
    inferred: bool,
}

fn assign_antipodal_semicircle_pair(
    loop_face: usize,
    (e0, c0, ends0): (usize, &CircleCurve, [Point3; 2]),
    (e1, c1, ends1): (usize, &CircleCurve, [Point3; 2]),
    supports: &[StandardCurveSupport],
    face_bounds: &[Option<StandardFaceBounds>],
) -> Option<AntipodalAssignment> {
    let (pos0, neg0) = circle_arcs(c0, ends0)?;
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
        let axial_part = axis.scale(offset.dot(axis));
        let radial = Vector3::new(
            offset.x - axial_part.x,
            offset.y - axial_part.y,
            offset.z - axial_part.z,
        );
        if radial.norm() <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE {
            return None;
        }
        let reference = *circle.frame().reference().as_raw();
        let tangent = axis.cross(reference);
        let theta = radial.dot(tangent).atan2(radial.dot(reference));
        classify_periodic_angle(theta, pos, neg).map(|in_pos| if in_pos { pos } else { neg })
    };

    if let (Some(f0), Some(f1)) = (other_face(e0), other_face(e1)) {
        if f0 != f1 {
            let (pos1, neg1) = circle_arcs(c1, ends1)?;
            let pick0 = pick_from_center(c0, pos0, neg0, f0);
            let pick1 = pick_from_center(c1, pos1, neg1, f1);
            let comp = |circle, r: [f64; 2], other_circle, other_ends| {
                complementary_circle_range(
                    circle,
                    [r[0].min(r[1]), r[0].max(r[1])],
                    other_circle,
                    other_ends,
                )
            };
            let settled = match (pick0, pick1) {
                (Some(r0), Some(r1)) => {
                    let comp1 = comp(c0, r0, c1, ends1)?;
                    ((comp1[0] - r1[0]).abs() <= EPS_STANDARD_DECODE_GEOMETRY
                        && (comp1[1] - r1[1]).abs() <= EPS_STANDARD_DECODE_GEOMETRY)
                        .then_some([r0, r1])
                }
                (Some(r0), None) => Some([r0, comp(c0, r0, c1, ends1)?]),
                (None, Some(r1)) => Some([comp(c1, r1, c0, ends0)?, r1]),
                (None, None) => None,
            };
            if let Some(ranges) = settled {
                return Some(AntipodalAssignment {
                    ranges,
                    inferred: false,
                });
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
            .all(|(a, b): (Vector3, Vector3)| {
                Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z).norm() <= tolerance
            })
    };
    if !matches(witness_radials) && !matches([witness_radials[1], witness_radials[0]]) {
        return None;
    }
    let witness_reference = *witness.frame().reference().as_raw();
    let witness_tangent = witness.frame().axis().as_raw().cross(witness_reference);
    let midpoint = range[0].midpoint(range[1]);
    let cos_part = witness_reference.scale(midpoint.cos());
    let sin_part = witness_tangent.scale(midpoint.sin());
    let radial = Vector3::new(
        cos_part.x + sin_part.x,
        cos_part.y + sin_part.y,
        cos_part.z + sin_part.z,
    );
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
    use crate::test_support::test_geometry::{
        circle_curve, cylinder_surface, line_curve, xy_plane,
    };
    use std::f64::consts::{PI, TAU};

    use cadmpeg_ir::math::Vector3;

    use super::*;

    #[test]
    fn opposite_cylinder_arc_selects_the_same_semicircle() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let surface = cylinder_surface(origin, axis, reference, 2.0);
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
        let range =
            circle_range_from_revolution_witnesses(origin, axis, &circle, ends, &witnesses, &[])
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
            circle_range_from_revolution_witnesses(origin, axis, &circle, ends, &[neighbor], &[])
                .expect("arc beside the neighbor");
        assert!(range[0].abs() < 1.0e-12);
        assert!((range[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    }

    #[test]
    fn revolution_witness_drops_long_arc_when_face_box_contradicts_it() {
        use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};

        let radius = 17.711_f64;
        let start = 4.269_820_f64;
        let end = 5.154_896_f64;
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, -1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(origin, axis, reference, radius).expect("circle");
        let point_at = |angle: f64| Point3::new(radius * angle.cos(), -radius * angle.sin(), 0.0);
        let ends = [point_at(start), point_at(end)];
        let witnesses = [ArcWitness {
            point: Point3::new(-radius, 0.0, 0.0),
            beside: false,
        }];
        let bounds = StandardFaceBounds {
            aabb_center: [
                FiniteReal::new(-5.0635).unwrap(),
                FiniteReal::new(8.8555).unwrap(),
                FiniteReal::new(-0.3205).unwrap(),
            ],
            aabb_half_extents: [
                NonNegativeLength::new(12.6485).unwrap(),
                NonNegativeLength::new(8.8565).unwrap(),
                NonNegativeLength::new(0.3205).unwrap(),
            ],
            sphere_center: [
                FiniteReal::new(-5.0635).unwrap(),
                FiniteReal::new(8.8555).unwrap(),
                FiniteReal::new(-0.3205).unwrap(),
            ],
            sphere_radius: NonNegativeLength::new(16.0).unwrap(),
        };

        let unguarded = ordered_range(
            circle_range_from_revolution_witnesses(origin, axis, &circle, ends, &witnesses, &[])
                .expect("witness alone selects the long arc"),
        );
        assert!(unguarded[1] - unguarded[0] > PI);
        assert_eq!(
            circle_range_from_revolution_witnesses(
                origin,
                axis,
                &circle,
                ends,
                &witnesses,
                &[bounds],
            ),
            None
        );
        let (short, _) =
            unambiguous_box_conic_range(&circle, ends, &[bounds]).expect("pass 3 short arc");
        assert!((short[0] - start).abs() < 1.0e-12);
        assert!((short[1] - end).abs() < 1.0e-12);
    }

    #[test]
    fn cylinder_ellipse_witness_drops_long_arc_when_face_box_contradicts_it() {
        use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};

        let radius = 5.0_f64;
        let sqrt3 = 3.0_f64.sqrt();
        let half_sqrt3 = 0.5 * sqrt3;
        let cylinder = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("cylinder");
        let ellipse = EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(half_sqrt3, 0.0, 0.5),
            Vector3::new(0.5, 0.0, -half_sqrt3),
            2.0 * radius,
            radius,
        )
        .expect("ellipse");
        let start = PI / 3.0;
        let end = 2.0 * PI / 3.0;
        let point_at = |angle: f64| {
            Point3::new(
                radius * angle.cos(),
                radius * angle.sin(),
                -radius * sqrt3 * angle.cos(),
            )
        };
        let ends = [point_at(start), point_at(end)];
        let witnesses = [Point3::new(-radius, 0.0, 0.0)];
        let bounds = StandardFaceBounds {
            aabb_center: [
                FiniteReal::new(-1.25).unwrap(),
                FiniteReal::new(2.55).unwrap(),
                FiniteReal::new(0.0).unwrap(),
            ],
            aabb_half_extents: [
                NonNegativeLength::new(3.85).unwrap(),
                NonNegativeLength::new(2.55).unwrap(),
                NonNegativeLength::new(10.0).unwrap(),
            ],
            sphere_center: [
                FiniteReal::new(-1.25).unwrap(),
                FiniteReal::new(2.55).unwrap(),
                FiniteReal::new(0.0).unwrap(),
            ],
            sphere_radius: NonNegativeLength::new(12.0).unwrap(),
        };

        let unguarded = ordered_range(
            ellipse_range_from_cylinder_witnesses(&cylinder, &ellipse, ends, &witnesses, &[])
                .expect("witness alone selects the long arc"),
        );
        assert!(unguarded[1] - unguarded[0] > PI);
        assert_eq!(
            ellipse_range_from_cylinder_witnesses(&cylinder, &ellipse, ends, &witnesses, &[bounds],),
            None
        );
        let (short, excess) = unambiguous_box_conic_range(&ellipse, ends, &[bounds])
            .expect("pass 3 short ellipse arc");
        assert_eq!(excess, None);
        assert!((short[0] - start).abs() < 1.0e-12);
        assert!((short[1] - end).abs() < 1.0e-12);
    }

    #[test]
    fn box_circle_branch_reports_raw_excess_above_standard_allowance() {
        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(center, axis, reference, 10.0).expect("circle");
        let ends = [Point3::new(10.0, 0.0, 0.0), Point3::new(-10.0, 0.0, 0.0)];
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
            unambiguous_box_conic_range(&circle, ends, &[bounds]).expect("circle branch");
        assert!((range[0] - 0.0).abs() < 1.0e-12);
        assert!((range[1] - PI).abs() < 1.0e-12);
        let gap = excess.expect("excess above standard allowance must be reported");
        assert!((gap - 0.1).abs() < 1.0e-6);
    }

    #[test]
    fn box_circle_branch_admits_endpoint_within_edge_tolerance_limit() {
        use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};

        let radius = 2.117_f64;
        let end_angle = 0.871_574_f64;
        let offset = 0.0035;
        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, -1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(center, axis, reference, radius).expect("circle");
        let v0 = Point3::new(radius, 0.0, 0.0);
        let v1 = Point3::new(
            (radius + offset) * end_angle.cos(),
            -(radius + offset) * end_angle.sin(),
            0.0,
        );
        let ends = [v0, v1];
        let max_x = 2.119_804;
        let min_z = -0.11;
        let bounds = StandardFaceBounds {
            aabb_center: [
                FiniteReal::new(0.5 * (v1.x + max_x)).unwrap(),
                FiniteReal::new(0.5 * v1.y).unwrap(),
                FiniteReal::new(0.5 * min_z).unwrap(),
            ],
            aabb_half_extents: [
                NonNegativeLength::new(0.5 * (max_x - v1.x)).unwrap(),
                NonNegativeLength::new(-0.5 * v1.y).unwrap(),
                NonNegativeLength::new(-0.5 * min_z).unwrap(),
            ],
            sphere_center: [
                FiniteReal::new(0.5 * (v1.x + max_x)).unwrap(),
                FiniteReal::new(0.5 * v1.y).unwrap(),
                FiniteReal::new(0.5 * min_z).unwrap(),
            ],
            sphere_radius: NonNegativeLength::new(2.0).unwrap(),
        };
        let (range, excess) =
            unambiguous_box_conic_range(&circle, ends, &[bounds]).expect("short circle branch");
        assert!(range[0].abs() < 1.0e-12);
        assert!((range[1] - end_angle).abs() < 1.0e-12);
        let gap = excess.expect("excess above standard allowance must be reported");
        let expected_gap = offset * end_angle.cos();
        assert!((gap - expected_gap).abs() < 1.0e-12);
    }

    #[test]
    fn conic_arcs_rejects_endpoint_beyond_edge_tolerance_limit() {
        let beyond = EDGE_TOLERANCE_LIMIT_MM + 1.0e-3;
        let radius = 2.117_f64;
        let end_angle = 0.871_574_f64;
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("circle");
        let circle_ends = [
            Point3::new(radius, 0.0, 0.0),
            Point3::new(
                (radius + beyond) * end_angle.cos(),
                -(radius + beyond) * end_angle.sin(),
                0.0,
            ),
        ];
        assert_eq!(
            conic_arcs(&SolvedCurveGeometry::Circle(circle), circle_ends),
            None
        );

        let ellipse = EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            2.0,
        )
        .expect("ellipse");
        let ellipse_ends = [
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(0.0, 2.0 + beyond, 0.0),
        ];
        assert_eq!(
            conic_arcs(&SolvedCurveGeometry::Ellipse(ellipse), ellipse_ends),
            None
        );
    }

    #[test]
    fn unambiguous_box_ellipse_range_follows_shared_bounds_rule() {
        use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};

        let make_box = |center: [f64; 3], half: [f64; 3], radius: f64| StandardFaceBounds {
            aabb_center: center.map(|v| FiniteReal::new(v).expect("finite")),
            aabb_half_extents: half.map(|v| NonNegativeLength::new(v).expect("non-negative")),
            sphere_center: center.map(|v| FiniteReal::new(v).expect("finite")),
            sphere_radius: NonNegativeLength::new(radius).expect("non-negative"),
        };
        let ellipse = EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            5.0,
        )
        .expect("ellipse");
        let ends = [Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 5.0, 0.0)];

        // Both arcs fit.
        let both_fit = make_box([0.0, 0.0, 0.0], [10.0, 5.0, 0.1], 12.0);
        assert!(unambiguous_box_conic_range(&ellipse, ends, &[both_fit]).is_none());

        // Both arcs miss by more than min(0.05 * minor_radius, 0.5 mm) = 0.25 mm.
        let both_miss = make_box([5.0, 2.5, 0.0], [4.7, 2.2, 0.1], 6.0);
        assert!(unambiguous_box_conic_range(&ellipse, ends, &[both_miss]).is_none());

        // Short arc misses by 0.05 mm; complement misses by 0.40 mm (< 10 * 0.05 mm).
        let under_ratio = make_box([-0.025, 0.2, 0.0], [9.975, 4.8, 0.1], 12.0);
        assert!(unambiguous_box_conic_range(&ellipse, ends, &[under_ratio]).is_none());

        // Short arc misses by 0.10 mm (<= 0.25 mm); complement misses by 5.0 mm.
        let excess_box = make_box([5.0, 2.45, 0.0], [5.0, 2.45, 0.1], 6.0);
        let (range, excess) =
            unambiguous_box_conic_range(&ellipse, ends, &[excess_box]).expect("short arc");
        assert!(range[0].abs() < 1.0e-12);
        assert!((range[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
        assert!((excess.expect("reported raw excess") - 0.1).abs() < 1.0e-12);

        // One box separates the arcs cleanly and a second ties at zero.
        let box_pos = make_box([5.0, 2.5, 0.0], [5.0, 2.5, 0.1], 6.0);
        let (range, excess) = unambiguous_box_conic_range(&ellipse, ends, &[box_pos, both_fit])
            .expect("short arc wins overall");
        assert!(range[0].abs() < 1.0e-12);
        assert!((range[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
        assert_eq!(excess, None);
    }

    #[test]
    fn ellipse_pass_1_drops_contradicted_arc_and_pass_3_selects_complement_with_excess() {
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::{Curve, Surface};
        use cadmpeg_ir::ids::{CurveId, EdgeId, SurfaceId};
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};
        use cadmpeg_ir::topology::{Edge, EdgeCarrier};

        let radius = 10.0_f64;
        let sqrt3 = 3.0_f64.sqrt();
        let half_sqrt3 = 0.5 * sqrt3;
        let start = PI / 3.0;
        let end = 2.0 * PI / 3.0;
        let point_at = |angle: f64| {
            Point3::new(
                radius * angle.cos(),
                radius * angle.sin(),
                -radius * sqrt3 * angle.cos(),
            )
        };
        let witness = Point3::new(-radius, 0.0, 0.0);
        let points = [point_at(start), point_at(end), witness];

        let mut ir = CadIr::empty();
        let surf_id = SurfaceId::mint("catia:test:cyl#0").expect("surf");
        let cylinder = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("cylinder");
        ir.geometry.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
        ));
        let ellipse = EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(half_sqrt3, 0.0, 0.5),
            Vector3::new(0.5, 0.0, -half_sqrt3),
            2.0 * radius,
            radius,
        )
        .expect("ellipse");
        let e_curve_id = CurveId::mint("catia:test:ellipse#0").expect("cid0");
        ir.geometry.curves.push(Curve::new(
            e_curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        ));
        ir.geometry.edges.push(Edge::new(
            EdgeId::mint("catia:test:edge#0").expect("eid0"),
            EdgeCarrier::new(Some(e_curve_id.clone()), None).expect("carrier0"),
        ));
        for (i, &(a, b)) in [(1, 2), (2, 0)].iter().enumerate() {
            let cid = CurveId::mint(format!("catia:test:line#{i}")).expect("lcid");
            let dir = points[b].vector_from(points[a]);
            let len = dir.norm();
            ir.geometry.curves.push(Curve::new(
                cid.clone(),
                line_curve(points[a], dir.scale(1.0 / len)),
            ));
            ir.geometry.edges.push(Edge::new(
                EdgeId::mint(format!("catia:test:edge#{}", i + 1)).expect("leid"),
                EdgeCarrier::new(Some(cid), Some([0.0, len])).expect("lcarrier"),
            ));
        }

        let bindings = [(surf_id.clone(), false, 0)];
        let surface_indices = HashMap::from([(surf_id, 0)]);
        let curve_indices = ir
            .geometry
            .curves
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.clone(), i))
            .collect();
        let supports = [
            StandardCurveSupport {
                pos: 0,
                tag: 1,
                faces: [0, 0],
                geometry: StandardCurveGeometry::Bspline,
            },
            StandardCurveSupport {
                pos: 1,
                tag: 2,
                faces: [0, 0],
                geometry: StandardCurveGeometry::Line,
            },
            StandardCurveSupport {
                pos: 2,
                tag: 3,
                faces: [0, 0],
                geometry: StandardCurveGeometry::Line,
            },
        ];
        let edge_vertices = [[0, 1], [1, 2], [2, 0]];
        let topology = StandardTopology::new(
            &[vec![vec![(0, false), (1, false), (2, false)]]],
            edge_vertices.to_vec(),
            points
                .iter()
                .map(|&p| FinitePoint3::new(p).expect("finite point"))
                .collect(),
        )
        .expect("topology");
        // Witness arc spans y down to -10.0 (1.0 mm outside box y_min = -9.0).
        // Complement spans y up to +10.0 (0.05 mm outside box y_max = 9.95).
        let bounds = StandardFaceBounds {
            aabb_center: [
                FiniteReal::new(0.0).unwrap(),
                FiniteReal::new(0.475).unwrap(),
                FiniteReal::new(0.0).unwrap(),
            ],
            aabb_half_extents: [
                NonNegativeLength::new(10.0).unwrap(),
                NonNegativeLength::new(9.475).unwrap(),
                NonNegativeLength::new(20.0).unwrap(),
            ],
            sphere_center: [
                FiniteReal::new(0.0).unwrap(),
                FiniteReal::new(0.475).unwrap(),
                FiniteReal::new(0.0).unwrap(),
            ],
            sphere_radius: NonNegativeLength::new(25.0).unwrap(),
        };
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let sampled = [false; 3];
        let endpoints = |row: usize| edge_vertices[row].map(|v| points[v]);
        let vertex_position = |v: usize| points[v];

        // Without bounds, pass 1 selects the long witness arc through (-10, 0, 0).
        let unguarded = ordered_range(
            ellipse_range_from_cylinder_witnesses(
                &cylinder,
                &ellipse,
                endpoints(0),
                &[witness],
                &[],
            )
            .expect("witness arc selected"),
        );
        assert!(unguarded[1] - unguarded[0] > PI);
        // With bounds, pass 1 drops the contradicted witness arc.
        assert_eq!(
            ellipse_range_from_cylinder_witnesses(
                &cylinder,
                &ellipse,
                endpoints(0),
                &[witness],
                &[bounds],
            ),
            None
        );

        // Through both passes in ranges(), pass 1 drops the contradicted witness arc
        // and pass 3 selects the complement with raw excess 0.05 mm to charge
        // conic-branch-bounds-inferred.
        let with_box = ranges(
            &ctx,
            &CylindricalArcInputs {
                ir: &ir,
                bindings: &bindings,
                surface_indices: &surface_indices,
                curve_indices: &curve_indices,
                supports: &supports,
                face_bounds: &[Some(bounds)],
                topology: &topology,
                sampled: &sampled,
            },
            endpoints,
            vertex_position,
        )
        .expect("ranges with bounds");
        let arc = with_box
            .get(&0)
            .copied()
            .flatten()
            .expect("pass 3 complement selected");
        assert!((arc.range[0] - start).abs() < 1.0e-12);
        assert!((arc.range[1] - end).abs() < 1.0e-12);
        let gap = arc.bounds_excess.expect("bounds excess must be charged");
        assert!((gap - 0.05).abs() < 1.0e-12);
    }

    #[test]
    fn repair_ir_revolution_winding_syncs_cap_rebuilds_plane_pcurve_and_charges_dropped() {
        use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey};
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
        use cadmpeg_ir::geometry::{Curve, Surface};
        use cadmpeg_ir::ids::{
            CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ShellId, SurfaceId,
            VertexId,
        };
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::scalar::FiniteVector;
        use cadmpeg_ir::topology::{
            Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
            PcurveUse, Point, Sense, Vertex,
        };
        use cadmpeg_ir::Exactness;

        fn add_circle(ir: &mut CadIr, idx: usize, z: f64, r: f64) -> CurveId {
            let cid = CurveId::mint(format!("catia:test:curve#{idx}")).expect("cid");
            ir.geometry.curves.push(Curve::new(
                cid.clone(),
                circle_curve(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    r,
                ),
            ));
            cid
        }
        fn add_line(ir: &mut CadIr, idx: usize, p: Point3, dir: Vector3) -> CurveId {
            let cid = CurveId::mint(format!("catia:test:curve#{idx}")).expect("cid");
            ir.geometry
                .curves
                .push(Curve::new(cid.clone(), line_curve(p, dir)));
            cid
        }

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut ir = CadIr::empty();
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();

        let r = 10.0_f64;
        let cyl_id = SurfaceId::mint("catia:test:surf#0").expect("surf0");
        let cap_id = SurfaceId::mint("catia:test:surf#1").expect("surf1");
        ir.geometry.surfaces.push(Surface::new(
            cyl_id.clone(),
            cylinder_surface(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            ),
        ));
        ir.geometry.surfaces.push(Surface::new(
            cap_id.clone(),
            xy_plane(Point3::new(0.0, 0.0, 0.0)),
        ));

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
                ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
                vid
            })
            .collect();

        let c0 = add_circle(&mut ir, 0, 0.0, r);
        let c1 = add_circle(&mut ir, 1, 5.0, r);
        let c2 = add_line(&mut ir, 2, coords[1], Vector3::new(0.0, 0.0, 1.0));
        let c3 = add_line(&mut ir, 3, coords[3], Vector3::new(0.0, 0.0, -1.0));
        let c4 = add_circle(&mut ir, 4, 0.0, r);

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
                ends: Some(EdgeEnds::new(
                    vids[ends_idx[i].0].clone(),
                    vids[ends_idx[i].1].clone(),
                )),
                ..Edge::new(
                    eids[i].clone(),
                    EdgeCarrier::new(Some(curves_ref[i].clone()), ranges[i]).expect("carrier"),
                )
            });
        }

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

        let push_co = |ir: &mut CadIr,
                       idx: usize,
                       owner_loop: &LoopId,
                       edge: &EdgeId,
                       next: &CoedgeId,
                       sense: Sense,
                       pc: Option<PcurveId>| {
            ir.geometry.coedges.push(Coedge {
                pcurves: pc.into_iter().map(PcurveUse::new).collect(),
                ..Coedge::new(
                    co_ids[idx].clone(),
                    owner_loop.clone(),
                    edge.clone(),
                    next.clone(),
                    sense,
                )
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
        ir.geometry.faces.push(Face::new(
            face_cyl_id,
            shell_id.clone(),
            cyl_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![loop_cyl_id]),
        ));
        ir.geometry.faces.push(Face::new(
            face_cap_id,
            shell_id,
            cap_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![loop_cap_id]),
        ));

        let sampled = BTreeSet::from([0, 1].map(|row| ir.geometry.edges[row].id.clone()));
        let places = Places::new(&ir);
        let repair = |ir: &mut CadIr,
                      sampled: &BTreeSet<EdgeId>,
                      annotations: &mut AnnotationBuilder<_>,
                      refusal: &mut crate::nurbs::LaneRefusals| {
            let bounds = StatedBounds {
                families: &crate::face_family::FaceFamilies::default(),
                of_rows: &[],
            };
            repair_ir_revolution_winding(&ctx, ir, &places, &bounds, sampled, annotations, refusal)
                .expect("winding repair succeeds")
        };
        let kept = repair(&mut ir, &sampled, &mut annotations, &mut refusal);
        assert_eq!(kept, 0, "sampled intervals stay");

        let applied = repair(&mut ir, &BTreeSet::new(), &mut annotations, &mut refusal);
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
        assert!(ir.geometry.coedges[0].pcurves.is_empty());
        assert!(!ir.geometry.pcurves.iter().any(|p| p.id == pc_cyl));
        assert!(refusal.take_notes().iter().any(|n| n.code
            == crate::loss::CatiaLossCode::GeometryRevolutionWindingPcurvesDropped
                .note("")
                .code));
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

    #[test]
    fn overlapping_circle_arc_on_sphere_is_cleared_in_recovered() {
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::analytic::SphereSurface;
        use cadmpeg_ir::geometry::{Curve, Surface};
        use cadmpeg_ir::ids::{CurveId, EdgeId, SurfaceId};
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::topology::{Edge, EdgeCarrier};

        let radius = 5.0_f64;
        let p0 = Point3::new(radius, 0.0, 0.0);
        let p1 = Point3::new(0.0, radius, 0.0);
        let p2 = Point3::new(-radius, 0.0, 0.0);
        let points = [p0, p1, p2];

        let mut ir = CadIr::empty();
        let surf_id = SurfaceId::mint("catia:test:sphere#0").expect("surf");
        let sphere = SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("sphere");
        ir.geometry.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)),
        ));
        let equator = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("equator");
        let c0 = CurveId::mint("catia:test:circle#0").expect("c0");
        let c1 = CurveId::mint("catia:test:circle#1").expect("c1");
        let c2 = CurveId::mint("catia:test:circle#2").expect("c2");
        for cid in [&c0, &c1, &c2] {
            ir.geometry.curves.push(Curve::new(
                cid.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(equator)),
            ));
        }
        // Edge 0 spans [0, PI] (from p0 to p2 via p1), overlapping edge 1's endpoint p1.
        ir.geometry.edges.push(Edge::new(
            EdgeId::mint("catia:test:edge#0").expect("e0"),
            EdgeCarrier::new(Some(c0), Some([0.0, PI])).expect("carrier0"),
        ));
        ir.geometry.edges.push(Edge::new(
            EdgeId::mint("catia:test:edge#1").expect("e1"),
            EdgeCarrier::new(Some(c1), Some([std::f64::consts::FRAC_PI_2, PI])).expect("carrier1"),
        ));
        ir.geometry.edges.push(Edge::new(
            EdgeId::mint("catia:test:edge#2").expect("e2"),
            EdgeCarrier::new(Some(c2), Some([0.0, std::f64::consts::FRAC_PI_2])).expect("carrier2"),
        ));

        let bindings = [(surf_id.clone(), false, 0)];
        let surface_indices = HashMap::from([(surf_id, 0)]);
        let curve_indices = ir
            .geometry
            .curves
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.clone(), i))
            .collect();
        let supports: Vec<_> = (0..3)
            .map(|i| StandardCurveSupport {
                pos: i,
                tag: u32::try_from(i + 1).expect("small tag"),
                faces: [0, 0],
                geometry: StandardCurveGeometry::Circle {
                    center: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite"),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(radius).expect("positive"),
                },
            })
            .collect();
        let edge_vertices = [[0, 2], [2, 1], [1, 0]];
        let topology = StandardTopology::new(
            &[vec![vec![(0, false), (1, false), (2, false)]]],
            edge_vertices.to_vec(),
            points
                .iter()
                .map(|&p| FinitePoint3::new(p).expect("finite"))
                .collect(),
        )
        .expect("topology");
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let recovered = ranges(
            &ctx,
            &CylindricalArcInputs {
                ir: &ir,
                bindings: &bindings,
                surface_indices: &surface_indices,
                curve_indices: &curve_indices,
                supports: &supports,
                face_bounds: &[None],
                topology: &topology,
                sampled: &[false; 3],
            },
            |row| edge_vertices[row].map(|v| points[v]),
            |v| points[v],
        )
        .expect("ranges succeed");
        assert_eq!(recovered.get(&0), Some(&None));
    }

    #[test]
    fn tilted_large_radius_circle_is_not_flattened_to_plane_pcurve() {
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        ));
        let tilt = 0.0019_f64;
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, tilt.sin(), tilt.cos()),
            Vector3::new(1.0, 0.0, 0.0),
            500.0,
        )
        .expect("tilted circle");
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(super::rebuild_flipped_planar_circle_pcurve(
            &plane,
            &circle,
            [0.0, 1.0],
            &mut refusal
        )
        .is_none());
    }

    #[test]
    fn single_face_box_settles_antipodal_semicircle_pair() {
        let make_circle = |z: f64| {
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("circle")
        };
        let c0 = make_circle(0.0);
        let c1 = make_circle(0.0);
        let ends = [Point3::new(1.0, 0.0, 0.0), Point3::new(-1.0, 0.0, 0.0)];
        let make_support = |pos: usize, faces: [usize; 2]| StandardCurveSupport {
            pos,
            tag: u32::try_from(pos + 1).expect("small tag"),
            faces,
            geometry: StandardCurveGeometry::Circle {
                center: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("finite"),
                radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("positive"),
            },
        };
        let supports = [make_support(0, [0, 1]), make_support(1, [0, 2])];
        let neg_box = StandardFaceBounds {
            aabb_center: [0.0, -1.0, 0.0]
                .map(|v| cadmpeg_ir::scalar::FiniteReal::new(v).expect("finite")),
            aabb_half_extents: [1.0, 0.5, 1.0]
                .map(|v| cadmpeg_ir::scalar::NonNegativeLength::new(v).expect("nonneg")),
            sphere_center: [0.0, 0.0, 0.0]
                .map(|v| cadmpeg_ir::scalar::FiniteReal::new(v).expect("finite")),
            sphere_radius: cadmpeg_ir::scalar::NonNegativeLength::new(1.0).expect("nonneg"),
        };
        let face_bounds = [None, None, Some(neg_box)];
        let assignment = super::assign_antipodal_semicircle_pair(
            0,
            (0, &c0, ends),
            (1, &c1, ends),
            &supports,
            &face_bounds,
        )
        .expect("assignment");
        assert!(!assignment.inferred, "single face box must settle the pair");
        let mid = 0.5 * (assignment.ranges[1][0] + assignment.ranges[1][1]);
        assert!(
            mid.sin() < 0.0,
            "second arc must pass through negative y, got {:?}",
            assignment.ranges[1]
        );
    }
}
