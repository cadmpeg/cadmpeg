// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over synthetic `.shapr` inputs built in code.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::msgpack::test_encode as mp;
use crate::test_support::{
    cube_stream, msgpack_transform_matrix, sqlite_db_with_tables, zip_archive, Field, TableData,
};
use crate::Shapr3dCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-shapr3d golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "shapr", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&Shapr3dCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&Shapr3dCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "zipped_body_and_sketch".to_owned(),
            zipped_body_and_sketch(),
        ),
        (
            "bare_sqlite_legacy_constraints".to_owned(),
            bare_sqlite_legacy_constraints(),
        ),
        ("json_history".to_owned(), json_history()),
        ("msgpack_history".to_owned(), msgpack_history()),
        ("names_folders_colors".to_owned(), names_folders_colors()),
        ("consumed_body_omitted".to_owned(), consumed_body_omitted()),
        ("damaged_database".to_owned(), damaged_database()),
    ]
}

#[test]
fn golden_snapshots_hold() {
    harness().check_inputs(&inputs(), &branches());
}

#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism_inputs(&inputs(), &branches());
}

fn b64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(
            TABLE[usize::try_from((triple >> 18) & 0x3f).unwrap()],
        ));
        out.push(char::from(
            TABLE[usize::try_from((triple >> 12) & 0x3f).unwrap()],
        ));
        if chunk.len() > 1 {
            out.push(char::from(
                TABLE[usize::try_from((triple >> 6) & 0x3f).unwrap()],
            ));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[usize::try_from(triple & 0x3f).unwrap()]));
        } else {
            out.push('=');
        }
    }
    out
}

fn json_lit(raw: &[u8]) -> Vec<u8> {
    format!(r#"{{"literalValue":"{}"}}"#, b64_encode(raw)).into_bytes()
}

fn json_lit_unset() -> Vec<u8> {
    json_lit(&6_u32.to_le_bytes())
}

fn json_lit_bool(flag: bool) -> Vec<u8> {
    let mut raw = 1_u32.to_le_bytes().to_vec();
    raw.push(u8::from(flag));
    json_lit(&raw)
}

fn json_lit_int(value: i32) -> Vec<u8> {
    let mut raw = 4_u32.to_le_bytes().to_vec();
    raw.extend_from_slice(&value.to_le_bytes());
    json_lit(&raw)
}

fn json_lit_f64(value: f64) -> Vec<u8> {
    let mut raw = 3_u32.to_le_bytes().to_vec();
    raw.extend_from_slice(&value.to_le_bytes());
    json_lit(&raw)
}

fn json_lit_sketch(id: u64) -> Vec<u8> {
    let mut raw = 7_u32.to_le_bytes().to_vec();
    raw.extend_from_slice(&id.to_le_bytes());
    json_lit(&raw)
}

fn json_lit_name_list(ids: &[u64]) -> Vec<u8> {
    let mut raw = 0_u32.to_le_bytes().to_vec();
    raw.extend_from_slice(&u64::try_from(ids.len()).unwrap().to_le_bytes());
    for &id in ids {
        raw.extend_from_slice(&5_u32.to_le_bytes());
        raw.extend_from_slice(&id.to_le_bytes());
    }
    json_lit(&raw)
}

fn encode_mp(f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = Vec::new();
    f(&mut out);
    out
}

fn write_mp_i64_array(buf: &mut Vec<u8>, values: &[i64]) {
    mp::write_array_len(buf, values.len());
    for &value in values {
        mp::write_i64(buf, value);
    }
}

fn mp_root(children: &[i64]) -> Vec<u8> {
    encode_mp(|b| {
        mp::write_array_len(b, 1);
        write_mp_i64_array(b, children);
    })
}

fn mp_list(children: &[i64]) -> Vec<u8> {
    mp_root(children)
}

fn mp_step(version: i64, step_name: &str, op_name: &str, params: &[i64]) -> Vec<u8> {
    encode_mp(|b| {
        mp::write_array_len(b, 4);
        mp::write_i64(b, version);
        mp::write_str(b, step_name);
        mp::write_str(b, op_name);
        write_mp_i64_array(b, params);
    })
}

fn mp_var_def(name: &str, kind: i64, value_node: i64) -> Vec<u8> {
    encode_mp(|b| {
        mp::write_array_len(b, 3);
        mp::write_str(b, name);
        mp::write_i64(b, kind);
        mp::write_i64(b, value_node);
    })
}

fn mp_var_ref(name: &str) -> Vec<u8> {
    encode_mp(|b| {
        mp::write_array_len(b, 1);
        mp::write_str(b, name);
    })
}

fn mp_lit_wrap(write_inner: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    encode_mp(|b| {
        mp::write_array_len(b, 1);
        mp::write_array_len(b, 1);
        write_inner(b);
    })
}

fn mp_lit_unset() -> Vec<u8> {
    mp_lit_wrap(|b| {
        mp::write_array_len(b, 1);
        mp::write_i64(b, 0);
    })
}

fn mp_lit_bool(flag: bool) -> Vec<u8> {
    mp_lit_wrap(|b| {
        mp::write_array_len(b, 2);
        mp::write_i64(b, 1);
        mp::write_bool(b, flag);
    })
}

fn mp_lit_int(value: i64) -> Vec<u8> {
    mp_lit_wrap(|b| {
        mp::write_array_len(b, 2);
        mp::write_i64(b, 2);
        mp::write_i64(b, value);
    })
}

fn mp_lit_qty(kind: i64, power: i64, value: f64) -> Vec<u8> {
    mp_lit_wrap(|b| {
        mp::write_array_len(b, 2);
        mp::write_i64(b, 12);
        mp::write_array_len(b, 2);
        mp::write_array_len(b, 2);
        mp::write_i64(b, kind);
        mp::write_i64(b, power);
        mp::write_f64(b, value);
    })
}

fn mp_lit_sketch(id: i64) -> Vec<u8> {
    mp_lit_wrap(|b| {
        mp::write_array_len(b, 2);
        mp::write_i64(b, 10);
        mp::write_i64(b, id);
    })
}

fn mp_lit_name_list(ids: &[i64]) -> Vec<u8> {
    mp_lit_wrap(|b| {
        mp::write_array_len(b, 2);
        mp::write_i64(b, 9);
        mp::write_array_len(b, ids.len());
        for &id in ids {
            mp::write_array_len(b, 1);
            mp::write_array_len(b, 2);
            mp::write_i64(b, 7);
            mp::write_i64(b, id);
        }
    })
}

fn mp_lit_import_list(ids: &[i64]) -> Vec<u8> {
    mp_lit_wrap(|b| {
        mp::write_array_len(b, 2);
        mp::write_i64(b, 9);
        mp::write_array_len(b, ids.len());
        for &id in ids {
            mp::write_array_len(b, 1);
            mp::write_array_len(b, 2);
            mp::write_i64(b, 11);
            mp::write_i64(b, id);
        }
    })
}

fn mp_call_key(node_id: i64) -> Vec<u8> {
    encode_mp(|b| {
        mp::write_array_len(b, 2);
        mp::write_i64(b, node_id);
        mp::write_array_len(b, 1);
        mp::write_i64(b, 0);
    })
}

fn pc6_call_data(pid: i64, tags: &[i64], names: &[i64]) -> Vec<u8> {
    encode_mp(|b| {
        mp::write_array_len(b, 6);
        mp::write_i64(b, 0);
        write_mp_i64_array(b, &[0]);
        mp::write_array_len(b, 2);
        mp::write_bool(b, true);
        mp::write_array_len(b, 3);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 1);
        mp::write_array_len(b, 2);
        mp::write_i64(b, pid);
        mp::write_array_len(b, 2);
        mp::write_bool(b, true);
        mp::write_array_len(b, 7);
        mp::write_i64(b, 0);
        mp::write_array_len(b, 1);
        mp::write_bool(b, true);
        write_mp_i64_array(b, tags);
        write_mp_i64_array(b, names);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 1);
        write_mp_i64_array(b, &[1, 0]);
        for _ in 0..3 {
            mp::write_array_len(b, 2);
            mp::write_bool(b, false);
            mp::write_array_len(b, 0);
        }
    })
}

