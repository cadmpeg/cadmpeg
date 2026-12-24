// SPDX-License-Identifier: Apache-2.0
//! A design parameter's value in a configuration (§5.11, §5.12, §5.13), and
//! the references its expression reads.

use super::expressions::measures;
use super::records::DesignRecords;
use crate::design::configuration::{
    DesignConfiguration, ParameterCaches, ParameterOverride, Stated,
};
use crate::design::dimension::RefTarget;
use crate::design::edit::{cache_value, evaluate, Value};
use crate::design::expr::{Expression, Neutral};
use crate::design::ids::ParameterId;
use crate::design::parameter::{ParameterDefinition, ParameterValue};

/// The Boolean value of `parameter` in the configuration whose chain,
/// nearest first, is `chain`. `None` where no stated value and no in-IR
/// arithmetic decides it.
///
/// The parameter's cache there decides. Where none is stated, the expression
/// that applies there decides: that of the nearest override that states the
/// parameter, else the parameter's own.
pub(super) fn boolean_in<'a>(
    index: &DesignRecords<'a>,
    chain: &[&'a DesignConfiguration],
    parameter: &ParameterId,
) -> Option<bool> {
    if let Some(value) = cache_in(index, chain, parameter) {
        return match value {
            ParameterValue::Boolean(value) => Some(*value),
            ParameterValue::Number(_) | ParameterValue::Integer(_) | ParameterValue::Text(_) => {
                None
            }
        };
    }
    let expression = match nearest_override(chain, parameter) {
        Some(stated) => stated.expression.as_ref()?,
        None => match &index.parameters.get(parameter.as_str())?.definition {
            ParameterDefinition::Expression(expression) => expression,
            ParameterDefinition::Driven
            | ParameterDefinition::Assigned(_)
            | ParameterDefinition::Unset => return None,
        },
    };
    let Expression::Neutral(Neutral(root)) = expression else {
        return None;
    };
    // The cache of a measure is that of the base.
    if !measures(root).is_empty() {
        return None;
    }
    let value = evaluate(root, &mut |reference| match &reference.target {
        RefTarget::Parameter(target) if reference.through.is_none() => {
            let kind = index.parameters.get(target.as_str())?.kind.as_ref()?;
            cache_value(kind, cache_in(index, chain, target)?)
        }
        RefTarget::Parameter(_) | RefTarget::External { .. } => None,
    });
    match value {
        Ok(Value::Boolean(value)) => Some(value),
        _ => None,
    }
}

/// The cache of `parameter` in the configuration whose chain, nearest first,
/// is `chain` ([`ParameterCaches`]). `None` where no cache is stated there. An
/// empty chain is the base.
pub(super) fn cache_in<'a>(
    index: &DesignRecords<'a>,
    chain: &[&'a DesignConfiguration],
    parameter: &ParameterId,
) -> Option<&'a ParameterValue> {
    ParameterCaches::new(
        Stated::of(chain),
        &|target| nearest_override(chain, target),
        &|target| index.parameters.get(target.as_str()).copied(),
        &|program| {
            index
                .ir
                .design
                .programs
                .iter()
                .find(|candidate| &candidate.id == program)
        },
    )
    .of(index.parameters.get(parameter.as_str())?)
}

fn nearest_override<'a>(
    chain: &[&'a DesignConfiguration],
    parameter: &ParameterId,
) -> Option<&'a ParameterOverride> {
    chain
        .iter()
        .find_map(|level| level.overrides.parameters.get(parameter))
}
