// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::super::tests::{cut_history, plane_faces};
use super::*;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{Sketch, SketchEntity, SketchFrame, SketchGeometry};
use crate::history_records::AsmHistoricalFaceSense;
use crate::test_support::extrusion::{distance, travel};

const TOLERANCE: f64 = 1e-6;

type Ring = Vec<(f64, f64)>;
type Line = (SketchEntityId, (f64, f64), (f64, f64));

/// A planar face: its slot, its height, whether its outward normal runs along
/// the sketch normal, and its loops.
type Face = (i64, f64, bool, Vec<Ring>);

fn rectangle(low: (f64, f64), high: (f64, f64)) -> Ring {
    vec![low, (high.0, low.1), high, (low.0, high.1)]
}

fn square(low: f64, high: f64) -> Ring {
    rectangle((low, low), (high, high))
}

fn curve(name: &str, index: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:curve#{name}-{index}")).unwrap()
}

fn ring_curves(name: &str) -> HashSet<SketchEntityId> {
    (0..4).map(|index| curve(name, index)).collect()
}

fn ring_lines(name: &str, ring: &Ring) -> Vec<Line> {
    (0..ring.len())
        .map(|index| {
            (
                curve(name, index),
                ring[index],
                ring[(index + 1) % ring.len()],
            )
        })
        .collect()
}

fn topology(faces: &[Face]) -> AsmHistoricalTopology {
    let planes = faces
        .iter()
        .map(|(face, height, _, loops)| (*face, *height, loops.clone()))
        .collect::<Vec<_>>();
    let mut topology = plane_faces(&planes);
    topology.face_senses = faces
        .iter()
        .map(|(face, _, upward, _)| AsmHistoricalFaceSense {
            face: *face,
            forward: *upward,
        })
        .collect();
    topology
}

/// A travel through all material, against the sketch normal for a Cut and
/// along it for any other operation.
fn through(operation: DesignExtrudeOperation) -> ExtrudeTravel {
    let mut travel = travel(operation, TravelSides::One(TravelEnd::ThroughAll));
    travel.reversed = Some(operation == DesignExtrudeOperation::Cut);
    travel
}

