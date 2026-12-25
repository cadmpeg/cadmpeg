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
    sqlite_db, sqlite_db_with_tables, synthetic_modern_shapr, zip_archive, Field, TableData,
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

    assert!(report
        .losses
        .iter()
        .any(|loss| Shapr3dLossCode::BodiesPending.matches(loss)));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "history.decode-pending"));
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
