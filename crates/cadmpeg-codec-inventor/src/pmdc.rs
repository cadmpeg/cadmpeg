// SPDX-License-Identifier: Apache-2.0
//! Common `PmDc` scalar, reference, content-header, and typed-list grammar.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

pub(crate) mod class_offsets;

#[cfg(test)]
std::thread_local! {
    pub(crate) static PMDC_LIST_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
struct PmDcListCloneProbe;

#[cfg(test)]
impl Clone for PmDcListCloneProbe {
    fn clone(&self) -> Self {
        PMDC_LIST_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self
    }
}

/// Lowercase hexadecimal digits, the only characters a hex rendering holds.
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Append `bytes` to `text` as lowercase hexadecimal digit pairs.
pub(crate) fn push_hex(text: &mut String, bytes: &[u8]) {
    for byte in bytes {
        text.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }
}

/// Builds an Inventor type identifier from the `time_low` field of its GUID.
pub(crate) const fn inventor_id(time_low: u32) -> [u8; 16] {
    let first = time_low.to_le_bytes();
    [
        first[0], first[1], first[2], first[3], 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc,
        0x06, 0x63, 0xdc, 0x09,
    ]
}

pub(crate) fn type_id_string(value: [u8; 16]) -> String {
    let mut result = String::with_capacity(32);
    push_hex(&mut result, &value);
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcReference {
    index: ReferenceIndex,
    qualified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
struct ReferenceIndex(u32);

impl From<ReferenceIndex> for u32 {
    fn from(value: ReferenceIndex) -> Self {
        value.0
    }
}

impl TryFrom<u32> for ReferenceIndex {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if value <= 0x7fff_ffff {
            Ok(Self(value))
        } else {
            Err("reference index exceeds 31 bits")
        }
    }
}

impl PmDcReference {
    pub(crate) fn new(index: u32, qualified: bool) -> Option<Self> {
        Some(Self {
            index: ReferenceIndex::try_from(index).ok()?,
            qualified,
        })
    }

    pub(crate) const fn from_packed(value: u32) -> Self {
        Self {
            index: ReferenceIndex(value & 0x7fff_ffff),
            qualified: value & 0x8000_0000 != 0,
        }
    }

    pub(crate) const fn index(self) -> u32 {
        self.index.0
    }

    pub(crate) const fn qualified(self) -> bool {
        self.qualified
    }

    pub(crate) fn zip(indices: Vec<u32>, qualifiers: Vec<bool>) -> Result<Vec<Self>, String> {
        if indices.len() != qualifiers.len() {
            return Err(format!(
                "reference count {} differs from qualifier count {}",
                indices.len(),
                qualifiers.len()
            ));
        }
        indices
            .into_iter()
            .zip(qualifiers)
            .map(|(index, qualified)| {
                Self::new(index, qualified)
                    .ok_or_else(|| "reference index exceeds 31 bits".to_owned())
            })
            .collect()
    }

    /// The zero-based record ordinal this reference names.
    ///
    /// A `PmDc` reference is one-based. Index 0 is the null reference: it names
    /// no record, and it is not the record at ordinal 0.
    pub(crate) fn record_ordinal(self) -> Option<u32> {
        self.index().checked_sub(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcContentHeader {
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) next: PmDcReference,
    pub(crate) flags: u32,
    /// The u32 that segment major versions from 28 store after `flags`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_flags_extension"
    )]
    pub(crate) flags_extension: Option<u32>,
    pub(crate) context: PmDcReference,
    pub(crate) source_index: u32,
    /// The i32 values after `source_index`: one in segment major versions 23
    /// and 24 and two from version 25, in records whose body does not start
    /// with a state value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) stamps: Vec<i32>,
}
cadmpeg_core::named_optional_field!(deserialize_flags_extension, u32, "flags_extension");

/// Whether the `PmDc` record grammar covers a segment major version.
///
/// Segment major versions 10, 11, 12, and 13 read with the version-15 field
/// rules after the record framing removes the class-offset words of
/// [`class_offsets`].
pub(crate) const fn record_version_supported(version: u8) -> bool {
    matches!(version, 10 | 11 | 12 | 13 | 15..=31)
}

/// The zero u32 that segment major versions from 28 store after a record's `flags`.
pub(crate) fn flags_extension(
    cursor: &mut Cursor<'_>,
    version: u8,
) -> Result<Option<u32>, CodecError> {
    if version < 28 {
        return Ok(None);
    }
    match cursor.u32("flags extension")? {
        0 => Ok(Some(0)),
        value => Err(CodecError::malformed(format_args!(
            "Inventor PmDc flags extension is {value}, not 0"
        ))),
    }
}

/// A reference list with metadata, carrying the marker its format prefixes it with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PmDcReferenceListWire")]
pub(crate) struct PmDcReferenceList {
    #[cfg(test)]
    clone_probe: PmDcListCloneProbe,
    marker: u16,
    items: Option<(PmDcListMetadata, Vec<PmDcReference>)>,
}

#[derive(Serialize)]
struct PmDcReferenceListRef<'a> {
    marker: u16,
    metadata: Option<&'a PmDcListMetadata>,
    references: &'a [PmDcReference],
}

impl Serialize for PmDcReferenceList {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (metadata, references) = match self.items.as_ref() {
            None => (None, &[][..]),
            Some((metadata, references)) => (Some(metadata), references.as_slice()),
        };
        PmDcReferenceListRef {
            marker: self.marker,
            metadata,
            references,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct PmDcReferenceListWire {
    marker: u16,
    metadata: Option<PmDcListMetadata>,
    references: Vec<PmDcReference>,
}

impl PmDcReferenceList {
    pub(crate) fn marker(&self) -> u16 {
        self.marker
    }

    pub(crate) fn metadata(&self) -> Option<&PmDcListMetadata> {
        self.items.as_ref().map(|(metadata, _)| metadata)
    }

    pub(crate) fn new(
        marker: u16,
        metadata: Option<PmDcListMetadata>,
        references: Vec<PmDcReference>,
    ) -> Option<Self> {
        if metadata
            .as_ref()
            .is_some_and(|value| !value.matches_marker(marker))
        {
            return None;
        }
        let items = paired_items(metadata, references).ok()?;
        Some(Self {
            #[cfg(test)]
            clone_probe: PmDcListCloneProbe,
            marker,
            items,
        })
    }

    pub(crate) fn references(&self) -> &[PmDcReference] {
        self.items
            .as_ref()
            .map_or(&[], |(_, references)| references.as_slice())
    }

    pub(crate) fn into_parts(self) -> (u16, Option<PmDcListMetadata>, Vec<PmDcReference>) {
        match self.items {
            None => (self.marker, None, Vec::new()),
            Some((metadata, references)) => (self.marker, Some(metadata), references),
        }
    }
}

impl From<PmDcReferenceList> for PmDcReferenceListWire {
    fn from(value: PmDcReferenceList) -> Self {
        let (marker, metadata, references) = value.into_parts();
        Self {
            marker,
            metadata,
            references,
        }
    }
}

impl TryFrom<PmDcReferenceListWire> for PmDcReferenceList {
    type Error = String;

    fn try_from(wire: PmDcReferenceListWire) -> Result<Self, Self::Error> {
        Self::new(wire.marker, wire.metadata, wire.references)
            .ok_or_else(|| "PmDc reference list metadata disagrees with length".to_owned())
    }
}

/// A reference list with metadata whose format prefixes it with no marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PmDcPairedReferenceList<M> {
    #[cfg(test)]
    clone_probe: PmDcListCloneProbe,
    items: Option<(M, Vec<PmDcReference>)>,
}

impl<M> PmDcPairedReferenceList<M> {
    pub(crate) fn new(metadata: Option<M>, references: Vec<PmDcReference>) -> Option<Self> {
        let items = paired_items(metadata, references).ok()?;
        Some(Self {
            #[cfg(test)]
            clone_probe: PmDcListCloneProbe,
            items,
        })
    }

    pub(crate) fn metadata(&self) -> Option<&M> {
        self.items.as_ref().map(|(metadata, _)| metadata)
    }

    pub(crate) fn references(&self) -> &[PmDcReference] {
        self.items
            .as_ref()
            .map_or(&[], |(_, references)| references.as_slice())
    }

    pub(crate) fn into_references(self) -> Vec<PmDcReference> {
        self.items
            .map(|(_, references)| references)
            .unwrap_or_default()
    }
}

impl<M> Default for PmDcPairedReferenceList<M> {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            clone_probe: PmDcListCloneProbe,
            items: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PmDcU32ListWire")]
pub(crate) struct PmDcU32List {
    #[cfg(test)]
    clone_probe: PmDcListCloneProbe,
    marker: u16,
    items: Option<(PmDcListMetadata, Vec<u32>)>,
}

#[derive(Serialize)]
struct PmDcU32ListRef<'a> {
    marker: u16,
    metadata: Option<&'a PmDcListMetadata>,
    values: &'a [u32],
}

impl Serialize for PmDcU32List {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (metadata, values) = match self.items.as_ref() {
            None => (None, &[][..]),
            Some((metadata, values)) => (Some(metadata), values.as_slice()),
        };
        PmDcU32ListRef {
            marker: self.marker,
            metadata,
            values,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct PmDcU32ListWire {
    marker: u16,
    metadata: Option<PmDcListMetadata>,
    values: Vec<u32>,
}

impl PmDcU32List {
    pub(crate) fn marker(&self) -> u16 {
        self.marker
    }

    pub(crate) fn metadata(&self) -> Option<&PmDcListMetadata> {
        self.items.as_ref().map(|(metadata, _)| metadata)
    }

    pub(crate) fn new(
        marker: u16,
        metadata: Option<PmDcListMetadata>,
        values: Vec<u32>,
    ) -> Option<Self> {
        if metadata
            .as_ref()
            .is_some_and(|value| !value.matches_marker(marker))
        {
            return None;
        }
        let items = paired_items(metadata, values).ok()?;
        Some(Self {
            #[cfg(test)]
            clone_probe: PmDcListCloneProbe,
            marker,
            items,
        })
    }

    pub(crate) fn values(&self) -> &[u32] {
        self.items
            .as_ref()
            .map_or(&[][..], |(_, values)| values.as_slice())
    }

    /// A copy of the values under its own allocation charge.
    pub(crate) fn retained_values(
        &self,
        ctx: &DecodeContext<'_>,
        operation: &'static str,
    ) -> Result<Vec<u32>, CodecError> {
        let mut values = ctx.alloc_filled(self.values().len(), 0, operation)?;
        values.copy_from_slice(self.values());
        Ok(values)
    }
}

impl From<PmDcU32List> for PmDcU32ListWire {
    fn from(value: PmDcU32List) -> Self {
        match value.items {
            None => Self {
                marker: value.marker,
                metadata: None,
                values: Vec::new(),
            },
            Some((metadata, values)) => Self {
                marker: value.marker,
                metadata: Some(metadata),
                values,
            },
        }
    }
}

impl TryFrom<PmDcU32ListWire> for PmDcU32List {
    type Error = String;

    fn try_from(wire: PmDcU32ListWire) -> Result<Self, Self::Error> {
        Self::new(wire.marker, wire.metadata, wire.values)
            .ok_or_else(|| "PmDc integer list metadata disagrees with length".to_owned())
    }
}

/// Pairs a list's entries with its metadata, which a list stores exactly when it
/// has entries. `Err` when one is present without the other.
fn paired_items<M, T>(metadata: Option<M>, values: Vec<T>) -> Result<Option<(M, Vec<T>)>, ()> {
    match (metadata, values.is_empty()) {
        (None, true) => Ok(None),
        (Some(metadata), false) => Ok(Some((metadata, values))),
        _ => Err(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "width", content = "values", rename_all = "snake_case")]
pub(crate) enum PmDcListMetadata {
    U16([u16; 2]),
    U32([u32; 2]),
}

impl PmDcListMetadata {
    fn matches_marker(&self, marker: u16) -> bool {
        matches!((marker, self), (8, Self::U16(_))) || (marker != 8 && matches!(self, Self::U32(_)))
    }
}

pub(crate) struct Cursor<'a> {
    source: View<'a>,
}

impl<'a> Cursor<'a> {
    pub(crate) const fn new(source: View<'a>) -> Self {
        Self { source }
    }

    pub(crate) fn view(&self) -> View<'_> {
        self.source
    }

    pub(crate) fn into_view(self) -> View<'a> {
        self.source
    }

    pub(crate) fn remaining(&self) -> usize {
        self.source.remaining()
    }

    pub(crate) fn peek_u32(&self, field: &'static str) -> Result<u32, CodecError> {
        let mut view = self.source;
        crate::reader::u32(&mut view, field)
    }

    /// Reads a fixed-width byte array.
    pub(crate) fn take_array<const N: usize>(
        &mut self,
        field: &str,
    ) -> Result<[u8; N], CodecError> {
        self.source
            .array()
            .ok_or_else(|| CodecError::malformed(format_args!("truncated Inventor PmDc {field}")))
    }

    pub(crate) fn u8(&mut self, field: &'static str) -> Result<u8, CodecError> {
        crate::reader::u8(&mut self.source, field)
    }

    pub(crate) fn u16(&mut self, field: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.source, field)
    }

    pub(crate) fn i16(&mut self, field: &'static str) -> Result<i16, CodecError> {
        crate::reader::i16(&mut self.source, field)
    }

    pub(crate) fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.source, field)
    }

    pub(crate) fn i32(&mut self, field: &'static str) -> Result<i32, CodecError> {
        crate::reader::i32(&mut self.source, field)
    }

    pub(crate) fn u32_array<const N: usize>(
        &mut self,
        field: &'static str,
    ) -> Result<[u32; N], CodecError> {
        crate::reader::u32_array(&mut self.source, field)
    }

    pub(crate) fn f64(
        &mut self,
        field: &str,
    ) -> Result<cadmpeg_ir::scalar::FiniteReal, CodecError> {
        let value = self.source.req_f64_le()?;
        cadmpeg_ir::scalar::FiniteReal::new(value).ok_or_else(|| {
            CodecError::malformed(format_args!("Inventor PmDc {field} is not finite"))
        })
    }

    pub(crate) fn f64_triple(
        &mut self,
        field: &str,
    ) -> Result<[cadmpeg_ir::scalar::FiniteReal; 3], CodecError> {
        Ok([self.f64(field)?, self.f64(field)?, self.f64(field)?])
    }

    /// `count` stored reals, bounded by the remaining bytes and allocated under
    /// `operation`.
    pub(crate) fn counted_reals(
        &mut self,
        ctx: &DecodeContext<'_>,
        count: u32,
        operation: &'static str,
        field: &str,
        overflow: &str,
    ) -> Result<Vec<cadmpeg_ir::scalar::FiniteReal>, CodecError> {
        let count = self
            .source
            .counted(u64::from(count), 8)
            .ok_or_else(|| CodecError::malformed(overflow))?;
        let mut values =
            ctx.alloc_filled_bounded(count, cadmpeg_ir::scalar::FiniteReal::ZERO, operation)?;
        for value in &mut values {
            *value = self.f64(field)?;
        }
        Ok(values)
    }

    /// The admitted code-unit count of a counted string.
    fn utf16_len(&mut self, field: &str) -> Result<usize, CodecError> {
        let units = usize::try_from(self.u32("string length")?).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?;
        if units > 1_048_576 {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc {field} UTF-16 length {units} exceeds 1048576"
            )));
        }
        Ok(units)
    }

    pub(crate) fn utf16(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &str,
    ) -> Result<String, CodecError> {
        let units = self.utf16_len(field)?;
        crate::reader::utf16_text(
            ctx,
            &mut self.source,
            units,
            "PmDc text",
            "retain Inventor PmDc string",
        )
    }

    /// A counted string that keeps its exact code units when they hold an
    /// unpaired surrogate.
    pub(crate) fn utf16_units(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &str,
    ) -> Result<(String, Option<Vec<u16>>), CodecError> {
        let units = self.utf16_len(field)?;
        crate::reader::utf16_text_units(
            ctx,
            &mut self.source,
            units,
            "PmDc text",
            "retain Inventor PmDc string",
        )
    }

    pub(crate) fn reference(&mut self, field: &'static str) -> Result<PmDcReference, CodecError> {
        crate::reader::pmdc_reference(&mut self.source, field)
    }

    pub(crate) fn finish(&self, record: &str) -> Result<(), CodecError> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(CodecError::malformed(format_args!(
                "Inventor PmDc {record} has {} trailing bytes",
                self.remaining()
            )))
        }
    }
}

