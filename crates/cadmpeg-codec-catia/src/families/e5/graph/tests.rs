use super::super::support::{E5CurveSupport, E5CurveSupportKind, E5EdgeSupport};
use super::{
    contradictory_faces, curve_support_reference_closes, orient_loops, parse_body_root,
    parse_jet_pcurve, parse_nurbs_pcurve, parse_pcurve, parse_topology, records, solve_loop_chain,
    E5BoundEntry, E5Bounds, E5Edge, E5Face, E5Loop, E5LoopMember, E5Pcurve, E5PcurveJetSite,
    E5Topology, Record, Sign,
};
use crate::families::e5::tests::e5_loop_members;
use crate::test_support::test_b5::{finite, finite_lane, finite_pair};
use crate::test_support::test_e5::{affine_support, append_e5_record, e5_axis_system_stream};
use std::collections::{BTreeMap, HashSet};

mod carrier_records;
mod left_out_faces;
mod reference_chains;

macro_rules! e5_test_context {
    ($ctx:ident) => {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let ($ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
            .expect("build the decode context");
        let _ = &$ctx;
    };
}

fn correspondence() -> super::super::support::E5EquivalentParameters {
    use super::super::support::{E5EquivalentParameters, E5ParameterProgram};
    E5EquivalentParameters {
        map_accuracy: cadmpeg_ir::scalar::NonNegativeLength::new(0.0).expect("zero is nonnegative"),
        co_domain: finite_pair([0.0, 1.0]),
        program: E5ParameterProgram::Affine {
            scale: cadmpeg_ir::scalar::NonZeroReal::new(1.0).expect("one is nonzero"),
            offset: cadmpeg_ir::scalar::FiniteReal::ZERO,
        },
        active_reference_limits: finite_pair([0.0, 1.0]),
        fit_tolerance: cadmpeg_ir::scalar::NonNegativeLength::new(0.0)
            .expect("zero is nonnegative"),
    }
}

#[derive(Clone, Copy)]
struct ClosedFace {
    face: u8,
    loop_id: u8,
    surface: u16,
    vertex0: u8,
    edge0: u8,
    pcurve0: u8,
    support0: u8,
    bound: u8,
}

const ONE_FACE: ClosedFace = ClosedFace {
    face: 60,
    loop_id: 40,
    surface: 258,
    vertex0: 10,
    edge0: 110,
    pcurve0: 100,
    support0: 200,
    bound: 0,
};

fn append_mode3_support(bytes: &mut Vec<u8>, id: u32, left: u8, right: u8) {
    let mut payload = vec![0x82, 0x08, left, 0x08, right, 0x81, 0, 0];
    payload.extend_from_slice(&0.0_f64.to_le_bytes());
    payload.extend_from_slice(&1.0_f64.to_le_bytes());
    payload[6] = 3;
    for value in [0.0_f64, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&0_u32.to_le_bytes());
    append_e5_record(bytes, 0xc1, id, &payload);
}

fn append_closed_face(bytes: &mut Vec<u8>, face: ClosedFace) {
    for offset in 0u8..3 {
        append_e5_record(bytes, 0xfe, u32::from(face.vertex0 + offset), &[]);
    }
    let vertices = [
        face.vertex0,
        face.vertex0 + 1,
        face.vertex0 + 2,
        face.vertex0,
    ];
    for offset in 0u8..3 {
        append_e5_record(
            bytes,
            0xff,
            u32::from(face.edge0 + offset),
            &[
                0x85,
                0x08,
                face.support0,
                0x08,
                vertices[usize::from(offset)],
                0x08,
                vertices[usize::from(offset) + 1],
                0x80 + face.bound,
                0x80 + face.bound,
                0x21,
            ],
        );
    }
    let surface = face.surface.to_le_bytes();
    for offset in 0u8..3 {
        let mut payload = vec![0x81, 0x18, surface[0], surface[1]];
        for value in [0.0_f64, 0.0, 1.0, 0.0, 0.0, 1.0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        append_e5_record(bytes, 0x96, u32::from(face.pcurve0 + offset), &payload);
    }
    append_mode3_support(
        bytes,
        u32::from(face.support0) + 1,
        face.pcurve0,
        face.pcurve0 + 2,
    );
    append_mode3_support(
        bytes,
        u32::from(face.support0),
        face.support0 + 1,
        face.pcurve0 + 1,
    );
    let mut bound_payload = vec![0x83];
    for offset in 0u8..3 {
        bound_payload.push(0x18);
        bound_payload.extend_from_slice(&u16::from(face.pcurve0 + offset).to_le_bytes());
    }
    bound_payload.push(0x83);
    for parameter in [0.0_f64, 0.5, 1.0] {
        bound_payload.extend_from_slice(&parameter.to_le_bytes());
        bound_payload.extend_from_slice(&1_u32.to_le_bytes());
    }
    append_e5_record(bytes, 0x0e, u32::from(face.bound), &bound_payload);
    let mut loop_payload = vec![0x87];
    for offset in 0u8..3 {
        loop_payload.extend_from_slice(&[0x08, face.pcurve0 + offset, 0x08, face.edge0 + offset]);
    }
    loop_payload.extend_from_slice(&[0x18, surface[0], surface[1], 0x83]);
    for sign in [1_i16, 1, -1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0] {
        loop_payload.extend_from_slice(&sign.to_le_bytes());
    }
    assert_eq!(loop_payload.len(), 43);
    append_e5_record(bytes, 0x09, u32::from(face.loop_id), &loop_payload);
    append_e5_record(bytes, 0xc8, u32::from(face.surface), &[]);
    append_e5_record(
        bytes,
        0x00,
        u32::from(face.face),
        &[
            0x82,
            0x18,
            surface[0],
            surface[1],
            0x08,
            face.loop_id,
            0x01,
            0x00,
        ],
    );
}

fn append_compact_root(bytes: &mut Vec<u8>, root_id: u8, body_id: u32, face_ids: &[u8]) {
    let count = u8::try_from(face_ids.len()).expect("fixture roster fits");
    let mut payload = vec![0x80 + count];
    for face in face_ids {
        payload.push(0x80 + face);
    }
    payload.push(0x80 + count);
    payload.extend_from_slice(&1_i16.to_le_bytes());
    for _ in face_ids {
        payload.extend_from_slice(&(-1_i16).to_le_bytes());
    }
    payload.extend_from_slice(&(-1_i16).to_le_bytes());
    append_e5_record(bytes, 0x08, u32::from(root_id), &payload);
    append_e5_record(bytes, 0x01, body_id, &[0x81, 0x80 + root_id]);
}

fn append_unbound_root(bytes: &mut Vec<u8>, root_id: u8, face_ids: &[u8]) {
    let count = u8::try_from(face_ids.len()).expect("fixture roster fits");
    let mut payload = vec![0x80 + count];
    for face in face_ids {
        payload.push(0x80 + face);
    }
    payload.push(0x80 + count);
    payload.extend_from_slice(&3_i16.to_le_bytes());
    for _ in face_ids {
        payload.extend_from_slice(&(-1_i16).to_le_bytes());
    }
    payload.extend_from_slice(&(-1_i16).to_le_bytes());
    append_e5_record(bytes, 0x08, u32::from(root_id), &payload);
}

fn candidates(bytes: &[u8]) -> Vec<usize> {
    super::E5Graph::read(bytes)
        .expect("unique record identities")
        .rosters()
        .expect("parsed rosters")
        .candidates
}

#[test]
fn topology_accepts_a_valid_43_byte_loop_payload() {
    e5_test_context!(ctx);
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    assert!(
        parse_topology(&bytes).is_none(),
        "a face-local relation supplies no absolute body traversal without its root"
    );
    append_compact_root(&mut bytes, 70, 71, &[60]);

    let topology = parse_topology(&bytes).expect("closed E5 topology");
    assert_eq!(topology.faces[0].surface, 258);
    assert_eq!(
        topology.faces[0].loops[0]
            .members
            .iter()
            .map(|member| member.edge_use)
            .collect::<Vec<_>>(),
        [110, 111, 112]
    );
    assert!(topology.faces[0].loops[0].outer);
    assert_eq!(
        topology.faces[0].loops[0].absolute_orientation,
        Sign::Positive
    );
    let root = bytes
        .windows(4)
        .position(|window| window == [0xe5, 0x0d, 0x03, 0x08])
        .expect("root record");
    let mut flipped = bytes.clone();
    flipped[root + 18..root + 20].copy_from_slice(&1_i16.to_le_bytes());
    let flipped = parse_topology(&flipped).expect("flipped root relation");
    assert_eq!(
        flipped.faces[0].loops[0].absolute_orientation,
        Sign::Negative
    );
    assert!(flipped.faces[0].loops[0]
        .resolved_members()
        .expect("rooted orientation")
        .iter()
        .all(|member| member.reversed));
    let mut kind13 = bytes.clone();
    let plane = kind13
        .windows(4)
        .position(|window| window == [0xe5, 0x0d, 0x03, 0xc8])
        .expect("plane record");
    kind13[plane + 2] = 0x13;
    let kind13 = parse_topology(&kind13).expect("kind-13 plane carrier");
    assert_eq!(kind13.faces[0].surface, 258);
    let mut unreached = bytes.clone();
    append_e5_record(&mut unreached, 0xff, 900, &[0x00]);
    let unreached = parse_topology(&unreached).expect("unreached edge stays outside the result");
    assert!(!unreached.edges.contains_key(&900));
    let mut kind13_line = bytes.clone();
    let line = kind13_line
        .windows(4)
        .position(|window| window == [0xe5, 0x0d, 0x03, 0x96])
        .expect("line pcurve");
    kind13_line[line + 2] = 0x13;
    let kind13_line = parse_topology(&kind13_line).expect("kind-13 line pcurve");
    assert!(kind13_line.pcurves.contains_key(&100));
    let mut support_bound = bytes.clone();
    let bound = support_bound
        .windows(4)
        .position(|window| window == [0xe5, 0x0d, 0x03, 0x0e])
        .expect("bound record");
    let payload = bound + 13;
    assert_eq!(support_bound[payload], 0x83);
    let support_id = 200_u16.to_le_bytes();
    let child = 101_u16.to_le_bytes();
    for (index, word) in [support_id, child, support_id].iter().enumerate() {
        let at = payload + 1 + index * 3;
        assert_eq!(support_bound[at], 0x18);
        support_bound[at + 1..at + 3].copy_from_slice(word);
    }
    let named_support = parse_topology(&support_bound).expect("a support-named bound still closes");
    assert_eq!(named_support.faces.len(), 1);
    let code_at = payload + 31;
    support_bound[code_at..code_at + 4].copy_from_slice(&2_u32.to_le_bytes());
    assert!(parse_topology(&support_bound).is_none());
    let mut class_bf = bytes.clone();
    let mut index = 0;
    while index + 4 <= class_bf.len() {
        if class_bf[index..index + 4] == [0xe5, 0x0d, 0x03, 0xc1] {
            class_bf[index + 3] = 0xbf;
        }
        index += 1;
    }
    let class_bf = parse_topology(&class_bf).expect("class bf uses the c0 productions");
    assert_eq!(class_bf.curve_supports.len(), 2);
    for (offset, sign) in [(16, -1_i16), (20, 1_i16)] {
        let mut unknown = bytes.clone();
        unknown[root + offset..root + offset + 2].copy_from_slice(&sign.to_le_bytes());
        assert!(parse_topology(&unknown).is_none());
    }
}

fn wrapper_payload(carrier: u16, len: usize) -> Vec<u8> {
    let carrier = carrier.to_le_bytes();
    let mut payload = vec![0x85, 0x18, carrier[0], carrier[1], 0x80, 0x80, 0x80, 0x80];
    payload.resize(len, 0);
    payload
}

fn retarget_surface_token(bytes: &mut [u8], from: u16, to: u16) {
    let from = from.to_le_bytes();
    let to = to.to_le_bytes();
    let from = [0x18, from[0], from[1]];
    let to = [0x18, to[0], to[1]];
    let mut index = 0;
    while index + 3 <= bytes.len() {
        if bytes[index..index + 3] == from {
            bytes[index..index + 3].copy_from_slice(&to);
            index += 3;
        } else {
            index += 1;
        }
    }
}

#[test]
fn topology_resolves_a_surface_wrapper_to_its_carrier() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_compact_root(&mut bytes, 70, 71, &[60]);
    // Lead, five references (one token and four short ones), and the 9-byte tail.
    let payload = wrapper_payload(ONE_FACE.surface, 17);
    retarget_surface_token(&mut bytes, ONE_FACE.surface, 300);
    append_e5_record(&mut bytes, 0xf4, 300, &payload);
    let topology = parse_topology(&bytes).expect("wrapper resolves to the carrier");
    assert_eq!(topology.faces[0].surface, u32::from(ONE_FACE.surface));
    assert!(topology.faces[0]
        .loops
        .iter()
        .all(|loop_| loop_.surface == 258));
    assert!(topology
        .pcurves
        .values()
        .all(|pcurve| pcurve.surface_record_id() == 258));
}

#[test]
fn a_wrapper_whose_target_is_not_a_carrier_leaves_the_face_without_one() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_compact_root(&mut bytes, 70, 71, &[60]);
    retarget_surface_token(&mut bytes, ONE_FACE.surface, 300);
    append_e5_record(&mut bytes, 0xd4, 400, &[0x81, 0x80]);
    append_e5_record(&mut bytes, 0xf1, 300, &wrapper_payload(400, 44));
    assert_face_without_carrier(&parse_topology(&bytes).expect("the boundary closes"));
}

