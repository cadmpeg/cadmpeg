// SPDX-License-Identifier: Apache-2.0
//! Block definitions, inserts, arrays of inserts (`MINSERT`), attributes
//! (`ATTDEF`/`ATTRIB`), dynamic-block links, and external references.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::{NativeField, NativeRecord, NativeToken};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use crate::bits::BitError;
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{BlockHeaderEntry, DwgDatabase, ObjectPayload, ObjectRecord, BLOCK_FLAG_LOADED};
use crate::owners::DefinitionIndex;
use crate::record::RecordStreams;
use crate::space::{arbitrary_axis_frame, ocs_to_wcs};

use super::{
    charge_native_records, read_common_table_flags, slice_payload, DocumentProperties,
    HandleTargets, MAX_MINSERT_CELLS, MAX_NATIVE_STRUCTURE_RECORDS, MAX_STRUCTURE_ITEMS,
};

/// Maximum owned handle count admitted inside a `BLOCK_HEADER` record.
// resource-cap: MAX_BLOCK_OWNED_HANDLES = 2
const MAX_BLOCK_OWNED_HANDLES: usize = 0x00F0_0000;

/// Maximum preview image byte size admitted inside a `BLOCK_HEADER` record.
// resource-cap: MAX_BLOCK_PREVIEW_BYTES = 2
const MAX_BLOCK_PREVIEW_BYTES: usize = 0x00A0_0000;

/// Maximum `EVALUATION_GRAPH` nodes or edges admitted per object.
// resource-cap: MAX_EVAL_GRAPH_ITEMS = 2
const MAX_EVAL_GRAPH_ITEMS: usize = 65_536;

/// Parsed `BLOCK` entity payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BlockEntityData {
    pub(crate) name: String,
}

/// Parsed `ENDBLK` entity payload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EndBlkData;

/// Parsed `SEQEND` entity payload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SeqEndData;

/// Parsed `INSERT` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InsertData {
    pub(crate) ins_pt: [f64; 3],
    pub(crate) scale: [f64; 3],
    pub(crate) rotation: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) has_attribs: bool,
    pub(crate) block_header: u64,
    pub(crate) first_attrib: Option<u64>,
    pub(crate) last_attrib: Option<u64>,
    pub(crate) attribs: Vec<u64>,
    pub(crate) seqend: Option<u64>,
}

/// Parsed `MINSERT` (rectangular array of inserts) entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MinsertData {
    pub(crate) insert: InsertData,
    pub(crate) num_cols: u16,
    pub(crate) num_rows: u16,
    pub(crate) col_spacing: f64,
    pub(crate) row_spacing: f64,
}

/// Parsed `ATTDEF` or `ATTRIB` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AttributeEntityData {
    pub(crate) is_definition: bool,
    pub(crate) ins_pt: [f64; 3],
    pub(crate) height: f64,
    pub(crate) rotation: f64,
    pub(crate) text_value: String,
    pub(crate) tag: String,
    pub(crate) prompt: Option<String>,
    pub(crate) flags: u8,
    pub(crate) field_length: u16,
    pub(crate) lock_position: Option<bool>,
    pub(crate) is_locked_in_block: Option<u8>,
    pub(crate) keep_duplicate_records: Option<u8>,
    pub(crate) style_handle: Option<u64>,
    pub(crate) mtext_type: Option<u8>,
    pub(crate) has_embedded_mtext: bool,
}

impl AttributeEntityData {
    pub(crate) const fn is_invisible(&self) -> bool {
        (self.flags & 0x01) != 0
    }
}

/// Parsed `ACDB_BLOCKREPRESENTATION_DATA` dynamic-block linkage object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockRepData {
    pub(crate) flag: u16,
    pub(crate) source_block: u64,
}

/// Parsed `ACDB_DYNAMICBLOCKPURGEPREVENTER_VERSION` object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PurgePreventerData {
    pub(crate) flag: u16,
    pub(crate) block: u64,
}

/// Parsed `ACAD_EVALUATION_GRAPH` node metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvalGraphData {
    pub(crate) first_node_id: i32,
    pub(crate) node_count: usize,
    pub(crate) edge_count: usize,
    pub(crate) expr_handles: Vec<u64>,
}

/// Parsed `ACDB_DYNAMICBLOCKPROXYNODE` marker payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DynProxyNodeData {
    pub(crate) parent_id: i32,
    pub(crate) major: u32,
    pub(crate) minor: u32,
    pub(crate) value_code: i16,
}

/// Parses a `BLOCK_HEADER` table record (`0x31`).
pub(crate) fn parse_block_header(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_common_table_flags(rec)?;
    let is_anonymous = rec.data.read_b()?;
    let has_attrs = rec.data.read_b()?;
    let is_xref = rec.data.read_b()?;
    let is_xref_overlaid = rec.data.read_b()?;
    let is_loaded = if rec.version.is_at_least_r2000() {
        rec.data.read_b()?
    } else {
        true
    };
    let num_owned = if rec.version.is_at_least_r2004() && !is_xref && !is_xref_overlaid {
        let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if count > MAX_BLOCK_OWNED_HANDLES {
            return Err(BitError::InvalidLength);
        }
        count
    } else {
        0
    };
    let base_point = rec.data.read_3bd()?;
    let xref_raw = rec.read_string()?;
    let xref_path = (!xref_raw.is_empty()).then_some(xref_raw);

    let mut num_inserts = 0_usize;
    let mut description = None;
    let mut preview_size = 0_usize;
    if rec.version.is_at_least_r2000() {
        while num_inserts < MAX_STRUCTURE_ITEMS {
            let b = rec.data.read_rc()?;
            if b == 0 {
                break;
            }
            num_inserts = num_inserts.checked_add(1).ok_or(BitError::LengthOverflow)?;
        }
        let desc_raw = rec.read_string()?;
        description = (!desc_raw.is_empty()).then_some(desc_raw);
        let psz = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if psz > MAX_BLOCK_PREVIEW_BYTES {
            return Err(BitError::InvalidLength);
        }
        if psz > 0 {
            let bits = psz.checked_mul(8).ok_or(BitError::LengthOverflow)?;
            rec.data.skip_bits(bits)?;
            preview_size = psz;
        }
    }

    let (insert_units, explodable, block_scaling) = if rec.version.is_at_least_r2007() {
        (
            Some(rec.data.read_bs()?),
            Some(rec.data.read_b()?),
            Some(rec.data.read_rc()?),
        )
    } else {
        (None, None, None)
    };

    let block_entity = Some(rec.read_handle()?);
    let (first_entity, last_entity) = if rec.version.is_at_least_r2004() {
        for _ in 0..num_owned {
            let _owned = rec.read_handle()?;
        }
        (None, None)
    } else if !is_xref && !is_xref_overlaid {
        let first = rec.read_handle()?;
        let last = rec.read_handle()?;
        ((first != 0).then_some(first), (last != 0).then_some(last))
    } else {
        (None, None)
    };
    let endblk_entity = Some(rec.read_handle()?);
    let mut insert_handles = Vec::new();
    let mut layout_handle = None;
    if rec.version.is_at_least_r2000() {
        for _ in 0..num_inserts {
            insert_handles.push(rec.read_handle()?);
        }
        layout_handle = Some(rec.read_handle()?);
    }

    let mut flags = common.dxf_flags();
    if is_anonymous {
        flags |= 0x01;
    }
    if has_attrs {
        flags |= 0x02;
    }
    if is_xref {
        flags |= 0x04;
    }
    if is_xref_overlaid {
        flags |= 0x08;
    }
    if common.is_xref_dep {
        flags |= 0x100;
    }
    if common.is_xref_resolved == 256 {
        flags |= 0x200;
    }
    if is_loaded {
        flags |= BLOCK_FLAG_LOADED;
    }

    Ok(ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name: common.name,
        flags,
        base_point,
        xref_path,
        description,
        layout_handle,
        entities: Vec::new(),
        insert_handles,
        block_entity,
        endblk_entity,
        first_entity,
        last_entity,
        insert_units,
        explodable,
        block_scaling,
        preview_size: (preview_size > 0).then_some(preview_size),
        xref_handle: (common.xref_handle != 0).then_some(common.xref_handle),
    })))
}

