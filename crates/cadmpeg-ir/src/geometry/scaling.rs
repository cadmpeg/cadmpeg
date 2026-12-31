// SPDX-License-Identifier: Apache-2.0
//! Unit scaling of solved carriers.
//!
//! A positive scale multiplies every length of a carrier and keeps its
//! directions, angles, ratios and parameterization. A scaled value is tested
//! only for what scaling can break: a coordinate or length that overflows, and
//! a positive or nonzero length that rounds to zero. Rounding is monotone, so
//! signs and non-strict orders are kept, and the inline basis chain of a
//! placement is kept, so none of them is tested again.

use super::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, HyperbolaCurve, LineCurve,
    ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use super::nurbs::{NurbsError, NurbsSurface};
use super::sampled::GeometryLayoutError;
use super::{
    CurveLeafMut, InlineCurve, InlineSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceLeafMut,
};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::ids::{CurveId, SurfaceId};
use crate::scalar::FinitePoint3;
use crate::scalar::{NonNegativeLength, NonZeroLength, PositiveLength, PositiveReal};
use crate::transform::Transform;

/// Where the units of the two parameters of a procedural surface come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProceduralSurfaceUnits<'a> {
    /// One parameter is that of the directrix curve: `u`, or `v` where
    /// `transposed`. The other has the unit `across`.
    Directrix {
        /// The directrix.
        curve: &'a CurveId,
        /// Whether the directrix parameter is `v`.
        transposed: bool,
        /// The unit of the other parameter.
        across: ParameterUnit,
    },
    /// Both parameters are those of this support surface.
    Support(&'a SurfaceId),
    /// The definition states both units.
    Stated([ParameterUnit; 2]),
}

impl<'a> ProceduralSurfaceUnits<'a> {
    /// The source of the units of a surface with this definition. `None`
    /// where the definition does not tell.
    #[must_use]
    pub fn of(definition: &'a ProceduralSurfaceDefinition) -> Option<Self> {
        use ProceduralSurfaceDefinition as Definition;
        let directrix = |curve, transposed, across| Self::Directrix {
            curve,
            transposed,
            across,
        };
        Some(match definition {
            // The direction vector of a sweep scales with the length unit.
            Definition::Extrusion(payload) => {
                directrix(payload.directrix(), false, ParameterUnit::Unitless)
            }
            Definition::LinearSweep(payload) => {
                directrix(payload.directrix(), false, ParameterUnit::Unitless)
            }
            Definition::AxisRevolution(payload) => {
                directrix(payload.directrix(), true, ParameterUnit::Angle)
            }
            Definition::Revolution(payload) => directrix(
                payload.directrix(),
                *payload.transposed(),
                ParameterUnit::Angle,
            ),
            Definition::Offset(payload) => Self::Support(payload.support()),
            Definition::ParallelOffset(payload) => Self::Support(payload.support()),
            Definition::Subset(payload) => Self::Support(payload.support()),
            Definition::SubSurface(payload) => Self::Support(payload.support()),
            Definition::CurveBounded { support, .. } => Self::Support(support),
            Definition::Replica { source, .. } => Self::Support(source),
            Definition::DegenerateTorus { .. } => {
                Self::Stated([ParameterUnit::Angle, ParameterUnit::Angle])
            }
            _ => return None,
        })
    }
}

/// The physical unit of a curve or surface chart parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterUnit {
    /// Scales with the length unit.
    Length,
    /// Scales with the angle unit.
    Angle,
    /// Dimensionless parameter.
    Unitless,
}

impl ParameterUnit {
    /// Returns the scale factor for this parameter unit.
    #[must_use]
    pub const fn scale(self, length_scale: f64, angle_scale: f64) -> f64 {
        match self {
            Self::Length => length_scale,
            Self::Angle => angle_scale,
            Self::Unitless => 1.0,
        }
    }

    /// Returns the positive scale factor for this parameter unit.
    #[must_use]
    pub const fn scale_positive(
        self,
        length_scale: PositiveReal,
        angle_scale: PositiveReal,
    ) -> PositiveReal {
        match self {
            Self::Length => length_scale,
            Self::Angle => angle_scale,
            Self::Unitless => PositiveReal::ONE,
        }
    }

