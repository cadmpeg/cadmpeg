// SPDX-License-Identifier: Apache-2.0
//! The parameters of a Fusion design (§5.12) with their expressions (§5.13).
//!
//! A parameter of the design is a parameter of the scope of the document
//! that holds it: a model parameter owned by the feature of a timeline item,
//! or a user parameter. `Host` names the feature that takes a parameter of a
//! companion scope with no timeline item. The feature of a timeline item
//! without a parameter scope owns the parameters whose owner records the item
//! names. The feature that holds a sketch owns the parameter of a dimension
//! whose owner record has no scope and whose frame names the sketch; the
//! parameter takes no position. Another model parameter whose owner
//! is unresolved or is a feature with no timeline item, a parameter with a
//! blank name, and a parameter of a document with no scope of its own are no
//! parameters of the design, and one loss per class names them. Its value is
//! the number its record stores, in canonical units. Typed Fusion arithmetic
//! becomes a neutral tree. Other expressions keep the source text and each resolved
//! reference. The parameter of a driven dimension is `Driven`. Its value is the
//! measured value its dimension frame stores, and it has none where no frame
//! states one; its record stores the value of its literal, which can differ
//! (f3d.md §3.1, "Sketch dimensions"), and the source setting `f3d:literal`
//! keeps that literal. The role Fusion stores on a model parameter is the
//! source setting `f3d:role`. A typed sketch diameter relation carries the
//! diameter presentation for its bound parameter. Other diameter and radius
//! presentations stay in the parameter's `display`.

pub(crate) mod formula;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef};
use cadmpeg_ir::design::expr::{Node, UnaryOp};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{
    DesignParameter, DimensionDisplay, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE;
use crate::design::parameters::{
    design_no_unit, item_owners, Display, Host, Owner, Parameter, Value,
};
use crate::ids::{document_prefix, native_stream};
use crate::loss::F3dLossCode;
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::parameters::{
    DesignParameter as NativeParameter, DesignParameterOwner as NativeOwner,
};

/// The source setting that holds the literal the record of a driven
/// dimension's parameter stores.
pub(crate) const LITERAL: &str = "f3d:literal";

/// Where the owner record that an owned native parameter names lists it: the
/// owner's stream and parameter scope record, and its local ordinal there.
#[derive(Clone)]
pub(crate) struct OwnerPlace {
    pub(super) list: (String, u32),
    pub(super) ordinal: u32,
    pub(super) owner_index: u32,
    pub(super) evaluated: FiniteReal,
}

impl OwnerPlace {
    /// Whether the owner record stores no parameter scope, so that its list and
    /// its ordinal are zero sentinels.
    fn is_unscoped(&self) -> bool {
        self.list.1 == 0
    }
}

/// The [`OwnerPlace`] of each owned native parameter, by the native
/// parameter's id. A parameter whose owner record index names no owner
/// record, or more than one, has none.
pub(crate) fn owner_places(
    owners: &[NativeOwner],
    parameters: &[NativeParameter],
) -> HashMap<String, OwnerPlace> {
    let mut by_index = HashMap::<(&str, u32), Option<&NativeOwner>>::new();
    for owner in owners {
        let Some(stream) = native_stream(owner.id()) else {
            continue;
        };
        by_index
            .entry((stream, owner.record_index()))
            .and_modify(|found| *found = None)
            .or_insert(Some(owner));
    }
    parameters
        .iter()
        .filter_map(|parameter| {
            let stream = native_stream(&parameter.id)?;
            let owner = (*by_index.get(&(stream, parameter.owner_record_index()?))?)?;
            Some((
                parameter.id.clone(),
                OwnerPlace {
                    list: (stream.to_owned(), owner.scope_record_index()),
                    ordinal: owner.local_ordinal(),
                    owner_index: owner.record_index(),
                    evaluated: parameter.evaluated_value(),
                },
            ))
        })
        .collect()
}

/// `stated` with the feature of a timeline item without a parameter scope as
/// the owner of each parameter whose owner record that item names. `items`
/// gives the stream and the record of the item of each feature.
pub(super) fn with_item_owners<'a, 'b>(
    stated: &'a [Parameter],
    places: &HashMap<String, OwnerPlace>,
    timelines: &[DesignFeatureTimeline],
    items: impl Iterator<Item = (&'b FeatureId, &'b (String, u64))>,
) -> Cow<'a, [Parameter]> {
    let named = item_owners(timelines);
    if named.is_empty() {
        return Cow::Borrowed(stated);
    }
    let features = items
        .map(|(feature, (stream, record))| ((stream.as_str(), *record), feature))
        .collect::<HashMap<_, _>>();
    let feature = |parameter: &Parameter| {
        if !matches!(parameter.owner, Owner::Unresolved(_)) {
            return None;
        }
        let place = places.get(&parameter.record)?;
        let (stream, item) = (place.list.0.as_str(), u64::from(place.list.1));
        if !named.contains(&(stream, item, u64::from(place.owner_index))) {
            return None;
        }
        features
            .get(&(stream, item))
            .map(|feature| FeatureId::clone(feature))
    };
    stated
        .iter()
        .map(|parameter| {
            let mut parameter = parameter.clone();
            if let Some(feature) = feature(&parameter) {
                parameter.owner = Owner::Feature(feature);
            }
            parameter
        })
        .collect()
}

