// SPDX-License-Identifier: Apache-2.0
//! Feature points, directions, frames and curves.

use super::EPS_FEATURE_ELLIPSE_AXES_ORTHO;
use crate::math::{Point3, Vector3};
use crate::scalar::{PositiveLength, PositiveReal};
use crate::units::{FeatureDirection3, FinitePoint3};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A straight feature edge with distinct finite endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "FeatureLineSegmentWire")]
pub struct FeatureLineSegment {
    start: FinitePoint3,
    end: FinitePoint3,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct FeatureLineSegmentWire {
    /// Start point.
    start: Point3,
    /// End point.
    end: Point3,
}

impl FeatureLineSegment {
    /// Admit distinct finite line endpoints.
    pub fn new(start: Point3, end: Point3) -> Option<Self> {
        let start = FinitePoint3::new(start)?;
        let end = FinitePoint3::new(end)?;
        Self::from_parts(start, end)
    }

    /// Build a line from admitted endpoints, checking only that they differ.
    pub fn from_parts(start: FinitePoint3, end: FinitePoint3) -> Option<Self> {
        (start != end).then_some(Self { start, end })
    }

    /// Return the start point.
    pub fn start(self) -> FinitePoint3 {
        self.start
    }

    /// Return the end point.
    pub fn end(self) -> FinitePoint3 {
        self.end
    }
}

impl TryFrom<FeatureLineSegmentWire> for FeatureLineSegment {
    type Error = &'static str;
    fn try_from(wire: FeatureLineSegmentWire) -> Result<Self, Self::Error> {
        Self::new(wire.start, wire.end).ok_or("line start and end must be finite and distinct")
    }
}

/// A finite feature polyline with distinct adjacent vertices and sufficient vertices for closure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "FeaturePolylineWire")]
pub struct FeaturePolyline {
    pub(super) points: Vec<FinitePoint3>,
    pub(super) closed: bool,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct FeaturePolylineWire {
    /// Ordered vertices.
    points: Vec<Point3>,
    /// Whether the last vertex connects to the first.
    closed: bool,
}

impl FeaturePolyline {
    /// Admit a finite chain with at least two points, or three when closed.
    pub fn new(points: Vec<Point3>, closed: bool) -> Option<Self> {
        if points.len() < 2 || (closed && points.len() < 3) {
            return None;
        }
        let points = points
            .into_iter()
            .map(FinitePoint3::new)
            .collect::<Option<Vec<_>>>()?;
        Self::from_parts(points, closed)
    }

    /// Build a polyline from finite points if its chain is admissible.
    pub fn from_parts(points: Vec<FinitePoint3>, closed: bool) -> Option<Self> {
        if points.len() < 2
            || (closed && points.len() < 3)
            || points.windows(2).any(|pair| pair[0] == pair[1])
        {
            return None;
        }
        Some(Self { points, closed })
    }

    /// Return the ordered vertices.
    pub fn points(&self) -> &[FinitePoint3] {
        &self.points
    }

    /// Whether the last vertex connects to the first.
    pub fn closed(&self) -> bool {
        self.closed
    }
}

impl TryFrom<FeaturePolylineWire> for FeaturePolyline {
    type Error = &'static str;
    fn try_from(wire: FeaturePolylineWire) -> Result<Self, Self::Error> {
        Self::new(wire.points, wire.closed).ok_or("polyline points must be finite, adjacent-distinct, and sufficient for its closed state")
    }
}

/// Coordinate expressions over a finite increasing feature-curve domain.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    try_from = "FeatureEquationCurveWire",
    into = "FeatureEquationCurveWire"
)]
pub struct FeatureEquationCurve {
    pub(super) parameter: String,
    pub(super) x_expression: String,
    pub(super) y_expression: String,
    pub(super) z_expression: String,
    pub(super) domain: crate::topology::IncreasingParameterInterval,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct FeatureEquationCurveWire {
    /// Independent parameter symbol.
    parameter: String,
    /// Model-space x expression.
    x_expression: String,
    /// Model-space y expression.
    y_expression: String,
    /// Model-space z expression.
    z_expression: String,
    /// Inclusive lower parameter bound.
    start: f64,
    /// Inclusive upper parameter bound.
    end: f64,
}

impl FeatureEquationCurve {
    /// Admit nonblank expressions and finite increasing parameter bounds.
    pub fn new(
        parameter: String,
        x_expression: String,
        y_expression: String,
        z_expression: String,
        start: f64,
        end: f64,
    ) -> Option<Self> {
        if [&parameter, &x_expression, &y_expression, &z_expression]
            .into_iter()
            .any(|value| value.trim().is_empty())
        {
            return None;
        }
        let domain = crate::topology::IncreasingParameterInterval::new([start, end])?;
        Some(Self {
            parameter,
            x_expression,
            y_expression,
            z_expression,
            domain,
        })
    }

