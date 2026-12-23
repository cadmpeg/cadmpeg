// SPDX-License-Identifier: Apache-2.0

use crate::test_support::depth::{nurbs_pcurve_leaf, placed_pcurve};

#[test]
fn pcurve_parameter_domain_preserves_session_depth_refusals() {
    let geometry = placed_pcurve(2, nurbs_pcurve_leaf()).unwrap();
    crate::test_support::depth::assert_session_depth_refusals(
        "pcurve parameter domain nesting",
        |ctx| geometry.parameter_domain(ctx),
    );
}

#[test]
fn pcurve_parameter_domain_stops_at_the_admitted_nesting_depth() {
    crate::test_support::depth::under_admitted_nesting(|ctx| {
        let accepted = placed_pcurve(crate::geometry::MAX_GEOMETRY_NESTING, nurbs_pcurve_leaf())
            .expect("admitted nesting");
        assert!(accepted.parameter_domain(ctx).unwrap().is_some());

        // Constructor admission also rejects a carrier beyond the inline bound.
        assert_eq!(
            placed_pcurve(
                crate::geometry::MAX_GEOMETRY_NESTING + 1,
                nurbs_pcurve_leaf()
            ),
            Err("PlacedPcurve.basis nests past the admitted inline basis depth")
        );
    });
}
