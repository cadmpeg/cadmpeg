// SPDX-License-Identifier: Apache-2.0
//! Parse the modern SPLMSSTR header and legacy Compound File Binary wrapper.
//!
//! A modern NX part begins with the eight-byte `SPLMSSTR` signature. Legacy NX
//! parts use a Compound File Binary envelope whose directory contains the
//! `UG_PART/UG_PART` stream. Modern container integers are little-endian.
//! Directory entries name `/Root/...` paths and may carry an in-bounds file
//! offset and size. [`crate::parasolid`] uses the canonical modern
//! `/Root/UG_PART/UG_PART` span or the opened legacy `UG_PART/UG_PART` stream
//! to locate Parasolid data.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::container::ContainerRole;

mod extref_entries;
pub(crate) mod extref_handles;
pub(crate) mod extref_slot;
pub(crate) mod linked_parts;
pub(crate) mod part_header;
use extref_handles::ExtrefHandles;
use linked_parts::LinkedParts;
use part_header::PartHeader;
pub(crate) mod entry_ref;
pub(crate) mod membership;
use entry_ref::EntryRef;
use membership::ObjectIdMembers;

pub(crate) mod source_image;
use source_image::SourceImage;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use cadmpeg_container::compound::{CompoundEntry, CompoundPrefixProbe, CompoundSnapshot};
use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Part;
use twox_hash::XxHash32;

use crate::layout::directory_entry as dir_entry;
use crate::layout::directory_file_payload as file_payload;
use crate::layout::legacy_ugii_payload_prefix;
use crate::layout::segment_stream_wrapper as stream_wrapper;
use crate::layout::segment_stream_wrapper_a0 as wrapper_a0;
use crate::layout::segment_stream_wrapper_c0_33 as wrapper_c0_33;
use crate::layout::segment_stream_wrapper_c0_45 as wrapper_c0_45;
use crate::layout::segment_stream_wrapper_c0_57 as wrapper_c0_57;
use crate::layout::splmsstr_header as splmsstr;
use crate::layout::ug_part_segment_index_row as index_row;
use crate::loss::NxLossCode;
use crate::om::payload_sections::LEGACY_UGII_PREFIX;

