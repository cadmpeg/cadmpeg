// SPDX-License-Identifier: Apache-2.0
//! The text of stored JSON: how deep it nests, how it is printed, and readers
//! that find its parts.

use serde::Serialize;
use serde_json::Value;

pub(crate) mod pretty;
#[doc(hidden)]
pub mod replay;

/// Deepest container chain one native record field may hold.
///
/// Every descent of a stored field recurses: a typed or value read of the
/// stored text lifts the parser's limit, [`replay::emit`] starts one parse
/// per container, and `canon::CanonText` enters one frame per container.
/// The bound is therefore stated where a field enters the record, so every
/// reader of a constructed record is already inside it.
/// It bounds stored text in memory and is deeper than any field a CADIR
/// document holds, so every such field is read back. A document holds a
/// native record at its fifth level, and the decode wrapper gives up a record
/// that passes the document's 128 levels (§2.5).
// resource-cap: MAX_NATIVE_NESTING_DEPTH = 1
pub(crate) const MAX_NATIVE_NESTING_DEPTH: usize = 256;

pub(crate) fn nests_too_deep_message() -> String {
    format!("native value nests deeper than {MAX_NATIVE_NESTING_DEPTH} containers")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Nesting {
    pub(crate) containers: usize,
    pub(crate) levels: usize,
}

impl Nesting {
    pub(crate) fn field(&mut self, value: &Value) -> bool {
        let mut pending = Vec::new();
        push_container(&mut pending, value, 2);
        while let Some((value, depth)) = pending.pop() {
            if depth > MAX_NATIVE_NESTING_DEPTH + 1 {
                return false;
            }
            self.containers = self.containers.max(depth);
            let nonempty = match value {
                Value::Array(items) => {
                    for item in items {
                        push_container(&mut pending, item, depth + 1);
                    }
                    !items.is_empty()
                }
                Value::Object(entries) => {
                    for entry in entries.values() {
                        push_container(&mut pending, entry, depth + 1);
                    }
                    !entries.is_empty()
                }
                _ => false,
            };
            self.levels = self.levels.max(depth + usize::from(nonempty));
        }
        true
    }
}

fn push_container<'a>(pending: &mut Vec<(&'a Value, usize)>, value: &'a Value, depth: usize) {
    if matches!(value, Value::Array(_) | Value::Object(_)) {
        pending.push((value, depth));
    }
}

pub(crate) struct RawJsonChunk<'a>(pub(crate) &'a str);

impl Serialize for RawJsonChunk<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("$serde_json::private::RawValue", 1)?;
        state.serialize_field("$serde_json::private::RawValue", self.0)?;
        state.end()
    }
}
