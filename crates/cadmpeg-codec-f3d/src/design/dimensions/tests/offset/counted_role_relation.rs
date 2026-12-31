// SPDX-License-Identifier: Apache-2.0
use crate::design::dimensions::{counted_role_relation, counted_role_relation_at_tolerance};
use crate::design::sketches::{SketchConstraintDefinition, SketchEntity, SketchGeometry};
use cadmpeg_f3d_native::records::sketch_relations::SketchConstraintKind;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::design::stated_relation::{FixedCoordinate, SameCoordinate};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

const TEST_TOL: f64 = 1.0e-6;

fn sketch_id() -> SketchId {
    SketchId::mint("synthetic:test:sketch#counted-role").unwrap()
}

fn entity(name: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:entity#{name}")).unwrap(),
        sketch_id(),
        geometry,
    )
}

#[test]
fn horizontal_and_vertical_owner_roles_match_two_aligned_points() {
    let a = entity("p-a", SketchGeometry::point(Point2::new(1.0, 5.0)).unwrap());
    let b = entity("p-b", SketchGeometry::point(Point2::new(9.0, 5.0)).unwrap());
    let c = entity(
        "p-c",
        SketchGeometry::point(Point2::new(1.0, 12.0)).unwrap(),
    );
    let d = entity(
        "p-d",
        SketchGeometry::point(Point2::new(9.0, 12.0)).unwrap(),
    );
    let line = entity(
        "line",
        SketchGeometry::line(Point2::new(0.0, 5.0), Point2::new(10.0, 5.0)).unwrap(),
    );

    assert_eq!(
        counted_role_relation(&[&a, &b], 0x40),
        Some(SketchConstraintDefinition::SameCoordinate {
            relation: SameCoordinate::try_new(
                SketchLocus::Entity(a.id().clone()),
                SketchLocus::Entity(b.id().clone()),
                FixedCoordinate::V
            )
            .unwrap(),
        })
    );
    assert_eq!(
        counted_role_relation(&[&a, &c], 0x80),
        Some(SketchConstraintDefinition::SameCoordinate {
            relation: SameCoordinate::try_new(
                SketchLocus::Entity(a.id().clone()),
                SketchLocus::Entity(c.id().clone()),
                FixedCoordinate::U
            )
            .unwrap(),
        })
    );

    assert!(counted_role_relation(&[&a, &b], 0x80).is_none());
    assert!(counted_role_relation(&[&a, &c], 0x40).is_none());
    assert!(counted_role_relation(&[&a, &d], 0x40).is_none());
    assert!(counted_role_relation(&[&a, &d], 0x80).is_none());
    assert!(counted_role_relation(&[&a, &a], 0x40).is_none());
    assert!(counted_role_relation(&[&a, &line], 0x40).is_none());
}

#[test]
fn coincident_owner_role_matches_verified_point_carriers_and_rejects_misses() {
    let line = entity(
        "line",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let on_extension = entity(
        "ext",
        SketchGeometry::point(Point2::new(15.0, 0.0)).unwrap(),
    );
    let off_line = entity("off", SketchGeometry::point(Point2::new(5.0, 1.0)).unwrap());
    let circle = entity(
        "circle",
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(5.0).unwrap()).unwrap(),
    );
    let on_circle = entity(
        "on-c",
        SketchGeometry::point(Point2::new(3.0, 4.0)).unwrap(),
    );
    let off_circle = entity(
        "off-c",
        SketchGeometry::point(Point2::new(3.0, 4.5)).unwrap(),
    );
    let arc = entity(
        "arc",
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(5.0).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        )
        .unwrap(),
    );
    let on_arc = entity(
        "on-a",
        SketchGeometry::point(Point2::new(
            5.0 * std::f64::consts::FRAC_PI_4.cos(),
            5.0 * std::f64::consts::FRAC_PI_4.sin(),
        ))
        .unwrap(),
    );
    let off_arc_sweep = entity(
        "off-sweep",
        SketchGeometry::point(Point2::new(-5.0, 0.0)).unwrap(),
    );
    let near_line = entity(
        "near-line",
        SketchGeometry::point(Point2::new(2.0, 5.0e-9)).unwrap(),
    );

    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&on_extension, &line],
            &[SketchConstraintKind::Coincident],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Coincident {
            entities: vec![on_extension.id().clone(), line.id().clone()],
        })
    );
    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&line, &near_line],
            &[SketchConstraintKind::Coincident],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Coincident {
            entities: vec![line.id().clone(), near_line.id().clone()],
        })
    );
    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&on_circle, &circle],
            &[SketchConstraintKind::Coincident],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Coincident {
            entities: vec![on_circle.id().clone(), circle.id().clone()],
        })
    );
    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&on_arc, &arc],
            &[SketchConstraintKind::Coincident],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Coincident {
            entities: vec![on_arc.id().clone(), arc.id().clone()],
        })
    );

    assert!(counted_role_relation_at_tolerance(
        &[&off_line, &line],
        &[SketchConstraintKind::Coincident],
        TEST_TOL,
    )
    .is_none());
    assert!(counted_role_relation_at_tolerance(
        &[&off_circle, &circle],
        &[SketchConstraintKind::Coincident],
        TEST_TOL,
    )
    .is_none());
    assert!(counted_role_relation_at_tolerance(
        &[&off_arc_sweep, &arc],
        &[SketchConstraintKind::Coincident],
        TEST_TOL,
    )
    .is_none());
    assert!(counted_role_relation_at_tolerance(
        &[&on_arc, &on_arc],
        &[SketchConstraintKind::Coincident],
        TEST_TOL,
    )
    .is_none());
}

#[test]
fn tangent_owner_role_matches_line_circle_and_interior_line_arc() {
    let circle = entity(
        "circle",
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(4.0).unwrap()).unwrap(),
    );
    let tangent_line = entity(
        "tan-line",
        SketchGeometry::line(Point2::new(-10.0, 4.0), Point2::new(10.0, 4.0)).unwrap(),
    );
    let secant_line = entity(
        "sec-line",
        SketchGeometry::line(Point2::new(-10.0, 3.0), Point2::new(10.0, 3.0)).unwrap(),
    );
    let upper_arc = entity(
        "upper-arc",
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(4.0).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(std::f64::consts::PI).unwrap(),
        )
        .unwrap(),
    );
    let lower_arc = entity(
        "lower-arc",
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(4.0).unwrap(),
            Angle::new(std::f64::consts::PI).unwrap(),
            Angle::new(std::f64::consts::TAU).unwrap(),
        )
        .unwrap(),
    );

    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&circle, &tangent_line],
            &[SketchConstraintKind::Tangent],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Tangent {
            first: circle.id().clone(),
            second: tangent_line.id().clone(),
        })
    );
    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&tangent_line, &circle],
            &[SketchConstraintKind::Tangent],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Tangent {
            first: tangent_line.id().clone(),
            second: circle.id().clone(),
        })
    );
    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&upper_arc, &tangent_line],
            &[SketchConstraintKind::Tangent],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Tangent {
            first: upper_arc.id().clone(),
            second: tangent_line.id().clone(),
        })
    );

    assert!(counted_role_relation_at_tolerance(
        &[&circle, &secant_line],
        &[SketchConstraintKind::Tangent],
        TEST_TOL,
    )
    .is_none());
    assert!(counted_role_relation_at_tolerance(
        &[&lower_arc, &tangent_line],
        &[SketchConstraintKind::Tangent],
        TEST_TOL,
    )
    .is_none());
}
