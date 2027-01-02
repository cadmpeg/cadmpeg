// SPDX-License-Identifier: Apache-2.0
//! The surface charts that the `b2`, `b3`, `b4`, `b5` and E5 records state with a
//! complete frame. Each reader takes the scalars of one payload, without the
//! lead byte that an object record puts before them.
//!
//! A `Payload` holds the scalars as they are stored, in one layout for all of
//! these records. A `Chart` is what the `b2` and `b5` records admit. An E5 record
//! has looser tolerances.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, PositiveAngle, PositiveLength, PositiveReal,
};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, OrthonormalFrame3, UnitVector3};

use super::{
    angular_range_is_in_turn, azimuth_sense, cone_radius_at, periodic_angular_range_is_valid,
    sphere_chart_origin, torus_tube_range_is_valid, ChartMap,
};
use crate::checked::{
    ExactDeviation, ExactHypotUnitVector3, ExactUnitVector3, HypotLength, RelaxedDeviation,
    RelaxedUnitVector3, SquaredLength, UnitFrame3,
};
use crate::wire::bytes::components_without_zeros;
use crate::wire::cursor::Cursor;

/// The largest slant or radius that is the rounding of zero, in millimetres.
const ZERO_LENGTH_MM: f64 = 1.0e-12;
/// How far the range origin of a cylinder can be from the middle of its range,
/// in millimetres.
const RANGE_ORIGIN_MM: f64 = 1.0e-9;
/// How much longer than one turn the range of a cylinder can be, in
/// millimetres.
const TURN_EXCESS_MM: f64 = 1.0e-6;

/// The stored scalars of a cone chart.
pub(crate) struct ConePayload {
    pub(crate) origin: FinitePoint3,
    /// The two radial directions and the axis.
    pub(crate) frame: [FiniteVector3; 3],
    pub(crate) radial_angle: f64,
    pub(crate) reference_radius: FiniteReal,
    pub(crate) angular_range: [f64; 2],
    pub(crate) slant_range: [f64; 2],
    pub(crate) angular_scale: f64,
    pub(crate) slant_scale: FiniteReal,
    pub(crate) slant_shift: FiniteReal,
    /// The last two scalars. They have no known meaning in an E5 record.
    angular_domain: Option<[f64; 2]>,
}

impl ConePayload {
    pub(crate) fn read(payload: &[u8]) -> Option<Self> {
        (payload.len() == 184).then_some(())?;
        let mut c = Cursor::new_at(payload, 0)?;
        Some(Self {
            origin: c.point3()?,
            frame: [c.vector3()?, c.vector3()?, c.vector3()?],
            radial_angle: c.f64()?.get(),
            reference_radius: c.f64()?,
            angular_range: c.pair()?,
            slant_range: c.pair()?,
            angular_scale: c.f64()?.get(),
            slant_scale: c.f64()?,
            slant_shift: c.f64()?,
            angular_domain: c.pair(),
        })
    }

    pub(crate) fn surface(
        &self,
    ) -> Option<(SolvedSurfaceGeometry, NonNegativeLength, PositiveAngle)> {
        let ref_direction = UnitVector3::normalized(self.frame[0].get())?;
        let axis = UnitVector3::normalized(self.frame[2].get())?;
        let (cadmpeg_ir::geometry::SurfaceGeometry::Solved(geometry), radius, half_angle) =
            super::cone_surface(
                self.origin,
                ref_direction,
                axis,
                self.radial_angle,
                self.reference_radius.get(),
            )?
        else {
            return None;
        };
        Some((geometry, radius, half_angle))
    }
}

/// The stored scalars of a cylinder chart that omits no zero. A short record
/// ends before the chart origin.
pub(crate) struct CylinderPayload {
    pub(crate) origin: FinitePoint3,
    /// The two radial directions.
    pub(crate) frame: [FiniteVector3; 2],
    pub(crate) radius: PositiveLength,
    pub(crate) u_range: [f64; 2],
    pub(crate) v_range: [f64; 2],
    /// The azimuth is `u * angular_factor / radius`.
    pub(crate) angular_factor: PositiveReal,
    pub(crate) axial_factor: FiniteReal,
    pub(crate) chart_origin: Option<FiniteReal>,
}