    /// Parameter unit of a solved curve carrier. `None` for wrappers or
    /// compounds whose unit depends on their inner geometry.
    #[must_use]
    pub const fn of_solved_curve(geometry: &SolvedCurveGeometry) -> Option<Self> {
        match geometry {
            SolvedCurveGeometry::Line(_) => Some(Self::Length),
            SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => Some(Self::Angle),
            SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
            | SolvedCurveGeometry::Nurbs(_)
            | SolvedCurveGeometry::Polyline(_) => Some(Self::Unitless),
            SolvedCurveGeometry::Transformed(_)
            | SolvedCurveGeometry::Degenerate(_)
            | SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Unknown { .. } => None,
        }
    }

    /// The units of `u` and `v` on a solved surface carrier. `None` for a
    /// placed or unknown carrier.
    #[must_use]
    pub const fn of_solved_surface(geometry: &SolvedSurfaceGeometry) -> Option<[Self; 2]> {
        match geometry {
            SolvedSurfaceGeometry::Plane(_) => Some([Self::Length, Self::Length]),
            SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_) => {
                Some([Self::Angle, Self::Length])
            }
            SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_) => {
                Some([Self::Angle, Self::Angle])
            }
            SolvedSurfaceGeometry::Nurbs(_) | SolvedSurfaceGeometry::Polygonal(_) => {
                Some([Self::Unitless, Self::Unitless])
            }
            SolvedSurfaceGeometry::Transformed(_) | SolvedSurfaceGeometry::Unknown { .. } => None,
        }
    }

    /// Parameter unit of a pcurve carrier, or `None` for a wrapper whose unit
    /// comes from its basis curve.
    #[must_use]
    pub const fn of_pcurve(geometry: &super::pcurve::PcurveGeometry) -> Option<Self> {
        use super::pcurve::PcurveGeometry;
        match geometry {
            PcurveGeometry::Circle(_)
            | PcurveGeometry::Ellipse(_)
            | PcurveGeometry::Harmonic(_)
            | PcurveGeometry::SphericalGreatCircle(_) => Some(Self::Angle),
            PcurveGeometry::Offset(_)
            | PcurveGeometry::Transformed(_)
            | PcurveGeometry::Trimmed(_) => None,
            PcurveGeometry::Line(_)
            | PcurveGeometry::Parabola(_)
            | PcurveGeometry::Hyperbola(_)
            | PcurveGeometry::Hyperbolic(_)
            | PcurveGeometry::PolarHarmonic(_)
            | PcurveGeometry::Nurbs { .. }
            | PcurveGeometry::PolarNurbs { .. } => Some(Self::Unitless),
        }
    }
}

/// A unit scaling that a solved carrier refuses.
#[derive(Debug, Clone, PartialEq)]
pub enum ScaleRefusal {
    /// A scaled analytic field is refused; the text names the field and its
    /// condition.
    Field(&'static str),
    /// A scaled NURBS control point is refused.
    ControlPoints(NurbsError),
    /// A scaled vertex, sample point or chordal deviation of a sampled
    /// carrier is refused.
    Samples(GeometryLayoutError),
    /// A scaled placement translation is not finite.
    Translation,
}

enum ScalingError {
    Geometry(ScaleRefusal),
    Resource(cadmpeg_core::CodecError),
}
impl From<ScaleRefusal> for ScalingError {
    fn from(error: ScaleRefusal) -> Self {
        Self::Geometry(error)
    }
}
impl From<cadmpeg_core::CodecError> for ScalingError {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        Self::Resource(error)
    }
}
fn settled<T>(
    scaled: T,
    outcome: Result<(), ScalingError>,
) -> Result<Result<T, ScaleRefusal>, cadmpeg_core::CodecError> {
    match outcome {
        Ok(()) => Ok(Ok(scaled)),
        Err(ScalingError::Geometry(error)) => Ok(Err(error)),
        Err(ScalingError::Resource(error)) => Err(error),
    }
}

fn scaled_point(
    point: FinitePoint3,
    scale: PositiveReal,
    field: &'static str,
) -> Result<FinitePoint3, ScaleRefusal> {
    point.scaled(scale).ok_or(ScaleRefusal::Field(field))
}

pub(crate) fn scale_finite_points<'a, E>(
    points: impl Iterator<Item = &'a mut FinitePoint3>,
    scale: PositiveReal,
    mut on_non_finite: impl FnMut() -> E,
) -> Result<(), E> {
    for point in points {
        *point = point.scaled(scale).ok_or_else(&mut on_non_finite)?;
    }
    Ok(())
}

