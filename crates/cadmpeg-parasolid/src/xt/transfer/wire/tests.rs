// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the transfer of wire bodies.

use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;

use super::{attach_wire_topology, whole_curve, StreamWire};
use crate::test_support::with_decode_context;
use crate::xt::identity::{ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles};
use crate::xt::issue::XtLoss;
use crate::xt::policy::ParasolidProjectionPolicy;

#[test]
fn a_stream_that_transfers_no_wire_reports_what_it_drops() {
    let mut ir = CadIr::empty();
    let identity = ParasolidIdentityProfile::new("test");
    let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
    let losses = attach_wire_topology(
        &mut ir,
        &mut AnnotationBuilder::new(),
        (profiles, &ParasolidProjectionPolicy::new(profiles)),
        &[(
            StreamHandle::new(cadmpeg_ir::stream_name!("test:container")),
            StreamWire {
                ordinal: 0,
                bodies: Vec::new(),
                dropped_bodies: 1,
                dropped_edges: 2,
                dropped_vertices: 0,
            },
        )],
    )
    .expect("the wires attach");
    assert_eq!(losses.len(), 1);
    assert!(matches!(
        losses[0],
        XtLoss::WireTopologyNotTransferred {
            stream: 0,
            bodies: 1,
            edges: 2,
            vertices: 0,
        }
    ));
    assert!(ir.geometry.bodies.is_empty());
}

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
