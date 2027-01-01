// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;

use crate::test_support::arcs::ArcRecord;
use crate::test_support::decode;
use crate::test_support::messages;
use crate::test_support::standalone_profiles::protrusion_of_profiles;
use crate::test_support::{
    profile_2d_body, profile_group, second_member_table, sketch_document,
    sketch_document_with_classes, Member2d, ProfileFrame, SKETCH_CLASSES,
};

mod arc_records;
mod elliptical_arc;

const EPS_MM: f64 = 1e-9;
const SET: u32 = 100;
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
    let result = with_members(&front, &[Member2d::Line([0.005, 0.02, 0.01, 0.03])]);
    let frame = frame_of(&result);
    let found = line_ends(&frame, &curves(&result)[0]);
    assert_near(found[0], [5.0, 0.0, 20.0]);
    assert_near(found[1], [10.0, 0.0, 30.0]);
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
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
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
fn a_polynomial_spline_reading_charges_its_assumption() {
    let result = spline_profile(&[(4, 0.0), (1, 0.25), (4, 1.0)]);
    let losses = messages(&result, "sketch.polynomial-assumed");
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("read as polynomial"));
    assert_eq!(result.ir().design.sketch_entities.len(), 2);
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

const TRIANGLE: [Member2d; 4] = [
    Member2d::Line([0.0, 0.0, 0.01, 0.0]),
    Member2d::Line([0.01, 0.0, 0.0, 0.01]),
    Member2d::Line([0.0, 0.01, 0.0, 0.0]),
    Member2d::Deleted,
];
const CURRENT: &str = "sketch.current-member-assumed";

#[test]
fn the_second_table_is_the_current_member_list() {
    let equal = with_tables(&TRIANGLE, &[200, 201, 202], &[200, 201, 202]);
    assert_eq!(curves(&equal).len(), 3);
    assert!(messages(&equal, CURRENT).is_empty());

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
fn curve_role_word_sets_construction_and_centerline_without_loss() {
    let members = [
        TRIANGLE[0],
        TRIANGLE[1],
        TRIANGLE[2],
        Member2d::Circle([0.0, 0.0, 0.005]),
        Member2d::ArcRecord(ArcRecord {
            flags: 0x8000_0016,
            ..ArcRecord::short([0.0, 0.0, 0.005, 0.0, FRAC_PI_2], 1)
        }),
    ];
    let mut group = profile_group(SET, &XY, 1, 200, &members);
    for (id, flag) in [(201_u32, 0x8000_0016_u32), (202_u32, 0x8000_0018_u32)] {
        let obj = group.iter_mut().find(|object| object.id == id).unwrap();
        obj.body.extend_from_slice(&flag.to_le_bytes());
    }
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

fn second_group(members: &[Member2d]) -> Vec<crate::test_support::Object> {
    profile_group(110, &XY, 1, 210, members)
}

const SHARED_LINK: &str = "sketch.shared-curve-link-not-transferred";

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
fn legacy_named_profile_reads_members_at_extended_offset_without_plane_ref() {
    use crate::test_support::{feature_with_groups, part_body_with_profile, Object};
    let make = |with_name: bool| {
        let mut prof = vec![0_u8; 312 - 8];
        prof[50 - 8 + 16..50 - 8 + 24].copy_from_slice(&1.0_f64.to_le_bytes());
        prof[74 - 8..74 - 8 + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        if with_name {
            prof[126 - 8..130 - 8].copy_from_slice(&18_u32.to_le_bytes());
            prof[130 - 8..148 - 8].copy_from_slice(&[
                b'P', 0, b'r', 0, b'o', 0, b'f', 0, b'i', 0, b'l', 0, b'e', 0, b'2', 0, b'd', 0,
            ]);
        }
        prof[148 - 8..152 - 8].copy_from_slice(&102_u32.to_le_bytes());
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
    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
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
        ..Folder::new(first, last)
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

#[test]
fn two_cutouts_with_zero_profile_slot_do_not_claim_duplicate_profile_zero() {
    use crate::test_support::{
        cluster_and_map, cluster_table, decode, document, messages, navigator_body, part_body,
        type_table, Object, EXTENT_CLASSES,
    };
    let mut cut1 = part_body("JMCutoutFunction");
    cut1.resize(cut1.len() + 200, 0);
    let mut cut2 = part_body("JMCutoutFunction");
    cut2.resize(cut2.len() + 200, 0);
    let objects = [
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: Vec::new(),
        },
        Object {
            id: 2,
            form: 0,
            flags: 0,
            body: Vec::new(),
        },
        Object {
            id: 3,
            form: 0,
            flags: 0,
            body: Vec::new(),
        },
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: cut1,
        },
        Object {
            id: 11,
            form: 1,
            flags: 0,
            body: cut2,
        },
        Object {
            id: 4,
            form: 2,
            flags: 0,
            body: navigator_body([1, 2, 3], &[10, 11]),
        },
    ];
    let (cluster, map) = cluster_and_map(&objects);
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&EXTENT_CLASSES, &[])),
    ]));
    for msg in messages(&result, "sketch.unread") {
        assert!(
            !msg.contains("named by more than one feature"),
            "zero profile slot should not collide in claimed: {msg}"
        );
    }
}

