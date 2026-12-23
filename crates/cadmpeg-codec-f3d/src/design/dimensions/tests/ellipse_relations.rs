// SPDX-License-Identifier: Apache-2.0
use super::{ellipse, sketch_entity};
use crate::design::dimensions::{
    exact_atomic_constraint, exact_counted_dimension_relation, state_zero_group_relation,
};
use crate::design::sketches::{SketchConstraintDefinition, SketchGeometry};
use crate::records::sketch_relations::SketchConstraintKind;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

#[test]
fn a_concentric_relation_projects_for_an_ellipse_and_a_circle() {
    let ellipse = ellipse("generated:test:ellipse#first", Point2::new(1.0, 2.0));
    let circle = sketch_entity(
        "generated:test:circle#second",
        SketchGeometry::circle(Point2::new(1.0, 2.0), Length::new(3.0).unwrap()).unwrap(),
    );
    assert!(matches!(
        exact_atomic_constraint(SketchConstraintKind::Concentric, &[&ellipse, &circle]),
        Some(SketchConstraintDefinition::Concentric { first, second })
            if first == *ellipse.id() && second == *circle.id()
    ));
}

#[test]
fn a_counted_group_of_two_centered_ellipses_is_concentric() {
    let first = ellipse("generated:test:ellipse#first", Point2::new(1.0, 2.0));
    let second = ellipse("generated:test:ellipse#second", Point2::new(1.0, 2.0));
    assert!(matches!(
        exact_counted_dimension_relation(&[&first, &second]),
        Some(SketchConstraintDefinition::Concentric { .. })
    ));
    let displaced = ellipse("generated:test:ellipse#displaced", Point2::new(1.0, 2.1));
    assert!(exact_counted_dimension_relation(&[&first, &displaced]).is_none());
}

#[test]
fn an_equal_relation_of_two_ellipses_stays_native() {
    let first = ellipse("generated:test:ellipse#first", Point2::new(1.0, 2.0));
    let second = ellipse("generated:test:ellipse#second", Point2::new(5.0, 2.0));
    assert!(exact_atomic_constraint(SketchConstraintKind::Equal, &[&first, &second]).is_none());
}

#[test]
fn an_equal_owner_role_on_elliptical_loci_keeps_the_relation_of_the_loci() {
    let first = ellipse("generated:test:ellipse#first", Point2::new(1.0, 2.0));
    let second = ellipse("generated:test:ellipse#second", Point2::new(1.0, 2.0));
    for role in [0, 0x4, 0x800] {
        assert!(matches!(
            state_zero_group_relation(&[&first, &second], role, 0.0),
            Some(SketchConstraintDefinition::Concentric { .. })
        ));
    }
    let circle = |id, radius| {
        sketch_entity(
            id,
            SketchGeometry::circle(Point2::new(1.0, 2.0), Length::new(radius).unwrap()).unwrap(),
        )
    };
    let (small, large) = (
        circle("generated:test:circle#small", 1.0),
        circle("generated:test:circle#large", 2.0),
    );
    assert!(matches!(
        state_zero_group_relation(&[&small, &large], 0x800, 0.0),
        Some(SketchConstraintDefinition::Concentric { .. })
    ));
    for role in [0x4, 0x800] {
        assert!(matches!(
            state_zero_group_relation(&[&first, &small], role, 0.0),
            Some(SketchConstraintDefinition::Concentric { .. })
        ));
    }
}
