// SPDX-License-Identifier: Apache-2.0
//! Sampled curves and polygonal surfaces with checked sample layouts.

use crate::math::Point3;
use crate::scalar::{FiniteReal, NonNegativeReal, PositiveReal};
use crate::units::FinitePoint3;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Structural error in a sampled polyline or polygonal carrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeometryLayoutError {
    /// A sample or vertex layout the carrier cannot state. The carrier states
    /// this case; an outside caller states only [`Self::EditRefused`].
    #[non_exhaustive]
    Layout(String),
    /// An edit closure refused the value it was given, stating its own reason.
    EditRefused(String),
}

impl std::fmt::Display for GeometryLayoutError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Layout(message) | Self::EditRefused(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for GeometryLayoutError {}

fn geometry_layout_error(message: impl Into<String>) -> GeometryLayoutError {
    GeometryLayoutError::Layout(message.into())
}

/// Admit a recorded chordal deviation that is finite and non-negative.
fn admit_chordal_deflection(
    chordal_deflection: f64,
) -> Result<NonNegativeReal, GeometryLayoutError> {
    NonNegativeReal::new(chordal_deflection)
        .ok_or_else(|| geometry_layout_error("chordal_deflection must be finite and non-negative"))
}

/// Admit a stated chordal deviation. `None` is a source that records none.
fn admit_stated_deflection(
    value: Option<f64>,
) -> Result<Option<NonNegativeReal>, GeometryLayoutError> {
    value.map(admit_chordal_deflection).transpose()
}

fn layout_error(message: &'static str) -> GeometryLayoutError {
    GeometryLayoutError::Layout(message.into())
}

/// Admit polygonal-surface vertices whose every coordinate is finite.
fn admit_finite_vertices(vertices: Vec<Point3>) -> Result<Vec<FinitePoint3>, GeometryLayoutError> {
    vertices
        .into_iter()
        .map(|point| match FinitePoint3::new(point) {
            Some(point) => Ok(point),
            None => Err(layout_error("vertices must be finite")),
        })
        .collect::<Result<Vec<_>, _>>()
}

/// Source-native polygonal surface. `chordal_deflection` is the source's
/// chordal error bound, absent when the source states none.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct PolygonalSurface {
    /// Polygon vertices in source order.
    #[cfg_attr(feature = "schema", schemars(with = "Vec<Point3>"))]
    vertices: Vec<FinitePoint3>,
    /// Vertex indexes of each triangle, in source order.
    triangles: Vec<[u32; 3]>,
    /// Maximum chordal deviation recorded by the source. Absent when the
    /// source states none.
    #[cfg_attr(feature = "schema", schemars(with = "Option<f64>"))]
    #[serde(skip_serializing_if = "Option::is_none")]
    chordal_deflection: Option<NonNegativeReal>,
}

impl PolygonalSurface {
    /// Admitted polygon vertices in source order.
    pub fn vertices(&self) -> &[FinitePoint3] {
        &self.vertices
    }

    /// Triangle vertex indexes in source order.
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Build a polygonal surface whose triangle indices address `vertices`.
    pub fn new(
        vertices: Vec<Point3>,
        triangles: Vec<[u32; 3]>,
        chordal_deflection: f64,
    ) -> Result<Self, GeometryLayoutError> {
        Self::build(vertices, triangles, admit_finite_vertices, || {
            Ok(Some(admit_chordal_deflection(chordal_deflection)?))
        })
    }

    /// Build from admitted source deflection and placement scale.
    pub fn from_scaled_deflection(
        vertices: Vec<Point3>,
        triangles: Vec<[u32; 3]>,
        chordal_deflection: NonNegativeReal,
        scale: PositiveReal,
    ) -> Result<Self, GeometryLayoutError> {
        Self::build(vertices, triangles, admit_finite_vertices, || {
            recorded_scaled_deflection(chordal_deflection, scale)
        })
    }

