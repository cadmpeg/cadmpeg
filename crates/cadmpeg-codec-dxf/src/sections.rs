// SPDX-License-Identifier: Apache-2.0
//! Bounded section, metadata, table, block, and entity scanner for `AutoCAD` `.dxf`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, WorkBudget};
use cadmpeg_ir::report::loss::LossNote;

use crate::acis;
use crate::codepage::DxfCodepage;
use crate::dialect::{DxfEncoding, DxfVersion};
use crate::dimstyle::DimStyleRecord;
use crate::entity_parse::{push_poly_vertex, EntityBuilder, VertexBuilder};
use crate::loss::DxfLossCode;
use crate::model::{
    is_acis_entity, is_supported_entity, AcdsRecord, BlockRecord, DxfEntity, LayerRecord,
    LtypeRecord,
};
use crate::stream::{GroupValue, PairError, PairReader};

/// Upper bound on distinct section names kept in memory.
// resource-cap: MAX_SECTIONS = 2
const MAX_SECTIONS: usize = 64;
/// Upper bound on distinct entity type names kept in the summary map.
// resource-cap: MAX_ENTITY_TYPE_KEYS = 2
const MAX_ENTITY_TYPE_KEYS: usize = 256;
/// Upper bound on parsed `LAYER` table records kept in memory.
// resource-cap: MAX_LAYERS = 2
const MAX_LAYERS: usize = 16_384;
/// Upper bound on parsed `LTYPE` table records kept in memory.
// resource-cap: MAX_LTYPES = 2
const MAX_LTYPES: usize = 8_192;
/// Upper bound on parsed `DIMSTYLE` table records kept in memory.
// resource-cap: MAX_DIMSTYLES = 2
const MAX_DIMSTYLES: usize = 4_096;
/// Upper bound on parsed `BLOCK` definitions kept in memory.
// resource-cap: MAX_BLOCKS = 2
const MAX_BLOCKS: usize = 32_768;
/// Upper bound on parsed structured entity records kept across `BLOCKS` and `ENTITIES`.
// resource-cap: MAX_PARSED_ENTITIES = 2
const MAX_PARSED_ENTITIES: usize = 262_144;
/// Upper bound on leading non-ASCII comment bytes retained until `HEADER` resolves codepage.
// resource-cap: MAX_PENDING_COMMENTS = 2
const MAX_PENDING_COMMENTS: usize = 256;
/// Upper bound on `ACDSRECORD` entries retained for SAB binding.
// resource-cap: MAX_ACDS_RECORDS = 2
const MAX_ACDS_RECORDS: usize = 16_384;
/// Upper bound on decoded `ASM_Data` SAB bytes retained per `ACDSRECORD`.
// resource-cap: MAX_ACDS_RECORD_BYTES = 2
const MAX_ACDS_RECORD_BYTES: usize = 32 * 1024 * 1024;
/// Upper bound on total decoded `ASM_Data` SAB bytes retained across the document.
// resource-cap: MAX_ACDS_TOTAL_BYTES = 2
const MAX_ACDS_TOTAL_BYTES: usize = 128 * 1024 * 1024;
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

    pub(crate) fn text_codepage(&self) -> DxfCodepage {
        let ver = self.version();
        let uses_utf8 = ver.uses_utf8();
        DxfCodepage::resolve(uses_utf8, self.codepage.as_deref())
    }
}

