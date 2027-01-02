// SPDX-License-Identifier: Apache-2.0
//! Unit and boundary tests for history reference resolution guards, step
//! qualifier roles, weak-name topological narrowing, core operation readers,
//! and negative variable extrusion handling.

use cadmpeg_parasolid::records::fields::NULL_REAL_BYTES;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::options::{Boolean, NativeOption};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickResolution, PickTarget, Picks, UnresolvedPickReason};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::topology::Graph;

use crate::loss::Shapr3dLossCode;
use crate::names::{
    CallCreated, CallKey, CallKind, CallRecord, CallTable, CallTouched, HistoryNameTable,
    TouchState,
};
use crate::sqlite::SqliteDb;
use crate::test_support::{sqlite_db_with_tables, zip_archive, Field, TableData};
use crate::Shapr3dCodec;

use super::dispatch::{collect_native_params, emit_native_step, HistoryContext, OutputCtx};
use super::expr::VariableScope;
use super::ids::step_feature_id;
use super::refs::{PartitionTopology, ResolvedRef, TargetKind, TopologyResolver};
use super::tree::{HistoryEncoding, HistoryNode, HistoryTree, StepNode};
use super::value::TypedValue;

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

fn mp_arr(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    crate::msgpack::test_encode::write_array_len(&mut out, items.len());
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn mp_int(value: i64) -> Vec<u8> {
    let mut out = Vec::new();
    crate::msgpack::test_encode::write_i64(&mut out, value);
    out
}

fn mp_u64(value: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(9);
    out.push(0xcf);
    out.extend_from_slice(&value.to_be_bytes());
    out
}

fn mp_bool(value: bool) -> Vec<u8> {
    vec![if value { 0xc3 } else { 0xc2 }]
}

fn mp_str(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    crate::msgpack::test_encode::write_str(&mut out, text);
    out
}

fn mp_f64(value: f64) -> Vec<u8> {
    let mut out = Vec::new();
    crate::msgpack::test_encode::write_f64(&mut out, value);
    out
}

fn mp_wrap(tagged: Vec<u8>) -> Vec<u8> {
    mp_arr(&[mp_arr(&[tagged])])
}

fn mp_inner(tagged: Vec<u8>) -> Vec<u8> {
    mp_arr(&[tagged])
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

fn mp_frame_map(origin: [f64; 3], axis: [f64; 3], ref_dir: [f64; 3]) -> Vec<u8> {
    mp_wrap(mp_arr(&[
        mp_int(4),
        mp_arr(&[
            mp_str("center"),
            mp_inner_map(&[("position", mp_inner_vec3(origin))]),
            mp_str("axis"),
            mp_inner_map(&[("coordinates", mp_inner_vec3(axis))]),
            mp_str("referenceDirection"),
            mp_inner_map(&[("coordinates", mp_inner_vec3(ref_dir))]),
        ]),
    ]))
}

fn two_face_partition(face_a: u32, face_b: u32, edge_ab: u32, edge_alt: u32) -> Vec<u8> {
    let mut stream = Vec::new();
    stream.extend_from_slice(
        b"PS\x00\x00\x00/: TRANSMIT FILE (partition) created by modeller\x00\x00\x00\x0fSCH_TEST_1_9999\x00",
    );

    // BODY #2
    stream.extend(rec(12, 24, 2, None));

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

    // FACE #4
    let mut fa = rec(14, 39, 4, Some(face_a));
    put_u16(&mut fa, 8, 1);
    fa[10..18].copy_from_slice(&NULL_REAL_BYTES);
    put_u16(&mut fa, 18, 5);
    put_u16(&mut fa, 20, 1);
    put_u16(&mut fa, 22, 6);
    put_u16(&mut fa, 24, 3);
    put_u16(&mut fa, 26, 12);
    fa[28] = b'+';
    for off in [29, 31, 33, 35, 37] {
        put_u16(&mut fa, off, 1);
    }
    stream.extend(fa);

    // FACE #5
    let mut fb = rec(14, 39, 5, Some(face_b));
    put_u16(&mut fb, 8, 1);
    fb[10..18].copy_from_slice(&NULL_REAL_BYTES);
    put_u16(&mut fb, 18, 1);
    put_u16(&mut fb, 20, 4);
    put_u16(&mut fb, 22, 7);
    put_u16(&mut fb, 24, 3);
    put_u16(&mut fb, 26, 12);
    fb[28] = b'-';
    for off in [29, 31, 33, 35, 37] {
        put_u16(&mut fb, off, 1);
    }
    stream.extend(fb);

    // LOOP #6 on FACE #4 -> FIN #8
    let mut la = rec(15, 16, 6, Some(20));
    put_u16(&mut la, 8, 1);
    put_u16(&mut la, 10, 8);
    put_u16(&mut la, 12, 4);
    put_u16(&mut la, 14, 1);
    stream.extend(la);

    // LOOP #7 on FACE #5 -> FIN #9
    let mut lb = rec(15, 16, 7, Some(21));
    put_u16(&mut lb, 8, 1);
    put_u16(&mut lb, 10, 9);
    put_u16(&mut lb, 12, 5);
    put_u16(&mut lb, 14, 1);
    stream.extend(lb);

    // FIN #8 on LOOP #6 -> EDGE #10, next FIN #17, VERTEX #15
    let mut fin_a = rec(17, 23, 8, None);
    put_u16(&mut fin_a, 4, 1);
    put_u16(&mut fin_a, 6, 6);
    put_u16(&mut fin_a, 8, 17);
    put_u16(&mut fin_a, 10, 17);
    put_u16(&mut fin_a, 12, 15);
    put_u16(&mut fin_a, 14, 9);
    put_u16(&mut fin_a, 16, 10);
    put_u16(&mut fin_a, 18, 1);
    put_u16(&mut fin_a, 20, 1);
    fin_a[22] = b'+';
    stream.extend(fin_a);

    // FIN #17 on LOOP #6 -> EDGE #16 (distinct edge on face #4 sharing vertex #15)
    let mut fin_alt = rec(17, 23, 17, None);
    put_u16(&mut fin_alt, 4, 1);
    put_u16(&mut fin_alt, 6, 6);
    put_u16(&mut fin_alt, 8, 8);
    put_u16(&mut fin_alt, 10, 8);
    put_u16(&mut fin_alt, 12, 15);
    put_u16(&mut fin_alt, 14, 1);
    put_u16(&mut fin_alt, 16, 16);
    put_u16(&mut fin_alt, 18, 1);
    put_u16(&mut fin_alt, 20, 1);
    fin_alt[22] = b'+';
    stream.extend(fin_alt);

    // FIN #9 on LOOP #7 -> EDGE #10, VERTEX #15
    let mut fin_b = rec(17, 23, 9, None);
    put_u16(&mut fin_b, 4, 1);
    put_u16(&mut fin_b, 6, 7);
    put_u16(&mut fin_b, 8, 9);
    put_u16(&mut fin_b, 10, 9);
    put_u16(&mut fin_b, 12, 15);
    put_u16(&mut fin_b, 14, 8);
    put_u16(&mut fin_b, 16, 10);
    put_u16(&mut fin_b, 18, 1);
    put_u16(&mut fin_b, 20, 1);
    fin_b[22] = b'-';
    stream.extend(fin_b);

    // EDGE #10 (shared between FACE #4 and FACE #5)
    let mut e10 = rec(16, 32, 10, Some(edge_ab));
    put_u16(&mut e10, 8, 1);
    e10[10..18].copy_from_slice(&NULL_REAL_BYTES);
    put_u16(&mut e10, 18, 8);
    put_u16(&mut e10, 20, 1);
    put_u16(&mut e10, 22, 1);
    put_u16(&mut e10, 24, 13);
    for off in [26, 28, 30] {
        put_u16(&mut e10, off, 1);
    }
    stream.extend(e10);

    // EDGE #16 (only on FACE #4, shares vertex #15 with EDGE #10)
    let mut e16 = rec(16, 32, 16, Some(edge_alt));
    put_u16(&mut e16, 8, 1);
    e16[10..18].copy_from_slice(&NULL_REAL_BYTES);
    put_u16(&mut e16, 18, 17);
    put_u16(&mut e16, 20, 1);
    put_u16(&mut e16, 22, 1);
    put_u16(&mut e16, 24, 13);
    for off in [26, 28, 30] {
        put_u16(&mut e16, off, 1);
    }
    stream.extend(e16);

    // PLANE #12
    let mut plane = rec(50, 91, 12, Some(401));
    for off in [8, 10, 12, 14, 16] {
        put_u16(&mut plane, off, 1);
    }
    plane[18] = b'+';
    put_f64(&mut plane, 59, 1.0);
    put_f64(&mut plane, 67, 1.0);
    stream.extend(plane);

    // LINE #13
    let mut line = rec(30, 67, 13, Some(402));
    for off in [8, 10, 12, 14, 16] {
        put_u16(&mut line, off, 1);
    }
    line[18] = b'+';
    put_f64(&mut line, 43, 1.0);
    stream.extend(line);

    // REGION #14
    stream.extend(rec(19, 16, 14, None));

    // VERTEX #15
    let mut vtx = rec(18, 28, 15, Some(500));
    put_u16(&mut vtx, 8, 1);
    put_u16(&mut vtx, 10, 8);
    put_u16(&mut vtx, 12, 1);
    put_u16(&mut vtx, 14, 1);
    put_u16(&mut vtx, 16, 19);
    vtx[18..26].copy_from_slice(&NULL_REAL_BYTES);
    put_u16(&mut vtx, 26, 1);
    stream.extend(vtx);

    // POINT #19
    let mut pt = rec(29, 40, 19, Some(501));
    for off in [8, 10, 12, 14] {
        put_u16(&mut pt, off, 1);
    }
    stream.extend(pt);

    stream
}

pub(super) fn cube_with_node_ids(
    face_a_node: u32,
    face_b_node: u32,
    edge_ab_node: u32,
) -> (Vec<u8>, u32, u32, u32, u32) {
    let mut stream = crate::test_support::cube_stream();
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let body_xmt = graph
        .of_kind(cadmpeg_parasolid::xt::node_kind::NodeKind::Body)
        .next()
        .expect("cube has body")
        .xmt();
    let faces: Vec<_> = graph
        .of_kind(cadmpeg_parasolid::xt::node_kind::NodeKind::Face)
        .collect();
    let mut chosen = None;
    for node_a in &faces {
        let edges_a = face_edges_of(&graph, node_a.xmt());
        for node_b in &faces {
            if node_a.xmt() == node_b.xmt() {
                continue;
            }
            let edges_b = face_edges_of(&graph, node_b.xmt());
            if let Some(&shared_edge) = edges_a.intersection(&edges_b).next() {
                chosen = Some((node_a.xmt(), node_b.xmt(), shared_edge));
                break;
            }
        }
        if chosen.is_some() {
            break;
        }
    }
    let (fa_xmt, fb_xmt, e_xmt) = chosen.expect("cube has two adjacent faces");
    assert!(stamp_record_node_id(&mut stream, 14, fa_xmt, face_a_node));
    assert!(stamp_record_node_id(&mut stream, 14, fb_xmt, face_b_node));
    assert!(stamp_record_node_id(&mut stream, 16, e_xmt, edge_ab_node));
    (stream, body_xmt, fa_xmt, fb_xmt, e_xmt)
}

fn face_edges_of(graph: &Graph, face_xmt: u32) -> BTreeSet<u32> {
    let loops: BTreeSet<u32> = graph
        .of_kind(cadmpeg_parasolid::xt::node_kind::NodeKind::Loop)
        .filter(|lp| lp.loop_fields().and_then(|f| f.face.map(u32::from)) == Some(face_xmt))
        .map(cadmpeg_parasolid::xt::topology::Node::xmt)
        .collect();
    graph
        .of_kind(cadmpeg_parasolid::xt::node_kind::NodeKind::Fin)
        .filter_map(|fin| {
            let fields = fin.fin_fields()?;
            if loops.contains(&u32::from(fields.loop_xmt?)) {
                Some(u32::from(fields.edge?))
            } else {
                None
            }
        })
        .collect()
}

fn stamp_record_node_id(stream: &mut [u8], tag: u16, xmt: u32, node_id: u32) -> bool {
    let t = tag.to_be_bytes();
    let x = u16::try_from(xmt).unwrap().to_be_bytes();
    let nid = xmt.to_be_bytes();
    let declared = [t[0], t[1], 0xff, x[0], x[1], nid[0], nid[1], nid[2], nid[3]];
    if let Some(pos) = stream.windows(declared.len()).position(|w| w == declared) {
        let off = pos + 5;
        stream[off..off + 4].copy_from_slice(&node_id.to_be_bytes());
        return true;
    }
    let plain = [t[0], t[1], x[0], x[1], nid[0], nid[1], nid[2], nid[3]];
    if let Some(pos) = stream.windows(plain.len()).position(|w| w == plain) {
        let off = pos + 4;
        stream[off..off + 4].copy_from_slice(&node_id.to_be_bytes());
        return true;
    }
    false
}

fn load_names(rows: &[(i64, i64, &str)]) -> HistoryNameTable {
    let table_rows: Vec<(u64, Vec<Field<'_>>)> = rows
        .iter()
        .map(|&(id, kind, data)| {
            (
                u64::try_from(id).unwrap(),
                vec![
                    Field::Int(id),
                    Field::Int(kind),
                    Field::Text(data),
                    Field::Int(95),
                ],
            )
        })
        .collect();
    let db_bytes = sqlite_db_with_tables(&[TableData {
        name: "HistoryNames",
        sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
        without_rowid: false,
        rows: table_rows,
    }]);
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&db_bytes, &arena, &DecodePolicy::default()).unwrap();
    let db = SqliteDb::open(root, &ctx).unwrap();
    let names = HistoryNameTable::load(&db).unwrap();
    ctx.finish_session().unwrap();
    names
}

fn empty_call_record(node_id: i64, op_name: &str) -> CallRecord {
    CallRecord {
        key: CallKey {
            node_id,
            indices: vec![0],
        },
        op_name: Some(op_name.to_owned()),
        kind: CallKind::PersistedCalls6,
        partitions: Vec::new(),
        partition_states: Vec::new(),
        record_entries: Vec::new(),
        touched: Vec::new(),
        created: Vec::new(),
        forked: Vec::new(),
        placements: Vec::new(),
    }
}

fn partition_topology(pid: i64, bytes: &[u8]) -> PartitionTopology {
    let graph = Graph::parse(bytes, &ParasolidFixedLayout);
    PartitionTopology::from_graph(&graph, &format!("shapr3d:p{pid}"), None)
}

#[test]
fn cyclic_edge_pair_names_terminate_without_stack_overflow() {
    let names = load_names(&[
        (
            1,
            7,
            r#"{"originals":[2],"neighborFaceOriginals0":[],"neighborFaceOriginals1":[]}"#,
        ),
        (2, 6, r#"{"originals":[1]}"#),
        (
            3,
            7,
            r#"{"originals":[4],"neighborFaceOriginals0":[],"neighborFaceOriginals1":[]}"#,
        ),
        (
            4,
            18,
            r#"{"callKey":{"nodeID":10,"entropy":[0]},"nameToAnchor":3}"#,
        ),
        (
            5,
            7,
            r#"{"originals":[6],"neighborFaceOriginals0":[],"neighborFaceOriginals1":[]}"#,
        ),
        (6, 5, r#"{"originals":[5]}"#),
    ]);
    let parts = BTreeMap::new();
    let imps = BTreeMap::new();
    let resolver = TopologyResolver::from_history(&names, None, &parts, &imps, &BTreeSet::new());
    for id in [1_u64, 3, 5] {
        assert_eq!(
            resolver.resolve_name(&names, id, TargetKind::Edge),
            ResolvedRef::Unresolved {
                reason: UnresolvedPickReason::NotFound,
                candidates: Vec::new(),
            }
        );
    }
}

#[test]
fn non_import_created_record_cannot_hijack_imported_body_lookup() {
    let ps_a = two_face_partition(101, 102, 201, 202);
    let ps_b = two_face_partition(301, 302, 401, 402);
    let parts = BTreeMap::from([
        (10, partition_topology(10, &ps_a)),
        (20, partition_topology(20, &ps_b)),
    ]);
    let imps = BTreeMap::new();
    let names = load_names(&[(1, 11, r#"{"bodyID":7,"identifier":null}"#)]);

    let mut non_import = empty_call_record(5, "Extrude");
    non_import.created.push(CallCreated {
        first_id: 7,
        partition_id: 10,
        tag: 1,
    });
    let mut real_import = empty_call_record(6, "MaterializeImportedBodies");
    real_import.created.push(CallCreated {
        first_id: 7,
        partition_id: 20,
        tag: 2,
    });
    let calls = CallTable {
        records: vec![non_import, real_import],
        import_transforms: BTreeMap::new(),
        unreadable_import_transforms: BTreeSet::new(),
        scan_capped: false,
    };
    let resolver =
        TopologyResolver::from_history(&names, Some(&calls), &parts, &imps, &BTreeSet::new());
    let expected = parts.get(&20).unwrap().body_id.clone().unwrap();
    assert_eq!(
        resolver.resolve_name(&names, 1, TargetKind::Body),
        ResolvedRef::Entities(vec![EntityRef::Body(expected)])
    );
}

#[test]
fn type1_qualifiers_resolve_unique_extrude_faces_and_reject_ambiguous() {
    let ps = two_face_partition(101, 102, 201, 202);
    let parts = BTreeMap::from([(10, partition_topology(10, &ps))]);
    let imps = BTreeMap::new();
    let names = load_names(&[
        (
            1,
            0,
            r#"{"callKey":{"nodeID":100,"entropy":[0]},"qualifier":0}"#,
        ),
        (
            2,
            0,
            r#"{"callKey":{"nodeID":100,"entropy":[1]},"qualifier":0}"#,
        ),
        (
            3,
            0,
            r#"{"callKey":{"nodeID":100,"entropy":[2]},"qualifier":1}"#,
        ),
        (
            4,
            0,
            r#"{"callKey":{"nodeID":100,"entropy":[3]},"qualifier":2}"#,
        ),
        (
            10,
            1,
            r#"{"callKeyPrefix":{"nodeID":100,"entropyPrefix":[0]},"qualifier":0}"#,
        ),
        (
            11,
            1,
            r#"{"callKeyPrefix":{"nodeID":100,"entropyPrefix":[]},"qualifier":0}"#,
        ),
        (
            12,
            1,
            r#"{"callKeyPrefix":{"nodeID":100,"entropyPrefix":[2]},"qualifier":1}"#,
        ),
        (
            13,
            1,
            r#"{"callKeyPrefix":{"nodeID":100,"entropyPrefix":[3]},"qualifier":2}"#,
        ),
        (
            20,
            0,
            r#"{"callKey":{"nodeID":200,"entropy":[0]},"qualifier":0}"#,
        ),
        (
            21,
            1,
            r#"{"callKeyPrefix":{"nodeID":200,"entropyPrefix":[0]},"qualifier":0}"#,
        ),
    ]);
    let mut rec = empty_call_record(100, "Extrude");
    rec.touched.push(CallTouched {
        tag: 0,
        partition_id: 10,
        state: TouchState::Changed,
        own_body_name: None,
        joined_tags: Vec::new(),
        tags: vec![101, 102, 101, 102],
        name_ids: vec![1, 2, 3, 4],
    });
    let mut other_rec = empty_call_record(200, "Fillet");
    other_rec.touched.push(CallTouched {
        tag: 0,
        partition_id: 10,
        state: TouchState::Changed,
        own_body_name: None,
        joined_tags: Vec::new(),
        tags: vec![101],
        name_ids: vec![20],
    });
    let calls = CallTable {
        records: vec![rec, other_rec],
        import_transforms: BTreeMap::new(),
        unreadable_import_transforms: BTreeSet::new(),
        scan_capped: false,
    };
    let extrudes = BTreeSet::from([100]);
    let resolver = TopologyResolver::from_history(&names, Some(&calls), &parts, &imps, &extrudes);

    let (side_pick, unres_side) = resolver.build_picked(&names, 10, TargetKind::Face);
    assert!(!unres_side);
    assert!(matches!(
        side_pick.target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ref feature,
            role: Some(GenerationRole::Side),
            ..
        }) if *feature == step_feature_id(100)
    ));

    let (amb_pick, unres_amb) = resolver.build_picked(&names, 11, TargetKind::Face);
    assert!(unres_amb);
    assert!(matches!(
        amb_pick.resolution,
        Some(PickResolution::Unresolved(ref u)) if u.reason == UnresolvedPickReason::MultipleCandidates
    ));

    let (end_pick, unres_end) = resolver.build_picked(&names, 12, TargetKind::Face);
    assert!(!unres_end);
    assert!(matches!(
        end_pick.target,
        PickTarget::Entity(TopoName::Generated {
            role: Some(GenerationRole::End),
            ..
        })
    ));

    let (start_pick, unres_start) = resolver.build_picked(&names, 13, TargetKind::Face);
    assert!(!unres_start);
    assert!(matches!(
        start_pick.target,
        PickTarget::Entity(TopoName::Generated {
            role: Some(GenerationRole::Start),
            ..
        })
    ));

    let (fillet_pick, unres_fillet) = resolver.build_picked(&names, 21, TargetKind::Face);
    assert!(!unres_fillet);
    assert!(matches!(fillet_pick.target, PickTarget::Native { .. }));
    assert_eq!(resolver.take_generated_face_names().len(), 2);
}

#[test]
fn weak_names_narrow_by_exact_topology_and_refuse_distance_only_type20() {
    let ps_a = two_face_partition(101, 102, 201, 202);
    let ps_b = two_face_partition(301, 302, 401, 402);
    let parts = BTreeMap::from([
        (10, partition_topology(10, &ps_a)),
        (20, partition_topology(20, &ps_b)),
    ]);
    let imps = BTreeMap::new();
    let body_b = parts.get(&20).unwrap().body_id.clone().unwrap();
    let names = load_names(&[
        (
            1,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[0]},"qualifier":4}"#,
        ),
        (
            2,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[1]},"qualifier":4}"#,
        ),
        (3, 5, r#"{"originals":[1,2]}"#),
        (
            4,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[2]},"qualifier":0}"#,
        ),
        (
            5,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[3]},"qualifier":0}"#,
        ),
        (
            6,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[4]},"qualifier":0}"#,
        ),
        (
            7,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[5]},"qualifier":0}"#,
        ),
        (
            8,
            0,
            r#"{"callKey":{"nodeID":1,"entropy":[6]},"qualifier":0}"#,
        ),
        (9, 8, r#"{"weakName":3,"faceNames":[6],"edgeNames":[]}"#),
        (10, 8, r#"{"weakName":3,"faceNames":[999],"edgeNames":[]}"#),
        (11, 6, r#"{"originals":[4,5]}"#),
        (
            12,
            9,
            r#"{"weakName":11,"corners":[[7,8]],"unsortedEdges":[],"parentBodyName":1}"#,
        ),
        (
            13,
            9,
            r#"{"weakName":11,"corners":[[999,998]],"unsortedEdges":[],"parentBodyName":1}"#,
        ),
        (
            14,
            10,
            r#"{"weakName":7,"fins":[{"originalFace":4,"nextFinEdge":8,"prevFinEdge":8},{"originalFace":5,"nextFinEdge":8,"prevFinEdge":8}],"parentBodyName":1}"#,
        ),
        (
            15,
            20,
            r#"{"weakName":12,"localCenters":[{"weakFaceName":12,"centerOfBBox":{"x":0.0,"y":0.0,"z":0.0}}]}"#,
        ),
    ]);
    let mut rec = empty_call_record(1, "Extrude");
    rec.touched.push(CallTouched {
        tag: 0,
        partition_id: 10,
        state: TouchState::Changed,
        own_body_name: None,
        joined_tags: Vec::new(),
        tags: vec![0, 101, 102, 201, 202],
        name_ids: vec![1, 4, 5, 7, 8],
    });
    rec.touched.push(CallTouched {
        tag: 1,
        partition_id: 20,
        state: TouchState::Changed,
        own_body_name: None,
        joined_tags: Vec::new(),
        tags: vec![0, 301],
        name_ids: vec![2, 6],
    });
    let calls = CallTable {
        records: vec![rec],
        import_transforms: BTreeMap::new(),
        unreadable_import_transforms: BTreeSet::new(),
        scan_capped: false,
    };
    let resolver =
        TopologyResolver::from_history(&names, Some(&calls), &parts, &imps, &BTreeSet::new());

    assert_eq!(
        resolver.resolve_name(&names, 9, TargetKind::Body),
        ResolvedRef::Entities(vec![EntityRef::Body(body_b)])
    );
    assert!(matches!(
        resolver.resolve_name(&names, 10, TargetKind::Body),
        ResolvedRef::Unresolved { .. }
    ));
    assert!(matches!(
        resolver.resolve_name(&names, 12, TargetKind::Face),
        ResolvedRef::Entities(ref v) if v.len() == 1 && matches!(v[0], EntityRef::Face(_))
    ));
    assert!(matches!(
        resolver.resolve_name(&names, 13, TargetKind::Face),
        ResolvedRef::Unresolved { .. }
    ));
    assert!(matches!(
        resolver.resolve_name(&names, 14, TargetKind::Edge),
        ResolvedRef::Entities(ref v) if v.len() == 1 && matches!(v[0], EntityRef::Edge(_))
    ));
    assert!(matches!(
        resolver.resolve_name(&names, 15, TargetKind::Face),
        ResolvedRef::Unresolved {
            reason: UnresolvedPickReason::NotFound,
            ..
        }
    ));
}

