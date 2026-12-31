// SPDX-License-Identifier: Apache-2.0
//! Faces on a sum surface that is written as its solved spline.

use std::f64::consts::TAU;

use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::SumSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PcurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::topology::{PcurveUse, Sense};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use crate::test_support::{decode_bytes, encode};

fn spline() -> NurbsSurface {
    let (r, h) = (CYLINDER_RADIUS, CYLINDER_HEIGHT);
    let arc = RationalArc::circular([0.0, TAU], [0.0, TAU]).expect("a full turn");
    let (points, weights) = arc
        .poles()
        .map(|pole| {
            let [x, y, _] = pole.on([0.0; 3], [r, 0.0, 0.0], [0.0, r, 0.0]);
            let weight = pole.weight.get();
            (
                vec![Point3::new(x, y, 0.0), Point3::new(x, y, h)],
                vec![weight, weight],
            )
        })
        .unzip();
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, arc.knots(), false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, h, h], false),
        NurbsSurfaceLanes::new(points, Some(weights)),
        false,
    )
    .expect("the cylinder spline")
}

/// The solid cylinder with its side stated as the sum of its bottom circle and
/// a line along the axis, and with the parameter curves of the side.
fn summed_cylinder() -> CadIr {
    let (r, h) = (CYLINDER_RADIUS, CYLINDER_HEIGHT);
    let mut ir = solid_cylinder();
    let line = CurveId::mint("test:model:curve#generator".to_owned()).expect("identity");
    ir.geometry.curves.push(Curve::new(
        line.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(r, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0))
                .expect("line"),
        )),
    ));
    let construction =
        ProceduralSurfaceId::mint("test:model:construction#side".to_owned()).expect("identity");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Sum(
            SumSurfaceConstruction::try_new(
                CurveId::mint("test:model:curve#bottom".to_owned()).expect("identity"),
                line,
                Vector3::new(r, 0.0, 0.0),
                None,
            )
            .expect("sum"),
        ),
        None,
    ));
    let side = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id.as_str().ends_with("#side"))
        .expect("the side surface");
    side.geometry = SurfaceGeometry::Procedural {
        construction,
        cache: Some(SolvedSurfaceGeometry::Nurbs(spline())),
    };
    for (coedge, origin, direction, range) in [
        ("side-bottom", [0.0, 0.0], [1.0, 0.0], [0.0, TAU]),
        ("side-seam-up", [TAU, 0.0], [0.0, 1.0], [0.0, h]),
        ("side-top", [0.0, h], [1.0, 0.0], [0.0, TAU]),
        ("side-seam-down", [0.0, 0.0], [0.0, 1.0], [0.0, h]),
    ] {
        let id = PcurveId::mint(format!("test:model:pcurve#{coedge}")).expect("identity");
        let [origin, direction] = [origin, direction].map(|[u, v]| Point2::new(u, v));
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(LinePcurve::try_new(origin, direction).expect("a line")),
            metadata: PcurveMetadata::general(None, FiniteVector::new(range), None),
        });
        ir.geometry
            .coedges
            .iter_mut()
            .find(|candidate| candidate.id.as_str().ends_with(&format!("#{coedge}")))
            .expect("the coedge")
            .pcurves = vec![PcurveUse::new(id)];
    }
    ir.finalize();
    ir
}

#[test]
fn a_curve_on_a_sum_surface_keeps_the_parameter_of_its_edge() {
    let (text, _) = encode(&summed_cylinder());
    let back = decode_bytes(text.as_bytes()).ir().clone();
    let mut checked = 0;
    for coedge in &back.geometry.coedges {
        let owner = &back.geometry.loops;
        let face = owner
            .iter()
            .find(|candidate| candidate.id == coedge.owner_loop)
            .map(|candidate| &candidate.face)
            .expect("the loop");
        let surface = back
            .geometry
            .faces
            .iter()
            .find(|candidate| candidate.id == *face)
            .and_then(|face| {
                back.geometry
                    .surfaces
                    .iter()
                    .find(|surface| surface.id == face.surface)
            })
            .and_then(|surface| surface.geometry.solved())
            .expect("a solved surface");
        if !matches!(surface, SolvedSurfaceGeometry::Nurbs(_)) {
            continue;
        }
        let edge = back
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .expect("the edge");
        let curve = back
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())
            .and_then(|curve| curve.geometry.solved())
            .expect("a solved edge curve");
        let used = coedge.pcurves.first().expect("a parameter curve");
        let pcurve = back
            .geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == used.pcurve)
            .expect("the parameter curve");
        // The written curve has its own domain over the range of its edge.
        let [start, end] = edge.param_range().expect("an edge range").get();
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            panic!("a spline parameter curve");
        };
        let knots = nurbs.knots().as_slice();
        let [from, until] = [knots[0], knots[knots.len() - 1]];
        for step in 0..=16 {
            let share = f64::from(step) / 16.0;
            let parameter = (end - start).mul_add(share, start);
            // The curve of a reversed coedge runs against its edge.
            let drawn = match coedge.sense {
                Sense::Forward => share,
                Sense::Reversed => 1.0 - share,
            };
            let at = (until - from).mul_add(drawn, from);
            let uv = pcurve_uv(Standard, &pcurve.geometry, at)
                .expect("a pcurve point")
                .get();
            let on_surface = surface_point(Standard, surface, uv.u, uv.v)
                .expect("a surface point")
                .get();
            let on_edge = curve_point(Standard, curve, parameter)
                .expect("a curve point")
                .get();
            let gap = on_surface.distance(on_edge);
            assert!(gap < 1.0e-6, "{gap} mm at {parameter} on {}", coedge.id);
        }
        checked += 1;
    }
    assert_eq!(checked, 4, "{text}");
}
