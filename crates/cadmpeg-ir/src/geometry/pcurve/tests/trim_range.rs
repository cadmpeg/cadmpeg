// SPDX-License-Identifier: Apache-2.0

use crate::geometry::pcurve::PcurveGeometry;
use crate::test_support::depth::{nurbs_pcurve_leaf, placed_pcurve};

#[test]
fn pcurve_trim_range_stops_at_the_admitted_nesting_depth() {
    crate::test_support::depth::under_admitted_nesting(|ctx| {
        let trimmed = PcurveGeometry::Trimmed(
            crate::geometry::pcurve::TrimmedPcurve::try_new(
                [0.25, 0.75],
                true,
                Box::new(nurbs_pcurve_leaf()),
            )
            .unwrap(),
        );
        // The trim itself is one carrier, so the chain over it holds one less.
        let accepted = placed_pcurve(crate::geometry::MAX_GEOMETRY_NESTING - 1, trimmed.clone())
            .expect("admitted nesting");
        assert_eq!(accepted.trim_range(ctx).unwrap(), Some([0.25, 0.75]));

        // Constructor admission also rejects a carrier beyond the inline bound.
        assert_eq!(
            placed_pcurve(crate::geometry::MAX_GEOMETRY_NESTING, trimmed),
            Err("PlacedPcurve.basis nests past the admitted inline basis depth")
        );
    });
}

#[test]
fn pcurve_geometry_trim_range_preserves_session_depth_refusals() {
    let geometry = placed_pcurve(2, nurbs_pcurve_leaf()).unwrap();
    crate::test_support::depth::assert_session_depth_refusals("pcurve trim range nesting", |ctx| {
        geometry.trim_range(ctx)
    });
}
