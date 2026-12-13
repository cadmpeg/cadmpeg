// SPDX-License-Identifier: Apache-2.0
//! Signed start offsets of Fusion Extrude features.
//!
//! Each save extrudes a 2 mm New Body along +Z from a profile on the root XY
//! plane beside a plate that spans z 0..3.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{pick_records, picks, rows, scalar, wire};
use crate::F3dCodec;

/// The document, and the second Extrude. The decode charges no assumed
/// start-offset direction.
fn tool_extrude(bytes: &[u8]) -> (Value, Value) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed.kind()),
        "{:#?}",
        result.report().losses
    );
    let ir = wire(result.ir());
    let mut extrudes = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "extrude");
    extrudes.next().expect("the plate Extrude");
    let tool = extrudes.next().expect("the tool Extrude")["value"].clone();
    assert!(extrudes.next().is_none());
    (ir, tool)
}

/// The direction of `extrude` relative to its profile normal.
fn sense(extrude: &Value) -> f64 {
    let direction = &extrude["direction"];
    assert_eq!(direction["kind"], "profile_normal", "{extrude}");
    match direction["reversed"]["value"].as_bool() {
        Some(true) => -1.0,
        Some(false) => 1.0,
        None => panic!("direction {direction}"),
    }
}

fn assert_from_face(bytes: &[u8], expected: f64) {
    let (ir, extrude) = tool_extrude(bytes);
    assert_eq!(sense(&extrude), 1.0);
    let origin = &extrude["origin"];
    assert_eq!(origin["kind"], "faces", "{extrude}");
    let faces = &origin["value"]["faces"];
    assert_eq!(faces["at"]["kind"], "pinned", "{extrude}");
    let plate = rows(&ir["design"]["features"])
        .iter()
        .find(|feature| feature["definition"]["operation"]["kind"] == "extrude")
        .expect("the plate Extrude");
    assert_eq!(
        faces["at"]["value"]["value"]["value"], plate["id"],
        "{extrude}"
    );
    assert_eq!(picks(faces).len(), 1, "{extrude}");
    let selections = pick_records(faces);
    let [records] = selections.as_slice() else {
        panic!("one face selection");
    };
    let [record] = records.as_slice() else {
        panic!("one face record");
    };
    let groups = rows(&ir["native"]["f3d"]["design_construction_operand_groups"])
        .iter()
        .filter(|group| {
            rows(&group["members"])
                .iter()
                .any(|member| member.as_u64() == Some(*record))
        })
        .collect::<Vec<_>>();
    let [group] = groups.as_slice() else {
        panic!("one selected-face group: {groups:?}");
    };
    let selected = &group["selected"];
    assert_eq!(selected["entity"], "face");
    assert!(selected["state_id"].is_i64());
    assert_eq!(rows(&selected["slots"]).len(), 1);
    assert_eq!(selected["slots"], selected["member_slots"]);
    assert_eq!(scalar(&ir, &origin["value"]["offset"]), expected);
}

/// The start of the Extrude lies `expected` along the profile normal.
fn assert_offset_profile_plane(bytes: &[u8], direction: f64, expected: f64) {
    let (ir, extrude) = tool_extrude(bytes);
    assert_eq!(sense(&extrude), direction);
    let origin = &extrude["origin"];
    assert_eq!(origin["kind"], "offset", "{extrude}");
    assert_eq!(direction * scalar(&ir, &origin["value"]), expected);
}

#[test]
fn a_start_offset_from_a_face_whose_outward_normal_opposes_the_travel_changes_sign() {
    // Start face: the plate's bottom face, outward normal -Z. Stored offset
    // -5 mm along that normal: the tool starts at z 5.
    assert_from_face(
        include_bytes!("../../../../corpus/f3d/extrude_from_face_bottom_minus5.f3d"),
        5.0,
    );
}

#[test]
fn a_start_offset_from_a_face_whose_outward_normal_follows_the_travel_keeps_its_sign() {
    // Start face: the plate's top face, outward normal +Z. Stored offset
    // -5 mm along that normal: the tool starts at z -2.
    assert_from_face(
        include_bytes!("../../../../corpus/f3d/extrude_from_face_top_minus5.f3d"),
        -5.0,
    );
}

#[test]
fn a_profile_plane_start_offset_runs_along_the_profile_normal() {
    assert_offset_profile_plane(
        include_bytes!("../../../../corpus/f3d/extrude_offset_start_plus5.f3d"),
        1.0,
        5.0,
    );
    assert_offset_profile_plane(
        include_bytes!("../../../../corpus/f3d/extrude_offset_start_plus5_reversed.f3d"),
        -1.0,
        5.0,
    );
    assert_offset_profile_plane(
        include_bytes!("../../../../corpus/f3d/extrude_offset_start_minus5.f3d"),
        1.0,
        -5.0,
    );
}
