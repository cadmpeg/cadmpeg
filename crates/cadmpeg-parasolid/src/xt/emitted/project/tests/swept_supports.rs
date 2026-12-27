// SPDX-License-Identifier: Apache-2.0
//! Unit tests of curves on linear sweeps.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::key;
use crate::xt::emitted::evaluate;
use crate::xt::emitted::project::site::complete_parametric_curve_caches;
use crate::xt::emitted::project::ProjectedBrep;

const RADIUS: f64 = 10.0;
const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

fn procedural(
    brep: &mut ProjectedBrep,
    name: &str,
    definition: ProceduralSurfaceDefinition,
) -> SurfaceId {
    let construction = ProceduralSurfaceId::mint(key(&format!("{name}-construction"))).unwrap();
    let id = SurfaceId::mint(key(name)).unwrap();
    brep.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    brep.surfaces.push(Surface {
        id: id.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
    });
    id
}

/// `directrix` swept along the z axis.
fn swept(directrix: SolvedCurveGeometry) -> (ProjectedBrep, SurfaceId) {
    let mut brep = ProjectedBrep::default();
    let id = CurveId::mint(key("directrix")).unwrap();
    brep.curves.push(Curve {
        id: id.clone(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Solved(directrix),
    });
    let sweep = LinearSweepSurfaceConstruction::try_new(id, UP).unwrap();
    let id = procedural(
        &mut brep,
        "sweep",
        ProceduralSurfaceDefinition::LinearSweep(sweep),
    );
    (brep, id)
}

fn quarter_circle() -> SolvedCurveGeometry {
    SolvedCurveGeometry::Nurbs(
        NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(RADIUS, 0.0, 0.0),
                Point3::new(RADIUS, RADIUS, 0.0),
                Point3::new(0.0, RADIUS, 0.0),
            ],
            Some(vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
            false,
        )
        .unwrap(),
    )
}

/// A curve that runs up `sweep` from height 3 to 5.
fn push_parametric_curve(brep: &mut ProjectedBrep, name: &str, sweep: SurfaceId, end: f64) {
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 3.0), Point2::new(end, 5.0)],
            None,
            false,
        )
        .unwrap(),
    };
    let context = IntcurveSupportContext::without_discontinuities(
        [
            IntcurveSupportSide {
                surface: Some(sweep),
                pcurve: Some(pcurve.into()),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.25, 1.0],
    )
    .unwrap();
    let construction = ProceduralCurveId::mint(key(&format!("{name}-construction"))).unwrap();
    brep.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
            fit_tolerance: None,
        },
    ));
    brep.curves.push(Curve {
        id: CurveId::mint(key(name)).unwrap(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction,
            cache: None,
        },
    });
}

#[test]
fn a_parameter_space_curve_on_a_linear_sweep_gets_its_curve() {
    let origin = Point3::new(0.0, 0.0, 0.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    for directrix in [
        quarter_circle(),
        SolvedCurveGeometry::Circle(CircleCurve::try_new(origin, UP, x, RADIUS).unwrap()),
        SolvedCurveGeometry::Ellipse(EllipseCurve::try_new(origin, UP, x, RADIUS, 4.0).unwrap()),
        SolvedCurveGeometry::Line(LineCurve::try_new(origin, x).unwrap()),
    ] {
        let (mut brep, sweep) = swept(directrix);
        push_parametric_curve(&mut brep, "edge", sweep, 1.0);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert_eq!(
            complete_parametric_curve_caches(&ctx, None, &mut brep).unwrap(),
            1
        );
        let curve = &brep.curves.last().unwrap().geometry;
        let directrix = &brep.curves[0].geometry;
        for t in [0.25, 0.5, 0.875, 1.0] {
            let point = evaluate::curve_point(&ctx, curve, t)
                .unwrap()
                .unwrap()
                .get();
            let below = evaluate::curve_point(&ctx, directrix, t)
                .unwrap()
                .unwrap()
                .get();
            let expected = Point3::new(below.x, below.y, 3.0 + 2.0 * t);
            assert!(point.distance(expected) <= 1.0e-5, "{point:?} {expected:?}");
        }
    }
}

/// The surface goes on past the end of its section in a straight line, and the
/// polynomial of the last span does not.
#[test]
fn a_parameter_space_curve_past_the_end_of_a_section_gets_no_curve() {
    for (end, completed) in [(1.0 + 1.0e-12, 1), (1.1, 0)] {
        let (mut brep, sweep) = swept(quarter_circle());
        push_parametric_curve(&mut brep, "edge", sweep, end);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let count = complete_parametric_curve_caches(&ctx, None, &mut brep).unwrap();
        assert_eq!(count, completed, "{end}");
    }
}

/// The cache of a construction is beside the section by its fit tolerance.
#[test]
fn a_parameter_space_curve_on_a_section_that_is_a_chart_gets_no_curve() {
    let (mut brep, sweep) = swept(quarter_circle());
    push_parametric_curve(&mut brep, "edge", sweep, 1.0);
    let CurveGeometry::Solved(section) = brep.curves[0].geometry.clone() else {
        panic!("a solved section");
    };
    brep.curves[0].geometry = CurveGeometry::Procedural {
        construction: ProceduralCurveId::mint(key("section-construction")).unwrap(),
        cache: Some(section),
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let count = complete_parametric_curve_caches(&ctx, None, &mut brep).unwrap();
    assert_eq!(count, 0);
}