#[test]
fn two_features_sharing_one_profile_both_resolve_stated_sketch() {
    use crate::test_support::{
        cluster_and_map, cluster_table, decode, document, navigator_body, part_body_with_profile,
        profile_group, slot_object, square, type_table, Object, ProfileFrame, Slot, EXTENT_CLASSES,
        EXTENT_SET,
    };
    let xy = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let make_extrude = |base_slot_id: u32, extra: &mut Vec<Object>| {
        let mut body = part_body_with_profile("JMProtrusionFunction", 72, EXTENT_SET + 1);
        let end = body.len() - 72 - 4;
        body.resize(end + 256, 0);
        for (i, (after, slot)) in [
            (100_usize, Slot::Double(13.0)),
            (128, Slot::Double(2.0)),
            (184, Slot::Dim(0.01)),
        ]
        .into_iter()
        .enumerate()
        {
            let id = base_slot_id + u32::try_from(i).unwrap();
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(slot_object(id, slot).unwrap());
        }
        body
    };
    let mut objects = vec![
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: Vec::new(),
        },
        Object {
            id: 2,
            form: 0,
            flags: 0,
            body: Vec::new(),
        },
        Object {
            id: 3,
            form: 0,
            flags: 0,
            body: Vec::new(),
        },
    ];
    let body1 = make_extrude(400, &mut objects);
    let body2 = make_extrude(410, &mut objects);
    objects.push(Object {
        id: 10,
        form: 1,
        flags: 0,
        body: body1,
    });
    objects.push(Object {
        id: 11,
        form: 1,
        flags: 0,
        body: body2,
    });
    objects.push(Object {
        id: 4,
        form: 2,
        flags: 0,
        body: navigator_body([1, 2, 3], &[10, 11]),
    });
    objects.extend(profile_group(EXTENT_SET, &xy, 1, 200, &square()));
    let (cluster, map) = cluster_and_map(&objects);
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&EXTENT_CLASSES, &[])),
    ]));
    let extrudes = result
        .ir()
        .design
        .features
        .iter()
        .filter(|f| {
            matches!(
                f.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Extrude(_)
            )
        })
        .count();
    assert_eq!(
        extrudes, 2,
        "both features referencing one shared profile should decode as extrudes"
    );
}

#[test]
fn a_curve_whose_role_word_marks_nothing_is_stated_as_not_construction() {
    let mut group = profile_group(SET, &XY, 1, 200, &TRIANGLE);
    let line = group.iter_mut().find(|object| object.id == 200).unwrap();
    line.body.extend_from_slice(&0x8000_0010_u32.to_le_bytes());
    let result = decode(sketch_document(EXTRUDE, 72, SET + 1, vec![group]));
    let construction = |suffix: &str| {
        result
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str().ends_with(suffix))
            .unwrap()
            .construction
    };
    assert_eq!(construction("#200"), Some(false));
    assert_eq!(construction("#201"), None);
}

#[test]
fn a_curve_that_each_profile_states_reads_from_the_named_profile_first() {
    let line = Member2d::Line([0.0, 0.0, 0.01, 0.0]);
    let mut ir = with_members(&XY, &[line]).ir().clone();
    let sketch = ir.design.sketches[0].id.clone();
    let single = super::entity_id(SET + 1, 200, false);
    for profile in [None, Some(SET + 1), Some(150)] {
        let (id, _) = super::member_curve(&ir, &sketch, profile, 200).unwrap();
        assert_eq!(id, &single);
    }

    let [own, other] = [SET + 1, 150].map(|profile| super::entity_id(profile, 200, true));
    let mut second = ir.design.sketch_entities[0].clone();
    second.id = other.clone();
    ir.design.sketch_entities[0].id = own.clone();
    ir.design.sketch_entities.push(second);
    for (profile, expected) in [(None, &own), (Some(SET + 1), &own), (Some(150), &other)] {
        let (id, _) = super::member_curve(&ir, &sketch, profile, 200).unwrap();
        assert_eq!(id, expected);
    }
    assert!(super::member_curve(&ir, &sketch, Some(150), 201).is_none());
}
