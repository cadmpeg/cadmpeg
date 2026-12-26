// SPDX-License-Identifier: Apache-2.0
//! Replay, shared-partition, fallthrough, and error-path integration tests for
//! [`Shapr3dCodec`].

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::Shapr3dLossCode;
use crate::test_support::{
    cube_stream, msgpack_transform_matrix, sqlite_db_with_tables, zip_archive, Field, TableData,
};
use crate::Shapr3dCodec;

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
