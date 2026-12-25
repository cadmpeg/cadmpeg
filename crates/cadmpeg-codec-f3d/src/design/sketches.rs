// SPDX-License-Identifier: Apache-2.0
//! The sketches of a Fusion document, as its sketch records state them.
//!
//! A planar sketch holds its curves in sketch millimetres and a spatial sketch
//! in model millimetres.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{
    SketchConstraintId, SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, RadialMeasure};
use cadmpeg_ir::design::regions::ArrangedEntity;
use cadmpeg_ir::design::sketch_measure::{Shape, Straight};
use cadmpeg_ir::design::stated_relation::{SketchLocus, StoredOperand};
use cadmpeg_ir::geometry::analytic::OrderedMajorRadius;
use cadmpeg_ir::geometry::nurbs::{BsplineSurface, NurbsCurve};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, NonZeroAngle, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2, UnitVector3};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use crate::records::sketch_geometry::SketchText;

mod read;

pub(crate) use read::{read, Sketches, Sources};

/// Largest dot product of two perpendicular unit axes.
const EPS_FRAME_ORTHOGONALITY: f64 = 1.0e-9;

/// Shortest separation, in millimetres, of the ends of a spatial line.
const EPS_SPATIAL_LINE_LENGTH: f64 = 1.0e-12;

/// The plane of a planar sketch: its origin, its normal and its `u` axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SketchFrame {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: FiniteVector3,
    pub(crate) u_axis: FiniteVector3,
}

impl SketchFrame {
    /// The frame of finite, perpendicular axes that have a length.
    pub(crate) fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        let frame = Self {
            origin: FinitePoint3::new(origin)?,
            normal: FiniteVector3::new(normal)?,
            u_axis: FiniteVector3::new(u_axis)?,
        };
        let [normal, u_axis] = [frame.normal.unit_nonzero()?, frame.u_axis.unit_nonzero()?];
        (normal.dot(u_axis).abs() <= EPS_FRAME_ORTHOGONALITY).then_some(frame)
    }

    /// The `v` axis, at the length that the two stated axes give it.
    fn v_axis(&self) -> Vector3 {
        self.normal.cross(self.u_axis.get())
    }

    /// The sketch coordinates of the projection of `point` onto the plane.
    pub(crate) fn project(&self, point: Point3) -> Point2 {
        let offset = point.vector_from(self.origin.get());
        Point2::new(offset.dot(self.u_axis.get()), offset.dot(self.v_axis()))
    }

    /// The model-space point at the sketch coordinates `point`.
    pub(crate) fn place(&self, point: Point2) -> Point3 {
        self.origin
            .translated(self.u_axis.get(), point.u)
            .translated(self.v_axis(), point.v)
    }
}

/// A planar sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sketch {
    pub(crate) id: SketchId,
    pub(crate) name: Option<String>,
    pub(crate) visible: Option<bool>,
    pub(crate) frame: SketchFrame,
    /// The point of the plane that the sketch coordinates start from, which
    /// is the origin of `frame`.
    pub(crate) origin: Option<cadmpeg_ir::design::ops::sketch::SketchOrigin>,
    /// The closed loops of its curves.
    pub(crate) profiles: Vec<Vec<SketchEntityUse>>,
    pub(crate) native_ref: Option<String>,
}

/// A sketch entity in the direction in which a loop runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchEntityUse {
    pub(crate) entity: SketchEntityId,
    pub(crate) reversed: bool,
}

/// What a sketch entity is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchGeometry {
    Curve(PlanarCurve),
    Text(Box<SketchText>),
}

impl SketchGeometry {
    /// The line between the two ends of a line.
    pub(crate) fn straight(&self) -> Option<Straight> {
        match self.point_or_line()? {
            Shape::Line(line) => Some(line),
            _ => None,
        }
    }

    pub(crate) fn point_or_line(&self) -> Option<Shape> {
        match self.curve()? {
            curve @ (PlanarCurve::Point(_) | PlanarCurve::Line { .. }) => Shape::of_planar(curve),
            _ => None,
        }
    }

