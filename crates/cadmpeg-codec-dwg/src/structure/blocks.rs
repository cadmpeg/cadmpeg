// SPDX-License-Identifier: Apache-2.0
//! Block definitions, inserts, arrays of inserts (`MINSERT`), attributes
//! (`ATTDEF`/`ATTRIB`), dynamic-block links, and external references.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::{NativeField, NativeRecord, NativeToken};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use crate::bits::BitError;
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{BlockHeaderEntry, DwgDatabase, ObjectPayload, BLOCK_FLAG_LOADED};
use crate::record::RecordStreams;
use crate::space::{arbitrary_axis_frame, ocs_to_wcs};

use super::{
    charge_native_records, is_space_block_name, read_common_table_flags, slice_payload,
    DocumentProperties, HandleTargets, MAX_MINSERT_CELLS, MAX_NATIVE_STRUCTURE_RECORDS,
    MAX_STRUCTURE_ITEMS,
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
        let count = crate::bits::BitReader::count_u32(rec.data.read_bl()?);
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
        let psz = crate::bits::BitReader::count_u32(rec.data.read_bl()?);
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
    if rec.version.is_at_least_r2004() {
        for _ in 0..num_owned {
            let _owned = rec.read_handle()?;
        }
    } else if !is_xref && !is_xref_overlaid {
        let _first_entity = rec.read_handle()?;
        let _last_entity = rec.read_handle()?;
    }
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
        let count = crate::bits::BitReader::count_u32(rec.data.read_bl()?);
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
        let count = crate::bits::BitReader::count_u32(rec.data.read_bl()?);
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
            // R2018+ multi-line ATTDEF/ATTRIB embeds an annotative prefix
            // (2 B flags + 3 BS counts + 29-bit header) before an MTEXT body.
            let _b0 = rec.data.read_b()?;
            let _b1 = rec.data.read_b()?;
            let _u1 = rec.data.read_bs()?;
            let _u2 = rec.data.read_bs()?;
            let _u3 = rec.data.read_bs()?;
            rec.data.skip_bits(29)?;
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
    let node_count = crate::bits::BitReader::count_u32(rec.data.read_bl()?);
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
        crate::bits::BitReader::count_u32(rec.data.read_bl()?).min(MAX_EVAL_GRAPH_ITEMS)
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

/// Inputs for [`map_blocks_and_inserts`].
#[derive(Clone, Copy)]
pub(crate) struct BlockMapInput<'a> {
    pub(crate) ctx: &'a DecodeContext<'a>,
    pub(crate) token: NativeToken,
    pub(crate) db: &'a DwgDatabase,
    pub(crate) doc_props: &'a DocumentProperties,
    pub(crate) display_only: &'a BTreeSet<u64>,
}