/// Inventory and structured records of one scanned `.dxf` document.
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
    pub(crate) unsupported_entity_counts: BTreeMap<String, u64>,
    pub(crate) object_count: u64,
    pub(crate) thumbnail_bytes: u64,
    pub(crate) acis_entity_count: u64,
    pub(crate) acis_sat_bytes: u64,
    pub(crate) acis_sat_version: Option<String>,
    pub(crate) acds_schema_count: u64,
    pub(crate) acds_sab_count: u64,
    pub(crate) acds_sab_bytes: u64,
    pub(crate) acds_records: Vec<AcdsRecord>,
    pub(crate) layers: Vec<LayerRecord>,
    pub(crate) ltypes: Vec<LtypeRecord>,
    pub(crate) dimstyles: Vec<DimStyleRecord>,
    pub(crate) block_records: Vec<(String, String)>,
    pub(crate) blocks: Vec<BlockRecord>,
    pub(crate) entities: Vec<DxfEntity>,
    pub(crate) saw_eof: bool,
    pub(crate) codepage_loss_seen: bool,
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
            unsupported_entity_counts: BTreeMap::new(),
            object_count: 0,
            thumbnail_bytes: 0,
            acis_entity_count: 0,
            acis_sat_bytes: 0,
            acis_sat_version: None,
            acds_schema_count: 0,
            acds_sab_count: 0,
            acds_sab_bytes: 0,
            acds_records: Vec::new(),
            layers: Vec::new(),
            ltypes: Vec::new(),
            dimstyles: Vec::new(),
            block_records: Vec::new(),
            blocks: Vec::new(),
            entities: Vec::new(),
            saw_eof: false,
            codepage_loss_seen: false,
            losses: Vec::new(),
        }
    }

    pub(crate) fn has_unsupported_entities(&self) -> bool {
        !self.unsupported_entity_counts.is_empty()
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableKind {
    None,
    Layer,
    Ltype,
    DimStyle,
    BlockRecord,
}

fn bump_counter(counter: &mut u64, delta: u64, losses: &mut Vec<LossNote>, bits: &mut u16) {
    match counter.checked_add(delta) {
        Some(next) => *counter = next,
        None if (*bits & F_COUNTER_OVERFLOW) == 0 => {
            *bits |= F_COUNTER_OVERFLOW;
            losses.push(DxfLossCode::BodyScanCapped.note("DXF inventory counter overflowed u64"));
        }
        None => {}
    }
}

struct ScanState<'a> {
    doc: DxfDocument,
    section: ActiveSection,
    codepage: DxfCodepage,
    pending_comments: Vec<&'a [u8]>,
    table_kind: TableKind,
    active_layer: Option<LayerRecord>,
    active_ltype: Option<LtypeRecord>,
    active_dimstyle: Option<DimStyleRecord>,
    active_block_record: Option<(String, String)>,
    active_block: Option<BlockRecord>,
    active_entity: Option<EntityBuilder>,
    active_polyline: Option<EntityBuilder>,
    active_vertex: Option<VertexBuilder>,
    parsed_entity_count: usize,
    bits: u16,
    acds_prop_name: Option<String>,
    acds_active: Option<AcdsRecord>,
    acds_total_bytes: usize,
}

const F_HEADER_DONE: u16 = 1 << 0;
const F_BLOCK_HEADER: u16 = 1 << 1;
const F_CAPPED_NOTED: u16 = 1 << 2;
const F_COUNTER_OVERFLOW: u16 = 1 << 3;
const F_BAD_HEX: u16 = 1 << 4;
const F_BAD_META: u16 = 1 << 5;
const F_SECTION_OVERFLOW: u16 = 1 << 6;
const F_ACDS_IN_RECORD: u16 = 1 << 7;
const F_ACDS_SAW_BIN: u16 = 1 << 8;

