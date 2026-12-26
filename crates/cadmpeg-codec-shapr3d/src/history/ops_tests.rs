// SPDX-License-Identifier: Apache-2.0
//! Public decode-path tests for history reference resolution and face/body
//! operation readers.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize, OffsetResult};
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::design::selection::{PickResolution, Picks, UnresolvedPickReason};

use crate::loss::Shapr3dLossCode;
use crate::test_support::{sqlite_db_with_tables, zip_archive, Field, TableData};
use crate::Shapr3dCodec;

const MISSING_TOL_BYTES: [u8; 8] = (-31_415_800_000_000.0_f64).to_be_bytes();

fn put_u16(buf: &mut [u8], at: usize, value: u16) {
    buf[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

fn put_f64(buf: &mut [u8], at: usize, value: f64) {
    buf[at..at + 8].copy_from_slice(&value.to_be_bytes());
}

fn rec(tag: u8, len: usize, xmt: u16, node_id: Option<u32>) -> Vec<u8> {
    let mut out = vec![0_u8; len];
    out[0] = 0;
    out[1] = tag;
    put_u16(&mut out, 2, xmt);
    if let Some(id) = node_id {
        put_u32(&mut out, 4, id);
    }
    out
}

fn two_face_partition_stream(face_a_node: u32, face_b_node: u32, edge_node: u32) -> Vec<u8> {
    let mut stream = Vec::new();
    stream.extend_from_slice(
        b"PS\x00\x00\x00/: TRANSMIT FILE (partition) created by modeller\x00\x00\x00\x0fSCH_TEST_1_9999\x00",
    );

    // BODY #2
    let body = rec(12, 24, 2, None);
    stream.extend(body);

    // SHELL #3 belonging to BODY #2, REGION #14, first FACE #4
    let mut shell = rec(13, 24, 3, Some(10));
    put_u16(&mut shell, 8, 1);
    put_u16(&mut shell, 10, 2);
    put_u16(&mut shell, 12, 1);
    put_u16(&mut shell, 14, 4);
    put_u16(&mut shell, 16, 1);
    put_u16(&mut shell, 18, 1);
    put_u16(&mut shell, 20, 14);
    put_u16(&mut shell, 22, 1);
    stream.extend(shell);

    // FACE #4 (node_id = face_a_node)
    let mut face_a = rec(14, 39, 4, Some(face_a_node));
    put_u16(&mut face_a, 8, 1);
    face_a[10..18].copy_from_slice(&MISSING_TOL_BYTES);
    put_u16(&mut face_a, 18, 5);
    put_u16(&mut face_a, 20, 1);
    put_u16(&mut face_a, 22, 6);
    put_u16(&mut face_a, 24, 3);
    put_u16(&mut face_a, 26, 12);
    face_a[28] = b'+';
    for off in [29, 31, 33, 35, 37] {
        put_u16(&mut face_a, off, 1);
    }
    stream.extend(face_a);

    // FACE #5 (node_id = face_b_node)
    let mut face_b = rec(14, 39, 5, Some(face_b_node));
    put_u16(&mut face_b, 8, 1);
    face_b[10..18].copy_from_slice(&MISSING_TOL_BYTES);
    put_u16(&mut face_b, 18, 1);
    put_u16(&mut face_b, 20, 4);
    put_u16(&mut face_b, 22, 7);
    put_u16(&mut face_b, 24, 3);
    put_u16(&mut face_b, 26, 12);
    face_b[28] = b'+';
    for off in [29, 31, 33, 35, 37] {
        put_u16(&mut face_b, off, 1);
    }
    stream.extend(face_b);

    // LOOP #6 on FACE #4
    let mut loop_a = rec(15, 16, 6, Some(20));
    put_u16(&mut loop_a, 8, 1);
    put_u16(&mut loop_a, 10, 8);
    put_u16(&mut loop_a, 12, 4);
    put_u16(&mut loop_a, 14, 1);
    stream.extend(loop_a);

    // LOOP #7 on FACE #5
    let mut loop_b = rec(15, 16, 7, Some(21));
    put_u16(&mut loop_b, 8, 1);
    put_u16(&mut loop_b, 10, 9);
    put_u16(&mut loop_b, 12, 5);
    put_u16(&mut loop_b, 14, 1);
    stream.extend(loop_b);

    // FIN #8 in LOOP #6 on EDGE #10 (no node_id field)
    let mut fin_a = rec(17, 23, 8, None);
    put_u16(&mut fin_a, 4, 1);
    put_u16(&mut fin_a, 6, 6);
    put_u16(&mut fin_a, 8, 8);
    put_u16(&mut fin_a, 10, 8);
    put_u16(&mut fin_a, 12, 11);
    put_u16(&mut fin_a, 14, 9);
    put_u16(&mut fin_a, 16, 10);
    put_u16(&mut fin_a, 18, 1);
    put_u16(&mut fin_a, 20, 1);
    fin_a[22] = b'+';
    stream.extend(fin_a);

    // FIN #9 in LOOP #7 on EDGE #10
    let mut fin_b = rec(17, 23, 9, None);
    put_u16(&mut fin_b, 4, 1);
    put_u16(&mut fin_b, 6, 7);
    put_u16(&mut fin_b, 8, 9);
    put_u16(&mut fin_b, 10, 9);
    put_u16(&mut fin_b, 12, 11);
    put_u16(&mut fin_b, 14, 8);
    put_u16(&mut fin_b, 16, 10);
    put_u16(&mut fin_b, 18, 1);
    put_u16(&mut fin_b, 20, 1);
    fin_b[22] = b'-';
    stream.extend(fin_b);

    // EDGE #10 (node_id = edge_node)
    let mut edge = rec(16, 32, 10, Some(edge_node));
    put_u16(&mut edge, 8, 1);
    edge[10..18].copy_from_slice(&MISSING_TOL_BYTES);
    put_u16(&mut edge, 18, 8);
    put_u16(&mut edge, 20, 1);
    put_u16(&mut edge, 22, 1);
    put_u16(&mut edge, 24, 13);
    put_u16(&mut edge, 26, 1);
    put_u16(&mut edge, 28, 1);
    put_u16(&mut edge, 30, 1);
    stream.extend(edge);

    // VERTEX #11
    let mut vertex = rec(18, 28, 11, Some(301));
    put_u16(&mut vertex, 8, 1);
    put_u16(&mut vertex, 10, 8);
    put_u16(&mut vertex, 12, 1);
    put_u16(&mut vertex, 14, 1);
    put_u16(&mut vertex, 16, 15);
    vertex[18..26].copy_from_slice(&MISSING_TOL_BYTES);
    put_u16(&mut vertex, 26, 1);
    stream.extend(vertex);

    // PLANE #12
    let mut plane = rec(50, 91, 12, Some(401));
    put_u16(&mut plane, 8, 1);
    put_u16(&mut plane, 10, 1);
    put_u16(&mut plane, 12, 1);
    put_u16(&mut plane, 14, 1);
    put_u16(&mut plane, 16, 1);
    plane[18] = b'+';
    put_f64(&mut plane, 59, 1.0);
    put_f64(&mut plane, 67, 1.0);
    stream.extend(plane);

    // LINE #13
    let mut line = rec(30, 67, 13, Some(402));
    put_u16(&mut line, 8, 1);
    put_u16(&mut line, 10, 1);
    put_u16(&mut line, 12, 1);
    put_u16(&mut line, 14, 1);
    put_u16(&mut line, 16, 1);
    line[18] = b'+';
    put_f64(&mut line, 43, 1.0);
    stream.extend(line);

    // REGION #14
    let region = rec(19, 16, 14, None);
    stream.extend(region);

    // POINT #15
    let mut point = rec(29, 40, 15, Some(501));
    for off in [8, 10, 12, 14] {
        put_u16(&mut point, off, 1);
    }
    stream.extend(point);

    stream
}

fn mp_array(items: &[Vec<u8>]) -> Vec<u8> {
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
    } else if u16::try_from(value).is_ok() {
        let mut out = vec![0xcd];
        out.extend_from_slice(&u16::try_from(value).unwrap().to_be_bytes());
        out
    } else {
        let mut out = vec![0xd2];
        out.extend_from_slice(&i32::try_from(value).unwrap().to_be_bytes());
        out
    }
}

fn mp_bool(value: bool) -> Vec<u8> {
    vec![if value { 0xc3 } else { 0xc2 }]
}

fn mp_str(text: &str) -> Vec<u8> {
    let len = text.len();
    let mut out = if len <= 31 {
        vec![0xa0 | u8::try_from(len).unwrap()]
    } else {
        vec![0xd9, u8::try_from(len).unwrap()]
    };
    out.extend_from_slice(text.as_bytes());
    out
}

fn mp_f64(value: f64) -> Vec<u8> {
    let mut out = vec![0xcb];
    out.extend_from_slice(&value.to_be_bytes());
    out
}

fn mp_lit_wrap(tag_and_payload: Vec<u8>) -> Vec<u8> {
    mp_array(&[mp_array(&[tag_and_payload])])
}

fn mp_lit_unset() -> Vec<u8> {
    mp_lit_wrap(mp_array(&[mp_int(0)]))
}

fn mp_lit_bool(value: bool) -> Vec<u8> {
    mp_lit_wrap(mp_array(&[mp_int(1), mp_bool(value)]))
}

fn mp_lit_int(value: i64) -> Vec<u8> {
    mp_lit_wrap(mp_array(&[mp_int(2), mp_int(value)]))
}

fn mp_lit_length(metres: f64) -> Vec<u8> {
    mp_lit_wrap(mp_array(&[
        mp_int(12),
        mp_array(&[mp_array(&[mp_int(1), mp_int(1)]), mp_f64(metres)]),
    ]))
}

fn mp_lit_name_inner(name_id: i64) -> Vec<u8> {
    mp_array(&[mp_array(&[mp_int(7), mp_int(name_id)])])
}

fn mp_lit_name(name_id: i64) -> Vec<u8> {
    mp_array(&[mp_lit_name_inner(name_id)])
}

fn mp_lit_name_list(ids: &[i64]) -> Vec<u8> {
    let items: Vec<Vec<u8>> = ids.iter().map(|&id| mp_lit_name_inner(id)).collect();
    mp_lit_wrap(mp_array(&[mp_int(9), mp_array(&items)]))
}

fn mp_step(ver: i64, step_name: &str, op_name: &str, params: &[i64]) -> Vec<u8> {
    let pids: Vec<Vec<u8>> = params.iter().map(|&id| mp_int(id)).collect();
    mp_array(&[
        mp_int(ver),
        mp_int(ver),
        mp_str(step_name),
        mp_str(op_name),
        mp_array(&pids),
    ])
}

fn mp_root(children: &[i64]) -> Vec<u8> {
    let ids: Vec<Vec<u8>> = children.iter().map(|&id| mp_int(id)).collect();
    mp_array(&[mp_array(&ids)])
}

fn pc6_call_key(step_id: i64) -> Vec<u8> {
    mp_array(&[mp_int(step_id), mp_array(&[mp_int(0)])])
}

fn pc6_call_data(pid: i64, tags: &[i64], names: &[i64]) -> Vec<u8> {
    let tag_vals: Vec<Vec<u8>> = tags.iter().map(|&t| mp_int(t)).collect();
    let name_vals: Vec<Vec<u8>> = names.iter().map(|&n| mp_int(n)).collect();
    let entry = mp_array(&[
        mp_int(pid),
        mp_array(&[
            mp_bool(true),
            mp_array(&[
                mp_int(0),
                mp_array(&[mp_bool(true)]),
                mp_array(&tag_vals),
                mp_array(&name_vals),
                mp_array(&[]),
                mp_array(&[]),
                mp_array(&[]),
            ]),
        ]),
    ]);
    let tag_map = mp_array(&[mp_array(&[mp_int(1), mp_int(0)])]);
    mp_array(&[
        mp_int(0),
        mp_array(&[mp_int(0)]),
        mp_array(&[
            mp_bool(true),
            mp_array(&[mp_array(&[]), mp_array(&[entry]), tag_map]),
        ]),
        mp_array(&[mp_bool(false), mp_array(&[])]),
        mp_array(&[mp_bool(false), mp_array(&[])]),
        mp_array(&[mp_bool(false), mp_array(&[])]),
    ])
}

fn build_archive(
    nodes: &[(i64, i64, Vec<u8>)],
    names: &[(i64, i64, String)],
    calls: &[(Vec<u8>, Vec<u8>)],
    partition_blob: &[u8],
) -> Vec<u8> {
    let settings_rows = vec![
        (1, vec![Field::Text("SchemaVersion"), Field::Text("294000")]),
        (2, vec![Field::Text("HistoryVersion"), Field::Text("95")]),
    ];
    let node_rows: Vec<(u64, Vec<Field<'_>>)> = nodes
        .iter()
        .enumerate()
        .map(|(i, (id, nt, prop))| {
            (
                u64::try_from(i + 1).unwrap(),
                vec![Field::Int(*id), Field::Int(*nt), Field::Blob(prop)],
            )
        })
        .collect();
    let name_rows: Vec<(u64, Vec<Field<'_>>)> = names
        .iter()
        .enumerate()
        .map(|(i, (id, nt, data))| {
            (
                u64::try_from(i + 1).unwrap(),
                vec![
                    Field::Int(*id),
                    Field::Int(*nt),
                    Field::Blob(data.as_bytes()),
                ],
            )
        })
        .collect();
    let call_rows: Vec<(u64, Vec<Field<'_>>)> = calls
        .iter()
        .enumerate()
        .map(|(i, (k, d))| {
            (
                u64::try_from(i + 1).unwrap(),
                vec![Field::Blob(k), Field::Blob(d)],
            )
        })
        .collect();
    let part_rows = vec![(
        1,
        vec![Field::Int(500), Field::Blob(partition_blob), Field::Null],
    )];
    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT, SettingValue TEXT)",
            without_rowid: false,
            rows: settings_rows,
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: node_rows,
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER, Type INTEGER, Data BLOB)",
            without_rowid: false,
            rows: name_rows,
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: call_rows,
        },
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER, Block BLOB, Deltas BLOB)",
            without_rowid: false,
            rows: part_rows,
        },
    ]);
    zip_archive(&[("workspace", &db)], true)
}