/// Parses a `BLOCK` entity (`0x04`).
pub(crate) fn parse_block(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let name = rec.read_string()?;
    Ok(ObjectPayload::Slice(Box::new(BlockEntityData { name })))
}

/// Parses an `ENDBLK` entity (`0x05`).
pub(crate) fn parse_endblk(_rec: &mut RecordStreams<'_>) -> ObjectPayload {
    ObjectPayload::Slice(Box::new(EndBlkData))
}

/// Parses a `SEQEND` entity (`0x06`).
pub(crate) fn parse_seqend(_rec: &mut RecordStreams<'_>) -> ObjectPayload {
    ObjectPayload::Slice(Box::new(SeqEndData))
}

fn read_insert_scale(rec: &mut RecordStreams<'_>) -> Result<[f64; 3], BitError> {
    if !rec.version.is_at_least_r2000() {
        return super::read_3bd_1(&mut rec.data);
    }
    match rec.data.read_bb()? {
        3 => Ok([1.0, 1.0, 1.0]),
        1 => Ok([1.0, rec.data.read_dd(1.0)?, rec.data.read_dd(1.0)?]),
        2 => {
            let sx = rec.data.read_rd()?;
            Ok([sx, sx, sx])
        }
        _ => {
            let sx = rec.data.read_rd()?;
            Ok([sx, rec.data.read_dd(sx)?, rec.data.read_dd(sx)?])
        }
    }
}

type InsertHandles = (u64, Option<u64>, Option<u64>, Vec<u64>, Option<u64>);

fn read_insert_handles(
    rec: &mut RecordStreams<'_>,
    has_attribs: bool,
    num_owned: usize,
) -> Result<InsertHandles, BitError> {
    let block_header = rec.read_handle()?;
    let mut first_attrib = None;
    let mut last_attrib = None;
    let mut attribs = Vec::new();
    let mut seqend = None;
    if has_attribs {
        if rec.version.is_at_least_r2004() {
            attribs.reserve(num_owned.min(32));
            for _ in 0..num_owned {
                attribs.push(rec.read_handle()?);
            }
        } else {
            first_attrib = Some(rec.read_handle()?);
            last_attrib = Some(rec.read_handle()?);
        }
        seqend = Some(rec.read_handle()?);
    }
    Ok((block_header, first_attrib, last_attrib, attribs, seqend))
}

/// Parses an `INSERT` entity (`0x07`).
pub(crate) fn parse_insert(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ins_pt = rec.data.read_3bd()?;
    let scale = read_insert_scale(rec)?;
    let rotation = rec.data.read_bd()?;
    let extrusion = rec.data.read_3bd()?;
    let has_attribs = rec.data.read_b()?;
    let num_owned = if rec.version.is_at_least_r2004() && has_attribs {
        let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if count > MAX_STRUCTURE_ITEMS {
            return Err(BitError::InvalidLength);
        }
        count
    } else {
        0
    };
    let (block_header, first_attrib, last_attrib, attribs, seqend) =
        read_insert_handles(rec, has_attribs, num_owned)?;
    Ok(ObjectPayload::Slice(Box::new(InsertData {
        ins_pt,
        scale,
        rotation,
        extrusion,
        has_attribs,
        block_header,
        first_attrib,
        last_attrib,
        attribs,
        seqend,
    })))
}

/// Parses an `MINSERT` entity (`0x08`).
pub(crate) fn parse_minsert(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ins_pt = rec.data.read_3bd()?;
    let scale = read_insert_scale(rec)?;
    let rotation = rec.data.read_bd()?;
    let extrusion = rec.data.read_3bd()?;
    let has_attribs = rec.data.read_b()?;
    let num_owned = if rec.version.is_at_least_r2004() && has_attribs {
        let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if count > MAX_STRUCTURE_ITEMS {
            return Err(BitError::InvalidLength);
        }
        count
    } else {
        0
    };
    let num_cols = rec.data.read_bs()?;
    let num_rows = rec.data.read_bs()?;
    let col_spacing = rec.data.read_bd()?;
    let row_spacing = rec.data.read_bd()?;
    let (block_header, first_attrib, last_attrib, attribs, seqend) =
        read_insert_handles(rec, has_attribs, num_owned)?;
    Ok(ObjectPayload::Slice(Box::new(MinsertData {
        insert: InsertData {
            ins_pt,
            scale,
            rotation,
            extrusion,
            has_attribs,
            block_header,
            first_attrib,
            last_attrib,
            attribs,
            seqend,
        },
        num_cols,
        num_rows,
        col_spacing,
        row_spacing,
    })))
}

fn parse_att_entity(
    rec: &mut RecordStreams<'_>,
    is_definition: bool,
) -> Result<ObjectPayload, BitError> {
    let (elevation, ins_pt, rotation, height, text_value) = if rec.version.is_at_least_r2000() {
        let df = rec.data.read_rc()?;
        let elev = if (df & 0x01) != 0 {
            0.0
        } else {
            rec.data.read_rd()?
        };
        let ins = rec.data.read_2rd()?;
        if (df & 0x02) == 0 {
            let _ax = rec.data.read_dd(ins[0])?;
            let _ay = rec.data.read_dd(ins[1])?;
        }
        let _extrusion = rec.data.read_be()?;
        let _thickness = rec.data.read_bt()?;
        if (df & 0x04) == 0 {
            let _oblique = rec.data.read_rd()?;
        }
        let rot = if (df & 0x08) == 0 {
            rec.data.read_rd()?
        } else {
            0.0
        };
        let h = rec.data.read_rd()?;
        if (df & 0x10) == 0 {
            let _width = rec.data.read_rd()?;
        }
        let text = rec.read_string()?;
        if (df & 0x20) == 0 {
            let _gen = rec.data.read_bs()?;
        }
        if (df & 0x40) == 0 {
            let _halign = rec.data.read_bs()?;
        }
        if (df & 0x80) == 0 {
            let _valign = rec.data.read_bs()?;
        }
        (elev, ins, rot, h, text)
    } else {
        let elev = rec.data.read_bd()?;
        let ins = rec.data.read_2rd()?;
        let _align = rec.data.read_2rd()?;
        let _extrusion = rec.data.read_3bd()?;
        let _thickness = rec.data.read_bd()?;
        let _oblique = rec.data.read_bd()?;
        let rot = rec.data.read_bd()?;
        let h = rec.data.read_bd()?;
        let _width = rec.data.read_bd()?;
        let text = rec.read_string()?;
        let _gen = rec.data.read_bs()?;
        let _halign = rec.data.read_bs()?;
        let _valign = rec.data.read_bs()?;
        (elev, ins, rot, h, text)
    };

    let is_locked_in_block = if rec.version.is_at_least_r2010() {
        Some(rec.data.read_rc()?)
    } else {
        None
    };
    let style_handle = Some(rec.read_handle()?);

    let (mtext_type, has_embedded_mtext, text_value) = if rec.version.is_at_least_r2018() {
        let mt = rec.data.read_rc()?;
        if mt > 1 {
            // R2018+ multi-line ATTDEF/ATTRIB embeds a common entity header
            // (data + handle stream entries) before the MTEXT body.
            skip_embedded_mtext_header(rec)?;
            let mtext = crate::entities::notes::text::parse_mtext_body(rec)?;
            let _emb_pad = rec.data.read_bs()?;
            let merged_text = if mtext.text.is_empty() {
                text_value
            } else {
                mtext.text
            };
            (Some(mt), true, merged_text)
        } else {
            (Some(mt), false, text_value)
        }
    } else {
        (None, false, text_value)
    };

    let tag = rec.read_string()?;
    let field_length = rec.data.read_bs()?;
    let flags = rec.data.read_rc()?;
    let lock_position = if rec.version.is_at_least_r2007() {
        Some(rec.data.read_b()?)
    } else {
        None
    };
    let (keep_duplicate_records, prompt) = if is_definition {
        let keep = if rec.version.is_at_least_r2010() {
            Some(rec.data.read_rc()?)
        } else {
            None
        };
        (keep, Some(rec.read_string()?))
    } else {
        (None, None)
    };

    Ok(ObjectPayload::Slice(Box::new(AttributeEntityData {
        is_definition,
        ins_pt: [ins_pt[0], ins_pt[1], elevation],
        height,
        rotation,
        text_value,
        tag,
        prompt,
        flags,
        field_length,
        lock_position,
        is_locked_in_block,
        keep_duplicate_records,
        style_handle,
        mtext_type,
        has_embedded_mtext,
    })))
}

