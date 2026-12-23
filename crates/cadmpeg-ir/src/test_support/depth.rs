// SPDX-License-Identifier: Apache-2.0
//! The depth a walk over nested carriers admits and refuses.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;

use crate::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PlacedPcurve};
use crate::math::Point2;
use crate::transform::Transform2;

/// Asserts that `walk` refuses, as `operation`, a depth cap of zero and of two
/// with and without a frame the caller holds, and that the session keeps each
/// refusal.
#[track_caller]
pub(crate) fn assert_session_depth_refusals<T: std::fmt::Debug>(
    operation: &str,
    walk: impl Fn(&DecodeContext<'_>) -> Result<T, cadmpeg_core::decode::ResourceLimit>,
) {
    for (cap, held_frame) in [(0, false), (2, false), (2, true)] {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = cap;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let guard = held_frame.then(|| ctx.enter_nested_limit("caller frame").unwrap());
        let limit = walk(&ctx).unwrap_err();
        assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        assert_eq!(limit.limit, cap);
        assert_eq!(limit.used, cap);
        assert_eq!(limit.additional, 1);
        assert_eq!(limit.operation, operation);
        drop(guard);
        assert!(
            matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(original)) if original == limit)
        );
    }
}

/// Runs `walk` under a decode whose recursion ceiling admits the deepest
/// carrier nesting.
pub(crate) fn under_admitted_nesting(walk: impl FnOnce(&DecodeContext<'_>)) {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth =
        cadmpeg_core::decode::u64_from_index(crate::geometry::MAX_GEOMETRY_NESTING + 1);
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    walk(&ctx);
}

/// The degree-one spline pcurve from (0, 0) to (1, 1) over `[0, 1]`.
pub(crate) fn nurbs_pcurve_leaf() -> PcurveGeometry {
    PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)],
            None,
            false,
        )
        .unwrap(),
    }
}

/// `leaf` under `placements` identity placements.
pub(crate) fn placed_pcurve(
    placements: usize,
    leaf: PcurveGeometry,
) -> Result<PcurveGeometry, &'static str> {
    let mut geometry = leaf;
    for _ in 0..placements {
        geometry = PcurveGeometry::Transformed(PlacedPcurve::try_new(
            Box::new(geometry),
            Transform2::identity(),
        )?);
    }
    Ok(geometry)
}