impl ScanState<'_> {
    fn new(encoding: DxfEncoding) -> Self {
        Self {
            doc: DxfDocument::new(encoding),
            section: ActiveSection::None,
            codepage: DxfCodepage::resolve(false, None),
            pending_comments: Vec::new(),
            table_kind: TableKind::None,
            active_layer: None,
            active_ltype: None,
            active_dimstyle: None,
            active_block_record: None,
            active_block: None,
            active_entity: None,
            active_polyline: None,
            active_vertex: None,
            parsed_entity_count: 0,
            bits: 0,
            acds_prop_name: None,
            acds_active: None,
            acds_total_bytes: 0,
        }
    }

    const fn flag(&self, bit: u16) -> bool {
        (self.bits & bit) != 0
    }

    const fn set_flag(&mut self, bit: u16, on: bool) {
        if on {
            self.bits |= bit;
        } else {
            self.bits &= !bit;
        }
    }

    fn note_cap(&mut self, msg: &'static str) {
        if !self.flag(F_CAPPED_NOTED) {
            self.set_flag(F_CAPPED_NOTED, true);
            self.doc.losses.push(DxfLossCode::BodyScanCapped.note(msg));
        }
    }

    fn flush_active_table_entry(&mut self) {
        if let Some(layer) = self.active_layer.take() {
            if !layer.name.is_empty() {
                if self.doc.layers.len() < MAX_LAYERS {
                    self.doc.layers.push(layer);
                } else {
                    self.note_cap("DXF LAYER table exceeded maximum tracked layer count");
                }
            }
        }
        if let Some(ltype) = self.active_ltype.take() {
            if !ltype.name.is_empty() {
                if self.doc.ltypes.len() < MAX_LTYPES {
                    self.doc.ltypes.push(ltype);
                } else {
                    self.note_cap("DXF LTYPE table exceeded maximum tracked linetype count");
                }
            }
        }
        if let Some(ds) = self.active_dimstyle.take() {
            if !ds.name.is_empty() {
                if self.doc.dimstyles.len() < MAX_DIMSTYLES {
                    self.doc.dimstyles.push(ds);
                } else {
                    self.note_cap("DXF DIMSTYLE table exceeded maximum tracked style count");
                }
            }
        }
        if let Some((handle, name)) = self.active_block_record.take() {
            if !handle.is_empty() && !name.is_empty() {
                if self.doc.block_records.len() < MAX_BLOCKS {
                    self.doc.block_records.push((handle, name));
                } else {
                    self.note_cap("DXF BLOCK_RECORD table exceeded maximum tracked record count");
                }
            }
        }
    }

    fn flush_active_vertex(&mut self) {
        if let Some(vb) = self.active_vertex.take() {
            if let Some(poly) = self.active_polyline.as_mut() {
                push_poly_vertex(poly, vb.finish());
                if poly.was_capped() {
                    self.note_cap("DXF POLYLINE vertex list exceeded maximum tracked vertex count");
                }
            }
        }
    }

    fn push_finished_entity(&mut self, entity: DxfEntity, in_block: bool) {
        let Some(next) = self.parsed_entity_count.checked_add(1) else {
            self.note_cap("DXF entity count exceeded maximum tracked entity count");
            return;
        };
        if next > MAX_PARSED_ENTITIES {
            self.note_cap("DXF entity count exceeded maximum tracked entity count");
            return;
        }
        self.parsed_entity_count = next;
        if in_block {
            if let Some(block) = self.active_block.as_mut() {
                block.entities.push(entity);
            }
        } else {
            self.doc.entities.push(entity);
        }
    }

    fn flush_active_entity(&mut self) {
        let in_block = self.section == ActiveSection::Blocks;
        if let Some(mut eb) = self.active_entity.take() {
            if eb.was_capped() {
                self.note_cap("DXF entity data list exceeded maximum tracked item count");
            }
            if eb.sat_bytes_read > 0 {
                bump_counter(
                    &mut self.doc.acis_sat_bytes,
                    eb.sat_bytes_read,
                    &mut self.doc.losses,
                    &mut self.bits,
                );
            }
            if self.doc.acis_sat_version.is_none() {
                self.doc.acis_sat_version = eb.sat_header_version.take();
            }
            if let Some(entity) = eb.finish() {
                self.push_finished_entity(entity, in_block);
            }
        }
    }

    fn flush_active_polyline(&mut self) {
        self.flush_active_vertex();
        let in_block = self.section == ActiveSection::Blocks;
        if let Some(poly) = self.active_polyline.take() {
            if poly.was_capped() {
                self.note_cap("DXF POLYLINE vertex list exceeded maximum tracked vertex count");
            }
            if let Some(entity) = poly.finish() {
                self.push_finished_entity(entity, in_block);
            }
        }
    }

    fn flush_active_acds_record(&mut self) {
        if let Some(rec) = self.acds_active.take() {
            if rec.capped {
                self.note_cap("DXF ACDSDATA ASM_Data payload exceeded maximum tracked byte count");
            }
            if !rec.asm_data.is_empty() || rec.entity_handle.is_some() {
                if self.doc.acds_records.len() < MAX_ACDS_RECORDS {
                    self.doc.acds_records.push(rec);
                } else {
                    self.note_cap(
                        "DXF ACDSDATA record count exceeded maximum tracked record count",
                    );
                }
            }
        }
    }

    fn flush_active_block(&mut self) {
        self.flush_active_entity();
        self.flush_active_polyline();
        self.set_flag(F_BLOCK_HEADER, false);
        if let Some(block) = self.active_block.take() {
            if !block.name.is_empty() {
                if self.doc.blocks.len() < MAX_BLOCKS {
                    self.doc.blocks.push(block);
                } else {
                    self.note_cap("DXF BLOCK table exceeded maximum tracked block count");
                }
            }
        }
    }

    fn close_section(&mut self) {
        self.flush_active_table_entry();
        self.flush_active_entity();
        self.flush_active_polyline();
        if self.section == ActiveSection::Blocks {
            self.flush_active_block();
        }
        if self.section == ActiveSection::AcdsData {
            self.flush_active_acds_record();
        }
        if self.section == ActiveSection::Header {
            self.set_flag(F_HEADER_DONE, true);
            self.codepage = self.doc.header.text_codepage();
        }
        self.section = ActiveSection::None;
        self.table_kind = TableKind::None;
        self.set_flag(F_ACDS_IN_RECORD, false);
        self.acds_prop_name = None;
    }

    fn record_unsupported(&mut self, kind: &str) {
        if let Some(count) = self.doc.unsupported_entity_counts.get_mut(kind) {
            bump_counter(count, 1, &mut self.doc.losses, &mut self.bits);
        } else if self.doc.unsupported_entity_counts.len() < MAX_ENTITY_TYPE_KEYS {
            self.doc
                .unsupported_entity_counts
                .insert(kind.to_owned(), 1);
        }
    }

    fn check_pending_comments(&mut self) {
        let pending = std::mem::take(&mut self.pending_comments);
        for raw in pending {
            let (_, had_loss) = self.codepage.decode(raw);
            if had_loss {
                self.doc.codepage_loss_seen = true;
            }
        }
    }
}