/// `stated` with the feature that holds a sketch as the owner of each
/// parameter whose owner record has no scope and whose dimension frames name
/// that sketch. `named` gives the sketch of the owner records, and `sketches`
/// the feature of the sketches, both by stream.
pub(super) fn with_sketch_owners<'a>(
    stated: Cow<'a, [Parameter]>,
    places: &HashMap<String, OwnerPlace>,
    named: &HashMap<(&str, u32), u32>,
    sketches: &HashMap<(&str, u64), &FeatureId>,
) -> Cow<'a, [Parameter]> {
    if named.is_empty() {
        return stated;
    }
    let mut stated = stated.into_owned();
    for parameter in &mut stated {
        if !matches!(parameter.owner, Owner::Unresolved(_)) {
            continue;
        }
        let feature = places.get(&parameter.record).and_then(|place| {
            let stream = place.list.0.as_str();
            let sketch = named.get(&(stream, place.owner_index))?;
            sketches.get(&(stream, u64::from(*sketch)))
        });
        if let Some(&feature) = feature {
            parameter.owner = Owner::Feature(feature.clone());
        }
    }
    Cow::Owned(stated)
}

/// The parameters of the scopes keyed by document prefix in `scopes`.
/// `features` holds the ids of the scopes' features. A parameter owned by a
/// document's parameter scope, the root's or a referenced design's, is a user
/// parameter of that document's scope. A model parameter whose owner is no
/// such feature, or is unresolved, has no owner the scope states. A document
/// in `hosted`, or one `scopes` does not key, has no scope of its own for its
/// user parameters. One loss per class in `losses` names these parameters and
/// those with a blank name, which the design omits. A parameter of a feature
/// takes the local ordinal of its owner record as its position,
/// where the owner records of all the feature's parameters that have a scope
/// belong to one parameter scope and state distinct local ordinals. A parameter
/// whose owner record has no scope takes no position. A parameter whose owner
/// is a Thread with no timeline item, where that Thread is the one that names
/// a Hole of the timeline and every Thread of its stream is decoded, belongs
/// to that Hole and takes no position. A placement parameter of a joint origin
/// that has a `Host::Joint` belongs to that joint, takes no position, and is
/// charged. Where the design does not state the feature of that joint or the
/// scope of the document, the owner of the parameter is unresolved.
pub(crate) fn project(
    stated: &[Parameter],
    places: &HashMap<String, OwnerPlace>,
    scopes: &BTreeMap<String, ProductDefinitionId>,
    hosted: &BTreeSet<String>,
    features: &BTreeSet<&str>,
    losses: &mut Vec<LossNote>,
) -> Vec<DesignParameter> {
    let mut outside = Vec::new();
    let mut unresolved = Vec::new();
    let mut unscoped = Vec::new();
    let mut blank = Vec::new();
    let scoped = stated
        .iter()
        .filter_map(|parameter| {
            let id = parameter.id.as_str();
            let Some(stream) = native_stream(&parameter.record) else {
                unscoped.push(id);
                return None;
            };
            let prefix = document_prefix(stream);
            let assumed = matches!(parameter.host, Some(Host::Joint(_)));
            let owner = match &parameter.owner {
                Owner::Document => None,
                Owner::Feature(owner) if features.contains(owner.as_str()) => Some(owner),
                Owner::Feature(_) => match parameter
                    .host
                    .as_ref()
                    .filter(|host| features.contains(host.feature().as_str()))
                {
                    Some(host) => Some(host.feature()),
                    None => {
                        if assumed {
                            &mut unresolved
                        } else {
                            &mut outside
                        }
                        .push(id);
                        return None;
                    }
                },
                Owner::Unresolved(_) => {
                    unresolved.push(id);
                    return None;
                }
            };
            let scope = match scopes.get(prefix) {
                Some(scope) if owner.is_some() || !hosted.contains(prefix) => scope,
                Some(_) | None => {
                    if assumed {
                        &mut unresolved
                    } else {
                        &mut unscoped
                    }
                    .push(id);
                    return None;
                }
            };
            let Some(name) = NonBlankString::new(parameter.name.clone()) else {
                blank.push(id);
                return None;
            };
            Some((parameter, scope, owner, name))
        })
        .collect::<Vec<_>>();
    for (code, ids, what) in [
        (
            F3dLossCode::ParameterOwnerOutsideTimeline,
            outside,
            "model parameter(s) whose owner is a feature with no timeline item",
        ),
        (
            F3dLossCode::ParameterOwnerUnresolvedOmitted,
            unresolved,
            "model parameter(s) whose owner is unresolved",
        ),
        (
            F3dLossCode::ParameterReferencedDesignUnscoped,
            unscoped,
            "parameter(s) of documents with no design scope of their own",
        ),
        (
            F3dLossCode::ParameterNameBlank,
            blank,
            "parameter(s) with a blank name",
        ),
    ] {
        if !ids.is_empty() {
            losses.push(code.note(format!(
                "{} {what}, which the design omits: {}",
                ids.len(),
                ids.join(" ")
            )));
        }
    }
    let moved = |parameter: &Parameter| {
        parameter
            .owner
            .feature()
            .is_some_and(|owner| !features.contains(owner.as_str()))
    };
    let joint_origins = scoped
        .iter()
        .filter(|(parameter, ..)| {
            moved(parameter) && matches!(parameter.host, Some(Host::Joint(_)))
        })
        .map(|(parameter, ..)| parameter.id.as_str())
        .collect::<Vec<_>>();
    if !joint_origins.is_empty() {
        losses.push(F3dLossCode::ParameterJointOriginOwnerAssumed.note(format!(
            "{} model parameter(s) of joint origin(s) with no timeline position are assumed to be parameters, without a position, of the one joint whose decoded operands name the joint origin; a joint scope with no decoded operand frame and no datum envelope is not compared: {}",
            joint_origins.len(),
            joint_origins.join(" ")
        )));
    }
    let unplaced = |parameter: &Parameter| {
        moved(parameter)
            || places
                .get(&parameter.record)
                .is_some_and(OwnerPlace::is_unscoped)
    };
    let mut lists = HashMap::<_, Vec<Option<&OwnerPlace>>>::new();
    for (parameter, scope, owner, _) in &scoped {
        if let Some(owner) = owner.as_ref().filter(|_| !unplaced(parameter)) {
            lists
                .entry((*scope, *owner))
                .or_default()
                .push(places.get(&parameter.record));
        }
    }
    let listed = lists
        .into_iter()
        .filter(|(_, members)| {
            let ordinals = members
                .iter()
                .map(|place| place.map(|place| place.ordinal))
                .collect::<Option<BTreeSet<_>>>();
            ordinals.is_some_and(|ordinals| ordinals.len() == members.len())
                && members.iter().all(|place| {
                    place.map(|place| &place.list) == members[0].map(|place| &place.list)
                })
        })
        .map(|(key, _)| key)
        .collect::<BTreeSet<_>>();
    let mut records = scoped
        .iter()
        .map(|(parameter, scope, owner, name)| {
            let mut record = record(parameter, (*scope).clone(), *owner, name.clone());
            record.position = owner
                .filter(|owner| !unplaced(parameter) && listed.contains(&(*scope, *owner)))
                .and_then(|_| places.get(&parameter.record))
                .map(|place| place.ordinal);
            record
        })
        .collect::<Vec<_>>();
    let by_id = records
        .iter()
        .map(|record| (&record.id, record))
        .collect::<HashMap<_, _>>();
    let definitions = scoped
        .iter()
        .zip(&records)
        .map(|((parameter, ..), record)| {
            if parameter.driven.is_some() {
                return ParameterDefinition::Driven;
            }
            let vocabulary = formula::Vocabulary::new(
                parameter
                    .dependencies
                    .iter()
                    .filter_map(|id| by_id.get(id).copied()),
            );
            ParameterDefinition::Expression(vocabulary.bound(
                &parameter.expression,
                record,
                &parameter.dependencies,
            ))
        })
        .collect::<Vec<_>>();
    for (record, definition) in records.iter_mut().zip(definitions) {
        record.definition = definition;
    }
    records
}

