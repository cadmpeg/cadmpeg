// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::ids::mint;
use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::RadialMeasure;
use cadmpeg_ir::design::sketch_measure::{Straight, Tolerance};
use cadmpeg_ir::design::stated_relation::StatedRelation;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

use super::{carrier, contradicts, line_distance};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};

struct Exact;

impl Tolerance for Exact {
    fn length(&self, _: f64) -> f64 {
        1e-9
    }

    fn angle(&self, _: f64) -> f64 {
        1e-9
    }
}

fn line(start: [f64; 2], end: [f64; 2]) -> Straight {
    let [start, end] = [start, end].map(|[u, v]| Point2::new(u, v));
    carrier(start, end).unwrap()
}

fn entity(name: &str, definition: SketchGeometryDefinition) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        mint::<SketchId>("synthetic:test:id#sketch"),
        SketchGeometry::try_from(definition).unwrap(),
    )
}

#[test]
fn only_parallel_lines_have_a_distance() {
    let first = line([0.0, 0.0], [1e200, 0.0]);
    assert_eq!(line_distance(first, line([0.0, 1.0], [0.0, 1e200])), None);
    assert_eq!(
        line_distance(first, line([0.0, 1.0], [1e200, 1.0])),
        Some(1.0)
    );
}

#[test]
fn parallel_lines_have_one_distance_at_both_ends() {
    let first = line([0.0, 0.0], [1.0e6, 0.0]);
    // The sine is 5e-10: parallel, but 0.5 µm farther at the far end.
    let second = line([0.0, 1.0], [1.0e6, 1.0005]);
    assert_eq!(line_distance(first, second), None);
}

#[test]
fn the_angle_of_two_lines_keeps_small_and_large_values() {
    const ANGLE: f64 = 1e-8;
    let first = line([0.0, 0.0], [1.0, 0.0]);
    let second = line([0.0, 0.0], [ANGLE.cos(), ANGLE.sin()]);
    assert!((first.angle(second) - ANGLE).abs() <= 4.0 * f64::EPSILON * ANGLE);
    let opposite = line([0.0, 0.0], [-ANGLE.cos(), ANGLE.sin()]);
    assert!((first.angle(opposite) - (PI - ANGLE)).abs() <= f64::EPSILON * PI);
    let large = line([0.0, 0.0], [1e200, 0.0]);
    assert_eq!(large.angle(large), 0.0);
    assert_eq!(large.angle(line([0.0, 0.0], [0.0, 1e200])), FRAC_PI_2);
}

#[test]
fn a_relation_that_does_not_take_its_operand_is_contradicted() {
    let circle = entity(
        "circle",
        SketchGeometryDefinition::Circle {
            center: Point2::new(0.0, 0.0),
            radius: Length::new(2.0).unwrap(),
        },
    );
    let entities = [&circle];
    let find = |id: &SketchEntityId| entities.into_iter().find(|entity| entity.id() == id);
    let missing = mint::<SketchEntityId>("synthetic:test:id#missing");
    let contradicted =
        |relation: StatedRelation<'_, _>, value| contradicts(&relation, value, find, &Exact);
    let radius = |of| StatedRelation::Radial {
        of: vec![of],
        measure: RadialMeasure::Radius,
    };
    assert!(contradicted(
        StatedRelation::Horizontal((circle.id(), None), None),
        None
    ));
    assert!(!contradicted(
        StatedRelation::Horizontal((&missing, None), None),
        None
    ));
    assert!(!contradicted(
        StatedRelation::Fixed((circle.id(), None)),
        None
    ));
    assert!(!contradicted(radius(circle.id()), Some(2.0)));
    assert!(contradicted(radius(circle.id()), Some(2.5)));
}
