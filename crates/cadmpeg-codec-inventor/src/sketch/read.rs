// SPDX-License-Identifier: Apache-2.0
//! The sketch record, typed where it is read.
//!
//! A curve, a frame, and a relation are stated here from the segment record.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure,
    SketchConstraint as DesignConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::regions::ArrangedEntity;
use cadmpeg_ir::design::selection::{Anchor, Members, OrderedSelection, PickTarget, Picked, Picks};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use crate::design::PmDcUnitDimension;
use crate::loss::InventorLossCode;

/// The curve read from one sketch-entity record.
///
/// `planar` is the typed curve. A record that stays native has `native_kind`
/// and no planar curve. `ends` are the start and end of a bounded curve, in
/// sketch millimetres.
#[derive(Clone)]
pub(crate) struct ReadCurve {
    pub(crate) planar: Option<PlanarCurve>,
    pub(crate) native_kind: Option<cadmpeg_core::text::NonBlankString>,
    pub(crate) ends: Option<[[f64; 2]; 2]>,
}

impl ReadCurve {
    pub(crate) fn geometric(planar: PlanarCurve) -> Self {
        let ends = planar_ends(&planar);
        Self {
            planar: Some(planar),
            native_kind: None,
            ends,
        }
    }

    pub(crate) fn native(kind: cadmpeg_core::text::NonBlankString) -> Self {
        Self {
            planar: None,
            native_kind: Some(kind),
            ends: None,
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

/// One curve of a closed loop, with the direction that the loop runs it in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CurveUse {
    pub(crate) entity: SketchEntityId,
    pub(crate) reversed: bool,
}

/// The stored placement of a sketch: a nonzero normal and a nonzero u axis.
#[derive(Clone, Copy)]
pub(crate) struct SketchAxes {
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: FiniteVector3,
    pub(crate) u_axis: FiniteVector3,
}

impl SketchAxes {
    pub(crate) fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
        let axis = |vector: Vector3| FiniteVector3::new(vector).filter(|_| vector.norm() > 0.0);
        Some(Self {
            origin: FinitePoint3::new(origin)?,
            normal: axis(normal)?,
            u_axis: axis(u_axis)?,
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
    pub(crate) profiles: Vec<Vec<CurveUse>>,
    pub(crate) native_ref: Option<String>,
}

/// One sketch constraint as read, with the loss of a relation that stays native.
#[derive(Clone)]
pub(crate) struct ReadConstraint {
    pub(crate) design: DesignConstraint<Planar>,
    pub(crate) loss: Option<LossNote>,
    /// The circle-center binding the record states, which takes the place of
    /// the native relation where the point lies at the circle's center.
    pub(crate) center: Option<CenterBinding>,
}

/// The native kind of a record that binds a circular entity to its
/// center-point entity.
pub(crate) const CIRCLE_CENTER_KIND: &str = "circle_center_alignment";

/// A point entity that a circle-center record names as the center of a
/// circle or an arc.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CenterBinding {
    pub(crate) curve: SketchEntityId,
    pub(crate) point: SketchEntityId,
}

/// The circle-center binding of `decision`: a native circle-center record whose
/// first entity is a circle or an arc and whose second is a point.
fn center_binding(decision: &RelationDecision, entities: &[ReadEntity]) -> Option<CenterBinding> {
    let RelationDecision::Native {
        native_kind,
        entities: named,
        ..
    } = decision
    else {
        return None;
    };
    let [curve, point] = named.as_slice() else {
        return None;
    };
    let planar = |id: &SketchEntityId| {
        entities
            .iter()
            .find(|entity| &entity.id == id)
            .and_then(|entity| entity.curve.planar.as_ref())
    };
    (native_kind.as_str() == CIRCLE_CENTER_KIND
        && matches!(
            planar(curve),
            Some(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. })
        )
        && matches!(planar(point), Some(PlanarCurve::Point(_))))
    .then(|| CenterBinding {
        curve: curve.clone(),
        point: point.clone(),
    })
}

/// The curves, sketches, and constraints read from one inventory.
pub(crate) struct SketchReads {
    pub(crate) sketches: Vec<ReadSketch>,
    pub(crate) partial_sketches: Vec<ReadSketch>,
    pub(crate) entities: Vec<ReadEntity>,
    /// Curves that projected on a sketch whose other members did not. They
    /// stay out of `entities`, which is the closed-sketch list.
    pub(crate) open_entities: Vec<ReadEntity>,
    pub(crate) constraints: Vec<ReadConstraint>,
    /// The source index of the edge naming selector that names the model edge
    /// each projected curve follows, by the curve's native record id.
    pub(crate) projected_edges: Vec<(String, u32)>,
}

impl SketchReads {
    pub(crate) const EMPTY: Self = Self {
        sketches: Vec::new(),
        partial_sketches: Vec::new(),
        entities: Vec::new(),
        open_entities: Vec::new(),
        constraints: Vec::new(),
        projected_edges: Vec::new(),
    };
}

impl SketchReads {
    /// Closed-sketch curves, plus the curves that projected on an open sketch.
    pub(crate) fn curve_entities(&self) -> std::borrow::Cow<'_, [ReadEntity]> {
        if self.open_entities.is_empty() {
            std::borrow::Cow::Borrowed(&self.entities)
        } else {
            std::borrow::Cow::Owned(
                self.entities
                    .iter()
                    .chain(self.open_entities.iter())
                    .cloned()
                    .collect(),
            )
        }
    }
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

/// The sketch coordinate that two entities share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoordinateAxis {
    U,
    V,
}

/// The relation decided from one constraint record.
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
        doubled: bool,
    },
    Angle {
        first: SketchEntityId,
        second: SketchEntityId,
        parameter: ParameterId,
        /// The sector selector word of the record.
        flags: u16,
        /// The native name of the selector word.
        sector: cadmpeg_core::text::NonBlankString,
    },
    Fixed(SketchEntityId),
    SameCoordinate {
        first: SketchEntityId,
        second: SketchEntityId,
        axis: CoordinateAxis,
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

/// A constraint whose design relation is stated once the sketch's entities are
/// closed.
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

/// The design constraint read from `pending`, using `entities` for a native
/// operand's record. `kinds` are the quantities of the parameters read with
/// it, and `numbers` their cached values.
pub(crate) fn design_constraint(
    pending: &PendingConstraint,
    entities: &[ReadEntity],
    kinds: &BTreeMap<ParameterId, Quantity>,
    numbers: &BTreeMap<ParameterId, FiniteReal>,
) -> ReadConstraint {
    let angle_sector = match &pending.decision {
        RelationDecision::Angle {
            first,
            second,
            parameter,
            flags,
            ..
        } => verified_angle_sector(first, second, parameter, *flags, entities, numbers),
        _ => None,
    };
    let mut native_options = relation_options(&pending.decision);
    if let Some(value) = pending.orientation {
        native_options.insert(
            cadmpeg_ir::codec_name!("inventor:orientation"),
            NativeOption::Integer(Dimension::Literal(i64::from(value))),
        );
    }
    let relation = design_relation(
        &pending.decision,
        entities,
        &pending.sketch,
        kinds,
        angle_sector.as_ref(),
    );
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
        loss: constraint_loss(
            &pending.decision,
            &pending.id,
            kinds,
            angle_sector.is_some(),
        ),
        center: center_binding(&pending.decision, entities),
    }
}