fn cube_with_face_node_ids() -> (Vec<u8>, u32, u32) {
    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
    use cadmpeg_parasolid::xt::node_kind::NodeKind;
    use cadmpeg_parasolid::xt::topology::Graph;

    let mut cube = cube_stream();
    let patches = {
        let parsed = cadmpeg_parasolid::records::PrimaryRecords::read(&cube)
            .expect("parse cube")
            .expect("cube is primary");
        let mut next_face_node = 1001_u32;
        let mut patches = Vec::<(usize, u32)>::new();
        for node in parsed.nodes() {
            let start = node.range().start;
            let tag = u16::from_be_bytes([cube[start], cube[start + 1]]);
            if tag == 14 {
                patches.push((start + 4, next_face_node));
                next_face_node += 1;
            }
        }
        patches
    };
    for (at, id) in patches {
        cube[at..at + 4].copy_from_slice(&id.to_be_bytes());
    }
    let graph = Graph::parse(&cube, &ParasolidFixedLayout);
    let mut face_node_by_xmt = BTreeMap::<u32, u32>::new();
    for node in graph.of_kind(NodeKind::Face) {
        if let Some(id) = node.node_id() {
            face_node_by_xmt.insert(node.xmt(), id);
        }
    }
    let mut loop_face_node = BTreeMap::<u32, u32>::new();
    for node in graph.of_kind(NodeKind::Loop) {
        if let Some(face_xmt) = node.loop_fields().and_then(|f| f.face.map(u32::from)) {
            if let Some(&face_node) = face_node_by_xmt.get(&face_xmt) {
                loop_face_node.insert(node.xmt(), face_node);
            }
        }
    }
    let mut edge_faces = BTreeMap::<u32, BTreeSet<u32>>::new();
    for node in graph.of_kind(NodeKind::Fin) {
        if let Some(fields) = node.fin_fields() {
            if let (Some(lp), Some(edge)) =
                (fields.loop_xmt.map(u32::from), fields.edge.map(u32::from))
            {
                if let Some(&face_node) = loop_face_node.get(&lp) {
                    edge_faces.entry(edge).or_default().insert(face_node);
                }
            }
        }
    }
    let (face_a, face_b) = edge_faces
        .values()
        .find_map(|faces| {
            let mut it = faces.iter().copied();
            match (it.next(), it.next(), it.next()) {
                (Some(a), Some(b), None) => Some((a, b)),
                _ => None,
            }
        })
        .expect("cube has an edge shared by two faces");
    (cube, face_a, face_b)
}

