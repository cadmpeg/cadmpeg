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

use super::repeats::Shown;
use super::{one_text, Decoded, NamedScalar};
use crate::design_read::nodes::Node;
use crate::design_read::relations::RowDimension;
use crate::records::{
    ArchiveParameterClass, Feature, FeatureHistory, FeatureInputLane, FeatureInputScalarRole,
    HistoryFeatures,
};
use crate::resolved_features::assembly::is_supplemental_config_lane;
use crate::resolved_features::parameter_classes::{dimension_kind, StatedParameter, Statement};
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::scalars::FeatureObjects;

/// The revolutions without a wall. Their own dimensions are angles.
const TURNED_CLASSES: [&str; 3] = ["moRevolution_c", "moRevCut_c", "moRevolvRefSurf_c"];

/// Whether a length `name` in the object of `record` is that of a sketch in the object, which a
/// revolution shows about its axis.
fn turns_sketch_length(
    histories: &[FeatureHistory],
    exact: &ExactProfiles,
    lane: &str,
    record: &Feature,
    name: &str,
) -> bool {
    let class = record.input_class.as_deref();
    let (Some(number), Some(own)) = (record.source_value(), record.parameters.get(name)) else {
        return false;
    };
    let children = exact.children(lane, number);
    let mut records = histories.iter().flat_map(|history| &history.features);
    class.is_some_and(|class| TURNED_CLASSES.contains(&class))
        && records.any(|sketch| {
            let child = sketch.source_value();
            let shown = sketch.parameters.get(name);
            child.is_some_and(|child| children.contains(&child))
                && shown.is_some_and(|shown| one_text(own, shown))
        })
}

impl<'a> Decoded<'a> {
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
            let names = crate::resolved_features::scalars::name_values(lane);
            let borne = cadmpeg_core::decode::unique_keys(
                lane.scalars.iter().filter_map(|scalar| scalar.object_id),
            );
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

    /// Notes what the object of each dimension of a sketch stores, for the sketch of a node.
    pub(in crate::design_v11) fn hold_sketch_dimensions(
        &mut self,
        nodes: &'a [Node],
        dimensions: &'a [RowDimension],
    ) {
        let sketches = nodes.iter().filter_map(|node| {
            let (sketch, _) = node.owned_sketch()?;
            Some((sketch, node.native_ref.as_str()))
        });
        let sketches = cadmpeg_core::decode::unique_index(sketches);
        for dimension in dimensions {
            let (Some(Some(record)), Some(value)) =
                (sketches.get(&dimension.sketch), dimension.value)
            else {
                continue;
            };
            let stored = match dimension_kind(&dimension.class) {
                Some(ArchiveParameterClass::Length) => StatedParameter::Length(value),
                Some(ArchiveParameterClass::Angle) => StatedParameter::Angle(value),
                _ => continue,
            };
            let named = (*record, dimension.name.as_str());
            self.sketched.entry(named).or_default().push(stored);
        }
    }

    /// Gives a dimension that no scalar of its lane states the length of the
    /// parameter of its name in `Contents/Config-N`, where the dimension is the
    /// only one of its name with no scalar that repeats no other one.
    pub(in crate::design_v11) fn hold_loose_parameters(
        &mut self,
        histories: &'a [FeatureHistory],
        exact: &ExactProfiles,
    ) {
        let stated = histories.iter().flat_map(|history| &history.features);
        let stated = stated.flat_map(|record| {
            let dimensions = record.parameters.iter();
            dimensions.map(|(name, text)| ((record.id.as_str(), name.as_str()), text.as_str()))
        });
        let stated = stated.collect::<Vec<_>>();
        // A dimension that repeats one with a scalar takes the value of that one.
        let held = stated.iter();
        let held = held.filter(|(dimension, _)| self.named.contains_key(dimension));
        let held = held.map(|((_, name), text)| (*name, *text));
        let held = held.collect::<HashSet<_>>();
        let mut missing = HashMap::new();
        for (dimension, text) in stated {
            if !held.contains(&(dimension.1, text)) {
                cadmpeg_core::decode::insert_unique(&mut missing, dimension.1, dimension);
            }
        }
        for (name, dimension) in missing {
            let Some(dimension) = dimension else {
                continue;
            };
            let lengths = exact.loose_lengths(name);
            if lengths.is_empty() {
                continue;
            }
            let scalars = lengths.iter().map(|&length| NamedScalar {
                stated: Some(Statement::Parameter(StatedParameter::Length(length))),
                driving: false,
                value: Some(length),
                class: Some(ArchiveParameterClass::Length),
            });
            self.named.insert(dimension, scalars.collect());
            self.loose.insert(dimension);
        }
    }

