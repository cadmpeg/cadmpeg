// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

const EPS_MM: f64 = 1e-9;

/// A proxy of `len` bytes whose geometry record is a straight edge with the
/// fields in metres. The geometry class identifier ends at offset 104 + 16.
fn proxy(len: usize, start: [f64; 3], direction: [f64; 3], length: f64) -> Vec<u8> {
    const IDENTIFIER_AT: usize = 104;
    let tail = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
    let mut bytes = vec![0_u8; len];
    bytes[IDENTIFIER_AT - 9..IDENTIFIER_AT - 5].copy_from_slice(&1_u32.to_le_bytes());
    bytes[IDENTIFIER_AT + 6..IDENTIFIER_AT + 16].copy_from_slice(&tail);
    bytes[IDENTIFIER_AT + 16] = 3;
    let mut put = |at: usize, values: &[f64]| {
        for (index, value) in values.iter().enumerate() {
            let start = at + index * 8;
            bytes[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
    };
    put(121, &start);
    put(145, &direction);
    put(177, &[length]);
    bytes
}

fn analytic(kind: u8) -> Vec<u8> {
    let mut bytes = vec![0; 113];
    bytes[6..16].copy_from_slice(&super::GEOMETRY_TAIL);
    bytes[..6].copy_from_slice(&match kind {
        15 => [0x92, 0xda, 0x66, 0x66, 0x16, 0x3a],
        16 => [0x16, 0x66, 0x43, 0x6b, 0x16, 0x3a],
        14 => [0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a],
        _ => [0xbe, 0xda, 0xbe, 0x91, 0x16, 0x3a],
    });
    bytes[16] = kind;
    for (offset, values) in [
        (17, [0.01_f64, 0.02, 0.03]),
        (41, [0.0, 0.0, 1.0]),
        (65, [0.005, 0.0, 0.0]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            let at = offset + index * 8;
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes[89..97].copy_from_slice(&1.0_f64.to_le_bytes());
    bytes[105..113].copy_from_slice(&std::f64::consts::FRAC_PI_2.to_le_bytes());
    bytes
}

fn picks_of(bytes: &[u8]) -> (Vec<cadmpeg_ir::design::selection::Picked>, bool) {
    let object = crate::psm::Object {
        id: 1,
        form: 0,
        flags: 0,
        bytes,
    };
    let (selection, read) =
        super::edge_selection::<cadmpeg_ir::design::selection::Ordered>(&object);
    let cadmpeg_ir::design::selection::Picks::Named(picks) = selection.picks else {
        panic!("expected named picks");
    };
    (picks.into_vec(), read)
}

#[test]
fn each_geometry_record_of_an_edge_proxy_is_one_pick() {
    let mut bytes = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    bytes[95..99].copy_from_slice(&3_u32.to_le_bytes());
    bytes.extend(&proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..]);
    bytes.extend(analytic(16));
    let (picks, read) = picks_of(&bytes);
    assert!(read);
    let ends: Vec<_> = picks
        .iter()
        .map(|pick| pick.witness.as_ref().unwrap().endpoints.unwrap()[1].get())
        .collect();
    assert_eq!(ends.len(), 3);
    assert!((ends[0].x - 10.0).abs() < EPS_MM);
    assert!((ends[1].y - 20.0).abs() < EPS_MM);
    assert!((ends[2].y - 25.0).abs() < EPS_MM);
}

#[test]
fn each_edge_record_that_does_not_read_is_a_named_pick() {
    let mut bytes = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    bytes.extend(analytic(17));
    bytes.extend(analytic(17));
    let (picks, read) = picks_of(&bytes);
    assert!(!read);
    let names: Vec<_> = picks
        .iter()
        .map(|pick| pick.native.as_ref().map(|name| name.value.clone()))
        .collect();
    let named = |index| {
        Some(cadmpeg_ir::design::names::NativeNameValue::Integers(vec![
            1, index,
        ]))
    };
    assert_eq!(names, [None, named(1), named(2)]);
    assert!(picks[0].witness.is_some());
}

#[test]
fn a_repeated_edge_record_is_one_pick() {
    let mut record = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    let second = record.clone();
    record[95..99].copy_from_slice(&2_u32.to_le_bytes());
    let (picks, read) = picks_of(&[record, second].concat());
    assert!(read);
    assert_eq!(picks.len(), 1);
}

fn spline_face(flag: u32, weights: &[f64]) -> Vec<u8> {
    let mut bytes = vec![0xa0, 0x09, 0x1d, 0x96, 0x16, 0x3a];
    bytes.extend(super::GEOMETRY_TAIL);
    bytes.push(24);
    let reals = |bytes: &mut Vec<u8>, values: &[f64]| {
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
    };
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    for v in [0.0, 0.02] {
        for u in [0.0, 0.01, 0.02] {
            reals(&mut bytes, &[u, v, 0.0]);
        }
    }
    bytes.extend(flag.to_le_bytes());
    reals(&mut bytes, weights);
    bytes.extend(6_u32.to_le_bytes());
    reals(&mut bytes, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    bytes.extend(4_u32.to_le_bytes());
    reals(&mut bytes, &[0.0, 0.0, 1.0, 1.0]);
    bytes
}

fn spline_of(bytes: &[u8]) -> cadmpeg_ir::geometry::nurbs::NurbsSurface {
    match super::face_witness(bytes).unwrap().surface {
        Some(cadmpeg_ir::geometry::InlineSurface::Nurbs(surface)) => surface,
        other => panic!("expected a spline surface, found {other:?}"),
    }
}

#[test]
fn a_rational_spline_face_states_weights_in_pole_order() {
    let surface = spline_of(&spline_face(1, &[1.0, 0.5, 1.0, 1.0, 0.25, 1.0]));
    let weights = surface.weights().unwrap();
    assert_eq!(weights[1][0].get(), 0.5);
    assert_eq!(weights[1][1].get(), 0.25);
    let pole = surface.pole(1, 1).unwrap().get();
    assert!((pole.x - 10.0).abs() < EPS_MM);
    assert!((pole.y - 20.0).abs() < EPS_MM);
}

#[test]
fn an_invalid_spline_face_states_no_surface() {
    assert!(super::face_witness(&spline_face(2, &[])).is_none());
    assert!(super::face_witness(&spline_face(1, &[1.0, 0.0, 1.0, 1.0, 1.0, 1.0])).is_none());
    let whole = spline_face(0, &[]);
    assert!(super::face_witness(&whole[..whole.len() - 1]).is_none());
    for (at, count) in [(17, 0_u32), (17, u32::MAX), (21, 3), (173, 5)] {
        let mut bytes = whole.clone();
        bytes[at..at + 4].copy_from_slice(&count.to_le_bytes());
        assert!(super::face_witness(&bytes).is_none(), "{at} {count}");
    }
}

fn faces_of(count: u32, records: &[u8]) -> (usize, bool) {
    let bytes = crate::test_support::topology_proxy(10, 1, count, records);
    let object = crate::psm::Object {
        id: 1,
        form: 0,
        flags: 0,
        bytes: &bytes,
    };
    let (selection, complete) =
        super::face_selection::<cadmpeg_ir::design::selection::Unordered>(&object);
    let picks = match selection.picks {
        cadmpeg_ir::design::selection::Picks::Named(picks) => picks.into_vec().len(),
        _ => 0,
    };
    (picks, complete)
}

#[test]
fn a_face_selection_is_complete_when_each_stated_record_reads() {
    let cylinder = analytic(23);
    let spline = spline_face(0, &[]);
    let both = [cylinder.clone(), spline].concat();
    assert_eq!(faces_of(2, &both), (2, true));
    assert_eq!(faces_of(3, &both), (2, false));
    let unread = [cylinder, analytic(17)].concat();
    assert_eq!(faces_of(2, &unread), (2, false));
    assert_eq!(faces_of(0, &[]), (0, false));
}

const CUBIC: [[f64; 3]; 4] = [
    [0.010, 0.0, 0.0],
    [0.020, 0.005, 0.0],
    [0.030, 0.005, 0.0],
    [0.040, 0.0, 0.0],
];
const CUBIC_KNOTS: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

#[test]
fn an_invalid_spline_edge_stays_unread() {
    let whole = crate::test_support::spline_edge_record(0, &CUBIC, &CUBIC_KNOTS);
    for (at, value) in [
        (0, 0),
        (17, 0),
        (17, u32::MAX),
        (117, 1),
        (121, 4),
        (121, u32::MAX),
    ] {
        let mut bytes = whole.clone();
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(super::edge_witness(&bytes, 16).is_none(), "{at} {value}");
    }
    assert!(super::edge_witness(&whole[..whole.len() - 14], 16).is_none());
    let falling = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.5];
    let bytes = crate::test_support::spline_edge_record(0, &CUBIC, &falling);
    assert!(super::edge_witness(&bytes, 16).is_none());
}

#[test]
fn arc_uses_its_stored_start_angle_and_supports_wrap_around() {
    let mut bytes = analytic(16);
    bytes[97..105].copy_from_slice(&std::f64::consts::FRAC_PI_2.to_le_bytes());
    bytes[105..113].copy_from_slice(&std::f64::consts::PI.to_le_bytes());
    let witness = super::edge_witness(&bytes, 16).unwrap();
    let [start, end] = witness.endpoints.unwrap();
    assert!((start.get().x - 10.0).abs() < EPS_MM);
    assert!((start.get().y - 25.0).abs() < EPS_MM);
    assert!((end.get().x - 5.0).abs() < EPS_MM);
    assert!((end.get().y - 20.0).abs() < EPS_MM);

    bytes[97..105].copy_from_slice(&(3.0 * std::f64::consts::FRAC_PI_2).to_le_bytes());
    bytes[105..113].copy_from_slice(&0.0_f64.to_le_bytes());
    let [start, end] = super::edge_witness(&bytes, 16).unwrap().endpoints.unwrap();
    assert!((start.get().x - 10.0).abs() < EPS_MM);
    assert!((start.get().y - 15.0).abs() < EPS_MM);
    assert!((end.get().x - 15.0).abs() < EPS_MM);
    assert!((end.get().y - 20.0).abs() < EPS_MM);

    for bad in [f64::NAN, f64::INFINITY] {
        let mut invalid = bytes.clone();
        invalid[97..105].copy_from_slice(&bad.to_le_bytes());
        assert!(super::edge_witness(&invalid, 16).is_none());
        let mut invalid_end = bytes.clone();
        invalid_end[105..113].copy_from_slice(&bad.to_le_bytes());
        assert!(super::edge_witness(&invalid_end, 16).is_none());
    }
}

fn pair_list_bytes(pairs: &[(u32, u32)]) -> Vec<u8> {
    let mut out = u32::try_from(pairs.len()).unwrap().to_le_bytes().to_vec();
    for &(gi, fi) in pairs {
        out.extend(gi.to_le_bytes());
        out.extend(fi.to_le_bytes());
    }
    out
}

fn moniker_head(kind: u8, tag: u8, guids: &[[u8; 16]]) -> Vec<u8> {
    let mut out = vec![kind, 0x93, tag, 0x02];
    out.extend(1_u32.to_le_bytes());
    out.extend([0xff; 4]);
    out.push(0x02);
    out.extend(u32::try_from(guids.len()).unwrap().to_le_bytes());
    for guid in guids {
        out.extend(guid);
    }
    out
}

fn edge_moniker(
    tag: u8,
    guids: &[[u8; 16]],
    side0: &[(u32, u32)],
    side1: &[(u32, u32)],
) -> Vec<u8> {
    let mut out = moniker_head(0x02, tag, guids);
    out.extend(pair_list_bytes(side0));
    out.extend(pair_list_bytes(side1));
    out
}

fn face_moniker(tag: u8, guids: &[[u8; 16]], pairs: &[(u32, u32)]) -> Vec<u8> {
    let mut out = moniker_head(0x01, tag, guids);
    out.extend(pair_list_bytes(pairs));
    out
}

fn wrap_list(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x01, 0x93, 0x00, 0x00];
    out.extend(u32::try_from(items.len()).unwrap().to_le_bytes());
    for item in items {
        out.extend(item);
    }
    out
}

fn wrap_selector(name: &[u8], child: &[u8]) -> Vec<u8> {
    let mut out = vec![0x07, 0x93, 0x20, 0x00];
    out.extend(u32::try_from(name.len()).unwrap().to_le_bytes());
    out.extend(name);
    out.extend([0x01, 0x01]);
    out.extend(child);
    out
}

fn wrap_virtual_edge(name: &[u8], child: &[u8]) -> Vec<u8> {
    let mut out = vec![0x0e, 0x93, 0x20, 0x00];
    out.extend(1_u32.to_le_bytes());
    out.extend(u32::try_from(name.len()).unwrap().to_le_bytes());
    out.extend(name);
    out.push(0x00);
    out.extend([0xaa; 16]);
    out.extend(1_u32.to_le_bytes());
    out.extend([0x01, 0x01]);
    out.extend(child);
    out
}

fn framed_proxy(
    extended: bool,
    body_node: &[u8],
    footer_count: u32,
    footer_flag: u32,
    geometry: &[u8],
) -> Vec<u8> {
    let mut out = vec![0x51, 0x51, 0x18, 0x00];
    out.extend(1_u32.to_le_bytes());
    out.extend((if extended { 0x8000_0000_u32 } else { 0_u32 }).to_le_bytes());
    if extended {
        out.extend(0x2000_u32.to_le_bytes());
    }
    let payload_len = 1 + body_node.len() + 30;
    out.extend(u32::try_from(payload_len).unwrap().to_le_bytes());
    out.push(0xc8);
    out.extend(body_node);
    out.push(0xff);
    out.extend([0x55; 16]);
    out.extend(1_u32.to_le_bytes());
    out.extend(footer_count.to_le_bytes());
    out.extend(footer_flag.to_le_bytes());
    out.push(0x02);
    out.extend(geometry);
    out
}

fn framed_edge_proxy(
    extended: bool,
    body_node: &[u8],
    stated_count: u32,
    geometry: &[u8],
) -> Vec<u8> {
    framed_proxy(extended, body_node, stated_count, 0, geometry)
}

#[test]
fn edge_picks_preserve_matching_monikers_verbatim() {
    let g0 = [0x11_u8; 16];
    let g1 = [0x22_u8; 16];
    let m0 = edge_moniker(0x42, &[g0, g1], &[(0, 2), (1, 0)], &[(0, 1)]);
    let m1 = edge_moniker(0x42, &[g0], &[(0, 3)], &[(0, 4)]);
    let mut seq = vec![0x08, 0x93, 0x20, 0x00];
    seq.extend(wrap_list(&[wrap_selector(b"SEGetRoundableEdgeSeq\0", &m0)]));
    seq.extend(wrap_list(std::slice::from_ref(&m1)));
    let geometry = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    let bytes = framed_edge_proxy(true, &seq, 2, &geometry);
    let (picks, read) = picks_of(&bytes);
    assert!(read);
    assert_eq!(picks.len(), 2);
    let stored: Vec<_> = picks
        .iter()
        .map(|pick| match &pick.native.as_ref().unwrap().value {
            cadmpeg_ir::design::names::NativeNameValue::Bytes(raw) => raw.0.clone(),
            other => panic!("expected bytes, found {other:?}"),
        })
        .collect();
    assert_eq!(stored, vec![m0, m1]);
}

/// Replace the variant byte of the node that starts at `at`.
fn with_variant(mut node: Vec<u8>, at: usize, variant: u8) -> Vec<u8> {
    node[at + 1] = variant;
    node
}

#[test]
fn moniker_nodes_frame_for_every_variant_with_the_high_bit() {
    let g0 = [0x11_u8; 16];
    let framed = |list_variant: u8, leaf_variant: u8| {
        let leaf = with_variant(
            edge_moniker(0x42, &[g0], &[(0, 3)], &[(0, 4)]),
            0,
            leaf_variant,
        );
        let mut seq = vec![0x08, list_variant, 0x20, 0x00];
        seq.extend(with_variant(
            wrap_list(std::slice::from_ref(&leaf)),
            0,
            list_variant,
        ));
        let geometry = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec();
        (framed_edge_proxy(false, &seq, 1, &geometry), leaf)
    };
    for (list_variant, leaf_variant) in [(0x80, 0x80), (0x80, 0x81), (0x8f, 0x8f), (0x93, 0x93)] {
        let (bytes, leaf) = framed(list_variant, leaf_variant);
        let (picks, read) = picks_of(&bytes);
        assert!(read);
        assert_eq!(
            picks[0].native.as_ref().unwrap().value,
            cadmpeg_ir::design::names::NativeNameValue::Bytes(
                cadmpeg_ir::design::names::Base64Bytes(leaf.clone())
            )
        );
        let parsed = super::monikers::parse_edge_moniker(&leaf).unwrap();
        assert_eq!(parsed.sides, [vec![(0, 3)], vec![(0, 4)]]);
    }
    for (list_variant, leaf_variant) in [(0x02, 0x93), (0x93, 0x02)] {
        let (bytes, _) = framed(list_variant, leaf_variant);
        assert!(picks_of(&bytes).0.iter().all(|pick| pick.native.is_none()));
    }
}

#[test]
fn edge_picks_omit_monikers_when_counts_tags_or_indices_disagree() {
    let g0 = [0x33_u8; 16];
    let m0 = edge_moniker(0x42, &[g0], &[(0, 1)], &[(0, 2)]);
    let mut m_three_list = edge_moniker(0x43, &[g0], &[(0, 1)], &[(0, 2)]);
    m_three_list.extend(pair_list_bytes(&[(0, 3)]));
    let mut m_compound_k1 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    m_compound_k1.extend(1_u32.to_le_bytes());
    m_compound_k1.extend(1_u32.to_le_bytes());
    m_compound_k1.extend(pair_list_bytes(&[(0, 3)]));
    m_compound_k1.extend(pair_list_bytes(&[(0, 4)]));
    let mut m_compound_k2 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    m_compound_k2.extend(2_u32.to_le_bytes());
    m_compound_k2.extend(1_u32.to_le_bytes());
    m_compound_k2.extend(pair_list_bytes(&[(0, 3)]));
    m_compound_k2.extend(pair_list_bytes(&[(0, 4)]));
    m_compound_k2.extend(pair_list_bytes(&[(0, 5)]));
    let m_no_guid = edge_moniker(0x42, &[], &[(0, 1)], &[(0, 2)]);
    let m_bad_guid = edge_moniker(0x42, &[g0], &[(1, 1)], &[(0, 2)]);
    let m_empty_side = edge_moniker(0x42, &[g0], &[], &[(0, 2)]);
    let geom_two = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    let seq_two = |a: Vec<u8>, b: Vec<u8>| {
        let mut out = vec![0x08, 0x93, 0x20, 0x00];
        out.extend(wrap_list(&[a, b]));
        out
    };
    for (stated, body) in [
        (2, m0.clone()),
        (
            2,
            seq_two(m0.clone(), m0.clone())
                .into_iter()
                .chain(wrap_list(std::slice::from_ref(&m0)))
                .collect(),
        ),
        (3, seq_two(m0.clone(), m0.clone())),
        (2, seq_two(m0.clone(), m_three_list)),
        (2, seq_two(m0.clone(), m_compound_k1)),
        (2, seq_two(m0.clone(), m_compound_k2)),
        (2, seq_two(m0.clone(), m_no_guid.clone())),
        (2, seq_two(m0.clone(), m_bad_guid)),
        (2, seq_two(m0.clone(), m_empty_side)),
        (
            2,
            wrap_virtual_edge(
                b"SEVirtualEdgeBindingFunction\0",
                &seq_two(m0, face_moniker(0x42, &[g0], &[(0, 1)])),
            ),
        ),
    ] {
        let bytes = framed_edge_proxy(false, &body, stated, &geom_two);
        let (picks, read) = picks_of(&bytes);
        assert_eq!(read, stated == 2);
        assert_eq!(picks.len(), 2);
        assert!(picks.iter().all(|pick| pick.native.is_none()));
    }
    let mut bad_footer = framed_edge_proxy(false, &m_no_guid, 1, &geom_two[..geom_two.len() / 2]);
    let foot_end = bad_footer.len() - geom_two.len() / 2;
    bad_footer[foot_end - 1] = 0x03;
    let (picks, _) = picks_of(&bad_footer);
    assert!(picks.iter().all(|pick| pick.native.is_none()));
}

#[test]
fn face_monikers_preserve_single_face_records_and_reject_compound_tags() {
    let g0 = [0x55_u8; 16];
    let f0 = face_moniker(0x42, &[g0], &[(0, 7)]);
    let wrapped = wrap_selector(b"JMGetSmoothFaceSeq\0", &f0);
    let mut plane = analytic(14);
    plane[65..73].copy_from_slice(&1.0_f64.to_le_bytes());
    let bytes = framed_proxy(true, &wrapped, 1, 1, &plane);
    assert_eq!(super::single_face_moniker(&bytes), Some(f0.as_slice()));
    let object = crate::psm::Object {
        id: 42,
        form: 0,
        flags: 0,
        bytes: &bytes,
    };
    let (sel, complete) =
        super::face_selection::<cadmpeg_ir::design::selection::Unordered>(&object);
    assert!(complete);
    let cadmpeg_ir::design::selection::Picks::Named(members) = sel.picks else {
        panic!("expected named picks");
    };
    assert_eq!(
        members.as_slice()[0].native.as_ref().unwrap().value,
        cadmpeg_ir::design::names::NativeNameValue::Bytes(cadmpeg_ir::design::names::Base64Bytes(
            f0
        ))
    );

    let mut f_compound = face_moniker(0x46, &[g0], &[(0, 1)]);
    f_compound.extend(2_u32.to_le_bytes());
    f_compound.extend(pair_list_bytes(&[(0, 2)]));
    f_compound.extend(pair_list_bytes(&[(0, 3)]));
    let compound_bytes = framed_proxy(false, &f_compound, 1, 0, &plane);
    assert_eq!(super::single_face_moniker(&compound_bytes), None);
}

#[test]
fn guid_ascii_round_trips_in_mixed_endian_order() {
    let text = "{23f3dcc5-ff10-49ee-b6c8-7c961d9168ed}\0";
    let binary = super::monikers::parse_guid_ascii(text.as_bytes()).unwrap();
    assert_eq!(
        binary,
        [
            0xc5, 0xdc, 0xf3, 0x23, 0x10, 0xff, 0xee, 0x49, 0xb6, 0xc8, 0x7c, 0x96, 0x1d, 0x91,
            0x68, 0xed
        ]
    );
    assert_eq!(
        cadmpeg_core::text::stored_guid_text(binary),
        "23f3dcc5-ff10-49ee-b6c8-7c961d9168ed"
    );
    assert!(super::monikers::parse_guid_ascii(b"not-a-guid").is_none());
}

#[test]
fn dressup_edge_selection_emits_g1_rule_for_smooth_edge_seq_and_keeps_others_named() {
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::selection::{Continuity, Picks, Propagation, SelectionRule};
    let g0 = [0x77_u8; 16];
    let m0 = edge_moniker(0x42, &[g0], &[(0, 1)], &[(0, 2)]);
    let f0 = face_moniker(0x42, &[g0], &[(0, 5)]);
    let geom_two = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    let run = |node: Vec<u8>| {
        let bytes = framed_edge_proxy(false, &node, 2, &geom_two);
        let obj = crate::psm::Object {
            id: 9,
            form: 0,
            flags: 0,
            bytes: &bytes,
        };
        super::dressup_edge_selection::<cadmpeg_ir::design::selection::Unordered>(&obj)
    };

    let (rule_sel, ok) = run(wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0));
    assert!(ok);
    let Picks::Rule {
        terms,
        excluded,
        resolved,
    } = rule_sel.picks
    else {
        panic!("expected rule selection for SEGetSmoothEdgeSeq");
    };
    assert!(excluded.is_empty());
    assert_eq!(terms.len(), 1);
    assert_eq!(terms[0].rule, SelectionRule::Explicit);
    assert_eq!(
        terms[0].propagation,
        Some(Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        })
    );
    assert_eq!(terms[0].seeds.as_slice().len(), 1);
    assert_eq!(
        terms[0].seeds.as_slice()[0].native.as_ref().unwrap().value,
        NativeNameValue::Bytes(cadmpeg_ir::design::names::Base64Bytes(m0.clone()))
    );
    let witnesses = resolved.unwrap();
    assert_eq!(witnesses.as_slice().len(), 2);
    assert!(witnesses
        .as_slice()
        .iter()
        .all(|pick| pick.native.is_none() && pick.witness.is_some()));

    let one_edge = framed_edge_proxy(
        false,
        &wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0),
        1,
        &proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..],
    );
    let first_class_at = super::geometry_at(&one_edge)
        .unwrap()
        .checked_sub(super::GEOMETRY_CLASS_BYTES)
        .unwrap();
    assert!(super::monikers::monikers(
        &one_edge,
        first_class_at,
        1,
        super::monikers::MonikerQuery::SmoothEdgeSeq,
    )
    .is_none());

    let mut bad_flags = wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0);
    let flag_pos = 4 + 4 + b"SEGetSmoothEdgeSeq\0".len();
    bad_flags[flag_pos] = 0x00;

    let mut e46 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    e46.extend(1_u32.to_le_bytes());
    e46.extend(1_u32.to_le_bytes());
    e46.extend(pair_list_bytes(&[(0, 3)]));
    e46.extend(pair_list_bytes(&[(0, 4)]));
    let mut mixed = vec![0x08, 0x93, 0x20, 0x00];
    mixed.extend(wrap_list(&[
        wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0),
        wrap_selector(b"SEGetSmoothEdgeSeq\0", &e46),
    ]));

    for node in [
        wrap_selector(b"SEGetRoundableEdgeSeq\0", &m0),
        wrap_selector(b"JMGetRoundableEdgesOfFace2\0", &f0),
        bad_flags,
        mixed,
    ] {
        let (sel, complete) = run(node);
        assert!(complete);
        let Picks::Named(members) = sel.picks else {
            panic!("expected named selection to remain unchanged");
        };
        assert_eq!(members.as_slice().len(), 2);
        assert!(members
            .as_slice()
            .iter()
            .all(|pick| pick.native.is_none() && pick.witness.is_some()));
    }
}

