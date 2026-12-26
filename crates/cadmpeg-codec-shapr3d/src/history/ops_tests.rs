// SPDX-License-Identifier: Apache-2.0
//! Public decode-path tests for history reference resolution and face/body
//! operation readers.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{InputReference, Relation, ScalarDimension};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::body::{
    PatternSeeds, ScaleFactors, SplitMode, SplitTool, TransformMode, TransformStep,
};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize, OffsetResult};
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, Spacing, Span, ToolDisposition};
use cadmpeg_ir::design::ops::surface::CurveDefinition;
use cadmpeg_ir::design::options::{BooleanOp, NativeOption, Thickness, WallSide};
use cadmpeg_ir::design::selection::{PickResolution, Picks, UnresolvedPickReason};
use cadmpeg_ir::math::Vector3;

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
    assert_eq!(single_resolved_id(&edges.picks), "shapr3d:p500:edge#10");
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
    assert_eq!(single_resolved_id(&edges.picks), "shapr3d:p500:face#4");
    assert!(losses
        .iter()
        .any(|note| Shapr3dLossCode::HistoryOptionPartial.matches(note)));
}

#[test]
fn decodes_chamfer_with_two_distances() {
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
        "shapr3d:p500:edge#10"
    );
    assert_eq!(
        single_set_resolved_id(&set.reference.as_ref().expect("reference face").picks),
        "shapr3d:p500:face#4"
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
        "shapr3d:p500:face#4"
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
    let stream = two_face_partition_stream(1001, 1002, 2001);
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
    assert_eq!(single_set_resolved_id(&target.picks), "shapr3d:p500:body#2");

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

fn mp_lit_real(value: f64) -> Vec<u8> {
    mp_lit_wrap(mp_array(&[
        mp_int(12),
        mp_array(&[mp_array(&[mp_int(0), mp_int(0)]), mp_f64(value)]),
    ]))
}

fn mp_lit_angle(rad: f64) -> Vec<u8> {
    mp_lit_wrap(mp_array(&[
        mp_int(12),
        mp_array(&[mp_array(&[mp_int(2), mp_int(1)]), mp_f64(rad)]),
    ]))
}

fn mp_lit_vec3_inner(v: [f64; 3]) -> Vec<u8> {
    mp_array(&[mp_array(&[
        mp_int(5),
        mp_array(&[mp_f64(v[0]), mp_f64(v[1]), mp_f64(v[2])]),
    ])])
}

fn mp_lit_map_inner(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut flat = Vec::with_capacity(entries.len() * 2);
    for (key, val) in entries {
        flat.push(mp_str(key));
        flat.push(val.clone());
    }
    mp_array(&[mp_array(&[mp_int(4), mp_array(&flat)])])
}

fn mp_lit_map(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    mp_array(&[mp_lit_map_inner(entries)])
}

fn mp_dir_map(v: [f64; 3]) -> Vec<u8> {
    mp_lit_map(&[("coordinates", mp_lit_vec3_inner(v))])
}

fn mp_frame_map(origin_m: [f64; 3], normal: [f64; 3], x_hint: [f64; 3]) -> Vec<u8> {
    let center = mp_lit_map_inner(&[("position", mp_lit_vec3_inner(origin_m))]);
    let axis = mp_lit_map_inner(&[("coordinates", mp_lit_vec3_inner(normal))]);
    let ref_dir = mp_lit_map_inner(&[("coordinates", mp_lit_vec3_inner(x_hint))]);
    mp_lit_map(&[
        ("center", center),
        ("axis", axis),
        ("referenceDirection", ref_dir),
    ])
}

fn mp_var_def(name: &str, kind: i64, value_node: i64) -> Vec<u8> {
    mp_array(&[mp_str(name), mp_int(kind), mp_int(value_node)])
}

fn mp_var_ref(name: &str) -> Vec<u8> {
    mp_array(&[mp_str(name)])
}

#[test]
fn decodes_shell_positive_negative_and_rejects_zero() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let names = vec![(
        10,
        0,
        r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#
            .to_owned(),
    )];
    let calls = vec![(pc6_call_key(1), pc6_call_data(500, &[1001], &[10]))];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201, 202])),
        (200, 2, mp_step(80, "Shell Out", "Shell", &[300, 301])),
        (201, 2, mp_step(80, "Shell In", "Shell", &[300, 302])),
        (202, 2, mp_step(80, "Shell Zero", "Shell", &[300, 303])),
        (300, 3, mp_lit_name_list(&[10])),
        (301, 3, mp_lit_length(0.002)),
        (302, 3, mp_lit_length(-0.003)),
        (303, 3, mp_lit_length(0.0)),
    ];
    let (features, losses) = decode_design(&build_archive(&nodes, &names, &calls, &stream));
    let FeatureOperation::Shell(out_shell) = &features[0].definition.operation else {
        panic!("expected Shell");
    };
    assert_eq!(
        single_set_resolved_id(&out_shell.removed.picks),
        "shapr3d:p500:face#4"
    );
    assert!(matches!(
        &out_shell.thickness,
        Some(Thickness::OneSide {
            value: Some(Dimension::Literal(t)),
            side: Some(WallSide::Outside),
        }) if (t.get() - 2.0).abs() < 1e-9
    ));
    let FeatureOperation::Shell(in_shell) = &features[1].definition.operation else {
        panic!("expected Shell");
    };
    assert!(matches!(
        &in_shell.thickness,
        Some(Thickness::OneSide {
            value: Some(Dimension::Literal(t)),
            side: Some(WallSide::Inside),
        }) if (t.get() - 3.0).abs() < 1e-9
    ));
    assert!(matches!(
        &features[2].definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "shapr3d:Shell"
    ));
    assert_eq!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryOptionPartial.matches(n))
            .count(),
        2
    );
    assert_eq!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryStepNative.matches(n))
            .count(),
        1
    );
}