#[test]
fn topology_resolves_a_referenced_nurbs_surface() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_compact_root(&mut bytes, 70, 71, &[60]);
    append_e5_record(&mut bytes, 0xe7, 401, &[0x80]);
    append_e5_record(&mut bytes, 0xd4, 400, &[0x81, 0x18, 0x91, 0x01]);
    retarget_surface_token(&mut bytes, ONE_FACE.surface, 400);
    let topology = parse_topology(&bytes).expect("d4 resolves to the named e7 surface");
    assert_eq!(topology.faces[0].surface, 401);
    assert!(topology.faces[0]
        .loops
        .iter()
        .all(|loop_| loop_.surface == 401));
    assert!(topology
        .pcurves
        .values()
        .all(|pcurve| pcurve.surface_record_id() == 401));
}

#[test]
fn a_referenced_nurbs_whose_target_is_not_e7_leaves_the_face_without_a_carrier() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_compact_root(&mut bytes, 70, 71, &[60]);
    append_e5_record(&mut bytes, 0xd4, 400, &[0x81, 0x18, 0x02, 0x01]);
    retarget_surface_token(&mut bytes, ONE_FACE.surface, 400);
    assert_face_without_carrier(&parse_topology(&bytes).expect("the boundary closes"));
}

fn assert_face_without_carrier(topology: &E5Topology) {
    let face = &topology.faces[0];
    assert!(!face.has_carrier());
    assert_eq!(face.loops[0].members.len(), 3);
    assert!(face.loops[0]
        .members
        .iter()
        .all(|member| topology.pcurves[&member.pcurve].surface_record_id() == face.record_id));
}

