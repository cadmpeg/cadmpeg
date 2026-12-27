// SPDX-License-Identifier: Apache-2.0
//! Carrier charts selected by the owned face and loop records.

use std::borrow::Cow;

use cadmpeg_core::decode::View;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revolved::{revolved_circle, RevolvedForm};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

use crate::analytic::ChartMap;
use crate::families::a5a8::records::A5FreeformCurve;
use crate::families::b2::records::{
    b2_sphere_geometry, b2_torus_geometry, cylinder_range_origin, B2Cone, B2Sphere, B2Torus,
};
use crate::families::consolidated::plane_record::plane_record;
use crate::families::offset_record::OffsetRecord;
use crate::wire::bytes::{allocation_reference, AllocationReference};
use crate::wire::records::ConsolidatedRecord;

use super::super::REVOLVED_CENTER_TOLERANCE_MM;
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
    RevolvedArc(RevolvedArc),
    Plane(SpatialPlane),
    Tensor(&'a NurbsSurface),
    CachedTensor(&'a NurbsSurface),
    OwnedTensor(Box<NurbsSurface>),
    Extrusion(Box<NurbsSurface>),
    Revolution {
        surface: Box<NurbsSurface>,
        turn: RationalArc,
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

    /// The carrier that lies at `distance` from this one along its normal, on
    /// the same chart.
    pub(super) fn offset(self, distance: f64, bounds: [[f64; 2]; 2]) -> Option<Self> {
        let solved = |geometry: SolvedSurfaceGeometry| geometry.analytic_offset(distance);
        match self {
            Self::Tensor(surface) | Self::CachedTensor(surface) if distance == 0.0 => {
                Some(Self::CachedTensor(surface))
            }
            Self::Tensor(surface) | Self::CachedTensor(surface) => {
                Some(Self::OffsetTensor(surface, bounds, distance))
            }
            Self::OwnedTensor(surface) | Self::Extrusion(surface) => {
                let surface = surface_fit::offset(&surface, distance, bounds)?;
                Some(Self::Extrusion(Box::new(surface)))
            }
            Self::Plane(plane) => {
                let surface = solved(SolvedSurfaceGeometry::Plane(plane.surface))?;
                let SolvedSurfaceGeometry::Plane(surface) = surface else {
                    return None;
                };
                Some(Self::Plane(SpatialPlane {
                    surface,
                    bounds: Some(bounds),
                }))
            }
            Self::Cylinder(cylinder) => {
                let surface = solved(SolvedSurfaceGeometry::Cylinder(cylinder.surface))?;
                let SolvedSurfaceGeometry::Cylinder(surface) = surface else {
                    return None;
                };
                Some(Self::Cylinder(SpatialCylinder {
                    surface,
                    bounds,
                    ..cylinder
                }))
            }
            Self::Sphere(sphere) => Some(Self::Sphere(B2Sphere {
                radius: PositiveLength::new(sphere.radius.get() + distance)?,
                ..sphere
            })),
            Self::Cone(cone, reversed) => {
                let outward = if reversed { -distance } else { distance };
                Some(Self::Cone(cone.offset(outward)?, reversed))
            }
            Self::Torus(torus, reversed) => {
                let outward = if reversed { -distance } else { distance };
                let minor_radius = PositiveLength::new(torus.minor_radius.get() + outward)?;
                let torus = B2Torus {
                    minor_radius,
                    ..torus
                };
                Some(Self::Torus(torus, reversed))
            }
            _ => None,
        }
    }

    /// This carrier with every point moved by `transform`.
    pub(super) fn moved(self, transform: &Transform) -> Option<Self> {
        let (mut surface, turn) = match self {
            Self::Tensor(surface) | Self::CachedTensor(surface) => (surface.clone(), None),
            Self::OwnedTensor(surface) | Self::Extrusion(surface) => (*surface, None),
            Self::Revolution { surface, turn, .. } => (*surface, Some(turn)),
            _ => return None,
        };
        surface
            .try_map_control_points(|_, point| transform.apply_point(point.get()).ok_or(()))
            .ok()?;
        let surface = Box::new(surface);
        Some(match turn {
            Some(turn) => Self::Revolution {
                surface,
                turn,
                fitted: false,
            },
            None => Self::OwnedTensor(surface),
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
                    -cone.reference_radius.get() / cone.radial_angle.get().cos(),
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
            Self::RevolvedArc(arc) => Some(arc.bounds),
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

    /// The map of a chart that keeps its two axes. A revolved arc and a revolved
    /// curve have maps of their own in [`Self::point`].
    pub(super) fn chart(&self) -> ChartMap {
        match self {
            Self::RollingBall(_, chart_end) | Self::OwnedRollingBall { chart_end, .. } => {
                ChartMap::arc_lengths(1.0, [1.0, *chart_end])
            }
            Self::Cylinder(cylinder) => ChartMap {
                factor: [cylinder.angle_scale, 1.0],
                ..ChartMap::IDENTITY
            },
            Self::Cone(cone, _) => cone.chart(),
            Self::Torus(torus, _) => torus.chart(),
            Self::Sphere(sphere) => sphere.chart(),
            _ => ChartMap::IDENTITY,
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
            Self::Ruled(ruled) if ruled.is_offset() => Some(SheetSurfaceFit::Ruled),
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
        matches!(self, Self::Cone(_, true) | Self::Torus(_, true))
            || matches!(self, Self::RevolvedArc(arc) if arc.direction > 0.0)
    }

    pub(super) fn point(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        if let Self::RevolvedArc(arc) = self {
            return [v / arc.angular_scale, arc.angle(u)];
        }
        if let Self::Revolution { turn, .. } = self {
            return [u, turn.parameter_from_even(v)];
        }
        self.chart().point([u, v])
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
                let geometry = self.solved([[u, u], [v, v]])?;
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

    pub(super) fn solved(&self, limits: [[f64; 2]; 2]) -> Option<SolvedSurfaceGeometry> {
        match self {
            Self::RollingBall(..) | Self::OwnedRollingBall { .. } => {
                let (definition, _) = self.rolling_definition()?;
                if self.extended_rolling_span().is_some() {
                    return self.solve_rolling_extension(limits);
                }
                let limits = [limits[0], limits[1].map(|v| v.clamp(0.0, 1.0))];
                surface_fit::rolling(definition, false, limits).map(SolvedSurfaceGeometry::Nurbs)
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
            Self::RevolvedArc(arc) => Some(arc.surface.clone()),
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

/// The support and the distance of a class-`31` offset whose limits contain
/// `bounds`.
pub(super) fn offset_cache(
    bytes: &[u8],
    bounds: [[f64; 2]; 2],
) -> Option<(AllocationReference, f64)> {
    let cache = OffsetRecord::read(0x31, bytes)?;
    let scalars = cache.scalars?;
    scalars
        .bounds()
        .into_iter()
        .zip(bounds)
        .all(|([lower, upper], [lo, hi])| {
            (lo >= lower || near(lo, lower)) && (hi <= upper || near(hi, upper))
        })
        .then_some((cache.support, scalars.distance.get()))
}

pub(super) struct SpatialPlane {
    surface: PlaneSurface,
    pub(super) bounds: Option<[[f64; 2]; 2]>,
}

impl SpatialPlane {
    pub(super) fn from_record(data: &[u8], record: &ConsolidatedRecord) -> Option<Self> {
        Self::read(super::payload(data, record)?)
    }

    pub(super) fn read(payload: &[u8]) -> Option<Self> {
        let (surface, bounds) = plane_record(payload)?;
        Some(Self { surface, bounds })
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

/// An arc that turns about an axis in its plane: a part of a sphere or a torus.
pub(super) struct RevolvedArc {
    surface: SolvedSurfaceGeometry,
    bounds: [[f64; 2]; 2],
    radius: f64,
    angular_scale: f64,
    /// The angle on the profile circle at the middle of the profile bounds.
    middle: f64,
    /// One where the angle grows with the profile parameter, else minus one.
    direction: f64,
}

impl RevolvedArc {
    /// The angle on the profile circle at the stored profile parameter `u`.
    fn angle(&self, u: f64) -> f64 {
        let [lower, upper] = self.bounds[0];
        self.direction * (u - lower.midpoint(upper)) / self.radius + self.middle
    }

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
        let [x, y] = [pdx, pdy].map(|direction| *UnitVector3::from(direction).as_raw());
        let normal = UnitVector3::normalized(x.cross(y))?;
        let middle = chart.prof_bounds[0].midpoint(chart.prof_bounds[1]) / radius.get();
        let at_middle = x.scale(middle.cos()) + y.scale(middle.sin());
        let surface = revolved_circle(
            FinitePoint3::new(center)?,
            radius,
            (chart.origin, chart.axis),
            chart
                .axis
                .perpendicular_direction(at_middle)
                .unwrap_or_else(|| chart.axis.derived_reference()),
            REVOLVED_CENTER_TOLERANCE_MM,
        )?;
        let RevolvedForm {
            x: reference,
            z: axis,
            ..
        } = RevolvedForm::of(&surface)?;
        let off_plane = |direction| normal.as_raw().dot(direction).abs() > AXIS_ALIGN_TOL;
        if off_plane(axis) || off_plane(reference) {
            return None;
        }
        let arc = Self {
            bounds: [chart.prof_bounds, chart.ang_bounds],
            radius: radius.get(),
            angular_scale: chart.angular_scale,
            middle: at_middle.dot(axis).atan2(at_middle.dot(reference)),
            direction: reference.cross(axis).dot(*normal.as_raw()).signum(),
            surface,
        };
        let past_pole = chart.prof_bounds.iter().any(|&u| {
            (arc.angle(u).abs() - std::f64::consts::FRAC_PI_2) * arc.radius > super::CHART_TOLERANCE
        });
        let is_sphere = matches!(arc.surface, SolvedSurfaceGeometry::Sphere(_));
        (!(is_sphere && past_pole)).then_some(arc)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_revolved_arc_is_a_sphere_on_the_axis_and_a_torus_beside_it() {
        let radius = 5.0_f64;
        let angular_scale = 2.5_f64;
        let origin = [1.0_f64, -2.0, 3.0];
        let cases = [[0.0, 0.0], [0.0, 4.0], [8.0, 0.0], [2.0, -3.0]];
        let cases = cases.map(|center| [1.0_f64, -1.0].map(|sign| (sign, center)));
        for (sign, [beside, along]) in cases.into_iter().flatten() {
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
                origin[0] + beside,
                origin[1],
                origin[2] + along,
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

            let (_, chart) = RevolvedArc::read_revolution(&rev).expect("revolution chart");
            let arc = RevolvedArc::from_arc_profile(&chart, &arc).expect("revolved arc");
            let carrier = Carrier::RevolvedArc(arc);
            assert_eq!(carrier.reversed(), sign < 0.0);
            let solved = carrier.solved(carrier.bounds().expect("bounds"));
            assert_eq!(
                matches!(solved, Some(SolvedSurfaceGeometry::Sphere(_))),
                beside == 0.0
            );
            assert!(!carrier.roster_sense_inferred());
            assert!(carrier.surface_fit().is_none());

            for &(u, v) in &[
                (radius * 0.4, angular_scale * 0.7),
                (radius * 1.2, angular_scale * 2.1),
            ] {
                let pt = carrier
                    .evaluate(carrier.point([u, v]))
                    .expect("evaluated point");
                let alpha = u / radius;
                let phi = v / angular_scale;
                let expected = Point3::new(
                    origin[0] + (beside + radius * alpha.sin()) * phi.cos(),
                    origin[1] + (beside + radius * alpha.sin()) * phi.sin(),
                    origin[2] + along + sign * radius * alpha.cos(),
                );
                assert!(pt.distance(expected) < 1e-12);
            }
        }
    }
}
