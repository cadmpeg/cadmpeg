// SPDX-License-Identifier: Apache-2.0
//! Drawing structure decoding and neutral CADIR mapping for `AutoCAD` `.dwg`.
//!
//! Covers block definitions, inserts, arrays of inserts, attributes, dynamic
//! block links, external references, layers, viewport layer overrides, groups,
//! layer states and filters, layouts, paper-space viewports, named views and
//! coordinate systems, geographic data, header variables, document properties,
//! dictionaries, extension dictionaries, `XRECORD` payloads, `EED`, and
//! reactors.

pub(crate) mod blocks;
pub(crate) mod layers;
pub(crate) mod layouts;
pub(crate) mod metadata_objs;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::bits::{BitError, BitReader, DwgColor};
use crate::model::{DwgDatabase, ObjectRecord};

/// Minimum vector norm treated as non-degenerate when building frames or views.
pub(crate) const MIN_AXIS_NORM: f64 = 1.0e-12;

/// Maximum count admitted when reading variable-length arrays inside a
/// structure record.
// resource-cap: MAX_STRUCTURE_ITEMS = 2
pub(crate) const MAX_STRUCTURE_ITEMS: usize = 262_144;

/// Maximum byte length admitted for a retained `XRECORD` payload or resbuf
/// scan.
// resource-cap: MAX_RESBUF_BYTES = 2
pub(crate) const MAX_RESBUF_BYTES: usize = 16 * 1024 * 1024;

/// Maximum number of `MINSERT` grid cells expanded into neutral occurrences.
// resource-cap: MAX_MINSERT_CELLS = 2
pub(crate) const MAX_MINSERT_CELLS: usize = 4_096;

/// Maximum entries emitted as structured native records per document category.
// resource-cap: MAX_NATIVE_STRUCTURE_RECORDS = 4
pub(crate) const MAX_NATIVE_STRUCTURE_RECORDS: usize = 65_536;

/// Common header fields shared by all R13+ symbol table records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CommonTableFlags {
    pub(crate) name: String,
    pub(crate) is_xref_ref: bool,
    pub(crate) is_xref_resolved: u16,
    pub(crate) is_xref_dep: bool,
    pub(crate) xref_handle: u64,
}

impl CommonTableFlags {
    /// Combines flags into the DXF group-70 bitmask representation.
    pub(crate) const fn dxf_flags(&self) -> u16 {
        let mut flags = 0_u16;
        if self.is_xref_dep {
            flags |= 0x10;
        }
        if self.is_xref_resolved == 256 {
            flags |= 0x20;
        }
        if self.is_xref_ref {
            flags |= 0x40;
        }
        flags
    }
}

/// Reads `COMMON_TABLE_FLAGS` with the verified R13..R2004 vs R2007+ split.
///
/// - `AC1012..AC1018` (`<= R2004`): `name: T`, `is_xref_ref: B`,
///   `is_xref_resolved: BS`, `is_xref_dep: B`.
/// - `AC1021..AC1032` (`>= R2007`): `name: T`, `is_xref_resolved: BS`
///   (`256` implies `is_xref_dep`).
/// - All R13+ versions store an `xref` handle (code 5) in the handle stream.
pub(crate) fn read_common_table_flags(
    rec: &mut crate::record::RecordStreams<'_>,
) -> Result<CommonTableFlags, BitError> {
    let name = rec.read_string()?;
    let (is_xref_ref, is_xref_resolved, is_xref_dep) = if rec.version.is_at_least_r2007() {
        let resolved = rec.data.read_bs()?;
        (resolved != 0, resolved, resolved == 256)
    } else {
        let xref_ref = rec.data.read_b()?;
        let resolved = rec.data.read_bs()?;
        let xref_dep = rec.data.read_b()?;
        (xref_ref, resolved, xref_dep)
    };
    let xref_handle = rec.read_handle()?;
    Ok(CommonTableFlags {
        name,
        is_xref_ref,
        is_xref_resolved,
        is_xref_dep,
        xref_handle,
    })
}

/// Reads a `BD` double whose compact code `1` represents `default` and `2`
/// represents `0.0` (used by `2BD_1` / `3BD_1` fields).
pub(crate) fn read_bd_default(reader: &mut BitReader<'_>, default: f64) -> Result<f64, BitError> {
    match reader.read_bb()? {
        0 => reader.read_rd(),
        1 => Ok(default),
        2 => Ok(0.0),
        _ => Err(BitError::InvalidCode),
    }
}

