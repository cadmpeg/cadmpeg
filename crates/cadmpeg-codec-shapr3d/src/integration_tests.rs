// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`Shapr3dCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::Shapr3dLossCode;
use crate::test_support::{
    cube_stream, msgpack_transform_matrix, sqlite_db, sqlite_db_with_tables,
    synthetic_modern_shapr, zip_archive, Field, TableData,
};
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

    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "history.decode-pending"));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.decode-pending"));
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

#[test]
fn decodes_chunked_revision_blocks_and_skips_deleted_and_uncommitted_rows() {
    let cube = cube_stream();
    let mid = cube.len() / 2;
    let first = &cube[..mid];
    let second = &cube[mid..];
    let bad = b"not a parasolid stream";
    let db = sqlite_db_with_tables(&[TableData {
        name: "BodyRevisionBlocks",
        sql: "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER NOT NULL, ChunkIndex INTEGER NOT NULL, Block BLOB, Phase INTEGER NOT NULL DEFAULT 0, IsDeleted BOOL NOT NULL DEFAULT 0)",
        without_rowid: false,
        rows: vec![
            (1, vec![Field::Int(100), Field::Int(1), Field::Blob(second), Field::Int(2), Field::Int(0)]),
            (2, vec![Field::Int(100), Field::Int(0), Field::Blob(first), Field::Int(2), Field::Int(0)]),
            (3, vec![Field::Int(200), Field::Int(0), Field::Blob(bad), Field::Int(2), Field::Int(1)]),
            (4, vec![Field::Int(300), Field::Int(0), Field::Blob(bad), Field::Int(0), Field::Int(0)]),
        ],
    }]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    let geom = &decoded.ir().geometry;
    assert_eq!(geom.bodies.len(), 1);
    assert!(geom.bodies[0].id.as_str().starts_with("shapr3d:p100:body#"));
    assert_eq!(geom.faces.len(), 6);
    assert_eq!(geom.edges.len(), 12);
    assert_eq!(geom.vertices.len(), 8);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !Shapr3dLossCode::BodyUnreadable.matches(loss)));
}

#[test]
fn decodes_single_row_partitions_and_isolates_unreadable_body() {
    let cube = cube_stream();
    let bad = b"PS\x00\x00\x00\x04bad!";
    let db = sqlite_db_with_tables(&[TableData {
        name: "BodyRevisionPartitions",
        sql: "CREATE TABLE BodyRevisionPartitions(PartitionID BIGINT NOT NULL PRIMARY KEY, Block BLOB NOT NULL, Deltas BLOB NOT NULL)",
        without_rowid: false,
        rows: vec![
            (1, vec![Field::Int(1489), Field::Blob(&cube), Field::Blob(b"")]),
            (2, vec![Field::Int(1490), Field::Blob(bad), Field::Blob(b"")]),
        ],
    }]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    let geom = &decoded.ir().geometry;
    assert_eq!(geom.bodies.len(), 1);
    assert!(geom.bodies[0]
        .id
        .as_str()
        .starts_with("shapr3d:p1489:body#"));
    assert_eq!(geom.faces.len(), 6);
    assert_eq!(geom.edges.len(), 12);
    assert_eq!(geom.vertices.len(), 8);
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| Shapr3dLossCode::BodyUnreadable.matches(loss))
            .count(),
        1
    );
}

#[test]
fn decodes_legacy_shapes_and_imported_prototypes_with_transform() {
    let cube = cube_stream();
    let shapes_db = sqlite_db_with_tables(&[TableData {
        name: "Shapes",
        sql: "CREATE TABLE Shapes(ShapeID BLOB NOT NULL PRIMARY KEY, ShapeData BLOB, Hidden BOOL, ShapeName BLOB)",
        without_rowid: false,
        rows: vec![
            (1, vec![Field::Blob(b"\x01\x02"), Field::Blob(&cube), Field::Int(0), Field::Text("A")]),
            (2, vec![Field::Blob(b"\x03\x04"), Field::Blob(&cube), Field::Int(1), Field::Text("B")]),
        ],
    }]);
    let shapes_archive = zip_archive(&[("workspace", &shapes_db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&shapes_archive), &DecodeOptions::default())
        .unwrap();
    let geom = &decoded.ir().geometry;
    assert_eq!(geom.bodies.len(), 2);
    assert!(geom.bodies[0]
        .id
        .as_str()
        .starts_with("shapr3d:s0102:body#"));
    assert_eq!(geom.bodies[0].visible, Some(true));
    assert!(geom.bodies[1]
        .id
        .as_str()
        .starts_with("shapr3d:s0304:body#"));
    assert_eq!(geom.bodies[1].visible, Some(false));

    let shift = msgpack_transform_matrix([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.01, 0.02, 0.03, 1.0,
    ]);
    let proto_db = sqlite_db_with_tables(&[
        TableData {
            name: "HistoryImportedPrototypes",
            sql: "CREATE TABLE HistoryImportedPrototypes(ImportedPrototypeID INTEGER PRIMARY KEY NOT NULL, BodyData BLOB NOT NULL)",
            without_rowid: false,
            rows: vec![(7, vec![Field::Null, Field::Blob(&cube)])],
        },
        TableData {
            name: "HistoryImportedBodies",
            sql: "CREATE TABLE HistoryImportedBodies(ImportedBodyID INTEGER PRIMARY KEY NOT NULL, ImportedPrototypeID BIGINT NOT NULL, Transform BLOB NOT NULL)",
            without_rowid: false,
            rows: vec![
                (5, vec![Field::Null, Field::Int(7), Field::Blob(&shift)]),
                (6, vec![Field::Null, Field::Int(7), Field::Blob(b"bad-msgpack")]),
            ],
        },
    ]);
    let proto_archive = zip_archive(&[("workspace", &proto_db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&proto_archive), &DecodeOptions::default())
        .unwrap();
    let geom = &decoded.ir().geometry;
    assert_eq!(geom.bodies.len(), 2);
    assert!(geom.bodies[0].id.as_str().starts_with("shapr3d:i5:body#"));
    let t = geom.bodies[0]
        .transform
        .expect("non-identity transform set");
    let rows = t.affine_rows();
    assert!((rows[0][3] - 10.0).abs() < 1e-6);
    assert!((rows[1][3] - 20.0).abs() < 1e-6);
    assert!((rows[2][3] - 30.0).abs() < 1e-6);
    assert!(geom.bodies[1].id.as_str().starts_with("shapr3d:i6:body#"));
    assert!(geom.bodies[1].transform.is_none());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodyTransformUnreadable.matches(loss)));
}

#[test]
fn reports_incomplete_chunk_sequence_without_failing_other_partitions() {
    let cube = cube_stream();
    let db = sqlite_db_with_tables(&[TableData {
        name: "BodyRevisionBlocks",
        sql: "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER, ChunkIndex INTEGER, Block BLOB, Phase INTEGER, IsDeleted BOOL)",
        without_rowid: false,
        rows: vec![
            (1, vec![Field::Int(10), Field::Int(0), Field::Blob(&cube), Field::Int(2), Field::Int(0)]),
            (2, vec![Field::Int(20), Field::Int(1), Field::Blob(&cube), Field::Int(2), Field::Int(0)]),
        ],
    }]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodyChunkIncomplete.matches(loss)));
}

