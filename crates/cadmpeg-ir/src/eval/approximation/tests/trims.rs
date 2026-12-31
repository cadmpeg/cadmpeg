// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn untrimmed_second_face_does_not_rescue_surface_with_failed_trim() {
    use crate::geometry::analytic::LineCurve;
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    use crate::geometry::{ProceduralSurface, SurfaceGeometry};
    use crate::ids::{CoedgeId, LoopId, ProceduralSurfaceId};
    use crate::math::Vector3;

    let mut ir = crate::examples::unit_cube().unwrap();
    let face_index = 0;
    let shared_surface = ir.geometry.faces[face_index].surface.clone();
    let directrix = CurveId::mint("test:model:curve#directrix-untrimmed").unwrap();
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    ));
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#plane-untrimmed").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                directrix,
                None,
                Vector3::new(0.0, 1.0, 0.0),
                None,
                None,
            )
            .unwrap(),
        ),
        None,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == shared_surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    let face0_loop = ir.geometry.faces[face_index]
        .loops
        .stated()
        .next()
        .unwrap()
        .clone();
    let first_coedge_id = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .coedges()[0]
        .clone();
    let pid = PcurveId::mint("test:model:pcurve#bad-only").unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pid.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(100.0, 100.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry
        .coedges
        .iter_mut()
        .find(|c| c.id == first_coedge_id)
        .unwrap()
        .pcurves = vec![PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        ..PcurveUse::new(pid)
    }];
    // Add an untrimmed second face sharing the same procedural surface.
    let mut face1 = ir.geometry.faces[face_index].clone();
    face1.id = crate::ids::FaceId::mint("test:model:face#untrimmed").unwrap();
    let loop1_id = LoopId::mint("test:model:loop#untrimmed").unwrap();
    let coedge1_id = CoedgeId::mint("test:model:coedge#untrimmed").unwrap();
    let mut loop1 = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .clone();
    loop1.id = loop1_id.clone();
    loop1.face = face1.id.clone();
    loop1
        .replace_ring(vec![coedge1_id.clone()], Vec::new())
        .unwrap();
    let mut coedge1 = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.id == first_coedge_id)
        .unwrap()
        .clone();
    coedge1.id = coedge1_id;
    coedge1.owner_loop = loop1_id.clone();
    coedge1.pcurves.clear();
    face1.loops = crate::topology::FaceLoops::unspecified(vec![loop1_id]);
    ir.geometry.faces.push(face1);
    ir.geometry.loops.push(loop1);
    ir.geometry.coedges.push(coedge1);

    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let mut approximator = Approximator::new(&ir, &context);
    assert!(
        approximator.surface(shared_surface.as_str()).is_none(),
        "an untrimmed face must not rescue a procedural surface whose trimmed face fails"
    );
}

#[test]
fn closed_edge_trim_near_seam_from_both_sides_passes_trims_meet_vertices() {
    use crate::geometry::analytic::CircleCurve;
    use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
    use crate::math::portable::Portable;
    use crate::math::Vector3;
    use crate::scalar::FinitePoint3;
    use crate::topology::{EdgeCarrier, EdgeEnds};
    use std::f64::consts::TAU;

    // Full-circle closed edge of radius 10 where start == end at angle 0 (and TAU).
    let radius = 10.0_f64;
    let mut ir = crate::examples::unit_cube().unwrap();
    let circle_id = CurveId::mint("test:model:curve#full-circle").unwrap();
    ir.geometry.curves.push(Curve::new(
        circle_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
    ));
    let face0_loop = ir.geometry.faces[0].loops.stated().next().unwrap().clone();
    let coedge_idx = ir
        .geometry
        .coedges
        .iter()
        .position(|c| c.owner_loop == face0_loop)
        .unwrap();
    let edge_id = ir.geometry.coedges[coedge_idx].edge.clone();
    let edge = ir
        .geometry
        .edges
        .iter_mut()
        .find(|e| e.id == edge_id)
        .unwrap();
    edge.carrier = EdgeCarrier::new(Some(circle_id), Some([0.0, TAU])).unwrap();
    let start_vid = edge.ends.as_ref().unwrap().start.clone();
    edge.ends = Some(EdgeEnds {
        start: start_vid.clone(),
        end: start_vid.clone(),
    });
    let start_point_id = ir
        .geometry
        .vertices
        .iter()
        .find(|v| v.id == start_vid)
        .unwrap()
        .point
        .clone();
    ir.geometry
        .points
        .iter_mut()
        .find(|p| p.id == start_point_id)
        .unwrap()
        .set_position(FinitePoint3::new(Point3::new(radius, 0.0, 0.0)).unwrap());

    // Unevenly knotted piecewise-linear B-spline in (angle, z) that runs 0 -> 2*pi
    // while dwelling near the seam on the far side (e.g., 2*pi - 0.12 rad) at an
    // interior probe where the nearest edge sample is the seam (0 == TAU).
    let pcurve_id = PcurveId::mint("test:model:pcurve#seam-uneven").unwrap();
    let nurbs = PcurveNurbs::new(
        1,
        vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
        PcurveNurbsPoles::Polynomial {
            points: vec![
                FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                FinitePoint2::new(Point2::new(TAU * 0.45, 0.0)).unwrap(),
                FinitePoint2::new(Point2::new(TAU - 0.12, 0.0)).unwrap(),
                FinitePoint2::new(Point2::new(TAU - 0.02, 0.0)).unwrap(),
                FinitePoint2::new(Point2::new(TAU, 0.0)).unwrap(),
            ],
        },
        false,
    )
    .unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Nurbs { nurbs },
        metadata: PcurveMetadata::default(),
    });
    let coedge_id = ir.geometry.coedges[coedge_idx].id.clone();
    ir.geometry.coedges[coedge_idx].pcurves = vec![PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
        ..PcurveUse::new(pcurve_id)
    }];
    ir.geometry
        .loops
        .iter_mut()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .replace_ring(vec![coedge_id], Vec::new())
        .unwrap();
    let index = ModelIndex::new_model_only(&ir);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let evaluation = super::super::FitEvaluation {
        context: &context,
        work: WorkBudget::new(1 << 20),
        exact_curve_work: WorkBudget::new(1 << 20),
        strict_curve_work: WorkBudget::new(1 << 20),
        refusal: std::cell::Cell::new(None),
        ahead: None,
    };
    let mut cyl_eval = |u: f64, v: f64| {
        Some(Point3::new(
            radius * u.portable_cos(),
            radius * u.portable_sin(),
            v,
        ))
    };
    let face_ref = &ir.geometry.faces[0];
    assert!(
        trims_meet_vertices(
            &ir,
            &index,
            &[face_ref],
            [[0.0, TAU], [-1.0, 1.0]],
            1.0e-4,
            &evaluation,
            &mut cyl_eval,
        ),
        "closed-edge trim with interior points on either side of the seam must pass"
    );
}