    pub(crate) fn curve(&self) -> Option<&PlanarCurve> {
        match self {
            Self::Curve(curve) => Some(curve),
            Self::Text(_) => None,
        }
    }

    pub(crate) fn point(position: Point2) -> Option<Self> {
        Some(Self::Curve(PlanarCurve::Point(FinitePoint2::new(
            position,
        )?)))
    }

    pub(crate) fn line(start: Point2, end: Point2) -> Option<Self> {
        Some(Self::Curve(PlanarCurve::Line {
            start: FinitePoint2::new(start)?,
            end: FinitePoint2::new(end)?,
        }))
    }

    pub(crate) fn circle(center: Point2, radius: Length) -> Option<Self> {
        Some(Self::Curve(PlanarCurve::Circle {
            center: FinitePoint2::new(center)?,
            radius: PositiveLength::try_from(radius).ok()?,
        }))
    }

    pub(crate) fn arc(center: Point2, radius: Length, start: Angle, end: Angle) -> Option<Self> {
        Some(Self::Curve(PlanarCurve::Arc {
            center: FinitePoint2::new(center)?,
            radius: PositiveLength::try_from(radius).ok()?,
            start,
            end,
        }))
    }
}

/// Whether `curve` is an arc that runs clockwise: its record states it about
/// the normal opposite to that of the sketch.
pub(crate) fn runs_clockwise(curve: &PlanarCurve) -> bool {
    matches!(curve, PlanarCurve::Arc { start, end, .. } if end.get() < start.get())
}

/// `curve` in the neutral model, where every arc runs counterclockwise.
pub(crate) fn neutral_curve(curve: &PlanarCurve) -> Cow<'_, PlanarCurve> {
    match curve {
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } if runs_clockwise(curve) => Cow::Owned(PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *end,
            end: *start,
        }),
        _ => Cow::Borrowed(curve),
    }
}

/// An entity of a planar sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchEntity {
    id: SketchEntityId,
    pub(crate) sketch: SketchId,
    pub(crate) geometry: SketchGeometry,
    pub(crate) construction: bool,
    pub(crate) native_ref: Option<String>,
}

impl SketchEntity {
    pub(crate) fn new(id: SketchEntityId, sketch: SketchId, geometry: SketchGeometry) -> Self {
        Self {
            id,
            sketch,
            geometry,
            construction: false,
            native_ref: None,
        }
    }

    pub(crate) fn id(&self) -> &SketchEntityId {
        &self.id
    }

    pub(crate) fn with_construction(mut self, construction: bool) -> Self {
        self.construction = construction;
        self
    }

    pub(crate) fn with_native_ref(mut self, native_ref: Option<String>) -> Self {
        self.native_ref = native_ref;
        self
    }
}

impl<'a> From<&'a SketchEntity> for ArrangedEntity<'a> {
    fn from(entity: &'a SketchEntity) -> Self {
        Self {
            id: &entity.id,
            sketch: &entity.sketch,
            construction: entity.construction,
            curve: entity.geometry.curve().map(neutral_curve),
        }
    }
}

/// A relation or a dimension of a planar sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchConstraint {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) definition: SketchConstraintDefinition,
    /// Whether a dimension drives the sketch, where its records say so.
    pub(crate) driving: Option<bool>,
    pub(crate) native_ref: Option<String>,
}

/// An axis of the plane of a sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchAxis {
    Horizontal,
    Vertical,
}

/// One use of a parameter that several pairs of points measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SketchDistanceMeasurement {
    Distance {
        first: SketchLocus,
        second: SketchLocus,
    },
    Horizontal {
        first: SketchLocus,
        second: SketchLocus,
    },
    Vertical {
        first: SketchLocus,
        second: SketchLocus,
    },
}

impl SketchDistanceMeasurement {
    pub(crate) fn loci(&self) -> [&SketchLocus; 2] {
        match self {
            Self::Distance { first, second }
            | Self::Horizontal { first, second }
            | Self::Vertical { first, second } => [first, second],
        }
    }
}

/// An entity and its offset. `source_reversed` says that the offset lies to
/// the right of the entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchOffsetPair {
    pub(crate) source: SketchEntityId,
    pub(crate) result: SketchEntityId,
    pub(crate) source_reversed: bool,
}

