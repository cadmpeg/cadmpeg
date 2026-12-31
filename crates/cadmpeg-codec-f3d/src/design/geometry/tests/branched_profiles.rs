// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

use super::super::{closed_sketch_profiles, ClosedSketchProfiles};
use super::line_entity;
use crate::loss::F3dLossCode;

fn arc_entity(
    sketch: &SketchId,
    id: &str,
    center: (f64, f64),
    radius: f64,
    start_angle: f64,
    end_angle: f64,
) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).expect("fixture edge ID"),
        sketch.clone(),
        SketchGeometry::arc(
            Point2::new(center.0, center.1),
            Length::new(radius).expect("valid radius"),
            Angle::new(start_angle).expect("valid start angle"),
            Angle::new(end_angle).expect("valid end angle"),
        )
        .expect("valid arc geometry"),
    )
}

fn profiles_of(sketch: &SketchId, entities: &[SketchEntity]) -> ClosedSketchProfiles {
    crate::test_support::with_decode_context(|decode_ctx| {
        closed_sketch_profiles(decode_ctx, sketch, entities, 1.0e-6)
    })
    .expect("closed sketch profiles")
}

#[track_caller]
fn assert_one_unprofiled(case: &str, profiles: &ClosedSketchProfiles, id: &str) {
    assert_eq!(
        profiles.unprofiled.len(),
        1,
        "{case}: expected one unprofiled curve"
    );
    assert_eq!(
        profiles.unprofiled[0].0.as_str(),
        id,
        "{case}: unprofiled curve id"
    );
    assert_eq!(
        profiles.unprofiled[0].1.code,
        F3dLossCode::SketchCurveUnprofiled.kind(),
        "{case}: unprofiled loss code"
    );
    assert!(
        profiles.unprofiled[0].1.message.contains(id),
        "{case}: loss message {:?} did not name {id}",
        profiles.unprofiled[0].1.message
    );
}

#[track_caller]
fn assert_one_in_each(case: &str, profiles: &ClosedSketchProfiles, first: &str, second: &str) {
    let has = |profile: usize, id: &str| {
        profiles[profile]
            .iter()
            .any(|entity_use| entity_use.entity.as_str() == id)
    };
    assert!(
        (has(0, first) && has(1, second)) || (has(0, second) && has(1, first)),
        "{case}: expected {first} and {second} one in each profile"
    );
}

type LineSpec<'a> = (&'a str, (f64, f64), (f64, f64));

