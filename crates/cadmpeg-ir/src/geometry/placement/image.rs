// SPDX-License-Identifier: Apache-2.0
//! The image of a carrier under any placement, with the map of its parameters.
//!
//! [`super::placed_curve`] and [`super::placed_surface`] place a carrier only
//! where its parameters stay as they are. The image here can change them: a line
//! measures its parameter in length, and a scale or a reflection changes the
//! parameters of a plane, a cylinder and a cone.

use super::placed_plane;
use crate::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, EllipseCurve, HyperbolaCurve,
    LineCurve, ParabolaCurve, PrincipalAxes, SphereSurface, TorusSurface,
};
use crate::geometry::sampled::GeometryLayoutError;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::math::portable::Portable;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::{FinitePoint3, FiniteVector3, OrthonormalFrame3, UnitVector3};
use crate::transform::Transform;

pub(super) const SIMILARITY_TOLERANCE: f64 = 1.0e-9;

const SINGULARITY_TOLERANCE: f64 = 1.0e-12;

pub(super) fn snapped(value: f64, target: f64) -> f64 {
    if (value - target).abs() <= SIMILARITY_TOLERANCE * target.abs().max(1.0) {
        target
    } else {
        value
    }
}

/// The linear part of a placement.
#[derive(Debug, Clone, Copy)]
pub struct Linear {
    columns: [Vector3; 3],
    determinant: f64,
    similarity: Option<f64>,
}

impl Linear {
    /// The linear part of `transform`.
    #[must_use]
    pub fn of(transform: Transform) -> Self {
        let columns = transform.linear_columns().map(FiniteVector3::get);
        Self {
            columns,
            determinant: columns[0].dot(columns[1].cross(columns[2])),
            similarity: transform
                .similarity(SIMILARITY_TOLERANCE)
                .map(|similarity| snapped(similarity.scale.get(), 1.0)),
        }
    }

    /// Whether this part maps space onto a plane, a line or a point.
    #[must_use]
    pub fn singular(&self) -> bool {
        let bound = self.columns.iter().map(Vector3::norm).product::<f64>();
        self.determinant.abs() <= SINGULARITY_TOLERANCE * bound
    }

    /// Whether this part turns a right-handed frame into a left-handed one.
    #[must_use]
    pub fn reflects(&self) -> bool {
        self.determinant < 0.0
    }

    /// The factor by which this part scales every length, where it is one.
    #[must_use]
    pub const fn similarity(&self) -> Option<f64> {
        self.similarity
    }

    /// The linear map applied to `vector`.
    #[must_use]
    pub fn apply(&self, vector: Vector3) -> Vector3 {
        self.columns[0].scale(vector.x)
            + self.columns[1].scale(vector.y)
            + self.columns[2].scale(vector.z)
    }
}

/// The map from the parameters of a curve to those of its image.
#[derive(Debug, Clone, PartialEq)]
pub enum ParameterMap {
    /// `scale * t + shift`.
    Affine {
        /// The factor.
        scale: f64,
        /// The image of parameter 0.
        shift: f64,
    },
    /// Linear between consecutive pairs of a source and an image parameter.
    Piecewise(Vec<[f64; 2]>),
}

impl ParameterMap {
    /// The map that keeps every parameter.
    pub const IDENTITY: Self = Self::Affine {
        scale: 1.0,
        shift: 0.0,
    };

    fn at(&self, parameter: f64) -> f64 {
        match self {
            Self::Affine { scale, shift } => scale.mul_add(parameter, *shift),
            Self::Piecewise(breaks) => breaks
                .windows(2)
                .find(|pair| parameter <= pair[1][0])
                .or_else(|| breaks.windows(2).last())
                .map_or(parameter, |pair| {
                    let ([source, target], [next_source, next_target]) = (pair[0], pair[1]);
                    (parameter - source)
                        .mul_add((next_target - target) / (next_source - source), target)
                }),
        }
    }

    /// The images of the ends of an interval.
    #[must_use]
    pub fn interval(&self, [lower, upper]: [f64; 2]) -> [f64; 2] {
        [self.at(lower), self.at(upper)]
    }
}

/// The linear map from the parameters of a surface to those of its image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvMap {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
}

