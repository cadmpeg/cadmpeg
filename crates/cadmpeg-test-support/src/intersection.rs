// SPDX-License-Identifier: Apache-2.0
//! An intersection construction whose first support states or lacks its surface
//! and its pcurve.

use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::ProceduralCurve;
use cadmpeg_ir::ids::{ProceduralCurveId, SurfaceId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::CadIr;

/// A document that holds one intersection construction. The second support
/// states nothing.
///
/// # Panics
///
/// Panics when the fixture is not admitted.
#[must_use]
pub fn unbound_support(surface_present: bool, pcurve_present: bool) -> CadIr {
    let pcurve = SupportPcurve::from(PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)],
            None,
            false,
        )
        .unwrap(),
    });
    let context = IntcurveSupportContext::try_new(
        [
            IntcurveSupportSide {
                surface: surface_present.then(|| SurfaceId::mint("test:model:surface#0").unwrap()),
                pcurve: pcurve_present.then_some(pcurve),
            },
            IntcurveSupportSide {
                surface: None,
                pcurve: None,
            },
        ],
        [0.0, 1.0],
        std::array::from_fn(|_| Vec::new()),
    )
    .unwrap();
    let mut ir = CadIr::empty();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        ProceduralCurveId::mint("test:model:construction#0").unwrap(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: None,
        },
    ));
    ir
}
