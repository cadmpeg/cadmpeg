// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn generated_planar_sketch_and_whole_profile_extrude_read_back() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    let source = json!({
        "format": "solidcraft/87", "name": "Plate", "units": "mm", "params": [],
        "features": [
            {"id": 1, "name": "Sketch", "type": "sketch",
             "plane": {"type": "origin", "name": "XZ"},
             "sketch": {"points": [{"id":"p1", "pos":[0.0, 0.0]}, {"id":"p2", "pos":[4.0, 0.0]}, {"id":"p3", "pos":[4.0, 3.0]}, {"id":"p4", "pos":[0.0, 3.0]}],
                        "curves": [{"id":"l1", "type":"line", "a":0, "b":1}, {"id":"l2", "type":"line", "a":1, "b":2}, {"id":"l3", "type":"line", "a":2, "b":3}, {"id":"l4", "type":"line", "a":3, "b":0}], "constraints": []}},
            {"id": 2, "name": "Extrude", "type": "extrude", "sketch": 1, "profiles": {"type":"all"}, "extent": {"distance":"5 mm", "direction":"positive"}, "operation":"new_body"}
        ]
    });
    let bytes = serde_json::to_vec(&source).unwrap();
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(bytes),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let generated: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    assert_eq!(
        generated["features"][0]["plane"]["plane"]["y_dir"],
        json!([0.0, 0.0, -1.0])
    );
    assert_eq!(
        generated["features"][0]["sketch"]["curves"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(generated["features"][1]["profiles"]["type"], "all");
    assert!(SolidcraftCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            }
        )
        .is_ok());
}

#[test]
fn generated_two_sided_extrude_keeps_both_distances_and_offset() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    let source = json!({
        "format": "solidcraft/87", "name": "Plate", "units": "mm", "params": [],
        "features": [
            {"id": 1, "name": "Sketch", "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [{"id":"p1", "pos":[0.0, 0.0]}, {"id":"p2", "pos":[4.0, 0.0]}, {"id":"p3", "pos":[0.0, 3.0]}],
                        "curves": [{"id":"l1", "type":"line", "a":0, "b":1}, {"id":"l2", "type":"line", "a":1, "b":2}, {"id":"l3", "type":"line", "a":2, "b":0}], "constraints": []}},
            {"id": 2, "name": "Extrude", "type": "extrude", "sketch": 1, "profiles": {"type":"all"}, "extent": {"distance":"5 mm", "distance2":"2 mm", "start_offset":"3 mm", "direction":"positive"}, "operation":"new_body"}
        ]
    });
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let plan = SolidcraftCodec
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let generated: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    assert_eq!(generated["features"][1]["extent"]["distance"], "5 mm");
    assert_eq!(generated["features"][1]["extent"]["distance2"], "2 mm");
    assert_eq!(generated["features"][1]["extent"]["start_offset"], "3 mm");
}