#[test]
fn skips_partitions_removed_by_persisted_calls_or_modeler_effects() {
    let cube = cube_stream();
    let root_props = br#"{"children":[10,20,30]}"#;
    // MsgPack [10, [0]], [20, [0]], [30, [0]]
    let k10 = [0x92, 10, 0x91, 0];
    let k20 = [0x92, 20, 0x91, 0];
    let k30 = [0x92, 30, 0x91, 0];
    // PersistedCalls 3-slot: [0, [0], [true, [[[pid, mark]]]]]
    let call_create_100 = [0x93, 0, 0x91, 0, 0x92, 0xc3, 0x91, 0x91, 0x92, 100, 1];
    let call_create_200 = [0x93, 0, 0x91, 0, 0x92, 0xc3, 0x91, 0x91, 0x92, 0xcc, 200, 2];
    let call_delete_100 = [0x93, 0, 0x91, 0, 0x92, 0xc3, 0x91, 0x91, 0x92, 100, 0xff];

    let pc_db = sqlite_db_with_tables(&[
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB)",
            without_rowid: false,
            rows: vec![
                (100, vec![Field::Int(100), Field::Blob(&cube), Field::Blob(b"")]),
                (200, vec![Field::Int(200), Field::Blob(&cube), Field::Blob(b"")]),
            ],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(0), Field::Blob(root_props)])],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(&k10), Field::Blob(&call_create_100)]),
                (2, vec![Field::Blob(&k20), Field::Blob(&call_create_200)]),
                (3, vec![Field::Blob(&k30), Field::Blob(&call_delete_100)]),
            ],
        },
    ]);
    let pc_archive = zip_archive(&[("workspace", &pc_db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&pc_archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded.ir().geometry.bodies[0]
        .id
        .as_str()
        .starts_with("shapr3d:p200:body#"));

    // ModelerEffects: [[[pid, mark]]]
    let eff_delete_200 = [0x91, 0x91, 0x92, 0xcc, 200, 0xff];
    let root_mp = [0x92, 0xa6, b'<', b'r', b'o', b'o', b't', b'>', 0x91, 20];
    let me_db = sqlite_db_with_tables(&[
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB)",
            without_rowid: false,
            rows: vec![
                (100, vec![Field::Int(100), Field::Blob(&cube), Field::Blob(b"")]),
                (200, vec![Field::Int(200), Field::Blob(&cube), Field::Blob(b"")]),
            ],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root_mp)])],
        },
        TableData {
            name: "ModelerEffects",
            sql: "CREATE TABLE ModelerEffects(CallKey BLOB, Effects BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(&k20), Field::Blob(&eff_delete_200)])],
        },
    ]);
    let me_archive = zip_archive(&[("workspace", &me_db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&me_archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded.ir().geometry.bodies[0]
        .id
        .as_str()
        .starts_with("shapr3d:p100:body#"));
}

#[test]
fn decodes_phase_zero_partitions_skips_deleted_and_empty_metadata_partitions() {
    let cube = cube_stream();
    let mut empty_partition = cadmpeg_parasolid::test_support::transmit::transmit_header_of(
        b": TRANSMIT FILE (partition) empty test",
        b"SCH_999_999_13006",
        Some(250),
    );
    empty_partition.extend_from_slice(&[0, 1, 0, 1]);
    let db = sqlite_db_with_tables(&[TableData {
        name: "BodyRevisionPartitions",
        sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB, Phase INTEGER, IsDeleted INTEGER)",
        without_rowid: false,
        rows: vec![
            (1, vec![Field::Int(1), Field::Blob(&cube), Field::Blob(b""), Field::Int(0), Field::Int(0)]),
            (2, vec![Field::Int(2), Field::Null, Field::Null, Field::Int(0), Field::Int(1)]),
            (3, vec![Field::Int(3), Field::Blob(&empty_partition), Field::Blob(b""), Field::Int(0), Field::Int(0)]),
        ],
    }]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded.ir().geometry.bodies[0]
        .id
        .as_str()
        .starts_with("shapr3d:p1:body#"));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !Shapr3dLossCode::BodyUnreadable.matches(loss)
            && !Shapr3dLossCode::BodyRevisionUncommitted.matches(loss)));
}

#[test]
fn decodes_raw_sqlite_shapr_and_emits_root_product_definition() {
    let cube = cube_stream();
    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT, SettingValue TEXT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("SchemaVersion"), Field::Text("3")])],
        },
        TableData {
            name: "Shapes",
            sql: "CREATE TABLE Shapes(ShapeID BLOB, ShapeData BLOB, ShapeGroupID INTEGER)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Blob(b"\xaa\xbb"), Field::Blob(&cube), Field::Int(1)],
            )],
        },
    ]);
    assert_eq!(detect_bytes(&db), Confidence::Low);
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&db, &arena, &DecodePolicy::default()).unwrap();
    let whole = cadmpeg_core::decode::WholeInput::of_source(root, &mut Cursor::new(&db))
        .unwrap()
        .unwrap();
    assert_eq!(
        Shapr3dCodec.detect_whole(&ctx, whole).unwrap(),
        Confidence::High
    );
    ctx.finish_session().unwrap();
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&db), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert!(ir.geometry.bodies[0]
        .id
        .as_str()
        .starts_with("shapr3d:saabb:body#"));
    assert!(ir
        .source
        .as_ref()
        .unwrap()
        .attributes
        .get("shapr3d.schema_version")
        .is_some_and(|v| v == "3"));
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|def| !def.bodies.is_empty()));
}

#[test]
fn decodes_shape_with_user_fields_and_reports_unverified_delta() {
    let cube = cube_stream();
    let parsed = cadmpeg_parasolid::records::PrimaryRecords::read(&cube)
        .unwrap()
        .unwrap();
    let header_end = parsed.nodes().next().unwrap().range().start;
    assert_eq!(&cube[header_end - 4..header_end], &[0; 4]);
    let mut uf_stream = cube[..header_end - 4].to_vec();
    uf_stream.extend_from_slice(&2_u32.to_be_bytes());
    let mut cursor = header_end;
    for node in parsed.nodes() {
        let end = node.range().end;
        uf_stream.extend_from_slice(&cube[cursor..end]);
        uf_stream.extend_from_slice(&[0_u8; 8]);
        cursor = end;
    }
    uf_stream.extend_from_slice(&[0, 1, 0, 1]);

    let db = sqlite_db_with_tables(&[TableData {
        name: "Shapes",
        sql: "CREATE TABLE Shapes(ShapeID BLOB, ShapeData BLOB, Hidden BOOL, ShapeName BLOB)",
        without_rowid: false,
        rows: vec![(
            1,
            vec![
                Field::Blob(b"\x05"),
                Field::Blob(&uf_stream),
                Field::Int(0),
                Field::Text("UF"),
            ],
        )],
    }]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !Shapr3dLossCode::BodyUnreadable.matches(loss)
            && !Shapr3dLossCode::BodyPartial.matches(loss)));

    let delta_db = sqlite_db_with_tables(&[TableData {
        name: "BodyRevisionPartitions",
        sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB)",
        without_rowid: false,
        rows: vec![(
            1,
            vec![Field::Int(1), Field::Blob(&cube), Field::Blob(b"bad-delta")],
        )],
    }]);
    let delta_archive = zip_archive(&[("workspace", &delta_db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&delta_archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodyDeltaUnverified.matches(loss)));
}

#[test]
fn decodes_body_and_sketch_under_one_root_product_definition() {
    let cube = cube_stream();
    let line_json =
        r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Shapes",
            sql: "CREATE TABLE Shapes(ShapeID BLOB, ShapeData BLOB, Hidden BOOL, ShapeName BLOB)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Blob(b"\x01"),
                    Field::Blob(&cube),
                    Field::Int(0),
                    Field::Text("Cube"),
                ],
            )],
        },
        TableData {
            name: "SketchControllers",
            sql: "CREATE TABLE SketchControllers(SketchID INT PRIMARY KEY, Name TEXT, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(10),
                    Field::Text("Profile"),
                    Field::Int(0),
                    Field::Int(0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(1.0),
                    Field::Float(1.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                ],
            )],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID INT PRIMARY KEY, SketchID INT, Data BLOB, IsMissingReference INT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1),
                    Field::Int(10),
                    Field::Blob(line_json.as_bytes()),
                    Field::Int(0),
                ],
            )],
        },
    ]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &options)
        .unwrap();
    let ir = decoded.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.design.sketches.len(), 1);
    assert_eq!(ir.model.product_definitions.len(), 1);
    let root = &ir.model.product_definitions[0];
    assert_eq!(root.id.as_str(), "shapr3d:model:product-definition#root");
    assert_eq!(root.bodies.len(), 1);
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == root.id)
        .unwrap();
    assert!(!scope.roots.is_empty());
    let findings = cadmpeg_ir::validate_neutral(ir).unwrap();
    let errors: Vec<_> = findings
        .findings
        .iter()
        .filter(|f| f.severity == cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "unexpected validation errors: {errors:?}"
    );
}

fn mp_str(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + text.len());
    let len = text.len();
    if len <= 31 {
        out.push(0xa0 | u8::try_from(len).unwrap());
    } else if len <= 255 {
        out.push(0xd9);
        out.push(u8::try_from(len).unwrap());
    } else {
        out.push(0xda);
        out.extend_from_slice(&u16::try_from(len).unwrap().to_be_bytes());
    }
    out.extend_from_slice(text.as_bytes());
    out
}