#[test]
fn result_body_is_the_unique_longest_face_roster() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_closed_face(
        &mut bytes,
        ClosedFace {
            face: 61,
            loop_id: 41,
            surface: 259,
            vertex0: 20,
            edge0: 120,
            pcurve0: 103,
            support0: 202,
            bound: 1,
        },
    );
    append_e5_record(&mut bytes, 0x00, 62, &[0x00]);
    append_compact_root(&mut bytes, 70, 71, &[60]);
    append_compact_root(&mut bytes, 72, 73, &[60, 61]);
    let topology = parse_topology(&bytes).expect("longest roster");
    assert_eq!(topology.bodies.len(), 1);
    assert_eq!(topology.bodies[0].record_id, 73);
    let mut face_ids: Vec<_> = topology.faces.iter().map(|face| face.record_id).collect();
    face_ids.sort_unstable();
    assert_eq!(face_ids, [60, 61]);
}

#[test]
fn unbound_h3_root_selects_the_result_when_no_body_record_exists() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_unbound_root(&mut bytes, 70, &[60]);
    let topology = parse_topology(&bytes).expect("unbound root");
    assert_eq!(topology.bodies.len(), 1);
    assert_eq!(topology.bodies[0].record_id, 70);
    assert_eq!(topology.faces[0].record_id, 60);
}

#[test]
fn unique_covering_unbound_h3_root_is_the_result() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_closed_face(
        &mut bytes,
        ClosedFace {
            face: 61,
            loop_id: 41,
            surface: 259,
            vertex0: 20,
            edge0: 120,
            pcurve0: 103,
            support0: 202,
            bound: 1,
        },
    );
    append_unbound_root(&mut bytes, 70, &[60]);
    append_unbound_root(&mut bytes, 72, &[60, 61]);
    let topology = parse_topology(&bytes).expect("covering unbound roster");
    assert_eq!(topology.bodies[0].record_id, 72);
    let mut face_ids: Vec<_> = topology.faces.iter().map(|face| face.record_id).collect();
    face_ids.sort_unstable();
    assert_eq!(face_ids, [60, 61]);
}

#[test]
fn unequal_covering_unbound_h3_roots_select_no_result_body() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_unbound_root(&mut bytes, 70, &[60]);
    append_unbound_root(&mut bytes, 72, &[60, 60]);
    assert!(parse_topology(&bytes).is_none());
}

#[test]
fn equal_covering_unbound_h3_roots_of_one_face_set_select_one_result() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_unbound_root(&mut bytes, 70, &[60]);
    append_unbound_root(&mut bytes, 72, &[60]);
    let topology = parse_topology(&bytes).expect("one face set");
    assert_eq!(topology.bodies.len(), 1);
    assert_eq!(topology.bodies[0].record_id, 70);
}

#[test]
fn unbound_h3_root_that_omits_a_stored_face_is_not_the_result() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_e5_record(&mut bytes, 0x00, 61, &[0x00]);
    append_unbound_root(&mut bytes, 70, &[60]);
    assert!(parse_topology(&bytes).is_none());
    assert!(candidates(&bytes).is_empty());
}

fn append_datum_plane(bytes: &mut Vec<u8>, face: u8, root: u8) {
    append_e5_record(
        bytes,
        0x00,
        u32::from(face),
        &[0x82, 0x81, 0x82, 0x01, 0x00, 0x01],
    );
    append_unbound_root(bytes, root, &[face]);
}

#[test]
fn a_datum_plane_is_not_a_face_of_an_unbound_result() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_datum_plane(&mut bytes, 61, 71);
    append_unbound_root(&mut bytes, 70, &[60]);
    let topology = parse_topology(&bytes).expect("unbound root");
    assert_eq!(topology.bodies.len(), 1);
    assert_eq!(topology.bodies[0].record_id, 70);
}

#[test]
fn a_stream_of_datum_planes_stores_no_boundary_records() {
    let mut bytes = Vec::new();
    append_datum_plane(&mut bytes, 61, 71);
    append_datum_plane(&mut bytes, 62, 72);
    assert!(!super::stores_boundary_records(&bytes));
    let mut with_face = bytes.clone();
    append_closed_face(&mut with_face, ONE_FACE);
    assert!(super::stores_boundary_records(&with_face));
    append_compact_root(&mut bytes, 73, 74, &[61]);
    assert!(super::stores_boundary_records(&bytes));
}

#[test]
fn the_planes_of_an_axis_system_are_not_faces_of_a_result() {
    let mut bytes = e5_axis_system_stream(3.0);
    assert!(!super::stores_boundary_records(&bytes));
    assert!(super::stores_boundary_records(&e5_axis_system_stream(4.0)));
    append_closed_face(&mut bytes, ONE_FACE);
    append_unbound_root(&mut bytes, 70, &[60]);
    let topology = parse_topology(&bytes).expect("unbound root");
    assert_eq!(topology.bodies[0].record_id, 70);
}

#[test]
fn class_01_body_still_requires_h_root_plus_one() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_unbound_root(&mut bytes, 70, &[60]);
    append_e5_record(&mut bytes, 0x01, 71, &[0x81, 0x80 + 70]);
    assert!(parse_topology(&bytes).is_none());
}

#[test]
fn equal_longest_rosters_select_no_result_body() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_e5_record(&mut bytes, 0x00, 61, &[0x00]);
    append_compact_root(&mut bytes, 70, 71, &[60]);
    append_compact_root(&mut bytes, 72, 73, &[61]);
    assert!(parse_topology(&bytes).is_none());
    assert_eq!(candidates(&bytes), [0, 1]);
}

#[test]
fn equal_longest_rosters_of_one_face_set_select_one_result() {
    let mut bytes = Vec::new();
    append_closed_face(&mut bytes, ONE_FACE);
    append_compact_root(&mut bytes, 70, 71, &[60]);
    append_compact_root(&mut bytes, 72, 73, &[60]);
    let topology = parse_topology(&bytes).expect("one face set");
    assert_eq!(topology.bodies.len(), 1);
    assert_eq!(topology.bodies[0].record_id, 71);
    assert_eq!(candidates(&bytes), [0]);
}

#[test]
fn curve_support_wrapper_cycles_are_rejected() {
    let pcurves = BTreeMap::from([(
        3,
        E5Pcurve::Line {
            surface: 10,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, 1.0]),
        },
    )]);
    let support =
        |pcurves: [u32; 2]| E5EdgeSupport::Read(affine_support(pcurves, finite_pair([0.0, 1.0])));
    let supports = BTreeMap::from([(1, support([2, 3])), (2, support([1, 3]))]);
    assert!(!curve_support_reference_closes(
        1,
        &pcurves,
        &supports,
        &mut HashSet::new()
    ));
}

#[test]
fn doubled_curve_support_chain_walks_each_support_once() {
    const DEPTH: u32 = 20;
    let pcurves = BTreeMap::from([(
        1_000,
        E5Pcurve::Line {
            surface: 10,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, 1.0]),
        },
    )]);
    let support = |pcurves: [u32; 2]| {
        E5EdgeSupport::Read(E5CurveSupport {
            kind: E5CurveSupportKind::Intersection {
                curves: pcurves,
                correspondence: correspondence(),
            },
            range: finite_pair([0.0, 1.0]),
        })
    };
    let chain = |last: [u32; 2]| {
        let mut supports = BTreeMap::new();
        for id in 1..DEPTH {
            supports.insert(id, support([id + 1, id + 1]));
        }
        supports.insert(DEPTH, support(last));
        supports
    };

    let closing = chain([1_000, 1_000]);
    let mut closed = HashSet::new();
    assert!(curve_support_reference_closes(
        1,
        &pcurves,
        &closing,
        &mut closed
    ));
    assert_eq!(closed.len(), closing.len());
    assert!(curve_support_reference_closes(
        1,
        &pcurves,
        &closing,
        &mut closed
    ));

    let cyclic = chain([1_000, DEPTH / 2]);
    assert!(!curve_support_reference_closes(
        1,
        &pcurves,
        &cyclic,
        &mut HashSet::new()
    ));
    let dangling = chain([1_000, 2_000]);
    assert!(!curve_support_reference_closes(
        1,
        &pcurves,
        &dangling,
        &mut HashSet::new()
    ));
}