fn test_lines(sketch: &SketchId, segments: &[LineSpec<'_>]) -> Vec<SketchEntity> {
    segments
        .iter()
        .map(|&(name, start, end)| {
            line_entity(sketch, &format!("synthetic:test:id#{name}"), start, end)
        })
        .collect()
}

#[test]
fn branched_profile_topologies_resolve_expected_loops() {
    type ArcSpec<'a> = (&'a str, (f64, f64), f64, f64, f64);
    enum Expectation {
        AllContain(&'static str),
        OneInEach(&'static str, &'static str),
        ExcludedUnprofiled(&'static str),
    }
    struct Case {
        name: &'static str,
        sketch: &'static str,
        arcs: &'static [ArcSpec<'static>],
        lines: &'static [LineSpec<'static>],
        lens: &'static [usize],
        check: Expectation,
    }
    let cases = [
        Case {
            name: "branched_arc_loop",
            sketch: "f3d:model:sketch#branched-arc-loop",
            arcs: &[
                ("arc-right", (0.0, 0.0), 10.0, 0.0, FRAC_PI_2),
                ("arc-left", (0.0, 0.0), 10.0, FRAC_PI_2, PI),
            ],
            lines: &[
                ("divider", (0.0, 10.0), (0.0, 0.0)),
                ("bottom-right", (0.0, 0.0), (10.0, 0.0)),
                ("bottom-left", (-10.0, 0.0), (0.0, 0.0)),
            ],
            lens: &[3, 3],
            check: Expectation::AllContain("synthetic:test:id#divider"),
        },
        Case {
            name: "duplicate_shared_wall_yielding_two_profiles",
            sketch: "f3d:model:sketch#duplicate-wall",
            arcs: &[],
            lines: &[
                ("left-bottom", (0.0, 0.0), (1.0, 0.0)),
                ("shared-wall-1", (1.0, 0.0), (1.0, 1.0)),
                ("left-top", (1.0, 1.0), (0.0, 1.0)),
                ("left-outer", (0.0, 1.0), (0.0, 0.0)),
                ("shared-wall-2", (1.0, 0.0), (1.0, 1.0)),
                ("right-bottom", (1.0, 0.0), (2.0, 0.0)),
                ("right-outer", (2.0, 0.0), (2.0, 1.0)),
                ("right-top", (2.0, 1.0), (1.0, 1.0)),
            ],
            lens: &[4, 4],
            check: Expectation::OneInEach(
                "synthetic:test:id#shared-wall-1",
                "synthetic:test:id#shared-wall-2",
            ),
        },
        Case {
            name: "dangling_spur_pruned_to_one_loop",
            sketch: "f3d:model:sketch#dangling-spur",
            arcs: &[],
            lines: &[
                ("tri-bottom", (0.0, 0.0), (1.0, 0.0)),
                ("tri-hypot", (1.0, 0.0), (0.0, 1.0)),
                ("tri-left", (0.0, 1.0), (0.0, 0.0)),
                ("dangling-spur", (1.0, 0.0), (2.0, 0.0)),
            ],
            lens: &[3],
            check: Expectation::ExcludedUnprofiled("synthetic:test:id#dangling-spur"),
        },
        Case {
            name: "bridge_input_producing_only_closed_loops",
            sketch: "f3d:model:sketch#bridge-input",
            arcs: &[],
            lines: &[
                ("t1-bottom", (0.0, 0.0), (1.0, 0.0)),
                ("t1-hypot", (1.0, 0.0), (0.0, 1.0)),
                ("t1-left", (0.0, 1.0), (0.0, 0.0)),
                ("bridge-edge", (1.0, 0.0), (3.0, 0.0)),
                ("t2-bottom", (3.0, 0.0), (4.0, 0.0)),
                ("t2-hypot", (4.0, 0.0), (3.0, 1.0)),
                ("t2-left", (3.0, 1.0), (3.0, 0.0)),
            ],
            lens: &[3, 3],
            check: Expectation::ExcludedUnprofiled("synthetic:test:id#bridge-edge"),
        },
    ];

    for case in cases {
        let sketch = SketchId::mint(case.sketch)
            .unwrap_or_else(|e| panic!("{}: valid sketch ID: {e}", case.name));
        let mut entities: Vec<SketchEntity> = case
            .arcs
            .iter()
            .map(|&(name, center, r, a0, a1)| {
                arc_entity(
                    &sketch,
                    &format!("synthetic:test:id#{name}"),
                    center,
                    r,
                    a0,
                    a1,
                )
            })
            .collect();
        entities.extend(test_lines(&sketch, case.lines));
        let profiles = profiles_of(&sketch, &entities);
        let actual_lens: Vec<usize> = profiles.iter().map(Vec::len).collect();
        assert_eq!(actual_lens, case.lens, "{}: profile loop counts", case.name);
        match case.check {
            Expectation::AllContain(id) => {
                assert!(
                    profiles
                        .iter()
                        .all(|profile| profile.iter().any(|u| u.entity.as_str() == id)),
                    "{}: every profile should contain {id}",
                    case.name
                );
            }
            Expectation::OneInEach(first, second) => {
                assert_one_in_each(case.name, &profiles, first, second);
            }
            Expectation::ExcludedUnprofiled(id) => {
                assert!(
                    !profiles
                        .iter()
                        .any(|p| p.iter().any(|u| u.entity.as_str() == id)),
                    "{}: {id} must not appear in a closed profile",
                    case.name
                );
                assert_one_unprofiled(case.name, &profiles, id);
            }
        }
    }
}