fn zipped_body_and_sketch() -> Vec<u8> {
    let cube = cube_stream();
    let line_a = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.02,"y":0.0}}"#;
    let line_b = r#"{"type":0,"start":{"id":3,"x":0.02,"y":0.0},"end":{"id":4,"x":0.02,"y":0.01}}"#;
    let arc = r#"{"type":1,"center":{"id":5,"x":0.0,"y":0.0},"start":{"id":6,"x":0.01,"y":0.0},"end":{"id":7,"x":0.0,"y":0.01}}"#;
    let circle = r#"{"type":2,"center":{"id":8,"x":0.005,"y":0.005},"radius":0.003}"#;
    let spline = r#"{"type":3,"controlPoints":[{"id":9,"x":0.0,"y":0.01},{"id":10,"x":0.01,"y":0.02},{"id":11,"x":0.02,"y":0.01}],"degree":2,"knots":[0.0,1.0],"multiplicities":[3,3],"weights":[],"periodic":false}"#;
    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(RowID INTEGER PRIMARY KEY, SettingName TEXT, SettingValue BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Text("WorkspaceSchemaVersion"), Field::Text("270")]),
                (2, vec![Field::Int(2), Field::Text("SchemaVersion"), Field::Text("308000")]),
                (3, vec![Field::Int(3), Field::Text("Latest_ParasolidVersion"), Field::Text("38.1.207")]),
                (4, vec![Field::Int(4), Field::Text("Latest_DCMVersion"), Field::Text("79.0.0")]),
            ],
        },
        TableData {
            name: "BodyRevisionBlocks",
            sql: "CREATE TABLE BodyRevisionBlocks(PartitionID INTEGER, ChunkIndex INTEGER, Block BLOB, Phase INTEGER, IsDeleted INTEGER)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Int(10), Field::Int(0), Field::Blob(&cube), Field::Int(2), Field::Int(0)],
            )],
        },
        TableData {
            name: "SketchControllers",
            sql: "CREATE TABLE SketchControllers(SketchID INT PRIMARY KEY, Name TEXT, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1), Field::Text("Base Sketch"), Field::Int(0), Field::Int(0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(1.0),
                    Field::Float(1.0), Field::Float(0.0), Field::Float(0.0),
                ],
            )],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID INT PRIMARY KEY, SketchID INT, Data BLOB, IsMissingReference INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(101), Field::Int(1), Field::Blob(line_a.as_bytes()), Field::Int(0)]),
                (2, vec![Field::Int(102), Field::Int(1), Field::Blob(line_b.as_bytes()), Field::Int(0)]),
                (3, vec![Field::Int(103), Field::Int(1), Field::Blob(arc.as_bytes()), Field::Int(0)]),
                (4, vec![Field::Int(104), Field::Int(1), Field::Blob(circle.as_bytes()), Field::Int(0)]),
                (5, vec![Field::Int(105), Field::Int(1), Field::Blob(spline.as_bytes()), Field::Int(0)]),
            ],
        },
        TableData {
            name: "ConstructionSketches",
            sql: "CREATE TABLE ConstructionSketches(SketchID INT PRIMARY KEY, ConstructionCurves BLOB)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Int(1), Field::Text(r#"{"elements":[{"id":105}]}"#)],
            )],
        },
        TableData {
            name: "ConstraintPointProperties",
            sql: "CREATE TABLE ConstraintPointProperties(SketchID INT PRIMARY KEY, Data BLOB)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1),
                    Field::Text(r#"{"locked":[1],"groups":[{"id":1,"points":[2,3],"isBroken":false}]}"#),
                ],
            )],
        },
        TableData {
            name: "StandaloneConstraintPoints",
            sql: "CREATE TABLE StandaloneConstraintPoints(PointID INT PRIMARY KEY, SketchID INT, Data BLOB, Type INT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(20), Field::Int(1), Field::Text(r#"{"x":0.0,"y":0.0}"#), Field::Int(0)])],
        },
        TableData {
            name: "Constraints",
            sql: "CREATE TABLE Constraints(ConstraintID INT PRIMARY KEY, SketchID INT, Data BLOB, IsBroken INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(1), Field::Text(r#"{"type":8,"line":101,"axis":0}"#), Field::Int(0)]),
                (2, vec![Field::Int(2), Field::Int(1), Field::Text(r#"{"type":7,"line1":101,"line2":102}"#), Field::Int(0)]),
                (3, vec![Field::Int(3), Field::Int(1), Field::Text(r#"{"type":2,"circle":104,"radius":0.003}"#), Field::Int(0)]),
                (4, vec![Field::Int(4), Field::Int(1), Field::Text(r#"{"type":3,"point1":1,"point2":2,"distance":0.02,"distanceType":2}"#), Field::Int(0)]),
                (5, vec![Field::Int(5), Field::Int(1), Field::Text(r#"{"type":11,"curve1":101,"curve2":103}"#), Field::Int(0)]),
            ],
        },
    ]);
    let metadata =
        br#"{"remoteID":"00000000-0000-0000-0000-000000000010","revisionID":3,"changeSeqNo":12}"#;
    zip_archive(&[("workspace", &db), (".metadata", metadata)], true)
}

fn bare_sqlite_legacy_constraints() -> Vec<u8> {
    let cube = cube_stream();
    let sk = b"00000000000000000000000000000001";
    sqlite_db_with_tables(&[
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
            rows: vec![(1, vec![Field::Blob(b"\x01"), Field::Blob(&cube), Field::Int(1)])],
        },
        TableData {
            name: "SketchControllers",
            sql: "CREATE TABLE SketchControllers(SketchID BLOB, Name TEXT, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Blob(sk), Field::Text("Legacy"), Field::Int(0), Field::Int(0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(1.0),
                    Field::Float(1.0), Field::Float(0.0), Field::Float(0.0),
                ],
            )],
        },
        TableData {
            name: "ConstraintPoints",
            sql: "CREATE TABLE ConstraintPoints(PointID TEXT, SketchID BLOB, XPosition DOUBLE, YPosition DOUBLE, Type INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("p1"), Field::Blob(sk), Field::Float(0.0), Field::Float(0.0), Field::Int(0)]),
                (2, vec![Field::Text("p2"), Field::Blob(sk), Field::Float(0.01), Field::Float(0.0), Field::Int(0)]),
                (3, vec![Field::Text("p3"), Field::Blob(sk), Field::Float(0.01), Field::Float(0.01), Field::Int(0)]),
                (4, vec![Field::Text("p4"), Field::Blob(sk), Field::Float(0.005), Field::Float(0.0), Field::Int(0)]),
                (5, vec![Field::Text("c1"), Field::Blob(sk), Field::Float(0.0), Field::Float(0.0), Field::Int(2)]),
                (6, vec![Field::Text("r1"), Field::Blob(sk), Field::Float(0.004), Field::Float(0.0), Field::Int(1)]),
                (7, vec![Field::Text("r2"), Field::Blob(sk), Field::Float(0.008), Field::Float(0.0), Field::Int(1)]),
                (8, vec![Field::Text("a1"), Field::Blob(sk), Field::Float(0.0), Field::Float(0.01), Field::Int(2)]),
                (9, vec![Field::Text("a2"), Field::Blob(sk), Field::Float(0.007), Field::Float(0.007), Field::Int(2)]),
            ],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID TEXT, SketchID BLOB, CurveType INT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("l1"), Field::Blob(sk), Field::Int(0)]),
                (2, vec![Field::Text("l2"), Field::Blob(sk), Field::Int(0)]),
                (3, vec![Field::Text("ci1"), Field::Blob(sk), Field::Int(2)]),
                (4, vec![Field::Text("ci2"), Field::Blob(sk), Field::Int(2)]),
                (5, vec![Field::Text("ar1"), Field::Blob(sk), Field::Int(1)]),
            ],
        },
        TableData {
            name: "SketchLines",
            sql: "CREATE TABLE SketchLines(LineID TEXT, StartPointID TEXT, EndPointID TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("l1"), Field::Text("p1"), Field::Text("p2")]),
                (2, vec![Field::Text("l2"), Field::Text("p2"), Field::Text("p3")]),
            ],
        },
        TableData {
            name: "SketchCircles",
            sql: "CREATE TABLE SketchCircles(CircleID TEXT, CenterPointID TEXT, StartPointID TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("ci1"), Field::Text("c1"), Field::Text("r1")]),
                (2, vec![Field::Text("ci2"), Field::Text("c1"), Field::Text("r2")]),
            ],
        },
        TableData {
            name: "SketchArcs",
            sql: "CREATE TABLE SketchArcs(ArcID TEXT, StartPointID TEXT, MidPointID TEXT, EndPointID TEXT, CenterPointID TEXT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![Field::Text("ar1"), Field::Text("p2"), Field::Text("a2"), Field::Text("a1"), Field::Text("c1")],
            )],
        },
        TableData {
            name: "ConstraintHorizontalOrVerticalLine",
            sql: "CREATE TABLE ConstraintHorizontalOrVerticalLine(ConstraintID TEXT, SketchID BLOB, LineID TEXT, Type INT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("hv1"), Field::Blob(sk), Field::Text("l1"), Field::Int(0)])],
        },
        TableData {
            name: "ConstraintPerpendicularLine",
            sql: "CREATE TABLE ConstraintPerpendicularLine(ConstraintID TEXT, SketchID BLOB, Line1ID TEXT, Line2ID TEXT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("perp1"), Field::Blob(sk), Field::Text("l1"), Field::Text("l2")])],
        },
        TableData {
            name: "ConstraintDistanceBetweenPoints",
            sql: "CREATE TABLE ConstraintDistanceBetweenPoints(ConstraintID TEXT, SketchID BLOB, PointID1 TEXT, PointID2 TEXT, Distance DOUBLE, TypeOfConstraint INT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("dp1"), Field::Blob(sk), Field::Text("p1"), Field::Text("p2"), Field::Float(0.01), Field::Int(2)])],
        },
        TableData {
            name: "ConstraintCircleRadius",
            sql: "CREATE TABLE ConstraintCircleRadius(ConstraintID TEXT, SketchID BLOB, CircleID TEXT, Radius DOUBLE)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("cr1"), Field::Blob(sk), Field::Text("ci1"), Field::Float(0.004)])],
        },
        TableData {
            name: "ConstraintPointOnLine",
            sql: "CREATE TABLE ConstraintPointOnLine(ConstraintID TEXT, SketchID BLOB, LineID TEXT, PointID TEXT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("pl1"), Field::Blob(sk), Field::Text("l1"), Field::Text("p4")])],
        },
        TableData {
            name: "ConstraintMidpointOnLine",
            sql: "CREATE TABLE ConstraintMidpointOnLine(ConstraintID TEXT, SketchID BLOB, LineID TEXT, PointID TEXT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("mp1"), Field::Blob(sk), Field::Text("l1"), Field::Text("p4")])],
        },
        TableData {
            name: "ConstraintTangentLineAndLine",
            sql: "CREATE TABLE ConstraintTangentLineAndLine(ConstraintID TEXT, SketchID BLOB, Line1ID TEXT, Line2ID TEXT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("tl1"), Field::Blob(sk), Field::Text("l1"), Field::Text("l2")])],
        },
        TableData {
            name: "ConstraintConcentricCirclesOrArcs",
            sql: "CREATE TABLE ConstraintConcentricCirclesOrArcs(ConstraintID TEXT, SketchID BLOB, Circle1ID TEXT, Circle2ID TEXT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("cc1"), Field::Blob(sk), Field::Text("ci1"), Field::Text("ci2")])],
        },
        TableData {
            name: "ConstructionGeometryPlanes",
            sql: "CREATE TABLE ConstructionGeometryPlanes(GeometryID TEXT, Name TEXT, IsHidden INT, CenterXPosition DOUBLE, CenterYPosition DOUBLE, CenterZPosition DOUBLE, NormalXValue DOUBLE, NormalYValue DOUBLE, NormalZValue DOUBLE, Size DOUBLE, OrderInList INT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Text("pl0"), Field::Text("Offset Plane"), Field::Int(0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.01),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(1.0),
                    Field::Float(0.05), Field::Int(0),
                ],
            )],
        },
        TableData {
            name: "ConstructionGeometryLines",
            sql: "CREATE TABLE ConstructionGeometryLines(GeometryID TEXT, Name TEXT, IsHidden INT, StartXPosition DOUBLE, StartYPosition DOUBLE, StartZPosition DOUBLE, VectorX DOUBLE, VectorY DOUBLE, VectorZ DOUBLE, OrderInList INT)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Text("ax0"), Field::Text("Datum Axis"), Field::Int(0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.02),
                    Field::Int(1),
                ],
            )],
        },
    ])
}

