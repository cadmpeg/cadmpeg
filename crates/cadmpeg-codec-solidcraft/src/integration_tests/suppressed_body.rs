// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::box_document;
use crate::SolidcraftCodec;

fn full() -> DecodeOptions {
    DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    }
}

pub(super) fn suppressed_body_remove() -> Vec<u8> {
    let mut source = box_document("solidcraft/87");
    source["features"][0]["suppressed"] = json!(true);
    let mut second = source["features"][0].clone();
    second["id"] = json!(2);
    second["name"] = json!("Box2");
    second["suppressed"] = json!(false);
    source["features"].as_array_mut().unwrap().push(second);
    let source = serde_json::to_vec(&source).unwrap();
    let mut decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(source), &full())
            .unwrap(),
    );
    let producer = decoded.ir().design.features[1].id.clone();
    let bodies = Selection {
        at: Anchor::Input,
        picks: Picks::Named(
            Members::new(vec![Picked {
                target: PickTarget::FeatureResult(producer),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            }])
            .unwrap(),
        ),
        native: None,
    };
    {
        let mut ir = decoded.ir_mut();
        cadmpeg_test_support::design::push_feature(
            &mut ir,
            "Remove",
            FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
                bodies,
                retain: Some(Retention::DeleteSelected),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        );
    }
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:container-1-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn suppressed_new_body_keeps_later_body_reference_at_body_one() {
    let bytes = suppressed_body_remove();
    let document = crate::test_support::members(&bytes)
        .into_iter()
        .find_map(|(name, bytes)| (name == "document.json").then_some(bytes))
        .unwrap();
    let document: serde_json::Value =
        serde_json::from_str(std::str::from_utf8(&document).unwrap()).unwrap();
    let features = document["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    assert_eq!(features[0]["type"], "box");
    assert_eq!(features[0]["suppressed"], true);
    assert_eq!(features[1]["type"], "box");
    assert_eq!(features[1]["suppressed"], false);
    assert_eq!(features[2]["type"], "remove");
    assert_eq!(features[2]["bodies"], json!(["Body1"]));
}
