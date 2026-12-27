// SPDX-License-Identifier: Apache-2.0
//! The surface charts that the `b2`, `b3`, `b4` and `b5` records state with a
//! complete frame. Each reader takes the scalars of one payload, without the
//! lead byte that an object record puts before them.

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, PositiveAngle, PositiveLength, PositiveReal,
};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

use super::{
    angular_range_is_in_turn, azimuth_sense, cone_radius_at, periodic_angular_range_is_valid,
    sphere_chart_origin, torus_tube_range_is_valid, ChartMap,
};
use crate::checked::{
    ExactDeviation, ExactHypotUnitVector3, ExactUnitVector3, HypotLength, RelaxedDeviation,
    RelaxedUnitVector3, SquaredLength, UnitFrame3,
};
use crate::wire::cursor::Cursor;

/// The largest slant or radius that is the rounding of zero, in millimetres.
const ZERO_LENGTH_MM: f64 = 1.0e-12;
/// How far a repeated length or angle of an axis-mask cylinder can depart from
/// the one that it repeats.
const REPEATED: f64 = 1.0e-9;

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
        (payload.len() == 184).then_some(())?;
        let mut c = Cursor::new_at(payload, 0)?;
        let origin = c.point3()?;
        let direction_x = RelaxedUnitVector3::new(c.vector3()?.get().into())?;
        let direction_y = RelaxedUnitVector3::new(c.vector3()?.get().into())?;
        let axis = RelaxedUnitVector3::new(c.vector3()?.get().into())?;
        let radial_angle = PositiveAngle::new(c.f64()?.get())?;
        let reference_radius = c.f64()?;
        let angular_range = c.pair()?;
        let [mut slant_start, slant_end] = c.pair()?;
        if slant_start.abs() <= ZERO_LENGTH_MM {
            slant_start = 0.0;
        }
        let angular_scale = PositiveReal::new(c.f64()?.get())?;
        let slant_scale = c.f64()?;
        let slant_shift = c.f64()?;
        let angular_domain = c.pair()?;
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
        let stated = FinitePoint3::new(start).zip(radius).map(|(start, radius)| {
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
            surface: surface(stated)?,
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
        (payload.len() == 152).then_some(())?;
        let mut c = Cursor::new_at(payload, 0)?;
        let center = c.point3()?;
        let scaled = [c.vector3()?, c.vector3()?, c.vector3()?];
        let radius = PositiveLength::new(c.f64()?.get())?;
        let azimuth_range = c.pair()?;
        let latitude_range = c.pair()?;
        let construction_radius = PositiveLength::new(c.f64()?.get())?;
        let chart_origin = c.f64()?;
        let expected = sphere_chart_origin(azimuth_range, latitude_range, construction_radius)?;
        let rounding = (construction_radius.get()
            * (azimuth_range[0].abs() + azimuth_range[1].abs() + std::f64::consts::PI)
            + expected.abs())
            * f64::EPSILON;
        ((chart_origin.get() - expected).abs() <= rounding).then_some(())?;
        let unit = |scaled: cadmpeg_ir::units::FiniteVector3| {
            ExactHypotUnitVector3::from_scaled(scaled.get().into(), radius.get())
        };
        let [direction_x, direction_y, axis] = scaled.map(unit);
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
        (payload.len() == 200).then_some(())?;
        let mut c = Cursor::new_at(payload, 0)?;
        let center = c.point3()?;
        let direction_x = ExactUnitVector3::new(c.vector3()?.get().into())?;
        let direction_y = ExactUnitVector3::new(c.vector3()?.get().into())?;
        let axis = ExactUnitVector3::new(c.vector3()?.get().into())?;
        let major_radius = PositiveLength::new(c.f64()?.get())?;
        let minor_radius = PositiveLength::new(c.f64()?.get())?;
        let [major_range, major_domain, minor_range, minor_domain] =
            [c.pair()?, c.pair()?, c.pair()?, c.pair()?];
        let major_scale = PositiveReal::new(c.f64()?.get())?;
        let minor_scale = PositiveReal::new(c.f64()?.get())?;
        // A shift by a whole turn does not move a point.
        let major_shift = c.f64()?.get();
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

    pub(crate) fn chart(&self) -> ChartMap {
        ChartMap::arc_lengths(
            self.azimuth_sense(),
            [self.major_scale.get(), self.minor_scale.get()],
        )
    }
}

/// The start of a one-turn chart whose middle is the middle of `u_range`, in
/// arc lengths on a cylinder with the radius `radius`.
pub(crate) fn cylinder_range_origin(radius: f64, u_range: [f64; 2]) -> f64 {
    (u_range[0] + u_range[1]) * 0.5 - std::f64::consts::PI * radius
}

/// A cylinder whose record omits the zero components of its two radial
/// directions.
pub(crate) struct AxisMaskCylinder {
    pub(crate) surface: CylinderSurface,
    pub(crate) bounds: [[f64; 2]; 2],
    pub(crate) chart: ChartMap,
}

impl AxisMaskCylinder {
    pub(crate) fn read(payload: &[u8]) -> Option<Self> {
        use crate::layout::b2_axis_mask_cylinder_header as header;
        let mask = *payload.get(header::ZERO_MASK)?;
        (mask >> 6 == 0).then_some(())?;
        let origin = Cursor::new_at(payload, header::ORIGIN)?.point3()?;
        let mut view = View::over_retained(payload);
        view.seek(header::LEN)?;
        let mut components = [0.0; 6];
        for (bit, component) in components.iter_mut().enumerate() {
            if mask & (1 << bit) == 0 {
                *component = view.f64_le()?;
            }
        }
        let [ux, uy, uz, vx, vy, vz] = components;
        let frame = OrthonormalFrame3::completing(
            UnitVector3::new(Vector3::new(ux, uy, uz))?,
            UnitVector3::new(Vector3::new(vx, vy, vz))?,
        )?;
        let radius = PositiveLength::new(view.f64_le()?)?;
        let mut interval = || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
        let u = interval()?.endpoints();
        let v = interval()?.endpoints();
        let factor = match view.u8()? {
            3 => {
                let expected = cylinder_range_origin(radius.get(), u);
                ((view.f64_le()? - expected).abs() <= REPEATED).then_some(1.0)?
            }
            6 => PositiveReal::new(view.f64_le()?)?.get(),
            7 => 1.0,
            _ => return None,
        };
        let turn = (u[1] - u[0]) * factor / radius.get();
        (view.is_empty() && turn <= TAU + REPEATED).then(|| Self {
            surface: CylinderSurface::new(origin, frame, radius),
            bounds: [u, v],
            chart: ChartMap::arc_lengths(factor, [radius.get(), 1.0]),
        })
    }
}
