// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

const LOOP_UNION_TOLERANCE: f64 = 1.0e-7;

/// The losses of the closed selections of `work`, all of one feature.
fn circle_piece_losses(work: &ProfileGeometryWork) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let feature = crate::ids::neutral_feature_id_parts("f3d:design", "Extrude", 1, 10);
    let mut losses = work.losses();
    losses.extend(work.coincident_losses([0; 2], &format!("Feature {feature}")));
    losses
}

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
            origin: None,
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
            true,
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
        resolve_rings(
            &sketch,
            &entities,
            &rings,
            LOOP_UNION_TOLERANCE,
            &work,
            ctx,
            true,
        )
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

/// The regions of a program that uses the leading `entities` in order, one for
/// each `(reversed, fields)` member.
fn resolve_members<const N: usize>(
    sketch: &Sketch,
    entities: &[SketchEntity],
    members: [(bool, [u32; 2]); N],
) -> Option<Vec<SketchProfileRegion>> {
    let program = entities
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
    let upper = resolve_members(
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

    let lower = resolve_members(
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
    assert!(resolve_members(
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
    phased_circle_rings(
        &circles
            .iter()
            .map(|(center, radius)| (Point2::new(*center, 0.0), *radius, 0.0))
            .collect::<Vec<_>>(),
    )
}

/// One ring per `(center, radius, phase)`: the semicircles from `phase` to
/// `phase + PI` and from `phase + PI` to `phase + TAU`, each named once.
fn phased_circle_rings(
    circles: &[(Point2, f64, f64)],
) -> (Sketch, Vec<SketchEntity>, Vec<MemberRing>) {
    use cadmpeg_ir::scalar::{Angle, Length};
    use std::f64::consts::{PI, TAU};
    let (sketch, _, _) = divided_rectangle();
    let mut entities = Vec::new();
    let mut rings = Vec::new();
    for (index, (center, radius, phase)) in circles.iter().enumerate() {
        let mut ring = Vec::new();
        for (half, [start, end]) in [[0.0, PI], [PI, TAU]]
            .map(|range| range.map(|angle| phase + angle))
            .into_iter()
            .enumerate()
        {
            let entity = SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#circle-{index}-{half}")).unwrap(),
                sketch.id.clone(),
                SketchGeometry::arc(
                    *center,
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
            true,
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
        assert!(resolve_rings(
            &sketch,
            &entities,
            &rings,
            LOOP_UNION_TOLERANCE,
            &work,
            ctx,
            true
        )?
        .is_none());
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

/// The regions that `rings` select from `entities`.
fn ring_regions(
    sketch: &Sketch,
    entities: &[SketchEntity],
    rings: &[MemberRing],
    work: &ProfileGeometryWork,
) -> Option<Vec<SketchProfileRegion>> {
    crate::test_support::with_decode_context(|ctx| {
        resolve_rings(
            sketch,
            entities,
            rings,
            LOOP_UNION_TOLERANCE,
            work,
            ctx,
            true,
        )
    })
    .unwrap()
}

/// The one region of `regions`, with the curves of its exterior and of each
/// hole.
fn one_region_curves(regions: &[SketchProfileRegion]) -> (Vec<String>, Vec<Vec<String>>) {
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions
    else {
        panic!("one trimmed region");
    };
    let curves = |uses: &[crate::design::profiles::SketchProfileBoundaryUse]| {
        let mut curves = uses
            .iter()
            .map(|use_| use_.entity.as_str().to_owned())
            .collect::<Vec<_>>();
        curves.sort_unstable();
        curves.dedup();
        curves
    };
    let mut holes = hole_boundaries
        .iter()
        .map(|hole| curves(hole))
        .collect::<Vec<_>>();
    holes.sort_unstable();
    (curves(outer_boundary), holes)
}

/// The curve names of ring `index` of `circle_rings`.
fn ring_curves(index: usize) -> Vec<String> {
    (0..2)
        .map(|half| format!("synthetic:test:id#circle-{index}-{half}"))
        .collect()
}

/// The arrangement work that resolving each ring alone and building its
/// faces spends, and the polyline length of each ring's face.
fn ring_work(
    sketch: &Sketch,
    entities: &[SketchEntity],
    rings: &[MemberRing],
) -> (usize, Vec<usize>) {
    let work = ProfileGeometryWork::new();
    let lengths = crate::test_support::with_decode_context(|ctx| {
        rings
            .iter()
            .map(|program| {
                let selected = entities
                    .iter()
                    .filter(|entity| program.iter().any(|(use_, _)| &use_.entity == entity.id()))
                    .cloned()
                    .collect::<Vec<_>>();
                assert!(
                    resolve(sketch, &selected, program, LOOP_UNION_TOLERANCE, &work, ctx)?
                        .is_some()
                );
                let faces = curve_arrangement_faces(
                    sketch,
                    &selected,
                    LOOP_UNION_TOLERANCE,
                    &work,
                    ctx,
                    true,
                )?
                .unwrap();
                Ok::<_, CodecError>(faces[0].polyline.len())
            })
            .collect::<Result<Vec<_>, _>>()
    })
    .unwrap();
    (work.arrangement.consumed(), lengths)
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
    for inner_center in [0.0, 0.5] {
        let (sketch, entities, rings) = full_circle_rings(&[(0.0, 2.0), (inner_center, 1.0)]);
        let regions =
            ring_regions(&sketch, &entities, &rings, &ProfileGeometryWork::new()).unwrap();
        let (outer, holes) = one_region_curves(&regions);
        assert_eq!(outer, [entities[0].id().as_str()]);
        assert_eq!(holes, [[entities[1].id().as_str()]]);
    }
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

/// A disk of radius 10 with a rectangular notch of three lines at angle
/// `notch`: from the rim in to radius 8 and back out to the rim, 2 wide.
/// With `twin`, a second circle lies on the first.
fn notched_disk(notch: f64, twin: bool) -> (Sketch, Vec<SketchEntity>) {
    let (sketch, _, _) = divided_rectangle();
    let entity = |name: &str, geometry| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            sketch.id.clone(),
            geometry,
        )
    };
    let circle = || {
        SketchGeometry::circle(
            Point2::new(0.0, 0.0),
            cadmpeg_ir::scalar::Length::new(10.0).unwrap(),
        )
        .unwrap()
    };
    let (sin, cos) = notch.sin_cos();
    let turned = |u: f64, v: f64| Point2::new(u * cos - v * sin, u * sin + v * cos);
    let rim = 99.0_f64.sqrt();
    let corners = [
        turned(rim, 1.0),
        turned(8.0, 1.0),
        turned(8.0, -1.0),
        turned(rim, -1.0),
    ];
    let mut entities = vec![entity("rim", circle())];
    if twin {
        entities.push(entity("twin", circle()));
    }
    for (index, pair) in corners.windows(2).enumerate() {
        entities.push(entity(
            &format!("notch-{index}"),
            SketchGeometry::line(pair[0], pair[1]).unwrap(),
        ));
    }
    (sketch, entities)
}

/// The regions that the notched disk's members select when each circle
/// member has the words `fields`, with the losses of that selection. The
/// tab runs every curve forward; the rest of the disk runs the lines
/// backward.
fn notched_selection(
    notch: f64,
    twin: bool,
    tab: bool,
    fields: [u32; 2],
) -> (
    Option<Vec<SketchProfileRegion>>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    notched_selection_with(notch, twin, tab, fields, true)
}

fn notched_selection_with(
    notch: f64,
    twin: bool,
    tab: bool,
    fields: [u32; 2],
    assume_twin_circles: bool,
) -> (
    Option<Vec<SketchProfileRegion>>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let (sketch, entities) = notched_disk(notch, twin);
    let circles = usize::from(twin) + 1;
    let program = entities
        .iter()
        .enumerate()
        .map(|(index, entity)| {
            let circle = index < circles;
            (
                SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: !circle && !tab,
                },
                if circle { fields } else { [1, 1] },
            )
        })
        .collect::<Vec<_>>();
    let work = ProfileGeometryWork::new();
    let regions = crate::test_support::with_decode_context(|ctx| {
        resolve_rings(
            &sketch,
            &entities,
            &[program],
            LOOP_UNION_TOLERANCE,
            &work,
            ctx,
            assume_twin_circles,
        )
    })
    .unwrap();
    work.finish_selection();
    (regions, circle_piece_losses(&work))
}

/// The sweep of the circle uses of one selected region, on the circle that
/// its boundary uses most.
fn rim_sweep(regions: &[SketchProfileRegion]) -> f64 {
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = regions else {
        panic!("one trimmed region");
    };
    let (_, entities) = notched_disk(0.0, true);
    entities[..2]
        .iter()
        .map(|circle| {
            outer_boundary
                .iter()
                .filter(|use_| &use_.entity == circle.id())
                .map(|use_| {
                    let [start, end] = use_.parameter_range.endpoints();
                    (end - start).abs()
                })
                .sum::<f64>()
        })
        .fold(0.0, f64::max)
}

/// The sweep of the rim between the notch lines.
fn tab_sweep() -> f64 {
    2.0 * (1.0_f64 / 10.0).asin()
}

#[test]
fn twin_circles_with_one_piece_per_node_keep_the_stored_partition() {
    use std::f64::consts::PI;
    let (regions, losses) = notched_selection(PI, true, true, [2, 2]);
    let regions = regions.unwrap();
    assert!((rim_sweep(&regions) - tab_sweep()).abs() < 1.0e-9);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn twin_circles_with_one_extra_piece_take_a_node_at_pi() {
    use std::f64::consts::{FRAC_PI_2, PI};
    for (notch, fields) in [(0.0, [1, 3]), (FRAC_PI_2, [2, 3]), (1.5 * PI, [3, 3])] {
        let (regions, losses) = notched_selection(notch, true, true, fields);
        let regions = regions.unwrap();
        assert!((rim_sweep(&regions) - tab_sweep()).abs() < 1.0e-9);
        let [loss] = losses.as_slice() else {
            panic!("expected one loss, got {losses:?}");
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FeatureProfileCoincidentCirclePieceAssumed.kind()
        );
    }
    let (regions, losses) = notched_selection(PI, true, false, [1, 3]);
    let large = std::f64::consts::TAU - tab_sweep();
    assert!((rim_sweep(&regions.unwrap()) - large).abs() < 1.0e-9);
    assert_eq!(losses.len(), 1);
}

#[test]
fn twin_circles_take_a_node_at_pi_beside_a_spline() {
    let (sketch, mut entities) = notched_disk(0.0, true);
    let base = entities.len() - 2;
    let SketchGeometry::Curve(PlanarCurve::Line { start, end }) = entities[base].geometry else {
        panic!("the notch has a line at its base");
    };
    entities[base] = SketchEntity::new(
        entities[base].id().clone(),
        sketch.id.clone(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![start.get(), end.get()],
                None,
                false,
            )
            .unwrap(),
        )),
    );
    let program = entities
        .iter()
        .enumerate()
        .map(|(index, entity)| {
            let use_ = SketchEntityUse {
                entity: entity.id().clone(),
                reversed: false,
            };
            (use_, if index < 2 { [1, 3] } else { [1, 1] })
        })
        .collect::<Vec<_>>();
    let work = ProfileGeometryWork::new();
    let held = crate::test_support::with_decode_context(|ctx| {
        let faces =
            curve_arrangement_faces(&sketch, &entities, LOOP_UNION_TOLERANCE, &work, ctx, true)
                .unwrap()
                .unwrap();
        faces
            .iter()
            .map(|face| {
                validate_twin_circle_coincident(
                    &face.ring,
                    &entities,
                    &program,
                    LOOP_UNION_TOLERANCE,
                    &work,
                    ctx,
                )
                .unwrap()
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(held.len(), 2);
    assert_eq!(held.iter().filter(|held| **held).count(), 1);
}

#[test]
fn a_piece_that_the_assumed_node_bounds_stays_native() {
    use std::f64::consts::PI;
    assert!(notched_selection(1.5 * PI, true, false, [2, 3]).0.is_none());
    assert!(notched_selection(PI, true, true, [2, 3]).0.is_none());
}

#[test]
fn a_circle_without_a_twin_and_one_extra_piece_stays_native() {
    use std::f64::consts::PI;
    assert!(notched_selection(1.5 * PI, false, true, [3, 3]).0.is_none());
}

#[test]
fn the_exact_pass_keeps_a_twin_pair_with_one_extra_piece_native() {
    use std::f64::consts::PI;
    let (regions, losses) = notched_selection_with(1.5 * PI, true, true, [3, 3], false);
    assert!(regions.is_none());
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_refused_exterior_containment_charge_stays_native() {
    let (sketch, entities, rings) = circle_rings(&[(0.0, 2.0), (0.0, 1.0)]);
    let (rings_only, _) = ring_work(&sketch, &entities, &rings);
    let work = ProfileGeometryWork::with_arrangement_work(rings_only);
    assert!(ring_regions(&sketch, &entities, &rings, &work).is_none());
    assert!(work.arrangement_skipped.get());
}

/// An exterior ring of radius 4 at the origin around two unit hole rings at
/// `left` and `right`.
fn two_hole_rings(left: Point2, right: Point2) -> (Sketch, Vec<SketchEntity>, Vec<MemberRing>) {
    phased_circle_rings(&[
        (Point2::new(0.0, 0.0), 4.0, 0.0),
        (left, 1.0, 0.0),
        (right, 1.0, 0.0),
    ])
}

#[test]
fn disjoint_hole_rings_are_holes_of_one_region() {
    for (left, right) in [
        (Point2::new(-2.0, 0.0), Point2::new(2.0, 0.0)),
        (Point2::new(-0.8, -0.8), Point2::new(0.8, 0.8)),
    ] {
        let (sketch, entities, rings) = two_hole_rings(left, right);
        let work = ProfileGeometryWork::new();
        let regions = ring_regions(&sketch, &entities, &rings, &work).unwrap();
        let (outer, holes) = one_region_curves(&regions);
        assert_eq!(outer, ring_curves(0));
        assert_eq!(holes, [ring_curves(1), ring_curves(2)]);
        assert!(!work.arrangement_skipped.get());
    }
}

#[test]
fn overlapping_or_nested_hole_rings_stay_native() {
    let overlapping = two_hole_rings(Point2::new(-0.5, 0.0), Point2::new(0.5, 0.0));
    let nested = phased_circle_rings(&[
        (Point2::new(0.0, 0.0), 4.0, 0.0),
        (Point2::new(0.0, 0.0), 2.0, 0.0),
        (Point2::new(0.0, 0.0), 1.0, 0.0),
    ]);
    for (sketch, entities, rings) in [overlapping, nested] {
        let work = ProfileGeometryWork::new();
        assert!(ring_regions(&sketch, &entities, &rings, &work).is_none());
        assert!(!work.arrangement_skipped.get());
    }
}

#[test]
fn a_refused_hole_pair_charge_stays_native() {
    let (sketch, entities, rings) = two_hole_rings(Point2::new(-0.8, -0.8), Point2::new(0.8, 0.8));
    let (rings_only, lengths) = ring_work(&sketch, &entities, &rings);
    let exterior = 2 * lengths[0] * (lengths[1] + lengths[2]);
    let work = ProfileGeometryWork::with_arrangement_work(rings_only + exterior);
    assert!(ring_regions(&sketch, &entities, &rings, &work).is_none());
    assert!(work.arrangement_skipped.get());
}

#[test]
fn a_hole_ring_that_crosses_a_chord_of_the_exterior_ring_is_its_hole() {
    let theta = std::f64::consts::PI / 512.0;
    let center = 0.999_999;
    let (sketch, entities, rings) = phased_circle_rings(&[
        (Point2::new(0.0, 0.0), 2.0, 0.0),
        (
            Point2::new(center * theta.cos(), center * theta.sin()),
            1.0,
            theta,
        ),
    ]);
    let regions = ring_regions(&sketch, &entities, &rings, &ProfileGeometryWork::new()).unwrap();
    let (outer, holes) = one_region_curves(&regions);
    assert_eq!(outer, ring_curves(0));
    assert_eq!(holes, [ring_curves(1)]);
}

#[test]
fn an_unnamed_circle_inside_the_selected_exterior_preserves_the_native_selection() {
    let (sketch, mut entities, members) = divided_rectangle();
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#island").unwrap(),
        sketch.id.clone(),
        SketchGeometry::circle(
            Point2::new(1.0, 1.0),
            cadmpeg_ir::scalar::Length::new(0.25).unwrap(),
        )
        .unwrap(),
    ));
    assert!(selected(&sketch, &entities, &members).is_none());
}

/// The right half of the unit disk: an arc from `-PI / 2` to `PI / 2`, its
/// closing diameter from the top to the bottom, and a radius from the
/// origin to `(1, 0)` that divides it into two quarters.
fn divided_half_disk() -> (Sketch, Vec<SketchEntity>) {
    use cadmpeg_ir::scalar::{Angle, Length};
    use std::f64::consts::FRAC_PI_2;
    let (sketch, _, _) = divided_rectangle();
    let entity = |name: &str, geometry| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
            sketch.id.clone(),
            geometry,
        )
    };
    let entities = vec![
        entity(
            "arc",
            SketchGeometry::arc(
                Point2::new(0.0, 0.0),
                Length::new(1.0).unwrap(),
                Angle::new(-FRAC_PI_2).unwrap(),
                Angle::new(FRAC_PI_2).unwrap(),
            )
            .unwrap(),
        ),
        entity(
            "diameter",
            SketchGeometry::line(Point2::new(0.0, 1.0), Point2::new(0.0, -1.0)).unwrap(),
        ),
        entity(
            "radius",
            SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
    ];
    (sketch, entities)
}

/// The regions that the arc, diameter and radius members with these
/// directions and piece words select.
fn half_disk_quarter(members: [(bool, [u32; 2]); 3]) -> Option<Vec<SketchProfileRegion>> {
    let (sketch, entities) = divided_half_disk();
    resolve_members(&sketch, &entities, members)
}

/// The arc interval of the one region in `regions`.
fn quarter_arc_interval(regions: &[SketchProfileRegion]) -> [f64; 2] {
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = regions else {
        panic!("one trimmed region");
    };
    let arcs = outer_boundary
        .iter()
        .filter(|use_| use_.entity.as_str().ends_with("#arc"))
        .map(|use_| use_.parameter_range.endpoints())
        .collect::<Vec<_>>();
    let [interval] = arcs.as_slice() else {
        panic!("one arc use");
    };
    *interval
}

#[test]
fn arc_piece_words_select_one_quarter_of_a_split_arc() {
    use std::f64::consts::FRAC_PI_2;
    let upper = half_disk_quarter([(false, [2, 2]), (false, [1, 2]), (false, [1, 1])]).unwrap();
    let [start, end] = quarter_arc_interval(&upper);
    assert!(start.abs() < LOOP_UNION_TOLERANCE);
    assert!((end - FRAC_PI_2).abs() < LOOP_UNION_TOLERANCE);
    let lower = half_disk_quarter([(false, [1, 2]), (false, [2, 2]), (true, [1, 1])]).unwrap();
    let [start, end] = quarter_arc_interval(&lower);
    assert!((start + FRAC_PI_2).abs() < LOOP_UNION_TOLERANCE);
    assert!(end.abs() < LOOP_UNION_TOLERANCE);
}

#[test]
fn an_arc_piece_word_that_names_the_other_quarter_stays_native() {
    assert!(half_disk_quarter([(false, [1, 2]), (false, [1, 2]), (false, [1, 1])]).is_none());
    assert!(half_disk_quarter([(false, [2, 2]), (false, [2, 2]), (true, [1, 1])]).is_none());
}

#[test]
fn holes_outside_the_selected_exterior_do_not_reject_its_subdivisions() {
    let (sketch, mut entities, members) = divided_rectangle();
    let outer = [
        Point2::new(-1.0, -1.0),
        Point2::new(8.0, -1.0),
        Point2::new(8.0, 6.0),
        Point2::new(-1.0, 6.0),
    ];
    for i in 0..4 {
        entities.push(SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#enclosure-{i}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::line(outer[i], outer[(i + 1) % 4]).unwrap(),
        ));
    }
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#outside-circle").unwrap(),
        sketch.id.clone(),
        SketchGeometry::circle(
            Point2::new(6.0, 4.0),
            cadmpeg_ir::scalar::Length::new(0.5).unwrap(),
        )
        .unwrap(),
    ));
    let regions = selected(&sketch, &entities, &members).unwrap();
    assert_eq!(regions.len(), 2);
    for region in regions {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("trimmed subdivision");
        };
        assert_eq!(outer_boundary.len(), 4);
        assert!(hole_boundaries.is_empty());
        assert!(outer_boundary.iter().all(|use_| entities[..5]
            .iter()
            .any(|entity| entity.id() == &use_.entity)));
    }
    entities.last_mut().unwrap().geometry = SketchGeometry::circle(
        Point2::new(1.0, 1.0),
        cadmpeg_ir::scalar::Length::new(0.25).unwrap(),
    )
    .unwrap();
    assert!(selected(&sketch, &entities, &members).is_none());
}

type MemberProgram = Vec<(SketchEntityUse, [u32; 2])>;

fn twin_circle_lens(
    include_twin: bool,
    cutter_center_x: f64,
) -> (Sketch, Vec<SketchEntity>, MemberProgram) {
    let (sketch, _, _) = divided_rectangle();
    let r = cadmpeg_ir::scalar::Length::new(3.5).unwrap();
    let mut entities = vec![SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#lens-circle-a").unwrap(),
        sketch.id.clone(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), r).unwrap(),
    )];
    if include_twin {
        entities.push(SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#lens-circle-b").unwrap(),
            sketch.id.clone(),
            SketchGeometry::circle(Point2::new(0.0, 0.0), r).unwrap(),
        ));
    }
    let cutter_r = 6.0_f64;
    let dx = -cutter_center_x;
    let ix = (cutter_r * cutter_r - r.get() * r.get() - dx * dx) / (2.0 * dx);
    let iy = (r.get() * r.get() - ix * ix).sqrt();
    let half = iy.atan2(ix - cutter_center_x);
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#lens-arc").unwrap(),
        sketch.id.clone(),
        SketchGeometry::arc(
            Point2::new(cutter_center_x, 0.0),
            cadmpeg_ir::scalar::Length::new(cutter_r).unwrap(),
            cadmpeg_ir::scalar::Angle::new(-half).unwrap(),
            cadmpeg_ir::scalar::Angle::new(half).unwrap(),
        )
        .unwrap(),
    ));
    let use_ = |id: &SketchEntityId, reversed: bool| SketchEntityUse {
        entity: id.clone(),
        reversed,
    };
    let mut program = vec![
        (use_(entities[0].id(), false), [3, 3]),
        (use_(entities[0].id(), false), [2, 3]),
        (use_(entities.last().unwrap().id(), false), [1, 1]),
    ];
    if include_twin {
        program.push((use_(entities[1].id(), false), [3, 3]));
        program.push((use_(entities[1].id(), false), [2, 3]));
    }
    (sketch, entities, program)
}