    /// Return the independent parameter symbol.
    pub fn parameter(&self) -> &str {
        &self.parameter
    }

    /// Return the model-space x expression.
    pub fn x_expression(&self) -> &str {
        &self.x_expression
    }

    /// Return the model-space y expression.
    pub fn y_expression(&self) -> &str {
        &self.y_expression
    }

    /// Return the model-space z expression.
    pub fn z_expression(&self) -> &str {
        &self.z_expression
    }

    /// Return the admitted parameter domain.
    pub fn domain(&self) -> crate::topology::IncreasingParameterInterval {
        self.domain
    }
}

impl TryFrom<FeatureEquationCurveWire> for FeatureEquationCurve {
    type Error = &'static str;
    fn try_from(wire: FeatureEquationCurveWire) -> Result<Self, Self::Error> {
        Self::new(wire.parameter, wire.x_expression, wire.y_expression, wire.z_expression, wire.start, wire.end)
            .ok_or("equation-curve expressions must be nonblank and its start and end finite and increasing")
    }
}

/// A finite circular feature arc with a nonzero angular span.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "FeatureCircularArcWire", into = "FeatureCircularArcWire")]
pub struct FeatureCircularArc {
    center: FinitePoint3,
    normal: FeatureDirection3,
    radius: PositiveLength,
    angles: crate::geometry::procedural_curves::DirectedParameterRange,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct FeatureCircularArcWire {
    /// Circle center.
    center: Point3,
    /// Circle-plane normal.
    normal: Vector3,
    /// Circle radius.
    radius: PositiveLength,
    /// Start of the directed angular interval, in radians.
    start_angle: f64,
    /// End of the directed angular interval, in radians.
    end_angle: f64,
}

impl FeatureCircularArc {
    /// Admit a finite circle frame and a nonzero angular interval.
    pub fn new(
        center: Point3,
        normal: Vector3,
        radius: PositiveLength,
        angles: crate::geometry::procedural_curves::DirectedParameterRange,
    ) -> Option<Self> {
        Some(Self::from_parts(
            FinitePoint3::new(center)?,
            FeatureDirection3::new(normal)?,
            radius,
            angles,
        ))
    }

    /// Build an arc from checked parts. The argument types state the whole arc contract, so nothing is checked again.
    #[must_use]
    pub const fn from_parts(
        center: FinitePoint3,
        normal: FeatureDirection3,
        radius: PositiveLength,
        angles: crate::geometry::procedural_curves::DirectedParameterRange,
    ) -> Self {
        Self {
            center,
            normal,
            radius,
            angles,
        }
    }

    /// Return the circle center.
    pub fn center(self) -> FinitePoint3 {
        self.center
    }

    /// Return the circle-plane normal.
    pub fn normal(self) -> FeatureDirection3 {
        self.normal
    }

    /// Return the radius.
    pub fn radius(self) -> PositiveLength {
        self.radius
    }