impl UvMap {
    /// The map that keeps every parameter pair.
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
    };

    /// A diagonal parameter map scaling `u` and `v`.
    #[must_use]
    pub const fn scaled(u: f64, v: f64) -> Self {
        Self {
            a: u,
            b: 0.0,
            c: 0.0,
            d: v,
        }
    }

    /// The `(u, v)` scale factors where this map is diagonal.
    #[must_use]
    pub fn diagonal_scales(self) -> Option<[f64; 2]> {
        self.is_diagonal().then_some([self.a, self.d])
    }

    /// The factor by which this map scales a signed area.
    #[must_use]
    pub fn determinant(self) -> f64 {
        self.a.mul_add(self.d, -(self.b * self.c))
    }

    /// Whether the image of an isoparametric line is isoparametric.
    #[must_use]
    pub fn is_diagonal(self) -> bool {
        self.b == 0.0 && self.c == 0.0
    }

    /// The image of `point`.
    #[must_use]
    pub fn apply(self, point: Point2) -> Point2 {
        Point2::new(
            self.a.mul_add(point.u, self.b * point.v),
            self.c.mul_add(point.u, self.d * point.v),
        )
    }
}

fn unit_frame(axis: Vector3, reference: Vector3) -> Result<(Vector3, Vector3), String> {
    let axis = UnitVector3::normalized(axis).ok_or("has a degenerate placed axis")?;
    let axis = *axis.as_raw();
    let reference = reference - axis.scale(reference.dot(axis));
    let reference =
        UnitVector3::normalized(reference).ok_or("has a degenerate placed reference")?;
    Ok((axis, *reference.as_raw()))
}

fn placed_point(transform: Transform, point: FinitePoint3) -> Result<Point3, String> {
    transform
        .apply_point(point.get())
        .map(FinitePoint3::get)
        .ok_or_else(|| "leaves the finite range".to_owned())
}

/// The image of `geometry` under `transform`, the map of its parameters, and the
/// construction that the image no longer states. A carrier without a stated form
/// that has an exact image is refused with the reason.
///
/// # Errors
///
/// Names what of the carrier has no image.
pub fn curve_image(
    geometry: &CurveGeometry,
    transform: Transform,
) -> Result<(CurveGeometry, ParameterMap, Option<String>), String> {
    match geometry {
        CurveGeometry::Procedural {
            construction,
            cache,
        } => {
            let cache = cache
                .as_ref()
                .ok_or("is a procedural carrier with no solved form")?;
            let (solved, map) = solved_curve_image(cache, transform)?;
            Ok((
                CurveGeometry::Solved(solved),
                map,
                Some(construction.as_str().to_owned()),
            ))
        }
        CurveGeometry::Solved(solved) => {
            let (solved, map) = solved_curve_image(solved, transform)?;
            Ok((CurveGeometry::Solved(solved), map, None))
        }
    }
}