/// The parameter of an offset. `negated` says that the offset is against it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OffsetParameter {
    pub(crate) id: ParameterId,
    pub(crate) negated: bool,
}

/// What the distance parameter of a pattern direction measures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SketchPatternDistance {
    Spacing { parameter: ParameterId },
    Span { parameter: ParameterId },
}

impl SketchPatternDistance {
    pub(crate) fn parameter(&self) -> &ParameterId {
        match self {
            Self::Spacing { parameter } | Self::Span { parameter } => parameter,
        }
    }
}

/// One direction of a rectangular pattern.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPatternDirection {
    pub(crate) direction: UnitVector2,
    pub(crate) spacing: Length,
    pub(crate) distance: Option<SketchPatternDistance>,
    pub(crate) count_parameter: Option<ParameterId>,
}

/// A rectangular pattern: its rows of instances, the seed first.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchRectangularPattern {
    pub(crate) directions: [SketchPatternDirection; 2],
    pub(crate) rows: Vec<Vec<Vec<SketchEntityId>>>,
}

impl SketchRectangularPattern {
    /// Whether the directions are perpendicular and each row holds as many
    /// instances, each of as many entities, every entity once.
    fn consistent(&self) -> bool {
        let Some(row) = self.rows.first() else {
            return false;
        };
        let arity = row.first().map_or(0, Vec::len);
        let [first, second] = [
            self.directions[0].direction.get(),
            self.directions[1].direction.get(),
        ];
        let mut entities = HashSet::new();
        arity != 0
            && (first[0] * second[0] + first[1] * second[1]).abs() <= EPS_FRAME_ORTHOGONALITY
            && self.rows.iter().all(|other| {
                other.len() == row.len() && other.iter().all(|instance| instance.len() == arity)
            })
            && self
                .rows
                .iter()
                .flatten()
                .flatten()
                .all(|entity| entities.insert(entity))
    }
}

/// An instance of a circular pattern.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchCircularPatternInstance {
    pub(crate) angle: NonZeroAngle,
    pub(crate) entities: Vec<SketchEntityId>,
}

/// A circular pattern: its seed, and its instances without the seed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchCircularPattern {
    pub(crate) center: SketchEntityId,
    pub(crate) angle: Angle,
    pub(crate) angle_parameter: Option<ParameterId>,
    pub(crate) count_parameter: Option<ParameterId>,
    pub(crate) seed: Vec<SketchEntityId>,
    pub(crate) instances: Vec<SketchCircularPatternInstance>,
}

impl SketchCircularPattern {
    /// Whether each instance holds as many entities as the seed, every entity
    /// once and none the center.
    fn consistent(&self) -> bool {
        let mut entities = HashSet::from([&self.center]);
        !self.seed.is_empty()
            && !self.instances.is_empty()
            && self
                .instances
                .iter()
                .all(|instance| instance.entities.len() == self.seed.len())
            && self
                .seed
                .iter()
                .chain(
                    self.instances
                        .iter()
                        .flat_map(|instance| &instance.entities),
                )
                .all(|entity| entities.insert(entity))
    }
}

/// The field of a relation record that holds an operand, with its role code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NativeOperandField {
    pub(crate) name: NonBlankString,
    pub(crate) role: Option<u32>,
}

/// An operand of a relation that stays native, as its record stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchNativeOperand {
    pub(crate) native_kind: NonBlankString,
    pub(crate) field: Option<NativeOperandField>,
    pub(crate) object_index: Option<u32>,
    pub(crate) native_ref: Option<String>,
}

impl<'a> From<&'a SketchNativeOperand> for StoredOperand<'a> {
    fn from(operand: &'a SketchNativeOperand) -> Self {
        let field = operand.field.as_ref();
        Self {
            kind: &operand.native_kind,
            field: field.map(|field| &field.name),
            role: field.and_then(|field| field.role),
            index: operand.object_index,
            record: operand.native_ref.as_deref(),
        }
    }
}

