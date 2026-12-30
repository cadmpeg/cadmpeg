// SPDX-License-Identifier: Apache-2.0
//! Bounded section and database inventory scanner for `AutoCAD` `.dxf`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, WorkBudget};
use cadmpeg_ir::report::loss::LossNote;

use crate::acis;
use crate::dialect::{DxfEncoding, DxfVersion};
use crate::loss::DxfLossCode;
use crate::stream::{PairError, PairReader};

/// Upper bound on distinct section names kept in memory.
// resource-cap: MAX_SECTIONS = 2
const MAX_SECTIONS: usize = 64;
/// Upper bound on distinct entity type names kept in the summary map.
// resource-cap: MAX_ENTITY_TYPE_KEYS = 2
const MAX_ENTITY_TYPE_KEYS: usize = 256;
/// Upper bound on ACIS line/header bytes decoded into scratch buffers per scan.
// resource-cap: MAX_ACIS_SCRATCH_BYTES = 2
const MAX_ACIS_SCRATCH_BYTES: usize = 64 * 1024;
/// Upper bound on group-pair iterations charged per document scan.
// resource-cap: MAX_PAIR_WORK = 4
pub(crate) const MAX_PAIR_WORK: usize = 2_000_000;

/// Extracted `HEADER` section metadata.
#[derive(Debug, Default, Clone)]
pub(crate) struct HeaderInfo {
    pub(crate) version_tag: Option<String>,
    pub(crate) maint_ver: Option<i64>,
    pub(crate) codepage: Option<String>,
    pub(crate) insunits: Option<i64>,
    pub(crate) measurement: Option<i64>,
    pub(crate) lunits: Option<i64>,
    pub(crate) extmin: [Option<f64>; 3],
    pub(crate) extmax: [Option<f64>; 3],
    pub(crate) handseed: Option<String>,
}

impl HeaderInfo {
    pub(crate) fn version(&self) -> DxfVersion {
        self.version_tag
            .as_deref()
            .and_then(DxfVersion::from_tag)
            .unwrap_or(DxfVersion::Unversioned)
    }
}

/// Inventory of one scanned `.dxf` document.
#[derive(Debug, Clone)]
pub(crate) struct DxfDocument {
    pub(crate) encoding: DxfEncoding,
    pub(crate) header: HeaderInfo,
    pub(crate) sections: Vec<String>,
    pub(crate) class_count: u64,
    pub(crate) table_count: u64,
    pub(crate) layer_count: u64,
    pub(crate) block_count: u64,
    pub(crate) entity_count: u64,
    pub(crate) entity_type_counts: BTreeMap<String, u64>,
    pub(crate) object_count: u64,
    pub(crate) thumbnail_bytes: u64,
    pub(crate) acis_entity_count: u64,
    pub(crate) acis_sat_bytes: u64,
    pub(crate) acis_sat_version: Option<String>,
    pub(crate) acds_schema_count: u64,
    pub(crate) acds_sab_count: u64,
    pub(crate) acds_sab_bytes: u64,
    pub(crate) saw_eof: bool,
    pub(crate) losses: Vec<LossNote>,
}

impl DxfDocument {
    pub(crate) fn new(encoding: DxfEncoding) -> Self {
        Self {
            encoding,
            header: HeaderInfo::default(),
            sections: Vec::new(),
            class_count: 0,
            table_count: 0,
            layer_count: 0,
            block_count: 0,
            entity_count: 0,
            entity_type_counts: BTreeMap::new(),
            object_count: 0,
            thumbnail_bytes: 0,
            acis_entity_count: 0,
            acis_sat_bytes: 0,
            acis_sat_version: None,
            acds_schema_count: 0,
            acds_sab_count: 0,
            acds_sab_bytes: 0,
            saw_eof: false,
            losses: Vec::new(),
        }
    }

    pub(crate) fn has_pending_entities(&self) -> bool {
        self.entity_count > 0
            || self.block_count > 0
            || self.object_count > 0
            || self.table_count > 0
    }

