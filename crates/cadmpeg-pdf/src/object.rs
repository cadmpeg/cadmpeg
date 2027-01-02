// SPDX-License-Identifier: Apache-2.0
//! Core ISO 32000 PDF object model and typed dictionary accessors.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

/// Indirect object identifier `(object_number, generation_number)`.
pub type PdfObjId = (u32, u32);

/// Parsed ISO 32000 PDF object value.
#[derive(Debug, Clone, PartialEq)]
pub enum PdfObj {
    /// `null` object.
    Null,
    /// Boolean value (`true` or `false`).
    Bool(bool),
    /// Signed 64-bit integer.
    Int(i64),
    /// Finite IEEE-754 real number.
    Real(f64),
    /// PDF name object without the leading `/`, after `#XX` unescaping.
    Name(Vec<u8>),
    /// Raw PDF string bytes (literal or hexadecimal), before text decoding.
    Str(Vec<u8>),
    /// Ordered array of PDF objects.
    Array(Vec<PdfObj>),
    /// Dictionary mapping unescaped name keys to objects.
    Dict(PdfDict),
    /// Stream dictionary paired with the raw byte span of its body in the file.
    Stream(PdfStreamRef),
    /// Indirect object reference `N G R`.
    Ref(PdfObjId),
}

/// PDF dictionary mapping raw name bytes (without `/`) to values.
pub type PdfDict = BTreeMap<Vec<u8>, PdfObj>;

/// Metadata for a PDF stream whose raw bytes remain in the root input view.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfStreamRef {
    /// Stream dictionary.
    pub dict: PdfDict,
    /// Byte offset of the first byte after the `stream` EOL sequence.
    pub body_offset: usize,
    /// Byte length of the stream body when known from `/Length` or `endstream`.
    pub body_len: Option<usize>,
    /// True when `/Length` could not be confirmed inside input bounds.
    pub truncated: bool,
    /// Reason when `truncated` is true.
    pub truncation_reason: Option<String>,
    /// Owning indirect object id if known.
    pub object_id: Option<PdfObjId>,
}

impl PdfObj {
    /// Returns this value as an integer if it is [`PdfObj::Int`].
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }

    /// Returns this value as a non-negative `u32`.
    pub fn as_u32(&self) -> Option<u32> {
        self.as_int().and_then(|v| u32::try_from(v).ok())
    }

    /// Returns this value as a non-negative `usize`.
    pub fn as_usize(&self) -> Option<usize> {
        self.as_int().and_then(|v| usize::try_from(v).ok())
    }

    /// Returns this value as a finite `f64`, widening integers cleanly.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Real(v) if v.is_finite() => Some(*v),
            Self::Int(v) => {
                // Exact for |v| <= 2^53; fall back via string parse to stay free of lossy `as`.
                i32::try_from(*v)
                    .ok()
                    .map(f64::from)
                    .or_else(|| v.to_string().parse::<f64>().ok().filter(|x| x.is_finite()))
            }
            _ => None,
        }
    }

    /// Returns this value as a boolean if it is [`PdfObj::Bool`].
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Returns this value as raw name bytes if it is [`PdfObj::Name`].
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Self::Name(n) => Some(n.as_slice()),
            _ => None,
        }
    }

    /// Returns this value as raw string bytes if it is [`PdfObj::Str`].
    pub fn as_str_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Str(s) => Some(s.as_slice()),
            _ => None,
        }
    }

    /// Returns this value as an array slice if it is [`PdfObj::Array`].
    pub fn as_array(&self) -> Option<&[PdfObj]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// Returns this value as a dictionary reference if it is [`PdfObj::Dict`]
    /// or [`PdfObj::Stream`].
    pub fn as_dict(&self) -> Option<&PdfDict> {
        match self {
            Self::Dict(d) => Some(d),
            Self::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }

    /// Returns this value as a stream reference if it is [`PdfObj::Stream`].
    pub fn as_stream(&self) -> Option<&PdfStreamRef> {
        match self {
            Self::Stream(s) => Some(s),
            _ => None,
        }
    }

    /// Returns this value as an indirect object reference if it is [`PdfObj::Ref`].
    pub fn as_ref(&self) -> Option<PdfObjId> {
        match self {
            Self::Ref(id) => Some(*id),
            _ => None,
        }
    }

    /// Returns true if this value is [`PdfObj::Null`].
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

/// Returns true if `dict[key]` equals `/expected`.
pub(crate) fn dict_has_name(dict: &PdfDict, key: &[u8], expected: &[u8]) -> bool {
    dict.get(key).and_then(PdfObj::as_name) == Some(expected)
}
