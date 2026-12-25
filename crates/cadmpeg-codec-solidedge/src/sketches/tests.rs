// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::units::FinitePoint2;

use crate::test_support::decode;
use crate::test_support::messages;
use crate::test_support::pattern_profile::feature_document;
use crate::test_support::standalone_profiles::protrusion_of_profiles;
use crate::test_support::{
    profile_2d_body, profile_body, profile_group, second_member_table, sketch_document,
    sketch_document_with_classes, Member2d, ProfileFrame, SKETCH_CLASSES,
};

mod elliptical_arc;

/// Agreement of a computed millimetre coordinate with the hand-computed one.
const EPS_MM: f64 = 1e-9;
/// The profile group's set object.
const SET: u32 = 100;
/// The extrusion function, whose profile identifier stands 72 bytes after the
/// function name.
const EXTRUDE: &str = "JMProtrusionFunction";

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn with_members(frame: &ProfileFrame, members: &[Member2d]) -> DecodeResult {
    decode(sketch_document(
        EXTRUDE,
        72,
        SET + 1,
        vec![profile_group(SET, frame, 1, 200, members)],
    ))
}

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn frame_of(result: &DecodeResult) -> FrameValue {
    let sketch = &result.ir().design.sketches[0];
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("a sketch of this decoder is placed");
    };
    plane.resolved.clone().unwrap()
}

fn curves(result: &DecodeResult) -> Vec<PlanarCurve> {
    result
        .ir()
        .design
        .sketch_entities
        .iter()
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) => curve.clone(),
            EntityDefinition::Defined { .. } => panic!("an entity of this decoder is free"),
        })
        .collect()
}

/// The model point (millimetres) of a sketch point on `frame`: origin + u·x +
/// v·y.
fn model(frame: &FrameValue, point: FinitePoint2) -> [f64; 3] {
    let at = point.get();
    let origin = frame.origin.get();
    let (x, y) = (Vector3::from(frame.x_axis), Vector3::from(frame.y_axis));
    [
        origin.x + at.u * x.x + at.v * y.x,
        origin.y + at.u * x.y + at.v * y.y,
        origin.z + at.u * x.z + at.v * y.z,
    ]
}

fn assert_near(found: [f64; 3], expected: [f64; 3]) {
    for (a, b) in found.into_iter().zip(expected) {
        assert!((a - b).abs() <= EPS_MM, "{found:?} != {expected:?}");
    }
}

fn line_ends(frame: &FrameValue, curve: &PlanarCurve) -> [[f64; 3]; 2] {
    let PlanarCurve::Line { start, end } = curve else {
        panic!("expected a line, found {curve:?}");
    };
    [model(frame, *start), model(frame, *end)]
}

#[test]
fn rectangle_of_four_lines_on_the_xy_frame() {
    // A 40 mm by 20 mm rectangle, stored in metres.
    let result = with_members(
        &XY,
        &[
            Member2d::Line([0.0, 0.0, 0.04, 0.0]),
            Member2d::Line([0.04, 0.0, 0.04, 0.02]),
            Member2d::Line([0.04, 0.02, 0.0, 0.02]),
            Member2d::Line([0.0, 0.02, 0.0, 0.0]),
        ],
    );
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 1);
    assert_eq!(
        design.sketches[0].owner.as_str(),
        "solidedge:model:feature#10"
    );
    assert_eq!(design.sketches[0].id.as_str(), "solidedge:model:sketch#101");
    assert_eq!(design.sketch_entities.len(), 4);
    let frame = frame_of(&result);
    let found = curves(&result)
        .iter()
        .map(|curve| line_ends(&frame, curve))
        .collect::<Vec<_>>();
    let expected = [
        [[0.0, 0.0, 0.0], [40.0, 0.0, 0.0]],
        [[40.0, 0.0, 0.0], [40.0, 20.0, 0.0]],
        [[40.0, 20.0, 0.0], [0.0, 20.0, 0.0]],
        [[0.0, 20.0, 0.0], [0.0, 0.0, 0.0]],
    ];
    for (line, wanted) in found.into_iter().zip(expected) {
        assert_near(line[0], wanted[0]);
        assert_near(line[1], wanted[1]);
    }
    assert!(!codes(&result)
        .iter()
        .any(|code| code.starts_with("sketch.")));
}

#[test]
fn circle_maps_through_a_raised_frame() {
    let raised = ProfileFrame {
        origin: [0.0, 0.0, 0.01],
        ..XY
    };
    let result = with_members(&raised, &[Member2d::Circle([0.012, 0.007, 0.005])]);
    let frame = frame_of(&result);
    let origin = frame.origin.get();
    assert_near([origin.x, origin.y, origin.z], [0.0, 0.0, 10.0]);
    let [PlanarCurve::Circle { center, radius }] = curves(&result)[..] else {
        panic!("expected one circle");
    };
    assert_near(model(&frame, center), [12.0, 7.0, 10.0]);
    assert!((radius.get() - 5.0).abs() <= EPS_MM);
}

#[test]
fn arc_ends_map_to_model_space() {
    let result = with_members(&XY, &[Member2d::Arc([0.034, 0.024, 0.006, 0.0, FRAC_PI_2])]);
    let frame = frame_of(&result);
    let [PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    }] = curves(&result)[..]
    else {
        panic!("expected one arc");
    };
    assert!(start.get().abs() <= EPS_MM);
    assert!((end.get() - FRAC_PI_2).abs() <= EPS_MM);
    let r = radius.get();
    let at = |angle: f64| {
        FinitePoint2::new(Point2 {
            u: center.get().u + r * angle.cos(),
            v: center.get().v + r * angle.sin(),
        })
        .unwrap()
    };
    assert_near(model(&frame, at(start.get())), [40.0, 24.0, 0.0]);
    assert_near(model(&frame, at(end.get())), [34.0, 30.0, 0.0]);
}

