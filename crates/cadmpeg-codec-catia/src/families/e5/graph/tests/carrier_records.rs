// SPDX-License-Identifier: Apache-2.0
//! Carriers that E5 surface records name.

use super::*;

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
    let circle = |arcs: [u32; 2]| E5Pcurve {
        surface: 400,
        range: finite_pair([0.0, 1.0]),
        kind: E5PcurveKind::Circle {
            center: finite_pair([0.5, 0.25]),
            arcs,
            radius: crate::test_support::test_b5::positive(1.0),
        },
    };
    for (arcs, expected) in [([1, 1], [0.5, 1.25]), ([2, 2], [3.5, 2.25])] {
        let mut pcurve = circle(arcs);
        pcurve.resolve_center(&records[0]).expect("stored spans");
        let E5PcurveKind::Circle { center, arcs, .. } = pcurve.kind else {
            panic!("circle");
        };
        assert_eq!(center, finite_pair(expected));
        assert_eq!(arcs, [1, 1]);
    }
    assert!(circle([3, 1]).resolve_center(&records[0]).is_none());
    assert!(circle([1, 1]).resolve_center(&records[1]).is_some());
    assert!(circle([2, 1]).resolve_center(&records[1]).is_none());
}