fn record(
    parameter: &Parameter,
    scope: ProductDefinitionId,
    owner: Option<&FeatureId>,
    name: NonBlankString,
) -> DesignParameter {
    let (kind, unit, value) = match &parameter.value {
        Value::Text(text) => (
            ValueKind::Text,
            None,
            Some(ParameterValue::Text(text.clone())),
        ),
        Value::Number { value, unit } => {
            let declared = unit.as_deref().and_then(parse_unit);
            let (kind, scale) = match (&declared, unit) {
                (Some((_, quantity)), _) => (
                    ValueKind::Quantity(*quantity),
                    quantity.factor(DESIGN_LENGTH_TO_MILLIMETRE, 1.0, 1.0, 1.0),
                ),
                (None, unit) => (
                    unit.as_ref()
                        .filter(|unit| !design_no_unit(unit))
                        .and_then(|unit| NonBlankString::new(format!("f3d:{unit}")))
                        .map_or(ValueKind::Quantity(Quantity::REAL), ValueKind::Native),
                    1.0,
                ),
            };
            let value = FiniteReal::new(value.get() * scale).map(ParameterValue::Number);
            (kind, declared.map(|(unit, _)| unit), value)
        }
    };
    let mut source_settings = NativeOptions::new();
    let value = if let Some(driven) = parameter.driven {
        if let Some(literal) = NonBlankString::new(parameter.expression.clone()) {
            source_settings.insert(
                cadmpeg_ir::codec_name!("f3d:literal"),
                NativeOption::Text(Dimension::Literal(literal)),
            );
        }
        driven
            .measured
            .and_then(FiniteReal::new)
            .map(ParameterValue::Number)
    } else {
        value
    };
    if let Some(role) = parameter.role.clone().and_then(NonBlankString::new) {
        source_settings.insert(
            cadmpeg_ir::codec_name!("f3d:role"),
            NativeOption::Text(Dimension::Literal(role)),
        );
    }
    DesignParameter {
        id: parameter.id.clone(),
        scope,
        owner: owner.cloned().map(ParameterOwner::Feature),
        position: None,
        name: Some(name),
        kind: Some(kind),
        unit,
        definition: ParameterDefinition::Unset,
        value,
        display: parameter.display.map(|display| match display {
            Display::Diameter => DimensionDisplay::Diameter,
            Display::Radius => DimensionDisplay::Radius,
        }),
        tolerance: None,
        decimals: None,
        comment: parameter.comment.clone(),
        native_options: NativeOptions::new(),
        source_settings,
        native_ref: native_record_id(parameter.record.clone()),
    }
}

