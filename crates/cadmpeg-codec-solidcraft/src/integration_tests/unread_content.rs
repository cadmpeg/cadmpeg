// SPDX-License-Identifier: Apache-2.0
//! The marks of retained records whose content no neutral record states.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::decode::{ArenaClass, DecodeDepth};
use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::test_support::{blob_name, box_document, container};
use crate::SolidcraftCodec;

fn decoded(bytes: &[u8], depth: DecodeDepth) -> DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    SolidcraftCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap()
}

/// The classes that the retained record whose id ends with `name` is marked
/// with.
pub(super) fn marks(result: &DecodeResult, name: &str) -> BTreeSet<ArenaClass> {
    result
        .source_fidelity()
        .retained_records()
        .iter()
        .find(|(id, _)| id.as_str().ends_with(name))
        .unwrap_or_else(|| panic!("a record for {name}"))
        .1
        .untyped()
        .clone()
}

#[test]
fn each_undecoded_member_and_section_is_marked_and_a_read_document_is_not() {
    let mut document = box_document("solidcraft/57");
    document["configs"] = json!([{"name": "Long"}]);
    document["plastic"] = json!({"rule": "thin"});
    let bytes = container(
        &document,
        &[
            ("cache/thumbnail.png", b"\x89PNG"),
            ("plugins/io.example/x", b"data"),
        ],
    );
    let result = decoded(&bytes, DecodeDepth::Design);
    let both: BTreeSet<_> = [ArenaClass::Model, ArenaClass::Design].into();
    assert_eq!(marks(&result, "document.json"), BTreeSet::new());
    assert_eq!(marks(&result, "container.json"), BTreeSet::new());
    assert_eq!(marks(&result, "appearances"), BTreeSet::new());
    assert_eq!(marks(&result, "plastic"), both);
    assert_eq!(marks(&result, "configs"), [ArenaClass::Design].into());
    assert_eq!(marks(&result, "thumbnail.png"), [ArenaClass::Model].into());
    assert_eq!(
        marks(
            &result,
            cadmpeg_ir::ids::IdentityKey::encode_segment("plugins/io.example/x").as_str()
        ),
        both
    );
    assert_eq!(result.source_fidelity().unrepresented(), both);
}

#[test]
fn content_that_a_decoded_section_leaves_out_is_marked() {
    let decoded = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut document = box_document("solidcraft/57");
        edit(&mut document);
        decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design)
    };
    let image = json!({"id": 1, "format": "png", "data": "iVBORw0KGgo="});
    let note = json!({"id": 1, "text": "M6", "anchor": [0.0, 0.0, 0.0]});
    let model: BTreeSet<_> = [ArenaClass::Model].into();
    for (section, read, field) in [("canvases", image, "opacity"), ("notes", note, "leader")] {
        let whole = decoded(&|document| document[section] = json!([read]));
        assert_eq!(marks(&whole, section), BTreeSet::new(), "{section}");
        assert_eq!(whole.source_fidelity().unrepresented(), BTreeSet::new());
        let mut partly = read.clone();
        partly[field] = json!(0.5);
        for unread in [json!([partly]), json!([{"id": 2}]), json!({"id": 3})] {
            let result = decoded(&|document| document[section] = unread.clone());
            assert_eq!(marks(&result, section), model, "{section}: {unread}");
        }
    }
    let clouds = decoded(&|document| document["point_clouds"] = json!([{"id": 1}]));
    assert_eq!(marks(&clouds, "point_clouds"), model);

    let pending = decoded(&|document| document["format_pending"] = json!(["later-change"]));
    assert_eq!(
        marks(&pending, crate::inspect::JSON_DOCUMENT_ENTRY),
        [ArenaClass::Model, ArenaClass::Design].into()
    );
}