impl CylinderPayload {
    pub(crate) fn read(payload: &[u8]) -> Option<Self> {
        matches!(payload.len(), 128 | 136).then_some(())?;
        let mut c = Cursor::new_at(payload, 0)?;
        Some(Self {
            origin: c.point3()?,
            frame: [c.vector3()?, c.vector3()?],
            radius: PositiveLength::new(c.f64()?.get())?,
            u_range: c.pair()?,
            v_range: c.pair()?,
            angular_factor: PositiveReal::new(c.f64()?.get())?,
            axial_factor: c.f64()?,
            chart_origin: c.f64(),
        })
    }

    pub(crate) fn surface(&self) -> Option<cadmpeg_ir::geometry::SurfaceGeometry> {
        super::cylinder_surface(
            self.origin,
            self.frame[0].get(),
            self.frame[1].get(),
            self.radius,
        )
        .map(|(geometry, _)| geometry)
    }
}

/// The stored scalars of a sphere chart. The two radial directions and the pole
/// have the length `radius`. A short record ends before the chart origin.
pub(crate) struct SpherePayload {
    pub(crate) center: FinitePoint3,
    pub(crate) scaled_frame: [FiniteVector3; 3],
    pub(crate) radius: PositiveLength,
    azimuth_range: [f64; 2],
    latitude_range: [f64; 2],
    pub(crate) construction_radius: PositiveLength,
    pub(crate) chart_origin: Option<FiniteReal>,
    /// The chart origin that the ranges and the construction radius give.
    pub(crate) expected_origin: f64,
}

impl SpherePayload {
    pub(crate) fn read(payload: &[u8]) -> Option<Self> {
        matches!(payload.len(), 144 | 152).then_some(())?;
        let mut c = Cursor::new_at(payload, 0)?;
        let center = c.point3()?;
        let scaled_frame = [c.vector3()?, c.vector3()?, c.vector3()?];
        let radius = PositiveLength::new(c.f64()?.get())?;
        let azimuth_range = c.pair()?;
        let latitude_range = c.pair()?;
        let construction_radius = PositiveLength::new(c.f64()?.get())?;
        let chart_origin = match payload.len() {
            152 => Some(c.f64()?),
            _ => None,
        };
        Some(Self {
            center,
            scaled_frame,
            radius,
            azimuth_range,
            latitude_range,
            construction_radius,
            chart_origin,
            expected_origin: sphere_chart_origin(
                azimuth_range,
                latitude_range,
                construction_radius,
            )?,
        })
    }

    pub(crate) fn surface(&self) -> Option<cadmpeg_ir::geometry::SurfaceGeometry> {
        let [reference, _, pole] = self.scaled_frame;
        let frame = OrthonormalFrame3::from_units(
            UnitVector3::normalized(pole.get())?,
            UnitVector3::normalized(reference.get())?,
        )?;
        Some(cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::new(
                    self.center,
                    frame,
                    self.radius.into(),
                ),
            ),
        ))
    }
}

/// The stored scalars of a torus chart.
pub(crate) struct TorusPayload {
    center: FinitePoint3,
    /// The two radial directions and the axis.
    pub(crate) frame: [FiniteVector3; 3],
    major_radius: PositiveLength,
    minor_radius: PositiveLength,
    /// The range and the domain of the major angle, then of the minor angle.
    angles: [[f64; 2]; 4],
    /// The major and the minor radius of the torus that gave the chart.
    pub(crate) scales: [PositiveReal; 2],
    major_shift: f64,
}

impl TorusPayload {
    pub(crate) fn read(payload: &[u8]) -> Option<Self> {
        (payload.len() == 200).then_some(())?;
        let mut c = Cursor::new_at(payload, 0)?;
        Some(Self {
            center: c.point3()?,
            frame: [c.vector3()?, c.vector3()?, c.vector3()?],
            major_radius: PositiveLength::new(c.f64()?.get())?,
            minor_radius: PositiveLength::new(c.f64()?.get())?,
            angles: [c.pair()?, c.pair()?, c.pair()?, c.pair()?],
            scales: [
                PositiveReal::new(c.f64()?.get())?,
                PositiveReal::new(c.f64()?.get())?,
            ],
            major_shift: c.f64()?.get(),
        })
    }

