// SPDX-License-Identifier: Apache-2.0
//! The sketch record, typed where it is read.
//!
//! A curve, a frame, and a relation are stated here from the segment record.
//! The arena fill is copied from that statement. Deleting the fill removes
//! the arena record and leaves the design record unchanged.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure,
    SketchConstraint as DesignConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::regions::ArrangedEntity;
use cadmpeg_ir::design::selection::{Anchor, Members, OrderedSelection, PickTarget, Picked, Picks};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::geometry::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::sketches::{
    NativeOperandField, Sketch, SketchConstraint, SketchConstraintDefinition,
    SketchConstraintDefinitionInput, SketchConstraintId, SketchCoordinateAxis, SketchEntity,
    SketchEntityId, SketchEntityUse, SketchId, SketchLocus, SketchNativeOperand, SketchPlacement,
};
use cadmpeg_ir::units::{FinitePoint2, UnitVector3};

use crate::design::PmDcUnitDimension;
use crate::loss::InventorLossCode;

/// The curve read from one sketch-entity record.
///
/// `planar` is the typed curve. A record that stays native has `native_kind`
/// and no planar curve. `ends` are the start and end of a bounded curve, in
/// sketch millimetres. `ellipse_angle` is the stored major-axis angle; the
/// arena ellipse copies it, and the planar curve carries the axis direction.
#[derive(Clone)]
pub(crate) struct ReadCurve {
    pub(crate) planar: Option<PlanarCurve>,
    pub(crate) native_kind: Option<cadmpeg_core::text::NonBlankString>,
    pub(crate) ends: Option<[[f64; 2]; 2]>,
    pub(crate) ellipse_angle: Option<Angle>,
}

impl ReadCurve {
    pub(crate) fn geometric(planar: PlanarCurve) -> Self {
        let ends = planar_ends(&planar);
        Self {
            planar: Some(planar),
            native_kind: None,
            ends,
            ellipse_angle: None,
        }
    }

    pub(crate) fn ellipse(planar: PlanarCurve, angle: Angle) -> Self {
        let ends = planar_ends(&planar);
        Self {
            planar: Some(planar),
            native_kind: None,
            ends,
            ellipse_angle: Some(angle),
        }
    }

    pub(crate) fn native(kind: cadmpeg_core::text::NonBlankString) -> Self {
        Self {
            planar: None,
            native_kind: Some(kind),
            ends: None,
            ellipse_angle: None,
        }
    }
}

/// One sketch entity as read, before the arena fill.
#[derive(Clone)]
pub(crate) struct ReadEntity {
    pub(crate) id: SketchEntityId,
    pub(crate) sketch: SketchId,
    pub(crate) curve: ReadCurve,
    pub(crate) construction: bool,
    pub(crate) native_ref: Option<String>,
    pub(crate) endpoint_refs: Vec<String>,
}

impl ReadEntity {
    pub(crate) fn is_point(&self) -> bool {
        matches!(self.curve.planar, Some(PlanarCurve::Point(_)))
    }
}

/// The stored placement of a sketch: a nonzero normal and a nonzero u axis
/// that is perpendicular to it.
#[derive(Clone, Copy)]
pub(crate) struct SketchAxes {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: FiniteVector3,
    pub(crate) u_axis: FiniteVector3,
}

impl SketchAxes {
    pub(crate) fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        let (origin, normal, u_axis) = SketchPlacement::try_resolved(origin, normal, u_axis)
            .ok()?
            .resolved()?;
        Some(Self {
            origin,
            normal,
            u_axis,
        })
    }
}

impl<'a> From<&'a ReadEntity> for ArrangedEntity<'a> {
    fn from(entity: &'a ReadEntity) -> Self {
        Self {
            id: &entity.id,
            sketch: &entity.sketch,
            construction: entity.construction,
            curve: entity.curve.planar.as_ref().map(Cow::Borrowed),
        }
    }
}

/// One sketch as read. `frame` is absent when the stored axes do not
/// normalize; the sketch still exists and the design plane then carries an
/// unread support.
#[derive(Clone)]
pub(crate) struct ReadSketch {
    pub(crate) id: SketchId,
    /// The history feature this sketch record owns.
    pub(crate) owner: FeatureId,
    pub(crate) name: Option<String>,
    pub(crate) frame: Option<FrameValue>,
    pub(crate) axes: SketchAxes,
    /// The loops that the curves of the sketch close, in record order.
    pub(crate) profiles: Vec<Vec<SketchEntityUse>>,
    pub(crate) native_ref: Option<String>,
}

/// One sketch constraint as read, with the loss of a relation that stays native.
#[derive(Clone)]
pub(crate) struct ReadConstraint {
    pub(crate) design: DesignConstraint<Planar>,
    pub(crate) loss: Option<LossNote>,
}

/// The curves, sketches, and constraints read from one inventory.
pub(crate) struct SketchReads {
    pub(crate) sketches: Vec<ReadSketch>,
    pub(crate) entities: Vec<ReadEntity>,
    pub(crate) constraints: Vec<ReadConstraint>,
}