fn mp_arr(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    let len = items.len();
    if len <= 15 {
        out.push(0x90 | u8::try_from(len).unwrap());
    } else {
        out.push(0xdc);
        out.extend_from_slice(&u16::try_from(len).unwrap().to_be_bytes());
    }
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn mp_int(value: i64) -> Vec<u8> {
    if (0..=127).contains(&value) {
        vec![u8::try_from(value).unwrap()]
    } else {
        let mut out = Vec::with_capacity(9);
        out.push(0xd3);
        out.extend_from_slice(&value.to_be_bytes());
        out
    }
}

fn mp_bool(value: bool) -> Vec<u8> {
    vec![if value { 0xc3 } else { 0xc2 }]
}

fn mp_f64(value: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(9);
    out.push(0xcb);
    out.extend_from_slice(&value.to_be_bytes());
    out
}

fn mp_wrap(tagged: Vec<u8>) -> Vec<u8> {
    mp_arr(&[mp_arr(&[tagged])])
}

fn mp_lit_int(value: i64) -> Vec<u8> {
    mp_wrap(mp_arr(&[mp_int(2), mp_int(value)]))
}

fn mp_lit_length(metres: f64) -> Vec<u8> {
    mp_wrap(mp_arr(&[
        mp_int(12),
        mp_arr(&[mp_arr(&[mp_int(1), mp_int(1)]), mp_f64(metres)]),
    ]))
}

fn mp_lit_angle(rad: f64) -> Vec<u8> {
    mp_wrap(mp_arr(&[
        mp_int(12),
        mp_arr(&[mp_arr(&[mp_int(2), mp_int(1)]), mp_f64(rad)]),
    ]))
}

fn mp_lit_real(value: f64) -> Vec<u8> {
    mp_wrap(mp_arr(&[
        mp_int(12),
        mp_arr(&[mp_arr(&[mp_int(0), mp_int(0)]), mp_f64(value)]),
    ]))
}

fn mp_lit_bool(flag: bool) -> Vec<u8> {
    mp_wrap(mp_arr(&[mp_int(1), mp_bool(flag)]))
}

fn mp_lit_unset() -> Vec<u8> {
    mp_wrap(mp_arr(&[mp_int(0)]))
}

fn mp_lit_name(id: i64) -> Vec<u8> {
    mp_wrap(mp_arr(&[mp_int(7), mp_int(id)]))
}

fn mp_lit_sketch(id: i64) -> Vec<u8> {
    mp_wrap(mp_arr(&[mp_int(10), mp_int(id)]))
}

fn mp_inner(tagged: Vec<u8>) -> Vec<u8> {
    mp_arr(&[tagged])
}

fn mp_inner_int(value: i64) -> Vec<u8> {
    mp_inner(mp_arr(&[mp_int(2), mp_int(value)]))
}

fn mp_inner_name(id: i64) -> Vec<u8> {
    mp_inner(mp_arr(&[mp_int(7), mp_int(id)]))
}

fn mp_inner_import(id: i64) -> Vec<u8> {
    mp_inner(mp_arr(&[mp_int(11), mp_int(id)]))
}

fn mp_inner_vec3(v: [f64; 3]) -> Vec<u8> {
    mp_inner(mp_arr(&[
        mp_int(5),
        mp_arr(&[mp_f64(v[0]), mp_f64(v[1]), mp_f64(v[2])]),
    ]))
}

fn mp_inner_map(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut flat = Vec::with_capacity(entries.len() * 2);
    for (k, v) in entries {
        flat.push(mp_str(k));
        flat.push(v.clone());
    }
    mp_inner(mp_arr(&[mp_int(4), mp_arr(&flat)]))
}

fn mp_lit_list(items: &[Vec<u8>]) -> Vec<u8> {
    mp_wrap(mp_arr(&[mp_int(9), mp_arr(items)]))
}

fn mp_lit_map(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut flat = Vec::with_capacity(entries.len() * 2);
    for (k, v) in entries {
        flat.push(mp_str(k));
        flat.push(v.clone());
    }
    mp_wrap(mp_arr(&[mp_int(4), mp_arr(&flat)]))
}

fn mp_frame_map(
    center_type: i64,
    pos: Option<[f64; 3]>,
    axis: [f64; 3],
    ref_dir: [f64; 3],
) -> Vec<u8> {
    let mut center_entries = vec![("type", mp_inner_int(center_type))];
    if let Some(p) = pos {
        center_entries.push(("position", mp_inner_vec3(p)));
    }
    let axis_map = mp_inner_map(&[("coordinates", mp_inner_vec3(axis))]);
    let ref_map = mp_inner_map(&[("coordinates", mp_inner_vec3(ref_dir))]);
    mp_lit_map(&[
        ("center", mp_inner_map(&center_entries)),
        ("axis", axis_map),
        ("referenceDirection", ref_map),
    ])
}

fn mp_step4(version: i64, step_name: &str, op_name: &str, params: &[i64]) -> Vec<u8> {
    let ids: Vec<Vec<u8>> = params.iter().copied().map(mp_int).collect();
    mp_arr(&[
        mp_int(version),
        mp_str(step_name),
        mp_str(op_name),
        mp_arr(&ids),
    ])
}

fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(char::from(TABLE[usize::from(b0 >> 2)]));
        out.push(char::from(
            TABLE[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))],
        ));
        if chunk.len() > 1 {
            out.push(char::from(
                TABLE[usize::from(((b1 & 0x0f) << 2) | (b2 >> 6))],
            ));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[usize::from(b2 & 0x3f)]));
        } else {
            out.push('=');
        }
    }
    out
}

fn json_lit(raw: &[u8]) -> Vec<u8> {
    format!(r#"{{"literalValue":"{}"}}"#, b64_encode(raw)).into_bytes()
}

#[test]
fn decodes_json_history_frame_in_dfs_order_with_suppression_and_damaged_node() {
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::refs::Member;

    let mut f64_raw = Vec::new();
    f64_raw.extend_from_slice(&3_u32.to_le_bytes());
    f64_raw.extend_from_slice(&0.012_f64.to_le_bytes());
    let lit_len = json_lit(&f64_raw);

    let mut flag_raw = Vec::new();
    flag_raw.extend_from_slice(&1_u32.to_le_bytes());
    flag_raw.push(1);
    let lit_flag = json_lit(&flag_raw);

    // Root lists node 50 before node 10 to verify DFS order overrides ID order.
    let root = br#"{"children":[50,10,99]}"#.to_vec();
    let step_first =
        br#"{"version":16,"stepName":"First Custom","functionName":"MysteryOp","parameters":[60]}"#
            .to_vec();
    let step_second =
        br#"{"version":16,"stepName":"Second Suppressed","functionName":"OtherOp","parameters":[61]}"#
            .to_vec();
    let damaged = b"{not valid json".to_vec();

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT, SettingValue TEXT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Text("HistorySuppressedNodes"),
                    Field::Text(r#"{"nodes":[10]}"#),
                ],
            )],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root)]),
                (2, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_second)]),
                (3, vec![Field::Int(50), Field::Int(2), Field::Blob(&step_first)]),
                (4, vec![Field::Int(60), Field::Int(3), Field::Blob(&lit_len)]),
                (5, vec![Field::Int(61), Field::Int(3), Field::Blob(&lit_flag)]),
                (6, vec![Field::Int(99), Field::Int(2), Field::Blob(&damaged)]),
            ],
        },
    ]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(
            &mut Cursor::new(&archive),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    let report = decoded.report();

    let Container::Ordered { members, .. } = &ir.design.containers[0] else {
        panic!("expected ordered timeline container");
    };
    assert_eq!(members.len(), 2);
    let names: Vec<&str> = members
        .iter()
        .map(|member| {
            let Member::Feature(fid) = member else {
                panic!("expected feature member");
            };
            ir.design
                .features
                .iter()
                .find(|f| &f.id == fid)
                .unwrap()
                .name
                .as_deref()
                .unwrap()
        })
        .collect();
    assert_eq!(names, vec!["First Custom", "Second Suppressed"]);

    let first = ir
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("First Custom"))
        .unwrap();
    assert!(!first.is_suppressed());
    let FeatureOperation::Native {
        kind,
        native_options,
        ..
    } = &first.definition.operation
    else {
        panic!("expected native fallback operation");
    };
    assert_eq!(kind.as_str(), "shapr3d:MysteryOp");
    assert!(matches!(
        native_options.get("shapr3d:p0"),
        Some(NativeOption::Real(_))
    ));

    let second = ir
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Second Suppressed"))
        .unwrap();
    assert!(second.is_suppressed());

    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryStepNative.matches(loss)));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryNodeDamaged.matches(loss)));
}