#[test]
fn intersection_chain_closes_through_a_boundary_support() {
    let pcurves = BTreeMap::from([
        (
            3,
            E5Pcurve::Line {
                surface: 10,
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
                range: finite_pair([0.0, 1.0]),
            },
        ),
        (
            4,
            E5Pcurve::Line {
                surface: 11,
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([0.0, 1.0]),
                range: finite_pair([0.0, 1.0]),
            },
        ),
    ]);
    let supports = BTreeMap::from([
        (
            1,
            E5EdgeSupport::Read(affine_support([2, 3], finite_pair([0.0, 1.0]))),
        ),
        (
            2,
            E5EdgeSupport::Read(E5CurveSupport {
                kind: E5CurveSupportKind::Boundary { reference_curve: 4 },
                range: finite_pair([0.0, 1.0]),
            }),
        ),
    ]);
    assert!(curve_support_reference_closes(
        1,
        &pcurves,
        &supports,
        &mut HashSet::new()
    ));
    let dangling = BTreeMap::from([
        (
            1,
            E5EdgeSupport::Read(affine_support([2, 3], finite_pair([0.0, 1.0]))),
        ),
        (
            2,
            E5EdgeSupport::Read(E5CurveSupport {
                kind: E5CurveSupportKind::Boundary { reference_curve: 9 },
                range: finite_pair([0.0, 1.0]),
            }),
        ),
    ]);
    assert!(!curve_support_reference_closes(
        1,
        &pcurves,
        &dangling,
        &mut HashSet::new()
    ));
}