    pub(crate) fn surface(&self) -> Option<cadmpeg_ir::geometry::SurfaceGeometry> {
        let ref_direction = UnitVector3::normalized(self.frame[0].get())?;
        let axis = UnitVector3::normalized(self.frame[2].get())?;
        super::torus_surface(
            self.center,
            ref_direction,
            axis,
            self.major_radius,
            self.minor_radius,
        )
        .map(|(geometry, _, _)| geometry)
    }
}

/// A cone in arc lengths along the azimuth and slant lengths. The slant is
/// zero at `origin`, where the radius is `reference_radius`.
///
/// The radius can be negative at the lower slant limit, and the chart then has
/// no surface. `Surface` is what the reader of a record makes of that.
#[derive(Debug, Clone)]
pub(crate) struct ConeChart<Surface = ConeSurface> {
    pub(crate) pos: usize,
    pub(crate) origin: FinitePoint3,
    pub(crate) frame: UnitFrame3<RelaxedDeviation, SquaredLength>,
    pub(crate) direction_y: RelaxedUnitVector3,
    pub(crate) radial_angle: PositiveAngle,
    pub(crate) reference_radius: FiniteReal,
    pub(crate) angular_range: IncreasingParameterInterval,
    pub(crate) slant_range: IncreasingParameterInterval,
    pub(crate) angular_scale: PositiveReal,
    pub(crate) slant_shift: FiniteReal,
    pub(crate) angular_domain: IncreasingParameterInterval,
    pub(crate) surface: Surface,
}

pub(crate) fn cone_angles_are_valid(
    radial_angle: f64,
    angular_range: [f64; 2],
    angular_domain: [f64; 2],
) -> bool {
    0.0 < radial_angle
        && radial_angle < FRAC_PI_2
        && angular_range_is_in_turn(angular_range, angular_domain)
}

impl<Surface> ConeChart<Surface> {
    pub(crate) fn read(
        pos: usize,
        payload: &[u8],
        surface: impl FnOnce(Option<ConeSurface>) -> Option<Surface>,
    ) -> Option<Self> {
        let stored = ConePayload::read(payload)?;
        let ConePayload {
            origin,
            frame,
            reference_radius,
            angular_range,
            slant_range: [mut slant_start, slant_end],
            slant_scale,
            slant_shift,
            ..
        } = stored;
        let [direction_x, direction_y, axis] =
            frame.map(|direction| RelaxedUnitVector3::new(direction.get().into()));
        let (direction_x, direction_y, axis) = (direction_x?, direction_y?, axis?);
        let radial_angle = PositiveAngle::new(stored.radial_angle)?;
        let angular_scale = PositiveReal::new(stored.angular_scale)?;
        let angular_domain = stored.angular_domain?;
        if slant_start.abs() <= ZERO_LENGTH_MM {
            slant_start = 0.0;
        }
        (slant_scale == FiniteReal::ONE
            && cone_angles_are_valid(radial_angle.get(), angular_range, angular_domain))
        .then_some(())?;
        let frame = UnitFrame3::beside_product(axis, direction_x, direction_y)?;
        let start = origin.get().translated(
            Vector3::from(frame.axis().get()),
            slant_start * radial_angle.get().sin(),
        );
        let radius = cone_radius_at(reference_radius.get(), radial_angle.into(), slant_start);
        let half_angle = Angle::new(FRAC_PI_2 - radial_angle.get())?;
        let solved = FinitePoint3::new(start).zip(radius).map(|(start, radius)| {
            ConeSurface::new(start, frame.into(), radius, PositiveReal::ONE, half_angle)
        });
        Some(Self {
            pos,
            origin,
            frame,
            direction_y,
            radial_angle,
            reference_radius,
            angular_range: IncreasingParameterInterval::new(angular_range)?,
            slant_range: IncreasingParameterInterval::new([slant_start, slant_end])?,
            angular_scale,
            slant_shift,
            angular_domain: IncreasingParameterInterval::new(angular_domain)?,
            surface: surface(solved)?,
        })
    }
}

