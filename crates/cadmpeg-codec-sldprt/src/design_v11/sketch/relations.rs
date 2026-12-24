// SPDX-License-Identifier: Apache-2.0
//! The relation that a relation record of a planar sketch states.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, PlanarCurve, SketchSpace};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchLocus, SketchPlaces, StatedRelation, Statement,
    StoredOperand,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::Angle;

use super::points::Points;
use super::Context;
use crate::design_read::parameters::Parameter;
use crate::design_read::relations::{
    SketchConstraint, SketchConstraintDefinitionInput as Kind, SketchNativeOperand,
};

/// A parameter a dimension binds, its quantity, and the parameter minted
/// for it where no tree node lists it.
pub(super) type Binding = (ParameterId, Quantity, Option<DesignParameter>);

/// The parameters minted for the reference dimensions of one sketch.
#[derive(Default)]
pub(super) struct Minted {
    pub(super) parameters: Vec<DesignParameter>,
    ids: HashSet<ParameterId>,
    names: HashSet<NonBlankString>,
}

impl Minted {
    pub(super) fn push(&mut self, parameter: DesignParameter) {
        self.ids.insert(parameter.id.clone());
        self.names.extend(parameter.name.clone());
        self.parameters.push(parameter);
    }
}

/// The relations of one sketch, and the anchor of a native operand that
/// names no entity of it.
pub(super) struct Relations<'a> {
    pub(super) context: &'a Context<'a>,
    pub(super) owner: &'a FeatureId,
    pub(super) points: &'a Points,
    /// The planar curve of each entity that has one.
    pub(super) curves: HashMap<&'a SketchEntityId, &'a PlanarCurve>,
    /// The entity of each record that only one entity carries.
    pub(super) records: HashMap<&'a str, &'a SketchEntityId>,
    pub(super) at: &'a Anchor,
}

impl SketchPlaces<Planar> for Relations<'_> {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        let (entity, _) = self.points.at(&SketchLocus::point(curve.clone(), point))?;
        Some(Operand::Entity(entity.clone()))
    }

    fn position(&mut self, (entity, point): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        if let Some(point) = point {
            let (_, at) = self.points.at(&SketchLocus::point(entity.clone(), point))?;
            return Some(at);
        }
        match self.curves.get(entity)? {
            PlanarCurve::Point(at) => Some([at.u, at.v]),
            _ => None,
        }
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        self.curves
            .get(entity)
            .map(|curve| EntityClass::from(*curve))
    }
}

impl Relations<'_> {
    /// The statement of `constraint`, which `stated` reads with its `name`,
    /// the parameter its value binds, and whether it is a dimension that binds
    /// no parameter of the design. Such a dimension states the value its
    /// parameter record stores, where the record stores one of the dimension's
    /// quantity.
    pub(super) fn relation(
        &mut self,
        constraint: &SketchConstraint,
        (name, stated): (&str, &StatedRelation<'_, Planar>),
        minted: &Minted,
    ) -> (Statement<Planar>, Option<Binding>, bool) {
        let kind = constraint.definition.kind();
        let (value, binding, unbound) = self.value(constraint, stated.quantity(), minted);
        let driven = constraint.driving == Some(false);
        let typed = stated.typed(self, value.as_ref(), driven);
        let statement = typed.unwrap_or_else(|| {
            let stored = match kind {
                Kind::Native { operands, .. } => {
                    native_operands(operands, self.at, |operand| self.record(operand))
                }
                _ => Vec::new(),
            };
            let values = value.into_iter().collect();
            let native = stated.native(native_name(name), stored, self, values);
            Statement::Relations(native, Vec::new())
        });
        (statement, binding, unbound)
    }

    /// The value of `constraint` in `quantity`, else in the quantity that a
    /// native class states, else in that of the value the parameter record
    /// stores; the parameter it binds, and whether it is a dimension that
    /// binds none.
    fn value(
        &self,
        constraint: &SketchConstraint,
        quantity: Option<Quantity>,
        minted: &Minted,
    ) -> (Option<ScalarDimension>, Option<Binding>, bool) {
        let kind = constraint.definition.kind();
        if let Kind::ArcAngle { angle, .. } | Kind::EllipseAngle { angle, .. } = kind {
            let angle = Dimension::Literal(Angle::from(*angle));
            return (Some(ScalarDimension::Angle(angle)), None, false);
        }
        let class = class_quantity(kind);
        let Some(parameter) = kind.parameter() else {
            return (None, None, class.is_some());
        };
        let source = self.context.records.parameter(parameter);
        let quantity = match kind {
            Kind::Native { .. } => class.or_else(|| source.and_then(Parameter::quantity)),
            _ => Some(quantity.unwrap_or(Quantity::LENGTH)),
        };
        let Some(quantity) = quantity else {
            return (None, None, true);
        };
        let Some(binding) = self.binding(parameter, quantity, constraint.driving, minted) else {
            let value = source
                .and_then(|source| source.stored(quantity))
                .and_then(|value| ScalarDimension::literal(value, quantity));
            return (value, None, true);
        };
        let value = ScalarDimension::bound(binding.0.clone(), quantity);
        (value, Some(binding), false)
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
        minted: &Minted,
    ) -> Option<Binding> {
        if self.context.entries.contains(parameter) || minted.ids.contains(parameter) {
            return Some((parameter.clone(), quantity, None));
        }
        if driving != Some(false) {
            return None;
        }
        let source = self.context.records.parameter(parameter);
        let name = source
            .and_then(|source| NonBlankString::new(source.name.clone()))
            .filter(|name| {
                self.context
                    .entries
                    .owned(self.owner, name.as_str())
                    .is_none()
                    && !minted.names.contains(name)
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

    /// The one entity that holds the marker a resolved operand names.
    fn record(&self, operand: &SketchNativeOperand) -> Option<SketchEntityId> {
        if operand.native_kind.as_str().ends_with(":unresolved") {
            return None;
        }
        let native = operand.native_ref.as_deref()?;
        self.records.get(native).map(|id| (*id).clone())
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

/// The operands of a native relation, in the order of its record: the entity
/// that `record` finds for an operand, else a pick that names its record.
pub(super) fn native_operands<S: SketchSpace>(
    operands: &[SketchNativeOperand],
    at: &Anchor,
    record: impl Fn(&SketchNativeOperand) -> Option<S::Entity>,
) -> Vec<Operand<S>> {
    operands
        .iter()
        .map(|operand| {
            record(operand).map_or_else(
                || StoredOperand::from(operand).unresolved(cadmpeg_ir::codec_id!("sldprt"), at),
                Operand::Entity,
            )
        })
        .collect()
}

/// `name` as a native kind of this codec.
pub(super) fn native_name(name: &str) -> NonBlankString {
    cadmpeg_core::nonblank_literal!("sldprt").qualify(name)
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
        state(name, Some(NativeOption::text(value)));
    }
    state("native_flags", native_flags.map(NativeOption::unsigned));
    options.extend(operand_options(operands));
    options
}

/// The native kind of each operand of `operands`, and its object index.
pub(super) fn operand_options(operands: &[SketchNativeOperand]) -> NativeOptions {
    StoredOperand::options(
        &cadmpeg_ir::codec_id!("sldprt"),
        operands.iter().map(StoredOperand::from),
    )
}