#[test]
fn decodes_offset_plane_and_mid_plane_with_principal_offset_guard() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let names = vec![
        (10, 16, r#"{"kind":3}"#.to_owned()),
        (
            11,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            12,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
    ];
    let calls = vec![(
        pc6_call_key(1),
        pc6_call_data(500, &[1001, 1002], &[11, 12]),
    )];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201, 202, 203])),
        (
            200,
            2,
            mp_step(
                80,
                "Offset Zero",
                "CreateCGPlaneWithFaceOffset",
                &[300, 301, 302],
            ),
        ),
        (
            201,
            2,
            mp_step(
                80,
                "Offset NonZero",
                "CreateCGPlaneWithFaceOffset",
                &[300, 303, 302],
            ),
        ),
        (
            202,
            2,
            mp_step(
                80,
                "Offset Face",
                "CreateCGPlaneWithFaceOffset",
                &[304, 303, 302],
            ),
        ),
        (
            203,
            2,
            mp_step(
                80,
                "Mid Plane",
                "CreateCGPlaneWithMidPlane",
                &[304, 305, 302],
            ),
        ),
        (300, 3, mp_lit_name(10)),
        (301, 3, mp_lit_length(0.0)),
        (302, 3, mp_lit_length(0.05)),
        (303, 3, mp_lit_length(0.01)),
        (304, 3, mp_lit_name(11)),
        (305, 3, mp_lit_name(12)),
    ];
    let (features, losses) = decode_design(&build_archive(&nodes, &names, &calls, &stream));

    let FeatureOperation::Datum(zero_datum) = &features[0].definition.operation else {
        panic!("expected Datum");
    };
    let DatumElement::Plane(zero_plane) = &zero_datum.element else {
        panic!("expected Plane");
    };
    let val = zero_plane
        .resolved
        .as_ref()
        .expect("zero offset principal plane resolves");
    assert!((val.origin.get().z).abs() < 1e-12);
    assert!((Vector3::from(val.normal).z - 1.0).abs() < 1e-12);
    assert!(matches!(
        &zero_plane.inputs[0].value,
        Some(ScalarDimension::Length(Dimension::Literal(l))) if l.get() == 0.0
    ));
    assert!(matches!(
        zero_datum.source_settings.iter().find(|(k, _)| k.as_str() == "shapr3d:display_size"),
        Some((_, NativeOption::Length(Dimension::Literal(l)))) if (l.get() - 50.0).abs() < 1e-9
    ));

    let FeatureOperation::Datum(nz_datum) = &features[1].definition.operation else {
        panic!("expected Datum");
    };
    let DatumElement::Plane(nz_plane) = &nz_datum.element else {
        panic!("expected Plane");
    };
    assert!(nz_plane.resolved.is_none());
    assert!(matches!(
        &nz_plane.inputs[0].value,
        Some(ScalarDimension::Length(Dimension::Literal(l))) if (l.get() - 10.0).abs() < 1e-9
    ));

    let FeatureOperation::Datum(face_datum) = &features[2].definition.operation else {
        panic!("expected Datum");
    };
    let DatumElement::Plane(face_plane) = &face_datum.element else {
        panic!("expected Plane");
    };
    assert!(face_plane.resolved.is_none());

    let FeatureOperation::Datum(mid_datum) = &features[3].definition.operation else {
        panic!("expected Datum");
    };
    let DatumElement::Plane(mid_plane) = &mid_datum.element else {
        panic!("expected Plane");
    };
    assert!(matches!(
        mid_plane.inputs[0].role.as_ref().map(|r| &r.relation),
        Some(Relation::Midway)
    ));
    assert!(matches!(
        &mid_plane.inputs[0].reference,
        Some(InputReference::Picks(sel)) if matches!(&sel.picks, Picks::Named(m) if m.as_slice().len() == 2)
    ));
    assert_eq!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryOptionPartial.matches(n))
            .count(),
        3
    );
}

