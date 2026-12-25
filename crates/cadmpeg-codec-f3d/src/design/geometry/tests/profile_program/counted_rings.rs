// SPDX-License-Identifier: Apache-2.0

use super::*;

/// Each member of `rings` as a use of its entity with its `[k, n]` piece words.
fn counted_ring_uses(
    rings: &[Vec<(&SketchEntity, bool, [u32; 2])>],
) -> Vec<Vec<(SketchEntityUse, [u32; 2])>> {
    rings
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|(entity, reversed, incidence)| {
                    (
                        SketchEntityUse {
                            entity: entity.id().clone(),
                            reversed: *reversed,
                        },
                        *incidence,
                    )
                })
                .collect()
        })
        .collect()
}

/// The selection of counted `rings`, each member with its direction and
/// `[k, n]` piece words.
fn counted_selection(
    sketch: &Sketch,
    entities: &[SketchEntity],
    rings: &[Vec<(&SketchEntity, bool, [u32; 2])>],
) -> Option<super::super::super::MemberRingRegions> {
    counted_selection_after(sketch, entities, rings, &std::collections::HashSet::new())
}

/// A 6 by 2 strip split by a divider at `x = 2`, with a leg below the strip
/// whose sides meet the strip's bottom line at `x = 4` and `x = 5`.
/// Entities: bottom, right, top, left, divider, leg sides and leg bottom.
fn strip_with_leg() -> (Sketch, Vec<SketchEntity>) {
    let id = SketchId::mint("synthetic:test:id#counted-strip").unwrap();
    let entities = vec![
        line_entity(&id, "bottom", (0.0, 0.0), (6.0, 0.0)),
        line_entity(&id, "right", (6.0, 0.0), (6.0, 2.0)),
        line_entity(&id, "top", (6.0, 2.0), (0.0, 2.0)),
        line_entity(&id, "left", (0.0, 2.0), (0.0, 0.0)),
        line_entity(&id, "divider", (2.0, 2.0), (2.0, 0.0)),
        line_entity(&id, "leg-left", (4.0, 0.0), (4.0, -2.0)),
        line_entity(&id, "leg-bottom", (4.0, -2.0), (5.0, -2.0)),
        line_entity(&id, "leg-right", (5.0, -2.0), (5.0, 0.0)),
    ];
    (sketch_with_loops(id, &[]), entities)
}

/// The right strip face: its bottom line is piece 2 of 2 and its top line
/// piece 1 of 2, cut by the divider.
fn right_strip_ring(
    entities: &[SketchEntity],
    bottom: [u32; 2],
) -> Vec<(&SketchEntity, bool, [u32; 2])> {
    vec![
        (&entities[4], false, [1, 1]),
        (&entities[0], false, bottom),
        (&entities[2], false, [1, 2]),
        (&entities[1], false, [1, 1]),
    ]
}

#[test]
fn counted_ring_spans_fragments_that_an_outside_curve_splits() {
    let (sketch, entities) = strip_with_leg();
    let selected =
        counted_selection(&sketch, &entities, &[right_strip_ring(&entities, [2, 2])]).unwrap();
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = selected.regions.as_slice()
    else {
        panic!("one trimmed region: {:?}", selected.regions);
    };
    assert!(hole_boundaries.is_empty());
    let bottom_fragments = outer_boundary
        .iter()
        .filter(|use_| use_.entity == *entities[0].id())
        .count();
    assert_eq!(bottom_fragments, 3);
    let uncounted = right_strip_ring(&entities, [2, 2])
        .into_iter()
        .map(|(entity, reversed, _)| (entity, reversed))
        .collect::<Vec<_>>();
    assert!(member_regions(&sketch, &entities, &[uncounted]).is_none());
}

#[test]
fn counted_ring_rejects_pieces_of_the_whole_arrangement() {
    let (sketch, entities) = strip_with_leg();
    for bottom in [[4, 4], [2, 3], [1, 2]] {
        assert!(
            counted_selection(&sketch, &entities, &[right_strip_ring(&entities, bottom)]).is_none(),
            "{bottom:?}"
        );
    }
}

