//! Canonical frame readers for analytic surface carriers.
//!
//! The little-endian analytic surfaces (`e5` and `zero_entity`) stamp out the
//! same cylinder/cone/torus field sequences at different base offsets. Each
//! family positions a [`Cursor`] over its record payload and calls one of the
//! readers here; the reader decodes the canonical field sequence, admits its
//! scalar restrictions, and builds the [`SurfaceGeometry`] variant.
//!
//! These readers are little-endian. The big-endian inline analytic block
//! decoded by `crate::families::standard::records::decode_curved` has a different layout, endianness,
//! and axis reconstruction, and keeps its own reader.

pub(crate) mod charts;

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{
    Angle, NonNegativeLength, NonZeroLength, PositiveAngle, PositiveLength, PositiveReal,
};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};

use crate::wire::cursor::Cursor;

/// The map from the stored chart of a surface record to the parameters of its
/// carrier: `(stored - origin) * factor / divisor` on each axis.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChartMap {
    pub(crate) origin: [f64; 2],
    pub(crate) factor: [f64; 2],
    pub(crate) divisor: [f64; 2],
}

impl ChartMap {
    pub(crate) const IDENTITY: Self = Self {
        origin: [0.0; 2],
        factor: [1.0; 2],
        divisor: [1.0; 2],
    };

    /// The chart of a cone: arc lengths along the azimuth and slant lengths,
    /// with the origin of the carrier at the lower slant limit.
    pub(crate) fn cone(
        azimuth_sense: f64,
        angular_scale: PositiveReal,
        slant_origin: f64,
        radial_angle: f64,
    ) -> Self {
        Self {
            origin: [0.0, slant_origin],
            factor: [azimuth_sense, radial_angle.sin()],
            divisor: [angular_scale.get(), 1.0],
        }
    }

    /// A chart of arc lengths on circles with the radii `divisor`, with
    /// `azimuth_factor` as the sense or the scale of its azimuth.
    pub(crate) fn arc_lengths(azimuth_factor: f64, divisor: [f64; 2]) -> Self {
        Self {
            factor: [azimuth_factor, 1.0],
            divisor,
            ..Self::IDENTITY
        }
    }

    pub(crate) fn point(&self, stored: [f64; 2]) -> [f64; 2] {
        self.derivative(std::array::from_fn(|axis| stored[axis] - self.origin[axis]))
    }

    pub(crate) fn derivative(&self, stored: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|axis| stored[axis] * self.factor[axis] / self.divisor[axis])
    }
}

pub(crate) fn azimuth_sense(frame: &OrthonormalFrame3, direction_y: Vector3) -> f64 {
    let normal = frame.reference().as_raw().cross(direction_y);
    normal.dot(*frame.axis().as_raw()).signum()
}

pub(crate) fn periodic_angular_range_is_valid(range: [f64; 2], domain: [f64; 2]) -> bool {
    const TOLERANCE: f64 = 1.0e-11;
    let range_midpoint = (range[0] + range[1]) * 0.5;
    let domain_midpoint = (domain[0] + domain[1]) * 0.5;
    range[0] < range[1]
        && domain[0] < domain[1]
        && range[0] >= domain[0] - TOLERANCE
        && range[1] <= domain[1] + TOLERANCE
        && range[1] - range[0] <= std::f64::consts::TAU + TOLERANCE
        && cadmpeg_ir::scalar::is_full_turn(domain[1] - domain[0], TOLERANCE)
        && (range_midpoint - domain_midpoint).abs() <= TOLERANCE
}

pub(crate) fn angular_range_is_in_turn(range: [f64; 2], domain: [f64; 2]) -> bool {
    periodic_angular_range_is_valid(range, domain)
        || periodic_angular_range_is_valid(domain, domain)
            && domain[0] <= range[0]
            && range[0] < range[1]
            && range[1] <= domain[1]
}

pub(crate) fn cone_radius_at(
    reference_radius: f64,
    radial_angle: Angle,
    slant: f64,
) -> Option<NonNegativeLength> {
    const TOLERANCE: f64 = 1.0e-12;
    let radius = slant.mul_add(radial_angle.get().cos(), reference_radius);
    if radius.abs() <= TOLERANCE * reference_radius.abs().max(1.0) {
        return Some(NonNegativeLength::ZERO);
    }
    NonNegativeLength::new(radius)
}

pub(crate) fn torus_tube_range_is_valid(
    [major_radius, minor_radius]: [f64; 2],
    range: [f64; 2],
    domain: [f64; 2],
) -> bool {
    const TOLERANCE: f64 = 1.0e-12;
    if minor_radius <= major_radius {
        return periodic_angular_range_is_valid(range, domain);
    }
    let limit = (-major_radius / minor_radius).acos();
    let outer = (domain[0] + limit).abs() <= TOLERANCE && (domain[1] - limit).abs() <= TOLERANCE;
    let inner = (domain[0] - limit).abs() <= TOLERANCE
        && (domain[1] - (std::f64::consts::TAU - limit)).abs() <= TOLERANCE;
    range[0] < range[1]
        && range[0] >= domain[0] - TOLERANCE
        && range[1] <= domain[1] + TOLERANCE
        && (outer || inner)
}