#[test]
fn whole_body_lists_refuse_bad_counts_members_and_repeated_identifiers() {
    use crate::test_support::bodies::body_proxy;

    for ids in [&[1][..], &[101, 1][..]] {
        assert_eq!(
            super::picked_bodies(&body_proxy(ids)),
            Some(ids.iter().copied().collect())
        );
    }
    let good = body_proxy(&[1, 101]);
    for length in 0..good.len() {
        assert_eq!(super::picked_bodies(&good[..length]), None);
    }
    for (at, value) in [(16, 0), (17, 2), (29, 1), (46, 2)] {
        let mut bytes = good.clone();
        bytes[at] = value;
        assert_eq!(super::picked_bodies(&bytes), None);
    }
    for count in [0_u32, 1, 3, u32::MAX] {
        let mut bytes = good.clone();
        bytes[25..29].copy_from_slice(&count.to_le_bytes());
        if count == 1 {
            assert_eq!(super::picked_bodies(&bytes), Some([1].into()));
        } else {
            assert_eq!(super::picked_bodies(&bytes), None);
        }
    }
    assert_eq!(super::picked_bodies(&body_proxy(&[1, 1])), None);
    let mut named_face = body_proxy(&[1]);
    named_face[30..34].copy_from_slice(&1_u32.to_le_bytes());
    assert_eq!(super::picked_bodies(&named_face), None);
}