/// A relation or a dimension, of its operands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchConstraintDefinition {
    Coincident {
        entities: Vec<SketchEntityId>,
    },
    CoincidentLoci {
        loci: Vec<SketchLocus>,
    },
    Midpoint {
        point: SketchLocus,
        entity: SketchEntityId,
    },
    Concentric {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Coradial {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Collinear {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Symmetric {
        first: SketchLocus,
        second: SketchLocus,
        axis: SketchEntityId,
    },
    Horizontal {
        entity: SketchEntityId,
    },
    Vertical {
        entity: SketchEntityId,
    },
    /// An entity locked in place.
    Fixed {
        entity: SketchEntityId,
    },
    /// Two different points on one line along `axis`.
    SameCoordinate {
        first: SketchLocus,
        second: SketchLocus,
        axis: SketchAxis,
    },
    Parallel {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Perpendicular {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Tangent {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Curvature {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Equal {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Polygon {
        entities: Vec<SketchEntityId>,
    },
    SplineGroup {
        entities: Vec<SketchEntityId>,
    },
    RectangularPattern {
        pattern: SketchRectangularPattern,
    },
    CircularPattern {
        pattern: SketchCircularPattern,
    },
    TextFrame {
        text: SketchEntityId,
        frame: Vec<SketchEntityId>,
    },
    TextPath {
        text: SketchEntityId,
        path: SketchEntityId,
        glyph_transforms: Vec<Transform>,
    },
    Offset {
        pairs: Vec<SketchOffsetPair>,
        distance: Length,
        parameter: Option<OffsetParameter>,
    },
    Distance {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    /// The parameter is twice the distance of the two entities, one of which is
    /// a centreline.
    LinearDiameter {
        entities: [SketchEntityId; 2],
        parameter: ParameterId,
    },
    DistanceLoci {
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    HorizontalDistance {
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    VerticalDistance {
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    RepeatedDistance {
        measurements: Vec<SketchDistanceMeasurement>,
        parameter: ParameterId,
    },
    RepeatedLength {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    ParallelLineSetDistance {
        first: Vec<SketchEntityId>,
        second: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    Angle {
        first: SketchEntityId,
        second: SketchEntityId,
        parameter: ParameterId,
    },
    AngleToAxis {
        entity: SketchEntityId,
        axis: SketchAxis,
        parameter: ParameterId,
    },
    Radius {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    RepeatedRadius {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    Diameter {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    MajorRadius {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    MinorRadius {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    RepeatedDiameter {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    Native {
        native_kind: NonBlankString,
        native_state: Option<u64>,
        native_properties: BTreeMap<String, String>,
        entities: Vec<SketchEntityId>,
        parameter: Option<ParameterId>,
        operands: Vec<SketchNativeOperand>,
    },
}

/// Whether `entities` holds at least `least` members, each once.
fn distinct<'a, T: Eq + std::hash::Hash + 'a>(
    entities: impl IntoIterator<Item = &'a T>,
    least: usize,
) -> bool {
    let mut seen = HashSet::new();
    entities.into_iter().all(|entity| seen.insert(entity)) && seen.len() >= least
}

impl SketchConstraintDefinition {
    /// The relation, where its operands and its value can be those of one.
    pub(crate) fn consistent(self) -> Option<Self> {
        let consistent = match &self {
            Self::Coincident { entities } | Self::SplineGroup { entities } => entities.len() >= 2,
            Self::CoincidentLoci { loci } => loci.len() >= 2,
            Self::Distance { entities, .. } => !entities.is_empty(),
            Self::Polygon { entities } => distinct(entities, 3),
            Self::SameCoordinate { first, second, .. } => first != second,
            Self::RectangularPattern { pattern } => pattern.consistent(),
            Self::CircularPattern { pattern } => pattern.consistent(),
            Self::TextFrame { text, frame } => !frame.is_empty() && !frame.contains(text),
            Self::TextPath {
                text,
                path,
                glyph_transforms,
            } => text != path && !glyph_transforms.is_empty(),
            Self::RepeatedDistance { measurements, .. } => distinct(
                measurements
                    .iter()
                    .flat_map(SketchDistanceMeasurement::loci)
                    .map(SketchLocus::entity),
                1,
            ),
            Self::RepeatedLength { entities, .. }
            | Self::RepeatedRadius { entities, .. }
            | Self::RepeatedDiameter { entities, .. } => distinct(entities, 2),
            Self::ParallelLineSetDistance { first, second, .. } => {
                !first.is_empty() && !second.is_empty() && distinct(first.iter().chain(second), 3)
            }
            Self::Offset {
                pairs, distance, ..
            } => {
                distance.get() > 0.0
                    && pairs.iter().all(|pair| pair.source != pair.result)
                    && distinct(pairs.iter().map(|pair| &pair.source), 1)
                    && distinct(pairs.iter().map(|pair| &pair.result), 1)
            }
            Self::Native {
                entities, operands, ..
            } => !entities.is_empty() || !operands.is_empty(),
            Self::Midpoint { .. }
            | Self::Concentric { .. }
            | Self::Coradial { .. }
            | Self::Collinear { .. }
            | Self::Symmetric { .. }
            | Self::Horizontal { .. }
            | Self::Vertical { .. }
            | Self::Fixed { .. }
            | Self::Parallel { .. }
            | Self::Perpendicular { .. }
            | Self::Tangent { .. }
            | Self::Curvature { .. }
            | Self::Equal { .. }
            | Self::LinearDiameter { .. }
            | Self::DistanceLoci { .. }
            | Self::HorizontalDistance { .. }
            | Self::VerticalDistance { .. }
            | Self::Angle { .. }
            | Self::AngleToAxis { .. }
            | Self::Radius { .. }
            | Self::Diameter { .. }
            | Self::MajorRadius { .. }
            | Self::MinorRadius { .. } => true,
        };
        consistent.then_some(self)
    }
}

/// A spatial sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketch {
    pub(crate) id: SpatialSketchId,
    pub(crate) name: Option<String>,
    pub(crate) visible: Option<bool>,
    /// The closed planar loops of its curves.
    pub(crate) profiles: Vec<SpatialSketchProfile>,
    pub(crate) native_ref: Option<String>,
}

/// A spatial sketch entity in the direction in which a loop runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpatialSketchEntityUse {
    pub(crate) entity: SpatialSketchEntityId,
    pub(crate) reversed: bool,
}

/// A closed loop of a spatial sketch and its plane.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchProfile {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: UnitVector3,
    pub(crate) u_axis: UnitVector3,
    pub(crate) boundary: Vec<SpatialSketchEntityUse>,
}

impl SpatialSketchProfile {
    /// The loop of perpendicular axes and of entities that are each used once.
    pub(crate) fn new(
        origin: Point3,
        normal: Vector3,
        u_axis: Vector3,
        boundary: Vec<SpatialSketchEntityUse>,
    ) -> Option<Self> {
        let profile = Self {
            origin: FinitePoint3::new(origin)?,
            normal: UnitVector3::new(normal)?,
            u_axis: UnitVector3::new(u_axis)?,
            boundary,
        };
        let dot = profile.normal.as_raw().dot(*profile.u_axis.as_raw());
        (dot.abs() <= EPS_FRAME_ORTHOGONALITY
            && distinct(profile.boundary.iter().map(|usage| &usage.entity), 1))
        .then_some(profile)
    }
}

/// What a spatial sketch entity is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpatialSketchGeometry {
    Point {
        position: FinitePoint3,
    },
    Line {
        start: FinitePoint3,
        end: FinitePoint3,
    },
    Circle {
        center: FinitePoint3,
        normal: UnitVector3,
        reference_direction: UnitVector3,
        radius: PositiveLength,
    },
    Arc {
        center: FinitePoint3,
        normal: UnitVector3,
        reference_direction: UnitVector3,
        radius: PositiveLength,
        start_angle: Angle,
        end_angle: Angle,
    },
    /// The point at the parameter `t` is `center + major cos t
    /// reference_direction + minor sin t (normal x reference_direction)`.
    Ellipse {
        center: FinitePoint3,
        normal: UnitVector3,
        reference_direction: UnitVector3,
        radii: OrderedMajorRadius,
        /// The start and end parameters of an elliptical arc. `None` is the
        /// full ellipse.
        range: Option<[Angle; 2]>,
    },
    Nurbs {
        curve: NurbsCurve,
    },
    NurbsSurface {
        surface: BsplineSurface,
    },
    /// A curve that has no solved geometry. `kind` names its source form.
    Native {
        kind: &'static str,
    },
}

/// The same piece of a circle or an ellipse with a range that runs up. `across`
/// is the normal or the minor axis: the point at the angle `t` about it is the
/// point at `-t` about the opposite one.
fn ascending(across: Vector3, [start, end]: [Angle; 2]) -> Option<(Vector3, [Angle; 2])> {
    if start.get() <= end.get() {
        return Some((across, [start, end]));
    }
    Some((
        across.scale(-1.0),
        [Angle::new(-start.get())?, Angle::new(-end.get())?],
    ))
}

impl SpatialSketchGeometry {
    /// The line between the two ends of a line.
    pub(crate) fn straight(&self) -> Option<Straight> {
        match self.point_or_line()? {
            Shape::Line(line) => Some(line),
            _ => None,
        }
    }

    pub(crate) fn point_or_line(&self) -> Option<Shape> {
        let at = |point: &FinitePoint3| {
            let point = point.get();
            Vector3::new(point.x, point.y, point.z)
        };
        match self {
            Self::Point { position } => Some(Shape::Point(at(position))),
            Self::Line { start, end } => Straight::segment(at(start), at(end)).map(Shape::Line),
            _ => None,
        }
    }

    pub(crate) fn point(position: Point3) -> Option<Self> {
        Some(Self::Point {
            position: FinitePoint3::new(position)?,
        })
    }

    /// The line between two separate points.
    pub(crate) fn line(start: Point3, end: Point3) -> Option<Self> {
        let length = (end.x - start.x)
            .portable_hypot(end.y - start.y)
            .portable_hypot(end.z - start.z);
        (length > EPS_SPATIAL_LINE_LENGTH).then_some(Self::Line {
            start: FinitePoint3::new(start)?,
            end: FinitePoint3::new(end)?,
        })
    }

    /// The circle about `center` of unit, perpendicular axes.
    pub(crate) fn circle(
        center: Point3,
        normal: Vector3,
        reference_direction: Vector3,
        radius: Length,
    ) -> Option<Self> {
        let [normal, reference_direction] = [
            UnitVector3::new(normal)?,
            UnitVector3::new(reference_direction)?,
        ];
        let dot = normal.as_raw().dot(*reference_direction.as_raw());
        (dot.abs() <= EPS_FRAME_ORTHOGONALITY).then_some(Self::Circle {
            center: FinitePoint3::new(center)?,
            normal,
            reference_direction,
            radius: PositiveLength::try_from(radius).ok()?,
        })
    }

    /// The arc of [`Self::circle`] between two different angles. An arc that
    /// runs to a smaller angle is stated about the opposite normal.
    pub(crate) fn arc(
        center: Point3,
        normal: Vector3,
        reference_direction: Vector3,
        radius: Length,
        range: [Angle; 2],
    ) -> Option<Self> {
        let (normal, [start_angle, end_angle]) = ascending(normal, range)?;
        let Self::Circle {
            center,
            normal,
            reference_direction,
            radius,
        } = Self::circle(center, normal, reference_direction, radius)?
        else {
            return None;
        };
        (start_angle != end_angle).then_some(Self::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        })
    }

    /// The ellipse about `center` of the perpendicular major and minor axes,
    /// or its arc over `range`. An arc that runs to a smaller parameter is
    /// stated about the opposite normal.
    pub(crate) fn ellipse(
        center: Point3,
        [major, minor]: [Vector3; 2],
        [major_radius, minor_radius]: [PositiveLength; 2],
        range: Option<[Angle; 2]>,
    ) -> Option<Self> {
        let (minor, range) = match range {
            Some(range) => {
                let (minor, range) = ascending(minor, range)?;
                (minor, Some(range))
            }
            None => (minor, None),
        };
        let normal =
            FiniteVector3::new(major.cross(minor)).and_then(UnitVector3::normalized_nonzero)?;
        let reference_direction = UnitVector3::new(major)?;
        let dot = normal.as_raw().dot(*reference_direction.as_raw());
        (dot.abs() <= EPS_FRAME_ORTHOGONALITY).then_some(Self::Ellipse {
            center: FinitePoint3::new(center)?,
            normal,
            reference_direction,
            radii: OrderedMajorRadius::new(major_radius, minor_radius)?,
            range,
        })
    }

    /// Whether the entity is a curve: it is no point and no surface.
    pub(crate) fn is_curve(&self) -> bool {
        matches!(
            self,
            Self::Line { .. }
                | Self::Circle { .. }
                | Self::Arc { .. }
                | Self::Ellipse { .. }
                | Self::Nurbs { .. }
                | Self::Native { .. }
        )
    }

    /// The NURBS curve of a degree of at least one and of positive weights.
    pub(crate) fn nurbs(curve: NurbsCurve) -> Option<Self> {
        let weighted = curve
            .weights()
            .is_none_or(|weights| weights.iter().all(|weight| weight.get() > 0.0));
        (curve.degree() != 0 && weighted).then_some(Self::Nurbs { curve })
    }
}

/// An entity of a spatial sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchEntity {
    id: SpatialSketchEntityId,
    pub(crate) sketch: SpatialSketchId,
    pub(crate) geometry: SpatialSketchGeometry,
    pub(crate) native_ref: Option<String>,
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
            geometry,
            native_ref: None,
        }
    }

    pub(crate) fn id(&self) -> &SpatialSketchEntityId {
        &self.id
    }

    pub(crate) fn with_native_ref(mut self, native_ref: Option<String>) -> Self {
        self.native_ref = native_ref;
        self
    }
}

/// A relation or a dimension of a spatial sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchConstraint {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SpatialSketchId,
    pub(crate) definition: SpatialSketchConstraintDefinition,
    pub(crate) native_ref: Option<String>,
}

/// Two entities of a spatial sketch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpatialSketchEntityPair {
    pub(crate) first: SpatialSketchEntityId,
    pub(crate) second: SpatialSketchEntityId,
}

/// A relation or a dimension, of its operands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpatialSketchConstraintDefinition {
    /// A point of the sketch held at its stored position.
    Fixed { entity: SpatialSketchEntityId },
    Coincident {
        first: SpatialSketchEntityId,
        second: SpatialSketchEntityId,
    },
    Concentric {
        first: SpatialSketchEntityId,
        second: SpatialSketchEntityId,
    },
    Symmetric {
        first: SpatialSketchEntityId,
        second: SpatialSketchEntityId,
        axis: SpatialSketchEntityId,
    },
    PointOnSurface {
        point: SpatialSketchEntityId,
        surface: SpatialSketchEntityId,
    },
    Midpoint {
        point: SpatialSketchEntityId,
        entity: SpatialSketchEntityId,
    },
    Tangent {
        first: SpatialSketchEntityId,
        second: SpatialSketchEntityId,
    },
    ParallelToDirection {
        entity: SpatialSketchEntityId,
        direction: UnitVector3,
    },
    SplineGroup {
        entities: Vec<SpatialSketchEntityId>,
    },
    Offset {
        sources: Vec<SpatialSketchEntityId>,
        results: Vec<SpatialSketchEntityId>,
        normal: UnitVector3,
        distance: PositiveLength,
        parameter: Option<OffsetParameter>,
    },
    PointDistance {
        first: SpatialSketchEntityId,
        second: SpatialSketchEntityId,
        parameter: ParameterId,
    },
    PointLineDistance {
        point: SpatialSketchEntityId,
        line: SpatialSketchEntityId,
        parameter: ParameterId,
    },
    LineLength {
        entity: SpatialSketchEntityId,
        parameter: ParameterId,
    },
    /// The radius or the diameter of a circle or an arc.
    Radial {
        entity: SpatialSketchEntityId,
        measure: RadialMeasure,
        parameter: ParameterId,
    },
    RepeatedLineLength {
        entities: Vec<SpatialSketchEntityId>,
        parameter: ParameterId,
    },
    ParallelLineDistance {
        first: SpatialSketchEntityId,
        second: SpatialSketchEntityId,
        parameter: ParameterId,
    },
    RepeatedParallelLineDistance {
        pairs: Vec<SpatialSketchEntityPair>,
        parameter: ParameterId,
    },
    ParallelLineSetDistance {
        first: Vec<SpatialSketchEntityId>,
        second: Vec<SpatialSketchEntityId>,
        parameter: ParameterId,
    },
    Native {
        native_kind: NonBlankString,
        native_state: Option<u64>,
        parameter: Option<ParameterId>,
        operands: Vec<SketchNativeOperand>,
    },
}

impl SpatialSketchConstraintDefinition {
    /// The parameter that a dimension binds.
    pub(crate) fn parameter(&self) -> Option<&ParameterId> {
        match self {
            Self::PointDistance { parameter, .. }
            | Self::PointLineDistance { parameter, .. }
            | Self::LineLength { parameter, .. }
            | Self::Radial { parameter, .. }
            | Self::RepeatedLineLength { parameter, .. }
            | Self::ParallelLineDistance { parameter, .. }
            | Self::RepeatedParallelLineDistance { parameter, .. }
            | Self::ParallelLineSetDistance { parameter, .. } => Some(parameter),
            Self::Offset { parameter, .. } => parameter.as_ref().map(|parameter| &parameter.id),
            Self::Native { parameter, .. } => parameter.as_ref(),
            Self::Fixed { .. }
            | Self::Coincident { .. }
            | Self::Concentric { .. }
            | Self::Symmetric { .. }
            | Self::PointOnSurface { .. }
            | Self::Midpoint { .. }
            | Self::Tangent { .. }
            | Self::ParallelToDirection { .. }
            | Self::SplineGroup { .. } => None,
        }
    }

    /// The relation, where its operands can be those of one.
    pub(crate) fn consistent(self) -> Option<Self> {
        let consistent = match &self {
            Self::Fixed { .. } => true,
            Self::Coincident { first, second }
            | Self::Concentric { first, second }
            | Self::Tangent { first, second }
            | Self::PointDistance { first, second, .. }
            | Self::ParallelLineDistance { first, second, .. } => first != second,
            Self::Symmetric {
                first,
                second,
                axis,
            } => distinct([first, second, axis], 3),
            Self::PointOnSurface { point, surface } => point != surface,
            Self::Midpoint { point, entity } => point != entity,
            Self::PointLineDistance { point, line, .. } => point != line,
            Self::RepeatedLineLength { entities, .. } | Self::SplineGroup { entities } => {
                distinct(entities, 2)
            }
            Self::RepeatedParallelLineDistance { pairs, .. } => {
                distinct(pairs.iter().flat_map(|pair| [&pair.first, &pair.second]), 4)
            }
            Self::ParallelLineSetDistance { first, second, .. } => {
                !first.is_empty() && !second.is_empty() && distinct(first.iter().chain(second), 3)
            }
            Self::Offset {
                sources, results, ..
            } => {
                !sources.is_empty()
                    && !results.is_empty()
                    && distinct(sources.iter().chain(results), 2)
            }
            Self::Native { operands, .. } => !operands.is_empty(),
            Self::LineLength { .. } | Self::Radial { .. } | Self::ParallelToDirection { .. } => {
                true
            }
        };
        consistent.then_some(self)
    }
}

/// Whether `text` states nonblank text and font family, and a font weight
/// of 400, 500, or 750.
pub(crate) fn text_admits(text: &SketchText) -> bool {
    NonBlankString::new(text.text.clone()).is_some()
        && NonBlankString::new(text.font_family.clone()).is_some()
        && matches!(text.font_weight, 400 | 500 | 750)
}

#[cfg(test)]
mod tests {
    use super::SketchFrame;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};

    #[test]
    fn a_placed_point_projects_to_its_sketch_coordinates() {
        let frame = SketchFrame::new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap();
        let placed = frame.place(Point2::new(4.0, 5.0));
        assert_eq!(placed, Point3::new(-4.0, 6.0, 3.0));
        let above = placed.translated(Vector3::new(0.0, 0.0, 1.0), 7.0);
        assert_eq!(frame.project(above), Point2::new(4.0, 5.0));
    }
}