fn solved_curve_image(
    geometry: &SolvedCurveGeometry,
    transform: Transform,
) -> Result<(SolvedCurveGeometry, ParameterMap), String> {
    let linear = Linear::of(transform);
    let invalid = |error: &str| format!("has no valid placed form: {error}");
    match geometry {
        SolvedCurveGeometry::Transformed(placed) => {
            let composed = transform
                .compose(*placed.transform())
                .map_err(|_| "composes to a non-finite transform".to_owned())?;
            solved_curve_image(placed.basis(), composed)
        }
        SolvedCurveGeometry::Line(line) => {
            let origin = placed_point(transform, line.origin())?;
            let image = linear.apply(*line.direction().as_raw());
            let length = image.norm();
            let line = LineCurve::try_new(origin, image.scale(1.0 / length)).map_err(invalid)?;
            Ok((
                SolvedCurveGeometry::Line(line),
                ParameterMap::Affine {
                    scale: snapped(length, 1.0),
                    shift: 0.0,
                },
            ))
        }
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            elliptic(
                placed_point(transform, circle.center())?,
                linear.apply(*circle.frame().reference().as_raw()),
                linear.apply(*circle.frame().binormal().as_raw()),
                [radius, radius],
            )
        }
        SolvedCurveGeometry::Ellipse(ellipse) => elliptic(
            placed_point(transform, ellipse.center())?,
            linear.apply(*ellipse.frame().reference().as_raw()),
            linear.apply(*ellipse.frame().binormal().as_raw()),
            [ellipse.major_radius().get(), ellipse.minor_radius().get()],
        ),
        SolvedCurveGeometry::Hyperbola(hyperbola) => {
            let center = placed_point(transform, hyperbola.center())?;
            let radii = [
                hyperbola.major_radius().get(),
                hyperbola.minor_radius().get(),
            ];
            let major = linear
                .apply(*hyperbola.frame().reference().as_raw())
                .scale(radii[0]);
            let minor = linear
                .apply(*hyperbola.frame().binormal().as_raw())
                .scale(radii[1]);
            // `A cosh t + B sinh t` is `A' cosh(t - t0) + B' sinh(t - t0)`
            // with `A' ⊥ B'` where `tanh 2 t0 = -2 A·B / (|A|² + |B|²)`.
            let shift = if similar_in_plane(major, minor, radii) {
                0.0
            } else {
                0.5 * (-2.0 * major.dot(minor) / (major.dot(major) + minor.dot(minor)))
                    .portable_atanh()
            };
            let (sinh, cosh) = (shift.portable_sinh(), shift.portable_cosh());
            let major_image = major.scale(cosh) + minor.scale(sinh);
            let minor_image = major.scale(sinh) + minor.scale(cosh);
            let (axis, reference) = unit_frame(major_image.cross(minor_image), major_image)?;
            let hyperbola = HyperbolaCurve::try_new(
                center,
                axis,
                reference,
                major_image.norm(),
                minor_image.norm(),
            )
            .map_err(invalid)?;
            Ok((
                SolvedCurveGeometry::Hyperbola(hyperbola),
                ParameterMap::Affine {
                    scale: 1.0,
                    shift: -shift,
                },
            ))
        }
        SolvedCurveGeometry::Parabola(parabola) => {
            let vertex = placed_point(transform, parabola.vertex())?;
            let focal = parabola.focal_distance().get();
            // `V + t² A + t B` with `A = f X`, `B = 2 f Y` restated as
            // `V' + f' τ² X' + 2 f' τ Y'` with `τ = α t + β`.
            let quadratic = linear
                .apply(*parabola.frame().reference().as_raw())
                .scale(focal);
            let linear_term = linear
                .apply(*parabola.frame().binormal().as_raw())
                .scale(2.0 * focal);
            let (axis, reference) = unit_frame(quadratic.cross(linear_term), quadratic)?;
            let binormal = axis.cross(reference);
            let along = linear_term.dot(reference);
            let across = linear_term.dot(binormal);
            let curvature = quadratic.norm();
            let (scale, shift) = if similar_in_plane(quadratic, linear_term, [1.0, 2.0]) {
                (1.0, 0.0)
            } else {
                (2.0 * curvature / across, along / across)
            };
            let focal = across * across / (4.0 * curvature);
            let offset =
                reference.scale(focal * shift * shift) + binormal.scale(2.0 * focal * shift);
            let vertex = Point3::new(
                vertex.x - offset.x,
                vertex.y - offset.y,
                vertex.z - offset.z,
            );
            let parabola =
                ParabolaCurve::try_new(vertex, axis, reference, focal).map_err(invalid)?;
            Ok((
                SolvedCurveGeometry::Parabola(parabola),
                ParameterMap::Affine { scale, shift },
            ))
        }
        SolvedCurveGeometry::Degenerate(degenerate) => Ok((
            SolvedCurveGeometry::Degenerate(
                DegenerateCurve::try_new(placed_point(transform, degenerate.point())?)
                    .map_err(invalid)?,
            ),
            ParameterMap::IDENTITY,
        )),
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let mut nurbs = nurbs.clone();
            nurbs.try_map_control_points(|_, point| {
                transform
                    .apply_point(point.get())
                    .ok_or_else(|| "leaves the finite range".to_owned())
            })?;
            Ok((SolvedCurveGeometry::Nurbs(nurbs), ParameterMap::IDENTITY))
        }
        SolvedCurveGeometry::Polyline(polyline) => {
            let mut polyline = polyline.clone();
            polyline
                .edit_samples(|samples| {
                    samples.edit_points(|point| {
                        *point = transform
                            .apply_point(*point)
                            .ok_or_else(|| {
                                GeometryLayoutError::EditRefused(
                                    "a placed polyline point is not finite".into(),
                                )
                            })?
                            .get();
                        Ok(())
                    })
                })
                .map_err(|error| invalid(&error.to_string()))?;
            Ok((
                SolvedCurveGeometry::Polyline(polyline),
                ParameterMap::IDENTITY,
            ))
        }
        SolvedCurveGeometry::Composite { .. } => {
            Err("is a transformed composite carrier, whose image its pieces state".to_owned())
        }
        SolvedCurveGeometry::Unknown { .. } => Err("has no exact form to place".to_owned()),
    }
}

