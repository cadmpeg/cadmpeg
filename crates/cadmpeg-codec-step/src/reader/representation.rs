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

/// The one item of representation `representation` and its record: every
/// member of its item set references that record.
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

pub(super) fn is_representation_name(name: &str) -> bool {
    name == "REPRESENTATION"
        || name.ends_with("_REPRESENTATION")
        || name == "SHAPE_REPRESENTATION_WITH_PARAMETERS"
        || name == "TESSELLATED_SHAPE_REPRESENTATION_WITH_ACCURACY_PARAMETERS"
}

/// The representations that a `SHAPE_REPRESENTATION_RELATIONSHIP` with no
/// transformation relates to each, in either direction.
pub(super) fn related(exchange: &Exchange) -> BTreeMap<u64, BTreeSet<u64>> {
    let mut related = BTreeMap::<u64, BTreeSet<u64>>::new();
    for record in exchange.records().values() {
        if record
            .partial("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
            .is_some()
        {
            continue;
        }
        let Some(relationship) = record.partial("SHAPE_REPRESENTATION_RELATIONSHIP") else {
            continue;
        };
        let base = record
            .partial("REPRESENTATION_RELATIONSHIP")
            .unwrap_or(relationship);
        let mut ends = relationship
            .parameters
            .iter()
            .chain(&base.parameters)
            .filter_map(ValueExt::reference);
        if let (Some(left), Some(right)) = (ends.next(), ends.next()) {
            related.entry(left).or_default().insert(right);
            related.entry(right).or_default().insert(left);
        }
    }
    related
}

/// The representation and every one that `related` joins to it.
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

#[cfg(test)]
mod tests {
    use super::{items, parameters};
    use crate::parse::Value;

    #[test]
    fn shape_representation_with_parameters_uses_inherited_attributes() {
        let source = b"ISO-10303-21;HEADER;FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=SHAPE_REPRESENTATION_WITH_PARAMETERS('datum target',(#2,#3),#4);#2=ITEM();#3=ITEM();#4=ITEM();ENDSEC;END-ISO-10303-21;";
        let (exchange, _) =
            crate::test_support::with_service_context(source, crate::parse::parse_inner)
                .expect("representation attributes");
        let record = &exchange.records()[&1];

        assert_eq!(
            parameters(record),
            Some(
                [
                    Value::String(b"datum target".to_vec().into()),
                    Value::List(vec![Value::Reference(2), Value::Reference(3)].into()),
                    Value::Reference(4),
                ]
                .as_slice()
            )
        );
        assert_eq!(
            items(record).map(Iterator::collect::<Vec<_>>),
            Some(vec![2, 3])
        );
    }
}