/// Scans a DXF byte slice under `work`. When `container_only` is true, stops
/// after reading the `HEADER` section.
pub(crate) fn scan(
    bytes: &[u8],
    encoding: DxfEncoding,
    container_only: bool,
    work: &WorkBudget,
) -> DxfDocument {
    let mut reader = PairReader::new(bytes, encoding, work);
    let mut state = ScanState::new(encoding);
    let mut awaiting_section_name = false;
    let mut header_var: Option<String> = None;

    loop {
        let next = match reader.next_pair() {
            Ok(Some(pair)) => pair,
            Ok(None) => break,
            Err(PairError::BudgetExhausted) => {
                state
                    .doc
                    .losses
                    .push(DxfLossCode::BodyScanCapped.note(format!(
                        "DXF pair scan stopped at work budget after {} pair(s)",
                        reader.pairs_read()
                    )));
                break;
            }
            Err(PairError::Truncated) => {
                state.doc.losses.push(
                    DxfLossCode::ContainerNoncanonical.note("DXF stream ended mid-pair before EOF"),
                );
                break;
            }
            Err(PairError::InvalidGroupCode) => {
                state.doc.losses.push(
                    DxfLossCode::ContainerNoncanonical
                        .note("DXF ASCII stream contained a non-numeric group code"),
                );
                break;
            }
        };

        let (code, value) = next;

        if code == 999 {
            if let Some(raw) = value.as_raw_bytes() {
                if !raw.is_ascii() {
                    if state.flag(F_HEADER_DONE) {
                        let (_, had_loss) = state.codepage.decode(raw);
                        if had_loss {
                            state.doc.codepage_loss_seen = true;
                        }
                    } else if state.pending_comments.len() < MAX_PENDING_COMMENTS {
                        state.pending_comments.push(raw);
                    }
                }
            }
            continue;
        }

        if awaiting_section_name {
            awaiting_section_name = false;
            if code == 2 {
                if let Some(name) = value.as_trimmed_str() {
                    if state.doc.sections.len() < MAX_SECTIONS {
                        state.doc.sections.push(name.to_owned());
                    } else if !state.flag(F_SECTION_OVERFLOW) {
                        state.set_flag(F_SECTION_OVERFLOW, true);
                        state.doc.losses.push(
                            DxfLossCode::BodyScanCapped
                                .note("DXF section list exceeded maximum tracked section count"),
                        );
                    }
                    state.section = ActiveSection::from_name(name);
                    if !state.flag(F_HEADER_DONE) && state.section != ActiveSection::Header {
                        state.codepage = state.doc.header.text_codepage();
                    }
                    header_var = None;
                    state.table_kind = TableKind::None;
                    state.set_flag(F_ACDS_IN_RECORD, false);
                    state.acds_prop_name = None;
                    continue;
                }
            }
            state.doc.losses.push(
                DxfLossCode::ContainerNoncanonical
                    .note("DXF SECTION record was not followed by group code 2 section name"),
            );
            state.section = ActiveSection::Other;
            continue;
        }

        if code == 0 {
            let Some(marker) = value.as_trimmed_str() else {
                state.doc.losses.push(
                    DxfLossCode::ContainerNoncanonical
                        .note("DXF group code 0 did not hold a text marker"),
                );
                continue;
            };
            if marker == "EOF" {
                state.close_section();
                state.doc.saw_eof = true;
                break;
            }
            if marker == "SECTION" {
                if state.section != ActiveSection::None {
                    state.doc.losses.push(
                        DxfLossCode::ContainerNoncanonical
                            .note("DXF opened a nested SECTION before ENDSEC"),
                    );
                }
                awaiting_section_name = true;
                continue;
            }
            if marker == "ENDSEC" {
                if state.section == ActiveSection::None {
                    state.doc.losses.push(
                        DxfLossCode::ContainerNoncanonical
                            .note("DXF ENDSEC appeared outside an open SECTION"),
                    );
                }
                let finished_header = state.section == ActiveSection::Header;
                state.close_section();
                header_var = None;
                if container_only && finished_header {
                    break;
                }
                continue;
            }

            if container_only && state.section != ActiveSection::Header {
                continue;
            }

            handle_section_marker(&mut state, marker);
            continue;
        }

        if container_only && state.section != ActiveSection::Header {
            continue;
        }

        handle_section_pair(&mut state, &mut header_var, code, &value);
    }

    // Flush any open records if EOF was omitted.
    state.close_section();
    state.codepage = state.doc.header.text_codepage();
    state.check_pending_comments();

    if let Some(tag) = state.doc.header.version_tag.as_deref() {
        if DxfVersion::from_tag(tag).is_none() {
            state
                .doc
                .losses
                .push(DxfLossCode::ContainerNoncanonical.note(format!(
                    "DXF $ACADVER value {tag:?} is outside recognized AC1006..AC1032 versions"
                )));
        }
    }
    if !container_only && !state.doc.saw_eof && state.doc.losses.is_empty() {
        state.doc.losses.push(
            DxfLossCode::ContainerNoncanonical.note("DXF stream did not end with a 0/EOF marker"),
        );
    }
    if state.flag(F_BAD_META) {
        state.doc.losses.push(
            DxfLossCode::MetadataUnreadable
                .note("DXF stream contained unparseable header variable values"),
        );
    }
    if state.doc.codepage_loss_seen {
        let cp_label = state.doc.header.codepage.as_deref().unwrap_or("default");
        if matches!(state.codepage, DxfCodepage::Unsupported) {
            state
                .doc
                .losses
                .push(DxfLossCode::CodepageUnsupported.note(format!(
                    "DXF $DWGCODEPAGE {cp_label:?} is unsupported for non-ASCII text bytes; decoded with replacement characters"
                )));
        } else {
            state
                .doc
                .losses
                .push(DxfLossCode::MetadataUnreadable.note(format!(
                    "DXF text contained bytes invalid or unmapped under codepage {cp_label:?}"
                )));
        }
    }

    state.doc
}