#[test]
fn only_a_blob_that_a_neutral_record_states_is_not_marked() {
    let png: &[u8] = b"\x89PNG image";
    let [used, unused] = [png, b"\x89PNG other"].map(|bytes| blob_name(bytes, "png"));
    let mut document = box_document("solidcraft/57");
    document["canvases"] = json!([{"id": 1, "format": "png", "image_blob": used}]);
    let bytes = container(&document, &[(&used, png), (&unused, b"\x89PNG other")]);
    let result = decoded(&bytes, DecodeDepth::Design);
    let marks = |name: &str| {
        marks(
            &result,
            cadmpeg_ir::ids::IdentityKey::encode_segment(name).as_str(),
        )
    };
    assert_eq!(marks(&used), BTreeSet::new());
    assert_eq!(marks(&unused), [ArenaClass::Model].into());
}

#[test]
fn decoded_canvas_blob_is_not_charged_as_payload_undecoded() {
    let png: &[u8] = b"\x89PNG image";
    let used = blob_name(png, "png");
    let mut document = box_document("solidcraft/57");
    document["canvases"] = json!([{"id": 1, "format": "png", "image_blob": used}]);
    let bytes = container(&document, &[(&used, png)]);
    let result = decoded(&bytes, DecodeDepth::Design);
    assert_eq!(result.ir().model.assets.len(), 1);
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != crate::loss::SolidcraftLossCode::PayloadUndecoded.kind()),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn a_document_without_features_keeps_its_components_and_parameters() {
    let mut document = box_document("solidcraft/57");
    document.as_object_mut().unwrap().remove("features");
    document["components"] = json!([{"id": 1, "name": "Leg"}]);
    let result = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    assert_eq!(result.ir().model.product_definitions.len(), 2);
    assert_eq!(result.ir().design.parameters.len(), 1);
    assert_eq!(result.source_fidelity().unrepresented(), BTreeSet::new());

    document["features"] = json!({"id": 1});
    let result = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    assert_eq!(
        result.source_fidelity().unrepresented(),
        [ArenaClass::Design].into()
    );
}

#[test]
fn a_document_read_below_design_depth_holds_its_design_unread() {
    let bytes = serde_json::to_vec(&box_document("solidcraft/57")).unwrap();
    let whole = decoded(&bytes, DecodeDepth::Design);
    assert_eq!(whole.source_fidelity().unrepresented(), BTreeSet::new());
    let geometry = decoded(&bytes, DecodeDepth::Geometry);
    assert_eq!(
        geometry.source_fidelity().unrepresented(),
        [ArenaClass::Design].into()
    );
}

#[test]
fn timeline_groups_and_color_counter_decode_cleanly_and_flag_unrepresented_entries() {
    use cadmpeg_ir::design::container::{Container, Folder};

    let mut document = box_document("solidcraft/87");
    document["next_component_color_index"] = json!(3);
    document["timeline_groups"] = json!([
        {"id": 10, "name": "Body", "features": [1], "parent": null}
    ]);
    let result = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    assert_eq!(marks(&result, "timeline_groups"), BTreeSet::new());
    assert_eq!(
        marks(&result, "next_component_color_index"),
        BTreeSet::new()
    );
    assert!(result.report().losses.iter().all(|loss| !loss
        .code
        .to_string()
        .ends_with("document.section-undecoded")));
    let Container::Ordered { folders, .. } = &result.ir().design.containers[0] else {
        panic!("expected ordered timeline container");
    };
    assert_eq!(
        folders,
        &[Folder {
            name: Some("Body".to_owned()),
            ..Folder::new(0, 0)
        }]
    );

    // Empty timeline group and non-integer color counter are flagged honestly.
    document["next_component_color_index"] = json!("bad");
    document["timeline_groups"] = json!([
        {"id": 10, "name": "Body", "features": [1], "parent": null},
        {"id": 11, "name": "Empty", "features": [], "parent": null}
    ]);
    let flagged = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    assert_eq!(
        marks(&flagged, "timeline_groups"),
        [ArenaClass::Design].into()
    );
    assert_eq!(
        marks(&flagged, "next_component_color_index"),
        [ArenaClass::Model].into()
    );
    assert_eq!(
        flagged
            .report()
            .losses
            .iter()
            .filter(|loss| loss
                .code
                .to_string()
                .ends_with("document.section-undecoded"))
            .count(),
        2
    );
}