/// The chart origin that a sphere record repeats: the lower end of the
/// full-turn chart whose middle is the middle of the azimuth range. A sphere
/// with angular ranges outside the turn or outside the poles has none.
pub(crate) fn sphere_chart_origin(
    azimuth_range: [f64; 2],
    latitude_range: [f64; 2],
    construction_radius: PositiveLength,
) -> Option<f64> {
    let middle = (azimuth_range[0] + azimuth_range[1]) * 0.5;
    let origin = construction_radius.get() * (middle - std::f64::consts::PI);
    (sphere_angular_ranges_are_valid(azimuth_range, latitude_range) && origin.is_finite())
        .then_some(origin)
}

pub(crate) fn sphere_angular_ranges_are_valid(
    azimuth_range: [f64; 2],
    latitude_range: [f64; 2],
) -> bool {
    const LATITUDE_END_EPS: f64 = 4.0 * f64::EPSILON * std::f64::consts::FRAC_PI_2;
    azimuth_range[0] < azimuth_range[1]
        && azimuth_range[1] - azimuth_range[0] <= std::f64::consts::TAU
        && -std::f64::consts::FRAC_PI_2 - LATITUDE_END_EPS <= latitude_range[0]
        && latitude_range[0] < latitude_range[1]
        && latitude_range[1] <= std::f64::consts::FRAC_PI_2 + LATITUDE_END_EPS
}

/// Whether a sphere class-`1d` great-circle pcurve maps intrinsic station `t`
/// to chart coordinate `U = chart_shift + direction * t` instead of `U = t`.
pub(crate) fn sphere_circle_uses_affine_station(equator_reflected: bool, direction: f64) -> bool {
    equator_reflected || direction < 0.0
}

/// Largest rounding of a repeated field of a sphere class-`1d` pcurve.
pub(crate) const SPHERE_CIRCLE_TOLERANCE: f64 = 1.0e-9;

/// Whether the affine and circle expressions of a sphere class-`1d` pcurve
/// agree with each other, with the chart scale of their sphere and with the
/// length of the latitude chart.
pub(crate) fn sphere_circle_expression_agrees(
    [_, direction, zero0]: [f64; 3],
    [scale, _, reciprocal, _, zero1]: [f64; 5],
    sphere_scale: f64,
    latitude_span: f64,
) -> bool {
    let near = |left: f64, right: f64| (left - right).abs() <= SPHERE_CIRCLE_TOLERANCE;
    direction.abs() == 1.0
        && zero0 == 0.0
        && zero1 == 0.0
        && scale > 0.0
        && near(scale, sphere_scale)
        && near(reciprocal, -direction / scale)
        && near(latitude_span, std::f64::consts::TAU * scale)
}

/// Whether a sphere class-`1d` pcurve's chart bounds stay inside the sphere's
/// azimuth range and start at its latitude chart origin.
pub(crate) fn sphere_circle_within_chart(
    u_bounds: [f64; 2],
    v0: f64,
    chart_scale: f64,
    azimuth_range: [f64; 2],
    chart_origin: f64,
    u_relative_tolerance: f64,
) -> bool {
    let surface_u_bounds = azimuth_range.map(|angle| chart_scale * angle);
    let u_scale = surface_u_bounds
        .into_iter()
        .chain(u_bounds)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let u_tolerance = u_relative_tolerance * u_scale;
    u_bounds[0] >= surface_u_bounds[0] - u_tolerance
        && u_bounds[1] <= surface_u_bounds[1] + u_tolerance
        && (v0 - chart_origin).abs() <= SPHERE_CIRCLE_TOLERANCE
}

/// The intrinsic stations that the affine map of a sphere class-`1d` pcurve
/// gives to the chart interval `range`.
pub(crate) fn sphere_circle_stations(
    range: [f64; 2],
    chart_shift: f64,
    direction: f64,
) -> Option<IncreasingParameterInterval> {
    let mut stations = range.map(|u| (u - chart_shift) * direction);
    if direction < 0.0 {
        stations.reverse();
    }
    IncreasingParameterInterval::new(stations)
}

/// Map an intrinsic station `t` on a sphere class-`1d` great-circle pcurve to
/// its length-valued chart coordinate `U`.
pub(crate) fn sphere_circle_chart_u(
    equator_reflected: bool,
    chart_shift: f64,
    direction: f64,
    station: f64,
) -> f64 {
    if sphere_circle_uses_affine_station(equator_reflected, direction) {
        direction.mul_add(station, chart_shift)
    } else {
        station
    }
}

pub(crate) fn cylinder_surface(
    origin: FinitePoint3,
    u: Vector3,
    v: Vector3,
    radius: PositiveLength,
) -> Option<(SurfaceGeometry, PositiveLength)> {
    let axis = UnitVector3::normalized(u.cross(v))?;
    let ref_direction = UnitVector3::normalized(u)?;
    Some((
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::new(
                origin,
                OrthonormalFrame3::from_units(axis, ref_direction)?,
                radius,
            ),
        )),
        radius,
    ))
}

