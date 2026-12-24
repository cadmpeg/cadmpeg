// SPDX-License-Identifier: Apache-2.0
//! Datum references that a tolerance lists without a `DATUM_SYSTEM`.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_ir::pmi::DatumReference;

use super::annotations::Annotations;
use super::aspects::Aspects;
use super::{introduced, pmi_id};
use crate::parse::{Exchange, RawRecord, Value};
use crate::pmi_words;
use crate::reader::ValueExt;

/// The references that the set `listed` of `DATUM_REFERENCE` instances states,
/// in order of precedence, and those instances. `None` when an instance does
/// not read, or when two have one precedence, which ISO 10303-47 gives no
/// meaning.
pub(super) fn listed(
    listed: &Value,
    exchange: &Exchange,
    annotations: &Annotations,
    aspects: &Aspects<'_>,
) -> Option<(Vec<DatumReference>, Vec<u64>)> {
    let mut compartments = BTreeMap::new();
    let mut records = Vec::new();
    for value in listed.list()? {
        let id = value.reference()?;
        let record = exchange.records().get(id)?;
        let precedence = attribute(record, 0)?.integer()?;
        let precedence = NonZeroU32::new(u32::try_from(precedence).ok()?)?;
        let words = match introduced(record, "REFERENCED_MODIFIED_DATUM", 2, 0) {
            Some(word) => pmi_words::limit_condition(word.enumeration()?)?,
            None => &[],
        };
        let modifiers = words.iter().copied().filter_map(pmi_words::datum_modifier);
        let modifiers = modifiers.collect::<Vec<_>>();
        let datum = attribute(record, 1)?.reference()?;
        let datums = aspects
            .members_of_common_datum(datum)
            .unwrap_or_else(|| vec![datum]);
        let references = datums
            .into_iter()
            .map(|datum| {
                annotations.get(datum).map(|_| DatumReference {
                    datum: pmi_id(datum),
                    precedence,
                    modifiers: modifiers.clone(),
                })
            })
            .collect::<Option<Vec<_>>>()
            .filter(|references| !references.is_empty())?;
        if compartments.insert(precedence, references).is_some() {
            return None;
        }
        records.push(id);
    }
    let references = compartments.into_values().flatten().collect::<Vec<_>>();
    (!references.is_empty()).then_some((references, records))
}

/// The attribute that `DATUM_REFERENCE` introduces at `index`.
fn attribute(record: &RawRecord, index: usize) -> Option<&Value> {
    ["DATUM_REFERENCE", "REFERENCED_MODIFIED_DATUM"]
        .into_iter()
        .find_map(|entity| introduced(record, entity, 0, index))
}