pub(crate) const MAGIC: &[u8; 8] = &splmsstr::MAGIC_VALUE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirEntry {
    pub(crate) name: String,
    pub(crate) region: Region,
    pub(crate) body: DirEntryBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirEntryBody {
    Directory,
    File { offset: u64, len: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Region {
    Header,
    Footer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryContent {
    Directory,
    PartPayload,
    ActiveBodyIndex,
    FastLoadStructure,
    FastLoadJt,
    DisplayJt,
    ExternalReferences,
    SaveToggleInfo,
    PreviewImage,
    ModelViewImage,
    /// A picture that was put into the part.
    PartImage,
    MaterialTexture,
    Arrangements,
    PartAttributes,
    AssetCatalog,
    NamedOpaqueStream,
}

impl EntryContent {
    pub(crate) fn role(self) -> ContainerRole {
        match self {
            Self::Directory => ContainerRole::Directory,
            Self::PartPayload => ContainerRole::PartPayload,
            Self::ActiveBodyIndex => ContainerRole::ActiveBodyIndex,
            Self::FastLoadStructure => ContainerRole::FastLoadStructure,
            Self::FastLoadJt => ContainerRole::FastLoadJt,
            Self::DisplayJt => ContainerRole::DisplayJt,
            Self::ExternalReferences => ContainerRole::ExternalReferences,
            Self::SaveToggleInfo => ContainerRole::SaveToggleInfo,
            Self::PreviewImage => ContainerRole::PreviewImage,
            Self::ModelViewImage | Self::PartImage => ContainerRole::Image,
            Self::MaterialTexture => ContainerRole::MaterialTexture,
            Self::Arrangements => ContainerRole::Arrangements,
            Self::PartAttributes => ContainerRole::PartAttributes,
            Self::AssetCatalog => ContainerRole::AssetCatalog,
            Self::NamedOpaqueStream => ContainerRole::NamedOpaqueStream,
        }
    }

    pub(crate) fn retains_opaque_payload_at(self, container_only: bool) -> bool {
        self.retains_opaque_payload()
            || (container_only && matches!(self, Self::ModelViewImage | Self::PartImage))
    }

    pub(crate) fn retains_opaque_payload(self) -> bool {
        matches!(
            self,
            Self::FastLoadStructure
                | Self::FastLoadJt
                | Self::SaveToggleInfo
                | Self::NamedOpaqueStream
        )
    }
    pub(crate) fn label(self) -> &'static str {
        self.role().as_str()
    }
}

impl DirEntry {
    pub(crate) fn file_span(&self) -> Option<(u64, u64)> {
        match self.body {
            DirEntryBody::Directory => None,
            DirEntryBody::File { offset, len } => Some((offset, len)),
        }
    }

    pub(crate) fn payload_in<'a>(&self, data: &'a [u8]) -> Option<(u64, &'a [u8])> {
        let (offset, len) = self.file_span()?;
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        Some((offset, data.get(start..end)?))
    }

    pub(crate) fn content(&self) -> EntryContent {
        match self.body {
            DirEntryBody::Directory => EntryContent::Directory,
            DirEntryBody::File { .. } => match self.name.as_str() {
                "/Root/UG_PART/UG_PART" => EntryContent::PartPayload,
                "/Root/FastLoad/RMFastLoad" => EntryContent::ActiveBodyIndex,
                "/Root/FastLoad/Structure" => EntryContent::FastLoadStructure,
                "/Root/FastLoad/JT" => EntryContent::FastLoadJt,
                "/Root/UG_PART/DisplayJT" => EntryContent::DisplayJt,
                "/Root/UG_PART/LastSavedToggleInfoStream" => EntryContent::SaveToggleInfo,
                "/Root/images/preview" => EntryContent::PreviewImage,
                "/Root/part/arrangements" => EntryContent::Arrangements,
                "/Root/part/attrs" => EntryContent::PartAttributes,
                "/Root/qafmetadata" => EntryContent::AssetCatalog,
                name if name.ends_with("/ExternalReferences") => EntryContent::ExternalReferences,
                name if name.starts_with("/Root/materialsTif/") => EntryContent::MaterialTexture,
                name if model_view_name(name).is_some() => EntryContent::ModelViewImage,
                name if part_image_name(name).is_some() => EntryContent::PartImage,
                _ => EntryContent::NamedOpaqueStream,
            },
        }
    }
}

pub(crate) fn model_view_name(path: &str) -> Option<&str> {
    path.strip_prefix("/Root/images/model_views/")
        .filter(|view| !view.is_empty() && !view.contains('/'))
}

pub(crate) fn part_image_name(path: &str) -> Option<&str> {
    path.strip_prefix("/Root/display/images/")
        .filter(|name| !name.is_empty() && !name.contains('/'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SegmentIndexRow {
    /// First little-endian row word.
    pub(crate) type_code: u32,
    /// Second little-endian row word.
    pub(crate) subtype_code: u32,
    /// Third little-endian row word.
    pub(crate) value: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentIndex<'a> {
    /// Complete 12-byte rows before the declared table end.
    rows: &'a [u8],
    padding: &'a [u8],
}

impl<'a> SegmentIndex<'a> {
    pub(crate) fn row(&self, ordinal: usize) -> Option<SegmentIndexRow> {
        let start = ordinal.checked_mul(index_row::LEN)?;
        let end = start.checked_add(index_row::LEN)?;
        let bytes = self.rows.get(start..end)?;
        Self::parse_row(bytes)
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = SegmentIndexRow> + 'a {
        self.rows
            .chunks_exact(index_row::LEN)
            .filter_map(Self::parse_row)
    }

    fn parse_row(bytes: &[u8]) -> Option<SegmentIndexRow> {
        Some(SegmentIndexRow {
            type_code: View::u32_le_at(bytes, index_row::TYPE_CODE)?,
            subtype_code: View::u32_le_at(bytes, index_row::SUBTYPE_CODE)?,
            value: View::u32_le_at(bytes, index_row::VALUE)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SegmentStreamWrapper {
    pub(crate) row_ordinal: usize,
    pub(crate) word_ordinal: usize,
    pub(crate) wrapper_offset: usize,
    pub(crate) wrapper_byte_len: usize,
    pub(crate) zlib_offset: usize,
    pub(crate) compressed_byte_len: usize,
    pub(crate) strict: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RmFastLoadObjectIdTable {
    pub(crate) registry_offset: usize,
    pub(crate) count_offset: usize,
    pub(crate) object_ids: ObjectIdMembers<u32>,
}

impl RmFastLoadObjectIdTable {
    pub(crate) fn member_offset(&self, ordinal: usize) -> Option<usize> {
        ordinal
            .checked_mul(4_usize)
            .and_then(|bytes| bytes.checked_add(4_usize))
            .and_then(|offset| self.count_offset.checked_add(offset))
    }
}

impl Region {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Region::Header => "HEADER",
            Region::Footer => "FOOTER",
        }
    }
}

pub(crate) fn indexed_om_search_bound_reason(entry_name: &str) -> String {
    format!(
        "The indexed object-model section search in {entry_name} reached its work bound of {}; \
         its remaining sections were skipped.",
        crate::om::MAX_INDEXED_SECTION_REGISTRY_WORK,
    )
}

impl<'a> Container<'a> {
    pub(crate) fn deviation_losses(&self) -> Vec<LossNote> {
        let note = |deviation: &str| NxLossCode::ContainerNoncanonical.note(deviation.to_owned());
        match &self.layout {
            ContainerLayout::LegacyCfb { deviations, .. } => {
                deviations.iter().map(|deviation| note(deviation)).collect()
            }
            ContainerLayout::Modern {
                part_offset,
                header_checksum,
                footer,
                ..
            } => {
                let offset = self
                    .entries
                    .iter()
                    .find(|entry| entry.name == PART_ENTRY)
                    .and_then(DirEntry::file_span)
                    .filter(|(offset, _)| offset != part_offset)
                    .map(|(offset, _)| {
                        note(&format!(
                            "The header states the part content at offset {part_offset}, and the directory entry states {offset}; the directory entry is used"
                        ))
                    });
                let checksums = [
                    (Region::Header, *header_checksum),
                    (Region::Footer, footer.map(|footer| footer.checksum)),
                ]
                .into_iter()
                .filter_map(|(region, checksum)| Some((region, checksum?)))
                .filter(|(_, checksum)| checksum.stated != checksum.computed)
                .map(|(region, checksum)| {
                    note(&format!(
                        "The {} directory states the checksum {:08x}, and its bytes give {:08x}; the directory is read as it stands",
                        region.label(),
                        checksum.stated,
                        checksum.computed
                    ))
                });
                offset.into_iter().chain(checksums).collect()
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self {
            data: SourceImage::Owned(Vec::new()),
            layout: ContainerLayout::Modern {
                version: 0,
                part_offset: 0,
                header_checksum: None,
                footer: None,
            },
            entries: Vec::new(),
            fastload_table: None,
            indexed_section_layouts: OnceLock::new(),
            om_section_cache: OnceLock::new(),
        }
    }
    pub(crate) fn entry_count(&self, region: Region) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.region == region)
            .count()
    }

    pub(crate) fn has_external_references(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.content() == EntryContent::ExternalReferences)
    }

    fn bounded_entry_slice(&self, offset: u64, byte_len: Option<u64>) -> Option<&[u8]> {
        let offset = usize::try_from(offset).ok()?;
        let requested_end = match byte_len {
            Some(byte_len) => Some(offset.checked_add(usize::try_from(byte_len).ok()?)?),
            None => None,
        };
        let owner_end = self
            .entries
            .iter()
            .filter_map(|entry| {
                let (start, entry_byte_len) = entry.file_span()?;
                let start = usize::try_from(start).ok()?;
                let entry_end = start.checked_add(usize::try_from(entry_byte_len).ok()?)?;
                let encloses = match requested_end {
                    Some(end) => start <= offset && end <= entry_end,
                    None => start <= offset && offset < entry_end,
                };
                encloses.then_some(entry_end)
            })
            .min()?;
        self.data.get(offset..requested_end.unwrap_or(owner_end))
    }

    pub(crate) fn bounded_entry_bytes(&self, offset: u64, byte_len: u64) -> Option<&[u8]> {
        self.bounded_entry_slice(offset, Some(byte_len))
    }

    pub(crate) fn bounded_entry_tail(&self, offset: u64) -> Option<&[u8]> {
        self.bounded_entry_slice(offset, None)
    }

    /// The directory entry of the part content.
    pub(crate) fn part_entry(&self) -> Option<&DirEntry> {
        self.entries
            .iter()
            .find(|entry| entry.name == "/Root/UG_PART/UG_PART" && entry.file_span().is_some())
    }

    pub(crate) fn segment_index(&self) -> Option<(&DirEntry, SegmentIndex<'_>)> {
        const TWO_INDEX_ROWS: usize = index_row::LEN * 2;
        let entry = self.part_entry()?;
        let (_, payload) = entry.payload_in(&self.data)?;
        let row_one = payload.get(index_row::LEN..TWO_INDEX_ROWS)?;
        let type_code = View::u32_le_at(row_one, index_row::TYPE_CODE)?;
        let subtype_code = View::u32_le_at(row_one, index_row::SUBTYPE_CODE)?;
        let byte_len = usize::try_from(View::u32_le_at(row_one, index_row::VALUE)?).ok()?;
        if type_code != 1
            || subtype_code != 1
            || !(TWO_INDEX_ROWS..=payload.len()).contains(&byte_len)
        {
            return None;
        }
        let complete_len = byte_len
            .checked_div(index_row::LEN)?
            .checked_mul(index_row::LEN)?;
        let rows = payload.get(..complete_len)?;
        rows.chunks_exact(index_row::LEN)
            .try_for_each(|row| SegmentIndex::parse_row(row).map(|_| ()))?;
        Some((
            entry,
            SegmentIndex {
                rows,
                padding: &payload[complete_len..byte_len],
            },
        ))
    }

    pub(crate) fn segment_stream_wrappers(
        &self,
    ) -> impl Iterator<Item = SegmentStreamWrapper> + '_ {
        let source = (|| {
            let (entry, index) = self.segment_index()?;
            let (entry_offset, payload) = entry.payload_in(&self.data)?;
            let entry_start = usize::try_from(entry_offset).ok()?;
            Some((index, payload, entry_start))
        })();
        source
            .into_iter()
            .flat_map(|(index, payload, entry_start)| {
                index
                    .rows()
                    .enumerate()
                    .flat_map(move |(row_ordinal, row)| {
                        [row.type_code, row.subtype_code, row.value]
                            .into_iter()
                            .enumerate()
                            .filter_map(move |(word_ordinal, relative)| {
                                let relative = usize::try_from(relative).ok()?;
                                let wrapper = payload.get(relative..)?;
                                let wrapper_word =
                                    View::u32_le_at(wrapper, stream_wrapper::MARKER)?;
                                let extension = usize::try_from(wrapper_word & 0x3fff_ffff).ok()?;
                                let compressed_word =
                                    View::u32_le_at(wrapper, stream_wrapper::COMPRESSED_BYTE_LEN)?;
                                let compressed_byte_len = usize::try_from(compressed_word).ok()?;
                                let strict = wrapper_word == 0xa000_0000
                                    || (wrapper_word & 0xc000_0000) == 0xc000_0000;
                                let wrapper_byte_len = if wrapper_word == 0xa000_0000 {
                                    (View::u32_le_at(wrapper, wrapper_a0::DUPLICATE_BYTE_LEN)?
                                        == compressed_word
                                        && View::u32_le_at(wrapper, wrapper_a0::ZERO)?
                                            == wrapper_a0::ZERO_VALUE)
                                        .then_some(wrapper_a0::LEN)?
                                } else {
                                    match wrapper_word & 0xc000_0000 {
                                        0x8000_0000 => {
                                            stream_wrapper::LEN.checked_add(extension)?
                                        }
                                        0xc000_0000 => {
                                            let fixed = match (
                                                View::u32_le_at(
                                                    wrapper,
                                                    wrapper_c0_33::HEADER_CODE,
                                                )?,
                                                View::u16_le_at(wrapper, wrapper_c0_33::VERSION)?,
                                            ) {
                                                (
                                                    wrapper_c0_33::HEADER_CODE_VALUE,
                                                    wrapper_c0_33::VERSION_VALUE,
                                                ) if View::u32_le_at(
                                                    wrapper,
                                                    wrapper_c0_33::ZERO,
                                                )? == wrapper_c0_33::ZERO_VALUE =>
                                                {
                                                    wrapper_c0_33::LEN
                                                }
                                                (
                                                    wrapper_c0_45::HEADER_CODE_VALUE,
                                                    wrapper_c0_45::VERSION_VALUE,
                                                ) if View::u32_le_at(
                                                    wrapper,
                                                    wrapper_c0_45::DUPLICATE_BYTE_LEN,
                                                )? == compressed_word =>
                                                {
                                                    wrapper_c0_45::LEN
                                                }
                                                (
                                                    wrapper_c0_57::HEADER_CODE_VALUE,
                                                    wrapper_c0_57::VERSION_VALUE,
                                                ) if View::u32_le_at(
                                                    wrapper,
                                                    wrapper_c0_57::ZERO,
                                                )? == wrapper_c0_57::ZERO_VALUE =>
                                                {
                                                    wrapper_c0_57::LEN
                                                }
                                                _ => return None,
                                            };
                                            fixed.checked_add(extension)?
                                        }
                                        _ => return None,
                                    }
                                };
                                let zlib_relative = relative.checked_add(wrapper_byte_len)?;
                                let compressed_end =
                                    zlib_relative.checked_add(compressed_byte_len)?;
                                (compressed_byte_len >= 2 && compressed_end <= payload.len())
                                    .then_some(SegmentStreamWrapper {
                                        row_ordinal,
                                        word_ordinal,
                                        wrapper_offset: entry_start.checked_add(relative)?,
                                        wrapper_byte_len,
                                        zlib_offset: entry_start.checked_add(zlib_relative)?,
                                        compressed_byte_len,
                                        strict,
                                    })
                            })
                    })
            })
    }

    pub(crate) fn om_sections(
        &self,
    ) -> Result<Vec<(EntryRef<'_>, crate::om::Section<'_>)>, CodecError> {
        let framed_cache = if let Some(cache) = self.om_section_cache.get() {
            cache
        } else {
            let cache = match &self.data {
                SourceImage::Borrowed(view) => {
                    let bytes = view.window();
                    let bytes: &'a [u8] = bytes;
                    let (sections, _) = parse_framed_section_cache(bytes, &self.entries, false)?;
                    FramedSectionCache::Borrowed {
                        sections,
                        history: OnceLock::new(),
                    }
                }
                SourceImage::Owned(bytes) => {
                    let (sections, layouts) =
                        parse_framed_section_cache(bytes, &self.entries, true)?;
                    drop(sections);
                    FramedSectionCache::Owned {
                        layouts,
                        history: OnceLock::new(),
                    }
                }
            };
            self.om_section_cache.get_or_init(|| cache)
        };
        let mut result = Vec::new();
        match framed_cache {
            FramedSectionCache::Borrowed { sections, .. } => {
                for (entry_index, section) in sections {
                    if let Some(entry) = EntryRef::new(&self.entries, *entry_index) {
                        result.push((entry, section.clone()));
                    }
                }
            }
            FramedSectionCache::Owned { layouts, .. } => {
                for (entry_index, layout) in layouts {
                    if let Some(entry) = EntryRef::new(&self.entries, *entry_index) {
                        result.push((entry, layout.materialize()));
                    }
                }
            }
        }
        Ok(result)
    }

    fn indexed_section_cache(&self) -> &IndexedSectionCache<'a> {
        if let Some(cache) = self.indexed_section_layouts.get() {
            return cache;
        }
        let cache = match &self.data {
            SourceImage::Borrowed(view) => {
                let bytes = view.window();
                let bytes: &'a [u8] = bytes;
                let (sections, _, bounded_entries) =
                    parse_indexed_section_cache(bytes, &self.entries, false);
                let mut blocks = BTreeMap::new();
                for (section_ordinal, (entry_index, section)) in sections.iter().enumerate() {
                    let Some((control, _, records)) = section.as_offset_only() else {
                        continue;
                    };
                    let entry_offset = self
                        .entries
                        .get(*entry_index)
                        .and_then(crate::container::DirEntry::file_span)
                        .map_or(0, |(offset, _)| offset);
                    if let Some(abs_control) =
                        crate::om::checked_relocate(entry_offset, control.offset)
                    {
                        blocks.insert(
                            OffsetBlockId::mint(section_ordinal, 0),
                            (control.bytes, abs_control),
                        );
                    }
                    for (ordinal, block) in (1_usize..).zip(records) {
                        if let Some(abs_block) =
                            crate::om::checked_relocate(entry_offset, block.offset)
                        {
                            blocks.insert(
                                OffsetBlockId::mint(section_ordinal, ordinal),
                                (block.bytes, abs_block),
                            );
                        }
                    }
                }
                let control_forms = sections
                    .iter()
                    .map(|(_, section)| {
                        section.as_offset_only().and_then(|(control, _, records)| {
                            crate::om::offset_store_control_form(
                                control.bytes,
                                records.first().map(|record| record.bytes),
                            )
                        })
                    })
                    .collect();
                IndexedSectionCache::Borrowed {
                    sections,
                    blocks,
                    control_forms,
                    bounded_entries,
                }
            }
            SourceImage::Owned(bytes) => {
                let (_, layouts, bounded_entries) =
                    parse_indexed_section_cache(bytes, &self.entries, true);
                let control_forms = layouts
                    .iter()
                    .map(|(_, layout)| {
                        let section = layout.materialize();
                        section.as_offset_only().and_then(|(control, _, records)| {
                            crate::om::offset_store_control_form(
                                control.bytes,
                                records.first().map(|record| record.bytes),
                            )
                        })
                    })
                    .collect();
                IndexedSectionCache::Owned {
                    layouts,
                    control_forms,
                    bounded_entries,
                }
            }
        };
        self.indexed_section_layouts.get_or_init(|| cache)
    }

    pub(crate) fn bounded_indexed_om_entries(&self) -> Vec<&DirEntry> {
        let (IndexedSectionCache::Borrowed {
            bounded_entries, ..
        }
        | IndexedSectionCache::Owned {
            bounded_entries, ..
        }) = self.indexed_section_cache();
        bounded_entries
            .iter()
            .filter_map(|index| self.entries.get(*index))
            .collect()
    }

    pub(crate) fn bounded_indexed_om_entry_indices(&self) -> std::collections::BTreeSet<usize> {
        let (IndexedSectionCache::Borrowed {
            bounded_entries, ..
        }
        | IndexedSectionCache::Owned {
            bounded_entries, ..
        }) = self.indexed_section_cache();
        bounded_entries.iter().copied().collect()
    }

    pub(crate) fn offset_store_control_forms(
        &self,
    ) -> &[Option<crate::om::OffsetStoreControlForm>] {
        let (IndexedSectionCache::Borrowed { control_forms, .. }
        | IndexedSectionCache::Owned { control_forms, .. }) = self.indexed_section_cache();
        control_forms.as_slice()
    }

    pub(crate) fn indexed_om_sections(&self) -> Vec<(EntryRef<'_>, crate::om::IndexedSection<'_>)> {
        let mut result = Vec::new();
        match self.indexed_section_cache() {
            IndexedSectionCache::Borrowed { sections, .. } => {
                for (entry_index, section) in sections {
                    if let Some(entry) = EntryRef::new(&self.entries, *entry_index) {
                        result.push((entry, section.clone()));
                    }
                }
            }
            IndexedSectionCache::Owned { layouts, .. } => {
                for (entry_index, layout) in layouts {
                    if let Some(entry) = EntryRef::new(&self.entries, *entry_index) {
                        result.push((entry, layout.materialize()));
                    }
                }
            }
        }
        result
    }

    pub(crate) fn cached_offset_data_block_bytes(
        &self,
    ) -> Option<&BTreeMap<String, (&'a [u8], u64)>> {
        self.indexed_section_layouts
            .get()
            .and_then(|cache| match cache {
                IndexedSectionCache::Borrowed { blocks, .. } => Some(blocks),
                IndexedSectionCache::Owned { .. } => None,
            })
    }

    pub(crate) fn external_reference_paths(&self) -> Vec<String> {
        self.external_reference_strings()
            .into_iter()
            .map(|(_, _, path)| path)
            .collect()
    }

    pub(crate) fn external_reference_entry_keys(&self) -> BTreeMap<usize, String> {
        let mut indices_by_name = BTreeMap::<&str, Vec<usize>>::new();
        let mut all_names = std::collections::BTreeSet::<&str>::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.content() != EntryContent::ExternalReferences {
                continue;
            }
            all_names.insert(entry.name.as_str());
            indices_by_name
                .entry(entry.name.as_str())
                .or_default()
                .push(index);
        }
        let mut keys = BTreeMap::new();
        for (name, indices) in indices_by_name {
            if indices.len() <= 1 {
                continue;
            }
            let mut next = 0_usize;
            for index in indices {
                let candidate = loop {
                    let s = format!("{name}-{next}");
                    if let Some(after) = next.checked_add(1_usize) {
                        next = after;
                    } else {
                        break s;
                    }
                    if !all_names.contains(s.as_str()) {
                        break s;
                    }
                };
                keys.insert(index, candidate);
            }
        }
        keys
    }

    fn external_reference_payloads(&self) -> Vec<(EntryRef<'_>, &[u8])> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.content() == EntryContent::ExternalReferences)
            .filter_map(|(index, entry)| {
                Some((
                    EntryRef::new(&self.entries, index)?,
                    entry.payload_in(&self.data)?.1,
                ))
            })
            .collect()
    }

    fn collect_external_references<'b, T, I>(
        &'b self,
        parse: impl Fn(EntryRef<'b>, &'b [u8]) -> I,
    ) -> Vec<T>
    where
        I: IntoIterator<Item = T>,
    {
        self.external_reference_payloads()
            .into_iter()
            .flat_map(|(entry, payload)| parse(entry, payload))
            .collect()
    }

    pub(crate) fn external_reference_strings(&self) -> Vec<(EntryRef<'_>, usize, String)> {
        self.collect_external_references(|entry, payload| {
            parse_extref_string_table(payload)
                .into_iter()
                .flat_map(|(_, strings)| strings)
                .map(move |(relative, value)| (entry, relative, value))
        })
    }

    pub(crate) fn external_reference_records(&self) -> Vec<(EntryRef<'_>, ExtrefRecord)> {
        self.collect_external_references(|entry, payload| {
            parse_extref_records(payload)
                .into_iter()
                .map(move |record| (entry, record))
        })
    }

    /// What the counted record behind the HEADER directory states. `None` for a
    /// file without that record.
    pub(crate) fn part_header(&self) -> Option<PartHeader> {
        let ContainerLayout::Modern {
            header_checksum: Some(_),
            ..
        } = self.layout
        else {
            return None;
        };
        let (_, start) = header_directory(&self.data).ok()?;
        PartHeader::read(self.data.get(start..)?)
    }

    /// The other parts that the external references of the part name.
    pub(crate) fn linked_parts(&self) -> Option<LinkedParts<'_>> {
        let (_, payload) = crate::om::unique_candidate(
            self.external_reference_payloads()
                .into_iter()
                .filter(|(entry, _)| entry.name == PART_EXTERNAL_REFERENCES),
        )?;
        LinkedParts::read(payload)
    }

    /// The name of the other part to whose section a link row of the segment
    /// `segment` leads. Rows count the sections from one.
    pub(crate) fn linked_part(&self, segment: u32, section: u8) -> Option<String> {
        let mut parts = self.linked_parts()?;
        let part = parts.part(segment, section)?;
        parts.name(part).map(str::to_owned)
    }

    /// Whether the external references name a part other than the part that
    /// holds them, or `None` where they do not state it.
    pub(crate) fn names_another_part(&self) -> Option<bool> {
        let stated: Vec<_> = self
            .external_reference_payloads()
            .into_iter()
            .map(|(_, payload)| extref_names_another_part(payload))
            .collect();
        if stated.contains(&Some(true)) {
            return Some(true);
        }
        (!stated.is_empty() && !stated.contains(&None)).then_some(false)
    }

    pub(crate) fn part_external_reference_entries(&self) -> Option<(Vec<String>, Vec<[u32; 4]>)> {
        let (_, payload) = crate::om::unique_candidate(
            self.external_reference_payloads()
                .into_iter()
                .filter(|(entry, _)| entry.name == PART_EXTERNAL_REFERENCES),
        )?;
        let (_, strings) = parse_extref_string_table(payload)?;
        let mut entries = Vec::new();
        for record in parse_extref_record_index(payload)? {
            let end = record.offset.checked_add(record.byte_len)?;
            if let Some(record_entries) =
                extref_entries::record_entries(payload.get(record.offset..end)?)
            {
                entries.extend(record_entries);
            }
        }
        Some((
            strings.into_iter().map(|(_, value)| value).collect(),
            entries,
        ))
    }

    pub(crate) fn external_reference_indexed_records(
        &self,
    ) -> Vec<(EntryRef<'_>, ExtrefIndexedRecord)> {
        self.collect_external_references(|entry, payload| {
            parse_extref_record_index(payload)
                .into_iter()
                .flatten()
                .map(move |record| (entry, record))
        })
    }

    pub(crate) fn rmfastload_object_id_table(
        &self,
    ) -> Option<(&DirEntry, &RmFastLoadObjectIdTable)> {
        let (entry_index, table) = self.fastload_table.as_ref()?;
        Some((self.entries.get(*entry_index)?, table))
    }

    fn parse_rmfastload_object_id_table(
        &self,
    ) -> Result<Option<(usize, RmFastLoadObjectIdTable)>, CodecError> {
        const REGISTRY_MARKER: &[u8] = b"UGS::Solid::Topol";
        let Some((entry_index, bytes, registry_offset, search_start)) = (|| {
            let entry_index = self.entries.iter().position(|entry| {
                entry.name == "/Root/FastLoad/RMFastLoad" && entry.file_span().is_some()
            })?;
            let (_, bytes) = self.entries[entry_index].payload_in(&self.data)?;
            let registry_offset = find(bytes, REGISTRY_MARKER)?;
            let search_start = registry_offset.checked_add(REGISTRY_MARKER.len())?;
            Some((entry_index, bytes, registry_offset, search_start))
        })() else {
            return Ok(None);
        };
        let mut candidate = None;
        let Some(search_end) = bytes.len().checked_sub(3) else {
            return Ok(None);
        };
        for count_offset in search_start..search_end {
            let Some((count, ids_start, id_bytes)) = (|| {
                let count = usize::try_from(View::u32_le_at(bytes, count_offset)?).ok()?;
                let id_bytes = count.checked_mul(4)?;
                let ids_start = count_offset.checked_add(4)?;
                let ids_end = ids_start.checked_add(id_bytes)?;
                crate::om::product::ProductRecord::read(
                    bytes.get(ids_end..)?,
                    crate::om::product::ProductRecordForm::Modern,
                )
                .is_some()
                .then_some((count, ids_start, id_bytes))
            })() else {
                continue;
            };
            candidate = Some((count_offset, count, ids_start, id_bytes));
            break;
        }
        let Some((count_offset, count, ids_start, _id_bytes)) = candidate else {
            return Ok(None);
        };
        let mut object_ids = Vec::new();
        for ordinal in 0..count {
            let offset = ordinal
                .checked_mul(4_usize)
                .and_then(|bytes| ids_start.checked_add(bytes))
                .ok_or_else(|| {
                    CodecError::Malformed("FastLoad object ID offset overflow".into())
                })?;
            let object_id = View::u32_le_at(bytes, offset).ok_or_else(|| {
                CodecError::Malformed("FastLoad object ID span is inconsistent".into())
            })?;
            object_ids.push(object_id);
        }
        let object_ids = ObjectIdMembers::new(object_ids)
            .map_err(|message| CodecError::Malformed(message.into()))?;
        Ok(Some((
            entry_index,
            RmFastLoadObjectIdTable {
                registry_offset,
                count_offset,
                object_ids,
            },
        )))
    }
}

const PART_EXTERNAL_REFERENCES: &str = "/Root/UG_PART/ExternalReferences";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtrefRecord {
    pub(crate) record_id: u32,
    pub(crate) entry_ordinal: usize,
    pub(crate) offset: usize,
    pub(crate) declared_count: u16,
    pub(crate) id_slots: [u32; 4],
    pub(crate) handles: ExtrefHandles,
    pub(crate) tail_byte_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtrefIndexedRecord {
    pub(crate) record_id: u32,
    pub(crate) offset: usize,
    pub(crate) byte_len: usize,
}

const EXTREF_ENTRY_REACH: usize = 2 + 65_535;

#[derive(Debug, Clone, Copy)]
struct ExtrefReach {
    text_end: usize,
    entries_to_end: Option<usize>,
}

fn extref_text_scalar_width(payload: &[u8], at: usize) -> Option<usize> {
    let width = match *payload.get(at)? {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let scalar = std::str::from_utf8(payload.get(at..at.checked_add(width)?)?).ok()?;
    (!scalar.chars().any(char::is_control)).then_some(width)
}

fn locate_extref_string_table(payload: &[u8]) -> Option<(usize, usize, usize)> {
    let len = payload.len();
    let window = len.min(EXTREF_ENTRY_REACH).checked_add(1_usize)?;
    let mut reach = Vec::new();
    reach.resize(
        window,
        ExtrefReach {
            text_end: len,
            entries_to_end: Some(0),
        },
    );
    for at in (0..len).rev() {
        let text_end = match extref_text_scalar_width(payload, at) {
            Some(width) => reach[at.checked_add(width)?.checked_rem(window)?].text_end,
            None => at,
        };
        let entries_to_end = (|| {
            let length = usize::from(View::u16_le_at(payload, at)?);
            let text = at.checked_add(2_usize)?;
            let end = text.checked_add(length)?;
            let run_end = reach[text.checked_rem(window)?].text_end;
            let whole_scalars = end == run_end
                || (end < run_end && extref_text_scalar_width(payload, end).is_some());
            if !whole_scalars {
                return None;
            }
            reach[end.checked_rem(window)?]
                .entries_to_end?
                .checked_add(1_usize)
        })();
        reach[at.checked_rem(window)?] = ExtrefReach {
            text_end,
            entries_to_end,
        };
        if payload[at] != 1 {
            continue;
        }
        let Some(count) = View::u32_le_at(payload, at.checked_add(1_usize)?) else {
            continue;
        };
        let start = at.checked_add(5_usize)?;
        if let Some(entries) = reach[start.checked_rem(window)?].entries_to_end {
            if u64::try_from(entries) == Ok(u64::from(count)) {
                return Some((at, entries, start));
            }
        }
    }
    None
}

/// Whether `name` is the file name of a part.
pub(crate) fn is_part_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("prt"))
}

type ExtrefStringTable<S> = (usize, Vec<(usize, S)>);

fn parse_extref_string_table(payload: &[u8]) -> Option<ExtrefStringTable<String>> {
    let (marker, strings) = extref_strings(payload)?;
    let owned = |(offset, value): (usize, &str)| (offset, value.to_owned());
    Some((marker, strings.into_iter().map(owned).collect()))
}

/// The place of the string table, and the place and the text of each string.
fn extref_strings(payload: &[u8]) -> Option<ExtrefStringTable<&str>> {
    let (marker, count, start) = locate_extref_string_table(payload)?;
    let mut out = Vec::new();
    let mut pos = start;
    for _ in 0..count {
        let length = View::u16_le_at(payload, pos).map(usize::from)?;
        let string_offset = pos.checked_add(2)?;
        let mut cursor = string_offset;
        let raw = cadmpeg_core::bytes::take_at(payload, &mut cursor, length)?;
        out.push((string_offset, std::str::from_utf8(raw).ok()?));
        pos = cursor;
    }
    Some((marker, out))
}

/// Whether a stream names a part other than its own, the first string of its
/// table. `None` where a record or a name leaves that open.
fn extref_names_another_part(payload: &[u8]) -> Option<bool> {
    let (_, names) = parse_extref_string_table(payload)?;
    let ((_, own), others) = names.split_first()?;
    if others.iter().any(|(_, name)| is_part_name(name)) {
        return Some(true);
    }
    let mut stated = is_part_name(own);
    for record in parse_extref_record_index(payload)? {
        let end = record.offset.checked_add(record.byte_len)?;
        let bytes = payload.get(record.offset..end)?;
        if parse_extref_empty_record(bytes).is_some() {
            continue;
        }
        let Some(parsed) = extref_entries::parse_record(bytes) else {
            stated = false;
            continue;
        };
        if parsed.entries.iter().any(|entry| entry.id_slots[0] != 0) {
            return Some(true);
        }
        stated &= parsed.complete;
    }
    stated.then_some(false)
}

fn parse_extref_records(payload: &[u8]) -> Vec<ExtrefRecord> {
    let Some(index) = parse_extref_record_index(payload) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for record in index {
        let parsed = record
            .offset
            .checked_add(record.byte_len)
            .and_then(|end| payload.get(record.offset..end))
            .and_then(extref_entries::parse_record);
        let Some(parsed) = parsed else {
            continue;
        };
        for (entry_ordinal, entry) in parsed.entries.into_iter().enumerate() {
            let handles = entry
                .handle_bytes
                .as_chunks::<5>()
                .0
                .iter()
                .filter_map(|token| View::u32_be_at(token, 1))
                .collect();
            let Ok(handles) = ExtrefHandles::new(handles) else {
                continue;
            };
            let Some(offset) = record.offset.checked_add(entry.entry_offset) else {
                continue;
            };
            out.push(ExtrefRecord {
                record_id: record.record_id,
                entry_ordinal,
                offset,
                declared_count: parsed.declared_count,
                id_slots: entry.id_slots,
                handles,
                tail_byte_len: entry.tail_byte_len,
            });
        }
    }
    out
}

fn parse_extref_record_index(payload: &[u8]) -> Option<Vec<ExtrefIndexedRecord>> {
    if !payload.starts_with(b"EXTREFSTREAM") || payload.get(24) != Some(&0) {
        return None;
    }
    let (string_table, _, _) = locate_extref_string_table(payload)?;
    let mut directory = Vec::new();
    let mut record_ids = std::collections::BTreeSet::new();
    let mut at = 25_usize;
    loop {
        let record_id = View::u32_le_at(payload, at)?;
        at = at.checked_add(4_usize)?;
        if record_id == 0 {
            break;
        }
        if !record_ids.insert(record_id) {
            return None;
        }
        let offset = usize::try_from(View::u32_le_at(payload, at)?).ok()?;
        at = at.checked_add(4_usize)?;
        if offset >= string_table {
            return None;
        }
        directory.push((record_id, offset));
    }
    if directory.is_empty()
        || !directory.windows(2).all(|pair| pair[0].1 < pair[1].1)
        || at > directory[0].1
    {
        return None;
    }
    let mut records = Vec::new();
    for (index, (record_id, offset)) in directory.iter().copied().enumerate() {
        let end = index
            .checked_add(1_usize)
            .and_then(|next| directory.get(next))
            .map_or(string_table, |(_, offset)| *offset);
        let byte_len = end.checked_sub(offset)?;
        records.push(ExtrefIndexedRecord {
            record_id,
            offset,
            byte_len,
        });
    }
    Some(records)
}

pub(crate) fn parse_extref_empty_record(bytes: &[u8]) -> Option<bool> {
    match bytes {
        [1, 0, 0, 0, 0, 1] => Some(false),
        [1, 0, 0, 0, 0, 1, 1] => Some(true),
        _ => None,
    }
}

pub(crate) fn parse_extref_reference_pairs(
    bytes: &[u8],
) -> Vec<(usize, u32, crate::om::reference_value::Tagged28)> {
    let mut pairs = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let pair = (|| {
            let bytes = bytes.get(at..)?;
            if bytes.first() != Some(&0xe0) || *bytes.get(5)? & 0xf0 != 0xc0 {
                return None;
            }
            Some((
                View::u32_be_at(bytes, 1)?,
                crate::om::reference_value::Tagged28::from_word(View::u32_be_at(bytes, 5)?),
            ))
        })();
        if let Some((handle, tagged_reference)) = pair {
            pairs.push((at, handle, tagged_reference));
            let Some(next) = at.checked_add(9_usize) else {
                break;
            };
            at = next;
        } else {
            let Some(next) = at.checked_add(1_usize) else {
                break;
            };
            at = next;
        }
    }
    pairs
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ContainerLayout {
    Modern {
        /// Version byte at file offset 8.
        version: u8,
        /// Stated offset of the `/Root/UG_PART/UG_PART` content.
        part_offset: u64,
        /// Absent where the first content follows the HEADER directory.
        header_checksum: Option<Checksum>,
        footer: Option<Footer>,
    },
    LegacyCfb {
        version: u8,
        deviations: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Footer {
    pub(crate) offset: u64,
    pub(crate) checksum: Checksum,
}

/// The checksum of one directory region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Checksum {
    pub(crate) stated: u32,
    pub(crate) computed: u32,
}

impl Checksum {
    /// The checksum at `end` of the region that starts at `start`.
    fn read(data: &[u8], start: usize, end: usize) -> Option<Self> {
        Some(Self {
            stated: View::u32_le_at(data, end)?,
            computed: XxHash32::oneshot(0, data.get(start..end)?),
        })
    }
}

impl ContainerLayout {
    pub(crate) fn version(&self) -> u8 {
        match *self {
            Self::Modern { version, .. } | Self::LegacyCfb { version, .. } => version,
        }
    }
}

#[cfg(test)]
pub(crate) fn test_modern_layout(version: u8) -> ContainerLayout {
    ContainerLayout::Modern {
        version,
        part_offset: 0,
        header_checksum: None,
        footer: Some(Footer {
            offset: 0,
            checksum: Checksum {
                stated: 0,
                computed: 0,
            },
        }),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Container<'a> {
    pub(crate) data: SourceImage<'a>,
    pub(crate) layout: ContainerLayout,
    pub(crate) entries: Vec<DirEntry>,
    pub(crate) fastload_table: Option<(usize, RmFastLoadObjectIdTable)>,
    pub(crate) indexed_section_layouts: OnceLock<IndexedSectionCache<'a>>,
    pub(crate) om_section_cache: OnceLock<FramedSectionCache<'a>>,
}

#[derive(Debug, Clone)]
pub(crate) enum IndexedSectionCache<'a> {
    Borrowed {
        sections: Vec<(usize, crate::om::IndexedSection<'a>)>,
        blocks: BTreeMap<String, (&'a [u8], u64)>,
        control_forms: Vec<Option<crate::om::OffsetStoreControlForm>>,
        bounded_entries: Vec<usize>,
    },
    Owned {
        layouts: Vec<(usize, crate::om::cache::IndexedSectionLayout)>,
        control_forms: Vec<Option<crate::om::OffsetStoreControlForm>>,
        bounded_entries: Vec<usize>,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum FramedSectionCache<'a> {
    Borrowed {
        history: OnceLock<Vec<HistorySection>>,
        sections: Vec<(usize, crate::om::Section<'a>)>,
    },
    Owned {
        history: OnceLock<Vec<HistorySection>>,
        layouts: Vec<(usize, crate::om::cache::SectionLayout)>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct HistorySection {
    pub(crate) ordinal: usize,
    pub(crate) position: usize,
    pub(crate) link_id: String,
}

impl FramedSectionCache<'_> {
    pub(crate) fn history(&self) -> &OnceLock<Vec<HistorySection>> {
        match self {
            Self::Borrowed { history, .. } | Self::Owned { history, .. } => history,
        }
    }
}

type FramedSections<'a> = Vec<(usize, crate::om::Section<'a>)>;
type FramedSectionLayouts = Vec<(usize, crate::om::cache::SectionLayout)>;

pub(crate) struct OffsetBlockId;

impl OffsetBlockId {
    pub(crate) fn mint(section: usize, block: usize) -> String {
        format!("nx:om-data-blocks-{section}:block#{block}")
    }

    pub(crate) fn mint_in_store(store: &str, block: u32) -> String {
        format!("{store}:block#{block}")
    }

    pub(crate) fn split(id: &str) -> Option<(&str, &str)> {
        id.rsplit_once(":block#")
    }

    pub(crate) fn store(id: &str) -> Option<&str> {
        Self::split(id).map(|(store, _)| store)
    }

    pub(crate) fn split_section(id: &str) -> Option<(&str, &str)> {
        id.strip_prefix("nx:om-data-blocks-")
            .and_then(|rest| rest.split_once(":block#"))
    }

    pub(crate) fn parse_canonical(id: &str) -> Option<(usize, usize)> {
        let (section, block) = Self::split_section(id)?;
        let parse = |text: &str| {
            let value = text.parse::<usize>().ok()?;
            let digits = match value.checked_ilog10() {
                Some(d) => cadmpeg_core::decode::index_from_u32(d).checked_add(1_usize)?,
                None => 1_usize,
            };
            (text.len() == digits).then_some(value)
        };
        Some((parse(section)?, parse(block)?))
    }

    pub(crate) fn one_store<'a>(ids: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
        let mut ids = ids.into_iter();
        let first = Self::store(ids.next()?)?;
        ids.all(|id| Self::store(id) == Some(first))
            .then_some(first)
    }
}

type SectionCache<S, L> = (Vec<(usize, S)>, Vec<(usize, L)>);

fn parse_section_cache<'bytes, S, L, E>(
    bytes: &'bytes [u8],
    entries: &[DirEntry],
    retain_layouts: bool,
    mut parse_entry: impl FnMut(usize, u64, &'bytes [u8]) -> Result<Vec<S>, E>,
    mut keep_section: impl FnMut(u64, &S) -> bool,
    mut build_layout: impl FnMut(&S, &std::sync::Arc<[u8]>) -> Option<L>,
) -> Result<SectionCache<S, L>, E> {
    let mut sections = Vec::new();
    let mut layouts = Vec::new();
    for (entry_index, entry) in entries.iter().enumerate() {
        let Some((offset, payload)) = entry.payload_in(bytes) else {
            continue;
        };
        let parsed = parse_entry(entry_index, offset, payload)?;
        if parsed.is_empty() {
            continue;
        }
        let source = retain_layouts.then(|| std::sync::Arc::<[u8]>::from(payload));
        for section in parsed {
            if !keep_section(offset, &section) {
                continue;
            }
            if let Some(source) = &source {
                let Some(layout) = build_layout(&section, source) else {
                    continue;
                };
                layouts.push((entry_index, layout));
            }
            sections.push((entry_index, section));
        }
    }
    Ok((sections, layouts))
}

fn parse_framed_section_cache<'bytes>(
    bytes: &'bytes [u8],
    entries: &[DirEntry],
    retain_layouts: bool,
) -> Result<(FramedSections<'bytes>, FramedSectionLayouts), CodecError> {
    parse_section_cache(
        bytes,
        entries,
        retain_layouts,
        |_, _, payload| crate::om::sections(payload),
        |_, _| true,
        crate::om::cache::SectionLayout::from_section,
    )
}

type IndexedSections<'a> = Vec<(usize, crate::om::IndexedSection<'a>)>;
type IndexedSectionLayouts = Vec<(usize, crate::om::cache::IndexedSectionLayout)>;

fn parse_indexed_section_cache<'bytes>(
    bytes: &'bytes [u8],
    entries: &[DirEntry],
    retain_layouts: bool,
) -> (IndexedSections<'bytes>, IndexedSectionLayouts, Vec<usize>) {
    let mut bounded_entries = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let Ok((sections, layouts)) = parse_section_cache(
        bytes,
        entries,
        retain_layouts,
        |entry_index, _, payload| {
            let budget = WorkBudget::new(crate::om::MAX_INDEXED_SECTION_REGISTRY_WORK);
            let parsed = crate::om::indexed_sections(payload, &budget);
            if budget.exhausted() {
                bounded_entries.push(entry_index);
            }
            Ok::<_, std::convert::Infallible>(parsed)
        },
        |offset, section| seen.insert((offset, section.object_id_table_offset)),
        crate::om::cache::IndexedSectionLayout::from_section,
    );
    (sections, layouts, bounded_entries)
}

pub(crate) fn looks_like_nx(prefix: &[u8]) -> bool {
    prefix.starts_with(MAGIC)
}

pub(crate) fn looks_like_legacy_nx(
    ctx: &DecodeContext<'_>,
    prefix: &[u8],
) -> Result<bool, CodecError> {
    let probe = CompoundPrefixProbe::inspect(ctx, View::over_retained(prefix))?;
    let CompoundPrefixProbe::DirectoryEvidence { paths, .. } = probe else {
        return Ok(false);
    };
    Ok(paths.has("UG_PART/UG_PART"))
}

pub(crate) fn scan_bytes<'a>(
    data: impl Into<SourceImage<'a>>,
) -> Result<Container<'a>, CodecError> {
    let data = data.into();
    if !data.starts_with(MAGIC) {
        return Err(CodecError::WrongFormat(
            "missing SPLMSSTR magic".to_string(),
        ));
    }
    let version = data
        .get(splmsstr::VERSION_TAG)
        .copied()
        .ok_or_else(|| CodecError::Malformed("SPLMSSTR header has no version byte".to_string()))?;
    if version != 0x06 {
        return Err(CodecError::malformed(format_args!(
            "SPLMSSTR version byte must be 0x06, found 0x{version:02x}"
        )));
    }
    let offset_word = |at| {
        View::u64_le_at(&data, at)
            .ok_or_else(|| CodecError::Malformed("truncated SPLMSSTR header".to_string()))
    };
    let part_offset = offset_word(splmsstr::PART_OFFSET)?;
    let footer_offset = offset_word(splmsstr::FOOTER_OFFSET)?;
    let (entries, header_end, footer) = if footer_offset == ABSENT_FOOTER_OFFSET {
        let (entries, header_end) = header_directory(&data)?;
        (entries, header_end, None)
    } else {
        let (entries, header_end, footer) = header_and_footer_directories(&data, footer_offset)?;
        (entries, header_end, Some(footer))
    };
    let header_checksum = header_checksum(&data, header_end, &entries, footer.as_ref());
    let mut container = Container {
        data,
        layout: ContainerLayout::Modern {
            version,
            part_offset,
            header_checksum,
            footer,
        },
        entries,
        fastload_table: None,
        indexed_section_layouts: OnceLock::new(),
        om_section_cache: OnceLock::new(),
    };
    container.fastload_table = container.parse_rmfastload_object_id_table()?;
    Ok(container)
}

const PART_ENTRY: &str = "/Root/UG_PART/UG_PART";
const ABSENT_FOOTER_OFFSET: u64 = u64::MAX;

fn header_directory(data: &[u8]) -> Result<(Vec<DirEntry>, usize), CodecError> {
    directory_region(
        data,
        splmsstr::HEADER_MARKER,
        *b"HEADER",
        Region::Header,
        data.len(),
    )
}

/// The checksum after the counted record that follows the HEADER directory. A
/// file whose first content leaves no room for it has none.
fn header_checksum(
    data: &[u8],
    header_end: usize,
    entries: &[DirEntry],
    footer: Option<&Footer>,
) -> Option<Checksum> {
    let first_content = entries
        .iter()
        .filter_map(DirEntry::file_span)
        .map(|(offset, _)| offset)
        .chain(footer.map(|footer| footer.offset))
        .min()
        .and_then(|offset| usize::try_from(offset).ok())
        .unwrap_or(data.len());
    let words = usize::from(View::u16_le_at(data, header_end)?);
    let end = header_end
        .checked_add(2)?
        .checked_add(words.checked_mul(2)?)?;
    if end.checked_add(4)? > first_content {
        return None;
    }
    Checksum::read(data, splmsstr::HEADER_MARKER, end)
}

fn header_and_footer_directories(
    data: &[u8],
    footer_offset: u64,
) -> Result<(Vec<DirEntry>, usize, Footer), CodecError> {
    let fo = usize::try_from(footer_offset)
        .map_err(|_| CodecError::Malformed("FOOTER offset exceeds address space".to_string()))?;
    if fo > data.len() {
        return Err(CodecError::Malformed(
            "FOOTER offset exceeds the file image".to_string(),
        ));
    }
    let footer_directory_end = data
        .len()
        .checked_sub(4)
        .ok_or_else(|| CodecError::Malformed("truncated FOOTER checksum".to_string()))?;

    let (mut entries, header_end) = directory_region(
        data,
        splmsstr::HEADER_MARKER,
        *b"HEADER",
        Region::Header,
        fo,
    )?;
    let (footer_entries, footer_end) =
        directory_region(data, fo, *b"FOOTER", Region::Footer, footer_directory_end)?;
    entries.extend(footer_entries);
    if header_end > fo {
        return Err(CodecError::Malformed(
            "HEADER directory overlaps the FOOTER region".to_string(),
        ));
    }
    if entries
        .iter()
        .filter_map(crate::container::DirEntry::file_span)
        .any(|(offset, size)| {
            offset
                .checked_add(size)
                .is_none_or(|end| end > footer_offset)
        })
    {
        return Err(CodecError::Malformed(
            "directory file span extends into the FOOTER region".to_string(),
        ));
    }
    let checksum_end = footer_end
        .checked_add(4)
        .ok_or_else(|| CodecError::Malformed("FOOTER checksum offset overflow".to_string()))?;
    let Some(checksum) =
        Checksum::read(data, fo, footer_end).filter(|_| checksum_end == data.len())
    else {
        return Err(CodecError::Malformed(
            "counted FOOTER directory is not followed by exactly four bytes".to_string(),
        ));
    };
    Ok((
        entries,
        header_end,
        Footer {
            offset: footer_offset,
            checksum,
        },
    ))
}

pub(crate) fn scan_legacy<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<(Container<'a>, View<'a>), CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    let part = snapshot
        .stream("UG_PART/UG_PART")
        .ok_or_else(|| CodecError::WrongFormat("missing legacy UG_PART/UG_PART stream".into()))?;
    let part_view = snapshot.open(ctx, part)?;
    let payload_prefix = part_view
        .window()
        .get(..legacy_ugii_payload_prefix::LEN)
        .ok_or_else(|| {
            CodecError::WrongFormat("legacy UG_PART/UG_PART stream has no UGII prefix".into())
        })?;
    if payload_prefix[..legacy_ugii_payload_prefix::VERSION] != LEGACY_UGII_PREFIX[..] {
        return Err(CodecError::WrongFormat(
            "legacy UG_PART/UG_PART stream is not a UGII payload".into(),
        ));
    }
    let part_id = part.id();
    let mut stream_views = Vec::new();
    let mut stream_spans = BTreeMap::new();
    let mut logical_offset = 0_u64;
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        if stream.id() != part_id && stream.chain_error().is_some() {
            stream_spans.insert(stream.id(), (logical_offset, 0));
            continue;
        }
        let view = if stream.id() == part_id {
            part_view
        } else {
            snapshot.open(ctx, stream)?
        };
        let byte_len = u64::try_from(view.window().len())
            .map_err(|_| CodecError::Malformed("legacy CFB stream exceeds u64".into()))?;
        let span = (logical_offset, byte_len);
        logical_offset = logical_offset
            .checked_add(byte_len)
            .ok_or_else(|| CodecError::Malformed("legacy CFB logical image overflows".into()))?;
        stream_spans.insert(stream.id(), span);
        stream_views.push(view);
    }
    let logical_data = ctx.concat_views(&stream_views)?;
    let mut entries = Vec::new();
    for entry in snapshot.entries() {
        let body = match entry {
            CompoundEntry::Stream(stream) => stream_spans
                .get(&stream.id())
                .map_or(DirEntryBody::Directory, |&(offset, len)| {
                    DirEntryBody::File { offset, len }
                }),
            CompoundEntry::Storage(_) => DirEntryBody::Directory,
        };
        entries.push(DirEntry {
            name: format!("/Root/{}", entry.path()),
            region: Region::Header,
            body,
        });
    }
    let version = payload_prefix[legacy_ugii_payload_prefix::VERSION];
    let mut container = Container {
        data: SourceImage::Borrowed(logical_data),
        layout: ContainerLayout::LegacyCfb {
            version,
            deviations: snapshot.deviation_notes(|_| false).collect(),
        },
        entries,
        fastload_table: None,
        indexed_section_layouts: OnceLock::new(),
        om_section_cache: OnceLock::new(),
    };
    container.fastload_table = container.parse_rmfastload_object_id_table()?;
    Ok((container, part_view))
}

