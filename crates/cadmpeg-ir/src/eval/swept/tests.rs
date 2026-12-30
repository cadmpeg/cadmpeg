// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::document::CadIr;
use crate::geometry::analytic::{CircleCurve, LineCurve};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use crate::geometry::{Curve, CurveGeometry, SurfaceGeometry};
use crate::ids::ProceduralSurfaceId;
use std::f64::consts::{FRAC_PI_2, TAU};

fn surface_id(name: &str) -> SurfaceId {
    SurfaceId::mint(format!("test:ir:surface#{name}")).unwrap()
}

fn push_surface(ir: &mut CadIr, name: &str, definition: ProceduralSurfaceDefinition) -> SurfaceId {
    let construction = ProceduralSurfaceId::mint(format!("test:ir:proc#{name}")).unwrap();
    ir.geometry.surfaces.push(Surface::new(
        surface_id(name),
        SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    ir.geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(construction, definition, None));
    surface_id(name)
}

fn push_offset(ir: &mut CadIr, name: &str, support: SurfaceId, distance: f64) -> SurfaceId {
    let distance = FiniteReal::new(distance).unwrap();
    let offset = OffsetSurfaceConstruction::neutral(support, distance);
    push_surface(ir, name, ProceduralSurfaceDefinition::Offset(offset))
}

fn push_directrix(ir: &mut CadIr, solved: SolvedCurveGeometry) -> CurveId {
    let id = CurveId::mint("test:ir:curve#directrix").unwrap();
    ir.geometry
        .curves
        .push(Curve::new(id.clone(), CurveGeometry::Solved(solved)));
    id
}

fn line_sweep(ir: &mut CadIr, solved: SolvedCurveGeometry, direction: Vector3) -> SurfaceId {
    let directrix = push_directrix(ir, solved);
    let sweep = LinearSweepSurfaceConstruction::try_new(directrix, direction).unwrap();
    push_surface(ir, "sweep", ProceduralSurfaceDefinition::LinearSweep(sweep))
}

fn line(origin: Point3, direction: Vector3) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Line(LineCurve::try_new(origin, direction).unwrap())
}

#[test]
fn a_line_motion_is_a_multiple_of_its_vector() {
    let motion = SweepMotion::Line(Vector3::new(0.0, 0.0, 4.0));
    let (gap, moved) = motion.reach(Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 3.0, 2.0));
    assert!((gap - 3.0).abs() < 1.0e-12);
    assert!((moved.unwrap() - 0.5).abs() < 1.0e-12);
}

#[test]
fn a_turn_has_no_angle_for_a_point_on_its_axis() {
    let motion = SweepMotion::Turn {
        origin: Point3::new(0.0, 0.0, 1.0),
        axis: Vector3::new(0.0, 0.0, 1.0),
    };
    let from = Point3::new(2.0, 0.0, 0.0);
    let (gap, moved) = motion.reach(from, Point3::new(0.0, 5.0, 4.0));
    assert!((gap - 5.0).abs() < 1.0e-12);
    assert!((moved.unwrap() - FRAC_PI_2).abs() < 1.0e-12);
    let (gap, moved) = motion.reach(from, Point3::new(0.0, 0.0, 0.0));
    assert!((gap - 2.0).abs() < 1.0e-12);
    assert_eq!(moved, None);
}

#[test]
fn an_offset_loses_its_sides_past_a_center_of_curvature() {
    let base = [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 2.0, 0.0)];
    let scaled = |first, second| [base[0].scale(first), base[1].scale(second)];
    for (first, second, keeps) in [
        (0.5, 1.0, true),
        (3.0, 2.0, true),
        (0.0, 1.0, false),
        (-0.5, 1.0, false),
        (-0.5, -0.5, false),
    ] {
        assert_eq!(offset_keeps_sides(base, scaled(first, second)), keeps);
    }
    let pole = [Vector3::new(0.0, 0.0, 0.0), base[1]];
    assert!(offset_keeps_sides(pole, scaled(-1.0, 1.0)));
}

