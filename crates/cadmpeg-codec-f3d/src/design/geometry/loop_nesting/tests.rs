// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

const TOLERANCE: f64 = 1.0e-6;

/// One circle loop per `(centre u, radius)` on the line `v = 0`, in order.
fn circles(loops: &[(f64, f64)]) -> (Sketch, Vec<SketchEntity>) {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut entities = Vec::new();
    let mut profiles = Vec::new();
    for (ordinal, (u, radius)) in loops.iter().enumerate() {
        let id = SketchEntityId::mint(format!("synthetic:test:id#circle-{ordinal}")).unwrap();
        profiles.push(vec![SketchEntityUse {
            entity: id.clone(),
            reversed: false,
        }]);
        entities.push(SketchEntity::new(
            id,
            sketch_id.clone(),
            SketchGeometry::circle(Point2::new(*u, 0.0), Length::new(*radius).unwrap()).unwrap(),
        ));
    }
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles,
        native_ref: None,
    };
    (sketch, entities)
}

fn loops(outer: u32, holes: &[u32]) -> SketchProfileRegion {
    SketchProfileRegion::loops(outer, holes.to_vec()).unwrap()
}

fn divide(
    sketch: &Sketch,
    entities: &[SketchEntity],
    regions: &[SketchProfileRegion],
) -> Option<Vec<SketchProfileRegion>> {
    crate::test_support::with_decode_context(|ctx| {
        atomic_loop_regions(
            sketch,
            entities,
            regions,
            TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
}

#[test]
fn region_whose_hole_skips_a_nested_loop_divides_at_that_loop() {
    // Loop 0 holds loop 2, loop 2 holds loop 1.
    let (sketch, entities) = circles(&[(0.0, 9.0), (0.0, 1.0), (0.0, 4.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[1])]),
        Some(vec![loops(0, &[2]), loops(2, &[1])])
    );
}

#[test]
fn region_that_lists_no_hole_for_an_inner_loop_covers_that_loop() {
    // Loop 0 holds loop 1, and loop 2 lies apart.
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0), (20.0, 1.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[]), loops(2, &[])]),
        Some(vec![loops(0, &[1]), loops(1, &[]), loops(2, &[])])
    );
}

#[test]
fn atomic_regions_stay_as_stored() {
    let (sketch, entities) = circles(&[(0.0, 9.0), (0.0, 1.0), (0.0, 4.0)]);
    assert_eq!(
        divide(
            &sketch,
            &entities,
            &[loops(0, &[2]), loops(2, &[1]), loops(1, &[])]
        ),
        None
    );
}

#[test]
fn hole_outside_its_exterior_leaves_the_regions_undivided() {
    let (sketch, entities) = circles(&[(0.0, 4.0), (20.0, 1.0), (0.0, 1.0)]);
    assert_eq!(divide(&sketch, &entities, &[loops(0, &[1])]), None);
}

#[test]
fn loop_that_crosses_the_exterior_leaves_the_regions_undivided() {
    // Loop 2 crosses loop 0, and loop 0 holds loop 1.
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0), (4.0, 2.0)]);
    assert_eq!(divide(&sketch, &entities, &[loops(0, &[])]), None);
}

#[test]
fn loops_of_lines_and_arcs_lie_apart_when_they_neither_meet_nor_nest() {
    use cadmpeg_ir::scalar::PositiveLength;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let arc = |center: (f64, f64), radius: f64, start: f64, sweep: f64| PlanarSegment::Arc {
        center: Point2::new(center.0, center.1),
        radius: PositiveLength::new(radius).unwrap(),
        start_angle: start,
        end_angle: start + sweep,
    };
    let circle = |center: (f64, f64), radius: f64| vec![arc(center, radius, 0.0, TAU)];
    let line = |start: (f64, f64), end: (f64, f64)| PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    };
    // Two sides of length 6, two half circles of radius 2 about (0, 0) and (6, 0).
    let slot = || {
        vec![
            line((0.0, -2.0), (6.0, -2.0)),
            arc((6.0, 0.0), 2.0, -FRAC_PI_2, PI),
            line((6.0, 2.0), (0.0, 2.0)),
            arc((0.0, 0.0), 2.0, FRAC_PI_2, PI),
        ]
    };
    for (name, other, apart) in [
        ("above", circle((3.0, 5.0), 2.0), true),
        ("in the box of the slot", circle((7.9, 1.9), 0.3), true),
        ("over a side", circle((3.0, 3.0), 2.0), false),
        ("over an end", circle((8.0, 0.0), 1.0), false),
        ("inside", circle((3.0, 0.0), 1.0), false),
        ("around", circle((3.0, 0.0), 20.0), false),
    ] {
        assert_eq!(
            loops_lie_apart(vec![slot(), other.clone()]),
            apart,
            "{name}"
        );
        assert_eq!(loops_lie_apart(vec![other, slot()]), apart, "{name}");
    }
    let far = || circle((40.0, 0.0), 1.0);
    assert!(loops_lie_apart(vec![
        slot(),
        far(),
        circle((50.0, 0.0), 1.0)
    ]));
    assert!(!loops_lie_apart(vec![
        slot(),
        far(),
        circle((41.5, 0.0), 1.0)
    ]));
}