fn decode_design(archive: &[u8]) -> (Vec<Feature>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut Cursor::new(archive), &options)
        .expect("decode succeeds");
    (
        decoded.ir().design.features.clone(),
        decoded.report().losses.clone(),
    )
}

fn single_resolved_id(picks: &Picks<cadmpeg_ir::design::selection::Ordered>) -> String {
    let Picks::Named(members) = picks else {
        panic!("expected named picks");
    };
    let pick = &members.as_slice()[0];
    pick.resolved.as_ref().expect("resolved entity")[0]
        .id()
        .to_owned()
}

fn single_set_resolved_id(picks: &Picks<cadmpeg_ir::design::selection::Unordered>) -> String {
    let Picks::Named(members) = picks else {
        panic!("expected named picks");
    };
    let pick = &members.as_slice()[0];
    pick.resolved.as_ref().expect("resolved entity")[0]
        .id()
        .to_owned()
}

#[test]
fn decodes_fillet_on_edge_and_face_boundary_via_node_id() {
    let (stream, _, fa_xmt, _, e_xmt) = super::core_ops_tests::cube_with_node_ids(1001, 1002, 2001);
    let names = vec![
        (
            10,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            11,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            12,
            7,
            r#"{"neighborFaceOriginals0":[10],"neighborFaceOriginals1":[11],"originals":[]}"#
                .to_owned(),
        ),
        (13, 6, r#"{"originals":[10]}"#.to_owned()),
        (14, 19, r#"{"kind":2,"wrappedName":13}"#.to_owned()),
    ];
    let calls = vec![(
        pc6_call_key(1),
        pc6_call_data(500, &[1001, 1002], &[10, 11]),
    )];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201])),
        (
            200,
            2,
            mp_step(
                80,
                "Edge Fillet",
                "Fillet",
                &[300, 301, 302, 303, 304, 305, 306, 307, 308],
            ),
        ),
        (300, 3, mp_lit_name_list(&[12])),
        (301, 3, mp_lit_int(0)),
        (302, 3, mp_lit_int(0)),
        (303, 3, mp_lit_length(0.003)),
        (304, 3, mp_lit_unset()),
        (305, 3, mp_lit_int(0)),
        (306, 3, mp_lit_bool(true)),
        (307, 3, mp_lit_bool(false)),
        (308, 3, mp_lit_int(0)),
        (
            201,
            2,
            mp_step(
                80,
                "Face Fillet",
                "Fillet",
                &[400, 301, 302, 303, 304, 305, 306, 307, 308],
            ),
        ),
        (400, 3, mp_lit_name_list(&[14])),
    ];
    let archive = build_archive(&nodes, &names, &calls, &stream);
    let (features, losses) = decode_design(&archive);
    assert_eq!(features.len(), 2);

    let FeatureOperation::Fillet(edge_fillet) = &features[0].definition.operation else {
        panic!("expected Fillet");
    };
    let FilletSet::Edges { edges, section, .. } = &edge_fillet.sets[0] else {
        panic!("expected edge set");
    };
    assert_eq!(
        single_resolved_id(&edges.picks),
        format!("shapr3d:p500:edge#{e_xmt}")
    );
    assert!(matches!(
        &section.size,
        Some(FilletSize::Radius(Dimension::Literal(r))) if (r.get() - 3.0).abs() < 1e-9
    ));

    let FeatureOperation::Fillet(face_fillet) = &features[1].definition.operation else {
        panic!("expected Fillet");
    };
    let FilletSet::Edges { edges, .. } = &face_fillet.sets[0] else {
        panic!("expected edge set carrying face target");
    };
    assert_eq!(
        single_resolved_id(&edges.picks),
        format!("shapr3d:p500:face#{fa_xmt}")
    );
    assert!(losses
        .iter()
        .any(|note| Shapr3dLossCode::HistoryOptionPartial.matches(note)));
}

