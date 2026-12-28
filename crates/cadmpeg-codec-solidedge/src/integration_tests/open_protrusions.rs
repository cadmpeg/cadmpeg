// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

use crate::loss::SolidEdgeLossCode;
use crate::test_support::legacy::{open_extent_document, OpenExtent};
use crate::test_support::{self, face_record, Member2d, ProfileFrame, Slot, Slots};

const PROTRUSION: &str = "JMProtrusionFunction";
const REVOLVE: &str = "JMRevolvedProtrusionFunction";
const EPS_MM: f64 = 1e-9;
const CORNERS_M: [f64; 6] = [-0.01, -0.02, 0.0, 0.03, 0.02, 0.05];
const XY: ProfileFrame = ProfileFrame {
    origin: [0.0; 3],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn line() -> [Member2d; 1] {
    [Member2d::Line([0.02, 0.0, 0.02, 0.01])]
}

fn finite(third: Slot, angle: Slot) -> Slots {
    Slots {
        kind: Slot::Double(13.0),
        side: Slot::Double(2.0),
        third,
        angle,
    }
}

fn extent<'a>(function: &'a str, members: &'a [Member2d], tail: &'a [u8]) -> OpenExtent<'a> {
    OpenExtent {
        function,
        members,
        slots: finite(Slot::Dim(0.007), Slot::Empty),
        profile_side: Slot::Double(1.0),
        tail,
        state: 0,
        older: true,
    }
}

fn decode(extent: &OpenExtent<'_>) -> DecodeResult {
    test_support::decode(open_extent_document(&XY, extent))
}

fn options(result: &DecodeResult) -> &NativeOptions {
    match &result.ir().design.features[0].definition.operation {
        FeatureOperation::Extrude(extrude) => &extrude.native_options,
        FeatureOperation::Revolve(revolve) => &revolve.native_options,
        other => panic!("expected an extrude or revolve, found {other:?}"),
    }
}

fn key(name: &str) -> CodecName {
    CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name).unwrap()
}

fn text<'a>(result: &'a DecodeResult, name: &str) -> Option<&'a str> {
    match options(result).get(&key(name)) {
        Some(NativeOption::Text(Dimension::Literal(text))) => Some(text.as_str()),
        None => None,
        other => panic!("expected text, found {other:?}"),
    }
}

fn losses(result: &DecodeResult, code: SolidEdgeLossCode) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.note("").code)
        .count()
}

#[track_caller]
fn assert_closure(result: &DecodeResult, expected: bool) {
    assert_eq!(
        text(result, "open-profile-closure"),
        expected.then_some("earlier-faces")
    );
    assert_eq!(
        losses(result, SolidEdgeLossCode::FeatureOpenProfileClosureAssumed),
        usize::from(expected)
    );
}

#[track_caller]
fn assert_box(result: &DecodeResult, expected: bool) {
    for (name, metres) in [
        ("body-box-min", &CORNERS_M[..3]),
        ("body-box-max", &CORNERS_M[3..]),
    ] {
        match options(result).get(&key(name)) {
            Some(NativeOption::Point(point)) if expected => {
                let p = point.get();
                for (actual, stored) in [p.x, p.y, p.z].into_iter().zip(metres) {
                    assert!((actual - stored * 1000.0).abs() <= EPS_MM);
                }
            }
            None if !expected => {}
            other => panic!("unexpected box corner: {other:?}"),
        }
    }
    assert_eq!(
        losses(result, SolidEdgeLossCode::FeatureBodyBoxAssumed),
        usize::from(expected)
    );
}

fn faces(count: u32, records: usize) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[0, 0, 0, 0, 2]);
    for _ in 0..records {
        bytes.extend(face_record(14, [0.0; 3], 1.0));
    }
    bytes
}

fn body_box(long: bool, corners: [f64; 6]) -> Vec<u8> {
    let mut bytes = if long {
        vec![0, 0, 0, 0, 0x88, 0, 0, 0x0b, 0, 0, 0, 0]
    } else {
        vec![0; 12]
    };
    for coordinate in corners {
        bytes.extend(coordinate.to_le_bytes());
    }
    bytes.extend(vec![0; if long { 24 } else { 4 }]);
    bytes
}