#[test]
fn decodes_msgpack_history_frame_with_root_tag_and_five_slot_step() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::NativeOption;

    let root = mp_arr(&[mp_str("<root>"), mp_arr(&[mp_int(20), mp_int(30)])]);
    let var_def = mp_arr(&[mp_str("width"), mp_int(1), mp_int(40)]);
    let lit_var = mp_lit_length(0.025);
    let step = mp_arr(&[
        mp_int(95),
        mp_int(95),
        mp_str("Unknown Step"),
        mp_str("CustomOp"),
        mp_arr(&[mp_int(40), mp_int(41)]),
    ]);
    let lit_int = mp_lit_int(3);

    let db = sqlite_db_with_tables(&[TableData {
        name: "HistoryTreeNodes",
        sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER, HistoryTreeNodeType INTEGER, Properties BLOB)",
        without_rowid: false,
        rows: vec![
            (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root)]),
            (2, vec![Field::Int(20), Field::Int(4), Field::Blob(&var_def)]),
            (3, vec![Field::Int(30), Field::Int(2), Field::Blob(&step)]),
            (4, vec![Field::Int(40), Field::Int(3), Field::Blob(&lit_var)]),
            (5, vec![Field::Int(41), Field::Int(3), Field::Blob(&lit_int)]),
        ],
    }]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(
            &mut Cursor::new(&archive),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    assert_eq!(ir.design.features.len(), 1);
    let FeatureOperation::Native {
        kind,
        native_options,
        ..
    } = &ir.design.features[0].definition.operation
    else {
        panic!("expected native fallback");
    };
    assert_eq!(kind.as_str(), "shapr3d:CustomOp");
    assert!(matches!(
        native_options.get("shapr3d:p0"),
        Some(NativeOption::Length(_))
    ));
    assert!(matches!(
        native_options.get("shapr3d:p1"),
        Some(NativeOption::Integer(_))
    ));
}

#[test]
fn decodes_variable_expression_sketch_link_and_extrude_layouts() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeOrigin;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, LoopNesting, SymmetricMeasure};
    use cadmpeg_ir::design::parameter::ParameterValue;

    let root = mp_arr(&[mp_arr(&[
        mp_int(20),
        mp_int(21),
        mp_int(30),
        mp_int(31),
        mp_int(32),
        mp_int(33),
    ])]);
    let var_w = mp_arr(&[mp_str("w"), mp_int(1), mp_int(40)]);
    let var_t = mp_arr(&[mp_str("t"), mp_int(1), mp_int(41)]);
    let lit_w = mp_lit_length(0.14);
    let lit_t = mp_lit_length(0.002);

    // Expression AST: w + 2 * t = 0.144 m (144 mm).
    let op_mul = mp_lit_int(2);
    let lit_two = mp_lit_real(2.0);
    let ref_t = mp_arr(&[mp_str("t")]);
    let expr_mul = mp_step4(72, "", "ArithmeticBinaryOperation", &[50, 51, 52]);
    let op_add = mp_lit_int(0);
    let ref_w = mp_arr(&[mp_str("w")]);
    let expr_add = mp_step4(72, "", "ArithmeticBinaryOperation", &[54, 55, 53]);
    let wrap_add = mp_arr(&[mp_int(0), mp_int(56)]);

    // MaterializeSketchPlane -> sketch controller 77.
    let lit_sk77 = mp_lit_sketch(77);
    let step_sk = mp_step4(72, "Base Sketch", "MaterializeSketchPlane", &[60]);

    // Shared extrude literals.
    let lit_prof = mp_lit_list(&[mp_inner_name(100)]);
    let lit_draft = mp_lit_angle(0.087_266_462_599_716_47); // 5 deg in rad
    let lit_draft_zero = mp_lit_angle(0.0);
    let lit_empty_names = mp_lit_list(&[]);
    let lit_targets = mp_lit_list(&[mp_inner_name(200)]);
    let lit_zero_i = mp_lit_int(0);
    let lit_one_i = mp_lit_int(1);
    let lit_two_i = mp_lit_int(2);
    let lit_three_i = mp_lit_int(3);
    let lit_false = mp_lit_bool(false);
    let lit_offset = mp_lit_length(0.005);
    let lit_dist = mp_lit_length(0.02);
    let lit_to_face = mp_lit_name(201);
    let lit_zero_len = mp_lit_length(0.0);
    let lit_unset = mp_lit_unset();

    // Step 31: Extrude NewBody driven by wrapped expression AST, inner-loop profile, draft.
    let step_ext_expr = mp_step4(
        72,
        "Body Extrude",
        "Extrude",
        &[70, 57, 71, 73, 75, 75, 73, 79, 75, 75, 75, 81, 82, 81, 82],
    );
    // Step 32: Extrude Cut (mode=3), symmetric (p9=1), start offset (p10=1, p11=5 mm).
    let step_ext_sym_off = mp_step4(
        72,
        "Offset Cut",
        "Extrude",
        &[70, 80, 72, 73, 75, 78, 74, 79, 75, 76, 76, 83, 82, 81, 82],
    );
    // Step 33: Extrude Join (mode=1), to-face (p10=2, p12=name 201).
    let step_ext_to_face = mp_step4(
        72,
        "Join To Face",
        "Extrude",
        &[70, 80, 72, 73, 75, 76, 74, 79, 75, 75, 77, 81, 84, 81, 82],
    );

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root)]),
                (2, vec![Field::Int(20), Field::Int(4), Field::Blob(&var_w)]),
                (3, vec![Field::Int(21), Field::Int(4), Field::Blob(&var_t)]),
                (4, vec![Field::Int(30), Field::Int(2), Field::Blob(&step_sk)]),
                (5, vec![Field::Int(31), Field::Int(2), Field::Blob(&step_ext_expr)]),
                (6, vec![Field::Int(32), Field::Int(2), Field::Blob(&step_ext_sym_off)]),
                (7, vec![Field::Int(33), Field::Int(2), Field::Blob(&step_ext_to_face)]),
                (8, vec![Field::Int(40), Field::Int(3), Field::Blob(&lit_w)]),
                (9, vec![Field::Int(41), Field::Int(3), Field::Blob(&lit_t)]),
                (10, vec![Field::Int(50), Field::Int(3), Field::Blob(&op_mul)]),
                (11, vec![Field::Int(51), Field::Int(3), Field::Blob(&lit_two)]),
                (12, vec![Field::Int(52), Field::Int(5), Field::Blob(&ref_t)]),
                (13, vec![Field::Int(53), Field::Int(2), Field::Blob(&expr_mul)]),
                (14, vec![Field::Int(54), Field::Int(3), Field::Blob(&op_add)]),
                (15, vec![Field::Int(55), Field::Int(5), Field::Blob(&ref_w)]),
                (16, vec![Field::Int(56), Field::Int(2), Field::Blob(&expr_add)]),
                (17, vec![Field::Int(57), Field::Int(6), Field::Blob(&wrap_add)]),
                (18, vec![Field::Int(60), Field::Int(3), Field::Blob(&lit_sk77)]),
                (19, vec![Field::Int(70), Field::Int(3), Field::Blob(&lit_prof)]),
                (20, vec![Field::Int(71), Field::Int(3), Field::Blob(&lit_draft)]),
                (21, vec![Field::Int(72), Field::Int(3), Field::Blob(&lit_draft_zero)]),
                (22, vec![Field::Int(73), Field::Int(3), Field::Blob(&lit_empty_names)]),
                (23, vec![Field::Int(74), Field::Int(3), Field::Blob(&lit_targets)]),
                (24, vec![Field::Int(75), Field::Int(3), Field::Blob(&lit_zero_i)]),
                (25, vec![Field::Int(76), Field::Int(3), Field::Blob(&lit_one_i)]),
                (26, vec![Field::Int(77), Field::Int(3), Field::Blob(&lit_two_i)]),
                (27, vec![Field::Int(78), Field::Int(3), Field::Blob(&lit_three_i)]),
                (28, vec![Field::Int(79), Field::Int(3), Field::Blob(&lit_false)]),
                (29, vec![Field::Int(80), Field::Int(3), Field::Blob(&lit_dist)]),
                (30, vec![Field::Int(81), Field::Int(3), Field::Blob(&lit_zero_len)]),
                (31, vec![Field::Int(82), Field::Int(3), Field::Blob(&lit_unset)]),
                (32, vec![Field::Int(83), Field::Int(3), Field::Blob(&lit_offset)]),
                (33, vec![Field::Int(84), Field::Int(3), Field::Blob(&lit_to_face)]),
            ],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER, Type INTEGER, Version INTEGER, Data TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(100), Field::Int(3), Field::Int(1), Field::Text(r#"{"finsOfInnerLoops":[[1,2]]}"#)]),
                (2, vec![Field::Int(200), Field::Int(5), Field::Int(1), Field::Text("{}")]),
                (3, vec![Field::Int(201), Field::Int(6), Field::Int(1), Field::Text("{}")]),
            ],
        },
    ]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(
            &mut Cursor::new(&archive),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    let report = decoded.report();

    assert_eq!(ir.design.parameters.len(), 3);
    let expr_param = ir
        .design
        .parameters
        .iter()
        .find(|p| p.owner.is_some())
        .expect("feature-owned expression parameter");
    assert!(matches!(
        expr_param.value,
        Some(ParameterValue::Number(v)) if (v.get() - 144.0).abs() < 1e-9
    ));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryExpressionPartial.matches(loss)));

    let FeatureOperation::Sketch(sk_id) = &ir.design.features[0].definition.operation else {
        panic!("expected sketch link feature");
    };
    assert_eq!(sk_id, &crate::history::ids::sketch_id_for_controller(77));

    let FeatureOperation::Extrude(ext_expr) = &ir.design.features[1].definition.operation else {
        panic!("expected extrude 1");
    };
    assert_eq!(ext_expr.loops, Some(LoopNesting::Alternate));
    assert!(matches!(ext_expr.output.boolean, Some(Boolean::NewBody)));
    assert!(matches!(
        &ext_expr.span,
        Some(Span::Between { end, .. })
            if matches!(end.as_ref(), Limit::Amount(Dimension::Parameter(pid)) if pid == &expr_param.id)
    ));
    assert!(matches!(
        &ext_expr.draft,
        Some(d) if matches!(d.end, Some(Dimension::Literal(a)) if (a.get() - 0.087_266_462_599_716_47).abs() < 1e-12)
    ));

    let FeatureOperation::Extrude(ext_sym) = &ir.design.features[2].definition.operation else {
        panic!("expected extrude 2");
    };
    assert!(matches!(
        &ext_sym.origin,
        Some(ExtrudeOrigin::Offset(Dimension::Literal(l))) if (l.get() - 5.0).abs() < 1e-9
    ));
    assert!(matches!(
        &ext_sym.span,
        Some(Span::Symmetric {
            measure: Some(SymmetricMeasure::PerSide),
            ..
        })
    ));
    assert!(matches!(
        ext_sym.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));

    let FeatureOperation::Extrude(ext_face) = &ir.design.features[3].definition.operation else {
        panic!("expected extrude 3");
    };
    assert!(matches!(
        &ext_face.span,
        Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::ToGeometry { .. })
    ));
    assert!(matches!(
        ext_face.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    ));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryExtrudeOptionPartial.matches(loss)));
}