/// The u32 values after an entity record's flags: two, and a third from segment
/// major version 22.
pub(crate) fn entity_values(
    cursor: &mut Cursor<'_>,
    version: u8,
    field: &'static str,
) -> Result<Vec<u32>, CodecError> {
    let mut values = vec![cursor.u32(field)?, cursor.u32(field)?];
    if version > 21 {
        values.push(cursor.u32(field)?);
    }
    Ok(values)
}

/// The content header of a record whose body does not start with a state
/// value. From segment major version 23 these headers end with stamps.
pub(crate) fn content_header(
    cursor: &mut Cursor<'_>,
    version: u8,
) -> Result<PmDcContentHeader, CodecError> {
    let stamps = match version {
        0..=22 => 0,
        23..=24 => 1,
        _ => 2,
    };
    header_with_stamps(cursor, version, stamps)
}

/// The content header of a record whose body starts with a state value. These
/// headers store no stamps.
pub(crate) fn state_content_header(
    cursor: &mut Cursor<'_>,
    version: u8,
) -> Result<PmDcContentHeader, CodecError> {
    header_with_stamps(cursor, version, 0)
}

fn header_with_stamps(
    cursor: &mut Cursor<'_>,
    version: u8,
    stamp_count: usize,
) -> Result<PmDcContentHeader, CodecError> {
    let header_value = cursor.u32("content header value")?;
    let header_id = cursor.u16("content header id")?;
    let next = cursor.reference("content header next reference")?;
    let flags = cursor.u32("content header flags")?;
    let flags_extension = flags_extension(cursor, version)?;
    let context = cursor.reference("content header context reference")?;
    let source_index = cursor.u32("content header source index")?;
    let mut stamps = Vec::with_capacity(stamp_count);
    for _ in 0..stamp_count {
        let stamp = cursor.i32("content header stamp")?;
        if stamp < -1 {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc content header stamp is {stamp}"
            )));
        }
        stamps.push(stamp);
    }
    Ok(PmDcContentHeader {
        header_value,
        header_id,
        next,
        flags,
        flags_extension,
        context,
        source_index,
        stamps,
    })
}

