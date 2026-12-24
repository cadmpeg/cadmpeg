// SPDX-License-Identifier: Apache-2.0
//! Carrier charts selected by the owned face and loop records.

use std::borrow::Cow;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{NonZeroLength, PositiveLength};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

use crate::families::a5a8::records::A5FreeformCurve;
use crate::families::b2::records::{
    b2_plane_carriers_from_records, b2_plane_geometry, b2_sphere_geometry, b2_torus_geometry,
    cylinder_range_origin, B2Cone, B2Sphere, B2Torus,
};
use crate::layout::{
    sheet_plane_explicit_v_a0_payload as explicit_v_a0,
    sheet_plane_implicit_v_payload as implicit_v_a0,
};
use crate::wire::bytes::{allocation_reference, AllocationReference};
use crate::wire::records::ConsolidatedRecord;

use super::super::rolling_ball_patch::fit_rectangular_patch;
use super::ruled::Ruled;
use super::{near, surface_fit, SheetSurfaceFit};

// resource-cap: MAX_ROLLING_EXTENSION_MM = N
const MAX_ROLLING_EXTENSION_MM: f64 = 0.005;

pub(super) const SPHERE_BRIDGE_RADIUS_RELATIVE_TOLERANCE: f64 = 1.0e-5;

pub(super) enum Carrier<'a> {
    RollingBall(&'a ProceduralSurfaceDefinition, f64),
    OwnedRollingBall {
        definition: Box<Cow<'a, ProceduralSurfaceDefinition>>,
        chart_end: f64,
        native_v_upper: Option<f64>,
        variable_radius: bool,
        result_bounds: Option<[[f64; 2]; 2]>,
        max_rail_shift_mm: f64,
    },
    Cylinder(SpatialCylinder),
    Cone(B2Cone, bool),
    Torus(B2Torus, bool),
    Sphere(B2Sphere),
    RevolvedSphere(RevolvedSphere),
    Plane(SpatialPlane),
    Tensor(&'a NurbsSurface),
    CachedTensor(&'a NurbsSurface),
    OwnedTensor(Box<NurbsSurface>),
    Extrusion(Box<NurbsSurface>),
    /// A profile about an axis. `turn` states the angle over the native V.
    Revolution {
        surface: Box<NurbsSurface>,
        turn: RationalArc,
        /// Whether the profile is a fit.
        fitted: bool,
    },
    OffsetTensor(&'a NurbsSurface, [[f64; 2]; 2], f64),
    Ruled(Ruled),
}

impl Carrier<'_> {
    pub(super) fn has_cropped_rolling_result(&self) -> bool {
        matches!(self, Self::OwnedRollingBall { result_bounds: Some([_, [lo, _]]), .. } if *lo != 0.0)
    }

    pub(super) fn rolling_ball_at_radius(
        jet: A5FreeformCurve,
        radius: f64,
        chart_end: f64,
    ) -> Option<Self> {
        let native_v_upper = jet.extended_v_end;
        let (definition, max_rail_shift_mm) = jet.definition_at_radius(radius)?;
        Some(Self::OwnedRollingBall {
            definition: Box::new(Cow::Owned(definition)),
            chart_end,
            native_v_upper,
            variable_radius: false,
            result_bounds: None,
            max_rail_shift_mm,
        })
    }

    pub(super) fn with_result_bounds(mut self, bounds: [[f64; 2]; 2]) -> Self {
        if let Self::OwnedRollingBall { result_bounds, .. } = &mut self {
            *result_bounds = Some(bounds);
        }
        self
    }

    pub(super) fn extended_rolling_ball(jet: &A5FreeformCurve) -> Option<Self> {
        let upper = jet.extended_v_end?;
        let first = &jet.sites.first()?.site;
        let radius = first.limit1.distance(first.center.get());
        let chart_end = jet.chart_v_end;
        Self::rolling_ball_at_radius(jet.clone(), radius, chart_end).or_else(|| {
            Some(Self::OwnedRollingBall {
                definition: Box::new(Cow::Owned(jet.definition()?)),
                chart_end,
                native_v_upper: Some(upper),
                variable_radius: true,
                result_bounds: None,
                max_rail_shift_mm: 0.0,
            })
        })
    }

    pub(super) fn untransferred_plane_bounds(&self) -> Option<[[f64; 2]; 2]> {
        match self {
            Self::Plane(plane) => plane.bounds,
            _ => None,
        }
    }

    pub(super) fn bounds(&self) -> Option<[[f64; 2]; 2]> {
        match self {
            Self::RollingBall(..) | Self::OwnedRollingBall { .. } => {
                let (ProceduralSurfaceDefinition::RollingBallJet(jet), radius) =
                    self.rolling_definition()?
                else {
                    return None;
                };
                let upper = match self {
                    Self::OwnedRollingBall {
                        native_v_upper: Some(upper),
                        ..
                    } => *upper,
                    Self::OwnedRollingBall { chart_end, .. } => *chart_end,
                    _ => radius,
                };
                Some([
                    [
                        jet.stations().first()?.knot.get(),
                        jet.stations().last()?.knot.get(),
                    ],
                    [0.0, upper],
                ])
            }
            Self::Cylinder(cylinder) => Some(cylinder.bounds),
            Self::Cone(cone, _) => Some([
                cone.angular_domain
                    .endpoints()
                    .map(|u| u * cone.angular_scale.get()),
                [
                    -cone.reference_radius.get() / cone.half_angle.get().cos(),
                    f64::INFINITY,
                ],
            ]),
            Self::Torus(torus, _) => Some([
                torus
                    .major_angular_domain
                    .endpoints()
                    .map(|u| u * torus.major_scale.get()),
                torus
                    .minor_angular_domain
                    .endpoints()
                    .map(|v| v * torus.minor_scale.get()),
            ]),
            Self::Plane(_) => Some([[f64::NEG_INFINITY, f64::INFINITY]; 2]),
            Self::Sphere(sphere) => Some([
                sphere
                    .azimuth_range
                    .endpoints()
                    .map(|u| u * sphere.construction_radius.get()),
                sphere
                    .latitude_range
                    .endpoints()
                    .map(|v| v * sphere.construction_radius.get()),
            ]),
            Self::RevolvedSphere(sphere) => Some(sphere.bounds),
            Self::OffsetTensor(_, bounds, _) => Some(*bounds),
            Self::Ruled(ruled) => Some(ruled.bounds),
            Self::Tensor(surface) | Self::CachedTensor(surface) => tensor_bounds(surface),
            Self::OwnedTensor(surface)
            | Self::Extrusion(surface)
            | Self::Revolution { surface, .. } => tensor_bounds(surface),
        }
    }

    fn rolling_definition(&self) -> Option<(&ProceduralSurfaceDefinition, f64)> {
        match self {
            Self::RollingBall(definition, end) => Some((definition, *end)),
            Self::OwnedRollingBall {
                definition,
                chart_end,
                ..
            } => Some((definition, *chart_end)),
            _ => None,
        }
    }

    pub(super) fn scale(&self) -> [f64; 2] {
        match self {
            Self::RollingBall(_, chart_end) | Self::OwnedRollingBall { chart_end, .. } => {
                [1.0, chart_end.recip()]
            }
            Self::Cylinder(cylinder) => [cylinder.angle_scale, 1.0],
            Self::Cone(cone, _) => [
                cone.angular_scale.get().recip(),
                cone.half_angle.get().sin(),
            ],
            Self::Torus(torus, _) => [
                torus.major_scale.get().recip(),
                torus.minor_scale.get().recip(),
            ],
            Self::Sphere(sphere) => [sphere.construction_radius.get().recip(); 2],
            Self::RevolvedSphere(sphere) => [sphere.radius.recip(), sphere.angular_scale.recip()],
            Self::Plane(_)
            | Self::Tensor(_)
            | Self::CachedTensor(..)
            | Self::OwnedTensor(_)
            | Self::OffsetTensor(..)
            | Self::Extrusion(_)
            | Self::Revolution { .. }
            | Self::Ruled(_) => [1.0, 1.0],
        }
    }

    pub(super) fn surface_fit(&self) -> Option<SheetSurfaceFit> {
        match self {
            Self::RollingBall(..) => Some(SheetSurfaceFit::RollingBall {
                max_rail_shift_mm: 0.0,
            }),
            Self::OwnedRollingBall {
                max_rail_shift_mm, ..
            } => Some(SheetSurfaceFit::RollingBall {
                max_rail_shift_mm: *max_rail_shift_mm,
            }),
            Self::OffsetTensor(..) => Some(SheetSurfaceFit::Offset),
            Self::Ruled(..) => Some(SheetSurfaceFit::Ruled),
            Self::Extrusion(..) | Self::Revolution { fitted: true, .. } => {
                Some(SheetSurfaceFit::Extrusion)
            }
            _ => None,
        }
    }

    pub(super) fn roster_sense_inferred(&self) -> bool {
        matches!(
            self,
            Self::OffsetTensor(..)
                | Self::Ruled(_)
                | Self::Extrusion(_)
                | Self::Revolution { fitted: true, .. }
        )
    }

    pub(super) fn reversed(&self) -> bool {
        matches!(
            self,
            Self::Cone(_, true)
                | Self::Torus(_, true)
                | Self::RevolvedSphere(RevolvedSphere { reversed: true, .. })
        )
    }

    pub(super) fn point(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        if let Self::RevolvedSphere(sphere) = self {
            let az = v / sphere.angular_scale;
            let lat = if sphere.reversed {
                u / sphere.radius - std::f64::consts::FRAC_PI_2
            } else {
                std::f64::consts::FRAC_PI_2 - u / sphere.radius
            };
            return [az, lat];
        }
        if let Self::Revolution { turn, .. } = self {
            return [u, turn.parameter_from_even(v)];
        }
        let [su, sv] = self.scale();
        let u = if self.reversed() { -u } else { u };
        let origin_v = match self {
            Self::Cone(cone, _) => cone.slant_range.lower(),
            _ => 0.0,
        };
        [u * su, (v - origin_v) * sv]
    }

    pub(super) fn evaluate(&self, [u, v]: [f64; 2]) -> Option<Point3> {
        let admission = EvaluationAdmission::Standard;
        match self {
            Self::RollingBall(..) | Self::OwnedRollingBall { .. } => {
                let (definition, _) = self.rolling_definition()?;
                let end = self.extended_rolling_span().unwrap_or(1.0);
                let point = if matches!(
                    self,
                    Self::OwnedRollingBall {
                        variable_radius: true,
                        ..
                    }
                ) {
                    eval::variable_rolling_ball_jet_point_on_span(definition, u, v, end)
                } else {
                    eval::rolling_ball_jet_point_on_span(definition, u, v, end)
                };
                point.ok().map(FinitePoint3::get)
            }
            Self::Ruled(ruled) => ruled.point(u, v),
            Self::OffsetTensor(surface, _, distance) => {
                surface_fit::offset_point(surface, *distance, u, v)
            }
            Self::OwnedTensor(surface)
            | Self::Extrusion(surface)
            | Self::Revolution { surface, .. } => {
                eval::decode::nurbs_surface_point(admission, surface, u, v)
                    .ok()
                    .map(FinitePoint3::get)
            }
            Self::CachedTensor(surface) | Self::Tensor(surface) => {
                eval::decode::nurbs_surface_point(admission, surface, u, v)
                    .ok()
                    .map(FinitePoint3::get)
            }
            _ => {
                let geometry = self.solved([[u, u], [v, v]], false)?;
                eval::decode::surface_point_solved(admission, &geometry, u, v)
                    .ok()
                    .map(FinitePoint3::get)
            }
        }
    }

    fn extended_rolling_span(&self) -> Option<f64> {
        match self {
            Self::OwnedRollingBall {
                native_v_upper: Some(upper),
                chart_end,
                ..
            } => Some(upper * chart_end.recip()),
            _ => None,
        }
    }

    pub(super) fn rolling_boundary_gap(&self, u: f64, v: f64) -> Option<f64> {
        let (definition, _) = self.rolling_definition()?;
        let [u, s] = self.point([u, v]);
        if let Some(end) = self.extended_rolling_span() {
            return (0.0..=end).contains(&s).then_some(0.0);
        }
        eval::rolling_ball_jet_boundary_gap(definition, u, s).ok()
    }

    pub(super) fn evaluate_rolling_extension(&self, u: f64, v: f64) -> Option<Point3> {
        let (definition, _) = self.rolling_definition()?;
        if self.extended_rolling_span().is_some() {
            return self.evaluate([u, v]);
        }
        eval::rolling_ball_jet_extended_point(definition, u, v, MAX_ROLLING_EXTENSION_MM)
            .ok()
            .map(FinitePoint3::get)
    }

    pub(super) fn solve_rolling_extension(
        &self,
        limits: [[f64; 2]; 2],
    ) -> Option<SolvedSurfaceGeometry> {
        let (ProceduralSurfaceDefinition::RollingBallJet(jet), _) = self.rolling_definition()?
        else {
            return None;
        };
        let surface = surface_fit::bounded(
            jet.stations().iter().map(|s| s.knot.get()),
            limits,
            |u, v| self.evaluate_rolling_extension(u, v),
        )?;
        Some(SolvedSurfaceGeometry::Nurbs(surface))
    }

    pub(super) fn solved(
        &self,
        limits: [[f64; 2]; 2],
        refine: bool,
    ) -> Option<SolvedSurfaceGeometry> {
        match self {
            Self::RollingBall(..) | Self::OwnedRollingBall { .. } => {
                let (definition, _) = self.rolling_definition()?;
                if self.extended_rolling_span().is_some() {
                    return self.solve_rolling_extension(limits);
                }
                let adaptive = || {
                    surface_fit::rolling(
                        definition,
                        false,
                        [limits[0], limits[1].map(|v| v.clamp(0.0, 1.0))],
                    )
                };
                let rectangular =
                    || fit_rectangular_patch(definition, limits[0]).map(|fit| fit.surface);
                let surface = if refine {
                    adaptive().or_else(rectangular)?
                } else {
                    rectangular().or_else(adaptive)?
                };
                Some(SolvedSurfaceGeometry::Nurbs(surface))
            }
            Self::Cylinder(cylinder) => Some(SolvedSurfaceGeometry::Cylinder(cylinder.surface)),
            Self::Cone(cone, _) => Some(SolvedSurfaceGeometry::Cone(cone.surface)),
            Self::Torus(torus, _) => match b2_torus_geometry(torus) {
                SurfaceGeometry::Solved(geometry) => Some(geometry),
                SurfaceGeometry::Procedural { .. } => None,
            },
            Self::Sphere(sphere) => match b2_sphere_geometry(sphere) {
                SurfaceGeometry::Solved(geometry) => Some(geometry),
                SurfaceGeometry::Procedural { .. } => None,
            },
            Self::RevolvedSphere(sphere) => Some(SolvedSurfaceGeometry::Sphere(sphere.surface)),
            Self::Plane(plane) => Some(SolvedSurfaceGeometry::Plane(plane.surface)),
            Self::Tensor(surface) => Some(SolvedSurfaceGeometry::Nurbs((*surface).clone())),
            Self::CachedTensor(surface) => Some(SolvedSurfaceGeometry::Nurbs((*surface).clone())),
            Self::OffsetTensor(surface, _, distance) => Some(SolvedSurfaceGeometry::Nurbs(
                surface_fit::offset(surface, *distance, limits)?,
            )),
            Self::Ruled(ruled) => Some(SolvedSurfaceGeometry::Nurbs(ruled.fit(limits)?)),
            Self::OwnedTensor(surface)
            | Self::Extrusion(surface)
            | Self::Revolution { surface, .. } => {
                Some(SolvedSurfaceGeometry::Nurbs((**surface).clone()))
            }
        }
    }
}

fn tensor_bounds(surface: &NurbsSurface) -> Option<[[f64; 2]; 2]> {
    let domain = |knots: &KnotVector, degree: u32, count: usize| {
        Some([
            *knots.get(usize::try_from(degree).ok()?)?,
            *knots.get(count)?,
        ])
    };
    Some([
        domain(surface.u_knots(), surface.u_degree(), surface.u_count())?,
        domain(surface.v_knots(), surface.v_degree(), surface.v_count())?,
    ])
}

pub(super) struct OffsetBridge {
    pub(super) result: AllocationReference,
    pub(super) support: AllocationReference,
    pub(super) distance: f64,
    pub(super) kind: u8,
    pub(super) bounds: [[f64; 2]; 2],
}

pub(super) fn offset_bridge(bytes: &[u8]) -> Option<OffsetBridge> {
    let mut at = 0;
    let result = allocation_reference(bytes, &mut at)?;
    let support = allocation_reference(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let distance = view.f64_le()?;
    let kind = if view.remaining() == 34 {
        u8::try_from(view.u16_le()?.checked_mul(4)?.checked_add(1)?).ok()?
    } else {
        view.u8()?
    };
    let mut range = || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
    let bounds = [range()?.endpoints(), range()?.endpoints()];
    (distance.is_finite() && view.is_empty()).then_some(OffsetBridge {
        result,
        support,
        distance,
        kind,
        bounds,
    })
}

pub(super) fn offset_cache(
    bytes: &[u8],
    bounds: [[f64; 2]; 2],
) -> Option<(AllocationReference, f64)> {
    let mut at = 0;
    let base = allocation_reference(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let distance = view.f64_le()?;
    let lower = [view.f64_le()?, view.f64_le()?];
    let upper = [view.f64_le()?, view.f64_le()?];
    for (axis, [lo, hi]) in bounds.into_iter().enumerate() {
        let cache = IncreasingParameterInterval::new([lower[axis], upper[axis]])?;
        if (lo < cache.lower() && !near(lo, cache.lower()))
            || (hi > cache.upper() && !near(hi, cache.upper()))
        {
            return None;
        }
    }
    (distance.is_finite() && view.remaining() == 0).then_some((base, distance))
}

pub(super) struct SpatialPlane {
    surface: PlaneSurface,
    pub(super) bounds: Option<[[f64; 2]; 2]>,
}

impl SpatialPlane {
    pub(super) fn from_record(data: &[u8], record: &ConsolidatedRecord) -> Option<Self> {
        let bytes = super::payload(data, record)?;
        if let Some(plane) = Self::read(bytes) {
            return Some(plane);
        }
        if let Some((surface, bounds)) =
            super::super::standard_carriers::decode_bitmask_plane_with_bounds(bytes)
        {
            return Some(Self { surface, bounds });
        }
        if let Some(plane) = Self::read_uncompressed(bytes) {
            return Some(plane);
        }
        let carrier = b2_plane_carriers_from_records(data, std::slice::from_ref(record)).pop()?;
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(surface)) =
            b2_plane_geometry(&carrier)?
        else {
            return None;
        };
        Some(Self {
            surface,
            bounds: None,
        })
    }

    /// Decode an uncompressed `0x27` plane payload: 24-byte origin, 1-byte
    /// zero-component mask + bounds flag (`0x40` bounded / `0xc0` unbounded),
    /// explicit axis components, and optional 32-byte UV chart bounds.
    pub(super) fn read_uncompressed(bytes: &[u8]) -> Option<Self> {
        let mut view = View::over_retained(bytes);
        let origin =
            FinitePoint3::new(Point3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?))?;
        let mask = view.u8()?;
        let bounds_flag = mask >> 6;
        if !matches!(bounds_flag, 1 | 3) {
            return None;
        }
        let mut direction = |offset: u32| {
            let mut component = |i: u32| {
                if mask & (1u8 << (offset + i)) != 0 {
                    Some(0.0)
                } else {
                    view.f64_le()
                }
            };
            UnitVector3::new(Vector3::new(component(0)?, component(1)?, component(2)?))
        };
        let u = direction(0)?;
        let v = direction(3)?;
        let bounds = if bounds_flag == 1 {
            let mut interval =
                || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
            Some([interval()?.endpoints(), interval()?.endpoints()])
        } else {
            None
        };
        if !view.is_empty() {
            return None;
        }
        Some(Self {
            surface: PlaneSurface::new(origin, OrthonormalFrame3::completing(u, v)?),
            bounds,
        })
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut view = View::over_retained(bytes);
        let layout = view.u8()?;
        let mask = view.u8()?;
        let frame = if layout == 0x08 {
            Some(view.u8()?)
        } else {
            None
        };
        let origin_x = view.f64_le()?;
        let compressed_origin = matches!((layout, mask), (0xb4, 0xd6 | 0xde));
        let origin_y = if compressed_origin {
            0.0
        } else {
            view.f64_le()?
        };
        let origin_z = if compressed_origin || (layout, mask) == (0xc4, 0x3c) {
            0.0
        } else {
            view.f64_le()?
        };
        let origin = FinitePoint3::new(Point3::new(origin_x, origin_y, origin_z))?;
        let mut direction = |mask: u8| {
            let omitted = mask & 0x70;
            let unit_component = mask & 0x08 != 0;
            if unit_component && omitted.count_ones() != 2 {
                return None;
            }
            let mut component = |bit: u8| {
                if omitted & bit != 0 {
                    Some(0.0)
                } else if unit_component {
                    Some(1.0)
                } else {
                    view.f64_le()
                }
            };
            UnitVector3::new(Vector3::new(
                component(0x10)?,
                component(0x20)?,
                component(0x40)?,
            ))
        };
        let (u, v) = match (layout, mask, frame) {
            (0x84, 0x00 | 0x10 | 0x20 | 0x40, None)
            | (0x94, 0x10 | 0x60 | 0x68, None)
            | (0xa4, 0x00 | 0x50 | 0x58, None)
            | (0xb4 | 0xe4, 0x50 | 0x58, None)
            | (0xc4, 0x30 | 0x38 | 0x3c, None)
            | (0xd4, 0x20 | 0x68 | 0xe8, None) => (
                direction(mask)?,
                direction((layout & 0x70) | ((mask & 0x80) >> 4))?,
            ),
            (0xd4, 0xa0, None) => {
                let v_mask = match bytes.len() {
                    implicit_v_a0::LEN => 0x58,
                    explicit_v_a0::LEN => 0x50,
                    _ => return None,
                };
                (direction(mask)?, direction(v_mask)?)
            }
            (0xb4, 0xd0, None) => {
                let y = view.f64_le()?;
                if y.abs() != 1.0 {
                    return None;
                }
                (
                    UnitVector3::new(Vector3::new(0.0, y, 0.0))?,
                    UnitVector3::Z_AXIS,
                )
            }
            (0xb4, 0xd6 | 0xde, None) => (direction(mask)?, UnitVector3::Z_AXIS),
            (0x08, 0, Some(0x18)) => (direction(0)?, direction(0)?),
            (0x08, 0, Some(0x19)) => (direction(0)?, direction(0x10)?),
            (0x08, 0, Some(0x1a)) => (direction(0)?, direction(0x20)?),
            (0x08, 0x40 | 0x50 | 0x58 | 0xd0 | 0xd8, Some(0x1b)) => {
                (direction(mask)?, direction(0x30 | ((mask & 0x80) >> 4))?)
            }
            (0x08, 0x68 | 0xe8, Some(0x1d)) => {
                (direction(mask)?, direction(0x50 | ((mask & 0x80) >> 4))?)
            }
            _ => return None,
        };
        let bounds = if frame.is_none() {
            let mut interval =
                || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
            Some([interval()?.endpoints(), interval()?.endpoints()])
        } else {
            None
        };
        if view.remaining() != 0 {
            return None;
        }
        Some(Self {
            surface: PlaneSurface::new(origin, OrthonormalFrame3::completing(u, v)?),
            bounds,
        })
    }
}

pub(super) fn carrier_bridge(bytes: &[u8]) -> Option<(AllocationReference, u8)> {
    if bytes.first() != Some(&0x81) {
        return None;
    }
    let mut at = 1;
    let carrier = allocation_reference(bytes, &mut at)?;
    let mut view = View::over_retained(bytes.get(at..)?);
    let control = view.take(3)?;
    if matches!(control, [0x05, 0x01 | 0x05, 0x09]) && view.is_empty() {
        return Some((carrier, 0x29));
    }
    if !matches!(control, [0x05, 0x01 | 0x05, 0x05]) || !near(view.f64_le()?, 1.0) {
        return None;
    }
    IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
    let u = view.f64_le()?;
    let v = view.f64_le()?;
    if !(u.is_finite() && near(v, 1.0) || near(u.hypot(v), 1.0)) {
        return None;
    }
    IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
    view.is_empty().then_some((carrier, 0x27))
}

pub(super) struct SpatialCylinder {
    surface: CylinderSurface,
    bounds: [[f64; 2]; 2],
    angle_scale: f64,
}

pub(super) struct RevolutionChart {
    pub(super) origin: Point3,
    pub(super) axis: UnitVector3,
    pub(super) ang_bounds: [f64; 2],
    pub(super) prof_bounds: [f64; 2],
    pub(super) angular_scale: f64,
}

pub(super) struct RevolvedSphere {
    surface: SphereSurface,
    bounds: [[f64; 2]; 2],
    radius: f64,
    angular_scale: f64,
    reversed: bool,
}

impl RevolvedSphere {
    pub(super) fn read_revolution(bytes: &[u8]) -> Option<(AllocationReference, RevolutionChart)> {
        const MIN_SPAN_RAD: f64 = 1.0e-9;
        let mut at = 0usize;
        let profile_ref = allocation_reference(bytes, &mut at)?;
        let mut view = View::over_retained(bytes.get(at..)?);
        let origin = Point3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?);
        if !origin.x.is_finite() || !origin.y.is_finite() || !origin.z.is_finite() {
            return None;
        }
        let dir_x = crate::checked::ExactUnitVector3::new([
            view.f64_le()?,
            view.f64_le()?,
            view.f64_le()?,
        ])?;
        let dir_y = crate::checked::ExactUnitVector3::new([
            view.f64_le()?,
            view.f64_le()?,
            view.f64_le()?,
        ])?;
        let axis = crate::checked::ExactUnitVector3::new([
            view.f64_le()?,
            view.f64_le()?,
            view.f64_le()?,
        ])?;
        crate::checked::UnitFrame3::right_handed(dir_x, dir_y, axis)?;
        let ang_bounds =
            IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?.endpoints();
        let prof_bounds =
            IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?.endpoints();
        let (angular_scale, mean_angle) = if view.remaining() == 43 {
            if view.take(2)? != [0x05, 0x05] {
                return None;
            }
            let scale = view.f64_le()?;
            let s1 = view.f64_le()?;
            let s2 = view.f64_le()?;
            let off = view.f64_le()?;
            if s1.to_bits() != 1.0_f64.to_bits()
                || s2.to_bits() != 1.0_f64.to_bits()
                || off.to_bits() != 0.0_f64.to_bits()
                || view.u8()? != 0x01
            {
                return None;
            }
            (scale, view.f64_le()?)
        } else if view.remaining() == 52 {
            let first_arc = view.u32_le()?;
            let last_arc = view.u32_le()?;
            if first_arc != 1 || last_arc == 0 {
                return None;
            }
            let scale = view.f64_le()?;
            let s1 = view.f64_le()?;
            let s2 = view.f64_le()?;
            let off = view.f64_le()?;
            let flag = view.u32_le()?;
            if s1.to_bits() != 1.0_f64.to_bits()
                || s2.to_bits() != 1.0_f64.to_bits()
                || off.to_bits() != 0.0_f64.to_bits()
                || flag > 1
            {
                return None;
            }
            (scale, view.f64_le()?)
        } else {
            return None;
        };
        if !angular_scale.is_finite() || angular_scale <= 0.0 || !mean_angle.is_finite() {
            return None;
        }
        let span = (ang_bounds[1] - ang_bounds[0]) / angular_scale;
        if !span.is_finite()
            || span <= MIN_SPAN_RAD
            || span > std::f64::consts::TAU + super::CHART_TOLERANCE
        {
            return None;
        }
        Some((
            profile_ref,
            RevolutionChart {
                origin,
                axis: UnitVector3::from(axis),
                ang_bounds,
                prof_bounds,
                angular_scale,
            },
        ))
    }

    pub(super) fn from_arc_profile(chart: &RevolutionChart, profile_bytes: &[u8]) -> Option<Self> {
        const AXIS_ALIGN_TOL: f64 = 1.0e-6;
        const CENTER_TOL_MM: f64 = 1.0e-6;
        let mut view = View::over_retained(profile_bytes);
        let center = Point3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?);
        let pdx = crate::checked::ExactUnitVector3::new([
            view.f64_le()?,
            view.f64_le()?,
            view.f64_le()?,
        ])?;
        let pdy = crate::checked::ExactUnitVector3::new([
            view.f64_le()?,
            view.f64_le()?,
            view.f64_le()?,
        ])?;
        let radius = PositiveLength::new(view.f64_le()?)?;
        let _range = IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?])?;
        let scale = view.f64_le()?;
        let shift = view.f64_le()?;
        if !view.is_empty() || scale.to_bits() != 1.0_f64.to_bits() || !shift.is_finite() {
            return None;
        }
        if center.distance(chart.origin) > CENTER_TOL_MM {
            return None;
        }
        let axis_vec = *chart.axis.as_raw();
        let pdx_vec = *UnitVector3::from(pdx).as_raw();
        let pdy_vec = *UnitVector3::from(pdy).as_raw();
        let dot_x = pdx_vec.dot(axis_vec);
        let dot_y = pdy_vec.dot(axis_vec);
        if dot_x.abs() < 1.0 - AXIS_ALIGN_TOL || dot_y.abs() > AXIS_ALIGN_TOL {
            return None;
        }
        let r = radius.get();
        if chart.prof_bounds[0] < -super::CHART_TOLERANCE
            || chart.prof_bounds[1] > std::f64::consts::PI * r + super::CHART_TOLERANCE
        {
            return None;
        }
        let ref_perp = pdy_vec - axis_vec.scale(dot_y);
        let ref_dir = UnitVector3::normalized_by_largest_component(ref_perp)?;
        let frame = OrthonormalFrame3::from_units(chart.axis, ref_dir)?;
        let surface = SphereSurface::new(
            FinitePoint3::new(center)?,
            frame,
            NonZeroLength::from(radius),
        );
        Some(Self {
            surface,
            bounds: [chart.prof_bounds, chart.ang_bounds],
            radius: r,
            angular_scale: chart.angular_scale,
            reversed: dot_x < 0.0,
        })
    }
}