#[test]
fn front_plane_frame_places_local_y_on_model_z() {
    let front = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, -1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    // Local (5, 20) mm lies at model (5, 0, 20) mm.
    let result = with_members(&front, &[Member2d::Line([0.005, 0.02, 0.01, 0.03])]);
    let frame = frame_of(&result);
    let found = line_ends(&frame, &curves(&result)[0]);
    assert_near(found[0], [5.0, 0.0, 20.0]);
    assert_near(found[1], [10.0, 0.0, 30.0]);
}

#[test]
fn hole_function_stores_its_profile_68_bytes_after_the_name() {
    let result = decode(sketch_document(
        "JMHoleFunction",
        68,
        SET + 1,
        vec![profile_group(
            SET,
            &XY,
            1,
            200,
            &[Member2d::Circle([0.0, 0.0, 0.002])],
        )],
    ));
    assert_eq!(result.ir().design.sketches.len(), 1);
}

#[test]
fn unresolved_feature_keeps_its_family_and_names_its_profile() {
    let result = decode(sketch_document(
        "JMHoleFunction",
        68,
        SET + 1,
        vec![profile_group(
            SET,
            &XY,
            1,
            200,
            &[Member2d::Circle([0.0, 0.0, 0.002])],
        )],
    ));
    let design = &result.ir().design;
    let sketch = &design.sketches[0];
    let feature = design
        .features
        .iter()
        .find(|feature| feature.id == sketch.owner)
        .unwrap();
    let FeatureOperation::Unresolved {
        family,
        native_options,
        ..
    } = &feature.definition.operation
    else {
        panic!("{:?}", feature.definition.operation);
    };
    assert_eq!(*family, OperationFamily::Hole);
    assert!(native_options
        .keys()
        .any(|key| key.as_str() == "solidedge:profile"));
}

#[test]
fn profile_identifier_naming_a_plane_is_unread() {
    // Object 1 is a base reference plane.
    let result = decode(sketch_document(EXTRUDE, 72, 1, Vec::new()));
    assert!(result.ir().design.sketches.is_empty());
    assert!(result.ir().design.sketch_entities.is_empty());
    let found = messages(&result, "sketch.unread");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("0x1 "), "{found:?}");
}

#[test]
fn pattern_profile_is_unread() {
    // Object 300 is a pattern profile.
    let result = decode(sketch_document(EXTRUDE, 72, 300, Vec::new()));
    assert!(result.ir().design.sketches.is_empty());
    let found = messages(&result, "sketch.unread");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("0x12c"), "{found:?}");
}

#[test]
fn frame_that_is_not_orthonormal_is_unread() {
    let skew = ProfileFrame {
        x_axis: [1.0, 0.0, 0.5],
        ..XY
    };
    let result = with_members(&skew, &[Member2d::Line([0.0, 0.0, 0.01, 0.0])]);
    assert!(result.ir().design.sketches.is_empty());
    let found = messages(&result, "sketch.unread");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("0x65"), "{found:?}");
}

#[test]
fn constraints_and_keypoints_are_counted_as_unread_relations() {
    let result = with_members(
        &XY,
        &[
            Member2d::Line([0.0, 0.0, 0.01, 0.0]),
            Member2d::Keypoint,
            Member2d::Constraint,
            Member2d::Constraint,
        ],
    );
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
    let found = messages(&result, "sketch.relations-unread");
    assert_eq!(found.len(), 2);
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("1 ") && m.contains("CLSID_JKeyPoint2d")),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("2 ") && m.contains("CLSID_JConstraint2d")),
        "{found:?}"
    );
}

#[test]
fn member_that_names_no_object_is_skipped() {
    let result = with_members(
        &XY,
        &[Member2d::Line([0.0, 0.0, 0.01, 0.0]), Member2d::None],
    );
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
    assert!(messages(&result, "sketch.unread").is_empty());
    assert!(messages(&result, "sketch.relations-unread").is_empty());
}

#[test]
fn a_member_listed_twice_states_one_curve() {
    let result = with_members(
        &XY,
        &[Member2d::Line([0.0, 0.0, 0.01, 0.0]), Member2d::Repeat(0)],
    );
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn a_member_list_that_is_not_the_next_object_is_read() {
    const LIST: u32 = 900;
    let mut group = profile_group(SET, &XY, 1, 200, &[Member2d::Line([0.0, 0.0, 0.01, 0.0])]);
    for object in &mut group {
        if object.id == SET + 1 {
            object.body = profile_body(&XY, LIST, 1);
        } else if object.id == SET + 2 {
            object.id = LIST;
        }
    }
    let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]));
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
    assert!(messages(&result, "sketch.unread").is_empty());
}

const POLES: [[f64; 2]; 5] = [
    [0.0, 0.0],
    [0.01, 0.02],
    [0.02, -0.02],
    [0.03, 0.02],
    [0.04, 0.0],
];

fn spline_profile(knots: &'static [(u32, f64)]) -> DecodeResult {
    decode(sketch_document(
        EXTRUDE,
        72,
        SET + 1,
        vec![profile_group(
            SET,
            &XY,
            1,
            200,
            &[
                Member2d::Spline(&POLES, knots),
                Member2d::Line([0.04, 0.0, 0.0, 0.0]),
            ],
        )],
    ))
}

#[test]
fn a_spline_member_states_its_poles_and_knots() {
    let result = spline_profile(&[(4, 0.0), (1, 0.25), (4, 1.0)]);
    assert!(messages(&result, "sketch.unread").is_empty());
    let entities = &result.ir().design.sketch_entities;
    assert_eq!(entities.len(), 2);
    let spline = entities
        .iter()
        .find_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Nurbs(curve)) => Some(curve),
            _ => None,
        })
        .unwrap();
    assert_eq!(spline.degree(), 3);
    for (read, stored) in spline.control_points().iter().zip(POLES) {
        assert!((read.get().u - stored[0] * 1000.0).abs() < EPS_MM);
        assert!((read.get().v - stored[1] * 1000.0).abs() < EPS_MM);
    }
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(!report
        .findings
        .iter()
        .any(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error));
}

