// SPDX-License-Identifier: Apache-2.0
//! Compact typed runtime values returned by the Revit object graph reader.
//!
//! Field names are shared via `Arc<[Arc<str>]>` from the document's schema
//! class plans so thousands of objects of the same class allocate zero copies
//! of field names.

use std::sync::Arc;

/// A serialized pointer reference inside an object graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PtrRef {
    pub(crate) token: u32,
    pub(crate) class_tag: Option<u16>,
    pub(crate) offset: usize,
}

impl PtrRef {
    #[inline]
    pub(crate) const fn is_null(self) -> bool {
        self.token == 0
    }
}

/// An inline object whose field names share its [`crate::schema::ClassPlan`].
#[derive(Debug, Clone)]
pub(crate) struct ObjData {
    pub(crate) keys: Arc<[Arc<str>]>,
    pub(crate) values: Box<[FieldValue]>,
}

impl ObjData {
    /// Looks up a field value by exact key (bare field name, or
    /// `DeclaringClass::field` when shadowed in the inheritance chain).
    #[inline]
    pub(crate) fn get(&self, key: &str) -> Option<&FieldValue> {
        let idx = self.keys.binary_search_by(|k| k.as_ref().cmp(key)).ok()?;
        self.values.get(idx)
    }

    /// Looks up a field value scoped to a declaring class in the inheritance
    /// chain (`DeclaringClass::name`), used when a subclass shadows a field.
    pub(crate) fn field_in(&self, declaring_class: &str, name: &str) -> Option<&FieldValue> {
        let scoped = format!("{declaring_class}::{name}");
        self.get(&scoped)
    }

    /// Iterates `(key, value)` pairs in sorted key order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &FieldValue)> {
        self.keys
            .iter()
            .zip(self.values.iter())
            .map(|(k, v)| (k.as_ref(), v))
    }

    /// Reads an `ElementId` field (handles both 32-bit and 64-bit encodings).
    pub(crate) fn elem_id(&self, key: &str) -> Option<i64> {
        self.get(key)?.as_elem_id()
    }

    /// Reads a string field.
    pub(crate) fn str_field(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }

    /// Reads a floating-point field.
    pub(crate) fn f64_field(&self, key: &str) -> Option<f64> {
        self.get(key)?.as_f64()
    }

    /// Reads an integer field.
    pub(crate) fn i64_field(&self, key: &str) -> Option<i64> {
        self.get(key)?.as_i64()
    }

    /// Reads a bool field.
    pub(crate) fn bool_field(&self, key: &str) -> Option<bool> {
        self.get(key)?.as_bool()
    }

    /// Reads a pointer field.
    pub(crate) fn ptr_field(&self, key: &str) -> Option<PtrRef> {
        self.get(key)?.as_ptr()
    }

    /// Reads an array field.
    pub(crate) fn array_field(&self, key: &str) -> Option<&[FieldValue]> {
        self.get(key)?.as_array()
    }
}

/// One decoded instance field value.
#[derive(Debug, Clone)]
pub(crate) enum FieldValue {
    Null,
    Bool(bool),
    Char(u8),
    I16(i16),
    I32(i32),
    U32(u32),
    F32(f32),
    F64(f64),
    I64(i64),
    Str(Arc<str>),
    Guid([u8; 16]),
    Pointer(PtrRef),
    ClassDefRef,
    EsEntityRef {
        schema_guid: Option<[u8; 16]>,
        offset: usize,
    },
    Array(Box<[FieldValue]>),
    Bytes(Box<[u8]>),
    Object(Box<ObjData>),
}