/// Consumes the embedded `MTEXT` common entity header (data + handle stream)
/// carried inside R2018+ multi-line `ATTDEF`/`ATTRIB` records (`mtext_type > 1`).
fn skip_embedded_mtext_header(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let entmode = rec.data.read_bb()?;
    let num_reactors = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_reactors > MAX_BLOCK_OWNED_HANDLES {
        return Err(BitError::InvalidLength);
    }
    let is_xdic_missing = rec.data.read_b()?;
    let _has_ds_data = rec.data.read_b()?;
    let _color_raw = rec.data.read_bs()?;
    let _ltype_scale = rec.data.read_bd()?;
    let ltype_flags = rec.data.read_bb()?;
    let material_flags = rec.data.read_bb()?;
    let plotstyle_flags = rec.data.read_bb()?;
    let shadow_flags = rec.data.read_rc()?;
    let has_fvs = rec.data.read_b()?;
    let has_facevs = rec.data.read_b()?;
    let has_evs = rec.data.read_b()?;
    let _invisible = rec.data.read_bs()?;
    let _linewt = rec.data.read_rc()?;

    if entmode == 0 {
        let _owner = rec.read_handle()?;
    }
    for _ in 0..num_reactors {
        let _reactor = rec.read_handle()?;
    }
    if !is_xdic_missing {
        let _xdic = rec.read_handle()?;
    }
    let _layer = rec.read_handle()?;
    if ltype_flags == 3 {
        let _ltype = rec.read_handle()?;
    }
    if material_flags == 3 {
        let _material = rec.read_handle()?;
    }
    if plotstyle_flags == 3 {
        let _plotstyle = rec.read_handle()?;
    }
    if shadow_flags == 3 {
        let _shadow = rec.read_handle()?;
    }
    if has_fvs {
        let _fvs = rec.read_handle()?;
    }
    if has_facevs {
        let _facevs = rec.read_handle()?;
    }
    if has_evs {
        let _evs = rec.read_handle()?;
    }
    Ok(())
}

/// Parses an `ATTDEF` entity (`0x03`).
pub(crate) fn parse_attdef(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_att_entity(rec, true)
}

/// Parses an `ATTRIB` entity (`0x02`).
pub(crate) fn parse_attrib(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_att_entity(rec, false)
}

/// Parses an `ACDB_BLOCKREPRESENTATION_DATA` dynamic-block linkage object.
pub(crate) fn parse_block_representation(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let flag = rec.data.read_bs()?;
    let source_block = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(BlockRepData {
        flag,
        source_block,
    })))
}

/// Parses an `ACDB_DYNAMICBLOCKPURGEPREVENTER_VERSION` object.
pub(crate) fn parse_dynamic_block_purge_preventer(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let flag = rec.data.read_bs()?;
    let block = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(PurgePreventerData {
        flag,
        block,
    })))
}

/// Parses an `ACAD_EVALUATION_GRAPH` object capturing node/edge topology and
/// expression handles without failing on extended node fields.
pub(crate) fn parse_evaluation_graph(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let first_node_id = rec.data.read_bl_signed()?;
    let _first_copy = rec.data.read_bl_signed()?;
    let node_count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if node_count > MAX_EVAL_GRAPH_ITEMS {
        return Err(BitError::InvalidLength);
    }
    let mut expr_handles = Vec::new();
    let mut parsed_nodes = 0_usize;
    for _ in 0..node_count {
        if rec.data.remaining() < 32 {
            break;
        }
        let _id = rec.data.read_bl()?;
        let edge_flags = rec.data.read_bl()?;
        if edge_flags != 32 {
            break;
        }
        let _next_id = rec.data.read_bl_signed()?;
        if rec.handles.remaining() >= 8 {
            expr_handles.push(rec.read_handle()?);
        }
        for _ in 0..4 {
            let _edge = rec.data.read_bl_signed()?;
        }
        parsed_nodes = parsed_nodes
            .checked_add(1)
            .ok_or(BitError::LengthOverflow)?;
    }
    let edge_count = if rec.data.remaining() >= 2 {
        cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?).min(MAX_EVAL_GRAPH_ITEMS)
    } else {
        0
    };
    let rest = rec.data.remaining();
    if rest > 0 {
        rec.data.skip_bits(rest)?;
    }
    while rec.handles.remaining() >= 8 {
        expr_handles.push(rec.read_handle()?);
    }
    Ok(ObjectPayload::Slice(Box::new(EvalGraphData {
        first_node_id,
        node_count: parsed_nodes,
        edge_count,
        expr_handles,
    })))
}

/// Parses an `ACDB_DYNAMICBLOCKPROXYNODE` object header.
pub(crate) fn parse_dynamic_block_proxy_node(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let parent_id = rec.data.read_bl_signed()?;
    let major = rec.data.read_bl()?;
    let minor = rec.data.read_bl()?;
    let value_code = rec.data.read_bs_signed()?;
    let rest = rec.data.remaining();
    if rest > 0 {
        rec.data.skip_bits(rest)?;
    }
    while rec.handles.remaining() >= 8 {
        let _h = rec.read_handle()?;
    }
    Ok(ObjectPayload::Slice(Box::new(DynProxyNodeData {
        parent_id,
        major,
        minor,
        value_code,
    })))
}

/// Computes the 3D placement transform of an `INSERT` (or one `MINSERT` grid
/// cell) referencing a block with `base_point` in drawing units, scaling
/// translations into millimetres via `mm_per_unit`.
///
/// The transform maps a local block point `q` to:
/// `ins_pt_wcs + R_ocs * R_z(rotation) * (scale * (q - base_point)) + grid_offset_wcs`.
pub(crate) fn build_insert_transform(
    ins_pt_ocs: [f64; 3],
    base_point: [f64; 3],
    scale: [f64; 3],
    rotation: f64,
    extrusion: [f64; 3],
    cell_offset_ocs: [f64; 2],
    mm_per_unit: f64,
) -> Option<Transform> {
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 || !rotation.is_finite() {
        return None;
    }
    for v in ins_pt_ocs
        .into_iter()
        .chain(base_point)
        .chain(scale)
        .chain(extrusion)
        .chain(cell_offset_ocs)
    {
        if !v.is_finite() {
            return None;
        }
    }
    let (ax, ay, az) = arbitrary_axis_frame(extrusion);
    let c = libm::cos(rotation);
    let s = libm::sin(rotation);
    let rx = [
        c * ax[0] + s * ay[0],
        c * ax[1] + s * ay[1],
        c * ax[2] + s * ay[2],
    ];
    let ry = [
        -s * ax[0] + c * ay[0],
        -s * ax[1] + c * ay[1],
        -s * ax[2] + c * ay[2],
    ];
    let col0 = [rx[0] * scale[0], rx[1] * scale[0], rx[2] * scale[0]];
    let col1 = [ry[0] * scale[1], ry[1] * scale[1], ry[2] * scale[1]];
    let col2 = [az[0] * scale[2], az[1] * scale[2], az[2] * scale[2]];

    let ins_wcs = ocs_to_wcs(ins_pt_ocs, extrusion);
    let grid_wcs = [
        rx[0] * cell_offset_ocs[0] + ry[0] * cell_offset_ocs[1],
        rx[1] * cell_offset_ocs[0] + ry[1] * cell_offset_ocs[1],
        rx[2] * cell_offset_ocs[0] + ry[2] * cell_offset_ocs[1],
    ];
    let tx = (ins_wcs[0] + grid_wcs[0]
        - (col0[0] * base_point[0] + col1[0] * base_point[1] + col2[0] * base_point[2]))
        * mm_per_unit;
    let ty = (ins_wcs[1] + grid_wcs[1]
        - (col0[1] * base_point[0] + col1[1] * base_point[1] + col2[1] * base_point[2]))
        * mm_per_unit;
    let tz = (ins_wcs[2] + grid_wcs[2]
        - (col0[2] * base_point[0] + col1[2] * base_point[1] + col2[2] * base_point[2]))
        * mm_per_unit;

    Transform::affine([
        [col0[0], col1[0], col2[0], tx],
        [col0[1], col1[1], col2[1], ty],
        [col0[2], col1[2], col2[2], tz],
    ])
}

