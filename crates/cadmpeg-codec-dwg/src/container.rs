// SPDX-License-Identifier: Apache-2.0
//! `AutoCAD` `.dwg` header detection, section-directory parsing, and container
//! summary across R13-R15, R2004/R2010/R2013/R2018, and R2007 generations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{
    index_from_u32, index_from_u64, u64_from_index, ArenaClass, DecodeContext, ExpandSpec, View,
    WorkBudget,
};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::checksum::{adler_dwg, crc16_dwg, crc32_ieee, r13_header_crc_xor};
use crate::compress::{
    decompress_r2004, decompress_r2004_page, decompress_r2007, decompress_r2007_fixed,
    decompress_r2007_page, rs_deinterleave, ExpandOutcome, RS_CODEWORD_LEN, RS_DATA_LEN,
    RS_SYSTEM_DATA_LEN,
};
use crate::dialect::{self, ContainerGeneration, DwgVersion};
use crate::loss::DwgLossCode;

/// R13-R15 header ending sentinel (16 bytes immediately following the CRC-16).
pub(crate) const R13_HEADER_SENTINEL: [u8; 16] = [
    0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D, 0x00,
];

/// Fixed 108-byte (`0x6C`) XOR mask applied to the R2004/R2010/R2013/R2018 file
/// header data at offset `0x80..0xEC`.
pub(crate) const R2004_HEADER_MASK: [u8; 0x6C] = [
    0x29, 0x23, 0xBE, 0x84, 0xE1, 0x6C, 0xD6, 0xAE, 0x52, 0x90, 0x49, 0xF1, 0xF1, 0xBB, 0xE9, 0xEB,
    0xB3, 0xA6, 0xDB, 0x3C, 0x87, 0x0C, 0x3E, 0x99, 0x24, 0x5E, 0x0D, 0x1C, 0x06, 0xB7, 0x47, 0xDE,
    0xB3, 0x12, 0x4D, 0xC8, 0x43, 0xBB, 0x8B, 0xA6, 0x1F, 0x03, 0x5A, 0x7D, 0x09, 0x38, 0x25, 0x1F,
    0x5D, 0xD4, 0xCB, 0xFC, 0x96, 0xF5, 0x45, 0x3B, 0x13, 0x0D, 0x89, 0x0A, 0x1C, 0xDB, 0xAE, 0x32,
    0x20, 0x9A, 0x50, 0xEE, 0x40, 0x78, 0x36, 0xFD, 0x12, 0x49, 0x32, 0xF6, 0x9E, 0x7D, 0x49, 0xDC,
    0xAD, 0x4F, 0x14, 0xF2, 0x44, 0x40, 0x66, 0xD0, 0x6B, 0xC4, 0x30, 0xB7, 0x32, 0x3B, 0xA1, 0x22,
    0xF6, 0x22, 0x91, 0x9D, 0xE1, 0x8B, 0x1F, 0xDA, 0xB0, 0xCA, 0x99, 0x02,
];

pub(crate) const R2004_FILE_ID: &[u8; 12] = b"AcFssFcAJMB\0";
pub(crate) const R2004_HEADER_LEN: usize = 0x100;
pub(crate) const R2004_PAGE_BASE: u64 = 0x100;
pub(crate) const R2004_SYS_PAGE_MAP_TYPE: u32 = 0x4163_0E3B;
pub(crate) const R2004_SYS_SECTION_MAP_TYPE: u32 = 0x4163_003B;
pub(crate) const R2004_DATA_PAGE_TYPE: u32 = 0x4163_043B;
pub(crate) const R2004_DATA_PAGE_HEADER_LEN: usize = 0x20;
pub(crate) const R2004_DATA_PAGE_MASK_KEY: u32 = 0x4164_536B;

pub(crate) const R2007_HEADER_LEN: usize = 0x480;
pub(crate) const R2007_PAGE_BASE: u64 = 0x480;
pub(crate) const R2007_DECOMPRESSED_HEADER_LEN: usize = 0x110;
const R2007_HEADER_RS_BLOCKS: usize = 3;
const R2007_HEADER_RS_END: usize = 0x80 + R2007_HEADER_RS_BLOCKS * RS_CODEWORD_LEN;
const R2007_EXPECTED_HEADER_SIZE: u64 = 0x70;
const R2007_STREAM_VERSION: u64 = 0x0006_0100;

const R13_MIN_LOCATORS: u32 = 3;
const R13_MAX_LOCATORS: u32 = 6;
const R13_LOCATOR_RECORD_LEN: usize = 9;
const R13_LOCATORS_OFFSET: usize = 0x19;

pub(crate) const SECURITY_ENCRYPT_DATA: u32 = 0x0001;
pub(crate) const SECURITY_ENCRYPT_PROPERTIES: u32 = 0x0002;

/// Maximum section page entries admitted from a page map.
// resource-cap: MAX_PAGE_MAP_ENTRIES = 2
const MAX_PAGE_MAP_ENTRIES: usize = 262_144;

/// Maximum data section descriptions admitted from a section map.
// resource-cap: MAX_SECTION_DESCRIPTIONS = 2
const MAX_SECTION_DESCRIPTIONS: usize = 4_096;

/// Maximum page references admitted for a single section description.
// resource-cap: MAX_SECTION_PAGES = 2
const MAX_SECTION_PAGES: usize = 262_144;

/// Maximum Reed-Solomon system blocks admitted when deinterleaving an R2007
/// page map or section map.
// resource-cap: MAX_RS_SYSTEM_BLOCKS = 2
const MAX_RS_SYSTEM_BLOCKS: usize = 65_536;

/// Work budget for lightweight R2007 header detection during `detect()`.
// resource-cap: MAX_DETECT_HEADER_WORK = 1
const MAX_DETECT_HEADER_WORK: usize = 4_096;

/// Base work allowance for decompressing and parsing DWG system section maps;
/// larger inputs scale with physical input byte length.
// resource-cap: MAX_DIRECTORY_WORK = 4
pub(crate) const MAX_DIRECTORY_WORK: usize = 256 * 1024;

/// Common file metadata header parsed from bytes `0x00..0x80` (or `0x00..0x19`
/// for R13-R15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileMetadataHeader {
    pub(crate) version: DwgVersion,
    pub(crate) maintenance_version: u8,
    pub(crate) preview_addr: u32,
    pub(crate) app_version: Option<u8>,
    pub(crate) app_maintenance_version: Option<u8>,
    pub(crate) codepage: u16,
    pub(crate) security_flags: u32,
    pub(crate) summary_info_addr: u32,
    pub(crate) vba_project_addr: u32,
    pub(crate) app_info_addr: u32,
}

/// Physical location of a page in the file stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PhysicalPage {
    pub(crate) offset: u64,
    pub(crate) size: u64,
}

/// One page reference belonging to a logical data section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SectionPageRef {
    pub(crate) page_id: i64,
    pub(crate) data_size: u64,
    pub(crate) uncomp_size: u64,
    pub(crate) start_offset: u64,
}

/// Logical data section discovered in an R13-R15 locator table, R2004+ section
/// map, or R2007 section map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionEntry {
    pub(crate) name: String,
    pub(crate) logical_size: u64,
    pub(crate) page_count: u64,
    pub(crate) max_page_size: u64,
    pub(crate) compressed: bool,
    pub(crate) encrypted: bool,
    pub(crate) encoding: u64,
    pub(crate) flat_offset: Option<u64>,
    pub(crate) pages: Vec<SectionPageRef>,
}

/// Validated DWG container with parsed header and optional section directory.
#[derive(Debug)]
pub(crate) struct OpenedDocument {
    pub(crate) header: FileMetadataHeader,
    pub(crate) sections: Vec<SectionEntry>,
    pub(crate) page_map: BTreeMap<i64, PhysicalPage>,
    pub(crate) page_count: usize,
    pub(crate) gap_count: usize,
    pub(crate) directory_loaded: bool,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

#[derive(Default)]
struct DirectoryState {
    sections: Vec<SectionEntry>,
    page_map: BTreeMap<i64, PhysicalPage>,
    page_count: usize,
    gap_count: usize,
    directory_loaded: bool,
    losses: Vec<LossNote>,
    given_up: Vec<GivenUpPart>,
}

struct R2007SystemPageSpec<'a> {
    offset: u64,
    comp_size: u64,
    uncomp_size: u64,
    correction_factor: u64,
    label: &'a str,
}