#[test]
fn decodes_import_delete_and_transform_move_copy_and_relative_delta() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    use cadmpeg_ir::design::ops::body::{Retention, TransformMode, TransformStep};

    let root = mp_arr(&[mp_arr(&[
        mp_int(10),
        mp_int(11),
        mp_int(12),
        mp_int(13),
        mp_int(14),
        mp_int(15),
    ])]);

    let lit_imp = mp_lit_list(&[mp_inner_import(9)]);
    let lit_body_list = mp_lit_list(&[mp_inner_name(300)]);
    let lit_face_list = mp_lit_list(&[mp_inner_name(301)]);
    let lit_empty = mp_lit_list(&[]);
    let lit_false = mp_lit_bool(false);
    let lit_true = mp_lit_bool(true);
    let frame_a = mp_frame_map(0, Some([0.0, 0.0, 0.0]), [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let frame_b = mp_frame_map(0, Some([0.01, 0.0, 0.0]), [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let frame_rel_start = mp_frame_map(12, None, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let frame_rel_end = mp_frame_map(
        0,
        Some([0.0, 0.0, -0.038]),
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    );

    let step_imp = mp_step4(72, "Import", "MaterializeImportedBodies", &[40]);
    let step_del_body = mp_step4(72, "Delete Body", "Delete", &[41]);
    let step_del_face = mp_step4(72, "Delete Face", "Delete", &[42]);
    let step_move = mp_step4(72, "Move Body", "Transform", &[41, 43, 43, 46, 47, 44]);
    let step_copy = mp_step4(72, "Copy Body", "Transform", &[41, 43, 43, 48, 49, 45]);
    let step_move_face = mp_step4(72, "Move Face", "Transform", &[43, 42, 43, 46, 47, 44]);

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root)]),
                (2, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_imp)]),
                (3, vec![Field::Int(11), Field::Int(2), Field::Blob(&step_del_body)]),
                (4, vec![Field::Int(12), Field::Int(2), Field::Blob(&step_del_face)]),
                (5, vec![Field::Int(13), Field::Int(2), Field::Blob(&step_move)]),
                (6, vec![Field::Int(14), Field::Int(2), Field::Blob(&step_copy)]),
                (7, vec![Field::Int(15), Field::Int(2), Field::Blob(&step_move_face)]),
                (8, vec![Field::Int(40), Field::Int(3), Field::Blob(&lit_imp)]),
                (9, vec![Field::Int(41), Field::Int(3), Field::Blob(&lit_body_list)]),
                (10, vec![Field::Int(42), Field::Int(3), Field::Blob(&lit_face_list)]),
                (11, vec![Field::Int(43), Field::Int(3), Field::Blob(&lit_empty)]),
                (12, vec![Field::Int(44), Field::Int(3), Field::Blob(&lit_false)]),
                (13, vec![Field::Int(45), Field::Int(3), Field::Blob(&lit_true)]),
                (14, vec![Field::Int(46), Field::Int(3), Field::Blob(&frame_a)]),
                (15, vec![Field::Int(47), Field::Int(3), Field::Blob(&frame_b)]),
                (16, vec![Field::Int(48), Field::Int(3), Field::Blob(&frame_rel_start)]),
                (17, vec![Field::Int(49), Field::Int(3), Field::Blob(&frame_rel_end)]),
            ],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER, Type INTEGER, Version INTEGER, Data TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(300), Field::Int(5), Field::Int(1), Field::Text("{}")]),
                (2, vec![Field::Int(301), Field::Int(6), Field::Int(1), Field::Text("{}")]),
            ],
        },
    ]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let decoded = Shapr3dCodec
        .decode(
            &mut Cursor::new(&archive),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    let report = decoded.report();

    assert!(matches!(
        &ir.design.features[0].definition.operation,
        FeatureOperation::Stored {
            origin: StoredOrigin::Imported {},
            ..
        }
    ));
    assert!(matches!(
        &ir.design.features[1].definition.operation,
        FeatureOperation::DeleteBodies(del) if del.retain == Some(Retention::DeleteSelected)
    ));
    assert!(matches!(
        &ir.design.features[2].definition.operation,
        FeatureOperation::DeleteFaces(_)
    ));
    let FeatureOperation::TransformBodies(mv) = &ir.design.features[3].definition.operation else {
        panic!("expected body move");
    };
    assert_eq!(mv.mode, Some(TransformMode::Move));
    assert!(matches!(
        mv.transformation.steps.as_slice(),
        [TransformStep::FrameToFrame { .. }]
    ));
    let FeatureOperation::TransformBodies(cp) = &ir.design.features[4].definition.operation else {
        panic!("expected body copy");
    };
    assert!(matches!(
        cp.mode,
        Some(TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            ..
        })
    ));
    assert!(matches!(
        cp.transformation.steps.as_slice(),
        [TransformStep::Components { delta: [Some(_), Some(_), Some(Dimension::Literal(dz))], .. }]
            if (dz.get() + 38.0).abs() < 1e-9
    ));
    assert!(matches!(
        &ir.design.features[5].definition.operation,
        FeatureOperation::MoveFaces(_)
    ));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryTransformPartial.matches(loss)));
    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryReferenceUnresolved.matches(loss)));
}

