// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::super::tests::{cut_history, plane_faces, PlaneFace};
use super::*;
use crate::design::extrude_travel::TravelSides;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{Sketch, SketchEntity, SketchFrame, SketchGeometry};
use crate::test_support::extrusion::travel;

const TOLERANCE: f64 = 1e-6;

type Ring = Vec<(f64, f64)>;

fn square(low: f64, high: f64) -> Ring {
    vec![(low, low), (high, low), (high, high), (low, high)]
}

fn curve(name: &str, index: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:curve#{name}-{index}")).unwrap()
}

/// Run `changed_selection` on a sketch of closed `rings` and the transition
/// from the body faces `before` to the body faces `after`.
fn run(
    rings: &[(&str, Ring)],
    before: &[PlaneFace],
    after: &[PlaneFace],
    operation: DesignExtrudeOperation,
    named: &[SketchEntityId],
) -> Option<Vec<SketchProfileRegion>> {
    let id = SketchId::mint("synthetic:test:sketch#changed").unwrap();
    let sketch = Sketch {
        id: id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
    };
    let entities = rings
        .iter()
        .flat_map(|(name, ring)| {
            let id = &id;
            (0..ring.len()).map(move |index| {
                let (start, end) = (ring[index], ring[(index + 1) % ring.len()]);
                SketchEntity::new(
                    curve(name, index),
                    id.clone(),
                    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                        .unwrap(),
                )
            })
        })
        .collect::<Vec<_>>();
    let history = cut_history(plane_faces(before), plane_faces(after));
    let named = named.iter().cloned().collect::<HashSet<_>>();
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            linear_tolerance: TOLERANCE,
            angular_tolerance: TOLERANCE,
            profile_work: &work,
            ctx,
        };
        let travel = travel(
            operation,
            TravelSides::One(crate::design::extrude_travel::TravelEnd::ThroughAll),
        );
        let selected = changed_selection(&sketch, resolution, (2, 1), &travel, &named).unwrap();
        assert!(work.assumed_flags().into_iter().all(|assumed| !assumed));
        selected.map(|selected| match selected {
            ResolvedProfileSelection::Regions(regions) => regions,
            ResolvedProfileSelection::Loops(loops) => panic!("loops {loops:?}"),
        })
    })
}

/// The curves of the outer boundary and of each hole of `region`.
fn curves(region: &SketchProfileRegion) -> (HashSet<SketchEntityId>, Vec<HashSet<SketchEntityId>>) {
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = region
    else {
        panic!("trimmed region");
    };
    (
        outer_boundary
            .iter()
            .map(|use_| use_.entity.clone())
            .collect(),
        hole_boundaries
            .iter()
            .map(|hole| hole.iter().map(|use_| use_.entity.clone()).collect())
            .collect(),
    )
}

fn ring_curves(name: &str) -> HashSet<SketchEntityId> {
    (0..4).map(|index| curve(name, index)).collect()
}

/// A plate whose outline the sketch holds, with the square `pocket` in it and
/// the square `boss` that an earlier feature used.
fn plate_sketch() -> Vec<(&'static str, Ring)> {
    vec![
        ("plate", square(0.0, 10.0)),
        ("pocket", square(2.0, 4.0)),
        ("boss", square(6.0, 8.0)),
    ]
}

fn plate(slots: [i64; 2], openings: &[Ring]) -> Vec<PlaneFace> {
    let rings = std::iter::once(square(0.0, 10.0))
        .chain(openings.iter().cloned())
        .collect::<Vec<_>>();
    vec![
        (slots[0], 0.0, rings.clone()),
        (slots[1], -5.0, rings),
        (90, 3.0, vec![square(6.0, 8.0)]),
    ]
}

#[test]
fn a_through_cut_selects_the_removed_region_and_not_the_plate_around_it() {
    let selected = run(
        &plate_sketch(),
        &plate([1, 2], &[]),
        &plate([11, 12], &[square(2.0, 4.0)]),
        DesignExtrudeOperation::Cut,
        &[curve("pocket", 0)],
    )
    .expect("changed region");
    let [region] = selected.as_slice() else {
        panic!("one region: {selected:?}");
    };
    assert_eq!(curves(region), (ring_curves("pocket"), Vec::new()));
}

#[test]
fn a_named_curve_off_the_changed_outline_keeps_the_selection_native() {
    assert!(run(
        &plate_sketch(),
        &plate([1, 2], &[]),
        &plate([11, 12], &[square(2.0, 4.0)]),
        DesignExtrudeOperation::Cut,
        &[curve("pocket", 0), curve("boss", 0)],
    )
    .is_none());
}

#[test]
fn an_added_ring_keeps_its_hole() {
    let rings = [("outer", square(0.0, 10.0)), ("inner", square(3.0, 7.0))];
    let ring = vec![square(0.0, 10.0), square(3.0, 7.0)];
    let selected = run(
        &rings,
        &[],
        &[(11, 0.0, ring.clone()), (12, 5.0, ring)],
        DesignExtrudeOperation::Join,
        &[],
    )
    .expect("changed region");
    let [region] = selected.as_slice() else {
        panic!("one region: {selected:?}");
    };
    assert_eq!(
        curves(region),
        (ring_curves("outer"), vec![ring_curves("inner")])
    );
}

/// The body lies under half of the pocket, so the removed part of its faces
/// is no region of the sketch.
#[test]
fn a_partly_removed_region_keeps_the_selection_native() {
    let half = vec![(0.0, 0.0), (3.0, 0.0), (3.0, 10.0), (0.0, 10.0)];
    let notched = vec![
        (0.0, 0.0),
        (3.0, 0.0),
        (3.0, 2.0),
        (2.0, 2.0),
        (2.0, 4.0),
        (3.0, 4.0),
        (3.0, 10.0),
        (0.0, 10.0),
    ];
    assert!(run(
        &[("pocket", square(2.0, 4.0))],
        &[(1, 0.0, vec![half.clone()]), (2, -5.0, vec![half])],
        &[(11, 0.0, vec![notched.clone()]), (12, -5.0, vec![notched])],
        DesignExtrudeOperation::Cut,
        &[],
    )
    .is_none());
}

#[test]
fn an_intersect_and_an_unchanged_body_prove_no_region() {
    let cut = plate([11, 12], &[square(2.0, 4.0)]);
    assert!(run(
        &plate_sketch(),
        &plate([1, 2], &[]),
        &cut,
        DesignExtrudeOperation::Intersect,
        &[],
    )
    .is_none());
    assert!(run(
        &plate_sketch(),
        &cut,
        &cut,
        DesignExtrudeOperation::Cut,
        &[],
    )
    .is_none());
}