fn handle_section_marker(state: &mut ScanState<'_>, marker: &str) {
    match state.section {
        ActiveSection::Classes => {
            if marker == "CLASS" {
                bump_counter(
                    &mut state.doc.class_count,
                    1,
                    &mut state.doc.losses,
                    &mut state.bits,
                );
            }
        }
        ActiveSection::Tables => {
            state.flush_active_table_entry();
            match marker {
                "TABLE" => {
                    bump_counter(
                        &mut state.doc.table_count,
                        1,
                        &mut state.doc.losses,
                        &mut state.bits,
                    );
                    state.table_kind = TableKind::None;
                }
                "ENDTAB" => state.table_kind = TableKind::None,
                "LAYER" if state.table_kind == TableKind::Layer => {
                    bump_counter(
                        &mut state.doc.layer_count,
                        1,
                        &mut state.doc.losses,
                        &mut state.bits,
                    );
                    state.active_layer = Some(LayerRecord::new());
                }
                "LTYPE" if state.table_kind == TableKind::Ltype => {
                    state.active_ltype = Some(LtypeRecord::default());
                }
                "DIMSTYLE" if state.table_kind == TableKind::DimStyle => {
                    state.active_dimstyle = Some(DimStyleRecord::default());
                }
                "BLOCK_RECORD" if state.table_kind == TableKind::BlockRecord => {
                    state.active_block_record = Some((String::new(), String::new()));
                }
                _ => {}
            }
        }
        ActiveSection::Blocks => {
            if marker == "BLOCK" {
                state.flush_active_block();
                bump_counter(
                    &mut state.doc.block_count,
                    1,
                    &mut state.doc.losses,
                    &mut state.bits,
                );
                state.active_block = Some(BlockRecord::new());
                state.set_flag(F_BLOCK_HEADER, true);
                return;
            }
            if marker == "ENDBLK" {
                state.flush_active_block();
                return;
            }
            state.set_flag(F_BLOCK_HEADER, false);
            handle_entity_marker(state, marker, false);
        }
        ActiveSection::Entities => {
            handle_entity_marker(state, marker, true);
        }
        ActiveSection::Objects => {
            bump_counter(
                &mut state.doc.object_count,
                1,
                &mut state.doc.losses,
                &mut state.bits,
            );
        }
        ActiveSection::AcdsData => {
            state.flush_active_acds_record();
            state.acds_prop_name = None;
            state.set_flag(F_ACDS_SAW_BIN, false);
            if marker == "ACDSSCHEMA" {
                bump_counter(
                    &mut state.doc.acds_schema_count,
                    1,
                    &mut state.doc.losses,
                    &mut state.bits,
                );
                state.set_flag(F_ACDS_IN_RECORD, false);
            } else if marker == "ACDSRECORD" {
                state.acds_active = Some(AcdsRecord::default());
                state.set_flag(F_ACDS_IN_RECORD, true);
            } else {
                state.set_flag(F_ACDS_IN_RECORD, false);
            }
        }
        ActiveSection::None
        | ActiveSection::Header
        | ActiveSection::ThumbnailImage
        | ActiveSection::Other => {}
    }
}