/// The regions that `changed_selection` takes on a sketch of `lines` for the
/// transition from the body faces `before` to the body faces `after`.
fn run(
    lines: &[Line],
    before: &[Face],
    after: &[Face],
    travel: &ExtrudeTravel,
    named: &HashSet<SketchEntityId>,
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
    let entities = lines
        .iter()
        .map(|(entity, start, end)| {
            SketchEntity::new(
                entity.clone(),
                id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let history = cut_history(topology(before), topology(after));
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
        let selected = changed_selection(&sketch, resolution, (2, 1), travel, named).unwrap();
        assert!(work.assumed_flags().into_iter().all(|assumed| !assumed));
        selected.map(|selected| match selected {
            ResolvedProfileSelection::Regions(regions) => regions,
            ResolvedProfileSelection::Loops(loops) => panic!("loops {loops:?}"),
        })
    })
}

/// The curves of the outer boundary and of each hole of the only region.
fn sole_curves(
    selected: Option<Vec<SketchProfileRegion>>,
) -> (HashSet<SketchEntityId>, Vec<HashSet<SketchEntityId>>) {
    let selected = selected.expect("a selection");
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = selected.as_slice()
    else {
        panic!("one trimmed region: {selected:?}");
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

/// A plate whose outline the sketch holds, with the square `pocket` in it and
/// the square `boss` that an earlier feature used.
fn plate_sketch() -> Vec<Line> {
    [
        ring_lines("plate", &square(0.0, 10.0)),
        ring_lines("pocket", &square(2.0, 4.0)),
        ring_lines("boss", &square(6.0, 8.0)),
    ]
    .concat()
}

fn plate(slots: [i64; 2], openings: &[Ring]) -> Vec<Face> {
    let rings = std::iter::once(square(0.0, 10.0))
        .chain(openings.iter().cloned())
        .collect::<Vec<_>>();
    vec![
        (slots[0], 0.0, true, rings.clone()),
        (slots[1], -5.0, false, rings),
        (90, 3.0, true, vec![square(6.0, 8.0)]),
    ]
}

#[test]
fn a_through_cut_selects_the_removed_region_and_not_the_plate_around_it() {
    let selected = run(
        &plate_sketch(),
        &plate([1, 2], &[]),
        &plate([11, 12], &[square(2.0, 4.0)]),
        &through(DesignExtrudeOperation::Cut),
        &HashSet::from([curve("pocket", 0)]),
    );
    assert_eq!(sole_curves(selected), (ring_curves("pocket"), Vec::new()));
}

#[test]
fn a_named_curve_off_the_changed_outline_keeps_the_selection_native() {
    assert!(run(
        &plate_sketch(),
        &plate([1, 2], &[]),
        &plate([11, 12], &[square(2.0, 4.0)]),
        &through(DesignExtrudeOperation::Cut),
        &HashSet::from([curve("pocket", 0), curve("boss", 0)]),
    )
    .is_none());
}

#[test]
fn an_added_ring_keeps_its_hole() {
    let lines = [
        ring_lines("outer", &square(0.0, 10.0)),
        ring_lines("inner", &square(3.0, 7.0)),
    ]
    .concat();
    let ring = vec![square(0.0, 10.0), square(3.0, 7.0)];
    let after = [(11, 0.0, false, ring.clone()), (12, 5.0, true, ring)];
    let expected = (ring_curves("outer"), vec![ring_curves("inner")]);
    let named = ring_curves("outer")
        .union(&ring_curves("inner"))
        .cloned()
        .collect();
    let join = through(DesignExtrudeOperation::Join);
    assert_eq!(
        sole_curves(run(&lines, &[], &after, &join, &named)),
        expected
    );
    // Without the names, a Join could have found the inner square solid.
    assert!(run(&lines, &[], &after, &join, &HashSet::new()).is_none());
    // A new body has an end face over each of its regions.
    let new_body = through(DesignExtrudeOperation::NewBody);
    assert_eq!(
        sole_curves(run(&lines, &[], &after, &new_body, &HashSet::new())),
        expected
    );
}

/// Two regions side by side, `left` of the line `shared` and right of it.
/// The outline curves are bottom, right, top and left, in that order.
fn halves() -> Vec<Line> {
    let mut lines = ring_lines("outline", &rectangle((0.0, 0.0), (4.0, 2.0)));
    lines.push((curve("shared", 0), (2.0, 0.0), (2.0, 2.0)));
    lines
}

/// The curves of the right half, with or without the line that it shares with
/// the left half.
fn right_half(shared: bool) -> HashSet<SketchEntityId> {
    let mut curves = HashSet::from([
        curve("outline", 0),
        curve("outline", 1),
        curve("outline", 2),
    ]);
    if shared {
        curves.insert(curve("shared", 0));
    }
    curves
}

fn strip(from: f64, to: f64) -> Vec<Ring> {
    vec![rectangle((from, 0.0), (to, 2.0))]
}

#[test]
fn a_join_over_a_region_that_is_already_solid_needs_the_names_to_exclude_it() {
    let before = [
        (1, 5.0, true, strip(0.0, 2.0)),
        (2, -5.0, false, strip(0.0, 2.0)),
    ];
    let after = [
        (11, 5.0, true, strip(0.0, 4.0)),
        (2, -5.0, false, strip(0.0, 2.0)),
        (12, 0.0, false, strip(2.0, 4.0)),
    ];
    let mut travel = travel(
        DesignExtrudeOperation::Join,
        TravelSides::One(distance(5.0)),
    );
    let run = |travel: &ExtrudeTravel, named| run(&halves(), &before, &after, travel, &named);
    assert!(run(&travel, right_half(false)).is_none());
    assert_eq!(
        sole_curves(run(&travel, right_half(true))),
        (right_half(true), Vec::new())
    );
    travel.sides = TravelSides::One(TravelEnd::ThroughAll);
    assert!(run(&travel, right_half(false)).is_none());
}

#[test]
fn a_cut_over_a_region_that_is_already_empty_needs_the_names_to_exclude_it() {
    let before = [
        (1, 0.0, true, strip(2.0, 6.0)),
        (2, -5.0, false, strip(2.0, 6.0)),
    ];
    let after = [
        (11, 0.0, true, strip(4.0, 6.0)),
        (12, -5.0, false, strip(4.0, 6.0)),
    ];
    let cut = through(DesignExtrudeOperation::Cut);
    let run = |named| run(&halves(), &before, &after, &cut, &named);
    assert!(run(right_half(false)).is_none());
    assert_eq!(
        sole_curves(run(right_half(true))),
        (right_half(true), Vec::new())
    );
}

/// A plate below the sketch covers both halves, and the Extrude adds material
/// over the right half from height 3 to height 8.
#[test]
fn an_offset_start_reads_only_the_faces_within_its_extent() {
    let base = (1, 0.0, true, strip(0.0, 4.0));
    let after = [
        base.clone(),
        (11, 3.0, false, strip(2.0, 4.0)),
        (12, 8.0, true, strip(2.0, 4.0)),
    ];
    let mut travel = travel(
        DesignExtrudeOperation::Join,
        TravelSides::One(distance(5.0)),
    );
    travel.start = TravelStart::Offset(3.0);
    let run = |after: &[Face], travel: &ExtrudeTravel, named| {
        run(
            &halves(),
            std::slice::from_ref(&base),
            after,
            travel,
            &named,
        )
    };
    // The plate is outside the extent, so it does not exclude the left half.
    assert!(run(&after, &travel, right_half(false)).is_none());
    assert_eq!(
        sole_curves(run(&after, &travel, right_half(true))),
        (right_half(true), Vec::new())
    );
    // An Extrude that starts on the plate would have covered its left half.
    travel.start = TravelStart::ProfilePlane;
    assert_eq!(
        sole_curves(run(&after, &travel, right_half(false))),
        (right_half(true), Vec::new())
    );
}

/// The body lies under half of the pocket, so the removed part of its faces
/// is no region of the sketch.
#[test]
fn a_partly_removed_region_keeps_the_selection_native() {
    let half = vec![rectangle((0.0, 0.0), (3.0, 10.0))];
    let notched = vec![vec![
        (0.0, 0.0),
        (3.0, 0.0),
        (3.0, 2.0),
        (2.0, 2.0),
        (2.0, 4.0),
        (3.0, 4.0),
        (3.0, 10.0),
        (0.0, 10.0),
    ]];
    assert!(run(
        &ring_lines("pocket", &square(2.0, 4.0)),
        &[(1, 0.0, true, half.clone()), (2, -5.0, false, half)],
        &[(11, 0.0, true, notched.clone()), (12, -5.0, false, notched)],
        &through(DesignExtrudeOperation::Cut),
        &ring_curves("pocket"),
    )
    .is_none());
}

#[test]
fn an_intersect_and_an_unchanged_body_prove_no_region() {
    let cut = plate([11, 12], &[square(2.0, 4.0)]);
    let named = ring_curves("pocket");
    assert!(run(
        &plate_sketch(),
        &plate([1, 2], &[]),
        &cut,
        &through(DesignExtrudeOperation::Intersect),
        &named,
    )
    .is_none());
    assert!(run(
        &plate_sketch(),
        &cut,
        &cut,
        &through(DesignExtrudeOperation::Cut),
        &named,
    )
    .is_none());
}