#[test]
fn core_ops_resolve_refs_and_reverse_negative_variable_extrude() {
    let (ps_live, _, _, _, _) = cube_with_node_ids(101, 102, 201);
    let key_ext = mp_arr(&[mp_int(20), mp_arr(&[mp_int(0)])]);
    let call_ext = mp_arr(&[
        mp_int(0),
        mp_arr(&[mp_int(0)]),
        mp_arr(&[
            mp_bool(true),
            mp_arr(&[
                mp_arr(&[]),
                mp_arr(&[mp_arr(&[
                    mp_int(10),
                    mp_arr(&[
                        mp_bool(true),
                        mp_arr(&[
                            mp_arr(&[mp_bool(false)]),
                            mp_arr(&[mp_bool(true), mp_int(1)]),
                            mp_arr(&[mp_int(0), mp_int(101)]),
                            mp_arr(&[mp_int(1), mp_int(2)]),
                            mp_int(0),
                            mp_int(0),
                            mp_arr(&[]),
                        ]),
                    ]),
                ])]),
                mp_arr(&[mp_arr(&[mp_int(0), mp_int(0)])]),
            ]),
        ]),
        mp_arr(&[mp_bool(false)]),
        mp_arr(&[mp_bool(false)]),
        mp_arr(&[mp_bool(false)]),
    ]);

    let root = mp_arr(&[mp_arr(&[mp_int(10), mp_int(20), mp_int(30), mp_int(40)])]);
    let var_d = mp_arr(&[mp_str("depth"), mp_int(1), mp_int(11)]);
    let lit_neg_len = mp_wrap(mp_arr(&[
        mp_int(12),
        mp_arr(&[mp_arr(&[mp_int(1), mp_int(1)]), mp_f64(-0.025)]),
    ]));
    let ext_step = mp_arr(&[
        mp_int(72),
        mp_int(72),
        mp_str("ExtNeg"),
        mp_str("Extrude"),
        mp_arr(&[
            mp_int(21),
            mp_int(22),
            mp_int(23),
            mp_int(24),
            mp_int(25),
            mp_int(26),
            mp_int(27),
            mp_int(28),
            mp_int(29),
            mp_int(25),
            mp_int(25),
        ]),
    ]);
    let del_step = mp_arr(&[
        mp_int(72),
        mp_int(72),
        mp_str("DelBody"),
        mp_str("Delete"),
        mp_arr(&[mp_int(31)]),
    ]);
    let xform_step = mp_arr(&[
        mp_int(72),
        mp_int(72),
        mp_str("MoveFace"),
        mp_str("Transform"),
        mp_arr(&[
            mp_int(24),
            mp_int(32),
            mp_int(24),
            mp_int(33),
            mp_int(34),
            mp_int(28),
        ]),
    ]);
    let lit_prof = mp_wrap(mp_arr(&[
        mp_int(9),
        mp_arr(&[mp_inner(mp_arr(&[mp_int(7), mp_u64(2)]))]),
    ]));
    let lit_var = mp_arr(&[mp_str("depth")]);
    let lit_zero_ang = mp_wrap(mp_arr(&[
        mp_int(12),
        mp_arr(&[mp_arr(&[mp_int(2), mp_int(1)]), mp_f64(0.0)]),
    ]));
    let lit_empty = mp_wrap(mp_arr(&[mp_int(9), mp_arr(&[])]));
    let lit_zero_int = mp_wrap(mp_arr(&[mp_int(2), mp_int(0)]));
    let lit_mode_join = mp_wrap(mp_arr(&[mp_int(2), mp_int(1)]));
    let lit_targets = mp_wrap(mp_arr(&[
        mp_int(9),
        mp_arr(&[mp_inner(mp_arr(&[mp_int(7), mp_u64(1)]))]),
    ]));
    let lit_false = mp_wrap(mp_arr(&[mp_int(1), mp_bool(false)]));
    let lit_true = mp_wrap(mp_arr(&[mp_int(1), mp_bool(true)]));
    let lit_face_list = mp_wrap(mp_arr(&[
        mp_int(9),
        mp_arr(&[
            mp_inner(mp_arr(&[mp_int(7), mp_u64(2)])),
            mp_inner(mp_arr(&[mp_int(7), mp_u64(999)])),
        ]),
    ]));
    let lit_frame = mp_frame_map([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let lit_frame_end = mp_frame_map([0.01, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);

    let db = sqlite_db_with_tables(&[
        TableData {
            name: "Settings",
            sql: "CREATE TABLE Settings(SettingName TEXT PRIMARY KEY, SettingValue TEXT)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Text("SchemaVersion"), Field::Text("275000")])],
        },
        TableData {
            name: "BodyRevisionPartitions",
            sql: "CREATE TABLE BodyRevisionPartitions(PartitionID INTEGER PRIMARY KEY, Block BLOB, Deltas BLOB, Phase INTEGER, IsDeleted INTEGER)",
            without_rowid: false,
            rows: vec![(
                10,
                vec![
                    Field::Int(10),
                    Field::Blob(&ps_live),
                    Field::Null,
                    Field::Int(2),
                    Field::Int(0),
                ],
            )],
        },
        TableData {
            name: "HistoryNames",
            sql: "CREATE TABLE HistoryNames(NameID INTEGER PRIMARY KEY, Type INTEGER, Data BLOB, Version INTEGER)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":20,"entropy":[0]},"qualifier":4}"#), Field::Int(95)]),
                (2, vec![Field::Int(2), Field::Int(0), Field::Text(r#"{"callKey":{"nodeID":20,"entropy":[1]},"qualifier":0}"#), Field::Int(95)]),
            ],
        },
        TableData {
            name: "PersistedCalls",
            sql: "CREATE TABLE PersistedCalls(CallKey BLOB, CallData BLOB)",
            without_rowid: false,
            rows: vec![(1, vec![Field::Blob(&key_ext), Field::Blob(&call_ext)])],
        },
        TableData {
            name: "HistoryTreeNodes",
            sql: "CREATE TABLE HistoryTreeNodes(HistoryTreeNodeID INTEGER PRIMARY KEY, HistoryTreeNodeType INTEGER, Properties BLOB)",
            without_rowid: false,
            rows: vec![
                (1, vec![Field::Int(1), Field::Int(0), Field::Blob(&root)]),
                (10, vec![Field::Int(10), Field::Int(4), Field::Blob(&var_d)]),
                (11, vec![Field::Int(11), Field::Int(3), Field::Blob(&lit_neg_len)]),
                (20, vec![Field::Int(20), Field::Int(2), Field::Blob(&ext_step)]),
                (21, vec![Field::Int(21), Field::Int(3), Field::Blob(&lit_prof)]),
                (22, vec![Field::Int(22), Field::Int(5), Field::Blob(&lit_var)]),
                (23, vec![Field::Int(23), Field::Int(3), Field::Blob(&lit_zero_ang)]),
                (24, vec![Field::Int(24), Field::Int(3), Field::Blob(&lit_empty)]),
                (25, vec![Field::Int(25), Field::Int(3), Field::Blob(&lit_zero_int)]),
                (26, vec![Field::Int(26), Field::Int(3), Field::Blob(&lit_mode_join)]),
                (27, vec![Field::Int(27), Field::Int(3), Field::Blob(&lit_targets)]),
                (28, vec![Field::Int(28), Field::Int(3), Field::Blob(&lit_false)]),
                (29, vec![Field::Int(29), Field::Int(3), Field::Blob(&lit_true)]),
                (30, vec![Field::Int(30), Field::Int(2), Field::Blob(&del_step)]),
                (31, vec![Field::Int(31), Field::Int(3), Field::Blob(&lit_targets)]),
                (40, vec![Field::Int(40), Field::Int(2), Field::Blob(&xform_step)]),
                (32, vec![Field::Int(32), Field::Int(3), Field::Blob(&lit_face_list)]),
                (33, vec![Field::Int(33), Field::Int(3), Field::Blob(&lit_frame)]),
                (34, vec![Field::Int(34), Field::Int(3), Field::Blob(&lit_frame_end)]),
            ],
        },
    ]);
    let archive = zip_archive(&[("workspace", &db)], false);
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = Shapr3dCodec
        .decode(&mut std::io::Cursor::new(&archive), &options)
        .unwrap();

    let ext = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == step_feature_id(20))
        .unwrap();
    let FeatureOperation::Extrude(ref e) = ext.definition.operation else {
        panic!("expected Extrude");
    };
    assert!(matches!(
        e.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true))
        })
    ));
    assert!(matches!(
        e.span,
        Some(Span::Between { ref end, .. })
            if matches!(end.as_ref(), Limit::Amount(Dimension::Negated(_)))
    ));
    let Picks::Named(ref prof_picks) = e.profile.picks else {
        panic!("expected named profile picks");
    };
    assert!(prof_picks.as_slice()[0].resolved.is_some());
    assert!(matches!(
        e.output.boolean,
        Some(Boolean::Apply {
            targets: Some(cadmpeg_ir::design::options::Targets::Selected(ref sel)),
            ..
        }) if matches!(&sel.picks, Picks::Named(m) if m.as_slice()[0].resolved.is_some())
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Shapr3dLossCode::HistoryExtrudeOptionPartial.matches(l)));

    let del = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == step_feature_id(30))
        .unwrap();
    let FeatureOperation::DeleteBodies(ref d) = del.definition.operation else {
        panic!("expected DeleteBodies");
    };
    let Picks::Named(ref del_picks) = d.bodies.picks else {
        panic!("expected named delete picks");
    };
    assert!(del_picks.as_slice()[0].resolved.is_some());

    let xf = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == step_feature_id(40))
        .unwrap();
    let FeatureOperation::MoveFaces(ref m) = xf.definition.operation else {
        panic!("expected MoveFaces");
    };
    let Picks::Named(ref xf_picks) = m.faces.picks else {
        panic!("expected named transform picks");
    };
    assert_eq!(xf_picks.as_slice().len(), 2);
    assert!(xf_picks.as_slice().iter().any(|p| p.resolved.is_some()));
    assert!(xf_picks
        .as_slice()
        .iter()
        .any(|p| matches!(p.resolution, Some(PickResolution::Unresolved(_)))));

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
}

