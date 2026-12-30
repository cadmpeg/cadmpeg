// SPDX-License-Identifier: Apache-2.0
//! Layers, viewport layer overrides, groups, layer states/filters, draw-order
//! tables (`SORTENTSTABLE`), `IDBUFFER`, and spatial filters/indices.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::native::{NativeField, NativeRecord, NativeToken};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;

use crate::bits::BitError;
use crate::ids::{self, ObjectKey};
use crate::model::{DwgDatabase, LayerEntry, ObjectPayload};
use crate::record::RecordStreams;

use super::blocks::push_attr;
use super::{
    charge_native_records, read_common_table_flags, slice_payload, HandleTargets,
    MAX_NATIVE_STRUCTURE_RECORDS, MAX_STRUCTURE_ITEMS,
};

/// Maximum spatial-filter clip vertices admitted per record.
// resource-cap: MAX_SPATIAL_FILTER_VERTS = 2
const MAX_SPATIAL_FILTER_VERTS: usize = 65_536;

/// Maximum `LAYER_INDEX` entries admitted per record.
// resource-cap: MAX_LAYER_INDEX_ENTRIES = 2
const MAX_LAYER_INDEX_ENTRIES: usize = 65_536;

/// Parsed `GROUP` object payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupData {
    pub(crate) name: String,
    pub(crate) unnamed: bool,
    pub(crate) selectable: bool,
    pub(crate) members: Vec<u64>,
}

/// Parsed `SORTENTSTABLE` draw-order record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SortEntsTableData {
    pub(crate) block_owner: u64,
    pub(crate) pairs: Vec<(u64, u64)>,
}

/// Parsed `IDBUFFER` entity handle list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IdBufferData {
    pub(crate) flag: u8,
    pub(crate) object_ids: Vec<u64>,
}

/// Parsed `LAYER_INDEX` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayerIndexData {
    pub(crate) entries: Vec<(u32, String, u64)>,
}

/// Parsed `LAYER_FILTER` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayerFilterData {
    pub(crate) names: Vec<String>,
}

/// Parsed `SPATIAL_FILTER` clipping boundary record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialFilterData {
    pub(crate) clip_verts: Vec<[f64; 2]>,
    pub(crate) extrusion: [f64; 3],
    pub(crate) origin: [f64; 3],
    pub(crate) display_boundary_on: bool,
    pub(crate) front_clip_z: Option<f64>,
    pub(crate) back_clip_z: Option<f64>,
    pub(crate) inverse_transform: [f64; 12],
    pub(crate) transform: [f64; 12],
}

/// Parsed `SPATIAL_INDEX` header metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpatialIndexData {
    pub(crate) last_updated_days: u32,
    pub(crate) last_updated_ms: u32,
}

/// Parses a `LAYER` table record (`0x33`).
pub(crate) fn parse_layer(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_common_table_flags(rec)?;
    let (frozen, off, frozen_in_new, locked, plottable, linewt) = if rec.version.is_at_least_r2000()
    {
        let flag0 = rec.data.read_bs()?;
        let frozen = (flag0 & 0x01) != 0;
        let off = (flag0 & 0x02) != 0;
        let frozen_in_new = (flag0 & 0x04) != 0;
        let locked = (flag0 & 0x08) != 0;
        let plottable = (flag0 & 0x10) != 0;
        let lw = u8::try_from((flag0 & 0x03E0) >> 5).ok();
        (frozen, off, frozen_in_new, locked, plottable, lw)
    } else {
        let frozen = rec.data.read_b()?;
        let off = rec.data.read_b()?;
        let frozen_in_new = rec.data.read_b()?;
        let locked = rec.data.read_b()?;
        (frozen, off, frozen_in_new, locked, true, None)
    };
    let color = rec.read_cmc()?;
    let off = if rec.version.is_at_least_r2000() {
        off
    } else {
        off || color.resolved_aci().is_some_and(|i| i >= 0x8000)
    };

    let plotstyle_handle = if rec.version.is_at_least_r2000() {
        Some(rec.read_handle()?)
    } else {
        None
    };
    let material_handle = if rec.version.is_at_least_r2007() {
        Some(rec.read_handle()?)
    } else {
        None
    };
    let ltype_handle = Some(rec.read_handle()?);
    if rec.version.is_at_least_r2013() {
        let _visualstyle_handle = rec.read_handle()?;
    }

    let mut flags = common.dxf_flags();
    if frozen {
        flags |= 0x01;
    }
    if frozen_in_new {
        flags |= 0x02;
    }
    if locked {
        flags |= 0x04;
    }
    if off {
        flags |= 0x100;
    }
    if common.is_xref_dep {
        flags |= 0x200;
    }
    if common.is_xref_resolved == 256 {
        flags |= 0x400;
    }

    Ok(ObjectPayload::Layer(Box::new(LayerEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name: common.name,
        flags,
        frozen,
        off,
        plottable,
        linewt,
        color,
        ltype_handle,
        material_handle,
        plotstyle_handle,
    })))
}

