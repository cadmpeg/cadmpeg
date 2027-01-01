// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::sketches::SketchGeometry;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{
    Angle, DirectedParameterRange, FinitePoint2, Length, PositiveLength, UnitVector2,
};
use std::f64::consts::{PI, TAU};

fn id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("f3d:model:sketch-entity#{name}")).unwrap()
}

fn line(name: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity {
    let geometry =
        SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap();
    SketchEntity::new(id(name), sketch(), geometry)
}

fn sketch() -> SketchId {
    SketchId::mint("f3d:model:sketch#1").unwrap()
}

fn usage(name: &str, range: [f64; 2]) -> SketchProfileBoundaryUse {
    SketchProfileBoundaryUse {
        entity: id(name),
        parameter_range: DirectedParameterRange::new(range).unwrap(),
        reversed: false,
    }
}

const NO_HOLES: &[Vec<SketchProfileBoundaryUse>] = &[];

fn square(gap: f64) -> Vec<SketchEntity> {
    vec![
        line("bottom", (0.0, 0.0), (10.0, 0.0)),
        line("right", (10.0, 0.0), (10.0, 10.0)),
        line("top", (10.0, 10.0), (0.0, 10.0)),
        line("left", (0.0, 10.0), (0.0, 0.0)),
        line("cut", (5.0, 10.0), (5.0, gap)),
    ]
}

fn left_half() -> Vec<SketchProfileBoundaryUse> {
    vec![
        usage("bottom", [0.0, 0.5]),
        SketchProfileBoundaryUse {
            reversed: true,
            ..usage("cut", [0.0, 1.0])
        },
        usage("top", [0.5, 1.0]),
        usage("left", [0.0, 1.0]),
    ]
}

#[test]
fn the_tolerance_of_the_document_cuts_what_the_neutral_one_leaves_whole() {
    let entities = square(6.0e-5);
    let region = |tolerance: f64| {
        TrimmedRegions::within(tolerance).region(&entities, &sketch(), &left_half(), NO_HOLES)
    };
    assert_eq!(region(1.0e-6), None);
    let region = region(1.0e-4).expect("the coarser tolerance closes the ring");
    let cut = region
        .outer
        .iter()
        .filter(|usage| usage.fragment.is_some())
        .map(|usage| usage.entity.clone())
        .collect::<Vec<_>>();
    assert_eq!(cut, vec![id("bottom"), id("top")]);
}

#[test]
fn the_neutral_tolerance_comes_first() {
    let mut entities = square(0.0);
    entities.push(line("short", (7.0, 10.0), (7.0, 6.0e-5)));
    let right_half = [
        usage("bottom", [0.5, 1.0]),
        usage("right", [0.0, 1.0]),
        usage("top", [0.0, 0.5]),
        usage("cut", [0.0, 1.0]),
    ];
    let region = TrimmedRegions::within(1.0e-4)
        .region(&entities, &sketch(), &right_half, NO_HOLES)
        .expect("the right half");
    let bottom = region
        .outer
        .iter()
        .filter(|usage| usage.entity == id("bottom"))
        .map(|usage| usage.fragment.map(|piece| (piece.index, piece.count)))
        .collect::<Vec<_>>();
    assert_eq!(bottom, vec![Some((1, 2))]);
}

#[test]
fn a_clockwise_arc_bounds_the_side_that_it_runs_along() {
    let arc = SketchGeometry::arc(
        Point2::new(0.0, 0.0),
        Length::new(1.0).unwrap(),
        Angle::new(0.0).unwrap(),
        Angle::new(-PI).unwrap(),
    )
    .unwrap();
    let entities = [
        SketchEntity::new(id("arc"), sketch(), arc),
        line("chord", (-1.0, 0.0), (1.0, 0.0)),
    ];
    let ring = [usage("arc", [0.0, -PI]), usage("chord", [0.0, 1.0])];
    let region = TrimmedRegions::within(1.0e-6)
        .region(&entities, &sketch(), &ring, NO_HOLES)
        .expect("the lower half of the disc");
    let uses = region
        .outer
        .iter()
        .map(|usage| (usage.entity.clone(), usage.reversed))
        .collect::<Vec<_>>();
    assert_eq!(uses.len(), 2);
    assert!(uses.contains(&(id("arc"), Some(false))));
    assert!(uses.contains(&(id("chord"), Some(true))));
}

#[test]
fn whole_curves_around_an_ellipse_need_no_arrangement() {
    let ellipse = SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [2.0, 1.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: None,
    });
    let unread = SketchGeometry::Curve(PlanarCurve::InfiniteLine {
        through: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        direction: UnitVector2::new([1.0, 0.0]).unwrap(),
    });
    let entities = [
        SketchEntity::new(id("ellipse"), sketch(), ellipse),
        SketchEntity::new(id("unread"), sketch(), unread),
    ];
    let region = |range| {
        TrimmedRegions::within(1.0e-6).region(
            &entities,
            &sketch(),
            &[usage("ellipse", range)],
            NO_HOLES,
        )
    };
    let whole = region([0.0, TAU]).expect("the ellipse");
    assert_eq!(whole.outer, vec![BoundaryUse::whole(id("ellipse"))]);
    assert_eq!(region([0.0, PI]), None);
}

#[test]
fn a_mirrored_text_leaves_the_regions_of_the_curves_beside_it() {
    for label in ["synthetic-text-4", "synthetic-text-5"] {
        let text = crate::test_support::sketch_text::text_fixture_records()
            .iter()
            .find(|case| case.label == label)
            .unwrap()
            .decode();
        let mut entities = square(0.0);
        entities.push(SketchEntity::new(
            id("text"),
            sketch(),
            SketchGeometry::Text(Box::new(text)),
        ));
        let region = TrimmedRegions::within(1.0e-6)
            .region(&entities, &sketch(), &left_half(), NO_HOLES)
            .expect("the left half");
        assert_eq!(region.outer.len(), 4, "{label}");
    }
}