#[test]
fn collect_native_params_decodes_list_children_instead_of_node_ids() {
    let mut nodes = BTreeMap::new();
    nodes.insert(
        1,
        HistoryNode::List {
            children: vec![2, 3],
        },
    );
    nodes.insert(2, HistoryNode::Literal(TypedValue::Int(42)));
    nodes.insert(
        3,
        HistoryNode::VarRef {
            name: "w".to_owned(),
        },
    );
    let tree = HistoryTree {
        encoding: Some(HistoryEncoding::MessagePack),
        root_id: None,
        nodes,
        steps: Vec::new(),
        var_defs: Vec::new(),
        suppressed_ids: BTreeSet::new(),
        suppression_unread: false,
        ranked: Vec::new(),
        damaged_steps: BTreeMap::new(),
        damaged_nodes: Vec::new(),
        scan_capped: false,
    };
    let mut opts = cadmpeg_ir::design::options::NativeOptions::new();
    collect_native_params(&tree, &[1], &mut opts);
    let Some(NativeOption::List(items)) = opts.values().next() else {
        panic!("expected decoded list option");
    };
    assert_eq!(items.len(), 2);
    assert!(matches!(
        items[0],
        NativeOption::Integer(Dimension::Literal(42))
    ));
    assert!(matches!(
        items[1],
        NativeOption::Text(Dimension::Literal(ref t)) if t.as_str() == "var:w"
    ));
}

