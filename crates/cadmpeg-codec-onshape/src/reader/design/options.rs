// SPDX-License-Identifier: Apache-2.0
//! Stored parameters that no typed field states, as native options (§6, Rule
//! N case (a)).

use std::collections::BTreeMap;

use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use serde_json::Value;

use super::operation::picks;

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
        .filter_map(|(key, values)| Some((name(key)?, NativeOption::of_values(values)?)))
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
    if let Some(queries) = row.get("queries").filter(|value| !value.is_null()) {
        let Some(queries) = queries.as_array() else {
            return true;
        };
        return queries.iter().any(|row| {
            let raw_ids = row.get("deterministicIds").filter(|value| !value.is_null());
            if raw_ids.is_some_and(|value| !value.is_array()) {
                return true;
            }
            let ids = raw_ids.and_then(Value::as_array);
            let empty = ids.is_some_and(Vec::is_empty);
            let bad_id = ids.is_some_and(|ids| ids.iter().any(|id| !id.is_string()));
            let has_query_field = |key| {
                row.get(key)
                    .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
            };
            bad_id
                || (query(row).is_none()
                    && (!empty || has_query_field("queryString") || has_query_field("featureId")))
        });
    }
    if let Some(items) = row.get("items").filter(|value| !value.is_null()) {
        let Some(items) = items.as_array() else {
            return true;
        };
        return items.iter().any(|item| {
            item.get("parameters")
                .and_then(Value::as_array)
                .is_none_or(|rows| rows.iter().any(drops))
        });
    }
    let bad_expression = row
        .get("expression")
        .is_some_and(|expr| !expr.is_null() && !expr.is_string());
    bad_expression
        || (value(row).is_none() && row.get("value").is_some_and(|value| !value.is_null()))
}

fn name(key: &str) -> Option<CodecName> {
    CodecName::new(
        &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
        key,
    )
}

fn value(row: &Value) -> Option<NativeOption> {
    if let Some(queries) = row.get("queries").and_then(Value::as_array) {
        return NativeOption::of_values(queries.iter().filter_map(query).collect());
    }
    if let Some(items) = row.get("items").and_then(Value::as_array) {
        return NativeOption::of_values(
            items
                .iter()
                .filter_map(|item| {
                    NativeOption::of_values(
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
    NativeOption::from_json_scalar(row.get("value")?)
}

fn query(query: &Value) -> Option<NativeOption> {
    let ids: Vec<_> = query
        .get("deterministicIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let named = (!ids.is_empty())
        .then(|| picks::native_ids(&ids, None).ok())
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

#[cfg(test)]
mod tests {
    use super::{name, stored, unstated};
    use cadmpeg_ir::design::options::NativeOption;

    #[test]
    fn an_unsigned_value_above_i64_keeps_its_decimal() {
        let row = cadmpeg_core::json!({"parameterId": "count", "value": u64::MAX});
        let options = stored([&row]);
        assert_eq!(
            options.get(&name("count").expect("name")),
            Some(&NativeOption::text("18446744073709551615"))
        );
    }

    #[test]
    fn unstated_reports_unreadable_query_and_non_array_rows() {
        let bad_query_string = cadmpeg_core::json!({
            "parameterId": "q1",
            "queries": [{"deterministicIds": [], "queryString": 42}]
        });
        let non_array_queries = cadmpeg_core::json!({
            "parameterId": "q2",
            "queries": "bad"
        });
        let non_array_items = cadmpeg_core::json!({
            "parameterId": "q3",
            "items": "bad"
        });
        let non_array_ids = cadmpeg_core::json!({
            "parameterId": "q4",
            "queries": [{"deterministicIds": 42}]
        });
        let bad_expression = cadmpeg_core::json!({
            "parameterId": "q5",
            "expression": 42
        });
        assert_eq!(
            unstated([
                &bad_query_string,
                &non_array_queries,
                &non_array_items,
                &non_array_ids,
                &bad_expression
            ]),
            vec!["q1", "q2", "q3", "q4", "q5"]
        );
    }
}
