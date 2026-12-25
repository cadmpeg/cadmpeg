// SPDX-License-Identifier: Apache-2.0
//! Planar containment and coupled winding after native boundary curves resolve.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set::{self, Flips};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{FaceLoops, PcurveUse, Sense};
use cadmpeg_ir::CadIr;

const CURVED_EDGE_SUBDIVISIONS: u32 = 16;
const PLANAR_SOURCE_ROUNDOFF_FACTOR: f64 = 3.0;
const PLANAR_CURVE_FIT_TOLERANCE_MM: f64 = 0.002;

pub(super) fn repair(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<usize, CodecError> {
    let curves: HashMap<_, _> = ir
        .geometry
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect();
    let pcurves: HashMap<_, _> = ir
        .geometry
        .pcurves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect();
    let edges: HashMap<_, _> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .map(|(i, edge)| (&edge.id, i))
        .collect();
    let coedges: HashMap<_, _> = ir
        .geometry
        .coedges
        .iter()
        .enumerate()
        .map(|(i, coedge)| (&coedge.id, i))
        .collect();
    let loops: HashMap<_, _> = ir
        .geometry
        .loops
        .iter()
        .enumerate()
        .map(|(i, boundary)| (&boundary.id, i))
        .collect();
    let surfaces: HashMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let point_positions: HashMap<_, _> = ir
        .geometry
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect();
    let vertex_positions: HashMap<_, _> = ir
        .geometry
        .vertices
        .iter()
        .filter_map(|vertex| {
            point_positions
                .get(&vertex.point)
                .map(|point| (&vertex.id, *point))
        })
        .collect();
    let mut uses = HashMap::<usize, Vec<(usize, bool)>>::new();
    for coedge in &ir.geometry.coedges {
        let (Some(&edge), Some(&boundary)) =
            (edges.get(&coedge.edge), loops.get(&coedge.owner_loop))
        else {
            continue;
        };
        uses.entry(edge)
            .or_default()
            .push((boundary, coedge.sense == Sense::Reversed));
    }
    let mut roles = Vec::new();
    let mut constraint = ir.geometry.edges.len();
    for (face_index, face) in ir.geometry.faces.iter().enumerate() {
        let Some(face_loops) = face.loops.boundary().filter(|loops| loops.len() >= 2) else {
            continue;
        };
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
            continue;
        };
        let mut rows = Vec::new();
        for id in face_loops {
            let Some(&boundary) = loops.get(id) else {
                continue;
            };
            let mut points = Vec::new();
            for id in ir.geometry.loops[boundary].coedges() {
                let Some(&index) = coedges.get(id) else {
                    points.clear();
                    break;
                };
                let coedge = &ir.geometry.coedges[index];
                let Some(&edge_index) = edges.get(&coedge.edge) else {
                    points.clear();
                    break;
                };
                let edge = &ir.geometry.edges[edge_index];
                let (Some(curve), Some(range), Some(ends)) = (
                    edge.curve().and_then(|id| curves.get(id)),
                    edge.param_range(),
                    &edge.ends,
                ) else {
                    points.clear();
                    break;
                };
                if coedge.use_curve.is_some() {
                    points.clear();
                    break;
                }
                let [mut start, mut end] = range.get();
                let vertex = if coedge.sense == Sense::Reversed {
                    std::mem::swap(&mut start, &mut end);
                    &ends.end
                } else {
                    &ends.start
                };
                let samples =
                    if matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Line(_))) {
                        1
                    } else {
                        CURVED_EDGE_SUBDIVISIONS
                    };
                for sample in 0..samples {
                    let point = if sample == 0 {
                        let Some(point) = vertex_positions.get(vertex) else {
                            points.clear();
                            break;
                        };
                        *point
                    } else {
                        let fraction = f64::from(sample) / f64::from(samples);
                        let Some(point) = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::curve_point(
                                    ctx,
                                    curve,
                                    start * (1.0 - fraction) + end * fraction,
                                ),
                            )?,
                        )?
                        else {
                            points.clear();
                            break;
                        };
                        point.get()
                    };
                    let Some(point) = project_source_point(point, plane) else {
                        points.clear();
                        break;
                    };
                    points.push(point);
                }
                if points.is_empty() {
                    break;
                }
            }
            rows.push((id.clone(), points));
        }
        let classified =
            crate::boundary_roles::classify_planar_boundaries(surface, &rows, refusal)?;
        let FaceLoops::Classified { outer, inner } = &classified else {
            continue;
        };
        let Some(outer_index) = rows.iter().position(|(id, _)| id == outer) else {
            continue;
        };
        let outer_area = signed_area(&rows[outer_index].1, plane);
        for inner in inner {
            let Some(inner_index) = rows.iter().position(|(id, _)| id == inner) else {
                continue;
            };
            let inner_area = signed_area(&rows[inner_index].1, plane);
            let opposite = outer_area.is_sign_positive() != inner_area.is_sign_positive();
            uses.insert(
                constraint,
                vec![(loops[outer], false), (loops[inner], opposite)],
            );
            constraint += 1;
        }
        roles.push((face_index, classified));
    }
    if roles.is_empty() {
        return Ok(0);
    }
    let Orientation {
        flips,
        mut unsettled,
    } = settle_orientation(&vec![None; ir.geometry.loops.len()], &uses);
    let unstated = |image: &PcurveUse| {
        pcurves
            .get(&image.pcurve)
            .and_then(|curve| curve.parameter_range())
            .and_then(|range| DirectedParameterRange::new(range.get()).ok())
            .map(Some)
            .ok_or(())
    };
    let mut plans = Vec::new();
    for (index, loop_) in ir.geometry.loops.iter().enumerate() {
        let group = flips.groups[index];
        if !flips.flipped[index] || unsettled[group] {
            continue;
        }
        let reversed = || {
            let mut uses = Vec::with_capacity(loop_.coedges().len());
            for id in loop_.coedges() {
                let index = coedges[id];
                let coedge = &ir.geometry.coedges[index];
                let mut images = coedge.pcurves.clone();
                if coedge.use_curve.is_some() || reverse_uses(&mut images, unstated).is_err() {
                    return None;
                }
                uses.push((index, images));
            }
            let mut boundary = loop_.boundary.clone();
            (!uses.is_empty() && boundary.reverse(unstated).is_ok()).then_some((uses, boundary))
        };
        match reversed() {
            Some((uses, boundary)) => plans.push((index, uses, boundary)),
            None => unsettled[group] = true,
        }
    }
    let settled = |index: usize| !unsettled[flips.groups[index]];
    plans.retain(|(index, _, _)| settled(*index));
    roles.retain(|(_, role)| role.stated().all(|id| settled(loops[id])));
    let changed = roles
        .iter()
        .filter(|(index, role)| ir.geometry.faces[*index].loops != *role)
        .count();
    for (index, uses, boundary) in plans {
        for (index, images) in uses {
            let coedge = &mut ir.geometry.coedges[index];
            coedge.sense = coedge.sense.reversed();
            coedge.pcurves = images;
        }
        ir.geometry.loops[index].boundary = boundary;
    }
    for (index, role) in roles {
        ir.geometry.faces[index].loops = role;
    }
    Ok(changed)
}