#[test]
fn complementary_half_arcs_not_deduplicated() {
    let sketch = SketchId::mint("f3d:model:sketch#complementary-arcs").expect("valid sketch ID");

    let entities = vec![
        arc_entity(
            &sketch,
            "synthetic:test:id#upper-arc",
            (0.0, 0.0),
            2.0,
            0.0,
            PI,
        ),
        arc_entity(
            &sketch,
            "synthetic:test:id#lower-arc",
            (0.0, 0.0),
            2.0,
            PI,
            TAU,
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#diameter",
            (-2.0, 0.0),
            (2.0, 0.0),
        ),
    ];

    let profiles = profiles_of(&sketch, &entities);

    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].len(), 2);
    assert_eq!(profiles[1].len(), 2);

    assert_one_in_each(
        "complementary_half_arcs_not_deduplicated",
        &profiles,
        "synthetic:test:id#upper-arc",
        "synthetic:test:id#lower-arc",
    );
}

fn profile_entity_sets(
    sketch: &SketchId,
    entities: &[SketchEntity],
) -> Vec<std::collections::BTreeSet<String>> {
    let mut sets: Vec<_> = profiles_of(sketch, entities)
        .iter()
        .map(|profile| {
            profile
                .iter()
                .map(|entity_use| {
                    entity_use
                        .entity
                        .as_str()
                        .trim_start_matches("synthetic:test:id#")
                        .to_owned()
                })
                .collect::<std::collections::BTreeSet<_>>()
        })
        .collect();
    sets.sort();
    sets
}

fn names(items: &[&str]) -> std::collections::BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn rotate(rotation: f64, (u, v): (f64, f64)) -> (f64, f64) {
    let (sin, cos) = rotation.sin_cos();
    (cos * u - sin * v, sin * u + cos * v)
}

fn tangent_notch(
    sketch: &SketchId,
    arc_id: &str,
    chord_id: &str,
    rotation: f64,
    mirrored: bool,
) -> Vec<SketchEntity> {
    let side = if mirrored { -1.0 } else { 1.0 };
    let at = |u: f64, v: f64| rotate(rotation, (u, side * v));
    let top = (FRAC_PI_2 * 2.0 / 3.0).sin();
    let rise = 1.0 - (FRAC_PI_2 * 2.0 / 3.0).cos();
    let (first, second) = if mirrored {
        (rotation + FRAC_PI_2 - PI / 3.0, rotation + FRAC_PI_2)
    } else {
        (rotation - FRAC_PI_2, rotation - FRAC_PI_2 + PI / 3.0)
    };
    let mut entities = vec![arc_entity(
        sketch,
        &format!("synthetic:test:id#{arc_id}"),
        at(0.0, 1.0),
        1.0,
        first,
        second,
    )];
    entities.extend(test_lines(
        sketch,
        &[
            (chord_id, at(0.0, 0.0), at(3.0, 0.0)),
            ("notch-close", at(top, rise), at(3.0, 0.0)),
            ("body-left-top", at(-2.0, 0.0), at(0.0, 0.0)),
            ("body-right-top", at(3.0, 0.0), at(5.0, 0.0)),
            ("body-right", at(5.0, 0.0), at(5.0, -3.0)),
            ("body-bottom", at(5.0, -3.0), at(-2.0, -3.0)),
            ("body-left", at(-2.0, -3.0), at(-2.0, 0.0)),
        ],
    ));
    entities
}

#[test]
fn tangent_arc_and_chord_separate_by_curvature_for_each_identity_order_rotation_and_side() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-notch").expect("valid sketch ID");
    for (arc_id, chord_id) in [("a-arc", "b-chord"), ("b-arc", "a-chord")] {
        for rotation in [0.0, PI / 6.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2] {
            for mirrored in [false, true] {
                let entities = tangent_notch(&sketch, arc_id, chord_id, rotation, mirrored);
                assert_eq!(
                    profile_entity_sets(&sketch, &entities),
                    {
                        let mut expected = vec![
                            names(&[arc_id, chord_id, "notch-close"]),
                            names(&[
                                chord_id,
                                "body-left-top",
                                "body-right-top",
                                "body-right",
                                "body-bottom",
                                "body-left",
                            ]),
                        ];
                        expected.sort();
                        expected
                    },
                    "{arc_id} {chord_id} rotation {rotation} mirrored {mirrored}"
                );
            }
        }
    }
}