/// Collects anonymous display-only block handles generated for dimensions
/// (`*D...`, `DimensionData::common.block_handle`) and tables (`*T...`,
/// `TableData::block_handle`) that are not explicitly inserted by an
/// `INSERT` or `MINSERT`.
pub(crate) fn display_only_blocks(db: &DwgDatabase) -> BTreeSet<u64> {
    let mut inserted = BTreeSet::new();
    let mut candidates = BTreeSet::new();
    for rec in &db.objects {
        if let Some(ins) = slice_payload::<InsertData>(rec) {
            if ins.block_header != 0 {
                inserted.insert(ins.block_header);
            }
        } else if let Some(min) = slice_payload::<MinsertData>(rec) {
            if min.insert.block_header != 0 {
                inserted.insert(min.insert.block_header);
            }
        } else if let Some(dim) =
            slice_payload::<crate::entities::notes::dimensions::DimensionData>(rec)
        {
            if dim.common.block_handle != 0 {
                candidates.insert(dim.common.block_handle);
            }
        } else if let Some(tbl) = slice_payload::<crate::entities::notes::tables::TableData>(rec) {
            if tbl.block_handle != 0 {
                candidates.insert(tbl.block_handle);
            }
        }
        if let ObjectPayload::BlockHeader(bh) = &rec.payload {
            let upper = bh.name.to_ascii_uppercase();
            if upper.starts_with("*D") || upper.starts_with("*T") {
                candidates.insert(rec.handle);
            }
        }
    }
    candidates.retain(|h| !inserted.contains(h));
    candidates
}

fn owned_vertex_handles(
    db: &DwgDatabase,
    owned: &crate::entities::curves::OwnedVertices,
) -> Vec<u64> {
    let mut out = Vec::new();
    for oi in crate::entities::curves::map::collect_owned_vertex_indices(db, owned) {
        if let Some(rec) = db.objects.get(oi.index()) {
            out.push(rec.handle);
        }
    }
    let seqend = match owned {
        crate::entities::curves::OwnedVertices::List { seqend, .. }
        | crate::entities::curves::OwnedVertices::Chain { seqend, .. } => *seqend,
    };
    if seqend != 0 {
        out.push(seqend);
    }
    out
}

fn owned_insert_handles(db: &DwgDatabase, ins: &InsertData) -> Vec<u64> {
    let mut out = Vec::new();
    out.extend(ins.attribs.iter().copied().filter(|&h| h != 0));
    if let (Some(first), Some(last)) = (
        ins.first_attrib.filter(|&h| h != 0),
        ins.last_attrib.filter(|&h| h != 0),
    ) {
        let mut cur = first;
        let mut seen = BTreeSet::new();
        while cur != 0 && seen.insert(cur) && seen.len() <= MAX_BLOCK_OWNED_HANDLES {
            out.push(cur);
            if cur == last {
                break;
            }
            let Some(&oi) = db.handle_index.get(&cur) else {
                break;
            };
            cur = match &db.objects[oi.index()].common {
                crate::record::CommonData::Entity(ent) => ent.next_entity.unwrap_or(0),
                crate::record::CommonData::Object(_) => 0,
            };
        }
    }
    if let Some(se) = ins.seqend.filter(|&h| h != 0) {
        out.push(se);
    }
    out
}

/// Resolves R13–R2000 `entmode == 3` entities (whose owner handle is omitted
/// from the common entity header) from `BLOCK_HEADER` entity chains
/// (`block_entity`, `endblk_entity`, `first_entity..=last_entity`) and child
/// `POLYLINE_*`/`INSERT`/`MINSERT` handle chains.
pub(crate) fn resolve_entmode3_owners(db: &mut DwgDatabase, losses: &mut Vec<LossNote>) {
    let has_entmode3 = db.objects.iter().any(|rec| {
        matches!(
            &rec.common,
            crate::record::CommonData::Entity(ent) if ent.entmode == 3 && ent.owner.is_none()
        )
    });
    if !has_entmode3 {
        return;
    }

    let mut assignments: Vec<(u64, u64)> = Vec::new();
    for &blk_idx in &db.blocks {
        let rec = &db.objects[blk_idx.index()];
        let ObjectPayload::BlockHeader(entry) = &rec.payload else {
            continue;
        };
        let blk_h = rec.handle;
        let mut visited = BTreeSet::new();
        let mut queue: Vec<u64> = Vec::new();
        if let Some(h) = entry.block_entity.filter(|&h| h != 0) {
            queue.push(h);
        }
        if let Some(h) = entry.endblk_entity.filter(|&h| h != 0) {
            queue.push(h);
        }
        if let (Some(first), Some(last)) = (
            entry.first_entity.filter(|&h| h != 0),
            entry.last_entity.filter(|&h| h != 0),
        ) {
            let mut cur = first;
            let mut chain_seen = BTreeSet::new();
            while cur != 0 && chain_seen.insert(cur) && chain_seen.len() <= MAX_BLOCK_OWNED_HANDLES
            {
                queue.push(cur);
                if cur == last {
                    break;
                }
                let Some(&oi) = db.handle_index.get(&cur) else {
                    break;
                };
                cur = match &db.objects[oi.index()].common {
                    crate::record::CommonData::Entity(ent) => ent.next_entity.unwrap_or(0),
                    crate::record::CommonData::Object(_) => 0,
                };
            }
        }
        while let Some(h) = queue.pop() {
            if h == 0 || !visited.insert(h) {
                continue;
            }
            let Some(&oi) = db.handle_index.get(&h) else {
                continue;
            };
            let child_rec = &db.objects[oi.index()];
            assignments.push((h, blk_h));
            if let Some(pl) = slice_payload::<crate::entities::curves::Polyline2dEntity>(child_rec)
            {
                queue.extend(owned_vertex_handles(db, &pl.vertices));
            } else if let Some(pl) =
                slice_payload::<crate::entities::curves::Polyline3dEntity>(child_rec)
            {
                queue.extend(owned_vertex_handles(db, &pl.vertices));
            } else if let Some(pm) =
                slice_payload::<crate::entities::mesh::PolylineMeshEntity>(child_rec)
            {
                queue.extend(owned_vertex_handles(db, &pm.vertices));
            } else if let Some(pf) =
                slice_payload::<crate::entities::mesh::PolylinePfaceEntity>(child_rec)
            {
                queue.extend(owned_vertex_handles(db, &pf.vertices));
            } else if let Some(ins) = slice_payload::<InsertData>(child_rec) {
                queue.extend(owned_insert_handles(db, ins));
            } else if let Some(mins) = slice_payload::<MinsertData>(child_rec) {
                queue.extend(owned_insert_handles(db, &mins.insert));
            }
        }
    }

    let mut touched_blocks = BTreeSet::new();
    for (ent_h, blk_h) in assignments {
        let Some(&oi) = db.handle_index.get(&ent_h) else {
            continue;
        };
        if let crate::record::CommonData::Entity(ref mut ent) = db.objects[oi.index()].common {
            if ent.entmode == 3 && ent.owner.is_none() {
                ent.owner = Some(blk_h);
                touched_blocks.insert(blk_h);
            }
        }
    }

    if !touched_blocks.is_empty() {
        let mut by_block: BTreeMap<u64, Vec<crate::model::ObjIdx>> = BTreeMap::new();
        for (raw_i, rec) in db.objects.iter().enumerate() {
            if !rec.is_entity {
                continue;
            }
            if let Some(owner) = rec.common.owner() {
                if touched_blocks.contains(&owner) {
                    if let Some(oi) = crate::model::ObjIdx::from_usize(raw_i) {
                        by_block.entry(owner).or_default().push(oi);
                    }
                }
            }
        }
        for &blk_idx in &db.blocks {
            let blk_h = db.objects[blk_idx.index()].handle;
            if let Some(children) = by_block.remove(&blk_h) {
                if let ObjectPayload::BlockHeader(ref mut entry) =
                    db.objects[blk_idx.index()].payload
                {
                    entry.entities = children;
                }
            }
        }
    }

    let unresolved = db
        .objects
        .iter()
        .filter(|rec| {
            matches!(
                &rec.common,
                crate::record::CommonData::Entity(ent) if ent.entmode == 3 && ent.owner.is_none()
            )
        })
        .count();
    if unresolved > 0 {
        losses.push(DwgLossCode::ContainerNoncanonical.note(format!(
            "{unresolved} entity record(s) with owner mode 3 had no matching block header chain"
        )));
    }
}

