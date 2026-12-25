// SPDX-License-Identifier: Apache-2.0
//! The spatial sketches of a part as its records state them.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::FinitePoint3;

use super::relations::SketchNativeOperand;

/// A spatial sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketch {
    pub(crate) id: SpatialSketchId,
    pub(crate) name: Option<String>,
    /// The configuration whose lane states the sketch.
    pub(crate) configuration: Option<String>,
    /// The id of the lane that states the sketch.
    pub(crate) native_ref: Option<String>,
}

/// A point or a line of a spatial sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchEntity {
    id: SpatialSketchEntityId,
    pub(crate) sketch: SpatialSketchId,
    pub(crate) construction: Option<bool>,
    /// The id of the record that states the entity.
    pub(crate) native_ref: Option<String>,
    /// The id of the curve carrier the entity lies on.
    pub(crate) geometry_ref: Option<String>,
    /// The ids of the records of its ends, in its stored direction.
    pub(crate) endpoint_refs: Vec<String>,
    pub(crate) geometry: SpatialSketchGeometry,
    /// Why the point record that states the entity is a helper, where it is.
    pub(crate) helper: Option<super::sketches::Helper>,
}

impl SpatialSketchEntity {
    pub(crate) fn new(
        id: SpatialSketchEntityId,
        sketch: SpatialSketchId,
        geometry: SpatialSketchGeometry,
    ) -> Self {
        Self {
            id,
            sketch,
            construction: None,
            native_ref: None,
            geometry_ref: None,
            endpoint_refs: Vec::new(),
            geometry,
            helper: None,
        }
    }

    pub(crate) fn id(&self) -> &SpatialSketchEntityId {
        &self.id
    }

    #[must_use]
    pub(crate) fn with_construction(mut self, construction: bool) -> Self {
        self.construction = Some(construction);
        self
    }

    #[must_use]
    pub(crate) fn with_native_ref(mut self, native_ref: Option<String>) -> Self {
        self.native_ref = native_ref;
        self
    }

    #[must_use]
    pub(crate) fn with_geometry_ref(mut self, geometry_ref: Option<String>) -> Self {
        self.geometry_ref = geometry_ref;
        self
    }

    #[must_use]
    pub(crate) fn with_endpoint_refs(mut self, endpoint_refs: Vec<String>) -> Self {
        self.endpoint_refs = endpoint_refs;
        self
    }
}

/// The geometry of a spatial sketch entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpatialSketchGeometryDefinition<P = Point3> {
    Point { position: P },
    Line { start: P, end: P },
    Arc(SpatialArc),
}

/// An arc about `center` from `start` to `end`, counterclockwise about the unit
/// normal `normal`; a full circle where the two ends are one point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SpatialArc {
    pub(crate) center: FinitePoint3,
    pub(crate) start: FinitePoint3,
    pub(crate) end: FinitePoint3,
    pub(crate) normal: Vector3,
}

/// The largest departure of the points of a spatial arc from one circle,
/// relative to its radius.
const EPS_SPATIAL_ARC: f64 = 1.0e-6;

impl SpatialArc {
    /// The arc whose stored points are its ends, its center and the point one
    /// radius from the center along its normal; that normal turns it
    /// clockwise where `reversed`.
    pub(crate) fn from_points(
        [start, end, center, pole]: [FinitePoint3; 4],
        reversed: bool,
    ) -> Option<Self> {
        let from = |point: FinitePoint3| point.get().vector_from(center.get());
        let (first, last, axis) = (from(start), from(end), from(pole));
        let radius = first.norm();
        let near = |value: f64| value.abs() <= EPS_SPATIAL_ARC;
        let on = radius > EPS_SPATIAL_LINE_LENGTH
            && [last, axis]
                .iter()
                .all(|arm| near(arm.norm() / radius - 1.0))
            && [first, last]
                .iter()
                .all(|arm| near(arm.dot(axis) / (radius * radius)));
        let length = axis.norm();
        let turn = if reversed { -length } else { length };
        on.then(|| Self {
            center,
            start,
            end,
            normal: Vector3::new(axis.x / turn, axis.y / turn, axis.z / turn),
        })
    }
}