fn handle_entity_marker(state: &mut ScanState<'_>, marker: &str, count_in_entities: bool) {
    if marker == "VERTEX" {
        state.flush_active_vertex();
        if state.active_polyline.is_some() {
            state.active_vertex = Some(VertexBuilder::default());
        }
        return;
    }
    if marker == "SEQEND" {
        if state.active_polyline.is_some() {
            state.flush_active_polyline();
        }
        return;
    }
    if marker == "ATTRIB" {
        // Attributes following INSERT are skipped cleanly without closing INSERT.
        state.flush_active_entity();
        return;
    }

    state.flush_active_entity();
    if state.active_polyline.is_some() {
        state.flush_active_polyline();
    }

    if count_in_entities {
        bump_counter(
            &mut state.doc.entity_count,
            1,
            &mut state.doc.losses,
            &mut state.bits,
        );
        if let Some(count) = state.doc.entity_type_counts.get_mut(marker) {
            bump_counter(count, 1, &mut state.doc.losses, &mut state.bits);
        } else if state.doc.entity_type_counts.len() < MAX_ENTITY_TYPE_KEYS {
            state.doc.entity_type_counts.insert(marker.to_owned(), 1);
        }
    }

    let is_acis = is_acis_entity(marker);
    if is_acis {
        bump_counter(
            &mut state.doc.acis_entity_count,
            1,
            &mut state.doc.losses,
            &mut state.bits,
        );
    } else if !is_supported_entity(marker) {
        if count_in_entities {
            state.record_unsupported(marker);
        }
        return;
    }

    let builder = EntityBuilder::new(marker.to_owned());
    if builder.is_polyline() {
        state.active_polyline = Some(builder);
    } else {
        state.active_entity = Some(builder);
    }
}

fn handle_section_pair(
    state: &mut ScanState<'_>,
    header_var: &mut Option<String>,
    code: i32,
    value: &GroupValue<'_>,
) {
    match state.section {
        ActiveSection::Header => {
            if code == 9 {
                *header_var = value.as_trimmed_str().map(str::to_owned);
            } else if let Some(var) = header_var.as_deref() {
                let mut bad_meta = state.flag(F_BAD_META);
                apply_header_var(var, code, value, &mut state.doc.header, &mut bad_meta);
                state.set_flag(F_BAD_META, bad_meta);
            }
        }
        ActiveSection::Tables => {
            if let Some(layer) = state.active_layer.as_mut() {
                match code {
                    2 => {
                        if let Some(raw) = value.as_raw_bytes() {
                            let (decoded, loss) = state.codepage.decode(raw);
                            if loss {
                                state.doc.codepage_loss_seen = true;
                            }
                            decoded.trim().clone_into(&mut layer.name);
                        }
                    }
                    6 => {
                        if let Some(raw) = value.as_raw_bytes() {
                            let (decoded, loss) = state.codepage.decode(raw);
                            if loss {
                                state.doc.codepage_loss_seen = true;
                            }
                            let s = decoded.trim().to_owned();
                            if !s.is_empty() {
                                layer.ltype = Some(s);
                            }
                        }
                    }
                    62 => {
                        if let Some(v) = value.parse_i64() {
                            layer.aci_color = Some(v);
                        }
                    }
                    70 => {
                        if let Some(v) = value.parse_i64() {
                            layer.flags = v;
                        }
                    }
                    370 => {
                        if let Some(v) = value.parse_i64() {
                            layer.lineweight = Some(v);
                        }
                    }
                    420 => {
                        if let Some(v) = value.parse_i64() {
                            layer.true_color = Some(v);
                        }
                    }
                    _ => {}
                }
            } else if let Some(ltype) = state.active_ltype.as_mut() {
                match code {
                    2 => {
                        if let Some(raw) = value.as_raw_bytes() {
                            let (decoded, loss) = state.codepage.decode(raw);
                            if loss {
                                state.doc.codepage_loss_seen = true;
                            }
                            decoded.trim().clone_into(&mut ltype.name);
                        }
                    }
                    3 => {
                        if let Some(raw) = value.as_raw_bytes() {
                            let (decoded, loss) = state.codepage.decode(raw);
                            if loss {
                                state.doc.codepage_loss_seen = true;
                            }
                            ltype.description = Some(decoded.into_owned());
                        }
                    }
                    40 => {
                        if let Some(v) = value.parse_f64() {
                            ltype.pattern_length = v;
                        }
                    }
                    49 => {
                        if let Some(v) = value.parse_f64() {
                            if ltype.dashes.len() < 64 {
                                ltype.dashes.push(v);
                            }
                        }
                    }
                    70 => {
                        if let Some(v) = value.parse_i64() {
                            ltype.flags = v;
                        }
                    }
                    _ => {}
                }
            } else if let Some(ds) = state.active_dimstyle.as_mut() {
                let cp = state.codepage;
                let mut loss_seen = false;
                let mut decode_text = |raw: &[u8]| {
                    let (s, loss) = cp.decode(raw);
                    if loss {
                        loss_seen = true;
                    }
                    s.into_owned()
                };
                ds.apply(code, value, &mut decode_text);
                if loss_seen {
                    state.doc.codepage_loss_seen = true;
                }
            } else if let Some((handle, name)) = state.active_block_record.as_mut() {
                match code {
                    5 => {
                        if let Some(h) = value.as_trimmed_str() {
                            h.clone_into(handle);
                        }
                    }
                    2 => {
                        if let Some(raw) = value.as_raw_bytes() {
                            let (decoded, loss) = state.codepage.decode(raw);
                            if loss {
                                state.doc.codepage_loss_seen = true;
                            }
                            decoded.trim().clone_into(name);
                        }
                    }
                    _ => {}
                }
            } else if code == 2 {
                match value.as_trimmed_str() {
                    Some("LAYER") => state.table_kind = TableKind::Layer,
                    Some("LTYPE") => state.table_kind = TableKind::Ltype,
                    Some("DIMSTYLE") => state.table_kind = TableKind::DimStyle,
                    Some("BLOCK_RECORD") => state.table_kind = TableKind::BlockRecord,
                    _ => {}
                }
            }
        }
        ActiveSection::Blocks if state.flag(F_BLOCK_HEADER) => {
            if let Some(block) = state.active_block.as_mut() {
                match code {
                    5 => {
                        if let Some(h) = value.as_trimmed_str() {
                            if !h.is_empty() {
                                block.handle = Some(h.to_owned());
                            }
                        }
                    }
                    2 => {
                        if let Some(raw) = value.as_raw_bytes() {
                            let (decoded, loss) = state.codepage.decode(raw);
                            if loss {
                                state.doc.codepage_loss_seen = true;
                            }
                            let trimmed = decoded.trim();
                            if !trimmed.is_empty() {
                                trimmed.clone_into(&mut block.name);
                            }
                        }
                    }
                    10 => {
                        if let (Some(v), Some(slot)) =
                            (value.parse_f64(), block.base_point.first_mut())
                        {
                            *slot = v;
                        }
                    }
                    20 => {
                        if let (Some(v), Some(slot)) =
                            (value.parse_f64(), block.base_point.get_mut(1))
                        {
                            *slot = v;
                        }
                    }
                    30 => {
                        if let (Some(v), Some(slot)) =
                            (value.parse_f64(), block.base_point.get_mut(2))
                        {
                            *slot = v;
                        }
                    }
                    70 => {
                        if let Some(v) = value.parse_i64() {
                            block.flags = v;
                        }
                    }
                    _ => {}
                }
            }
        }
        ActiveSection::Blocks | ActiveSection::Entities => {
            let cp = state.codepage;
            let mut loss_seen = false;
            let mut decode_text = |raw: &[u8]| {
                let (s, loss) = cp.decode(raw);
                if loss {
                    loss_seen = true;
                }
                s.into_owned()
            };
            if let Some(vb) = state.active_vertex.as_mut() {
                vb.apply(code, value);
            } else if let Some(poly) = state.active_polyline.as_mut() {
                poly.apply(code, value, &mut decode_text);
            } else if let Some(eb) = state.active_entity.as_mut() {
                eb.apply(code, value, &mut decode_text);
            }
            if loss_seen {
                state.doc.codepage_loss_seen = true;
            }
        }
        ActiveSection::ThumbnailImage if code == 310 => {
            handle_thumbnail_pair(state, value);
        }
        ActiveSection::AcdsData if state.flag(F_ACDS_IN_RECORD) => {
            handle_acds_pair(state, code, value);
        }
        _ => {}
    }
}