#[test]
fn a_spline_with_knots_that_do_not_fit_its_poles_is_unread() {
    let knots: [&'static [(u32, f64)]; 4] = [
        &[(4, 0.0), (2, 0.25), (4, 1.0)],
        &[(4, 0.0), (1, 1.5), (4, 1.0)],
        &[(4, 0.0), (0, 0.25), (5, 1.0)],
        &[],
    ];
    for knots in knots {
        let result = spline_profile(knots);
        assert_eq!(messages(&result, "sketch.unread").len(), 1);
        assert_eq!(result.ir().design.sketches.len(), 1);
        assert_eq!(result.ir().design.sketch_entities.len(), 1);
    }
}

#[test]
fn a_spline_with_two_equal_knot_values_is_unread() {
    let result = spline_profile(&[(4, 0.0), (1, 0.25), (4, 0.25)]);
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
    assert!(!result
        .ir()
        .design
        .sketch_entities
        .iter()
        .any(|entity| matches!(
            &entity.definition,
            EntityDefinition::Free(PlanarCurve::Nurbs(_))
        )));
}

#[test]
fn a_truncated_spline_is_unread() {
    let mut group = profile_group(
        SET,
        &XY,
        1,
        200,
        &[
            Member2d::Spline(&POLES, &[(4, 0.0), (1, 0.25), (4, 1.0)]),
            Member2d::Line([0.04, 0.0, 0.0, 0.0]),
        ],
    );
    let spline = group.iter_mut().find(|object| object.form == 14).unwrap();
    spline.body.truncate(60);
    let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]));
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
}

#[test]
fn a_single_table_profile_reads_its_first_table_with_assumption_loss() {
    let mut bad_marker = profile_2d_body(&[200, 201, 202]);
    bad_marker.extend(second_member_table(&[200], 0));
    let mut bad_class = profile_2d_body(&[200, 201, 202]);
    let mut table = second_member_table(&[200], 1);
    table[1] ^= 0xff;
    bad_class.extend(table);
    let mut short_entries = profile_2d_body(&[200, 201, 202]);
    short_entries.extend(second_member_table(&[200, 201, 202], 1));
    short_entries.pop();
    for list_body in [
        profile_2d_body(&[200, 201, 202]),
        bad_marker,
        bad_class,
        short_entries,
    ] {
        let mut group = profile_group(SET, &XY, 1, 200, &TRIANGLE[..3]);
        group
            .iter_mut()
            .find(|object| object.id == SET + 2)
            .unwrap()
            .body = list_body;
        let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]));
        assert_eq!(result.ir().design.sketches.len(), 1);
        assert_eq!(curves(&result).len(), 3);
        assert!(messages(&result, "sketch.unread").is_empty());
        let assumed = messages(&result, CURRENT);
        assert_eq!(assumed.len(), 1);
        assert!(
            assumed[0].contains("first member table is assumed"),
            "{}",
            assumed[0]
        );
    }
}

#[test]
fn a_single_table_profile_skips_sentinels_and_keeps_missing_id_rules() {
    let mut group = profile_group(
        SET,
        &XY,
        1,
        200,
        &[Member2d::Line([0.0, 0.0, 0.01, 0.0]), Member2d::Deleted],
    );
    group
        .iter_mut()
        .find(|object| object.id == SET + 2)
        .unwrap()
        .body = profile_2d_body(&[200, 0xFFFF_FFFD, 0xFFFF_FFFE, 0xFFFF_FFFF, 201, 999]);
    let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]));
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert_eq!(curves(&result).len(), 1);
    assert_eq!(messages(&result, CURRENT).len(), 1);
    assert_eq!(messages(&result, "sketch.deleted-member-assumed").len(), 1);
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert!(messages(&result, "sketch.unread")[0].contains("1 curve member(s)"));
    assert!(messages(&result, SHARED_LINK).is_empty());
}

#[test]
fn a_deleted_member_is_not_an_unread_curve() {
    let result = decode(sketch_document(
        EXTRUDE,
        72,
        SET + 1,
        vec![profile_group(
            SET,
            &XY,
            1,
            200,
            &[Member2d::Line([0.0, 0.0, 0.01, 0.0]), Member2d::Deleted],
        )],
    ));
    assert!(messages(&result, "sketch.unread").is_empty());
    assert_eq!(messages(&result, "sketch.deleted-member-assumed").len(), 1);
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
}

#[test]
fn a_member_that_is_neither_held_nor_free_is_unread() {
    let mut group = profile_group(
        SET,
        &XY,
        1,
        200,
        &[
            Member2d::Line([0.0, 0.0, 0.01, 0.0]),
            Member2d::Line([0.01, 0.0, 0.0, 0.0]),
        ],
    );
    group.retain(|object| object.id != 201);
    let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]));
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert!(messages(&result, "sketch.deleted-member-assumed").is_empty());
}

#[test]
fn a_polynomial_spline_reading_charges_its_assumption() {
    let result = spline_profile(&[(4, 0.0), (1, 0.25), (4, 1.0)]);
    let losses = messages(&result, "sketch.polynomial-assumed");
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("read as polynomial"));
    assert_eq!(result.ir().design.sketch_entities.len(), 2);
}

#[test]
fn an_unread_spline_leaves_the_feature_members_unstated() {
    let result = spline_profile(&[(4, 0.0), (2, 0.25), (4, 1.0)]);
    let owner = &result.ir().design.sketches[0].owner;
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| &f.id == owner)
        .unwrap();
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
}

