// SPDX-License-Identifier: Apache-2.0

use std::borrow::Cow;

use cadmpeg_core::decode::test_support::service_decode_context;

use super::{AmbiguousPoint, CurvePoints};
use crate::design::ids::{SketchEntityId, SketchId};
use crate::design::ops::sketch::{DefiningRole, EntityDefinition, EntityRole, PlanarCurve};
use crate::design::stated_relation::CurvePoint;
use crate::math::Point2;
use crate::scalar::PositiveLength;
use crate::units::FinitePoint2;

fn id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("test:design:entity#{name}")).unwrap()
}

fn at(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).unwrap()
}

/// A line from (0, 0) to (4, 0), a circle about (4, 0), and the points `points`.
fn sketch(points: &[(&str, [f64; 2])]) -> Vec<(SketchEntityId, Option<PlanarCurve>)> {
    let line = PlanarCurve::Line {
        start: at(0.0, 0.0),
        end: at(4.0, 0.0),
    };
    let circle = PlanarCurve::Circle {
        center: at(4.0, 0.0),
        radius: PositiveLength::new(1.0).unwrap(),
    };
    let points = points
        .iter()
        .map(|(name, [u, v])| (id(name), Some(PlanarCurve::Point(at(*u, *v)))));
    [(id("line"), Some(line)), (id("circle"), Some(circle))]
        .into_iter()
        .chain(points)
        .collect()
}

fn points(entities: &[(SketchEntityId, Option<PlanarCurve>)]) -> CurvePoints<'_> {
    CurvePoints::new(
        entities
            .iter()
            .map(|(id, curve)| (id, curve.as_ref().map(Cow::Borrowed))),
    )
}

#[test]
fn the_one_entity_of_the_lowest_rank_stands_at_a_point_of_a_curve() {
    let entities = sketch(&[
        ("far", [4.0, 0.2]),
        ("other", [4.0, 0.0]),
        ("own", [4.0, 0.01]),
        ("refused", [4.0, 0.0]),
    ]);
    let ctx = service_decode_context();
    let mut points = points(&entities);
    let ambiguous = points
        .stand(&ctx, 0.1, |_, _, point| match point {
            3 => Some(1),
            5 => None,
            _ => Some(0),
        })
        .unwrap();
    assert!(ambiguous.is_empty());
    assert_eq!(
        points.standing(&id("line"), CurvePoint::End),
        Some(&id("own"))
    );
    assert_eq!(points.standing(&id("line"), CurvePoint::Start), None);
    assert_eq!(
        points.roles(&id("own")),
        [
            ("circle", DefiningRole::Center),
            ("line", DefiningRole::End)
        ]
        .map(|(of, role)| EntityRole { of: id(of), role })
    );
    assert!(points.roles(&id("other")).is_empty());
}

#[test]
fn two_entities_of_one_rank_leave_the_point_without_an_entity() {
    let entities = sketch(&[("second", [0.0, 0.01]), ("first", [0.0, 0.0])]);
    let ctx = service_decode_context();
    let mut points = points(&entities);
    let ambiguous = points.stand(&ctx, 0.1, |_, _, _| Some(())).unwrap();
    assert_eq!(
        ambiguous,
        [AmbiguousPoint {
            curve: &id("line"),
            point: CurvePoint::Start,
            entities: vec![&id("second"), &id("first")],
        }]
    );
    let line = id("line");
    points
        .locate(&ctx, [(&line, Some(CurvePoint::Start))])
        .unwrap();
    assert_eq!(
        points.at(&line, CurvePoint::Start),
        Some((&id("line:start"), at(0.0, 0.0)))
    );
}

#[test]
fn a_named_point_is_the_standing_entity_the_entity_itself_or_a_minted_one() {
    let entities = sketch(&[("end", [4.0, 0.0])]);
    let ctx = service_decode_context();
    let mut points = points(&entities);
    points.stand(&ctx, 0.1, |_, _, _| Some(())).unwrap();
    let (line, circle, end) = (id("line"), id("circle"), id("end"));
    let places = [
        (&line, None),
        (&line, Some(CurvePoint::End)),
        (&end, Some(CurvePoint::Start)),
        (&line, Some(CurvePoint::Start)),
        (&circle, Some(CurvePoint::Start)),
        (&line, Some(CurvePoint::Start)),
    ];
    points.locate(&ctx, places).unwrap();
    assert_eq!(
        points.at(&line, CurvePoint::End),
        Some((&end, at(4.0, 0.0)))
    );
    assert_eq!(
        points.at(&end, CurvePoint::Start),
        Some((&end, at(4.0, 0.0)))
    );
    assert_eq!(points.at(&circle, CurvePoint::Start), None);
    assert!(points.unplaced(&places));
    assert!(!points.unplaced(&places[..4]));

    let sketch = SketchId::mint("test:design:sketch#1").unwrap();
    let minted = points.minted(&sketch).collect::<Vec<_>>();
    let [start] = minted.as_slice() else {
        panic!("one minted point: {minted:?}");
    };
    assert_eq!(start.id, id("line:start"));
    assert_eq!(
        start.definition,
        EntityDefinition::Free(PlanarCurve::Point(at(0.0, 0.0)))
    );
    assert_eq!(
        start.roles,
        [EntityRole {
            of: line.clone(),
            role: DefiningRole::Start
        }]
    );
}

#[test]
fn a_point_whose_minted_id_is_taken_is_not_placed() {
    let mut entities = sketch(&[]);
    entities.push((id("line:start"), None));
    let ctx = service_decode_context();
    let mut points = points(&entities);
    let line = id("line");
    let places = [(&line, Some(CurvePoint::Start))];
    points.locate(&ctx, places).unwrap();
    assert!(points.unplaced(&places));
    assert_eq!(
        points
            .minted(&SketchId::mint("test:design:sketch#1").unwrap())
            .count(),
        0
    );
}

#[test]
fn a_minted_id_has_the_separator_of_the_caller() {
    let entities = sketch(&[]);
    let ctx = service_decode_context();
    for (mut points, minted) in [
        (points(&entities), "line:end"),
        (points(&entities).separated_by('.'), "line.end"),
    ] {
        points
            .locate(&ctx, [(&entities[0].0, Some(CurvePoint::End))])
            .unwrap();
        let (entity, position) = points.at(&entities[0].0, CurvePoint::End).unwrap();
        assert_eq!((entity, position), (&id(minted), at(4.0, 0.0)));
    }
}
