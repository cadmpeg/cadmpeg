// SPDX-License-Identifier: Apache-2.0
//! Dimensions that bind design parameters (§5.12, §5.14).
//!
//! The typed walk of a design record ([`super::walk`]) gives each parameter its
//! dimensions bind and the value type of the dimension. PMI dimension nominals
//! are read directly from `PmiDefinition::Dimension`; the process model has no
//! typed walk yet, so it is scanned record by record as wire JSON for
//! `{"kind": "parameter" | "negated", "value": <id>}`.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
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
) -> Result<(), CodecError> {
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
        let other = other_bindings(index)?;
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
    Ok(())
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

/// Resolves a `Dimension<T>` from its literal value or through `lookup` for a
/// bound parameter.
pub(super) fn resolve_dimension<'a, T: Bound + Clone>(
    dimension: &Dimension<T>,
    lookup: impl FnOnce(&cadmpeg_ir::design::ids::ParameterId) -> Option<&'a ParameterValue>,
) -> Option<T> {
    let (parameter, negated) = match dimension {
        Dimension::Literal(value) => return Some(value.clone()),
        Dimension::Parameter(parameter) => (parameter, false),
        Dimension::Negated(parameter) => (parameter, true),
    };
    from_cache(lookup(parameter)?, negated)
}

fn other_bindings(index: &DesignRecords<'_>) -> Result<Vec<String>, CodecError> {
    let ir = index.ir;
    let mut found = Vec::new();
    for annotation in &ir.model.pmi {
        if let cadmpeg_ir::pmi::PmiDefinition::Dimension(dimension) = &annotation.definition {
            if let Some(Dimension::Parameter(id) | Dimension::Negated(id)) = &dimension.nominal {
                found.push(id.as_str().to_owned());
            }
        }
    }
    if !ir.process.is_empty() {
        let process = cadmpeg_ir::queries::process::ProcessRecords::new(std::sync::Arc::new(
            DesignRecords::new(ir),
        ));
        for walked in crate::validate::process::walk::walk_records(&process)? {
            for (_, reference) in walked.found.references {
                if let cadmpeg_ir::design::dimension::ParamRef::Design(reference) = reference {
                    if let cadmpeg_ir::design::dimension::RefTarget::Parameter(id) =
                        reference.target
                    {
                        found.push(id.as_str().to_owned());
                    }
                }
            }
        }
    }
    Ok(found)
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
fn from_cache<T: Bound>(value: &ParameterValue, negated: bool) -> Option<T> {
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

#[cfg(test)]
mod tests {
    use super::from_cache;
    use cadmpeg_ir::design::dimension::Bound;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::ValueKind;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    enum Tagged {
        Alpha,
        Native { value: String },
    }

    impl Bound for Tagged {
        const NAME: &'static str = "tagged";
        const NEGATABLE: bool = false;
        fn kind() -> ValueKind {
            ValueKind::Text
        }
    }

    #[test]
    fn a_text_cache_matches_tagged_and_native_enum_dimensions() {
        assert_eq!(
            from_cache::<Tagged>(&ParameterValue::Text("alpha".into()), false),
            Some(Tagged::Alpha)
        );
        assert_eq!(
            from_cache::<Tagged>(&ParameterValue::Text("custom".into()), false),
            Some(Tagged::Native {
                value: "custom".into(),
            })
        );
    }
}