impl SketchReads {
    pub(crate) const EMPTY: Self = Self {
        sketches: Vec::new(),
        entities: Vec::new(),
        constraints: Vec::new(),
    };
}

/// What one line record is. A degenerate line wins over a carrier conflict.
/// The arena and the design both omit the line; neither stores a guessed segment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineDecision {
    Project,
    CarrierConflict,
    Degenerate { rounded: bool },
}

pub(crate) fn line_decision(
    key: &(&str, u32),
    conflicted: &HashSet<(&str, u32)>,
    degenerate: &HashSet<(&str, u32)>,
    rounded: &HashSet<(&str, u32)>,
) -> LineDecision {
    if degenerate.contains(key) {
        LineDecision::Degenerate {
            rounded: rounded.contains(key),
        }
    } else if conflicted.contains(key) {
        LineDecision::CarrierConflict
    } else {
        LineDecision::Project
    }
}

/// One operand of a native relation, as the constraint record stores it.
///
/// `kind` is the operand family (`record_reference`). `field` is the record
/// field that holds the reference. `index` is that reference's object index.
/// `record` is the sketch-entity record the reference names, when it names one.
#[derive(Clone)]
pub(crate) struct NativeOperand {
    pub(crate) kind: cadmpeg_core::text::NonBlankString,
    pub(crate) field: cadmpeg_core::text::NonBlankString,
    pub(crate) index: u32,
    pub(crate) record: Option<String>,
}

/// The relation decided from one constraint record. The arena kind and the
/// design relation are both read from this value.
#[derive(Clone)]
pub(crate) enum RelationDecision {
    Coincident([SketchEntityId; 2]),
    Parallel([SketchEntityId; 2]),
    Perpendicular([SketchEntityId; 2]),
    Tangent([SketchEntityId; 2]),
    Horizontal(SketchEntityId),
    Vertical(SketchEntityId),
    HorizontalDistance {
        first: SketchEntityId,
        second: SketchEntityId,
        parameter: ParameterId,
    },
    VerticalDistance {
        first: SketchEntityId,
        second: SketchEntityId,
        parameter: ParameterId,
    },
    Radius {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    Diameter {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    Equal([SketchEntityId; 2]),
    Distance {
        first: SketchEntityId,
        second: SketchEntityId,
        parameter: ParameterId,
    },
    Fixed(SketchEntityId),
    SameCoordinate {
        first: SketchEntityId,
        second: SketchEntityId,
        axis: SketchCoordinateAxis,
    },
    Collinear([SketchEntityId; 2]),
    EqualDistance {
        first: [SketchEntityId; 2],
        second: [SketchEntityId; 2],
    },
    Symmetric {
        first: SketchEntityId,
        second: SketchEntityId,
        axis: SketchEntityId,
    },
    Midpoint {
        point: SketchEntityId,
        of: SketchEntityId,
    },
    Native {
        native_kind: cadmpeg_core::text::NonBlankString,
        native_state: Option<u64>,
        native_flags: Option<u64>,
        entities: Vec<SketchEntityId>,
        parameter: Option<ParameterId>,
        operands: Vec<NativeOperand>,
    },
}

/// A constraint whose arena fill is known and whose design relation is stated
/// once the sketch's entities are closed.
pub(crate) struct PendingConstraint {
    pub(crate) decision: RelationDecision,
    pub(crate) orientation: Option<u32>,
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) native_ref: String,
}

pub(crate) fn quantity(dimension: PmDcUnitDimension) -> Quantity {
    match dimension {
        PmDcUnitDimension::Length => Quantity::LENGTH,
        PmDcUnitDimension::Angle => Quantity::ANGLE,
        PmDcUnitDimension::Dimensionless => Quantity::REAL,
    }
}

/// Whether the sketch admits the values of `curve`.
pub(crate) fn admits(curve: &ReadCurve) -> bool {
    arena_geometry(curve).is_some()
}

/// The arena geometry copied from `curve`.
pub(crate) fn arena_geometry(curve: &ReadCurve) -> Option<cadmpeg_ir::sketches::SketchGeometry> {
    use cadmpeg_ir::sketches::SketchGeometry;
    use cadmpeg_ir::sketches::SketchGeometryDefinition as Definition;
    let Some(planar) = &curve.planar else {
        return Some(SketchGeometry::native(curve.native_kind.clone()?));
    };
    let point = |value: FinitePoint2| value.get();
    let length = |value: PositiveLength| Length::new(value.get());
    Some(match planar {
        PlanarCurve::Point(position) => SketchGeometry::try_from(Definition::Point {
            position: point(*position),
        })
        .ok()?,
        PlanarCurve::Line { start, end } => SketchGeometry::try_from(Definition::Line {
            start: point(*start),
            end: point(*end),
        })
        .ok()?,
        PlanarCurve::Circle { center, radius } => SketchGeometry::try_from(Definition::Circle {
            center: point(*center),
            radius: length(*radius)?,
        })
        .ok()?,
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => SketchGeometry::try_from(Definition::Arc {
            center: point(*center),
            radius: length(*radius)?,
            start_angle: *start,
            end_angle: *end,
        })
        .ok()?,
        PlanarCurve::Ellipse {
            center,
            radii,
            range,
            ..
        } => SketchGeometry::try_from(Definition::Ellipse {
            center: point(*center),
            major_angle: curve.ellipse_angle?,
            radii: cadmpeg_ir::sketches::EllipseRadii {
                major_radius: length(radii[0])?,
                minor_radius: length(radii[1])?,
            },
            bounds: *range,
        })
        .ok()?,
        PlanarCurve::Nurbs(nurbs) => SketchGeometry::nurbs(nurbs.clone()),
        PlanarCurve::InfiniteLine { .. }
        | PlanarCurve::Parabola { .. }
        | PlanarCurve::Hyperbola { .. }
        | PlanarCurve::Spatial(_) => return None,
    })
}

/// The record read of an arena entity a test already built.
#[cfg(test)]
pub(crate) fn entity_read(entity: &SketchEntity) -> ReadEntity {
    use cadmpeg_ir::sketches::SketchGeometryDefinition as Definition;
    let curve = match entity.geometry.definition() {
        Definition::Point { position } => ReadCurve::geometric(PlanarCurve::Point(*position)),
        Definition::Line { start, end } => ReadCurve::geometric(PlanarCurve::Line {
            start: *start,
            end: *end,
        }),
        Definition::Circle { center, radius } => ReadCurve::geometric(PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        }),
        Definition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => ReadCurve::geometric(PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        }),
        Definition::Ellipse { .. } => ReadCurve::native(cadmpeg_core::nonblank_literal!("ellipse")),
        Definition::Nurbs { curve } => ReadCurve::geometric(PlanarCurve::Nurbs(curve.clone())),
        Definition::Native { native_kind } => ReadCurve::native(native_kind.clone()),
        _ => panic!("test entity has no planar curve"),
    };
    ReadEntity {
        id: entity.id().clone(),
        sketch: entity.sketch.clone(),
        curve,
        construction: entity.construction,
        native_ref: entity.native_ref.clone(),
        endpoint_refs: entity.endpoint_refs.clone(),
    }
}