fn handle_thumbnail_pair(state: &mut ScanState<'_>, value: &GroupValue<'_>) {
    match value {
        GroupValue::Bytes(raw) => {
            bump_counter(
                &mut state.doc.thumbnail_bytes,
                u64_from_index(raw.len()),
                &mut state.doc.losses,
                &mut state.bits,
            );
        }
        GroupValue::RawStr(_) => match value.as_raw_str().map(acis::hex_decoded_len) {
            Some(Ok(n)) => {
                bump_counter(
                    &mut state.doc.thumbnail_bytes,
                    u64_from_index(n),
                    &mut state.doc.losses,
                    &mut state.bits,
                );
            }
            Some(Err(_)) | None if !state.flag(F_BAD_HEX) => {
                state.set_flag(F_BAD_HEX, true);
                state.doc.losses.push(
                    DxfLossCode::ContainerNoncanonical
                        .note("DXF THUMBNAILIMAGE code 310 chunk contained invalid hex data"),
                );
            }
            Some(Err(_)) | None => {}
        },
        GroupValue::Int(_) | GroupValue::Float(_) => {}
    }
}

fn handle_acds_pair(state: &mut ScanState<'_>, code: i32, value: &GroupValue<'_>) {
    match code {
        90 if state.acds_prop_name.is_none() => {
            if let Some(rec) = state.acds_active.as_mut() {
                if rec.schema_index.is_none() {
                    rec.schema_index = value.parse_i64();
                }
            }
        }
        2 => {
            state.acds_prop_name = value.as_trimmed_str().map(str::to_owned);
            state.set_flag(F_ACDS_SAW_BIN, false);
        }
        320 | 350 => {
            let is_id = state.acds_prop_name.as_deref() == Some("AcDbDs::ID");
            if let Some(rec) = state.acds_active.as_mut() {
                if is_id || (code == 320 && rec.entity_handle.is_none()) {
                    if let Some(s) = value.as_trimmed_str() {
                        if !s.is_empty() {
                            rec.entity_handle = Some(s.to_owned());
                        }
                    }
                }
            }
        }
        310 if state.acds_prop_name.as_deref() == Some("ASM_Data") => {
            let remaining_total = MAX_ACDS_TOTAL_BYTES.checked_sub(state.acds_total_bytes);
            let saw_bin = state.flag(F_ACDS_SAW_BIN);
            let mut appended = None;
            let mut hit_cap = false;
            let mut bad_hex = false;
            let mut detected_bin = false;

            if let Some(rec) = state.acds_active.as_mut() {
                let remaining_rec = MAX_ACDS_RECORD_BYTES.checked_sub(rec.asm_data.len());
                let max_add = remaining_total
                    .and_then(|t| remaining_rec.map(|r| t.min(r)))
                    .unwrap_or(0);
                let prev_len = rec.asm_data.len();

                match value {
                    GroupValue::Bytes(raw) => {
                        if raw.len() <= max_add {
                            rec.asm_data.extend_from_slice(raw);
                            appended = Some(raw.len());
                        } else {
                            rec.capped = true;
                            hit_cap = true;
                        }
                    }
                    GroupValue::RawStr(_) => {
                        let Some(s) = value.as_raw_str() else {
                            return;
                        };
                        match acis::hex_decoded_len(s) {
                            Ok(n) if n <= max_add => {
                                let max_buf = prev_len.checked_add(n).unwrap_or(prev_len);
                                match acis::decode_hex_exact(s, &mut rec.asm_data, max_buf) {
                                    Ok(decoded) => appended = Some(decoded),
                                    Err(acis::HexError::CapExceeded) => {
                                        rec.capped = true;
                                        hit_cap = true;
                                    }
                                    Err(_) => bad_hex = true,
                                }
                            }
                            Ok(_) => {
                                rec.capped = true;
                                hit_cap = true;
                            }
                            Err(_) => bad_hex = true,
                        }
                    }
                    GroupValue::Int(_) | GroupValue::Float(_) => {}
                }

                if let Some(n) = appended {
                    state.acds_total_bytes = state
                        .acds_total_bytes
                        .checked_add(n)
                        .unwrap_or(MAX_ACDS_TOTAL_BYTES);
                    bump_counter(
                        &mut state.doc.acds_sab_bytes,
                        u64_from_index(n),
                        &mut state.doc.losses,
                        &mut state.bits,
                    );
                    if !saw_bin && acis::is_binary_acis_header(&rec.asm_data) {
                        detected_bin = true;
                    }
                }
            }
            if detected_bin {
                state.set_flag(F_ACDS_SAW_BIN, true);
                bump_counter(
                    &mut state.doc.acds_sab_count,
                    1,
                    &mut state.doc.losses,
                    &mut state.bits,
                );
            }
            if bad_hex && !state.flag(F_BAD_HEX) {
                state.set_flag(F_BAD_HEX, true);
                state.doc.losses.push(
                    DxfLossCode::ContainerNoncanonical
                        .note("DXF ACDSDATA ASM_Data code 310 chunk contained invalid hex data"),
                );
            }
            if hit_cap {
                state.note_cap("DXF ACDSDATA ASM_Data payload exceeded maximum tracked byte count");
            }
        }
        _ => {}
    }
}