/// Detects whether `prefix` begins with a structurally valid supported
/// `AutoCAD` R13-R2018+ `.dwg` file header.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    if probe_header(prefix).is_some() {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// Opens a `.dwg` document, validating its header and optionally parsing the
/// section directory (locator table or compressed page/section maps).
pub(crate) fn open(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    load_sections: bool,
    work: &WorkBudget,
) -> Result<OpenedDocument, CodecError> {
    let probed = probe_header(root).ok_or_else(|| {
        CodecError::WrongFormat(
            "input does not start with a recognized AutoCAD R13-R2018 `.dwg` header".into(),
        )
    })?;

    let mut dir = DirectoryState::default();

    let header = match probed {
        ProbedHeader::R13ToR15 {
            meta,
            locators,
            crc_ok,
        } => {
            if !crc_ok {
                dir.losses
                    .push(DwgLossCode::ContainerNoncanonical.note(
                        "R13-R15 file header CRC-16 does not match computed header checksum",
                    ));
            }
            let total_len = u64_from_index(root.window().len());
            for (rec_no, seeker, size) in locators {
                let offset_u64 = u64::from(seeker);
                let size_u64 = u64::from(size);
                if size_u64 > 0
                    && offset_u64
                        .checked_add(size_u64)
                        .is_none_or(|end| end > total_len)
                {
                    dir.losses.push(DwgLossCode::ContainerNoncanonical.note(format!(
                        "R13-R15 section locator {rec_no} range ({offset_u64}..+{size_u64}) exceeds {total_len}-byte input"
                    )));
                }
                dir.sections.push(SectionEntry {
                    name: r13_section_name(rec_no).to_owned(),
                    logical_size: size_u64,
                    page_count: u64::from(size_u64 > 0),
                    max_page_size: size_u64,
                    compressed: false,
                    encrypted: false,
                    encoding: 0,
                    flat_offset: Some(offset_u64),
                    pages: Vec::new(),
                });
            }
            dir.directory_loaded = true;
            meta
        }
        ProbedHeader::R2004Paged { meta, hdr2004 } => {
            if !hdr2004.crc_ok {
                dir.losses.push(
                    DwgLossCode::ContainerNoncanonical.note(
                        "R2004+ encrypted file header CRC-32 does not match computed checksum",
                    ),
                );
            }
            let total_len = u64_from_index(root.window().len());
            if hdr2004.second_header_addr > 0
                && hdr2004
                    .second_header_addr
                    .checked_add(0x6C)
                    .is_none_or(|end| end > total_len)
            {
                dir.losses
                    .push(DwgLossCode::ContainerNoncanonical.note(format!(
                        "second file header address 0x{:x} extends past {total_len}-byte input",
                        hdr2004.second_header_addr
                    )));
            }
            if load_sections {
                load_r2004_directory(ctx, root, &hdr2004, work, &mut dir)?;
            }
            meta
        }
        ProbedHeader::R2007ReedSolomon { meta, hdr2007 } => {
            let total_len = u64_from_index(root.window().len());
            if hdr2007.file_size != total_len {
                dir.losses
                    .push(DwgLossCode::ContainerNoncanonical.note(format!(
                        "R2007 file header declares file size {} bytes for {total_len}-byte input",
                        hdr2007.file_size
                    )));
            }
            if load_sections {
                load_r2007_directory(ctx, root, &hdr2007, work, &mut dir)?;
            }
            meta
        }
    };

    Ok(OpenedDocument {
        header,
        sections: dir.sections,
        page_map: dir.page_map,
        page_count: dir.page_count,
        gap_count: dir.gap_count,
        directory_loaded: dir.directory_loaded,
        losses: dir.losses,
        given_up: dir.given_up,
    })
}

/// Builds the container summary for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let work = WorkBudget::new(MAX_DIRECTORY_WORK.max(root.window().len()));
    let opened = open(ctx, root, true, &work)?;
    let declared = declared_entries(&opened.header);

    let mut header_attrs = BTreeMap::new();
    header_attrs.insert(
        "version_tag".to_owned(),
        opened.header.version.tag().to_owned(),
    );
    header_attrs.insert(
        "release".to_owned(),
        opened.header.version.release_label().to_owned(),
    );
    header_attrs.insert(
        "container_generation".to_owned(),
        opened.header.version.generation().label().to_owned(),
    );
    header_attrs.insert("codepage".to_owned(), opened.header.codepage.to_string());
    header_attrs.insert(
        "maintenance_version".to_owned(),
        opened.header.maintenance_version.to_string(),
    );
    if opened.header.security_flags != 0 {
        header_attrs.insert(
            "security_flags".to_owned(),
            format!("0x{:04x}", opened.header.security_flags),
        );
    }

    let header_len = match opened.header.version.generation() {
        ContainerGeneration::R13ToR15 => {
            let loc_bytes = opened
                .sections
                .len()
                .checked_mul(R13_LOCATOR_RECORD_LEN)
                .and_then(|v| v.checked_add(R13_LOCATORS_OFFSET))
                .and_then(|v| v.checked_add(18))
                .ok_or_else(|| {
                    CodecError::Malformed("R13-R15 header byte length overflow".into())
                })?;
            u64_from_index(loc_bytes)
        }
        ContainerGeneration::R2004Paged => u64_from_index(R2004_HEADER_LEN),
        ContainerGeneration::R2007ReedSolomon => u64_from_index(R2007_HEADER_LEN),
        ContainerGeneration::Legacy => 0,
    };

    let mut entries = vec![ContainerEntry {
        name: "file-header".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, header_len),
        attributes: header_attrs,
    }];

    for section in &opened.sections {
        if section.name.is_empty() && section.logical_size == 0 {
            continue;
        }
        let mut attrs = BTreeMap::new();
        attrs.insert("pages".to_owned(), section.page_count.to_string());
        attrs.insert(
            "compressed".to_owned(),
            if section.compressed { "true" } else { "false" }.to_owned(),
        );
        if section.encrypted {
            attrs.insert("encrypted".to_owned(), "true".to_owned());
        }
        entries.push(ContainerEntry {
            name: if section.name.is_empty() {
                "<unnamed-section>".to_owned()
            } else {
                section.name.clone()
            },
            role: section_role(&section.name),
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, section.logical_size),
            attributes: attrs,
        });
    }

    let mut notes = vec![format!(
        "AutoCAD DWG {} ({}, {}, {} section(s))",
        opened.header.version.tag(),
        opened.header.version.release_label(),
        opened.header.version.generation().label(),
        opened.sections.len(),
    )];
    if opened.page_count > 0 {
        notes.push(format!(
            "Paged section map: {} physical page(s), {} gap(s)",
            opened.page_count, opened.gap_count
        ));
    }

    Ok(ContainerSummary::new(
        dialect::layers(opened.header.version, declared),
        ContainerKind::Binary,
        entries,
        opened.losses,
        notes,
    ))
}

pub(crate) fn declared_entries(header: &FileMetadataHeader) -> Vec<(NonBlankString, String)> {
    let mut declared = vec![
        (
            cadmpeg_core::nonblank_const!("version_tag"),
            header.version.tag().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("release"),
            header.version.release_label().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("codepage"),
            header.codepage.to_string(),
        ),
    ];
    if header.security_flags != 0 {
        declared.push((
            cadmpeg_core::nonblank_const!("security_flags"),
            format!("0x{:04x}", header.security_flags),
        ));
    }
    declared
}

/// Reads and reassembles a complete logical data section across all three
/// container generations (R13–R15 flat, R2004+ paged/LZ77, R2007 RS/LZ77).
pub(crate) fn read_logical_section<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    opened: &OpenedDocument,
    section_name: &str,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<View<'a>>, CodecError> {
    if opened.header.version.generation() == ContainerGeneration::R13ToR15 {
        if section_name == "AcDb:AcDbObjects" {
            return Ok(Some(root));
        }
        let Some(sec) = opened.sections.iter().find(|s| s.name == section_name) else {
            return Ok(None);
        };
        let Some(off) = sec.flat_offset else {
            return Ok(None);
        };
        if sec.logical_size == 0 {
            return Ok(None);
        }
        let Some(start_rel) = index_from_u64(off) else {
            return Ok(None);
        };
        let Some(len) = index_from_u64(sec.logical_size) else {
            return Ok(None);
        };
        let Some(abs_start) = root.start().checked_add(start_rel) else {
            return Ok(None);
        };
        let Some(abs_end) = abs_start.checked_add(len) else {
            return Ok(None);
        };
        return Ok(root.child(abs_start, abs_end));
    }

    let Some(sec) = opened.sections.iter().find(|s| s.name == section_name) else {
        return Ok(None);
    };
    if sec.encrypted || sec.logical_size == 0 || sec.pages.is_empty() {
        return Ok(None);
    }
    if sec.logical_size > MAX_DATA_SECTION_BYTES {
        losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
            "section '{section_name}' logical size {} exceeds {MAX_DATA_SECTION_BYTES}-byte ceiling",
            sec.logical_size
        )));
        return Ok(None);
    }
    let Some(logical_usize) = index_from_u64(sec.logical_size) else {
        return Ok(None);
    };

    let mut sink = SectionSink { losses, given_up };
    match opened.header.version.generation() {
        ContainerGeneration::R2004Paged => {
            read_r2004_logical_section(ctx, root, opened, sec, logical_usize, work, &mut sink)
        }
        ContainerGeneration::R2007ReedSolomon => {
            read_r2007_logical_section(ctx, root, opened, sec, logical_usize, work, &mut sink)
        }
        ContainerGeneration::R13ToR15 | ContainerGeneration::Legacy => Ok(None),
    }
}

struct SectionSink<'a> {
    losses: &'a mut Vec<LossNote>,
    given_up: &'a mut Vec<GivenUpPart>,
}

/// Records a section or system-page failure as a digest-only given-up part and
/// a matching `SectionDirectoryUnreadable` loss.
fn give_up_section<'a>(
    ctx: &DecodeContext<'a>,
    kind: &'static str,
    label: &str,
    extent: View<'a>,
    error: CodecError,
    sink: &mut SectionSink<'_>,
) -> Result<(), CodecError> {
    let reason = error.to_string();
    let part = Part::new("dwg", kind, extent, [ArenaClass::Model])
        .named(label)
        .digest_only();
    sink.given_up
        .push(ctx.give_up_part(part, Cause::Unreadable, error)?);
    sink.losses.push(
        DwgLossCode::SectionDirectoryUnreadable.note(format!("DWG {kind} '{label}': {reason}")),
    );
    Ok(())
}