/// Creates root `*Model_Space`, paper-space layout, and reusable block
/// `ProductDefinition` records once before any geometry, solid, media, proxy,
/// or annotation mapping pass runs.
pub(crate) fn seed_product_definitions(
    db: &DwgDatabase,
    doc_props: &DocumentProperties,
    display_only: &BTreeSet<u64>,
    ir: &mut CadIr,
) {
    let (_units, unit_system, _mm_per_unit, _unstated) = db.resolved_units();
    let index = DefinitionIndex::build(db, display_only);
    let mut block_by_handle: BTreeMap<u64, &BlockHeaderEntry> = BTreeMap::new();
    for &idx in &db.blocks {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::BlockHeader(entry) = &rec.payload {
            block_by_handle.insert(rec.handle, entry);
        }
    }

    let root_id = ids::root_definition_id();
    let mut root_def = ProductDefinition::root(root_id, ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    root_def.units.clone_from(&unit_system);
    root_def.title.clone_from(&doc_props.title);
    for (k, v) in &doc_props.custom_properties {
        if let Some(key) = NonBlankString::new(format!("dwg.custom.{k}")) {
            root_def.bom_properties.insert(key, v.clone());
        }
    }
    ir.model.product_definitions.push(root_def);

    for (&blk_h, &lay_h) in &index.layout_handle_by_block {
        if blk_h == index.model_space_h {
            continue;
        }
        let def_id = ids::layout_definition_id(db.object_key(lay_h));
        let mut def = ProductDefinition::new(def_id, Storage::Embedded);
        def.units.clone_from(&unit_system);
        if let Some(entry) = block_by_handle.get(&blk_h) {
            if !entry.name.is_empty() {
                def.source_name = Some(entry.name.clone());
            }
        }
        def.kind = Some(ProductDefinitionKind::Group);
        ir.model.product_definitions.push(def);
    }

    for (&blk_h, entry) in &block_by_handle {
        if index.space_blocks.contains(&blk_h) || display_only.contains(&blk_h) {
            continue;
        }
        let def_id = index
            .def_by_block
            .get(&blk_h)
            .cloned()
            .unwrap_or_else(|| ids::block_definition_id(db.object_key(blk_h)));
        let is_xref = entry.is_xref() || entry.is_xref_overlaid();
        let storage = if is_xref {
            let doc = entry
                .xref_path
                .as_deref()
                .map_or_else(ExternalDocument::default, ExternalDocument::path);
            Storage::External(doc)
        } else {
            Storage::Embedded
        };
        let mut def = ProductDefinition::new(def_id, storage);
        if !entry.name.is_empty() {
            def.source_name = Some(entry.name.clone());
        }
        def.description.clone_from(&entry.description);
        def.units.clone_from(&unit_system);
        def.kind = Some(if is_xref {
            ProductDefinitionKind::Part
        } else {
            ProductDefinitionKind::Group
        });
        ir.model.product_definitions.push(def);
    }
}

/// Inputs for [`map_blocks_and_inserts`].
#[derive(Clone, Copy)]
pub(crate) struct BlockMapInput<'a> {
    pub(crate) ctx: &'a DecodeContext<'a>,
    pub(crate) token: NativeToken,
    pub(crate) db: &'a DwgDatabase,
    pub(crate) doc_props: &'a DocumentProperties,
    pub(crate) display_only: &'a BTreeSet<u64>,
}

/// Maps block metadata, xrefs, dynamic-block links, inserts, `MINSERT`
/// arrays, and `ATTDEF`/`ATTRIB` attributes onto `ir.model.product_definitions`.
struct PendingInsert<'a> {
    rec: &'a ObjectRecord,
    ins: &'a InsertData,
    proto_entry: &'a BlockHeaderEntry,
    grid: Option<(u16, u16, f64, f64)>,
    owner_handle: u64,
    owner_def_id: ProductDefinitionId,
    proto_id: ProductDefinitionId,
}