fn json_history() -> Vec<u8> {
    let cube = cube_stream();
    let line = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let root = br#"{"children":[10,20,30]}"#;
    let sketch_step = br#"{"version":16,"stepName":"Sketch 1","functionName":"MaterializeSketchPlane","parameters":[100,101,102]}"#;
    let extrude_step = br#"{"version":16,"stepName":"Extrude 1","functionName":"Extrude","parameters":[200,201,202,203,204,205,206,207]}"#;
    let fillet_step = br#"{"version":16,"stepName":"Fillet 1","functionName":"Fillet","parameters":[300,301,302,303,304,305,306,307]}"#;
    let empty_list = br#"{"children":[]}"#;

    let lit_sketch = json_lit_sketch(1);
    let lit_unset = json_lit_unset();
    let lit_profiles = json_lit_name_list(&[1]);
    let lit_dist = json_lit_f64(0.01);
    let lit_zero = json_lit_f64(0.0);
    let lit_i0 = json_lit_int(0);
    let lit_edges = json_lit_name_list(&[2]);
    let lit_radius = json_lit_f64(0.002);
    let lit_true = json_lit_bool(true);
    let lit_false = json_lit_bool(false);

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT, SettingValue TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("SchemaVersion"), Field::Text("156000")]),
                (2, vec![Field::Text("HistoryVersion"), Field::Text("30")]),
                (3, vec![Field::Text("HistorySuppressedNodes"), Field::Text(r#"{"nodes":[]}"#)]),
            ],
        },
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(10), Field::Blob(&cube), Field::Null])],
        },
        TableData {
            name: "SketchControllers",
            sql: "CREATE TABLE SketchControllers(SketchID INT PRIMARY KEY, Name TEXT, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1), Field::Text("Sketch 1"), Field::Int(0), Field::Int(0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(1.0),
                    Field::Float(1.0), Field::Float(0.0), Field::Float(0.0),
                ],
            )],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID INT PRIMARY KEY, SketchID INT, Data BLOB, IsMissingReference INT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(1), Field::Blob(line.as_bytes()), Field::Int(0)])],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#)]),
                (2, vec![Field::Int(2), Field::Int(7), Field::Text(r#"{"neighborFaceOriginals0":[1],"neighborFaceOriginals1":[1],"originals":[]}"#)]),
            ],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(root)]),
                (2, vec![Field::Int(10), Field::Int(2), Field::Blob(sketch_step)]),
                (3, vec![Field::Int(20), Field::Int(2), Field::Blob(extrude_step)]),
                (4, vec![Field::Int(30), Field::Int(2), Field::Blob(fillet_step)]),
                (5, vec![Field::Int(100), Field::Int(3), Field::Blob(&lit_sketch)]),
                (6, vec![Field::Int(101), Field::Int(3), Field::Blob(&lit_unset)]),
                (7, vec![Field::Int(102), Field::Int(1), Field::Blob(empty_list)]),
                (8, vec![Field::Int(200), Field::Int(3), Field::Blob(&lit_profiles)]),
                (9, vec![Field::Int(201), Field::Int(3), Field::Blob(&lit_dist)]),
                (10, vec![Field::Int(202), Field::Int(3), Field::Blob(&lit_zero)]),
                (11, vec![Field::Int(203), Field::Int(3), Field::Blob(&lit_unset)]),
                (12, vec![Field::Int(204), Field::Int(3), Field::Blob(&lit_i0)]),
                (13, vec![Field::Int(205), Field::Int(3), Field::Blob(&lit_i0)]),
                (14, vec![Field::Int(206), Field::Int(3), Field::Blob(&json_lit_name_list(&[]))]),
                (15, vec![Field::Int(207), Field::Int(3), Field::Blob(&lit_unset)]),
                (16, vec![Field::Int(300), Field::Int(3), Field::Blob(&lit_edges)]),
                (17, vec![Field::Int(301), Field::Int(3), Field::Blob(&lit_i0)]),
                (18, vec![Field::Int(302), Field::Int(3), Field::Blob(&lit_i0)]),
                (19, vec![Field::Int(303), Field::Int(3), Field::Blob(&lit_radius)]),
                (20, vec![Field::Int(304), Field::Int(3), Field::Blob(&lit_unset)]),
                (21, vec![Field::Int(305), Field::Int(3), Field::Blob(&lit_i0)]),
                (22, vec![Field::Int(306), Field::Int(3), Field::Blob(&lit_true)]),
                (23, vec![Field::Int(307), Field::Int(3), Field::Blob(&lit_false)]),
            ],
        },
    ]);
    zip_archive(&[("workspace", &db)], true)
}

