use super::super::support::{E5CurveSupport, E5CurveSupportKind, E5EdgeSupport};
use super::{
    contradictory_faces, curve_support_reference_closes, orient_loops, parse_body_root,
    parse_jet_pcurve, parse_nurbs_pcurve, parse_topology, records, E5BoundEntry, E5Bounds, E5Face,
    E5Loop, E5LoopMember, E5Pcurve, E5PcurveJetSite, E5PcurveKind, E5Topology, Record, Sign,
};
use crate::test_support::test_b5::{finite, finite_lane, finite_pair};
use crate::test_support::test_e5::append_e5_record;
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
        .all(|pcurve| pcurve.surface == 258));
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

fn assert_face_without_carrier(topology: &E5Topology) {
    let face = &topology.faces[0];
    assert!(!face.has_carrier());
    assert_eq!(face.loops[0].members.len(), 3);
    assert!(face.loops[0]
        .members
        .iter()
        .all(|member| topology.pcurves[&member.pcurve].surface == face.record_id));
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
fn doubled_curve_support_chain_walks_each_support_once() {
    const DEPTH: u32 = 20;
    let pcurves = BTreeMap::from([(
        1_000,
        E5Pcurve {
            surface: 10,
            range: finite_pair([0.0, 1.0]),
            kind: E5PcurveKind::Line {
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
            },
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
    assert!(parse_nurbs_pcurve(&truncated, 2, 7, None).is_none());

    let E5Pcurve {
        surface,
        range,
        kind:
            E5PcurveKind::Nurbs {
                degree,
                knots,
                control_points,
                weights,
            },
    } = parse_nurbs_pcurve(&payload, 2, 7, None).expect("AA NURBS pcurve")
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
        parse_nurbs_pcurve(&rational, 2, 7, None)
    };
    assert!(matches!(
        rational([1.0, 0.5]),
        Some(E5Pcurve { kind: E5PcurveKind::Nurbs { weights: Some(weights), .. }, .. }) if weights == finite_lane(&[1.0, 0.5])
    ));
    let mut bad_weight_refusal = crate::nurbs::LaneRefusals::new();
    let mut bad_weight = payload[..tail].to_vec();
    bad_weight[2] = 1;
    for weight in [1.0_f64, -1.0] {
        bad_weight.extend_from_slice(&weight.to_le_bytes());
    }
    bad_weight.extend_from_slice(&payload[tail..]);
    assert!(parse_nurbs_pcurve(&bad_weight, 2, 7, Some(&mut bad_weight_refusal)).is_none());
    assert!(
        bad_weight_refusal
            .take_notes()
            .iter()
            .any(|note| note.message.contains("weight")),
        "refused non-positive weight must record a loss note"
    );
    assert!(rational([1.0, 0.0]).is_none());
    let mut nan_weight_refusal = crate::nurbs::LaneRefusals::new();
    let mut nan_weight = payload[..tail].to_vec();
    nan_weight[2] = 1;
    for weight in [1.0_f64, f64::NAN] {
        nan_weight.extend_from_slice(&weight.to_le_bytes());
    }
    nan_weight.extend_from_slice(&payload[tail..]);
    assert!(parse_nurbs_pcurve(&nan_weight, 2, 7, Some(&mut nan_weight_refusal)).is_none());
    assert_eq!(
        nan_weight_refusal.note_count(),
        1,
        "non-finite NaN weight must record a refusal loss note"
    );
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
        parse_nurbs_pcurve(&stored, 2, 7, None).map(|pcurve| pcurve.native_range())
    };
    assert_eq!(limit_past_its_arc(1, &[1.0; 3]), Some([0.0, 1.0]));
    assert_eq!(limit_past_its_arc(0, &[]), None);
    let mut inset = payload.clone();
    inset[tail + 4..tail + 12].copy_from_slice(&0.125_f64.to_le_bytes());
    let decoded =
        crate::test_support::with_service_context(|_ctx| parse_nurbs_pcurve(&inset, 2, 7, None))
            .expect("service resource budget");
    assert!(
        matches!(decoded, E5Pcurve { kind: E5PcurveKind::Nurbs { .. }, range, .. } if range == finite_pair([0.125, 1.0]))
    );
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
            parse_nurbs_pcurve(&invalid, 2, 7, None)
        })
        .is_none());
    }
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
        Some(E5Pcurve { kind: E5PcurveKind::Jet { .. }, range, .. }) if range == finite_pair([0.0, final_knot])
    ));

    let mut nonzero_lower = payload.clone();
    let lower_offset = nonzero_lower.len() - 16;
    nonzero_lower[lower_offset..lower_offset + 8]
        .copy_from_slice(&(0.5 * final_knot).to_le_bytes());
    assert!(matches!(
        parse_jet_pcurve(&nonzero_lower, 0, 7),
        Some(E5Pcurve { kind: E5PcurveKind::Jet { .. }, range, .. }) if range == finite_pair([0.5 * final_knot, final_knot])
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
        Some(E5Pcurve { kind: E5PcurveKind::Jet { first_arc: 1, sites }, range, .. })
            if sites[0].knot.get() == -1.0 && range == finite_pair([0.0, final_knot])
    ));

    let mut nonfinite_knot = payload;
    nonfinite_knot[28..36].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(parse_jet_pcurve(&nonfinite_knot, 0, 7).is_none());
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
            E5Pcurve {
                surface: 1,
                range: finite_pair([0.0, 23.0]),
                kind: E5PcurveKind::Jet {
                    first_arc,
                    sites: sites.clone(),
                },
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
            E5Pcurve {
                surface: 1,
                range: finite_pair([first_knot, first_knot + 1.0]),
                kind: E5PcurveKind::Nurbs {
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
                },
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
fn body_allocations_map_unique_adjacent_0x0d_bundles_to_allocation_end() {
    let mut bytes = Vec::new();
    // Positive: 0x0d bundle 41 referencing body 42 -> allocation_end 40.
    append_e5_record(&mut bytes, 0x0d, 41, &[0x81, 0x80 + 42, 1, 0, 0, 0, 3, 0]);
    // Positive: 0x0d bundle 301 referencing body 302 -> allocation_end 300.
    append_e5_record(
        &mut bytes,
        0x0d,
        301,
        &[0x81, 0x18, 0x2e, 0x01, 1, 0, 0, 0, 3, 0],
    );
    // Negative: bundle 61 follows body 60 instead of preceding it.
    append_e5_record(&mut bytes, 0x0d, 61, &[0x81, 0x80 + 60, 1, 0, 0, 0, 3, 0]);
    // Negative: wrong tail.
    append_e5_record(&mut bytes, 0x0d, 71, &[0x81, 0x80 + 72, 1, 0, 0, 0, 2, 0]);
    // Negative: duplicate bundles targeting the same body 82.
    append_e5_record(&mut bytes, 0x0d, 81, &[0x81, 0x80 + 82, 1, 0, 0, 0, 3, 0]);
    append_e5_record(&mut bytes, 0x0d, 81, &[0x81, 0x80 + 82, 1, 0, 0, 0, 3, 0]);

    let allocations = super::body_allocations(&bytes);
    assert_eq!(allocations.get(&42), Some(&40));
    assert_eq!(allocations.get(&302), Some(&300));
    assert_eq!(allocations.len(), 2);
}

#[test]
fn truncated_edge_attribute_is_rejected() {
    assert!(!super::is_edge_attribute(0x08, &[0x81]));
    assert!(!super::is_edge_attribute(0x08, &[0x81, 0, 0]));
    assert!(super::is_edge_attribute(0x08, &[0x81, 0, 0, 0, 0]));
    assert!(!super::is_edge_attribute(0x04, &[0x81, 0, 0, 0, 0]));
    assert!(super::is_edge_attribute(0x04, &[0x81, 0, 0, 0, 0, 0, 0]));
}