/// Maximum assembled logical byte size admitted for a single data section.
// resource-cap: MAX_DATA_SECTION_BYTES = 2
const MAX_DATA_SECTION_BYTES: u64 = 256 * 1024 * 1024;

fn write_zero_padding(
    writer: &mut cadmpeg_core::decode::ExpandWriter<'_, '_>,
    mut count: usize,
) -> Result<(), CodecError> {
    static ZEROS: [u8; 64 * 1024] = [0_u8; 64 * 1024];
    while count > 0 {
        let step = count.min(ZEROS.len());
        let Some(chunk) = ZEROS.get(..step) else {
            return Err(CodecError::Malformed(
                "zero padding slice out of range".into(),
            ));
        };
        writer.write(chunk)?;
        count = count
            .checked_sub(step)
            .ok_or_else(|| CodecError::Malformed("zero padding count underflow".into()))?;
    }
    Ok(())
}

fn read_r2004_logical_section<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    opened: &OpenedDocument,
    sec: &SectionEntry,
    logical_len: usize,
    work: &WorkBudget,
    sink: &mut SectionSink<'_>,
) -> Result<Option<View<'a>>, CodecError> {
    let max_page = index_from_u64(sec.max_page_size).unwrap_or(0);
    if sec.compressed && max_page == 0 {
        sink.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2004 compressed section '{}' declares zero max page size",
                sec.name
            )));
        return Ok(None);
    }
    if u64_from_index(logical_len) > MAX_DATA_SECTION_BYTES
        || u64_from_index(logical_len) > ctx.per_expand_allowance()
        || !work.charge_by(logical_len)
    {
        sink.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2004 section '{}' allocation ({logical_len} bytes) exceeds budget or cap",
                sec.name
            )));
        return Ok(None);
    }

    let mut seen_pages = std::collections::BTreeSet::new();
    let mut ordered_pages: Vec<(usize, usize, usize, i64)> = Vec::new();

    for page_ref in &sec.pages {
        if !work.charge() {
            sink.losses.push(
                DwgLossCode::BodyScanCapped
                    .note(format!("R2004 section '{}' reached work bound", sec.name)),
            );
            return Ok(None);
        }
        if !seen_pages.insert(page_ref.page_id) {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2004 section '{}' references duplicate page {}",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        let Some(phys) = opened.page_map.get(&page_ref.page_id).copied() else {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2004 section '{}' missing page {}",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        };
        let Some(off_usize) = index_from_u64(phys.offset) else {
            return Ok(None);
        };
        let Some(hdr_end) = off_usize.checked_add(R2004_DATA_PAGE_HEADER_LEN) else {
            return Ok(None);
        };
        let Some(hdr_slice) = root.window().get(off_usize..hdr_end) else {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2004 section '{}' page {} header escapes input",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        };
        let Ok(offset_lo32) = u32::try_from(phys.offset & 0xFFFF_FFFF) else {
            return Ok(None);
        };
        let mask = R2004_DATA_PAGE_MASK_KEY ^ offset_lo32;
        let mut hdr_view = View::over_retained(hdr_slice);
        let mut words = [0_u32; 8];
        for slot in &mut words {
            let Some(raw_w) = hdr_view.u32_le() else {
                return Ok(None);
            };
            *slot = raw_w ^ mask;
        }
        let [page_type, _, data_size_w, _, start_off_w, _, _, _] = words;
        if page_type != R2004_DATA_PAGE_TYPE {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2004 section '{}' page {} has invalid page type 0x{page_type:08x}",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        let data_size = index_from_u32(data_size_w);
        let start_off = index_from_u32(start_off_w);
        let Some(payload_end) = hdr_end.checked_add(data_size) else {
            return Ok(None);
        };
        if root.window().get(hdr_end..payload_end).is_none() {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2004 section '{}' page {} payload escapes input",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        if start_off > logical_len {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2004 section '{}' page {} starts past logical size",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        if sec.compressed
            && (u64_from_index(max_page) > MAX_DATA_SECTION_BYTES
                || u64_from_index(max_page) > ctx.per_expand_allowance()
                || start_off.checked_add(max_page).is_none())
        {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2004 compressed section '{}' page {} exceeds page-size bounds",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        ordered_pages.push((start_off, hdr_end, data_size, page_ref.page_id));
    }

    ordered_pages.sort_by_key(|p| p.0);

    // Stream sorted pages straight into the expansion writer inside a part
    // scope so a single damaged or oversized section cannot fuse the session.
    let first_extent = ordered_pages
        .first()
        .and_then(|&(_, hdr_end, data_size, _)| {
            let abs_start = root.start().checked_add(hdr_end)?;
            let abs_end = abs_start.checked_add(data_size)?;
            root.child(abs_start, abs_end)
        })
        .unwrap_or(root);
    let assembled = ctx.run_part(|| -> Result<Result<View<'a>, String>, CodecError> {
        let mut writer = ctx.begin_expand(ExpandSpec::Exact(u64_from_index(logical_len)))?;
        let mut written = 0_usize;
        let mut scratch = Vec::new();

        for (start_off, hdr_end, data_size, page_id) in ordered_pages {
            if start_off < written {
                return Ok(Err(format!(
                    "R2004 section '{}' page {page_id} overlaps earlier page data",
                    sec.name
                )));
            }
            if start_off > written {
                let pad = start_off
                    .checked_sub(written)
                    .ok_or_else(|| CodecError::Malformed("R2004 page gap underflow".into()))?;
                write_zero_padding(&mut writer, pad)?;
                written = start_off;
            }
            let Some(payload_end) = hdr_end.checked_add(data_size) else {
                return Ok(Err(format!(
                    "R2004 section '{}' page {page_id} payload offset overflows",
                    sec.name
                )));
            };
            let Some(payload) = root.window().get(hdr_end..payload_end) else {
                return Ok(Err(format!(
                    "R2004 section '{}' page {page_id} payload escapes input",
                    sec.name
                )));
            };
            if sec.compressed {
                if let Err(reason) = decompress_r2004_page(payload, max_page, &mut scratch, work) {
                    return Ok(Err(format!(
                        "R2004 section '{}' page {page_id} decompression failed: {reason}",
                        sec.name
                    )));
                }
                let avail = logical_len.checked_sub(written).ok_or_else(|| {
                    CodecError::Malformed("R2004 remaining length underflow".into())
                })?;
                let take = scratch.len().min(avail);
                if let Some(src) = scratch.get(..take) {
                    writer.write(src)?;
                    written = written.checked_add(take).ok_or_else(|| {
                        CodecError::Malformed("R2004 written offset overflow".into())
                    })?;
                }
            } else {
                let avail = logical_len.checked_sub(written).ok_or_else(|| {
                    CodecError::Malformed("R2004 remaining length underflow".into())
                })?;
                let take = data_size.min(avail);
                let Some(src) = payload.get(..take) else {
                    return Ok(Err(format!(
                        "R2004 section '{}' page {page_id} exceeds section bounds",
                        sec.name
                    )));
                };
                writer.write(src)?;
                written = written
                    .checked_add(take)
                    .ok_or_else(|| CodecError::Malformed("R2004 written offset overflow".into()))?;
            }
        }
        if written < logical_len {
            let pad = logical_len
                .checked_sub(written)
                .ok_or_else(|| CodecError::Malformed("R2004 trailing padding underflow".into()))?;
            write_zero_padding(&mut writer, pad)?;
        }
        Ok(Ok(writer.finalize()?))
    })?;
    match assembled {
        Ok(Ok(view)) => Ok(Some(view)),
        Ok(Err(reason)) => {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(reason));
            Ok(None)
        }
        Err(error) => {
            give_up_section(ctx, "section", &sec.name, first_extent, error, sink)?;
            Ok(None)
        }
    }
}

fn read_r2007_logical_section<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    opened: &OpenedDocument,
    sec: &SectionEntry,
    logical_len: usize,
    work: &WorkBudget,
    sink: &mut SectionSink<'_>,
) -> Result<Option<View<'a>>, CodecError> {
    if u64_from_index(logical_len) > ctx.per_expand_allowance() || !work.charge_by(logical_len) {
        sink.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2007 section '{}' allocation ({logical_len} bytes) exceeds budget or cap",
                sec.name
            )));
        return Ok(None);
    }

    let k_u64 = u64_from_index(RS_DATA_LEN);
    let Some(k_minus_1) = k_u64.checked_sub(1) else {
        return Ok(None);
    };
    let mut sum_uncomp = 0_usize;
    let mut seen_pages = std::collections::BTreeSet::new();
    let mut ordered_pages: Vec<(usize, usize, SectionPageRef, PhysicalPage)> = Vec::new();

    for page_ref in &sec.pages {
        if !work.charge() {
            sink.losses.push(
                DwgLossCode::BodyScanCapped
                    .note(format!("R2007 section '{}' reached work bound", sec.name)),
            );
            return Ok(None);
        }
        if !seen_pages.insert(page_ref.page_id) {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2007 section '{}' references duplicate page {}",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        if page_ref.data_size > 0 && page_ref.uncomp_size == 0 {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2007 section '{}' page {} declares nonzero data with zero uncompressed size",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        let Some(phys) = opened.page_map.get(&page_ref.page_id).copied() else {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2007 section '{}' missing page {}",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        };
        if page_ref.data_size > phys.size {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2007 section '{}' page {} data size {} exceeds physical page size {}",
                    sec.name, page_ref.page_id, page_ref.data_size, phys.size
                )));
            return Ok(None);
        }
        let Some(off_usize) = index_from_u64(phys.offset) else {
            return Ok(None);
        };
        let Some(page_sz_usize) = index_from_u64(phys.size) else {
            return Ok(None);
        };
        let Some(page_end) = off_usize.checked_add(page_sz_usize) else {
            return Ok(None);
        };
        if root.window().get(off_usize..page_end).is_none() {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2007 section '{}' page {} escapes input",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        let Some(dst_off) = index_from_u64(page_ref.start_offset) else {
            return Ok(None);
        };
        let Some(uncomp_usize) = index_from_u64(page_ref.uncomp_size) else {
            return Ok(None);
        };
        sum_uncomp = match sum_uncomp.checked_add(uncomp_usize) {
            Some(next) if next <= logical_len => next,
            _ => {
                sink.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "R2007 section '{}' pages exceed logical size",
                        sec.name
                    )));
                return Ok(None);
            }
        };
        let Some(dst_end) = dst_off.checked_add(uncomp_usize) else {
            return Ok(None);
        };
        if dst_end > logical_len {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2007 section '{}' page {} writes past logical size",
                    sec.name, page_ref.page_id
                )));
            return Ok(None);
        }
        ordered_pages.push((dst_off, uncomp_usize, *page_ref, phys));
    }

    ordered_pages.sort_by_key(|p| p.0);

    let first_extent = ordered_pages
        .first()
        .and_then(|&(_, _, _, phys)| {
            let off_usize = index_from_u64(phys.offset)?;
            let page_sz_usize = index_from_u64(phys.size)?;
            let abs_start = root.start().checked_add(off_usize)?;
            let abs_end = abs_start.checked_add(page_sz_usize)?;
            root.child(abs_start, abs_end)
        })
        .unwrap_or(root);
    let assembled = ctx.run_part(
        || -> Result<Result<View<'a>, (DwgLossCode, String)>, CodecError> {
            let mut writer = ctx.begin_expand(ExpandSpec::Exact(u64_from_index(logical_len)))?;
            let mut written = 0_usize;
            let mut scratch = Vec::new();

            for (dst_off, uncomp_usize, page_ref, phys) in ordered_pages {
                if dst_off < written {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} overlaps earlier page data",
                            sec.name, page_ref.page_id
                        ),
                    )));
                }
                if dst_off > written {
                    let pad = dst_off
                        .checked_sub(written)
                        .ok_or_else(|| CodecError::Malformed("R2007 page gap underflow".into()))?;
                    write_zero_padding(&mut writer, pad)?;
                    written = dst_off;
                }
                let Some(off_usize) = index_from_u64(phys.offset) else {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} offset overflows",
                            sec.name, page_ref.page_id
                        ),
                    )));
                };
                let Some(page_sz_usize) = index_from_u64(phys.size) else {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} size overflows",
                            sec.name, page_ref.page_id
                        ),
                    )));
                };
                let Some(page_end) = off_usize.checked_add(page_sz_usize) else {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} end overflows",
                            sec.name, page_ref.page_id
                        ),
                    )));
                };
                let Some(page_raw) = root.window().get(off_usize..page_end) else {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} escapes input",
                            sec.name, page_ref.page_id
                        ),
                    )));
                };

                let Some(aligned) = page_ref.data_size.checked_add(7).map(|v| v & !7) else {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} aligned size overflows",
                            sec.name, page_ref.page_id
                        ),
                    )));
                };
                let Some(blocks_u64) = aligned
                    .checked_add(k_minus_1)
                    .and_then(|v| v.checked_div(k_u64))
                else {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} RS block count overflows",
                            sec.name, page_ref.page_id
                        ),
                    )));
                };
                let Some(rs_coded_size) = blocks_u64
                    .checked_mul(u64_from_index(RS_CODEWORD_LEN))
                    .and_then(|v| v.checked_add(31))
                    .map(|v| v & !31)
                else {
                    return Ok(Err((
                        DwgLossCode::SectionDirectoryUnreadable,
                        format!(
                            "R2007 section '{}' page {} RS coded size overflows",
                            sec.name, page_ref.page_id
                        ),
                    )));
                };
                let use_rs = page_ref.data_size != page_ref.uncomp_size
                    || (sec.encoding != 1 && phys.size == rs_coded_size);
                let mut page_written = 0_usize;
                if use_rs {
                    let Some(blocks) = index_from_u64(blocks_u64) else {
                        return Ok(Err((
                            DwgLossCode::SectionDirectoryUnreadable,
                            format!(
                                "R2007 section '{}' page {} RS block count overflows index",
                                sec.name, page_ref.page_id
                            ),
                        )));
                    };
                    if blocks == 0 || blocks > MAX_RS_SYSTEM_BLOCKS {
                        return Ok(Err((
                            DwgLossCode::SectionDirectoryUnreadable,
                            format!(
                                "R2007 section '{}' page {} RS block count {blocks} out of bounds",
                                sec.name, page_ref.page_id
                            ),
                        )));
                    }
                    let Some(enc_len) = blocks.checked_mul(RS_CODEWORD_LEN) else {
                        return Ok(Err((
                            DwgLossCode::SectionDirectoryUnreadable,
                            format!(
                                "R2007 section '{}' page {} RS encoded length overflows",
                                sec.name, page_ref.page_id
                            ),
                        )));
                    };
                    if !work.charge_by(enc_len) {
                        return Ok(Err((
                            DwgLossCode::BodyScanCapped,
                            format!(
                                "R2007 section '{}' page {} RS decode reached work bound",
                                sec.name, page_ref.page_id
                            ),
                        )));
                    }
                    let Some(enc_slice) = page_raw.get(..enc_len) else {
                        return Ok(Err((
                            DwgLossCode::SectionDirectoryUnreadable,
                            format!(
                                "R2007 section '{}' page {} shorter than RS payload",
                                sec.name, page_ref.page_id
                            ),
                        )));
                    };
                    let Some(pedata) = rs_deinterleave(enc_slice, blocks, RS_DATA_LEN) else {
                        return Ok(Err((
                            DwgLossCode::SectionDirectoryUnreadable,
                            format!(
                                "R2007 section '{}' page {} RS deinterleave failed",
                                sec.name, page_ref.page_id
                            ),
                        )));
                    };
                    if page_ref.data_size < page_ref.uncomp_size {
                        let Some(comp_usize) = index_from_u64(page_ref.data_size) else {
                            return Ok(Err((
                                DwgLossCode::SectionDirectoryUnreadable,
                                format!(
                                    "R2007 section '{}' page {} compressed size overflows",
                                    sec.name, page_ref.page_id
                                ),
                            )));
                        };
                        let Some(comp_slice) = pedata.get(..comp_usize) else {
                            return Ok(Err((
                                DwgLossCode::SectionDirectoryUnreadable,
                                format!(
                                    "R2007 section '{}' page {} compressed payload truncated",
                                    sec.name, page_ref.page_id
                                ),
                            )));
                        };
                        if let Err(reason) =
                            decompress_r2007_page(comp_slice, uncomp_usize, &mut scratch, work)
                        {
                            return Ok(Err((
                                DwgLossCode::SectionDirectoryUnreadable,
                                format!(
                                    "R2007 section '{}' page {} decompression failed: {reason}",
                                    sec.name, page_ref.page_id
                                ),
                            )));
                        }
                        let copy_len = scratch.len().min(uncomp_usize);
                        if let Some(src) = scratch.get(..copy_len) {
                            writer.write(src)?;
                            page_written = copy_len;
                        }
                    } else if let Some(src) = pedata.get(..uncomp_usize) {
                        writer.write(src)?;
                        page_written = uncomp_usize;
                    }
                } else if let Some(src) = page_raw.get(..uncomp_usize) {
                    writer.write(src)?;
                    page_written = uncomp_usize;
                }
                if page_written < uncomp_usize {
                    let pad = uncomp_usize.checked_sub(page_written).ok_or_else(|| {
                        CodecError::Malformed("R2007 page padding underflow".into())
                    })?;
                    write_zero_padding(&mut writer, pad)?;
                }
                written = written
                    .checked_add(uncomp_usize)
                    .ok_or_else(|| CodecError::Malformed("R2007 written offset overflow".into()))?;
            }
            if written < logical_len {
                let pad = logical_len.checked_sub(written).ok_or_else(|| {
                    CodecError::Malformed("R2007 trailing padding underflow".into())
                })?;
                write_zero_padding(&mut writer, pad)?;
            }
            Ok(Ok(writer.finalize()?))
        },
    )?;
    match assembled {
        Ok(Ok(view)) => Ok(Some(view)),
        Ok(Err((code, reason))) => {
            sink.losses.push(code.note(reason));
            Ok(None)
        }
        Err(error) => {
            give_up_section(ctx, "section", &sec.name, first_extent, error, sink)?;
            Ok(None)
        }
    }
}