#[test]
fn aa_nurbs_pcurve_decodes_distinct_knots_and_poles() {
    let mut payload = vec![0x81, 0x87, 0, 0];
    for value in [1_u32, 0, 0, 2, 0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.0_f64, 1.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    for value in [2_u32, 2] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    for point in [[0.0_f64, 0.0], [1.0, 1.0]] {
        for value in point {
            payload.extend_from_slice(&value.to_le_bytes());
        }
    }
    payload.extend_from_slice(&1_u16.to_le_bytes());
    payload.extend_from_slice(&1_u16.to_le_bytes());
    for value in [0.0_f64, 1.0, 1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.push(0);
    let mut truncated = payload.clone();
    truncated.pop();
    assert!(parse_nurbs_pcurve(&truncated, 2, 7).is_none());

    let E5Pcurve::Nurbs {
        surface,
        degree,
        knots,
        control_points,
        weights,
        range,
    } = parse_nurbs_pcurve(&payload, 2, 7).expect("AA NURBS pcurve")
    else {
        panic!("AA record did not produce a NURBS pcurve");
    };
    assert_eq!(surface, 7);
    assert_eq!(degree, 1);
    assert_eq!(knots, finite_lane(&[0.0, 0.0, 1.0, 1.0]));
    assert_eq!(
        control_points,
        [finite_pair([0.0, 0.0]), finite_pair([1.0, 1.0])]
    );
    assert_eq!(weights, None);
    assert_eq!(range, finite_pair([0.0, 1.0]));
    let tail = payload.len() - super::E5_NURBS_PCURVE_TAIL_BYTES;
    let rational = |stored: [f64; 2]| {
        let mut rational = payload[..tail].to_vec();
        rational[2] = 1;
        for weight in stored {
            rational.extend_from_slice(&weight.to_le_bytes());
        }
        rational.extend_from_slice(&payload[tail..]);
        parse_nurbs_pcurve(&rational, 2, 7)
    };
    assert!(matches!(
        rational([1.0, 0.5]),
        Some(E5Pcurve::Nurbs { weights: Some(weights), .. }) if weights == finite_lane(&[1.0, 0.5])
    ));
    assert!(rational([1.0, 0.0]).is_none());
    // Knots 0, 0.25, 1: arc one ends at 0.25, and the upper limit is 1.
    let limit_past_its_arc = |mode: u8, weights: &[f64]| {
        let mut stored = vec![0x81, 0x87, mode, 0];
        for value in [1_u32, 0, 0, 3, 0] {
            stored.extend_from_slice(&value.to_le_bytes());
        }
        for value in [0.0_f64, 0.25, 1.0] {
            stored.extend_from_slice(&value.to_le_bytes());
        }
        for value in [2_u32, 1, 2] {
            stored.extend_from_slice(&value.to_le_bytes());
        }
        for value in [0.0_f64, 0.0, 1.0, 1.0, 2.0, 0.0].iter().chain(weights) {
            stored.extend_from_slice(&value.to_le_bytes());
        }
        stored.extend_from_slice(&payload[tail..]);
        parse_nurbs_pcurve(&stored, 2, 7).map(|pcurve| pcurve.native_range())
    };
    assert_eq!(limit_past_its_arc(1, &[1.0; 3]), Some([0.0, 1.0]));
    assert_eq!(limit_past_its_arc(0, &[]), None);
    let mut inset = payload.clone();
    inset[tail + 4..tail + 12].copy_from_slice(&0.125_f64.to_le_bytes());
    let decoded =
        crate::test_support::with_service_context(|_ctx| parse_nurbs_pcurve(&inset, 2, 7))
            .expect("service resource budget");
    assert!(matches!(decoded, E5Pcurve::Nurbs { range, .. } if range == finite_pair([0.125, 1.0])));
    for (offset, bytes) in [
        (0, vec![0, 0]),
        (2, vec![2, 0]),
        (4, f64::NAN.to_le_bytes().to_vec()),
        (4, (-0.25_f64).to_le_bytes().to_vec()),
        (12, 1.25_f64.to_le_bytes().to_vec()),
        (20, 2.0_f64.to_le_bytes().to_vec()),
        (28, 0.5_f64.to_le_bytes().to_vec()),
        (36, vec![1]),
    ] {
        let mut invalid = payload.clone();
        invalid[tail + offset..tail + offset + bytes.len()].copy_from_slice(&bytes);
        assert!(crate::test_support::with_service_context(|_ctx| {
            parse_nurbs_pcurve(&invalid, 2, 7)
        })
        .is_none());
    }
}

#[test]
fn circle_pcurve_admits_only_a_finite_positive_radius() {
    let parse = |radius: f64| {
        let mut payload = vec![0x81, 0x18];
        payload.extend_from_slice(&7_u16.to_le_bytes());
        for value in [0.5_f64, 0.0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        payload.extend_from_slice(&[0; 8]);
        for value in [radius, 0.0, 1.0, 0.0, 0.0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        parse_pcurve(&Record {
            class: 0x97,
            id: 20,
            payload: &payload,
        })
    };
    assert!(matches!(
        parse(0.5),
        Some(E5Pcurve::Circle { surface: 7, radius, .. }) if radius.get() == 0.5
    ));
    for refused in [0.0, -0.5, f64::INFINITY, f64::NAN] {
        assert!(parse(refused).is_none());
    }
}

fn push_f64(payload: &mut Vec<u8>, value: f64) {
    payload.extend_from_slice(&value.to_le_bytes());
}

#[test]
fn line_pcurve_reads_the_64_byte_remainder_around_its_sentinel() {
    let mut payload = vec![0x81, 0x81];
    push_f64(&mut payload, 1.0);
    push_f64(&mut payload, 2.0);
    payload.extend_from_slice(&super::E5_LINE_SENTINEL);
    for value in [3.0, 4.0, 5.0, 6.0, 1.0] {
        push_f64(&mut payload, value);
    }
    let parsed = parse_pcurve(&Record {
        class: 0x96,
        id: 4,
        payload: &payload,
    });
    assert!(matches!(
        parsed,
        Some(E5Pcurve::Line {
            surface: 1,
            origin,
            direction,
            range,
        }) if origin == finite_pair([1.0, 2.0])
            && direction == finite_pair([3.0, 4.0])
            && range == finite_pair([5.0, 6.0])
    ));
    payload[2 + 16] ^= 0x01;
    assert!(parse_pcurve(&Record {
        class: 0x96,
        id: 4,
        payload: &payload,
    })
    .is_none());
    payload[2 + 16] ^= 0x01;
    let marker_at = payload.len() - 8;
    payload[marker_at..].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(parse_pcurve(&Record {
        class: 0x96,
        id: 4,
        payload: &payload,
    })
    .is_none());
}

#[test]
fn circle_pcurve_reads_a_56_byte_remainder_ending_in_the_unit_scale() {
    let mut payload = vec![0x81, 0x81];
    for value in [4.0_f64, 5.0] {
        push_f64(&mut payload, value);
    }
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&1_u32.to_le_bytes());
    for value in [2.0_f64, 0.0, 3.0, 1.0] {
        push_f64(&mut payload, value);
    }
    assert_eq!(payload.len(), 2 + 56);
    let parsed = parse_pcurve(&Record {
        class: 0x97,
        id: 5,
        payload: &payload,
    });
    assert!(matches!(
        parsed,
        Some(E5Pcurve::Circle {
            surface: 1,
            radius,
            range,
            tail,
            ..
        }) if radius.get() == 2.0
            && range == finite_pair([0.0, 3.0])
            && tail == finite_pair([1.0, 1.0])
    ));
    let marker_at = payload.len() - 8;
    payload[marker_at..].copy_from_slice(&1.0_f64.next_up().to_le_bytes());
    assert!(parse_pcurve(&Record {
        class: 0x97,
        id: 5,
        payload: &payload,
    })
    .is_some());
    payload[marker_at..].copy_from_slice(&2.0_f64.to_le_bytes());
    assert!(parse_pcurve(&Record {
        class: 0x97,
        id: 5,
        payload: &payload,
    })
    .is_none());
}

#[test]
fn parameter_bounds_accept_a_u32_count_equal_to_the_reference_count() {
    let mut payload = vec![0x81, 0x81, 1, 0, 0, 0];
    push_f64(&mut payload, 0.25);
    payload.extend_from_slice(&1_u32.to_le_bytes());
    let parsed = super::parse_bounds(&Record {
        class: 0x0e,
        id: 6,
        payload: &payload,
    })
    .expect("u32 count");
    assert_eq!(parsed.entries.len(), 1);
    assert_eq!(parsed.entries[0].representation, 1);
    assert_eq!(parsed.entries[0].parameter, finite(0.25));
    assert_eq!(parsed.entries[0].code, 1);
    payload[2] = 2;
    assert!(super::parse_bounds(&Record {
        class: 0x0e,
        id: 6,
        payload: &payload,
    })
    .is_none());
}

#[test]
fn long_loop_trailer_requires_terminal_three_and_the_73_byte_suffix() {
    let mut trailing = Vec::new();
    for sign in [1_i16, 1, -1, 1, 1, 1, 1, 1, 1, 3] {
        trailing.extend_from_slice(&sign.to_le_bytes());
    }
    trailing.extend_from_slice(&[0; 73]);
    assert_eq!(super::loop_signs(&trailing, 2), Some(true));
    let terminal_at = trailing.len() - 73 - 2;
    trailing[terminal_at..terminal_at + 2].copy_from_slice(&0_i16.to_le_bytes());
    assert_eq!(super::loop_signs(&trailing, 2), None);
    trailing[terminal_at..terminal_at + 2].copy_from_slice(&1_i16.to_le_bytes());
    assert_eq!(super::loop_signs(&trailing, 2), None);
}

#[test]
fn omitted_surface_loop_keeps_the_sign_prefix_without_the_terminal_word() {
    let mut payload = vec![0x82, 0x81, 0x82, 0x81];
    for sign in [1_i16, 1, -1, 1, 1, 1] {
        payload.extend_from_slice(&sign.to_le_bytes());
    }
    let parsed = super::parse_loop(&Record {
        class: 0x09,
        id: 8,
        payload: &payload,
    })
    .expect("omitted surface");
    assert_eq!(parsed.surface, None);
    assert_eq!(parsed.pcurves, vec![1]);
    assert_eq!(parsed.edges, vec![2]);
    assert!(parsed.outer);
    payload.extend_from_slice(&0_i16.to_le_bytes());
    assert!(super::parse_loop(&Record {
        class: 0x09,
        id: 8,
        payload: &payload,
    })
    .is_none());
}

#[test]
fn loop_references_admit_every_byte_mask_token() {
    let mut payload = vec![0x83, 0x30, 0x83, 0x02, 0x82, 0x81, 0x81];
    for sign in [1_i16, 1, -1, 1, 1, 1, 0] {
        payload.extend_from_slice(&sign.to_le_bytes());
    }
    let parsed = super::parse_loop(&Record {
        class: 0x09,
        id: 8,
        payload: &payload,
    })
    .expect("shifted pcurve reference");
    assert_eq!(parsed.pcurves, vec![0x0283 << 8]);
    assert_eq!(parsed.edges, vec![2]);
    assert_eq!(parsed.surface, Some(1));
    payload[1] = 0x28;
    let split = super::parse_loop(&Record {
        class: 0x09,
        id: 8,
        payload: &payload,
    })
    .expect("bytes 0 and 2 of the identity");
    assert_eq!(split.pcurves, vec![0x02_0083]);
    let mut omitted = vec![0x82, 0x30, 0x83, 0x02, 0x82, 0x81];
    for sign in [1_i16, 1, -1, 1, 1, 1] {
        omitted.extend_from_slice(&sign.to_le_bytes());
    }
    let parsed = super::parse_loop(&Record {
        class: 0x09,
        id: 9,
        payload: &omitted,
    })
    .expect("shifted omitted-surface reference");
    assert_eq!(parsed.surface, None);
    assert_eq!(parsed.pcurves, vec![0x0283 << 8]);
    let truncated = [0x83, 0x30, 0x83];
    assert!(super::parse_loop(&Record {
        class: 0x09,
        id: 9,
        payload: &truncated,
    })
    .is_none());
}

#[test]
fn bound_references_admit_every_byte_mask_token() {
    let mut payload = vec![0x81, 0x30, 0x83, 0x02, 0x81];
    push_f64(&mut payload, 0.25);
    payload.extend_from_slice(&1_u32.to_le_bytes());
    let parsed = super::parse_bounds(&Record {
        class: 0x0e,
        id: 6,
        payload: &payload,
    })
    .expect("shifted bound reference");
    assert_eq!(parsed.entries.len(), 1);
    assert_eq!(parsed.entries[0].representation, 0x0283 << 8);
    assert_eq!(parsed.entries[0].parameter, finite(0.25));
    assert_eq!(parsed.entries[0].code, 1);
    payload[1] = 0x28;
    let split = super::parse_bounds(&Record {
        class: 0x0e,
        id: 6,
        payload: &payload,
    })
    .expect("bytes 0 and 2 of the identity");
    assert_eq!(split.entries[0].representation, 0x02_0083);
}

#[test]
fn uncertain_forms_mark_the_short_circle_and_the_omitted_surface_loop() {
    let mut circle = vec![0x81, 0x81];
    for value in [0.0_f64, 0.0] {
        push_f64(&mut circle, value);
    }
    circle.extend_from_slice(&1_u32.to_le_bytes());
    circle.extend_from_slice(&1_u32.to_le_bytes());
    for value in [1.0_f64, 0.0, 1.0, 1.0] {
        push_f64(&mut circle, value);
    }
    let mut loop_payload = vec![0x82, 0x81, 0x82, 0x81];
    for sign in [1_i16, 1, -1, 1, 1, 1] {
        loop_payload.extend_from_slice(&sign.to_le_bytes());
    }
    let mut bytes = Vec::new();
    append_e5_record(&mut bytes, 0x97, 5, &circle);
    append_e5_record(&mut bytes, 0x09, 8, &loop_payload);
    assert_eq!(
        super::uncertain_e5_forms(&bytes),
        super::E5UncertainForms {
            short_circle: true,
            omitted_loop_surface: true,
        }
    );
}

#[test]
fn body_root_accepts_widened_u16_face_roster() {
    let mut payload = vec![0x08, 2];
    payload.extend_from_slice(&[0x10, 0x16]);
    payload.extend_from_slice(&[0x18, 0x01, 0x16]);
    payload.extend_from_slice(&[0x08, 2]);
    payload.extend_from_slice(
        &[
            1_i16.to_le_bytes(),
            (-1_i16).to_le_bytes(),
            1_i16.to_le_bytes(),
            (-1_i16).to_le_bytes(),
        ]
        .concat(),
    );
    let faces = crate::test_support::with_service_context(|_ctx| parse_body_root(&payload))
        .expect("service resource budget");
    assert_eq!(
        faces.iter().map(|face| face.record_id).collect::<Vec<_>>(),
        [0x1600, 0x1601]
    );
    assert_eq!(
        faces
            .iter()
            .map(|face| face.orientation)
            .collect::<Vec<_>>(),
        [Sign::Positive, Sign::Negative]
    );
    let mut mixed_frame = payload.clone();
    mixed_frame.splice(7..9, [0x82]);
    assert!(
        crate::test_support::with_service_context(|_ctx| { parse_body_root(&mixed_frame) })
            .is_none()
    );
}

#[test]
fn body_root_reads_a_u16_face_count() {
    let mut payload = vec![0x18, 0x2c, 0x01];
    for face in 0_u16..300 {
        payload.push(0x18);
        payload.extend_from_slice(&face.to_le_bytes());
    }
    payload.extend_from_slice(&[0x18, 0x2c, 0x01]);
    for sign in std::iter::once(1_i16).chain([-1; 301]) {
        payload.extend_from_slice(&sign.to_le_bytes());
    }
    let faces = parse_body_root(&payload).expect("counted roster");
    assert_eq!(faces.len(), 300);
    assert_eq!(faces[299].record_id, 299);
    assert!(faces.iter().all(|face| face.orientation == Sign::Positive));
}

#[test]
fn loop_reads_u8_and_u16_member_counts() {
    for wide in [false, true] {
        let edges: u16 = if wide { 140 } else { 80 };
        let mut payload = if wide { vec![0x18] } else { vec![0x08] };
        let members = (2 * edges + 1).to_le_bytes();
        payload.extend_from_slice(&members[..if wide { 2 } else { 1 }]);
        for edge in 0..edges {
            for id in [edge, edge + 500] {
                payload.push(0x18);
                payload.extend_from_slice(&id.to_le_bytes());
            }
        }
        payload.push(0x81);
        payload.extend_from_slice(&[0x08, u8::try_from(edges).expect("one-byte count")]);
        for sign in [1_i16, 1, -1]
            .into_iter()
            .chain(std::iter::repeat_n(1, 3 * usize::from(edges)))
            .chain([0])
        {
            payload.extend_from_slice(&sign.to_le_bytes());
        }
        let parsed = super::parse_loop(&Record {
            class: 0x09,
            id: 8,
            payload: &payload,
        })
        .expect("counted loop");
        assert_eq!(parsed.edges.len(), usize::from(edges));
        assert_eq!(parsed.edges.last(), Some(&u32::from(edges + 499)));
        assert_eq!(parsed.surface, Some(1));
        assert!(parsed.outer);
    }
}

#[test]
fn jet_range_trailer_is_scale_relative_and_knots_are_finite() {
    let final_knot = 1e-200_f64;
    let mut payload = Vec::new();
    for value in [5_u32, 0, 0, 2, 0, 0, 0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&final_knot.to_le_bytes());
    for value in [6_u32, 6, 2] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..8 {
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&1_u16.to_le_bytes());
    for _ in 0..4 {
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&0.0_f64.to_le_bytes());
    payload.extend_from_slice(&final_knot.to_le_bytes());

    assert!(matches!(
        parse_jet_pcurve(&payload, 0, 7),
        Some(E5Pcurve::Jet { range, .. }) if range == finite_pair([0.0, final_knot])
    ));

    let mut nonzero_lower = payload.clone();
    let lower_offset = nonzero_lower.len() - 16;
    nonzero_lower[lower_offset..lower_offset + 8]
        .copy_from_slice(&(0.5 * final_knot).to_le_bytes());
    assert!(matches!(
        parse_jet_pcurve(&nonzero_lower, 0, 7),
        Some(E5Pcurve::Jet { range, .. }) if range == finite_pair([0.5 * final_knot, final_knot])
    ));

    let mut below_domain = payload.clone();
    below_domain[lower_offset..lower_offset + 8].copy_from_slice(&(-1.0_f64).to_le_bytes());
    assert!(parse_jet_pcurve(&below_domain, 0, 7).is_none());

    let mut wrong_upper = payload.clone();
    let upper_offset = wrong_upper.len() - 8;
    wrong_upper[upper_offset..].copy_from_slice(&(final_knot + 1.0).to_le_bytes());
    assert!(parse_jet_pcurve(&wrong_upper, 0, 7).is_none());

    let mut early_first_knot = payload.clone();
    early_first_knot[16..20].copy_from_slice(&1_i32.to_le_bytes());
    early_first_knot[20..28].copy_from_slice(&(-1.0_f64).to_le_bytes());
    assert!(parse_jet_pcurve(&early_first_knot, 0, 7).is_none());
    early_first_knot[46..48].copy_from_slice(&1_i16.to_le_bytes());
    assert!(matches!(
        parse_jet_pcurve(&early_first_knot, 0, 7),
        Some(E5Pcurve::Jet { first_arc: 1, sites, range, .. })
            if sites[0].knot.get() == -1.0 && range == finite_pair([0.0, final_knot])
    ));

    let mut nonfinite_knot = payload;
    nonfinite_knot[28..36].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(parse_jet_pcurve(&nonfinite_knot, 0, 7).is_none());
}

#[test]
fn digon_uses_forward_first_edge_as_relative_gauge() {
    let edges = BTreeMap::from([
        (
            1,
            E5Edge {
                support: 0,
                start_vertex: 10,
                end_vertex: 20,
                parameter_start: 0,
                parameter_end: 0,
            },
        ),
        (
            2,
            E5Edge {
                support: 0,
                start_vertex: 20,
                end_vertex: 10,
                parameter_start: 0,
                parameter_end: 0,
            },
        ),
    ]);
    assert_eq!(solve_loop_chain(&[1, 2], &edges), Some(vec![false, false]));
}

#[test]
fn edge_parameters_resolve_one_entry_from_each_bound() {
    e5_test_context!(ctx);
    let edge = E5Edge {
        support: 0,
        start_vertex: 0,
        end_vertex: 0,
        parameter_start: 10,
        parameter_end: 11,
    };
    let bound = |parameter| E5Bounds {
        entries: vec![E5BoundEntry {
            representation: 20,
            parameter: crate::test_support::test_b5::finite(parameter),
            code: 1,
        }],
    };
    let mut topology = E5Topology {
        bodies: Vec::new(),
        faces: Vec::new(),
        edges: BTreeMap::from([(1, edge)]),
        pcurves: BTreeMap::from([(
            20,
            E5Pcurve::Line {
                surface: 1,
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
                range: finite_pair([0.0, 1.0]),
            },
        )]),
        bounds: BTreeMap::from([(10, bound(0.25)), (11, bound(0.75))]),
        curve_supports: BTreeMap::new(),
        vertex_refs: Vec::new(),
    };

    assert_eq!(
        topology.edge_representation_parameters(1, 20),
        Some(crate::test_support::test_b5::finite_pair([0.25, 0.75]))
    );
    topology
        .bounds
        .get_mut(&11)
        .expect("end bound")
        .entries
        .push(E5BoundEntry {
            representation: 20,
            parameter: crate::test_support::test_b5::finite(1.0),
            code: 8,
        });
    assert_eq!(topology.edge_representation_parameters(1, 20), None);
    let end = topology.bounds.get_mut(&11).expect("end bound");
    end.entries.truncate(1);
    end.entries[0].code = 0;
    assert_eq!(topology.edge_representation_parameters(1, 20), None);
}

#[test]
fn jet_bound_codes_resolve_span_local_parameters() {
    use super::bound_representation_parameter;
    let sites: Vec<_> = [0.0, 3.0, 7.0, 9.0, 13.0, 15.0, 19.0, 23.0]
        .into_iter()
        .map(|knot| E5PcurveJetSite {
            knot: finite(knot),
            multiplicity: 3,
            point: finite_pair([0.0, 0.0]),
            first_derivatives: finite_pair([0.0, 0.0]),
            second_derivatives: finite_pair([0.0, 0.0]),
        })
        .collect();
    let resolve_from = |first_arc, local, code| {
        let pcurves = BTreeMap::from([(
            20,
            E5Pcurve::Jet {
                surface: 1,
                first_arc,
                sites: sites.clone(),
                range: finite_pair([0.0, 23.0]),
            },
        )]);
        let bounds = BTreeMap::from([(
            10,
            E5Bounds {
                entries: vec![E5BoundEntry {
                    representation: 20,
                    parameter: finite(local),
                    code,
                }],
            },
        )]);
        bound_representation_parameter(&bounds, &pcurves, 10, 20, 20)
            .map(cadmpeg_ir::scalar::FiniteReal::get)
    };
    let resolve = |local, code| resolve_from(0, local, code);
    // Raw scalars decrease from 2 to 1; resolved native parameters
    // increase from 2 to 4 across the knot boundary.
    assert!(resolve(2.0, 1).expect("start span") < resolve(1.0, 2).expect("end span"));
    assert_eq!(resolve(2.0, 1), Some(2.0));
    assert_eq!(resolve(1.0, 2), Some(4.0));
    assert_eq!(resolve(4.0, 2), Some(7.0));
    assert_eq!(resolve(4.0, 7), Some(23.0));
    assert_eq!(resolve(0.0, 0), None);
    assert_eq!(resolve(0.0, 8), None);
    assert_eq!(resolve(-1.0, 2), None);
    assert_eq!(resolve(5.0, 2), None);
    assert_eq!(resolve_from(2, 1.0, 1), Some(8.0));
    assert_eq!(resolve_from(2, 1.0, 6), None);
    assert_eq!(resolve_from(-1, 1.0, 2), Some(1.0));
    assert_eq!(resolve_from(-1, 1.0, 1), None);
}

#[test]
fn nurbs_bounds_use_distinct_arcs_and_nonzero_first_knot() {
    for first_knot in [-23.0, 1.0e12] {
        let pcurves = BTreeMap::from([(
            20,
            E5Pcurve::Nurbs {
                surface: 1,
                degree: 1,
                knots: finite_lane(&[
                    first_knot,
                    first_knot,
                    first_knot + 0.5,
                    first_knot + 1.0,
                    first_knot + 1.0,
                ]),
                control_points: vec![finite_pair([0.0, 0.0]); 3],
                weights: None,
                range: finite_pair([first_knot, first_knot + 1.0]),
            },
        )]);
        let resolve = |local, code, representation| {
            let bounds = BTreeMap::from([(
                10,
                E5Bounds {
                    entries: vec![E5BoundEntry {
                        representation,
                        parameter: finite(local),
                        code,
                    }],
                },
            )]);
            super::bound_representation_parameter(
                &bounds,
                &pcurves,
                10,
                representation,
                representation,
            )
            .map(cadmpeg_ir::scalar::FiniteReal::get)
        };
        assert_eq!(resolve(0.0, 1, 20), Some(first_knot));
        assert_eq!(resolve(0.5, 1, 20), Some(first_knot + 0.5));
        assert_eq!(resolve(0.5, 2, 20), Some(first_knot + 1.0));
        assert_eq!(resolve(0.0, 2, 20), Some(first_knot + 0.5));
        assert_eq!(resolve(0.0, 0, 20), None);
        assert_eq!(resolve(0.0, 3, 20), None);
        assert_eq!(resolve(0.0, u32::MAX, 20), None);
        assert_eq!(resolve(0.6, 2, 20), None);
        assert_eq!(resolve(0.0, 1, 21), None);
        assert_eq!(resolve(-0.25, 1, 20), None);
    }
}

#[test]
fn two_uses_of_an_edge_have_opposite_senses() {
    e5_test_context!(ctx);
    let loop_ = |record_id, edge_uses: Vec<u32>| E5Loop {
        record_id,
        surface: record_id + 100,
        members: edge_uses
            .into_iter()
            .map(|edge_use| E5LoopMember {
                pcurve: record_id + 200,
                edge_use,
                reversed: false,
            })
            .collect(),
        oriented_members: None,
        outer: true,
        absolute_orientation: Sign::Positive,
    };
    let mut faces = vec![
        E5Face {
            record_id: 1,
            surface: 101,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![loop_(11, vec![1, 3])],
        },
        E5Face {
            record_id: 2,
            surface: 102,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![loop_(12, vec![1, 2])],
        },
        E5Face {
            record_id: 3,
            surface: 103,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![loop_(13, vec![2, 3])],
        },
    ];

    assert_eq!(contradictory_faces(&faces), [3, 2]);
    // The first face contradicts two others, which share no edge.
    faces[2].loops = vec![loop_(13, vec![3, 4])];
    assert_eq!(contradictory_faces(&faces), [1]);

    let mut faces = vec![
        E5Face {
            record_id: 1,
            surface: 101,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![loop_(11, vec![1, 2])],
        },
        E5Face {
            record_id: 2,
            surface: 102,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![loop_(12, vec![1, 3])],
        },
    ];
    assert_eq!(contradictory_faces(&faces), [2]);
    let (mut f3, mut f4) = (faces[0].clone(), faces[0].clone());
    (f3.record_id, f3.loops) = (3, vec![loop_(13, vec![1, 2, 3])]);
    (f4.record_id, f4.loops) = (4, vec![loop_(14, vec![2])]);
    assert_eq!(
        contradictory_faces(&[faces[0].clone(), faces[1].clone(), f3, f4]),
        [3, 1]
    );
    faces[1].loops[0].absolute_orientation = Sign::Negative;
    assert!(contradictory_faces(&faces).is_empty());
    orient_loops(&mut faces);
    let second = faces[1].loops[0]
        .resolved_members()
        .expect("required invariant");
    assert_eq!(second[0].serialized_index, 1);
    assert_eq!(second[1].serialized_index, 0);
    assert!(second.iter().all(|member| member.reversed));
}

#[test]
fn records_stop_at_a_marker_without_a_full_header() {
    e5_test_context!(ctx);
    let mut bytes = vec![0; 20];
    bytes.extend_from_slice(&[0xe5, 0x0d, 0x03, 0x00]);
    assert_eq!(records(&bytes).count(), 0);
    assert!(parse_topology(&bytes).is_none());
}

#[test]
fn an_edge_tail_is_separate_from_the_object_references() {
    for tail in [0x01, 0x02, 0x21, 0x22, 0x25, 0x29, 0x2a] {
        let payload = [0x85, 0x8d, 0x8a, 0x90, 0x8e, 0x8f, tail];
        let record = Record {
            class: 0xff,
            id: 12,
            payload: &payload,
        };
        let edge = super::parse_edge(record.payload).expect("admitted edge tail");
        assert_eq!(
            (
                edge.support,
                edge.start_vertex,
                edge.end_vertex,
                edge.parameter_start,
                edge.parameter_end
            ),
            (13, 10, 16, 14, 15)
        );
    }
    for tail in [vec![], vec![0x23], vec![0x7f], vec![0x21, 0], vec![0x08, 8]] {
        let mut payload = vec![0x85, 0x8d, 0x8a, 0x90, 0x8e, 0x8f];
        payload.extend(tail);
        let record = Record {
            class: 0xff,
            id: 12,
            payload: &payload,
        };
        assert!(super::parse_edge(record.payload).is_none());
    }
}

#[test]
fn an_edge_tail_states_the_sense_then_an_optional_attribute() {
    let typed = [0x26, 0x81, 0xa4, 0x02, 3, 0, 0, 0, 0x91, 0x92, 0x33];
    let untyped = [0x29, 0x81, 2, 0, 0, 0, 0x91, 0x92];
    let positive = Sign::Positive;
    let negative = Sign::Negative;
    for (tail, sense, unread) in [
        (&[0x01][..], positive, false),
        (&[0x26], negative, false),
        (&[0x01, 0x00, 0x80], positive, false),
        (&[0xff, 0xff, 0x80], negative, false),
        (&[0x01, 0x00, 0x80, 0x00, 0x00, 0x80], positive, false),
        (&[0xff, 0xff, 0x80, 0x02, 0x00, 0x80], negative, true),
        (&typed, negative, true),
        (&untyped, positive, true),
    ] {
        let read = super::E5EdgeTail::read(tail).expect("stored edge tail");
        assert_eq!((read.sense, read.unread), (sense, unread), "{tail:02x?}");
    }
    for tail in [
        &[0x02, 0x00, 0x80][..],
        &[0x01, 0x00],
        &[0x01, 0x00, 0x81],
        &[0x01, 0x00, 0x80, 0x02],
        &[0x21, 0x81, 2, 0, 0, 0, 0x91, 0x92],
        &untyped[..7],
        &typed[..10],
    ] {
        assert!(super::E5EdgeTail::read(tail).is_none(), "{tail:02x?}");
    }
}

#[test]
fn a_face_tail_is_a_sign_and_an_optional_byte() {
    let read = |tail: &[u8]| {
        let mut payload = vec![0x82, 0x8d, 0x8a];
        payload.extend_from_slice(tail);
        super::parse_face(&Record {
            class: 0x00,
            id: 12,
            payload: &payload,
        })
        .map(|face| (face.trailer_sign, face.datum))
    };
    assert_eq!(read(&[0xff, 0xff]), Some((Sign::Negative, false)));
    assert_eq!(read(&[0xff, 0xff, 0]), Some((Sign::Negative, false)));
    assert_eq!(read(&[1, 0, 1]), Some((Sign::Positive, true)));
    assert_eq!(read(&[1, 0, 2]), None);
    assert_eq!(read(&[1, 0, 0, 0]), None);
}

#[test]
fn e5_edge_references_admit_every_byte_mask_token() {
    let mut payload = vec![
        0x85, 0x38, 0x9a, 0x10, 1, 0x30, 0x11, 1, 0x38, 0xfc, 0x10, 1, 0x38, 0x9b, 0x10, 1, 0x38,
        0x9c, 0x10, 1, 0x21,
    ];
    let record = Record {
        class: 0xff,
        id: 69785,
        payload: &payload,
    };
    let edge = super::parse_edge(record.payload).expect("shifted u16 reference");
    assert_eq!(
        (
            edge.support,
            edge.start_vertex,
            edge.end_vertex,
            edge.parameter_start,
            edge.parameter_end
        ),
        (69786, 69888, 69884, 69787, 69788)
    );
    payload[5] = 0x28;
    let split = super::parse_edge(&payload).expect("bytes 0 and 2 of the identity");
    assert_eq!(split.start_vertex, 0x01_0011);
    payload.truncate(7);
    payload[5] = 0x30;
    let record = Record {
        class: 0xff,
        id: 69785,
        payload: &payload,
    };
    assert!(super::parse_edge(record.payload).is_none());
}

#[test]
fn e5_loop_sign_scan_preserves_role_and_rejection() {
    let mut trailing = Vec::new();
    for sign in [1_i16, 1, -1, 1, 1, 1, 1, 1, 1, 0] {
        trailing.extend_from_slice(&sign.to_le_bytes());
    }
    assert_eq!(super::loop_signs(&trailing, 2), Some(true));
    trailing[2..4].copy_from_slice(&(-1_i16).to_le_bytes());
    assert_eq!(super::loop_signs(&trailing, 2), Some(false));
    trailing[8..10].copy_from_slice(&2_i16.to_le_bytes());
    assert_eq!(super::loop_signs(&trailing, 2), None);
}

#[test]
fn intersection_support_on_one_line_pcurve_closes() {
    let pcurves = BTreeMap::from([(
        3,
        E5Pcurve::Line {
            surface: 10,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, 1.0]),
        },
    )]);
    let supports = BTreeMap::from([(
        1,
        E5EdgeSupport::Read(E5CurveSupport {
            kind: E5CurveSupportKind::Intersection {
                curves: [3, 3],
                correspondence: correspondence(),
            },
            range: finite_pair([0.0, 1.0]),
        }),
    )]);
    assert!(curve_support_reference_closes(
        1,
        &pcurves,
        &supports,
        &mut HashSet::new()
    ));
}

#[test]
fn jet_pcurve_payload_parses_to_a_jet_pcurve() {
    let mut payload = Vec::new();
    for value in [5_u32, 0, 0, 2, 0, 0, 0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&1.0_f64.to_le_bytes());
    for value in [6_u32, 6, 2] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..8 {
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&1_u16.to_le_bytes());
    for _ in 0..4 {
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&0.0_f64.to_le_bytes());
    payload.extend_from_slice(&1.0_f64.to_le_bytes());
    assert!(matches!(
        parse_jet_pcurve(&payload, 0, 7),
        Some(E5Pcurve::Jet { .. })
    ));
}

#[test]
fn one_use_of_an_edge_contradicts_no_other() {
    let faces = vec![E5Face {
        record_id: 1,
        surface: 2,
        trailer_sign: Sign::Positive,
        loops: vec![E5Loop {
            record_id: 3,
            surface: 2,
            members: e5_loop_members(&[4], &[5], &[false]),
            oriented_members: None,
            outer: true,
            absolute_orientation: crate::families::e5::graph::Sign::Positive,
        }],
    }];
    e5_test_context!(service_ctx);
    assert!(contradictory_faces(&faces).is_empty());
}

#[test]
fn stream_with_only_an_edge_record_has_no_topology() {
    let mut bytes = Vec::new();
    append_e5_record(
        &mut bytes,
        0xff,
        110,
        &[0x85, 0x08, 200, 0x08, 10, 0x08, 11, 0x80, 0x80, 0x7f],
    );
    let service = crate::test_support::with_service_context(|_ctx| parse_topology(&bytes));
    assert!(service.is_none());
}
#[test]
fn an_edge_tail_does_not_change_semantic_edge_equality() {
    let first = [0x85, 0x8d, 0x8a, 0x90, 0x8e, 0x8f, 0x21];
    let second = [0x85, 0x8d, 0x8a, 0x90, 0x8e, 0x8f, 0x22];
    let a = super::parse_edge_record(&first).expect("complete wire edge");
    let b = super::parse_edge_record(&second).expect("complete wire edge");
    assert_eq!(a.references, b.references);
    assert_ne!(a.tail, b.tail);
    assert_eq!(super::parse_edge(&first), super::parse_edge(&second));
}
