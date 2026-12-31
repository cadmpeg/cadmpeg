// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector3;

use crate::loss::CatiaLossCode;
use crate::test_support::test_rolling_ball::rolling_ball;
use crate::test_support::test_sheet::add_sheet;

fn complete(ir: &mut CadIr) -> Vec<LossNote> {
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let mut losses = Vec::new();
    crate::test_support::with_service_context(|ctx| {
        super::complete(ctx, ir, &mut annotations, &mut losses)
    })
    .expect("complete the caches");
    losses
}

fn stated(ir: &mut CadIr, definition: ProceduralSurfaceDefinition) -> SurfaceGeometry {
    let key = ir.geometry.procedural_surfaces.len();
    let construction =
        ProceduralSurfaceId::mint(format!("catia:test:construction#{key}")).expect("id");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    SurfaceGeometry::Procedural {
        construction,
        cache: None,
    }
}

fn extrusion(ir: &mut CadIr, z: f64) -> SurfaceGeometry {
    let directrix = CurveId::mint("catia:test:curve#directrix").expect("id");
    let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![3.0, 3.0, 23.0, 23.0],
        vec![Point3::new(-5.0, 2.0, z), Point3::new(15.0, 2.0, z)],
        None,
        false,
    )
    .expect("directrix");
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
    ));
    let direction = FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("direction");
    let definition = ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
        directrix, None, direction, None, None,
    ));
    stated(ir, definition)
}

fn cache(ir: &CadIr, surface: usize) -> &NurbsSurface {
    let SurfaceGeometry::Procedural {
        cache: Some(SolvedSurfaceGeometry::Nurbs(cache)),
        ..
    } = &ir.geometry.surfaces[surface].geometry
    else {
        panic!("the construction has a NURBS cache");
    };
    cache
}

fn point(surface: &NurbsSurface, u: f64, v: f64) -> Point3 {
    cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        u,
        v,
    )
    .expect("a point of the cache")
    .get()
}

#[test]
fn an_extrusion_takes_its_exact_form_past_the_loops() {
    let mut ir = CadIr::empty();
    add_sheet(&mut ir, "swept", 4.0);
    ir.geometry.surfaces[0].geometry = extrusion(&mut ir, 4.0);
    assert!(complete(&mut ir).is_empty());
    let cache = cache(&ir, 0);
    assert!(cache.cache_fit_tolerance().is_none());
    assert_eq!(cache.u_knots().as_slice(), [3.0, 3.0, 23.0, 23.0]);
    assert_eq!(cache.v_knots().as_slice(), [-3.25, -3.25, 9.25, 9.25]);
    assert!(point(cache, 13.0, 8.0).distance(Point3::new(5.0, 10.0, 4.0)) <= 1.0e-9);
}

#[test]
fn an_offset_is_fitted_over_the_loops_and_states_its_distance() {
    let mut ir = CadIr::empty();
    add_sheet(&mut ir, "offset", 6.0);
    let support = SurfaceId::mint("catia:test:surface#support").expect("id");
    let geometry = extrusion(&mut ir, 4.0);
    ir.geometry
        .surfaces
        .push(Surface::new(support.clone(), geometry));
    ir.geometry.surfaces[0].geometry = stated(
        &mut ir,
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            support,
            FiniteReal::new(2.0).expect("distance"),
        )),
    );
    assert!(complete(&mut ir).is_empty());
    let fitted = cache(&ir, 0);
    assert!(fitted.cache_fit_tolerance().expect("tolerance").get() <= 1.0e-9);
    let domain = |knots: &[f64]| [knots[0], knots[knots.len() - 1]];
    for (found, expected) in [
        (domain(fitted.u_knots()), [6.75, 19.25]),
        (domain(fitted.v_knots()), [-3.25, 9.25]),
    ] {
        assert!((found[0] - expected[0]).abs() <= 1.0e-6);
        assert!((found[1] - expected[1]).abs() <= 1.0e-6);
    }
    assert!(point(fitted, 13.0, 3.0).distance(Point3::new(5.0, 5.0, 6.0)) <= 1.0e-6);
    assert!(cache(&ir, 1).cache_fit_tolerance().is_none());
}

#[test]
fn a_rolling_ball_states_the_measured_distance_of_its_fit() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut ir = CadIr::empty();
    add_sheet(&mut ir, "blend", 4.0);
    ir.geometry.surfaces[0].geometry = stated(&mut ir, rolling_ball([quarter; 2]));
    assert!(complete(&mut ir).is_empty());
    let fitted = cache(&ir, 0);
    let tolerance = fitted.cache_fit_tolerance().expect("tolerance").get();
    assert!(tolerance > 0.0 && tolerance <= 5.0e-4);
    for (u, v) in [(2.0, 0.0), (5.0, 0.3), (9.0, 1.0)] {
        let expected = Point3::new(3.0 * (v * quarter).cos(), 3.0 * (v * quarter).sin(), u);
        assert!(point(fitted, u, v).distance(expected) <= 2.0 * tolerance + 1.0e-9);
    }
}