pub(crate) fn reference_list(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcReferenceList, CodecError> {
    let (count, metadata) = list_preamble(cursor, marker, field)?;
    let mut references = Vec::new();
    for _ in 0..count {
        references.push(cursor.reference("reference-list entry")?);
    }
    PmDcReferenceList::new(marker, metadata, references).ok_or_else(|| {
        CodecError::Malformed("Inventor PmDc reference list metadata disagrees with length".into())
    })
}

pub(crate) fn reference_list_with_context(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcReferenceList, CodecError> {
    let (count, metadata) = list_preamble(cursor, marker, field)?;
    let mut references = ctx.alloc_filled(
        count,
        PmDcReference::from_packed(0),
        "read Inventor reference list",
    )?;
    for reference in &mut references {
        *reference = cursor.reference("reference-list entry")?;
    }
    PmDcReferenceList::new(marker, metadata, references).ok_or_else(|| {
        CodecError::malformed("Inventor PmDc reference list metadata disagrees with length")
    })
}

pub(crate) fn u32_list_with_context(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcU32List, CodecError> {
    let (count, metadata) = list_preamble(cursor, marker, field)?;
    let mut values = ctx.alloc_filled(count, 0, "read Inventor integer list")?;
    for value in &mut values {
        *value = cursor.u32("integer-list value")?;
    }
    PmDcU32List::new(marker, metadata, values).ok_or_else(|| {
        CodecError::malformed("Inventor PmDc integer list metadata disagrees with length")
    })
}

fn list_preamble(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<(usize, Option<PmDcListMetadata>), CodecError> {
    let actual = [cursor.u16("list marker 0")?, cursor.u16("list marker 1")?];
    if actual != [marker, 0x3000] {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc {field} marker is {actual:?}"
        )));
    }
    let count = usize::try_from(cursor.u32("list count")?)
        .map_err(|_| CodecError::Malformed("Inventor numeric value exceeds target range".into()))?;
    let metadata = if count == 0 {
        None
    } else if marker == 8 {
        Some(PmDcListMetadata::U16([
            cursor.u16("list metadata 0")?,
            cursor.u16("list metadata 1")?,
        ]))
    } else {
        Some(PmDcListMetadata::U32([
            cursor.u32("list metadata 0")?,
            cursor.u32("list metadata 1")?,
        ]))
    };
    cursor
        .source
        .counted(cadmpeg_core::decode::u64_from_index(count), 4)
        .ok_or_else(|| {
            CodecError::malformed("Inventor PmDc list count exceeds remaining payload")
        })?;
    Ok((count, metadata))
}

pub(crate) fn u32_list(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcU32List, CodecError> {
    let (count, metadata) = list_preamble(cursor, marker, field)?;
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(cursor.u32("integer-list value")?);
    }
    PmDcU32List::new(marker, metadata, values).ok_or_else(|| {
        CodecError::Malformed("Inventor PmDc integer list metadata disagrees with length".into())
    })
}

type PairedMapItems<V> = ([u32; 2], Vec<(PmDcReference, V)>);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(
    try_from = "PmDcPairedMapWire<V>",
    bound(deserialize = "V: Deserialize<'de>")
)]
pub(crate) struct PmDcPairedMap<V> {
    #[cfg(test)]
    clone_probe: PmDcListCloneProbe,
    items: Option<PairedMapItems<V>>,
}

