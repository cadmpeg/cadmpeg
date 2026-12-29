// SPDX-License-Identifier: Apache-2.0
//! What reading one section of a design gives.

use crate::document::is_list;
use crate::document::list;
use cadmpeg_ir::report::loss::LossNote;
use serde_json::Map;
use serde_json::Value;
use std::collections::BTreeSet;

/// What reading one document section into neutral records gave.
#[derive(Debug, Default)]
pub(crate) struct SectionOutcome {
    pub(crate) losses: Vec<LossNote>,
    /// Whether the section holds content that no neutral record states.
    pub(crate) unread: bool,
    /// The blob members that neutral records state.
    pub(crate) read_blobs: BTreeSet<String>,
}

/// The key of the record at `index` of a document section: its id, or its
/// place where it has none.
pub(crate) fn record_key(index: usize, record: &Value) -> String {
    record
        .get("id")
        .and_then(Value::as_u64)
        .map_or_else(|| format!("at:{index}"), |id| id.to_string())
}

impl SectionOutcome {
    /// The outcome of the section `name` before any of its records is read,
    /// and those records.
    pub(crate) fn of<'d>(document: &'d Map<String, Value>, name: &str) -> (Self, &'d [Value]) {
        let outcome = Self {
            unread: !is_list(document, name),
            ..Self::default()
        };
        (outcome, list(document, name))
    }

    /// Marks the section unread where `record` states a field that is not in
    /// `read`.
    pub(crate) fn expect_fields(&mut self, record: &Value, read: &[&str]) {
        self.unread |= record.as_object().is_some_and(|record| {
            record
                .iter()
                .any(|(field, value)| !value.is_null() && !read.contains(&field.as_str()))
        });
    }

    /// Notes that a neutral record states the blob that `record` names in
    /// `field`.
    pub(crate) fn read_blob(&mut self, record: &Value, field: &str) {
        self.read_blobs
            .extend(record.get(field).and_then(Value::as_str).map(str::to_owned));
    }
}
