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
        .any(|loss| loss.code.local_code() == "body.decode-pending"));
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
    let _ = mp_bool(true);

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