impl ConeChart {
    fn azimuth_sense(&self) -> f64 {
        azimuth_sense(self.surface.frame(), Vector3::from(self.direction_y.get()))
    }

    /// Whether the azimuth runs clockwise about the axis.
    pub(crate) fn is_left_handed(&self) -> bool {
        self.azimuth_sense() < 0.0
    }

    pub(crate) fn chart(&self) -> ChartMap {
        ChartMap::cone(
            self.azimuth_sense(),
            self.angular_scale,
            self.slant_range.lower(),
            self.radial_angle.get(),
        )
    }

    /// The cone at `distance` outside this one, on the same chart.
    pub(crate) fn offset(self, distance: f64) -> Option<Self> {
        let moved = SolvedSurfaceGeometry::Cone(self.surface).analytic_offset(distance)?;
        let SolvedSurfaceGeometry::Cone(surface) = moved else {
            return None;
        };
        let shift = surface
            .origin()
            .get()
            .vector_from(self.surface.origin().get());
        let growth = surface.radius().get() - self.surface.radius().get();
        Some(Self {
            origin: FinitePoint3::new(self.origin.get().translated(shift, 1.0))?,
            reference_radius: FiniteReal::new(self.reference_radius.get() + growth)?,
            surface,
            ..self
        })
    }

    pub(crate) fn surface_from_apex(&self) -> Option<ConeSurface> {
        let height = self.reference_radius.get() * self.radial_angle.get().tan();
        let apex = self
            .origin
            .get()
            .translated(Vector3::from(self.frame.axis().get()), -height);
        Some(ConeSurface::new(
            FinitePoint3::new(apex)?,
            self.frame.into(),
            NonNegativeLength::ZERO,
            PositiveReal::ONE,
            self.surface.half_angle(),
        ))
    }
}

/// A sphere in arc lengths on circles with the radius `construction_radius`,
/// which is not `radius` for the offset of another sphere.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SphereChart {
    pub(crate) pos: usize,
    pub(crate) center: FinitePoint3,
    pub(crate) frame: UnitFrame3<ExactDeviation, HypotLength>,
    pub(crate) direction_y: ExactHypotUnitVector3,
    pub(crate) radius: PositiveLength,
    pub(crate) azimuth_range: IncreasingParameterInterval,
    pub(crate) latitude_range: IncreasingParameterInterval,
    pub(crate) construction_radius: PositiveLength,
    pub(crate) chart_origin: FiniteReal,
}

impl SphereChart {
    pub(crate) fn read(pos: usize, payload: &[u8]) -> Option<Self> {
        let SpherePayload {
            center,
            scaled_frame,
            radius,
            azimuth_range,
            latitude_range,
            construction_radius,
            chart_origin,
            expected_origin: expected,
        } = SpherePayload::read(payload)?;
        let chart_origin = chart_origin?;
        let crad = construction_radius.get();
        let origin_val = chart_origin.get();
        let rounding = (crad * (azimuth_range[0].abs() + azimuth_range[1].abs() + PI)
            + expected.abs())
            * (4.0 * f64::EPSILON);
        let half_turn = PI * crad;
        let u_lo = azimuth_range[0] * crad;
        let u_hi = azimuth_range[1] * crad;
        (u_lo * 0.5 >= origin_val * 0.5 - rounding * 0.5
            && u_hi * 0.5 <= origin_val * 0.5 + half_turn + rounding * 0.5)
            .then_some(())?;
        let [direction_x, direction_y, axis] = scaled_frame
            .map(|scaled| ExactHypotUnitVector3::from_scaled(scaled.get().into(), radius.get()));
        let direction_y = direction_y?;
        Some(Self {
            pos,
            center,
            frame: UnitFrame3::right_handed(axis?, direction_x?, direction_y)?,
            direction_y,
            radius,
            azimuth_range: IncreasingParameterInterval::new(azimuth_range)?,
            latitude_range: IncreasingParameterInterval::new(latitude_range)?,
            construction_radius,
            chart_origin,
        })
    }

