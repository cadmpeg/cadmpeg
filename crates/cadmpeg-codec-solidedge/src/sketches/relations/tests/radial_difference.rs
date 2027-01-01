// SPDX-License-Identifier: Apache-2.0
//! A dimension that measures the difference of two radii (§5.5). It has no
//! neutral statement and stays unread.

use super::projected::{line_proxy, reading, related, Reading, PROXY_ID};
use super::*;

/// A linear dimension of 3 mm with the orientation flags of byte 11 and the
/// radial-difference flag of byte 12.
fn radial_dim(base: usize, operands: [(u32, u32); 2], [flags, radial]: [u8; 2]) -> Vec<u8> {
    let mut body = dim_body(1, base, &operands, 0.003, 466);
    body[11 - 8] = flags;
    body[12 - 8] = radial;
    body
}

#[test]
fn a_radial_difference_keeps_both_curves_and_stays_unread() {
    let arc = |radius| arc_body(0.004, 0.002, radius, 1, 0.0, FRAC_PI_2);
    let circle = |radius| circle_body(0.004, 0.002, radius);
    for (class, inner, outer) in [
        ("CLSID_JArc2d", arc(0.005), arc(0.008)),
        ("CLSID_JCircle2d", circle(0.005), circle(0.008)),
    ] {
        for base in [144, 124, 112] {
            for selector in [0x1, 0x4] {
                for order in [[200, 201], [201, 200]] {
                    let operands = order.map(|id| (id, selector));
                    let result = decode(build_doc(
                        &[200, 201, 300],
                        vec![
                            (200, class, inner.clone()),
                            (201, class, outer.clone()),
                            (300, "CLSID_JDim", radial_dim(base, operands, [0x81, 1])),
                        ],
                    ));
                    assert_eq!(
                        reading(&result),
                        Reading::Unread,
                        "{class} {base} {selector} {order:?}"
                    );
                    assert_eq!(result.ir().design.sketch_entities.len(), 2);
                }
            }
        }
    }
}

#[test]
fn one_radial_difference_flag_without_the_other_stays_unread() {
    let arc = |radius| arc_body(0.004, 0.002, radius, 1, 0.0, FRAC_PI_2);
    for flags in [[0x01, 1], [0x81, 0]] {
        for base in [144, 124, 112] {
            let operands = [(200, 0x4), (201, 0x4)];
            let result = decode(build_doc(
                &[200, 201, 300],
                vec![
                    (200, "CLSID_JArc2d", arc(0.005)),
                    (201, "CLSID_JArc2d", arc(0.008)),
                    (300, "CLSID_JDim", radial_dim(base, operands, flags)),
                ],
            ));
            assert_eq!(reading(&result), Reading::Unread, "{base} {flags:?}");
        }
    }
}

#[test]
fn a_radial_difference_bit_with_a_projected_operand_stays_unread() {
    let result = related(
        vec![(
            200,
            "CLSID_JArc2d",
            arc_body(0.0, 0.003, 0.005, 1, 0.0, FRAC_PI_2),
        )],
        (
            "CLSID_JDim",
            radial_dim(144, [(200, 0x4), (PROXY_ID, 0x1)], [0x81, 0]),
        ),
        line_proxy([0.0, 0.0, 0.02, 0.0]),
    );
    assert_eq!(reading(&result), Reading::Unread);
}
