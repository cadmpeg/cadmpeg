// SPDX-License-Identifier: Apache-2.0
//! The relation that a relation record of a planar sketch states.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, RadialMeasure, SketchRelation, SketchSpace,
};
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::sketches::SketchEntityId;

use super::points::Points;
use super::Context;
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::relations::{
    Named, SketchConstraint, SketchConstraintDefinitionInput as Kind, SketchCoordinateAxis,
    SketchLocus, SketchNativeOperand,
};
use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition as Geometry};

/// A parameter a dimension binds, its quantity, and the parameter minted
/// for it where no tree node lists it.
pub(super) type Binding = (ParameterId, Quantity, Option<DesignParameter>);

/// The value of a dimension: the design parameter it binds, or the value
/// that its parameter record stores.
#[derive(Debug, Clone, Copy)]
pub(super) enum Value<'a> {
    Bound(&'a ParameterId),
    Stored(&'a ParameterValue),
}

impl Value<'_> {
    pub(super) fn length(self) -> Option<Dimension<Length>> {
        match self {
            Self::Bound(parameter) => Some(Dimension::Parameter(parameter.clone())),
            Self::Stored(ParameterValue::Length(length)) => Some(Dimension::Literal(*length)),
            Self::Stored(_) => None,
        }
    }

    fn angle(self) -> Option<Dimension<Angle>> {
        match self {
            Self::Bound(parameter) => Some(Dimension::Parameter(parameter.clone())),
            Self::Stored(ParameterValue::Angle(angle)) => Some(Dimension::Literal(*angle)),
            Self::Stored(_) => None,
        }
    }

    /// The value as a scalar of `quantity`: an angle, a value without a
    /// dimension, or a length.
    pub(super) fn scalar(self, quantity: Quantity) -> Option<ScalarDimension> {
        match quantity {
            Quantity::ANGLE => self.angle().map(ScalarDimension::Angle),
            Quantity::REAL => match self {
                Self::Bound(parameter) => Some(Dimension::Parameter(parameter.clone())),
                Self::Stored(ParameterValue::Real(real)) => Some(Dimension::Literal(*real)),
                Self::Stored(_) => None,
            }
            .map(ScalarDimension::Ratio),
            _ => self.length().map(ScalarDimension::Length),
        }
    }
}

/// The relations of one sketch, and the anchor of a native operand that
/// names no entity of it.
pub(super) struct Relations<'a> {
    pub(super) context: &'a Context<'a>,
    pub(super) owner: &'a FeatureId,
    pub(super) points: &'a Points,
    pub(super) entities: &'a [&'a SketchEntity],
    pub(super) at: &'a Anchor,
}