fn apply_header_var(
    var: &str,
    code: i32,
    value: &GroupValue<'_>,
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
        ("$EXTMIN", 10) => {
            if let Some(slot) = header.extmin.first_mut() {
                set_coord(slot, value, bad_meta_noted);
            }
        }
        ("$EXTMIN", 20) => {
            if let Some(slot) = header.extmin.get_mut(1) {
                set_coord(slot, value, bad_meta_noted);
            }
        }
        ("$EXTMIN", 30) => {
            if let Some(slot) = header.extmin.get_mut(2) {
                set_coord(slot, value, bad_meta_noted);
            }
        }
        ("$EXTMAX", 10) => {
            if let Some(slot) = header.extmax.first_mut() {
                set_coord(slot, value, bad_meta_noted);
            }
        }
        ("$EXTMAX", 20) => {
            if let Some(slot) = header.extmax.get_mut(1) {
                set_coord(slot, value, bad_meta_noted);
            }
        }
        ("$EXTMAX", 30) => {
            if let Some(slot) = header.extmax.get_mut(2) {
                set_coord(slot, value, bad_meta_noted);
            }
        }
        _ => {}
    }
}

fn set_coord(slot: &mut Option<f64>, value: &GroupValue<'_>, bad_meta: &mut bool) {
    if let Some(v) = value.parse_f64() {
        *slot = Some(v);
    } else {
        *bad_meta = true;
    }
}
