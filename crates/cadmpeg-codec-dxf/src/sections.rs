// SPDX-License-Identifier: Apache-2.0
//! Bounded section, metadata, table, block, and entity scanner for `AutoCAD` `.dxf`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, WorkBudget};
use cadmpeg_ir::report::loss::LossNote;

use crate::acis;
use crate::codepage::DxfCodepage;
use crate::dialect::{DxfEncoding, DxfVersion};
use crate::entity_parse::{push_poly_vertex, EntityBuilder, VertexBuilder};
use crate::loss::DxfLossCode;
use crate::model::{
    is_acis_entity, is_supported_entity, BlockRecord, DxfEntity, LayerRecord, LtypeRecord,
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
/// Upper bound on parsed `BLOCK` definitions kept in memory.
// resource-cap: MAX_BLOCKS = 2
const MAX_BLOCKS: usize = 32_768;
/// Upper bound on parsed structured entity records kept across `BLOCKS` and `ENTITIES`.
// resource-cap: MAX_PARSED_ENTITIES = 2
const MAX_PARSED_ENTITIES: usize = 262_144;
/// Upper bound on leading non-ASCII comment bytes retained until `HEADER` resolves codepage.
// resource-cap: MAX_PENDING_COMMENTS = 2
const MAX_PENDING_COMMENTS: usize = 256;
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
    pub(crate) layers: Vec<LayerRecord>,
    pub(crate) ltypes: Vec<LtypeRecord>,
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
            layers: Vec::new(),
            ltypes: Vec::new(),
            blocks: Vec::new(),
            entities: Vec::new(),
            saw_eof: false,
            codepage_loss_seen: false,
            losses: Vec::new(),
        }
    }

    pub(crate) fn has_acis(&self) -> bool {
        self.acis_entity_count > 0 || self.acis_sat_bytes > 0 || self.acds_sab_count > 0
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
    active_block: Option<BlockRecord>,
    active_entity: Option<EntityBuilder>,
    active_polyline: Option<EntityBuilder>,
    active_vertex: Option<VertexBuilder>,
    parsed_entity_count: usize,
    bits: u16,
    sat_scratch: Vec<u8>,
    acds_prop_name: Option<String>,
    acds_sab_head: Vec<u8>,
}