#[test]
fn a_face_for_each_selected_curve_and_end_states_closure_on_the_stored_side() {
    let members = [
        Member2d::Line([0.02, 0.0, 0.02, 0.01]),
        Member2d::Line([0.02, 0.01, 0.03, 0.01]),
        Member2d::Hole([0.0, 0.0]),
    ];
    for (side, expected) in [(1.0, "left"), (2.0, "right")] {
        let tail = faces(4, 4);
        let mut form = extent(PROTRUSION, &members, &tail);
        form.profile_side = Slot::Double(side);
        let result = decode(&form);
        assert_closure(&result, true);
        assert_eq!(text(&result, "open-profile-side"), Some(expected));
        assert_box(&result, false);
        assert_eq!(
            losses(&result, SolidEdgeLossCode::FeatureOpenProfileClosureUnread),
            0
        );
    }
}

#[test]
fn unread_or_different_face_counts_keep_the_operands_and_a_refusal() {
    for (count, records) in [(2, 2), (4, 4), (3, 4), (4, 3), (0, 0), (u32::MAX, 3)] {
        let tail = faces(count, records);
        let result = decode(&extent(PROTRUSION, &line(), &tail));
        assert_closure(&result, false);
        assert_eq!(text(&result, "open-profile-side"), Some("left"));
        assert_eq!(
            losses(&result, SolidEdgeLossCode::FeatureOpenProfileClosureUnread),
            1
        );
        let feature = &result.ir().design.features[0];
        assert_eq!(feature.unstated, None);
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("expected extrude");
        };
        let Some(Span::Between { end, .. }) = &extrude.span else {
            panic!("expected finite span");
        };
        let Limit::Amount(Dimension::Literal(amount)) = end.as_ref() else {
            panic!("expected literal depth");
        };
        assert!((amount.get() - 7.0).abs() <= EPS_MM);
    }
}

#[test]
fn an_edge_geometry_class_does_not_supply_a_created_face() {
    let mut tail = faces(3, 3);
    tail[9..15].copy_from_slice(&[0x74, 0x0c, 0x54, 0x25, 0x15, 0x3a]);
    let result = decode(&extent(PROTRUSION, &line(), &tail));
    assert_closure(&result, false);
    assert_eq!(
        losses(&result, SolidEdgeLossCode::FeatureOpenProfileClosureUnread),
        1
    );
}

#[test]
fn partial_and_full_turns_use_their_end_face_counts() {
    for (angle, count, expected) in [
        (1.0, 3, true),
        (1.0, 1, false),
        (std::f64::consts::TAU, 1, true),
        (std::f64::consts::TAU, 3, false),
    ] {
        for side in [1.0, 2.0, 3.0] {
            let tail = faces(count, usize::try_from(count).unwrap());
            let members = line();
            let mut form = extent(REVOLVE, &members, &tail);
            form.slots = finite(
                Slot::Axis {
                    point: [0.0; 3],
                    direction: [0.0, 1.0, 0.0],
                },
                Slot::Dim(angle),
            );
            form.slots.side = Slot::Double(side);
            let result = decode(&form);
            assert_closure(&result, expected);
            assert_eq!(
                losses(&result, SolidEdgeLossCode::FeatureOpenProfileClosureUnread),
                usize::from(!expected)
            );
        }
    }
}

#[test]
fn both_box_forms_are_read_independently_of_closure() {
    for long in [true, false] {
        for readable_list in [true, false] {
            let mut tail = if readable_list {
                faces(3, 3)
            } else {
                Vec::new()
            };
            tail.extend(body_box(long, CORNERS_M));
            let result = decode(&extent(PROTRUSION, &line(), &tail));
            assert_box(&result, true);
            assert_closure(&result, readable_list);
        }
    }
}

#[test]
fn a_revolved_protrusion_retains_its_box() {
    let mut tail = faces(1, 1);
    tail.extend(body_box(true, CORNERS_M));
    let members = line();
    let mut form = extent(REVOLVE, &members, &tail);
    form.slots = finite(
        Slot::Axis {
            point: [0.0; 3],
            direction: [0.0, 1.0, 0.0],
        },
        Slot::Dim(std::f64::consts::TAU),
    );
    let result = decode(&form);
    assert_closure(&result, true);
    assert_box(&result, true);
}