fn msgpack_history() -> Vec<u8> {
    let (stream, face_a, face_b) = cube_with_face_node_ids();
    let line = r#"{"type":0,"start":{"id":1,"x":0.0,"y":0.0},"end":{"id":2,"x":0.01,"y":0.0}}"#;
    let call_key = mp_call_key(20);
    let call_data = pc6_call_data(500, &[i64::from(face_a), i64::from(face_b)], &[10, 11]);

    let root = mp_root(&[5, 10, 20, 30]);
    let var_depth = mp_var_def("depth", 1, 50);
    let lit_depth = mp_lit_qty(1, 1, 0.015);
    let apply_5mm = mp_step(80, "", "ApplyUnit", &[53, 52]);
    let expr_add = mp_step(80, "", "ArithmeticBinaryOperation", &[54, 58, 57]);
    let lit_mm = mp_lit_int(0);
    let lit_5 = mp_lit_qty(0, 0, 5.0);
    let lit_op_add = mp_lit_int(0);
    let var_ref_depth = mp_var_ref("depth");

    let sketch_step = mp_step(80, "Sketch 1", "MaterializeSketchPlane", &[100, 101, 102]);
    let extrude_step = mp_step(
        80,
        "Extrude 1",
        "Extrude",
        &[
            200, 201, 202, 203, 204, 205, 206, 207, 208, 209, 210, 211, 212, 213,
        ],
    );
    let fillet_step = mp_step(
        80,
        "Fillet 1",
        "Fillet",
        &[300, 301, 302, 303, 304, 305, 306, 307, 308],
    );
    let lit_sketch = mp_lit_sketch(1);
    let lit_unset = mp_lit_unset();
    let empty_list = mp_list(&[]);
    let lit_profiles = mp_lit_name_list(&[10]);
    let lit_zero_ang = mp_lit_qty(2, 1, 0.0);
    let lit_i0 = mp_lit_int(0);
    let lit_false = mp_lit_bool(false);
    let lit_true = mp_lit_bool(true);
    let lit_zero_len = mp_lit_qty(1, 1, 0.0);
    let lit_empty_names = mp_lit_name_list(&[]);
    let lit_edges = mp_lit_name_list(&[12]);
    let lit_radius = mp_lit_qty(1, 1, 0.003);

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT, SettingValue TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("SchemaVersion"), Field::Text("294000")]),
                (2, vec![Field::Text("HistoryVersion"), Field::Text("95")]),
                (3, vec![Field::Text("HistorySuppressedNodes"), Field::Text(r#"{"nodes":[]}"#)]),
            ],
        },
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(500), Field::Blob(&stream), Field::Null])],
        },
        TableData {
            name: "SketchControllers",
            sql: "CREATE TABLE SketchControllers(SketchID INT PRIMARY KEY, Name TEXT, IsHidden INT, OrderInList INT, PlaneCenterX DOUBLE, PlaneCenterY DOUBLE, PlaneCenterZ DOUBLE, PlaneNormX DOUBLE, PlaneNormY DOUBLE, PlaneNormZ DOUBLE, PlaneUDirX DOUBLE, PlaneUDirY DOUBLE, PlaneUDirZ DOUBLE)",
            without_rowid: false,
            rows: vec![(
                1,
                vec![
                    Field::Int(1), Field::Text("Sketch 1"), Field::Int(0), Field::Int(0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(0.0),
                    Field::Float(0.0), Field::Float(0.0), Field::Float(1.0),
                    Field::Float(1.0), Field::Float(0.0), Field::Float(0.0),
                ],
            )],
        },
        TableData {
            name: "SketchCurves",
            sql: "CREATE TABLE SketchCurves(CurveID INT PRIMARY KEY, SketchID INT, Data BLOB, IsMissingReference INT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Int(1), Field::Blob(line.as_bytes()), Field::Int(0)])],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(10), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":20,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#)]),
                (2, vec![Field::Int(11), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":20,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#)]),
                (3, vec![Field::Int(12), Field::Int(7), Field::Text(r#"{"neighborFaceOriginals0":[10],"neighborFaceOriginals1":[11],"originals":[]}"#)]),
            ],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(&call_key), Field::Blob(&call_data)])],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root)]),
                (2, vec![Field::Int(5), Field::Int(4), Field::Blob(&var_depth)]),
                (3, vec![Field::Int(50), Field::Int(3), Field::Blob(&lit_depth)]),
                (4, vec![Field::Int(52), Field::Int(3), Field::Blob(&lit_mm)]),
                (5, vec![Field::Int(53), Field::Int(3), Field::Blob(&lit_5)]),
                (6, vec![Field::Int(54), Field::Int(3), Field::Blob(&lit_op_add)]),
                (7, vec![Field::Int(57), Field::Int(2), Field::Blob(&apply_5mm)]),
                (8, vec![Field::Int(58), Field::Int(5), Field::Blob(&var_ref_depth)]),
                (9, vec![Field::Int(201), Field::Int(2), Field::Blob(&expr_add)]),
                (10, vec![Field::Int(10), Field::Int(2), Field::Blob(&sketch_step)]),
                (11, vec![Field::Int(20), Field::Int(2), Field::Blob(&extrude_step)]),
                (12, vec![Field::Int(30), Field::Int(2), Field::Blob(&fillet_step)]),
                (13, vec![Field::Int(100), Field::Int(3), Field::Blob(&lit_sketch)]),
                (14, vec![Field::Int(101), Field::Int(3), Field::Blob(&lit_unset)]),
                (15, vec![Field::Int(102), Field::Int(1), Field::Blob(&empty_list)]),
                (16, vec![Field::Int(200), Field::Int(3), Field::Blob(&lit_profiles)]),
                (17, vec![Field::Int(202), Field::Int(3), Field::Blob(&lit_zero_ang)]),
                (18, vec![Field::Int(203), Field::Int(3), Field::Blob(&lit_unset)]),
                (19, vec![Field::Int(204), Field::Int(3), Field::Blob(&lit_i0)]),
                (20, vec![Field::Int(205), Field::Int(3), Field::Blob(&lit_i0)]),
                (21, vec![Field::Int(206), Field::Int(3), Field::Blob(&lit_empty_names)]),
                (22, vec![Field::Int(207), Field::Int(3), Field::Blob(&lit_unset)]),
                (23, vec![Field::Int(208), Field::Int(3), Field::Blob(&lit_false)]),
                (24, vec![Field::Int(209), Field::Int(3), Field::Blob(&lit_i0)]),
                (25, vec![Field::Int(210), Field::Int(3), Field::Blob(&lit_i0)]),
                (26, vec![Field::Int(211), Field::Int(3), Field::Blob(&lit_zero_len)]),
                (27, vec![Field::Int(212), Field::Int(3), Field::Blob(&lit_unset)]),
                (28, vec![Field::Int(213), Field::Int(3), Field::Blob(&lit_zero_len)]),
                (29, vec![Field::Int(300), Field::Int(3), Field::Blob(&lit_edges)]),
                (30, vec![Field::Int(301), Field::Int(3), Field::Blob(&lit_i0)]),
                (31, vec![Field::Int(302), Field::Int(3), Field::Blob(&lit_i0)]),
                (32, vec![Field::Int(303), Field::Int(3), Field::Blob(&lit_radius)]),
                (33, vec![Field::Int(304), Field::Int(3), Field::Blob(&lit_unset)]),
                (34, vec![Field::Int(305), Field::Int(3), Field::Blob(&lit_i0)]),
                (35, vec![Field::Int(306), Field::Int(3), Field::Blob(&lit_true)]),
                (36, vec![Field::Int(307), Field::Int(3), Field::Blob(&lit_false)]),
                (37, vec![Field::Int(308), Field::Int(3), Field::Blob(&lit_i0)]),
            ],
        },
    ]);
    zip_archive(&[("workspace", &db)], true)
}

