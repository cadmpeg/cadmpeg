// SPDX-License-Identifier: Apache-2.0
//! Stored parameters that no typed field states, as native options (§6, Rule
//! N case (a)).

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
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

/// The ids of the parameters `rows` that hold a value which [`stored`] cannot
/// state, in stored order.
pub(super) fn unstated<'a>(rows: impl IntoIterator<Item = &'a Value>) -> Vec<&'a str> {
    let mut keys = Vec::new();
    for row in rows {
        let Some(key) = row.get("parameterId").and_then(Value::as_str) else {
            continue;
        };
        let lost = drops(row) || (name(key).is_none() && value(row).is_some());
        if lost && !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// Whether `row` holds a value, or a part of one, that [`value`] leaves out.
fn drops(row: &Value) -> bool {
    if let Some(queries) = row.get("queries").and_then(Value::as_array) {
        return queries.iter().any(|row| {
            let ids = row.get("deterministicIds").and_then(Value::as_array);
            query(row).is_none() && ids.is_some_and(|ids| !ids.is_empty())
        });
    }
    if let Some(items) = row.get("items").and_then(Value::as_array) {
        return items
            .iter()
            .filter_map(|item| item.get("parameters")?.as_array())
            .flatten()
            .any(drops);
    }
    value(row).is_none() && row.get("value").is_some_and(|value| !value.is_null())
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
        return Some(NativeOption::text(expression));
    }
    match row.get("value")? {
        Value::Bool(flag) => Some(NativeOption::Bool(Dimension::Literal(*flag))),
        Value::String(value) => Some(NativeOption::text(value.as_str())),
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
    named.or_else(|| {
        stated("queryString")
            .or_else(|| stated("featureId"))
            .map(NativeOption::text)
    })
}
