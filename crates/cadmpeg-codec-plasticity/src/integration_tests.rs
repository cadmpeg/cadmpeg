// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for [`PlasticityCodec`].

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_parasolid::test_support::mesh::profile;
use cadmpeg_parasolid::xt::encode::write_transmit_stream;

use crate::loss::PlasticityLossCode;
use crate::test_support::{build_container, minimal_document, minimal_png};
use crate::PlasticityCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let conf = PlasticityCodec.detect(&ctx, view).expect("detect");
    ctx.finish_session().expect("session");
    conf
}

fn decode_bytes(bytes: &[u8], depth: DecodeDepth) -> DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        policy: DecodePolicy::default(),
        ..DecodeOptions::default()
    };
    PlasticityCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode")
}

#[test]
fn detects_plasticity_headers_and_rejects_foreign_inputs() {
    let valid = minimal_document(r#"{"asset":{"version":2}}"#, None, None);
    assert_eq!(detect_bytes(&valid), Confidence::High);

    let unknown_ver = build_container(2, &[(b"JSON", br#"{"asset":{"version":2}}"#)]);
    assert_eq!(detect_bytes(&unknown_ver), Confidence::Medium);

    assert_eq!(detect_bytes(b"plasticity"), Confidence::Medium);
    assert_eq!(detect_bytes(b"PK\x03\x04not-plasticity"), Confidence::No);
    assert_eq!(detect_bytes(b"{\"asset\":{\"version\":2}}"), Confidence::No);
    assert_eq!(detect_bytes(b""), Confidence::No);

    let err = PlasticityCodec
        .inspect(
            &mut Cursor::new(b"not-a-plasticity-file"),
            &InspectOptions::default(),
        )
        .expect_err("wrong format");
    assert!(matches!(err, CodecError::WrongFormat { .. }));
}

#[test]
fn inspects_and_decodes_manifest_metadata_units_and_thumbnail() {
    let png = minimal_png(256, 128);
    let manifest = r#"{
        "asset": { "version": 2.8, "generator": "Plasticity 26.2.10" },
        "document": "00000000-0000-0000-0000-000000000001",
        "meta": {
            "revision": "00000000-0000-0000-0000-000000000002",
            "createdAt": "2026-01-01T00:00:00.000Z",
            "updatedAt": "2026-01-02T00:00:00.000Z"
        },
        "units": { "length": "millimeter", "angle": "degree", "mass": "gram" },
        "grid": { "unit": 0.001, "every": 10, "size": 0.12 },
        "snapping": { "snapToGrid": false, "snapToObjects": true, "snap2d": false },
        "nodes": [ { "group": 0, "name": "Root" } ],
        "groups": [ { "children": [] } ],
        "items": [],
        "meshes": [],
        "materials": [],
        "bufferViews": [],
        "measurements": [ {} ]
    }"#;
    let doc = minimal_document(manifest, None, Some(&png));
    let summary = PlasticityCodec
        .inspect(&mut Cursor::new(&doc), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.format(), "plasticity");
    assert_eq!(summary.entries.len(), 2);

    let decoded = decode_bytes(&doc, DecodeDepth::Design);
    let src = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        src.dialect().expect("dialect").dialect().as_str(),
        "plasticity:v1-manifest-2.8"
    );
    assert_eq!(
        src.attributes
            .get("plasticity.generator")
            .map(String::as_str),
        Some("Plasticity 26.2.10")
    );
    assert_eq!(
        src.attributes
            .get("plasticity.thumbnail_format")
            .map(String::as_str),
        Some("png")
    );
    assert_eq!(
        src.attributes
            .get("plasticity.thumbnail_width")
            .map(String::as_str),
        Some("256")
    );
    assert_eq!(
        src.attributes
            .get("plasticity.thumbnail_height")
            .map(String::as_str),
        Some("128")
    );
    assert_eq!(decoded.ir().model.presentation_layers.len(), 1);
    assert_eq!(decoded.ir().model.presentation_layers[0].name, "Root");
    let units = decoded.ir().model.product_definitions[0]
        .units
        .as_ref()
        .expect("units");
    assert_eq!(units.length, UnitSymbol::Mm);
    assert_eq!(units.angle, Some(UnitSymbol::Deg));
    assert_eq!(units.mass, Some(UnitSymbol::G));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::ExtrasNotTransferred.matches(l)));
}

#[test]
fn decodes_embedded_parasolid_item_with_name_visibility_group_and_material() {
    let cube = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let stream = write_transmit_stream(&cube, &profile()).expect("transmit stream");
    let manifest = format!(
        r#"{{
            "asset": {{ "version": 2.5, "generator": "Plasticity 25.3.10" }},
            "units": {{ "length": "millimeter", "angle": "degree" }},
            "nodes": [
                {{ "item": 0, "name": "BodyA", "hidden": true, "material": 0 }},
                {{ "group": 0, "name": "PartGroup" }}
            ],
            "groups": [ {{ "children": [0] }} ],
            "items": [ {{ "bufferView": 0, "stableId": 7 }} ],
            "materials": [ {{
                "type": "physical",
                "id": 1,
                "name": "Steel",
                "pbrMetallicRoughness": {{ "baseColorFactor": [0.5, 0.6, 0.7, 1.0], "metallicFactor": 1.0, "roughnessFactor": 0.25 }}
            }} ],
            "bufferViews": [ {{ "buffer": 0, "byteOffset": 0, "byteLength": {} }} ]
        }}"#,
        stream.len()
    );
    let doc = minimal_document(&manifest, Some(&stream), None);
    let decoded = decode_bytes(&doc, DecodeDepth::Geometry);
    let src = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        src.dialect().expect("dialect").dialect().as_str(),
        "plasticity:v1-manifest-2.5"
    );
    assert!(decoded.report().geometry_transferred());
    assert_eq!(
        src.attributes
            .get("plasticity.decoded_items")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        src.attributes
            .get("plasticity.failed_items")
            .map(String::as_str),
        Some("0")
    );
    assert_eq!(decoded.ir().model.appearances.len(), 1);
    assert_eq!(
        decoded.ir().model.appearances[0].name.as_deref(),
        Some("Steel")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::MaterialColorAssumed.matches(l)));
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    let body = &decoded.ir().geometry.bodies[0];
    assert_eq!(body.name.as_deref(), Some("BodyA"));
    assert_eq!(body.visible, Some(false));
    assert_eq!(decoded.ir().model.appearance_bindings.len(), 1);
}