#[test]
fn spline_builder_uses_the_record_layout() {
    use crate::layout::{bsp_curve_2d, object_frame};
    use cadmpeg_core::decode::View;

    let group = profile_group(
        SET,
        &XY,
        1,
        200,
        &[Member2d::Spline(&POLES, &[(4, 0.0), (1, 0.25), (4, 1.0)])],
    );
    let body = &group.iter().find(|object| object.form == 14).unwrap().body;
    assert_eq!(
        View::u32_le_at(body, bsp_curve_2d::POLE_COUNT - object_frame::LEN),
        Some(5)
    );
    assert_eq!(
        View::f64_le_at(body, bsp_curve_2d::FIRST_POLE_X - object_frame::LEN),
        Some(0.0)
    );
}

#[test]
fn legacy_profile_and_curve_classes_keep_the_documented_frame() {
    use crate::test_support::{Slot, Slots};
    let members = [
        Member2d::Line([0.0, 0.0, 0.01, 0.0]),
        Member2d::Circle([0.0, 0.0, 0.005]),
        Member2d::Arc([0.0, 0.0, 0.004, 0.0, FRAC_PI_2]),
    ];
    let result = decode(crate::test_support::legacy::extent_document(
        EXTRUDE,
        &XY,
        &members,
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(2.0),
            third: Slot::Double(0.003),
            angle: Slot::Empty,
        },
    ));
    assert_eq!(result.ir().design.sketches.len(), 1);
    let frame = frame_of(&result);
    let curves = curves(&result);
    assert_eq!(curves.len(), 3);
    let ends = line_ends(&frame, &curves[0]);
    assert_near(ends[0], [0.0, 0.0, 0.0]);
    assert_near(ends[1], [10.0, 0.0, 0.0]);
    assert!(matches!(curves[1], PlanarCurve::Circle { .. }));
    assert!(matches!(curves[2], PlanarCurve::Arc { .. }));
    assert!(!codes(&result).contains(&"sketch.unread".to_owned()));
    assert!(codes(&result).contains(&"feature.legacy-operands-assumed".to_owned()));
}

fn extended_profile(current_reference: bool) -> DecodeResult {
    use crate::test_support::{Slot, Slots};
    decode(crate::test_support::legacy::extended_extent_document(
        EXTRUDE,
        &XY,
        &[Member2d::Circle([0.0, 0.0, 0.005])],
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(2.0),
            third: Slot::Double(0.003),
            angle: Slot::Empty,
        },
        current_reference,
    ))
}

#[test]
fn extended_profile_reads_its_members_and_retains_its_plane_reference() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;
    let result = extended_profile(false);
    assert_eq!(curves(&result).len(), 1);
    assert!(matches!(curves(&result)[0], PlanarCurve::Circle { .. }));
    let key = cadmpeg_ir::design::names::CodecName::new(
        &cadmpeg_ir::codec_id!("solidedge"),
        "profile-plane-object",
    )
    .unwrap();
    assert_eq!(
        result.ir().design.sketches[0].native_options.get(&key),
        Some(&NativeOption::Integer(Dimension::Literal(1)))
    );
    assert!(messages(&result, "feature.legacy-operands-assumed")
        .iter()
        .any(|message| message.contains("extended profile fields")));
    assert!(!codes(&result).contains(&"sketch.unread".to_owned()));
}

#[test]
fn current_profile_members_take_precedence_over_an_extended_reference() {
    let result = extended_profile(true);
    assert_eq!(curves(&result).len(), 1);
    assert!(result.ir().design.sketches[0].native_options.is_empty());
    assert!(!messages(&result, "feature.legacy-operands-assumed")
        .iter()
        .any(|message| message.contains("extended profile fields")));
}

#[test]
fn extended_profile_requires_its_plane_markers() {
    use crate::test_support::{Slot, Slots};
    let result = decode(
        crate::test_support::legacy::invalid_extended_extent_document(
            EXTRUDE,
            &XY,
            &[Member2d::Circle([0.0, 0.0, 0.005])],
            Slots {
                kind: Slot::Double(13.0),
                side: Slot::Double(2.0),
                third: Slot::Double(0.003),
                angle: Slot::Empty,
            },
        ),
    );
    assert!(result.ir().design.sketches.is_empty());
    assert!(codes(&result).contains(&"sketch.unread".to_owned()));
}

