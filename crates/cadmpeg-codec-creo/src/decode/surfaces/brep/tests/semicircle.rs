// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::IncreasingParameterInterval;

use crate::topology::{HalfEdgeId, Side};

fn circle_curve(id: u32, range: Option<[f64; 2]>) -> Curve {
    Curve {
        id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("curve id"),
        parameter_range: range.map(|range| {
            IncreasingParameterInterval::new(range).expect("increasing parameter range")
        }),
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("unit circle"),
        )),
    }
}

#[test]
fn complementary_semicircle_range_is_proved_from_partner() {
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
    ir.geometry.curves.push(circle_curve(10, None));
    ir.geometry
        .curves
        .push(circle_curve(11, Some([0.0, std::f64::consts::PI])));
    let model_curves = crate::decode::uniqueness::NumberedIdentityPositions::new(
        ir.geometry.curves.iter().map(|curve| curve.id.as_str()),
        "creo:visibgeom:curve#",
    );
    let solved_vertices = BTreeMap::from([(1, [-1.0, 0.0, 0.0]), (2, [1.0, 0.0, 0.0])]);
    let edge_vertices = BTreeMap::from([(10, [1, 2])]);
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