pub(crate) fn cylinder_uvr(
    c: &mut Cursor,
    origin: FinitePoint3,
) -> Option<(SurfaceGeometry, PositiveLength)> {
    let u = c.vector3()?.get();
    let v = c.vector3()?.get();
    let radius = PositiveLength::new(c.f64()?.get())?;
    cylinder_surface(origin, u, v, radius)
}

pub(crate) fn cone_surface(
    origin: FinitePoint3,
    ref_direction: UnitVector3,
    axis: UnitVector3,
    stored_angle: f64,
    radius: f64,
) -> Option<(SurfaceGeometry, NonNegativeLength, PositiveAngle)> {
    let half_angle = std::f64::consts::FRAC_PI_2 - stored_angle;
    let frame = OrthonormalFrame3::from_units(axis, ref_direction)?;
    let radius = NonNegativeLength::new(radius)?;
    let half_angle = PositiveAngle::new(half_angle)?;
    if half_angle.get() >= std::f64::consts::FRAC_PI_2 {
        return None;
    }
    Some((
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
            cadmpeg_ir::geometry::analytic::ConeSurface::new(
                origin,
                frame,
                radius,
                PositiveReal::ONE,
                half_angle.into(),
            ),
        )),
        radius,
        half_angle,
    ))
}

/// Cone from origin, reference direction, axis, a stored polar angle, and a
/// radius, in that canonical order.
///
/// `c` is positioned at the origin. The reference direction immediately
/// follows the origin; a 24-byte block separates it from the axis. The stored
/// angle is the complement of the half-angle: `half_angle = π/2 − stored`.
///
/// Returns the built [`SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone)`]
/// with the nonnegative radius and acute positive half-angle of the shared layout.
pub(crate) fn cone_ozra(
    c: &mut Cursor,
) -> Option<(SurfaceGeometry, NonNegativeLength, PositiveAngle)> {
    let origin = c.point3()?;
    let ref_direction = c.unit3()?;
    c.skip(24)?;
    let axis = c.unit3()?;
    let stored_angle = c.f64()?;
    let radius = c.f64()?;
    cone_surface(
        origin,
        ref_direction,
        axis,
        stored_angle.get(),
        radius.get(),
    )
}

pub(crate) fn torus_surface(
    center: FinitePoint3,
    ref_direction: UnitVector3,
    axis: UnitVector3,
    major_radius: PositiveLength,
    minor_radius: PositiveLength,
) -> Option<(SurfaceGeometry, PositiveLength, PositiveLength)> {
    Some((
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::new(
                center,
                OrthonormalFrame3::from_units(axis, ref_direction)?,
                major_radius,
                NonZeroLength::from(minor_radius),
            ),
        )),
        major_radius,
        minor_radius,
    ))
}

/// Torus from center, reference direction, axis, major radius, and minor
/// radius, in that canonical order.
///
/// `c` is positioned at the center. The field layout matches [`cone_ozra`]:
/// the reference direction follows the center, a 24-byte block separates it
/// from the axis, and the two radii follow the axis.
///
/// Returns the built [`SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus)`] together with the
/// carrier's admitted positive radii.
pub(crate) fn torus_ozrr(
    c: &mut Cursor,
) -> Option<(SurfaceGeometry, PositiveLength, PositiveLength)> {
    let center = c.point3()?;
    let ref_direction = c.unit3()?;
    c.skip(24)?;
    let axis = c.unit3()?;
    let major_radius = PositiveLength::new(c.f64()?.get())?;
    let minor_radius = PositiveLength::new(c.f64()?.get())?;
    torus_surface(center, ref_direction, axis, major_radius, minor_radius)
}

#[cfg(test)]
mod tests {
    use super::{
        angular_range_is_in_turn, periodic_angular_range_is_valid, torus_tube_range_is_valid,
    };

    #[test]
    fn periodic_angular_range_accepts_full_turn_within_tolerance() {
        let tau = std::f64::consts::TAU;
        let eps = tau * 1.0e-12;
        assert!(periodic_angular_range_is_valid(
            [0.0, tau + eps],
            [eps * 0.5, tau + eps * 0.5],
        ));
        assert!(angular_range_is_in_turn(
            [0.0, tau + eps],
            [eps * 0.5, tau + eps * 0.5],
        ));
        assert!(!periodic_angular_range_is_valid(
            [0.0, tau + 1.0e-9],
            [0.0, tau + 1.0e-9],
        ));
    }

    #[test]
    fn torus_tube_range_accepts_outer_and_inner_spindle_arcs() {
        let major: f64 = 0.05;
        let minor: f64 = 0.90;
        let limit = (-major / minor).acos();
        let inner = [limit, std::f64::consts::TAU - limit];
        assert!(torus_tube_range_is_valid(
            [major, minor],
            [-limit, limit],
            [-limit, limit],
        ));
        assert!(torus_tube_range_is_valid([major, minor], inner, inner));
        assert!(!torus_tube_range_is_valid(
            [major, minor],
            [0.0, std::f64::consts::TAU],
            [0.0, std::f64::consts::TAU],
        ));
    }
}