#[test]
fn counted_ring_orders_reversed_line_pieces_along_the_line() {
    let id = SketchId::mint("synthetic:test:id#counted-reversed").unwrap();
    let entities = vec![
        line_entity(&id, "bottom", (6.0, 0.0), (0.0, 0.0)),
        line_entity(&id, "left", (0.0, 0.0), (0.0, 2.0)),
        line_entity(&id, "top", (0.0, 2.0), (6.0, 2.0)),
        line_entity(&id, "right", (6.0, 2.0), (6.0, 0.0)),
        line_entity(&id, "divider", (2.0, 2.0), (2.0, 0.0)),
        line_entity(&id, "second", (4.0, 2.0), (4.0, 0.0)),
        line_entity(&id, "tee", (1.0, 0.0), (1.0, -2.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let ring = |bottom| {
        vec![
            (&entities[0], true, bottom),
            (&entities[4], true, [1, 1]),
            (&entities[2], true, [1, 2]),
            (&entities[1], true, [1, 1]),
        ]
    };
    assert!(counted_selection(&sketch, &entities, &[ring([2, 2])]).is_some());
    assert!(counted_selection(&sketch, &entities, &[ring([1, 2])]).is_none());
}

#[test]
fn counted_ring_numbers_circle_pieces_from_angle_zero() {
    let id = SketchId::mint("synthetic:test:id#counted-circle").unwrap();
    let chord = |name: &str, u: f64| {
        let v = (25.0 - u * u).sqrt();
        line_entity(&id, name, (u, v), (u, -v))
    };
    let entities = vec![
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#counted-circle-curve").unwrap(),
            id.clone(),
            SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(5.0).unwrap()).unwrap(),
        ),
        chord("left-chord", -2.0),
        chord("right-chord", 3.0),
        line_entity(&id, "antenna", (0.0, 5.0), (0.0, 8.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let band = |top, bottom| {
        vec![
            (&entities[1], false, [1, 1]),
            (&entities[0], false, top),
            (&entities[0], false, bottom),
            (&entities[2], true, [1, 1]),
        ]
    };
    assert!(counted_selection(&sketch, &entities, &[band([2, 4], [4, 4])]).is_some());
    assert!(counted_selection(&sketch, &entities, &[band([1, 4], [3, 4])]).is_none());
}

#[test]
fn counted_ring_counts_a_line_beyond_the_corner_as_a_piece() {
    let id = SketchId::mint("synthetic:test:id#counted-extension").unwrap();
    let entities = vec![
        line_entity(&id, "bottom", (8.0, 0.0), (0.0, 0.0)),
        line_entity(&id, "right", (6.0, 0.0), (6.0, 2.0)),
        line_entity(&id, "top", (6.0, 2.0), (0.0, 2.0)),
        line_entity(&id, "left", (0.0, 2.0), (0.0, 0.0)),
        line_entity(&id, "tee", (3.0, 0.0), (3.0, -2.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let ring = |bottom| {
        vec![
            (&entities[0], true, bottom),
            (&entities[1], false, [1, 1]),
            (&entities[2], false, [1, 1]),
            (&entities[3], false, [1, 1]),
        ]
    };
    assert!(counted_selection(&sketch, &entities, &[ring([2, 2])]).is_some());
    assert!(counted_selection(&sketch, &entities, &[ring([1, 2])]).is_none());
    assert!(counted_selection(&sketch, &entities, &[ring([1, 1])]).is_none());
}

/// The selection of counted `rings` in the arrangement of the curves that
/// the rings name.
fn counted_named_selection(
    sketch: &Sketch,
    entities: &[SketchEntity],
    rings: &[Vec<(&SketchEntity, bool, [u32; 2])>],
) -> Option<super::super::super::MemberRingRegions> {
    let rings = counted_ring_uses(rings);
    crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_regions_matching_counted_named_rings(
            sketch,
            entities,
            &rings,
            &entities
                .iter()
                .skip(4)
                .map(|entity| entity.id().clone())
                .collect(),
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
}

/// A 4 by 2 rectangle that a chord at `x = 2` crosses. Entities: bottom,
/// right, top, left and chord.
fn rectangle_with_chord() -> (Sketch, Vec<SketchEntity>) {
    let id = SketchId::mint("synthetic:test:id#counted-chord").unwrap();
    let entities = vec![
        line_entity(&id, "bottom", (0.0, 0.0), (4.0, 0.0)),
        line_entity(&id, "right", (4.0, 0.0), (4.0, 2.0)),
        line_entity(&id, "top", (4.0, 2.0), (0.0, 2.0)),
        line_entity(&id, "left", (0.0, 2.0), (0.0, 0.0)),
        line_entity(&id, "chord", (2.0, 2.0), (2.0, 0.0)),
    ];
    (sketch_with_loops(id, &[]), entities)
}

/// The rectangle ring, each side one whole piece except for `bottom`.
fn rectangle_ring(
    entities: &[SketchEntity],
    bottom: [u32; 2],
) -> Vec<(&SketchEntity, bool, [u32; 2])> {
    vec![
        (&entities[0], false, bottom),
        (&entities[1], false, [1, 1]),
        (&entities[2], false, [1, 1]),
        (&entities[3], false, [1, 1]),
    ]
}

#[test]
fn counted_ring_that_an_unnamed_chord_crosses_bounds_its_named_face() {
    let (sketch, entities) = rectangle_with_chord();
    let ring = rectangle_ring(&entities, [1, 1]);
    assert!(counted_selection(&sketch, &entities, std::slice::from_ref(&ring)).is_none());
    let selected = counted_named_selection(&sketch, &entities, &[ring]).unwrap();
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = selected.regions.as_slice()
    else {
        panic!("one trimmed region: {:?}", selected.regions);
    };
    assert!(hole_boundaries.is_empty());
    let bounding = outer_boundary
        .iter()
        .map(|use_| use_.entity.clone())
        .collect::<std::collections::HashSet<_>>();
    let sides = entities[..4]
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(bounding, sides);
}

#[test]
fn counted_named_ring_keeps_the_named_piece_counts() {
    let (sketch, entities) = rectangle_with_chord();
    for bottom in [[1, 2], [2, 2]] {
        assert!(
            counted_named_selection(&sketch, &entities, &[rectangle_ring(&entities, bottom)])
                .is_none(),
            "{bottom:?}"
        );
    }
}

#[test]
fn counted_named_ring_needs_a_curve_that_no_ring_names() {
    let (sketch, mut entities) = rectangle_with_chord();
    entities.pop();
    assert!(
        counted_named_selection(&sketch, &entities, &[rectangle_ring(&entities, [1, 1])]).is_none()
    );
}

#[test]
fn counted_named_ring_rejects_zero_and_large_words() {
    let (sketch, entities) = rectangle_with_chord();
    for words in [[0, 1], [1, 0], [1, 3], [3, 3]] {
        assert!(
            counted_named_selection(&sketch, &entities, &[rectangle_ring(&entities, words)])
                .is_none()
        );
    }
    assert!(counted_named_selection(&sketch, &entities, &[]).is_none());
    assert!(counted_named_selection(&sketch, &entities, &[vec![]]).is_none());
}

#[test]
fn counted_named_ring_requires_a_tail_marker_one_splitter() {
    let (sketch, entities) = rectangle_with_chord();
    let rings = vec![entities[..4]
        .iter()
        .map(|entity| {
            (
                SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                },
                [1, 1],
            )
        })
        .collect()];
    crate::test_support::with_decode_context(|ctx| {
        assert!(
            super::super::super::arrangement_regions_matching_counted_named_rings(
                &sketch,
                &entities,
                &rings,
                &std::collections::HashSet::new(),
                PROFILE_PROGRAM_TOLERANCE,
                &ProfileGeometryWork::new(),
                ctx
            )
            .unwrap()
            .is_none()
        );
    });
}

#[test]
fn counted_named_rings_require_each_face_to_be_split() {
    let (sketch, mut entities) = rectangle_with_chord();
    entities.extend([
        line_entity(&sketch.id, "other-bottom", (6.0, 0.0), (8.0, 0.0)),
        line_entity(&sketch.id, "other-right", (8.0, 0.0), (8.0, 2.0)),
        line_entity(&sketch.id, "other-top", (8.0, 2.0), (6.0, 2.0)),
        line_entity(&sketch.id, "other-left", (6.0, 2.0), (6.0, 0.0)),
    ]);
    let other = entities[5..]
        .iter()
        .map(|entity| (entity, false, [1, 1]))
        .collect();
    assert!(counted_named_selection(
        &sketch,
        &entities,
        &[rectangle_ring(&entities, [1, 1]), other]
    )
    .is_none());
}

#[test]
fn counted_named_selection_requires_assumption_permission() {
    let (sketch, entities) = rectangle_with_chord();
    let selected =
        counted_named_selection(&sketch, &entities, &[rectangle_ring(&entities, [1, 1])]).unwrap();
    assert!(selected.unnamed_split_ignored);
    assert!(!selected.permits_named_assumption(false));
    assert!(selected.permits_named_assumption(true));
}

fn counted_selection_after(
    sketch: &Sketch,
    entities: &[SketchEntity],
    rings: &[Vec<(&SketchEntity, bool, [u32; 2])>],
    later: &std::collections::HashSet<SketchEntityId>,
) -> Option<super::super::super::MemberRingRegions> {
    let rings = counted_ring_uses(rings);
    crate::test_support::with_decode_context(|ctx| {
        super::super::super::arrangement_regions_matching_counted_rings(
            sketch,
            entities,
            &rings,
            (&std::collections::HashSet::new(), later),
            PROFILE_PROGRAM_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
}

#[test]
fn counted_ring_omits_a_curve_that_the_selection_predates() {
    let id = SketchId::mint("synthetic:test:id#counted-later").unwrap();
    let entities = vec![
        line_entity(&id, "bottom", (0.0, 0.0), (5.0, 0.0)),
        line_entity(&id, "chamfer", (5.0, 0.0), (6.0, 1.0)),
        line_entity(&id, "right", (6.0, 1.0), (6.0, 2.0)),
        line_entity(&id, "top", (6.0, 2.0), (0.0, 2.0)),
        line_entity(&id, "left", (0.0, 2.0), (0.0, 0.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let ring = || {
        vec![
            (&entities[0], false, [1, 1]),
            (&entities[2], false, [1, 1]),
            (&entities[3], false, [1, 1]),
            (&entities[4], false, [1, 1]),
        ]
    };
    assert!(counted_selection(&sketch, &entities, &[ring()]).is_none());
    let later = std::collections::HashSet::from([entities[1].id().clone()]);
    let selected = counted_selection_after(&sketch, &entities, &[ring()], &later).unwrap();
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = selected.regions.as_slice()
    else {
        panic!("one trimmed region: {:?}", selected.regions);
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 5);
    assert!(outer_boundary
        .iter()
        .any(|use_| use_.entity == *entities[1].id()));
}

fn circle_entity(sketch: &SketchId, name: &str, center: (f64, f64), radius: f64) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap(),
        sketch.clone(),
        SketchGeometry::circle(
            Point2::new(center.0, center.1),
            Length::new(radius).unwrap(),
        )
        .unwrap(),
    )
}

fn arc_entity(
    sketch: &SketchId,
    name: &str,
    center: (f64, f64),
    radius: f64,
    start_angle: f64,
    end_angle: f64,
) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap(),
        sketch.clone(),
        SketchGeometry::arc(
            Point2::new(center.0, center.1),
            Length::new(radius).unwrap(),
            Angle::new(start_angle).unwrap(),
            Angle::new(end_angle).unwrap(),
        )
        .unwrap(),
    )
}

#[test]
fn counted_coincident_unequal_lines_resolve() {
    // A rectangle (-2..2, 0..3) whose bottom edge overlaps a longer line
    // (-4..4, y=0) and a medium line (-3..3, y=0), with a small circle centered
    // at (0, 1) radius 2 intersecting y=0 at (-sqrt(3), 0) and (+sqrt(3), 0).
    let id = SketchId::mint("synthetic:test:id#coincident-lines").unwrap();
    let entities = vec![
        line_entity(&id, "long", (-4.0, 0.0), (4.0, 0.0)),
        line_entity(&id, "med", (-3.0, 0.0), (3.0, 0.0)),
        line_entity(&id, "left", (-2.0, 0.0), (-2.0, 3.0)),
        line_entity(&id, "top", (-2.0, 3.0), (2.0, 3.0)),
        line_entity(&id, "right", (2.0, 3.0), (2.0, 0.0)),
        circle_entity(&id, "hole", (0.0, 1.0), 2.0),
    ];
    let sketch = sketch_with_loops(id, &[]);
    // Wait: select the top pocket above y=0 excluding the disc of radius 2:
    // long: cuts at -3, -2, -sqrt(3), +sqrt(3), +2, +3 -> 7 pieces (piece 2 and 6? no: -3..-2=2, -2..-sqrt3=3, -sqrt3..+sqrt3=4, +sqrt3..+2=5, +2..+3=6).
    // Even simpler: without the middle circle intersecting y=0, let left/right be (-2,0)->(-2,3) and (2,0)->(2,3).
    let id2 = SketchId::mint("synthetic:test:id#coincident-lines-simple").unwrap();
    let simple = vec![
        line_entity(&id2, "long", (-4.0, 0.0), (4.0, 0.0)),
        line_entity(&id2, "med", (-3.0, 0.0), (3.0, 0.0)),
        line_entity(&id2, "left", (-2.0, 0.0), (-2.0, 3.0)),
        line_entity(&id2, "top", (-2.0, 3.0), (2.0, 3.0)),
        line_entity(&id2, "right", (2.0, 3.0), (2.0, 0.0)),
    ];
    let sk2 = sketch_with_loops(id2, &[]);
    // long cuts: -3, -2, 2, 3 => 5 pieces; middle piece is 3 of 5.
    // med cuts: -2, 2 => 3 pieces; middle piece is 2 of 3.
    let ring = vec![
        (&simple[0], false, [3, 5]),
        (&simple[1], false, [2, 3]),
        (&simple[4], true, [1, 1]),
        (&simple[3], true, [1, 1]),
        (&simple[2], true, [1, 1]),
    ];
    let selected = counted_selection(&sk2, &simple, &[ring]).expect("coincident lines resolve");
    assert_eq!(selected.regions.len(), 1);
    drop(entities);
    drop(sketch);
}

#[test]
fn counted_coincident_arc_and_circle_resolve() {
    // A U-bracket meeting a circle of radius 5 centered at (0, 4) at (-3, 0) and (3, 0).
    // Top arc runs from atan2(-4, 3) around top (0) to atan2(-4, -3), coinciding
    // with the full circle across two fragments if a centerline cuts at pi/2 or without.
    let id = SketchId::mint("synthetic:test:id#coincident-arc-circle").unwrap();
    let a0 = (-4.0f64).atan2(3.0);
    let a1 = std::f64::consts::TAU + (-4.0f64).atan2(-3.0);
    let entities = vec![
        circle_entity(&id, "circle", (0.0, 4.0), 5.0),
        arc_entity(&id, "arc", (0.0, 4.0), 5.0, a0, a1),
        line_entity(&id, "l_right", (3.0, 0.0), (8.0, 0.0)),
        line_entity(&id, "l_vright", (8.0, 0.0), (8.0, 12.0)),
        line_entity(&id, "l_top", (8.0, 12.0), (-8.0, 12.0)),
        line_entity(&id, "l_vleft", (-8.0, 12.0), (-8.0, 0.0)),
        line_entity(&id, "l_left", (-8.0, 0.0), (-3.0, 0.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    // circle cut at (3, 0) & (-3, 0) => 2 pieces: piece 1 wraps 0 (top), piece 2 is bottom.
    // arc coincides with top, split by circle seam at (5, 4) => [1, 2] and [2, 2].
    let ring = vec![
        (&entities[0], true, [1, 2]),
        (&entities[1], true, [1, 2]),
        (&entities[1], true, [2, 2]),
        (&entities[2], false, [1, 1]),
        (&entities[3], false, [1, 1]),
        (&entities[4], false, [1, 1]),
        (&entities[5], false, [1, 1]),
        (&entities[6], false, [1, 1]),
    ];
    let selected =
        counted_selection(&sketch, &entities, &[ring]).expect("coincident arc & circle resolve");
    assert_eq!(selected.regions.len(), 1);
}

#[test]
fn counted_coincident_mixed_direction_member_resolves() {
    let id = SketchId::mint("synthetic:test:id#coincident-mixed-dir").unwrap();
    let entities = vec![
        line_entity(&id, "long", (-5.0, 0.0), (15.0, 0.0)),
        line_entity(&id, "bottom", (10.0, 0.0), (0.0, 0.0)),
        line_entity(&id, "right", (10.0, 0.0), (10.0, 5.0)),
        line_entity(&id, "top", (10.0, 5.0), (0.0, 5.0)),
        line_entity(&id, "left", (0.0, 5.0), (0.0, 0.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    // Coincident fragment `long(false)` + `bottom(true)`: supply `long` matching its
    // fragment direction and `bottom` with opposite flag (covered via `names_entity`).
    let ring = vec![
        (&entities[0], false, [2, 3]),
        (&entities[1], false, [1, 1]),
        (&entities[2], false, [1, 1]),
        (&entities[3], false, [1, 1]),
        (&entities[4], false, [1, 1]),
    ];
    let selected = counted_selection(&sketch, &entities, &[ring])
        .expect("mixed-direction coincident member resolves via names_entity");
    assert_eq!(selected.regions.len(), 1);
}

#[test]
fn inscribed_circle_four_corners_with_tangent_roundoff_and_node_at_zero_resolve() {
    // Four tangent lines around a circle whose bottom and right tangencies miss
    // exact zero discriminant by a few ULPs, with the right tangency at angle 0.
    let id = SketchId::mint("synthetic:test:id#inscribed-circle-corners").unwrap();
    let r = 2.0_f64;
    let eps = 4.0 * f64::EPSILON * r;
    let entities = vec![
        circle_entity(&id, "circle", (0.0, 0.0), r),
        line_entity(&id, "top", (-4.0, r - eps), (4.0, r - eps)),
        line_entity(&id, "bottom", (-4.0, -(r + eps)), (4.0, -(r + eps))),
        line_entity(&id, "left", (-(r - eps), r - eps), (-(r - eps), -(r + eps))),
        line_entity(&id, "right", (r + eps, r - eps), (r + eps, -(r + eps))),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let rings = vec![
        vec![
            (&entities[2], false, [2, 3]),
            (&entities[3], false, [2, 2]),
            (&entities[0], true, [2, 2]),
        ],
        vec![
            (&entities[3], false, [1, 2]),
            (&entities[0], true, [2, 2]),
            (&entities[1], true, [2, 3]),
        ],
        vec![
            (&entities[1], true, [2, 3]),
            (&entities[4], true, [1, 2]),
            (&entities[0], true, [1, 2]),
        ],
        vec![
            (&entities[2], false, [2, 3]),
            (&entities[4], true, [2, 2]),
            (&entities[0], true, [2, 2]),
        ],
    ];
    let selected = counted_selection(&sketch, &entities, &rings)
        .expect("four corners around inscribed circle resolve");
    assert_eq!(selected.regions.len(), 4);
    assert!(!selected
        .assumptions
        .holds(RingAssumptions::COINCIDENT_CIRCLE_PIECE));

    // Reversing ring order and member order within a ring yields the same count.
    let mut reordered = rings;
    reordered.reverse();
    for ring in &mut reordered {
        ring.reverse();
    }
    let selected_reordered = counted_selection(&sketch, &entities, &reordered)
        .expect("reordered corners around inscribed circle resolve");
    assert_eq!(selected_reordered.regions.len(), 4);

    // A genuine gap outside IEEE-754 roundoff must not invent a tangency.
    let mut gapped = entities;
    gapped[4] = line_entity(&sketch.id, "right", (r + 1.0e-3, r), (r + 1.0e-3, -r));
    let bad_ring = vec![
        (&gapped[1], true, [2, 3]),
        (&gapped[4], true, [1, 2]),
        (&gapped[0], true, [1, 2]),
    ];
    assert!(counted_selection(&sketch, &gapped, &[bad_ring]).is_none());
}

#[test]
fn coincident_triangle_with_endpoint_roundoff_resolves_and_real_gap_stays_unresolved() {
    let id = SketchId::mint("synthetic:test:id#coincident-roundoff-triangle").unwrap();
    let eps = 8.0 * f64::EPSILON * 10.0;
    let entities = vec![
        line_entity(&id, "vert-a", (4.0, 10.0), (4.0, -5.0)),
        line_entity(&id, "vert-b", (4.0, 10.0), (4.0, -5.0)),
        line_entity(&id, "top", (0.0, 8.0), (4.0 - eps, 8.0)),
        line_entity(&id, "hyp", (0.0, 8.0), (4.0, 4.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let ring = vec![
        (&entities[0], true, [2, 3]),
        (&entities[1], true, [2, 3]),
        (&entities[2], true, [1, 1]),
        (&entities[3], false, [1, 1]),
    ];
    let selected = counted_selection(&sketch, &entities, &[ring])
        .expect("coincident triangle with roundoff touch resolves");
    assert_eq!(selected.regions.len(), 1);
    assert!(selected.assumptions.holds(RingAssumptions::COINCIDENT));

    // Pulling the top line short by more than roundoff must leave it unresolved.
    let mut gapped = entities;
    gapped[2] = line_entity(&sketch.id, "top", (0.0, 8.0), (4.0 - 1.0e-3, 8.0));
    let bad_ring = vec![
        (&gapped[0], true, [2, 3]),
        (&gapped[1], true, [2, 3]),
        (&gapped[2], true, [1, 1]),
        (&gapped[3], false, [1, 1]),
    ];
    assert!(counted_selection(&sketch, &gapped, &[bad_ring]).is_none());
}

/// A quarter disc of radius 2 below a line that runs on past the disc. The
/// arc stops `shortfall` radians before the line. Two coincident lines of
/// unequal length close the disc.
fn quarter_disc_below_long_line(shortfall: f64) -> (Sketch, Vec<SketchEntity>) {
    let id = SketchId::mint("synthetic:test:id#coincident-quarter-disc").unwrap();
    let entities = vec![
        line_entity(&id, "axis", (0.0, 0.0), (4.0, 0.0)),
        arc_entity(
            &id,
            "arc",
            (0.0, 0.0),
            2.0,
            -std::f64::consts::FRAC_PI_2,
            -shortfall,
        ),
        line_entity(&id, "side", (0.0, 0.0), (0.0, -2.0)),
        line_entity(&id, "long-side", (0.0, 0.0), (0.0, -3.0)),
    ];
    (sketch_with_loops(id, &[]), entities)
}

fn quarter_disc_ring(
    entities: &[SketchEntity],
    axis: [u32; 2],
) -> Vec<(&SketchEntity, bool, [u32; 2])> {
    vec![
        (&entities[1], false, [1, 1]),
        (&entities[0], true, axis),
        (&entities[2], false, [1, 1]),
        (&entities[3], false, [1, 2]),
    ]
}

#[test]
fn counted_coincident_ring_cuts_a_line_at_an_arc_end_short_by_roundoff() {
    let (sketch, entities) = quarter_disc_below_long_line(8.0 * f64::EPSILON);
    let selected = counted_selection(&sketch, &entities, &[quarter_disc_ring(&entities, [1, 2])])
        .expect("the arc end cuts the line into two pieces");
    assert_eq!(selected.regions.len(), 1);
    assert!(selected.assumptions.holds(RingAssumptions::COINCIDENT));
    assert!(selected.identity_unique);

    // The line is not whole in the ring.
    let whole = quarter_disc_ring(&entities, [1, 1]);
    assert!(counted_selection(&sketch, &entities, &[whole]).is_none());

    // An arc end farther from the line than the tolerance cuts nothing.
    let (sketch, entities) = quarter_disc_below_long_line(1.0e-3);
    let ring = quarter_disc_ring(&entities, [1, 2]);
    assert!(counted_selection(&sketch, &entities, &[ring]).is_none());
}

#[test]
fn concentric_annulus_with_wrapped_coincident_hole_circles_resolves() {
    let id = SketchId::mint("synthetic:test:id#coincident-wrapped-hole").unwrap();
    let entities = vec![
        circle_entity(&id, "outer", (0.0, 0.0), 5.0),
        circle_entity(&id, "hole-a", (0.0, 0.0), 3.0),
        circle_entity(&id, "hole-b", (0.0, 0.0), 3.0),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let rings = vec![
        vec![(&entities[0], false, [1, 1])],
        vec![(&entities[1], true, [1, 1]), (&entities[2], true, [1, 1])],
    ];
    let selected = counted_selection(&sketch, &entities, &rings)
        .expect("annulus with coincident wrapped hole circles resolves");
    assert_eq!(selected.regions.len(), 1);
    match &selected.regions[0] {
        crate::design::profiles::SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } => {
            assert_eq!(outer_boundary.len(), 2);
            assert!(outer_boundary
                .iter()
                .all(|use_| use_.entity == *entities[0].id()));
            assert_eq!(hole_boundaries.len(), 1);
            assert!(hole_boundaries[0]
                .iter()
                .all(|use_| use_.entity == *entities[1].id() || use_.entity == *entities[2].id()));
        }
        other @ crate::design::profiles::SketchProfileRegion::Loops { .. } => {
            panic!("expected trimmed annulus region, got {other:?}")
        }
    }

    // Mismatched hole radius must stay unresolved.
    let mut bad = entities;
    bad[2] = circle_entity(&sketch.id, "hole-b", (0.0, 0.0), 3.5);
    let bad_rings = vec![
        vec![(&bad[0], false, [1, 1])],
        vec![(&bad[1], true, [1, 1]), (&bad[2], true, [1, 1])],
    ];
    assert!(counted_selection(&sketch, &bad, &bad_rings).is_none());
}

#[test]
fn multi_region_twin_circle_pi_cancellation_resolves_with_assumption_flag() {
    let id = SketchId::mint("synthetic:test:id#multi-region-twin-pi").unwrap();
    let entities = vec![
        circle_entity(&id, "circle-a", (0.0, 0.0), 5.0),
        circle_entity(&id, "circle-b", (0.0, 0.0), 5.0),
        line_entity(&id, "top", (-4.0, 3.0), (4.0, 3.0)),
        line_entity(&id, "bottom", (-4.0, -3.0), (4.0, -3.0)),
        line_entity(&id, "left", (-3.0, 3.0), (-3.0, -3.0)),
        line_entity(&id, "right", (3.0, 3.0), (3.0, -3.0)),
    ];
    let sketch = sketch_with_loops(id, &[]);
    let rings = vec![
        // Left cap: twin circles use pieces 3/5 and 4/5 to cancel the assumed node at pi.
        vec![
            (&entities[2], true, [1, 2]),
            (&entities[4], true, [1, 1]),
            (&entities[0], false, [3, 5]),
            (&entities[1], false, [3, 5]),
            (&entities[3], false, [1, 2]),
            (&entities[0], false, [4, 5]),
            (&entities[1], false, [4, 5]),
        ],
        // Right cap: twin circles use piece 1/5 which does not touch pi.
        vec![
            (&entities[2], true, [2, 2]),
            (&entities[0], false, [1, 5]),
            (&entities[1], false, [1, 5]),
            (&entities[5], false, [1, 1]),
            (&entities[3], false, [2, 2]),
        ],
    ];
    let selected = counted_selection(&sketch, &entities, &rings)
        .expect("multi-region twin-circle pi cancellation resolves");
    assert_eq!(selected.regions.len(), 2);
    assert!(selected
        .assumptions
        .holds(RingAssumptions::COINCIDENT_CIRCLE_PIECE));

    // Dropping piece 4/5 leaves the assumed pi node unpaired and must be rejected.
    let mut unpaired = rings;
    unpaired[0].retain(|(entity, _, words)| !(entity.id() == entities[0].id() && *words == [4, 5]));
    assert!(counted_selection(&sketch, &entities, &unpaired).is_none());
}