fn tangent_arc_pair(
    sketch: &SketchId,
    small: &str,
    large: &str,
    large_radius: f64,
    rotation: f64,
) -> Vec<SketchEntity> {
    let at = |u: f64, v: f64| rotate(rotation, (u, v));
    let id = |name: &str| format!("synthetic:test:id#{name}");
    let sweep = PI / 3.0;
    let start = rotation - FRAC_PI_2;
    let small_end = (sweep.sin(), 1.0 - sweep.cos());
    let large_end = (
        large_radius * sweep.sin(),
        large_radius * (1.0 - sweep.cos()),
    );
    let corner = large_end.0 + 2.0;
    let mut entities = vec![
        arc_entity(sketch, &id(small), at(0.0, 1.0), 1.0, start, start + sweep),
        arc_entity(
            sketch,
            &id(large),
            at(0.0, large_radius),
            large_radius,
            start,
            start + sweep,
        ),
    ];
    entities.extend(test_lines(
        sketch,
        &[
            (
                "wall",
                at(small_end.0, small_end.1),
                at(large_end.0, large_end.1),
            ),
            ("right-top", at(large_end.0, large_end.1), at(corner, 0.0)),
            ("left-top", at(-2.0, 0.0), at(0.0, 0.0)),
            ("right", at(corner, 0.0), at(corner, -3.0)),
            ("bottom", at(corner, -3.0), at(-2.0, -3.0)),
            ("left", at(-2.0, -3.0), at(-2.0, 0.0)),
        ],
    ));
    entities
}

#[test]
fn tangent_arcs_on_one_side_order_the_smaller_radius_counterclockwise() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-arcs").expect("valid sketch ID");
    for (small, large) in [("a-small", "b-large"), ("b-small", "a-large")] {
        for rotation in [0.0, PI] {
            let entities = tangent_arc_pair(&sketch, small, large, 2.5, rotation);
            let mut expected = vec![
                names(&[small, large, "wall"]),
                names(&[large, "right-top", "right", "bottom", "left", "left-top"]),
            ];
            expected.sort();
            assert_eq!(
                profile_entity_sets(&sketch, &entities),
                expected,
                "{small} {large} rotation {rotation}"
            );
        }
    }
}

#[test]
fn tangent_arcs_on_opposite_sides_order_by_the_sign_of_curvature() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-opposite").expect("valid sketch ID");
    let id = |name: &str| format!("synthetic:test:id#{name}");
    let sweep = PI / 3.0;
    let up_end = (sweep.sin(), 1.0 - sweep.cos());
    let down_end = (2.0 * sweep.sin(), -2.0 * (1.0 - sweep.cos()));
    for (up, down) in [("a-up", "b-down"), ("b-up", "a-down")] {
        let mut entities = vec![
            arc_entity(
                &sketch,
                &id(up),
                (0.0, 1.0),
                1.0,
                -FRAC_PI_2,
                -FRAC_PI_2 + sweep,
            ),
            arc_entity(
                &sketch,
                &id(down),
                (0.0, -2.0),
                2.0,
                FRAC_PI_2 - sweep,
                FRAC_PI_2,
            ),
        ];
        entities.extend(test_lines(
            &sketch,
            &[
                ("wall", up_end, down_end),
                ("right", down_end, (down_end.0, -3.0)),
                ("bottom", (down_end.0, -3.0), (-2.0, -3.0)),
                ("left", (-2.0, -3.0), (-2.0, 0.0)),
                ("left-top", (-2.0, 0.0), (0.0, 0.0)),
            ],
        ));
        let mut expected = vec![
            names(&[up, down, "wall"]),
            names(&[down, "right", "bottom", "left", "left-top"]),
        ];
        expected.sort();
        assert_eq!(
            profile_entity_sets(&sketch, &entities),
            expected,
            "{up} {down}"
        );
    }
}