#[test]
fn extended_profile_preserves_a_translated_frame() {
    use crate::test_support::{Slot, Slots};
    let frame = ProfileFrame {
        origin: [0.001, 0.002, 0.003],
        normal: [0.0, -1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let result = decode(crate::test_support::legacy::extended_extent_document(
        EXTRUDE,
        &frame,
        &[Member2d::Line([0.0, 0.0, 0.01, 0.02])],
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(2.0),
            third: Slot::Double(0.003),
            angle: Slot::Empty,
        },
        false,
    ));
    let curves = curves(&result);
    let ends = line_ends(&frame_of(&result), &curves[0]);
    assert_near(ends[0], [1.0, 2.0, 3.0]);
    assert_near(ends[1], [11.0, 2.0, 23.0]);
}

#[test]
fn each_older_operand_class_reports_its_assumed_layout_without_older_parts() {
    let line = [Member2d::Line([0.0, 0.0, 0.01, 0.0])];
    let read = |classes: &[&str]| {
        decode(sketch_document_with_classes(
            EXTRUDE,
            72,
            SET + 1,
            vec![profile_group(SET, &XY, 1, 200, &line)],
            classes,
        ))
    };
    let assumed = "feature.legacy-operands-assumed".to_owned();
    let current = read(&SKETCH_CLASSES);
    assert!(!codes(&current).contains(&assumed));
    for (name, older) in [
        ("CLSID_JProfile", "Profile Object"),
        ("CLSID_JProfile2d", "Profile2d Object"),
        ("CLSID_JLine2d", "Line Object"),
    ] {
        let classes = SKETCH_CLASSES.map(|class| if class == name { older } else { class });
        let result = read(&classes);
        assert_eq!(result.ir().design.sketches.len(), 1, "{older}");
        assert_eq!(curves(&result).len(), 1, "{older}");
        assert_eq!(
            codes(&result)
                .iter()
                .filter(|code| **code == assumed)
                .count(),
            1,
            "{older}"
        );
    }
    // A declaration that no object uses assumes no layout.
    let classes = SKETCH_CLASSES.map(|class| {
        if class == "CLSID_JCircle2d" {
            "Circle Object"
        } else {
            class
        }
    });
    assert!(!codes(&read(&classes)).contains(&assumed));
}

#[test]
fn an_arc_runs_in_its_stored_direction() {
    const VALUES: [f64; 5] = [0.034, 0.024, 0.006, 0.25, 2.0];
    for (direction, ends, assumed) in [
        (1, [0.25, 2.0], 0),
        (0, [2.0 - TAU, 0.25], 0),
        (2, [0.25, 2.0], 1),
    ] {
        let result = with_members(&XY, &[Member2d::DirectedArc(VALUES, direction)]);
        let [PlanarCurve::Arc { start, end, .. }] = curves(&result)[..] else {
            panic!("expected one arc");
        };
        assert!((start.get() - ends[0]).abs() <= EPS_MM);
        assert!((end.get() - ends[1]).abs() <= EPS_MM);
        assert_eq!(
            messages(&result, "sketch.arc-direction-assumed").len(),
            assumed
        );
    }
}

#[test]
fn an_arc_through_angle_zero_starts_below_its_end() {
    // Both members run the short way between the angles 6 and 0.25 radians.
    for (values, direction) in [
        ([0.034, 0.024, 0.006, 6.0, 0.25], 1),
        ([0.034, 0.024, 0.006, 0.25, 6.0], 0),
    ] {
        let result = with_members(&XY, &[Member2d::DirectedArc(values, direction)]);
        let [PlanarCurve::Arc { start, end, .. }] = curves(&result)[..] else {
            panic!("expected one arc");
        };
        assert!((start.get() - (6.0 - TAU)).abs() <= EPS_MM);
        assert!((end.get() - 0.25).abs() <= EPS_MM);
    }
}

/// The decoded profile whose member tables are `first` and `second`. The
/// objects of `members` have the identifiers 200 and up.
fn with_tables(members: &[Member2d], first: &[u32], second: &[u32]) -> DecodeResult {
    with_marked_tables(members, first, second, 1)
}

fn with_marked_tables(
    members: &[Member2d],
    first: &[u32],
    second: &[u32],
    marker: u8,
) -> DecodeResult {
    let mut group = profile_group(SET, &XY, 1, 200, members);
    let list = group
        .iter_mut()
        .find(|object| object.id == SET + 2)
        .unwrap();
    list.body = profile_2d_body(first);
    list.body.extend(second_member_table(second, marker));
    decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]))
}

/// Two sides of a triangle, its third side, and a deleted object: the
/// identifiers 200 to 203.
const TRIANGLE: [Member2d; 4] = [
    Member2d::Line([0.0, 0.0, 0.01, 0.0]),
    Member2d::Line([0.01, 0.0, 0.0, 0.01]),
    Member2d::Line([0.0, 0.01, 0.0, 0.0]),
    Member2d::Deleted,
];
const CURRENT: &str = "sketch.current-member-assumed";
const RELATIONS: &str = "sketch.relations-unread";

#[test]
fn the_second_table_is_the_current_member_list() {
    // Two equal tables emit each curve once without any loss.
    let equal = with_tables(&TRIANGLE, &[200, 201, 202], &[200, 201, 202]);
    assert_eq!(curves(&equal).len(), 3);
    assert!(messages(&equal, CURRENT).is_empty());

    // Stale first-table entries (deleted, absent, non-profile) are ignored when
    // table 2 names the current curves.
    for stale in [203, 999, SET] {
        let result = with_tables(&TRIANGLE, &[200, stale, 202], &[200, 201, 202]);
        assert_eq!(curves(&result).len(), 3);
        assert!(messages(&result, CURRENT).is_empty());
        for code in ["sketch.unread", "sketch.deleted-member-assumed"] {
            assert!(messages(&result, code).is_empty());
        }
    }
}

#[test]
fn two_different_tables_emit_only_second_table_curves() {
    let mut members = TRIANGLE;
    members[3] = Member2d::Line([0.0, 0.0, 0.05, 0.0]);
    let result = with_tables(&members, &[200, 201, 202], &[203, 201, 202]);
    let mut keys: Vec<_> = stated(&result).into_iter().map(|(id, _, _)| id).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["201", "202", "203"]);
    assert!(messages(&result, CURRENT).is_empty());
    assert!(messages(&result, "sketch.unread").is_empty());
}

#[test]
fn member_only_in_table_one_is_omitted_and_table_three_dim_stays_relation() {
    let mut members = TRIANGLE[..3].to_vec();
    members.push(Member2d::Constraint);
    let mut full = profile_group(SET, &XY, 1, 200, &members);
    let flist = full.iter_mut().find(|object| object.id == SET + 2).unwrap();
    flist.body = profile_2d_body(&[200, 201, 202, 203]);
    flist.body.extend(second_member_table(&[200, 201], 1));
    flist.body.extend_from_slice(&1_u32.to_le_bytes());
    flist.body.extend_from_slice(&203_u32.to_le_bytes());
    flist.body.extend_from_slice(&0_u32.to_le_bytes());
    flist.body.extend_from_slice(&[
        0x01, 0x00, 0x00, 0x00, 0x40, 0x11, 0x7d, 0xba, 0x44, 0x76, 0x1b, 0x10, 0xac, 0x07, 0x08,
        0x00, 0x36, 0x01, 0xb1, 0x4e,
    ]);
    let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![full]));
    assert_eq!(curves(&result).len(), 2);
    assert!(messages(&result, RELATIONS)[0].starts_with("1 profile member(s)"));
}

#[test]
fn member_only_in_table_two_is_emitted_even_when_longer_than_table_one() {
    let result = with_tables(&TRIANGLE, &[200, 201], &[200, 201, 202]);
    assert_eq!(curves(&result).len(), 3);
    assert!(messages(&result, CURRENT).is_empty());
}