pub(crate) fn map_blocks_and_inserts(
    input: BlockMapInput<'_>,
    targets: &mut HandleTargets,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let BlockMapInput {
        ctx,
        token,
        db,
        doc_props,
        display_only,
    } = input;
    let (_units, _unit_system, mm_per_unit, _unstated) = db.resolved_units();
    let mut dynamic_links = collect_dynamic_block_links(db);
    let mut native_records: Vec<NativeRecord> = Vec::new();

    if ir.model.product_definitions.is_empty() {
        seed_product_definitions(db, doc_props, display_only, ir);
    }

    let index = DefinitionIndex::build(db, display_only);
    let model_space_h = index.model_space_h;
    let space_blocks = &index.space_blocks;
    let mut block_by_handle: BTreeMap<u64, &BlockHeaderEntry> = BTreeMap::new();
    for &idx in &db.blocks {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::BlockHeader(entry) = &rec.payload {
            block_by_handle.insert(rec.handle, entry);
        }
    }

    let root_id = ids::root_definition_id();
    for (blk_h, def_id) in &index.def_by_block {
        targets.definitions.insert(*blk_h, def_id.clone());
    }

    let mut def_map: BTreeMap<ProductDefinitionId, ProductDefinition> = BTreeMap::new();
    let mut block_def_order: Vec<ProductDefinitionId> = Vec::new();
    let mut root_def_opt: Option<ProductDefinition> = None;
    for def in ir.model.product_definitions.drain(..) {
        if def.id == root_id {
            root_def_opt = Some(def);
        } else {
            block_def_order.push(def.id.clone());
            def_map.insert(def.id.clone(), def);
        }
    }
    let mut root_def = root_def_opt
        .unwrap_or_else(|| ProductDefinition::root(root_id.clone(), ExternalDocument::default()));
    let mut attrs_to_emit: Vec<SourceAttribute> = Vec::new();
    let mut xref_unresolved_count = 0_usize;

    for (&blk_h, entry) in &block_by_handle {
        if space_blocks.contains(&blk_h) || display_only.contains(&blk_h) {
            continue;
        }
        let key = db.object_key(blk_h);
        let def_id = targets
            .definitions
            .get(&blk_h)
            .cloned()
            .unwrap_or_else(|| ids::block_definition_id(key));
        let is_xref = entry.is_xref() || entry.is_xref_overlaid();
        let Some(def) = def_map.get_mut(&def_id) else {
            continue;
        };
        if !def.bodies.is_empty() || is_xref {
            def.kind = Some(ProductDefinitionKind::Part);
        }

        // Attach block metadata attributes.
        push_attr(
            ctx,
            &mut attrs_to_emit,
            key,
            AttributeTarget::ProductDefinition(def_id.clone()),
            "dwg.block.base_point",
            vec![AttributeValue::vector(entry.base_point)],
        )?;
        if entry.is_anonymous() {
            push_attr(
                ctx,
                &mut attrs_to_emit,
                key,
                AttributeTarget::ProductDefinition(def_id.clone()),
                "dwg.block.anonymous",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        if is_xref {
            let mode = if entry.is_xref_overlaid() {
                "overlay"
            } else {
                "attach"
            };
            let resolved = (entry.flags & 0x200) != 0;
            push_attr(
                ctx,
                &mut attrs_to_emit,
                key,
                AttributeTarget::ProductDefinition(def_id.clone()),
                "dwg.xref.mode",
                vec![Some(AttributeValue::String(mode.to_owned()))],
            )?;
            push_attr(
                ctx,
                &mut attrs_to_emit,
                key,
                AttributeTarget::ProductDefinition(def_id.clone()),
                "dwg.xref.state",
                vec![Some(AttributeValue::String(
                    if entry.is_loaded() && resolved {
                        "loaded"
                    } else {
                        "unresolved"
                    }
                    .to_owned(),
                ))],
            )?;
            if !entry.is_loaded() || !resolved {
                xref_unresolved_count = xref_unresolved_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("xref count overflow".to_owned()))?;
            }
        }
        if let Some(units) = entry.insert_units {
            push_attr(
                ctx,
                &mut attrs_to_emit,
                key,
                AttributeTarget::ProductDefinition(def_id.clone()),
                "dwg.block.insert_units",
                vec![Some(AttributeValue::Integer(i64::from(units)))],
            )?;
        }
        if let Some(explodable) = entry.explodable {
            push_attr(
                ctx,
                &mut attrs_to_emit,
                key,
                AttributeTarget::ProductDefinition(def_id.clone()),
                "dwg.block.explodable",
                vec![Some(AttributeValue::Boolean(explodable))],
            )?;
        }
        if let Some(scaling) = entry.block_scaling {
            push_attr(
                ctx,
                &mut attrs_to_emit,
                key,
                AttributeTarget::ProductDefinition(def_id.clone()),
                "dwg.block.scaling",
                vec![Some(AttributeValue::Integer(i64::from(scaling)))],
            )?;
        }
        if let Some((source_blk, flag)) = dynamic_links.remove(&blk_h) {
            let src_ref = targets
                .definitions
                .get(&source_blk)
                .map_or_else(|| format!("h{source_blk:x}"), |d| d.as_str().to_owned());
            push_attr(
                ctx,
                &mut attrs_to_emit,
                key,
                AttributeTarget::ProductDefinition(def_id.clone()),
                "dwg.dynamic_block.source",
                vec![
                    Some(AttributeValue::Reference(src_ref)),
                    Some(AttributeValue::Integer(i64::from(flag))),
                ],
            )?;
            if native_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("dynblock-rep", key) {
                    def.native_ref = Some(nid.clone());
                    native_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "kind".to_owned(),
                                NativeField::Text("dynamic_block_rep".to_owned()),
                            ),
                            (
                                "block_handle".to_owned(),
                                NativeField::Text(format!("0x{blk_h:x}")),
                            ),
                            (
                                "source_block_handle".to_owned(),
                                NativeField::Text(format!("0x{source_blk:x}")),
                            ),
                            ("flag".to_owned(), NativeField::Text(flag.to_string())),
                        ],
                    ));
                }
            }
        }

        // Attach ATTDEF attribute definitions owned by this block.
        for &child_idx in &entry.entities {
            let child = &db.objects[child_idx.index()];
            if let Some(att) = slice_payload::<AttributeEntityData>(child) {
                if att.is_definition && !att.tag.is_empty() {
                    let attr_name = format!("dwg.attdef.{}", att.tag);
                    push_attr(
                        ctx,
                        &mut attrs_to_emit,
                        child.key,
                        AttributeTarget::ProductDefinition(def_id.clone()),
                        &attr_name,
                        vec![
                            Some(AttributeValue::String(att.tag.clone())),
                            att.prompt.clone().map(AttributeValue::String),
                            Some(AttributeValue::String(att.text_value.clone())),
                            Some(AttributeValue::Boolean(!att.is_invisible())),
                            Some(AttributeValue::Integer(i64::from(att.flags))),
                        ],
                    )?;
                }
            }
        }
    }

    // Any remaining dynamic-block evaluation graphs / proxy nodes go to native records.
    let mut capped_dyn_records = 0_usize;
    for rec in &db.objects {
        if let Some(eg) = slice_payload::<EvalGraphData>(rec) {
            if native_records.len() >= MAX_NATIVE_STRUCTURE_RECORDS {
                capped_dyn_records = capped_dyn_records
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
                continue;
            }
            if let Some(nid) = super::native_identity("eval-graph", rec.key) {
                native_records.push(NativeRecord::from_identity(
                    nid,
                    [
                        (
                            "kind".to_owned(),
                            NativeField::Text("evaluation_graph".to_owned()),
                        ),
                        (
                            "owner_handle".to_owned(),
                            NativeField::Text(format!("0x{:x}", rec.common.owner().unwrap_or(0))),
                        ),
                        (
                            "nodes".to_owned(),
                            NativeField::Text(eg.node_count.to_string()),
                        ),
                        (
                            "edges".to_owned(),
                            NativeField::Text(eg.edge_count.to_string()),
                        ),
                    ],
                ));
            }
        } else if let Some(pp) = slice_payload::<PurgePreventerData>(rec) {
            if native_records.len() >= MAX_NATIVE_STRUCTURE_RECORDS {
                capped_dyn_records = capped_dyn_records
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
                continue;
            }
            if let Some(nid) = super::native_identity("dynblock-purge", rec.key) {
                native_records.push(NativeRecord::from_identity(
                    nid,
                    [
                        (
                            "kind".to_owned(),
                            NativeField::Text("dynamic_block_purge_preventer".to_owned()),
                        ),
                        ("flag".to_owned(), NativeField::Text(pp.flag.to_string())),
                        (
                            "block_handle".to_owned(),
                            NativeField::Text(format!("0x{:x}", pp.block)),
                        ),
                    ],
                ));
            }
        } else if let Some(pn) = slice_payload::<DynProxyNodeData>(rec) {
            if native_records.len() >= MAX_NATIVE_STRUCTURE_RECORDS {
                capped_dyn_records = capped_dyn_records
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
                continue;
            }
            if let Some(nid) = super::native_identity("dynblock-proxy", rec.key) {
                native_records.push(NativeRecord::from_identity(
                    nid,
                    [
                        (
                            "kind".to_owned(),
                            NativeField::Text("dynamic_block_proxy_node".to_owned()),
                        ),
                        ("major".to_owned(), NativeField::Text(pn.major.to_string())),
                        ("minor".to_owned(), NativeField::Text(pn.minor.to_string())),
                        (
                            "value_code".to_owned(),
                            NativeField::Text(pn.value_code.to_string()),
                        ),
                    ],
                ));
            }
        }
    }

    // Pre-index direct owned non-definition ATTRIBs once so pre-R2004 inserts
    // avoid scanning all database objects per INSERT.
    let mut attribs_by_owner: std::collections::HashMap<u64, Vec<u64>> =
        std::collections::HashMap::new();
    for rec in &db.objects {
        if let Some(oh) = rec.common.owner() {
            if let Some(att) = slice_payload::<AttributeEntityData>(rec) {
                if !att.is_definition {
                    attribs_by_owner.entry(oh).or_default().push(rec.handle);
                }
            }
        }
    }

    // First collect candidate INSERT/MINSERT edges so cycle detection runs in
    // one O(V + E) DFS pass rather than per-edge DFS.
    let mut pending_inserts: Vec<PendingInsert<'_>> = Vec::new();
    let mut occurrences: Vec<Occurrence> = Vec::new();
    let mut minsert_caps = 0_usize;
    let mut unresolved_inserts = 0_usize;

    for rec in &db.objects {
        let (ins, grid): (&InsertData, Option<(u16, u16, f64, f64)>) =
            if let Some(single) = slice_payload::<InsertData>(rec) {
                (single, None)
            } else if let Some(arr) = slice_payload::<MinsertData>(rec) {
                (
                    &arr.insert,
                    Some((arr.num_rows, arr.num_cols, arr.row_spacing, arr.col_spacing)),
                )
            } else {
                continue;
            };

        let Some(proto_entry) = block_by_handle.get(&ins.block_header) else {
            unresolved_inserts = unresolved_inserts
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("insert count overflow".to_owned()))?;
            continue;
        };
        if space_blocks.contains(&ins.block_header) {
            continue;
        }
        let Some(proto_id) = targets.definitions.get(&ins.block_header).cloned() else {
            continue;
        };

        // Determine owning definition (model space -> root, paper-space layout -> layout def,
        // regular block -> block def; skip display-only *D/*T blocks).
        let owner_handle = rec.common.owner().unwrap_or(0);
        if display_only.contains(&owner_handle) || display_only.contains(&ins.block_header) {
            continue;
        }
        let owner_def_id = if owner_handle == 0 || owner_handle == model_space_h {
            root_id.clone()
        } else if let Some(id) = targets.definitions.get(&owner_handle) {
            id.clone()
        } else if space_blocks.contains(&owner_handle) {
            continue;
        } else {
            root_id.clone()
        };

        pending_inserts.push(PendingInsert {
            rec,
            ins,
            proto_entry,
            grid,
            owner_handle,
            owner_def_id,
            proto_id,
        });
    }

    let edge_pairs: Vec<(ProductDefinitionId, ProductDefinitionId)> = pending_inserts
        .iter()
        .map(|p| (p.owner_def_id.clone(), p.proto_id.clone()))
        .collect();
    let cyclic_edges = find_cycle_edges(&edge_pairs);
    let mut cycle_skips = 0_usize;

    for (edge_idx, pending) in pending_inserts.into_iter().enumerate() {
        if cyclic_edges.contains(&edge_idx) {
            cycle_skips = cycle_skips
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("cycle count overflow".to_owned()))?;
            continue;
        }
        let PendingInsert {
            rec,
            ins,
            proto_entry,
            grid,
            owner_handle,
            owner_def_id,
            proto_id,
        } = pending;

        let (rows, cols, row_sp, col_sp) = match grid {
            Some((r, c, rs, cs)) => (r.max(1), c.max(1), rs, cs),
            None => (1, 1, 0.0, 0.0),
        };
        let emit_cells = match usize::from(rows).checked_mul(usize::from(cols)) {
            Some(total) if total <= MAX_MINSERT_CELLS => total,
            _ => {
                minsert_caps = minsert_caps.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("minsert cap count overflow".to_owned())
                })?;
                MAX_MINSERT_CELLS
            }
        };

        let owner_key = if owner_handle != 0 {
            db.object_key(owner_handle)
        } else if model_space_h != 0 {
            db.object_key(model_space_h)
        } else {
            ObjectKey::Handle(0)
        };
        let mut emitted = 0_usize;
        let mut cell_occ_ids = Vec::new();
        for row in 0..rows {
            if emitted >= emit_cells {
                break;
            }
            for col in 0..cols {
                if emitted >= emit_cells {
                    break;
                }
                let occ_id = if grid.is_some() {
                    ids::minsert_occurrence_id(owner_key, rec.key, row, col)
                } else {
                    ids::occurrence_id(owner_key, rec.key)
                };
                let cell_off = [f64::from(col) * col_sp, f64::from(row) * row_sp];
                let xform = build_insert_transform(
                    ins.ins_pt,
                    proto_entry.base_point,
                    ins.scale,
                    ins.rotation,
                    ins.extrusion,
                    cell_off,
                    mm_per_unit,
                );
                ctx.charge_entities(1, "dwg occurrence")?;
                let mut occ = Occurrence::new(occ_id.clone(), proto_id.clone(), xform);
                if !proto_entry.name.is_empty() {
                    occ.name = Some(proto_entry.name.clone());
                }
                if let crate::record::CommonData::Entity(ent) = &rec.common {
                    if ent.invisible != 0 {
                        occ.visible = Some(false);
                    }
                }

                // Attach ATTRIB values on the first (or sole) occurrence.
                if emitted == 0 {
                    attach_insert_attribs(
                        ctx,
                        db,
                        rec.handle,
                        ins,
                        &attribs_by_owner,
                        &occ_id,
                        &mut attrs_to_emit,
                    )?;
                    if grid.is_some() {
                        push_attr(
                            ctx,
                            &mut attrs_to_emit,
                            rec.key,
                            AttributeTarget::Occurrence(occ_id.clone()),
                            "dwg.minsert.grid",
                            vec![
                                Some(AttributeValue::Integer(i64::from(rows))),
                                Some(AttributeValue::Integer(i64::from(cols))),
                                AttributeValue::float(row_sp),
                                AttributeValue::float(col_sp),
                            ],
                        )?;
                    }
                }

                if owner_def_id == root_id {
                    root_def.occurrences.push(occ_id.clone());
                } else if let Some(owner_def) = def_map.get_mut(&owner_def_id) {
                    owner_def.occurrences.push(occ_id.clone());
                }
                cell_occ_ids.push(occ_id);
                occurrences.push(occ);
                emitted = emitted.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("minsert emitted counter overflow".to_owned())
                })?;
            }
        }
        targets.occurrences.insert(rec.handle, cell_occ_ids);
    }

    // Refine definition kinds now that all occurrences are attached.
    root_def.kind = Some(
        if !root_def.occurrences.is_empty() || root_def.bodies.is_empty() {
            ProductDefinitionKind::Assembly
        } else {
            ProductDefinitionKind::Part
        },
    );
    for def in def_map.values_mut() {
        if !matches!(def.storage, Storage::External(_)) {
            def.kind = Some(if !def.bodies.is_empty() {
                ProductDefinitionKind::Part
            } else if !def.occurrences.is_empty() {
                ProductDefinitionKind::Assembly
            } else {
                ProductDefinitionKind::Group
            });
        }
    }

    // Emit root + reusable definitions and occurrences unconditionally so
    // document-level attributes, views, layers, or native records always have
    // a valid root definition.
    ir.model.product_definitions.push(root_def);
    for def_id in block_def_order {
        if let Some(def) = def_map.remove(&def_id) {
            ir.model.product_definitions.push(def);
        }
    }
    ir.model.occurrences.extend(occurrences);
    ir.model.attributes.extend(attrs_to_emit);

    if !native_records.is_empty() {
        charge_native_records(ctx, &native_records, "dwg dynamic block records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("dynamic_blocks", native_records)
            .map_err(|e| {
                CodecError::Malformed(format!("failed to store dynamic block records: {e}"))
            })?;
    }

    if xref_unresolved_count > 0 {
        losses.push(DwgLossCode::XrefUnresolved.note(format!(
            "{xref_unresolved_count} external reference block(s) are external or unresolved"
        )));
    }
    if cycle_skips > 0 {
        losses.push(DwgLossCode::BlockCycle.note(format!(
            "{cycle_skips} block insert edge(s) were skipped to break recursive block cycles"
        )));
    }
    if minsert_caps > 0 {
        losses.push(DwgLossCode::BodyScanCapped.note(format!(
            "{minsert_caps} MINSERT array(s) exceeded MAX_MINSERT_CELLS ({MAX_MINSERT_CELLS}) and were truncated"
        )));
    }
    if capped_dyn_records > 0 {
        losses.push(DwgLossCode::BodyScanCapped.note(format!(
            "{capped_dyn_records} dynamic-block native record(s) exceeded MAX_NATIVE_STRUCTURE_RECORDS ({MAX_NATIVE_STRUCTURE_RECORDS})"
        )));
    }
    if unresolved_inserts > 0 {
        losses.push(DwgLossCode::HandleDangling.note(format!(
            "{unresolved_inserts} INSERT/MINSERT entity reference(s) point to missing block headers"
        )));
    }
    Ok(())
}