#[test]
fn every_tangent_node_in_a_component_orders_by_curvature_when_identity_order_differs() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-mixed").expect("valid sketch ID");
    let id = |name: &str| format!("synthetic:test:id#{name}");
    let sweep = PI / 3.0;
    let (run, rise) = (sweep.sin(), 1.0 - sweep.cos());
    let mut entities = vec![
        arc_entity(
            &sketch,
            &id("a-left-arc"),
            (0.0, 1.0),
            1.0,
            -FRAC_PI_2,
            -FRAC_PI_2 + sweep,
        ),
        line_entity(&sketch, &id("b-chord"), (0.0, 0.0), (6.0, 0.0)),
        arc_entity(
            &sketch,
            &id("c-right-arc"),
            (6.0, 1.0),
            1.0,
            -FRAC_PI_2 - sweep,
            -FRAC_PI_2,
        ),
    ];
    entities.extend(test_lines(
        &sketch,
        &[
            ("top", (run, rise), (6.0 - run, rise)),
            ("left-top", (-2.0, 0.0), (0.0, 0.0)),
            ("right-top", (6.0, 0.0), (8.0, 0.0)),
            ("right", (8.0, 0.0), (8.0, -3.0)),
            ("bottom", (8.0, -3.0), (-2.0, -3.0)),
            ("left", (-2.0, -3.0), (-2.0, 0.0)),
        ],
    ));
    let mut expected = vec![
        names(&["a-left-arc", "b-chord", "c-right-arc", "top"]),
        names(&[
            "b-chord",
            "left-top",
            "right-top",
            "right",
            "bottom",
            "left",
        ]),
    ];
    expected.sort();
    assert_eq!(profile_entity_sets(&sketch, &entities), expected);
}

const NODE_ORDER_TOLERANCE: f64 = 1.0e-10;

fn node_order(entities: &[SketchEntity]) -> Vec<usize> {
    let edges: Vec<_> = entities
        .iter()
        .map(|entity| {
            let ends = match &entity.geometry {
                SketchGeometry::Curve(PlanarCurve::Line { start, end }) => [start.get(), end.get()],
                SketchGeometry::Curve(PlanarCurve::Arc { center, radius, .. }) => [
                    center.get(),
                    Point2::new(center.get().u + radius.get(), 0.0),
                ],
                _ => panic!("fixture holds lines and arcs"),
            };
            (entity, ends)
        })
        .collect();
    let mut half_edges: Vec<usize> = (0..entities.len()).map(|edge| edge * 2).collect();
    super::super::order_outgoing_half_edges(&mut half_edges, &edges, NODE_ORDER_TOLERANCE);
    let first = half_edges.iter().position(|edge| *edge == 0).unwrap_or(0);
    half_edges.rotate_left(first);
    half_edges
}

#[test]
fn tangent_tolerance_selects_curvature_inside_and_angle_outside() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-boundary").expect("valid sketch ID");
    let order_for = |tilt: f64| {
        let start = -FRAC_PI_2 + tilt;
        node_order(&[
            line_entity(&sketch, "synthetic:test:id#chord", (0.0, 0.0), (3.0, 0.0)),
            arc_entity(
                &sketch,
                "synthetic:test:id#arc",
                (-tilt.sin(), tilt.cos()),
                1.0,
                start,
                start + 1.0,
            ),
            line_entity(&sketch, "synthetic:test:id#back", (0.0, 0.0), (-1.0, 0.0)),
        ])
    };
    assert_eq!(order_for(-0.5e-9), vec![0, 2, 4]);
    assert_eq!(order_for(-2.0e-9), vec![0, 2, 4]);
    assert_eq!(order_for(-0.5e-5), vec![0, 2, 4]);
    assert_eq!(order_for(-2.0e-5), vec![0, 4, 2]);
    assert_eq!(order_for(2.0e-9), vec![0, 2, 4]);
}

#[test]
fn tangent_ties_group_across_the_angle_branch_cut() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-cut").expect("valid sketch ID");
    let order_for = |line_end_v: f64, tilt: f64| {
        node_order(&[
            line_entity(
                &sketch,
                "synthetic:test:id#b-chord",
                (0.0, 0.0),
                (-3.0, line_end_v),
            ),
            arc_entity(
                &sketch,
                "synthetic:test:id#a-arc",
                (tilt.sin(), -tilt.cos()),
                1.0,
                FRAC_PI_2 + tilt,
                FRAC_PI_2 + tilt + 1.0,
            ),
            line_entity(
                &sketch,
                "synthetic:test:id#c-forward",
                (0.0, 0.0),
                (1.0, 0.0),
            ),
        ])
    };
    for (line_end_v, tilt) in [
        (1.0e-12, 1.0e-12),
        (-1.0e-12, -1.0e-12),
        (1.0e-12, -1.0e-12),
        (-1.0e-12, 1.0e-12),
    ] {
        assert_eq!(
            order_for(line_end_v, tilt),
            vec![0, 2, 4],
            "line end {line_end_v} tilt {tilt}"
        );
    }
}

