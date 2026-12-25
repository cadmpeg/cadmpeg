// SPDX-License-Identifier: Apache-2.0

use super::*;

const SMALL_PARAMETER_DOMAIN: f64 = 1e-12;
use cadmpeg_ir::math::Point3;

#[test]
fn numerical_0922_inverse_keeps_both_branches() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    for d in [1., SMALL_PARAMETER_DOMAIN] {
        let n = NurbsCurve::from_lanes(
            1,
            vec![0., 0., 0.5 * d, d, d],
            vec![
                Point3::new(-1., 0., 0.),
                Point3::new(1., 0., 0.),
                Point3::new(-1., 0., 0.),
            ],
            None,
            false,
        )
        .expect("valid folded degree-one curve");
        let g = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(n));
        let result =
            nonperiodic_nurbs_edge_parameters(&evaluation_ctx, &g, [[0., 0., 0.], [1., 0., 0.]])
                .expect("compute the parameters of the edge");
        println!("Creo folded segment domain {d:e}: {result:?}");
        assert_eq!(result, None);
    }
}

#[test]
fn numerical_audit_full_edge_survives_small_knot_domain() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    for d in [1., 1e-14] {
        let c = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                vec![0., 0., d, d],
                vec![Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)],
                None,
                false,
            )
            .expect("valid degree-one carrier"),
        ));
        assert_eq!(
            nonperiodic_nurbs_edge_parameters(&evaluation_ctx, &c, [[0., 0., 0.], [1., 0., 0.]])
                .expect("find the nonperiodic NURBS edge parameter range"),
            Some([0., d].map(|end| FiniteReal::new(end).expect("finite domain")))
        );
    }
}
