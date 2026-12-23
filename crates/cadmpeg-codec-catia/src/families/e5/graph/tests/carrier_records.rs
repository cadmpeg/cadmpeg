// SPDX-License-Identifier: Apache-2.0
//! Carriers that E5 surface records name.

use super::*;

fn push_carrier(bytes: &mut Vec<u8>, class: u8, id: u32) {
    append_e5_record(bytes, class, id, &[0x80]);
}

fn push_fillet(bytes: &mut Vec<u8>, id: u32, kind: u16, references: [u32; 5]) {
    let mut payload = vec![0x85];
    for reference in references {
        let reference = u8::try_from(reference).expect("fixture reference fits one byte");
        payload.push(reference + 0x80);
    }
    let mut tail = [0_u8; 28];
    tail[..2].copy_from_slice(&kind.to_le_bytes());
    payload.extend_from_slice(&tail);
    append_e5_record(bytes, 0xf1, id, &payload);
}

#[test]
fn fillet_kind_selects_the_named_carrier_class() {
    let mut bytes = Vec::new();
    push_carrier(&mut bytes, 0xc9, 2);
    push_fillet(&mut bytes, 10, 1, [2, 3, 4, 5, 6]);
    let aliases = super::super::e5_carrier_aliases(&bytes);
    assert_eq!(aliases.get(&10), Some(&2));
    assert_eq!(aliases.len(), 1);
}

#[test]
fn fillet_kind_refuses_a_different_carrier_class() {
    let mut bytes = Vec::new();
    push_carrier(&mut bytes, 0xcc, 2);
    push_fillet(&mut bytes, 10, 1, [2, 3, 4, 5, 6]);
    assert!(super::super::e5_carrier_aliases(&bytes).is_empty());
}

#[test]
fn fillet_kind_four_selects_a_rolling_ball_carrier() {
    let mut bytes = Vec::new();
    push_carrier(&mut bytes, 0xd8, 2);
    push_carrier(&mut bytes, 0xc9, 3);
    push_fillet(&mut bytes, 10, 4, [2, 3, 4, 5, 6]);
    push_fillet(&mut bytes, 11, 4, [3, 2, 4, 5, 6]);
    let aliases = super::super::e5_carrier_aliases(&bytes);
    assert_eq!(aliases.get(&10), Some(&2));
    assert_eq!(aliases.len(), 1);
}

#[test]
fn referenced_nurbs_record_aliases_the_named_e7_surface() {
    let mut bytes = Vec::new();
    push_carrier(&mut bytes, 0xe7, 1);
    append_e5_record(&mut bytes, 0xd4, 9, &[0x81, 0x81]);
    let aliases = super::super::e5_carrier_aliases(&bytes);
    assert_eq!(aliases.get(&9), Some(&1));
    assert_eq!(aliases.len(), 1);
}

#[test]
fn referenced_nurbs_alias_requires_one_counted_e7_reference() {
    let mut bare = Vec::new();
    push_carrier(&mut bare, 0xe7, 1);
    append_e5_record(&mut bare, 0xd4, 9, &[0x81]);
    assert!(super::super::e5_carrier_aliases(&bare).is_empty());

    let mut extra = Vec::new();
    push_carrier(&mut extra, 0xe7, 1);
    append_e5_record(&mut extra, 0xd4, 9, &[0x81, 0x81, 0x00]);
    assert!(super::super::e5_carrier_aliases(&extra).is_empty());

    let mut plane = Vec::new();
    push_carrier(&mut plane, 0xc8, 1);
    append_e5_record(&mut plane, 0xd4, 9, &[0x81, 0x81]);
    assert!(super::super::e5_carrier_aliases(&plane).is_empty());
}

