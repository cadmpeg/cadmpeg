// SPDX-License-Identifier: Apache-2.0
//! The fields of a JSON record, and which of them a neutral record states.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use serde_json::Value;

use super::make::{self, Stated};

/// A record whose fields are read one by one. A field that no reader takes
/// becomes a native option of [`Fields::rest`].
pub(super) struct Fields<'r> {
    record: &'r Value,
    read: BTreeSet<&'r str>,
}

impl<'r> Fields<'r> {
    pub(super) fn of(record: &'r Value) -> Self {
        Self {
            record,
            read: BTreeSet::new(),
        }
    }

    /// The value of `key`, if it states one.
    pub(super) fn get(&self, key: &str) -> Option<&'r Value> {
        self.record.get(key).filter(|value| !value.is_null())
    }

    /// Reads `key` by `read`. A value that does not read stays unread.
    pub(super) fn take<T>(
        &mut self,
        key: &'r str,
        read: impl FnOnce(&'r Value) -> Option<T>,
    ) -> Option<T> {
        let value = read(self.get(key)?)?;
        self.read.insert(key);
        Some(value)
    }

    pub(super) fn flag(&mut self, key: &'r str) -> bool {
        self.take(key, Value::as_bool) == Some(true)
    }

    /// The text of `key`. A blank text states nothing.
    pub(super) fn text(&mut self, key: &'r str) -> Option<NonBlankString> {
        self.take(key, |value| make::text(value.as_str()?))
    }

    pub(super) fn number<T>(
        &mut self,
        key: &'r str,
        read: impl FnOnce(f64) -> Option<T>,
    ) -> Option<T> {
        self.take(key, |value| read(value.as_f64()?))
    }

    pub(super) fn count(&mut self, key: &'r str) -> Option<u32> {
        self.take(key, |value| value.as_u64()?.try_into().ok())
    }

    /// The items of the list `key` where `read` reads every one of them.
    pub(super) fn all<T>(
        &mut self,
        key: &'r str,
        read: impl FnMut(&'r Value) -> Option<T>,
    ) -> Option<Vec<T>> {
        self.take(key, |value| value.as_array()?.iter().map(read).collect())
    }

    pub(super) fn skip(&mut self, keys: &[&'r str]) {
        self.read.extend(keys);
    }

    /// The fields that no reader took. A field that is false or empty states
    /// nothing.
    pub(super) fn remainder(&self) -> Value {
        let says_nothing = |value: &Value| match value {
            Value::Null | Value::Bool(false) => true,
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.is_empty(),
            Value::Object(fields) => fields.is_empty(),
            Value::Bool(true) | Value::Number(_) => false,
        };
        let left = self.record.as_object().into_iter().flatten();
        Value::Object(
            left.filter(|(key, value)| !self.read.contains(key.as_str()) && !says_nothing(value))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
    }

    /// [`Self::remainder`] as native options.
    pub(super) fn rest(&self) -> Stated {
        make::options(&self.remainder(), &[])
    }
}
