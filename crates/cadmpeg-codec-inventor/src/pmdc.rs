// SPDX-License-Identifier: Apache-2.0
//! Common `PmDc` scalar, reference, content-header, and typed-list grammar.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::lower_hex;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::reader::Cursor;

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

/// Builds an Inventor type identifier from the `time_low` field of its GUID.
pub(crate) const fn inventor_id(time_low: u32) -> [u8; 16] {
    let first = time_low.to_le_bytes();
    [
        first[0], first[1], first[2], first[3], 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc,
        0x06, 0x63, 0xdc, 0x09,
    ]
}

pub(crate) fn type_id_string(value: [u8; 16]) -> String {
    lower_hex(&value)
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
    let references = (0..count)
        .map(|_| cursor.reference("reference-list entry"))
        .collect::<Result<_, _>>()?;
    PmDcReferenceList::new(marker, metadata, references).ok_or_else(|| {
        CodecError::malformed("Inventor PmDc reference list metadata disagrees with length")
    })
}

pub(crate) fn u32_list(
    cursor: &mut Cursor<'_>,
    marker: u16,
    field: &str,
) -> Result<PmDcU32List, CodecError> {
    let (count, metadata) = list_preamble(cursor, marker, field)?;
    let values = (0..count)
        .map(|_| cursor.u32("integer-list value"))
        .collect::<Result<_, _>>()?;
    PmDcU32List::new(marker, metadata, values).ok_or_else(|| {
        CodecError::malformed("Inventor PmDc integer list metadata disagrees with length")
    })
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