#[test]
fn five_reference_analytic_alias_requires_a_direct_carrier() {
    let mut admitted = vec![0x85, 0x81, 0x82, 0x83, 0x84, 0x85];
    admitted.extend_from_slice(&[0; 9]);
    let mut bytes = Vec::new();
    push_carrier(&mut bytes, 0xc8, 1);
    append_e5_record(&mut bytes, 0xf4, 9, &admitted);
    let aliases = super::super::e5_carrier_aliases(&bytes);
    assert_eq!(aliases.get(&9), Some(&1));
    assert_eq!(aliases.len(), 1);

    let mut one_reference = Vec::new();
    push_carrier(&mut one_reference, 0xc8, 1);
    append_e5_record(&mut one_reference, 0xf4, 9, &[0x81]);
    assert!(super::super::e5_carrier_aliases(&one_reference).is_empty());

    let mut unresolved = Vec::new();
    push_carrier(&mut unresolved, 0xd7, 1);
    append_e5_record(&mut unresolved, 0xf4, 9, &admitted);
    assert!(super::super::e5_carrier_aliases(&unresolved).is_empty());

    let mut ruled = Vec::new();
    push_carrier(&mut ruled, 0xf3, 1);
    append_e5_record(&mut ruled, 0xf4, 9, &admitted);
    assert_eq!(super::super::e5_carrier_aliases(&ruled).get(&9), Some(&1));

    let mut cylinder = Vec::new();
    push_carrier(&mut cylinder, 0xc9, 1);
    append_e5_record(&mut cylinder, 0xf4, 9, &admitted);
    assert!(super::super::e5_carrier_aliases(&cylinder).is_empty());
}

fn offset_result(result: u16, kind: u16) -> Vec<u8> {
    let [low, high] = result.to_le_bytes();
    let mut payload = vec![0x82, 0x18, low, high, 0x80];
    payload.extend_from_slice(&1.5_f64.to_le_bytes());
    payload.extend_from_slice(&kind.to_le_bytes());
    payload.extend_from_slice(&[0; 32]);
    payload
}

#[test]
fn an_offset_result_names_the_carrier_that_its_kind_selects() {
    for (kind, class) in [
        (0, 0xd2),
        (0, 0xe7),
        (1, 0xc9),
        (3, 0xcc),
        (5, 0xc8),
        (6, 0xd8),
    ] {
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, class, 400, &[0x80]);
        append_e5_record(&mut bytes, 0xd6, 300, &offset_result(400, kind));
        assert_eq!(
            super::super::e5_carrier_aliases(&bytes).get(&300),
            Some(&400)
        );

        let mut other = Vec::new();
        append_e5_record(&mut other, 0xca, 400, &[0x80]);
        append_e5_record(&mut other, 0xd6, 300, &offset_result(400, kind));
        assert!(super::super::e5_carrier_aliases(&other).is_empty());
    }
    let parsed = super::super::parse_offset_result(&offset_result(400, 5)).expect("offset result");
    assert_eq!(parsed.references, [400, 0]);
    assert_eq!(parsed.distance, finite(1.5));
}

#[test]
fn wrappers_with_more_references_name_their_first_carrier() {
    let wrapper = |count: u8, tail: usize| {
        let mut payload = vec![0x80 + count, 0x18, 0x90, 0x01];
        payload.extend(std::iter::repeat_n(0x80, usize::from(count) - 1));
        payload.extend_from_slice(&1_u16.to_le_bytes());
        payload.resize(payload.len() + tail - 2, 0);
        payload
    };
    let carrier = |class: u8, target: u8, payload: &[u8]| {
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, target, 400, &[0x80]);
        append_e5_record(&mut bytes, class, 300, payload);
        super::super::e5_carrier_aliases(&bytes).get(&300).copied()
    };
    assert_eq!(carrier(0xf1, 0xc9, &wrapper(5, 28)), Some(400));
    assert_eq!(carrier(0xf1, 0xc9, &wrapper(6, 28)), Some(400));
    assert_eq!(carrier(0xf1, 0xc9, &wrapper(7, 22)), Some(400));
    assert_eq!(carrier(0xf1, 0xc9, &wrapper(7, 28)), None);
    assert_eq!(carrier(0xf1, 0xc9, &wrapper(8, 28)), None);
    assert_eq!(carrier(0xf2, 0xc8, &wrapper(1, 60)), Some(400));
    assert_eq!(carrier(0xf2, 0xc9, &wrapper(1, 60)), None);
}