/// A `SEGetSmoothEdgeSeq` proxy with one start edge and two straight edges,
/// where the second has the length `second` in metres.
fn smooth_edge_seq_proxy(second: f64) -> Vec<u8> {
    let start = edge_moniker(0x42, &[[0x77; 16]], &[(0, 1)], &[(0, 2)]);
    let geometry = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], second)[104..].to_vec(),
    ]
    .concat();
    framed_edge_proxy(
        false,
        &wrap_selector(b"SEGetSmoothEdgeSeq\0", &start),
        2,
        &geometry,
    )
}

#[test]
fn a_smooth_edge_seq_chamfer_with_an_unread_edge_states_no_propagation() {
    use crate::test_support::{decode, dressup_document, Dress, Slot};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::selection::{Continuity, Picks, Propagation};
    let picks = |edges: fn() -> Vec<u8>| {
        let result = decode(dressup_document(
            "JMChamferFunction",
            None,
            &[
                (68, Dress::Value(Slot::Double(41.0))),
                (128, Dress::Proxied(edges)),
                (156, Dress::Value(Slot::Dim(0.003))),
            ],
        ));
        let unread = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.selection-unread");
        let picks = result
            .ir()
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Chamfer(chamfer) => Some(chamfer.sets[0].edges.picks.clone()),
                _ => None,
            })
            .unwrap();
        (picks, unread)
    };

    let (read, unread) = picks(|| smooth_edge_seq_proxy(0.020));
    assert!(!unread);
    let Picks::Rule { terms, .. } = read else {
        panic!("expected a rule selection, found {read:?}");
    };
    assert_eq!(
        terms[0].propagation,
        Some(Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        })
    );

    let (partly, unread) = picks(|| smooth_edge_seq_proxy(0.0));
    assert!(unread);
    let Picks::Named(members) = partly else {
        panic!("expected named picks, found {partly:?}");
    };
    assert_eq!(members.as_slice().len(), 2);
}