fn project_source_point(point: Point3, plane: &PlaneSurface) -> Option<Point3> {
    let origin = plane.origin().get();
    let normal = *plane.frame().axis().as_raw();
    let distance = point.vector_from(origin).dot(normal);
    let scale = [point.x, point.y, point.z, origin.x, origin.y, origin.z]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max);
    let tolerance = (PLANAR_SOURCE_ROUNDOFF_FACTOR * f64::from(f32::EPSILON) * scale)
        .max(PLANAR_CURVE_FIT_TOLERANCE_MM);
    (distance.abs() <= tolerance).then(|| point.translated(normal, -distance))
}

fn signed_area(points: &[Point3], plane: &PlaneSurface) -> f64 {
    let origin = plane.origin().get();
    let normal = *plane.frame().axis().as_raw();
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| {
            a.vector_from(origin)
                .cross(b.vector_from(origin))
                .dot(normal)
        })
        .sum::<f64>()
        * 0.5
}

/// The loops to reverse so that the two uses of an edge run opposite ways.
struct Orientation {
    flips: Flips,
    /// The groups of [`Flips::groups`] that keep their loops as they are: no
    /// choice of flips satisfies them, or one of their edges has more than two
    /// uses.
    unsettled: Vec<bool>,
}

/// The [`Orientation`] of the loops, from the flip that `seeds` fixes for each
/// one, and from the loop and the direction of each use of an edge.
fn settle_orientation(
    seeds: &[Option<bool>],
    edge_uses: &HashMap<usize, Vec<(usize, bool)>>,
) -> Orientation {
    let mut pairs = Vec::new();
    let mut crowded = Vec::new();
    for uses in edge_uses.values() {
        match uses.as_slice() {
            [] | [_] => {}
            [(left, left_reversed), (right, right_reversed)] => {
                pairs.push((*left, *right, left_reversed == right_reversed));
            }
            uses => crowded.extend(uses.iter().map(|(user, _)| *user)),
        }
    }
    let flips = disjoint_set::flips(seeds, pairs.iter().copied());
    let mut unsettled = vec![false; seeds.len()];
    let conflicting = flips.conflicts.iter().map(|&position| pairs[position].0);
    for index in conflicting.chain(crowded) {
        unsettled[flips.groups[index]] = true;
    }
    Orientation { flips, unsettled }
}

#[cfg(test)]
mod tests {
    use super::{project_source_point, settle_orientation};
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::math::{Point3, Vector3};
    use std::collections::HashMap;

    #[test]
    fn boundary_orientation_constraints_retain_the_flip_assignment() {
        let edge_uses = HashMap::from([
            (0, vec![(0, false), (1, false)]),
            (1, vec![(1, false), (2, true)]),
        ]);

        let orientation = settle_orientation(&[None; 4], &edge_uses);
        assert_eq!(orientation.flips.flipped, [false, true, true, false]);
        assert_eq!(orientation.unsettled, [false; 4]);
    }

    #[test]
    fn a_contradiction_holds_back_only_the_loops_it_joins() {
        let edge_uses = HashMap::from([
            // Two edges between the loops 0 and 1 ask for opposite choices.
            (0, vec![(0, false), (1, false)]),
            (1, vec![(0, false), (1, true)]),
            // Three loops use one edge.
            (2, vec![(2, false), (3, true), (4, true)]),
            (3, vec![(5, true), (6, true)]),
        ]);

        let orientation = settle_orientation(&[None; 7], &edge_uses);
        assert_eq!(
            orientation.unsettled,
            [true, false, true, true, true, false, false]
        );
        assert_eq!(orientation.flips.groups[1], 0);
        assert_eq!(orientation.flips.groups[6], 5);
        assert!(orientation.flips.flipped[6]);
    }

    #[test]
    fn source_float_roundoff_projects_onto_the_carrier_plane() {
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 12.7, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane");
        let projected = project_source_point(Point3::new(1.0, f64::from(12.7_f32), 2.0), &plane)
            .expect("source float roundoff");
        assert!(projected.distance(Point3::new(1.0, 12.7, 2.0)) < 1e-12);
        assert!(project_source_point(Point3::new(1.0, 12.71, 2.0), &plane).is_none());
    }
}
