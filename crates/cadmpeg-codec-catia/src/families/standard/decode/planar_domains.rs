// SPDX-License-Identifier: Apache-2.0
//! Planar containment and coupled winding after native boundary curves resolve.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set::{self, Flips};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::DirectedParameterRange;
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
        let plane = match surface {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
            SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_),
            ) => None,
            _ => continue,
        };
        let mut rows = Vec::new();
        for id in face_loops {
            let on_edges = places
                .uses(ir, id)
                .is_some_and(|uses| uses.iter().all(|(coedge, _)| coedge.use_curve.is_none()));
            let ring = if on_edges {
                places.loop_ring(EvaluationAdmission::Decode(ctx), ir, id)?
            } else {
                None
            };
            let points = ring
                .filter(|ring| !ring.has_chord)
                .and_then(|ring| match plane {
                    Some(plane) => ring
                        .points
                        .into_iter()
                        .map(|point| crate::boundary_roles::project_source_point(point, plane))
                        .collect::<Option<Vec<_>>>(),
                    None => Some(ring.points),
                });
            rows.push((id.clone(), points.unwrap_or_default()));
        }
        let classified =
            crate::families::standard::decode::classify_surface_boundaries(surface, &rows, refusal);
        let FaceLoops::Classified { outer, inner } = &classified else {
            continue;
        };
        if let Some(plane) = plane {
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
                constraint = constraint.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("planar domain constraint key overflows usize")
                })?;
            }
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
    let mut dropped_faces = std::collections::BTreeSet::new();
    for (index, _, _) in &plans {
        if !settled(*index) {
            dropped_faces.insert(ir.geometry.loops[*index].face.as_str());
        }
    }
    for (index, role) in &roles {
        if !role.stated().all(|id| settled(places.loops[id])) {
            dropped_faces.insert(ir.geometry.faces[*index].id.as_str());
        }
    }
    if !dropped_faces.is_empty() {
        let faces: Vec<&str> = dropped_faces.into_iter().collect();
        refusal.push_note(
            crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed,
            format!(
                "{} face(s) left unresolved due to contradictory planar loop(s); \
                 loop reversals withheld: {}.",
                faces.len(),
                faces.join(", ")
            ),
        );
    }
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