impl Relations<'_> {
    /// The relation of `constraint`, the parameter its value binds, and
    /// whether it is a dimension that binds no parameter of the design. Such
    /// a dimension states the value its parameter record stores, where the
    /// record stores one of the dimension's quantity.
    pub(super) fn relation(
        &self,
        constraint: &SketchConstraint,
        minted: &[DesignParameter],
    ) -> (SketchRelation<Planar>, Option<Binding>, bool) {
        let kind = constraint.definition.kind();
        if let Some(relation) = self.shared_point(kind).or_else(|| self.geometric(kind)) {
            return (relation, None, false);
        }
        let parameters = &self.context.stated.parameters;
        let measured = parameter(kind)
            .and_then(|parameter| Some((parameter, quantity(kind, parameter, parameters)?)));
        let Some((parameter, quantity)) = measured else {
            let dimension = parameter(kind).is_some() || class_quantity(kind).is_some();
            return (self.native(kind, None), None, dimension);
        };
        let binding = self.binding(parameter, quantity, constraint.driving, minted);
        let value = match &binding {
            Some((bound, _, _)) => Some(Value::Bound(bound)),
            None => stated(parameters, parameter)
                .and_then(|source| source.stored(quantity))
                .map(Value::Stored),
        };
        let relation = value
            .and_then(|value| self.dimension(kind, value))
            .unwrap_or_else(|| self.native(kind, value.and_then(|value| value.scalar(quantity))));
        let unbound = binding.is_none();
        (relation, binding, unbound)
    }

    /// The coincidence of three or more loci that name one point entity.
    fn shared_point(&self, kind: &Kind) -> Option<SketchRelation<Planar>> {
        let Kind::CoincidentLoci { loci } = kind else {
            return None;
        };
        let [first, _, _, ..] = loci.as_slice() else {
            return None;
        };
        let point = self
            .operand(first)
            .filter(|_| self.position(first).is_some())?;
        loci.iter()
            .all(|locus| self.operand(locus).as_ref() == Some(&point))
            .then(|| SketchRelation::Coincident {
                a: point.clone(),
                b: point.clone(),
            })
    }

    /// The relation that `kind` states without a parameter, on the entities
    /// and points it names.
    fn geometric(&self, kind: &Kind) -> Option<SketchRelation<Planar>> {
        let entity = |id: &SketchEntityId| Operand::Entity(id.clone());
        let pair = |first, second| (entity(first), entity(second));
        Some(match kind {
            Kind::CoincidentLoci { loci } => match loci.as_slice() {
                [a, b] => SketchRelation::Coincident {
                    a: self.operand(a)?,
                    b: self.operand(b)?,
                },
                _ => return None,
            },
            Kind::PointOnObject { point, entity: on } => SketchRelation::Coincident {
                a: self.operand(point)?,
                b: entity(on),
            },
            Kind::Midpoint { point, entity: of } => match self.operand(point)? {
                Operand::Entity(point) => SketchRelation::Midpoint {
                    point,
                    of: entity(of),
                },
                _ => return None,
            },
            Kind::SameCoordinate { relation } => {
                let a = self.operand(relation.first())?;
                let b = Some(self.operand(relation.second())?);
                match relation.axis() {
                    SketchCoordinateAxis::U => SketchRelation::Vertical { a, b },
                    SketchCoordinateAxis::V => SketchRelation::Horizontal { a, b },
                }
            }
            Kind::Horizontal { entity: line } => SketchRelation::Horizontal {
                a: entity(line),
                b: None,
            },
            Kind::Vertical { entity: line } => SketchRelation::Vertical {
                a: entity(line),
                b: None,
            },
            Kind::Concentric { first, second } => {
                let (a, b) = pair(first, second);
                SketchRelation::Concentric { a, b }
            }
            Kind::Collinear { first, second } => {
                let (a, b) = pair(first, second);
                SketchRelation::Collinear { a, b }
            }
            Kind::Parallel { first, second } => {
                let (a, b) = pair(first, second);
                SketchRelation::Parallel { a, b }
            }
            Kind::Perpendicular { first, second } => {
                let (a, b) = pair(first, second);
                SketchRelation::Perpendicular { a, b }
            }
            Kind::Tangent { first, second } => {
                let (a, b) = pair(first, second);
                SketchRelation::Tangent {
                    a,
                    b,
                    contact: None,
                }
            }
            Kind::Equal { first, second } => {
                let (a, b) = pair(first, second);
                SketchRelation::Equal {
                    members: vec![a, b],
                }
            }
            Kind::Symmetric {
                first,
                second,
                axis,
            } => SketchRelation::Symmetric {
                a: self.operand(first)?,
                b: self.operand(second)?,
                about: entity(axis),
            },
            Kind::Fixed { entity: of } => SketchRelation::Fixed { of: entity(of) },
            Kind::ArcAngle { entity, angle } | Kind::EllipseAngle { entity, angle } => {
                SketchRelation::Angle {
                    between: AngleOperands::Sweep(entity.clone()),
                    sector: None,
                    value: Dimension::Literal(Angle::from(*angle)),
                }
            }
            _ => return None,
        })
    }

    /// The dimension that `kind` states of `value`. A horizontal or vertical
    /// distance runs toward its point of the larger coordinate, so that the
    /// distance is not negative.
    fn dimension(&self, kind: &Kind, value: Value<'_>) -> Option<SketchRelation<Planar>> {
        let distance = |a, b, along| {
            Some(SketchRelation::Distance {
                a,
                b,
                along: Some(along),
                doubled: None,
                value: value.length()?,
            })
        };
        let along = |first, second, axis, along| {
            let from: [f64; 2] = self.position(first)?;
            let to: [f64; 2] = self.position(second)?;
            let (a, b) = (self.operand(first)?, self.operand(second)?);
            if to[axis] >= from[axis] {
                distance(a, b, along)
            } else {
                distance(b, a, along)
            }
        };
        let radial = |of: &SketchEntityId, measure| {
            Some(SketchRelation::Radial {
                of: of.clone(),
                measure,
                value: value.length()?,
            })
        };
        let entity = |id: &SketchEntityId| Operand::Entity(id.clone());
        match kind {
            Kind::DistanceLoci { first, second, .. } => distance(
                self.operand(first)?,
                self.operand(second)?,
                DistanceAxis::Aligned,
            ),
            Kind::Distance { entities, .. } => match entities.as_slice() {
                [a, b] => distance(entity(a), entity(b), DistanceAxis::Aligned),
                _ => None,
            },
            Kind::HorizontalDistance { first, second, .. } => {
                along(first, second, 0, DistanceAxis::Horizontal)
            }
            Kind::VerticalDistance { first, second, .. } => {
                along(first, second, 1, DistanceAxis::Vertical)
            }
            Kind::Radius { entity, .. } => radial(entity, RadialMeasure::Radius),
            Kind::Diameter { entity, .. } => radial(entity, RadialMeasure::Diameter),
            Kind::Angle { first, second, .. } => Some(SketchRelation::Angle {
                between: AngleOperands::Between([entity(first), entity(second)]),
                sector: None,
                value: value.angle()?,
            }),
            _ => None,
        }
    }

    /// The relation of `kind` by its native kind, on the operands its record
    /// holds, then on the entities and points it names that no such operand
    /// states. A point that no entity states is the curve it lies on.
    fn native(&self, kind: &Kind, value: Option<ScalarDimension>) -> SketchRelation<Planar> {
        let mut stated = match kind {
            Kind::Native { operands, .. } => {
                native_operands(operands, self.at, |operand| self.record(operand))
            }
            _ => Vec::new(),
        };
        for named in kind.named() {
            let operand = match named {
                Named::Entity(id) => Operand::Entity(id.clone()),
                Named::Locus(locus) => self
                    .operand(locus)
                    .unwrap_or_else(|| Operand::Entity(locus.entity().clone())),
            };
            if !stated.contains(&operand) {
                stated.push(operand);
            }
        }
        SketchRelation::Native {
            kind: native_name(relation_name(kind)),
            operands: stated,
            values: value.into_iter().collect(),
        }
    }

    /// The parameter `parameter` as a dimension of `quantity` binds it: a
    /// parameter of the tree or one already `minted`, or, for a reference
    /// dimension, a `Driven` parameter minted for it. The minted parameter
    /// has the name of its parameter record where no other parameter of the
    /// sketch's feature has it, and the value the record stores where it is
    /// one of `quantity`.
    fn binding(
        &self,
        parameter: &ParameterId,
        quantity: Quantity,
        driving: Option<bool>,
        minted: &[DesignParameter],
    ) -> Option<Binding> {
        if self.context.entries.contains(parameter)
            || minted.iter().any(|known| &known.id == parameter)
        {
            return Some((parameter.clone(), quantity, None));
        }
        if driving != Some(false) {
            return None;
        }
        let source = stated(&self.context.stated.parameters, parameter);
        let name = source
            .and_then(|source| NonBlankString::new(source.name.clone()))
            .filter(|name| {
                self.context
                    .entries
                    .owned(self.owner, name.as_str())
                    .is_none()
                    && minted.iter().all(|known| known.name.as_ref() != Some(name))
            });
        Some((
            parameter.clone(),
            quantity,
            Some(crate::design_v11::driven::parameter(
                parameter,
                source,
                quantity,
                self.context.scope,
                self.owner,
                name,
            )),
        ))
    }

    /// The point entity or curve a locus names: the point record at a
    /// curve's end or center, else the point minted there.
    fn operand(&self, locus: &SketchLocus) -> Option<Operand<Planar>> {
        match locus {
            SketchLocus::Entity(id) => Some(Operand::Entity(id.clone())),
            _ => self.points.operand(locus),
        }
    }

    /// The position of a point locus.
    fn position(&self, locus: &SketchLocus) -> Option<[f64; 2]> {
        let SketchLocus::Entity(id) = locus else {
            return self.points.position(locus);
        };
        let entity = self.entities.iter().find(|entity| entity.id() == id)?;
        match entity.geometry.definition() {
            Geometry::Point { position } => Some([position.u, position.v]),
            _ => None,
        }
    }

    /// The one entity that holds the marker a resolved operand names.
    fn record(&self, operand: &SketchNativeOperand) -> Option<SketchEntityId> {
        if operand.native_kind.as_str().ends_with(":unresolved") {
            return None;
        }
        let native = operand.native_ref.as_ref()?;
        let mut named = self
            .entities
            .iter()
            .filter(|entity| entity.native_ref.as_ref() == Some(native));
        match (named.next(), named.next()) {
            (Some(entity), None) => Some(entity.id().clone()),
            _ => None,
        }
    }
}

