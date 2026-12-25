// SPDX-License-Identifier: Apache-2.0
//! The carriers that an XT record states, and what the record of a
//! construction with no solved cache names.
//!
//! The transmit writer plans its records from these forms, and the carrier
//! reduction leaves out the topology on a carrier that has none.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    surface_curves::SurfaceCurveFamily, CurveGeometry, OffsetAsm, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};

/// Why no `CONE` record states a cone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoConeRecord {
    /// The cone is elliptical.
    Elliptical,
    /// The half-angle is not acute and positive.
    HalfAngle,
}

impl NoConeRecord {
    /// The reason for `cone`, `None` where a record states it.
    #[must_use]
    pub fn of(cone: &ConeSurface) -> Option<Self> {
        let half_angle = cone.half_angle().get();
        if cone.ratio().get() != 1.0 {
            Some(Self::Elliptical)
        } else if !(half_angle > 0.0 && half_angle < std::f64::consts::FRAC_PI_2) {
            Some(Self::HalfAngle)
        } else {
            None
        }
    }
}

/// Whether a record states `geometry` where another record names it. A MESH
/// carries a face alone.
pub(super) fn surface_has_record(geometry: &SolvedSurfaceGeometry) -> bool {
    match geometry {
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_)
        | SolvedSurfaceGeometry::Nurbs(_) => true,
        SolvedSurfaceGeometry::Cone(cone) => NoConeRecord::of(cone).is_none(),
        SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => false,
    }
}

/// Whether a record states `geometry`.
pub(super) const fn curve_has_record(geometry: &SolvedCurveGeometry) -> bool {
    matches!(
        geometry,
        SolvedCurveGeometry::Line(_)
            | SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Nurbs(_)
            | SolvedCurveGeometry::Polyline(_)
    )
}

/// A surface or a curve, by identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CarrierId<'a> {
    /// A surface.
    Surface(&'a SurfaceId),
    /// A curve.
    Curve(&'a CurveId),
}

impl<'a> CarrierId<'a> {
    /// The identity.
    #[must_use]
    pub fn as_str(self) -> &'a str {
        match self {
            Self::Surface(id) => id.as_str(),
            Self::Curve(id) => id.as_str(),
        }
    }
}

/// The carriers that the records of the carriers with no solved cache name.
///
/// A carrier with a solved cache is written as that cache and names nothing.
/// Neither does a construction that no record states.
pub struct NamedCarriers<'a>(BTreeMap<CarrierId<'a>, Vec<CarrierId<'a>>>);

impl<'a> NamedCarriers<'a> {
    /// The named carriers of `model`.
    #[must_use]
    pub fn new(model: &'a Topology) -> Self {
        let surfaces: BTreeMap<_, _> = model
            .procedural_surfaces
            .iter()
            .map(|procedural| (&procedural.id, procedural.definition()))
            .collect();
        let curves: BTreeMap<_, _> = model
            .procedural_curves
            .iter()
            .map(|procedural| (&procedural.id, procedural.definition()))
            .collect();
        let of_surfaces = model.surfaces.iter().filter_map(|surface| {
            let SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } = &surface.geometry
            else {
                return None;
            };
            let record = SurfaceRecord::of(surfaces.get(construction)?).ok()?;
            Some((CarrierId::Surface(&surface.id), record.names().collect()))
        });
        let of_curves = model.curves.iter().filter_map(|curve| {
            let CurveGeometry::Procedural {
                construction,
                cache: None,
            } = &curve.geometry
            else {
                return None;
            };
            let record = SurfaceCurveRecord::of(curves.get(construction)?)?;
            let names = vec![CarrierId::Surface(record.surface)];
            Some((CarrierId::Curve(&curve.id), names))
        });
        Self(of_surfaces.chain(of_curves).collect())
    }

    /// Adds to `carriers` what they name, and what that names.
    pub fn extend(&self, carriers: &mut BTreeSet<CarrierId<'a>>) {
        let mut pending: Vec<_> = carriers.iter().copied().collect();
        while let Some(carrier) = pending.pop() {
            for &named in self.0.get(&carrier).into_iter().flatten() {
                if carriers.insert(named) {
                    pending.push(named);
                }
            }
        }
    }
}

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

    /// The surfaces and curves that the record names.
    pub(super) fn names(&self) -> impl Iterator<Item = CarrierId<'a>> {
        use CarrierId::{Curve, Surface};
        match *self {
            Self::Blend {
                supports: [first, second],
                spine,
                ..
            } => [
                Some(Surface(&first.surface)),
                Some(Surface(&second.surface)),
                Some(Curve(spine)),
            ],
            Self::Swept(sweep) => [Some(Curve(sweep.directrix())), None, None],
            Self::Spun(revolution) => [Some(Curve(revolution.directrix())), None, None],
            Self::Offset(offset) => [Some(Surface(offset.support())), None, None],
        }
        .into_iter()
        .flatten()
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
