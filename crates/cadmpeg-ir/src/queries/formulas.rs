// SPDX-License-Identifier: Apache-2.0
//! The values of parameters' expression trees where some of the parameters
//! have other values than their own, such as in a configuration (§5.11).

use std::borrow::Cow;
use std::collections::HashMap;

use cadmpeg_core::graph::{cycles, dependency_order};

use super::resolve::ParameterRecords;
use crate::design::configuration::{Overrides, ParameterCaches, ParameterLookup, Stated};
use crate::design::dimension::ParameterRef;
use crate::design::expr::Node;
use crate::design::expr_eval::{cache_value, evaluate, kind_value};
use crate::design::ids::ParameterId;
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::program::ParameterProgram;

#[cfg(test)]
mod tests;

/// The expression trees of parameters, in an order that evaluates each tree
/// after the trees of the parameters it reads.
pub struct Formulas<'a> {
    parameters: Vec<&'a DesignParameter>,
    places: HashMap<&'a ParameterId, usize>,
    /// `None` for a parameter with no tree and for one whose tree reads the
    /// parameter itself, directly or through others.
    trees: Vec<Option<Cow<'a, Node<ParameterRef>>>>,
    order: Vec<usize>,
}

impl<'a> Formulas<'a> {
    /// The trees that `tree` gives for `parameters`. `tree` also gets the
    /// place of each parameter among them.
    pub fn new(
        parameters: impl IntoIterator<Item = &'a DesignParameter>,
        tree: impl Fn(
            &'a DesignParameter,
            &HashMap<&'a ParameterId, usize>,
        ) -> Option<Cow<'a, Node<ParameterRef>>>,
    ) -> Self {
        let parameters: Vec<_> = parameters.into_iter().collect();
        let mut places = HashMap::with_capacity(parameters.len());
        for (place, parameter) in parameters.iter().enumerate() {
            places.entry(&parameter.id).or_insert(place);
        }
        let mut trees: Vec<_> = parameters
            .iter()
            .map(|parameter| tree(parameter, &places))
            .collect();
        let reads: Vec<Vec<usize>> = trees
            .iter()
            .map(|tree| {
                tree.iter()
                    .flat_map(|tree| tree.references())
                    .filter_map(|reference| places.get(reference.local()?).copied())
                    .collect()
            })
            .collect();
        for place in cycles(trees.len(), |place| reads[place].iter().copied()).members() {
            trees[place] = None;
        }
        let order = dependency_order(
            trees.len(),
            |place| {
                let reads = trees[place].as_ref().map(|_| reads[place].iter().copied());
                reads.into_iter().flatten()
            },
            |place| place,
        );
        Self {
            parameters,
            places,
            trees,
            order,
        }
    }

    /// The place of the parameter `id`.
    #[must_use]
    pub fn place(&self, id: &ParameterId) -> Option<usize> {
        self.places.get(id).copied()
    }

    /// The value of each parameter by its place. `value` gives it from the
    /// place and the value of the parameter's tree, in which each parameter
    /// has the value that `value` gave before. The tree has a value where it
    /// evaluates to one of the parameter's kind, and none where it reads the
    /// parameter itself or one through an occurrence.
    pub fn settle(
        &self,
        mut value: impl FnMut(usize, Option<ParameterValue>) -> Option<ParameterValue>,
    ) -> Vec<Option<ParameterValue>> {
        let mut values = vec![None; self.parameters.len()];
        for &place in &self.order {
            let evaluated = self.evaluated(place, &values);
            values[place] = value(place, evaluated);
        }
        values
    }

    fn evaluated(&self, place: usize, values: &[Option<ParameterValue>]) -> Option<ParameterValue> {
        let found = evaluate(self.trees[place].as_deref()?, &mut |reference| {
            let read = self.place(reference.local()?)?;
            cache_value(self.parameters[read].kind.as_ref()?, values[read].as_ref()?)
        });
        kind_value(self.parameters[place].kind.as_ref()?, found.ok()?).ok()
    }
}

impl Overrides {
    /// The cache of each parameter of `parameters` that has one where these
    /// overrides alone apply (§5.13): the value of the parameter's override,
    /// else the parameter's own value where nothing it rests on can differ.
    #[must_use]
    pub fn parameter_caches<'a>(
        &'a self,
        parameters: &'a [DesignParameter],
        programs: &'a [ParameterProgram],
    ) -> HashMap<&'a ParameterId, &'a ParameterValue> {
        let records = ParameterRecords::new(parameters, programs);
        let stated = Stated {
            anything: *self != Self::default(),
            occurrences: !self.occurrences.is_empty(),
        };
        let stating = |id: &ParameterId| self.parameters.get(id);
        let parameter = |id: &ParameterId| records.parameter(id);
        let program = |id: &_| records.program(id);
        let mut caches = ParameterCaches::new(stated, &stating, &parameter, &program);
        parameters
            .iter()
            .filter_map(|record| Some((&record.id, caches.of(record)?)))
            .collect()
    }
}