#[test]
fn verifies_backward_main_line_deltas_and_allows_offline_branch_links() {
    use cadmpeg_parasolid::test_support::replay::{DeltasStream, Mark};
    use cadmpeg_parasolid::test_support::transmit::transmit_header_of;

    fn build_delta(
        current: (u32, u32, u32, u32, u32, bool, u32),
        stored: &[(u32, u32, u32, u32, u32, bool, u32)],
    ) -> Vec<u8> {
        let mut out = transmit_header_of(
            b": TRANSMIT FILE (deltas) created by test",
            b"SCH_1_13006",
            None,
        );
        let write_ref = |buf: &mut Vec<u8>, value: u32| {
            buf.extend_from_slice(&u16::try_from(value).unwrap().to_be_bytes());
        };
        let write_pmark = |buf: &mut Vec<u8>, spec: (u32, u32, u32, u32, u32, bool, u32)| {
            let (xmt, prec, foll, nsib, psib, fwd, ident) = spec;
            for v in [xmt, prec, foll, nsib, psib] {
                write_ref(buf, v);
            }
            buf.extend_from_slice(&[0; 16]);
            buf.push(u8::from(fwd));
            buf.extend_from_slice(&ident.to_be_bytes());
        };
        out.extend_from_slice(&3_u16.to_be_bytes());
        write_ref(&mut out, 2);
        write_ref(&mut out, current.0);
        out.extend_from_slice(&current.6.to_be_bytes());
        out.extend_from_slice(&4_u16.to_be_bytes());
        write_pmark(&mut out, current);
        out.extend_from_slice(&[0, 1, 0, 1]);
        out.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
        out.extend_from_slice(&[0, 1, 0, 1]);
        for &spec in stored {
            out.extend_from_slice(&4_u16.to_be_bytes());
            write_pmark(&mut out, spec);
        }
        out.extend_from_slice(&[0, 1, 0, 1]);
        out
    }

    let cube = cube_stream();
    let decode_with_delta = |delta: &[u8]| {
        let db = sqlite_db_with_tables(&[TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Blob(&cube), Field::Blob(delta)])],
        }]);
        let archive = zip_archive(&[("workspace", &db)], true);
        Shapr3dCodec
            .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
            .unwrap()
    };

    // Offline following, sibling, and ancestor links do not make the partition stale.
    let with_following = build_delta((10, 11, 99, 1, 1, false, 3), &[(11, 1, 1, 1, 1, false, 2)]);
    let decoded = decode_with_delta(&with_following);
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !Shapr3dLossCode::BodyDeltaUnverified.matches(loss)));

    let with_sibling = build_delta((10, 11, 1, 98, 1, false, 3), &[(11, 1, 1, 1, 1, false, 2)]);
    let decoded = decode_with_delta(&with_sibling);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !Shapr3dLossCode::BodyDeltaUnverified.matches(loss)));

    let with_ancestor_offline =
        build_delta((10, 11, 1, 1, 1, false, 3), &[(11, 1, 97, 96, 1, false, 2)]);
    let decoded = decode_with_delta(&with_ancestor_offline);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !Shapr3dLossCode::BodyDeltaUnverified.matches(loss)));

    // Forward delta or broken backward main line still charges body.delta-unverified.
    let forward = build_delta((10, 11, 1, 1, 1, true, 3), &[(11, 1, 1, 1, 1, false, 2)]);
    let decoded = decode_with_delta(&forward);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodyDeltaUnverified.matches(loss)));

    let broken_main_line = DeltasStream::new(Mark {
        xmt: 10,
        preceding: 55,
        identifier: 3,
    })
    .terminator()
    .map(&[])
    .terminator()
    .terminator()
    .finish();
    let decoded = decode_with_delta(&broken_main_line);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodyDeltaUnverified.matches(loss)));
}

#[test]
fn excludes_consumed_partitions_from_persisted_calls_across_layouts() {
    let cube = cube_stream();
    // Root node 1 with child nodes [10, 11].
    let root_props = br#"{"children":[10,11]}"#;
    // 6-slot PersistedCalls key [10, [0]] and [11, [0]].
    // Entry helper: [pid, [true, [[true, 2], after]]]
    // pid 1: after = [false] in call 10, stays removed.
    // pid 2: after = [false] in call 10, revived with [true, 5] in call 11.
    // pid 3: after = [true, 3] in call 10, kept.
    let key_10: [u8; 4] = [0x92, 10, 0x91, 0];
    let key_11: [u8; 4] = [0x92, 11, 0x91, 0];
    // [0, [0], [true, [[], [[1,[true,[[true,2],[false]]]], [2,[true,[[true,2],[false]]]], [3,[true,[[true,2],[true,3]]]]]]], [false], [false], [false]]
    let call_10: Vec<u8> = vec![
        0x96, 0, 0x91, 0, 0x92, 0xc3, 0x93, 0x90, 0x93, 0x92, 1, 0x92, 0xc3, 0x92, 0x92, 0xc3, 2,
        0x91, 0xc2, 0x92, 2, 0x92, 0xc3, 0x92, 0x92, 0xc3, 2, 0x91, 0xc2, 0x92, 3, 0x92, 0xc3,
        0x92, 0x92, 0xc3, 2, 0x92, 0xc3, 3, 0x90, 0x91, 0xc2, 0x91, 0xc2, 0x91, 0xc2,
    ];
    let call_11: Vec<u8> = vec![
        0x96, 0, 0x91, 0, 0x92, 0xc3, 0x93, 0x90, 0x91, 0x92, 2, 0x92, 0xc3, 0x92, 0x92, 0xc3, 4,
        0x92, 0xc3, 5, 0x90, 0x91, 0xc2, 0x91, 0xc2, 0x91, 0xc2,
    ];
    let db_brb = sqlite_db_with_tables(&[
        TableData {
            name: "BodyRevisionBlocks",
            sql: "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER, ChunkIndex INTEGER, Block BLOB, Phase INTEGER, IsDeleted INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&cube), Field::Int(2), Field::Int(0)]),
                (2, vec![Field::Int(2), Field::Int(0), Field::Blob(&cube), Field::Int(2), Field::Int(0)]),
                (3, vec![Field::Int(3), Field::Int(0), Field::Blob(&cube), Field::Int(2), Field::Int(0)]),
            ],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(0), Field::Blob(root_props)])],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(RowID INTEGER PRIMARY KEY, CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Blob(&key_10), Field::Blob(&call_10)]),
                (2, vec![Field::Int(2), Field::Blob(&key_11), Field::Blob(&call_11)]),
            ],
        },
    ]);
    let archive_brb = zip_archive(&[("workspace", &db_brb)], true);
    let decoded_brb = Shapr3dCodec
        .decode(&mut Cursor::new(&archive_brb), &DecodeOptions::default())
        .unwrap();
    let mut ids: Vec<&str> = decoded_brb
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.as_str())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, vec!["shapr3d:p2:body#2", "shapr3d:p3:body#2"]);

    // 3-slot PersistedCalls with IsDeleted=0 and mark=i32::MAX still drops records with after=[false].
    // [0, [0], [true, [[[1, 2147483647], [2, 2147483647]], [], [[0, [true, 4], [false]], [1, [true, 2], [true, 3]]]]]]
    let mut call_3slot: Vec<u8> = vec![0x93, 0, 0x91, 0, 0x92, 0xc3, 0x93, 0x92, 0x92, 1, 0xd2];
    call_3slot.extend_from_slice(&i32::MAX.to_be_bytes());
    call_3slot.extend_from_slice(&[0x92, 2, 0xd2]);
    call_3slot.extend_from_slice(&i32::MAX.to_be_bytes());
    call_3slot.extend_from_slice(&[
        0x90, 0x92, 0x93, 0, 0x92, 0xc3, 4, 0x91, 0xc2, 0x93, 1, 0x92, 0xc3, 2, 0x92, 0xc3, 3,
    ]);
    let db_brp = sqlite_db_with_tables(&[
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB, Phase INTEGER, IsDeleted INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Blob(&cube), Field::Null, Field::Int(2), Field::Int(0)]),
                (2, vec![Field::Int(2), Field::Blob(&cube), Field::Null, Field::Int(2), Field::Int(0)]),
            ],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(0), Field::Blob(root_props)])],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(RowID INTEGER PRIMARY KEY, CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Blob(&key_10), Field::Blob(&call_3slot)])],
        },
    ]);
    let archive_brp = zip_archive(&[("workspace", &db_brp)], true);
    let decoded_brp = Shapr3dCodec
        .decode(&mut Cursor::new(&archive_brp), &DecodeOptions::default())
        .unwrap();
    let ids_brp: Vec<&str> = decoded_brp
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.as_str())
        .collect();
    assert_eq!(ids_brp, vec!["shapr3d:p2:body#2"]);
}

#[test]
fn reuses_history_names_across_items_and_history_without_capping_sketches() {
    let history_rows: Vec<_> = (1_u64..=550)
        .map(|id| {
            (
                id,
                vec![
                    Field::Int(i64::try_from(id).unwrap()),
                    Field::Int(0),
                    Field::Int(0),
                    Field::Text(""),
                ],
            )
        })
        .collect();
    let line_json =
        r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let db = sqlite_db_with_tables(&[
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER, Type INTEGER, Version INTEGER, Data TEXT)",
            without_rowid: false,
            rows: history_rows,
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1),
                    Field::Int(0),
                    Field::Text("[]"),
                ],
            )],
        },
        TableData {
            name: "SketchControllers",
            sql: "CREATE TABLE SketchControllers(SketchID INT PRIMARY KEY, Name TEXT, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(10),
                    Field::Text("Profile"),
                    Field::Int(0),
                    Field::Int(0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(1.0),
                    Field::Float(1.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                ],
            )],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID INT PRIMARY KEY, SketchID INT, Data BLOB, IsMissingReference INT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1),
                    Field::Int(10),
                    Field::Blob(line_json.as_bytes()),
                    Field::Int(0),
                ],
            )],
        },
    ]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &options)
        .unwrap();
    assert_eq!(decoded.ir().design.sketches.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !Shapr3dLossCode::WorkspaceScanCapped.matches(loss)
            && !Shapr3dLossCode::SketchScanCapped.matches(loss)));
}