    /// Build from admitted vertices, source deflection and placement scale.
    /// Only triangle relationships and scaled deflection remain to check.
    pub fn from_admitted_scaled_deflection(
        vertices: Vec<FinitePoint3>,
        triangles: Vec<[u32; 3]>,
        chordal_deflection: NonNegativeReal,
        scale: PositiveReal,
    ) -> Result<Self, GeometryLayoutError> {
        Self::build(vertices, triangles, Ok, || {
            recorded_scaled_deflection(chordal_deflection, scale)
        })
    }

    fn build<P>(
        vertices: Vec<P>,
        triangles: Vec<[u32; 3]>,
        convert: impl FnOnce(Vec<P>) -> Result<Vec<FinitePoint3>, GeometryLayoutError>,
        deflection: impl FnOnce() -> Result<Option<NonNegativeReal>, GeometryLayoutError>,
    ) -> Result<Self, GeometryLayoutError> {
        Self::check_layout(vertices.len(), &triangles)?;
        let vertices = convert(vertices)?;
        let chordal_deflection = deflection()?;
        Ok(Self {
            vertices,
            triangles,
            chordal_deflection,
        })
    }

    fn check_layout(
        vertex_count: usize,
        triangles: &[[u32; 3]],
    ) -> Result<(), GeometryLayoutError> {
        if vertex_count < 3 {
            return Err(layout_error(
                "polygonal surface must contain at least three vertices",
            ));
        }
        if triangles.is_empty() {
            return Err(layout_error(
                "polygonal surface must contain at least one triangle",
            ));
        }
        for index in triangles.iter().flatten() {
            if usize::try_from(*index).map_or(true, |index| index >= vertex_count) {
                return Err(layout_error(
                    "polygonal surface contains an out-of-range triangle index",
                ));
            }
        }
        Ok(())
    }

    /// Edit finite vertices transactionally.
    ///
    /// The closure states its own refusal, which discards the whole edit.
    /// The edit keeps the vertex count and the triangles, so only the edited
    /// coordinates are admitted again.
    pub fn edit_vertices(
        &mut self,
        edit: impl FnOnce(&mut [Point3]) -> Result<(), GeometryLayoutError>,
    ) -> Result<(), GeometryLayoutError> {
        let mut candidate: Vec<Point3> = self.vertices.iter().map(|point| point.get()).collect();
        edit(&mut candidate)?;
        self.vertices = admit_finite_vertices(candidate)?;
        Ok(())
    }

    /// Maximum chordal deviation recorded by the source. Absent when the
    /// source states none.
    #[must_use]
    pub const fn chordal_deflection(&self) -> Option<NonNegativeReal> {
        self.chordal_deflection
    }

    /// Set the recorded chordal deviation.
    pub fn set_chordal_deflection(
        &mut self,
        chordal_deflection: f64,
    ) -> Result<(), GeometryLayoutError> {
        self.chordal_deflection = Some(admit_chordal_deflection(chordal_deflection)?);
        Ok(())
    }
}

/// The read form of a polygonal surface, before its layout is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolygonalSurfaceWire {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    #[serde(default, deserialize_with = "deserialize_chordal_deflection")]
    chordal_deflection: Option<f64>,
}

impl<'de> Deserialize<'de> for PolygonalSurface {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = PolygonalSurfaceWire::deserialize(deserializer)?;
        Self::build(wire.vertices, wire.triangles, admit_finite_vertices, || {
            admit_stated_deflection(wire.chordal_deflection)
        })
        .map_err(serde::de::Error::custom)
    }
}

/// One polyline sample with the source parameter recorded at it.
// A source states a raw parameter and point; a `PolylineCurve` holds the
// admitted sample, whose parameter is a `FiniteReal` and whose point is a
// `FinitePoint3`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PolylineVertex<R = f64, P = Point3> {
    /// Source parameter at this sample.
    pub parameter: R,
    /// Model-space sample.
    pub point: P,
}