#[test]
fn twin_circles_with_adjacent_pieces_canceling_pi_resolve_with_assumption() {
    let (sketch, entities, program) = twin_circle_lens(true, -6.0);
    let run = |members: Vec<(SketchEntityUse, [u32; 2])>, assume: bool| {
        let work = ProfileGeometryWork::new();
        let regions = crate::test_support::with_decode_context(|ctx| {
            resolve_rings(
                &sketch,
                &entities,
                &[members],
                LOOP_UNION_TOLERANCE,
                &work,
                ctx,
                assume,
            )
        })
        .unwrap();
        work.finish_selection();
        (regions, circle_piece_losses(&work))
    };

    let (regions, losses) = run(program.clone(), true);
    let regions = regions.expect("twin circle lens must resolve when assumed pi cancels");
    assert_eq!(regions.len(), 1);
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = &regions[0]
    else {
        panic!("expected trimmed region");
    };
    assert!(hole_boundaries.is_empty());
    let expected_sweep = 2.0 * (std::f64::consts::PI - (-(3.5_f64) / 12.0).acos());
    let circle_sweep: f64 = outer_boundary
        .iter()
        .filter(|use_| use_.entity == *entities[0].id() || use_.entity == *entities[1].id())
        .map(|use_| {
            let [s, e] = use_.parameter_range.endpoints();
            (e - s).abs()
        })
        .sum();
    assert!((circle_sweep - expected_sweep).abs() < 1.0e-7);
    let [loss] = losses.as_slice() else {
        panic!("expected one assumption loss, got {losses:?}");
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureProfileCoincidentCirclePieceAssumed.kind()
    );

    // Order invariance: reversing member list resolves identically.
    let mut reversed = program;
    reversed.reverse();
    let (rev_regions, rev_losses) = run(reversed, true);
    assert_eq!(rev_regions.unwrap().len(), 1);
    assert_eq!(rev_losses.len(), 1);
}

