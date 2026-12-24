// SPDX-License-Identifier: Apache-2.0
//! The XT records that state a construction with no solved cache.
//!
//! The transmit writer plans its records from these forms, and the carrier
//! reduction leaves out the topology on a construction that has none.

use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    surface_curves::SurfaceCurveFamily, OffsetAsm,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};

/// The record that states a surface construction.
pub(super) enum SurfaceRecord<'a> {
    /// A `BLEND_SURF`: a rolling ball of constant radius and circular
    /// cross-section on two supports about a spine.
    Blend {
        supports: [&'a BlendSupport; 2],
        spine: &'a CurveId,
        signed_radius: f64,
    },
    /// A `SWEPT_SURF`.
    Swept(&'a LinearSweepSurfaceConstruction),
    /// A `SPUN_SURF`.
    Spun(&'a AxisRevolutionSurfaceConstruction),
    /// An `OFFSET_SURF`. It offsets along the support's sense-oriented normal
    /// with the support's parameterization.
    Offset(&'a OffsetSurfaceConstruction),
}

/// Why no record states a surface construction.
pub(super) enum NoRecord {
    /// XT has no record family for the construction kind.
    Kind,
    /// The record family `record` has no field for a part of the construction.
    Form {
        record: &'static str,
        reason: &'static str,
    },
}

impl<'a> SurfaceRecord<'a> {
    pub(super) fn of(definition: &'a ProceduralSurfaceDefinition) -> Result<Self, NoRecord> {
        match definition {
            ProceduralSurfaceDefinition::Blend(blend) => {
                let refuse = |reason| NoRecord::Form {
                    record: "BLEND_SURF",
                    reason,
                };
                let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
                    return Err(refuse("the radius law is not constant"));
                };
                if *blend.cross_section() != BlendCrossSection::Circular {
                    return Err(refuse("the cross-section is not circular"));
                }
                let [Some(first), Some(second)] = blend.supports() else {
                    return Err(refuse("the model states no surface for a support"));
                };
                Ok(Self::Blend {
                    supports: [first, second],
                    spine: blend
                        .spine()
                        .as_ref()
                        .ok_or_else(|| refuse("the model states no spine"))?,
                    signed_radius: signed_radius.get(),
                })
            }
            ProceduralSurfaceDefinition::LinearSweep(sweep) => Ok(Self::Swept(sweep)),
            ProceduralSurfaceDefinition::AxisRevolution(revolution) => Ok(Self::Spun(revolution)),
            ProceduralSurfaceDefinition::Offset(offset) => {
                let refuse = |reason| NoRecord::Form {
                    record: "OFFSET_SURF",
                    reason,
                };
                match offset.asm() {
                    None => Ok(Self::Offset(offset)),
                    Some(OffsetAsm::Legacy { .. }) => {
                        Err(refuse("the construction states a parameter sense"))
                    }
                    Some(OffsetAsm::Revision { .. }) => {
                        Err(refuse("the construction states an extension form"))
                    }
                }
            }
            _ => Err(NoRecord::Kind),
        }
    }
}

/// The `SP_CURVE` that states a parametric surface-curve construction: a
/// B-spline parameter-space curve on one support.
///
/// The shared decoder reads an edge `SP_CURVE` back as a parametric surface
/// curve over the full knot range of that B-spline, so the record states a
/// construction whose second side is empty and whose first side states no
/// explicit interval.
pub(super) struct SurfaceCurveRecord<'a> {
    pub(super) surface: &'a SurfaceId,
    pub(super) pcurve: &'a PcurveGeometry,
    /// The full knot range of `pcurve`.
    pub(super) interval: [f64; 2],
    /// The interval of the construction.
    pub(super) range: [f64; 2],
}

impl<'a> SurfaceCurveRecord<'a> {
    pub(super) fn of(definition: &'a ProceduralCurveDefinition) -> Option<Self> {
        let ProceduralCurveDefinition::SurfaceCurve {
            family:
                SurfaceCurveFamily::Parametric {
                    context,
                    tail: None,
                },
            ..
        } = definition
        else {
            return None;
        };
        let [side, other] = context.sides();
        if other.surface.is_some() || other.pcurve.is_some() {
            return None;
        }
        let pcurve = side.pcurve.as_ref()?;
        if pcurve.parameter_range.is_some() {
            return None;
        }
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            return None;
        };
        let knots = nurbs.knots().as_slice();
        Some(Self {
            surface: side.surface.as_ref()?,
            pcurve: &pcurve.geometry,
            interval: [*knots.first()?, *knots.last()?],
            range: context.parameter_range().endpoints(),
        })
    }
}