fn similar_in_plane(x_image: Vector3, y_image: Vector3, radii: [f64; 2]) -> bool {
    let [x, y] = [x_image.norm(), y_image.norm()];
    x_image.dot(y_image).abs() <= SIMILARITY_TOLERANCE * x * y
        && (x * radii[1] - y * radii[0]).abs() <= SIMILARITY_TOLERANCE * x * radii[1]
}

fn elliptic(
    center: Point3,
    reference_image: Vector3,
    binormal_image: Vector3,
    radii: [f64; 2],
) -> Result<(SolvedCurveGeometry, ParameterMap), String> {
    let invalid = |error: &str| format!("has no valid placed form: {error}");
    let major = reference_image.scale(radii[0]);
    let minor = binormal_image.scale(radii[1]);
    let PrincipalAxes {
        major: major_image,
        minor: minor_image,
        phase: shift,
    } = if similar_in_plane(reference_image, binormal_image, [1.0, 1.0]) {
        PrincipalAxes {
            major,
            minor,
            phase: 0.0,
        }
    } else {
        PrincipalAxes::of_conjugate(major, minor)
    };
    let (axis, reference) = unit_frame(major_image.cross(minor_image), major_image)?;
    let major_radius = major_image.norm();
    let minor_radius = minor_image.norm().min(major_radius);
    let map = ParameterMap::Affine {
        scale: 1.0,
        shift: -shift,
    };
    if major_radius - minor_radius <= SIMILARITY_TOLERANCE * major_radius {
        let circle =
            CircleCurve::try_new(center, axis, reference, major_radius).map_err(invalid)?;
        return Ok((SolvedCurveGeometry::Circle(circle), map));
    }
    let ellipse = EllipseCurve::try_new(center, axis, reference, major_radius, minor_radius)
        .map_err(invalid)?;
    Ok((SolvedCurveGeometry::Ellipse(ellipse), map))
}

/// The image of `geometry` under `transform`, as [`curve_image`] gives that of a
/// curve. The normal that the parameters of the image state is that of the
/// image of the parameters, so a reflection turns it only where the map of the
/// parameters keeps their sense.
///
/// # Errors
///
/// Names what of the carrier has no image.
pub fn surface_image(
    geometry: &SurfaceGeometry,
    transform: Transform,
) -> Result<(SurfaceGeometry, UvMap, Option<String>), String> {
    match geometry {
        SurfaceGeometry::Procedural {
            construction,
            cache,
        } => {
            let cache = cache
                .as_ref()
                .ok_or("is a procedural carrier with no solved form")?;
            let (solved, map) = solved_surface_image(cache, transform)?;
            Ok((
                SurfaceGeometry::Solved(solved),
                map,
                Some(construction.as_str().to_owned()),
            ))
        }
        SurfaceGeometry::Solved(solved) => {
            let (solved, map) = solved_surface_image(solved, transform)?;
            Ok((SurfaceGeometry::Solved(solved), map, None))
        }
    }
}

