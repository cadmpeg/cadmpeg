// SPDX-License-Identifier: Apache-2.0
//! The span-pruned curve inversion agrees with the unpruned one.

use crate::xt::emitted::project::*;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;

fn wavy_curve(weights: Option<Vec<f64>>) -> NurbsCurve {
    let poles = (0..7_u32)
        .map(|index| {
            let t = f64::from(index);
            Point3::new(10.0 * t, 15.0 * (1.3 * t).sin(), 4.0 * (0.7 * t).cos())
        })
        .collect();
    NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0],
        poles,
        weights,
        false,
    )
    .expect("valid test NURBS curve")
}

/// The outcome as a variant tag and the bits of any parameter.
fn outcome(resolution: &InverseResolution<f64>) -> (u8, u64) {
    match *resolution {
        InverseResolution::NoMatch => (0, 0),
        InverseResolution::Unique(parameter) => (1, parameter.to_bits()),
        InverseResolution::Ambiguous => (2, 0),
    }
}

fn targets(curve: &NurbsCurve) -> Vec<Point3> {
    let mut targets = Vec::new();
    for step in 0..=16_u32 {
        let t = 4.0 * f64::from(step) / 16.0;
        let on_curve = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            curve,
            t,
        )
        .expect("curve point")
        .get();
        targets.push(on_curve);
        targets.push(Point3::new(on_curve.x + 0.3, on_curve.y, on_curve.z));
        targets.push(Point3::new(on_curve.x, on_curve.y + 5.0, on_curve.z - 2.0));
    }
    targets.push(Point3::new(1.0e3, -2.0e3, 5.0e2));
    targets
}

#[test]
fn span_pruning_keeps_every_inverse_result() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test context");
    for weights in [None, Some(vec![1.0, 0.6, 2.0, 1.5, 0.8, 1.2, 1.0])] {
        let curve = wavy_curve(weights);
        let mut unique = 0_usize;
        for target in targets(&curve) {
            let pruned =
                outcome(&nurbs_parameter_at_point_with(&ctx, &curve, target, true).unwrap());
            let full =
                outcome(&nurbs_parameter_at_point_with(&ctx, &curve, target, false).unwrap());
            assert_eq!(pruned, full, "{target:?}");
            unique += usize::from(pruned.0 == 1);
        }
        assert!(unique > 0);
    }
}
