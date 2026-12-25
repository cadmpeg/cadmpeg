// SPDX-License-Identifier: Apache-2.0

use super::{pcurve_geometry, PcurveGeometryError};
use crate::brep::TextCurve2d;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;

#[test]
fn pcurve_nested_basis_refuses_at_depth_limit() {
    let curve = TextCurve2d::Offset {
        distance: FiniteReal::ONE,
        basis: crate::brep::NestedCurve2d::try_new(TextCurve2d::Line {
            origin: cadmpeg_ir::units::FinitePoint2::ZERO,
            direction: cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                1.0, 0.0,
            ))
            .expect("finite direction"),
        })
        .expect("one nested basis"),
    };
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("empty root");
    assert!(matches!(pcurve_geometry(&ctx, &curve),
        Err(PcurveGeometryError::Resource(CodecError::ResourceLimit(refusal)))
            if refusal.operation == "FreeCAD pcurve geometry nesting"));
}