#[test]
fn decodes_align_and_rotate_with_selection_and_angle_guards() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let names = vec![
        (
            10,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            11,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (12, 16, r#"{"kind":2}"#.to_owned()),
    ];
    let calls = vec![(pc6_call_key(1), pc6_call_data(500, &[0, 1001], &[10, 11]))];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201, 202, 203])),
        (
            200,
            2,
            mp_step(80, "Align 1", "Align", &[300, 301, 302, 303, 303]),
        ),
        (
            201,
            2,
            mp_step(80, "Rotate Body", "Rotate", &[300, 304, 305, 306, 307, 308]),
        ),
        (
            202,
            2,
            mp_step(80, "Rotate Face", "Rotate", &[305, 304, 305, 306, 307, 309]),
        ),
        (
            203,
            2,
            mp_step(
                80,
                "Rotate Empty",
                "Rotate",
                &[305, 305, 304, 306, 307, 309],
            ),
        ),
        (300, 3, mp_lit_name_list(&[10])),
        (
            301,
            3,
            mp_frame_map([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ),
        (
            302,
            3,
            mp_frame_map([0.01, 0.02, 0.03], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ),
        (303, 3, mp_lit_unset()),
        (304, 3, mp_lit_name_list(&[11])),
        (305, 3, mp_lit_name_list(&[])),
        (306, 3, mp_lit_name(12)),
        (307, 3, mp_lit_angle(std::f64::consts::FRAC_PI_4)),
        (308, 3, mp_lit_bool(true)),
        (309, 3, mp_lit_bool(false)),
    ];
    let (features, losses) = decode_design(&build_archive(&nodes, &names, &calls, &stream));

    let FeatureOperation::TransformBodies(align) = &features[0].definition.operation else {
        panic!("expected TransformBodies");
    };
    assert_eq!(
        single_set_resolved_id(&align.bodies.picks),
        "shapr3d:p500:body#2"
    );
    let TransformStep::FrameToFrame { from, to } = &align.transformation.steps[0] else {
        panic!("expected FrameToFrame");
    };
    let to_val = to.resolved.as_ref().expect("target frame");
    assert!((to_val.origin.get().x - 10.0).abs() < 1e-9);
    assert!((to_val.origin.get().y - 20.0).abs() < 1e-9);
    assert!((to_val.origin.get().z - 30.0).abs() < 1e-9);
    assert!(from.resolved.is_some());

    let FeatureOperation::TransformBodies(rot_body) = &features[1].definition.operation else {
        panic!("expected TransformBodies");
    };
    assert!(matches!(
        &rot_body.mode,
        Some(TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            ..
        })
    ));
    assert!(matches!(
        &rot_body.transformation.steps[0],
        TransformStep::Rotate { angle: Some(Dimension::Literal(a)), .. }
            if (a.get() - std::f64::consts::FRAC_PI_4).abs() < 1e-12
    ));
    assert!(rot_body
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:rotate_faces"));

    let FeatureOperation::MoveFaces(rot_face) = &features[2].definition.operation else {
        panic!("expected MoveFaces");
    };
    assert_eq!(
        single_set_resolved_id(&rot_face.faces.picks),
        "shapr3d:p500:face#4"
    );

    assert!(matches!(
        &features[3].definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "shapr3d:Rotate"
    ));
    assert_eq!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryOptionPartial.matches(n))
            .count(),
        2
    );
    assert_eq!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryStepNative.matches(n))
            .count(),
        1
    );
}

