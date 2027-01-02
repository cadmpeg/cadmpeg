// SPDX-License-Identifier: Apache-2.0
//! Partial-decode isolation and resource-limit boundary tests.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodePolicy, LimitScope, ResourceLimits};
use cadmpeg_core::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::unknown::part::record_undecoded_kind;
use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

use crate::loss::SolidcraftLossCode;
use crate::test_support::{blob_name, box_document, container};
use crate::SolidcraftCodec;

#[test]
fn corrupt_cache_manifest_preserves_history_and_metadata() {
    let mut document = box_document("solidcraft/57");
    document["name"] = json!("Bracket");
    let bytes = container(
        &document,
        &[
            ("cache/model.json", b"{not json"),
            ("cache/bodies.bin", b"SCBREP05"),
        ],
    );
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["document_name"],
        "Bracket"
    );
    assert!(!result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SolidcraftLossCode::ModelCacheMalformed.kind()));
}

#[test]
fn corrupt_cache_deflate_member_preserves_history_and_metadata() {
    let mut document = box_document("solidcraft/57");
    document["name"] = json!("Plate");
    let doc_bytes = serde_json::to_vec(&document).unwrap();
    let bytes = archive(&[
        RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        RawEntry::stored("document.json", &doc_bytes),
        RawEntry::compressed(
            "cache/model.json",
            DEFLATE,
            b"\xff\xff\xff\xff\xff",
            &[0_u8; 50],
        ),
        RawEntry::stored("cache/bodies.bin", b"SCBREP05"),
    ]);
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["document_name"],
        "Plate"
    );
    assert!(!result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SolidcraftLossCode::ModelCacheMalformed.kind()));
}

#[test]
fn per_expand_limit_on_cache_payload_gives_up_cache_and_keeps_history() {
    let mut document = box_document("solidcraft/57");
    document["name"] = json!("Spacer");
    let doc_bytes = serde_json::to_vec(&document).unwrap();
    let payload = vec![0_u8; 4096];
    let deflated = deflate_stored_block(&payload);
    let manifest = serde_json::to_vec(&json!({
        "format": "solidcraft-model-cache/10",
        "document": sha256_hex(&doc_bytes),
        "payload": sha256_hex(&payload),
        "slices": [[0, payload.len()]],
        "bodies": [],
        "model": {"features": [], "states": [], "model_bodies": []}
    }))
    .unwrap();
    let bytes = archive(&[
        RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        RawEntry::stored("document.json", &doc_bytes),
        RawEntry::stored("cache/model.json", &manifest),
        RawEntry::compressed("cache/bodies.bin", DEFLATE, &deflated, &payload),
    ]);
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_decompressed_bytes_per_expand: 1024,
                ..ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .unwrap();
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["document_name"],
        "Spacer"
    );
    assert!(!result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == record_undecoded_kind()));
}

#[test]
fn per_expand_limit_on_blob_does_not_fuse_session() {
    let payload = vec![b'A'; 4096];
    let deflated = deflate_stored_block(&payload);
    let name = blob_name(&payload, "step");
    let mut document = crate::test_support::import_document(&name);
    document["name"] = json!("BlobHost");
    let doc_bytes = serde_json::to_vec(&document).unwrap();
    let bytes = archive(&[
        RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        RawEntry::stored("document.json", &doc_bytes),
        RawEntry::compressed(&name, DEFLATE, &deflated, &payload),
    ]);
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_decompressed_bytes_per_expand: 1024,
                ..ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .unwrap();
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["document_name"],
        "BlobHost"
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SolidcraftLossCode::BlobDigestMismatch.kind()));
}

#[test]
fn corrupt_history_preserves_cached_geometry() {
    let fixture = include_bytes!("../../tests/fixtures/cli-saved.sc");
    let members = crate::test_support::members(fixture);
    let doc_bytes = &members
        .iter()
        .find(|(name, _)| name == "document.json")
        .unwrap()
        .1;
    let mut doc: serde_json::Value =
        cadmpeg_core::serde_erase::json::from_slice(doc_bytes).unwrap();
    // Keep document header and cached bodies intact while injecting a
    // feature expression that exceeds the per-part recursion limit.
    let nested = format!("{}1{}", "(".repeat(200), ")".repeat(200));
    doc["params"] = json!([{"name": "deep", "expr": nested}]);
    let patched_doc = serde_json::to_vec(&doc).unwrap();
    let mut manifest: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(
        &members
            .iter()
            .find(|(name, _)| name == "cache/model.json")
            .unwrap()
            .1,
    )
    .unwrap();
    manifest["document"] = json!(sha256_hex(&patched_doc));
    let patched_manifest = serde_json::to_vec(&manifest).unwrap();
    let payload = &members
        .iter()
        .find(|(name, _)| name == "cache/bodies.bin")
        .unwrap()
        .1;
    let bytes = container(
        &doc,
        &[
            ("cache/model.json", &patched_manifest),
            ("cache/bodies.bin", payload),
        ],
    );
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: 4,
                ..ResourceLimits::default()
            },
        },
        ..DecodeOptions::default()
    };
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.report().geometry_transferred());
}

#[test]
fn corrupt_deflate_document_member_returns_unreadable_loss() {
    let bytes = archive(&[
        RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        RawEntry::compressed(
            "document.json",
            DEFLATE,
            b"\xff\xff\xff\xff\xff",
            &[0_u8; 50],
        ),
    ]);
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SolidcraftLossCode::DocumentUnreadable.kind()));
}

#[test]
fn session_scoped_limits_propagate_out_of_decode() {
    let bytes = container(&box_document("solidcraft/57"), &[]);
    for limits in [
        ResourceLimits {
            max_input_bytes: 0,
            ..ResourceLimits::default()
        },
        ResourceLimits {
            max_entities: 0,
            ..ResourceLimits::default()
        },
    ] {
        let options = DecodeOptions {
            policy: DecodePolicy { limits },
            ..DecodeOptions::default()
        };
        let error = SolidcraftCodec
            .decode(&mut Cursor::new(&bytes), &options)
            .unwrap_err();
        assert!(
            matches!(
                error,
                DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                    if limit.scope == LimitScope::Session
            ),
            "expected Session-scoped ResourceLimit, got {error:?}"
        );
    }
}