#[test]
fn omits_slot3_removed_partitions_and_emits_shared_partition_instances() {
    use crate::msgpack::test_encode;

    let cube = cube_stream();
    let mp_bytes = |build: &dyn Fn(&mut Vec<u8>)| {
        let mut out = Vec::new();
        build(&mut out);
        out
    };
    let tx_a = msgpack_transform_matrix([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.05, 0.0, 0.0, 1.0,
    ]);
    let tx_b = msgpack_transform_matrix([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -0.05, 0.0, 0.0, 1.0,
    ]);
    let tx_copy = msgpack_transform_matrix([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.08, 0.0, 1.0,
    ]);
    let root_mp = mp_bytes(&|b| {
        test_encode::write_array_len(b, 2);
        test_encode::write_str(b, "<root>");
        test_encode::write_array_len(b, 3);
        test_encode::write_i64(b, 10);
        test_encode::write_i64(b, 20);
        test_encode::write_i64(b, 30);
    });
    let mk_step = |display: &'static str, op: &'static str, params: &'static [i64]| {
        mp_bytes(&|b| {
            test_encode::write_array_len(b, 5);
            test_encode::write_i64(b, 1);
            test_encode::write_i64(b, 95);
            test_encode::write_str(b, display);
            test_encode::write_str(b, op);
            test_encode::write_array_len(b, params.len());
            for &p in params {
                test_encode::write_i64(b, p);
            }
        })
    };
    let step_imp = mk_step("Import", "MaterializeImportedBodies", &[100]);
    let step_copy = mk_step("Copy", "Transform", &[]);
    let step_del = mk_step("Delete", "Delete", &[]);
    let lit_imp_list = mp_bytes(&|b| {
        test_encode::write_array_len(b, 1);
        test_encode::write_array_len(b, 1);
        test_encode::write_array_len(b, 2);
        test_encode::write_i64(b, 9);
        test_encode::write_array_len(b, 3);
        for imp in [1, 2, 3] {
            test_encode::write_array_len(b, 1);
            test_encode::write_array_len(b, 2);
            test_encode::write_i64(b, 11);
            test_encode::write_i64(b, imp);
        }
    });
    let key_10 = mp_bytes(&|b| {
        test_encode::write_array_len(b, 2);
        test_encode::write_i64(b, 10);
        test_encode::write_array_len(b, 1);
        test_encode::write_i64(b, 0);
    });
    let key_20 = mp_bytes(&|b| {
        test_encode::write_array_len(b, 2);
        test_encode::write_i64(b, 20);
        test_encode::write_array_len(b, 1);
        test_encode::write_i64(b, 2);
    });
    let key_30 = mp_bytes(&|b| {
        test_encode::write_array_len(b, 2);
        test_encode::write_i64(b, 30);
        test_encode::write_array_len(b, 1);
        test_encode::write_i64(b, 0);
    });
    // Import creates: imp=1 -> p200 tag=1, imp=2 -> p200 tag=2, imp=3 -> p100 tag=3, imp=4 -> p200 tag=4 (later removed).
    let call_imp = mp_bytes(&|b| {
        test_encode::write_array_len(b, 6);
        test_encode::write_i64(b, 0);
        test_encode::write_array_len(b, 1);
        test_encode::write_i64(b, 0);
        for _ in 0..3 {
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
        }
        test_encode::write_array_len(b, 2);
        test_encode::write_bool(b, true);
        test_encode::write_array_len(b, 1);
        test_encode::write_array_len(b, 4);
        for (imp, pid, tag) in [(1, 200, 1), (2, 200, 2), (3, 100, 3), (4, 200, 4)] {
            test_encode::write_array_len(b, 4);
            test_encode::write_i64(b, imp);
            test_encode::write_i64(b, pid);
            test_encode::write_i64(b, 3);
            test_encode::write_i64(b, tag);
        }
    });
    // Copy step creates tag=5 copied from tag=1 with +80 mm Y offset.
    let call_copy = mp_bytes(&|b| {
        test_encode::write_array_len(b, 6);
        test_encode::write_i64(b, 0);
        test_encode::write_array_len(b, 1);
        test_encode::write_i64(b, 0);
        test_encode::write_array_len(b, 2);
        test_encode::write_bool(b, false);
        test_encode::write_nil(b);
        test_encode::write_array_len(b, 2);
        test_encode::write_bool(b, true);
        test_encode::write_array_len(b, 2);
        test_encode::write_array_len(b, 1);
        b.extend_from_slice(&tx_copy);
        test_encode::write_array_len(b, 1);
        test_encode::write_array_len(b, 3);
        test_encode::write_i64(b, 5);
        test_encode::write_array_len(b, 2);
        test_encode::write_bool(b, true);
        test_encode::write_i64(b, 1);
        test_encode::write_array_len(b, 2);
        test_encode::write_bool(b, true);
        test_encode::write_i64(b, 0);
        for _ in 0..2 {
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
        }
    });
    // Delete step removes tag=3 (sole owner of p100) and tag=4 (sibling on p200; p200 must stay live).
    let call_del = mp_bytes(&|b| {
        test_encode::write_array_len(b, 6);
        test_encode::write_i64(b, 0);
        test_encode::write_array_len(b, 1);
        test_encode::write_i64(b, 0);
        test_encode::write_array_len(b, 2);
        test_encode::write_bool(b, false);
        test_encode::write_nil(b);
        test_encode::write_array_len(b, 2);
        test_encode::write_bool(b, true);
        test_encode::write_array_len(b, 2);
        test_encode::write_array_len(b, 0);
        test_encode::write_array_len(b, 2);
        for tag in [3, 4] {
            test_encode::write_array_len(b, 3);
            test_encode::write_i64(b, tag);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
        }
        for _ in 0..2 {
            test_encode::write_array_len(b, 2);
            test_encode::write_bool(b, false);
            test_encode::write_nil(b);
        }
    });

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "BodyRevisionBlocks",
            sql: "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER, ChunkIndex INTEGER, Block BLOB, Phase INTEGER, IsDeleted INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(100), Field::Int(0), Field::Blob(&cube), Field::Int(2), Field::Int(0)]),
                (2, vec![Field::Int(200), Field::Int(0), Field::Blob(&cube), Field::Int(2), Field::Int(0)]),
                (3, vec![Field::Int(300), Field::Int(0), Field::Blob(&cube), Field::Int(0), Field::Int(0)]),
            ],
        },
        TableData {
            name: "HistoryImportedBodies",
            sql: "CREATE TABLE HistoryImportedBodies(ImportedBodyID INTEGER PRIMARY KEY, Transform BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Blob(&tx_a)]),
                (2, vec![Field::Int(2), Field::Blob(&tx_b)]),
                (3, vec![Field::Int(3), Field::Blob(&tx_a)]),
                (4, vec![Field::Int(4), Field::Blob(&tx_a)]),
            ],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root_mp)]),
                (10, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_imp)]),
                (20, vec![Field::Int(20), Field::Int(2), Field::Blob(&step_copy)]),
                (30, vec![Field::Int(30), Field::Int(2), Field::Blob(&step_del)]),
                (100, vec![Field::Int(100), Field::Int(3), Field::Blob(&lit_imp_list)]),
            ],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(&key_10), Field::Blob(&call_imp)]),
                (2, vec![Field::Blob(&key_20), Field::Blob(&call_copy)]),
                (3, vec![Field::Blob(&key_30), Field::Blob(&call_del)]),
            ],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(11), Field::Text(r#"{"bodyID":1,"identifier":null}"#), Field::Int(95)]),
                (2, vec![Field::Int(2), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":1}"#), Field::Int(95)]),
                (3, vec![Field::Int(3), Field::Int(11), Field::Text(r#"{"bodyID":2,"identifier":null}"#), Field::Int(95)]),
                (4, vec![Field::Int(4), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":3}"#), Field::Int(95)]),
                (5, vec![Field::Int(5), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":20,"entropy":[2]},"qualifier":4,"sourceTopologyNames":[7]}"#), Field::Int(95)]),
                (6, vec![Field::Int(6), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":20,"entropy":[]},"nameToAnchor":5}"#), Field::Int(95)]),
                (7, vec![Field::Int(7), Field::Int(5), Field::Text(r#"{"originals":[1]}"#), Field::Int(95)]),
            ],
        },
        TableData {
            name: "Metadata",
            sql: "CREATE TABLE Metadata(MetadataID INTEGER PRIMARY KEY, MetadataTypeID INTEGER, Data TEXT)",
            without_rowid: false,
            rows: vec![
                (10, vec![Field::Int(10), Field::Int(0), Field::Text("First")]),
                (11, vec![Field::Int(11), Field::Int(1), Field::Text("0")]),
                (12, vec![Field::Int(12), Field::Int(0), Field::Text("Second")]),
                (13, vec![Field::Int(13), Field::Int(1), Field::Text("1")]),
                (14, vec![Field::Int(14), Field::Int(0), Field::Text("CopyFirst")]),
                (15, vec![Field::Int(15), Field::Int(3), Field::Text("")]),
            ],
        },
        TableData {
            name: "MetadataAssignments",
            sql: "CREATE TABLE MetadataAssignments(NameID INTEGER, MetadataID INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(2), Field::Int(10)]),
                (2, vec![Field::Int(2), Field::Int(11)]),
                (3, vec![Field::Int(4), Field::Int(12)]),
                (4, vec![Field::Int(4), Field::Int(13)]),
                (5, vec![Field::Int(6), Field::Int(14)]),
                (6, vec![Field::Int(6), Field::Int(15)]),
            ],
        },
        TableData {
            name: "HistoryFolders",
            sql: "CREATE TABLE HistoryFolders(FolderID TEXT, FolderName TEXT, Hidden INTEGER, NamedChildren BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("root"), Field::Text("root"), Field::Int(0), Field::Text(r#"{"elements":[{"id":"grp","type":0}]}"#)]),
                (2, vec![Field::Text("grp"), Field::Text("Copies"), Field::Int(0), Field::Text(r#"{"elements":[{"id":15,"type":6}]}"#)]),
            ],
        },
    ]);
    let archive = zip_archive(&[("workspace", &db)], true);
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&archive), &options)
        .unwrap();
    let ir = decoded.ir();
    let bodies = &ir.geometry.bodies;
    assert_eq!(bodies.len(), 3);
    assert!(bodies.iter().all(|b| !b.id.as_str().contains(":p100")));
    let b1 = bodies
        .iter()
        .find(|b| b.id.as_str().contains("p200t1"))
        .unwrap();
    let b2 = bodies
        .iter()
        .find(|b| b.id.as_str().contains("p200t2"))
        .unwrap();
    let b5 = bodies
        .iter()
        .find(|b| b.id.as_str().contains("p200t5"))
        .unwrap();
    assert_eq!(b1.name.as_deref(), Some("First"));
    assert_eq!(b1.visible, Some(true));
    assert!((b1.transform.unwrap().rows()[0][3] - 50.0).abs() < 1e-9);
    assert_eq!(b2.name.as_deref(), Some("Second"));
    assert_eq!(b2.visible, Some(false));
    assert!((b2.transform.unwrap().rows()[0][3] + 50.0).abs() < 1e-9);
    assert_eq!(b5.name.as_deref(), Some("CopyFirst"));
    assert!((b5.transform.unwrap().rows()[0][3] - 50.0).abs() < 1e-9);
    assert!((b5.transform.unwrap().rows()[1][3] - 80.0).abs() < 1e-9);
    assert_eq!(ir.model.presentation_layers.len(), 1);
    assert_eq!(ir.model.presentation_layers[0].items.len(), 1);

    // History references only live bodies and states removed import 3.
    let live_ids: std::collections::BTreeSet<&str> = bodies.iter().map(|b| b.id.as_str()).collect();
    let stored = ir
        .design
        .features
        .iter()
        .find_map(|f| match &f.definition.operation {
            cadmpeg_ir::design::feature::FeatureOperation::Stored {
                bodies,
                native_options,
                ..
            } => Some((bodies.as_deref(), native_options)),
            _ => None,
        })
        .unwrap();
    assert_eq!(stored.0.unwrap().len(), 2);
    assert!(stored
        .0
        .unwrap()
        .iter()
        .all(|id| live_ids.contains(id.as_str())));
    assert!(stored
        .1
        .keys()
        .any(|k| k.as_str() == "shapr3d:removed_imported_body_ids"));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodyRevisionUncommitted.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::ItemPlacementAssumed.matches(loss)));
}

#[test]
fn falls_through_deleted_blocks_handles_tombstones_inline_import_single_root_and_errors() {
    let cube = cube_stream();
    // All-deleted BodyRevisionBlocks falls through to Shapes.
    let fallthrough_db = sqlite_db_with_tables(&[
        TableData {
            name: "BodyRevisionBlocks",
            sql: "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER, ChunkIndex INTEGER, Block BLOB, Phase INTEGER, IsDeleted INTEGER)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Int(1), Field::Int(0), Field::Blob(b"bad"), Field::Int(2), Field::Int(1)],
            )],
        },
        TableData {
            name: "Shapes",
            sql: "CREATE TABLE Shapes(ShapeID BLOB, ShapeData BLOB, Hidden BOOL, ShapeName BLOB)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Blob(b"\x01"), Field::Blob(&cube), Field::Int(0), Field::Text("Live")],
            )],
        },
    ]);
    let fallthrough = zip_archive(&[("workspace", &fallthrough_db)], true);
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(&fallthrough), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);

    // Higher-phase IsDeleted=1 supersedes lower-phase live row in BodyRevisionPartitions.
    let tombstone_db = sqlite_db_with_tables(&[TableData {
        name: "BodyRevisionPartitions",
        sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER, Block BLOB, Deltas BLOB, Phase INTEGER, IsDeleted INTEGER)",
        without_rowid: false,
        rows: vec![
            (1, vec![Field::Int(10), Field::Blob(&cube), Field::Null, Field::Int(0), Field::Int(0)]),
            (2, vec![Field::Int(10), Field::Null, Field::Null, Field::Int(2), Field::Int(1)]),
        ],
    }]);
    let tomb_archive = zip_archive(&[("workspace", &tombstone_db)], true);
    let decoded_tomb = Shapr3dCodec
        .decode(&mut Cursor::new(&tomb_archive), &DecodeOptions::default())
        .unwrap();
    assert!(decoded_tomb.ir().geometry.bodies.is_empty());

    // HistoryImportedBodies with NULL ImportedPrototypeID falls back to inline BodyData
    // and rejects non-rigid Transform via shared msgpack validation.
    let non_rigid = msgpack_transform_matrix([
        2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);
    let inline_db = sqlite_db_with_tables(&[TableData {
        name: "HistoryImportedBodies",
        sql: "CREATE TABLE HistoryImportedBodies(ImportedBodyID INTEGER PRIMARY KEY, ImportedPrototypeID INTEGER, BodyData BLOB, Transform BLOB)",
        without_rowid: false,
        rows: vec![(
            7,
            vec![Field::Int(7), Field::Null, Field::Blob(&cube), Field::Blob(&non_rigid)],
        )],
    }]);
    let inline_archive = zip_archive(&[("workspace", &inline_db)], true);
    let decoded_inline = Shapr3dCodec
        .decode(&mut Cursor::new(&inline_archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded_inline.ir().geometry.bodies.len(), 1);
    assert!(decoded_inline
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodyTransformUnreadable.matches(loss)));

    // Folder-only + sketch workspace uses one root ProductDefinition id.
    let line_json =
        r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let folder_sketch_db = sqlite_db_with_tables(&[
        TableData {
            name: "HistoryFolders",
            sql: "CREATE TABLE HistoryFolders(FolderID TEXT, FolderName TEXT, Hidden INTEGER, NamedChildren BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("root"), Field::Text("root"), Field::Int(0), Field::Text(r#"{"elements":[{"id":"f1","type":0}]}"#)]),
                (2, vec![Field::Text("f1"), Field::Text("Folder"), Field::Int(0), Field::Text(r#"{"elements":[]}"#)]),
            ],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER, Type INTEGER, Data BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(0), Field::Text("{}")])],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: Vec::new(),
        },
        TableData {
            name: "SketchControllers",
            sql: "CREATE TABLE SketchControllers(SketchID INT PRIMARY KEY, Name TEXT, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(10),
                    Field::Text("S"),
                    Field::Int(0),
                    Field::Int(0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                    Field::Float(1.0),
                    Field::Float(1.0),
                    Field::Float(0.0),
                    Field::Float(0.0),
                ],
            )],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID INT PRIMARY KEY, SketchID INT, Data BLOB, IsMissingReference INT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Int(1), Field::Int(10), Field::Blob(line_json.as_bytes()), Field::Int(0)],
            )],
        },
    ]);
    let fs_archive = zip_archive(&[("workspace", &folder_sketch_db)], true);
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded_fs = Shapr3dCodec
        .decode(&mut Cursor::new(&fs_archive), &options)
        .unwrap();
    assert_eq!(decoded_fs.ir().model.product_definitions.len(), 1);
    assert_eq!(
        decoded_fs.ir().model.product_definitions[0].id.as_str(),
        "shapr3d:model:product-definition#root"
    );
    assert!(decoded_fs
        .report()
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::HistoryTreeIncomplete.matches(loss)));
}