enum ProbedHeader {
    R13ToR15 {
        meta: FileMetadataHeader,
        locators: Vec<(u8, u32, u32)>,
        crc_ok: bool,
    },
    R2004Paged {
        meta: FileMetadataHeader,
        hdr2004: R2004HeaderData,
    },
    R2007ReedSolomon {
        meta: FileMetadataHeader,
        hdr2007: R2007HeaderData,
    },
}

#[derive(Debug, Clone, Copy)]
struct R2004HeaderData {
    second_header_addr: u64,
    section_page_map_addr: u64,
    section_map_id: u32,
    crc_ok: bool,
}

#[derive(Debug, Clone, Copy)]
struct R2007HeaderData {
    file_size: u64,
    pages_map_correction_factor: u64,
    pages_map_offset: u64,
    pages_map_size_compressed: u64,
    pages_map_size_uncompressed: u64,
    sections_map_size_compressed: u64,
    sections_map_id: u64,
    sections_map_size_uncompressed: u64,
    sections_map_correction_factor: u64,
}

fn probe_header(mut cursor: View<'_>) -> Option<ProbedHeader> {
    if cursor.remaining() < 0x19 {
        return None;
    }
    let tag = cursor.array::<6>()?;
    let version = DwgVersion::from_tag(tag)?;
    let zeros = cursor.array::<5>()?; // 0x06..0x0B
    if zeros != [0, 0, 0, 0, 0] {
        return None;
    }
    let maintenance_version = cursor.u8()?; // 0x0B
    let flag_0c = cursor.u8()?; // 0x0C
    if !matches!(flag_0c, 0x00 | 0x01 | 0x03) {
        return None;
    }
    let preview_addr = cursor.u32_le()?; // 0x0D..0x11

    match version.generation() {
        ContainerGeneration::R13ToR15 => {
            cursor.skip(2)?; // 0x11..0x13
            let codepage = cursor.u16_le()?; // 0x13..0x15
            let locator_count = cursor.u32_le()?; // 0x15..0x19
            if !(R13_MIN_LOCATORS..=R13_MAX_LOCATORS).contains(&locator_count) {
                return None;
            }
            let count_usize = index_from_u32(locator_count);
            let mut locators = Vec::new();
            for _ in 0..count_usize {
                let rec_no = cursor.u8()?;
                let seeker = cursor.u32_le()?;
                let size = cursor.u32_le()?;
                locators.push((rec_no, seeker, size));
            }
            let crc_offset = cursor.position();
            let stored_crc = cursor.u16_le()?;
            let sentinel = cursor.array::<16>()?;
            if sentinel != R13_HEADER_SENTINEL {
                return None;
            }
            let header_prefix = cursor.window().get(..crc_offset)?;
            let xor_mask = r13_header_crc_xor(locator_count)?;
            let crc_ok = (crc16_dwg(0, header_prefix) ^ xor_mask) == stored_crc;

            let meta = FileMetadataHeader {
                version,
                maintenance_version,
                preview_addr,
                app_version: None,
                app_maintenance_version: None,
                codepage,
                security_flags: 0,
                summary_info_addr: 0,
                vba_project_addr: 0,
                app_info_addr: 0,
            };
            Some(ProbedHeader::R13ToR15 {
                meta,
                locators,
                crc_ok,
            })
        }
        ContainerGeneration::R2004Paged => {
            if cursor.window().len() < R2004_HEADER_LEN {
                return None;
            }
            let app_version = cursor.u8()?; // 0x11
            let app_maintenance_version = cursor.u8()?; // 0x12
            let codepage = cursor.u16_le()?; // 0x13..0x15
            cursor.skip(3)?; // 0x15..0x18 (reserved / writer app flags)
            let security_flags = cursor.u32_le()?; // 0x18..0x1C
            cursor.skip(4)?; // 0x1C..0x20
            let summary_info_addr = cursor.u32_le()?; // 0x20..0x24
            let vba_project_addr = cursor.u32_le()?; // 0x24..0x28
            let hdr_marker = cursor.u32_le()?; // 0x28..0x2C
            if hdr_marker != 0x0000_0080 {
                return None;
            }
            cursor.seek(0x80)?;
            let encrypted = cursor.array::<0x6C>()?;
            let mut decrypted = [0_u8; 0x6C];
            for ((dst, &enc), &mask) in decrypted
                .iter_mut()
                .zip(encrypted.iter())
                .zip(R2004_HEADER_MASK.iter())
            {
                *dst = enc ^ mask;
            }

            let mut dec_view = View::over_retained(&decrypted);
            let file_id = dec_view.array::<12>()?;
            if &file_id != R2004_FILE_ID {
                return None;
            }
            dec_view.skip(4)?; // 0x0C..0x10
            let hdr_size_field = dec_view.u32_le()?; // 0x10
            let hdr_version_field = dec_view.u32_le()?; // 0x14
            if hdr_size_field != 0x6C || hdr_version_field != 0x04 {
                return None;
            }
            dec_view.seek(0x34)?;
            let second_header_addr = dec_view.u64_le()?;
            dec_view.seek(0x54)?;
            let section_page_map_rel = dec_view.u64_le()?;
            let section_page_map_addr = section_page_map_rel.checked_add(R2004_PAGE_BASE)?;
            let section_map_id = dec_view.u32_le()?; // 0x5C
            dec_view.seek(0x68)?;
            let stored_crc = dec_view.u32_le()?;

            let mut crc_buf = decrypted;
            if let Some(crc_slot) = crc_buf.get_mut(0x68..0x6C) {
                crc_slot.fill(0);
            }
            let crc_ok = crc32_ieee(&crc_buf) == stored_crc;

            let meta = FileMetadataHeader {
                version,
                maintenance_version,
                preview_addr,
                app_version: Some(app_version),
                app_maintenance_version: Some(app_maintenance_version),
                codepage,
                security_flags,
                summary_info_addr,
                vba_project_addr,
                app_info_addr: 0,
            };
            Some(ProbedHeader::R2004Paged {
                meta,
                hdr2004: R2004HeaderData {
                    second_header_addr,
                    section_page_map_addr,
                    section_map_id,
                    crc_ok,
                },
            })
        }
        ContainerGeneration::R2007ReedSolomon => {
            if cursor.window().len() < R2007_HEADER_LEN {
                return None;
            }
            let app_version = cursor.u8()?; // 0x11
            let app_maintenance_version = cursor.u8()?; // 0x12
            let codepage = cursor.u16_le()?; // 0x13..0x15
            cursor.skip(3)?; // 0x15..0x18 (reserved / writer app flags)
            let security_flags = cursor.u32_le()?; // 0x18..0x1C
            cursor.skip(4)?; // 0x1C..0x20
            let summary_info_addr = cursor.u32_le()?; // 0x20..0x24
            let vba_project_addr = cursor.u32_le()?; // 0x24..0x28
            let hdr_marker = cursor.u32_le()?; // 0x28..0x2C
            if hdr_marker != 0x0000_0080 {
                return None;
            }
            let app_info_addr = cursor.u32_le()?; // 0x2C..0x30

            let rs_slice = cursor.window().get(0x80..R2007_HEADER_RS_END)?;
            let rs_data = rs_deinterleave(rs_slice, R2007_HEADER_RS_BLOCKS, RS_SYSTEM_DATA_LEN)?;
            let mut rs_view = View::over_retained(&rs_data);
            rs_view.seek(0x18)?;
            let compr_len = rs_view.i32_le()?;
            rs_view.skip(4)?; // len2
            if compr_len == 0 {
                return None;
            }
            let payload_len = index_from_u32(compr_len.unsigned_abs());
            let payload = rs_view.take(payload_len)?;

            let decomp_bytes = if compr_len < 0 {
                if payload.len() < R2007_DECOMPRESSED_HEADER_LEN {
                    return None;
                }
                payload.get(..R2007_DECOMPRESSED_HEADER_LEN)?.to_vec()
            } else {
                let detect_work = WorkBudget::new(MAX_DETECT_HEADER_WORK);
                decompress_r2007_fixed(
                    View::over_retained(payload),
                    R2007_DECOMPRESSED_HEADER_LEN,
                    &detect_work,
                )?
            };

            let mut hdr_view = View::over_retained(&decomp_bytes);
            let header_size = hdr_view.u64_le()?; // 0x00
            let file_size = hdr_view.u64_le()?; // 0x08
            if header_size != R2007_EXPECTED_HEADER_SIZE {
                return None;
            }
            hdr_view.seek(0x18)?;
            let pages_map_correction_factor = hdr_view.u64_le()?;
            hdr_view.seek(0x38)?;
            let pages_map_rel = hdr_view.u64_le()?;
            let pages_map_offset = pages_map_rel.checked_add(R2007_PAGE_BASE)?;
            hdr_view.seek(0x50)?;
            let pages_map_size_compressed = hdr_view.u64_le()?;
            let pages_map_size_uncompressed = hdr_view.u64_le()?;
            hdr_view.seek(0xB0)?;
            let sections_map_size_compressed = hdr_view.u64_le()?;
            hdr_view.seek(0xC0)?;
            let sections_map_id = hdr_view.u64_le()?;
            let sections_map_size_uncompressed = hdr_view.u64_le()?;
            hdr_view.seek(0xD8)?;
            let sections_map_correction_factor = hdr_view.u64_le()?;
            hdr_view.seek(0xE8)?;
            let stream_version = hdr_view.u64_le()?;
            if stream_version != R2007_STREAM_VERSION {
                return None;
            }

            let meta = FileMetadataHeader {
                version,
                maintenance_version,
                preview_addr,
                app_version: Some(app_version),
                app_maintenance_version: Some(app_maintenance_version),
                codepage,
                security_flags,
                summary_info_addr,
                vba_project_addr,
                app_info_addr,
            };
            Some(ProbedHeader::R2007ReedSolomon {
                meta,
                hdr2007: R2007HeaderData {
                    file_size,
                    pages_map_correction_factor,
                    pages_map_offset,
                    pages_map_size_compressed,
                    pages_map_size_uncompressed,
                    sections_map_size_compressed,
                    sections_map_id,
                    sections_map_size_uncompressed,
                    sections_map_correction_factor,
                },
            })
        }
        ContainerGeneration::Legacy => None,
    }
}