/// Parses a `GROUP` object (`0x48`).
pub(crate) fn parse_group(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let name = rec.read_string()?;
    let unnamed = rec.data.read_bs()? != 0;
    let selectable = rec.data.read_bs()? != 0;
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_STRUCTURE_ITEMS {
        return Err(BitError::InvalidLength);
    }
    let mut members = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        members.push(rec.read_handle()?);
    }
    Ok(ObjectPayload::Slice(Box::new(GroupData {
        name,
        unnamed,
        selectable,
        members,
    })))
}

/// Parses a `SORTENTSTABLE` object.
pub(crate) fn parse_sortents_table(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_STRUCTURE_ITEMS {
        return Err(BitError::InvalidLength);
    }
    let ref_handle = rec.common.handle();
    let mut sort_handles = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        sort_handles.push(rec.data.read_h()?.resolve(ref_handle));
    }
    let block_owner = rec.read_handle()?;
    let mut pairs = Vec::with_capacity(count.min(32));
    for sort_h in sort_handles {
        let ent_h = rec.read_handle()?;
        pairs.push((ent_h, sort_h));
    }
    Ok(ObjectPayload::Slice(Box::new(SortEntsTableData {
        block_owner,
        pairs,
    })))
}

/// Parses an `IDBUFFER` object.
pub(crate) fn parse_id_buffer(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flag = rec.data.read_rc()?;
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_STRUCTURE_ITEMS {
        return Err(BitError::InvalidLength);
    }
    let mut object_ids = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        object_ids.push(rec.read_handle()?);
    }
    Ok(ObjectPayload::Slice(Box::new(IdBufferData {
        flag,
        object_ids,
    })))
}

/// Parses a `LAYER_INDEX` object.
pub(crate) fn parse_layer_index(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let _last_updated = rec.data.read_timebll()?;
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_LAYER_INDEX_ENTRIES {
        return Err(BitError::InvalidLength);
    }
    let mut entries = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        let num_layers = rec.data.read_bl()?;
        let name = rec.read_string()?;
        let handle = rec.read_handle()?;
        entries.push((num_layers, name, handle));
    }
    Ok(ObjectPayload::Slice(Box::new(LayerIndexData { entries })))
}

/// Parses a `LAYER_FILTER` object.
pub(crate) fn parse_layer_filter(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_LAYER_INDEX_ENTRIES {
        return Err(BitError::InvalidLength);
    }
    let mut names = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        names.push(rec.read_string()?);
    }
    Ok(ObjectPayload::Slice(Box::new(LayerFilterData { names })))
}

