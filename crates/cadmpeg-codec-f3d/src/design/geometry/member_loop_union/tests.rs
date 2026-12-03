// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};

const LOOP_UNION_TOLERANCE: f64 = 1.0e-7;

fn divided_rectangle() -> (Sketch, Vec<SketchEntity>, Vec<SketchEntityUse>) {
    let id = SketchId::mint("synthetic:test:id#loop-union").unwrap();
    let points = [
        Point2::new(0.0, 0.0),
        Point2::new(4.0, 0.0),
        Point2::new(4.0, 3.0),
        Point2::new(0.0, 3.0),
    ];
    let mut entities = (0..4)
        .map(|i| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#side-{i}")).unwrap(),
                id.clone(),
                SketchGeometry::line(points[i], points[(i + 1) % 4]).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let members = entities
        .iter()
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect();
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#divider").unwrap(),
        id.clone(),
        SketchGeometry::line(Point2::new(2.0, 0.0), Point2::new(2.0, 3.0)).unwrap(),
    ));
    (
        Sketch {
            id,
            name: None,
            visible: None,
            frame: crate::design::test_support::sketch_frame(),
            profiles: Vec::new(),
            native_ref: None,
        },
        entities,
        members,
    )
}

fn selected(
    sketch: &Sketch,
    entities: &[SketchEntity],
    members: &[SketchEntityUse],
) -> Option<Vec<SketchProfileRegion>> {
    crate::test_support::with_decode_context(|ctx| {
        resolve(
            sketch,
            entities,
            &members
                .iter()
                .map(|use_| (use_.clone(), [1, 1]))
                .collect::<Vec<_>>(),
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
}

#[test]
fn complete_exterior_selects_both_sides_of_an_unselected_divider() {
    let (sketch, entities, members) = divided_rectangle();
    let regions = selected(&sketch, &entities, &members).unwrap();
    assert_eq!(regions.len(), 2);
    let mut directions = Vec::new();
    let mut bottom_intervals = Vec::new();
    for region in regions {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("trimmed subregion");
        };
        assert!(hole_boundaries.is_empty());
        assert_eq!(outer_boundary.len(), 4);
        for use_ in &outer_boundary {
            if use_.entity == *entities[4].id() {
                directions.push(use_.reversed);
                assert_eq!(use_.parameter_range.endpoints(), [0.0, 1.0]);
            }
            if use_.entity == *entities[0].id() {
                bottom_intervals.push(use_.parameter_range.endpoints());
            }
        }
    }
    directions.sort_unstable();
    assert_eq!(directions, [false, true]);
    bottom_intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(bottom_intervals, [[0.0, 0.5], [0.5, 1.0]]);
}

#[test]
fn an_omitted_closing_member_preserves_the_native_selection() {
    let (sketch, entities, members) = divided_rectangle();
    assert!(selected(&sketch, &entities, &members[..3]).is_none());
}

#[test]
fn repeated_member_identity_requires_the_encoded_fragment_multiplicity() {
    let (sketch, entities, mut members) = divided_rectangle();
    members.push(members[0].clone());
    assert!(selected(&sketch, &entities, &members).is_none());
}

#[test]
fn a_fragment_count_that_disagrees_with_the_member_graph_stays_native() {
    let (sketch, entities, members) = divided_rectangle();
    let mut program = members
        .into_iter()
        .map(|use_| (use_, [1, 1]))
        .collect::<Vec<_>>();
    program[0].1 = [2, 2];
    let result = crate::test_support::with_decode_context(|ctx| {
        resolve(
            &sketch,
            &entities,
            &program,
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap();
    assert!(result.is_none());
}

#[test]
fn coincident_fragment_ordinals_preserve_the_whole_triangle_across_a_divider() {
    let (sketch, _, _) = divided_rectangle();
    let line = |name: &str, start, end| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
    };
    let entities = vec![
        line("vertical", Point2::new(4.0, 0.0), Point2::new(4.0, 2.0)),
        line("diagonal", Point2::new(1.0, 0.0), Point2::new(4.0, 2.0)),
        line("base", Point2::new(4.0, 0.0), Point2::new(1.0, 0.0)),
        line("short", Point2::new(4.0, 0.0), Point2::new(3.0, 0.0)),
        line("long", Point2::new(0.0, 0.0), Point2::new(3.0, 0.0)),
        line("divider", Point2::new(3.0, 0.0), Point2::new(3.0, 2.0)),
    ];
    let program = [
        (0, false, [1, 1]),
        (1, true, [1, 1]),
        (2, true, [1, 2]),
        (2, true, [2, 2]),
        (3, true, [1, 1]),
        (4, true, [2, 2]),
    ]
    .map(|(index, reversed, incidence)| {
        (
            SketchEntityUse {
                entity: entities[index].id().clone(),
                reversed,
            },
            incidence,
        )
    });
    let regions = crate::test_support::with_decode_context(|ctx| {
        resolve(
            &sketch,
            &entities,
            &program,
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .unwrap();
    assert_eq!(regions.len(), 2);
    let mut intervals = Vec::new();
    for region in regions {
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
            panic!("trimmed triangle subdivision");
        };
        intervals.extend(
            outer_boundary
                .iter()
                .filter(|use_| use_.entity == *entities[1].id())
                .map(|use_| use_.parameter_range.endpoints()),
        );
    }
    intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(intervals.len(), 2);
    for (actual, expected) in intervals.iter().zip([[0.0, 2.0 / 3.0], [2.0 / 3.0, 1.0]]) {
        for (actual, expected) in actual.iter().zip(expected) {
            assert!((actual - expected).abs() < LOOP_UNION_TOLERANCE);
        }
    }
}

fn selected_with_hole(left: f64, right: f64) -> Option<Vec<SketchProfileRegion>> {
    let (sketch, mut entities, members) = divided_rectangle();
    let points = [
        Point2::new(left, 1.0),
        Point2::new(right, 1.0),
        Point2::new(right, 2.0),
        Point2::new(left, 2.0),
    ];
    let mut hole = Vec::new();
    for index in 0..4 {
        let entity = SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#hole-{index}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::line(points[index], points[(index + 1) % 4]).unwrap(),
        );
        hole.push((
            SketchEntityUse {
                entity: entity.id().clone(),
                reversed: false,
            },
            [1, 1],
        ));
        entities.push(entity);
    }
    let rings = vec![
        members.into_iter().map(|member| (member, [1, 1])).collect(),
        hole,
    ];
    crate::test_support::with_decode_context(|ctx| {
        resolve_rings(
            &sketch,
            &entities,
            &rings,
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
}

#[test]
fn split_exterior_keeps_a_hole_in_its_containing_half() {
    let regions = selected_with_hole(0.5, 1.5).unwrap();
    assert_eq!(regions.len(), 2);
    let mut counts = Vec::new();
    for region in regions {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("trimmed region");
        };
        if !hole_boundaries.is_empty() {
            assert_eq!(hole_boundaries[0].len(), 4);
            assert!(hole_boundaries[0]
                .iter()
                .all(|use_| use_.entity.as_str().contains("#hole-")));
            let bottom = outer_boundary
                .iter()
                .find(|use_| use_.entity.as_str().ends_with("#side-0"))
                .unwrap();
            assert_eq!(bottom.parameter_range.endpoints(), [0.0, 0.5]);
        }
        counts.push(hole_boundaries.len());
    }
    counts.sort_unstable();
    assert_eq!(counts, [0, 1]);
}

#[test]
fn hole_crossing_the_split_is_refused() {
    assert!(selected_with_hole(1.5, 2.5).is_none());
}

#[test]
fn ellipse_rings_refuse_before_spending_the_shared_arrangement_budget() {
    let (sketch, mut entities, members) = divided_rectangle();
    let ellipse = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#ellipse").unwrap(),
        sketch.id.clone(),
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: cadmpeg_ir::units::FinitePoint2::new(Point2::new(1.0, 1.0)).unwrap(),
            major: cadmpeg_ir::units::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [0.25, 0.125]
                .map(|radius| cadmpeg_ir::scalar::PositiveLength::new(radius).unwrap()),
            range: None,
        }),
    );
    let rings = vec![
        members.into_iter().map(|member| (member, [1, 1])).collect(),
        vec![(
            SketchEntityUse {
                entity: ellipse.id().clone(),
                reversed: false,
            },
            [1, 1],
        )],
    ];
    entities.push(ellipse);
    let work = ProfileGeometryWork::with_arrangement_work(1);
    assert!(crate::test_support::with_decode_context(|ctx| {
        resolve_rings(&sketch, &entities, &rings, LOOP_UNION_TOLERANCE, &work, ctx)
    })
    .unwrap()
    .is_none());
    assert!(work.arrangement.charge_by(1));
}

/// Two concentric circles joined by two radial lines on the u axis, with a
/// divider across the upper half. The arrangement of the four named curves
/// has two faces, the upper and the lower half annulus, and each holds every
/// named curve.
fn divided_half_annuli() -> (Sketch, Vec<SketchEntity>) {
    let (sketch, _, _) = divided_rectangle();
    let entity = |name: &str, geometry| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            sketch.id.clone(),
            geometry,
        )
    };
    let circle = |radius| {
        SketchGeometry::circle(
            Point2::new(0.0, 0.0),
            cadmpeg_ir::scalar::Length::new(radius).unwrap(),
        )
        .unwrap()
    };
    let line = |start, end| SketchGeometry::line(start, end).unwrap();
    let entities = vec![
        entity("outer", circle(2.0)),
        entity("left", line(Point2::new(-2.0, 0.0), Point2::new(-1.0, 0.0))),
        entity("inner", circle(1.0)),
        entity("right", line(Point2::new(1.0, 0.0), Point2::new(2.0, 0.0))),
        entity(
            "divider",
            line(Point2::new(0.0, 1.0), Point2::new(0.0, 2.0)),
        ),
    ];
    (sketch, entities)
}

fn half_annulus(
    sketch: &Sketch,
    entities: &[SketchEntity],
    members: [(bool, [u32; 2]); 4],
) -> Option<Vec<SketchProfileRegion>> {
    let program = entities[..4]
        .iter()
        .zip(members)
        .map(|(entity, (reversed, fields))| {
            (
                SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed,
                },
                fields,
            )
        })
        .collect::<Vec<_>>();
    crate::test_support::with_decode_context(|ctx| {
        resolve(
            sketch,
            entities,
            &program,
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
}

/// The midpoint angles of the circle uses of each region's exterior.
fn circle_use_midpoints(regions: &[SketchProfileRegion], circles: &[&SketchEntityId]) -> Vec<f64> {
    regions
        .iter()
        .flat_map(|region| {
            let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
                panic!("trimmed region");
            };
            outer_boundary.iter()
        })
        .filter(|use_| circles.contains(&&use_.entity))
        .map(|use_| {
            let [start, end] = use_.parameter_range.endpoints();
            f64::midpoint(start, end).rem_euclid(std::f64::consts::TAU)
        })
        .collect()
}

#[test]
fn traversal_directions_select_one_of_two_half_annuli_with_the_named_curves() {
    let (sketch, entities) = divided_half_annuli();
    let circles = [entities[0].id(), entities[2].id()];
    let upper = half_annulus(
        &sketch,
        &entities,
        [
            (false, [1, 2]),
            (false, [1, 1]),
            (true, [1, 2]),
            (false, [1, 1]),
        ],
    )
    .unwrap();
    assert_eq!(upper.len(), 2);
    let midpoints = circle_use_midpoints(&upper, &circles);
    assert_eq!(midpoints.len(), 4);
    assert!(midpoints
        .iter()
        .all(|angle| *angle > 0.0 && *angle < std::f64::consts::PI));

    let lower = half_annulus(
        &sketch,
        &entities,
        [
            (false, [2, 2]),
            (true, [1, 1]),
            (true, [2, 2]),
            (true, [1, 1]),
        ],
    )
    .unwrap();
    assert_eq!(lower.len(), 1);
    let midpoints = circle_use_midpoints(&lower, &circles);
    assert_eq!(midpoints.len(), 2);
    assert!(midpoints
        .iter()
        .all(|angle| *angle > std::f64::consts::PI && *angle < std::f64::consts::TAU));
}

#[test]
fn circle_piece_words_that_name_the_other_half_annulus_stay_native() {
    let (sketch, entities) = divided_half_annuli();
    assert!(half_annulus(
        &sketch,
        &entities,
        [
            (false, [2, 2]),
            (false, [1, 1]),
            (true, [2, 2]),
            (false, [1, 1])
        ],
    )
    .is_none());
}

/// The member uses of one ring with their piece ordinals and counts.
type MemberRing = Vec<(SketchEntityUse, [u32; 2])>;

/// One ring per `(center u, radius)`: the upper and the lower semicircle,
/// each named once.
fn circle_rings(circles: &[(f64, f64)]) -> (Sketch, Vec<SketchEntity>, Vec<MemberRing>) {
    use cadmpeg_ir::scalar::{Angle, Length};
    use std::f64::consts::PI;
    let (sketch, _, _) = divided_rectangle();
    let mut entities = Vec::new();
    let mut rings = Vec::new();
    for (index, (center, radius)) in circles.iter().enumerate() {
        let mut ring = Vec::new();
        for (half, [start, end]) in [[0.0, PI], [PI, 2.0 * PI]].into_iter().enumerate() {
            let entity = SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#circle-{index}-{half}")).unwrap(),
                sketch.id.clone(),
                SketchGeometry::arc(
                    Point2::new(*center, 0.0),
                    Length::new(*radius).unwrap(),
                    Angle::new(start).unwrap(),
                    Angle::new(end).unwrap(),
                )
                .unwrap(),
            );
            ring.push((
                SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                },
                [1, 1],
            ));
            entities.push(entity);
        }
        rings.push(ring);
    }
    (sketch, entities, rings)
}

#[test]
fn a_circle_ring_around_a_circle_ring_selects_one_region_with_that_hole() {
    let (sketch, entities, rings) = circle_rings(&[(0.0, 2.0), (0.0, 1.0)]);
    let regions = crate::test_support::with_decode_context(|ctx| {
        resolve_rings(
            &sketch,
            &entities,
            &rings,
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .unwrap();
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed region");
    };
    let outer = [entities[0].id(), entities[1].id()];
    let inner = [entities[2].id(), entities[3].id()];
    assert_eq!(outer_boundary.len(), 2);
    assert!(outer_boundary
        .iter()
        .all(|use_| outer.contains(&&use_.entity)));
    assert_eq!(hole_boundaries.len(), 1);
    assert_eq!(hole_boundaries[0].len(), 2);
    assert!(hole_boundaries[0]
        .iter()
        .all(|use_| inner.contains(&&use_.entity)));
}

#[test]
fn circle_rings_in_disjoint_boxes_decline_without_containment_work() {
    let (sketch, entities, rings) = circle_rings(&[(0.0, 1.0), (5.0, 1.0)]);
    let work = ProfileGeometryWork::new();
    let rings_only = ProfileGeometryWork::new();
    crate::test_support::with_decode_context(|ctx| {
        assert!(
            resolve_rings(&sketch, &entities, &rings, LOOP_UNION_TOLERANCE, &work, ctx)?.is_none()
        );
        for (selected, program) in entities.chunks(2).zip(&rings) {
            assert!(resolve(
                &sketch,
                selected,
                program,
                LOOP_UNION_TOLERANCE,
                &rings_only,
                ctx
            )?
            .is_some());
            assert!(curve_arrangement_faces(
                &sketch,
                selected,
                LOOP_UNION_TOLERANCE,
                &rings_only,
                ctx,
                true
            )?
            .is_some());
        }
        Ok::<_, CodecError>(())
    })
    .unwrap();
    assert!(!work.arrangement_skipped.get());
    assert_eq!(
        work.arrangement.consumed(),
        rings_only.arrangement.consumed()
    );
}

/// One ring per `(center u, radius)`: one full circle, named once.
fn full_circle_rings(circles: &[(f64, f64)]) -> (Sketch, Vec<SketchEntity>, Vec<MemberRing>) {
    let (sketch, _, _) = divided_rectangle();
    let mut entities = Vec::new();
    let mut rings = Vec::new();
    for (index, (center, radius)) in circles.iter().enumerate() {
        let entity = SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#full-circle-{index}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::circle(
                Point2::new(*center, 0.0),
                cadmpeg_ir::scalar::Length::new(*radius).unwrap(),
            )
            .unwrap(),
        );
        rings.push(vec![(
            SketchEntityUse {
                entity: entity.id().clone(),
                reversed: false,
            },
            [1, 1],
        )]);
        entities.push(entity);
    }
    (sketch, entities, rings)
}

#[test]
fn a_lone_circle_ring_selects_its_disk() {
    let (sketch, entities, rings) = full_circle_rings(&[(0.0, 1.0)]);
    let regions = crate::test_support::with_decode_context(|ctx| {
        resolve(
            &sketch,
            &entities,
            &rings[0],
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .unwrap();
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed region");
    };
    assert!(hole_boundaries.is_empty());
    let turn = outer_boundary
        .iter()
        .map(|use_| {
            assert_eq!(&use_.entity, entities[0].id());
            let [start, end] = use_.parameter_range.endpoints();
            (end - start).abs()
        })
        .sum::<f64>();
    assert!((turn - std::f64::consts::TAU).abs() < LOOP_UNION_TOLERANCE);
}

#[test]
fn a_lone_circle_ring_inside_a_lone_circle_ring_is_its_hole() {
    let (sketch, entities, rings) = full_circle_rings(&[(0.0, 2.0), (0.5, 1.0)]);
    let regions = crate::test_support::with_decode_context(|ctx| {
        resolve_rings(
            &sketch,
            &entities,
            &rings,
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .unwrap();
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed region");
    };
    assert!(outer_boundary
        .iter()
        .all(|use_| &use_.entity == entities[0].id()));
    assert_eq!(hole_boundaries.len(), 1);
    assert!(hole_boundaries[0]
        .iter()
        .all(|use_| &use_.entity == entities[1].id()));
}

#[test]
fn a_lone_circle_ring_traversed_clockwise_stays_native() {
    let (sketch, entities, mut rings) = full_circle_rings(&[(0.0, 1.0)]);
    rings[0][0].0.reversed = true;
    assert!(crate::test_support::with_decode_context(|ctx| {
        resolve(
            &sketch,
            &entities,
            &rings[0],
            LOOP_UNION_TOLERANCE,
            &ProfileGeometryWork::new(),
            ctx,
        )
    })
    .unwrap()
    .is_none());
}