fn load_r2004_directory(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    hdr: &R2004HeaderData,
    work: &WorkBudget,
    dir: &mut DirectoryState,
) -> Result<(), CodecError> {
    let mut sink = SectionSink {
        losses: &mut dir.losses,
        given_up: &mut dir.given_up,
    };
    let Some(pm_view) = read_r2004_system_page(
        ctx,
        root,
        hdr.section_page_map_addr,
        R2004_SYS_PAGE_MAP_TYPE,
        "section page map",
        work,
        &mut sink,
    )?
    else {
        return Ok(());
    };

    let mut cur_offset = R2004_PAGE_BASE;
    let mut pm_cursor = pm_view;
    let mut entries_seen: usize = 0;
    while pm_cursor.remaining() >= 8 {
        if !work.charge() {
            dir.losses.push(
                DwgLossCode::BodyScanCapped
                    .note("R2004 section page map scan reached its work bound"),
            );
            return Ok(());
        }
        entries_seen = match entries_seen.checked_add(1) {
            Some(next) if next <= MAX_PAGE_MAP_ENTRIES => next,
            _ => {
                dir.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "R2004 section page map exceeds maximum {MAX_PAGE_MAP_ENTRIES} entries"
                    )));
                return Ok(());
            }
        };
        let Some(page_num) = pm_cursor.i32_le() else {
            break;
        };
        let Some(page_size) = pm_cursor.u32_le() else {
            break;
        };
        let page_size_u64 = u64::from(page_size);
        if page_num < 0 {
            if pm_cursor.skip(16).is_none() {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note("truncated gap descriptor in R2004 section page map"),
                );
                return Ok(());
            }
            if let Some(next_gaps) = dir.gap_count.checked_add(1) {
                dir.gap_count = next_gaps;
            }
        } else {
            dir.page_map.insert(
                i64::from(page_num),
                PhysicalPage {
                    offset: cur_offset,
                    size: page_size_u64,
                },
            );
            if let Some(next_pages) = dir.page_count.checked_add(1) {
                dir.page_count = next_pages;
            }
        }
        cur_offset = match cur_offset.checked_add(page_size_u64) {
            Some(next) => next,
            None => {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note("R2004 section page map offset overflow"),
                );
                return Ok(());
            }
        };
    }

    let Some(sm_page) = dir.page_map.get(&i64::from(hdr.section_map_id)).copied() else {
        dir.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "section map page ID {} is absent from R2004 section page map",
                hdr.section_map_id
            )));
        return Ok(());
    };

    let mut sink = SectionSink {
        losses: &mut dir.losses,
        given_up: &mut dir.given_up,
    };
    let Some(sm_view) = read_r2004_system_page(
        ctx,
        root,
        sm_page.offset,
        R2004_SYS_SECTION_MAP_TYPE,
        "data section map",
        work,
        &mut sink,
    )?
    else {
        return Ok(());
    };

    let mut sm_cursor = sm_view;
    let Some(num_desc) = sm_cursor.u32_le() else {
        dir.losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note("R2004 data section map is truncated before section count"),
        );
        return Ok(());
    };
    if sm_cursor.skip(16).is_none() {
        dir.losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note("R2004 data section map header is truncated"),
        );
        return Ok(());
    }
    let num_desc_usize = index_from_u32(num_desc);
    if num_desc_usize > MAX_SECTION_DESCRIPTIONS {
        dir.losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
            "R2004 data section map declares {num_desc_usize} sections exceeding bound {MAX_SECTION_DESCRIPTIONS}"
        )));
        return Ok(());
    }

    for desc_idx in 0..num_desc_usize {
        if !work.charge() {
            dir.losses.push(
                DwgLossCode::BodyScanCapped
                    .note("R2004 data section map parse reached its work bound"),
            );
            return Ok(());
        }
        let Some(logical_size) = sm_cursor.u64_le() else {
            dir.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "truncated R2004 section description at index {desc_idx}"
                )));
            return Ok(());
        };
        let Some(sec_page_count) = sm_cursor.u32_le() else {
            dir.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "truncated R2004 section page count at index {desc_idx}"
                )));
            return Ok(());
        };
        let Some(max_page_size) = sm_cursor.u32_le() else {
            dir.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "truncated R2004 section max page size at index {desc_idx}"
                )));
            return Ok(());
        };
        if sm_cursor.skip(4).is_none() {
            dir.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "truncated R2004 section header at index {desc_idx}"
                )));
            return Ok(());
        }
        let Some(comp_flag) = sm_cursor.u32_le() else {
            dir.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "truncated R2004 section compression flag at index {desc_idx}"
                )));
            return Ok(());
        };
        if sm_cursor.skip(4).is_none() {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note(format!("truncated R2004 section ID at index {desc_idx}")),
            );
            return Ok(());
        }
        let Some(enc_flag) = sm_cursor.u32_le() else {
            dir.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "truncated R2004 section encryption flag at index {desc_idx}"
                )));
            return Ok(());
        };
        let Some(name_raw) = sm_cursor.array::<64>() else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note(format!("truncated R2004 section name at index {desc_idx}")),
            );
            return Ok(());
        };
        let name = parse_ascii_cstr(&name_raw);

        let page_count_usize = index_from_u32(sec_page_count);
        if page_count_usize > MAX_SECTION_PAGES {
            dir.losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2004 section '{name}' declares {page_count_usize} pages exceeding bound {MAX_SECTION_PAGES}"
            )));
            return Ok(());
        }
        let mut pages = Vec::new();
        for _ in 0..page_count_usize {
            if !work.charge() {
                dir.losses.push(
                    DwgLossCode::BodyScanCapped
                        .note("R2004 section page list parse reached its work bound"),
                );
                return Ok(());
            }
            let Some(page_num) = sm_cursor.u32_le() else {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note(format!("truncated R2004 page entry in section '{name}'")),
                );
                return Ok(());
            };
            let Some(data_size) = sm_cursor.u32_le() else {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note(format!("truncated R2004 page size in section '{name}'")),
                );
                return Ok(());
            };
            let Some(start_offset) = sm_cursor.u64_le() else {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note(format!("truncated R2004 page offset in section '{name}'")),
                );
                return Ok(());
            };
            pages.push(SectionPageRef {
                page_id: i64::from(page_num),
                data_size: u64::from(data_size),
                uncomp_size: u64::from(max_page_size),
                start_offset,
            });
        }

        dir.sections.push(SectionEntry {
            name,
            logical_size,
            page_count: u64::from(sec_page_count),
            max_page_size: u64::from(max_page_size),
            compressed: comp_flag == 2,
            encrypted: enc_flag == 1,
            encoding: u64::from(comp_flag),
            flat_offset: None,
            pages,
        });
    }

    dir.directory_loaded = true;
    Ok(())
}

