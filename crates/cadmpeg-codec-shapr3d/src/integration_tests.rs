// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`Shapr3dCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::Shapr3dLossCode;
use crate::test_support::{sqlite_db, synthetic_modern_shapr, zip_archive};
use crate::Shapr3dCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = Shapr3dCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_shapr_archive_across_confidence_tiers() {
    let modern = synthetic_modern_shapr();
    assert_eq!(detect_bytes(&modern), Confidence::High);

    // When `.metadata` precedes `workspace`, prefix sees `workspace` as a later
    // local entry (Medium), while whole-input detection verifies SQLite (High).
    let db = sqlite_db(
        &[("Settings", "CREATE TABLE Settings(k TEXT, v TEXT)")],
        &[],
        false,
    );
    let reordered = zip_archive(&[(".metadata", b"{}"), ("workspace", &db)], true);
    assert_eq!(detect_bytes(&reordered), Confidence::Medium);
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&reordered, &arena, &DecodePolicy::default()).unwrap();
    let whole = cadmpeg_core::decode::WholeInput::of_source(root, &mut Cursor::new(&reordered))
        .unwrap()
        .unwrap();
    assert_eq!(
        Shapr3dCodec.detect_whole(&ctx, whole).unwrap(),
        Confidence::High
    );
    ctx.finish_session().unwrap();

    // Markerless ZIP is Low; non-ZIP is No.
    let generic_zip = zip_archive(&[("readme.txt", b"hello")], false);
    assert_eq!(detect_bytes(&generic_zip), Confidence::Low);
    assert_eq!(detect_bytes(b"not a zip archive"), Confidence::No);
}

#[test]
fn inspects_modern_and_legacy_archives() {
    let modern = synthetic_modern_shapr();
    let summary = Shapr3dCodec
        .inspect(&mut Cursor::new(&modern), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "shapr3d:workspace"
    );
    assert_eq!(summary.entries.len(), 2);
    assert_eq!(summary.entries[0].name, "workspace");
    assert_eq!(summary.entries[0].role, ContainerRole::ModelData);
    assert_eq!(summary.entries[1].name, ".metadata");
    assert_eq!(summary.entries[1].role, ContainerRole::Metadata);
    assert!(summary.losses.is_empty());

    // Legacy archive with only `workspace` (no `.metadata`).
    let legacy_db = sqlite_db(
        &[(
            "Shapes",
            "CREATE TABLE Shapes(ShapeID BLOB, ShapeData BLOB)",
        )],
        &[],
        false,
    );
    let legacy = zip_archive(&[("workspace", &legacy_db)], true);
    let summary = Shapr3dCodec
        .inspect(&mut Cursor::new(&legacy), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(summary.entries[0].name, "workspace");
    assert!(summary.losses.is_empty());
}

#[test]
fn decodes_metadata_settings_and_pending_losses_at_design_depth() {
    let modern = synthetic_modern_shapr();
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&modern), &options)
        .unwrap();
    let ir = decoded.ir();
    let report = decoded.report();
    let source = ir.source.as_ref().unwrap();
    assert_eq!(source.format(), "shapr3d");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "shapr3d:workspace"
    );
    assert_eq!(
        source
            .attributes
            .get("shapr3d.schema_version")
            .map(String::as_str),
        Some("308000")
    );
    assert_eq!(
        source
            .attributes
            .get("shapr3d.workspace_schema_version")
            .map(String::as_str),
        Some("270")
    );
    assert_eq!(
        source
            .attributes
            .get("shapr3d.latest_parasolid_version")
            .map(String::as_str),
        Some("38.1.207")
    );
    assert_eq!(
        source
            .attributes
            .get("shapr3d.body_storage")
            .map(String::as_str),
        Some("body-revision-blocks")
    );
    assert_eq!(
        source
            .attributes
            .get("shapr3d.revision_id")
            .map(String::as_str),
        Some("7")
    );

    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodiesPending.matches(loss)));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryPending.matches(loss)));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::SketchesPending.matches(loss)));
}