fn design_relation(
    decision: &RelationDecision,
    entities: &[ReadEntity],
    sketch: &SketchId,
    kinds: &BTreeMap<ParameterId, Quantity>,
    angle_sector: Option<&AngleSector>,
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
        RelationDecision::Angle {
            first,
            second,
            parameter,
            sector,
            ..
        } => SketchRelation::Angle {
            between: AngleOperands::Between([entity(first), entity(second)]),
            sector: Some(match angle_sector {
                Some(sector) => sector.clone(),
                None => AngleSector::Native(sector.clone()),
            }),
            value: Dimension::Parameter(parameter.clone()),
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
            CoordinateAxis::U => SketchRelation::Vertical {
                a: entity(first),
                b: Some(entity(second)),
            },
            CoordinateAxis::V => SketchRelation::Horizontal {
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
            doubled,
        } => SketchRelation::Distance {
            a: entity(first),
            b: entity(second),
            along: Some(DistanceAxis::Aligned),
            doubled: doubled.then_some(true),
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
        resolution: None,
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
    angle_sector_stated: bool,
) -> Option<LossNote> {
    if let RelationDecision::Angle { .. } = decision {
        if angle_sector_stated {
            return None;
        }
        return Some(InventorLossCode::SketchDesignConstraintNative.note(format!(
            "Sketch constraint {id}: The angle sector selector remains native."
        )));
    }
    let RelationDecision::Native {
        native_kind,
        parameter,
        ..
    } = decision
    else {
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
    Some(InventorLossCode::SketchDesignConstraintNative.note(format!(
        "Sketch constraint {id} ({}): {detail}",
        relation_kind(native_kind)
    )))
}

/// Largest angular departure, in radians, between an angle dimension's
/// parameter value and the angle its selector word sweeps on the solved
/// geometry, for the sector to be stated neutral.
const EPS_SKETCH_ANGLE_SECTOR_RADIANS: f64 = 1.0e-9;

/// The neutral sector of an angle dimension between two lines, stated only
/// where the solved geometry verifies it. The selector word chooses the angle
/// swept from the first line's direction to the second's: the second direction
/// is reversed where exactly one of bits `0x2` and `0x8` is set, and the sweep
/// runs clockwise about the sketch normal where an odd number of bits `0x2`,
/// `0x8`, and `0x10` are set. The sector is stated where the swept angle
/// equals the parameter's cached value; otherwise the caller keeps the
/// selector native.
fn verified_angle_sector(
    first: &SketchEntityId,
    second: &SketchEntityId,
    parameter: &ParameterId,
    flags: u16,
    entities: &[ReadEntity],
    numbers: &BTreeMap<ParameterId, FiniteReal>,
) -> Option<AngleSector> {
    let value = numbers.get(parameter)?.get();
    let direction = |id: &SketchEntityId| {
        let entity = entities.iter().find(|entity| &entity.id == id)?;
        let PlanarCurve::Line { start, end } = entity.curve.planar.as_ref()? else {
            return None;
        };
        let (start, end) = (start.get(), end.get());
        let (du, dv) = (end.u - start.u, end.v - start.v);
        (du != 0.0 || dv != 0.0).then_some((du, dv))
    };
    let (au, av) = direction(first)?;
    let (bu, bv) = direction(second)?;
    let second_reversed = (flags & 0x8 != 0) ^ (flags & 0x2 != 0);
    let clockwise = (flags & 0x8 != 0) ^ (flags & 0x10 != 0) ^ (flags & 0x2 != 0);
    let (bu, bv) = if second_reversed {
        (-bu, -bv)
    } else {
        (bu, bv)
    };
    let turn = (au * bv - av * bu).atan2(au * bu + av * bv);
    let sweep = (if clockwise { -turn } else { turn }).rem_euclid(std::f64::consts::TAU);
    let error = (value - sweep + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
        - std::f64::consts::PI;
    (error.abs() <= EPS_SKETCH_ANGLE_SECTOR_RADIANS).then_some(AngleSector::Directed {
        second_reversed,
        clockwise,
    })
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
    fn angle_states_ordered_operands_and_parameter_with_native_sector() {
        for flags in [10, 18, 26] {
            let angle = parameter("angle");
            let name =
                cadmpeg_core::text::NonBlankString::new(format!("inventor:angle-flags:{flags}"))
                    .expect("flags");
            let stated = design_constraint(
                &pending(
                    RelationDecision::Angle {
                        first: entity_id("first"),
                        second: entity_id("second"),
                        parameter: angle.clone(),
                        flags,
                        sector: name.clone(),
                    },
                    None,
                ),
                &[],
                &BTreeMap::from([(angle.clone(), Quantity::ANGLE)]),
                &BTreeMap::new(),
            );
            let SketchRelation::Angle {
                between,
                sector,
                value,
            } = stated.design.relation
            else {
                panic!("angle relation");
            };
            assert_eq!(
                between,
                AngleOperands::Between([
                    Operand::Entity(entity_id("first")),
                    Operand::Entity(entity_id("second")),
                ])
            );
            assert_eq!(value, Dimension::Parameter(angle));
            assert_eq!(sector, Some(AngleSector::Native(name)));
            assert!(stated
                .loss
                .expect("sector loss")
                .message
                .contains("sector selector remains native"));
        }
    }

    #[test]
    fn angle_states_the_verified_sector_and_keeps_an_unverified_one_native() {
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::units::FinitePoint2;

        let sketch = sketch();
        let line = |name: &str, end: (f64, f64)| {
            let mut entity = read_entity(name, &sketch);
            entity.curve = ReadCurve::geometric(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(0.0, 0.0)).expect("start"),
                end: FinitePoint2::new(Point2::new(end.0, end.1)).expect("end"),
            });
            entity
        };
        // The first line runs along +u; the second at 60 degrees, so the
        // counterclockwise sweep from the first to the second is pi/3.
        let entities = vec![
            line("first", (1.0, 0.0)),
            line("second", (0.5, 3.0_f64.sqrt() / 2.0)),
        ];
        let angle = parameter("angle");
        let kinds = BTreeMap::from([(angle.clone(), Quantity::ANGLE)]);
        let stated = |flags: u16, value: f64| {
            let numbers = BTreeMap::from([(angle.clone(), FiniteReal::new(value).expect("value"))]);
            let sector =
                cadmpeg_core::text::NonBlankString::new(format!("inventor:angle-flags:{flags}"))
                    .expect("flags");
            design_constraint(
                &pending(
                    RelationDecision::Angle {
                        first: entity_id("first"),
                        second: entity_id("second"),
                        parameter: angle.clone(),
                        flags,
                        sector,
                    },
                    None,
                ),
                &entities,
                &kinds,
                &numbers,
            )
        };
        let sector_of = |stated: &ReadConstraint| {
            let SketchRelation::Angle { sector, .. } = &stated.design.relation else {
                panic!("angle relation");
            };
            sector.clone()
        };

        // Flags 0 sweep counterclockwise from the first direction to the
        // second's: pi/3.
        let direct = stated(0, std::f64::consts::PI / 3.0);
        assert_eq!(
            sector_of(&direct),
            Some(AngleSector::Directed {
                second_reversed: false,
                clockwise: false,
            })
        );
        assert!(direct.loss.is_none());

        // Flags 8 reverse the second direction and sweep clockwise, which
        // states the supplement pi - pi/3.
        let supplement = stated(0x8, 2.0 * std::f64::consts::PI / 3.0);
        assert_eq!(
            sector_of(&supplement),
            Some(AngleSector::Directed {
                second_reversed: true,
                clockwise: true,
            })
        );
        assert!(supplement.loss.is_none());

        // Flags 0x10 sweep clockwise without reversing: 2pi - pi/3.
        let clockwise = stated(0x10, 5.0 * std::f64::consts::PI / 3.0);
        assert_eq!(
            sector_of(&clockwise),
            Some(AngleSector::Directed {
                second_reversed: false,
                clockwise: true,
            })
        );
        assert!(clockwise.loss.is_none());

        // A value the selector word does not sweep stays native with the loss.
        let mismatch = stated(0, 2.0 * std::f64::consts::PI / 3.0);
        assert_eq!(
            sector_of(&mismatch),
            Some(AngleSector::Native(
                cadmpeg_core::text::NonBlankString::new("inventor:angle-flags:0").expect("flags")
            ))
        );
        assert!(mismatch
            .loss
            .expect("sector loss")
            .message
            .contains("sector selector remains native"));

        // No cached parameter value verifies nothing.
        let no_value = design_constraint(
            &pending(
                RelationDecision::Angle {
                    first: entity_id("first"),
                    second: entity_id("second"),
                    parameter: angle.clone(),
                    flags: 0,
                    sector: cadmpeg_core::text::NonBlankString::new("inventor:angle-flags:0")
                        .expect("flags"),
                },
                None,
            ),
            &entities,
            &kinds,
            &BTreeMap::new(),
        );
        assert!(matches!(sector_of(&no_value), Some(AngleSector::Native(_))));
        assert!(no_value.loss.is_some());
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
        assert!(loss.message.contains("(inventor:spline_point)"));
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
    fn a_circle_center_record_binds_a_circular_curve_to_a_point() {
        use cadmpeg_ir::scalar::PositiveLength;
        let sketch = sketch();
        let with = |name: &str, curve: PlanarCurve| {
            let mut entity = read_entity(name, &sketch);
            entity.curve = ReadCurve::geometric(curve);
            entity
        };
        let at = |u, v| {
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, v))
                .expect("finite")
        };
        let circle = PlanarCurve::Circle {
            center: at(0.0, 0.0),
            radius: PositiveLength::new(1.0).expect("radius"),
        };
        let entities = [
            with("circle", circle.clone()),
            with("other", circle),
            with("point", PlanarCurve::Point(at(0.0, 0.0))),
        ];
        let decision = |kind: &str, first: &str, second: &str| RelationDecision::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new(kind).expect("kind"),
            native_state: None,
            native_flags: None,
            entities: vec![entity_id(first), entity_id(second)],
            parameter: None,
            operands: Vec::new(),
        };
        let center = |decision| {
            design_constraint(
                &pending(decision, None),
                &entities,
                &BTreeMap::new(),
                &BTreeMap::new(),
            )
            .center
        };
        assert_eq!(
            center(decision(CIRCLE_CENTER_KIND, "circle", "point")),
            Some(CenterBinding {
                curve: entity_id("circle"),
                point: entity_id("point"),
            })
        );
        assert_eq!(
            center(decision(CIRCLE_CENTER_KIND, "point", "circle")),
            None
        );
        assert_eq!(
            center(decision(CIRCLE_CENTER_KIND, "circle", "other")),
            None
        );
        assert_eq!(center(decision("spline_point", "circle", "point")), None);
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
            &BTreeMap::new(),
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

        let omitted = design_constraint(
            &pending(decision, None),
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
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