/// The record read of an arena sketch a test already built.
#[cfg(test)]
pub(crate) fn sketch_read(sketch: &Sketch) -> ReadSketch {
    let (origin, normal, u_axis) = sketch.resolved_placement().expect("placed sketch");
    ReadSketch {
        id: sketch.id.clone(),
        owner: FeatureId::mint("inventor:design:feature#sketch-owner").expect("feature id"),
        name: sketch.name.clone(),
        frame: frame_value(origin, normal, u_axis),
        axes: SketchAxes {
            origin,
            normal,
            u_axis,
        },
        profiles: sketch.profiles.iter().cloned().collect(),
        native_ref: sketch.native_ref.clone(),
    }
}

/// The arena entity copied from `read`.
pub(crate) fn arena_entity(read: &ReadEntity) -> Option<SketchEntity> {
    Some(
        SketchEntity::new(
            read.id.clone(),
            read.sketch.clone(),
            arena_geometry(&read.curve)?,
        )
        .with_construction(read.construction)
        .with_native_ref(read.native_ref.clone())
        .with_endpoint_refs(read.endpoint_refs.clone()),
    )
}

/// The arena sketch copied from `read`, with the loops `added` after its own.
pub(crate) fn arena_sketch(
    read: &ReadSketch,
    added: &[Vec<SketchEntityUse>],
) -> Result<Sketch, CodecError> {
    let SketchAxes {
        origin,
        normal,
        u_axis,
    } = read.axes;
    Ok(Sketch {
        id: read.id.clone(),
        name: read.name.clone(),
        configuration: None,
        visible: None,
        placement: SketchPlacement::try_resolved(origin.get(), normal.get(), u_axis.get())
            .map_err(CodecError::malformed)?,
        profiles: read
            .profiles
            .iter()
            .chain(added)
            .cloned()
            .collect::<Vec<_>>()
            .try_into()
            .map_err(CodecError::malformed)?,
        native_ref: read.native_ref.clone(),
    })
}

/// The frame of the stored origin and unit axes. `None` when either axis
/// does not normalize; the sketch placement can still be admitted.
pub(crate) fn frame_value(
    origin: FinitePoint3,
    normal: FiniteVector3,
    u_axis: FiniteVector3,
) -> Option<FrameValue> {
    let z_axis = UnitVector3::normalized_nonzero(normal)?;
    let x_axis = UnitVector3::normalized_nonzero(u_axis)?;
    let y_axis = UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))?;
    Some(FrameValue {
        origin,
        x_axis,
        y_axis,
        z_axis,
    })
}

pub(crate) fn frame_from_vectors(
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
) -> Option<FrameValue> {
    frame_value(
        FinitePoint3::new(origin)?,
        FiniteVector3::new(normal)?,
        FiniteVector3::new(u_axis)?,
    )
}