/// The samples of a polyline, with or without source parameters.
///
/// A parameterized polyline carries one parameter per sample in the sample
/// row, so a parameter list that does not match the sample count has no
/// spelling.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum PolylineSamples<R = f64, P = Point3> {
    /// Samples the source did not parameterize.
    Unparameterized {
        /// Ordered model-space samples.
        points: crate::members::NonEmptyMembers<P>,
    },
    /// Samples the source parameterized.
    Parameterized {
        /// Ordered samples, each with its source parameter.
        vertices: crate::members::NonEmptyMembers<PolylineVertex<R, P>>,
    },
}

/// Source-native polyline. `chordal_deflection` is the source's chordal
/// error bound, absent when the source states none.
#[derive(Debug, Clone, PartialEq, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "PolylineCurveWire"))]
#[serde(try_from = "PolylineCurveWire")]
pub struct PolylineCurve {
    samples: PolylineSamples<FiniteReal, FinitePoint3>,
    chordal_deflection: Option<NonNegativeReal>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct PolylineCurveWire {
    /// The polyline's sample rows.
    samples: PolylineSamples,
    /// Maximum chordal deviation recorded by the source. Absent when the
    /// source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_chordal_deflection"
    )]
    chordal_deflection: Option<f64>,
}

/// The written form of a polyline, borrowing its admitted samples.
#[derive(Serialize)]
struct PolylineCurveWriteWire<'a> {
    samples: &'a PolylineSamples<FiniteReal, FinitePoint3>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chordal_deflection: Option<NonNegativeReal>,
}

impl Serialize for PolylineCurve {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PolylineCurveWriteWire {
            samples: &self.samples,
            chordal_deflection: self.chordal_deflection,
        }
        .serialize(serializer)
    }
}

impl TryFrom<PolylineCurveWire> for PolylineCurve {
    type Error = GeometryLayoutError;

    fn try_from(wire: PolylineCurveWire) -> Result<Self, Self::Error> {
        Self::build(wire.samples, || {
            admit_stated_deflection(wire.chordal_deflection)
        })
    }
}

impl<R, P> PolylineSamples<R, P> {
    /// Number of samples. The sample list is nonempty by type.
    #[must_use]
    pub fn count(&self) -> usize {
        match self {
            Self::Unparameterized { points } => points.len(),
            Self::Parameterized { vertices } => vertices.len(),
        }
    }
}

impl<R: Copy, P: Copy> PolylineSamples<R, P> {
    /// Ordered model-space samples.
    pub fn points(&self) -> impl Iterator<Item = P> + '_ {
        let (points, vertices) = match self {
            Self::Unparameterized { points } => (Some(points), None),
            Self::Parameterized { vertices } => (None, Some(vertices)),
        };
        points
            .into_iter()
            .flatten()
            .copied()
            .chain(vertices.into_iter().flatten().map(|vertex| vertex.point))
    }

    /// Source parameters, absent when the source stated none.
    pub fn parameters(&self) -> Option<impl Iterator<Item = R> + '_> {
        match self {
            Self::Unparameterized { .. } => None,
            Self::Parameterized { vertices } => {
                Some(vertices.iter().map(|vertex| vertex.parameter))
            }
        }
    }
}

impl PolylineSamples {
    /// Edit each sample point, keeping the prior points on a refusal.
    ///
    /// The closure states its own refusal, which discards the whole edit.
    pub fn edit_points(
        &mut self,
        mut edit: impl FnMut(&mut Point3) -> Result<(), GeometryLayoutError>,
    ) -> Result<(), GeometryLayoutError> {
        let mut candidate = self.clone();
        match &mut candidate {
            Self::Unparameterized { points } => {
                for point in points.iter_mut() {
                    edit(point)?;
                }
            }
            Self::Parameterized { vertices } => {
                for vertex in vertices.iter_mut() {
                    edit(&mut vertex.point)?;
                }
            }
        }
        *self = candidate;
        Ok(())
    }
}