#[test]
fn decodes_chamfer_with_two_distances() {
    let (stream, _, fa_xmt, _, e_xmt) = super::core_ops_tests::cube_with_node_ids(1001, 1002, 2001);
    let names = vec![
        (
            10,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            11,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            12,
            7,
            r#"{"neighborFaceOriginals0":[10],"neighborFaceOriginals1":[11],"originals":[]}"#
                .to_owned(),
        ),
    ];
    let calls = vec![(
        pc6_call_key(1),
        pc6_call_data(500, &[1001, 1002], &[10, 11]),
    )];
    let nodes = vec![
        (100, 0, mp_root(&[200])),
        (
            200,
            2,
            mp_step(80, "Chamfer 1", "Chamfer", &[300, 301, 302, 303, 304, 305]),
        ),
        (300, 3, mp_lit_name_list(&[12])),
        (301, 3, mp_lit_name(10)),
        (302, 3, mp_lit_name(11)),
        (303, 3, mp_lit_length(0.002)),
        (304, 3, mp_lit_length(0.005)),
        (305, 3, mp_lit_bool(false)),
    ];
    let archive = build_archive(&nodes, &names, &calls, &stream);
    let (features, _) = decode_design(&archive);
    let FeatureOperation::Chamfer(chamfer) = &features[0].definition.operation else {
        panic!("expected Chamfer");
    };
    let set = &chamfer.sets[0];
    assert_eq!(
        single_set_resolved_id(&set.edges.picks),
        format!("shapr3d:p500:edge#{e_xmt}")
    );
    assert_eq!(
        single_set_resolved_id(&set.reference.as_ref().expect("reference face").picks),
        format!("shapr3d:p500:face#{fa_xmt}")
    );
    assert!(matches!(
        &set.size,
        Some(ChamferSize::Distances {
            first: Some(Dimension::Literal(d1)),
            second: Some(Dimension::Literal(d2)),
        }) if (d1.get() - 2.0).abs() < 1e-9 && (d2.get() - 5.0).abs() < 1e-9
    ));
}

