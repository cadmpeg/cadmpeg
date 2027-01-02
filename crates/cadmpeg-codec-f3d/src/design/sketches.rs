// SPDX-License-Identifier: Apache-2.0
//! The sketches of a Fusion document, as its sketch records state them.
//!
//! A planar sketch holds its curves in sketch millimetres and a spatial sketch
//! in model millimetres.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{
    SketchConstraintId, SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, RadialMeasure};
use cadmpeg_ir::design::regions::ArrangedEntity;
use cadmpeg_ir::design::sketch_measure::{Shape, Straight};
use cadmpeg_ir::design::stated_relation::{
    FixedCoordinate, SameCoordinate, SketchLocus, StoredOperand,
};
use cadmpeg_ir::geometry::analytic::OrderedMajorRadius;
use cadmpeg_ir::geometry::nurbs::{BsplineSurface, NurbsCurve};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroAngle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2, UnitVector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::transform::Transform;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use cadmpeg_f3d_native::records::sketch_geometry::SketchText;

mod read;

pub(crate) use read::{read, Sketches, Sources};

const EPS_FRAME_ORTHOGONALITY: f64 = 1.0e-9;

const EPS_SPATIAL_LINE_LENGTH: f64 = 1.0e-12;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SketchFrame {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: FiniteVector3,
    pub(crate) u_axis: FiniteVector3,
}

