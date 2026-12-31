// SPDX-License-Identifier: Apache-2.0
//! The side an extent-7 extrusion takes from its terminating plane.

use super::surface::{add_profile_members, Member, Shape};
use super::*;

fn assert_normal_sense(operation: &Operation, expected: Option<bool>) {
    let Operation::Extrude { profile_normal, .. } = operation else {
        panic!("not an extrusion")
    };
    assert_eq!(*profile_normal, expected);
}

fn reverse_boolean() -> Vec<PmDcFeatureProperty> {
    vec![test_property(
        4,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        },
    )]
}

const ASSUMED_SIDE: ExtentCase = ExtentCase {
    output: Output::Solid,
    operation: 3,
    extent: 7,
    symmetric: false,
    solid_input: SolidInput::None,
    plane_side_assumed: true,
    slot_count: 30,
    closed_spline: false,
};

#[test]
fn extent_to_plane_travels_towards_the_terminating_plane() {
    let ahead = extent_extrusion(7, false, &[(11, 40)], Vec::new()).expect("plane ahead");
    assert_normal_sense(&ahead, Some(false));
    let ahead_reversed = extent_extrusion(7, false, &[(11, 40)], reverse_boolean())
        .expect("plane ahead under a reverse Boolean");
    assert_normal_sense(&ahead_reversed, Some(false));
    let behind = extent_extrusion(7, false, &[(11, 42)], Vec::new()).expect("plane behind");
    assert_normal_sense(&behind, Some(true));
    let behind_reversed = extent_extrusion(7, false, &[(11, 42)], reverse_boolean())
        .expect("plane behind under a reverse Boolean");
    assert_normal_sense(&behind_reversed, Some(true));
}