/// Maps block definitions, xrefs, dynamic-block links, inserts, `MINSERT`
/// arrays, and `ATTDEF`/`ATTRIB` attributes into `ir.model`.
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
    let (_units, unit_system, mm_per_unit, _unstated) = db.resolved_units();
    let mut dynamic_links = collect_dynamic_block_links(db);
    let mut native_records: Vec<NativeRecord> = Vec::new();

    // Index block headers and classify model space, paper-space layouts, and reusable blocks.
    let model_space_h = db.header.block_record_mspace.unwrap_or(0);
    let paper_space_h = db.header.block_record_pspace.unwrap_or(0);
    let mut block_by_handle: BTreeMap<u64, &BlockHeaderEntry> = BTreeMap::new();
    let mut space_blocks: BTreeSet<u64> = BTreeSet::new();
    let mut layout_handle_by_block: BTreeMap<u64, u64> = BTreeMap::new();
    if model_space_h != 0 {
        space_blocks.insert(model_space_h);
    }
    if paper_space_h != 0 {
        space_blocks.insert(paper_space_h);
    }
    for &idx in &db.layouts {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::Layout(lay) = &rec.payload {
            if !lay.name.eq_ignore_ascii_case("MODEL") {
                if let Some(bh) = lay.block_header_handle.filter(|&h| h != 0) {
                    layout_handle_by_block.insert(bh, rec.handle);
                    space_blocks.insert(bh);
                }
            }
        }
    }
    for &idx in &db.blocks {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::BlockHeader(entry) = &rec.payload {
            block_by_handle.insert(rec.handle, entry);
            if is_space_block_name(&entry.name) {
                space_blocks.insert(rec.handle);
                if entry
                    .name
                    .get(..12)
                    .is_some_and(|p| p.eq_ignore_ascii_case("*PAPER_SPACE"))
                {
                    if let Some(lh) = entry.layout_handle.filter(|&h| h != 0) {
                        layout_handle_by_block.entry(rec.handle).or_insert(lh);
                    }
                }
            }
        }
    }

    // Also inspect bodies to assign each body to model space, its paper-space
    // layout definition, or its owning reusable block definition.
    let mut body_owner_def: BTreeMap<u64, Vec<BodyId>> = BTreeMap::new();
    let mut root_bodies: Vec<BodyId> = Vec::new();
    let mut assigned_bodies: BTreeSet<BodyId> = BTreeSet::new();
    for (&bh, bodies) in &targets.bodies {
        let owner_blk = db
            .resolve_handle(bh)
            .and_then(|rec| rec.common.owner())
            .filter(|&oh| {
                oh != 0
                    && oh != model_space_h
                    && !display_only.contains(&oh)
                    && (layout_handle_by_block.contains_key(&oh)
                        || (!space_blocks.contains(&oh) && block_by_handle.contains_key(&oh)))
            });
        for bid in bodies {
            if !assigned_bodies.insert(bid.clone()) {
                continue;
            }
            if let Some(blk_h) = owner_blk {
                body_owner_def.entry(blk_h).or_default().push(bid.clone());
            } else {
                root_bodies.push(bid.clone());
            }
        }
    }

    // Build root ProductDefinition (`*Model_Space`).
    let root_id = ids::root_definition_id();
    let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    root_def.units.clone_from(&unit_system);
    root_def.title.clone_from(&doc_props.title);
    for (k, v) in &doc_props.custom_properties {
        if let Some(key) = NonBlankString::new(format!("dwg.custom.{k}")) {
            root_def.bom_properties.insert(key, v.clone());
        }
    }
    root_def.bodies = root_bodies;
    if model_space_h != 0 {
        targets.definitions.insert(model_space_h, root_id.clone());
    }

    // Pre-assign ProductDefinitionIds for paper-space layouts and non-space blocks
    // (skipping display-only *D/*T blocks).
    for (&blk_h, &lay_h) in &layout_handle_by_block {
        if blk_h != model_space_h {
            targets
                .definitions
                .insert(blk_h, ids::layout_definition_id(db.object_key(lay_h)));
        }
    }
    for &blk_h in block_by_handle.keys() {
        if !space_blocks.contains(&blk_h) && !display_only.contains(&blk_h) {
            targets
                .definitions
                .insert(blk_h, ids::block_definition_id(db.object_key(blk_h)));
        }
    }

    // Build reusable ProductDefinitions for paper-space layouts and non-space blocks.
    let mut def_map: BTreeMap<ProductDefinitionId, ProductDefinition> = BTreeMap::new();
    let mut block_def_order: Vec<ProductDefinitionId> = Vec::new();
    let mut attrs_to_emit: Vec<SourceAttribute> = Vec::new();
    let mut xref_unresolved_count = 0_usize;

    for (&blk_h, &lay_h) in &layout_handle_by_block {
        if blk_h == model_space_h {
            continue;
        }
        let def_id = ids::layout_definition_id(db.object_key(lay_h));
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.units.clone_from(&unit_system);
        if let Some(entry) = block_by_handle.get(&blk_h) {
            if !entry.name.is_empty() {
                def.source_name = Some(entry.name.clone());
            }
        }
        def.bodies = body_owner_def.remove(&blk_h).unwrap_or_default();
        def.kind = Some(ProductDefinitionKind::Group);
        block_def_order.push(def_id.clone());
        def_map.insert(def_id, def);
    }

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
        let storage = if is_xref {
            let doc = entry
                .xref_path
                .as_deref()
                .map_or_else(ExternalDocument::default, ExternalDocument::path);
            Storage::External(doc)
        } else {
            Storage::Embedded
        };
        let mut def = ProductDefinition::new(def_id.clone(), storage);
        if !entry.name.is_empty() {
            def.source_name = Some(entry.name.clone());
        }
        def.description.clone_from(&entry.description);
        let owned_bodies = body_owner_def.remove(&blk_h).unwrap_or_default();
        let has_solids = !owned_bodies.is_empty();
        def.kind = Some(if is_xref || has_solids {
            ProductDefinitionKind::Part
        } else {
            ProductDefinitionKind::Group
        });
        def.bodies = owned_bodies;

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

        block_def_order.push(def_id.clone());
        def_map.insert(def_id, def);
    }

    // Any remaining dynamic-block evaluation graphs / proxy nodes go to native records.
    for rec in &db.objects {
        if native_records.len() >= MAX_NATIVE_STRUCTURE_RECORDS {
            break;
        }
        if let Some(eg) = slice_payload::<EvalGraphData>(rec) {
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

    // Collect INSERT and MINSERT entities and emit Occurrences with cycle checking.
    let mut adj: BTreeMap<ProductDefinitionId, BTreeSet<ProductDefinitionId>> = BTreeMap::new();
    let mut occurrences: Vec<Occurrence> = Vec::new();
    let mut cycle_skips = 0_usize;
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

        if would_create_cycle(&adj, &owner_def_id, &proto_id) {
            cycle_skips = cycle_skips
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("cycle count overflow".to_owned()))?;
            continue;
        }
        adj.entry(owner_def_id.clone())
            .or_default()
            .insert(proto_id.clone());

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
                    attach_insert_attribs(ctx, db, rec.handle, ins, &occ_id, &mut attrs_to_emit)?;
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

    // Reassign any remaining body from `ir.geometry.bodies` if it was missed by handle index.
    let listed: BTreeSet<&BodyId> = root_def
        .bodies
        .iter()
        .chain(def_map.values().flat_map(|d| d.bodies.iter()))
        .collect();
    let missing_bodies: Vec<BodyId> = ir
        .geometry
        .bodies
        .iter()
        .map(|b| &b.id)
        .filter(|id| !listed.contains(id))
        .cloned()
        .collect();
    root_def.bodies.extend(missing_bodies);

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
    occ_id: &OccurrenceId,
    attrs_out: &mut Vec<SourceAttribute>,
) -> Result<(), CodecError> {
    let mut handles: Vec<u64> = ins.attribs.clone();
    if handles.is_empty() && ins.has_attribs {
        // Pre-R2004 inserts store only first/last links; scan direct owned ATTRIBs
        // first so inserts with three or more attributes keep every value.
        for rec in &db.objects {
            if rec.common.owner() == Some(insert_handle) {
                if let Some(att) = slice_payload::<AttributeEntityData>(rec) {
                    if !att.is_definition {
                        handles.push(rec.handle);
                    }
                }
            }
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

fn would_create_cycle(
    adj: &BTreeMap<ProductDefinitionId, BTreeSet<ProductDefinitionId>>,
    owner: &ProductDefinitionId,
    proto: &ProductDefinitionId,
) -> bool {
    if owner == proto {
        return true;
    }
    let mut stack = vec![proto];
    let mut visited = BTreeSet::new();
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur) {
            continue;
        }
        if cur == owner {
            return true;
        }
        if let Some(children) = adj.get(cur) {
            stack.extend(children.iter());
        }
    }
    false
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
}