#[test]
fn decodes_loft_union_subtract_split_revolve_sweep_mirror_and_project_edge() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let names = vec![
        (
            10,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[]}"#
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
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[2]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            13,
            7,
            r#"{"neighborFaceOriginals0":[11],"neighborFaceOriginals1":[12],"originals":[]}"#
                .to_owned(),
        ),
        (14, 16, r#"{"kind":2}"#.to_owned()),
        (15, 16, r#"{"kind":3}"#.to_owned()),
    ];
    let calls = vec![(
        pc6_call_key(1),
        pc6_call_data(500, &[0, 1001, 1002], &[10, 11, 12]),
    )];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201, 202, 203, 204, 205, 206, 207])),
        (
            200,
            2,
            mp_step(
                80,
                "Loft 1",
                "Loft",
                &[301, 310, 311, 311, 312, 313, 312, 313],
            ),
        ),
        (
            201,
            2,
            mp_step(
                80,
                "Union 1",
                "Union",
                &[302, 302, 310, 310, 310, 310, 303, 310],
            ),
        ),
        (
            202,
            2,
            mp_step(80, "Sub 1", "Subtract", &[300, 300, 310, 310, 310, 310]),
        ),
        (203, 2, mp_step(80, "Split 1", "Split", &[300, 304, 310])),
        (
            204,
            2,
            mp_step(80, "Rev 1", "Revolve", &[304, 305, 314, 315]),
        ),
        (205, 2, mp_step(80, "Sweep 1", "Sweep", &[304, 306])),
        (
            206,
            2,
            mp_step(80, "Mirror 1", "Mirror", &[300, 304, 307, 316, 311]),
        ),
        (207, 2, mp_step(80, "Proj 1", "ProjectEdge", &[306, 304])),
        (300, 3, mp_lit_name_list(&[10])),
        (301, 3, mp_lit_name_list(&[11, 12])),
        (302, 3, mp_lit_name_list(&[])),
        (303, 3, mp_lit_name_list(&[10, 11])),
        (304, 3, mp_lit_name_list(&[11])),
        (305, 3, mp_lit_name(14)),
        (306, 3, mp_lit_name_list(&[13])),
        (307, 3, mp_lit_name(15)),
        (310, 3, mp_lit_bool(false)),
        (311, 3, mp_lit_unset()),
        (312, 3, mp_lit_int(0)),
        (313, 3, mp_lit_real(1.0)),
        (314, 3, mp_lit_angle(std::f64::consts::PI)),
        (315, 3, mp_lit_length(0.0)),
        (316, 3, mp_lit_bool(true)),
    ];
    let (features, losses) = decode_design(&build_archive(&nodes, &names, &calls, &stream));
    assert_eq!(features.len(), 8);

    let FeatureOperation::Loft(loft) = &features[0].definition.operation else {
        panic!("expected Loft");
    };
    assert_eq!(loft.sections.len(), 2);
    assert_eq!(loft.shape.closed, Some(Dimension::Literal(false)));

    let FeatureOperation::Combine(union_op) = &features[1].definition.operation else {
        panic!("expected Union Combine");
    };
    assert_eq!(union_op.op, Some(BooleanOp::Join));
    assert_eq!(union_op.tools_after, Some(ToolDisposition::Consumed));
    assert_eq!(
        single_set_resolved_id(&union_op.target.as_ref().expect("target").picks),
        "shapr3d:p500:body#2"
    );

    let FeatureOperation::Combine(sub_op) = &features[2].definition.operation else {
        panic!("expected Subtract Combine");
    };
    assert_eq!(sub_op.op, Some(BooleanOp::Cut));
    assert_eq!(sub_op.tools_after, Some(ToolDisposition::Consumed));

    let FeatureOperation::Split(split) = &features[3].definition.operation else {
        panic!("expected Split");
    };
    assert!(matches!(
        &split.mode,
        SplitMode::ByTools {
            targets: Some(_),
            tools: SplitTool::Geometry { .. },
            ..
        }
    ));

    let FeatureOperation::Revolve(rev) = &features[4].definition.operation else {
        panic!("expected Revolve");
    };
    assert!(matches!(
        &rev.span,
        Some(Span::Between { start, end })
            if matches!(**start, Limit::AtOrigin)
            && matches!(**end, Limit::Amount(Dimension::Literal(a)) if (a.get() - std::f64::consts::PI).abs() < 1e-12)
    ));

    let FeatureOperation::Sweep(sweep) = &features[5].definition.operation else {
        panic!("expected Sweep");
    };
    assert_eq!(
        single_resolved_id(&sweep.path.picks),
        "shapr3d:p500:edge#10"
    );

    let FeatureOperation::Pattern(mirror) = &features[6].definition.operation else {
        panic!("expected Mirror Pattern");
    };
    assert!(matches!(&mirror.seeds, PatternSeeds::Bodies { .. }));
    assert!(matches!(
        &mirror.layout,
        PatternLayout::Mirror(m)
            if m.plane.resolved.as_ref().is_some_and(|p| (Vector3::from(p.normal).z - 1.0).abs() < 1e-12)
    ));
    assert!(mirror
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:mirror_faces"));

    let FeatureOperation::Curve(proj) = &features[7].definition.operation else {
        panic!("expected ProjectEdge Curve");
    };
    assert!(matches!(
        &proj.definition,
        CurveDefinition::Projection { source, onto, direction: None }
            if single_set_resolved_id(&source.picks) == "shapr3d:p500:edge#10"
            && single_set_resolved_id(&onto.picks) == "shapr3d:p500:face#4"
    ));

    assert!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryOptionPartial.matches(n))
            .count()
            >= 9
    );
}