#[test]
fn a_native_step_reports_a_list_that_it_states_in_part() {
    let elements = (2..=300).collect::<Vec<i64>>();
    let mut nodes = elements
        .iter()
        .map(|&id| (id, HistoryNode::Literal(TypedValue::Int(id))))
        .collect::<BTreeMap<_, _>>();
    nodes.insert(1, HistoryNode::List { children: elements });
    let tree = HistoryTree {
        encoding: Some(HistoryEncoding::MessagePack),
        root_id: None,
        nodes,
        steps: Vec::new(),
        ranked: Vec::new(),
        damaged_steps: BTreeMap::new(),
        var_defs: Vec::new(),
        suppressed_ids: BTreeSet::new(),
        suppression_unread: false,
        damaged_nodes: Vec::new(),
        scan_capped: false,
    };
    let names = load_names(&[]);
    let (parts, imported) = (BTreeMap::new(), BTreeMap::new());
    let refs = TopologyResolver::from_history(&names, None, &parts, &imported, &BTreeSet::new());
    let vars = VariableScope::default();
    let bodies = BTreeMap::new();
    let mut losses = Vec::new();
    let context = HistoryContext::new(
        &tree,
        &names,
        &refs,
        crate::ids::root_definition_id(),
        &vars,
        &OutputCtx {
            outputs: None,
            bodies_by_instance: &bodies,
        },
        &mut losses,
    );
    let step = StepNode {
        id: 7,
        version: None,
        secondary_version: None,
        step_name: String::new(),
        op_name: "Unread".to_owned(),
        params: vec![1],
        suppressed: false,
    };
    let outcome = emit_native_step(&context, &step, "operation has no typed history reader");
    let partial = Shapr3dLossCode::HistoryOptionPartial.note("").code;
    assert!(outcome.extra_losses.iter().any(|loss| loss.code == partial));
}