#[test]
fn each_tangent_group_at_one_node_orders_by_curvature() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-groups").expect("valid sketch ID");
    let order = node_order(&[
        arc_entity(
            &sketch,
            "synthetic:test:id#a-forward-arc",
            (0.0, 1.0),
            1.0,
            -FRAC_PI_2,
            -FRAC_PI_2 + 1.0,
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#b-forward-line",
            (0.0, 0.0),
            (1.0, 0.0),
        ),
        arc_entity(
            &sketch,
            "synthetic:test:id#c-back-arc",
            (0.0, -1.0),
            1.0,
            FRAC_PI_2,
            FRAC_PI_2 + 1.0,
        ),
        line_entity(
            &sketch,
            "synthetic:test:id#d-back-line",
            (0.0, 0.0),
            (-1.0, 0.0),
        ),
    ]);
    assert_eq!(order, vec![0, 6, 4, 2]);
}

#[test]
fn tangent_group_holding_every_ray_at_a_node_orders_by_curvature() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-all").expect("valid sketch ID");
    let id = |name: &str| format!("synthetic:test:id#{name}");
    let sweep = PI / 3.0;
    let arc = |name: &str, radius: f64| {
        arc_entity(
            &sketch,
            &id(name),
            (0.0, radius),
            radius,
            -FRAC_PI_2,
            -FRAC_PI_2 + sweep,
        )
    };
    let order_for =
        |radii: [f64; 3]| node_order(&[arc("a", radii[0]), arc("b", radii[1]), arc("c", radii[2])]);
    assert_eq!(order_for([1.0, 2.0, 3.0]), vec![0, 4, 2]);
    assert_eq!(order_for([3.0, 2.0, 1.0]), vec![0, 2, 4]);

    let end = |radius: f64| (radius * sweep.sin(), radius * (1.0 - sweep.cos()));
    for (small, middle, large) in [("a", "b", "c"), ("c", "b", "a"), ("b", "c", "a")] {
        let entities = vec![
            arc(small, 1.0),
            arc(middle, 2.0),
            arc(large, 3.0),
            line_entity(&sketch, &id("inner-wall"), end(1.0), end(2.0)),
            line_entity(&sketch, &id("outer-wall"), end(2.0), end(3.0)),
        ];
        let mut expected = vec![
            names(&[small, middle, "inner-wall"]),
            names(&[middle, large, "outer-wall"]),
        ];
        expected.sort();
        assert_eq!(
            profile_entity_sets(&sketch, &entities),
            expected,
            "{small} {middle} {large}"
        );
    }
}

#[test]
fn equal_curvature_ties_order_by_identity_over_angle() {
    let sketch = SketchId::mint("f3d:model:sketch#tangent-identity").expect("valid sketch ID");
    let ray = |name: &str, end: (f64, f64)| {
        line_entity(
            &sketch,
            &format!("synthetic:test:id#{name}"),
            (0.0, 0.0),
            end,
        )
    };
    assert_eq!(
        node_order(&[
            ray("a", (1.0, 1.0e-12)),
            ray("b", (1.0, 0.0)),
            ray("back", (-1.0, 0.0)),
        ]),
        vec![0, 2, 4]
    );
    assert_eq!(
        node_order(&[
            ray("b", (1.0, 0.0)),
            ray("a", (1.0, 1.0e-12)),
            ray("back", (-1.0, 0.0)),
        ]),
        vec![0, 4, 2]
    );
    assert_eq!(
        node_order(&[
            ray("c", (1.0, 0.0)),
            ray("a", (1.0, 2.0e-12)),
            ray("b", (1.0, 1.0e-12)),
        ]),
        vec![0, 2, 4]
    );
}

