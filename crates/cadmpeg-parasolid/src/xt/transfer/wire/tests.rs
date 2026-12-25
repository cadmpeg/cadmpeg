// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the ring edges of a wire body.

use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;

use super::whole_curve;
use crate::test_support::with_decode_context;

/// The first knot is where the curve starts (`parasolid.md` §5.3).
#[test]
fn a_ring_edge_on_a_closed_b_curve_starts_at_its_first_knot() {
    let curve = CurveId::mint("test:model:entity#synthetic:curve").expect("identity grammar");
    let start = Point3::new(1.0, 2.0, 0.0);
    let triangle = NurbsCurve::from_lanes(
        1,
        vec![3.0, 3.0, 4.0, 5.0, 6.0, 6.0],
        vec![
            start,
            Point3::new(4.0, 2.0, 0.0),
            Point3::new(4.0, 6.0, 0.0),
            start,
        ],
        None,
        false,
    )
    .expect("valid closed test curve");
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(triangle));
    let whole = |limits| {
        with_decode_context(|ctx| whole_curve(ctx, &curve, &geometry, limits))
            .expect("evaluation stays within the limits")
    };
    assert!(whole(Some([3.0, 5.0])).is_none());
    assert_eq!(whole(Some([6.0, 3.0])), whole(None));
    let (carrier, position) = whole(None).expect("the curve closes");
    let range = carrier
        .param_range()
        .map(cadmpeg_ir::units::FiniteVector::get);
    assert_eq!(range, Some([3.0, 6.0]));
    assert_eq!(position.get(), start);
}