#[test]
fn reserved_body_names_decode_when_valid_and_flag_when_malformed() {
    let mut document = box_document("solidcraft/76");
    document["reserved_body_names"] = json!(["Body1", "Body2"]);
    let result = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    assert_eq!(marks(&result, "reserved_body_names"), BTreeSet::new());
    assert!(result.report().losses.iter().all(|loss| !loss
        .code
        .to_string()
        .ends_with("document.section-undecoded")));

    document["reserved_body_names"] = json!(["Body1", 42]);
    let malformed = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    assert_eq!(
        marks(&malformed, "reserved_body_names"),
        [ArenaClass::Design].into()
    );
    assert!(malformed.report().losses.iter().any(|loss| loss
        .code
        .to_string()
        .ends_with("document.section-undecoded")));
}

#[test]
fn migrated_feature_defaults_are_noted_as_inferred() {
    let document = json!({
        "format": "solidcraft/4",
        "name": "Migrated",
        "units": "mm",
        "params": [],
        "components": [{"id": 10, "name": "Part", "parent": 0}],
        "occurrences": [{
            "id": 11, "name": "Part:1", "component": 10, "parent": 0,
            "transform": [[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]
        }],
        "features": [
            {
                "id": 1, "name": "Sketch1", "type": "sketch", "suppressed": false,
                "plane": {"type": "origin", "name": "XY"},
                "sketch": {
                    "points": [{"id": "p1", "pos": [0,0], "fixed": false}, {"id": "p2", "pos": [10,0], "fixed": false}, {"id": "p3", "pos": [10,10], "fixed": false}, {"id": "p4", "pos": [0,10], "fixed": false}],
                    "curves": [
                        {"id": "l1", "type": "line", "a": 0, "b": 1},
                        {"id": "l2", "type": "line", "a": 1, "b": 2},
                        {"id": "l3", "type": "line", "a": 2, "b": 3},
                        {"id": "l4", "type": "line", "a": 3, "b": 0}
                    ],
                    "constraints": []
                }
            },
            {
                "id": 2, "name": "Extrude1", "type": "extrude", "suppressed": false,
                "sketch": 1, "operation": "new_body",
                "profiles": {"type": "all"},
                "extent": {"through_all": true, "direction": "positive"}
            }
        ]
    });
    let result = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    let extrude = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Extrude1"))
        .unwrap();
    assert_eq!(
        result
            .source_fidelity()
            .annotations
            .exactness()
            .iter()
            .find(|(key, _)| key.owner() == extrude.id.as_str())
            .and_then(|(_, note)| {
                note.fields()
                    .iter()
                    .find(|(name, _)| name.as_str() == "definition")
                    .map(|(_, exactness)| *exactness)
            }),
        Some(cadmpeg_ir::Exactness::Inferred)
    );
}

#[test]
fn body_transfer_identity_transform_states_no_geometry() {
    use cadmpeg_ir::design::feature::{FeatureOperation, NativeGeometry};

    let document = json!({
        "format": "solidcraft/87",
        "name": "Transfers",
        "units": "mm",
        "params": [],
        "features": [
            {
                "id": 1, "name": "TransferId", "type": "body_transfer", "suppressed": false,
                "bodies": ["Body1"], "component": 2, "from": 0, "to": 2,
                "transform": [[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]
            },
            {
                "id": 2, "name": "TransferMove", "type": "body_transfer", "suppressed": false,
                "bodies": ["Body2"], "component": 2, "from": 0, "to": 2,
                "transform": [[1,0,0,5],[0,1,0,0],[0,0,1,0],[0,0,0,1]]
            }
        ]
    });
    let result = decoded(&serde_json::to_vec(&document).unwrap(), DecodeDepth::Design);
    let geom_of = |name: &str| {
        let feat = result
            .ir()
            .design
            .features
            .iter()
            .find(|f| f.name.as_deref() == Some(name))
            .unwrap();
        match &feat.definition.operation {
            FeatureOperation::Native { geometry, .. } => *geometry,
            other => panic!("expected native op, got {other:?}"),
        }
    };
    assert_eq!(geom_of("TransferId"), Some(NativeGeometry::None));
    assert_eq!(geom_of("TransferMove"), None);
}