#[test]
fn twin_circle_pi_cancellation_rejects_unprovable_and_exact_cases() {
    let (sketch, entities, program) = twin_circle_lens(true, -6.0);
    let run = |sk: &Sketch,
               ents: &[SketchEntity],
               members: &[(SketchEntityUse, [u32; 2])],
               assume: bool| {
        let work = ProfileGeometryWork::new();
        crate::test_support::with_decode_context(|ctx| {
            resolve_rings(
                sk,
                ents,
                &[members.to_vec()],
                LOOP_UNION_TOLERANCE,
                &work,
                ctx,
                assume,
            )
        })
        .unwrap()
    };

    // Exact pass (assume_twin_circles = false) stays unresolved.
    assert!(run(&sketch, &entities, &program, false).is_none());

    // Dropping piece [3, 3] leaves piece [2, 3] bounded by pi -> stays unresolved.
    let only_two: Vec<_> = program
        .iter()
        .filter(|(_, words)| *words != [3, 3])
        .cloned()
        .collect();
    assert!(run(&sketch, &entities, &only_two, true).is_none());

    // Without a coincident twin circle, extra piece count stays unresolved.
    let (solo_sketch, solo_entities, solo_program) = twin_circle_lens(false, -6.0);
    assert!(run(&solo_sketch, &solo_entities, &solo_program, true).is_none());

    // Real cut at angle pi in the member list leaves no room for an assumed node at pi -> stays unresolved.
    let (pi_sketch, mut pi_entities, mut pi_program) = twin_circle_lens(true, -6.0);
    let pi_cutter = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#pi-cutter").unwrap(),
        pi_sketch.id.clone(),
        SketchGeometry::line(Point2::new(-5.0, 0.0), Point2::new(-2.0, 0.0)).unwrap(),
    );
    pi_program.push((
        SketchEntityUse {
            entity: pi_cutter.id().clone(),
            reversed: false,
        },
        [1, 1],
    ));
    pi_entities.push(pi_cutter);
    assert!(run(&pi_sketch, &pi_entities, &pi_program, true).is_none());
}

