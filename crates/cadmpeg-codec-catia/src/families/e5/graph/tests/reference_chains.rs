// SPDX-License-Identifier: Apache-2.0
//! Chains of references between E5 records.

use super::super::super::support::{E5CurveSupport, E5CurveSupportKind, E5EdgeSupport};
use super::super::{records, E5Pcurve, E5Topology};
use crate::test_support::test_b5::finite_pair;
use crate::test_support::test_e5::append_e5_record;
use std::collections::BTreeMap;

/// Record `id` of class `0xf4` whose first reference is `target`.
fn push_five_reference_alias(bytes: &mut Vec<u8>, id: u16, target: u16) {
    let [low, high] = target.to_le_bytes();
    let mut payload = vec![0x85, 0x18, low, high, 0x80, 0x80, 0x80, 0x80];
    payload.extend_from_slice(&[0; 9]);
    append_e5_record(bytes, 0xf4, u32::from(id), &payload);
}

#[test]
fn an_alias_chain_is_followed_once() {
    let mut bytes = Vec::new();
    append_e5_record(&mut bytes, 0xc8, 300, &[0x80]);
    for id in 301..=700 {
        push_five_reference_alias(&mut bytes, id, id - 1);
    }
    let by_id = records(&bytes)
        .map(|record| (record.id, record))
        .collect::<std::collections::HashMap<_, _>>();
    let mut resolved = std::collections::HashMap::new();
    assert_eq!(
        super::super::resolves_to_carrier(&by_id, &mut resolved, 700),
        Some(300)
    );
    assert_eq!(resolved.len(), 401);
    assert!(resolved.values().all(|carrier| *carrier == Some(300)));
    assert_eq!(super::super::e5_carrier_aliases(&bytes).len(), 400);
}

#[test]
fn a_chain_into_a_cycle_of_aliases_names_no_carrier() {
    let mut bytes = Vec::new();
    for (id, target) in [(301, 302), (302, 303), (303, 302), (304, 301)] {
        push_five_reference_alias(&mut bytes, id, target);
    }
    assert!(super::super::e5_carrier_aliases(&bytes).is_empty());
}

/// A topology whose support 1000 reaches the p-curve 20 after `supports`
/// supports.
fn nested_supports(supports: u32) -> E5Topology {
    E5Topology {
        bodies: Vec::new(),
        faces: Vec::new(),
        edges: BTreeMap::new(),
        pcurves: BTreeMap::from([(
            20,
            E5Pcurve::Line {
                surface: 1,
                origin: finite_pair([0.0, 0.0]),
                direction: finite_pair([1.0, 0.0]),
                range: finite_pair([0.0, 1.0]),
            },
        )]),
        bounds: BTreeMap::new(),
        curve_supports: (0..supports)
            .map(|step| {
                let next = if step + 1 == supports {
                    20
                } else {
                    1001 + step
                };
                let support = E5CurveSupport {
                    kind: E5CurveSupportKind::Boundary {
                        reference_curve: next,
                    },
                    range: finite_pair([0.0, 1.0]),
                };
                (1000 + step, E5EdgeSupport::Read(support))
            })
            .collect(),
        vertex_refs: Vec::new(),
    }
}

#[test]
fn a_facet_reference_passes_a_bounded_number_of_supports() {
    let most = u32::try_from(super::super::MAX_NESTED_SUPPORTS).expect("a small bound");
    assert_eq!(nested_supports(3).facet_pcurve(1000), Some(20));
    assert_eq!(nested_supports(most - 1).facet_pcurve(1000), Some(20));
    assert_eq!(nested_supports(most).facet_pcurve(1000), None);
}