const F_HEADER_DONE: u16 = 1 << 0;
const F_BLOCK_HEADER: u16 = 1 << 1;
const F_CAPPED_NOTED: u16 = 1 << 2;
const F_COUNTER_OVERFLOW: u16 = 1 << 3;
const F_BAD_HEX: u16 = 1 << 4;
const F_BAD_META: u16 = 1 << 5;
const F_SECTION_OVERFLOW: u16 = 1 << 6;
const F_IN_ACIS: u16 = 1 << 7;
const F_ACIS_HEADER_SEEN: u16 = 1 << 8;
const F_ACDS_IN_RECORD: u16 = 1 << 9;
const F_ACDS_SAW_BIN: u16 = 1 << 10;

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
            active_block: None,
            active_entity: None,
            active_polyline: None,
            active_vertex: None,
            parsed_entity_count: 0,
            bits: 0,
            sat_scratch: Vec::new(),
            acds_prop_name: None,
            acds_sab_head: Vec::new(),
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
        if let Some(eb) = self.active_entity.take() {
            if eb.was_capped() {
                self.note_cap("DXF entity coordinate list exceeded maximum tracked item count");
            }
            self.push_finished_entity(eb.finish(), in_block);
        }
    }

    fn flush_active_polyline(&mut self) {
        self.flush_active_vertex();
        let in_block = self.section == ActiveSection::Blocks;
        if let Some(poly) = self.active_polyline.take() {
            if poly.was_capped() {
                self.note_cap("DXF POLYLINE vertex list exceeded maximum tracked vertex count");
            }
            self.push_finished_entity(poly.finish(), in_block);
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
        if self.section == ActiveSection::Header {
            self.set_flag(F_HEADER_DONE, true);
            self.codepage = self.doc.header.text_codepage();
        }
        self.section = ActiveSection::None;
        self.table_kind = TableKind::None;
        self.set_flag(F_IN_ACIS, false);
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
                    state.set_flag(F_IN_ACIS, false);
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
                state.set_flag(F_IN_ACIS, false);
                return;
            }
            if marker == "ENDBLK" {
                state.flush_active_block();
                state.set_flag(F_IN_ACIS, false);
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
            } else {
                state.set_flag(F_ACDS_IN_RECORD, marker == "ACDSRECORD");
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

    if is_acis_entity(marker) {
        bump_counter(
            &mut state.doc.acis_entity_count,
            1,
            &mut state.doc.losses,
            &mut state.bits,
        );
        state.set_flag(F_IN_ACIS, true);
        state.set_flag(F_ACIS_HEADER_SEEN, false);
        return;
    }
    state.set_flag(F_IN_ACIS, false);

    if !is_supported_entity(marker) {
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
            } else if code == 2 {
                match value.as_trimmed_str() {
                    Some("LAYER") => state.table_kind = TableKind::Layer,
                    Some("LTYPE") => state.table_kind = TableKind::Ltype,
                    _ => {}
                }
            }
        }
        ActiveSection::Blocks if state.flag(F_BLOCK_HEADER) => {
            if let Some(block) = state.active_block.as_mut() {
                match code {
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
                        if let Some(v) = value.parse_f64() {
                            block.base_point[0] = v;
                        }
                    }
                    20 => {
                        if let Some(v) = value.parse_f64() {
                            block.base_point[1] = v;
                        }
                    }
                    30 => {
                        if let Some(v) = value.parse_f64() {
                            block.base_point[2] = v;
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
        ActiveSection::Blocks | ActiveSection::Entities if state.flag(F_IN_ACIS) => {
            handle_acis_pair(state, code, value);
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

fn handle_acis_pair(state: &mut ScanState<'_>, code: i32, value: &GroupValue<'_>) {
    if !matches!(code, 1 | 3) {
        return;
    }
    let Some(raw) = value.as_raw_str() else {
        return;
    };
    if raw.len() <= MAX_ACIS_SCRATCH_BYTES {
        state.sat_scratch.clear();
        acis::decode_obfuscated_sat_line(raw, &mut state.sat_scratch);
        bump_counter(
            &mut state.doc.acis_sat_bytes,
            u64_from_index(state.sat_scratch.len()),
            &mut state.doc.losses,
            &mut state.bits,
        );
        if code == 1 && !state.flag(F_ACIS_HEADER_SEEN) && state.doc.acis_sat_version.is_none() {
            state.doc.acis_sat_version = acis::extract_sat_header_version(&state.sat_scratch);
        }
        if code == 1 {
            state.set_flag(F_ACIS_HEADER_SEEN, true);
        }
    } else {
        bump_counter(
            &mut state.doc.acis_sat_bytes,
            u64_from_index(raw.len()),
            &mut state.doc.losses,
            &mut state.bits,
        );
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
        2 => {
            state.acds_prop_name = value.as_trimmed_str().map(str::to_owned);
            state.set_flag(F_ACDS_SAW_BIN, false);
            state.acds_sab_head.clear();
        }
        310 if state.acds_prop_name.as_deref() == Some("ASM_Data") => {
            let chunk_len = match value {
                GroupValue::Bytes(raw) => {
                    if state.acds_sab_head.len() < 32 {
                        let take = 32_usize.abs_diff(state.acds_sab_head.len()).min(raw.len());
                        if let Some(prefix) = raw.get(..take) {
                            state.acds_sab_head.extend_from_slice(prefix);
                        }
                    }
                    Some(raw.len())
                }
                GroupValue::RawStr(_) => {
                    let Some(s) = value.as_raw_str() else {
                        return;
                    };
                    let need_head = state.acds_sab_head.len() < 32;
                    let res = if need_head {
                        acis::decode_hex_prefix(s, &mut state.acds_sab_head, 32)
                    } else {
                        acis::hex_decoded_len(s)
                    };
                    match res {
                        Ok(n) => Some(n),
                        Err(_) => {
                            if !state.flag(F_BAD_HEX) {
                                state.set_flag(F_BAD_HEX, true);
                                state.doc.losses.push(DxfLossCode::ContainerNoncanonical.note(
                                    "DXF ACDSDATA ASM_Data code 310 chunk contained invalid hex data",
                                ));
                            }
                            None
                        }
                    }
                }
                GroupValue::Int(_) | GroupValue::Float(_) => None,
            };
            if let Some(n) = chunk_len {
                bump_counter(
                    &mut state.doc.acds_sab_bytes,
                    u64_from_index(n),
                    &mut state.doc.losses,
                    &mut state.bits,
                );
                if !state.flag(F_ACDS_SAW_BIN) && acis::is_binary_acis_header(&state.acds_sab_head)
                {
                    state.set_flag(F_ACDS_SAW_BIN, true);
                    bump_counter(
                        &mut state.doc.acds_sab_count,
                        1,
                        &mut state.doc.losses,
                        &mut state.bits,
                    );
                }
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
        ("$EXTMIN", 10) => set_coord(&mut header.extmin[0], value, bad_meta_noted),
        ("$EXTMIN", 20) => set_coord(&mut header.extmin[1], value, bad_meta_noted),
        ("$EXTMIN", 30) => set_coord(&mut header.extmin[2], value, bad_meta_noted),
        ("$EXTMAX", 10) => set_coord(&mut header.extmax[0], value, bad_meta_noted),
        ("$EXTMAX", 20) => set_coord(&mut header.extmax[1], value, bad_meta_noted),
        ("$EXTMAX", 30) => set_coord(&mut header.extmax[2], value, bad_meta_noted),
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
