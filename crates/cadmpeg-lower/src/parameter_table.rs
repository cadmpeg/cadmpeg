// SPDX-License-Identifier: Apache-2.0
//! The parameters of a design as the named table of a target file: which of
//! them the file states by its expression, which by its value, and which it
//! leaves out (docs/architecture.md, Writer boundary; docs/cadir-v11.md
//! §5.13).

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::graph::{closing_edges, dependency_order};

use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::ParameterId;

/// Why a table does not state a parameter by an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoExpression<R> {
    /// The parameter has no expression that the target can hold.
    NoForm(R),
    /// The expression reads this parameter, which the table leaves out.
    ReadsOmitted(ParameterId),
    /// The expression closes a cycle of references.
    ClosesCycle,
}

/// A parameter that a table states.
#[derive(Debug)]
pub struct ParameterRow<T, R> {
    /// The position of the parameter in the list the table is made from.
    pub index: usize,
    /// What the file states.
    pub content: T,
    /// Why the content is a value, where it is no expression.
    pub instead: Option<NoExpression<R>>,
}

/// The parameters of a design as a target file states them.
#[derive(Debug)]
pub struct ParameterTable<'a, T, R> {
    /// The stated parameters. Each stands after those its expression reads.
    pub rows: Vec<ParameterRow<T, R>>,
    /// The positions of the parameters that have neither a usable expression
    /// nor a usable value, each with why it has no expression.
    pub omitted: Vec<(usize, NoExpression<R>)>,
    places: HashMap<&'a ParameterId, usize>,
}

impl<T, R> ParameterTable<'_, T, R> {
    /// What the table states of `parameter`; `None` where it does not hold it.
    pub fn held(&self, parameter: &ParameterId) -> Option<&T> {
        let row = self.rows.get(*self.places.get(parameter)?)?;
        Some(&row.content)
    }

    /// The positions of the parameters whose expressions close a cycle.
    pub fn cycle_breaks(&self) -> impl Iterator<Item = usize> + '_ {
        let stated = self.rows.iter().filter_map(|row| match row.instead {
            Some(NoExpression::ClosesCycle) => Some(row.index),
            _ => None,
        });
        let omitted = self.omitted.iter().filter_map(|(index, reason)| {
            matches!(reason, NoExpression::ClosesCycle).then_some(*index)
        });
        stated.chain(omitted)
    }
}

/// The table of `parameters`, each with its expression. A parameter comes
/// after those its expression reads, else in list order. `form` gives the
/// target form of the expression of the parameter at a position, or why it has
/// none. `content` gives the content with that form; the table it takes holds
/// the listed parameters that the expression reads. `value` gives the content
/// by the stored value, for a parameter whose expression has no form, reads
/// one that is left out, or closes a cycle of references. A cycle is closed at
/// its first parameter that `value` gives a content, else at its first. A
/// parameter without a form reads nothing in the target, so it closes no cycle.
pub fn parameter_table<'a, F, T, R>(
    parameters: &[(&'a ParameterId, Option<&'a Expression>)],
    mut form: impl FnMut(usize, Option<&'a Expression>) -> Result<F, R>,
    mut content: impl FnMut(usize, F, &ParameterTable<'a, T, R>) -> Result<T, R>,
    value: impl Fn(usize, &NoExpression<R>) -> Option<T>,
) -> ParameterTable<'a, T, R> {
    let positions = parameters
        .iter()
        .enumerate()
        .map(|(position, (id, _))| (*id, position))
        .collect::<HashMap<_, _>>();
    let mut forms = parameters
        .iter()
        .enumerate()
        .map(|(index, (_, expression))| Some(form(index, *expression)))
        .collect::<Vec<_>>();
    let reads = parameters
        .iter()
        .zip(&forms)
        .map(|((_, expression), form)| {
            expression
                .filter(|_| matches!(form, Some(Ok(_))))
                .map(Expression::references)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|reference| positions.get(reference.local()?).copied())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let closing = closing_edges(
        parameters.len(),
        |position| reads[position].iter().copied(),
        |position| {
            let content = value(position, &NoExpression::ClosesCycle);
            (content.is_none(), position)
        },
    )
    .into_iter()
    .map(|(position, _)| position)
    .collect::<BTreeSet<_>>();
    let order = dependency_order(
        parameters.len(),
        |position| {
            let kept = if closing.contains(&position) {
                &[]
            } else {
                reads[position].as_slice()
            };
            kept.iter().copied()
        },
        |position| position,
    );
    let mut table = ParameterTable {
        rows: Vec::with_capacity(parameters.len()),
        omitted: Vec::new(),
        places: HashMap::with_capacity(parameters.len()),
    };
    for (index, form) in order
        .into_iter()
        .filter_map(|index| Some((index, forms[index].take()?)))
    {
        let absent = reads[index]
            .iter()
            .map(|&read| parameters[read].0)
            .find(|read| !table.places.contains_key(read));
        let stated = if closing.contains(&index) {
            Err(NoExpression::ClosesCycle)
        } else if let Some(read) = absent {
            Err(NoExpression::ReadsOmitted(read.clone()))
        } else {
            form.and_then(|form| content(index, form, &table))
                .map_err(NoExpression::NoForm)
        };
        let (content, instead) = match stated {
            Ok(content) => (content, None),
            Err(reason) => match value(index, &reason) {
                Some(content) => (content, Some(reason)),
                None => {
                    table.omitted.push((index, reason));
                    continue;
                }
            },
        };
        table.places.insert(parameters[index].0, table.rows.len());
        table.rows.push(ParameterRow {
            index,
            content,
            instead,
        });
    }
    table
}

#[cfg(test)]
mod tests;