trait ScalableLength: Copy {
    fn scale_checked(self, scale: PositiveReal) -> Option<Self>;
}
impl ScalableLength for PositiveLength {
    fn scale_checked(self, scale: PositiveReal) -> Option<Self> {
        Self::new(self.get() * scale.get())
    }
}
impl ScalableLength for NonZeroLength {
    fn scale_checked(self, scale: PositiveReal) -> Option<Self> {
        Self::new(self.get() * scale.get())
    }
}
impl ScalableLength for NonNegativeLength {
    fn scale_checked(self, scale: PositiveReal) -> Option<Self> {
        self.scaled(scale)
    }
}

fn scaled_length<L: ScalableLength>(
    length: L,
    scale: PositiveReal,
    field: &'static str,
) -> Result<L, ScaleRefusal> {
    length
        .scale_checked(scale)
        .ok_or(ScaleRefusal::Field(field))
}

fn scale_framed_one<L: ScalableLength, T>(
    origin: FinitePoint3,
    frame: crate::scalar::OrthonormalFrame3,
    length: L,
    scale: PositiveReal,
    errs: [&'static str; 2],
    build: impl FnOnce(FinitePoint3, crate::scalar::OrthonormalFrame3, L) -> T,
) -> Result<T, ScaleRefusal> {
    Ok(build(
        scaled_point(origin, scale, errs[0])?,
        frame,
        scaled_length(length, scale, errs[1])?,
    ))
}

fn scale_framed_two<L1: ScalableLength, L2: ScalableLength, T>(
    origin: FinitePoint3,
    frame: crate::scalar::OrthonormalFrame3,
    major: L1,
    minor: L2,
    scale: PositiveReal,
    errs: [&'static str; 3],
    build: impl FnOnce(FinitePoint3, crate::scalar::OrthonormalFrame3, L1, L2) -> T,
) -> Result<T, ScaleRefusal> {
    Ok(build(
        scaled_point(origin, scale, errs[0])?,
        frame,
        scaled_length(major, scale, errs[1])?,
        scaled_length(minor, scale, errs[2])?,
    ))
}

trait ScalableCarrier: Sized {
    fn split_placed_mut(&mut self) -> Option<(&mut Self, &mut Transform)>;
    fn scale_leaf(&mut self, scale: PositiveReal) -> Result<(), ScaleRefusal>;
}

fn scale_carrier_owned<T: ScalableCarrier>(
    mut carrier: T,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scale: PositiveReal,
) -> Result<Result<T, ScaleRefusal>, cadmpeg_core::CodecError> {
    let outcome = scale_carrier_in_place(&mut carrier, ctx, scale);
    settled(carrier, outcome)
}

fn scale_carrier<T: ScalableCarrier + Clone>(
    carrier: &T,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scale: PositiveReal,
) -> Result<Result<T, ScaleRefusal>, cadmpeg_core::CodecError> {
    scale_carrier_owned(carrier.clone(), ctx, scale)
}

fn scale_carrier_in_place<T: ScalableCarrier>(
    carrier: &mut T,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scale: PositiveReal,
) -> Result<(), ScalingError> {
    let Some((basis, transform)) = carrier.split_placed_mut() else {
        return carrier.scale_leaf(scale).map_err(ScalingError::from);
    };
    let _depth = ctx.enter_nested("IR geometry unit scaling nesting")?;
    scale_carrier_in_place(basis, ctx, scale)?;
    *transform = transform
        .scaled_translation(scale)
        .ok_or(ScaleRefusal::Translation)?;
    Ok(())
}

#[inline(never)]
fn scale_curve_leaf(leaf: CurveLeafMut<'_>, scale: PositiveReal) -> Result<(), ScaleRefusal> {
    match leaf {
        CurveLeafMut::Line(line) => {
            *line = LineCurve::new(
                scaled_point(
                    line.origin(),
                    scale,
                    "scaled LineCurve.origin must be finite",
                )?,
                line.direction(),
            );
        }
        CurveLeafMut::Circle(circle) => {
            *circle = scale_framed_one(
                circle.center(),
                *circle.frame(),
                circle.radius(),
                scale,
                [
                    "CircleCurve.center must be finite",
                    "CircleCurve.radius must be positive and finite",
                ],
                CircleCurve::new,
            )?;
        }
        CurveLeafMut::Ellipse(ellipse) => {
            *ellipse = ellipse.scaled(scale).map_err(ScaleRefusal::Field)?;
        }
        CurveLeafMut::Parabola(parabola) => {
            *parabola = scale_framed_one(
                parabola.vertex(),
                *parabola.frame(),
                parabola.focal_distance(),
                scale,
                [
                    "ParabolaCurve.vertex must be finite",
                    "ParabolaCurve.focal_distance must be positive and finite",
                ],
                ParabolaCurve::new,
            )?;
        }
        CurveLeafMut::Hyperbola(hyperbola) => {
            *hyperbola = scale_framed_two(
                hyperbola.center(),
                *hyperbola.frame(),
                hyperbola.major_radius(),
                hyperbola.minor_radius(),
                scale,
                [
                    "HyperbolaCurve.center must be finite",
                    "HyperbolaCurve.major_radius must be positive and finite",
                    "HyperbolaCurve.minor_radius must be positive and finite",
                ],
                HyperbolaCurve::new,
            )?;
        }
        CurveLeafMut::Nurbs(value) => value
            .scale_points(scale)
            .map_err(ScaleRefusal::ControlPoints)?,
        CurveLeafMut::Polyline(value) => {
            value.scale_points(scale).map_err(ScaleRefusal::Samples)?;
        }
    }
    Ok(())
}

#[inline(never)]
fn scale_surface_leaf(leaf: SurfaceLeafMut<'_>, scale: PositiveReal) -> Result<(), ScaleRefusal> {
    match leaf {
        SurfaceLeafMut::Plane(plane) => {
            *plane = PlaneSurface::new(
                scaled_point(plane.origin(), scale, "PlaneSurface.origin must be finite")?,
                *plane.frame(),
            );
        }
        SurfaceLeafMut::Cylinder(cylinder) => {
            *cylinder = scale_framed_one(
                cylinder.origin(),
                *cylinder.frame(),
                cylinder.radius(),
                scale,
                [
                    "CylinderSurface.origin must be finite",
                    "CylinderSurface.radius must be positive and finite",
                ],
                CylinderSurface::new,
            )?;
        }
        SurfaceLeafMut::Cone(cone) => {
            let (ratio, half_angle) = (cone.ratio(), cone.half_angle());
            *cone = scale_framed_one(
                cone.origin(),
                *cone.frame(),
                cone.radius(),
                scale,
                [
                    "ConeSurface.origin must be finite",
                    "ConeSurface.radius must be nonnegative and finite",
                ],
                |origin, frame, radius| ConeSurface::new(origin, frame, radius, ratio, half_angle),
            )?;
        }
        SurfaceLeafMut::Sphere(sphere) => {
            *sphere = scale_framed_one(
                sphere.center(),
                *sphere.frame(),
                sphere.radius(),
                scale,
                [
                    "SphereSurface.center must be finite",
                    "SphereSurface.radius must be finite and nonzero",
                ],
                SphereSurface::new,
            )?;
        }
        SurfaceLeafMut::Torus(torus) => {
            let reversed = torus.parameter_frame_reversed();
            *torus = scale_framed_two(
                torus.center(),
                *torus.frame(),
                torus.major_radius(),
                torus.minor_radius(),
                scale,
                [
                    "TorusSurface.center must be finite",
                    "TorusSurface.major_radius must be positive and finite",
                    "TorusSurface.minor_radius must be finite and nonzero",
                ],
                |center, frame, major, minor| {
                    TorusSurface::with_parameter_frame_reversed(
                        center, frame, major, minor, reversed,
                    )
                },
            )?;
        }
        SurfaceLeafMut::Nurbs(value) => scale_nurbs_surface(value, scale)?,
        SurfaceLeafMut::Polygonal(value) => {
            value.scale_points(scale).map_err(ScaleRefusal::Samples)?;
        }
    }
    Ok(())
}

macro_rules! impl_scalable_carrier {
    ($ty:ty, |$s:ident, $scale:ident| $leaf:expr) => {
        impl ScalableCarrier for $ty {
            fn split_placed_mut(&mut self) -> Option<(&mut Self, &mut Transform)> {
                match self {
                    Self::Transformed(placed) => Some((placed.basis.as_mut(), &mut placed.transform)),
                    _ => None,
                }
            }
            fn scale_leaf(&mut $s, $scale: PositiveReal) -> Result<(), ScaleRefusal> {
                $leaf
            }
        }
    };
}

impl_scalable_carrier!(SolvedCurveGeometry, |self, scale| {
    if let Some(leaf) = self.leaf_mut() {
        return scale_curve_leaf(leaf, scale);
    }
    if let Self::Degenerate(degenerate) = self {
        *degenerate = DegenerateCurve::new(scaled_point(
            degenerate.point(),
            scale,
            "DegenerateCurve.point must be finite",
        )?);
    }
    Ok(())
});

impl_scalable_carrier!(SolvedSurfaceGeometry, |self, scale| {
    if let Some(leaf) = self.leaf_mut() {
        scale_surface_leaf(leaf, scale)?;
    }
    Ok(())
});

impl ScalableCarrier for InlineCurve {
    fn split_placed_mut(&mut self) -> Option<(&mut Self, &mut Transform)> {
        match self {
            Self::Transformed { basis, transform } => Some((basis.as_mut(), transform)),
            _ => None,
        }
    }
    fn scale_leaf(&mut self, scale: PositiveReal) -> Result<(), ScaleRefusal> {
        if let Some(leaf) = self.leaf_mut() {
            scale_curve_leaf(leaf, scale)?;
        }
        Ok(())
    }
}

impl ScalableCarrier for InlineSurface {
    fn split_placed_mut(&mut self) -> Option<(&mut Self, &mut Transform)> {
        match self {
            Self::Transformed { basis, transform } => Some((basis.as_mut(), transform)),
            _ => None,
        }
    }
    fn scale_leaf(&mut self, scale: PositiveReal) -> Result<(), ScaleRefusal> {
        if let Some(leaf) = self.leaf_mut() {
            scale_surface_leaf(leaf, scale)?;
        }
        Ok(())
    }
}

impl SolvedSurfaceGeometry {
    /// The carrier with every length times `scale`.
    ///
    /// An origin or center is refused before a radius, and a major radius
    /// before a minor one. A placement scales its basis before its
    /// translation and keeps its nesting depth, because the scaled basis has
    /// the variant chain of the basis.
    pub fn scaled(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, cadmpeg_core::CodecError> {
        scale_carrier(self, ctx, scale)
    }

    /// Scale an owned carrier without copying its retained text, rows or placement boxes.
    /// Resource refusal is separate from the geometric refusal. Refused candidates are consumed.
    pub fn scaled_owned(
        self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, cadmpeg_core::CodecError> {
        scale_carrier_owned(self, ctx, scale)
    }
}

impl SolvedCurveGeometry {
    /// The carrier with every length times `scale`.
    ///
    /// A center, origin or vertex is refused before a radius or focal
    /// distance, and a major radius before a minor one. A placement scales
    /// its basis before its translation and keeps its nesting depth, because
    /// the scaled basis has the variant chain of the basis. A composite curve
    /// holds references to other curves and no length of its own.
    pub fn scaled(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, cadmpeg_core::CodecError> {
        scale_carrier(self, ctx, scale)
    }

    /// Scale an owned carrier without copying its retained text, rows or placement boxes.
    /// Resource refusal is separate from the geometric refusal. Refused candidates are consumed.
    pub fn scaled_owned(
        self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, cadmpeg_core::CodecError> {
        scale_carrier_owned(self, ctx, scale)
    }
}

impl InlineCurve {
    /// The carrier with every length times `scale`, by the rules of
    /// [`SolvedCurveGeometry::scaled`].
    pub fn scaled(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, cadmpeg_core::CodecError> {
        scale_carrier(self, ctx, scale)
    }
}

impl InlineSurface {
    /// The carrier with every length times `scale`, by the rules of
    /// [`SolvedSurfaceGeometry::scaled`].
    pub fn scaled(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        scale: PositiveReal,
    ) -> Result<Result<Self, ScaleRefusal>, cadmpeg_core::CodecError> {
        scale_carrier(self, ctx, scale)
    }
}

fn scale_nurbs_surface(value: &mut NurbsSurface, scale: PositiveReal) -> Result<(), ScaleRefusal> {
    let fit = value
        .cache_fit_tolerance()
        .map(|fit| {
            fit.scaled(scale)
                .ok_or(ScaleRefusal::Field("cache_fit_tolerance must be finite"))
        })
        .transpose()?;
    value
        .scale_points(scale)
        .map_err(ScaleRefusal::ControlPoints)?;
    value.set_cache_fit_tolerance(fit);
    Ok(())
}

#[cfg(test)]
mod tests;
