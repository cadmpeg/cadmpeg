// SPDX-License-Identifier: Apache-2.0
//! Configuration-local parameter expressions and stored samples.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::text::NamedCount;
use cadmpeg_core::graph::dependency_order;
use cadmpeg_ir::design::configuration::ParameterOverride;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, kind_value};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;

use super::Configurations;
use crate::design_read::parameters::ParameterValue as Stated;
use crate::design_read::ConfigurationValues;
use crate::design_v11::equations;
use crate::design_v11::parameters::{literal_like, same_value, stored_literal, typed_cache};
use crate::history::configuration::ConfigurationSamples;
use crate::loss::SldprtLossCode;

type Tree<'a> = Cow<'a, Node<ParameterRef>>;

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
    let graph = Graph::new(parameters, length_unit);
    let base_values = samples
        .get(&active)
        .filter(|observed| !observed.is_empty())
        .map(|observed| {
            let mut values = vec![None; parameters.len()];
            for &position in &graph.ordered {
                values[position] = sample(&parameters[position], base, observed);
            }
            values
        });

    // Evaluation is used only to compare configuration samples; it is never
    // installed as a source-stored base cache.
    let base_evaluated = samples.get(&active).map(|observed| {
        let mut values = vec![None; parameters.len()];
        for &position in &graph.ordered {
            values[position] = sample(&parameters[position], base, observed)
                .or_else(|| graph.inherited(position, &values));
        }
        values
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
        let mut effective = vec![None; parameters.len()];
        let mut unread = Vec::new();
        for (position, ordered) in graph
            .ordered
            .iter()
            .map(|&position| (position, true))
            .chain(graph.cyclic.iter().map(|&position| (position, false)))
        {
            let parameter = &parameters[position];
            let inherited = ordered
                .then(|| graph.inherited(position, &effective))
                .flatten();
            let Some(value) = sample(parameter, state, observed) else {
                if observed.contains(&parameter.id) && !repeats_base(position, inherited.as_ref()) {
                    unread.push(&parameter.id);
                }
                effective[position] = inherited;
                continue;
            };
            if inherited
                .as_ref()
                .is_some_and(|base| same_value(base, &value))
            {
                effective[position] = inherited;
                continue;
            }
            let ParameterDefinition::Expression(expression) = &parameter.definition else {
                effective[position] = inherited;
                unread.push(&parameter.id);
                continue;
            };
            let expression = inherited.and_then(|_| {
                literal_like(expression, &value)
                    .or_else(|| stored_literal(parameter.kind.as_ref()?, &value, length_unit))
                    .map(|node| Expression::Neutral(Neutral(node)))
            });
            if expression.is_none() {
                unread.push(&parameter.id);
            }
            effective[position] = Some(value.clone());
            record.overrides.parameters.insert(
                parameter.id.clone(),
                ParameterOverride {
                    expression,
                    value: Some(value),
                },
            );
        }
        for (id, value) in state {
            let Some(&position) = graph.by_id.get(id) else {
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

    drop(graph);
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

struct Graph<'a> {
    parameters: &'a [DesignParameter],
    by_id: HashMap<&'a ParameterId, usize>,
    trees: Vec<Option<Tree<'a>>>,
    ordered: Vec<usize>,
    cyclic: Vec<usize>,
}

impl<'a> Graph<'a> {
    fn new(parameters: &'a [DesignParameter], length_unit: Option<UnitSymbol>) -> Self {
        let by_id = parameters
            .iter()
            .enumerate()
            .map(|(position, parameter)| (&parameter.id, position))
            .collect::<HashMap<_, _>>();
        let trees = parameters
            .iter()
            .map(|parameter| match &parameter.definition {
                ParameterDefinition::Expression(Expression::Neutral(Neutral(node))) => {
                    Some(Cow::Borrowed(node))
                }
                ParameterDefinition::Expression(Expression::Source {
                    dialect: ExpressionDialect::SolidWorks,
                    tokens,
                    ..
                }) => {
                    let kind = parameter.kind.as_ref();
                    equations::source_tree(tokens, parameters, kind, length_unit, &by_id)
                        .map(Cow::Owned)
                }
                _ => None,
            })
            .collect::<Vec<_>>();

        let reads = |position: usize| {
            let node = trees[position].as_deref();
            node.into_iter()
                .flat_map(Node::references)
                .filter_map(|reference| by_id.get(local(reference)?).copied())
        };
        let ordered = dependency_order(parameters.len(), reads, |position| position);
        let mut placed = vec![false; parameters.len()];
        for &position in &ordered {
            placed[position] = true;
        }
        let cyclic = (0..parameters.len())
            .filter(|&position| !placed[position])
            .collect();
        Self {
            parameters,
            by_id,
            trees,
            ordered,
            cyclic,
        }
    }

    fn inherited(
        &self,
        position: usize,
        effective: &[Option<ParameterValue>],
    ) -> Option<ParameterValue> {
        let parameter = &self.parameters[position];
        if matches!(parameter.definition, ParameterDefinition::Driven) {
            return parameter.value.clone();
        }
        let result = evaluate(self.trees[position].as_deref()?, &mut |reference| {
            let &position = self.by_id.get(local(reference)?)?;
            cache_value(
                self.parameters[position].kind.as_ref()?,
                effective[position].as_ref()?,
            )
        })
        .ok()?;
        kind_value(parameter.kind.as_ref()?, result).ok()
    }
}

fn local(reference: &ParameterRef) -> Option<&ParameterId> {
    match reference {
        ParameterRef {
            target: RefTarget::Parameter(id),
            through: None,
        } => Some(id),
        _ => None,
    }
}