/// The start and end of a line, circular arc, elliptical arc, or clamped open spline.
pub(crate) fn planar_ends(curve: &PlanarCurve) -> Option<[[f64; 2]; 2]> {
    match curve {
        PlanarCurve::Line { start, end } => Some([[start.u, start.v], [end.u, end.v]]),
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let at = |angle: f64| {
                let (sin, cos) = angle.portable_sin_cos();
                [center.u + radius.get() * cos, center.v + radius.get() * sin]
            };
            Some([at(start.get()), at(end.get())])
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range: Some(bounds),
        } => {
            let [major_u, major_v] = major.get();
            Some(bounds.map(|angle| {
                let (sin, cos) = angle.get().portable_sin_cos();
                let along = radii[0].get() * cos;
                let across = radii[1].get() * sin;
                [
                    center.u + along * major_u - across * major_v,
                    center.v + along * major_v + across * major_u,
                ]
            }))
        }
        PlanarCurve::Nurbs(curve) if !curve.periodic() => {
            let knots = curve.knots().as_slice();
            let degree = usize::try_from(curve.degree()).ok()?;
            if knots.first() != knots.get(degree)
                || knots.last() != knots.get(knots.len().checked_sub(degree.checked_add(1)?)?)
            {
                return None;
            }
            let [start, end] = match curve.pole_rows() {
                PcurveNurbsPoles::Polynomial { points } => [points.first()?, points.last()?],
                PcurveNurbsPoles::Rational { points } => {
                    [&points.first()?.point, &points.last()?.point]
                }
            };
            Some([[start.u, start.v], [end.u, end.v]])
        }
        _ => None,
    }
}

/// The arena constraint copied from `decision`.
pub(crate) fn arena_constraint(read: &PendingConstraint) -> Option<SketchConstraint> {
    Some(SketchConstraint {
        id: read.id.clone(),
        sketch: read.sketch.clone(),
        definition: SketchConstraintDefinition::try_from(kind_of(&read.decision)?).ok()?,
        name: None,
        driving: None,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: read.orientation,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: Some(read.native_ref.clone()),
    })
}

/// The design constraint read from `pending`, using `entities` for a native
/// operand's record. `kinds` are the quantities of the parameters read with it.
pub(crate) fn design_constraint(
    pending: &PendingConstraint,
    entities: &[ReadEntity],
    kinds: &BTreeMap<ParameterId, Quantity>,
) -> ReadConstraint {
    let mut native_options = relation_options(&pending.decision);
    if let Some(value) = pending.orientation {
        native_options.insert(
            cadmpeg_ir::codec_name!("inventor:orientation"),
            NativeOption::Integer(Dimension::Literal(i64::from(value))),
        );
    }
    let relation = design_relation(&pending.decision, entities, &pending.sketch, kinds);
    ReadConstraint {
        design: DesignConstraint {
            id: pending.id.clone(),
            sketch: pending.sketch.clone(),
            relation,
            name: None,
            active: None,
            native_options,
            source_settings: BTreeMap::new(),
            native_ref: native_record_id(pending.native_ref.clone()),
        },
        loss: constraint_loss(&pending.decision, &pending.id, kinds),
    }
}

