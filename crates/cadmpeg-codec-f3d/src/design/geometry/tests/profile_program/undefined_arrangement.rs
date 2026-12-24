// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

/// A spline over the 100 mm about `at`, on the curve v = `height` * u * u / 2500
/// from `at`. It is `apart` too low at its start and too high at its end, and by
/// u * u * u between them, so that it runs within the tolerance of the curve
/// near its middle.
fn bend(sketch: &SketchId, name: &str, at: (f64, f64), height: f64, apart: f64) -> SketchEntity {
    let poles = [
        (-50.0, height - apart),
        (-50.0 / 3.0, -height / 3.0 + apart),
        (50.0 / 3.0, -height / 3.0 - apart),
        (50.0, height + apart),
    ];
    let curve = PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        poles.map(|(u, v)| Point2::new(at.0 + u, at.1 + v)).to_vec(),
        None,
        false,
    )
    .unwrap();
    SketchEntity::new(
        entity_id(name),
        sketch.clone(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(curve)),
    )
}

fn entity_id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap()
}

/// The bottom, right, top, and left line of a square of 10 mm. The bottom line
/// runs on to u = 300 mm.
fn square_on_a_long_line() -> (Sketch, Vec<SketchEntity>) {
    let (sketch, _) = divided_circle(false);
    let corner = Point2::new;
    let entities = [
        ("bottom", corner(0.0, 0.0), corner(300.0, 0.0)),
        ("right", corner(10.0, 0.0), corner(10.0, 10.0)),
        ("top", corner(10.0, 10.0), corner(0.0, 10.0)),
        ("left", corner(0.0, 10.0), corner(0.0, 0.0)),
    ]
    .map(|(name, start, end)| {
        SketchEntity::new(
            entity_id(name),
            sketch.id.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
    });
    (sketch, entities.to_vec())
}

fn is_defined(sketch: &Sketch, entities: &[SketchEntity]) -> bool {
    crate::test_support::with_decode_context(|ctx| {
        super::super::super::curve_arrangement_faces(
            sketch,
            entities,
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
            true,
        )
    })
    .unwrap()
    .is_some()
}

/// Whether the curve program and the member ring of the square's four lines
/// each select the region that these lines bound.
fn selects_the_square(sketch: &Sketch, entities: &[SketchEntity]) -> [bool; 2] {
    let bounds_the_square = |region: &SketchProfileRegion| {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("a trimmed region");
        };
        assert!(hole_boundaries.is_empty());
        assert_eq!(outer_boundary.len(), 4);
        assert!(entities[..4]
            .iter()
            .all(|side| outer_boundary.iter().any(|use_| use_.entity == *side.id())));
        true
    };
    let program = entities[..4]
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();
    let selected = crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_region_matching_curve_program(
            sketch,
            entities,
            &program,
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap();
    let ring = entities[..4]
        .iter()
        .map(|entity| (entity, false))
        .collect::<Vec<_>>();
    let ringed = member_selection(sketch, entities, &[ring]);
    [
        selected.is_some_and(|found| bounds_the_square(&found.region)),
        ringed.is_some_and(|found| found.regions.iter().all(bounds_the_square)),
    ]
}

/// The square and two splines with the vertex `at` that run within the
/// tolerance of each other near it.
fn with_splines(at: (f64, f64)) -> (Sketch, Vec<SketchEntity>) {
    let (sketch, mut entities) = square_on_a_long_line();
    entities.extend([
        bend(&sketch.id, "bend", at, 250.0, 0.0),
        bend(&sketch.id, "beside", at, 250.0, 1.0e-5),
    ]);
    assert!(!is_defined(&sketch, &entities));
    (sketch, entities)
}

#[test]
fn an_undefined_arrangement_keeps_the_faces_that_its_unread_part_cannot_reach() {
    let (sketch, square) = square_on_a_long_line();
    assert!(is_defined(&sketch, &square));
    assert_eq!(selects_the_square(&sketch, &square), [true; 2]);
    let (sketch, entities) = with_splines((200.0, -1.0));
    assert_eq!(selects_the_square(&sketch, &entities), [true; 2]);
}

#[test]
fn a_ring_of_an_undefined_arrangement_is_not_settled_by_its_curves() {
    let unique = |sketch: &Sketch, entities: &[SketchEntity]| {
        let ring = entities[..4].iter().map(|side| (side, false)).collect();
        member_selection(sketch, entities, &[ring])
            .expect("the square")
            .identity_unique
    };
    let (sketch, square) = square_on_a_long_line();
    assert!(unique(&sketch, &square));
    let (sketch, entities) = with_splines((200.0, -1.0));
    assert!(!unique(&sketch, &entities));
}

#[test]
fn the_second_search_of_an_undefined_arrangement_has_its_own_budget() {
    let (sketch, entities) = with_splines((200.0, -1.0));
    let program = entities[..4]
        .iter()
        .map(|side| side.id().clone())
        .collect::<std::collections::HashSet<_>>();
    let spent = |search: &dyn Fn(&ProfileGeometryWork) -> bool| {
        let work = ProfileGeometryWork::new();
        let found = search(&work);
        (found, work.arrangement.consumed())
    };
    let first = spent(&|work| {
        crate::test_support::with_decode_context(|ctx| {
            super::super::super::curve_arrangement_faces(
                &sketch,
                &entities,
                PROFILE_PROGRAM_TOLERANCE,
                work,
                ctx,
                true,
            )
        })
        .unwrap()
        .is_some()
    });
    let both = spent(&|work| {
        crate::test_support::with_decode_context(|ctx| {
            super::super::super::focused_arrangement_faces(
                &sketch,
                &entities,
                &program,
                PROFILE_PROGRAM_TOLERANCE,
                work,
                ctx,
                super::super::super::ArrangementMode::CrossingRuns,
            )
        })
        .unwrap()
        .is_some()
    });
    assert!(!first.0 && both.0);
    assert_eq!(first.1, both.1);
}

#[test]
fn an_undefined_arrangement_has_no_face_that_another_curve_bounds() {
    let (sketch, mut entities) = with_splines((200.0, -1.0));
    let corner = Point2::new;
    for (name, start, end) in [
        ("next-top", corner(10.0, 10.0), corner(20.0, 10.0)),
        ("next-right", corner(20.0, 10.0), corner(20.0, 0.0)),
    ] {
        entities.push(SketchEntity::new(
            entity_id(name),
            sketch.id.clone(),
            SketchGeometry::line(start, end).unwrap(),
        ));
    }
    let focus = entities[..4]
        .iter()
        .map(|side| side.id().clone())
        .collect::<std::collections::HashSet<_>>();
    let faces = crate::test_support::with_decode_context(|ctx| {
        super::super::super::local_arrangement_faces(
            &sketch,
            &entities,
            &focus,
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
            super::super::super::ArrangementMode::CrossingRuns,
        )
    })
    .unwrap()
    .expect("the arrangement near the square")
    .faces;
    assert_eq!(faces.len(), 1);
    assert_eq!(selects_the_square(&sketch, &entities), [true; 2]);
}

#[test]
fn an_undefined_arrangement_has_no_face_that_its_that_its_unread_part_can_reach() {
    let (sketch, entities) = with_splines((5.0, 1.0));
    assert_eq!(selects_the_square(&sketch, &entities), [false; 2]);
}

#[test]
fn a_curve_across_a_face_of_an_undefined_arrangement_splits_it() {
    let (sketch, mut entities) = with_splines((200.0, -1.0));
    entities.push(SketchEntity::new(
        entity_id("divider"),
        sketch.id.clone(),
        SketchGeometry::line(Point2::new(5.0, -5.0), Point2::new(5.0, 15.0)).unwrap(),
    ));
    assert_eq!(selects_the_square(&sketch, &entities), [false; 2]);
}

#[test]
fn a_loop_inside_a_face_of_an_undefined_arrangement_is_its_island() {
    let (sketch, mut entities) = with_splines((200.0, -1.0));
    entities.push(SketchEntity::new(
        entity_id("island"),
        sketch.id.clone(),
        SketchGeometry::circle(Point2::new(5.0, 5.0), Length::new(2.0).unwrap()).unwrap(),
    ));
    assert_eq!(selects_the_square(&sketch, &entities), [false; 2]);
}