#[test]
fn a_construction_without_a_cache_charges_its_faces() {
    let mut ir = CadIr::empty();
    add_sheet(&mut ir, "open", 4.0);
    add_sheet(&mut ir, "solved", 9.0);
    let absent = CurveId::mint("catia:test:curve#absent").expect("id");
    let direction = FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("direction");
    ir.geometry.surfaces[0].geometry = stated(
        &mut ir,
        ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
            absent, None, direction, None, None,
        )),
    );
    let losses = complete(&mut ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        CatiaLossCode::GeometrySurfaceCacheNotTransferred.kind()
    );
    assert!(losses[0].message.contains("1 face(s)"));
    assert!(losses[0].message.contains("catia:test:face#open"));
}

#[test]
fn chained_offsets_cache_in_dependency_order() {
    let mut ir = CadIr::empty();
    add_sheet(&mut ir, "outer", 8.0);
    let base = SurfaceId::mint("catia:test:surface#base").expect("id");
    let middle = SurfaceId::mint("catia:test:surface#middle").expect("id");
    let base_geom = extrusion(&mut ir, 4.0);
    ir.geometry
        .surfaces
        .push(Surface::new(base.clone(), base_geom));
    let middle_geom = stated(
        &mut ir,
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            base,
            FiniteReal::new(2.0).expect("distance"),
        )),
    );
    ir.geometry
        .surfaces
        .push(Surface::new(middle.clone(), middle_geom));
    ir.geometry.surfaces[0].geometry = stated(
        &mut ir,
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            middle,
            FiniteReal::new(2.0).expect("distance"),
        )),
    );
    assert!(complete(&mut ir).is_empty());
    let fitted = cache(&ir, 0);
    assert!(point(fitted, 13.0, 3.0).distance(Point3::new(5.0, 5.0, 8.0)) <= 1.0e-6);
}

#[test]
fn small_variable_radius_jet_is_not_masked_by_one_mm_floor() {
    use cadmpeg_ir::geometry::blends::{
        RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
    };
    let rest = Vector3::new(0.0, 0.0, 0.0);
    let along = Vector3::new(0.0, 0.0, 1.0);
    let derivative = |vector| RollingBallJetDerivative {
        first_limit: vector,
        second_limit: vector,
        center: vector,
        angle: 0.0,
    };
    let station = |knot: f64, radius: f64| RollingBallJetStation {
        knot,
        multiplicity: 6,
        site: RollingBallJetSite {
            first_limit: Point3::new(radius, 0.0, knot),
            second_limit: Point3::new(0.0, radius, knot),
            center: Point3::new(0.0, 0.0, knot),
            angle: std::f64::consts::FRAC_PI_2,
            first_derivative: derivative(along),
            second_derivative: derivative(rest),
        },
    };
    let def = ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::try_new(5, vec![station(0.0, 0.01), station(10.0, 0.010_009)])
            .expect("stations"),
    );
    assert!(super::is_variable_radius(&def));
}

#[test]
fn rolling_ball_caches_before_general_completion_without_charging() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut ir = CadIr::empty();
    add_sheet(&mut ir, "early-blend", 4.0);
    ir.geometry.surfaces[0].geometry = stated(&mut ir, rolling_ball([quarter; 2]));
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    crate::test_support::with_service_context(|ctx| {
        super::complete_rolling_balls(ctx, &mut ir, &mut annotations)
    })
    .expect("complete rolling balls");
    let early = cache(&ir, 0).clone();
    assert!(complete(&mut ir).is_empty());
    assert_eq!(cache(&ir, 0), &early);
}

#[test]
fn extrusion_over_circle_directrix_is_not_cached_with_reparameterized_nurbs() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};
    let mut ir = CadIr::empty();
    add_sheet(&mut ir, "circle-extrusion", 0.0);
    let directrix = CurveId::mint("catia:test:curve#circle").expect("id");
    let frame = OrthonormalFrame3::completing(
        UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("x"),
        UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("y"),
    )
    .expect("frame");
    let circle = CircleCurve::new(
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("origin"),
        frame,
        PositiveLength::new(5.0).expect("radius"),
    );
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    let direction = FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("direction");
    let definition = ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
        directrix, None, direction, None, None,
    ));
    ir.geometry.surfaces[0].geometry = stated(&mut ir, definition);
    let losses = complete(&mut ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        CatiaLossCode::GeometrySurfaceCacheNotTransferred.kind()
    );
    assert!(matches!(
        &ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Procedural { cache: None, .. }
    ));
    let rational = SolvedCurveGeometry::Circle(circle)
        .to_nurbs([0.0, std::f64::consts::TAU], 4)
        .expect("rational circle");
    let u = 0.127 * std::f64::consts::FRAC_PI_2;
    let exact = cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        u,
    )
    .expect("circle point")
    .get();
    let nurbs = cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(rational)),
        u,
    )
    .expect("nurbs point")
    .get();
    assert!(exact.distance(nurbs) > 1.0e-2);
}