    /// Return the directed angular interval in radians.
    pub fn angles(self) -> crate::geometry::procedural_curves::DirectedParameterRange {
        self.angles
    }
}

impl TryFrom<FeatureCircularArcWire> for FeatureCircularArc {
    type Error = &'static str;
    fn try_from(wire: FeatureCircularArcWire) -> Result<Self, Self::Error> {
        let angles = crate::geometry::procedural_curves::DirectedParameterRange::new([
            wire.start_angle,
            wire.end_angle,
        ])
        .map_err(|_| "arc start_angle and end_angle must be finite and distinct")?;
        Self::new(wire.center, wire.normal, wire.radius, angles)
            .ok_or("circular-arc center must be finite and normal must have finite nonzero norm")
    }
}

impl From<FeatureCircularArc> for FeatureCircularArcWire {
    fn from(value: FeatureCircularArc) -> Self {
        let [start_angle, end_angle] = value.angles.endpoints();
        Self {
            center: value.center.get(),
            normal: value.normal.get(),
            radius: value.radius,
            start_angle,
            end_angle,
        }
    }
}

/// A finite elliptic feature arc with perpendicular axes, ordered radii, and a nonzero angular span.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "FeatureEllipticArcWire", into = "FeatureEllipticArcWire")]
pub struct FeatureEllipticArc {
    center: FinitePoint3,
    normal: FeatureDirection3,
    major_axis: FeatureDirection3,
    radii: [PositiveLength; 2],
    angles: crate::geometry::procedural_curves::DirectedParameterRange,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct FeatureEllipticArcWire {
    /// Ellipse center.
    center: Point3,
    /// Ellipse-plane normal.
    normal: Vector3,
    /// Major-axis direction.
    major_axis: Vector3,
    /// Major semiaxis radius.
    major_radius: PositiveLength,
    /// Minor semiaxis radius.
    minor_radius: PositiveLength,
    /// Start of the directed angular interval, in radians.
    start_angle: f64,
    /// End of the directed angular interval, in radians.
    end_angle: f64,
}

impl FeatureEllipticArc {
    /// Admit a finite ellipse frame, major/minor radii, and a directed angular interval.
    pub fn new(
        center: Point3,
        normal: Vector3,
        major_axis: Vector3,
        radii: [PositiveLength; 2],
        angles: crate::geometry::procedural_curves::DirectedParameterRange,
    ) -> Option<Self> {
        let center = FinitePoint3::new(center)?;
        let normal = FeatureDirection3::new(normal)?;
        let major_axis = FeatureDirection3::new(major_axis)?;
        if normal.dot(major_axis.get()).abs() > EPS_FEATURE_ELLIPSE_AXES_ORTHO
            || radii[1].get() > radii[0].get()
        {
            return None;
        }
        Some(Self {
            center,
            normal,
            major_axis,
            radii,
            angles,
        })
    }

    /// Replace the center and keep the admitted radii, directions and
    /// interval. The center takes part in no other condition, so nothing is
    /// checked.
    #[must_use]
    pub const fn with_center(self, center: FinitePoint3) -> Self {
        Self { center, ..self }
    }

    /// The arc with both radii times `scale`, keeping the center, directions
    /// and interval.
    ///
    /// Rounding is monotone, so the scaled radii keep their order; they can
    /// round to one value, which the order admits. The scaled major radius is
    /// refused when it overflows or rounds to zero, and the scaled minor
    /// radius, which is not above it, when it rounds to zero.
    #[must_use]
    pub fn with_scaled_radii(self, scale: PositiveReal) -> Option<Self> {
        let radii =
            PositiveLength::scale_ordered_pair(self.radii.map(PositiveLength::get), scale).ok()?;
        Some(Self { radii, ..self })
    }

    /// Return the ellipse center.
    pub fn center(self) -> FinitePoint3 {
        self.center
    }

    /// Return the ellipse-plane normal.
    pub fn normal(self) -> FeatureDirection3 {
        self.normal
    }

    /// Return the major-axis direction.
    pub fn major_axis(self) -> FeatureDirection3 {
        self.major_axis
    }

    /// Return the major and minor semiaxis radii.
    pub fn radii(self) -> [PositiveLength; 2] {
        self.radii
    }

    /// Return the directed angular interval in radians.
    pub fn angles(self) -> crate::geometry::procedural_curves::DirectedParameterRange {
        self.angles
    }
}

impl TryFrom<FeatureEllipticArcWire> for FeatureEllipticArc {
    type Error = &'static str;
    fn try_from(wire: FeatureEllipticArcWire) -> Result<Self, Self::Error> {
        let angles = crate::geometry::procedural_curves::DirectedParameterRange::new([
            wire.start_angle,
            wire.end_angle,
        ])
        .map_err(|_| "arc start_angle and end_angle must be finite and distinct")?;
        Self::new(
            wire.center,
            wire.normal,
            wire.major_axis,
            [wire.major_radius, wire.minor_radius],
            angles,
        )
        .ok_or("elliptic-arc center, axes, or major/minor radius order is invalid")
    }
}

impl From<FeatureEllipticArc> for FeatureEllipticArcWire {
    fn from(value: FeatureEllipticArc) -> Self {
        let [start_angle, end_angle] = value.angles.endpoints();
        let [major_radius, minor_radius] = value.radii;
        Self {
            center: value.center.get(),
            normal: value.normal.get(),
            major_axis: value.major_axis.get(),
            major_radius,
            minor_radius,
            start_angle,
            end_angle,
        }
    }
}