/// Reads a pair of `BD` doubles defaulting to `1.0` (`2BD_1`).
pub(crate) fn read_2bd_1(reader: &mut BitReader<'_>) -> Result<[f64; 2], BitError> {
    Ok([read_bd_default(reader, 1.0)?, read_bd_default(reader, 1.0)?])
}

/// Reads a triple of `BD` doubles defaulting to `1.0` (`3BD_1`).
pub(crate) fn read_3bd_1(reader: &mut BitReader<'_>) -> Result<[f64; 3], BitError> {
    Ok([
        read_bd_default(reader, 1.0)?,
        read_bd_default(reader, 1.0)?,
        read_bd_default(reader, 1.0)?,
    ])
}

/// Reads a `CMC` color using the record's string stream when present (R2007+).
pub(crate) fn read_cmc_from_record(
    rec: &mut crate::record::RecordStreams<'_>,
) -> Result<DwgColor, BitError> {
    let index = rec.data.read_bs()?;
    let mut color = DwgColor {
        index,
        ..DwgColor::default()
    };
    if rec.version.is_at_least_r2004() {
        color.rgb = rec.data.read_bl()?;
        color.flag = rec.data.read_rc()?;
        if (color.flag & 0x01) != 0 {
            color.name = Some(rec.read_string()?);
        }
        if (color.flag & 0x02) != 0 {
            color.book_name = Some(rec.read_string()?);
        }
    }
    Ok(color)
}

/// Decodes a `DwgColor` into `(aci_index, optional_rgb)` handling both
/// R13..R2000 `color.index` and R2004+ method-tagged `color.rgb` (`0xC2` true
/// RGB, `0xC3` ACI in low byte).
pub(crate) fn decode_color_fields(color: &DwgColor) -> (Option<i16>, Option<[u8; 3]>) {
    let method = (color.rgb >> 24) & 0xFF;
    match method {
        0xC2 => {
            let r = u8::try_from((color.rgb >> 16) & 0xFF).unwrap_or(0);
            let g = u8::try_from((color.rgb >> 8) & 0xFF).unwrap_or(0);
            let b = u8::try_from(color.rgb & 0xFF).unwrap_or(0);
            (None, Some([r, g, b]))
        }
        0xC3 => {
            let aci = i16::try_from(color.rgb & 0xFF).unwrap_or(7);
            (Some(aci), None)
        }
        _ => {
            let signed = if color.index >= 0x8000 {
                i16::try_from(i32::from(color.index) - 65_536).unwrap_or(0)
            } else {
                i16::try_from(color.index).unwrap_or(0)
            };
            (Some(signed), None)
        }
    }
}

/// Maps an optional handle from `ir`'s already-emitted neutral entities to an
/// [`ObjectId`] target for layer membership or attribute attachment.
#[derive(Debug, Default)]
pub(crate) struct HandleTargets {
    /// Maps a source object handle to the neutral body IDs emitted for it.
    pub(crate) bodies: BTreeMap<u64, Vec<cadmpeg_ir::ids::BodyId>>,
    /// Maps a source object handle to the neutral occurrence IDs emitted for it.
    pub(crate) occurrences: BTreeMap<u64, Vec<cadmpeg_ir::ids::OccurrenceId>>,
    /// Maps a source block/layout handle to its neutral product definition ID.
    pub(crate) definitions: BTreeMap<u64, cadmpeg_ir::ids::ProductDefinitionId>,
    /// Maps a source drawing handle (layout or viewport) to its drawing ID.
    pub(crate) drawings: BTreeMap<u64, cadmpeg_ir::ids::DrawingId>,
    /// Maps a source layer handle to its neutral presentation layer ID.
    pub(crate) layers: BTreeMap<u64, cadmpeg_ir::ids::LayerId>,
    /// Maps a source handle to any emitted neutral PMI ID.
    pub(crate) pmi: BTreeMap<u64, cadmpeg_ir::ids::PmiId>,
    /// Maps a source handle to any emitted neutral tessellation ID.
    pub(crate) tessellations: BTreeMap<u64, cadmpeg_ir::ids::TessellationId>,
    /// Maps a source handle to any emitted neutral saved view ID.
    pub(crate) saved_views: BTreeMap<u64, cadmpeg_ir::ids::SavedViewId>,
}