fn directory_region(
    data: &[u8],
    marker_offset: usize,
    marker: [u8; 6],
    region: Region,
    region_end: usize,
) -> Result<(Vec<DirEntry>, usize), CodecError> {
    let count_offset = marker_offset
        .checked_add(marker.len())
        .ok_or_else(|| CodecError::Malformed("directory marker offset overflow".to_string()))?;
    let entries_offset = count_offset
        .checked_add(4)
        .ok_or_else(|| CodecError::Malformed("directory count offset overflow".to_string()))?;
    if data.get(marker_offset..count_offset) != Some(marker.as_slice()) {
        return Err(CodecError::malformed(format_args!(
            "missing {} directory marker",
            String::from_utf8_lossy(&marker)
        )));
    }
    let count = View::u32_le_at(data, count_offset)
        .ok_or_else(|| CodecError::Malformed("truncated directory entry count".to_string()))?;
    let capacity = usize::try_from(count)
        .map_err(|_| CodecError::Malformed("directory entry count exceeds address space".into()))?;
    let available = region_end.checked_sub(entries_offset).ok_or_else(|| {
        CodecError::Malformed("directory marker extends beyond its region".to_string())
    })?;
    if capacity > available / 26 {
        return Err(CodecError::Malformed(
            "directory entry count exceeds its bounded region".to_string(),
        ));
    }
    let mut entries = Vec::new();
    let mut at = entries_offset;
    for ordinal in 0..count {
        let Some((entry, next)) = try_entry(data, at, region, region_end, ordinal)? else {
            return Err(CodecError::malformed(format_args!(
                "directory entry {ordinal} is truncated or malformed"
            )));
        };
        entries.push(entry);
        at = next;
    }
    Ok((entries, at))
}