#[test]
fn decodes_face_offset_direct_and_reference_modes() {
    let (stream, _, fa_xmt, _, _) = super::core_ops_tests::cube_with_node_ids(1001, 1002, 2001);
    let names = vec![
        (
            10,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            11,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
    ];
    let calls = vec![(
        pc6_call_key(1),
        pc6_call_data(500, &[1001, 1002], &[10, 11]),
    )];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201])),
        (
            200,
            2,
            mp_step(
                80,
                "Offset Direct",
                "OffsetFace",
                &[300, 301, 302, 303, 304],
            ),
        ),
        (300, 3, mp_lit_name_list(&[10])),
        (301, 3, mp_lit_length(-0.004)),
        (302, 3, mp_lit_int(0)),
        (303, 3, mp_lit_int(0)),
        (304, 3, mp_lit_name_list(&[])),
        (
            201,
            2,
            mp_step(80, "Offset Ref", "OffsetFace", &[300, 401, 402, 403, 404]),
        ),
        (401, 3, mp_lit_length(0.008)),
        (402, 3, mp_lit_int(1)),
        (403, 3, mp_lit_int(3)),
        (404, 3, mp_lit_name_list(&[11])),
    ];
    let archive = build_archive(&nodes, &names, &calls, &stream);
    let (features, losses) = decode_design(&archive);
    let FeatureOperation::Offset(direct) = &features[0].definition.operation else {
        panic!("expected Offset");
    };
    assert_eq!(direct.result, OffsetResult::Move {});
    assert_eq!(
        single_set_resolved_id(&direct.sets[0].faces.picks),
        format!("shapr3d:p500:face#{fa_xmt}")
    );
    assert!(matches!(
        &direct.sets[0].distance,
        Some(Dimension::Literal(d)) if (d.get() + 4.0).abs() < 1e-9
    ));

    let FeatureOperation::Offset(with_ref) = &features[1].definition.operation else {
        panic!("expected Offset");
    };
    assert_eq!(with_ref.result, OffsetResult::Move {});
    assert!(with_ref
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:offset_ref_faces"));
    assert!(losses
        .iter()
        .any(|note| Shapr3dLossCode::HistoryOptionPartial.matches(note)));
}