#[test]
fn offset_keeps_sides_scales_near_max_parallel_partials() {
    let u = 0.299_999_999_999_999_66_f64;
    let radius = 5.0e306_f64;
    let base = [
        Vector3::new(-radius * u.sin(), radius * u.cos(), 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let offset = [
        Vector3::new(base[0].x * 2.0, (base[0].y * 2.0).next_down(), 0.0),
        base[1],
    ];
    assert!(!base[0].cross(offset[0]).z.is_finite());
    assert!(offset_keeps_sides(base, offset));
    assert!(!offset_keeps_sides(base, [offset[0].scale(-1.0), base[1]]));
}

#[test]
fn an_offset_chain_adds_its_distances_and_ends_at_a_cycle() {
    let mut ir = CadIr::empty();
    let along = line(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let sweep = line_sweep(&mut ir, along, Vector3::new(0.0, 0.0, 1.0));
    let inner = push_offset(&mut ir, "inner", sweep.clone(), 0.5);
    let outer = push_offset(&mut ir, "outer", inner, -2.0);
    push_offset(&mut ir, "here", surface_id("there"), 1.0);
    let cyclic = push_offset(&mut ir, "there", surface_id("here"), 1.0);

    let index = ModelIndex::new_model_only(&ir);
    let (base, distance) = offset_base(&index, &outer).unwrap();
    assert_eq!((&base.id, distance), (&sweep, -1.5));
    assert!(offset_base(&index, &cyclic).is_none());
}

#[test]
fn a_seed_lies_in_the_narrow_span_of_the_directrix_that_holds_the_foot() {
    let mut ir = CadIr::empty();
    let knots = vec![0.0, 0.0, 0.49, 0.5, 0.51, 1.0, 1.0];
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(10.1, 8.0, 0.0),
        Point3::new(10.2, 0.0, 0.0),
        Point3::new(20.0, 0.0, 0.0),
    ];
    let spike = NurbsCurve::from_lanes(1, knots, points, None, false).unwrap();
    let directrix = SolvedCurveGeometry::Nurbs(spike);
    let sweep = line_sweep(&mut ir, directrix, Vector3::new(0.0, 0.0, 2.0));
    let offset = push_offset(&mut ir, "offset", sweep.clone(), 0.01);

    let index = ModelIndex::new_model_only(&ir);
    for surface in [sweep, offset] {
        let swept = SweptSurface::of(&index, &surface).unwrap();
        let target = Point3::new(10.1, 8.0, 3.0);
        let [u, v] = swept
            .seed(EvaluationAdmission::Standard, &index, &surface, target)
            .unwrap()
            .unwrap();
        assert!((u - 0.5).abs() < 0.01, "{u}");
        assert!((v - 1.5).abs() < 1.0e-9, "{v}");
    }
}

#[test]
fn a_seed_on_a_turned_line_reaches_the_target() {
    let mut ir = CadIr::empty();
    let cone = line(Point3::new(1.0, 0.0, 0.0), Vector3::new(0.6, 0.0, 0.8));
    let directrix = push_directrix(&mut ir, cone);
    let turned = AxisRevolutionSurfaceConstruction::try_new(
        directrix,
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    )
    .unwrap();
    let definition = ProceduralSurfaceDefinition::AxisRevolution(turned);
    let surface = push_surface(&mut ir, "turned", definition);

    let index = ModelIndex::new_model_only(&ir);
    let target = Point3::new(0.0, 301.0, 400.0);
    let [u, v] = SweptSurface::of(&index, &surface)
        .unwrap()
        .seed(EvaluationAdmission::Standard, &index, &surface, target)
        .unwrap()
        .unwrap();
    assert!((u - FRAC_PI_2).abs() < 1.0e-12, "{u}");
    assert!((v - 500.0).abs() < 1.0e-9, "{v}");
}

#[test]
fn a_sweep_and_its_offsets_repeat_with_the_directrix() {
    let circle = |center| {
        let axis = Vector3::new(0.0, 1.0, 0.0);
        let circle = CircleCurve::try_new(center, axis, Vector3::new(1.0, 0.0, 0.0), 2.0);
        SolvedCurveGeometry::Circle(circle.unwrap())
    };
    let origin = Point3::new(0.0, 0.0, 0.0);
    let periods = |ir: &CadIr, surface: &SurfaceId| {
        model_surface_periods(&ModelIndex::new_model_only(ir), surface)
    };

    let mut ir = CadIr::empty();
    let tube = line_sweep(&mut ir, circle(origin), Vector3::new(0.0, 3.0, 0.0));
    let offset = push_offset(&mut ir, "offset", tube.clone(), 0.5);
    assert_eq!(periods(&ir, &tube), [Some(TAU), None]);
    assert_eq!(periods(&ir, &offset), [Some(TAU), None]);

    let mut ir = CadIr::empty();
    let flat = line_sweep(
        &mut ir,
        line(origin, Vector3::new(1.0, 0.0, 0.0)),
        Vector3::new(0.0, 0.0, 1.0),
    );
    assert_eq!(periods(&ir, &flat), [None, None]);

    let mut ir = CadIr::empty();
    let directrix = push_directrix(&mut ir, circle(Point3::new(8.0, 0.0, 0.0)));
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let ring = AxisRevolutionSurfaceConstruction::try_new(directrix, origin, axis).unwrap();
    let ring = push_surface(
        &mut ir,
        "ring",
        ProceduralSurfaceDefinition::AxisRevolution(ring),
    );
    assert_eq!(periods(&ir, &ring), [Some(TAU), Some(TAU)]);
}