/// Parses a `SPATIAL_FILTER` object.
pub(crate) fn parse_spatial_filter(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let count = usize::from(rec.data.read_bs()?);
    if count > MAX_SPATIAL_FILTER_VERTS {
        return Err(BitError::InvalidLength);
    }
    let mut clip_verts = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        clip_verts.push(rec.data.read_2rd()?);
    }
    let extrusion = rec.data.read_3bd()?;
    let origin = rec.data.read_3bd()?;
    let display_boundary_on = rec.data.read_bs()? != 0;
    let front_clip_on = rec.data.read_bs()? != 0;
    let front_clip_z = if front_clip_on {
        Some(rec.data.read_bd()?)
    } else {
        None
    };
    let back_clip_on = rec.data.read_bs()? != 0;
    let back_clip_z = if back_clip_on {
        Some(rec.data.read_bd()?)
    } else {
        None
    };
    let mut inverse_transform = [0.0_f64; 12];
    for slot in &mut inverse_transform {
        *slot = rec.data.read_bd()?;
    }
    let mut transform = [0.0_f64; 12];
    for slot in &mut transform {
        *slot = rec.data.read_bd()?;
    }
    Ok(ObjectPayload::Slice(Box::new(SpatialFilterData {
        clip_verts,
        extrusion,
        origin,
        display_boundary_on,
        front_clip_z,
        back_clip_z,
        inverse_transform,
        transform,
    })))
}

/// Parses a `SPATIAL_INDEX` header record, skipping its tree payload cleanly.
pub(crate) fn parse_spatial_index(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ts = rec.data.read_timebll()?;
    let rem = rec.data.remaining();
    if rem > 0 {
        rec.data.skip_bits(rem)?;
    }
    while rec.handles.remaining() >= 8 {
        let _h = rec.read_handle()?;
    }
    Ok(ObjectPayload::Slice(Box::new(SpatialIndexData {
        last_updated_days: ts.days,
        last_updated_ms: ts.ms,
    })))
}