/// The native relation families of a dimension whose quantity their class
/// states: a distance or a circle's size is a length, an angle dimension an
/// angle (`docs/formats/sldprt.md`).
const NATIVE_LENGTH_DIMENSIONS: [&str; 6] = [
    "sgPntPntDist",
    "sgPntLineDist",
    "sgLLDist",
    "sgPntPntHorDist",
    "sgPntPntVertDist",
    "sgCircleDim",
];
const NATIVE_ANGLE_DIMENSIONS: [&str; 1] = ["sgAnglDim"];

/// The quantity that the class of a native dimension states.
fn class_quantity(kind: &Kind) -> Option<Quantity> {
    let Kind::Native { native_kind, .. } = kind else {
        return None;
    };
    if NATIVE_LENGTH_DIMENSIONS.contains(&native_kind.as_str()) {
        Some(Quantity::LENGTH)
    } else if NATIVE_ANGLE_DIMENSIONS.contains(&native_kind.as_str()) {
        Some(Quantity::ANGLE)
    } else {
        None
    }
}

/// The parameter that the dimension `kind` names.
fn parameter(kind: &Kind) -> Option<&ParameterId> {
    match kind {
        Kind::Distance { parameter, .. }
        | Kind::DistanceLoci { parameter, .. }
        | Kind::HorizontalDistance { parameter, .. }
        | Kind::VerticalDistance { parameter, .. }
        | Kind::Angle { parameter, .. }
        | Kind::Radius { parameter, .. }
        | Kind::RepeatedRadius { parameter, .. }
        | Kind::Diameter { parameter, .. }
        | Kind::RepeatedDiameter { parameter, .. } => Some(parameter),
        Kind::Native { parameter, .. } => parameter.as_ref(),
        _ => None,
    }
}

