// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::scalar::{Angle, Length};

fn entity(id: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        SketchId::mint("generated:test:sketch#0").unwrap(),
        geometry,
    )
}

#[test]
fn midpoint_relation_resolves_a_point_at_the_middle_angle_of_an_arc() {
    let arc = entity(
        "generated:test:arc#carrier",
        SketchGeometry::arc(
            Point2::new(61.0, -15.0),
            Length::new(5.0).unwrap(),
            Angle::new(std::f64::consts::PI).unwrap(),
            Angle::new(2.0 * std::f64::consts::PI).unwrap(),
        )
        .unwrap(),
    );
    let point =
        |id: &str, u: f64, v: f64| entity(id, SketchGeometry::point(Point2::new(u, v)).unwrap());
    let middle = point("generated:test:point#middle", 61.0, -20.0);
    let Some(SketchConstraintDefinition::Midpoint {
        point: locus,
        entity,
    }) = midpoint_relation(&[&middle, &arc], MidpointCarrier::LineOrArc, 0.0)
    else {
        panic!("expected an arc midpoint constraint")
    };
    assert_eq!(locus, SketchLocus::Entity(middle.id().clone()));
    assert_eq!(entity, arc.id().clone());

    let end = point("generated:test:point#end", 66.0, -15.0);
    assert!(midpoint_relation(&[&arc, &end], MidpointCarrier::LineOrArc, 0.0).is_none());
    assert!(midpoint_relation(&[&arc, &middle], MidpointCarrier::Line, 0.0).is_none());
}

#[test]
fn numerical_audit_midpoint_preserves_finite_large_origin() {
    {
        for x in [0., 1e308] {
            let id = SketchId::mint("test:audit:sketch#1").unwrap();
            let line = SketchEntity::new(
                SketchEntityId::mint("test:audit:sketch-entity#1").unwrap(),
                id.clone(),
                SketchGeometry::line(Point2::new(x, 0.), Point2::new(x, 1.)).unwrap(),
            );
            let point = SketchEntity::new(
                SketchEntityId::mint("test:audit:sketch-entity#2").unwrap(),
                id,
                SketchGeometry::point(Point2::new(x, 0.5)).unwrap(),
            );
            assert!(midpoint_relation(&[&line, &point], MidpointCarrier::Line, 0.0).is_some());
        }
    };
}

#[test]
fn a_midpoint_is_read_within_the_resolution_of_its_coordinates() {
    let line = entity(
        "generated:test:line#far",
        SketchGeometry::line(Point2::new(1.0e4, 0.0), Point2::new(1.0e4, 10.0)).unwrap(),
    );
    let point = |offset: f64| {
        entity(
            "generated:test:point#far",
            SketchGeometry::point(Point2::new(1.0e4 + offset, 5.0)).unwrap(),
        )
    };
    let relation = |offset: f64, linear_tolerance: f64| {
        midpoint_relation(
            &[&line, &point(offset)],
            MidpointCarrier::Line,
            linear_tolerance,
        )
    };
    assert!(relation(5.0e-6, 0.0).is_some());
    assert!(relation(5.0e-5, 0.0).is_none());
    assert!(relation(5.0e-5, 1.0e-4).is_some());
}

#[test]
fn curves_that_touch_off_the_sweep_of_an_arc_are_not_tangent() {
    use std::f64::consts::PI;
    let line = entity(
        "generated:test:line#0",
        SketchGeometry::line(Point2::new(3.0, 2.0), Point2::new(9.0, 2.0)).unwrap(),
    );
    let arc = |id: &str, center: Point2, start: f64, end: f64| {
        entity(
            id,
            SketchGeometry::arc(
                center,
                Length::new(2.0).unwrap(),
                Angle::new(start).unwrap(),
                Angle::new(end).unwrap(),
            )
            .unwrap(),
        )
    };
    let origin = Point2::new(0.0, 0.0);
    let upper = arc("generated:test:arc#upper", origin, 0.0, PI);
    let lower = arc("generated:test:arc#lower", origin, PI, 2.0 * PI);
    assert!(tangent(&line, &upper, 0.0));
    assert!(tangent(&upper, &line, 0.0));
    assert!(!tangent(&line, &lower, 0.0));
    let above = arc(
        "generated:test:arc#above",
        Point2::new(0.0, 4.0),
        PI,
        2.0 * PI,
    );
    assert!(tangent(&upper, &above, 0.0));
    assert!(!tangent(&lower, &above, 0.0));
    assert!(!tangent(&upper, &upper, 0.0));
}

#[test]
fn arcs_of_one_circle_are_tangent_where_they_meet() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let arc = |id: &str, u: f64, radius: f64, start: f64, end: f64| {
        entity(
            id,
            SketchGeometry::arc(
                Point2::new(u, 0.0),
                Length::new(radius).unwrap(),
                Angle::new(start).unwrap(),
                Angle::new(end).unwrap(),
            )
            .unwrap(),
        )
    };
    let first = arc("generated:test:arc#first", 0.0, 2.0, 0.0, FRAC_PI_2);
    let next = arc("generated:test:arc#next", 1.0e-10, 2.0, FRAC_PI_2, PI);
    let apart = arc("generated:test:arc#apart", 0.0, 2.0, 3.5, 4.5);
    let inner = arc("generated:test:arc#inner", 0.0, 1.0, 0.0, FRAC_PI_2);
    assert!(tangent(&first, &next, 0.0));
    assert!(!tangent(&first, &apart, 0.0));
    assert!(!tangent(&first, &inner, 0.0));
    let circle = entity(
        "generated:test:circle#0",
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(2.0).unwrap()).unwrap(),
    );
    assert!(tangent(&circle, &apart, 0.0));
}
