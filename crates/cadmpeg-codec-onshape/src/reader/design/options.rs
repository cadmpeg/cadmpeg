// SPDX-License-Identifier: Apache-2.0
//! Stored parameters that no typed field states, as native options (§6, Rule
//! N case (a)).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{BlankText, NativeOption, NativeOptions};
use cadmpeg_ir::scalar::FiniteReal;
use serde_json::Value;

use super::operation::picks;

/// The native options of the stored parameters `rows`. Parameters that repeat
/// an id are one list, in stored order.
pub(super) fn stored<'a>(rows: impl IntoIterator<Item = &'a Value>) -> NativeOptions {
    let mut values = BTreeMap::<&str, Vec<NativeOption>>::new();
    for row in rows {
        let Some(key) = row.get("parameterId").and_then(Value::as_str) else {
            continue;
        };
        if let Some(value) = value(row) {
            values.entry(key).or_default().push(value);
        }
    }
    values
        .into_iter()
        .filter_map(|(key, values)| Some((name(key)?, list(values)?)))
        .collect()
}

fn name(key: &str) -> Option<CodecName> {
    CodecName::new(
        &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
        key,
    )
}

/// The one value of `values`, or their list.
fn list(mut values: Vec<NativeOption>) -> Option<NativeOption> {
    match values.len() {
        0 => None,
        1 => values.pop(),
        _ => Some(NativeOption::List(values)),
    }
}

fn text(value: &str) -> Option<NativeOption> {
    NonBlankString::new(value)
        .map(|text| NativeOption::Text(Dimension::Literal(text)))
        .or_else(|| BlankText::new(value.to_owned()).map(NativeOption::Blank))
}

fn value(row: &Value) -> Option<NativeOption> {
    if let Some(queries) = row.get("queries").and_then(Value::as_array) {
        return list(queries.iter().filter_map(query).collect());
    }
    if let Some(items) = row.get("items").and_then(Value::as_array) {
        return list(
            items
                .iter()
                .filter_map(|item| {
                    list(
                        item.get("parameters")?
                            .as_array()?
                            .iter()
                            .filter_map(value)
                            .collect(),
                    )
                })
                .collect(),
        );
    }
    if let Some(expression) = row
        .get("expression")
        .and_then(Value::as_str)
        .filter(|expression| !expression.trim().is_empty())
    {
        return text(expression);
    }
    match row.get("value")? {
        Value::Bool(flag) => Some(NativeOption::Bool(Dimension::Literal(*flag))),
        Value::String(value) => text(value),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => Some(NativeOption::Integer(Dimension::Literal(integer))),
            None => number
                .as_f64()
                .and_then(FiniteReal::new)
                .map(|real| NativeOption::Real(Dimension::Literal(real))),
        },
        _ => None,
    }
}

/// The ids the query `query` stores, or else its text, or else the feature it
/// names.
fn query(query: &Value) -> Option<NativeOption> {
    let ids: Vec<_> = query
        .get("deterministicIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let named = (!ids.is_empty())
        .then(|| picks::named_ids(ids).ok())
        .flatten()
        .map(NativeOption::OrderedSelection);
    let stated = |key| {
        query
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    named.or_else(|| text(stated("queryString").or_else(|| stated("featureId"))?))
}