struct Orientation {
    flips: Flips,
    unsettled: Vec<bool>,
}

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
    fn a_contradiction_holds_back_only_the_loops_it_joins() {
        let edge_uses = HashMap::from([
            (0, vec![(0, false), (1, false)]),
            (1, vec![(0, false), (1, true)]),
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

    #[test]
    fn cylindrical_face_with_two_arc_hole_is_classified_by_repair() {
        use super::repair;
        use crate::places::Places;
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::analytic::CylinderSurface;
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::{
            Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
            SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{
            CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
        };
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::topology::{
            Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, Point, Sense,
            Vertex,
        };

        let radius = 10.0_f64;
        let on_cyl =
            |theta: f64, z: f64| Point3::new(radius * theta.cos(), radius * theta.sin(), z);
        let mut ir = CadIr::empty();
        let surf_id = SurfaceId::mint("catia:test:cyl#0").expect("surf");
        ir.geometry.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .expect("cylinder"),
            )),
        ));
        let face_id = FaceId::mint("catia:test:face#0").expect("face");
        let shell_id = ShellId::mint("catia:test:shell#0").expect("shell");
        let outer_id = LoopId::mint("catia:test:loop#outer").expect("outer");
        let inner_id = LoopId::mint("catia:test:loop#inner").expect("inner");

        let add_vertex = |ir: &mut CadIr, tag: &str, pt: Point3| {
            let pid = PointId::mint(format!("catia:test:point#{tag}")).expect("pid");
            let vid = VertexId::mint(format!("catia:test:vertex#{tag}")).expect("vid");
            ir.geometry.points.push(Point::new(
                pid.clone(),
                FinitePoint3::new(pt).expect("finite"),
                None,
            ));
            ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
            vid
        };
        let add_edge = |ir: &mut CadIr,
                        tag: &str,
                        curve: CurveGeometry,
                        range: [f64; 2],
                        ends: [VertexId; 2]| {
            let cid = CurveId::mint(format!("catia:test:curve#{tag}")).expect("cid");
            let eid = EdgeId::mint(format!("catia:test:edge#{tag}")).expect("eid");
            ir.geometry.curves.push(Curve::new(cid.clone(), curve));
            let mut edge = Edge::new(
                eid.clone(),
                EdgeCarrier::new(Some(cid), Some(range)).expect("carrier"),
            );
            edge.ends = Some(EdgeEnds {
                start: ends[0].clone(),
                end: ends[1].clone(),
            });
            ir.geometry.edges.push(edge);
            eid
        };
        let add_loop = |ir: &mut CadIr, lid: &LoopId, edges: Vec<(EdgeId, String)>| {
            let mut coedges = Vec::new();
            for (eid, tag) in edges {
                let ceid = CoedgeId::mint(format!("catia:test:coedge#{tag}")).expect("ceid");
                ir.geometry.coedges.push(Coedge::new(
                    ceid.clone(),
                    lid.clone(),
                    eid,
                    ceid.clone(),
                    Sense::Forward,
                ));
                coedges.push(ceid);
            }
            ir.geometry.loops.push(Loop {
                id: lid.clone(),
                face: face_id.clone(),
                boundary: LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).expect("ring"),
                ),
            });
        };

        let ov = [
            on_cyl(-0.5, -2.0),
            on_cyl(0.5, -2.0),
            on_cyl(0.5, 2.0),
            on_cyl(-0.5, 2.0),
        ];
        let ov_ids: Vec<_> = ov
            .iter()
            .enumerate()
            .map(|(i, &p)| add_vertex(&mut ir, &format!("o{i}"), p))
            .collect();
        let mut outer_edges = Vec::new();
        for i in 0..4 {
            let j = (i + 1) % 4;
            let d = ov[j].vector_from(ov[i]);
            let len = d.norm();
            let line = crate::test_support::test_geometry::line_curve(ov[i], d.scale(1.0 / len));
            let eid = add_edge(
                &mut ir,
                &format!("o{i}"),
                line,
                [0.0, len],
                [ov_ids[i].clone(), ov_ids[j].clone()],
            );
            outer_edges.push((eid, format!("o{i}")));
        }
        add_loop(&mut ir, &outer_id, outer_edges);

        // Two-vertex hole bounded by two curved degree-1 NURBS arcs on the cylinder.
        let h0 = add_vertex(&mut ir, "h0", on_cyl(-0.1, 0.0));
        let h1 = add_vertex(&mut ir, "h1", on_cyl(0.1, 0.0));
        let arc_top = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
                vec![on_cyl(-0.1, 0.0), on_cyl(0.0, 0.5), on_cyl(0.1, 0.0)],
                None,
                false,
            )
            .expect("top arc"),
        ));
        let arc_bot = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
                vec![on_cyl(0.1, 0.0), on_cyl(0.0, -0.5), on_cyl(-0.1, 0.0)],
                None,
                false,
            )
            .expect("bot arc"),
        ));
        let e_top = add_edge(&mut ir, "ht", arc_top, [0.0, 1.0], [h0.clone(), h1.clone()]);
        let e_bot = add_edge(&mut ir, "hb", arc_bot, [0.0, 1.0], [h1, h0]);
        add_loop(
            &mut ir,
            &inner_id,
            vec![(e_top, "ht".to_owned()), (e_bot, "hb".to_owned())],
        );

        ir.geometry.faces.push(Face::new(
            face_id,
            shell_id,
            surf_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![outer_id.clone(), inner_id.clone()]),
        ));
        let places = Places::new(&ir);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let classified = crate::test_support::with_service_context(|ctx| {
            repair(ctx, &mut ir, &places, &mut refusal)
        })
        .expect("repair succeeds");
        assert_eq!(classified, 1);
        assert_eq!(
            ir.geometry.faces[0].loops,
            FaceLoops::Classified {
                outer: outer_id,
                inner: vec![inner_id],
            }
        );
    }

    #[test]
    fn contradictory_planar_hole_charges_loss() {
        use super::repair;
        use crate::places::Places;
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::analytic::LineCurve;
        use cadmpeg_ir::geometry::{
            Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
            SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{
            CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
        };
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::topology::{
            Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
            Point, Sense, Vertex,
        };

        let mut ir = CadIr::empty();
        let surf_id = SurfaceId::mint("catia:test:plane#0").expect("surf");
        ir.geometry.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane"),
            )),
        ));
        let face_id = FaceId::mint("catia:test:face#0").expect("face");
        let extra_face_id = FaceId::mint("catia:test:face#1").expect("extra face");
        let shell_id = ShellId::mint("catia:test:shell#0").expect("shell");
        let add_vertex = |ir: &mut CadIr, tag: &str, pt: Point3| {
            let pid = PointId::mint(format!("catia:test:point#{tag}")).expect("pid");
            let vid = VertexId::mint(format!("catia:test:vertex#{tag}")).expect("vid");
            ir.geometry.points.push(Point::new(
                pid.clone(),
                FinitePoint3::new(pt).expect("finite"),
                None,
            ));
            ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
            vid
        };
        let add_line =
            |ir: &mut CadIr, tag: &str, a: Point3, b: Point3, va: &VertexId, vb: &VertexId| {
                let d = b.vector_from(a);
                let len = d.norm();
                let cid = CurveId::mint(format!("catia:test:curve#{tag}")).expect("cid");
                let eid = EdgeId::mint(format!("catia:test:edge#{tag}")).expect("eid");
                ir.geometry.curves.push(Curve::new(
                    cid.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        LineCurve::try_new(a, d.scale(1.0 / len)).expect("line"),
                    )),
                ));
                ir.geometry.edges.push(Edge {
                    ends: Some(EdgeEnds::new(va.clone(), vb.clone())),
                    ..Edge::new(
                        eid.clone(),
                        EdgeCarrier::new(Some(cid), Some([0.0, len])).expect("carrier"),
                    )
                });
                eid
            };
        let add_poly = |ir: &mut CadIr, tag: &str, owner: &FaceId, pts: &[Point3]| {
            let vs: Vec<_> = pts
                .iter()
                .enumerate()
                .map(|(i, &p)| add_vertex(ir, &format!("{tag}{i}"), p))
                .collect();
            let edges: Vec<_> = (0..pts.len())
                .map(|i| {
                    let j = (i + 1) % pts.len();
                    add_line(ir, &format!("{tag}{i}"), pts[i], pts[j], &vs[i], &vs[j])
                })
                .collect();
            let lid = LoopId::mint(format!("catia:test:loop#{tag}")).expect("lid");
            let coedges: Vec<_> = edges
                .iter()
                .enumerate()
                .map(|(i, eid)| {
                    let cid = CoedgeId::mint(format!("catia:test:ce#{tag}{i}")).expect("ce");
                    ir.geometry.coedges.push(Coedge::new(
                        cid.clone(),
                        lid.clone(),
                        eid.clone(),
                        cid.clone(),
                        Sense::Forward,
                    ));
                    cid
                })
                .collect();
            ir.geometry.loops.push(Loop {
                id: lid.clone(),
                face: owner.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("ring")),
            });
            (lid, edges)
        };
        let (outer, outer_edges) = add_poly(
            &mut ir,
            "o",
            &face_id,
            &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                Point3::new(10.0, 10.0, 0.0),
                Point3::new(0.0, 10.0, 0.0),
            ],
        );
        let (inner, _) = add_poly(
            &mut ir,
            "i",
            &face_id,
            &[
                Point3::new(2.0, 2.0, 0.0),
                Point3::new(4.0, 2.0, 0.0),
                Point3::new(4.0, 4.0, 0.0),
                Point3::new(2.0, 4.0, 0.0),
            ],
        );
        for extra in ["x1", "x2"] {
            let lid = LoopId::mint(format!("catia:test:loop#{extra}")).expect("lid");
            let cid = CoedgeId::mint(format!("catia:test:ce#{extra}")).expect("ce");
            ir.geometry.coedges.push(Coedge::new(
                cid.clone(),
                lid.clone(),
                outer_edges[0].clone(),
                cid.clone(),
                Sense::Forward,
            ));
            ir.geometry.loops.push(Loop {
                id: lid.clone(),
                face: extra_face_id.clone(),
                boundary: LoopBoundary::Ring(LoopRing::single(cid)),
            });
        }
        ir.geometry.faces.push(Face::new(
            face_id,
            shell_id,
            surf_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![outer, inner]),
        ));
        let places = Places::new(&ir);
        let mut refusal = crate::nurbs::LaneRefusals::new();
        crate::test_support::with_service_context(|ctx| {
            repair(ctx, &mut ir, &places, &mut refusal)
        })
        .expect("repair succeeds");
        let notes = refusal.take_notes();
        assert!(
            notes.iter().any(|note| {
                note.code == crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed.kind()
                    && note.message.contains("catia:test:face#0")
            }),
            "expected a contradictory planar loop loss note naming the face, got {notes:?}"
        );
    }
}