/// The quantity that the dimension `kind` measures: an angle between
/// entities, a distance or the size of a circle, the quantity that a native
/// class states, else that of the value the record of `parameter` stores.
fn quantity(kind: &Kind, parameter: &ParameterId, parameters: &[Parameter]) -> Option<Quantity> {
    match kind {
        Kind::Angle { .. } => Some(Quantity::ANGLE),
        Kind::Native { .. } => class_quantity(kind)
            .or_else(|| stated(parameters, parameter).and_then(Parameter::quantity)),
        _ => Some(Quantity::LENGTH),
    }
}

/// The parameter `id` of `parameters`.
pub(super) fn stated<'a>(parameters: &'a [Parameter], id: &ParameterId) -> Option<&'a Parameter> {
    parameters.iter().find(|parameter| parameter.id == *id)
}

/// The operands of a native relation, in the order of its record: the entity
/// that `record` finds for an operand, else a `Native` pick at `at` that
/// carries the record the operand names, else its object index, else its
/// native kind. The pick names no `within`: the relation's own sketch holds
/// it, and no sketch depends on itself (§5.3).
pub(super) fn native_operands<S: SketchSpace>(
    operands: &[SketchNativeOperand],
    at: &Anchor,
    record: impl Fn(&SketchNativeOperand) -> Option<S::Entity>,
) -> Vec<Operand<S>> {
    let unresolved = |operand: &SketchNativeOperand| {
        let native = operand.native_ref.clone().and_then(NonBlankString::new);
        let value = match (native, operand.object_index) {
            (Some(native), _) => NativeNameValue::Text(native),
            (None, Some(index)) => NativeNameValue::Integers(vec![i64::from(index)]),
            (None, None) => NativeNameValue::Text(operand.native_kind.clone()),
        };
        let pick = Picked {
            target: PickTarget::Native { within: None },
            context: None,
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("sldprt"),
                value,
            }),
            domain: None,
            witness: None,
            resolved: None,
        };
        Operand::Model(Box::new(Selection {
            at: at.clone(),
            picks: Members::new(vec![pick]).map_or(Picks::Unread, Picks::Named),
            native: None,
        }))
    };
    operands
        .iter()
        .map(|operand| record(operand).map_or_else(|| unresolved(operand), Operand::Entity))
        .collect()
}

