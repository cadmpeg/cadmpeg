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

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{
    Angle, NonNegativeLength, NonZeroLength, PositiveAngle, PositiveLength, PositiveReal,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

use crate::wire::cursor::Cursor;

/// The sign of a stored azimuth about the axis of `frame`. The azimuth runs
/// from the reference direction to `direction_y`, which can be on either side.
pub(crate) fn azimuth_sense(frame: &OrthonormalFrame3, direction_y: Vector3) -> f64 {
    let normal = frame.reference().as_raw().cross(direction_y);
    normal.dot(*frame.axis().as_raw()).signum()
}

/// Validate an active angular interval and its centered full-turn chart domain.
pub(crate) fn periodic_angular_range_is_valid(range: [f64; 2], domain: [f64; 2]) -> bool {
    const TOLERANCE: f64 = 1.0e-12;
    let range_midpoint = (range[0] + range[1]) * 0.5;
    let domain_midpoint = (domain[0] + domain[1]) * 0.5;
    range[0] < range[1]
        && domain[0] < domain[1]
        && range[0] >= domain[0] - TOLERANCE
        && range[1] <= domain[1] + TOLERANCE
        && range[1] - range[0] <= std::f64::consts::TAU + TOLERANCE
        && ((domain[1] - domain[0]) - std::f64::consts::TAU).abs() <= TOLERANCE
        && (range_midpoint - domain_midpoint).abs() <= TOLERANCE
}

/// Whether `range` is an increasing angular interval inside the full-turn
/// `domain`.
pub(crate) fn angular_range_is_in_turn(range: [f64; 2], domain: [f64; 2]) -> bool {
    periodic_angular_range_is_valid(range, domain)
        || periodic_angular_range_is_valid(domain, domain)
            && domain[0] <= range[0]
            && range[0] < range[1]
            && range[1] <= domain[1]
}

/// The radius of a cone at the slant coordinate `slant` from the circle of
/// `reference_radius`, on rulings at `radial_angle` from the radial plane.
/// `None` beyond the apex.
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

/// Validate an active tube-angle interval of a torus and its chart domain. A
/// tube that crosses the axis has the arc outside the axis as its domain.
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
    range[0] < range[1]
        && range[0] >= domain[0] - TOLERANCE
        && range[1] <= domain[1] + TOLERANCE
        && (domain[0] + limit).abs() <= TOLERANCE
        && (domain[1] - limit).abs() <= TOLERANCE
}

/// Validate the active azimuth and latitude intervals of a sphere chart.
pub(crate) fn sphere_angular_ranges_are_valid(
    azimuth_range: [f64; 2],
    latitude_range: [f64; 2],
) -> bool {
    azimuth_range[0] < azimuth_range[1]
        && azimuth_range[1] - azimuth_range[0] <= std::f64::consts::TAU
        && -std::f64::consts::FRAC_PI_2 <= latitude_range[0]
        && latitude_range[0] < latitude_range[1]
        && latitude_range[1] <= std::f64::consts::FRAC_PI_2
}

/// Whether a sphere class-`1d` great-circle pcurve maps intrinsic station `t`
/// to chart coordinate `U = chart_shift + direction * t` instead of `U = t`.
pub(crate) fn sphere_circle_uses_affine_station(equator_reflected: bool, direction: f64) -> bool {
    equator_reflected || direction < 0.0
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

/// Cylinder from an already-decoded `origin` plus a direction frame.
///
/// Reads two direction rows `u`, `v` then the radius from `c`, which must be
/// positioned at the first row (the row block is contiguous in every family,
/// but its offset relative to `origin` is not, so the caller reads `origin`
/// and positions `c` itself). The axis is `u × v` normalised and the
/// zero-azimuth reference is `u` normalised; both fail on a degenerate frame.
///
/// The returned radius is the carrier's admitted positive radius.
pub(crate) fn cylinder_uvr(
    c: &mut Cursor,
    origin: FinitePoint3,
) -> Option<(SurfaceGeometry, PositiveLength)> {
    let u = c.vector3()?.get();
    let v = c.vector3()?.get();
    let radius = PositiveLength::new(c.f64()?.get())?;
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
    let half_angle = std::f64::consts::FRAC_PI_2 - stored_angle.get();
    let frame = OrthonormalFrame3::from_units(axis, ref_direction)?;
    let radius = NonNegativeLength::new(radius.get())?;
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