/// Extra summary/custom document properties passed from `metadata.rs` into
/// structure mapping.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DocumentProperties {
    pub(crate) title: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) last_saved_by: Option<String>,
    pub(crate) revision_number: Option<String>,
    pub(crate) hyperlink_base: Option<String>,
    pub(crate) custom_properties: Vec<(String, String)>,
}

/// Maps all `structure`-owned objects in `db` into `ir` and `ir.native["dwg"]`.
pub(crate) fn map_database_structure(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    db: &DwgDatabase,
    doc_props: &DocumentProperties,
    display_only: &std::collections::BTreeSet<u64>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut targets = HandleTargets::default();
    index_existing_ir_targets(db, ir, &mut targets);

    blocks::map_blocks_and_inserts(
        blocks::BlockMapInput {
            ctx,
            token,
            db,
            doc_props,
            display_only,
        },
        &mut targets,
        ir,
        losses,
    )?;
    layouts::map_layouts_views_and_geo(ctx, token, db, &mut targets, ir, losses)?;
    layers::map_layers_groups_and_filters(ctx, token, db, &mut targets, ir, losses)?;
    metadata_objs::map_header_dicts_and_extras(ctx, token, db, doc_props, &targets, ir, losses)?;
    sort_neutral_arenas(ir);
    Ok(())
}

/// Ensures every CADIR arena populated by `structure` is strictly sorted by
/// identity, as required by neutral validation.
fn sort_neutral_arenas(ir: &mut CadIr) {
    ir.model
        .product_definitions
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.product_definitions.dedup_by(|a, b| a.id == b.id);
    ir.model
        .occurrences
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.occurrences.dedup_by(|a, b| a.id == b.id);
    ir.model
        .presentation_layers
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.presentation_layers.dedup_by(|a, b| a.id == b.id);
    ir.model
        .drawings
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.drawings.dedup_by(|a, b| a.id == b.id);
    ir.model
        .saved_views
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.saved_views.dedup_by(|a, b| a.id == b.id);
    ir.model
        .attributes
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    // Disambiguate colliding attribute identities (e.g. repeated EED app chunks
    // on the same object) so no attribute is dropped and order stays strict.
    let mut prev_id: Option<String> = None;
    let mut dup_ord = 0_usize;
    for attr in &mut ir.model.attributes {
        if prev_id.as_deref() == Some(attr.id.as_str()) {
            dup_ord = dup_ord.checked_add(1).unwrap_or(1);
            let disamb = format!("{}-{dup_ord}", attr.id.as_str());
            if let Ok(next_id) = cadmpeg_ir::ids::AttributeId::mint(disamb) {
                attr.id = next_id;
            }
        } else {
            prev_id = Some(attr.id.as_str().to_owned());
            dup_ord = 0;
        }
    }
    ir.model
        .attributes
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.attributes.dedup_by(|a, b| a.id == b.id);
}

