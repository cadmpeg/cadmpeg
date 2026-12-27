// SPDX-License-Identifier: Apache-2.0
//! Dimensions that bind design parameters (§5.12, §5.14).
//!
//! The typed walk of a design record ([`super::walk`]) gives each parameter its
//! dimensions bind and the value type of the dimension. A PMI annotation and
//! the process model have no such walk: there a bound dimension is `{"kind":
//! "parameter" | "negated", "value": <id>}` on the wire, and the only other
//! value of that form is a parameter reference's `target`.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use serde::Serialize;
use serde_json::Value as Json;

use super::walk::{BoundDimension, Collect};
use super::{Held, Holder};
use cadmpeg_ir::design::dimension::{Bound, Dimension};
use cadmpeg_ir::design::ops::sketch::{
    RadialMeasure, SketchConstraint, SketchRelation, SketchSpace,
};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::design::walk::Walk;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::Finding;

pub(super) fn check_dimensions(
    index: &DesignRecords<'_>,
    held: &[Held<'_>],
    findings: &mut Vec<Finding>,
) {
    for held in held {
        let holder = held.holder.record();
        let scope = match held.holder {
            Holder::Definition(_) | Holder::Owned { .. } => held
                .holder
                .feature()
                .and_then(|feature| index.scope_of(MemberKey::Feature(feature))),
            Holder::Record { scope, .. } => scope.map(ProductDefinitionId::as_str),
        };
        for dimension in &held.dimensions {
            check_bound(index, holder, scope, dimension, findings);
        }
    }
    let has_driven = index
        .ir
        .design
        .parameters
        .iter()
        .any(|parameter| matches!(parameter.definition, ParameterDefinition::Driven));
    if has_driven {
        let other = other_bindings(index);
        let mut bound: BTreeSet<&str> = other.iter().map(String::as_str).collect();
        bound.extend(
            held.iter()
                .flat_map(|held| &held.dimensions)
                .map(|dimension| dimension.parameter.as_str()),
        );
        for parameter in &index.ir.design.parameters {
            if matches!(parameter.definition, ParameterDefinition::Driven)
                && !bound.contains(parameter.id.as_str())
            {
                super::warning(
                    findings,
                    parameter.id.as_str(),
                    cadmpeg_ir::rule!(
                        "design.driven-parameter-bound-no-dimension",
                        "driven parameter is bound by no dimension"
                    ),
                );
            }
        }
    }
    let design = &index.ir.design;
    check_sketch_constraints(
        index,
        &design.sketch_constraints,
        |id| id.as_str(),
        findings,
    );
    check_sketch_constraints(
        index,
        &design.spatial_sketch_constraints,
        |id| id.as_str(),
        findings,
    );
}

pub(super) fn sketch_constraint_bindings<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'a>,
) -> Result<BTreeSet<&'a str>, CodecError> {
    let design = &index.ir.design;
    let mut walked = Collect::default();
    for constraint in &design.sketch_constraints {
        constraint.walk(ctx, &mut walked)?;
    }
    for constraint in &design.spatial_sketch_constraints {
        constraint.walk(ctx, &mut walked)?;
    }
    let bound = walked.dimensions.iter();
    Ok(bound
        .map(|dimension| dimension.parameter.as_str())
        .collect())
}

fn other_bindings(index: &DesignRecords<'_>) -> Vec<String> {
    let ir = index.ir;
    let mut found = Vec::new();
    let mut scratch = Vec::new();
    for annotation in &ir.model.pmi {
        found.extend(
            wire_if_bound(&mut scratch, annotation)
                .map(|wire| bound_parameters(&wire))
                .into_iter()
                .flatten(),
        );
    }
    if !ir.process.is_empty() {
        if let Some(process) = wire_if_bound(&mut scratch, &ir.process) {
            found.extend(design_targets(&process));
        }
    }
    found
}

fn wire_if_bound<T: Serialize>(scratch: &mut Vec<u8>, record: &T) -> Option<Json> {
    scratch.clear();
    cadmpeg_ir::hash::finite_json::write_json_value_bytes(scratch, record).ok()?;
    let text = std::str::from_utf8(scratch).ok()?;
    if !text.contains("\"parameter\"") && !text.contains("\"negated\"") {
        return None;
    }
    cadmpeg_ir::json_text::replay::value(text).ok()
}