#[test]
fn unread_boxes_keep_a_readable_closure() {
    let mut flat = CORNERS_M;
    flat[3] = flat[0];
    let mut reversed = CORNERS_M;
    reversed.swap(1, 4);
    let mut infinite = CORNERS_M;
    infinite[5] = f64::INFINITY;
    let mut nan = CORNERS_M;
    nan[0] = f64::NAN;
    let mut overflow = CORNERS_M;
    overflow[5] = f64::MAX;
    let mut marked = body_box(true, CORNERS_M);
    marked[4] = 0x89;
    let mut suffix = body_box(false, CORNERS_M);
    *suffix.last_mut().unwrap() = 1;
    let mut truncated = body_box(true, CORNERS_M);
    truncated.pop();
    for box_bytes in [
        body_box(true, flat),
        body_box(false, reversed),
        body_box(true, infinite),
        body_box(false, nan),
        body_box(true, overflow),
        marked,
        suffix,
        truncated,
        Vec::new(),
    ] {
        let mut tail = faces(3, 3);
        tail.extend(box_bytes);
        let result = decode(&extent(PROTRUSION, &line(), &tail));
        assert_closure(&result, true);
        assert_box(&result, false);
    }
}

#[test]
fn an_unbounded_extent_keeps_its_box_without_a_closure_guess() {
    let mut tail = faces(3, 3);
    tail.extend(body_box(true, CORNERS_M));
    let members = line();
    let mut form = extent(PROTRUSION, &members, &tail);
    form.slots.kind = Slot::Double(16.0);
    let result = decode(&form);
    assert_box(&result, true);
    assert_closure(&result, false);
    assert_eq!(
        losses(&result, SolidEdgeLossCode::FeatureOpenProfileClosureUnread),
        1
    );
}

#[test]
fn current_or_suppressed_features_do_not_get_older_result_options() {
    let mut tail = faces(3, 3);
    tail.extend(body_box(true, CORNERS_M));
    for (older, state) in [(false, 0), (true, 0x10)] {
        let members = line();
        let mut form = extent(PROTRUSION, &members, &tail);
        form.older = older;
        form.state = state;
        let result = decode(&form);
        assert_closure(&result, false);
        assert_box(&result, false);
        assert_eq!(text(&result, "open-profile-side"), Some("left"));
        assert_eq!(
            losses(&result, SolidEdgeLossCode::FeatureOpenProfileClosureUnread),
            0
        );
    }
}

#[test]
fn cutouts_and_closed_profiles_keep_their_existing_reading() {
    let mut tail = faces(3, 3);
    tail.extend(body_box(true, CORNERS_M));
    let circle = [Member2d::Circle([0.0, 0.0, 0.01])];
    for (function, members, side) in [
        ("JMCutoutFunction", line().to_vec(), Some("left")),
        (PROTRUSION, circle.to_vec(), None),
        (PROTRUSION, test_support::square(), None),
    ] {
        let result = decode(&extent(function, &members, &tail));
        assert_closure(&result, false);
        assert_box(&result, false);
        assert_eq!(text(&result, "open-profile-side"), side);
        assert_eq!(
            losses(&result, SolidEdgeLossCode::FeatureOpenProfileClosureUnread),
            0
        );
        let baseline = decode(&extent(function, &members, &[]));
        assert_eq!(
            result.ir().design.features[0].definition.operation,
            baseline.ir().design.features[0].definition.operation
        );
    }
}

#[test]
fn an_unread_profile_side_keeps_its_reason_without_result_options() {
    let mut tail = faces(3, 3);
    tail.extend(body_box(true, CORNERS_M));
    for side in [Slot::Empty, Slot::Double(3.0), Slot::Double(f64::NAN)] {
        let members = line();
        let mut form = extent(PROTRUSION, &members, &tail);
        form.profile_side = side;
        let result = decode(&form);
        assert_closure(&result, false);
        assert_box(&result, false);
        assert_eq!(text(&result, "open-profile-side"), None);
        assert_eq!(
            losses(&result, SolidEdgeLossCode::FeatureOpenProfileSideUnread),
            1
        );
    }
}

#[test]
fn a_branched_profile_keeps_the_side_refusal() {
    let members = [
        Member2d::Line([0.02, 0.0, 0.02, 0.01]),
        Member2d::Line([0.02, 0.01, 0.03, 0.01]),
        Member2d::Line([0.02, 0.01, 0.01, 0.01]),
    ];
    let mut tail = faces(5, 5);
    tail.extend(body_box(true, CORNERS_M));
    let result = decode(&extent(PROTRUSION, &members, &tail));
    assert_closure(&result, false);
    assert_box(&result, false);
    assert_eq!(text(&result, "open-profile-side"), None);
    assert_eq!(
        losses(&result, SolidEdgeLossCode::FeatureOpenProfileSideUnread),
        1
    );
}
