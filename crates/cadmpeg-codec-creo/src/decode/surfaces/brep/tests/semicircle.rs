// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::topology::IncreasingParameterInterval;

use crate::test_support::circle_curve;
use crate::topology::{HalfEdgeId, Side};

fn unit_circle_curve(id: u32, range: Option<[f64; 2]>) -> Curve {
    Curve {
        parameter_range: range.map(|range| {
            IncreasingParameterInterval::new(range).expect("increasing parameter range")
        }),
        ..circle_curve(id, [0.0, 0.0, 0.0], 1.0, [1.0, 0.0, 0.0])
    }
}

/// The curves of a loop of the bare circle 10 and the half circle 11, and the
/// ranges found for the bare one, whose ends are the vertices `ends`.
fn complementary_ranges(ends: [u32; 2]) -> (CadIr, Vec<(u32, IncreasingParameterInterval)>) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.topology.loops.push(crate::test_support::closed_loop(
        std::num::NonZeroU32::new(5),
        vec![
            HalfEdgeId {
                curve_id: 10,
                side: Side::Zero,
            },
            HalfEdgeId {
                curve_id: 11,
                side: Side::Zero,
            },
        ],
    ));
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(unit_circle_curve(10, None));
    ir.geometry
        .curves
        .push(unit_circle_curve(11, Some([0.0, std::f64::consts::PI])));
    let model_curves = crate::uniqueness::NumberedIdentityPositions::new(
        ir.geometry.curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let solved_vertices = BTreeMap::from([
        (1, [-1.0, 0.0, 0.0]),
        (2, [1.0, 0.0, 0.0]),
        (3, [-diagonal, -diagonal, 0.0]),
        (4, [diagonal, -diagonal, 0.0]),
    ]);
    let edge_vertices = BTreeMap::from([(10, ends), (11, [2, 1])]);
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();

    let revolution_ranges = crate::decode::with_service_context(|ctx| {
        super::super::resolve_complementary_semicircle_ranges(
            ctx,
            &scan,
            &mut ir,
            &model_curves,
            &solved_vertices,
            &edge_vertices,
            &mut source_carriers,
        )
    })
    .expect("resolve complementary semicircle");
    (ir, revolution_ranges)
}

#[test]
fn a_half_circle_with_other_ends_does_not_bound_the_bare_circle() {
    let (ir, ranges) = complementary_ranges([3, 4]);
    assert!(ranges.is_empty());
    assert_eq!(ir.geometry.curves[0].parameter_range, None);
}

#[test]
fn complementary_semicircle_range_is_proved_from_partner() {
    let (ir, revolution_ranges) = complementary_ranges([1, 2]);

    let range = ir.geometry.curves[0]
        .parameter_range
        .expect("resolved semicircle range");
    assert!((range.endpoints()[0] - std::f64::consts::PI).abs() < 1.0e-9);
    assert!((range.endpoints()[1] - std::f64::consts::TAU).abs() < 1.0e-9);
    assert_eq!(revolution_ranges.as_slice(), &[(10, range)]);
    assert!(ir.geometry.curves[1]
        .parameter_range
        .is_some_and(|partner| partner.endpoints() == [0.0, std::f64::consts::PI]));
}