#[test]
fn face_selection_keeps_readable_faces_when_another_record_has_unknown_class() {
    let plane = analytic(14);
    let mut unknown_class = analytic(14);
    unknown_class[..6].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef, 0x00, 0x01]);
    let combined = [plane, unknown_class].concat();
    let (count, complete) = faces_of(2, &combined);
    assert!(
        count >= 1,
        "readable face pick must be retained alongside unknown-class record"
    );
    assert!(!complete);
}

#[test]
fn edge_selection_checks_stated_record_count() {
    let mut bytes = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    // Record count is 9 bytes before the first geometry class identifier at 104.
    bytes[95..99].copy_from_slice(&2_u32.to_le_bytes());
    let (picks, complete) = picks_of(&bytes);
    assert_eq!(picks.len(), 1);
    assert!(
        !complete,
        "edge selection with stated count 2 and 1 parsed record must not be complete"
    );
}

fn vertex_proxy(class: [u8; 6], stated: u32, coords: &[[f64; 3]]) -> Vec<u8> {
    const IDENTIFIER_AT: usize = 104;
    let mut bytes = vec![0_u8; IDENTIFIER_AT];
    bytes[IDENTIFIER_AT - 9..IDENTIFIER_AT - 5].copy_from_slice(&stated.to_le_bytes());
    for point in coords {
        bytes.extend_from_slice(&class);
        bytes.extend_from_slice(&super::GEOMETRY_TAIL);
        for value in point {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn vertex_and_key_point_require_one_record() {
    let key_class = [0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a];
    let first = [0.001, 0.002, 0.003];
    let second = [0.010, 0.020, 0.030];

    let single = vertex_proxy(key_class, 1, &[first]);
    assert!(super::vertex_point(&single).is_some());
    assert!(super::key_point(&single).is_some());

    let stated_two_one_present = vertex_proxy(key_class, 2, &[first]);
    assert!(super::vertex_point(&stated_two_one_present).is_none());
    assert!(super::key_point(&stated_two_one_present).is_none());

    let two_present = vertex_proxy(key_class, 2, &[first, second]);
    assert!(super::vertex_point(&two_present).is_none());
    assert!(super::key_point(&two_present).is_none());

    let stated_one_two_present = vertex_proxy(key_class, 1, &[first, second]);
    assert!(super::vertex_point(&stated_one_two_present).is_none());
    assert!(super::key_point(&stated_one_two_present).is_none());
}

mod shared_records {
    use super::super::*;

    #[test]
    fn indexed_edge_picks_keep_order_and_merge_both_zeros() {
        let line = |x: f64| {
            let mut bytes = vec![0; GEOMETRY_CLASS_BYTES + LINE_LENGTH + REAL];
            bytes[GEOMETRY_CLASS_BYTES - GEOMETRY_TAIL.len()..GEOMETRY_CLASS_BYTES]
                .copy_from_slice(&GEOMETRY_TAIL);
            let at = GEOMETRY_CLASS_BYTES;
            bytes[at] = GEOMETRY_LINE;
            for (offset, value) in [(LINE_START, x), (LINE_DIRECTION, 1.0), (LINE_LENGTH, 0.01)] {
                bytes[at + offset..at + offset + REAL].copy_from_slice(&value.to_le_bytes());
            }
            bytes
        };
        let records = [line(0.0), line(0.02), line(-0.0)].concat();
        let bytes = crate::test_support::topology_proxy(6, 1, 3, &records);
        let object = Object {
            id: 1,
            form: 0,
            flags: 0,
            bytes: &bytes,
        };
        let (selection, complete) =
            edge_selection::<cadmpeg_ir::design::selection::Ordered>(&object);
        assert!(complete);
        let Picks::Named(picks) = selection.picks else {
            panic!("named edge picks");
        };
        assert_eq!(picks.as_slice().len(), 2);
        for (pick, x) in picks.as_slice().iter().zip([0.0, 20.0]) {
            let start = pick.witness.as_ref().unwrap().endpoints.unwrap()[0].get();
            assert_eq!(start.x, x);
        }
    }

    #[test]
    fn picked_body_reads_standard_and_extended_headers() {
        let make = |extended: bool, kind: u8, key: u32, face_count: u32| {
            let mut bytes = [0_u8; 44];
            let flags: u32 = if extended { 0x8002_0001 } else { 0x0002_0001 };
            bytes[8..12].copy_from_slice(&flags.to_le_bytes());
            let shift = if extended { 4 } else { 0 };
            bytes[topology_proxy::MARKER + shift] = topology_proxy::MARKER_VALUE;
            bytes[topology_proxy::ENTITY_KIND + shift] = kind;
            bytes[topology_proxy::BODY_KEY + shift..topology_proxy::BODY_KEY + shift + 4]
                .copy_from_slice(&key.to_le_bytes());
            bytes[topology_proxy::FACE_NAME_COUNT + shift
                ..topology_proxy::FACE_NAME_COUNT + shift + 4]
                .copy_from_slice(&face_count.to_le_bytes());
            bytes
        };
        assert_eq!(picked_body(&make(false, ENTITY_BODY, 0x85, 0)), Some(0x85));
        assert_eq!(picked_body(&make(true, ENTITY_BODY, 0x69, 0)), Some(0x69));
        assert_eq!(picked_body(&make(true, 1, 0x69, 0)), None);
        assert_eq!(picked_body(&make(true, ENTITY_BODY, 0x69, 1)), None);
        assert_eq!(picked_body(&make(false, ENTITY_BODY, 0x69, 1)), None);
    }

    fn conic_record(kind: u8, ratio: f64, start: f64, end: f64) -> Vec<u8> {
        let mut bytes = vec![0_u8; GEOMETRY_CLASS_BYTES + 105];
        let class = if kind == GEOMETRY_CIRCLE {
            CIRCLE_CLASS
        } else {
            ARC_CLASS
        };
        bytes[..class.len()].copy_from_slice(&class);
        bytes[class.len()..GEOMETRY_CLASS_BYTES].copy_from_slice(&GEOMETRY_TAIL);
        let at = GEOMETRY_CLASS_BYTES;
        bytes[at] = kind;
        for (offset, value) in [
            (bend_arc::NORMAL + 2 * REAL, 1.0_f64),
            (bend_arc::RADIUS_VECTOR, 0.010_f64),
            (bend_arc::ONE, ratio),
        ] {
            bytes[at + offset..at + offset + REAL].copy_from_slice(&value.to_le_bytes());
        }
        if kind == GEOMETRY_ARC {
            bytes[at + bend_arc::START_ANGLE..at + bend_arc::START_ANGLE + REAL]
                .copy_from_slice(&start.to_le_bytes());
            bytes[at + bend_arc::END_ANGLE..at + bend_arc::END_ANGLE + REAL]
                .copy_from_slice(&end.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn elliptic_arc_record_reads_axes_and_endpoints() {
        let record = conic_record(GEOMETRY_ARC, 0.8, 0.0, std::f64::consts::FRAC_PI_2);
        let witness = edge_witness(&record, GEOMETRY_CLASS_BYTES).expect("elliptic arc witness");
        let [InlineCurve::Ellipse(ellipse)] = witness.curves.as_slice() else {
            panic!("expected ellipse curve, got {:?}", witness.curves);
        };
        assert!((ellipse.major_radius().get() - 10.0).abs() < 1e-12);
        assert!((ellipse.minor_radius().get() - 8.0).abs() < 1e-12);
        let [start, end] = witness.endpoints.expect("arc endpoints");
        let s = start.get();
        let e = end.get();
        assert!((s.x - 10.0).abs() < 1e-12 && s.y.abs() < 1e-12 && s.z.abs() < 1e-12);
        assert!(e.x.abs() < 1e-12 && (e.y - 8.0).abs() < 1e-12 && e.z.abs() < 1e-12);
    }

    #[test]
    fn arc_rejects_invalid_axis_ratio_and_circle_requires_one() {
        for bad_ratio in [0.0, -0.5, 1.2, f64::NAN, f64::INFINITY] {
            let record = conic_record(GEOMETRY_ARC, bad_ratio, 0.0, 1.0);
            assert!(
                edge_witness(&record, GEOMETRY_CLASS_BYTES).is_none(),
                "ratio {bad_ratio} should be rejected"
            );
        }
        let circle = conic_record(GEOMETRY_CIRCLE, 0.8, 0.0, 0.0);
        assert!(edge_witness(&circle, GEOMETRY_CLASS_BYTES).is_none());
    }
}