#[test]
fn an_arc_of_the_second_table_is_stated() {
    let members = [
        Member2d::Line([0.0, 0.0, 0.01, 0.0]),
        Member2d::Arc([0.0, 0.0, 0.01, 0.0, FRAC_PI_2]),
        Member2d::Line([0.0, 0.01, 0.0, 0.0]),
    ];
    let result = with_tables(&members, &[200, 999, 202], &[200, 201, 202]);
    assert!(curves(&result)
        .iter()
        .any(|curve| matches!(curve, PlanarCurve::Arc { .. })));
}

#[test]
fn a_null_entry_sets_centerline_and_infers_construction_without_role_word() {
    let closing = with_tables(&TRIANGLE, &[200, 201, u32::MAX], &[200, 201, 202]);
    let closing_line = closing
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with("#202"))
        .unwrap();
    assert_eq!(closing_line.centerline, Some(true));
    assert_eq!(closing_line.construction, None);
    assert_eq!(messages(&closing, CURRENT).len(), 1);

    let mut apart = TRIANGLE;
    apart[2] = Member2d::Line([-0.01, 0.01, -0.01, 0.0]);
    let result = with_tables(&apart, &[200, 201, u32::MAX], &[200, 201, 202]);
    let open_line = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with("#202"))
        .unwrap();
    assert_eq!(open_line.centerline, Some(true));
    assert_eq!(open_line.construction, Some(true));
    assert_eq!(messages(&result, CURRENT).len(), 1);
}

#[test]
fn curve_role_word_sets_construction_and_centerline_without_loss() {
    let members = [
        TRIANGLE[0],
        TRIANGLE[1],
        TRIANGLE[2],
        Member2d::Circle([0.0, 0.0, 0.005]),
        Member2d::Arc([0.0, 0.0, 0.005, 0.0, FRAC_PI_2]),
    ];
    let mut group = profile_group(SET, &XY, 1, 200, &members);
    for (id, flag) in [
        (201_u32, 0x8000_0016_u32),
        (202_u32, 0x8000_0018_u32),
        (204_u32, 0x8000_0016_u32),
    ] {
        let obj = group.iter_mut().find(|object| object.id == id).unwrap();
        obj.body.extend_from_slice(&flag.to_le_bytes());
    }
    // A 55-byte circle stores its role word at object offset 51 after 17 bytes
    // following the radius.
    let circle = group.iter_mut().find(|object| object.id == 203).unwrap();
    circle.body.resize(51 - 8, 0);
    circle
        .body
        .extend_from_slice(&0x8000_0016_u32.to_le_bytes());
    let list = group
        .iter_mut()
        .find(|object| object.id == SET + 2)
        .unwrap();
    list.body = profile_2d_body(&[200, 0xFFFF_FFFD, u32::MAX, 0xFFFF_FFFD, 0xFFFF_FFFD]);
    list.body
        .extend(second_member_table(&[200, 201, 202, 203, 204], 1));
    let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]));
    let find = |suffix: &str| {
        result
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str().ends_with(suffix))
            .unwrap()
    };
    assert_eq!(find("#200").construction, None);
    assert_eq!(find("#201").construction, Some(true));
    assert_eq!(find("#201").centerline, None);
    assert_eq!(find("#202").construction, Some(true));
    assert_eq!(find("#202").centerline, Some(true));
    assert_eq!(find("#203").construction, Some(true));
    assert_eq!(find("#203").centerline, None);
    assert_eq!(find("#204").construction, Some(true));
    assert_eq!(find("#204").centerline, None);
    assert!(messages(&result, CURRENT).is_empty());

    // A construction-flagged line paired with 0xFFFF_FFFF is also a centerline.
    let mut axis_group = profile_group(SET, &XY, 1, 200, &TRIANGLE[..2]);
    axis_group
        .iter_mut()
        .find(|object| object.id == 201)
        .unwrap()
        .body
        .extend_from_slice(&0x8000_0016_u32.to_le_bytes());
    let axis_list = axis_group
        .iter_mut()
        .find(|object| object.id == SET + 2)
        .unwrap();
    axis_list.body = profile_2d_body(&[200, u32::MAX]);
    axis_list.body.extend(second_member_table(&[200, 201], 1));
    let axis_result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![axis_group]));
    let axis = axis_result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with("#201"))
        .unwrap();
    assert_eq!(axis.construction, Some(true));
    assert_eq!(axis.centerline, Some(true));
    assert!(messages(&axis_result, CURRENT).is_empty());
}

#[test]
fn a_curve_of_the_second_table_that_another_sketch_states_is_a_copy() {
    let mut objects = profile_group(SET, &XY, 1, 200, &TRIANGLE[..1]);
    let list = objects
        .iter_mut()
        .find(|object| object.id == SET + 2)
        .unwrap();
    list.body = profile_2d_body(&[200, 999]);
    list.body.extend(second_member_table(&[200, 1200], 1));
    objects.extend(profile_group(1100, &XY, 1, 1200, &TRIANGLE[1..3]));
    let result = decode(feature_document(
        EXTRUDE,
        &[(72, SET + 1), (92, 1101)],
        objects,
    ));
    assert_eq!(
        pairs(&stated(&result)),
        [
            ("101-1200", "101"),
            ("1101-1200", "1101"),
            ("1201", "1101"),
            ("200", "101"),
        ]
    );
    assert!(messages(&result, CURRENT).is_empty());
    assert_eq!(messages(&result, SHARED_LINK).len(), 1);
}

