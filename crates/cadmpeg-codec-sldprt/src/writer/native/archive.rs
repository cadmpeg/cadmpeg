// SPDX-License-Identifier: Apache-2.0
//! A writer of the MFC `CArchive` object graph of `Contents/Config-N` and
//! `Contents/Config-N-ResolvedFeatures` (`docs/formats/sldprt.md` §2.2).
//!
//! Classes and objects share one map counter. A class's first object writes
//! its declaration, which takes the next index for the class and the one after
//! it for the object; a later object writes the class tag and takes one index.
//! The `ResolvedFeatures` stream continues the map its `Config-N` stream ended
//! with ([`Archive::continuing`]).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::framed_string::MARKER as STRING_MARKER;
use crate::word::{back_ref_bytes, class_tag_bytes};
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;

pub(super) const FIRST_INDEX: u32 = 2;

/// A `CString` length byte of `ff` is followed by a u16 length.
const LONG_STRING: u8 = 0xff;

#[derive(Debug, Clone)]
pub(super) struct ClassMap {
    classes: BTreeMap<&'static str, u32>,
    next: u32,
}

impl ClassMap {
    pub(super) fn count(&self) -> u32 {
        self.next
    }
}

pub(super) struct Archive {
    bytes: Vec<u8>,
    map: ClassMap,
    overflow: Option<&'static str>,
}

impl Archive {
    pub(super) fn new() -> Self {
        Self {
            bytes: Vec::new(),
            map: ClassMap {
                classes: BTreeMap::new(),
                next: FIRST_INDEX,
            },
            overflow: None,
        }
    }

    pub(super) fn continuing(map: ClassMap) -> Self {
        Self {
            bytes: Vec::new(),
            map,
            overflow: None,
        }
    }

    pub(super) fn finish(self) -> Result<(Vec<u8>, ClassMap), CodecError> {
        match self.overflow {
            Some(field) => Err(CodecError::malformed(format_args!(
                "SLDPRT native skeleton: the {field} does not fit its field"
            ))),
            None => Ok((self.bytes, self.map)),
        }
    }

    /// `value` as the integer of its field, or `0` and the refusal of
    /// [`Self::finish`] where it does not fit.
    pub(super) fn count<T: TryFrom<usize> + Default>(
        &mut self,
        value: usize,
        field: &'static str,
    ) -> T {
        T::try_from(value).unwrap_or_else(|_| {
            self.overflow.get_or_insert(field);
            T::default()
        })
    }

    pub(super) fn record_overflow(&mut self, field: &'static str) {
        self.overflow.get_or_insert(field);
    }

    pub(super) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn object(&mut self, class: &'static str) -> u32 {
        self.object_with_schema(class, 1)
    }

    pub(super) fn object_with_schema(&mut self, class: &'static str, schema: u16) -> u32 {
        if let Some(&index) = self.map.classes.get(class) {
            self.tag(index);
        } else {
            let index = self.map.next;
            self.map.classes.insert(class, index);
            if let Some(next) = self.map.next.checked_add(1) {
                self.map.next = next;
            } else {
                self.record_overflow("object map index");
            }
            self.u16(u16::MAX);
            self.u16(schema);
            let name = self.count(class.len(), "class name");
            self.u16(name);
            self.bytes.extend_from_slice(class.as_bytes());
        }
        let object = self.map.next;
        if let Some(next) = self.map.next.checked_add(1) {
            self.map.next = next;
        } else {
            self.record_overflow("object map index");
        }
        object
    }

    fn tag(&mut self, index: u32) {
        self.bytes.extend(class_tag_bytes(index));
    }

    pub(super) fn reference(&mut self, index: u32) {
        self.bytes.extend(back_ref_bytes(index));
    }

    pub(super) fn null(&mut self) {
        self.u16(0);
    }

    pub(super) fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub(super) fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(super) fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(super) fn i32(&mut self, value: i32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(super) fn f32(&mut self, value: f32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(super) fn f64(&mut self, value: f64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub(super) fn f64s(&mut self, values: &[f64]) {
        for &value in values {
            self.f64(value);
        }
    }

    pub(super) fn u32s(&mut self, values: &[u32]) {
        for &value in values {
            self.u32(value);
        }
    }

    pub(super) fn zeros(&mut self, count: usize) {
        if let Some(new_len) = self.bytes.len().checked_add(count) {
            self.bytes.resize(new_len, 0);
        } else {
            self.record_overflow("stream byte length");
        }
    }

    pub(super) fn bytes(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// A Unicode `CString`. `text` holds at most `u16::MAX` UTF-16 code
    /// units; the callers' texts are names this writer fits.
    pub(super) fn cstring(&mut self, text: &str) {
        let units = text.encode_utf16().collect::<Vec<_>>();
        self.bytes.extend_from_slice(&STRING_MARKER);
        match u8::try_from(units.len()) {
            Ok(short) if short < LONG_STRING => self.u8(short),
            _ => {
                self.u8(LONG_STRING);
                let length = self.count(units.len(), "CString length");
                self.u16(length);
            }
        }
        for unit in units.iter().take(usize::from(u16::MAX)) {
            self.u16(*unit);
        }
    }
}