fn read_r2004_system_page<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    offset: u64,
    expected_type: u32,
    label: &str,
    work: &WorkBudget,
    sink: &mut SectionSink<'_>,
) -> Result<Option<View<'a>>, CodecError> {
    let Some(off_usize) = index_from_u64(offset) else {
        sink.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2004 {label} offset {offset} exceeds addressable memory"
            )));
        return Ok(None);
    };
    let Some(hdr_end) = off_usize.checked_add(0x14) else {
        sink.losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2004 {label} header offset overflow")),
        );
        return Ok(None);
    };
    let Some(abs_start) = root.start().checked_add(off_usize) else {
        sink.losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2004 {label} start offset overflow")),
        );
        return Ok(None);
    };
    let Some(abs_hdr_end) = root.start().checked_add(hdr_end) else {
        sink.losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2004 {label} header end overflow")),
        );
        return Ok(None);
    };
    let Some(mut hdr_view) = root.child(abs_start, abs_hdr_end) else {
        sink.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2004 {label} header at offset 0x{offset:x} escapes input bounds"
            )));
        return Ok(None);
    };

    let Some(page_type) = hdr_view.u32_le() else {
        return Ok(None);
    };
    let Some(decomp_size) = hdr_view.u32_le() else {
        return Ok(None);
    };
    let Some(comp_size) = hdr_view.u32_le() else {
        return Ok(None);
    };
    let Some(comp_type) = hdr_view.u32_le() else {
        return Ok(None);
    };
    let Some(stored_checksum) = hdr_view.u32_le() else {
        return Ok(None);
    };

    if page_type != expected_type {
        sink.losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
            "R2004 {label} has unexpected page type 0x{page_type:08x} (expected 0x{expected_type:08x})"
        )));
        return Ok(None);
    }

    let comp_usize = index_from_u32(comp_size);
    let Some(abs_payload_end) = abs_hdr_end.checked_add(comp_usize) else {
        sink.losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2004 {label} payload length overflow")),
        );
        return Ok(None);
    };
    let Some(payload_view) = root.child(abs_hdr_end, abs_payload_end) else {
        sink.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2004 {label} payload ({comp_size} bytes) extends past end of input"
            )));
        return Ok(None);
    };

    let mut hdr_for_csum = [0_u8; 0x14];
    if let Some(raw_hdr) = off_usize
        .checked_add(0x10)
        .and_then(|end| root.window().get(off_usize..end))
    {
        if let Some(dst) = hdr_for_csum.get_mut(..0x10) {
            dst.copy_from_slice(raw_hdr);
        }
        let stage1 = adler_dwg(0, &hdr_for_csum);
        let stage2 = adler_dwg(stage1, payload_view.window());
        if stage2 != stored_checksum {
            sink.losses.push(DwgLossCode::ContainerNoncanonical.note(format!(
                "R2004 {label} page checksum mismatch (stored 0x{stored_checksum:08x}, computed 0x{stage2:08x})"
            )));
        }
    }

    if comp_type == 1 {
        return Ok(Some(payload_view));
    }
    if comp_type != 2 {
        sink.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2004 {label} uses unsupported compression type {comp_type}"
            )));
        return Ok(None);
    }

    let outcome =
        ctx.run_part(|| decompress_r2004(ctx, payload_view, u64::from(decomp_size), work))?;
    match outcome {
        Ok(ExpandOutcome::Expanded(view)) => Ok(Some(view)),
        Ok(ExpandOutcome::Unreadable(reason)) => {
            sink.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note(format!("R2004 {label} decompression failed: {reason}")),
            );
            Ok(None)
        }
        Ok(ExpandOutcome::WorkCapped) => {
            sink.losses.push(DwgLossCode::BodyScanCapped.note(format!(
                "R2004 {label} decompression reached its work bound"
            )));
            Ok(None)
        }
        Err(error) => {
            give_up_section(ctx, "system-page", label, payload_view, error, sink)?;
            Ok(None)
        }
    }
}