#[test]
fn decodes_scale_and_linear_pattern_with_guards() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let names = vec![
        (
            10,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":4,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
        (
            11,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":0,"sourceTopologyNames":[]}"#
                .to_owned(),
        ),
    ];
    let calls = vec![(pc6_call_key(1), pc6_call_data(500, &[0, 1001], &[10, 11]))];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201, 202, 203])),
        (
            200,
            2,
            mp_step(
                80,
                "Scale U",
                "Scale",
                &[300, 301, 301, 302, 303, 303, 303, 304, 305],
            ),
        ),
        (
            201,
            2,
            mp_step(
                80,
                "Scale Bad",
                "Scale",
                &[300, 301, 301, 302, 303, 306, 307, 304, 305],
            ),
        ),
        (
            202,
            2,
            mp_step(
                80,
                "LP 2Axis",
                "LinearPattern",
                &[
                    300, 308, 302, 310, 313, 314, 316, 311, 313, 315, 317, 312, 313, 318, 319,
                ],
            ),
        ),
        (
            203,
            2,
            mp_step(
                80,
                "LP 3Axis",
                "LinearPattern",
                &[
                    300, 301, 302, 310, 313, 314, 316, 311, 313, 315, 317, 312, 313, 315, 316,
                ],
            ),
        ),
        (300, 3, mp_lit_name_list(&[10])),
        (301, 3, mp_lit_name_list(&[])),
        (302, 3, mp_lit_unset()),
        (303, 3, mp_lit_real(2.0)),
        (304, 3, mp_lit_bool(true)),
        (305, 3, mp_lit_bool(false)),
        (306, 3, mp_lit_real(0.0)),
        (307, 3, mp_lit_real(3.0)),
        (308, 3, mp_lit_name_list(&[11])),
        (310, 3, mp_dir_map([2.0, 0.0, 0.0])),
        (311, 3, mp_dir_map([0.0, 1.0, 0.0])),
        (312, 3, mp_dir_map([0.0, 0.0, 1.0])),
        (313, 3, mp_lit_int(0)),
        (314, 3, mp_lit_real(4.0)),
        (315, 3, mp_lit_real(2.0)),
        (316, 3, mp_lit_length(0.015)),
        (317, 3, mp_lit_length(-0.02)),
        (318, 3, mp_lit_real(3.0)),
        (319, 3, mp_lit_unset()),
    ];
    let (features, losses) = decode_design(&build_archive(&nodes, &names, &calls, &stream));

    let FeatureOperation::TransformBodies(scale_u) = &features[0].definition.operation else {
        panic!("expected Scale TransformBodies");
    };
    assert!(matches!(
        &scale_u.transformation.steps[0],
        TransformStep::Scale {
            factors: Some(ScaleFactors::Uniform(Dimension::Literal(f))),
            ..
        } if (f.get() - 2.0).abs() < 1e-12
    ));

    let FeatureOperation::TransformBodies(scale_bad) = &features[1].definition.operation else {
        panic!("expected Scale TransformBodies");
    };
    assert!(matches!(
        &scale_bad.transformation.steps[0],
        TransformStep::Scale {
            factors: Some(ScaleFactors::PerAxis {
                factors: [Some(_), None, Some(_)],
                ..
            }),
            ..
        }
    ));
    assert!(scale_bad
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:scale_uniform"));
    assert!(scale_bad
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:scale_factor_y"));

    let FeatureOperation::Pattern(lp2) = &features[2].definition.operation else {
        panic!("expected LinearPattern");
    };
    let PatternLayout::Linear(layout2) = &lp2.layout else {
        panic!("expected Linear layout");
    };
    let d1 = layout2.first.direction.resolved.expect("dir 1");
    assert!((Vector3::from(d1).x - 1.0).abs() < 1e-12);
    assert!(matches!(
        &layout2.first.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(4)),
            pitch: Some(Dimension::Literal(p)),
        } if (p.get() - 15.0).abs() < 1e-9
    ));
    assert!(matches!(
        layout2.second.as_ref().map(|s| &s.run.spacing),
        Some(Spacing::Pitch {
            count: Some(Dimension::Literal(2)),
            pitch: Some(Dimension::Literal(p)),
        }) if (p.get() + 20.0).abs() < 1e-9
    ));
    assert!(lp2
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:pattern_faces"));
    assert!(lp2
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:pattern_axis2_dir"));
    assert!(lp2
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:pattern_axis2_count"));

    let FeatureOperation::Pattern(lp3) = &features[3].definition.operation else {
        panic!("expected LinearPattern");
    };
    assert!(matches!(&lp3.layout, PatternLayout::Composite(stages) if stages.len() == 2));

    // Scale U (1) + Scale Bad (3: low sample, uniform mismatch, invalid factor) + LP2 (3: low sample, dropped faces, skipped axis 2) + LP3 (1) = 8
    assert_eq!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryOptionPartial.matches(n))
            .count(),
        8
    );
}