fn design_relation(
    decision: &RelationDecision,
    entities: &[ReadEntity],
    sketch: &SketchId,
    kinds: &BTreeMap<ParameterId, Quantity>,
) -> SketchRelation<Planar> {
    let entity = |id: &SketchEntityId| Operand::Entity(id.clone());
    match decision {
        RelationDecision::Coincident([a, b]) => SketchRelation::Coincident {
            a: entity(a),
            b: entity(b),
        },
        RelationDecision::Parallel([a, b]) => SketchRelation::Parallel {
            a: entity(a),
            b: entity(b),
        },
        RelationDecision::Perpendicular([a, b]) => SketchRelation::Perpendicular {
            a: entity(a),
            b: entity(b),
        },
        RelationDecision::Tangent([a, b]) => SketchRelation::Tangent {
            a: entity(a),
            b: entity(b),
            contact: None,
        },
        RelationDecision::Horizontal(id) => SketchRelation::Horizontal {
            a: entity(id),
            b: None,
        },
        RelationDecision::Vertical(id) => SketchRelation::Vertical {
            a: entity(id),
            b: None,
        },
        RelationDecision::Fixed(id) => SketchRelation::Fixed { of: entity(id) },
        RelationDecision::Equal(members) => SketchRelation::Equal {
            members: members.iter().map(entity).collect(),
        },
        RelationDecision::Midpoint { point, of } => SketchRelation::Midpoint {
            point: point.clone(),
            of: entity(of),
        },
        RelationDecision::SameCoordinate {
            first,
            second,
            axis,
        } => match axis {
            SketchCoordinateAxis::U => SketchRelation::Vertical {
                a: entity(first),
                b: Some(entity(second)),
            },
            SketchCoordinateAxis::V => SketchRelation::Horizontal {
                a: entity(first),
                b: Some(entity(second)),
            },
        },
        RelationDecision::Symmetric {
            first,
            second,
            axis,
        } => SketchRelation::Symmetric {
            a: entity(first),
            b: entity(second),
            about: entity(axis),
        },
        RelationDecision::EqualDistance { first, second } => SketchRelation::EqualDistance {
            first: [entity(&first[0]), entity(&first[1])],
            second: [entity(&second[0]), entity(&second[1])],
        },
        RelationDecision::Distance {
            first,
            second,
            parameter,
        } => SketchRelation::Distance {
            a: entity(first),
            b: entity(second),
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        RelationDecision::HorizontalDistance {
            first,
            second,
            parameter,
        } => SketchRelation::Distance {
            a: entity(first),
            b: entity(second),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        RelationDecision::VerticalDistance {
            first,
            second,
            parameter,
        } => SketchRelation::Distance {
            a: entity(first),
            b: entity(second),
            along: Some(DistanceAxis::Vertical),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        RelationDecision::Radius { entity, parameter } => SketchRelation::Radial {
            of: entity.clone(),
            measure: RadialMeasure::Radius,
            value: Dimension::Parameter(parameter.clone()),
        },
        RelationDecision::Diameter { entity, parameter } => SketchRelation::Radial {
            of: entity.clone(),
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(parameter.clone()),
        },
        RelationDecision::Collinear([a, b]) => SketchRelation::Collinear {
            a: entity(a),
            b: entity(b),
        },
        RelationDecision::Native {
            native_kind,
            entities: named,
            parameter,
            operands,
            ..
        } => {
            let mut stated = Vec::with_capacity(operands.len() + named.len());
            for operand in operands {
                stated.push(match recorded_entity(operand, entities, sketch) {
                    Some(entity) => entity,
                    None => model_operand(operand),
                });
            }
            for id in named {
                let operand = Operand::Entity(id.clone());
                if !stated.contains(&operand) {
                    stated.push(operand);
                }
            }
            let values = parameter
                .as_ref()
                .and_then(|id| scalar_parameter(id, *kinds.get(id)?))
                .into_iter()
                .collect();
            SketchRelation::Native {
                kind: relation_kind(native_kind),
                operands: stated,
                values,
            }
        }
    }
}

/// `inventor:<kind>`, leaving a kind that already carries the codec prefix.
fn relation_kind(
    native_kind: &cadmpeg_core::text::NonBlankString,
) -> cadmpeg_core::text::NonBlankString {
    let codec = cadmpeg_core::nonblank_literal!("inventor");
    match native_kind
        .as_str()
        .strip_prefix(codec.as_str())
        .filter(|tail| tail.starts_with(':'))
    {
        Some(tail) => codec.with_suffix(tail),
        None => codec.with_suffix(&format!(":{}", native_kind.as_str())),
    }
}

/// The entity of this sketch whose record `operand` names, when exactly one
/// entity carries that record.
fn recorded_entity(
    operand: &NativeOperand,
    entities: &[ReadEntity],
    sketch: &SketchId,
) -> Option<Operand<Planar>> {
    let native = operand.record.as_deref()?;
    let mut named = entities
        .iter()
        .filter(|entity| &entity.sketch == sketch && entity.native_ref.as_deref() == Some(native));
    match (named.next(), named.next()) {
        (Some(entity), None) => Some(Operand::Entity(entity.id.clone())),
        _ => None,
    }
}

/// A model operand for a record this sketch does not hold. The pick names the
/// record, or the object index when the operand names no record.
fn model_operand(operand: &NativeOperand) -> Operand<Planar> {
    let value = match operand
        .record
        .as_ref()
        .and_then(|text| cadmpeg_core::text::NonBlankString::new(text.clone()))
    {
        Some(text) => NativeNameValue::Text(text),
        None => NativeNameValue::Integers(vec![i64::from(operand.index)]),
    };
    let pick = cadmpeg_core::text::CodecId::new("inventor").map(|codec| Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName { codec, value }),
        domain: None,
        witness: None,
        resolved: None,
    });
    Operand::Model(Box::new(OrderedSelection {
        at: Anchor::Input,
        picks: pick
            .and_then(|pick| Members::new(vec![pick]).ok())
            .map_or(Picks::Unread, Picks::Named),
        native: None,
    }))
}

/// Native options read from a native decision: each operand's kind, field and
/// index, then the record's state and flags. A flag that does not fit an i64
/// is its decimal text.
fn relation_options(decision: &RelationDecision) -> NativeOptions {
    let mut options = NativeOptions::new();
    let RelationDecision::Native {
        native_state,
        native_flags,
        operands,
        ..
    } = decision
    else {
        return options;
    };
    let Some(codec) = cadmpeg_core::text::CodecId::new("inventor") else {
        return options;
    };
    for (position, operand) in operands.iter().enumerate() {
        let text = |value: &cadmpeg_core::text::NonBlankString| {
            NativeOption::Text(Dimension::Literal(value.clone()))
        };
        for (name, value) in [
            ("kind", text(&operand.kind)),
            ("field", text(&operand.field)),
        ] {
            if let Some(key) = CodecName::new(&codec, &format!("operand.{position}.{name}")) {
                options.insert(key, value);
            }
        }
        if let Some(key) = CodecName::new(&codec, &format!("operand.{position}.index")) {
            options.insert(
                key,
                NativeOption::Integer(Dimension::Literal(i64::from(operand.index))),
            );
        }
    }
    for (name, value) in [
        ("native_state", *native_state),
        ("native_flags", *native_flags),
    ] {
        if let Some((key, value)) = value.and_then(|value| native_integer(&codec, name, value)) {
            options.insert(key, value);
        }
    }
    options
}

fn native_integer(
    codec: &cadmpeg_core::text::CodecId,
    name: &str,
    value: u64,
) -> Option<(CodecName, NativeOption)> {
    let value = match i64::try_from(value) {
        Ok(value) => NativeOption::Integer(Dimension::Literal(value)),
        Err(_) => NativeOption::Text(Dimension::Literal(cadmpeg_core::text::NonBlankString::new(
            value.to_string(),
        )?)),
    };
    Some((CodecName::new(codec, name)?, value))
}

fn constraint_loss(
    decision: &RelationDecision,
    id: &SketchConstraintId,
    kinds: &BTreeMap<ParameterId, Quantity>,
) -> Option<LossNote> {
    let RelationDecision::Native { parameter, .. } = decision else {
        return None;
    };
    let missing_parameter = match parameter {
        Some(parameter) => match kinds.get(parameter) {
            Some(quantity) => scalar_parameter(parameter, *quantity).is_none(),
            None => true,
        },
        None => false,
    };
    let detail = if missing_parameter {
        "The parameter binding is omitted because its quantity is not supported."
    } else {
        "Native relation semantics and source details without a typed home are not stated."
    };
    Some(
        InventorLossCode::SketchDesignConstraintNative
            .note(format!("Sketch constraint {id}: {detail}")),
    )
}

fn scalar_parameter(
    id: &ParameterId,
    quantity: Quantity,
) -> Option<cadmpeg_ir::design::construction::ScalarDimension> {
    use cadmpeg_ir::design::construction::ScalarDimension;
    if quantity == Quantity::LENGTH {
        Some(ScalarDimension::Length(Dimension::Parameter(id.clone())))
    } else if quantity == Quantity::ANGLE {
        Some(ScalarDimension::Angle(Dimension::Parameter(id.clone())))
    } else if quantity == Quantity::REAL {
        Some(ScalarDimension::Ratio(Dimension::Parameter(id.clone())))
    } else {
        None
    }
}

fn kind_of(decision: &RelationDecision) -> Option<SketchConstraintDefinitionInput> {
    let locus = |id: &SketchEntityId| SketchLocus::Entity(id.clone());
    Some(match decision {
        RelationDecision::Coincident(members) => SketchConstraintDefinitionInput::Coincident {
            entities: members.to_vec(),
        },
        RelationDecision::Parallel([first, second]) => SketchConstraintDefinitionInput::Parallel {
            first: first.clone(),
            second: second.clone(),
        },
        RelationDecision::Perpendicular([first, second]) => {
            SketchConstraintDefinitionInput::Perpendicular {
                first: first.clone(),
                second: second.clone(),
            }
        }
        RelationDecision::Tangent([first, second]) => SketchConstraintDefinitionInput::Tangent {
            first: first.clone(),
            second: second.clone(),
        },
        RelationDecision::Horizontal(entity) => SketchConstraintDefinitionInput::Horizontal {
            entity: entity.clone(),
        },
        RelationDecision::Vertical(entity) => SketchConstraintDefinitionInput::Vertical {
            entity: entity.clone(),
        },
        RelationDecision::HorizontalDistance {
            first,
            second,
            parameter,
        } => SketchConstraintDefinitionInput::HorizontalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        RelationDecision::VerticalDistance {
            first,
            second,
            parameter,
        } => SketchConstraintDefinitionInput::VerticalDistance {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        RelationDecision::Radius { entity, parameter } => SketchConstraintDefinitionInput::Radius {
            entity: entity.clone(),
            parameter: parameter.clone(),
        },
        RelationDecision::Diameter { entity, parameter } => {
            SketchConstraintDefinitionInput::Diameter {
                entity: entity.clone(),
                parameter: parameter.clone(),
            }
        }
        RelationDecision::Equal([first, second]) => SketchConstraintDefinitionInput::Equal {
            first: first.clone(),
            second: second.clone(),
        },
        RelationDecision::Distance {
            first,
            second,
            parameter,
        } => SketchConstraintDefinitionInput::DistanceLoci {
            first: locus(first),
            second: locus(second),
            parameter: parameter.clone(),
        },
        RelationDecision::Fixed(entity) => SketchConstraintDefinitionInput::Fixed {
            entity: entity.clone(),
        },
        RelationDecision::SameCoordinate {
            first,
            second,
            axis,
        } => SketchConstraintDefinitionInput::SameCoordinate {
            relation: cadmpeg_ir::sketches::SketchSameCoordinate::try_new(
                locus(first),
                locus(second),
                *axis,
            )
            .ok()?,
        },
        RelationDecision::Collinear([first, second]) => {
            SketchConstraintDefinitionInput::Collinear {
                first: first.clone(),
                second: second.clone(),
            }
        }
        RelationDecision::EqualDistance { first, second } => {
            SketchConstraintDefinitionInput::EqualDistance {
                first: cadmpeg_ir::sketches::SketchDistancePair {
                    first: locus(&first[0]),
                    second: locus(&first[1]),
                },
                second: cadmpeg_ir::sketches::SketchDistancePair {
                    first: locus(&second[0]),
                    second: locus(&second[1]),
                },
            }
        }
        RelationDecision::Symmetric {
            first,
            second,
            axis,
        } => SketchConstraintDefinitionInput::Symmetric {
            first: locus(first),
            second: locus(second),
            axis: axis.clone(),
        },
        RelationDecision::Midpoint { point, of } => SketchConstraintDefinitionInput::Midpoint {
            point: locus(point),
            entity: of.clone(),
        },
        RelationDecision::Native {
            native_kind,
            native_state,
            native_flags,
            entities,
            parameter,
            operands,
        } => SketchConstraintDefinitionInput::Native {
            native_kind: native_kind.clone(),
            native_state: *native_state,
            native_flags: *native_flags,
            native_properties: BTreeMap::new(),
            entities: entities.clone(),
            parameter: parameter.clone(),
            operands: operands.iter().map(arena_operand).collect(),
        },
    })
}

/// The arena operand copied from the record operand.
pub(super) fn arena_operand(operand: &NativeOperand) -> SketchNativeOperand {
    SketchNativeOperand {
        native_kind: operand.kind.clone(),
        field: Some(NativeOperandField {
            name: operand.field.clone(),
            role: None,
        }),
        object_index: Some(operand.index),
        native_ref: operand.record.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::construction::ScalarDimension;
    use cadmpeg_ir::design::units::Quantity;

    fn sketch() -> SketchId {
        SketchId::mint("inventor:design:sketch#test").expect("sketch")
    }

    fn entity_id(name: &str) -> SketchEntityId {
        SketchEntityId::mint(format!("inventor:design:entity#{name}")).expect("entity")
    }

    fn parameter(name: &str) -> ParameterId {
        ParameterId::mint(format!("inventor:design:parameter#{name}")).expect("parameter")
    }

    fn read_entity(name: &str, sketch: &SketchId) -> ReadEntity {
        ReadEntity {
            id: entity_id(name),
            sketch: sketch.clone(),
            curve: ReadCurve::native(cadmpeg_core::nonblank_literal!("point")),
            construction: false,
            native_ref: Some(format!("inventor:pmdc:entity#{name}")),
            endpoint_refs: Vec::new(),
        }
    }

    fn pending(decision: RelationDecision, orientation: Option<u32>) -> PendingConstraint {
        PendingConstraint {
            decision,
            orientation,
            id: SketchConstraintId::mint("inventor:design:sketch-constraint#stated").expect("id"),
            sketch: sketch(),
            native_ref: "inventor:pmdc:constraint#stated".into(),
        }
    }

    fn operand(field: &str, index: u32, record: Option<&str>) -> NativeOperand {
        NativeOperand {
            kind: cadmpeg_core::nonblank_literal!("record_reference"),
            field: cadmpeg_core::text::NonBlankString::new(field).expect("field"),
            index,
            record: record.map(str::to_string),
        }
    }

    #[test]
    fn radius_and_horizontal_state_the_decided_relation() {
        let radius = parameter("radius");
        let stated = design_constraint(
            &pending(
                RelationDecision::Radius {
                    entity: entity_id("circle"),
                    parameter: radius.clone(),
                },
                None,
            ),
            &[],
            &BTreeMap::new(),
        );
        assert_eq!(
            stated.design.relation,
            SketchRelation::Radial {
                of: entity_id("circle"),
                measure: RadialMeasure::Radius,
                value: Dimension::Parameter(radius),
            }
        );
        assert!(stated.loss.is_none());

        let horizontal = design_constraint(
            &pending(RelationDecision::Horizontal(entity_id("line")), None),
            &[],
            &BTreeMap::new(),
        );
        assert_eq!(
            horizontal.design.relation,
            SketchRelation::Horizontal {
                a: Operand::Entity(entity_id("line")),
                b: None,
            }
        );
        assert!(horizontal.design.native_options.is_empty());
        assert!(horizontal.loss.is_none());
    }

    #[test]
    fn native_relation_states_each_record_once_in_stored_order() {
        let sketch = sketch();
        let entities = vec![
            read_entity("first", &sketch),
            read_entity("second", &sketch),
        ];
        let stated = design_constraint(
            &pending(
                RelationDecision::Native {
                    native_kind: cadmpeg_core::nonblank_literal!("spline_point"),
                    native_state: Some(5),
                    native_flags: Some(u64::MAX),
                    entities: vec![entity_id("first"), entity_id("second")],
                    parameter: None,
                    operands: vec![
                        operand("spline", 2, Some("inventor:pmdc:entity#second")),
                        operand("point", 1, Some("inventor:pmdc:entity#first")),
                    ],
                },
                Some(7),
            ),
            &entities,
            &BTreeMap::new(),
        );
        let SketchRelation::Native {
            kind,
            operands,
            values,
        } = stated.design.relation
        else {
            panic!("native relation");
        };
        assert_eq!(kind.as_str(), "inventor:spline_point");
        assert_eq!(
            operands,
            vec![
                Operand::Entity(entity_id("second")),
                Operand::Entity(entity_id("first")),
            ]
        );
        assert!(values.is_empty());
        assert_eq!(
            stated.design.native_options[&cadmpeg_ir::codec_name!("inventor:operand.0.kind")],
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!(
                "record_reference"
            )))
        );
        assert_eq!(
            stated.design.native_options[&cadmpeg_ir::codec_name!("inventor:operand.0.field")],
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!(
                "spline"
            )))
        );
        assert_eq!(
            stated.design.native_options[&cadmpeg_ir::codec_name!("inventor:operand.0.index")],
            NativeOption::Integer(Dimension::Literal(2))
        );
        assert_eq!(
            stated.design.native_options[&cadmpeg_ir::codec_name!("inventor:native_state")],
            NativeOption::Integer(Dimension::Literal(5))
        );
        assert_eq!(
            stated.design.native_options[&cadmpeg_ir::codec_name!("inventor:native_flags")],
            NativeOption::Text(Dimension::Literal(
                cadmpeg_core::text::NonBlankString::new(u64::MAX.to_string()).expect("flags")
            ))
        );
        assert_eq!(
            stated.design.native_options[&cadmpeg_ir::codec_name!("inventor:orientation")],
            NativeOption::Integer(Dimension::Literal(7))
        );
        assert!(!stated
            .design
            .native_options
            .contains_key(&cadmpeg_ir::codec_name!("inventor:control")));
        let loss = stated.loss.expect("native loss");
        assert_eq!(
            loss.code,
            InventorLossCode::SketchDesignConstraintNative.kind()
        );
        assert!(loss.message.contains("Native relation semantics"));
    }

    #[test]
    fn absent_record_states_a_native_model_operand() {
        let sketch = sketch();
        let entities = vec![read_entity("kept", &sketch)];
        let stated = design_constraint(
            &pending(
                RelationDecision::Native {
                    native_kind: cadmpeg_core::nonblank_literal!("spline_point"),
                    native_state: None,
                    native_flags: None,
                    entities: vec![entity_id("kept")],
                    parameter: None,
                    operands: vec![
                        operand("spline", 4, Some("inventor:pmdc:entity#missing")),
                        operand("point", 0, None),
                    ],
                },
                None,
            ),
            &entities,
            &BTreeMap::new(),
        );
        let SketchRelation::Native { operands, .. } = stated.design.relation else {
            panic!("native relation");
        };
        let Operand::Model(missing) = &operands[0] else {
            panic!("missing record is a model operand");
        };
        let Picks::Named(members) = &missing.picks else {
            panic!("named pick");
        };
        let pick = members.as_slice().first().expect("pick");
        assert_eq!(
            pick.native.as_ref().expect("name").value,
            NativeNameValue::Text(cadmpeg_core::nonblank_literal!(
                "inventor:pmdc:entity#missing"
            ))
        );
        let Operand::Model(index_only) = &operands[1] else {
            panic!("absent record is a model operand");
        };
        let Picks::Named(members) = &index_only.picks else {
            panic!("named pick");
        };
        assert_eq!(
            members
                .as_slice()
                .first()
                .expect("pick")
                .native
                .as_ref()
                .expect("name")
                .value,
            NativeNameValue::Integers(vec![0])
        );
        assert!(operands.contains(&Operand::Entity(entity_id("kept"))));
    }

    #[test]
    fn native_parameter_follows_its_quantity_and_a_missing_quantity_is_omitted() {
        let sketch = sketch();
        let angle = parameter("angle");
        let decision = RelationDecision::Native {
            native_kind: cadmpeg_core::nonblank_literal!("angle_dimension"),
            native_state: None,
            native_flags: None,
            entities: Vec::new(),
            parameter: Some(angle.clone()),
            operands: vec![operand("first", 1, None)],
        };
        let stated = design_constraint(
            &pending(decision.clone(), None),
            &[],
            &BTreeMap::from([(angle.clone(), Quantity::ANGLE)]),
        );
        let SketchRelation::Native { values, .. } = &stated.design.relation else {
            panic!("native relation");
        };
        assert_eq!(
            values.as_slice(),
            &[ScalarDimension::Angle(Dimension::Parameter(angle.clone()))]
        );
        assert!(stated
            .loss
            .expect("semantics")
            .message
            .contains("Native relation semantics"));

        let omitted = design_constraint(&pending(decision, None), &[], &BTreeMap::new());
        let SketchRelation::Native { values, .. } = &omitted.design.relation else {
            panic!("native relation");
        };
        assert!(values.is_empty());
        let loss = omitted.loss.expect("binding");
        assert!(loss
            .message
            .contains("parameter binding is omitted because its quantity is not supported"));
        assert_eq!(
            InventorLossCode::SketchDesignConstraintNative.code(),
            "sketch.design-constraint-native"
        );
        let _ = sketch;
    }
}