    pub(crate) fn surface(&self) -> cadmpeg_ir::geometry::analytic::SphereSurface {
        cadmpeg_ir::geometry::analytic::SphereSurface::new(
            self.center,
            self.frame.into(),
            cadmpeg_ir::scalar::NonZeroLength::from(self.radius),
        )
    }

    pub(crate) fn chart(&self) -> ChartMap {
        ChartMap::arc_lengths(1.0, [self.construction_radius.get(); 2])
    }
}

/// A torus in arc lengths along both of its circles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TorusChart {
    pub(crate) pos: usize,
    pub(crate) center: FinitePoint3,
    pub(crate) frame: UnitFrame3<ExactDeviation, SquaredLength>,
    pub(crate) direction_y: ExactUnitVector3,
    pub(crate) major_radius: PositiveLength,
    pub(crate) minor_radius: PositiveLength,
    pub(crate) major_angular_range: IncreasingParameterInterval,
    pub(crate) major_angular_domain: IncreasingParameterInterval,
    pub(crate) minor_angular_range: IncreasingParameterInterval,
    pub(crate) minor_angular_domain: IncreasingParameterInterval,
    pub(crate) major_scale: PositiveReal,
    pub(crate) minor_scale: PositiveReal,
}

impl TorusChart {
    pub(crate) fn read(pos: usize, payload: &[u8]) -> Option<Self> {
        let TorusPayload {
            center,
            frame,
            major_radius,
            minor_radius,
            angles: [major_range, major_domain, minor_range, minor_domain],
            scales: [major_scale, minor_scale],
            major_shift,
        } = TorusPayload::read(payload)?;
        let [direction_x, direction_y, axis] =
            frame.map(|direction| ExactUnitVector3::new(direction.get().into()));
        let (direction_x, direction_y, axis) = (direction_x?, direction_y?, axis?);
        // A shift by a whole turn does not move a point.
        ((major_shift == 0.0 || major_shift == -TAU)
            && periodic_angular_range_is_valid(major_range, major_domain)
            && torus_tube_range_is_valid(
                [major_radius.get(), minor_radius.get()],
                minor_range,
                minor_domain,
            ))
        .then_some(())?;
        Some(Self {
            pos,
            center,
            frame: UnitFrame3::either_handed(axis, direction_x, direction_y)?,
            direction_y,
            major_radius,
            minor_radius,
            major_angular_range: IncreasingParameterInterval::new(major_range)?,
            major_angular_domain: IncreasingParameterInterval::new(major_domain)?,
            minor_angular_range: IncreasingParameterInterval::new(minor_range)?,
            minor_angular_domain: IncreasingParameterInterval::new(minor_domain)?,
            major_scale,
            minor_scale,
        })
    }

    fn azimuth_sense(&self) -> f64 {
        azimuth_sense(&self.frame.into(), Vector3::from(self.direction_y.get()))
    }

    /// Whether the major angle runs clockwise about the axis.
    pub(crate) fn is_left_handed(&self) -> bool {
        self.azimuth_sense() < 0.0
    }

    pub(crate) fn surface(&self) -> cadmpeg_ir::geometry::analytic::TorusSurface {
        cadmpeg_ir::geometry::analytic::TorusSurface::new(
            self.center,
            self.frame.into(),
            self.major_radius,
            cadmpeg_ir::scalar::NonZeroLength::from(self.minor_radius),
        )
    }

    pub(crate) fn chart(&self) -> ChartMap {
        ChartMap::arc_lengths(
            self.azimuth_sense(),
            [self.major_scale.get(), self.minor_scale.get()],
        )
    }
}

/// A cylinder whose record omits the zero components of its two radial
/// directions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CylinderChart {
    pub(crate) surface: CylinderSurface,
    pub(crate) bounds: [IncreasingParameterInterval; 2],
    /// Full-turn circumferential domain `[range_origin, range_origin + TAU * radius]`
    /// stated by tail-`03` cylinders; sheet-owned trims may run outside `bounds[0]`.
    pub(crate) u_domain: Option<IncreasingParameterInterval>,
    pub(crate) chart: ChartMap,
}