#[test]
fn decodes_variable_fillet_and_guards_chamfer_p4_and_ref2() {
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
        (100, 0, mp_root(&[150, 151, 200, 201, 202, 203])),
        (150, 4, mp_var_def("r_pos", 1, 160)),
        (151, 4, mp_var_def("r_zero", 1, 161)),
        (
            152,
            2,
            mp_step(80, "", "ArithmeticBinaryOperation", &[162, 160, 160]),
        ),
        (160, 3, mp_lit_length(0.0007)),
        (161, 3, mp_lit_length(0.0)),
        (162, 3, mp_lit_int(0)),
        (
            200,
            2,
            mp_step(
                80,
                "Var Fillet",
                "Fillet",
                &[300, 301, 301, 302, 303, 301, 304, 305, 301],
            ),
        ),
        (
            201,
            2,
            mp_step(
                80,
                "Zero Var Fillet",
                "Fillet",
                &[300, 301, 301, 306, 303, 301, 304, 305, 301],
            ),
        ),
        (
            202,
            2,
            mp_step(
                80,
                "Bad Second Chamfer",
                "Chamfer",
                &[300, 307, 308, 309, 310, 305],
            ),
        ),
        (
            203,
            2,
            mp_step(
                80,
                "Expr Fillet",
                "Fillet",
                &[300, 301, 301, 152, 303, 301, 304, 305, 301],
            ),
        ),
        (300, 3, mp_lit_name_list(&[12])),
        (301, 3, mp_lit_int(0)),
        (302, 5, mp_var_ref("r_pos")),
        (303, 3, mp_lit_unset()),
        (304, 3, mp_lit_bool(true)),
        (305, 3, mp_lit_bool(false)),
        (306, 5, mp_var_ref("r_zero")),
        (307, 3, mp_lit_name(10)),
        (308, 3, mp_lit_name(11)),
        (309, 3, mp_lit_length(0.002)),
        (310, 3, mp_lit_length(-0.001)),
    ];
    let (features, losses) = decode_design(&build_archive(&nodes, &names, &calls, &stream));

    let FeatureOperation::Fillet(var_fillet) = &features[0].definition.operation else {
        panic!("expected Fillet");
    };
    let FilletSet::Edges { section, .. } = &var_fillet.sets[0] else {
        panic!("expected edge set");
    };
    assert!(matches!(
        &section.size,
        Some(FilletSize::Radius(Dimension::Parameter(_)))
    ));
    assert!(matches!(
        &features[1].definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "shapr3d:Fillet"
    ));

    let FeatureOperation::Chamfer(chamfer) = &features[2].definition.operation else {
        panic!("expected Chamfer");
    };
    assert!(matches!(
        &chamfer.sets[0].size,
        Some(ChamferSize::Distance(_))
    ));
    let FeatureOperation::Fillet(expr_fillet) = &features[3].definition.operation else {
        panic!("expected Fillet");
    };
    let FilletSet::Edges {
        section: expr_section,
        ..
    } = &expr_fillet.sets[0]
    else {
        panic!("expected edge set");
    };
    assert!(matches!(
        &expr_section.size,
        Some(FilletSize::Radius(Dimension::Parameter(_)))
    ));
    assert!(losses
        .iter()
        .any(|n| Shapr3dLossCode::HistoryExpressionPartial.matches(n)));
    assert!(chamfer
        .native_options
        .keys()
        .any(|k| k.as_str() == "shapr3d:chamfer_p4"));
    assert!(matches!(
        chamfer.native_options.iter().find(|(k, _)| k.as_str() == "shapr3d:chamfer_ref_face_2"),
        Some((_, NativeOption::Text(Dimension::Literal(t)))) if t.as_str() == "shapr3d:p500:face#5"
    ));
    assert_eq!(
        losses
            .iter()
            .filter(|n| Shapr3dLossCode::HistoryOptionPartial.matches(n))
            .count(),
        2
    );
}