/// [`surface_image`] of a solved carrier.
///
/// # Errors
///
/// Names what of the carrier has no image.
pub fn solved_surface_image(
    geometry: &SolvedSurfaceGeometry,
    transform: Transform,
) -> Result<(SolvedSurfaceGeometry, UvMap), String> {
    let linear = Linear::of(transform);
    let invalid = |error: &str| format!("has no valid placed form: {error}");
    let revolved = |frame: &OrthonormalFrame3| {
        let scale = linear.similarity.ok_or(
            "is a cylinder, cone, sphere or torus under a transform that is not a similarity",
        )?;
        let (axis, reference) = unit_frame(
            linear.apply(*frame.axis().as_raw()),
            linear.apply(*frame.reference().as_raw()),
        )?;
        let turn = if linear.determinant < 0.0 { -1.0 } else { 1.0 };
        Ok::<_, String>((axis, reference, scale, turn))
    };
    match geometry {
        SolvedSurfaceGeometry::Transformed(placed) => {
            let composed = transform
                .compose(*placed.transform())
                .map_err(|_| "composes to a non-finite transform".to_owned())?;
            solved_surface_image(placed.basis(), composed)
        }
        SolvedSurfaceGeometry::Plane(plane) => {
            let (plane, map) =
                placed_plane(transform, plane).ok_or("has no plane as its placed form")?;
            let [[length, shear, _], [_, height, _]] = map.affine_rows();
            Ok((
                SolvedSurfaceGeometry::Plane(plane),
                UvMap {
                    a: snapped(length, 1.0),
                    b: snapped(shear, 0.0),
                    c: 0.0,
                    d: snapped(height, 1.0),
                },
            ))
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let (axis, reference, scale, turn) = revolved(cylinder.frame())?;
            let cylinder = CylinderSurface::try_new(
                placed_point(transform, cylinder.origin())?,
                axis,
                reference,
                cylinder.radius().get() * scale,
            )
            .map_err(invalid)?;
            Ok((
                SolvedSurfaceGeometry::Cylinder(cylinder),
                UvMap::scaled(turn, scale),
            ))
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let (axis, reference, scale, turn) = revolved(cone.frame())?;
            let cone = ConeSurface::try_new(
                placed_point(transform, cone.origin())?,
                axis,
                reference,
                cone.radius().get() * scale,
                cone.ratio().get(),
                cone.half_angle().get(),
            )
            .map_err(invalid)?;
            Ok((
                SolvedSurfaceGeometry::Cone(cone),
                UvMap::scaled(turn, scale),
            ))
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let (axis, reference, scale, turn) = revolved(sphere.frame())?;
            let sphere = SphereSurface::try_new(
                placed_point(transform, sphere.center())?,
                axis,
                reference,
                sphere.radius().get() * scale,
            )
            .map_err(invalid)?;
            Ok((
                SolvedSurfaceGeometry::Sphere(sphere),
                UvMap::scaled(turn, 1.0),
            ))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let (axis, reference, scale, turn) = revolved(torus.frame())?;
            let placed = TorusSurface::try_new(
                placed_point(transform, torus.center())?,
                axis,
                reference,
                torus.major_radius().get() * scale,
                torus.minor_radius().get() * scale,
            )
            .map_err(invalid)?;
            let placed = TorusSurface::with_parameter_frame_reversed(
                placed.center(),
                *placed.frame(),
                placed.major_radius(),
                placed.minor_radius(),
                torus.parameter_frame_reversed(),
            );
            Ok((
                SolvedSurfaceGeometry::Torus(placed),
                UvMap::scaled(turn, 1.0),
            ))
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let mut nurbs = nurbs.clone();
            nurbs.try_map_control_points(|_, point| {
                transform
                    .apply_point(point.get())
                    .ok_or_else(|| "leaves the finite range".to_owned())
            })?;
            Ok((SolvedSurfaceGeometry::Nurbs(nurbs), UvMap::IDENTITY))
        }
        SolvedSurfaceGeometry::Polygonal(polygonal) => {
            let mut polygonal = polygonal.clone();
            let failure = |error: GeometryLayoutError| invalid(&error.to_string());
            polygonal
                .edit_vertices(|vertices| {
                    for vertex in vertices.iter_mut() {
                        *vertex = transform
                            .apply_point(*vertex)
                            .ok_or_else(|| {
                                GeometryLayoutError::EditRefused(
                                    "a placed vertex leaves the finite range".to_owned(),
                                )
                            })?
                            .get();
                    }
                    Ok(())
                })
                .map_err(failure)?;
            let stretch = linear
                .similarity
                .unwrap_or_else(|| transform.largest_stretch());
            if let Some(deflection) = polygonal.chordal_deflection() {
                polygonal
                    .set_chordal_deflection(deflection.get() * stretch)
                    .map_err(failure)?;
            }
            Ok((SolvedSurfaceGeometry::Polygonal(polygonal), UvMap::IDENTITY))
        }
        SolvedSurfaceGeometry::Unknown { .. } => Err("has no exact form to place".to_owned()),
    }
}
