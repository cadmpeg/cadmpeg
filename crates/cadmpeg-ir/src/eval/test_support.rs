// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeContext, DecodePolicy};

use super::admission::EvaluationAdmission;
use super::{
    model_surface_jet, EvaluationFailure, SurfaceJet, SurfaceOrder, SurfaceSecondPartials,
};
use crate::math::Point3;
use crate::scalar::{FinitePoint3, FiniteVector3};

pub(in crate::eval) fn model_surface_second_partials_by_id(
    admission: EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'_>,
    surface: &crate::ids::SurfaceId,
    u: f64,
    v: f64,
) -> Result<SurfaceSecondPartials<FinitePoint3, FiniteVector3>, EvaluationFailure<Point3>> {
    admission.within_model(|admission| {
        model_surface_jet::<false>(admission, index, surface, u, v, SurfaceOrder::Second, None)
            .and_then(SurfaceJet::second_partials)
    })
}

pub(in crate::eval) fn high_degree_plane() -> crate::geometry::nurbs::NurbsSurface {
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    let axis = || {
        let mut knots = vec![0.0; 17];
        knots.extend([1.0; 17]);
        NurbsSurfaceAxis::new(16, knots, false)
    };
    let poles = (0..=16)
        .map(|u| {
            (0..=16)
                .map(|v| Point3::new(f64::from(u) / 16.0, f64::from(v) / 16.0, 0.0))
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(axis(), axis(), NurbsSurfaceLanes::new(poles, None), false)
        .expect("degree-16 plane")
}

pub(in crate::eval) fn with_policy<T>(
    policy: DecodePolicy,
    run: impl FnOnce(&DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(&[], &policy, run)
}
