// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

const TOLERANCE: f64 = 1.0e-6;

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
) -> LoopDivision {
    atomic_loop_regions(
        sketch,
        entities,
        regions,
        TOLERANCE,
        &ProfileGeometryWork::new(),
    )
}

#[test]
fn region_whose_hole_skips_a_nested_loop_divides_at_that_loop() {
    let (sketch, entities) = circles(&[(0.0, 9.0), (0.0, 1.0), (0.0, 4.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[1])]),
        LoopDivision::Divided(vec![loops(0, &[2]), loops(2, &[1])])
    );
}

#[test]
fn region_that_lists_no_hole_for_an_inner_loop_covers_that_loop() {
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0), (20.0, 1.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[]), loops(2, &[])]),
        LoopDivision::Divided(vec![loops(0, &[1]), loops(1, &[]), loops(2, &[])])
    );
}

#[test]
fn hole_outside_its_exterior_leaves_the_regions_undivided() {
    let (sketch, entities) = circles(&[(0.0, 4.0), (20.0, 1.0), (0.0, 1.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[1])]),
        LoopDivision::Unchanged
    );
}

#[test]
fn loop_that_crosses_the_exterior_leaves_the_regions_undivided() {
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0), (4.0, 2.0)]);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[])]),
        LoopDivision::Unchanged
    );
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
            loops_lie_apart(vec![slot(), other.clone()], TOLERANCE),
            apart,
            "{name}"
        );
        assert_eq!(
            loops_lie_apart(vec![other, slot()], TOLERANCE),
            apart,
            "{name}"
        );
    }
    let far = || circle((40.0, 0.0), 1.0);
    assert!(loops_lie_apart(
        vec![slot(), far(), circle((50.0, 0.0), 1.0)],
        TOLERANCE
    ));
    assert!(!loops_lie_apart(
        vec![slot(), far(), circle((41.5, 0.0), 1.0)],
        TOLERANCE
    ));
}

#[test]
fn region_with_cylinder_loops_takes_only_direct_children_as_holes() {
    let (sketch, entities) = circles(&[(0.0, 10.0), (0.0, 5.0), (0.0, 2.0)]);
    assert_eq!(
        region_with_cylinder_loops(
            &sketch,
            &entities,
            0,
            &[1, 2],
            TOLERANCE,
            &ProfileGeometryWork::new(),
        ),
        Some(loops(0, &[1]))
    );
}

#[test]
fn self_intersecting_loop_leaves_the_regions_undivided() {
    let sketch_id = SketchId::mint("synthetic:test:id#figure-eight").unwrap();
    // Asymmetric figure-eight: non-adjacent edges cross at (4.5, 3.75), while the
    // net signed area is nonzero (-24.0). The inner circle sits strictly inside the
    // right lobe, so without meets_itself strict_nesting would divide loop 0 around it.
    let corners = [(0.0, 0.0), (12.0, 10.0), (12.0, 0.0), (0.0, 6.0)];
    let mut entities = Vec::new();
    let mut profile = Vec::new();
    for (index, (start, end)) in corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .enumerate()
    {
        let id = SketchEntityId::mint(format!("synthetic:test:id#seg-{index}")).unwrap();
        profile.push(SketchEntityUse {
            entity: id.clone(),
            reversed: false,
        });
        entities.push(SketchEntity::new(
            id,
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
        ));
    }
    let inner_id = SketchEntityId::mint("synthetic:test:id#inner-circle").unwrap();
    entities.push(SketchEntity::new(
        inner_id.clone(),
        sketch_id.clone(),
        SketchGeometry::circle(Point2::new(9.5, 4.5), Length::new(0.5).unwrap()).unwrap(),
    ));
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![
            profile,
            vec![SketchEntityUse {
                entity: inner_id,
                reversed: false,
            }],
        ],
        native_ref: None,
    };
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[])]),
        LoopDivision::Refused
    );
}

#[test]
fn unlooped_curve_crossing_outer_leaves_the_regions_undivided() {
    let (sketch, mut entities) = circles(&[(0.0, 4.0), (0.0, 1.0)]);
    let chord_id = SketchEntityId::mint("synthetic:test:id#chord").unwrap();
    entities.push(SketchEntity::new(
        chord_id,
        sketch.id.clone(),
        SketchGeometry::line(Point2::new(-5.0, 2.0), Point2::new(5.0, 2.0)).unwrap(),
    ));
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[])]),
        LoopDivision::Refused
    );
}

#[test]
fn chord_with_outside_endpoints_and_midpoint_blocks_division() {
    let (sketch, mut entities) = circles(&[(0.0, 4.0), (0.0, 1.0)]);
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#outside-samples-chord").unwrap(),
        sketch.id.clone(),
        SketchGeometry::line(Point2::new(-10.0, 3.5), Point2::new(3.0, 3.5)).unwrap(),
    ));
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[])]),
        LoopDivision::Refused
    );
}

#[test]
fn unrelated_text_and_exterior_touching_curve_do_not_block_division() {
    let (sketch, mut entities) = circles(&[(0.0, 4.0), (0.0, 1.0)]);
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#note").unwrap(),
        sketch.id.clone(),
        SketchGeometry::Text(Box::new(
            cadmpeg_f3d_native::records::sketch_geometry::SketchText {
                text: "label".to_owned(),
                ..crate::test_support::sketch_text::neutral_text_record()
            },
        )),
    ));
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#outside-spur").unwrap(),
        sketch.id.clone(),
        SketchGeometry::line(Point2::new(4.0, 0.0), Point2::new(8.0, 0.0)).unwrap(),
    ));
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[])]),
        LoopDivision::Divided(vec![loops(0, &[1]), loops(1, &[])])
    );
}

/// The ends of a line.
type Ends = ((f64, f64), (f64, f64));

fn with_lines(
    entities: &[SketchEntity],
    sketch: &Sketch,
    lines: &[Ends],
) -> Vec<SketchEntity> {
    let drawn = lines.iter().enumerate().map(|(ordinal, (start, end))| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#free-{ordinal}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
        )
    });
    entities.iter().cloned().chain(drawn).collect()
}

#[test]
fn free_lines_that_meet_no_curve_do_not_block_division() {
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0)]);
    let entities = with_lines(
        &entities,
        &sketch,
        &[((-1.0, 2.0), (1.0, 2.0)), ((-1.0, 3.0), (1.0, 3.0))],
    );
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[])]),
        LoopDivision::Divided(vec![loops(0, &[1]), loops(1, &[])])
    );
}

#[test]
fn free_lines_that_meet_another_curve_block_division() {
    let (sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0)]);
    for lines in [
        vec![((-1.0, 2.0), (1.0, 2.0)), ((0.0, 1.5), (0.0, 3.0))],
        vec![((-1.0, 2.0), (1.0, 2.0)), ((1.0, 2.0), (1.0, 3.0))],
        vec![((0.0, 1.0), (0.0, 3.0))],
        vec![((-2.0, 0.5), (2.0, 0.5))],
    ] {
        let entities = with_lines(&entities, &sketch, &lines);
        assert_eq!(
            divide(&sketch, &entities, &[loops(0, &[])]),
            LoopDivision::Refused,
            "{lines:?}"
        );
    }
}

#[test]
fn an_unlooped_circle_inside_the_outer_loop_blocks_division() {
    let (mut sketch, entities) = circles(&[(0.0, 4.0), (0.0, 1.0), (2.5, 0.5)]);
    sketch.profiles.truncate(2);
    assert_eq!(
        divide(&sketch, &entities, &[loops(0, &[])]),
        LoopDivision::Refused
    );
}