/// `name` as a native kind of this codec.
pub(super) fn native_name(name: &str) -> NonBlankString {
    let codec = cadmpeg_core::nonblank_literal!("sldprt");
    match name.strip_prefix(codec.as_str()) {
        Some(tail) if tail.starts_with(':') => codec.with_suffix(tail),
        _ => codec.with_suffix(&format!(":{name}")),
    }
}

/// The native kind of `kind`.
fn relation_name(kind: &Kind) -> &str {
    match kind {
        Kind::Native { native_kind, .. } => native_kind.as_str(),
        Kind::CoincidentLoci { .. } => "coincident_loci",
        Kind::SameCoordinate { relation } => match relation.axis() {
            SketchCoordinateAxis::U => "vertical",
            SketchCoordinateAxis::V => "horizontal",
        },
        Kind::PointOnObject { .. } => "point_on_object",
        Kind::Midpoint { .. } => "midpoint",
        Kind::AtIntersection { .. } => "at_intersection",
        Kind::Concentric { .. } => "concentric",
        Kind::Coradial { .. } => "coradial",
        Kind::Collinear { .. } => "collinear",
        Kind::Symmetric { .. } => "symmetric",
        Kind::Horizontal { .. } => "horizontal",
        Kind::Vertical { .. } => "vertical",
        Kind::Parallel { .. } => "parallel",
        Kind::Perpendicular { .. } => "perpendicular",
        Kind::Tangent { .. } => "tangent",
        Kind::Equal { .. } => "equal",
        Kind::Fixed { .. } => "fixed",
        Kind::ArcAngle { .. } => "arc_angle",
        Kind::EllipseAngle { .. } => "ellipse_angle",
        Kind::Distance { .. } => "distance",
        Kind::DistanceLoci { .. } => "distance_loci",
        Kind::HorizontalDistance { .. } => "horizontal_distance",
        Kind::VerticalDistance { .. } => "vertical_distance",
        Kind::Angle { .. } => "angle",
        Kind::Radius { .. } => "radius",
        Kind::RepeatedRadius { .. } => "repeated_radius",
        Kind::Diameter { .. } => "diameter",
        Kind::RepeatedDiameter { .. } => "repeated_diameter",
    }
}

/// What the record of a native relation states beside its operands: its
/// properties and flags, each under its name.
pub(super) fn native_options(kind: &Kind) -> NativeOptions {
    let mut options = NativeOptions::new();
    let Kind::Native {
        native_flags,
        native_properties,
        operands,
        ..
    } = kind
    else {
        return options;
    };
    let mut state = |name: &str, value| {
        if let Some((name, value)) =
            CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name).zip(value)
        {
            options.insert(name, value);
        }
    };
    for (name, value) in native_properties {
        state(
            name,
            match NonBlankString::new(value.clone()) {
                Some(text) => Some(NativeOption::Text(Dimension::Literal(text))),
                None => BlankText::new(value.clone()).map(NativeOption::Blank),
            },
        );
    }
    if let Some(flags) = *native_flags {
        state(
            "native_flags",
            match i64::try_from(flags) {
                Ok(flags) => Some(NativeOption::Integer(Dimension::Literal(flags))),
                Err(_) => NonBlankString::new(flags.to_string())
                    .map(|flags| NativeOption::Text(Dimension::Literal(flags))),
            },
        );
    }
    options.extend(operand_options(operands));
    options
}

/// The native kind of each operand of `operands`, and its object index.
pub(super) fn operand_options(operands: &[SketchNativeOperand]) -> NativeOptions {
    let mut options = NativeOptions::new();
    for (position, operand) in operands.iter().enumerate() {
        let kind = NativeOption::Text(Dimension::Literal(operand.native_kind.clone()));
        let index = operand
            .object_index
            .map(|index| NativeOption::Integer(Dimension::Literal(i64::from(index))));
        for (name, value) in [("kind", Some(kind)), ("index", index)] {
            let key = CodecName::new(
                &cadmpeg_ir::codec_id!("sldprt"),
                &format!("operand.{position}.{name}"),
            );
            if let Some((key, value)) = key.zip(value) {
                options.insert(key, value);
            }
        }
    }
    options
}