#[derive(Serialize)]
struct PmDcPairedMapRef<'a, V> {
    metadata: Option<[u32; 2]>,
    entries: &'a [(PmDcReference, V)],
}

impl<V: Serialize> Serialize for PmDcPairedMap<V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PmDcPairedMapRef {
            metadata: self.metadata(),
            entries: self.entries(),
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct PmDcPairedMapWire<V> {
    metadata: Option<[u32; 2]>,
    entries: Vec<(PmDcReference, V)>,
}

impl<V> PmDcPairedMap<V> {
    pub(crate) fn new(
        metadata: Option<[u32; 2]>,
        entries: Vec<(PmDcReference, V)>,
    ) -> Option<Self> {
        let items = paired_items(metadata, entries).ok()?;
        Some(Self {
            #[cfg(test)]
            clone_probe: PmDcListCloneProbe,
            items,
        })
    }

    /// The map that carries no metadata and no entries.
    pub(crate) fn empty() -> Self {
        Self {
            #[cfg(test)]
            clone_probe: PmDcListCloneProbe,
            items: None,
        }
    }

    pub(crate) fn metadata(&self) -> Option<[u32; 2]> {
        self.items.as_ref().map(|(metadata, _)| *metadata)
    }

    pub(crate) fn entries(&self) -> &[(PmDcReference, V)] {
        self.items
            .as_ref()
            .map_or(&[][..], |(_, entries)| entries.as_slice())
    }
}

impl<V> From<PmDcPairedMap<V>> for PmDcPairedMapWire<V> {
    fn from(value: PmDcPairedMap<V>) -> Self {
        match value.items {
            None => Self {
                metadata: None,
                entries: Vec::new(),
            },
            Some((metadata, entries)) => Self {
                metadata: Some(metadata),
                entries,
            },
        }
    }
}

impl<V> TryFrom<PmDcPairedMapWire<V>> for PmDcPairedMap<V> {
    type Error = String;