#[test]
fn imported_topology_key_does_not_collide_with_same_numbered_partition() {
    let part_stream = two_face_partition(101, 102, 201, 202);
    let imp_stream = two_face_partition(101, 102, 301, 302);
    let part_topo = partition_topology(5, &part_stream);
    let imp_topo = PartitionTopology::from_graph(
        &Graph::parse(&imp_stream, &ParasolidFixedLayout),
        "shapr3d:i5",
        None,
    );
    let imp_body = imp_topo.body_id.clone().unwrap();
    let expected_imp_face = EntityRef::Face(FaceId::mint("shapr3d:i5:face#4".to_owned()).unwrap());
    let wrong_part_face = EntityRef::Face(FaceId::mint("shapr3d:p5:face#4".to_owned()).unwrap());
    let parts = BTreeMap::from([(5, part_topo)]);
    let imps = BTreeMap::from([(5, (imp_body, imp_topo))]);
    let names = load_names(&[(1, 11, r#"{"bodyID":5,"identifier":101}"#)]);
    let resolver = TopologyResolver::from_history(&names, None, &parts, &imps, &BTreeSet::new());
    let resolved = resolver.resolve_name(&names, 1, TargetKind::Face);
    assert!(matches!(resolved, ResolvedRef::Entities(ref items) if items.len() == 1));
    if let ResolvedRef::Entities(items) = resolved {
        assert_ne!(items[0], wrong_part_face);
        assert!(items[0].id().starts_with("shapr3d:i5:face#"));
        assert_eq!(
            items[0].id().split('#').next(),
            expected_imp_face.id().split('#').next()
        );
    }
}