fn collect_dynamic_block_links(db: &DwgDatabase) -> BTreeMap<u64, (u64, u16)> {
    let mut out = BTreeMap::new();
    for rec in &db.objects {
        let Some(rep) = slice_payload::<BlockRepData>(rec) else {
            continue;
        };
        if rep.source_block == 0 {
            continue;
        }
        // Walk owner chain upward to find the anonymous BLOCK_HEADER owning this xdic record.
        let mut cur = rec.common.owner();
        let mut steps = 0_usize;
        while let Some(oh) = cur {
            if steps >= 16 || oh == 0 {
                break;
            }
            let Some(next_steps) = steps.checked_add(1) else {
                break;
            };
            steps = next_steps;
            let Some(parent) = db.resolve_handle(oh) else {
                break;
            };
            if matches!(parent.payload, ObjectPayload::BlockHeader(_)) {
                out.insert(parent.handle, (rep.source_block, rep.flag));
                break;
            }
            cur = parent.common.owner();
        }
    }
    out
}

fn attach_insert_attribs(
    ctx: &DecodeContext<'_>,
    db: &DwgDatabase,
    insert_handle: u64,
    ins: &InsertData,
    attribs_by_owner: &std::collections::HashMap<u64, Vec<u64>>,
    occ_id: &OccurrenceId,
    attrs_out: &mut Vec<SourceAttribute>,
) -> Result<(), CodecError> {
    let mut handles: Vec<u64> = ins.attribs.clone();
    if handles.is_empty() && ins.has_attribs {
        // Pre-R2004 inserts store only first/last links; look up pre-indexed
        // direct owned ATTRIBs in O(attribs) time.
        if let Some(owned) = attribs_by_owner.get(&insert_handle) {
            handles.extend_from_slice(owned);
        }
    }
    if handles.is_empty() {
        if let Some(first) = ins.first_attrib {
            if first != 0 {
                handles.push(first);
                if let Some(last) = ins.last_attrib {
                    if last != 0 && last != first {
                        handles.push(last);
                    }
                }
            }
        }
    }
    for h in handles {
        let Some(rec) = db.resolve_handle(h) else {
            continue;
        };
        let Some(att) = slice_payload::<AttributeEntityData>(rec) else {
            continue;
        };
        if att.is_definition || att.tag.is_empty() {
            continue;
        }
        let attr_name = format!("dwg.attrib.{}", att.tag);
        push_attr(
            ctx,
            attrs_out,
            rec.key,
            AttributeTarget::Occurrence(occ_id.clone()),
            &attr_name,
            vec![
                Some(AttributeValue::String(att.tag.clone())),
                Some(AttributeValue::String(att.text_value.clone())),
                Some(AttributeValue::Boolean(!att.is_invisible())),
                Some(AttributeValue::Integer(i64::from(att.flags))),
            ],
        )?;
    }
    Ok(())
}

