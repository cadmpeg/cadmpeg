// SPDX-License-Identifier: Apache-2.0
//! Common `PmDc` scalar, reference, content-header, and typed-list grammar.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::lower_hex;
use cadmpeg_core::CodecError;
use serde::{ser::SerializeStruct, Deserialize, Serialize};

use crate::reader::{Cursor, ListWords};

pub(crate) mod class_offsets;

/// An Inventor GUID whose first four bytes are `time_low` and whose last twelve
/// bytes are `tail`.
pub(crate) const fn guid_with_tail(time_low: u32, tail: [u8; 12]) -> [u8; 16] {
    let first = time_low.to_le_bytes();
    [
        first[0], first[1], first[2], first[3], tail[0], tail[1], tail[2], tail[3], tail[4],
        tail[5], tail[6], tail[7], tail[8], tail[9], tail[10], tail[11],
    ]
}

/// Builds an Inventor type identifier from the `time_low` field of its GUID.
pub(crate) const fn inventor_id(time_low: u32) -> [u8; 16] {
    guid_with_tail(
        time_low,
        [
            0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
        ],
    )
}

pub(crate) fn type_id_string(value: [u8; 16]) -> String {
    lower_hex(&value)
}

pub(crate) fn type_id_eq(hex: &str, value: [u8; 16]) -> bool {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let bytes = hex.as_bytes();
    bytes.len() == 32
        && value.iter().zip(bytes.chunks_exact(2)).all(|(&b, pair)| {
            matches!(pair, [hi, lo] if DIGITS.get(usize::from(b >> 4)) == Some(hi)
                && DIGITS.get(usize::from(b & 0xf)) == Some(lo))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct PmDcReference {
    index: ReferenceIndex,
    qualified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// One entry of a counted `PmDc` list: its JSON field, the cursor label, and the
/// text used when the metadata does not match the entries.
pub(crate) trait PmDcListItem: Sized {
    const FIELD: &'static str;
    const LABEL: &'static str;
    const DISAGREE: &'static str;

    fn read(cursor: &mut Cursor<'_>) -> Result<Self, CodecError>;
}

impl PmDcListItem for PmDcReference {
    const FIELD: &'static str = "references";
    const LABEL: &'static str = "reference-list entry";
    const DISAGREE: &'static str = "PmDc reference list metadata disagrees with length";

    fn read(cursor: &mut Cursor<'_>) -> Result<Self, CodecError> {
        cursor.reference(Self::LABEL)
    }
}

impl PmDcListItem for u32 {
    const FIELD: &'static str = "values";
    const LABEL: &'static str = "integer-list value";
    const DISAGREE: &'static str = "PmDc integer list metadata disagrees with length";

    fn read(cursor: &mut Cursor<'_>) -> Result<Self, CodecError> {
        cursor.u32(Self::LABEL)
    }
}

/// A counted list of `T`, carrying the marker its format prefixes it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PmDcTypedList<T> {
    marker: u16,
    items: Option<(PmDcListMetadata, Vec<T>)>,
}

pub(crate) type PmDcReferenceList = PmDcTypedList<PmDcReference>;
pub(crate) type PmDcU32List = PmDcTypedList<u32>;

impl<T> PmDcTypedList<T> {
    pub(crate) fn marker(&self) -> u16 {
        self.marker
    }

    pub(crate) fn metadata(&self) -> Option<&PmDcListMetadata> {
        self.items.as_ref().map(|(metadata, _)| metadata)
    }

    pub(crate) fn new(
        marker: u16,
        metadata: Option<PmDcListMetadata>,
        entries: Vec<T>,
    ) -> Option<Self> {
        if metadata
            .as_ref()
            .is_some_and(|value| !value.matches_marker(marker))
        {
            return None;
        }
        let items = paired_items(metadata, entries).ok()?;
        Some(Self { marker, items })
    }

    fn stored(&self) -> &[T] {
        match self.items.as_ref() {
            None => &[][..],
            Some((_, entries)) => entries.as_slice(),
        }
    }
}

impl PmDcTypedList<PmDcReference> {
    pub(crate) fn references(&self) -> &[PmDcReference] {
        self.stored()
    }

    #[cfg(test)]
    pub(crate) fn into_parts(self) -> (u16, Option<PmDcListMetadata>, Vec<PmDcReference>) {
        match self.items {
            None => (self.marker, None, Vec::new()),
            Some((metadata, references)) => (self.marker, Some(metadata), references),
        }
    }
}

impl PmDcTypedList<u32> {
    pub(crate) fn values(&self) -> &[u32] {
        self.stored()
    }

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

impl<T: PmDcListItem + Serialize> Serialize for PmDcTypedList<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (metadata, entries) = match self.items.as_ref() {
            None => (None, &[][..]),
            Some((metadata, entries)) => (Some(metadata), entries.as_slice()),
        };
        let mut fields = serializer.serialize_struct("PmDcTypedList", 3)?;
        fields.serialize_field("marker", &self.marker)?;
        fields.serialize_field("metadata", &metadata)?;
        fields.serialize_field(T::FIELD, &entries)?;
        fields.end()
    }
}

const LIST_FIELDS: &[&str] = &["marker", "metadata", "references", "values"];

impl<'de, T> Deserialize<'de> for PmDcTypedList<T>
where
    T: PmDcListItem + Deserialize<'de>,
{
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{Error, IgnoredAny, MapAccess, Visitor};

        struct ListVisitor<T>(std::marker::PhantomData<T>);

        impl<'de, T> Visitor<'de> for ListVisitor<T>
        where
            T: PmDcListItem + Deserialize<'de>,
        {
            type Value = PmDcTypedList<T>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("PmDc typed list")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut marker = None;
                let mut metadata = None;
                let mut entries = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "marker" => marker = Some(map.next_value()?),
                        "metadata" => metadata = map.next_value()?,
                        field if field == T::FIELD => entries = Some(map.next_value()?),
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                let marker = marker.ok_or_else(|| Error::missing_field("marker"))?;
                let entries = entries.ok_or_else(|| Error::missing_field(T::FIELD))?;
                PmDcTypedList::new(marker, metadata, entries)
                    .ok_or_else(|| Error::custom(T::DISAGREE))
            }
        }

        deserializer.deserialize_struct(
            "PmDcTypedList",
            LIST_FIELDS,
            ListVisitor(std::marker::PhantomData),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PmDcPairedReferenceList<M> {
    items: Option<(M, Vec<PmDcReference>)>,
}

impl<M> PmDcPairedReferenceList<M> {
    pub(crate) fn new(metadata: Option<M>, references: Vec<PmDcReference>) -> Option<Self> {
        let items = paired_items(metadata, references).ok()?;
        Some(Self { items })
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
        Self { items: None }
    }
}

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

/// The common header, flags, and version-dependent values of an entity record.
pub(crate) struct EntityHead {
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    pub(crate) values: Vec<u32>,
}

impl EntityHead {
    pub(crate) fn read(
        cursor: &mut Cursor<'_>,
        version: u8,
        flags_field: &'static str,
        value_field: &'static str,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            header: content_header(cursor, version)?,
            entity_flags: cursor.u32(flags_field)?,
            values: entity_values(cursor, version, value_field)?,
        })
    }

    pub(crate) fn read_body(
        cursor: &mut Cursor<'_>,
        version: u8,
        flags_field: &'static str,
        value_field: &'static str,
    ) -> Result<(u32, Vec<u32>), CodecError> {
        Ok((
            cursor.u32(flags_field)?,
            entity_values(cursor, version, value_field)?,
        ))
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

pub(crate) fn state_content_header(
    cursor: &mut Cursor<'_>,
    version: u8,
) -> Result<PmDcContentHeader, CodecError> {
    header_with_stamps(cursor, version, 0)
}

/// A record that starts with a state content header and a signed state word,
/// then `body`, and ends when `label` has no trailing bytes.
pub(crate) fn parse_state_record<T>(
    source: View<'_>,
    version: u8,
    state_field: &'static str,
    label: &'static str,
    body: impl FnOnce(&mut Cursor<'_>, PmDcContentHeader, i32) -> Result<T, CodecError>,
) -> Result<T, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let state = cursor.u32(state_field)?.cast_signed();
    let value = body(&mut cursor, header, state)?;
    cursor.finish(label)?;
    Ok(value)
}

pub(crate) fn header_with_stamps(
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
    let mut stamps = Vec::new();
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

fn typed_list<T: PmDcListItem>(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcTypedList<T>, CodecError> {
    let (count, metadata) = list_preamble(cursor, marker, field)?;
    let entries = (0..count)
        .map(|_| T::read(cursor))
        .collect::<Result<Vec<_>, _>>()?;
    PmDcTypedList::new(marker, metadata, entries)
        .ok_or_else(|| CodecError::malformed(format_args!("Inventor {}", T::DISAGREE)))
}

pub(crate) fn reference_list(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcReferenceList, CodecError> {
    typed_list(cursor, marker, field)
}

pub(crate) fn u32_list(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcU32List, CodecError> {
    typed_list(cursor, marker, field)
}

/// The head of a list of 4-byte entries.
fn list_preamble(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<(usize, Option<PmDcListMetadata>), CodecError> {
    if marker == 8 {
        cursor.list_head(marker, 4, field, |cursor, field| {
            cursor.u16_array(field).map(PmDcListMetadata::U16)
        })
    } else {
        cursor.list_head(marker, 4, field, |cursor, field| {
            cursor.u32_array(field).map(PmDcListMetadata::U32)
        })
    }
}

pub(crate) fn paired_map<V>(
    cursor: &mut Cursor<'_>,
    entry_bytes: usize,
    label: &'static str,
    key_label: &'static str,
    mut read_value: impl FnMut(&mut Cursor<'_>) -> Result<V, CodecError>,
    disagree: &'static str,
) -> Result<PmDcPairedMap<V>, CodecError> {
    let (count, metadata) = cursor.list_head(6, entry_bytes, label, Cursor::u32_array)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let key = cursor.reference(key_label)?;
        entries.push((key, read_value(cursor)?));
    }
    PmDcPairedMap::new(metadata, entries).ok_or_else(|| CodecError::malformed(disagree))
}

type PairedMapItems<V> = ([u32; 2], Vec<(PmDcReference, V)>);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(
    try_from = "PmDcPairedMapWire<V>",
    bound(deserialize = "V: Deserialize<'de>")
)]
pub(crate) struct PmDcPairedMap<V> {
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
        Some(Self { items })
    }

    pub(crate) fn empty() -> Self {
        Self { items: None }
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

const WORK_PLANE_FRAME_MARKER: u32 = 0x203;

pub(crate) fn frame_marker(
    cursor: &mut Cursor<'_>,
    field: &'static str,
) -> Result<bool, CodecError> {
    let marker = cursor.peek_u32(field)? == WORK_PLANE_FRAME_MARKER;
    if marker {
        cursor.u32(field)?;
    }
    Ok(marker)
}

pub(crate) fn state_source_index(payload: View<'_>, version: u8) -> Result<u32, CodecError> {
    Ok(state_content_header(&mut Cursor::new(payload), version)?.source_index)
}

pub(crate) fn pmdc_reference(
    view: &mut View<'_>,
    field: &'static str,
) -> Result<PmDcReference, CodecError> {
    let value = crate::reader::u32(view, field)?;
    Ok(PmDcReference::from_packed(value))
}

impl<'a> Cursor<'a> {
    pub(crate) fn reference(&mut self, field: &'static str) -> Result<PmDcReference, CodecError> {
        pmdc_reference(&mut self.view, field)
    }

    pub(crate) fn references<const N: usize>(
        &mut self,
        field: &'static str,
    ) -> Result<[PmDcReference; N], CodecError> {
        let mut items = [PmDcReference::from_packed(0); N];
        for item in &mut items {
            *item = self.reference(field)?;
        }
        Ok(items)
    }

    pub(crate) fn paired_reference_list<M>(
        &mut self,
        kind: u16,
        field: &'static str,
        words: ListWords<'a, M>,
    ) -> Result<PmDcPairedReferenceList<M>, CodecError> {
        let (count, metadata) = self.list_head(kind, 4, field, words)?;
        let references = (0..count)
            .map(|_| self.reference(field))
            .collect::<Result<_, _>>()?;
        PmDcPairedReferenceList::new(metadata, references).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} {field} metadata disagrees with length",
                self.scope
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{reference_list, Cursor};
    use cadmpeg_core::decode::View;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_guid_is_its_time_low_then_one_tail() {
        assert_eq!(
            super::inventor_id(0x9087_4d26),
            [
                0x26, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63,
                0xdc, 0x09,
            ]
        );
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
    fn typed_list_wires_name_entries_and_allow_absent_metadata() {
        let reference = super::PmDcReference::from_packed(1);
        let references = super::PmDcReferenceList::new(
            2,
            Some(super::PmDcListMetadata::U32([1, 2])),
            vec![reference],
        )
        .expect("reference list");
        let reference_wire = json::to_value(&references).expect("reference wire");
        assert_eq!(
            reference_wire["references"],
            cadmpeg_core::json!([reference])
        );
        assert!(reference_wire.get("values").is_none());
        let values =
            super::PmDcU32List::new(2, Some(super::PmDcListMetadata::U32([1, 2])), vec![7])
                .expect("integer list");
        let value_wire = json::to_value(&values).expect("integer wire");
        assert_eq!(value_wire["values"], cadmpeg_core::json!([7]));
        assert!(value_wire.get("references").is_none());
        let missing = json::from_value::<super::PmDcReferenceList>(
            cadmpeg_core::json!({"marker": 2, "references": []}),
        )
        .expect("absent reference metadata defaults to None");
        assert!(missing.metadata().is_none() && missing.references().is_empty());
        let missing = json::from_value::<super::PmDcU32List>(
            cadmpeg_core::json!({"marker": 2, "values": []}),
        )
        .expect("absent integer metadata defaults to None");
        assert!(missing.metadata().is_none() && missing.values().is_empty());
        let empty = json::from_value::<super::PmDcReferenceList>(
            cadmpeg_core::json!({"marker": 2, "metadata": null, "references": []}),
        )
        .expect("null reference metadata");
        assert!(empty.metadata().is_none() && empty.references().is_empty());
        let empty = json::from_value::<super::PmDcU32List>(
            cadmpeg_core::json!({"marker": 2, "metadata": null, "values": []}),
        )
        .expect("null integer metadata");
        assert!(empty.metadata().is_none() && empty.values().is_empty());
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
    fn counted_lists_keep_their_kind_metadata_and_entries() {
        for (kind, metadata, stored) in [
            (
                2_u16,
                super::PmDcListMetadata::U32([5, 6]),
                &[5, 0, 0, 0, 6, 0, 0, 0][..],
            ),
            (8, super::PmDcListMetadata::U16([5, 6]), &[5, 0, 6, 0]),
        ] {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&kind.to_le_bytes());
            bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(stored);
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            let source = View::over_retained(&bytes);
            let references = reference_list(&mut Cursor::new(source), kind, "test");
            assert_eq!(
                references.ok(),
                super::PmDcReferenceList::new(
                    kind,
                    Some(metadata.clone()),
                    vec![super::PmDcReference::from_packed(1)]
                )
            );
            let values = super::u32_list(&mut Cursor::new(source), kind, "test");
            assert_eq!(
                values.ok(),
                super::PmDcU32List::new(kind, Some(metadata), vec![1])
            );
        }
    }

    #[test]
    fn list_readers_reject_bogus_declared_counts_and_truncated_input() {
        let mut bogus = Vec::new();
        bogus.extend_from_slice(&0_u16.to_le_bytes());
        bogus.extend_from_slice(&0x3000_u16.to_le_bytes());
        bogus.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(reference_list(&mut Cursor::new(View::over_retained(&bogus)), 0, "test").is_err());
        assert!(super::u32_list(&mut Cursor::new(View::over_retained(&bogus)), 0, "test").is_err());
        for end in 0..bogus.len() {
            let view = View::over_retained(&bogus[..end]);
            assert!(reference_list(&mut Cursor::new(view), 0, "test").is_err());
            assert!(super::u32_list(&mut Cursor::new(view), 0, "test").is_err());
        }
    }
}