impl SpatialCylinder {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut view = View::over_retained(bytes);
        let origin =
            FinitePoint3::new(Point3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?))?;
        let mask = view.u8()?;
        if mask >> 6 != 0 {
            return None;
        }
        let mut direction = |offset: u32| {
            let mut component = |i: u32| {
                if mask & (1u8 << i) == 0u8 {
                    view.f64_le()
                } else {
                    Some(0.0)
                }
            };
            UnitVector3::new(Vector3::new(
                component(offset)?,
                component(offset + 1)?,
                component(offset + 2)?,
            ))
        };
        let frame = OrthonormalFrame3::completing(direction(0)?, direction(3)?)?;
        let radius = PositiveLength::new(view.f64_le()?)?;
        let mut interval = || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
        let u = interval()?.endpoints();
        let v = interval()?.endpoints();
        let angle_scale = match view.u8()? {
            3 => {
                let shift = view.f64_le()?;
                near(shift, cylinder_range_origin(radius.get(), u))
                    .then_some(radius.get().recip())?
            }
            6 => {
                let factor = view.f64_le()?;
                (factor.is_finite() && factor > 0.0).then_some(factor / radius.get())?
            }
            7 if view.is_empty() => radius.get().recip(),
            _ => return None,
        };
        if !view.is_empty()
            || (u[1] - u[0]) * angle_scale > std::f64::consts::TAU + super::CHART_TOLERANCE
        {
            return None;
        }
        Some(Self {
            surface: CylinderSurface::new(origin, frame, radius),
            bounds: [u, v],
            angle_scale,
        })
    }

    pub(super) fn matches_radius(&self, radius: f64) -> bool {
        near(self.surface.radius().get(), radius)
    }
}