#[test]
fn inward_bridge_preserves_each_closed_loop() {
    let sketch = SketchId::mint("synthetic:test:id#inward-bridge").unwrap();
    let entities = test_lines(
        &sketch,
        &[
            ("outer-bottom", (0.0, 0.0), (4.0, 0.0)),
            ("outer-right", (4.0, 0.0), (4.0, 4.0)),
            ("outer-top", (4.0, 4.0), (0.0, 4.0)),
            ("outer-left", (0.0, 4.0), (0.0, 0.0)),
            ("bridge", (0.0, 0.0), (1.0, 1.0)),
            ("inner-bottom", (1.0, 1.0), (2.0, 1.0)),
            ("inner-right", (2.0, 1.0), (1.0, 2.0)),
            ("inner-left", (1.0, 2.0), (1.0, 1.0)),
        ],
    );
    let profiles = profiles_of(&sketch, &entities);
    assert_eq!(profiles.len(), 2);
    let ids = |profile: &[crate::design::sketches::SketchEntityUse]| {
        profile
            .iter()
            .map(|use_| use_.entity.as_str().rsplit('#').next().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(
        ids(&profiles[0]),
        ["inner-bottom", "inner-right", "inner-left"]
            .map(str::to_owned)
            .into()
    );
    assert_eq!(
        ids(&profiles[1]),
        ["outer-bottom", "outer-right", "outer-top", "outer-left"]
            .map(str::to_owned)
            .into()
    );
    assert_eq!(profiles.unprofiled.len(), 1);
    assert_eq!(
        profiles.unprofiled[0].0.as_str(),
        "synthetic:test:id#bridge"
    );
}

#[test]
fn a_joint_of_curves_that_run_along_each_other_closes_no_loop() {
    let sketch = SketchId::mint("synthetic:test:id#shared-start").unwrap();
    for [long, short] in [["a", "b"], ["b", "a"]] {
        let arc = |name: &str, end: f64| {
            arc_entity(
                &sketch,
                &format!("synthetic:test:id#{name}"),
                (0.0, 5.0),
                5.0,
                -FRAC_PI_2,
                end,
            )
        };
        let mut entities = vec![arc(long, FRAC_PI_2), arc(short, 0.0)];
        entities.extend(test_lines(
            &sketch,
            &[
                ("top", (0.0, 10.0), (-5.0, 5.0)),
                ("left", (-5.0, 5.0), (0.0, 0.0)),
                ("cross", (5.0, 5.0), (-5.0, 5.0)),
            ],
        ));
        let profiles = profiles_of(&sketch, &entities);
        assert!(profiles.is_empty(), "{:?}", profiles.profiles);
        assert_eq!(profiles.unprofiled.len(), entities.len());
    }
}

#[test]
fn a_component_with_a_spline_notes_each_curve_in_no_loop() {
    let sketch = SketchId::mint("synthetic:test:id#splined").unwrap();
    let spline = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#tail").unwrap(),
        sketch.clone(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                [(4.0, 0.0), (6.0, 1.0), (8.0, 0.0)]
                    .map(|(u, v)| Point2::new(u, v))
                    .to_vec(),
                None,
                false,
            )
            .unwrap(),
        )),
    );
    let mut open = test_lines(&sketch, &[("open", (0.0, 0.0), (4.0, 0.0))]);
    open.push(spline.clone());
    let profiles = profiles_of(&sketch, &open);
    assert!(profiles.is_empty());
    assert_eq!(profiles.unprofiled.len(), 2);

    let mut branched = test_lines(
        &sketch,
        &[
            ("bottom", (0.0, 0.0), (4.0, 0.0)),
            ("side", (4.0, 0.0), (0.0, 3.0)),
            ("left", (0.0, 3.0), (0.0, 0.0)),
        ],
    );
    branched.push(spline);
    let profiles = profiles_of(&sketch, &branched);
    assert_eq!(profiles.len() * 3 + profiles.unprofiled.len(), 4);
    assert!(profiles
        .unprofiled
        .iter()
        .any(|(id, _)| id.as_str() == "synthetic:test:id#tail"));
}
