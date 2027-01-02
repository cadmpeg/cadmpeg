// SPDX-License-Identifier: Apache-2.0
//! Configuration-local parameter expressions and stored samples.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::design::configuration::{Overrides, ParameterOverride};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::queries::formulas::Formulas;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::Configurations;
use crate::design_read::configurations::ConfigurationSamples;
use crate::design_read::parameters::ParameterValue as Stated;
use crate::design_read::ConfigurationValues;
use crate::design_v11::equations;
use crate::design_v11::parameters::{literal_like, same_value, stored_literal, typed_cache};
use crate::loss::SldprtLossCode;

pub(in crate::design_v11) fn project(
    configurations: &mut Configurations,
    decoded: &ConfigurationValues,
    samples: &ConfigurationSamples,
    parameters: &mut [DesignParameter],
    length_unit: Option<UnitSymbol>,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let none = BTreeMap::new();
    let Some(active) = configurations.active.clone() else {
        return losses;
    };
    let base = decoded.get(&active).unwrap_or(&none);
    if let Some(observed) = samples.get(&active) {
        for parameter in parameters.iter_mut() {
            let Some(value) = sample(parameter, base, observed) else {
                continue;
            };
            if parameter
                .value
                .as_ref()
                .is_some_and(|held| same_value(held, &value))
            {
                continue;
            }
            let ParameterDefinition::Expression(expression) = &mut parameter.definition else {
                continue;
            };
            let literal = literal_like(expression, &value).or_else(|| {
                if matches!(
                    expression,
                    Expression::Neutral(Neutral(Node::Boolean(_) | Node::Text(_)))
                ) {
                    stored_literal(parameter.kind.as_ref()?, &value, length_unit)
                } else {
                    None
                }
            });
            if let Some(node) = literal {
                *expression = Expression::Neutral(Neutral(node));
                parameter.value = Some(value);
            } else if matches!(expression, Expression::Source { .. }) {
                parameter.value = Some(value);
            }
        }
    }
    let formulas = formulas(parameters, length_unit);
    let base_values = samples
        .get(&active)
        .filter(|observed| !observed.is_empty())
        .map(|observed| {
            parameters
                .iter()
                .map(|parameter| sample(parameter, base, observed))
                .collect::<Vec<_>>()
        });

    let base_evaluated = samples.get(&active).map(|observed| {
        formulas.settle(|position, evaluated| {
            let parameter = &parameters[position];
            sample(parameter, base, observed)
                .or(evaluated)
                .or_else(|| driven(parameter).cloned())
        })
    });

    let empty = HashSet::new();
    for record in &mut configurations.records {
        if record.id == active {
            continue;
        }
        let state = decoded.get(&record.id).unwrap_or(&none);
        let observed = samples.get(&record.id).unwrap_or(&empty);
        if state.is_empty() && observed.is_empty() {
            continue;
        }
        let repeats_base = |position: usize, inherited: Option<&ParameterValue>| {
            let parameter = &parameters[position];
            let base_value = base_evaluated
                .as_ref()
                .and_then(|values| values[position].as_ref())
                .or(parameter.value.as_ref());
            state
                .get(&parameter.id)
                .is_some_and(|value| base.get(&parameter.id) == Some(value))
                && inherited
                    .zip(base_value)
                    .is_some_and(|(inherited, base)| same_value(inherited, base))
        };
        // Whether the expression of a parameter has a value that rests on no
        // base value of a driven parameter, which another configuration can
        // change without a sample.
        let mut determined: Vec<bool> = parameters.iter().map(|_| false).collect();
        formulas.settle(|position, evaluated| {
            determined[position] = evaluated.is_some();
            sample(&parameters[position], state, observed).or(evaluated)
        });
        let mut unread = Vec::new();
        let effective = formulas.settle(|position, evaluated| {
            let parameter = &parameters[position];
            let inherited = evaluated.or_else(|| driven(parameter).cloned());
            let Some(value) = sample(parameter, state, observed) else {
                if observed.contains(&parameter.id) && !repeats_base(position, inherited.as_ref()) {
                    unread.push(&parameter.id);
                }
                return inherited;
            };
            if inherited
                .as_ref()
                .is_some_and(|base| same_value(base, &value))
            {
                return inherited;
            }
            let expression = match &parameter.definition {
                ParameterDefinition::Expression(expression) => {
                    let stated = determined[position].then(|| {
                        literal_like(expression, &value)
                            .or_else(|| {
                                stored_literal(parameter.kind.as_ref()?, &value, length_unit)
                            })
                            .map(|node| Expression::Neutral(Neutral(node)))
                    });
                    let stated = stated.flatten();
                    if stated.is_none() {
                        unread.push(&parameter.id);
                    }
                    stated
                }
                ParameterDefinition::Driven => None,
                _ => {
                    unread.push(&parameter.id);
                    return inherited;
                }
            };
            record.overrides.parameters.insert(
                parameter.id.clone(),
                ParameterOverride {
                    expression,
                    value: Some(value.clone()),
                    ..ParameterOverride::new()
                },
            );
            Some(value)
        });
        for (id, value) in state {
            let Some(position) = formulas.place(id) else {
                if base.get(id) != Some(value) {
                    unread.push(id);
                }
                continue;
            };
            let effective = effective[position].as_ref();
            let matched = match parameters[position]
                .kind
                .as_ref()
                .and_then(|kind| typed_cache(kind, value.clone()))
            {
                Some(value) => effective.is_some_and(|effective| same_value(&value, effective)),
                None => repeats_base(position, effective),
            };
            if !matched && (observed.contains(id) || base.get(id) != Some(value)) {
                unread.push(id);
            }
        }
        unread.sort_unstable();
        unread.dedup();
        if !unread.is_empty() {
            let mut named = NamedCount::default();
            for id in &unread {
                named.push(id.as_str());
            }
            losses.push(
                SldprtLossCode::DesignConfigurationParameterUnread.note(format!(
                    "{} samples in configuration {} lack a determined expression or \
                         compatible value kind. Expression-defined parameters keep compatible \
                         samples as value caches: {named}",
                    named.count(),
                    record.id,
                )),
            );
        }
    }

    for (parameter, value) in parameters.iter_mut().zip(base_values.into_iter().flatten()) {
        if value.is_some()
            && matches!(
                parameter.definition,
                ParameterDefinition::Expression(Expression::Neutral(_))
            )
        {
            parameter.value = value;
        }
    }
    losses
}