impl PolylineSamples<FiniteReal, FinitePoint3> {
    fn has_strictly_monotonic_parameters(&self) -> bool {
        let Self::Parameterized { vertices } = self else {
            return true;
        };
        let mut increasing = true;
        for pair in vertices.windows(2) {
            if pair[0].parameter >= pair[1].parameter {
                increasing = false;
                break;
            }
        }
        if increasing {
            return true;
        }
        for pair in vertices.windows(2) {
            if pair[0].parameter <= pair[1].parameter {
                return false;
            }
        }
        true
    }

    /// Edit admitted points transactionally. The edit supplies an admitted
    /// point, so no coordinate needs another admission.
    pub fn edit_admitted_points<E>(
        &mut self,
        mut edit: impl FnMut(FinitePoint3) -> Result<FinitePoint3, E>,
    ) -> Result<(), E> {
        match self {
            Self::Unparameterized { points } => edit_sample_rows(points, |point| {
                *point = edit(*point)?;
                Ok(())
            }),
            Self::Parameterized { vertices } => edit_sample_rows(vertices, |vertex| {
                vertex.point = edit(vertex.point)?;
                Ok(())
            }),
        }
    }

    /// The samples with raw parameters and points.
    #[must_use]
    pub fn to_raw(&self) -> PolylineSamples {
        match self {
            Self::Unparameterized { points } => PolylineSamples::Unparameterized {
                points: points.clone().map(FinitePoint3::get),
            },
            Self::Parameterized { vertices } => PolylineSamples::Parameterized {
                vertices: vertices.clone().map(|vertex| PolylineVertex {
                    parameter: vertex.parameter.get(),
                    point: vertex.point.get(),
                }),
            },
        }
    }
}

fn edit_sample_rows<T: Copy, E>(
    rows: &mut [T],
    mut edit: impl FnMut(&mut T) -> Result<(), E>,
) -> Result<(), E> {
    let mut candidate = rows.to_vec();
    for row in &mut candidate {
        edit(row)?;
    }

    rows.copy_from_slice(&candidate);
    Ok(())
}

impl PolylineCurve {
    /// Build from admitted sample scalars and points, checking only the
    /// sample count, computed deviation, and parameter order.
    pub fn from_checked_samples(
        samples: PolylineSamples<FiniteReal, FinitePoint3>,
        chordal_deflection: Option<f64>,
    ) -> Result<Self, GeometryLayoutError> {
        Self::build_checked_samples(samples, || admit_stated_deflection(chordal_deflection))
    }

    fn build_checked_samples(
        samples: PolylineSamples<FiniteReal, FinitePoint3>,
        deflection: impl FnOnce() -> Result<Option<NonNegativeReal>, GeometryLayoutError>,
    ) -> Result<Self, GeometryLayoutError> {
        Self::require_sample_count(samples.count())?;
        let chordal_deflection = deflection()?;
        if !samples.has_strictly_monotonic_parameters() {
            return Err(layout_error(
                "parameters must be finite and strictly monotonic",
            ));
        }
        Ok(Self {
            samples,
            chordal_deflection,
        })
    }

    /// Build a polyline from its sample rows.
    ///
    /// A parameterized sample carries its parameter in the row, so there is no
    /// second list to pair up and no count to compare.
    pub fn new(
        samples: PolylineSamples,
        chordal_deflection: f64,
    ) -> Result<Self, GeometryLayoutError> {
        Self::build(samples, || {
            Ok(Some(admit_chordal_deflection(chordal_deflection)?))
        })
    }

    /// Build from admitted source deflection and placement scale.
    pub fn from_scaled_deflection(
        samples: PolylineSamples<FiniteReal, FinitePoint3>,
        chordal_deflection: NonNegativeReal,
        scale: PositiveReal,
    ) -> Result<Self, GeometryLayoutError> {
        Self::build_checked_samples(samples, || {
            recorded_scaled_deflection(chordal_deflection, scale)
        })
    }