fn load_r2007_directory(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    hdr: &R2007HeaderData,
    work: &WorkBudget,
    dir: &mut DirectoryState,
) -> Result<(), CodecError> {
    let pm_spec = R2007SystemPageSpec {
        offset: hdr.pages_map_offset,
        comp_size: hdr.pages_map_size_compressed,
        uncomp_size: hdr.pages_map_size_uncompressed,
        correction_factor: hdr.pages_map_correction_factor,
        label: "page map",
    };
    let mut sink = SectionSink {
        losses: &mut dir.losses,
        given_up: &mut dir.given_up,
    };
    let Some(pm_view) = read_r2007_system_page(ctx, root, &pm_spec, work, &mut sink)? else {
        return Ok(());
    };

    let mut cur_offset = R2007_PAGE_BASE;
    let mut pm_cursor = pm_view;
    let mut entries_seen: usize = 0;
    while pm_cursor.remaining() >= 16 {
        if !work.charge() {
            dir.losses.push(
                DwgLossCode::BodyScanCapped.note("R2007 page map scan reached its work bound"),
            );
            return Ok(());
        }
        entries_seen = match entries_seen.checked_add(1) {
            Some(next) if next <= MAX_PAGE_MAP_ENTRIES => next,
            _ => {
                dir.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "R2007 page map exceeds maximum {MAX_PAGE_MAP_ENTRIES} entries"
                    )));
                return Ok(());
            }
        };
        let Some(page_size) = pm_cursor.u64_le() else {
            break;
        };
        let Some(page_id) = pm_cursor.i64_le() else {
            break;
        };
        if page_id < 0 {
            if let Some(next_gaps) = dir.gap_count.checked_add(1) {
                dir.gap_count = next_gaps;
            }
        } else {
            dir.page_map.insert(
                page_id,
                PhysicalPage {
                    offset: cur_offset,
                    size: page_size,
                },
            );
            if let Some(next_pages) = dir.page_count.checked_add(1) {
                dir.page_count = next_pages;
            }
        }
        cur_offset = match cur_offset.checked_add(page_size) {
            Some(next) => next,
            None => {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable.note("R2007 page map offset overflow"),
                );
                return Ok(());
            }
        };
    }

    let Ok(sm_id_i64) = i64::try_from(hdr.sections_map_id) else {
        dir.losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note("R2007 section map ID overflows signed 64-bit range"),
        );
        return Ok(());
    };
    let Some(sm_page) = dir.page_map.get(&sm_id_i64).copied() else {
        dir.losses
            .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "section map page ID {} is absent from R2007 page map",
                hdr.sections_map_id
            )));
        return Ok(());
    };

    let sm_spec = R2007SystemPageSpec {
        offset: sm_page.offset,
        comp_size: hdr.sections_map_size_compressed,
        uncomp_size: hdr.sections_map_size_uncompressed,
        correction_factor: hdr.sections_map_correction_factor,
        label: "section map",
    };
    let mut sink = SectionSink {
        losses: &mut dir.losses,
        given_up: &mut dir.given_up,
    };
    let Some(sm_view) = read_r2007_system_page(ctx, root, &sm_spec, work, &mut sink)? else {
        return Ok(());
    };

    let mut sm_cursor = sm_view;
    let mut section_count: usize = 0;
    while sm_cursor.remaining() >= 64 {
        if !work.charge() {
            dir.losses.push(
                DwgLossCode::BodyScanCapped.note("R2007 section map parse reached its work bound"),
            );
            return Ok(());
        }
        section_count = match section_count.checked_add(1) {
            Some(next) if next <= MAX_SECTION_DESCRIPTIONS => next,
            _ => {
                dir.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "R2007 section map exceeds maximum {MAX_SECTION_DESCRIPTIONS} sections"
                    )));
                return Ok(());
            }
        };
        let Some(logical_size) = sm_cursor.u64_le() else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map logical size"),
            );
            return Ok(());
        };
        let Some(max_page_size) = sm_cursor.u64_le() else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map max page size"),
            );
            return Ok(());
        };
        let Some(enc_flag) = sm_cursor.u64_le() else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map encryption flag"),
            );
            return Ok(());
        };
        if sm_cursor.skip(8).is_none() {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map header field"),
            );
            return Ok(());
        }
        let Some(name_byte_len) = sm_cursor.u64_le() else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map name length"),
            );
            return Ok(());
        };
        if sm_cursor.skip(8).is_none() {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map type field"),
            );
            return Ok(());
        }
        let Some(encoding) = sm_cursor.u64_le() else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map encoding field"),
            );
            return Ok(());
        };
        let Some(num_pages) = sm_cursor.u64_le() else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated R2007 section map page count"),
            );
            return Ok(());
        };

        let Some(name_len_usize) = index_from_u64(name_byte_len) else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("R2007 section name length exceeds addressable memory"),
            );
            return Ok(());
        };
        let Some(name_bytes) = sm_cursor.take(name_len_usize) else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("truncated UTF-16LE section name in R2007 section map"),
            );
            return Ok(());
        };
        let name = if name_bytes.is_empty() {
            String::new()
        } else {
            ctx.utf16le_kept_text(name_bytes, name_bytes.len() / 2, true)?
        };

        let Some(num_pages_usize) = index_from_u64(num_pages) else {
            dir.losses.push(
                DwgLossCode::SectionDirectoryUnreadable
                    .note("R2007 section page count exceeds addressable memory"),
            );
            return Ok(());
        };
        if num_pages_usize > MAX_SECTION_PAGES {
            dir.losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2007 section '{name}' declares {num_pages_usize} pages exceeding bound {MAX_SECTION_PAGES}"
            )));
            return Ok(());
        }
        let mut pages = Vec::new();
        for _ in 0..num_pages_usize {
            if !work.charge() {
                dir.losses.push(
                    DwgLossCode::BodyScanCapped
                        .note("R2007 section page list parse reached its work bound"),
                );
                return Ok(());
            }
            let Some(start_offset) = sm_cursor.u64_le() else {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note(format!("truncated R2007 page entry in section '{name}'")),
                );
                return Ok(());
            };
            if sm_cursor.skip(8).is_none() {
                dir.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "truncated R2007 page entry size in section '{name}'"
                    )));
                return Ok(());
            }
            let Some(page_id) = sm_cursor.i64_le() else {
                dir.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note(format!("truncated R2007 page ID in section '{name}'")),
                );
                return Ok(());
            };
            let Some(uncomp_size) = sm_cursor.u64_le() else {
                dir.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "truncated R2007 page uncompressed size in section '{name}'"
                    )));
                return Ok(());
            };
            let Some(comp_size) = sm_cursor.u64_le() else {
                dir.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "truncated R2007 page compressed size in section '{name}'"
                    )));
                return Ok(());
            };
            if sm_cursor.skip(16).is_none() {
                dir.losses
                    .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                        "truncated R2007 page checksum/CRC in section '{name}'"
                    )));
                return Ok(());
            }
            pages.push(SectionPageRef {
                page_id,
                data_size: comp_size,
                uncomp_size,
                start_offset,
            });
        }

        dir.sections.push(SectionEntry {
            name,
            logical_size,
            page_count: num_pages,
            max_page_size,
            compressed: encoding == 4,
            encrypted: enc_flag == 1,
            encoding,
            flat_offset: None,
            pages,
        });
    }

    dir.directory_loaded = true;
    Ok(())
}