pub(super) fn analytic_bridge(bytes: &[u8]) -> Option<(AllocationReference, u8, f64)> {
    if bytes.first()? != &0x85 {
        return None;
    }
    let mut at = 1;
    let carrier = allocation_reference(bytes, &mut at)?;
    for _ in 0..4 {
        allocation_reference(bytes, &mut at)?;
    }
    let tail = bytes.get(at..)?;
    if tail.len() == 28 {
        let mut view = View::over_retained(tail);
        let class = match view.u16_le()? {
            1 => 0x28,
            2 => 0x2b,
            3 => 0x2a,
            _ => return None,
        };
        if view.u16_le()? != 1 {
            return None;
        }
        let radius = PositiveLength::new(view.f64_le()?)?;
        let s1 = view.i16_le()?;
        let s2 = view.i16_le()?;
        let zero = view.take(8)?;
        let order = view.u16_le()?;
        let closure = view.u16_le()?;
        if !matches!(s1, -1 | 1)
            || !matches!(s2, -1 | 1)
            || zero != [0; 8]
            || !matches!(order, 0 | 1)
            || !(closure == 1 || (class == 0x2a && closure == 4))
            || !view.is_empty()
        {
            return None;
        }
        return Some((carrier, class, radius.get()));
    }
    let mut view = View::over_retained(tail);
    let class = match view.u8()? {
        0x05 => 0x28,
        0x09 => 0x2b,
        0x0d => 0x2a,
        _ => return None,
    };
    if view.u8()? != 0x05 {
        return None;
    }
    let radius = PositiveLength::new(view.f64_le()?)?;
    if !matches!(
        (class, view.take(2)?),
        (0x28, [0x01, 0x03 | 0x05]) | (_, [0x03 | 0x05, 0x03 | 0x05])
    ) || view.take(8)? != [0; 8]
        || !matches!(
            (class, view.take(2)?),
            (0x2a, [0x05, 0x81 | 0x09] | [0x01, 0x11 | 0x81]) | (0x28 | 0x2b, [0x01 | 0x05, 0x05])
        )
        || view.remaining() != 0
    {
        return None;
    }
    Some((carrier, class, radius.get()))
}