#[test]
fn a_center_on_a_nurbs_surface_is_local_to_its_knot_spans() {
    let axis = |knots: [f64; 3]| {
        let mut bytes = Vec::new();
        for word in [1_u32, 0, 0, 3, 0] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for knot in knots {
            bytes.extend_from_slice(&knot.to_le_bytes());
        }
        for multiplicity in [2_u32, 1, 2] {
            bytes.extend_from_slice(&multiplicity.to_le_bytes());
        }
        bytes
    };
    let payload = [vec![0x80], axis([0.0, 3.0, 8.0]), axis([1.0, 2.0, 4.0])].concat();
    let mut bytes = Vec::new();
    append_e5_record(&mut bytes, 0xe7, 400, &payload);
    append_e5_record(&mut bytes, 0xc8, 401, &[]);
    let records = records(&bytes).collect::<Vec<_>>();
    let circle = |arcs: [u32; 2]| E5Pcurve::Circle {
        surface: 400,
        center: finite_pair([0.5, 0.25]),
        arcs,
        radius: crate::test_support::test_b5::positive(1.0),
        range: finite_pair([0.0, 1.0]),
        tail: finite_pair([0.0, 0.0]),
    };
    for (arcs, expected) in [([1, 1], [0.5, 1.25]), ([2, 2], [3.5, 2.25])] {
        let mut pcurve = circle(arcs);
        pcurve.resolve_center(&records[0]).expect("stored spans");
        let E5Pcurve::Circle { center, arcs, .. } = pcurve else {
            panic!("circle");
        };
        assert_eq!(center, finite_pair(expected));
        assert_eq!(arcs, [1, 1]);
    }
    assert!(circle([3, 1]).resolve_center(&records[0]).is_none());
    assert!(circle([1, 1]).resolve_center(&records[1]).is_some());
    assert!(circle([2, 1]).resolve_center(&records[1]).is_none());
}

#[test]
fn a_result_on_a_rarely_confirmed_form_counts_its_faces_and_pcurves() {
    let topology = |surface: u32, pcurves: BTreeMap<u32, E5Pcurve>| E5Topology {
        bodies: Vec::new(),
        faces: vec![E5Face {
            record_id: 1,
            surface,
            trailer_sign: Sign::Positive,
            loops: Vec::new(),
        }],
        edges: BTreeMap::new(),
        pcurves,
        bounds: BTreeMap::new(),
        curve_supports: BTreeMap::new(),
        vertex_refs: Vec::new(),
    };
    let on_carrier = |class: u8| {
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, class, 300, &[0x80]);
        super::super::assumed_forms(&bytes, &topology(300, BTreeMap::new()))
    };
    assert_eq!(on_carrier(0xc9), 0);
    assert_eq!(on_carrier(0xd2), 1);
    assert_eq!(on_carrier(0xd3), 1);
    assert_eq!(on_carrier(0xd7), 1);

    let mut aliases = Vec::new();
    append_e5_record(&mut aliases, 0xd7, 410, &[0x81, 0x81, 0x00]);
    append_e5_record(&mut aliases, 0xd6, 411, &offset_result(410, 0));
    append_e5_record(&mut aliases, 0xd2, 412, &[0x80]);
    append_e5_record(&mut aliases, 0xd6, 413, &offset_result(412, 8));
    let map = super::super::e5_carrier_aliases(&aliases);
    assert_eq!(map.get(&411), Some(&410));
    assert_eq!(map.get(&413), Some(&412));

    let ellipse = E5Pcurve::Ellipse {
        surface: 300,
        center: finite_pair([0.0, 0.0]),
        arcs: [1, 1],
        radii: [2.0, 1.0].map(crate::test_support::test_b5::positive),
        rotation: finite(0.0),
        range: finite_pair([0.0, 1.0]),
    };
    let mut bytes = Vec::new();
    append_e5_record(&mut bytes, 0xc8, 300, &[0x80]);
    let result = topology(300, BTreeMap::from([(2, ellipse)]));
    assert_eq!(super::super::assumed_forms(&bytes, &result), 1);
}