    pub(crate) fn has_acis(&self) -> bool {
        self.acis_entity_count > 0 || self.acis_sat_bytes > 0 || self.acds_sab_count > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveSection {
    None,
    Header,
    Classes,
    Tables,
    Blocks,
    Entities,
    Objects,
    ThumbnailImage,
    AcdsData,
    Other,
}

impl ActiveSection {
    fn from_name(name: &str) -> Self {
        match name {
            "HEADER" => Self::Header,
            "CLASSES" => Self::Classes,
            "TABLES" => Self::Tables,
            "BLOCKS" => Self::Blocks,
            "ENTITIES" => Self::Entities,
            "OBJECTS" => Self::Objects,
            "THUMBNAILIMAGE" => Self::ThumbnailImage,
            "ACDSDATA" => Self::AcdsData,
            _ => Self::Other,
        }
    }
}

fn is_acis_entity(name: &str) -> bool {
    matches!(name, "3DSOLID" | "BODY" | "REGION" | "SURFACE")
}

fn bump_counter(counter: &mut u64, delta: u64, losses: &mut Vec<LossNote>, capped: &mut bool) {
    match counter.checked_add(delta) {
        Some(next) => *counter = next,
        None if !*capped => {
            *capped = true;
            losses.push(DxfLossCode::BodyScanCapped.note("DXF inventory counter overflowed u64"));
        }
        None => {}
    }
}

/// Scans a DXF byte slice under `work`. When `container_only` is true, stops
/// after reading the `HEADER` section and opening section name(s) unless the
/// stream is short.
pub(crate) fn scan(
    bytes: &[u8],
    encoding: DxfEncoding,
    container_only: bool,
    work: &WorkBudget,
) -> DxfDocument {
    let mut reader = PairReader::new(bytes, encoding, work);
    let mut doc = DxfDocument::new(encoding);
    let mut section = ActiveSection::None;
    let mut awaiting_section_name = false;
    let mut header_var: Option<String> = None;
    let mut in_layer_table = false;
    let mut in_acis_entity = false;
    let mut acis_sat_header_seen = false;
    let mut sat_scratch = Vec::new();
    let mut acds_in_record = false;
    let mut acds_prop_name: Option<String> = None;
    let mut acds_sab_head = Vec::new();
    let mut acds_saw_binary_in_prop = false;
    let mut bad_hex_noted = false;
    let mut bad_meta_noted = false;
    let mut section_overflow_noted = false;
    let mut counter_overflow_noted = false;

    loop {
        let next = match reader.next_pair() {
            Ok(Some(pair)) => pair,
            Ok(None) => break,
            Err(PairError::BudgetExhausted) => {
                doc.losses.push(DxfLossCode::BodyScanCapped.note(format!(
                    "DXF pair scan stopped at work budget after {} pair(s)",
                    reader.pairs_read()
                )));
                break;
            }
            Err(PairError::Truncated) => {
                doc.losses.push(
                    DxfLossCode::ContainerNoncanonical.note("DXF stream ended mid-pair before EOF"),
                );
                break;
            }
            Err(PairError::InvalidGroupCode) => {
                doc.losses.push(
                    DxfLossCode::ContainerNoncanonical
                        .note("DXF ASCII stream contained a non-numeric group code"),
                );
                break;
            }
        };

        let (code, value) = next;

        if awaiting_section_name {
            awaiting_section_name = false;
            if code == 2 {
                if let Some(name) = value.as_trimmed_str() {
                    if doc.sections.len() < MAX_SECTIONS {
                        doc.sections.push(name.to_owned());
                    } else if !section_overflow_noted {
                        section_overflow_noted = true;
                        doc.losses.push(
                            DxfLossCode::BodyScanCapped
                                .note("DXF section list exceeded maximum tracked section count"),
                        );
                    }
                    section = ActiveSection::from_name(name);
                    header_var = None;
                    in_layer_table = false;
                    in_acis_entity = false;
                    acds_in_record = false;
                    acds_prop_name = None;
                    continue;
                }
            }
            doc.losses.push(
                DxfLossCode::ContainerNoncanonical
                    .note("DXF SECTION record was not followed by group code 2 section name"),
            );
            section = ActiveSection::Other;
            continue;
        }

        if code == 0 {
            let Some(marker) = value.as_trimmed_str() else {
                doc.losses.push(
                    DxfLossCode::ContainerNoncanonical
                        .note("DXF group code 0 did not hold a text marker"),
                );
                continue;
            };
            if marker == "EOF" {
                doc.saw_eof = true;
                break;
            }
            if marker == "SECTION" {
                if section != ActiveSection::None {
                    doc.losses.push(
                        DxfLossCode::ContainerNoncanonical
                            .note("DXF opened a nested SECTION before ENDSEC"),
                    );
                }
                awaiting_section_name = true;
                continue;
            }
            if marker == "ENDSEC" {
                if section == ActiveSection::None {
                    doc.losses.push(
                        DxfLossCode::ContainerNoncanonical
                            .note("DXF ENDSEC appeared outside an open SECTION"),
                    );
                }
                let finished_header = section == ActiveSection::Header;
                section = ActiveSection::None;
                header_var = None;
                in_layer_table = false;
                in_acis_entity = false;
                acds_in_record = false;
                acds_prop_name = None;
                if container_only && finished_header {
                    break;
                }
                continue;
            }

            if container_only && section != ActiveSection::Header {
                continue;
            }

            match section {
                ActiveSection::Classes => {
                    if marker == "CLASS" {
                        bump_counter(
                            &mut doc.class_count,
                            1,
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                    }
                }
                ActiveSection::Tables => match marker {
                    "TABLE" => {
                        bump_counter(
                            &mut doc.table_count,
                            1,
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                        in_layer_table = false;
                    }
                    "ENDTAB" => in_layer_table = false,
                    "LAYER" if in_layer_table => {
                        bump_counter(
                            &mut doc.layer_count,
                            1,
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                    }
                    _ => {}
                },
                ActiveSection::Blocks => {
                    if marker == "BLOCK" {
                        bump_counter(
                            &mut doc.block_count,
                            1,
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                    }
                    in_acis_entity = is_acis_entity(marker);
                    if in_acis_entity {
                        bump_counter(
                            &mut doc.acis_entity_count,
                            1,
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                        acis_sat_header_seen = false;
                    }
                }
                ActiveSection::Entities => {
                    bump_counter(
                        &mut doc.entity_count,
                        1,
                        &mut doc.losses,
                        &mut counter_overflow_noted,
                    );
                    if let Some(count) = doc.entity_type_counts.get_mut(marker) {
                        bump_counter(count, 1, &mut doc.losses, &mut counter_overflow_noted);
                    } else if doc.entity_type_counts.len() < MAX_ENTITY_TYPE_KEYS {
                        doc.entity_type_counts.insert(marker.to_owned(), 1);
                    }
                    in_acis_entity = is_acis_entity(marker);
                    if in_acis_entity {
                        bump_counter(
                            &mut doc.acis_entity_count,
                            1,
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                        acis_sat_header_seen = false;
                    }
                }
                ActiveSection::Objects => {
                    bump_counter(
                        &mut doc.object_count,
                        1,
                        &mut doc.losses,
                        &mut counter_overflow_noted,
                    );
                }
                ActiveSection::AcdsData => {
                    acds_prop_name = None;
                    acds_saw_binary_in_prop = false;
                    if marker == "ACDSSCHEMA" {
                        bump_counter(
                            &mut doc.acds_schema_count,
                            1,
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                        acds_in_record = false;
                    } else {
                        acds_in_record = marker == "ACDSRECORD";
                    }
                }
                ActiveSection::None
                | ActiveSection::Header
                | ActiveSection::ThumbnailImage
                | ActiveSection::Other => {}
            }
            continue;
        }

        if container_only && section != ActiveSection::Header {
            continue;
        }

        match section {
            ActiveSection::Header => {
                if code == 9 {
                    header_var = value.as_trimmed_str().map(str::to_owned);
                } else if let Some(var) = header_var.as_deref() {
                    apply_header_var(var, code, &value, &mut doc.header, &mut bad_meta_noted);
                }
            }
            ActiveSection::Tables => {
                if code == 2 && value.as_trimmed_str() == Some("LAYER") {
                    in_layer_table = true;
                }
            }
            ActiveSection::Blocks | ActiveSection::Entities if in_acis_entity => {
                if matches!(code, 1 | 3) {
                    if let Some(raw) = value.as_raw_str() {
                        if raw.len() <= MAX_ACIS_SCRATCH_BYTES {
                            sat_scratch.clear();
                            acis::decode_obfuscated_sat_line(raw, &mut sat_scratch);
                            bump_counter(
                                &mut doc.acis_sat_bytes,
                                u64_from_index(sat_scratch.len()),
                                &mut doc.losses,
                                &mut counter_overflow_noted,
                            );
                            if code == 1 && !acis_sat_header_seen && doc.acis_sat_version.is_none()
                            {
                                doc.acis_sat_version =
                                    acis::extract_sat_header_version(&sat_scratch);
                            }
                            if code == 1 {
                                acis_sat_header_seen = true;
                            }
                        } else {
                            bump_counter(
                                &mut doc.acis_sat_bytes,
                                u64_from_index(raw.len()),
                                &mut doc.losses,
                                &mut counter_overflow_noted,
                            );
                        }
                    }
                }
            }
            ActiveSection::ThumbnailImage => {
                if code == 310 {
                    match &value {
                        crate::stream::GroupValue::Bytes(raw) => {
                            bump_counter(
                                &mut doc.thumbnail_bytes,
                                u64_from_index(raw.len()),
                                &mut doc.losses,
                                &mut counter_overflow_noted,
                            );
                        }
                        crate::stream::GroupValue::Str(s) => match acis::hex_decoded_len(s) {
                            Ok(n) => {
                                bump_counter(
                                    &mut doc.thumbnail_bytes,
                                    u64_from_index(n),
                                    &mut doc.losses,
                                    &mut counter_overflow_noted,
                                );
                            }
                            Err(_) if !bad_hex_noted => {
                                bad_hex_noted = true;
                                doc.losses.push(DxfLossCode::ContainerNoncanonical.note(
                                    "DXF THUMBNAILIMAGE code 310 chunk contained invalid hex data",
                                ));
                            }
                            Err(_) => {}
                        },
                        crate::stream::GroupValue::Int(_) | crate::stream::GroupValue::Float(_) => {
                        }
                    }
                }
            }
            ActiveSection::AcdsData if acds_in_record => match code {
                2 => {
                    acds_prop_name = value.as_trimmed_str().map(str::to_owned);
                    acds_saw_binary_in_prop = false;
                    acds_sab_head.clear();
                }
                310 if acds_prop_name.as_deref() == Some("ASM_Data") => {
                    let chunk_len = match &value {
                        crate::stream::GroupValue::Bytes(raw) => {
                            if acds_sab_head.len() < 32 {
                                let take = 32_usize.abs_diff(acds_sab_head.len()).min(raw.len());
                                if let Some(prefix) = raw.get(..take) {
                                    acds_sab_head.extend_from_slice(prefix);
                                }
                            }
                            Some(raw.len())
                        }
                        crate::stream::GroupValue::Str(s) => {
                            let need_head = acds_sab_head.len() < 32;
                            let res = if need_head {
                                acis::decode_hex_prefix(s, &mut acds_sab_head, 32)
                            } else {
                                acis::hex_decoded_len(s)
                            };
                            match res {
                                Ok(n) => Some(n),
                                Err(_) => {
                                    if !bad_hex_noted {
                                        bad_hex_noted = true;
                                        doc.losses.push(DxfLossCode::ContainerNoncanonical.note(
                                            "DXF ACDSDATA ASM_Data code 310 chunk contained invalid hex data",
                                        ));
                                    }
                                    None
                                }
                            }
                        }
                        crate::stream::GroupValue::Int(_) | crate::stream::GroupValue::Float(_) => {
                            None
                        }
                    };
                    if let Some(n) = chunk_len {
                        bump_counter(
                            &mut doc.acds_sab_bytes,
                            u64_from_index(n),
                            &mut doc.losses,
                            &mut counter_overflow_noted,
                        );
                        if !acds_saw_binary_in_prop && acis::is_binary_acis_header(&acds_sab_head) {
                            acds_saw_binary_in_prop = true;
                            bump_counter(
                                &mut doc.acds_sab_count,
                                1,
                                &mut doc.losses,
                                &mut counter_overflow_noted,
                            );
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    if let Some(tag) = doc.header.version_tag.as_deref() {
        if DxfVersion::from_tag(tag).is_none() {
            doc.losses
                .push(DxfLossCode::ContainerNoncanonical.note(format!(
                    "DXF $ACADVER value {tag:?} is outside recognized AC1006..AC1032 versions"
                )));
        }
    }
    if !container_only && !doc.saw_eof && doc.losses.is_empty() {
        doc.losses.push(
            DxfLossCode::ContainerNoncanonical.note("DXF stream did not end with a 0/EOF marker"),
        );
    }
    if reader.invalid_utf8_seen() || bad_meta_noted {
        doc.losses.push(
            DxfLossCode::MetadataUnreadable
                .note("DXF stream contained non-UTF-8 text or unparseable header variable values"),
        );
    }

    doc
}

fn apply_header_var(
    var: &str,
    code: i32,
    value: &crate::stream::GroupValue<'_>,
    header: &mut HeaderInfo,
    bad_meta_noted: &mut bool,
) {
    match (var, code) {
        ("$ACADVER", 1) => {
            header.version_tag = value.as_trimmed_str().map(str::to_owned);
        }
        ("$ACADMAINTVER", 70 | 90) => {
            if let Some(v) = value.parse_i64() {
                header.maint_ver = Some(v);
            } else {
                *bad_meta_noted = true;
            }
        }
        ("$DWGCODEPAGE", 3) => {
            header.codepage = value.as_trimmed_str().map(str::to_owned);
        }
        ("$INSUNITS", 70) => {
            if let Some(v) = value.parse_i64() {
                header.insunits = Some(v);
            } else {
                *bad_meta_noted = true;
            }
        }
        ("$MEASUREMENT", 70) => {
            if let Some(v) = value.parse_i64() {
                header.measurement = Some(v);
            } else {
                *bad_meta_noted = true;
            }
        }
        ("$LUNITS", 70) => {
            if let Some(v) = value.parse_i64() {
                header.lunits = Some(v);
            } else {
                *bad_meta_noted = true;
            }
        }
        ("$HANDSEED", 5) => {
            header.handseed = value.as_trimmed_str().map(str::to_owned);
        }
        ("$EXTMIN", 10) => set_coord(&mut header.extmin[0], value, bad_meta_noted),
        ("$EXTMIN", 20) => set_coord(&mut header.extmin[1], value, bad_meta_noted),
        ("$EXTMIN", 30) => set_coord(&mut header.extmin[2], value, bad_meta_noted),
        ("$EXTMAX", 10) => set_coord(&mut header.extmax[0], value, bad_meta_noted),
        ("$EXTMAX", 20) => set_coord(&mut header.extmax[1], value, bad_meta_noted),
        ("$EXTMAX", 30) => set_coord(&mut header.extmax[2], value, bad_meta_noted),
        _ => {}
    }
}

fn set_coord(slot: &mut Option<f64>, value: &crate::stream::GroupValue<'_>, bad_meta: &mut bool) {
    if let Some(v) = value.parse_f64() {
        *slot = Some(v);
    } else {
        *bad_meta = true;
    }
}