fn names_folders_colors() -> Vec<u8> {
    let (stream, face_a, _) = cube_with_face_node_ids();
    let face_name_json = format!(r#"{{"bodyID":5,"identifier":{face_a}}}"#);
    let transform = msgpack_transform_matrix([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.05, 0.0, 0.0, 1.0,
    ]);
    let root = mp_root(&[10]);
    let step_imp = mp_step(80, "Import 1", "MaterializeImportedBodies", &[100]);
    let lit_imp = mp_lit_import_list(&[5]);
    let call_key = mp_call_key(10);
    let call_imp = encode_mp(|b| {
        mp::write_array_len(b, 6);
        mp::write_i64(b, 0);
        write_mp_i64_array(b, &[0]);
        mp::write_array_len(b, 2);
        mp::write_bool(b, true);
        mp::write_array_len(b, 3);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 1);
        mp::write_array_len(b, 2);
        mp::write_i64(b, 200);
        mp::write_array_len(b, 2);
        mp::write_bool(b, true);
        mp::write_array_len(b, 7);
        mp::write_i64(b, 0);
        mp::write_array_len(b, 1);
        mp::write_bool(b, true);
        write_mp_i64_array(b, &[0]);
        write_mp_i64_array(b, &[2]);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 0);
        mp::write_array_len(b, 1);
        write_mp_i64_array(b, &[0, 0]);
        for _ in 0..2 {
            mp::write_array_len(b, 2);
            mp::write_bool(b, false);
            mp::write_array_len(b, 0);
        }
        mp::write_array_len(b, 2);
        mp::write_bool(b, true);
        mp::write_array_len(b, 1);
        mp::write_array_len(b, 1);
        write_mp_i64_array(b, &[5, 200, 0, 1]);
    });
    let mat_face_mp = encode_mp(|b| {
        mp::write_array_len(b, 7);
        mp::write_u32(b, 0x1122_3380);
        mp::write_f64(b, 1337.0);
        mp::write_f64(b, 1337.0);
        mp::write_f64(b, 0.25);
        mp::write_f64(b, 1337.0);
        mp::write_bool(b, false);
        mp::write_array_len(b, 3);
        mp::write_f64(b, 0.0);
        mp::write_f64(b, 0.0);
        mp::write_f64(b, 0.0);
    });
    let mat_body_json = br#"{"baseColor":4278255615,"scale":1.5}"#;

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT, SettingValue TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("SchemaVersion"), Field::Text("294000")]),
                (2, vec![Field::Text("HistoryVersion"), Field::Text("95")]),
                (3, vec![Field::Text("UISerialization"), Field::Text(r#"{"WorkspaceKey":{"UnitKey":3}}"#)]),
            ],
        },
        TableData {
            name: "HistoryImportedPrototypes",
            sql: "CREATE TABLE HistoryImportedPrototypes(ImportedPrototypeID INTEGER PRIMARY KEY, BodyData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(1), Field::Blob(&stream)])],
        },
        TableData {
            name: "HistoryImportedBodies",
            sql: "CREATE TABLE HistoryImportedBodies(ImportedBodyID INTEGER PRIMARY KEY, ImportedPrototypeID INTEGER, Transform BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Int(5), Field::Int(1), Field::Blob(&transform)])],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root)]),
                (2, vec![Field::Int(10), Field::Int(2), Field::Blob(&step_imp)]),
                (3, vec![Field::Int(100), Field::Int(3), Field::Blob(&lit_imp)]),
            ],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(11), Field::Text(r#"{"bodyID":5,"identifier":null}"#), Field::Int(95)]),
                (2, vec![Field::Int(2), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[1]}"#), Field::Int(95)]),
                (3, vec![Field::Int(3), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":2}"#), Field::Int(95)]),
                (4, vec![Field::Int(4), Field::Int(11), Field::Text(&face_name_json), Field::Int(95)]),
                (5, vec![Field::Int(5), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[4]}"#), Field::Int(95)]),
                (6, vec![Field::Int(6), Field::Int(18), Field::Text(r#"{"callKey":{"nodeID":10,"entropy":[1]},"nameToAnchor":5}"#), Field::Int(95)]),
            ],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(&call_key), Field::Blob(&call_imp)])],
        },
        TableData {
            name: "MaterialInstances",
            sql: "CREATE TABLE MaterialInstances(InstanceID INTEGER PRIMARY KEY, DefinitionID INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(10), Field::Int(0), Field::Blob(mat_body_json)]),
                (2, vec![Field::Int(11), Field::Int(0), Field::Blob(&mat_face_mp)]),
            ],
        },
        TableData {
            name: "Metadata",
            sql: "CREATE TABLE Metadata(MetadataID INTEGER PRIMARY KEY, MetadataTypeID INTEGER, Data TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(100), Field::Int(0), Field::Text("Painted Block")]),
                (2, vec![Field::Int(101), Field::Int(1), Field::Text("0")]),
                (3, vec![Field::Int(102), Field::Int(2), Field::Text("10")]),
                (4, vec![Field::Int(103), Field::Int(3), Field::Text("")]),
                (5, vec![Field::Int(104), Field::Int(2), Field::Text("11")]),
            ],
        },
        TableData {
            name: "MetadataAssignments",
            sql: "CREATE TABLE MetadataAssignments(NameID INTEGER, MetadataID INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(3), Field::Int(100)]),
                (2, vec![Field::Int(3), Field::Int(101)]),
                (3, vec![Field::Int(3), Field::Int(102)]),
                (4, vec![Field::Int(3), Field::Int(103)]),
                (5, vec![Field::Int(6), Field::Int(104)]),
            ],
        },
        TableData {
            name: "HistoryFolders",
            sql: "CREATE TABLE HistoryFolders(FolderID TEXT, FolderName TEXT, Hidden INTEGER, NamedChildren BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("root"), Field::Text("root"), Field::Int(0), Field::Text(r#"{"elements":[{"id":"outer","type":0}]}"#)]),
                (2, vec![Field::Text("outer"), Field::Text("Assembly"), Field::Int(0), Field::Text(r#"{"elements":[{"id":"inner","type":0}]}"#)]),
                (3, vec![Field::Text("inner"), Field::Text("Parts"), Field::Int(1), Field::Text(r#"{"elements":[{"id":103,"type":6}]}"#)]),
            ],
        },
    ]);
    zip_archive(&[("workspace", &db)], true)
}

fn consumed_body_omitted() -> Vec<u8> {
    let cube = cube_stream();
    let root = br#"{"children":[10,20]}"#;
    let step_create =
        br#"{"version":10,"stepName":"Create","functionName":"CustomCreate","parameters":[]}"#;
    let step_remove =
        br#"{"version":10,"stepName":"Consume","functionName":"CustomConsume","parameters":[]}"#;
    let key_10 = mp_call_key(10);
    let key_20 = mp_call_key(20);
    let pc3_create = encode_mp(|b| {
        mp::write_array_len(b, 3);
        mp::write_i64(b, 0);
        write_mp_i64_array(b, &[0]);
        mp::write_array_len(b, 2);
        mp::write_bool(b, true);
        mp::write_array_len(b, 1);
        mp::write_array_len(b, 2);
        write_mp_i64_array(b, &[10, 1]);
        write_mp_i64_array(b, &[20, 1]);
    });
    let pc3_remove = encode_mp(|b| {
        mp::write_array_len(b, 3);
        mp::write_i64(b, 0);
        write_mp_i64_array(b, &[0]);
        mp::write_array_len(b, 2);
        mp::write_bool(b, true);
        mp::write_array_len(b, 1);
        mp::write_array_len(b, 2);
        write_mp_i64_array(b, &[10, 2]);
        write_mp_i64_array(b, &[20, -1]);
    });

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT, SettingValue TEXT)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Text("SchemaVersion"), Field::Text("220000")]),
                (2, vec![Field::Text("HistoryVersion"), Field::Text("60")]),
            ],
        },
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(10), Field::Blob(&cube), Field::Null]),
                (2, vec![Field::Int(20), Field::Blob(&cube), Field::Null]),
            ],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(root)]),
                (2, vec![Field::Int(10), Field::Int(2), Field::Blob(step_create)]),
                (3, vec![Field::Int(20), Field::Int(2), Field::Blob(step_remove)]),
            ],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Blob(&key_10), Field::Blob(&pc3_create)]),
                (2, vec![Field::Blob(&key_20), Field::Blob(&pc3_remove)]),
            ],
        },
    ]);
    zip_archive(&[("workspace", &db)], true)
}

fn damaged_database() -> Vec<u8> {
    let mut bad = b"SQLite format 3\0".to_vec();
    bad.extend_from_slice(&[0xff_u8; 40]);
    let metadata =
        br#"{"remoteID":"00000000-0000-0000-0000-000000000099","revisionID":1,"changeSeqNo":1}"#;
    zip_archive(&[("workspace", &bad), (".metadata", metadata)], true)
}