#[test]
fn a_first_table_source_curve_link_is_reported() {
    let mut objects = profile_group(SET, &XY, 1, 200, &TRIANGLE[..2]);
    let mut second = profile_group(1100, &XY, 1, 1200, &TRIANGLE[..2]);
    let list = second.iter_mut().find(|object| object.id == 1102).unwrap();
    list.body = profile_2d_body(&[200, 1201]);
    list.body.extend(second_member_table(&[1200, 1201], 1));
    objects.extend(second);
    let result = decode(feature_document(
        EXTRUDE,
        &[(72, SET + 1), (92, 1101)],
        objects,
    ));
    let link = messages(&result, SHARED_LINK);
    assert_eq!(link.len(), 1);
    assert!(link[0].starts_with("1 source curve object(s)"));
}

#[test]
fn an_assumed_empty_first_entry_marks_its_second_table_curve_construction() {
    let result = with_tables(&TRIANGLE, &[200, 201, 0xFFFF_FFFD], &[200, 201, 202]);
    assert_eq!(curves(&result).len(), 3);
    let line = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with("#202"))
        .unwrap();
    assert_eq!(line.construction, Some(true));
    assert!(messages(&result, CURRENT).is_empty());
}

#[test]
fn an_invalid_second_table_marker_reads_the_first_table_with_assumption_loss() {
    let first = [200, 202, 203];
    let result = with_marked_tables(&TRIANGLE, &first, &[200, 202, 201], 0);
    assert_eq!(result.ir().design.sketches.len(), 1);
    let mut keys: Vec<_> = stated(&result).into_iter().map(|(id, _, _)| id).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["200", "202"]);
    assert!(messages(&result, "sketch.unread").is_empty());
    assert_eq!(messages(&result, "sketch.deleted-member-assumed").len(), 1);
    assert_eq!(messages(&result, CURRENT).len(), 1);
}

/// The profile group whose profile is object 111 and whose own members start at
/// object 210.
fn second_group(members: &[Member2d]) -> Vec<crate::test_support::Object> {
    profile_group(110, &XY, 1, 210, members)
}

const SHARED_LINK: &str = "sketch.shared-curve-link-not-transferred";

/// The key, sketch and curve of each stated sketch entity.
fn stated(result: &DecodeResult) -> Vec<(String, String, PlanarCurve)> {
    let key = |id: &str| id.rsplit('#').next().unwrap().to_owned();
    let design = &result.ir().design;
    design
        .sketch_entities
        .iter()
        .zip(curves(result))
        .map(|(entity, curve)| (key(entity.id.as_str()), key(entity.sketch.as_str()), curve))
        .collect()
}

fn pairs(stated: &[(String, String, PlanarCurve)]) -> Vec<(&str, &str)> {
    let mut pairs: Vec<_> = stated
        .iter()
        .map(|(id, sketch, _)| (id.as_str(), sketch.as_str()))
        .collect();
    pairs.sort_unstable();
    pairs
}

#[test]
fn two_profiles_that_share_a_line_both_state_it() {
    let result = decode(protrusion_of_profiles(
        None,
        &[SET + 1, 111],
        vec![
            profile_group(
                SET,
                &XY,
                1,
                200,
                &[
                    Member2d::Line([0.0, 0.0, 0.04, 0.0]),
                    Member2d::Line([0.04, 0.0, 0.0, 0.02]),
                ],
            ),
            second_group(&[
                Member2d::Shared(200),
                Member2d::Line([0.04, 0.0, 0.0, -0.02]),
            ]),
        ],
        &SKETCH_CLASSES,
    ));
    let stated = stated(&result);
    assert_eq!(
        pairs(&stated),
        [
            ("101-200", "101"),
            ("111-200", "111"),
            ("201", "101"),
            ("211", "111"),
        ]
    );
    let frame = frame_of(&result);
    for (id, _, curve) in &stated {
        if id.ends_with("-200") {
            let ends = line_ends(&frame, curve);
            assert_near(ends[0], [0.0, 0.0, 0.0]);
            assert_near(ends[1], [40.0, 0.0, 0.0]);
        }
    }
    assert!(!codes(&result).contains(&"id.repeated".to_owned()));
    let link = messages(&result, SHARED_LINK);
    assert_eq!(link.len(), 1);
    assert!(link[0].starts_with("1 source curve object(s)"));
}

#[test]
fn a_standalone_sketch_and_the_profile_that_takes_its_arc_both_state_it() {
    let result = decode(protrusion_of_profiles(
        Some(SET + 1),
        &[111],
        vec![
            profile_group(
                SET,
                &XY,
                1,
                200,
                &[
                    Member2d::Arc([0.034, 0.024, 0.006, 0.0, FRAC_PI_2]),
                    Member2d::Line([0.0, 0.0, 0.04, 0.0]),
                ],
            ),
            second_group(&[Member2d::Shared(200)]),
        ],
        &SKETCH_CLASSES,
    ));
    let owners: Vec<_> = result
        .ir()
        .design
        .sketches
        .iter()
        .map(|sketch| (sketch.id.as_str(), sketch.owner.as_str()))
        .collect();
    assert_eq!(
        owners,
        [
            ("solidedge:model:sketch#101", "solidedge:model:feature#101"),
            ("solidedge:model:sketch#111", "solidedge:model:feature#10"),
        ]
    );
    let stated = stated(&result);
    assert_eq!(
        pairs(&stated),
        [("101-200", "101"), ("111-200", "111"), ("201", "101")]
    );
    for (id, _, curve) in &stated {
        assert_eq!(
            id.ends_with("-200"),
            matches!(curve, PlanarCurve::Arc { radius, .. } if (radius.get() - 6.0).abs() <= EPS_MM)
        );
    }
    assert!(!codes(&result).contains(&"id.repeated".to_owned()));
    let link = messages(&result, SHARED_LINK);
    assert_eq!(link.len(), 1);
    assert!(link[0].starts_with("1 source curve object(s)"));
}

