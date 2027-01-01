// SPDX-License-Identifier: Apache-2.0
//! Shared access to inherited `REPRESENTATION` attributes.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::report::loss::LossNote;

use super::{RecordExt, ValueExt};
use crate::loss::StepLossCode;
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

pub(super) fn report_non_reference_items(id: u64, record: &RawRecord, losses: &mut Vec<LossNote>) {
    let Some(values) = item_values(record) else {
        return;
    };
    let skipped = values
        .iter()
        .filter(|value| value.reference().is_none())
        .count();
    if skipped > 0 {
        losses.push(StepLossCode::DecodeWarning.note(format!(
            "REPRESENTATION #{id} has {skipped} non-reference item entr{}",
            if skipped == 1 { "y" } else { "ies" }
        )));
    }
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

pub(super) fn single_property_representation(listed: &[(u64, Option<u64>)]) -> Option<u64> {
    let representations = listed
        .iter()
        .map(|(_, representation)| *representation)
        .collect::<BTreeSet<_>>();
    match representations.into_iter().collect::<Vec<_>>()[..] {
        [Some(representation)] => Some(representation),
        _ => None,
    }
}

pub(super) fn single_property_item<'a>(
    exchange: &'a Exchange,
    listed: &[(u64, Option<u64>)],
) -> Result<(u64, u64, &'a RawRecord), &'static str> {
    let Some(representation) = single_property_representation(listed) else {
        return Err("it has no single property definition representation");
    };
    let Some((item, record)) = single_item(exchange, representation) else {
        return Err("its representation has no single item");
    };
    Ok((representation, item, record))
}

pub(super) fn is_representation_name(name: &str) -> bool {
    name == "REPRESENTATION"
        || name.ends_with("_REPRESENTATION")
        || matches!(
            name,
            "SHAPE_REPRESENTATION_WITH_PARAMETERS"
                | "TESSELLATED_SHAPE_REPRESENTATION_WITH_ACCURACY_PARAMETERS"
                | "DRAUGHTING_MODEL"
                | "PRESENTATION_AREA"
                | "PRESENTATION_VIEW"
                | "DRAWING_SHEET_REVISION"
                | "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_AREA"
                | "MECHANICAL_DESIGN_SHADED_PRESENTATION_AREA"
        )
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

/// Builds a `SHAPE_REPRESENTATION_RELATIONSHIP` adjacency graph.
///
/// For `REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION` records, `transformed`
/// returns `Some(Some((parent, child)))` to add a directed edge, `Some(None)`
/// to omit the link, or `None` to keep the link undirected.
pub(super) fn relationship_graph(
    exchange: &Exchange,
    transformed: impl Fn(u64) -> Option<Option<(u64, u64)>>,
) -> BTreeMap<u64, BTreeSet<u64>> {
    let mut related = BTreeMap::<u64, BTreeSet<u64>>::new();
    for (&record_id, record) in exchange.records() {
        if record
            .partial("SHAPE_REPRESENTATION_RELATIONSHIP")
            .is_none()
        {
            continue;
        }
        if record
            .partial("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
            .is_some()
        {
            match transformed(record_id) {
                Some(Some((parent, child))) => {
                    related.entry(parent).or_default().insert(child);
                    continue;
                }
                Some(None) => continue,
                None => {}
            }
        }
        if let Some((left, right)) = relationship_endpoints(record) {
            related.entry(left).or_default().insert(right);
            related.entry(right).or_default().insert(left);
        }
    }
    related
}

pub(super) fn related(exchange: &Exchange) -> BTreeMap<u64, BTreeSet<u64>> {
    relationship_graph(exchange, |_| Some(None))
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

/// The representation of a definition that another representation stands for.
#[derive(Clone, Copy)]
pub(super) struct StandsFor {
    pub(super) representation: u64,
    /// Both representations have the same context instance, so their items
    /// share one coordinate space (ISO 10303-43 §4.2).
    pub(super) same_context: bool,
}

/// What each representation that `owned` does not hold stands for, where
/// untransformed shape relationships give it one path to one member of `owned`.
pub(super) fn stands_for<T>(
    exchange: &Exchange,
    owned: &BTreeMap<u64, T>,
) -> BTreeMap<u64, StandsFor> {
    let related = related(exchange);
    let context = |id: u64| {
        exchange
            .records()
            .get(id)
            .and_then(super::geometry::representation_context)
    };
    let mut visited = BTreeSet::new();
    let mut result = BTreeMap::new();
    for &start in related.keys() {
        if visited.contains(&start) {
            continue;
        }
        let group = joined(start, &related);
        visited.extend(group.iter().copied());
        let link_ends: usize = group.iter().map(|member| related[member].len()).sum();
        let is_tree = link_ends.checked_add(2) == group.len().checked_mul(2);
        let mut owners = group.iter().filter(|member| owned.contains_key(member));
        let (true, Some(&representation), None) = (is_tree, owners.next(), owners.next()) else {
            continue;
        };
        let own_context = context(representation);
        for &member in group.iter().filter(|&&member| member != representation) {
            let same_context = own_context.is_some() && context(member) == own_context;
            result.insert(
                member,
                StandsFor {
                    representation,
                    same_context,
                },
            );
        }
    }
    result
}