#[test]
fn a_material_with_a_bad_alpha_keeps_its_colour() {
    let manifest = r#"{
        "asset": { "version": 2.5 },
        "materials": [ {
            "id": 1,
            "name": "Steel",
            "pbrMetallicRoughness": { "baseColorFactor": [0.5, 0.6, 0.7, 1.2] }
        } ]
    }"#;
    let doc = minimal_document(manifest, None, None);
    let decoded = decode_bytes(&doc, DecodeDepth::Geometry);
    assert_eq!(
        decoded.ir().model.appearances[0].base_color,
        cadmpeg_ir::topology::Color::new(0.5, 0.6, 0.7, 1.0)
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::MaterialColorRefused.matches(l)));
}

#[test]
fn reports_noncanonical_unknown_chunks_and_invalid_hierarchy() {
    let manifest = r#"{
        "asset": { "version": 9.9 },
        "nodes": [ { "group": 0, "name": "A" }, { "group": 1, "name": "B" } ],
        "groups": [ { "children": [1] }, { "children": [0, 99] } ],
        "items": [ { "bufferView": 5 } ],
        "bufferViews": []
    }"#;
    let mut doc = build_container(1, &[(b"JSON", manifest.as_bytes()), (b"XTRA", b"1234")]);
    doc.extend_from_slice(b"tail");
    let decoded = decode_bytes(&doc, DecodeDepth::Geometry);
    let src = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        src.dialect().expect("dialect").dialect().as_str(),
        "plasticity:unknown"
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::ContainerNoncanonical.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::ContainerUnknownChunk.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::HierarchyInvalid.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::BodyUnreadable.matches(l)));
}

#[test]
fn reports_manifest_unreadable_when_json_missing_or_malformed() {
    let no_json = build_container(1, &[(b"BIN\0", b"PS\0\0")]);
    let decoded = decode_bytes(&no_json, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::ManifestUnreadable.matches(l)));

    let bad_json = minimal_document("{not json", None, None);
    let decoded = decode_bytes(&bad_json, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| PlasticityLossCode::ManifestUnreadable.matches(l)));
}

#[test]
fn classifies_legacy_and_v2_1_manifests() {
    let v2 = minimal_document(r#"{"asset":{"version":2}}"#, None, None);
    assert_eq!(
        decode_bytes(&v2, DecodeDepth::Container)
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialect()
            .expect("dialect")
            .dialect()
            .as_str(),
        "plasticity:v1-manifest-2"
    );

    let v2_1 = minimal_document(r#"{"asset":{"version":2.1}}"#, None, None);
    assert_eq!(
        decode_bytes(&v2_1, DecodeDepth::Container)
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialect()
            .expect("dialect")
            .dialect()
            .as_str(),
        "plasticity:v1-manifest-2.1"
    );

    let bad_container = build_container(99, &[(b"JSON", br#"{"asset":{"version":2}}"#)]);
    assert_eq!(
        decode_bytes(&bad_container, DecodeDepth::Container)
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialect()
            .expect("dialect")
            .dialect()
            .as_str(),
        "plasticity:unknown"
    );
}

#[test]
fn a_thumbnail_whose_header_does_not_read_is_reported() {
    let doc = minimal_document("{}", None, Some(b"\x89PNG\r\n\x1a\n\0\0"));
    let decoded = decode_bytes(&doc, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "metadata.preview-unreadable"));
}

#[test]
fn an_unknown_manifest_version_reports_source_dialect_unverified() {
    let doc = minimal_document(r#"{"asset":{"version":"3.0"}}"#, None, None);
    let decoded = decode_bytes(&doc, DecodeDepth::Geometry);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "source.dialect-unverified"));
}

#[test]
fn survives_truncation_and_propagates_session_limit() {
    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_ir::codec::DecodeFailure;

    let doc = minimal_document(r#"{"units":{"length":"mm"}}"#, None, None);
    let len = doc.len();
    for cut in [0, 1, 16, len / 2, len - 1] {
        drop(PlasticityCodec.inspect(&mut Cursor::new(&doc[..cut]), &InspectOptions::default()));
        drop(PlasticityCodec.decode(&mut Cursor::new(&doc[..cut]), &DecodeOptions::default()));
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = PlasticityCodec
        .decode(&mut Cursor::new(&doc), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));

    let mut entity_opts = DecodeOptions::default();
    entity_opts.policy.limits.max_entities = 0;
    let err = PlasticityCodec
        .decode(&mut Cursor::new(&doc), &entity_opts)
        .expect_err("max_entities=0 must refuse instead of downgrading to BodyScanCapped");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
