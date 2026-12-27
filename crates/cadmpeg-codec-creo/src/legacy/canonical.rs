// SPDX-License-Identifier: Apache-2.0
//! Canonical native text of legacy persistence records.
//!
//! The text is the text `NativeNamespace::set_arena` writes for the same
//! record: `id` first, the other members in byte order of their keys, strings
//! escaped as `serde_json` escapes them, and a float written as `serde_json`
//! writes it, with negative zero written as zero.

use cadmpeg_ir::native::writer::{CanonicalArray, CanonicalObject, CanonicalWriter};

use super::{
    serialized_object_node_id, LegacyCode, NumericPayload, NumericRun, ObjectPayload, ObjectRecord,
    Real, SerializedOffsetId, StringPayload, StringValue, ValueRecord,
};

pub(crate) struct CanonicalRecord {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) depth: usize,
}

pub(crate) trait CanonicalValue {
    /// Writes this value as the `key` member of `obj`.
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str);
}

impl CanonicalValue for i32 {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.i64(key, i64::from(*self));
    }
}

impl CanonicalValue for u32 {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.u64(key, u64::from(*self));
    }
}

impl CanonicalValue for Real {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.f64(key, self.value());
    }
}

impl<T: CanonicalValue> CanonicalValue for NumericRun<T> {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.object(key, |run| {
            self.count.write_member(run, "count");
            self.value.write_member(run, "value");
        });
    }
}

fn write_u32_list(obj: &mut CanonicalObject<'_>, key: &'static str, values: &[u32]) {
    obj.array(key, |arr: &mut CanonicalArray<'_>| {
        for &value in values {
            arr.u64(u64::from(value));
        }
    });
}

impl<T: CanonicalValue> CanonicalValue for NumericPayload<T> {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.object(key, |payload| match self {
            Self::Scalar { value } => {
                payload.str("form", "scalar");
                value.write_member(payload, "value");
            }
            Self::Array(array) => {
                write_u32_list(payload, "dimensions", array.dimensions());
                payload.str("form", "array");
                payload.array("runs", |runs| {
                    for run in array.runs() {
                        runs.object(|obj| {
                            run.count.write_member(obj, "count");
                            run.value.write_member(obj, "value");
                        });
                    }
                });
            }
            Self::Empty { dimensions } => {
                write_u32_list(payload, "dimensions", dimensions);
                payload.str("form", "empty");
            }
        });
    }
}

impl CanonicalValue for ObjectPayload {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.object(key, |payload| match self {
            Self::Arrow => payload.str("form", "arrow"),
            Self::Inline => payload.str("form", "inline"),
            Self::Null => payload.str("form", "null"),
            Self::Array {
                dimensions,
                elements,
            } => {
                payload.bool("complete", self.is_complete());
                write_u32_list(payload, "dimensions", dimensions);
                payload.array("elements", |arr| {
                    for element in elements {
                        arr.str(element);
                    }
                });
                payload.str("form", "array");
            }
            Self::Opaque { bytes } => {
                payload.hex("bytes", bytes.as_ref());
                payload.str("form", "opaque");
            }
        });
    }
}

fn write_string_value(obj: &mut CanonicalObject<'_>, value: &StringValue) {
    match value {
        StringValue::Null => obj.str("form", "null"),
        StringValue::Utf8 { text } => {
            obj.str("form", "utf8");
            obj.str("text", text);
        }
        StringValue::EucJp { text, bytes } => {
            obj.hex("bytes", bytes.as_ref());
            obj.str("form", "euc_jp");
            obj.str("text", text);
        }
        StringValue::Bytes { bytes } => {
            obj.hex("bytes", bytes.as_ref());
            obj.str("form", "bytes");
        }
    }
}

impl CanonicalValue for StringValue {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.object(key, |value| write_string_value(value, self));
    }
}

impl CanonicalValue for StringPayload {
    fn write_member(&self, obj: &mut CanonicalObject<'_>, key: &'static str) {
        obj.object(key, |payload| match self {
            Self::Scalar { value } => {
                payload.str("form", "scalar");
                value.write_member(payload, "value");
            }
            Self::Array {
                dimensions, values, ..
            } => {
                payload.bool("complete", self.is_complete());
                write_u32_list(payload, "dimensions", dimensions);
                payload.str("form", "array");
                payload.array("values", |arr| {
                    for value in values.iter().filter_map(|value| value.as_ref().ok()) {
                        arr.object(|obj| write_string_value(obj, value));
                    }
                });
            }
        });
    }
}

impl<K: LegacyCode> ValueRecord<K>
where
    K::Payload: CanonicalValue,
{
    pub(crate) fn canonical(&self) -> Option<CanonicalRecord> {
        canonical_record(
            &self.id(),
            &RecordFields {
                attribute_id: self.attribute_id,
                depth: self.depth,
                name: &self.name,
                offset: self.offset,
                parent: self.parent,
                scope_offset: self.scope_offset,
            },
            &self.payload,
        )
    }
}

impl ObjectRecord {
    pub(crate) fn canonical(&self) -> Option<CanonicalRecord> {
        canonical_record(
            &self.id(),
            &RecordFields {
                attribute_id: self.attribute_id,
                depth: self.depth,
                name: &self.name,
                offset: self.offset,
                parent: self.parent,
                scope_offset: self.scope_offset,
            },
            &self.payload,
        )
    }
}

struct RecordFields<'a> {
    attribute_id: u32,
    depth: u32,
    name: &'a str,
    offset: usize,
    parent: Option<usize>,
    scope_offset: usize,
}

fn canonical_record(
    id: &SerializedOffsetId,
    fields: &RecordFields<'_>,
    payload: &impl CanonicalValue,
) -> Option<CanonicalRecord> {
    let id = id.to_string();
    let mut writer = CanonicalWriter::record(&id, 128 + id.len() + fields.name.len());
    let mut obj = writer.root();
    obj.u64("attribute_id", u64::from(fields.attribute_id));
    obj.u64("depth", u64::from(fields.depth));
    obj.str("name", fields.name);
    obj.u64("offset", u64::try_from(fields.offset).ok()?);
    match fields.parent {
        Some(parent) => obj.str("parent", &serialized_object_node_id(parent).to_string()),
        None => obj.null("parent"),
    }
    payload.write_member(&mut obj, "payload");
    obj.u64("scope_offset", u64::try_from(fields.scope_offset).ok()?);
    let (text, depth) = writer.finish()?;
    Some(CanonicalRecord { id, text, depth })
}

#[cfg(test)]
mod tests;