/// Maps `LAYER` records, membership, viewport overrides, groups, layer states,
/// layer filters, sortents tables, and spatial filters into `ir`.
pub(crate) fn map_layers_groups_and_filters(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    db: &DwgDatabase,
    targets: &mut HandleTargets,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    // Collect ltype names for layer attributes.
    let mut ltype_names: BTreeMap<u64, &str> = BTreeMap::new();
    for &idx in &db.ltypes {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::Ltype(lt) = &rec.payload {
            ltype_names.insert(rec.handle, lt.name.as_str());
        }
    }

    // Group emitted neutral items by their source layer handle.
    let mut layer_items: BTreeMap<u64, BTreeSet<InstanceTarget<PresentationItem>>> =
        BTreeMap::new();
    for rec in &db.objects {
        let Some(lh) = rec.common.layer() else {
            continue;
        };
        if lh == 0 {
            continue;
        }
        let set = layer_items.entry(lh).or_default();
        if let Some(bodies) = targets.bodies.get(&rec.handle) {
            for b in bodies {
                set.insert(InstanceTarget::new(PresentationItem::Body {
                    body: b.clone(),
                }));
            }
        }
        if let Some(occs) = targets.occurrences.get(&rec.handle) {
            for o in occs {
                set.insert(InstanceTarget::new(PresentationItem::Occurrence {
                    occurrence: o.clone(),
                }));
            }
        }
        if let Some(pmi) = targets.pmi.get(&rec.handle) {
            set.insert(InstanceTarget::new(PresentationItem::Pmi {
                annotation: pmi.clone(),
            }));
        }
        if let Some(tess) = targets.tessellations.get(&rec.handle) {
            set.insert(InstanceTarget::new(PresentationItem::Tessellation {
                tessellation: tess.clone(),
            }));
        }
    }

    let mut native_layer_records: Vec<NativeRecord> = Vec::new();
    let mut attrs_out: Vec<SourceAttribute> = Vec::new();
    let mut capped_layers = 0_usize;

    for &idx in &db.layers {
        let rec = &db.objects[idx.index()];
        let ObjectPayload::Layer(entry) = &rec.payload else {
            continue;
        };
        let key = db.object_key(rec.handle);
        let lid = ids::layer_id(key);
        targets.layers.insert(rec.handle, lid.clone());

        let visible = !entry.off && !entry.frozen;
        let items = layer_items.remove(&rec.handle).unwrap_or_default();
        let mut layer = PresentationLayer::new(lid.clone(), entry.name.clone());
        layer.visible = Some(visible);
        layer.items = items;

        let aci = entry.color.resolved_aci().map(|raw| {
            // endian-exception: reconstructed-scalar
            i16::from_le_bytes(raw.to_le_bytes())
        });
        let rgb = entry.color.true_rgb();
        let ltype_name = entry
            .ltype_handle
            .and_then(|h| ltype_names.get(&h).copied())
            .unwrap_or("");
        let mut fields = vec![
            ("kind".to_owned(), NativeField::Text("layer".to_owned())),
            ("name".to_owned(), NativeField::Text(entry.name.clone())),
            ("on".to_owned(), NativeField::Text((!entry.off).to_string())),
            (
                "frozen".to_owned(),
                NativeField::Text(entry.frozen.to_string()),
            ),
            (
                "frozen_in_new_vp".to_owned(),
                NativeField::Text(((entry.flags & 0x02) != 0).to_string()),
            ),
            (
                "locked".to_owned(),
                NativeField::Text(entry.is_locked().to_string()),
            ),
            (
                "plottable".to_owned(),
                NativeField::Text(entry.plottable.to_string()),
            ),
            (
                "xref_dependent".to_owned(),
                NativeField::Text(((entry.flags & 0x200) != 0).to_string()),
            ),
        ];
        if let Some(a) = aci {
            fields.push(("color_aci".to_owned(), NativeField::Text(a.to_string())));
        }
        if let Some([r, g, b]) = rgb {
            fields.push((
                "color_rgb".to_owned(),
                NativeField::Text(format!("#{r:02x}{g:02x}{b:02x}")),
            ));
        }
        if !ltype_name.is_empty() {
            fields.push(("ltype".to_owned(), NativeField::Text(ltype_name.to_owned())));
        }
        if let Some(lw) = entry.linewt {
            fields.push(("lineweight".to_owned(), NativeField::Text(lw.to_string())));
        }
        if native_layer_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
            if let Some(nid) = super::native_identity("layer", key) {
                layer.native_ref = Some(nid.clone());
                native_layer_records.push(NativeRecord::from_identity(nid, fields));
            }
        } else {
            capped_layers = capped_layers
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
        }

        // Attach clear layer properties via AttributeTarget::Record on presentation_layers.
        // Fixed slot order: [on, frozen, locked, plottable, color, ltype].
        if let Some(arena) = cadmpeg_core::text::NonBlankString::new("presentation_layers") {
            let target = AttributeTarget::Record {
                arena,
                id: Identity::from(lid.clone()),
            };
            let color_val = if let Some(a) = aci {
                Some(AttributeValue::Integer(i64::from(a)))
            } else {
                rgb.map(|[r, g, b]| AttributeValue::String(format!("#{r:02x}{g:02x}{b:02x}")))
            };
            let ltype_val =
                (!ltype_name.is_empty()).then(|| AttributeValue::String(ltype_name.to_owned()));
            let vals = vec![
                Some(AttributeValue::Boolean(!entry.off)),
                Some(AttributeValue::Boolean(entry.frozen)),
                Some(AttributeValue::Boolean(entry.is_locked())),
                Some(AttributeValue::Boolean(entry.plottable)),
                color_val,
                ltype_val,
            ];
            push_attr(
                ctx,
                &mut attrs_out,
                key,
                target,
                "dwg.layer.properties",
                vals,
            )?;
        }

        ctx.charge_entities(1, "dwg presentation layer")?;
        ir.model.presentation_layers.push(layer);
    }

    // Store groups, sortents tables, id buffers, layer indices/filters, and spatial filters.
    let mut group_records: Vec<NativeRecord> = Vec::new();
    let mut filter_records: Vec<NativeRecord> = Vec::new();
    let mut capped_groups = 0_usize;
    let mut capped_filters = 0_usize;
    for rec in &db.objects {
        if let Some(g) = slice_payload::<GroupData>(rec) {
            if group_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("group", rec.key) {
                    let members = g
                        .members
                        .iter()
                        .map(|h| format!("0x{h:x}"))
                        .collect::<Vec<_>>();
                    group_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            ("name".to_owned(), NativeField::Text(g.name.clone())),
                            (
                                "unnamed".to_owned(),
                                NativeField::Text(g.unnamed.to_string()),
                            ),
                            (
                                "selectable".to_owned(),
                                NativeField::Text(g.selectable.to_string()),
                            ),
                            ("members".to_owned(), NativeField::TextList(members)),
                        ],
                    ));
                }
            } else {
                capped_groups = capped_groups
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
            }
        } else if let Some(st) = slice_payload::<SortEntsTableData>(rec) {
            if filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("sortents", rec.key) {
                    filter_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "kind".to_owned(),
                                NativeField::Text("sortents_table".to_owned()),
                            ),
                            (
                                "block_owner".to_owned(),
                                NativeField::Text(format!("0x{:x}", st.block_owner)),
                            ),
                            (
                                "count".to_owned(),
                                NativeField::Text(st.pairs.len().to_string()),
                            ),
                        ],
                    ));
                }
            } else {
                capped_filters = capped_filters
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
            }
        } else if let Some(li) = slice_payload::<LayerIndexData>(rec) {
            if filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("layer-index", rec.key) {
                    let names = li.entries.iter().map(|(_, n, _)| n.clone()).collect();
                    filter_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "kind".to_owned(),
                                NativeField::Text("layer_index".to_owned()),
                            ),
                            ("layers".to_owned(), NativeField::TextList(names)),
                        ],
                    ));
                }
            } else {
                capped_filters = capped_filters
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
            }
        } else if let Some(lf) = slice_payload::<LayerFilterData>(rec) {
            if filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("layer-filter", rec.key) {
                    filter_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "kind".to_owned(),
                                NativeField::Text("layer_filter".to_owned()),
                            ),
                            ("names".to_owned(), NativeField::TextList(lf.names.clone())),
                        ],
                    ));
                }
            } else {
                capped_filters = capped_filters
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
            }
        } else if let Some(sf) = slice_payload::<SpatialFilterData>(rec) {
            if filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("spatial-filter", rec.key) {
                    filter_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "kind".to_owned(),
                                NativeField::Text("spatial_filter".to_owned()),
                            ),
                            (
                                "vertices".to_owned(),
                                NativeField::Text(sf.clip_verts.len().to_string()),
                            ),
                            (
                                "display_boundary".to_owned(),
                                NativeField::Text(sf.display_boundary_on.to_string()),
                            ),
                        ],
                    ));
                }
            } else {
                capped_filters = capped_filters
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
            }
        } else if let Some(si) = slice_payload::<SpatialIndexData>(rec) {
            if filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("spatial-index", rec.key) {
                    filter_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "kind".to_owned(),
                                NativeField::Text("spatial_index".to_owned()),
                            ),
                            (
                                "last_updated_days".to_owned(),
                                NativeField::Text(si.last_updated_days.to_string()),
                            ),
                            (
                                "last_updated_ms".to_owned(),
                                NativeField::Text(si.last_updated_ms.to_string()),
                            ),
                        ],
                    ));
                }
            } else {
                capped_filters = capped_filters
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
            }
        } else if let Some(buf) = slice_payload::<IdBufferData>(rec) {
            if filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("id-buffer", rec.key) {
                    filter_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            ("kind".to_owned(), NativeField::Text("id_buffer".to_owned())),
                            (
                                "count".to_owned(),
                                NativeField::Text(buf.object_ids.len().to_string()),
                            ),
                        ],
                    ));
                }
            } else {
                capped_filters = capped_filters
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("capped counter overflow".into()))?;
            }
        }
    }

    // Record layer state / filter dictionaries from the Named Object Dictionary.
    if let Some(nod_h) = db.header.dict_named_object {
        if let Some(nod_rec) = db.resolve_handle(nod_h) {
            if let ObjectPayload::Dictionary(nod) = &nod_rec.payload {
                for (name, target_h) in &nod.entries {
                    if !matches!(
                        name.as_str(),
                        "ACAD_LAYERSTATES" | "ACAD_LAYERFILTERS" | "ACLYDICTIONARY"
                    ) {
                        continue;
                    }
                    if let Some(sub_rec) = db.resolve_handle(*target_h) {
                        let sub_keys = match &sub_rec.payload {
                            ObjectPayload::Dictionary(d) => {
                                d.entries.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()
                            }
                            _ => Vec::new(),
                        };
                        if filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                            if let Some(nid) = super::native_identity("layer-dict", sub_rec.key) {
                                filter_records.push(NativeRecord::from_identity(
                                    nid,
                                    [
                                        (
                                            "kind".to_owned(),
                                            NativeField::Text("layer_dictionary".to_owned()),
                                        ),
                                        ("dictionary".to_owned(), NativeField::Text(name.clone())),
                                        ("entries".to_owned(), NativeField::TextList(sub_keys)),
                                    ],
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    // Record explicit viewport layer freeze overrides using resolved layer IDs.
    for rec in &db.objects {
        if let Some(vp) = slice_payload::<super::layouts::ViewportData>(rec) {
            let resolved: Vec<String> = vp
                .frozen_layers
                .iter()
                .filter(|&&h| h != 0)
                .filter_map(|h| targets.layers.get(h).map(|id| id.as_str().to_owned()))
                .collect();
            if !resolved.is_empty() && filter_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("vp-layer-override", rec.key) {
                    filter_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "kind".to_owned(),
                                NativeField::Text("viewport_frozen_layers".to_owned()),
                            ),
                            (
                                "viewport_handle".to_owned(),
                                NativeField::Text(format!("0x{:x}", rec.handle)),
                            ),
                            ("frozen_layers".to_owned(), NativeField::TextList(resolved)),
                        ],
                    ));
                }
            }
        }
    }

    ir.model.attributes.extend(attrs_out);
    if !native_layer_records.is_empty() {
        charge_native_records(ctx, &native_layer_records, "dwg layer records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("layers", native_layer_records)
            .map_err(|e| CodecError::Malformed(format!("failed to store layer records: {e}")))?;
    }
    if !group_records.is_empty() {
        charge_native_records(ctx, &group_records, "dwg group records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("groups", group_records)
            .map_err(|e| CodecError::Malformed(format!("failed to store group records: {e}")))?;
    }
    if !filter_records.is_empty() {
        charge_native_records(ctx, &filter_records, "dwg layer filter records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("layer_filters_and_states", filter_records)
            .map_err(|e| {
                CodecError::Malformed(format!("failed to store layer filter records: {e}"))
            })?;
    }
    if capped_layers > 0 {
        losses.push(crate::loss::DwgLossCode::BodyScanCapped.note(format!(
            "{capped_layers} native layer record(s) exceeded MAX_NATIVE_STRUCTURE_RECORDS ({MAX_NATIVE_STRUCTURE_RECORDS})"
        )));
    }
    if capped_groups > 0 {
        losses.push(crate::loss::DwgLossCode::BodyScanCapped.note(format!(
            "{capped_groups} native group record(s) exceeded MAX_NATIVE_STRUCTURE_RECORDS ({MAX_NATIVE_STRUCTURE_RECORDS})"
        )));
    }
    if capped_filters > 0 {
        losses.push(crate::loss::DwgLossCode::BodyScanCapped.note(format!(
            "{capped_filters} native layer filter/state record(s) exceeded MAX_NATIVE_STRUCTURE_RECORDS ({MAX_NATIVE_STRUCTURE_RECORDS})"
        )));
    }
    Ok(())
}