#[test]
fn extent_to_plane_without_a_side_keeps_the_reverse_boolean() {
    let feature = build_extent_extrusion(
        ASSUMED_SIDE,
        &[(11, 43)],
        reverse_boolean(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, projected| {
            assert_normal_sense(
                projected.expect("plane through the profile origin"),
                Some(true),
            );
        },
    );
    assert!(feature.is_some());
}

#[test]
fn extent_to_plane_slanted_takes_its_side_from_the_profile_curves() {
    let towards = |start: f64, end: f64, plane_side_assumed: bool, reversed: bool| {
        let line = Member::profile(Shape::Line([0.0, start], [10.0, end]));
        let feature = build_extent_extrusion(
            ExtentCase {
                plane_side_assumed,
                ..ASSUMED_SIDE
            },
            &[(11, 44)],
            Vec::new(),
            IDENTITY_MATRIX,
            |index| add_profile_members(index, &[line], false),
            |_, _, _, projected| {
                assert_normal_sense(projected.expect("slanted plane"), Some(reversed));
            },
        );
        assert!(feature.is_some());
    };
    towards(0.0, 0.0, false, false);
    towards(-100.0, -100.0, false, true);
    towards(-100.0, 100.0, true, false);
}

#[test]
fn extent_to_plane_reads_the_side_from_the_direction_of_the_normal() {
    let skewed = extent_extrusion(7, false, &[(11, 45)], Vec::new()).expect("skewed axes");
    assert_normal_sense(&skewed, Some(true));
    let feature = build_extent_extrusion(
        ASSUMED_SIDE,
        &[(11, 46)],
        Vec::new(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, projected| {
            assert_normal_sense(projected.expect("slanted terminating plane"), Some(false));
        },
    );
    assert!(feature.is_some());
}

#[test]
fn a_travel_vector_with_roundoff_tilt_from_the_sketch_normal_states_its_normal_sense() {
    let (sin, cos) = 1.0e-7_f64.sin_cos();
    let tilted = [
        [cos, 0.0, sin, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-sin, 0.0, cos, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let forward = placed_extent_extrusion(
        1,
        false,
        &[(2, 66)],
        Vec::new(),
        tilted,
        |_| {},
        |_, _, _, _| {},
    )
    .expect("forward extrusion");
    assert_normal_sense(&forward, Some(false));
    let reversed = placed_extent_extrusion(
        1,
        false,
        &[(2, 66)],
        reverse_boolean(),
        tilted,
        |_| {},
        |_, _, _, _| {},
    )
    .expect("reversed extrusion");
    assert_normal_sense(&reversed, Some(true));
}

#[test]
fn plane_side_loss_is_not_emitted_when_extrusion_result_is_missing() {
    let mut losses = Vec::new();
    let feature = build_extent_extrusion(
        ASSUMED_SIDE,
        &[(11, 43)],
        reverse_boolean(),
        IDENTITY_MATRIX,
        |index| {
            index.properties.remove(&("generated", 7));
        },
        |source, label, index, _| {
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
                .expect("context");
            let projected =
                crate::feature::extrusion::project(&ctx, source, label, index, &mut losses);
            assert!(projected.is_none());
        },
    );
    assert!(feature.is_none());
    assert!(losses.iter().any(|note| note.code.local_code()
        == crate::loss::InventorLossCode::FeatureExtrusionOperandsNative.code()));
    assert!(
        !losses.iter().any(|note| note.code.local_code()
            == crate::loss::InventorLossCode::FeatureExtrusionPlaneSideAssumed.code()),
        "spurious plane-side loss: {losses:?}"
    );
}

#[test]
fn extent_to_slanted_plane_uses_selected_profile_curves_when_sketch_is_incomplete() {
    let check = |selected_y: [f64; 2],
                 expected_assumed: bool,
                 expected_normal: Option<bool>,
                 missing_selected: bool| {
        let selected = Member::profile(Shape::Line([0.0, selected_y[0]], [10.0, selected_y[1]]));
        let straddling = Member::profile(Shape::Line([0.0, -100.0], [10.0, 100.0]));
        let feature = build_extent_extrusion(
            ASSUMED_SIDE,
            &[(11, 44)],
            Vec::new(),
            IDENTITY_MATRIX,
            |index| {
                add_profile_members(index, &[selected, straddling], false);
                index.incomplete_sketches.insert(("generated", 0));
            },
            |source, label, index, projected| {
                assert!(projected.is_some());
                let mut operands = crate::feature::extrusion::indexed_operands(
                    source,
                    label,
                    index,
                    Output::Solid,
                )
                .expect("operands");
                assert!(operands.plane_side_assumed);
                let sketch_id = index
                    .neutral_entities
                    .values()
                    .next()
                    .expect("sketch entity")
                    .sketch
                    .clone();
                let entity_id = if missing_selected {
                    cadmpeg_ir::design::ids::SketchEntityId::mint(
                        "test:design:sketch-entity#absent",
                    )
                    .expect("id")
                } else {
                    index
                        .neutral_entities
                        .values()
                        .find(|entity| {
                            matches!(
                                entity.curve.planar,
                                Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Line {
                                    start,
                                    end,
                                }) if (start.get().v - selected_y[0]).abs() < 1e-6
                                    && (end.get().v - selected_y[1]).abs() < 1e-6
                            )
                        })
                        .expect("selected curve")
                        .id
                        .clone()
                };
                let profile = crate::feature::maps::ProfileRead::Regions {
                    sketch: sketch_id,
                    regions: vec![crate::feature::maps::RegionRead::Loops {
                        outer: vec![entity_id],
                        holes: Vec::new(),
                    }],
                };
                let assumed = crate::feature::extrusion::refine_plane_side(
                    source,
                    label,
                    &profile,
                    &operands.extent,
                    &mut operands.direction,
                    &mut operands.profile_normal,
                    index,
                );
                assert_eq!(assumed, expected_assumed);
                assert_eq!(operands.profile_normal, expected_normal);
            },
        );
        assert!(feature.is_some());
    };
    check([0.0, 0.0], false, Some(false), false);
    check([-100.0, -100.0], false, Some(true), false);
    check([-100.0, 100.0], true, Some(false), false);
    check([0.0, 0.0], true, Some(false), true);
}