/// Least distance between the ends of a spatial line, in millimetres.
const EPS_SPATIAL_LINE_LENGTH: f64 = 1.0e-12;

/// A finite point, or a line of some length between finite points.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchGeometry(SpatialSketchGeometryDefinition<FinitePoint3>);

impl SpatialSketchGeometry {
    pub(crate) fn definition(&self) -> &SpatialSketchGeometryDefinition<FinitePoint3> {
        &self.0
    }

    pub(crate) fn arc(arc: SpatialArc) -> Self {
        Self(SpatialSketchGeometryDefinition::Arc(arc))
    }

    pub(crate) fn try_line_from_parts(
        start: FinitePoint3,
        end: FinitePoint3,
    ) -> Result<Self, &'static str> {
        let (from, to) = (start.get(), end.get());
        let distance = (to.x - from.x)
            .portable_hypot(to.y - from.y)
            .portable_hypot(to.z - from.z);
        if distance <= EPS_SPATIAL_LINE_LENGTH {
            return Err("spatial sketch line endpoints must be finite and separated");
        }
        Ok(Self(SpatialSketchGeometryDefinition::Line { start, end }))
    }
}

impl TryFrom<SpatialSketchGeometryDefinition> for SpatialSketchGeometry {
    type Error = &'static str;

    fn try_from(definition: SpatialSketchGeometryDefinition) -> Result<Self, Self::Error> {
        let point =
            |point| FinitePoint3::new(point).ok_or("spatial sketch geometry must be finite");
        match definition {
            SpatialSketchGeometryDefinition::Point { position } => {
                Ok(Self(SpatialSketchGeometryDefinition::Point {
                    position: point(position)?,
                }))
            }
            SpatialSketchGeometryDefinition::Line { start, end } => {
                Self::try_line_from_parts(point(start)?, point(end)?)
            }
            SpatialSketchGeometryDefinition::Arc(arc) => Ok(Self::arc(arc)),
        }
    }
}

/// A relation or a dimension of a spatial sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchConstraint {
    pub(crate) id: SpatialSketchConstraintId,
    pub(crate) sketch: SpatialSketchId,
    pub(crate) definition: SpatialSketchConstraintDefinition,
    /// The id of the record that states the relation.
    pub(crate) native_ref: Option<String>,
}

/// What a relation of a spatial sketch says of its operands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpatialSketchConstraintDefinitionInput {
    PointLineDistance {
        point: SpatialSketchEntityId,
        line: SpatialSketchEntityId,
        parameter: ParameterId,
    },
    /// A relation whose record kind, or whose operands, have no other form.
    Native {
        native_kind: NonBlankString,
        parameter: Option<ParameterId>,
        operands: Vec<SketchNativeOperand>,
    },
}

/// A definition that names distinct operands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchConstraintDefinition(SpatialSketchConstraintDefinitionInput);

impl SpatialSketchConstraintDefinition {
    pub(crate) fn kind(&self) -> &SpatialSketchConstraintDefinitionInput {
        &self.0
    }
}

impl TryFrom<SpatialSketchConstraintDefinitionInput> for SpatialSketchConstraintDefinition {
    type Error = &'static str;

    fn try_from(kind: SpatialSketchConstraintDefinitionInput) -> Result<Self, Self::Error> {
        let valid = match &kind {
            SpatialSketchConstraintDefinitionInput::PointLineDistance { point, line, .. } => {
                point != line
            }
            SpatialSketchConstraintDefinitionInput::Native { operands, .. } => !operands.is_empty(),
        };
        if !valid {
            return Err("a spatial sketch relation must name its operands");
        }
        Ok(Self(kind))
    }
}