#[test]
fn coincident_overlapping_line_split_by_interior_curve_resolves_independently_of_order_and_names() {
    let build = |prefix: &str, reverse_members: bool| {
        let (sketch, _, _) = divided_rectangle();
        let line = |name: &str, a: Point2, b: Point2| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:{prefix}:id#{name}")).unwrap(),
                sketch.id.clone(),
                SketchGeometry::line(a, b).unwrap(),
            )
        };
        let long_bottom = line("bot_long", Point2::new(0.0, 0.0), Point2::new(10.0, 0.0));
        let short_bottom = line("bot_short", Point2::new(0.0, 0.0), Point2::new(4.0, 0.0));
        let right = line("right", Point2::new(7.0, 0.0), Point2::new(7.0, 3.0));
        let top_a = line("top_a", Point2::new(7.0, 3.0), Point2::new(0.0, 3.0));
        let top_b = line("top_b", Point2::new(7.0, 3.0), Point2::new(0.0, 3.0));
        let left = line("left", Point2::new(0.0, 3.0), Point2::new(0.0, 0.0));
        let divider = line("divider", Point2::new(2.0, 0.0), Point2::new(2.0, 3.0));
        let entities = vec![
            long_bottom.clone(),
            short_bottom.clone(),
            right.clone(),
            top_a.clone(),
            top_b.clone(),
            left.clone(),
            divider,
        ];
        let u = |e: &SketchEntity| SketchEntityUse {
            entity: e.id().clone(),
            reversed: false,
        };
        let mut program = vec![
            (u(&short_bottom), [1, 1]),
            (u(&long_bottom), [1, 3]),
            (u(&long_bottom), [2, 3]),
            (u(&right), [1, 1]),
            (u(&top_a), [1, 1]),
            (u(&top_b), [1, 1]),
            (u(&left), [1, 1]),
        ];
        if reverse_members {
            program.reverse();
        }
        (sketch, entities, program)
    };

    for (prefix, rev) in [("alpha", false), ("zzz_renamed", true)] {
        let (sketch, entities, program) = build(prefix, rev);
        let work = ProfileGeometryWork::new();
        let regions = crate::test_support::with_decode_context(|ctx| {
            resolve_rings(
                &sketch,
                &entities,
                &[program],
                LOOP_UNION_TOLERANCE,
                &work,
                ctx,
                false,
            )
        })
        .unwrap();
        work.finish_selection();
        let regions = regions.expect("coincident overlapping line split by divider must resolve");
        assert_eq!(regions.len(), 2);
        let losses = circle_piece_losses(&work);
        assert!(losses.is_empty(), "{losses:?}");
    }

    // Negative case: omitting the non-coincident piece [2, 3] leaves the ring uncovered.
    let (sketch, entities, mut incomplete) = build("neg", false);
    incomplete.retain(|(use_, words)| !(use_.entity == *entities[0].id() && *words == [2, 3]));
    let work = ProfileGeometryWork::new();
    let result = crate::test_support::with_decode_context(|ctx| {
        resolve_rings(
            &sketch,
            &entities,
            &[incomplete],
            LOOP_UNION_TOLERANCE,
            &work,
            ctx,
            true,
        )
    })
    .unwrap();
    assert!(result.is_none());
}