#[test]
fn a_dimension_of_a_shared_line_is_an_unread_member_of_each_profile() {
    let classes = SKETCH_CLASSES.map(|class| match class {
        "CLSID_JConstraint2d" => "CLSID_JDim",
        other => other,
    });
    let result = decode(protrusion_of_profiles(
        None,
        &[SET + 1, 111],
        vec![
            profile_group(
                SET,
                &XY,
                1,
                200,
                &[Member2d::Line([0.0, 0.0, 0.04, 0.0]), Member2d::Constraint],
            ),
            second_group(&[Member2d::Shared(200), Member2d::Shared(201)]),
        ],
        &classes,
    ));
    assert_eq!(
        pairs(&stated(&result)),
        [("101-200", "101"), ("111-200", "111")]
    );
    let relations = messages(&result, "sketch.relations-unread");
    assert_eq!(relations.len(), 1);
    assert!(relations[0].starts_with("2 profile member(s) of class"));
}

#[test]
fn a_curve_of_one_stated_sketch_keeps_its_object_identifier() {
    let first = || profile_group(SET, &XY, 1, 200, &[Member2d::Line([0.0, 0.0, 0.04, 0.0])]);
    let alone = vec![first()];
    let beside_an_unused_profile = vec![first(), second_group(&[Member2d::Shared(200)])];
    for groups in [alone, beside_an_unused_profile] {
        let result = decode(protrusion_of_profiles(
            None,
            &[SET + 1],
            groups,
            &SKETCH_CLASSES,
        ));
        assert_eq!(pairs(&stated(&result)), [("200", "101")]);
        assert!(messages(&result, SHARED_LINK).is_empty());
    }
}

#[test]
fn legacy_named_profile_reads_members_at_extended_offset_without_plane_ref() {
    use crate::test_support::{feature_with_groups, part_body_with_profile, Object};
    let make = |with_name: bool| {
        let mut prof = vec![0_u8; 312 - 8];
        // Frame: origin (0,0,0), normal (0,0,1), x_axis (1,0,0).
        prof[50 - 8 + 16..50 - 8 + 24].copy_from_slice(&1.0_f64.to_le_bytes());
        prof[74 - 8..74 - 8 + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        if with_name {
            prof[126 - 8..130 - 8].copy_from_slice(&18_u32.to_le_bytes());
            prof[130 - 8..148 - 8].copy_from_slice(&[
                b'P', 0, b'r', 0, b'o', 0, b'f', 0, b'i', 0, b'l', 0, b'e', 0, b'2', 0, b'd', 0,
            ]);
        }
        prof[148 - 8..152 - 8].copy_from_slice(&102_u32.to_le_bytes());
        // Write ASCII bytes at offset 300 to confirm they are not read as a plane ref.
        prof[300 - 8..308 - 8].copy_from_slice(b"computeE");
        let mut p2d = crate::test_support::profile_2d_body(&[103]);
        p2d.extend(crate::test_support::second_member_table(&[103], 1));
        let mut line = vec![0_u8; 40];
        line[2..10].copy_from_slice(&0.0_f64.to_le_bytes());
        line[10..18].copy_from_slice(&0.0_f64.to_le_bytes());
        line[18..26].copy_from_slice(&0.02_f64.to_le_bytes());
        line[26..34].copy_from_slice(&0.0_f64.to_le_bytes());
        let extra = vec![
            Object {
                id: 101,
                form: 6,
                flags: 0,
                body: prof,
            },
            Object {
                id: 102,
                form: 7,
                flags: 0,
                body: p2d,
            },
            Object {
                id: 103,
                form: 8,
                flags: 0,
                body: line,
            },
        ];
        decode(feature_with_groups(
            part_body_with_profile("JMProtrusionFunction", 72, 101),
            extra,
            &SKETCH_CLASSES,
        ))
    };
    let ok = make(true);
    assert_eq!(ok.ir().design.sketches.len(), 1);
    assert!(ok.ir().design.sketches[0].native_options.is_empty());
    assert!(messages(&ok, "sketch.unread").is_empty());
    assert!(!messages(&ok, "feature.legacy-operands-assumed").is_empty());

    let refused = make(false);
    assert!(refused.ir().design.sketches.is_empty());
    assert!(!messages(&refused, "sketch.unread").is_empty());
}

#[test]
fn a_spline_whose_knot_multiplicities_overflow_is_unread() {
    let result = spline_profile(&[(4, 0.0), (5, 0.25), (5, 0.5), (5, 1.0)]);
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert_eq!(result.ir().design.sketch_entities.len(), 1);
}

/// A sketch that the timeline does not list goes in before the first feature
/// that uses it, and each folder keeps the members it held.
#[test]
fn a_shared_sketch_goes_in_before_its_user_and_moves_the_folders() {
    use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
    use cadmpeg_ir::design::ids::ContainerId;
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_test_support::design::{bare_feature, feature_id, sketch_id};

    let mut ir = cadmpeg_ir::CadIr::empty();
    let member = |name: &str| Member::Feature(feature_id(name));
    for name in ["a", "b", "c", "d"] {
        ir.design.features.push(bare_feature(
            feature_id(name),
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ));
    }
    let folder = |name: &str, first, last| Folder {
        name: Some(name.to_owned()),
        first,
        last,
    };
    ir.design.containers.push(Container::Ordered {
        id: ContainerId::mint("test:model:container#timeline").unwrap(),
        name: None,
        kind: OrderedKind::Timeline,
        members: ["a", "b", "c", "d"].map(member).to_vec(),
        folders: vec![folder("all", 0, 3), folder("users", 1, 2)],
        rollback: Some(Rollback::End),
        placement: None,
    });
    super::insert_shared_sketch_features(
        &mut ir,
        vec![super::SharedSketchOwner {
            before_owner: feature_id("b"),
            set_fid: feature_id("set"),
            sketch: sketch_id("set"),
            unstated: false,
        }],
    );
    let Container::Ordered {
        members, folders, ..
    } = &ir.design.containers[0]
    else {
        panic!("the timeline is ordered");
    };
    assert_eq!(*members, ["a", "set", "b", "c", "d"].map(member));
    assert_eq!(*folders, [folder("all", 0, 4), folder("users", 2, 3)]);
}