    /// Notes, for a dimension with a name of its own that its feature holds no scalar under, the
    /// scalars of that name. They count only where nothing else gives a value. A number, as in `D1`, is no such name. A dimension that one of the
    /// records in `shown` states too takes the value of that one instead.
    pub(in crate::design_v11) fn hold_dimensions_by_name(
        &mut self,
        histories: &'a [FeatureHistory],
        lanes: &[FeatureInputLane],
        shown: &Shown<'_>,
    ) {
        let records = HistoryFeatures::new(histories);
        let mut missing = HashMap::<_, Vec<_>>::new();
        for record in histories.iter().flat_map(|history| &history.features) {
            let dimensions = record.parameters.iter();
            for (key, text) in dimensions.filter(|(key, _)| !is_numbered(key.as_str())) {
                let dimension = (record.id.as_str(), key.as_str());
                let sources = shown.records.get(record.id.as_str()).into_iter().flatten();
                let mut sources = sources.filter_map(|source| records.get(source));
                let repeated = sources.any(|source| {
                    let shown = source.parameters.get(key);
                    shown.is_some_and(|shown| one_text(shown, text))
                });
                if !repeated && !self.named.contains_key(&dimension) {
                    missing.entry(key.as_str()).or_default().push(dimension);
                }
            }
        }
        let mut held = HashMap::<_, Vec<_>>::new();
        for lane in lanes {
            let names = crate::resolved_features::scalars::name_values(lane);
            for scalar in &lane.scalars {
                let name = names.get(scalar.name.as_str());
                let Some((&name, _)) = name.and_then(|name| missing.get_key_value(name)) else {
                    continue;
                };
                held.entry(name).or_default().push(NamedScalar {
                    stated: self.stated.get(scalar.id.as_str()).copied(),
                    driving: false,
                    value: scalar.value.map(FiniteReal::get),
                    class: scalar.archive_class,
                });
            }
        }
        for (name, scalars) in held {
            for &dimension in missing.get(name).into_iter().flatten() {
                self.by_name.insert(dimension, scalars.clone());
            }
        }
    }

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

    /// Gives a feature the dimensions that its object writes after the object of a feature that
    /// stands in place in it. Such a dimension follows the name of the inner feature.
    pub(in crate::design_v11) fn hold_dimensions_after_nested(
        &mut self,
        histories: &'a [FeatureHistory],
        lanes: &'a [FeatureInputLane],
        exact: &ExactProfiles,
    ) {
        let mut held = HashMap::<_, Vec<_>>::new();
        for lane in lanes {
            let objects = FeatureObjects::new(histories, lane);
            let names = crate::resolved_features::scalars::name_values(lane);
            for scalar in &lane.scalars {
                let (Some(&name), Ok(at)) = (
                    names.get(scalar.name.as_str()),
                    usize::try_from(scalar.offset),
                ) else {
                    continue;
                };
                let Some(&(start, last)) = objects.before(at).last() else {
                    continue;
                };
                let record = if let Some(holder) = exact.holder_after_nested(&lane.id, start, at) {
                    let mut earlier = objects.before(start).iter().rev();
                    earlier.find(|(_, record)| record.source_value() == Some(holder))
                } else {
                    // The history can lack the inner feature.
                    let own = last.source_value();
                    own.filter(|own| exact.nests_before(&lane.id, *own, start..at))
                        .and_then(|_| objects.before(at).last())
                };
                let Some((_, record)) = record else {
                    continue;
                };
                let stated = self.stated.get(scalar.id.as_str()).copied();
                let length = stated.and_then(Statement::parameter);
                if matches!(length, Some(StatedParameter::Length(_)))
                    && turns_sketch_length(histories, exact, &lane.id, record, name)
                {
                    continue;
                }
                held.entry((record.id.as_str(), name))
                    .or_default()
                    .push(NamedScalar {
                        stated,
                        driving: scalar.role == FeatureInputScalarRole::Driving,
                        value: scalar.value.map(FiniteReal::get),
                        class: scalar.archive_class,
                    });
            }
        }
        for (dimension, scalars) in held {
            self.named.entry(dimension).or_insert(scalars);
        }
    }
}

/// Whether `name` is the letter `D` and a number, which the application gives to dimensions.
fn is_numbered(name: &str) -> bool {
    let number = name.strip_prefix('D');
    number.is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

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