fn sample(
    parameter: &DesignParameter,
    state: &BTreeMap<ParameterId, Stated>,
    observed: &HashSet<ParameterId>,
) -> Option<ParameterValue> {
    if !observed.contains(&parameter.id) {
        return None;
    }
    typed_cache(parameter.kind.as_ref()?, state.get(&parameter.id)?.clone())
}

/// The trees of `parameters`: their neutral expressions, and what their
/// `SolidWorks` texts state.
fn formulas(parameters: &[DesignParameter], length_unit: Option<UnitSymbol>) -> Formulas<'_> {
    Formulas::new(parameters, |parameter, places| {
        match &parameter.definition {
            ParameterDefinition::Expression(Expression::Neutral(Neutral(node))) => {
                Some(Cow::Borrowed(node))
            }
            ParameterDefinition::Expression(Expression::Source {
                dialect: ExpressionDialect::SolidWorks,
                tokens,
                ..
            }) => {
                let kind = parameter.kind.as_ref();
                equations::source_tree(tokens, parameters, kind, length_unit, places)
                    .map(Cow::Owned)
            }
            _ => None,
        }
    })
}

/// The own value of a parameter that geometry or the source drives.
fn driven(parameter: &DesignParameter) -> Option<&ParameterValue> {
    match parameter.definition {
        ParameterDefinition::Driven => parameter.value.as_ref(),
        _ => None,
    }
}

/// States the sample of each parameter whose cache in its configuration the
/// design does not give, because the parameter's own value holds in the base
/// only (cadir-v11.md §5.13).
pub(crate) fn state_samples(
    ir: &mut CadIr,
    decoded: &ConfigurationValues,
    samples: &ConfigurationSamples,
) {
    let mut stated = Vec::new();
    for (position, record) in ir.design.configurations.iter().enumerate() {
        let (Some(state), Some(observed)) = (decoded.get(&record.id), samples.get(&record.id))
        else {
            continue;
        };
        let Ok(configured) = ir.configured_parameters(&record.scope, &record.id) else {
            continue;
        };
        // A configuration that overrides nothing gets no override for a
        // parameter that has no value in the base either.
        let overrides = record.overrides != Overrides::default();
        for parameter in &ir.design.parameters {
            let held = configured.get(&parameter.id);
            if held.is_none_or(|held| held.overridden || held.value.is_some())
                || !(overrides || parameter.value.is_some())
            {
                continue;
            }
            if let Some(value) = sample(parameter, state, observed) {
                stated.push((position, parameter.id.clone(), value));
            }
        }
    }
    for (position, id, value) in stated {
        ir.design.configurations[position]
            .overrides
            .parameters
            .insert(
                id,
                ParameterOverride {
                    value: Some(value),
                    ..ParameterOverride::new()
                },
            );
    }
}