fn try_entry(
    data: &[u8],
    o: usize,
    region: Region,
    region_end: usize,
    ordinal: u32,
) -> Result<Option<(DirEntry, usize)>, CodecError> {
    let Some(name_len) = View::u32_le_at(data, o).and_then(|value| usize::try_from(value).ok())
    else {
        return Ok(None);
    };
    if !(6..=128).contains(&name_len) {
        return Ok(None);
    }
    let Some(name_start) = o.checked_add(dir_entry::LEN) else {
        return Ok(None);
    };
    let Some(name_end) = name_start.checked_add(name_len) else {
        return Ok(None);
    };
    let Some(raw) = data.get(name_start..name_end) else {
        return Ok(None);
    };
    if !raw.starts_with(b"/Root") || !raw.iter().all(|&b| (0x01..0x7f).contains(&b)) {
        return Ok(None);
    }
    let payload = name_end;
    let Some(next) = payload.checked_add(file_payload::LEN) else {
        return Ok(None);
    };
    if next > region_end {
        return Err(CodecError::malformed(format_args!(
            "directory entry {ordinal} extends beyond its bounded region"
        )));
    }

    let Ok(value) = std::str::from_utf8(raw) else {
        return Ok(None);
    };
    let name = value.to_owned();
    let body = match (
        View::u64_le_at(data, payload),
        payload
            .checked_add(file_payload::SIZE)
            .and_then(|off| View::u64_le_at(data, off)),
    ) {
        (Some(off), Some(size)) if !name.ends_with('/') && size > 0 => {
            let file_len = cadmpeg_core::decode::u64_from_index(data.len());
            if off < 8 || off.checked_add(size).is_none_or(|end| end > file_len) {
                return Err(CodecError::malformed(format_args!(
                    "directory entry {ordinal} file span exceeds the file image"
                )));
            }
            DirEntryBody::File {
                offset: off,
                len: size,
            }
        }
        _ => DirEntryBody::Directory,
    };
    Ok(Some((DirEntry { name, region, body }, next)))
}

pub(crate) fn is_span_retained(
    fidelity: &cadmpeg_ir::SourceFidelity,
    stream: &str,
    start: u64,
    end: u64,
) -> bool {
    fidelity.retained_records().values().any(|kept| {
        kept.data().is_some()
            && kept.stream() == stream
            && kept.offset() <= start
            && kept.end_offset() >= end
    })
}

pub(crate) fn within_retained_ceiling<'a>(
    ctx: &DecodeContext<'_>,
    part: Part<'a>,
    length: usize,
) -> Part<'a> {
    let length = cadmpeg_core::decode::u64_from_index(length);
    let available = ctx.retained_bytes_available();
    if length <= available {
        return part;
    }
    part.digest_only().costing(format!(
        "the session's retained-byte ceiling, with the caller's max_retained_bytes of {}, \
         leaves {available} bytes for its {length} bytes, so the part keeps their length and \
         digest",
        ctx.policy().limits.max_retained_bytes
    ))
}

#[cfg(test)]
mod tests;