/// Discovers source handles already encoded in `ir.geometry.bodies`,
/// `ir.model.tessellations`, and `ir.model.pmi` for both handle-addressed
/// R13+ objects and key-addressed legacy objects.
fn index_existing_ir_targets(db: &DwgDatabase, ir: &CadIr, targets: &mut HandleTargets) {
    let mut body_key_map: std::collections::HashMap<cadmpeg_ir::ids::BodyId, u64> =
        std::collections::HashMap::with_capacity(db.objects.len());
    let mut tess_key_map: std::collections::HashMap<cadmpeg_ir::ids::TessellationId, u64> =
        std::collections::HashMap::new();
    let mut pmi_key_map: std::collections::HashMap<cadmpeg_ir::ids::PmiId, u64> =
        std::collections::HashMap::new();
    let mut legacy_token_map: std::collections::HashMap<String, u64> =
        std::collections::HashMap::new();
    for rec in &db.objects {
        if rec.handle == 0 {
            continue;
        }
        body_key_map.insert(crate::ids::body_id(rec.key), rec.handle);
        tess_key_map.insert(crate::ids::tessellation_id(rec.key), rec.handle);
        if matches!(rec.key, crate::ids::ObjectKey::Legacy { .. }) {
            legacy_token_map.insert(rec.key.token(), rec.handle);
        }
        if rec.is_entity {
            pmi_key_map.insert(crate::ids::pmi_id("text", rec.key), rec.handle);
            pmi_key_map.insert(crate::ids::pmi_id("mtext", rec.key), rec.handle);
        }
    }
    let resolve_id = |id: &str| -> Option<u64> {
        if let Some(h) = parse_handle_from_id(id) {
            return Some(h);
        }
        let (_, key) = id.split_once('#')?;
        let tok = key.split('-').next_back()?;
        if let Some(&h) = legacy_token_map.get(tok) {
            return Some(h);
        }
        // Handle suffixed keys like `l16-3-c1` or `l16-3-0`.
        if let Some((prefix, _)) = key.rsplit_once('-') {
            let tok2 = prefix.split('-').next_back()?;
            if let Some(&h) = legacy_token_map.get(tok2) {
                return Some(h);
            }
        }
        None
    };
    for body in &ir.geometry.bodies {
        if let Some(&h) = body_key_map.get(&body.id) {
            targets.bodies.entry(h).or_default().push(body.id.clone());
        } else if let Some(h) = resolve_id(body.id.as_str()) {
            targets.bodies.entry(h).or_default().push(body.id.clone());
        }
    }
    for tess in &ir.model.tessellations {
        if let Some(&h) = tess_key_map.get(&tess.id) {
            targets.tessellations.insert(h, tess.id.clone());
        } else if let Some(h) = resolve_id(tess.id.as_str()) {
            targets.tessellations.insert(h, tess.id.clone());
        }
    }
    for pmi in &ir.model.pmi {
        if let Some(&h) = pmi_key_map.get(&pmi.id) {
            targets.pmi.insert(h, pmi.id.clone());
        } else if let Some(h) = resolve_id(pmi.id.as_str()) {
            targets.pmi.insert(h, pmi.id.clone());
        }
    }
}

/// Extracts a 64-bit handle from a shared `dwg:...#...h<hex>` identity string.
pub(crate) fn parse_handle_from_id(id: &str) -> Option<u64> {
    let (_, key) = id.split_once('#')?;
    for part in key.split('-').rev() {
        if let Some(hex) = part.strip_prefix('h') {
            if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                if let Ok(v) = u64::from_str_radix(hex, 16) {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Helper returning a neutral [`cadmpeg_ir::ids::Identity`] for a native
/// record emitted by `ids::native_id`.
pub(crate) fn native_identity(
    kind: &str,
    key: crate::ids::ObjectKey,
) -> Option<cadmpeg_ir::ids::Identity> {
    let nid = crate::ids::native_id(kind, key).ok()?;
    cadmpeg_ir::ids::Identity::new(nid.as_str()).ok()
}

/// Helper returning the typed slice payload attached to `record`, if present.
pub(crate) fn slice_payload<T: 'static>(record: &ObjectRecord) -> Option<&T> {
    match &record.payload {
        crate::model::ObjectPayload::Slice(boxed) => boxed.downcast_ref::<T>(),
        _ => None,
    }
}

/// Returns `true` when `name` is the model-space or a paper-space block name.
pub(crate) fn is_space_block_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("*MODEL_SPACE")
        || name
            .get(..12)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("*PAPER_SPACE"))
}

/// Charges estimated JSON bytes for a batch of native records against `ctx`.
pub(crate) fn charge_native_records(
    ctx: &DecodeContext<'_>,
    records: &[cadmpeg_ir::native::NativeRecord],
    label: &'static str,
) -> Result<(), CodecError> {
    let mut bytes = 0_u64;
    for rec in records {
        let len = rec
            .id()
            .len()
            .checked_add(rec.stored_fields_json().map_or(0, str::len))
            .ok_or_else(|| CodecError::Malformed("native record byte count overflow".to_owned()))?;
        let len = cadmpeg_core::decode::u64_from_index(len);
        bytes = bytes
            .checked_add(len)
            .ok_or_else(|| CodecError::Malformed("native record byte count overflow".to_owned()))?;
    }
    if bytes > 0 {
        ctx.retain_bytes(bytes, label)?;
    }
    Ok(())
}