#[test]
fn emits_partial_losses_for_delete_faces_and_symmetric_extrude() {
    let stream = two_face_partition_stream(1001, 1002, 2001);
    let names = vec![(
        10,
        0,
        r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":0,"sourceTopologyNames":[]}"#
            .to_owned(),
    )];
    let calls = vec![(pc6_call_key(1), pc6_call_data(500, &[1001], &[10]))];
    let nodes = vec![
        (100, 0, mp_root(&[200, 201])),
        (200, 2, mp_step(80, "Del Face", "Delete", &[300])),
        (
            201,
            2,
            mp_step(
                80,
                "Sym Ext",
                "Extrude",
                &[300, 301, 302, 303, 304, 304, 303, 305, 305, 306, 304],
            ),
        ),
        (300, 3, mp_lit_name_list(&[10])),
        (301, 3, mp_lit_length(0.005)),
        (302, 3, mp_lit_angle(0.0)),
        (303, 3, mp_lit_name_list(&[])),
        (304, 3, mp_lit_int(0)),
        (305, 3, mp_lit_bool(false)),
        (306, 3, mp_lit_int(1)),
    ];
    let (features, losses) = decode_design(&build_archive(&nodes, &names, &calls, &stream));
    assert!(matches!(
        &features[0].definition.operation,
        FeatureOperation::DeleteFaces(_)
    ));
    assert!(matches!(
        &features[1].definition.operation,
        FeatureOperation::Extrude(_)
    ));
    assert!(losses
        .iter()
        .any(|n| Shapr3dLossCode::HistoryOptionPartial.matches(n)));
    assert!(losses
        .iter()
        .any(|n| Shapr3dLossCode::HistoryExtrudeOptionPartial.matches(n)));
}