pub(super) fn parse_unit(text: &str) -> Option<(Unit, Quantity)> {
    let Node::Number { ref unit, .. } =
        cadmpeg_ir::design::expr::parse::<ParameterRef>(&format!("1[{text}]"), &[], &[]).ok()?
    else {
        return None;
    };
    let mut quantity = Quantity::REAL;
    for factor in &unit.0 {
        let (_, base) = factor.symbol.canonical();
        let power = factor.power.get();
        quantity.length = quantity
            .length
            .checked_add(base.length.checked_mul(power)?)?;
        quantity.mass = quantity.mass.checked_add(base.mass.checked_mul(power)?)?;
        quantity.angle = quantity.angle.checked_add(base.angle.checked_mul(power)?)?;
        quantity.time = quantity.time.checked_add(base.time.checked_mul(power)?)?;
    }
    Some((unit.clone(), quantity))
}

/// The literal `text` states, where it is one number with a unit of the
/// parameter's quantity, or a bare number of a dimensionless parameter.
pub(crate) fn literal(text: &str, kind: Option<&ValueKind>) -> Option<Node<ParameterRef>> {
    let kind = kind?;
    let text = text.trim();
    let split = text
        .find(|character: char| character.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = (text[..split].trim(), text[split..].trim());
    if number.is_empty()
        || !number
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+'))
    {
        return None;
    }
    let signed = number
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())?;
    let unit = if unit.is_empty() {
        matches!(
            kind,
            ValueKind::Quantity(Quantity::REAL) | ValueKind::Integer
        )
        .then(Unit::default)?
    } else {
        let (unit, quantity) = parse_unit(unit)?;
        if kind != &ValueKind::Quantity(quantity) {
            return None;
        }
        unit
    };
    let number = Node::Number {
        value: NonNegativeReal::new(signed.abs())?,
        unit,
    };
    Some(if signed.is_sign_negative() && signed != 0.0 {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(number),
        }
    } else {
        number
    })
}