impl SketchFrame {
    pub(crate) fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        let frame = Self {
            origin: FinitePoint3::new(origin)?,
            normal: FiniteVector3::new(normal)?,
            u_axis: FiniteVector3::new(u_axis)?,
        };
        let unit = frame.unit()?;
        (unit.normal.get().dot(unit.u_axis.get()).abs() <= EPS_FRAME_ORTHOGONALITY).then_some(frame)
    }

    /// This frame after the rigid motion `by`.
    pub(crate) fn moved(&self, by: Transform) -> Option<Self> {
        Self::new(
            by.apply_point(self.origin.get())?.get(),
            by.apply_vector(self.normal.get())?.get(),
            by.apply_vector(self.u_axis.get())?.get(),
        )
    }

    pub(crate) fn unit(&self) -> Option<Self> {
        let [normal, u_axis] = [self.normal.unit_nonzero()?, self.u_axis.unit_nonzero()?];
        Some(Self {
            origin: self.origin,
            normal: FiniteVector3::new(normal)?,
            u_axis: FiniteVector3::new(u_axis)?,
        })
    }

    pub(crate) fn v_axis(&self) -> Vector3 {
        self.normal.cross(self.u_axis.get())
    }

    pub(crate) fn project(&self, point: Point3) -> Point2 {
        let offset = point.vector_from(self.origin.get());
        Point2::new(offset.dot(self.u_axis.get()), offset.dot(self.v_axis()))
    }

    pub(crate) fn place(&self, point: Point2) -> Point3 {
        self.origin
            .translated(self.u_axis.get(), point.u)
            .translated(self.v_axis(), point.v)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sketch {
    pub(crate) id: SketchId,
    pub(crate) name: Option<String>,
    pub(crate) visible: Option<bool>,
    pub(crate) frame: SketchFrame,
    pub(crate) origin: Option<cadmpeg_ir::design::ops::sketch::SketchOrigin>,
    pub(crate) profiles: Vec<Vec<SketchEntityUse>>,
    pub(crate) native_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchEntityUse {
    pub(crate) entity: SketchEntityId,
    pub(crate) reversed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchGeometry {
    Curve(PlanarCurve),
    Text(Box<SketchText>),
}

impl SketchGeometry {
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

    /// The box of [`PlanarCurve::bounds`], also for an arc that runs clockwise.
    pub(crate) fn bounds(&self) -> Option<[Point2; 2]> {
        neutral_curve(self.curve()?).bounds()
    }

    /// The bounded line or circular arc, in its stored direction. `None` for
    /// every other geometry, a full circle included.
    pub(crate) fn segment(&self) -> Option<PlanarSegment> {
        match self.curve()? {
            PlanarCurve::Line { start, end } => Some(PlanarSegment::Line {
                start: start.get(),
                end: end.get(),
            }),
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => Some(PlanarSegment::Arc {
                center: center.get(),
                radius: *radius,
                start_angle: start.get(),
                end_angle: end.get(),
            }),
            _ => None,
        }
    }

    /// The bounded line or circular arc, with a full circle as an arc of a whole
    /// turn from the angle zero.
    pub(crate) fn whole_segment(&self) -> Option<PlanarSegment> {
        match self.curve()? {
            PlanarCurve::Circle { center, radius } => Some(PlanarSegment::Arc {
                center: center.get(),
                radius: *radius,
                start_angle: 0.0,
                end_angle: std::f64::consts::TAU,
            }),
            _ => self.segment(),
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

    fn is_text(&self) -> bool {
        matches!(self.geometry, SketchGeometry::Text(_))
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
            construction: entity.construction || entity.is_text(),
            point: false,
            non_curve: false,
            curve: entity.geometry.curve().map(neutral_curve),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchConstraint {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) definition: SketchConstraintDefinition,
    pub(crate) driving: Option<bool>,
    pub(crate) native_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchAxis {
    Horizontal,
    Vertical,
}

impl SketchAxis {
    /// The coordinate that two loci share where the line through them has this
    /// direction.
    pub(crate) const fn fixed_coordinate(self) -> FixedCoordinate {
        match self {
            Self::Horizontal => FixedCoordinate::V,
            Self::Vertical => FixedCoordinate::U,
        }
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchOffsetPair {
    pub(crate) source: SketchEntityId,
    pub(crate) result: SketchEntityId,
    pub(crate) source_reversed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OffsetParameter {
    pub(crate) id: ParameterId,
    pub(crate) negated: bool,
}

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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPatternDirection {
    pub(crate) direction: UnitVector2,
    pub(crate) spacing: Length,
    pub(crate) distance: Option<SketchPatternDistance>,
    pub(crate) count_parameter: Option<ParameterId>,
}

/// A rectangular pattern: its rows of instances, the seed first. A suppressed
/// instance holds no entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchRectangularPattern {
    pub(crate) directions: [SketchPatternDirection; 2],
    pub(crate) rows: Vec<Vec<Vec<SketchEntityId>>>,
}

impl SketchRectangularPattern {
    /// Whether the directions are perpendicular and each row holds as many
    /// instances, each of as many entities or of none, every entity once.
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
                other.len() == row.len()
                    && other
                        .iter()
                        .all(|instance| instance.is_empty() || instance.len() == arity)
            })
            && self
                .rows
                .iter()
                .flatten()
                .flatten()
                .all(|entity| entities.insert(entity))
    }
}

/// An instance of a circular pattern. A suppressed instance holds no entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchCircularPatternInstance {
    pub(crate) angle: NonZeroAngle,
    pub(crate) entities: Vec<SketchEntityId>,
}

/// The part of the pattern angle between two instances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CircularStep {
    /// The angle divided by the instance count: the next step returns to the
    /// seed of a full turn.
    PerInstance,
    /// The angle divided by the gaps between the instances: the last instance
    /// stands at the angle.
    PerGap,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchCircularPattern {
    pub(crate) center: SketchEntityId,
    pub(crate) angle: Angle,
    pub(crate) step: CircularStep,
    pub(crate) angle_parameter: Option<ParameterId>,
    pub(crate) count_parameter: Option<ParameterId>,
    pub(crate) seed: Vec<SketchEntityId>,
    pub(crate) instances: Vec<SketchCircularPatternInstance>,
}

impl SketchCircularPattern {
    /// Whether each instance holds as many entities as the seed or none, every
    /// entity once and none the center.
    fn consistent(&self) -> bool {
        let mut entities = HashSet::from([&self.center]);
        !self.seed.is_empty()
            && !self.instances.is_empty()
            && self.instances.iter().all(|instance| {
                instance.entities.is_empty() || instance.entities.len() == self.seed.len()
            })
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NativeOperandField {
    pub(crate) name: NonBlankString,
    pub(crate) role: Option<u32>,
}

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

/// The angle swept from the start-to-end direction of one line to that of
/// another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AngleSweep {
    /// The direction of the second line is reversed.
    pub(crate) second_reversed: bool,
    /// The angle is swept clockwise about the sketch normal.
    pub(crate) clockwise: bool,
}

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
    Fixed {
        entity: SketchEntityId,
    },
    SameCoordinate {
        relation: SameCoordinate,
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
        /// Which angle between the lines the parameter is, where the frame
        /// of the dimension states it.
        sweep: Option<AngleSweep>,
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

/// The sides of the control polygon of a spline group with the two poles that
/// each joins: the NURBS, which has `count` poles, is the last member, and
/// member `i` joins the poles `i` and `i + 1`. `None` where the members do not
/// count the poles.
pub(crate) fn polygon_sides<'m, M, P: Copy + 'm>(
    members: &'m [M],
    count: usize,
    mut poles: impl Iterator<Item = P> + 'm,
) -> Option<impl Iterator<Item = (&'m M, [P; 2])> + 'm> {
    if members.len() != count {
        return None;
    }
    let (_, sides) = members.split_last()?;
    let mut first = poles.next()?;
    Some(sides.iter().zip(poles).map(move |(side, second)| {
        let joined = [first, second];
        first = second;
        (side, joined)
    }))
}

fn distinct<'a, T: Eq + std::hash::Hash + 'a>(
    entities: impl IntoIterator<Item = &'a T>,
    least: usize,
) -> bool {
    let mut seen = HashSet::new();
    entities.into_iter().all(|entity| seen.insert(entity)) && seen.len() >= least
}

impl SketchConstraintDefinition {
    pub(crate) fn consistent(self) -> Option<Self> {
        let consistent = match &self {
            Self::Coincident { entities } | Self::SplineGroup { entities } => entities.len() >= 2,
            Self::CoincidentLoci { loci } => loci.len() >= 2,
            Self::Distance { entities, .. } => !entities.is_empty(),
            Self::Polygon { entities } => distinct(entities, 3),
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
            Self::Midpoint { point, entity } => point.entity() != entity,
            Self::Symmetric {
                first,
                second,
                axis,
            } => first != second && first.entity() != axis && second.entity() != axis,
            Self::LinearDiameter {
                entities: [first, second],
                ..
            }
            | Self::Concentric { first, second }
            | Self::Coradial { first, second }
            | Self::Collinear { first, second }
            | Self::Parallel { first, second }
            | Self::Perpendicular { first, second }
            | Self::Tangent { first, second }
            | Self::Curvature { first, second }
            | Self::Equal { first, second }
            | Self::Angle { first, second, .. } => first != second,
            Self::Horizontal { .. }
            | Self::Vertical { .. }
            | Self::SameCoordinate { .. }
            | Self::Fixed { .. }
            | Self::DistanceLoci { .. }
            | Self::HorizontalDistance { .. }
            | Self::VerticalDistance { .. }
            | Self::AngleToAxis { .. }
            | Self::Radius { .. }
            | Self::Diameter { .. }
            | Self::MajorRadius { .. }
            | Self::MinorRadius { .. } => true,
        };
        consistent.then_some(self)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketch {
    pub(crate) id: SpatialSketchId,
    pub(crate) name: Option<String>,
    pub(crate) visible: Option<bool>,
    pub(crate) profiles: Vec<SpatialSketchProfile>,
    pub(crate) native_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpatialSketchEntityUse {
    pub(crate) entity: SpatialSketchEntityId,
    pub(crate) reversed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchProfile {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: UnitVector3,
    pub(crate) u_axis: UnitVector3,
    pub(crate) boundary: Vec<SpatialSketchEntityUse>,
}

impl SpatialSketchProfile {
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
    Ellipse {
        center: FinitePoint3,
        normal: UnitVector3,
        reference_direction: UnitVector3,
        radii: OrderedMajorRadius,
        range: Option<[Angle; 2]>,
    },
    Nurbs {
        curve: NurbsCurve,
    },
    NurbsSurface {
        surface: BsplineSurface,
    },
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
    pub(in crate::design) fn conic_point(&self, at: f64) -> Option<Point3> {
        match self {
            Self::Arc {
                center,
                normal,
                reference_direction,
                radius,
                ..
            } => {
                let reference_direction = reference_direction.as_raw();
                let transverse = normal.as_raw().cross(*reference_direction);
                let first = reference_direction.scale(at.cos());
                let second = transverse.scale(at.sin());
                Some(center.translated(
                    Vector3::new(first.x + second.x, first.y + second.y, first.z + second.z),
                    radius.get(),
                ))
            }
            Self::Ellipse {
                center,
                normal,
                reference_direction,
                radii,
                ..
            } => {
                let major = *reference_direction.as_raw();
                let minor = normal.as_raw().cross(major);
                let first = major.scale(radii.major().get() * at.cos());
                let second = minor.scale(radii.minor().get() * at.sin());
                Some(center.translated(
                    Vector3::new(first.x + second.x, first.y + second.y, first.z + second.z),
                    1.0,
                ))
            }
            _ => None,
        }
    }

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

    pub(crate) fn line(start: Point3, end: Point3) -> Option<Self> {
        let length = (end.x - start.x)
            .portable_hypot(end.y - start.y)
            .portable_hypot(end.z - start.z);
        (length > EPS_SPATIAL_LINE_LENGTH).then_some(Self::Line {
            start: FinitePoint3::new(start)?,
            end: FinitePoint3::new(end)?,
        })
    }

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

    pub(crate) fn nurbs(curve: NurbsCurve) -> Option<Self> {
        let weighted = curve
            .weights()
            .is_none_or(|weights| weights.iter().all(|weight| weight.get() > 0.0));
        (curve.degree() != 0 && weighted).then_some(Self::Nurbs { curve })
    }
}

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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialSketchConstraint {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SpatialSketchId,
    pub(crate) definition: SpatialSketchConstraintDefinition,
    pub(crate) driving: Option<bool>,
    pub(crate) native_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpatialSketchEntityPair {
    pub(crate) first: SpatialSketchEntityId,
    pub(crate) second: SpatialSketchEntityId,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpatialSketchConstraintDefinition {
    Fixed {
        entity: SpatialSketchEntityId,
    },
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

pub(crate) fn text_admits(text: &SketchText) -> bool {
    NonBlankString::new(text.text.clone()).is_some()
        && NonBlankString::new(text.font_family.clone()).is_some()
}

#[cfg(test)]
mod tests {
    use super::{text_admits, SketchFrame, SketchGeometry};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::FinitePoint2;
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use std::f64::consts::PI;

    #[test]
    fn a_text_has_a_neutral_form_with_any_font_weight_and_none_without_content() {
        let mut text = crate::test_support::sketch_text::neutral_text_record();
        for weight in [100, 400, 700] {
            text.font_weight = weight;
            assert!(text_admits(&text), "{weight}");
        }
        text.text.clear();
        assert!(!text_admits(&text));
    }

    #[test]
    fn the_box_of_an_arc_is_the_same_in_both_directions() {
        for [start, end] in [[0.0, PI], [PI, 0.0]] {
            let arc = SketchGeometry::Curve(PlanarCurve::Arc {
                center: FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
                radius: PositiveLength::new(2.0).unwrap(),
                start: Angle::new(start).unwrap(),
                end: Angle::new(end).unwrap(),
            });
            let wanted = [Point2::new(-1.0, 2.0), Point2::new(3.0, 4.0)];
            for (found, wanted) in arc.bounds().unwrap().into_iter().zip(wanted) {
                assert!((found.u - wanted.u).hypot(found.v - wanted.v) < 1.0e-12);
            }
        }
    }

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

    #[test]
    fn planar_pair_relation_rejects_duplicate_entity() {
        let entity = cadmpeg_ir::design::ids::SketchEntityId::mint("f3d:test:entity#1").unwrap();
        let parameter = cadmpeg_ir::design::ids::ParameterId::mint("f3d:test:param#1").unwrap();
        let angle = super::SketchConstraintDefinition::Angle {
            first: entity.clone(),
            second: entity,
            sweep: None,
            parameter,
        };
        assert!(angle.consistent().is_none());
    }
}
