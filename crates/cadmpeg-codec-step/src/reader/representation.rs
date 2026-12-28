// SPDX-License-Identifier: Apache-2.0
//! Shared access to inherited `REPRESENTATION` attributes.

use std::collections::{BTreeMap, BTreeSet};

use super::{RecordExt, ValueExt};
use crate::parse::{Exchange, RawRecord, Value};

pub(super) fn parameters(record: &RawRecord) -> Option<&[Value]> {
    record.partials.iter().find_map(|partial| {
        (is_representation_name(&partial.name) && !partial.parameters.is_empty())
            .then_some(partial.parameters.as_slice())
    })
}

pub(super) fn items(record: &RawRecord) -> Option<impl DoubleEndedIterator<Item = u64> + '_> {
    item_values(record).map(|items| items.iter().filter_map(ValueExt::reference))
}

pub(super) fn item_values(record: &RawRecord) -> Option<&[Value]> {
    record.partials.iter().find_map(|partial| {
        if !is_representation_name(&partial.name) {
            return None;
        }
        partial.parameters.get(1).and_then(ValueExt::list)
    })
}

pub(super) fn single_item(exchange: &Exchange, representation: u64) -> Option<(u64, &RawRecord)> {
    let record = exchange.records().get(representation)?;
    let values = item_values(record)?;
    let items = values
        .iter()
        .map(ValueExt::reference)
        .collect::<Option<BTreeSet<_>>>()?;
    let [item] = items.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    Some((item, exchange.records().get(item)?))
}

/// The value of a representation item: after the name in a simple instance,
/// and in the partial `partial` or a literal partial of a complex one.
pub(super) fn item_value<'a>(
    record: &'a RawRecord,
    partial: &str,
    literals: &[&str],
) -> Option<&'a Value> {
    let own = record.partial(partial)?;
    if record.partials.len() == 1 {
        return match own.parameters.as_slice() {
            [_, value] => Some(value),
            _ => None,
        };
    }
    if let [value] = own.parameters.as_slice() {
        return Some(value);
    }
    literals.iter().find_map(
        |literal| match record.partial(literal)?.parameters.as_slice() {
            [value] => Some(value),
            _ => None,
        },
    )
}

/// The `PROPERTY_DEFINITION_REPRESENTATION`s of each property, each with the
/// representation that it names.
pub(super) fn of_properties(exchange: &Exchange) -> BTreeMap<u64, Vec<(u64, Option<u64>)>> {
    let mut relations = BTreeMap::<u64, Vec<(u64, Option<u64>)>>::new();
    for (relation, record) in exchange.entities("PROPERTY_DEFINITION_REPRESENTATION") {
        let Some(partial) = record.partial("PROPERTY_DEFINITION_REPRESENTATION") else {
            continue;
        };
        if let Some(property) = partial.parameters.first().and_then(ValueExt::reference) {
            let representation = partial.parameters.get(1).and_then(ValueExt::reference);
            let rows = relations.entry(property).or_default();
            rows.push((relation, representation));
        }
    }
    relations
}

pub(super) fn is_representation_name(name: &str) -> bool {
    name == "REPRESENTATION"
        || name.ends_with("_REPRESENTATION")
        || name == "SHAPE_REPRESENTATION_WITH_PARAMETERS"
        || name == "TESSELLATED_SHAPE_REPRESENTATION_WITH_ACCURACY_PARAMETERS"
}

pub(super) fn relationship_endpoints(record: &RawRecord) -> Option<(u64, u64)> {
    let relationship = record.partial("SHAPE_REPRESENTATION_RELATIONSHIP")?;
    let base = record.partial("REPRESENTATION_RELATIONSHIP");
    let mut ends = relationship
        .parameters
        .iter()
        .chain(base.into_iter().flat_map(|base| base.parameters.iter()))
        .filter_map(ValueExt::reference);
    Some((ends.next()?, ends.next()?))
}

pub(super) fn related(exchange: &Exchange) -> BTreeMap<u64, BTreeSet<u64>> {
    let mut related = BTreeMap::<u64, BTreeSet<u64>>::new();
    for record in exchange.records().values() {
        if record
            .partial("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
            .is_some()
        {
            continue;
        }
        if let Some((left, right)) = relationship_endpoints(record) {
            related.entry(left).or_default().insert(right);
            related.entry(right).or_default().insert(left);
        }
    }
    related
}

pub(super) fn joined(representation: u64, related: &BTreeMap<u64, BTreeSet<u64>>) -> BTreeSet<u64> {
    let mut joined = BTreeSet::from([representation]);
    let mut pending = vec![representation];
    while let Some(current) = pending.pop() {
        for &next in related.get(&current).into_iter().flatten() {
            if joined.insert(next) {
                pending.push(next);
            }
        }
    }
    joined
}
