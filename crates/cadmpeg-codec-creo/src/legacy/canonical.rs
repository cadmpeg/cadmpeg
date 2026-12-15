// SPDX-License-Identifier: Apache-2.0
//! Canonical native text of legacy persistence records.
//!
//! The text is the text `NativeNamespace::set_arena` writes for the same
//! record: `id` first, the other members in byte order of their keys, strings
//! escaped as `serde_json` escapes them, and a float written as `serde_json`
//! writes it, with negative zero written as zero.

use std::io::Write;

use super::{
    serialized_object_node_id, LegacyCode, NumericPayload, NumericRun, ObjectPayload, ObjectRecord,
    Real, SerializedOffsetId, StringPayload, StringValue, ValueRecord,
};

/// One record's canonical text, its identity, and the container depth of the
/// text, the record object included.
pub(crate) struct CanonicalRecord {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) depth: usize,
}

/// A record member value whose canonical text this module writes.
pub(crate) trait CanonicalValue {
    /// Append the canonical text of the value and return the number of
    /// containers it nests, or `None` when the value has no canonical text.
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize>;
}

impl CanonicalValue for i32 {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        write!(out, "{self}").ok()?;
        Some(0)
    }
}

impl CanonicalValue for u32 {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        write!(out, "{self}").ok()?;
        Some(0)
    }
}

impl CanonicalValue for Real {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        let value = self.value();
        if !value.is_finite() {
            return None;
        }
        serde_json::to_writer(&mut *out, &(value + 0.0)).ok()?;
        Some(0)
    }
}

impl<T: CanonicalValue> CanonicalValue for NumericRun<T> {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        out.extend_from_slice(b"{\"count\":");
        self.count.push_canonical(out)?;
        out.extend_from_slice(b",\"value\":");
        let value_depth = self.value.push_canonical(out)?;
        out.push(b'}');
        Some(1 + value_depth)
    }
}

impl<T: CanonicalValue> CanonicalValue for NumericPayload<T> {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        match self {
            Self::Scalar { value } => {
                out.extend_from_slice(b"{\"form\":\"scalar\",\"value\":");
                let value_depth = value.push_canonical(out)?;
                out.push(b'}');
                Some(1 + value_depth)
            }
            Self::Array(array) => {
                out.extend_from_slice(b"{\"dimensions\":");
                push_u32_list(out, array.dimensions())?;
                out.extend_from_slice(b",\"form\":\"array\",\"runs\":[");
                let mut runs_depth = 1;
                for (index, run) in array.runs().iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    runs_depth = runs_depth.max(1 + run.push_canonical(out)?);
                }
                out.extend_from_slice(b"]}");
                Some(1 + runs_depth)
            }
            Self::Empty { dimensions } => {
                out.extend_from_slice(b"{\"dimensions\":");
                push_u32_list(out, dimensions)?;
                out.extend_from_slice(b",\"form\":\"empty\"}");
                Some(2)
            }
        }
    }
}

impl CanonicalValue for ObjectPayload {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        match self {
            Self::Arrow => out.extend_from_slice(b"{\"form\":\"arrow\"}"),
            Self::Inline => out.extend_from_slice(b"{\"form\":\"inline\"}"),
            Self::Null => out.extend_from_slice(b"{\"form\":\"null\"}"),
            Self::Array {
                dimensions,
                elements,
            } => {
                out.extend_from_slice(b"{\"complete\":");
                out.extend_from_slice(if self.is_complete() {
                    b"true"
                } else {
                    b"false"
                });
                out.extend_from_slice(b",\"dimensions\":");
                push_u32_list(out, dimensions)?;
                out.extend_from_slice(b",\"elements\":[");
                for (index, element) in elements.iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    push_str(out, element)?;
                }
                out.extend_from_slice(b"],\"form\":\"array\"}");
                return Some(2);
            }
            Self::Opaque { bytes } => {
                write!(out, "{{\"bytes\":\"{bytes}\",\"form\":\"opaque\"}}").ok()?;
            }
        }
        Some(1)
    }
}

impl CanonicalValue for StringValue {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        match self {
            Self::Null => out.extend_from_slice(b"{\"form\":\"null\"}"),
            Self::Utf8 { text } => {
                out.extend_from_slice(b"{\"form\":\"utf8\",\"text\":");
                push_str(out, text)?;
                out.push(b'}');
            }
            Self::Bytes { bytes } => {
                write!(out, "{{\"bytes\":\"{bytes}\",\"form\":\"bytes\"}}").ok()?;
            }
        }
        Some(1)
    }
}

impl CanonicalValue for StringPayload {
    fn push_canonical(&self, out: &mut Vec<u8>) -> Option<usize> {
        match self {
            Self::Scalar { value } => {
                out.extend_from_slice(b"{\"form\":\"scalar\",\"value\":");
                let value_depth = value.push_canonical(out)?;
                out.push(b'}');
                Some(1 + value_depth)
            }
            Self::Array {
                dimensions, values, ..
            } => {
                out.extend_from_slice(b"{\"complete\":");
                out.extend_from_slice(if self.is_complete() {
                    b"true"
                } else {
                    b"false"
                });
                out.extend_from_slice(b",\"dimensions\":");
                push_u32_list(out, dimensions)?;
                out.extend_from_slice(b",\"form\":\"array\",\"values\":[");
                let mut values_depth = 1;
                for (index, value) in values
                    .iter()
                    .filter_map(|value| value.as_ref().ok())
                    .enumerate()
                {
                    if index > 0 {
                        out.push(b',');
                    }
                    values_depth = values_depth.max(1 + value.push_canonical(out)?);
                }
                out.extend_from_slice(b"]}");
                Some(1 + values_depth)
            }
        }
    }
}

impl<K: LegacyCode> ValueRecord<K>
where
    K::Payload: CanonicalValue,
{
    /// The canonical text of this record.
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
    /// The canonical text of this record.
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

/// The members every legacy record holds besides its identity and payload.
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
    let mut out = Vec::with_capacity(128 + id.len() + fields.name.len());
    out.extend_from_slice(b"{\"id\":");
    push_str(&mut out, &id)?;
    write!(
        out,
        ",\"attribute_id\":{},\"depth\":{},\"name\":",
        fields.attribute_id, fields.depth
    )
    .ok()?;
    push_str(&mut out, fields.name)?;
    write!(out, ",\"offset\":{},\"parent\":", fields.offset).ok()?;
    match fields.parent {
        Some(parent) => write!(out, "\"{}\"", serialized_object_node_id(parent)).ok()?,
        None => out.extend_from_slice(b"null"),
    }
    out.extend_from_slice(b",\"payload\":");
    let payload_depth = payload.push_canonical(&mut out)?;
    write!(out, ",\"scope_offset\":{}}}", fields.scope_offset).ok()?;
    Some(CanonicalRecord {
        id,
        text: String::from_utf8(out).ok()?,
        depth: 1 + payload_depth,
    })
}

fn push_u32_list(out: &mut Vec<u8>, values: &[u32]) -> Option<()> {
    out.push(b'[');
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        write!(out, "{value}").ok()?;
    }
    out.push(b']');
    Some(())
}

fn push_str(out: &mut Vec<u8>, text: &str) -> Option<()> {
    if text
        .bytes()
        .all(|byte| byte >= 0x20 && byte != b'"' && byte != b'\\')
    {
        out.push(b'"');
        out.extend_from_slice(text.as_bytes());
        out.push(b'"');
        return Some(());
    }
    serde_json::to_writer(&mut *out, text).ok()
}

#[cfg(test)]
mod tests;