fn bound_parameters(wire: &Json) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![(wire, false)];
    while let Some((node, in_target)) = pending.pop() {
        match node {
            Json::Array(items) => pending.extend(items.iter().map(|item| (item, false))),
            Json::Object(object) => {
                let binding = object.len() == 2
                    && matches!(
                        object.get("kind").and_then(Json::as_str),
                        Some("parameter" | "negated")
                    );
                if let (true, false, Some(Json::String(id))) =
                    (binding, in_target, object.get("value"))
                {
                    found.push(id.clone());
                    continue;
                }
                pending.extend(object.iter().map(|(key, item)| (item, key == "target")));
            }
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    found
}

fn design_targets(wire: &Json) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![wire];
    while let Some(node) = pending.pop() {
        match node {
            Json::Array(items) => pending.extend(items),
            Json::Object(object) => {
                if let Some(Json::Object(target)) = object.get("target") {
                    if target.get("kind").and_then(Json::as_str) == Some("parameter") {
                        if let Some(Json::String(id)) = target.get("value") {
                            found.push(id.clone());
                        }
                    }
                }
                pending.extend(object.values());
            }
            Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
        }
    }
    found
}

pub(super) struct ValueType {
    name: &'static str,
    negatable: bool,
    kind: ValueKind,
    admits: fn(&ParameterValue, bool) -> bool,
}

pub(super) fn value_type<T: Bound>() -> ValueType {
    ValueType {
        name: T::NAME,
        negatable: T::NEGATABLE,
        kind: T::kind(),
        admits: admits::<T>,
    }
}

fn admits<T: Bound>(value: &ParameterValue, negated: bool) -> bool {
    from_cache::<T>(value, negated).is_some()
}

/// The value of a dimension of type `T` that binds a parameter whose cache is
/// `value`, with the opposite sign or the complement where `negated` (§5.14).
/// `None` where `T` does not admit it.
pub(super) fn from_cache<T: Bound>(value: &ParameterValue, negated: bool) -> Option<T> {
    let wire = match (value, negated) {
        (ParameterValue::Number(number), false) => Json::from(number.get()),
        (ParameterValue::Number(number), true) => Json::from(-number.get()),
        (ParameterValue::Integer(integer), false) => Json::from(*integer),
        (ParameterValue::Integer(integer), true) => Json::from(integer.checked_neg()?),
        (ParameterValue::Boolean(boolean), negated) => Json::Bool(*boolean != negated),
        (ParameterValue::Text(text), false) => Json::String(text.clone()),
        (ParameterValue::Text(_), true) => return None,
    };
    cadmpeg_core::serde_erase::from_json_value::<T>(&wire).ok()
}

fn check_bound(
    index: &DesignRecords<'_>,
    holder: &str,
    scope: Option<&str>,
    dimension: &BoundDimension<'_>,
    findings: &mut Vec<Finding>,
) {
    let value = &dimension.value;
    let id = dimension.parameter.as_str();
    if dimension.negated && !value.negatable {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.dimension-negated-only-quantity-boolean",
                "a {} dimension is `negated`; only a quantity or a Boolean is",
                value.name
            ),
        );
    }
    let Some(record) = index.parameters.get(id) else {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.dimension-binds-no-parameter-design",
                "a dimension binds {id}, which is no parameter of the design"
            ),
        );
        return;
    };
    if let Some(scope) = scope.filter(|scope| record.scope.as_str() != *scope) {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.dimension-binds-parameter-not-owner-scope",
                "a dimension binds {id}, a parameter of {}, not of its owner's scope {scope}",
                record.scope.as_str()
            ),
        );
    }
    let Some(kind) = &record.kind else { return };
    if matches!(kind, ValueKind::Native(_)) {
        return;
    }
    if *kind != value.kind {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.dimension-binds-kind",
                "a {} dimension binds {id}, whose kind is {:?}",
                value.name,
                kind
            ),
        );
        return;
    }
    if let Some(cached) = &record.value {
        if !(value.admits)(cached, dimension.negated) {
            super::warning(
                findings,
                holder,
                cadmpeg_ir::rule!(
                    "design.dimension-binds-cached-value-does-not",
                    "a {} dimension binds {id}, whose cached value {cached:?} it does not admit",
                    value.name
                ),
            );
        }
    }
}

fn check_sketch_constraints<S: SketchSpace>(
    index: &DesignRecords<'_>,
    constraints: &[SketchConstraint<S>],
    id: fn(&S::Constraint) -> &str,
    findings: &mut Vec<Finding>,
) {
    for constraint in constraints {
        let SketchRelation::Radial {
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(parameter) | Dimension::Negated(parameter),
            ..
        } = &constraint.relation
        else {
            continue;
        };
        let Some(record) = index.parameters.get(parameter.as_str()) else {
            continue;
        };
        if record.display.is_some() {
            super::error(
                findings,
                id(&constraint.id),
                cadmpeg_ir::rule!(
                    "design.diameter-dimension-binds-states-display",
                    "a diameter dimension binds {}, which states a `display`",
                    parameter.as_str()
                ),
            );
        }
    }
}
