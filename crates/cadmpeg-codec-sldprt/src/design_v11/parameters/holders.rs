// SPDX-License-Identifier: Apache-2.0
//! The sketch that holds a dimension object of `Contents/Config-N`.
//!
//! The document numbers its objects in one sequence. A sketch takes its
//! number before its dimensions, and the next feature after them, so the
//! number of a dimension lies between those of its sketch and of the next
//! record. A dimension added later takes a number after another record, and
//! that record does not have it.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::scalar::FiniteReal;

use super::{Decoded, NamedScalar};
use crate::records::{
    ArchiveParameterClass, Feature, FeatureHistory, FeatureInputLane, FeatureInputScalarRole,
};
use crate::resolved_features::assembly::is_supplemental_config_lane;
use crate::resolved_features::parameter_classes::{StatedParameter, Statement};
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::scalars::FeatureObjects;

impl<'a> Decoded<'a> {
    /// Gives each sketch of `histories` the scalars of the `Config-N` lanes
    /// of `lanes` that it holds and that no earlier reading gave a feature,
    /// under the names for which it holds none.
    pub(in crate::design_v11) fn hold_companion_dimensions(
        &mut self,
        histories: &'a [FeatureHistory],
        lanes: &'a [FeatureInputLane],
    ) {
        let holders = Holders::new(histories);
        let mut held = HashMap::<_, Vec<_>>::new();
        for lane in lanes
            .iter()
            .filter(|lane| is_supplemental_config_lane(lane))
        {
            let names = lane
                .names
                .iter()
                .map(|name| (name.id.as_str(), name.value.as_str()))
                .collect::<HashMap<_, _>>();
            let borne = borne_once(lane.scalars.iter().filter_map(|scalar| scalar.object_id));
            for scalar in lane
                .scalars
                .iter()
                .filter(|scalar| scalar.feature_ref.is_none())
            {
                let Some(&name) = names.get(scalar.name.as_str()) else {
                    continue;
                };
                let Some(sketch) = scalar
                    .object_id
                    .filter(|object| borne.contains(object))
                    .and_then(|object| holders.of(object, name))
                else {
                    continue;
                };
                held.entry((sketch, name)).or_default().push(NamedScalar {
                    stated: self.stated.get(scalar.id.as_str()).copied(),
                    driving: scalar.role == FeatureInputScalarRole::Driving,
                    value: scalar.value.map(FiniteReal::get),
                    class: scalar.archive_class,
                });
            }
        }
        for (dimension, scalars) in held {
            if let Entry::Vacant(entry) = self.named.entry(dimension) {
                entry.insert(scalars);
                self.numbered.insert(dimension);
            }
        }
    }

    /// Gives the dimensions of `histories` whose feature holds no scalar
    /// under their name the lengths that the display dimensions of the
    /// feature's object show. A feature that shows a dimension of another
    /// class gives none: the number of the dimension can be the value of that
    /// one.
    pub(in crate::design_v11) fn hold_displayed_dimensions(
        &mut self,
        histories: &'a [FeatureHistory],
        lanes: &[FeatureInputLane],
        exact: &ExactProfiles,
    ) {
        for lane in lanes {
            let objects = FeatureObjects::new(histories, lane);
            for record in histories.iter().flat_map(|history| &history.features) {
                let mut missing = record
                    .parameters
                    .keys()
                    .map(|name| (record.id.as_str(), name.as_str()))
                    .filter(|dimension| !self.named.contains_key(dimension))
                    .peekable();
                if missing.peek().is_none() {
                    continue;
                }
                let lengths = objects
                    .span(record)
                    .and_then(|span| exact.displayed_lengths(&lane.id, &span))
                    .unwrap_or_default();
                if lengths.is_empty() {
                    continue;
                }
                let scalars = lengths.iter().map(|&length| NamedScalar {
                    stated: Some(Statement::Parameter(StatedParameter::Length(length))),
                    driving: false,
                    value: Some(length),
                    class: Some(ArchiveParameterClass::Length),
                });
                let scalars = scalars.collect::<Vec<_>>();
                for dimension in missing.collect::<Vec<_>>() {
                    self.named.insert(dimension, scalars.clone());
                    self.shown.insert(dimension);
                }
            }
        }
    }
}

/// The object numbers of `numbers` that one object holds: a number that
/// several objects hold names none of them.
fn borne_once(numbers: impl Iterator<Item = u32>) -> HashSet<u32> {
    let (mut once, mut again) = (HashSet::new(), HashSet::new());
    for number in numbers {
        if !once.insert(number) {
            again.insert(number);
        }
    }
    once.retain(|number| !again.contains(number));
    once
}

/// The history records in the order of their object numbers.
struct Holders<'a>(Vec<(u32, &'a Feature)>);

impl<'a> Holders<'a> {
    fn new(histories: &'a [FeatureHistory]) -> Self {
        let mut records = histories
            .iter()
            .flat_map(|history| &history.features)
            .filter_map(|record| Some((record.source_value()?, record)))
            .collect::<Vec<_>>();
        records.sort_by_key(|&(number, _)| number);
        Self(records)
    }

    /// The sketch record that holds the dimension object `object` named
    /// `name`: the one record with the greatest object number below it, where
    /// it is a sketch that shows a dimension of that name.
    fn of(&self, object: u32, name: &str) -> Option<&'a str> {
        let after = self.0.partition_point(|&(number, _)| number < object);
        let mut before = self.0[..after].iter().rev();
        let &(number, record) = before.next()?;
        if self.0.get(after).is_some_and(|&(next, _)| next == object)
            || before.next().is_some_and(|&(other, _)| other == number)
        {
            return None;
        }
        (record.xml_tag == "Sketch" && record.parameters.keys().any(|key| key.as_str() == name))
            .then_some(record.id.as_str())
    }
}

#[cfg(test)]
mod tests;