#[test]
fn vanished_edge_remains_unresolved_native_reference() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let names = vec![
        (
            10,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            11,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            15,
            7,
            r#"{"neighborFaceOriginals0":[10],"neighborFaceOriginals1":[11],"originals":[]}"#
                .to_owned(),
        ),
    ];
    // Tag 9999 does not exist in partition 500.
    let calls = vec![(
        pc6_call_key(1),
        pc6_call_data(500, &[1001, 9999], &[10, 11]),
    )];
    let nodes = vec![
        (100, 0, mp_root(&[200])),
        (
            200,
            2,
            mp_step(
                80,
                "Vanished Edge",
                "Fillet",
                &[300, 301, 302, 303, 304, 305, 306, 307, 308],
            ),
        ),
        (300, 3, mp_lit_name_list(&[15])),
        (301, 3, mp_lit_int(0)),
        (302, 3, mp_lit_int(0)),
        (303, 3, mp_lit_length(0.001)),
        (304, 3, mp_lit_unset()),
        (305, 3, mp_lit_int(0)),
        (306, 3, mp_lit_bool(true)),
        (307, 3, mp_lit_bool(false)),
        (308, 3, mp_lit_int(0)),
    ];
    let archive = build_archive(&nodes, &names, &calls, &stream);
    let (features, losses) = decode_design(&archive);
    let FeatureOperation::Fillet(fillet) = &features[0].definition.operation else {
        panic!("expected Fillet");
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("expected edge set");
    };
    let Picks::Named(members) = &edges.picks else {
        panic!("expected named pick");
    };
    let pick = &members.as_slice()[0];
    assert!(pick.resolved.is_none());
    assert!(matches!(
        &pick.resolution,
        Some(PickResolution::Unresolved(u)) if u.reason == UnresolvedPickReason::NotFound && u.candidates.is_none()
    ));
    assert!(pick.native.is_some());
    assert!(losses
        .iter()
        .any(|note| Shapr3dLossCode::HistoryReferenceUnresolved.matches(note)));
}