/// Decode an uncompressed V5R21 `A 0x34` tensor-product NURBS surface.
pub(super) fn uncompressed_nurbs_surface(bytes: &[u8]) -> Option<NurbsSurface> {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis, WeightedPole3};
    use cadmpeg_ir::scalar::NonZeroReal;

    let mut view = View::over_retained(bytes);
    let read_axis = |view: &mut View<'_>| -> Option<(u32, Vec<f64>, usize)> {
        let degree = view.u32_le()?;
        let count = usize::try_from(view.u32_le()?).ok()?;
        if degree == 0 || degree > 15 || count < 2 {
            return None;
        }
        match view.u8()? {
            0x04 => {}
            0x00 => {
                let _extrap = view.u32_le()?;
            }
            _ => return None,
        }
        view.counted(u64_from_index(count), 8)?;
        let distinct = (0..count)
            .map(|_| view.f64_le())
            .collect::<Option<Vec<_>>>()?;
        if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&distinct) {
            return None;
        }
        let multiplicities: Vec<u32> = match view.u8()? {
            0x01 => {
                let interior = if degree > 3 { degree - 2 } else { 1 };
                (0..count)
                    .map(|i| {
                        if i == 0 || i + 1 == count {
                            degree + 1
                        } else {
                            interior
                        }
                    })
                    .collect()
            }
            0x00 => {
                view.counted(u64_from_index(count), 4)?;
                let mults = (0..count)
                    .map(|_| view.u32_le())
                    .collect::<Option<Vec<_>>>()?;
                if *mults.first()? != degree + 1
                    || *mults.last()? != degree + 1
                    || mults[1..count - 1].iter().any(|&m| m == 0 || m > degree)
                {
                    return None;
                }
                mults
            }
            _ => return None,
        };
        let knot_sum: usize = multiplicities
            .iter()
            .try_fold(0usize, |acc, &m| acc.checked_add(usize::try_from(m).ok()?))?;
        let poles = knot_sum.checked_sub(usize::try_from(degree + 1).ok()?)?;
        let knots: Vec<f64> = distinct
            .into_iter()
            .zip(multiplicities)
            .flat_map(|(t, m)| (0..m).map(move |_| t))
            .collect();
        Some((degree, knots, poles))
    };

    let (u_degree, u_knots, u_count) = read_axis(&mut view)?;
    let (v_degree, v_knots, v_count) = read_axis(&mut view)?;
    let rational = match view.u16_le()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    if u_count <= usize::try_from(u_degree).ok()? || v_count <= usize::try_from(v_degree).ok()? {
        return None;
    }
    let pole_count = u_count.checked_mul(v_count)?;
    view.counted(u64_from_index(pole_count), if rational { 32 } else { 24 })?;
    let mut rows = Vec::with_capacity(u_count);
    for _ in 0..u_count {
        let mut row = Vec::with_capacity(v_count);
        for _ in 0..v_count {
            let x = view.f64_le()?;
            let y = view.f64_le()?;
            let z = view.f64_le()?;
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                return None;
            }
            row.push(Point3::new(x, y, z));
        }
        rows.push(row);
    }
    let grid = if rational {
        let mut weighted_rows = Vec::with_capacity(u_count);
        for row in rows {
            let mut wrow = Vec::with_capacity(v_count);
            for point in row {
                let w = view.f64_le()?;
                if !w.is_finite() || w <= 0.0 {
                    return None;
                }
                wrow.push(WeightedPole3 {
                    point,
                    weight: NonZeroReal::new(w)?,
                });
            }
            weighted_rows.push(wrow);
        }
        NurbsPoleGrid::Rational {
            rows: weighted_rows,
        }
    } else {
        NurbsPoleGrid::Polynomial { rows }
    };
    let tail = view.take(view.remaining())?;
    if !matches!(tail.len(), 152 | 156) || !tail.ends_with(&[0xfe, 0xff, 0xfe, 0xff]) {
        return None;
    }
    NurbsSurface::new(
        NurbsSurfaceAxis::new(u_degree, u_knots, false),
        NurbsSurfaceAxis::new(v_degree, v_knots, false),
        grid,
        false,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plane record: `prefix` followed by each value as a little-endian double.
    fn frame_bytes(prefix: &[u8], values: impl IntoIterator<Item = f64>) -> Vec<u8> {
        let mut bytes = prefix.to_vec();
        bytes.extend(values.into_iter().flat_map(f64::to_le_bytes));
        bytes
    }

    #[test]
    fn spatial_plane_retains_the_mirrored_chart_direction() {
        let mut bytes = frame_bytes(
            &[0xb4, 0xd0],
            [3.0_f64, 4.0, 5.0, -1.0, -2.0, 3.0, 0.0, 4.0],
        );
        let plane = SpatialPlane::read(&bytes).expect("bounded mirrored plane");
        assert_eq!(plane.bounds, Some([[-2.0, 3.0], [0.0, 4.0]]));
        let carrier = Carrier::Plane(plane);
        assert_eq!(
            carrier.evaluate([2.0, 3.0]),
            Some(Point3::new(3.0, 2.0, 8.0))
        );
        bytes.push(0);
        assert!(SpatialPlane::read(&bytes).is_none());
    }

    #[test]
    fn offset_cache_admits_a_trimmed_subdomain() {
        let bytes = frame_bytes(&[5], [3.0_f64, -2.0, 0.0, 8.0, 12.0]);
        assert_eq!(
            offset_cache(&bytes, [[0.0, 4.0], [2.0, 9.0]])
                .expect("valid fixture carrier")
                .1,
            3.0
        );
        assert!(offset_cache(&bytes, [[0.0, 10.0], [2.0, 9.0]]).is_none());
    }

    #[test]
    fn spatial_cylinder_elides_zero_components_of_both_radial_directions() {
        let mut bytes = Vec::new();
        for f in [3.0_f64, 4.0, 5.0] {
            bytes.extend(f.to_le_bytes());
        }
        bytes.push(0x33);
        for f in [1.0_f64, 1.0, 0.5, 0.0, 1.0, -2.0, 2.0] {
            bytes.extend(f.to_le_bytes());
        }
        bytes.push(3);
        bytes.extend((0.5 - std::f64::consts::FRAC_PI_2).to_le_bytes());
        let cylinder = SpatialCylinder::read(&bytes).expect("valid fixture carrier");
        assert_eq!(
            cylinder.surface.frame().axis().as_raw(),
            &Vector3::new(0.0, 1.0, 0.0)
        );
        assert_eq!(
            cylinder.surface.frame().reference().as_raw(),
            &Vector3::new(0.0, 0.0, 1.0)
        );
        let chart = Carrier::Cylinder(cylinder);
        assert_eq!(chart.scale(), [2.0, 1.0]);
        assert_eq!(chart.bounds(), Some([[0.0, 1.0], [-2.0, 2.0]]));
        let mut compact = bytes[..bytes.len() - 9].to_vec();
        let u_offset = compact.len() - 32;
        compact[u_offset..u_offset + 8].copy_from_slice(&0.0_f64.to_le_bytes());
        compact.push(7);
        let compact_chart =
            Carrier::Cylinder(SpatialCylinder::read(&compact).expect("valid arc-length cylinder"));
        assert_eq!(compact_chart.scale(), [2.0, 1.0]);
        assert_eq!(compact_chart.bounds(), Some([[0.0, 1.0], [-2.0, 2.0]]));
        compact.push(0);
        assert!(SpatialCylinder::read(&compact).is_none());

        bytes[24] ^= 0x01;
        assert!(SpatialCylinder::read(&bytes).is_none());
    }

    #[test]
    fn bounded_plane_decodes_compact_offset_result_frames() {
        for (prefix, frame, point) in [
            ([0xb4, 0xde], &[3.0_f64][..], Point3::new(3.0, 2.0, 3.0)),
            (
                [0xb4, 0x50],
                &[3.0, 4.0, 5.0, -1.0, 1.0][..],
                Point3::new(3.0, 2.0, 8.0),
            ),
            (
                [0xe4, 0x58],
                &[3.0, 4.0, 5.0, 1.0][..],
                Point3::new(6.0, 6.0, 5.0),
            ),
            (
                [0xd4, 0xe8],
                &[3.0, 4.0, 5.0][..],
                Point3::new(5.0, 7.0, 5.0),
            ),
            (
                [0xd4, 0x68],
                &[3.0, 4.0, 5.0, -1.0][..],
                Point3::new(5.0, 1.0, 5.0),
            ),
            (
                [0xa4, 0x00],
                &[3.0, 4.0, 5.0, 0.0, 1.0, 0.0, 0.6, 0.8][..],
                Point3::new(4.8, 6.0, 7.4),
            ),
        ] {
            let mut bytes =
                frame_bytes(&prefix, frame.iter().copied().chain([-4.0, 4.0, -6.0, 6.0]));
            let plane = SpatialPlane::read(&bytes).expect("bounded offset result");
            assert_eq!(plane.bounds, Some([[-4.0, 4.0], [-6.0, 6.0]]));
            assert!(
                Carrier::Plane(plane)
                    .evaluate([2.0, 3.0])
                    .expect("plane point")
                    .distance(point)
                    < 1e-12
            );
            bytes.pop();
            assert!(SpatialPlane::read(&bytes).is_none());
        }
    }

    #[test]
    fn unrestricted_plane_retains_the_signed_v_axis() {
        for (mask, sign) in [(0xe8, 1.0), (0x68, -1.0), (0x68, 1.0)] {
            let mut bytes = frame_bytes(&[0x08, mask, 0x1d], [3.0_f64, 4.0, 5.0]);
            if mask == 0x68 {
                bytes.extend(f64::to_le_bytes(sign));
            }
            let plane = SpatialPlane::read(&bytes).expect("implicit-axis plane");
            assert_eq!(plane.bounds, None);
            assert_eq!(
                Carrier::Plane(plane).evaluate([2.0, 3.0]),
                Some(Point3::new(5.0, 4.0 + 3.0 * sign, 5.0))
            );
            bytes.push(0);
            assert!(SpatialPlane::read(&bytes).is_none());
        }
        for sign in [0.0_f64, 2.0, f64::NAN] {
            let bytes = frame_bytes(&[0x08, 0x68, 0x1d], [3.0, 4.0, 5.0, sign]);
            assert!(SpatialPlane::read(&bytes).is_none());
        }
    }

    #[test]
    fn bounded_plane_retains_implicit_and_explicit_v_components() {
        for (mask, sign) in [(0xa0, 1.0), (0x20, -1.0), (0x20, 1.0)] {
            let mut bytes = frame_bytes(&[0xd4, mask], [3.0_f64, 4.0, 5.0, -1.0, 0.0]);
            if mask == 0x20 {
                bytes.extend(f64::to_le_bytes(sign));
            }
            for value in [0.0_f64, 20.0, -10.0, 10.0] {
                bytes.extend(value.to_le_bytes());
            }
            let plane = SpatialPlane::read(&bytes).expect("bounded signed-axis plane");
            assert_eq!(plane.bounds, Some([[0.0, 20.0], [-10.0, 10.0]]));
            assert_eq!(
                Carrier::Plane(plane).evaluate([2.0, 3.0]),
                Some(Point3::new(1.0, 4.0 + 3.0 * sign, 5.0))
            );
            bytes.push(0);
            assert!(SpatialPlane::read(&bytes).is_none());
        }
    }

    #[test]
    fn packed_plane_omits_the_zero_x_component_of_v() {
        let bytes = frame_bytes(
            &[0x08, 0x00, 0x19],
            [3.0_f64, 4.0, 5.0, 1.0, 0.0, 0.0, 0.6, 0.8],
        );
        let plane = Carrier::Plane(SpatialPlane::read(&bytes).expect("packed plane"));
        let point = plane.evaluate([2.0, 5.0]).expect("chart point");
        assert!(point.distance(Point3::new(5.0, 7.0, 9.0)) < 1e-12);
    }

    #[test]
    fn bounded_plane_refuses_trailing_data_for_compact_selectors() {
        for (prefix, frame) in [
            ([0xb4, 0xde], &[3.0_f64][..]),
            ([0xb4, 0x50], &[3.0, 4.0, 5.0, -1.0, 1.0][..]),
            ([0xe4, 0x58], &[3.0, 4.0, 5.0, 1.0][..]),
            ([0xd4, 0x68], &[3.0, 4.0, 5.0, -1.0][..]),
            ([0xd4, 0xe8], &[3.0, 4.0, 5.0][..]),
            ([0xa4, 0x00], &[3.0, 4.0, 5.0, 0.0, 1.0, 0.0, 0.6, 0.8][..]),
        ] {
            let mut bytes =
                frame_bytes(&prefix, frame.iter().copied().chain([-4.0, 4.0, -6.0, 6.0]));
            bytes.push(0);
            assert!(SpatialPlane::read(&bytes).is_none(), "prefix {prefix:02x?}");
        }
    }

    #[test]
    fn bounded_plane_preserves_the_82_byte_a0_frame_and_its_signed_v_axis() {
        for sign in [-1.0_f64, 1.0] {
            let mut bytes = frame_bytes(
                &[0xd4, 0xa0],
                [3.0_f64, 4.0, 5.0, -1.0, 0.0, sign, 0.0, 20.0, -10.0, 10.0],
            );
            assert_eq!(bytes.len(), explicit_v_a0::LEN);
            let plane = SpatialPlane::read(&bytes).expect("legacy explicit V frame");
            assert_eq!(plane.bounds, Some([[0.0, 20.0], [-10.0, 10.0]]));
            assert_eq!(
                Carrier::Plane(plane).evaluate([2.0, 3.0]),
                Some(Point3::new(1.0, 4.0 + 3.0 * sign, 5.0))
            );
            bytes.push(0);
            assert!(SpatialPlane::read(&bytes).is_none());
            bytes.truncate(explicit_v_a0::LEN - 1);
            assert!(SpatialPlane::read(&bytes).is_none());
        }
    }
    #[test]
    fn unrestricted_plane_selectors_distinguish_stored_and_implicit_directions() {
        for (prefix, axes, expected) in [
            (
                [8, 0, 0x18],
                &[-1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0][..],
                Point3::new(1.0, 7.0, 5.0),
            ),
            ([8, 0xe8, 0x1d], &[][..], Point3::new(5.0, 7.0, 5.0)),
        ] {
            let mut bytes = frame_bytes(
                &prefix,
                [3.0_f64, 4.0, 5.0].into_iter().chain(axes.iter().copied()),
            );
            let plane = SpatialPlane::read(&bytes).expect("unrestricted plane");
            assert!(plane.bounds.is_none());
            let point = Carrier::Plane(plane)
                .evaluate([2.0, 3.0])
                .expect("plane point");
            assert!(point.distance(expected) < 1e-12);
            let mut truncated = bytes.clone();
            truncated.pop();
            assert!(SpatialPlane::read(&truncated).is_none());
            for value in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
                bytes.extend(value.to_le_bytes());
            }
            assert!(SpatialPlane::read(&bytes).is_none());
        }
    }

    #[test]
    fn unbounded_plane_decodes_compact_direction_frames() {
        for (prefix, axes, expected) in [
            (
                [8, 0, 0x1a],
                &[0.0_f64, 1.0, 0.0, 1.0, 0.0][..],
                Point3::new(6.0, 6.0, 5.0),
            ),
            (
                [8, 0x40, 0x1b],
                &[1.0, 0.0, 1.0][..],
                Point3::new(5.0, 4.0, 8.0),
            ),
            (
                [8, 0x50, 0x1b],
                &[-1.0, 1.0][..],
                Point3::new(3.0, 2.0, 8.0),
            ),
            ([8, 0x58, 0x1b], &[-1.0][..], Point3::new(3.0, 6.0, 2.0)),
            ([8, 0xd0, 0x1b], &[-1.0][..], Point3::new(3.0, 2.0, 8.0)),
            ([8, 0xd8, 0x1b], &[][..], Point3::new(3.0, 6.0, 8.0)),
        ] {
            let mut bytes = frame_bytes(
                &prefix,
                [3.0_f64, 4.0, 5.0].into_iter().chain(axes.iter().copied()),
            );
            let plane = SpatialPlane::read(&bytes).expect("unbounded compact frame");
            assert!(plane.bounds.is_none());
            let point = Carrier::Plane(plane)
                .evaluate([2.0, 3.0])
                .expect("plane point");
            assert!(point.distance(expected) < 1e-12, "selector {prefix:02x?}");
            bytes.push(0);
            assert!(SpatialPlane::read(&bytes).is_none());
        }
    }

    #[test]
    fn packed_plane_refuses_trailing_data_for_compact_frames() {
        for (prefix, axes) in [
            ([0x08, 0x00, 0x1a], vec![1.0_f64, 0.0, 0.0, 0.0, 1.0]),
            ([0x08, 0x40, 0x1b], vec![0.0, 1.0, 1.0]),
            ([0x08, 0x50, 0x1b], vec![1.0, 1.0]),
            ([0x08, 0x58, 0x1b], vec![1.0]),
            ([0x08, 0xd0, 0x1b], vec![1.0]),
            ([0x08, 0xd8, 0x1b], vec![]),
        ] {
            let mut bytes = frame_bytes(&prefix, [3.0_f64, 4.0, 5.0].into_iter().chain(axes));
            bytes.push(0);
            assert!(SpatialPlane::read(&bytes).is_none(), "prefix {prefix:02x?}");
        }
    }

    #[test]
    fn uncompressed_plane_and_cylinder_tail7_and_bridge_and_nurbs_decode() {
        // Uncompressed bounded plane: origin=(1,2,3), mask=0x40 (bounded), U=(1,0,0), V=(0,1,0), bounds.
        let mut plane_bytes = Vec::new();
        for f in [1.0_f64, 2.0, 3.0] {
            plane_bytes.extend(f.to_le_bytes());
        }
        plane_bytes.push(0x40);
        for f in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, -5.0, 5.0, -2.0, 4.0] {
            plane_bytes.extend(f.to_le_bytes());
        }
        let plane = SpatialPlane::read_uncompressed(&plane_bytes).expect("uncompressed plane");
        assert_eq!(plane.bounds, Some([[-5.0, 5.0], [-2.0, 4.0]]));
        assert_eq!(
            Carrier::Plane(plane).evaluate([2.0, 3.0]),
            Some(Point3::new(3.0, 5.0, 3.0))
        );

        // Cylinder with tail tag 7 (no shift scalar).
        let mut cyl = Vec::new();
        for f in [0.0_f64, 0.0, 0.0] {
            cyl.extend(f.to_le_bytes());
        }
        cyl.push(0x33);
        for f in [1.0_f64, 1.0, 2.0, 0.0, 2.0, -1.0, 1.0] {
            cyl.extend(f.to_le_bytes());
        }
        cyl.push(7);
        let cylinder = SpatialCylinder::read(&cyl).expect("tail-7 cylinder");
        assert!(cylinder.matches_radius(2.0));

        // 28-byte uncompressed analytic bridge (cylinder, torus, sphere).
        for (kind, expected_class) in [(1_u16, 0x28_u8), (2, 0x2b), (3, 0x2a)] {
            let mut bridge = vec![0x85, 0x05, 0x05, 0x05, 0x05, 0x05];
            bridge.extend(kind.to_le_bytes());
            bridge.extend(1_u16.to_le_bytes());
            bridge.extend(4.5_f64.to_le_bytes());
            bridge.extend(1_i16.to_le_bytes());
            bridge.extend((-1_i16).to_le_bytes());
            bridge.extend([0_u8; 8]);
            bridge.extend(1_u16.to_le_bytes());
            bridge.extend(1_u16.to_le_bytes());
            let (_, class, radius) = analytic_bridge(&bridge).expect("uncompressed bridge");
            assert_eq!(class, expected_class);
            assert!((radius - 4.5).abs() < 1e-12);
        }

        // Uncompressed A 0x34 bilinear NURBS surface (polynomial and rational).
        for rational in [false, true] {
            let mut nurbs = Vec::new();
            for _ in 0..2 {
                nurbs.extend(1_u32.to_le_bytes());
                nurbs.extend(2_u32.to_le_bytes());
                nurbs.push(0x04);
                nurbs.extend(0.0_f64.to_le_bytes());
                nurbs.extend(1.0_f64.to_le_bytes());
                nurbs.push(0x01);
            }
            nurbs.extend(u16::from(rational).to_le_bytes());
            for (x, y) in [(0.0_f64, 0.0_f64), (0.0, 2.0), (3.0, 0.0), (3.0, 2.0)] {
                nurbs.extend(x.to_le_bytes());
                nurbs.extend(y.to_le_bytes());
                nurbs.extend(0.0_f64.to_le_bytes());
            }
            if rational {
                for w in [1.0_f64, 1.0, 1.0, 1.0] {
                    nurbs.extend(w.to_le_bytes());
                }
            }
            nurbs.extend([0_u8; 148]);
            nurbs.extend([0xfe, 0xff, 0xfe, 0xff]);
            let surface = uncompressed_nurbs_surface(&nurbs).expect("uncompressed nurbs");
            let carrier = Carrier::OwnedTensor(Box::new(surface));
            let mid = carrier.evaluate([0.5, 0.5]).expect("midpoint");
            assert!(mid.distance(Point3::new(1.5, 1.0, 0.0)) < 1e-12);
        }
    }

    #[test]
    fn revolved_sphere_matches_exact_arc_revolution_for_both_axis_signs() {
        let radius = 5.0_f64;
        let angular_scale = 2.5_f64;
        let origin = [1.0_f64, -2.0, 3.0];
        for sign in [1.0_f64, -1.0_f64] {
            let mut rev = vec![0x05];
            for value in [
                origin[0],
                origin[1],
                origin[2],
                1.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                std::f64::consts::PI * angular_scale,
                0.0,
                std::f64::consts::PI * radius,
            ] {
                rev.extend(value.to_le_bytes());
            }
            rev.extend([0x05, 0x05]);
            for value in [angular_scale, 1.0, 1.0, 0.0] {
                rev.extend(value.to_le_bytes());
            }
            rev.push(0x01);
            rev.extend((0.5 * std::f64::consts::PI * angular_scale).to_le_bytes());

            let mut arc = Vec::new();
            for value in [
                origin[0],
                origin[1],
                origin[2],
                0.0,
                0.0,
                sign,
                1.0,
                0.0,
                0.0,
                radius,
                0.0,
                std::f64::consts::PI * radius,
                1.0,
                0.0,
            ] {
                arc.extend(value.to_le_bytes());
            }

            let (_, chart) = RevolvedSphere::read_revolution(&rev).expect("revolution chart");
            let sphere = RevolvedSphere::from_arc_profile(&chart, &arc).expect("revolved sphere");
            let carrier = Carrier::RevolvedSphere(sphere);
            assert_eq!(carrier.reversed(), sign < 0.0);
            assert!(!carrier.roster_sense_inferred());
            assert!(carrier.surface_fit().is_none());

            for &(u, v) in &[
                (radius * 0.4, angular_scale * 0.7),
                (radius * 1.2, angular_scale * 2.1),
            ] {
                let pt = carrier
                    .evaluate(carrier.point([u, v]))
                    .expect("evaluated sphere point");
                let alpha = u / radius;
                let phi = v / angular_scale;
                let expected = Point3::new(
                    origin[0] + radius * alpha.sin() * phi.cos(),
                    origin[1] + radius * alpha.sin() * phi.sin(),
                    origin[2] + sign * radius * alpha.cos(),
                );
                assert!(pt.distance(expected) < 1e-12);
            }
        }
    }

    #[test]
    fn offset_bridge_accepts_compact_and_wide_kind_tails() {
        let mut wide = vec![0x05, 0x05];
        wide.extend(4.0_f64.to_le_bytes());
        wide.extend(2_u16.to_le_bytes());
        for value in [-1.0_f64, 1.0, -2.0, 2.0] {
            wide.extend(value.to_le_bytes());
        }
        let parsed = offset_bridge(&wide).expect("wide kind offset bridge");
        assert_eq!(parsed.kind, 0x09);
        assert_eq!(parsed.distance, 4.0);
        assert_eq!(parsed.bounds, [[-1.0, 1.0], [-2.0, 2.0]]);

        let mut compact = vec![0x05, 0x05];
        compact.extend(4.0_f64.to_le_bytes());
        compact.push(0x15);
        for value in [-1.0_f64, 1.0, -2.0, 2.0] {
            compact.extend(value.to_le_bytes());
        }
        let parsed = offset_bridge(&compact).expect("compact kind offset bridge");
        assert_eq!(parsed.kind, 0x15);
    }

    #[test]
    fn analytic_bridge_accepts_sphere_closure_four_and_revolution_range() {
        let mut bytes = vec![0x85, 0x15, 0x11, 0x0d, 0x09, 0x05];
        bytes.extend(3_u16.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(5.0_f64.to_le_bytes());
        bytes.extend(1_i16.to_le_bytes());
        bytes.extend((-1_i16).to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend(0_u16.to_le_bytes());
        bytes.extend(4_u16.to_le_bytes());
        assert_eq!(
            analytic_bridge(&bytes).map(|(_, c, r)| (c, r)),
            Some((0x2a, 5.0))
        );

        let mut rev = vec![0x05];
        for v in [
            0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0,
        ] {
            rev.extend(v.to_le_bytes());
        }
        rev.extend(1_u32.to_le_bytes());
        rev.extend(17_u32.to_le_bytes());
        for v in [1.0_f64, 1.0, 1.0, 0.0] {
            rev.extend(v.to_le_bytes());
        }
        rev.extend(0_u32.to_le_bytes());
        rev.extend(0.5_f64.to_le_bytes());
        assert!(RevolvedSphere::read_revolution(&rev).is_some());
    }

    #[test]
    fn uncompressed_nurbs_surface_rejects_hostile_axis_counts() {
        let mut bytes = Vec::new();
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend(0x4000_0000_u32.to_le_bytes());
        bytes.push(0x04);
        assert!(uncompressed_nurbs_surface(&bytes).is_none());
    }
}