impl FieldValue {
    #[inline]
    pub(crate) const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(*v),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Char(v) => Some(i64::from(*v)),
            Self::I16(v) => Some(i64::from(*v)),
            Self::I32(v) => Some(i64::from(*v)),
            Self::U32(v) => Some(i64::from(*v)),
            Self::I64(v) => Some(*v),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Char(v) => Some(u64::from(*v)),
            Self::I16(v) => u64::try_from(*v).ok(),
            Self::I32(v) => u64::try_from(*v).ok(),
            Self::U32(v) => Some(u64::from(*v)),
            Self::I64(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::F32(v) => Some(f64::from(*v)),
            Self::F64(v) => Some(*v),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_ref()),
            _ => None,
        }
    }

    /// Extracts a 16-byte GUID from either a raw GUID value or an inline
    /// wrapper object (`{ m_guid: ... }`).
    pub(crate) fn as_guid_deep(&self) -> Option<[u8; 16]> {
        match self {
            Self::Guid(bytes) => Some(*bytes),
            Self::Object(obj) => obj
                .get("m_guid")
                .and_then(Self::as_guid_deep)
                .or_else(|| obj.get("m_eGUID").and_then(Self::as_guid_deep)),
            _ => None,
        }
    }

    #[inline]
    pub(crate) const fn as_ptr(&self) -> Option<PtrRef> {
        match self {
            Self::Pointer(p) => Some(*p),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_array(&self) -> Option<&[FieldValue]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn as_obj(&self) -> Option<&ObjData> {
        match self {
            Self::Object(obj) => Some(obj.as_ref()),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn get(&self, key: &str) -> Option<&FieldValue> {
        self.as_obj()?.get(key)
    }

    /// Reads a Revit `ElementId` in either 32-bit (`{ m_id: { m_id: i32 } }`)
    /// or 64-bit (`{ m_id: { m_id64: i64 } }`) form.
    pub(crate) fn as_elem_id(&self) -> Option<i64> {
        match self {
            Self::I32(v) => Some(i64::from(*v)),
            Self::I64(v) => Some(*v),
            Self::Object(obj) => {
                if let Some(inner) = obj.get("m_id64") {
                    return inner.as_i64();
                }
                if let Some(inner) = obj.get("m_id") {
                    return inner.as_elem_id();
                }
                None
            }
            _ => None,
        }
    }

    /// Reads a 3D point in feet from an `XYZ` object (`{ m_xyz: [x, y, z] }`)
    /// or a 3-element numeric array.
    pub(crate) fn as_point3_ft(&self) -> Option<[f64; 3]> {
        if let Some(arr) = self.as_array() {
            if arr.len() == 3 {
                return Some([arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?]);
            }
        }
        if let Some(obj) = self.as_obj() {
            if let Some(xyz) = obj.get("m_xyz") {
                return xyz.as_point3_ft();
            }
            let x = obj.f64_field("m_x")?;
            let y = obj.f64_field("m_y")?;
            let z = obj.f64_field("m_z")?;
            return Some([x, y, z]);
        }
        None
    }

    /// Extracts a non-negative `ElementId` (including `0`, excluding `-1`).
    pub(crate) fn elem_id_nonneg(&self) -> Option<u64> {
        let raw = self.as_elem_id()?;
        (raw >= 0).then(|| u64::try_from(raw).ok()).flatten()
    }

    /// Extracts a positive `ElementId` (excluding sentinel `-1` and `0`).
    pub(crate) fn elem_id_pos(&self) -> Option<u64> {
        let raw = self.as_elem_id()?;
        (raw > 0).then(|| u64::try_from(raw).ok()).flatten()
    }

    /// Iterates `(first, second)` entries of a serialized map/pair container.
    pub(crate) fn map_entries(&self) -> Option<impl Iterator<Item = (&FieldValue, &FieldValue)>> {
        let items = self.as_array()?;
        Some(items.iter().filter_map(|item| {
            let obj = item.as_obj()?;
            Some((obj.get("first")?, obj.get("second")?))
        }))
    }
}

/// Formats a 16-byte Windows-endian GUID into canonical lowercase hyphenated text.
#[inline]
pub(crate) fn format_guid(raw: [u8; 16]) -> String {
    cadmpeg_core::text::stored_guid_text(raw)
}