/// Outcome of framing and decoding a consolidated analytic record payload.
#[derive(Debug, Clone, Copy)]
pub(crate) enum FramedRecord<T> {
    NotAFrame,
    Invalid,
    Valid(T),
}

impl CylinderChart {
    pub(crate) fn read(payload: &[u8]) -> Option<Self> {
        match Self::read_framed(payload) {
            FramedRecord::Valid(chart) => Some(chart),
            FramedRecord::NotAFrame | FramedRecord::Invalid => None,
        }
    }

    /// Decode a `b2 03 28` cylinder payload, distinguishing unframed byte-scan
    /// hits (`NotAFrame`) from framed records with invalid fields (`Invalid`).
    pub(crate) fn read_framed(payload: &[u8]) -> FramedRecord<Self> {
        use crate::layout::b2_axis_mask_cylinder_header as header;
        let Some(&mask) = payload.get(header::ZERO_MASK) else {
            return FramedRecord::NotAFrame;
        };
        if mask.checked_shr(6) != Some(0) {
            return FramedRecord::NotAFrame;
        }
        let Ok(elided) = usize::try_from((mask & 0x3f).count_ones()) else {
            return FramedRecord::NotAFrame;
        };
        let Some(stored) = 6_usize.checked_sub(elided) else {
            return FramedRecord::NotAFrame;
        };
        let Some(tail_at) = stored
            .checked_mul(8)
            .and_then(|bytes| header::LEN.checked_add(bytes))
            .and_then(|at| at.checked_add(5 * 8))
        else {
            return FramedRecord::NotAFrame;
        };
        let tail_len = match payload.get(tail_at) {
            Some(3 | 6) => 9_usize,
            Some(7) => 1_usize,
            _ => return FramedRecord::NotAFrame,
        };
        if tail_at.checked_add(tail_len) != Some(payload.len()) {
            return FramedRecord::NotAFrame;
        }
        let parse = || -> Option<Self> {
            let origin = Cursor::new_at(payload, 0)?.point3()?;
            let mut view = View::over_retained(payload);
            view.seek(header::LEN)?;
            let reference = components_without_zeros(&mut view, mask)?;
            let transverse = components_without_zeros(&mut view, mask.checked_shr(3)?)?;
            let frame = OrthonormalFrame3::completing(
                UnitVector3::new(reference.into())?,
                UnitVector3::new(transverse.into())?,
            )?;
            let radius = PositiveLength::new(view.f64_le()?)?;
            let mut interval =
                || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
            let bounds = [interval()?, interval()?];
            let u = bounds[0].endpoints();
            let mut u_domain = None;
            let factor = match view.u8()? {
                3 => {
                    // Accept any finite range origin whose full-turn domain contains [u0, u1].
                    let range_origin = view.f64_le()?;
                    let half_turn = PI * radius.get();
                    let rounding = RANGE_ORIGIN_MM.max(
                        4.0 * f64::EPSILON * range_origin.abs().max(u[0].abs()).max(u[1].abs()),
                    );
                    (range_origin.is_finite()
                        && u[0] * 0.5 >= range_origin * 0.5 - rounding * 0.5
                        && u[1] * 0.5 <= range_origin * 0.5 + half_turn + rounding * 0.5)
                        .then_some(1.0)?;
                    u_domain = Some(IncreasingParameterInterval::new([
                        range_origin,
                        range_origin + TAU * radius.get(),
                    ])?);
                    1.0
                }
                6 => PositiveReal::new(view.f64_le()?)?.get(),
                7 => 1.0,
                _ => return None,
            };
            // Half of each length stays finite where the length itself does not.
            let half_range = (u[1] * 0.5 - u[0] * 0.5) * factor;
            let half_limit = PI * radius.get() + TURN_EXCESS_MM * 0.5;
            (view.is_empty() && half_range <= half_limit).then(|| Self {
                surface: CylinderSurface::new(origin, frame, radius),
                bounds,
                u_domain,
                chart: ChartMap::arc_lengths(factor, [radius.get(), 1.0]),
            })
        };
        match parse() {
            Some(chart) => FramedRecord::Valid(chart),
            None => FramedRecord::Invalid,
        }
    }
}