#[test]
fn container_only_decode_skips_workspace_expansion_and_pending_losses() {
    let modern = synthetic_modern_shapr();
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&modern), &options)
        .unwrap();
    let ir = decoded.ir();
    let report = decoded.report();
    let source = ir.source.as_ref().unwrap();
    assert_eq!(
        source
            .attributes
            .get("shapr3d.revision_id")
            .map(String::as_str),
        Some("7")
    );
    assert!(!source.attributes.contains_key("shapr3d.schema_version"));
    assert!(report.losses.is_empty());
}

#[test]
fn malformed_metadata_charges_loss_without_failing_archive() {
    let db = sqlite_db(
        &[(
            "BodyRevisionPartitions",
            "CREATE TABLE BodyRevisionPartitions(PartitionID INT)",
        )],
        &[],
        false,
    );
    let bytes = zip_archive(&[("workspace", &db), (".metadata", b"{not json")], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let report = decoded.report();
    assert_eq!(
        ir.source
            .as_ref()
            .unwrap()
            .attributes
            .get("shapr3d.body_storage")
            .map(String::as_str),
        Some("body-revision-partitions")
    );
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::MetadataUnreadable.matches(loss)));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodiesPending.matches(loss)));
}

#[test]
fn emits_workspace_unreadable_when_expansion_exceeds_per_expand_allowance() {
    let modern = synthetic_modern_shapr();
    let mut policy = DecodePolicy::default();
    policy.limits.max_decompressed_bytes_per_expand = 512;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy,
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&modern), &options)
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::WorkspaceUnreadable.matches(loss)));
}

#[test]
fn emits_workspace_scan_capped_when_btree_exceeds_depth_limit() {
    // 35 pages of 512 bytes: interior table B-tree chain 1 -> 2 -> ... -> 35.
    let page_size = 512_usize;
    let page_count = 35_u32;
    let mut db = vec![0_u8; page_size * usize::try_from(page_count).unwrap()];
    db[..16].copy_from_slice(b"SQLite format 3\0");
    db[16..18].copy_from_slice(&u16::try_from(page_size).unwrap().to_be_bytes());
    db[18] = 1;
    db[19] = 1;
    db[21] = 64;
    db[22] = 32;
    db[23] = 32;
    db[28..32].copy_from_slice(&page_count.to_be_bytes());
    db[56..60].copy_from_slice(&1_u32.to_be_bytes());

    for page_no in 1..page_count {
        let base = usize::try_from(page_no - 1).unwrap() * page_size;
        let hdr = base + if page_no == 1 { 100 } else { 0 };
        db[hdr] = 0x05; // interior table B-tree, 0 cells, right child = page_no + 1
        db[hdr + 8..hdr + 12].copy_from_slice(&(page_no + 1).to_be_bytes());
    }
    let last_base = usize::try_from(page_count - 1).unwrap() * page_size;
    db[last_base] = 0x0d;

    let archive = zip_archive(&[("workspace", &db)], false);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::WorkspaceScanCapped.matches(loss)));
}

#[test]
fn emits_container_noncanonical_when_zip_directory_is_recovered() {
    let db = sqlite_db(
        &[(
            "Shapes",
            "CREATE TABLE Shapes(ShapeID BLOB, ShapeData BLOB)",
        )],
        &[],
        false,
    );
    let mut archive = zip_archive(&[("workspace", &db)], false);
    // Truncate the central directory / EOCD so ArchiveSnapshot recovers from
    // local file headers.
    let eocd = archive
        .windows(4)
        .rposition(|window| window == b"PK\x01\x02")
        .unwrap();
    archive.truncate(eocd);

    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::ContainerNoncanonical.matches(loss)));
}

#[test]
fn rejects_non_shapr_archives_and_non_sqlite_workspace() {
    let generic_zip = zip_archive(&[("other.txt", b"hello")], false);
    assert!(matches!(
        Shapr3dCodec.inspect(&mut Cursor::new(&generic_zip), &InspectOptions::default()),
        Err(CodecError::WrongFormat(_))
    ));

    let fake_workspace = zip_archive(&[("workspace", b"not a sqlite database")], false);
    assert!(matches!(
        Shapr3dCodec.decode(&mut Cursor::new(&fake_workspace), &DecodeOptions::default()),
        Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
    ));
}