fn read_r2007_system_page<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    spec: &R2007SystemPageSpec<'_>,
    work: &WorkBudget,
    sink: &mut SectionSink<'_>,
) -> Result<Option<View<'a>>, CodecError> {
    let losses = &mut *sink.losses;
    let label = spec.label;
    let Some(off_usize) = index_from_u64(spec.offset) else {
        losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
            "R2007 {label} offset {} exceeds addressable memory",
            spec.offset
        )));
        return Ok(None);
    };
    let factor = if spec.correction_factor == 0 {
        1
    } else {
        spec.correction_factor
    };
    let Some(aligned) = spec.comp_size.checked_add(7).map(|v| v & !7) else {
        losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2007 {label} compressed size overflow")),
        );
        return Ok(None);
    };
    let Some(total_data) = aligned.checked_mul(factor) else {
        losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2007 {label} Reed-Solomon data size overflow")),
        );
        return Ok(None);
    };
    let k_u64 = u64_from_index(RS_SYSTEM_DATA_LEN);
    let Some(k_minus_1) = k_u64.checked_sub(1) else {
        return Ok(None);
    };
    let Some(blocks_u64) = total_data
        .checked_add(k_minus_1)
        .and_then(|v| v.checked_div(k_u64))
    else {
        losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2007 {label} Reed-Solomon block count overflow")),
        );
        return Ok(None);
    };
    let Some(blocks) = index_from_u64(blocks_u64) else {
        losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
            "R2007 {label} Reed-Solomon block count exceeds addressable memory"
        )));
        return Ok(None);
    };
    if blocks == 0 || blocks > MAX_RS_SYSTEM_BLOCKS {
        losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
            "R2007 {label} declares {blocks} RS blocks outside 1..={MAX_RS_SYSTEM_BLOCKS}"
        )));
        return Ok(None);
    }
    let Some(encoded_len) = blocks.checked_mul(RS_CODEWORD_LEN) else {
        losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2007 {label} encoded byte length overflow")),
        );
        return Ok(None);
    };
    let Some(slice_end) = off_usize.checked_add(encoded_len) else {
        losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2007 {label} end offset overflow")),
        );
        return Ok(None);
    };
    let Some(encoded) = root.window().get(off_usize..slice_end) else {
        losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
            "R2007 {label} at offset 0x{:x} ({encoded_len} bytes) extends past end of input",
            spec.offset
        )));
        return Ok(None);
    };
    if !work.charge_by(encoded_len) {
        losses.push(DwgLossCode::BodyScanCapped.note(format!(
            "R2007 {label} Reed-Solomon deinterleave reached work bound"
        )));
        return Ok(None);
    }
    let Some(deinterleaved) = rs_deinterleave(encoded, blocks, RS_SYSTEM_DATA_LEN) else {
        losses.push(
            DwgLossCode::SectionDirectoryUnreadable
                .note(format!("R2007 {label} Reed-Solomon deinterleaving failed")),
        );
        return Ok(None);
    };

    let page_extent = root
        .start()
        .checked_add(off_usize)
        .zip(root.start().checked_add(slice_end))
        .and_then(|(s, e)| root.child(s, e))
        .unwrap_or(root);
    if spec.comp_size < spec.uncomp_size {
        let Some(comp_usize) = index_from_u64(spec.comp_size) else {
            losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2007 {label} compressed size exceeds addressable memory"
            )));
            return Ok(None);
        };
        let Some(comp_slice) = deinterleaved.get(..comp_usize) else {
            losses.push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2007 {label} compressed payload ({comp_usize} bytes) exceeds RS data block"
            )));
            return Ok(None);
        };
        let outcome = ctx.run_part(|| {
            decompress_r2007(ctx, View::over_retained(comp_slice), spec.uncomp_size, work)
        })?;
        match outcome {
            Ok(ExpandOutcome::Expanded(view)) => Ok(Some(view)),
            Ok(ExpandOutcome::Unreadable(reason)) => {
                sink.losses.push(
                    DwgLossCode::SectionDirectoryUnreadable
                        .note(format!("R2007 {label} decompression failed: {reason}")),
                );
                Ok(None)
            }
            Ok(ExpandOutcome::WorkCapped) => {
                sink.losses.push(DwgLossCode::BodyScanCapped.note(format!(
                    "R2007 {label} decompression reached its work bound"
                )));
                Ok(None)
            }
            Err(error) => {
                give_up_section(ctx, "system-page", label, page_extent, error, sink)?;
                Ok(None)
            }
        }
    } else {
        let Some(uncomp_usize) = index_from_u64(spec.uncomp_size) else {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                    "R2007 {label} uncompressed size exceeds addressable memory"
                )));
            return Ok(None);
        };
        let Some(raw_slice) = deinterleaved.get(..uncomp_usize) else {
            sink.losses
                .push(DwgLossCode::SectionDirectoryUnreadable.note(format!(
                "R2007 {label} uncompressed payload ({uncomp_usize} bytes) exceeds RS data block"
            )));
            return Ok(None);
        };
        let outcome = ctx.run_part(|| {
            let mut writer = ctx.begin_expand(ExpandSpec::Exact(spec.uncomp_size))?;
            writer.write(raw_slice)?;
            writer.finalize()
        })?;
        match outcome {
            Ok(view) => Ok(Some(view)),
            Err(error) => {
                give_up_section(ctx, "system-page", label, page_extent, error, sink)?;
                Ok(None)
            }
        }
    }
}

fn r13_section_name(rec_no: u8) -> &'static str {
    match rec_no {
        0 => "AcDb:Header",
        1 => "AcDb:Classes",
        2 => "AcDb:Handles",
        3 => "AcDb:ObjFreeSpace",
        4 => "AcDb:Template",
        5 => "AcDb:AuxHeader",
        _ => "AcDb:Unknown",
    }
}

fn section_role(name: &str) -> ContainerRole {
    match name {
        "AcDb:AcDbObjects" => ContainerRole::ModelData,
        "AcDb:AcDsPrototype_1b" => ContainerRole::AcisBinary,
        "AcDb:Header" | "AcDb:Classes" | "AcDb:Handles" | "AcDb:Template" => {
            ContainerRole::Document
        }
        "AcDb:Preview" => ContainerRole::Image,
        "AcDb:SummaryInfo"
        | "AcDb:AppInfo"
        | "AcDb:AppInfoHistory"
        | "AcDb:RevHistory"
        | "AcDb:AuxHeader"
        | "AcDb:FileDepList" => ContainerRole::Metadata,
        _ => ContainerRole::Auxiliary,
    }
}

fn parse_ascii_cstr(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let slice = raw.get(..end).unwrap_or(&[]);
    String::from_utf8_lossy(slice).into_owned()
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

    use super::*;

    #[test]
    fn r2007_logical_section_rejects_duplicate_and_zero_uncomp_rs_pages() {
        let blocks = 4_000_usize;
        let phys_size = blocks * RS_CODEWORD_LEN;
        let buf = vec![0_u8; phys_size];
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&buf, &arena, &DecodePolicy::default()).unwrap();

        let mut page_map = BTreeMap::new();
        page_map.insert(
            1_i64,
            PhysicalPage {
                offset: 0,
                size: u64_from_index(phys_size),
            },
        );
        let page_ref = SectionPageRef {
            page_id: 1,
            data_size: 1_000_000,
            uncomp_size: 0,
            start_offset: 0,
        };
        let opened = OpenedDocument {
            header: FileMetadataHeader {
                version: DwgVersion::Ac1021,
                maintenance_version: 0,
                preview_addr: 0,
                app_version: None,
                app_maintenance_version: None,
                codepage: 30,
                security_flags: 0,
                summary_info_addr: 0,
                vba_project_addr: 0,
                app_info_addr: 0,
            },
            sections: vec![SectionEntry {
                name: "AcDb:Header".to_owned(),
                logical_size: 1,
                page_count: 100,
                max_page_size: 1_000_000,
                compressed: true,
                encrypted: false,
                encoding: 4,
                flat_offset: None,
                pages: vec![page_ref; 100],
            }],
            page_map,
            page_count: 1,
            gap_count: 0,
            directory_loaded: true,
            losses: Vec::new(),
            given_up: Vec::new(),
        };

        // Tiny work budget ensures duplicate/zero-uncomp rejection happens before RS churn.
        let work = WorkBudget::new(16);
        let mut losses = Vec::new();
        let mut given_up = Vec::new();
        let got = read_logical_section(
            &ctx,
            root,
            &opened,
            "AcDb:Header",
            &work,
            &mut losses,
            &mut given_up,
        )
        .unwrap();
        assert!(got.is_none());
        assert!(losses
            .iter()
            .any(|n| DwgLossCode::SectionDirectoryUnreadable.matches(n)));

        // Valid single page whose RS encoded size exceeds the remaining budget is refused before deinterleave.
        let mut opened_big = opened;
        opened_big.sections[0].pages = vec![SectionPageRef {
            page_id: 1,
            data_size: u64_from_index(blocks * RS_DATA_LEN),
            uncomp_size: 1,
            start_offset: 0,
        }];
        let work2 = WorkBudget::new(16);
        let mut losses2 = Vec::new();
        let got2 = read_logical_section(
            &ctx,
            root,
            &opened_big,
            "AcDb:Header",
            &work2,
            &mut losses2,
            &mut given_up,
        )
        .unwrap();
        assert!(got2.is_none());
        assert!(losses2
            .iter()
            .any(|n| DwgLossCode::BodyScanCapped.matches(n)));
        ctx.finish_session().unwrap();
    }
}