/// Identifies back-edges (including self-loops) in one iterative O(V + E)
/// three-color DFS pass so block insertion never runs quadratic cycle checks.
fn find_cycle_edges(edges: &[(ProductDefinitionId, ProductDefinitionId)]) -> BTreeSet<usize> {
    let mut adj: std::collections::HashMap<
        &ProductDefinitionId,
        Vec<(usize, &ProductDefinitionId)>,
    > = std::collections::HashMap::new();
    let mut skip = BTreeSet::new();
    for (idx, (owner, proto)) in edges.iter().enumerate() {
        if owner == proto {
            skip.insert(idx);
            continue;
        }
        adj.entry(owner).or_default().push((idx, proto));
    }

    // 0 = unvisited, 1 = on active stack, 2 = completely explored.
    let mut color: std::collections::HashMap<&ProductDefinitionId, u8> =
        std::collections::HashMap::with_capacity(adj.len());
    let mut stack: Vec<(&ProductDefinitionId, usize)> = Vec::new();
    for (start, _) in edges {
        if color.contains_key(start) {
            continue;
        }
        color.insert(start, 1);
        stack.push((start, 0));
        while let Some((node, next_i)) = stack.last_mut() {
            let Some(children) = adj.get(*node) else {
                color.insert(*node, 2);
                stack.pop();
                continue;
            };
            if *next_i >= children.len() {
                color.insert(*node, 2);
                stack.pop();
                continue;
            }
            let (edge_idx, child) = children[*next_i];
            let Some(advanced) = next_i.checked_add(1) else {
                break;
            };
            *next_i = advanced;
            match color.get(child).copied().unwrap_or(0) {
                1 => {
                    skip.insert(edge_idx);
                }
                0 => {
                    color.insert(child, 1);
                    stack.push((child, 0));
                }
                _ => {}
            }
        }
    }
    skip
}

pub(crate) fn push_attr(
    ctx: &DecodeContext<'_>,
    out: &mut Vec<SourceAttribute>,
    owner_key: ObjectKey,
    target: AttributeTarget,
    name: &str,
    values: Vec<Option<AttributeValue>>,
) -> Result<(), CodecError> {
    ctx.charge_entities(1, "dwg structure attribute")?;
    let id = ids::attribute_id("struct", owner_key, name);
    let mut attr = SourceAttribute::new(id, InstanceTarget::new(target), name.to_owned());
    attr.values = values;
    out.push(attr);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::build_insert_transform;
    use cadmpeg_ir::math::Point3;

    #[test]
    fn insert_transform_handles_base_scale_mirror_rotation_and_extrusion() {
        let xf = build_insert_transform(
            [10.0, 20.0, 0.0],
            [1.0, 2.0, 0.0],
            [-2.0, 3.0, 1.0],
            core::f64::consts::FRAC_PI_2,
            [0.0, 0.0, 1.0],
            [5.0, 4.0],
            25.4,
        )
        .expect("finite affine transform");
        // Local (1, 2, 0) in drawing units equals base_point (mm coordinates).
        let p = xf
            .apply_point(Point3::new(1.0 * 25.4, 2.0 * 25.4, 0.0))
            .expect("point");
        assert!((p.x - (10.0 - 4.0) * 25.4).abs() < 1e-6);
        assert!((p.y - (20.0 + 5.0) * 25.4).abs() < 1e-6);
        assert!(p.z.abs() < 1e-6);

        // Local (2, 2, 0) in drawing units moves +1 in * 25.4 mm -> scaled -2 -> rotated +90 deg -> (0, -2, 0) * 25.4.
        let q = xf
            .apply_point(Point3::new(2.0 * 25.4, 2.0 * 25.4, 0.0))
            .expect("point");
        assert!((q.x - p.x).abs() < 1e-6);
        assert!((q.y - (p.y - 2.0 * 25.4)).abs() < 1e-6);
    }

    #[test]
    fn find_cycle_edges_breaks_long_chain_back_edge_and_self_loop() {
        let mut edges = Vec::new();
        for i in 0..200_u64 {
            edges.push((
                crate::ids::block_definition_id(crate::ids::ObjectKey::Handle(i + 1)),
                crate::ids::block_definition_id(crate::ids::ObjectKey::Handle(i + 2)),
            ));
        }
        edges.push((
            crate::ids::block_definition_id(crate::ids::ObjectKey::Handle(201)),
            crate::ids::block_definition_id(crate::ids::ObjectKey::Handle(1)),
        ));
        edges.push((
            crate::ids::block_definition_id(crate::ids::ObjectKey::Handle(5)),
            crate::ids::block_definition_id(crate::ids::ObjectKey::Handle(5)),
        ));
        let skips = super::find_cycle_edges(&edges);
        assert_eq!(skips.len(), 2);
        assert!(skips.contains(&200));
        assert!(skips.contains(&201));
    }
}
