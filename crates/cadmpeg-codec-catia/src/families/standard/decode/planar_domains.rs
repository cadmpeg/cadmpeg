// SPDX-License-Identifier: Apache-2.0
//! Planar containment and coupled winding after native boundary curves resolve.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set::{self, Flips};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{FaceLoops, PcurveUse, Sense};
use cadmpeg_ir::CadIr;

use crate::places::Places;

pub(super) fn repair(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    places: &Places,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<usize, CodecError> {
    let mut uses = HashMap::<usize, Vec<(usize, bool)>>::new();
    for coedge in &ir.geometry.coedges {
        let (Some(&edge), Some(&boundary)) = (
            places.edges.get(&coedge.edge),
            places.loops.get(&coedge.owner_loop),
        ) else {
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
        let Some(surface) = places.surface(ir, &face.surface) else {
            continue;
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
            continue;
        };
        let mut rows = Vec::new();
        for id in face_loops {
            // The curve of a use stands beside the curve of its edge.
            let on_edges = places
                .uses(ir, id)
                .is_some_and(|uses| uses.iter().all(|(coedge, _)| coedge.use_curve.is_none()));
            let ring = if on_edges {
                places.loop_ring(EvaluationAdmission::Decode(ctx), ir, id)?
            } else {
                None
            };
            let on_plane = |point| crate::boundary_roles::project_source_point(point, plane);
            let points = ring.filter(|ring| !ring.has_chord).and_then(|ring| {
                ring.points
                    .into_iter()
                    .map(on_plane)
                    .collect::<Option<Vec<_>>>()
            });
            rows.push((id.clone(), points.unwrap_or_default()));
        }
        let classified =
            crate::boundary_roles::classify_surface_boundaries(surface, &rows, refusal);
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
                vec![
                    (places.loops[outer], false),
                    (places.loops[inner], opposite),
                ],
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
        places
            .pcurves
            .get(&image.pcurve)
            .and_then(|&place| ir.geometry.pcurves[place].parameter_range())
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
                let index = places.coedges[id];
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
    roles.retain(|(_, role)| role.stated().all(|id| settled(places.loops[id])));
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
    use super::settle_orientation;
    use crate::boundary_roles::project_source_point;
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