#[test]
fn decodes_boolean_join_and_keeps_unproven_mode_native() {
    let (stream, body_xmt, _, _, _) = super::core_ops_tests::cube_with_node_ids(1001, 1002, 2001);
    let names = vec![(
        10,
        0,
        r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[]}"#
            .to_owned(),
    )];
    let calls = vec![(pc6_call_key(1), pc6_call_data(500, &[0], &[10]))];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201])),
        (
            200,
            2,
            mp_step(80, "Join", "Boolean", &[300, 300, 301, 302, 302, 302, 303]),
        ),
        (
            201,
            2,
            mp_step(
                80,
                "Mode 1",
                "Boolean",
                &[300, 300, 304, 302, 303, 303, 303],
            ),
        ),
        (300, 3, mp_lit_name_list(&[10])),
        (301, 3, mp_lit_int(0)),
        (302, 3, mp_lit_bool(false)),
        (303, 3, mp_lit_bool(true)),
        (304, 3, mp_lit_int(1)),
    ];
    let archive = build_archive(&nodes, &names, &calls, &stream);
    let (features, losses) = decode_design(&archive);
    let FeatureOperation::Combine(join) = &features[0].definition.operation else {
        panic!("expected Combine");
    };
    assert_eq!(join.op, Some(BooleanOp::Join));
    assert_eq!(join.tools_after, Some(ToolDisposition::Consumed));
    let target = join.target.as_ref().expect("target selection");
    assert_eq!(
        single_set_resolved_id(&target.picks),
        format!("shapr3d:p500:body#{body_xmt}")
    );

    let FeatureOperation::Combine(other) = &features[1].definition.operation else {
        panic!("expected Combine");
    };
    assert!(matches!(&other.op, Some(BooleanOp::Native(k)) if k.as_str() == "shapr3d:boolean-1"));
    assert_eq!(other.tools_after, None);
    assert!(losses
        .iter()
        .any(|note| Shapr3dLossCode::HistoryOptionPartial.matches(note)));
}

#[test]
fn operation_with_unknown_param_count_falls_back_to_native() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let nodes = vec![
        (100, 0, mp_root(&[200, 201])),
        (
            200,
            2,
            mp_step(80, "Odd Fillet", "Fillet", &[300, 301, 302]),
        ),
        (
            201,
            2,
            mp_step(80, "Odd Offset", "OffsetFace", &[300, 301, 302, 303]),
        ),
        (300, 3, mp_lit_name_list(&[])),
        (301, 3, mp_lit_int(0)),
        (302, 3, mp_lit_int(0)),
        (303, 3, mp_lit_int(0)),
    ];
    let archive = build_archive(&nodes, &[], &[], &stream);
    let (features, losses) = decode_design(&archive);
    assert!(matches!(
        &features[0].definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "shapr3d:Fillet"
    ));
    assert!(matches!(
        &features[1].definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "shapr3d:OffsetFace"
    ));
    assert_eq!(
        losses
            .iter()
            .filter(|note| Shapr3dLossCode::HistoryStepNative.matches(note))
            .count(),
        2
    );
}