    fn build(
        samples: PolylineSamples,
        deflection: impl FnOnce() -> Result<Option<NonNegativeReal>, GeometryLayoutError>,
    ) -> Result<Self, GeometryLayoutError> {
        Self::admit_sample_points(&samples)?;
        let chordal_deflection = deflection()?;
        let samples = Self::admit_sample_parameters(samples)?;
        Ok(Self {
            samples,
            chordal_deflection,
        })
    }

    fn require_sample_count(count: usize) -> Result<(), GeometryLayoutError> {
        if count < 2 {
            return Err(layout_error("polyline must contain at least two points"));
        }
        Ok(())
    }

    /// Check point finiteness before deflection and parameter admission.
    fn admit_sample_points(samples: &PolylineSamples) -> Result<(), GeometryLayoutError> {
        Self::require_sample_count(samples.count())?;
        for index in 0..samples.count() {
            let point = match samples {
                PolylineSamples::Unparameterized { points } => points[index],
                PolylineSamples::Parameterized { vertices } => vertices[index].point,
            };
            if !point.is_finite() {
                return Err(layout_error("points must be finite"));
            }
        }
        Ok(())
    }

    /// Convert final sample rows once after all source points pass admission.
    fn admit_sample_parameters(
        samples: PolylineSamples,
    ) -> Result<PolylineSamples<FiniteReal, FinitePoint3>, GeometryLayoutError> {
        fn members<T>(
            values: Vec<T>,
        ) -> Result<crate::members::NonEmptyMembers<T>, GeometryLayoutError> {
            match values.try_into() {
                Ok(values) => Ok(values),
                Err(_) => Err(layout_error("polyline must contain at least two points")),
            }
        }
        let point = |point| match FinitePoint3::new(point) {
            Some(point) => Ok(point),
            None => Err(layout_error("points must be finite")),
        };
        let samples = match samples {
            PolylineSamples::Unparameterized { points } => PolylineSamples::Unparameterized {
                points: members(
                    points
                        .into_iter()
                        .map(point)
                        .collect::<Result<Vec<_>, _>>()?,
                )?,
            },
            PolylineSamples::Parameterized { vertices } => PolylineSamples::Parameterized {
                vertices: members(
                    vertices
                        .into_iter()
                        .map(|vertex| {
                            let Some(parameter) = FiniteReal::new(vertex.parameter) else {
                                return Err(layout_error(
                                    "parameters must be finite and strictly monotonic",
                                ));
                            };
                            Ok(PolylineVertex {
                                parameter,
                                point: point(vertex.point)?,
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                )?,
            },
        };
        if !samples.has_strictly_monotonic_parameters() {
            return Err(layout_error(
                "parameters must be finite and strictly monotonic",
            ));
        }
        Ok(samples)
    }

    /// Ordered admitted model-space samples.
    pub fn points(&self) -> impl Iterator<Item = FinitePoint3> + '_ {
        self.samples.points()
    }

    /// Number of samples.
    #[must_use]
    pub fn point_count(&self) -> usize {
        self.samples.count()
    }

    /// One admitted point without collecting the sample lane.
    #[must_use]
    pub fn point_at(&self, index: usize) -> Option<FinitePoint3> {
        match &self.samples {
            PolylineSamples::Unparameterized { points } => points.get(index).copied(),
            PolylineSamples::Parameterized { vertices } => vertices.get(index).map(|row| row.point),
        }
    }

    /// One source parameter, or the sample index when none was stated.
    #[must_use]
    pub fn parameter_at(&self, index: usize) -> Option<FiniteReal> {
        match &self.samples {
            PolylineSamples::Unparameterized { points } => points
                .get(index)
                .and_then(|_| FiniteReal::from_index(index)),
            PolylineSamples::Parameterized { vertices } => {
                vertices.get(index).map(|row| row.parameter)
            }
        }
    }

    /// Admitted source parameters, absent when the source stated none.
    pub fn parameters(&self) -> Option<impl Iterator<Item = FiniteReal> + '_> {
        self.samples.parameters()
    }

    /// Reverse the sample order and negate every parameter. A sample without
    /// a source parameter has its place as parameter, and gets the negated
    /// place. `None`, with the polyline unchanged, when a place is not an
    /// exact real.
    pub fn reverse_parameterization(&mut self) -> Option<()> {
        let vertices = (0..self.samples.count())
            .rev()
            .map(|index| {
                Some(PolylineVertex {
                    parameter: self.parameter_at(index)?.negated(),
                    point: self.point_at(index)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        self.samples = PolylineSamples::Parameterized {
            vertices: vertices.try_into().ok()?,
        };
        Some(())
    }

    /// Edit the raw sample rows transactionally and admit the result.
    ///
    /// The closure states its own refusal, which discards the whole edit.
    pub fn edit_samples(
        &mut self,
        edit: impl FnOnce(&mut PolylineSamples) -> Result<(), GeometryLayoutError>,
    ) -> Result<(), GeometryLayoutError> {
        let mut candidate = self.samples.to_raw();
        edit(&mut candidate)?;
        Self::admit_sample_points(&candidate)?;
        self.samples = Self::admit_sample_parameters(candidate)?;
        Ok(())
    }

    /// Maximum chordal deviation recorded by the source. Absent when the
    /// source states none.
    #[must_use]
    pub const fn chordal_deflection(&self) -> Option<NonNegativeReal> {
        self.chordal_deflection
    }

    /// Set the recorded chordal deviation.
    pub fn set_chordal_deflection(
        &mut self,
        chordal_deflection: f64,
    ) -> Result<(), GeometryLayoutError> {
        self.chordal_deflection = Some(admit_chordal_deflection(chordal_deflection)?);
        Ok(())
    }
}

fn scale_admitted_points<'a>(
    points: impl Iterator<Item = &'a mut FinitePoint3>,
    scale: PositiveReal,
    message: &'static str,
) -> Result<(), GeometryLayoutError> {
    for point in points {
        *point = point
            .scaled(scale)
            .ok_or_else(|| GeometryLayoutError::Layout(message.to_owned()))?;
    }
    Ok(())
}

fn recorded_scaled_deflection(
    deflection: NonNegativeReal,
    scale: PositiveReal,
) -> Result<Option<NonNegativeReal>, GeometryLayoutError> {
    deflection
        .scaled(scale)
        .map(Some)
        .ok_or_else(|| layout_error("chordal_deflection must be finite and non-negative"))
}

fn scale_admitted_deflection(
    deflection: &mut Option<NonNegativeReal>,
    scale: PositiveReal,
) -> Result<(), GeometryLayoutError> {
    let Some(value) = *deflection else {
        return Ok(());
    };
    *deflection = Some(value.scaled(scale).ok_or_else(|| {
        GeometryLayoutError::Layout("chordal_deflection must be finite and non-negative".to_owned())
    })?);
    Ok(())
}

impl PolygonalSurface {
    pub(crate) fn scale_points(&mut self, scale: PositiveReal) -> Result<(), GeometryLayoutError> {
        scale_admitted_points(self.vertices.iter_mut(), scale, "vertices must be finite")?;
        scale_admitted_deflection(&mut self.chordal_deflection, scale)
    }
}

impl PolylineCurve {
    pub(crate) fn scale_points(&mut self, scale: PositiveReal) -> Result<(), GeometryLayoutError> {
        match &mut self.samples {
            PolylineSamples::Unparameterized { points } => {
                scale_admitted_points(points.iter_mut(), scale, "points must be finite")
            }
            PolylineSamples::Parameterized { vertices } => scale_admitted_points(
                vertices.iter_mut().map(|vertex| &mut vertex.point),
                scale,
                "points must be finite",
            ),
        }?;
        scale_admitted_deflection(&mut self.chordal_deflection, scale)
    }
}

cadmpeg_core::named_optional_field!(deserialize_chordal_deflection, f64, "chordal_deflection");

#[cfg(test)]
mod tests;

mod identity_rewrite;