    fn try_from(wire: PmDcPairedMapWire<V>) -> Result<Self, Self::Error> {
        Self::new(wire.metadata, wire.entries)
            .ok_or_else(|| "PmDc map metadata disagrees with length".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{content_header, reference_list, Cursor};
    use crate::test_support::truncation::displayed_truncation;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_core::decode::{DecodeContext, View};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;

    #[test]
    fn pmdc_utf16_local_ceiling_is_malformed_for_complete_payload() {
        let units = 1_048_577_u32;
        let mut bytes = units.to_le_bytes().to_vec();
        bytes.extend(std::iter::repeat_n(
            0_u8,
            usize::try_from(units).expect("length") * 2,
        ));
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("root");
        let error = Cursor::new(root)
            .utf16(&ctx, "name")
            .expect_err("local string ceiling");
        assert!(matches!(&error, CodecError::Malformed(detail)
            if detail.contains("UTF-16 length 1048577 exceeds 1048576")));
        assert!(ctx.resource_refusal().is_none());
        let truncated = units.to_le_bytes();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&truncated, &arena, &DecodePolicy::service())
                .expect("root");
        assert!(matches!(
            Cursor::new(root).utf16(&ctx, "name"),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn typed_lists_reject_marker_metadata_width_disagreement() {
        let reference = super::PmDcReference::from_packed(1);
        for (marker, metadata) in [
            (8, super::PmDcListMetadata::U32([0; 2])),
            (2, super::PmDcListMetadata::U16([0; 2])),
        ] {
            assert!(
                super::PmDcReferenceList::new(marker, Some(metadata.clone()), vec![reference])
                    .is_none()
            );
            assert!(super::PmDcU32List::new(marker, Some(metadata.clone()), vec![1]).is_none());
            let wire = cadmpeg_core::json!({"marker": marker, "metadata": metadata, "references": [reference]});
            assert!(json::from_value::<super::PmDcReferenceList>(wire).is_err());
            let wire = cadmpeg_core::json!({"marker": marker, "metadata": metadata, "values": [1]});
            assert!(json::from_value::<super::PmDcU32List>(wire).is_err());
        }
    }

    #[test]
    fn references_reject_high_indices_on_every_construction_path() {
        assert!(super::PmDcReference::new(0x8000_0000, false).is_none());
        assert!(super::PmDcReference::zip(vec![0x8000_0000], vec![false]).is_err());
        assert!(json::from_value::<super::PmDcReference>(
            cadmpeg_core::json!({"index": 2_147_483_648_u32, "qualified": false})
        )
        .is_err());
        for (packed, index, qualified) in [
            (0, 0, false),
            (0x8000_0000, 0, true),
            (u32::MAX, 0x7fff_ffff, true),
        ] {
            let reference = super::PmDcReference::from_packed(packed);
            assert_eq!(
                (reference.index(), reference.qualified()),
                (index, qualified)
            );
            assert_eq!(
                json::to_value(reference).expect("reference wire"),
                cadmpeg_core::json!({"index": index, "qualified": qualified})
            );
        }
    }

    #[test]
    fn pmdc_counted_lists_prove_extent() {
        for marker in [2_u16, 8] {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&marker.to_le_bytes());
            bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
            bytes.extend_from_slice(&1_000_000_u32.to_le_bytes());
            bytes.extend_from_slice(if marker == 8 { &[0; 4] } else { &[0; 8] });
            crate::test_support::test_fixtures::parse(&bytes, |_, root| {
                assert!(matches!(
                    reference_list(&mut Cursor::new(root), marker, "test"),
                    Err(CodecError::Malformed(_))
                ));
                assert!(matches!(
                    super::u32_list(&mut Cursor::new(root), marker, "test"),
                    Err(CodecError::Malformed(_))
                ));
            });
        }
    }

    #[test]
    fn context_lists_validate_the_extent_before_allocation() {
        let mut bytes = vec![2, 0, 0, 0x30];
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        crate::test_support::test_fixtures::parse(&bytes, |ctx, source| {
            assert!(matches!(
                super::reference_list_with_context(ctx, &mut Cursor::new(source), 2, "test"),
                Err(CodecError::Malformed(_))
            ));
            assert!(matches!(
                super::u32_list_with_context(ctx, &mut Cursor::new(source), 2, "test"),
                Err(CodecError::Malformed(_))
            ));
        });
        bytes[4..8].copy_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        crate::test_support::test_fixtures::parse(&bytes, |ctx, source| {
            let refs = super::reference_list_with_context(ctx, &mut Cursor::new(source), 2, "test")
                .expect("one bounded list value");
            assert_eq!(refs.references(), &[super::PmDcReference::from_packed(1)]);
            let values = super::u32_list_with_context(ctx, &mut Cursor::new(source), 2, "test")
                .expect("one bounded list value");
            assert_eq!(values.values(), &[1]);
        });
    }

    #[test]
    fn pmdc_counted_lists_read_one_entry() {
        let bytes = [
            2_u8, 0, 0, 0x30, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
        ];
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("test context");
        assert_eq!(
            reference_list(&mut Cursor::new(root), 2, "test")
                .expect("one reference")
                .references()
                .len(),
            1
        );
        assert!(super::u32_list(&mut Cursor::new(root), 2, "test").is_ok());
    }

    #[test]
    fn pmdc_utf16_decodes() {
        let bytes = [1_u8, 0, 0, 0, 0xac, 0x20];
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("PmDc string fits service policy");
        assert_eq!(
            Cursor::new(root)
                .utf16(&ctx, "name")
                .expect("valid PmDc string"),
            "€"
        );
    }

    #[test]
    fn truncated_scalar_reads_name_the_field() {
        let empty = &[];
        for (field, text) in [
            (
                "unit visibility",
                displayed_truncation(Cursor::new(View::over_retained(empty)).u8("unit visibility")),
            ),
            (
                "parameter tolerance",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).u16("parameter tolerance"),
                ),
            ),
            (
                "parameter terminal value",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).i16("parameter terminal value"),
                ),
            ),
            (
                "sketch state",
                displayed_truncation(Cursor::new(View::over_retained(empty)).u32("sketch state")),
            ),
            (
                "edge-item index reference value",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).i32("edge-item index reference value"),
                ),
            ),
            (
                "transform prefix",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).peek_u32("transform prefix"),
                ),
            ),
            (
                "content header next reference",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty))
                        .reference("content header next reference"),
                ),
            ),
        ] {
            assert_eq!(
                text,
                format!("truncated input during {field} at space 0 offset 0")
            );
        }
    }

    #[test]
    fn a_truncated_content_header_names_the_field_it_stopped_in() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&7_u32.to_le_bytes());
        bytes.extend_from_slice(&9_u16.to_le_bytes());
        let mut cursor = Cursor::new(View::over_retained(&bytes));
        assert_eq!(
            displayed_truncation(content_header(&mut cursor, 22)),
            "truncated input during content header next reference at space 0 offset 6"
        );
    }

    #[test]
    fn a_truncated_typed_list_names_its_preamble_field() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&8_u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
        let arena = DecodeArena::new();
        let text = match DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()) {
            Ok((_, root)) => {
                let mut cursor = Cursor::new(root);
                displayed_truncation(reference_list(&mut cursor, 8, "sketch entity array"))
            }
            Err(error) => error.to_string(),
        };
        assert_eq!(
            text,
            "truncated input during list count at space 0 offset 4"
        );
    }

    mod serialization;
}
