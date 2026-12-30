// SPDX-License-Identifier: Apache-2.0
//! Conversion of parsed pre-R13 [`LegacyDocument`] records into the shared
//! [`DwgDatabase`] model using the same typed entity payloads as R13–R2018+.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::bits::{DwgColor, EedChunk, RawHandle};
use crate::entities::curves::{
    ArcEntity, CircleEntity, LineEntity, OwnedVertices, PointEntity, Polyline2dEntity,
    Polyline3dEntity, Vertex2dEntity, Vertex3dEntity,
};
use crate::entities::mesh::{
    Face3dEntity, PolylineMeshEntity, PolylinePfaceEntity, SolidTraceEntity, VertexMeshEntity,
    VertexPfaceEntity, VertexPfaceFaceEntity,
};
use crate::entities::notes::dimensions::{DimCommon, DimVariant, DimensionData};
use crate::entities::notes::text::TextData;
use crate::ids::ObjectKey;
use crate::legacy::eed::{LegacyEed, LegacyEedItem};
use crate::legacy::entities::{
    LegacyDimensionKind, LegacyEntity, LegacyEntityKind, LegacyEntitySection, LegacyPolylineKind,
    LegacyVertexKind,
};
use crate::legacy::{LegacyDocument, LegacyVersion};
use crate::looks::parse::LooksObject;
use crate::looks::types::ShapeObject;
use crate::loss::DwgLossCode;
use crate::model::{
    AppIdEntry, BlockHeaderEntry, ControlKind, ControlTable, DimStyleEntry, DwgDatabase,
    HeaderVars, LayerEntry, LtypeDash, LtypeEntry, ObjIdx, ObjectPayload, ObjectRecord, StyleEntry,
    TypeTag, UcsEntry, ViewEntry, VportEntry, VxEntry, BLOCK_FLAG_LOADED,
};
use crate::record::{CommonData, CommonEntityData, CommonObjectData};
use crate::structure::blocks::{
    AttributeEntityData, BlockEntityData, EndBlkData, InsertData, MinsertData, SeqEndData,
};
use crate::structure::layouts::ViewportData;

/// Section codes used for [`ObjectKey::Legacy`] identities.
pub(crate) const LEGACY_KEY_SYNTH_SPACE: u8 = 0x01;
pub(crate) const LEGACY_KEY_BLOCK_TABLE: u8 = 0x02;
pub(crate) const LEGACY_KEY_LAYER_TABLE: u8 = 0x03;
pub(crate) const LEGACY_KEY_STYLE_TABLE: u8 = 0x04;
pub(crate) const LEGACY_KEY_LTYPE_TABLE: u8 = 0x05;
pub(crate) const LEGACY_KEY_VIEW_TABLE: u8 = 0x06;
pub(crate) const LEGACY_KEY_UCS_TABLE: u8 = 0x07;
pub(crate) const LEGACY_KEY_VPORT_TABLE: u8 = 0x08;
pub(crate) const LEGACY_KEY_APPID_TABLE: u8 = 0x09;
pub(crate) const LEGACY_KEY_DIMSTYLE_TABLE: u8 = 0x0A;
pub(crate) const LEGACY_KEY_VX_TABLE: u8 = 0x0C;
pub(crate) const LEGACY_KEY_CONTROL: u8 = 0x0B;
pub(crate) const LEGACY_KEY_ENTITIES: u8 = 0x10;
pub(crate) const LEGACY_KEY_BLOCKS: u8 = 0x11;
pub(crate) const LEGACY_KEY_EXTRAS: u8 = 0x12;

/// Summary counters returned beside the converted [`DwgDatabase`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LegacyModelStats {
    pub(crate) erased_entities: usize,
    pub(crate) erased_table_records: usize,
    pub(crate) live_entities: usize,
    pub(crate) block_entities: usize,
    pub(crate) eed_records: usize,
    pub(crate) viewport_entities: usize,
    pub(crate) unmapped_entity_types: BTreeMap<String, usize>,
}

/// Converts a parsed pre-R13 [`LegacyDocument`] into the shared [`DwgDatabase`].
pub(crate) fn into_database(
    ctx: &DecodeContext<'_>,
    doc: &LegacyDocument,
    losses: &mut Vec<LossNote>,
) -> Result<(DwgDatabase, LegacyModelStats), CodecError> {
    let mut db = DwgDatabase::new_legacy();
    db.codepage = doc.vars.codepage.unwrap_or(30);
    let mut stats = LegacyModelStats::default();

    let mut next_handle = compute_synthetic_handle_base(doc)?;
    let mut alloc_handle = || -> Result<u64, CodecError> {
        let h = next_handle;
        next_handle = next_handle
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("synthetic legacy handle overflow".into()))?;
        Ok(h)
    };

    populate_header_vars(&mut db.header, doc);

    // Emit synthetic *Model_Space and *Paper_Space block headers.
    let mspace_handle = alloc_handle()?;
    let pspace_handle = alloc_handle()?;
    let mspace_key = ObjectKey::Legacy {
        section: LEGACY_KEY_SYNTH_SPACE,
        index: 0,
    };
    let pspace_key = ObjectKey::Legacy {
        section: LEGACY_KEY_SYNTH_SPACE,
        index: 1,
    };
    db.header.block_record_mspace = Some(mspace_handle);
    db.header.block_record_pspace = Some(pspace_handle);

    let _mspace_idx = db.push_object(
        ctx,
        table_object_record(
            mspace_key,
            mspace_handle,
            0x31,
            TypeTag::Fixed("BLOCK_HEADER"),
            None,
            ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                key: Some(mspace_key),
                name: "*Model_Space".to_owned(),
                flags: BLOCK_FLAG_LOADED,
                ..BlockHeaderEntry::default()
            })),
        ),
    )?;
    let _pspace_idx = db.push_object(
        ctx,
        table_object_record(
            pspace_key,
            pspace_handle,
            0x31,
            TypeTag::Fixed("BLOCK_HEADER"),
            None,
            ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                key: Some(pspace_key),
                name: "*Paper_Space".to_owned(),
                flags: BLOCK_FLAG_LOADED,
                ..BlockHeaderEntry::default()
            })),
        ),
    )?;

    // Convert tables first while keeping raw 0-based index -> handle lookup vectors.
    let mut block_handles: Vec<Option<u64>> = Vec::with_capacity(doc.tables.blocks.len());
    let mut block_obj_by_offset: BTreeMap<u32, (u64, ObjIdx)> = BTreeMap::new();
    let mut block_handle_by_name: BTreeMap<String, (u64, ObjIdx)> = BTreeMap::new();
    let mut block_ctrl_entries = vec![mspace_handle, pspace_handle];

    for blk in &doc.tables.blocks {
        if blk.common.erased {
            block_handles.push(None);
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_BLOCK_TABLE,
            index: u32::from(blk.common.index),
        };
        let name = doc
            .resolved_block_names
            .get(&blk.common.index)
            .cloned()
            .unwrap_or_else(|| blk.common.name.clone());
        let is_xref = (blk.common.flag & 0x04) != 0;
        let blk_flags = u16::from(blk.common.flag) | if is_xref { 0 } else { BLOCK_FLAG_LOADED };
        let idx = db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x31,
                TypeTag::Fixed("BLOCK_HEADER"),
                None,
                ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                    key: Some(key),
                    name: name.clone(),
                    flags: blk_flags,
                    ..BlockHeaderEntry::default()
                })),
            ),
        )?;
        let rel = blk.block_offset_raw & 0x3FFF_FFFF;
        block_obj_by_offset.insert(rel, (handle, idx));
        block_handle_by_name.insert(name, (handle, idx));
        block_handles.push(Some(handle));
        block_ctrl_entries.push(handle);
    }

    // LTYPE must precede LAYER so layers can resolve their linetype indices.
    let mut ltype_handles: Vec<Option<u64>> = Vec::with_capacity(doc.tables.ltypes.len());
    let mut ltype_ctrl_entries = Vec::new();
    for lt in &doc.tables.ltypes {
        if lt.common.erased {
            ltype_handles.push(None);
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_LTYPE_TABLE,
            index: u32::from(lt.common.index),
        };
        let dash_count = usize::from(lt.num_dashes).min(lt.dashes.len());
        let dashes = lt.dashes[..dash_count]
            .iter()
            .map(|&length| LtypeDash {
                length,
                ..LtypeDash::default()
            })
            .collect();
        if lt.common.name.eq_ignore_ascii_case("CONTINUOUS") {
            db.header.ltype_continuous = Some(handle);
        }
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x39,
                TypeTag::Fixed("LTYPE"),
                None,
                ObjectPayload::Ltype(Box::new(LtypeEntry {
                    key: Some(key),
                    name: lt.common.name.clone(),
                    description: lt.description.clone(),
                    pattern_len: lt.pattern_len,
                    alignment: lt.alignment,
                    dashes,
                })),
            ),
        )?;
        ltype_handles.push(Some(handle));
        ltype_ctrl_entries.push(handle);
    }

    let mut layer_handles: Vec<Option<u64>> = Vec::with_capacity(doc.tables.layers.len());
    let mut layer_ctrl_entries = Vec::new();
    if doc.tables.layers.is_empty() && !doc.header.version.has_table_directory() {
        // Early R1.1..R1.4 files have no LAYER table; synthesize layer "0".
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_LAYER_TABLE,
            index: 0,
        };
        let color_idx = doc.vars.layer_colors.get(1).copied().unwrap_or(7);
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x33,
                TypeTag::Fixed("LAYER"),
                None,
                ObjectPayload::Layer(Box::new(LayerEntry {
                    key: Some(key),
                    name: "0".to_owned(),
                    plottable: true,
                    color: DwgColor {
                        index: color_idx,
                        ..DwgColor::default()
                    },
                    ..LayerEntry::default()
                })),
            ),
        )?;
        layer_handles.push(Some(handle));
        layer_ctrl_entries.push(handle);
    } else {
        for lay in &doc.tables.layers {
            if lay.common.erased {
                layer_handles.push(None);
                bump(&mut stats.erased_table_records, "erased table count")?;
                continue;
            }
            let handle = alloc_handle()?;
            let key = ObjectKey::Legacy {
                section: LEGACY_KEY_LAYER_TABLE,
                index: u32::from(lay.common.index),
            };
            let ltype_handle = resolve_table_index(&ltype_handles, lay.ltype_index);
            db.push_object(
                ctx,
                table_object_record(
                    key,
                    handle,
                    0x33,
                    TypeTag::Fixed("LAYER"),
                    None,
                    ObjectPayload::Layer(Box::new(LayerEntry {
                        key: Some(key),
                        name: lay.common.name.clone(),
                        flags: u16::from(lay.common.flag),
                        frozen: (lay.common.flag & 0x01) != 0,
                        off: lay.color_index < 0,
                        plottable: true,
                        linewt: None,
                        color: DwgColor {
                            index: lay.color_index.unsigned_abs(),
                            ..DwgColor::default()
                        },
                        ltype_handle,
                        ..LayerEntry::default()
                    })),
                ),
            )?;
            layer_handles.push(Some(handle));
            layer_ctrl_entries.push(handle);
        }
    }

    let mut style_handles: Vec<Option<u64>> = Vec::with_capacity(doc.tables.styles.len());
    let mut style_ctrl_entries = Vec::new();
    for sty in &doc.tables.styles {
        if sty.common.erased {
            style_handles.push(None);
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_STYLE_TABLE,
            index: u32::from(sty.common.index),
        };
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x35,
                TypeTag::Fixed("STYLE"),
                None,
                ObjectPayload::Style(Box::new(StyleEntry {
                    key: Some(key),
                    name: sty.common.name.clone(),
                    fixed_height: sty.text_size,
                    width_factor: sty.width_factor,
                    oblique_angle: sty.oblique_angle,
                    font_file: sty.font_file.clone(),
                    bigfont_file: sty.bigfont_file.clone(),
                    flags: sty.common.flag,
                    last_height: Some(sty.last_height),
                })),
            ),
        )?;
        style_handles.push(Some(handle));
        style_ctrl_entries.push(handle);
    }

    let mut view_ctrl_entries = Vec::new();
    for vw in &doc.tables.views {
        if vw.common.erased {
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_VIEW_TABLE,
            index: u32::from(vw.common.index),
        };
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x3D,
                TypeTag::Fixed("VIEW"),
                None,
                ObjectPayload::View(Box::new(ViewEntry {
                    key: Some(key),
                    name: vw.common.name.clone(),
                    height: vw.view_height,
                    width: vw.view_width.unwrap_or(0.0),
                    center: vw.view_center,
                    target: vw.target.unwrap_or([0.0, 0.0, 0.0]),
                    direction: vw.view_dir.unwrap_or([0.0, 0.0, 1.0]),
                    twist: vw.view_twist.unwrap_or(0.0),
                    lens_length: vw.lens_length.unwrap_or(50.0),
                    view_mode: vw.view_mode.unwrap_or(0),
                    is_pspace: false,
                })),
            ),
        )?;
        view_ctrl_entries.push(handle);
    }

    let mut ucs_handles: Vec<Option<u64>> = Vec::with_capacity(doc.tables.ucs.len());
    let mut ucs_ctrl_entries = Vec::new();
    for ucs in &doc.tables.ucs {
        if ucs.common.erased {
            ucs_handles.push(None);
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_UCS_TABLE,
            index: u32::from(ucs.common.index),
        };
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x3F,
                TypeTag::Fixed("UCS"),
                None,
                ObjectPayload::Ucs(Box::new(UcsEntry {
                    key: Some(key),
                    name: ucs.common.name.clone(),
                    origin: ucs.origin,
                    x_dir: ucs.x_dir,
                    y_dir: ucs.y_dir,
                })),
            ),
        )?;
        ucs_handles.push(Some(handle));
        ucs_ctrl_entries.push(handle);
    }

    let mut vport_ctrl_entries = Vec::new();
    for vp in &doc.tables.vports {
        if vp.common.erased {
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_VPORT_TABLE,
            index: u32::from(vp.common.index),
        };
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x41,
                TypeTag::Fixed("VPORT"),
                None,
                ObjectPayload::Vport(Box::new(VportEntry {
                    key: Some(key),
                    name: vp.common.name.clone(),
                    height: vp.view_height,
                    aspect_ratio: vp.aspect_ratio,
                    center: vp.view_center,
                    target: vp.target,
                    direction: vp.view_dir,
                    twist: vp.view_twist,
                    lens_length: vp.lens_length,
                    view_mode: 0,
                    lower_left: vp.lower_left,
                    upper_right: vp.upper_right,
                })),
            ),
        )?;
        vport_ctrl_entries.push(handle);
    }

    let mut appid_handles: Vec<Option<u64>> = Vec::with_capacity(doc.tables.appids.len());
    let mut appid_ctrl_entries = Vec::new();
    for app in &doc.tables.appids {
        if app.common.erased {
            appid_handles.push(None);
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_APPID_TABLE,
            index: u32::from(app.common.index),
        };
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x43,
                TypeTag::Fixed("APPID"),
                None,
                ObjectPayload::AppId(Box::new(AppIdEntry {
                    key: Some(key),
                    name: app.common.name.clone(),
                })),
            ),
        )?;
        appid_handles.push(Some(handle));
        appid_ctrl_entries.push(handle);
    }

    let mut dimstyle_handles: Vec<Option<u64>> = Vec::with_capacity(doc.tables.dimstyles.len());
    let mut dimstyle_ctrl_entries = Vec::new();
    for ds in &doc.tables.dimstyles {
        if ds.common.erased {
            dimstyle_handles.push(None);
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_DIMSTYLE_TABLE,
            index: u32::from(ds.common.index),
        };
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x45,
                TypeTag::Fixed("DIMSTYLE"),
                None,
                ObjectPayload::DimStyle(Box::new(DimStyleEntry {
                    key: Some(key),
                    name: ds.common.name.clone(),
                    dimscale: Some(ds.dimscale),
                    dimasz: Some(ds.dimasz),
                    dimtxt: Some(ds.dimtxt),
                    dimlfac: Some(ds.dimlfac),
                    dimgap: Some(ds.dimgap),
                    dimpost: (!ds.dimpost.is_empty()).then(|| ds.dimpost.clone()),
                    dimtxsty: None,
                    extra: None,
                })),
            ),
        )?;
        dimstyle_handles.push(Some(handle));
        dimstyle_ctrl_entries.push(handle);
    }

    // Wire header index references to handles.
    if doc.header.version.has_table_directory() {
        db.header.clayer = resolve_table_index(&layer_handles, doc.vars.clayer);
    } else {
        db.header.clayer = layer_handles.first().copied().flatten();
    }
    if let Some(ts) = doc.vars.textstyle {
        db.header.textstyle = resolve_table_index(&style_handles, ts);
    }
    if let Some(clt) = doc.vars.celtype {
        db.header.celtype = resolve_ltype_index(&ltype_handles, clt, doc.header.version);
    }
    if let Some(un) = doc.vars.ucsname {
        db.header.ucsname = resolve_table_index(&ucs_handles, un);
    }
    if let Some(pun) = doc.vars.pucsname {
        db.header.pucsname = resolve_table_index(&ucs_handles, pun);
    }

    let resolve_ctx = EntityResolveCtx {
        doc,
        layer_handles: &layer_handles,
        ltype_handles: &ltype_handles,
        style_handles: &style_handles,
        dimstyle_handles: &dimstyle_handles,
        appid_handles: &appid_handles,
        block_handles: &block_handles,
    };

    let mut viewport_by_offset: HashMap<u32, u64> = HashMap::new();

    // Pre-allocate handles for block entities so polyline/insert child lists resolve.
    let block_ents: Vec<&LegacyEntity> = doc
        .block_entities
        .iter()
        .filter(|e| !e.common.erased)
        .collect();
    let erased_blocks = doc
        .block_entities
        .len()
        .checked_sub(block_ents.len())
        .ok_or_else(|| CodecError::Malformed("erased entity count underflow".into()))?;
    stats.erased_entities = stats
        .erased_entities
        .checked_add(erased_blocks)
        .ok_or_else(|| CodecError::Malformed("erased entity count overflow".into()))?;
    let mut block_ent_handles = Vec::with_capacity(block_ents.len());
    for ent in &block_ents {
        let h = match ent.common.handle.filter(|&h| h != 0) {
            Some(h) => h,
            None => alloc_handle()?,
        };
        block_ent_handles.push(h);
    }
    let block_links = compute_chain_links(&block_ents, &block_ent_handles);

    // Convert block definitions in BLOCKS before walking ENTITIES.
    let mut current_block: Option<(u64, ObjIdx)> = None;
    for (ord, ent) in block_ents.iter().enumerate() {
        if let LegacyEntityKind::Block {
            base_pt,
            name,
            xref_path,
        } = &ent.kind
        {
            let target = ent
                .common
                .offset
                .checked_sub(doc.header.blocks_start)
                .and_then(|rel| block_obj_by_offset.get(&rel).copied())
                .or_else(|| {
                    name.as_deref()
                        .and_then(|n| block_handle_by_name.get(n).copied())
                });
            current_block = target;
            if let Some((_, blk_idx)) = target {
                if let ObjectPayload::BlockHeader(ref mut entry) =
                    db.objects[blk_idx.index()].payload
                {
                    entry.base_point = *base_pt;
                    if xref_path.is_some() {
                        entry.xref_path.clone_from(xref_path);
                    }
                }
            }
        }
        let owner_handle = current_block.map_or(mspace_handle, |(h, _)| h);
        let handle = block_ent_handles[ord];
        let key = entity_key(ent, ord)?;
        if matches!(ent.kind, LegacyEntityKind::Viewport { .. }) {
            viewport_by_offset.insert(ent.common.offset, handle);
        }
        let record = build_entity_record(
            &resolve_ctx,
            &block_handle_by_name,
            ent,
            EntityRecordTarget {
                key,
                handle,
                owner_handle,
                chain: block_links.get(&ord),
            },
            &mut stats,
        )?;
        if let Some((_, blk_idx)) = current_block {
            if matches!(ent.kind, LegacyEntityKind::Block { .. }) {
                if let ObjectPayload::BlockHeader(ref mut entry) =
                    db.objects[blk_idx.index()].payload
                {
                    entry.block_entity = Some(handle);
                }
            } else if matches!(ent.kind, LegacyEntityKind::EndBlk) {
                if let ObjectPayload::BlockHeader(ref mut entry) =
                    db.objects[blk_idx.index()].payload
                {
                    entry.endblk_entity = Some(handle);
                }
            }
        }
        let is_endblk = matches!(ent.kind, LegacyEntityKind::EndBlk);
        db.push_object(ctx, record)?;
        bump(&mut stats.block_entities, "block entity count")?;
        if is_endblk {
            current_block = None;
        }
    }

    // Walk ENTITIES and EXTRAS in logical JUMP-resolved order.
    let logical_all = doc.logical_entity_order();
    let live_ents: Vec<&LegacyEntity> = logical_all
        .into_iter()
        .filter(|e| !e.common.erased)
        .collect();
    stats.erased_entities = stats
        .erased_entities
        .checked_add(
            doc.entities
                .iter()
                .chain(doc.extra_entities.iter())
                .filter(|e| e.common.erased)
                .count(),
        )
        .ok_or_else(|| CodecError::Malformed("erased entity count overflow".into()))?;
    let mut live_handles = Vec::with_capacity(live_ents.len());
    for ent in &live_ents {
        let h = match ent.common.handle.filter(|&h| h != 0) {
            Some(h) => h,
            None => alloc_handle()?,
        };
        live_handles.push(h);
    }
    let live_links = compute_chain_links(&live_ents, &live_handles);

    let mut inline_block_owner: Option<(u64, ObjIdx)> = None;
    for (ord, ent) in live_ents.iter().enumerate() {
        // Early R1.4 files define blocks inline inside ENTITIES.
        if !doc.header.version.has_table_directory() {
            if let LegacyEntityKind::Block {
                base_pt,
                name,
                xref_path,
            } = &ent.kind
            {
                let blk_handle = alloc_handle()?;
                let blk_key = ObjectKey::Legacy {
                    section: LEGACY_KEY_BLOCK_TABLE,
                    index: u32::try_from(ord)
                        .map_err(|_| CodecError::Malformed("block ordinal exceeds u32".into()))?,
                };
                let blk_name = name.clone().unwrap_or_default();
                let blk_idx = db.push_object(
                    ctx,
                    table_object_record(
                        blk_key,
                        blk_handle,
                        0x31,
                        TypeTag::Fixed("BLOCK_HEADER"),
                        None,
                        ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                            key: Some(blk_key),
                            name: blk_name.clone(),
                            base_point: *base_pt,
                            xref_path: xref_path.clone(),
                            flags: BLOCK_FLAG_LOADED,
                            ..BlockHeaderEntry::default()
                        })),
                    ),
                )?;
                block_handle_by_name.insert(blk_name, (blk_handle, blk_idx));
                block_ctrl_entries.push(blk_handle);
                inline_block_owner = Some((blk_handle, blk_idx));
            }
        }

        let owner_handle = if let Some((h, _)) = inline_block_owner {
            h
        } else if ent.common.in_paper_space {
            pspace_handle
        } else {
            mspace_handle
        };

        let handle = live_handles[ord];
        let key = entity_key(ent, ord)?;
        if matches!(ent.kind, LegacyEntityKind::Viewport { .. }) {
            viewport_by_offset.insert(ent.common.offset, handle);
        }
        let record = build_entity_record(
            &resolve_ctx,
            &block_handle_by_name,
            ent,
            EntityRecordTarget {
                key,
                handle,
                owner_handle,
                chain: live_links.get(&ord),
            },
            &mut stats,
        )?;
        if !doc.header.version.has_table_directory() {
            if let Some((_, blk_idx)) = inline_block_owner {
                if matches!(ent.kind, LegacyEntityKind::Block { .. }) {
                    if let ObjectPayload::BlockHeader(ref mut entry) =
                        db.objects[blk_idx.index()].payload
                    {
                        entry.block_entity = Some(handle);
                    }
                } else if matches!(ent.kind, LegacyEntityKind::EndBlk) {
                    if let ObjectPayload::BlockHeader(ref mut entry) =
                        db.objects[blk_idx.index()].payload
                    {
                        entry.endblk_entity = Some(handle);
                    }
                }
            }
        }
        let is_endblk = matches!(ent.kind, LegacyEntityKind::EndBlk);
        db.push_object(ctx, record)?;
        bump(&mut stats.live_entities, "live entity count")?;
        if is_endblk && !doc.header.version.has_table_directory() {
            inline_block_owner = None;
        }
    }

    // Emit VX table records linked to converted VIEWPORT entity handles.
    let mut vx_ctrl_entries = Vec::new();
    for vx in &doc.tables.vxs {
        if vx.common.erased {
            bump(&mut stats.erased_table_records, "erased table count")?;
            continue;
        }
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_VX_TABLE,
            index: u32::from(vx.common.index),
        };
        let viewport_handle = (vx.vport_entity_address != u32::MAX)
            .then(|| viewport_by_offset.get(&vx.vport_entity_address).copied())
            .flatten();
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                0x47,
                TypeTag::Fixed("VX_TABLE_RECORD"),
                None,
                ObjectPayload::Vx(Box::new(VxEntry {
                    key: Some(key),
                    name: vx.common.name.clone(),
                    flags: vx.common.flag,
                    is_on: vx.vport_entity_address != u32::MAX,
                    viewport_handle,
                })),
            ),
        )?;
        vx_ctrl_entries.push(handle);
    }

    // Emit control table objects after inline R1.4 blocks and VX records have registered.
    let controls = [
        (
            ControlKind::Block,
            0x30_u16,
            "BLOCK_CONTROL",
            block_ctrl_entries,
        ),
        (
            ControlKind::Layer,
            0x32,
            "LAYER_CONTROL",
            layer_ctrl_entries,
        ),
        (
            ControlKind::Style,
            0x34,
            "STYLE_CONTROL",
            style_ctrl_entries,
        ),
        (
            ControlKind::Ltype,
            0x38,
            "LTYPE_CONTROL",
            ltype_ctrl_entries,
        ),
        (ControlKind::View, 0x3C, "VIEW_CONTROL", view_ctrl_entries),
        (ControlKind::Ucs, 0x3E, "UCS_CONTROL", ucs_ctrl_entries),
        (
            ControlKind::Vport,
            0x40,
            "VPORT_CONTROL",
            vport_ctrl_entries,
        ),
        (
            ControlKind::AppId,
            0x42,
            "APPID_CONTROL",
            appid_ctrl_entries,
        ),
        (
            ControlKind::DimStyle,
            0x44,
            "DIMSTYLE_CONTROL",
            dimstyle_ctrl_entries,
        ),
        (ControlKind::Vx, 0x46, "VX_CONTROL", vx_ctrl_entries),
    ];
    for (ord, (kind, type_code, name, entries)) in controls.into_iter().enumerate() {
        let handle = alloc_handle()?;
        let key = ObjectKey::Legacy {
            section: LEGACY_KEY_CONTROL,
            index: u32::try_from(ord)
                .map_err(|_| CodecError::Malformed("control ordinal exceeds u32".into()))?,
        };
        match kind {
            ControlKind::Block => db.header.block_control = Some(handle),
            ControlKind::Layer => db.header.layer_control = Some(handle),
            ControlKind::Style => db.header.style_control = Some(handle),
            ControlKind::Ltype => db.header.ltype_control = Some(handle),
            ControlKind::View => db.header.view_control = Some(handle),
            ControlKind::Ucs => db.header.ucs_control = Some(handle),
            ControlKind::Vport => db.header.vport_control = Some(handle),
            ControlKind::AppId => db.header.appid_control = Some(handle),
            ControlKind::DimStyle => db.header.dimstyle_control = Some(handle),
            ControlKind::Vx => db.header.vx_control = Some(handle),
        }
        db.push_object(
            ctx,
            table_object_record(
                key,
                handle,
                type_code,
                TypeTag::Fixed(name),
                None,
                ObjectPayload::Control(ControlTable {
                    handle,
                    kind,
                    entries,
                    extra_handles: Vec::new(),
                }),
            ),
        )?;
    }

    if doc.header_crc_ok == Some(false) {
        losses.push(
            DwgLossCode::ContainerNoncanonical
                .note("legacy file header CRC-16 does not match computed checksum"),
        );
    }
    if doc.entities_sentinel_ok == Some(false) {
        losses.push(
            DwgLossCode::ContainerNoncanonical
                .note("legacy ENTITIES section is missing its expected begin sentinel"),
        );
    }
    for warn in &doc.warnings {
        if warn.contains("CRC-16") || warn.contains("sentinel") {
            losses.push(DwgLossCode::ContainerNoncanonical.note(warn.clone()));
        } else {
            losses.push(DwgLossCode::ObjectRecordMalformed.note(warn.clone()));
        }
    }

    db.finalize_references(ctx, losses)?;
    Ok((db, stats))
}

struct ChainLinks {
    children: Vec<u64>,
    seqend: u64,
}

fn compute_chain_links(ents: &[&LegacyEntity], handles: &[u64]) -> HashMap<usize, ChainLinks> {
    let mut links = HashMap::new();
    let mut active_parent: Option<(usize, Vec<u64>)> = None;
    for (idx, ent) in ents.iter().enumerate() {
        match &ent.kind {
            LegacyEntityKind::Polyline { has_vertex, .. } if *has_vertex => {
                active_parent = Some((idx, Vec::new()));
            }
            LegacyEntityKind::Insert { has_attribs, .. } if *has_attribs => {
                active_parent = Some((idx, Vec::new()));
            }
            LegacyEntityKind::Vertex { .. } | LegacyEntityKind::Attrib { .. } => {
                if let Some((_, ref mut children)) = active_parent {
                    children.push(handles[idx]);
                }
            }
            LegacyEntityKind::SeqEnd { .. } => {
                if let Some((parent_idx, children)) = active_parent.take() {
                    links.insert(
                        parent_idx,
                        ChainLinks {
                            children,
                            seqend: handles[idx],
                        },
                    );
                }
            }
            _ => {}
        }
    }
    if let Some((parent_idx, children)) = active_parent.take() {
        links.insert(
            parent_idx,
            ChainLinks {
                children,
                seqend: 0,
            },
        );
    }
    links
}

fn bump(counter: &mut usize, label: &'static str) -> Result<(), CodecError> {
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} overflow")))?;
    Ok(())
}

fn compute_synthetic_handle_base(doc: &LegacyDocument) -> Result<u64, CodecError> {
    let mut max_h = doc.vars.handseed.unwrap_or(0);
    for list in [&doc.entities, &doc.block_entities, &doc.extra_entities] {
        for ent in list {
            if let Some(h) = ent.common.handle {
                if h > max_h {
                    max_h = h;
                }
            }
        }
    }
    max_h
        .checked_add(1)
        .map(|v| v.max(1))
        .ok_or_else(|| CodecError::Malformed("synthetic legacy handle base overflow".into()))
}

fn populate_header_vars(dst: &mut HeaderVars, doc: &LegacyDocument) {
    let v = &doc.vars;
    dst.parsed = true;
    dst.lunits = Some(v.lunits);
    dst.luprec = Some(v.luprec);
    dst.aunits = v.aunits;
    dst.auprec = v.auprec;
    dst.ltscale = v.ltscale;
    dst.textsize = Some(v.textsize);
    dst.plinewid = v.plinewid;
    dst.pdmode = v.pdmode;
    dst.pdsize = v.pdsize;
    dst.tilemode = v.tilemode;
    dst.cecolor = Some(DwgColor {
        index: v.cecolor,
        ..DwgColor::default()
    });
    dst.handseed = v.handseed;
    dst.insbase = Some(v.insbase);
    dst.extmin = Some(v.extmin);
    dst.extmax = Some(v.extmax);
    dst.limmin = Some(v.limmin);
    dst.limmax = Some(v.limmax);
    dst.elevation = v.elevation;
    dst.ucsorg = v.ucsorg;
    dst.ucsxdir = v.ucsxdir;
    dst.ucsydir = v.ucsydir;
    dst.dimscale = v.dimscale;
    dst.dimtxt = v.dimtxt;
    dst.dimasz = v.dimasz;
    dst.pinsbase = v.pinsbase;
    dst.pextmin = v.pextmin;
    dst.pextmax = v.pextmax;
    dst.plimmin = v.plimmin;
    dst.plimmax = v.plimmax;
    dst.pelevation = v.pelevation;
    dst.pucsorg = v.pucsorg;
    dst.pucsxdir = v.pucsxdir;
    dst.pucsydir = v.pucsydir;
    dst.menu.clone_from(&v.menu);
}

fn table_object_record(
    key: ObjectKey,
    handle: u64,
    type_code: u16,
    _type_tag: TypeTag,
    owner: Option<u64>,
    payload: ObjectPayload,
) -> ObjectRecord {
    ObjectRecord {
        key,
        handle,
        type_code,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle,
            owner,
            ..CommonObjectData::default()
        })),
        payload,
        unconsumed_bits: 0,
    }
}

fn resolve_table_index(table: &[Option<u64>], raw_index: i16) -> Option<u64> {
    let idx = usize::try_from(raw_index).ok()?;
    table.get(idx).copied().flatten()
}

fn resolve_ltype_index(
    table: &[Option<u64>],
    raw_index: i16,
    version: LegacyVersion,
) -> Option<u64> {
    if version.has_r11_framing() {
        if raw_index == 32766 || raw_index == 32767 {
            return None;
        }
    } else if raw_index < 0 || raw_index == 255 || raw_index == 256 {
        return None;
    }
    resolve_table_index(table, raw_index)
}

fn entity_key(ent: &LegacyEntity, ord: usize) -> Result<ObjectKey, CodecError> {
    if let Some(h) = ent.common.handle.filter(|&h| h != 0) {
        return Ok(ObjectKey::Handle(h));
    }
    let section = match ent.common.section {
        LegacyEntitySection::Entities => LEGACY_KEY_ENTITIES,
        LegacyEntitySection::Blocks => LEGACY_KEY_BLOCKS,
        LegacyEntitySection::Extras => LEGACY_KEY_EXTRAS,
    };
    let index = u32::try_from(ord)
        .map_err(|_| CodecError::Malformed("legacy entity ordinal exceeds u32".into()))?;
    Ok(ObjectKey::Legacy { section, index })
}

fn legacy_entity_type_tag(kind: &LegacyEntityKind) -> (u16, TypeTag) {
    match kind {
        LegacyEntityKind::Line { .. } => (0x13, TypeTag::Fixed("LINE")),
        LegacyEntityKind::Point { .. } => (0x1B, TypeTag::Fixed("POINT")),
        LegacyEntityKind::Circle { .. } => (0x12, TypeTag::Fixed("CIRCLE")),
        LegacyEntityKind::Shape { .. } => (0x21, TypeTag::Fixed("SHAPE")),
        LegacyEntityKind::Repeat => (0, TypeTag::Fixed("REPEAT")),
        LegacyEntityKind::EndRep { .. } => (0, TypeTag::Fixed("ENDREP")),
        LegacyEntityKind::Text { .. } => (0x01, TypeTag::Fixed("TEXT")),
        LegacyEntityKind::Arc { .. } => (0x11, TypeTag::Fixed("ARC")),
        LegacyEntityKind::Trace { .. } => (0x20, TypeTag::Fixed("TRACE")),
        LegacyEntityKind::Load { .. } => (0, TypeTag::Fixed("LOAD")),
        LegacyEntityKind::Solid { .. } => (0x1F, TypeTag::Fixed("SOLID")),
        LegacyEntityKind::Block { .. } => (0x04, TypeTag::Fixed("BLOCK")),
        LegacyEntityKind::EndBlk => (0x05, TypeTag::Fixed("ENDBLK")),
        LegacyEntityKind::Insert {
            num_cols, num_rows, ..
        } => {
            if *num_cols > 1 || *num_rows > 1 {
                (0x08, TypeTag::Fixed("MINSERT"))
            } else {
                (0x07, TypeTag::Fixed("INSERT"))
            }
        }
        LegacyEntityKind::AttDef { .. } => (0x03, TypeTag::Fixed("ATTDEF")),
        LegacyEntityKind::Attrib { .. } => (0x02, TypeTag::Fixed("ATTRIB")),
        LegacyEntityKind::SeqEnd { .. } => (0x06, TypeTag::Fixed("SEQEND")),
        LegacyEntityKind::Jump { .. } => (0, TypeTag::Fixed("JUMP")),
        LegacyEntityKind::Polyline { kind, .. } => match kind {
            LegacyPolylineKind::Polyline2d => (0x0F, TypeTag::Fixed("POLYLINE_2D")),
            LegacyPolylineKind::Polyline3d => (0x10, TypeTag::Fixed("POLYLINE_3D")),
            LegacyPolylineKind::PolygonMesh => (0x1E, TypeTag::Fixed("POLYLINE_MESH")),
            LegacyPolylineKind::PolyFaceMesh => (0x1D, TypeTag::Fixed("POLYLINE_PFACE")),
        },
        LegacyEntityKind::Vertex { kind, .. } => match kind {
            LegacyVertexKind::Vertex2d => (0x0A, TypeTag::Fixed("VERTEX_2D")),
            LegacyVertexKind::Vertex3d => (0x0B, TypeTag::Fixed("VERTEX_3D")),
            LegacyVertexKind::MeshVertex => (0x0C, TypeTag::Fixed("VERTEX_MESH")),
            LegacyVertexKind::PolyFaceVertex => (0x0D, TypeTag::Fixed("VERTEX_PFACE")),
            LegacyVertexKind::PolyFaceFace => (0x0E, TypeTag::Fixed("VERTEX_PFACE_FACE")),
        },
        LegacyEntityKind::Line3d { .. } => (0x13, TypeTag::Fixed("3DLINE")),
        LegacyEntityKind::Face3d { .. } => (0x1C, TypeTag::Fixed("3DFACE")),
        LegacyEntityKind::Dimension { kind, .. } => match kind {
            LegacyDimensionKind::Linear => (0x15, TypeTag::Fixed("DIMENSION_LINEAR")),
            LegacyDimensionKind::Aligned => (0x16, TypeTag::Fixed("DIMENSION_ALIGNED")),
            LegacyDimensionKind::Ang3Pt => (0x17, TypeTag::Fixed("DIMENSION_ANG3PT")),
            LegacyDimensionKind::Ang2Ln => (0x18, TypeTag::Fixed("DIMENSION_ANG2LN")),
            LegacyDimensionKind::Radius => (0x19, TypeTag::Fixed("DIMENSION_RADIUS")),
            LegacyDimensionKind::Diameter => (0x1A, TypeTag::Fixed("DIMENSION_DIAMETER")),
            LegacyDimensionKind::Ordinate => (0x14, TypeTag::Fixed("DIMENSION_ORDINATE")),
            LegacyDimensionKind::Unknown(sub) => (0, TypeTag::Unknown(u16::from(*sub))),
        },
        LegacyEntityKind::Viewport { .. } => (0x22, TypeTag::Fixed("VIEWPORT")),
        LegacyEntityKind::Unknown { entity_type, .. } => {
            (*entity_type, TypeTag::Unknown(*entity_type))
        }
    }
}

fn convert_eed(eed: &LegacyEed, appid_handles: &[Option<u64>]) -> Vec<EedChunk> {
    let mut app_handle = RawHandle::default();
    for item in &eed.items {
        if let LegacyEedItem::AppIdIndex(idx) = *item {
            if let Some(Some(h)) = appid_handles.get(usize::from(idx)) {
                app_handle = RawHandle {
                    code: 5,
                    size: 8,
                    value: *h,
                };
            }
            break;
        }
    }
    vec![EedChunk {
        app_handle,
        bytes: eed.raw.clone(),
    }]
}

struct EntityResolveCtx<'a> {
    doc: &'a LegacyDocument,
    layer_handles: &'a [Option<u64>],
    ltype_handles: &'a [Option<u64>],
    style_handles: &'a [Option<u64>],
    dimstyle_handles: &'a [Option<u64>],
    appid_handles: &'a [Option<u64>],
    block_handles: &'a [Option<u64>],
}

fn translate_payload(
    rctx: &EntityResolveCtx<'_>,
    block_handle_by_name: &BTreeMap<String, (u64, ObjIdx)>,
    ent: &LegacyEntity,
    chain: Option<&ChainLinks>,
    target_block: Option<u64>,
    style_handle: Option<u64>,
    dimstyle_handle: Option<u64>,
) -> Option<ObjectPayload> {
    let thickness = ent.common.thickness.unwrap_or(0.0);
    let elevation = ent.common.elevation.unwrap_or(0.0);
    let owned_vertices = |links: Option<&ChainLinks>| match links {
        Some(l) => OwnedVertices::List {
            handles: l.children.clone(),
            seqend: l.seqend,
        },
        None => OwnedVertices::List {
            handles: Vec::new(),
            seqend: 0,
        },
    };
    Some(match &ent.kind {
        LegacyEntityKind::Line {
            start,
            end,
            extrusion,
        } => ObjectPayload::Slice(Box::new(LineEntity {
            start: *start,
            end: *end,
            thickness,
            extrusion: *extrusion,
        })),
        LegacyEntityKind::Line3d {
            start,
            end,
            extrusion,
        } => ObjectPayload::Slice(Box::new(LineEntity {
            start: *start,
            end: *end,
            thickness: 0.0,
            extrusion: *extrusion,
        })),
        LegacyEntityKind::Point {
            position,
            extrusion,
            x_angle,
        } => ObjectPayload::Slice(Box::new(PointEntity {
            position: *position,
            thickness,
            extrusion: *extrusion,
            x_angle: *x_angle,
        })),
        LegacyEntityKind::Circle {
            center,
            radius,
            extrusion,
        } => ObjectPayload::Slice(Box::new(CircleEntity {
            center_ocs: *center,
            radius: *radius,
            thickness,
            extrusion: *extrusion,
        })),
        LegacyEntityKind::Arc {
            center,
            radius,
            start_angle,
            end_angle,
            extrusion,
        } => ObjectPayload::Slice(Box::new(ArcEntity {
            center_ocs: *center,
            radius: *radius,
            thickness,
            extrusion: *extrusion,
            start_angle: *start_angle,
            end_angle: *end_angle,
        })),
        LegacyEntityKind::Shape {
            ins_pt,
            scale,
            style_id,
            rotation,
            width_factor,
            oblique_angle,
            extrusion,
            ..
        } => ObjectPayload::Slice(Box::new(LooksObject::Shape(Box::new(ShapeObject {
            ins_pt: *ins_pt,
            scale: *scale,
            rotation: *rotation,
            width_factor: *width_factor,
            oblique_angle: *oblique_angle,
            thickness,
            style_id: *style_id,
            extrusion: *extrusion,
            style_handle,
        })))),
        LegacyEntityKind::Text {
            ins_pt,
            height,
            text,
            rotation,
            width_factor,
            oblique_angle,
            generation,
            horiz_align,
            vert_align,
            alignment_pt,
            extrusion,
            ..
        } => ObjectPayload::Slice(Box::new(TextData {
            elevation: ent.common.elevation.unwrap_or(ins_pt[2]),
            ins_pt: [ins_pt[0], ins_pt[1]],
            align_pt: alignment_pt.unwrap_or([ins_pt[0], ins_pt[1]]),
            extrusion: *extrusion,
            thickness,
            oblique: *oblique_angle,
            rotation: *rotation,
            height: *height,
            width_factor: *width_factor,
            text: text.clone(),
            generation: u16::from(*generation),
            horiz_align: u16::from(*horiz_align),
            vert_align: u16::from(*vert_align),
            style_handle: style_handle.unwrap_or(0),
        })),
        LegacyEntityKind::Trace {
            corners,
            elevation: ent_elev,
            extrusion,
        } => ObjectPayload::Slice(Box::new(SolidTraceEntity {
            is_trace: true,
            thickness,
            elevation: ent_elev.unwrap_or(elevation),
            corners_ocs: *corners,
            extrusion: *extrusion,
        })),
        LegacyEntityKind::Solid {
            corners,
            elevation: ent_elev,
            extrusion,
        } => ObjectPayload::Slice(Box::new(SolidTraceEntity {
            is_trace: false,
            thickness,
            elevation: ent_elev.unwrap_or(elevation),
            corners_ocs: *corners,
            extrusion: *extrusion,
        })),
        LegacyEntityKind::Block { name, .. } => ObjectPayload::Slice(Box::new(BlockEntityData {
            name: name.clone().unwrap_or_default(),
        })),
        LegacyEntityKind::EndBlk => ObjectPayload::Slice(Box::new(EndBlkData)),
        LegacyEntityKind::SeqEnd { .. } => ObjectPayload::Slice(Box::new(SeqEndData)),
        LegacyEntityKind::Insert {
            block_index,
            block_name,
            ins_pt,
            scale,
            rotation,
            num_cols,
            num_rows,
            col_spacing,
            row_spacing,
            has_attribs,
            extrusion,
        } => {
            let bh = target_block
                .or_else(|| {
                    block_index.and_then(|idx| resolve_table_index(rctx.block_handles, idx))
                })
                .or_else(|| {
                    block_name
                        .as_deref()
                        .and_then(|n| block_handle_by_name.get(n).map(|&(h, _)| h))
                })
                .unwrap_or(0);
            let (attribs, seqend) = match chain {
                Some(l) => (l.children.clone(), (l.seqend != 0).then_some(l.seqend)),
                None => (Vec::new(), None),
            };
            let insert = InsertData {
                ins_pt: *ins_pt,
                scale: *scale,
                rotation: *rotation,
                extrusion: *extrusion,
                has_attribs: *has_attribs || !attribs.is_empty(),
                block_header: bh,
                first_attrib: attribs.first().copied(),
                last_attrib: attribs.last().copied(),
                attribs,
                seqend,
            };
            if *num_cols > 1 || *num_rows > 1 {
                ObjectPayload::Slice(Box::new(MinsertData {
                    insert,
                    num_cols: *num_cols,
                    num_rows: *num_rows,
                    col_spacing: *col_spacing,
                    row_spacing: *row_spacing,
                }))
            } else {
                ObjectPayload::Slice(Box::new(insert))
            }
        }
        LegacyEntityKind::AttDef {
            ins_pt,
            height,
            default_value,
            prompt,
            tag,
            att_flags,
            rotation,
            ..
        } => ObjectPayload::Slice(Box::new(AttributeEntityData {
            is_definition: true,
            ins_pt: *ins_pt,
            height: *height,
            rotation: *rotation,
            text_value: default_value.clone(),
            tag: tag.clone(),
            prompt: Some(prompt.clone()),
            flags: *att_flags,
            field_length: 0,
            lock_position: None,
            is_locked_in_block: None,
            keep_duplicate_records: None,
            style_handle,
            mtext_type: None,
            has_embedded_mtext: false,
        })),
        LegacyEntityKind::Attrib {
            ins_pt,
            height,
            value,
            tag,
            att_flags,
            rotation,
            ..
        } => ObjectPayload::Slice(Box::new(AttributeEntityData {
            is_definition: false,
            ins_pt: *ins_pt,
            height: *height,
            rotation: *rotation,
            text_value: value.clone(),
            tag: tag.clone(),
            prompt: None,
            flags: *att_flags,
            field_length: 0,
            lock_position: None,
            is_locked_in_block: None,
            keep_duplicate_records: None,
            style_handle,
            mtext_type: None,
            has_embedded_mtext: false,
        })),
        LegacyEntityKind::Polyline {
            kind,
            flags,
            start_width,
            end_width,
            extrusion,
            num_m_verts,
            num_n_verts,
            m_density,
            n_density,
            curve_type,
            ..
        } => {
            let vertices = owned_vertices(chain);
            match kind {
                LegacyPolylineKind::Polyline2d => {
                    ObjectPayload::Slice(Box::new(Polyline2dEntity {
                        flags: u16::from(*flags),
                        curve_type: *curve_type,
                        start_width: *start_width,
                        end_width: *end_width,
                        thickness,
                        elevation,
                        extrusion: *extrusion,
                        vertices,
                    }))
                }
                LegacyPolylineKind::Polyline3d => {
                    ObjectPayload::Slice(Box::new(Polyline3dEntity {
                        curve_type: u8::try_from((*curve_type).min(255)).unwrap_or(0),
                        flags: *flags,
                        vertices,
                    }))
                }
                LegacyPolylineKind::PolygonMesh => {
                    ObjectPayload::Slice(Box::new(PolylineMeshEntity {
                        flags: u16::from(*flags),
                        curve_type: *curve_type,
                        num_m: *num_m_verts,
                        num_n: *num_n_verts,
                        m_density: *m_density,
                        n_density: *n_density,
                        vertices,
                    }))
                }
                LegacyPolylineKind::PolyFaceMesh => {
                    ObjectPayload::Slice(Box::new(PolylinePfaceEntity {
                        num_verts: *num_m_verts,
                        num_faces: *num_n_verts,
                        vertices,
                    }))
                }
            }
        }
        LegacyEntityKind::Vertex {
            kind,
            point,
            start_width,
            end_width,
            bulge,
            flags,
            tangent_dir,
            face_indices,
        } => {
            let pt = point.unwrap_or([0.0, 0.0, 0.0]);
            match kind {
                LegacyVertexKind::Vertex2d => ObjectPayload::Slice(Box::new(Vertex2dEntity {
                    flags: *flags,
                    point_ocs: pt,
                    start_width: *start_width,
                    end_width: *end_width,
                    bulge: *bulge,
                    id: 0,
                    tangent_dir: *tangent_dir,
                })),
                LegacyVertexKind::Vertex3d => ObjectPayload::Slice(Box::new(Vertex3dEntity {
                    flags: *flags,
                    point: pt,
                })),
                LegacyVertexKind::MeshVertex => ObjectPayload::Slice(Box::new(VertexMeshEntity {
                    flags: *flags,
                    point: pt,
                })),
                LegacyVertexKind::PolyFaceVertex => {
                    ObjectPayload::Slice(Box::new(VertexPfaceEntity {
                        flags: *flags,
                        point: pt,
                    }))
                }
                LegacyVertexKind::PolyFaceFace => {
                    ObjectPayload::Slice(Box::new(VertexPfaceFaceEntity {
                        indices: *face_indices,
                    }))
                }
            }
        }
        LegacyEntityKind::Face3d {
            corners,
            invis_flags,
        } => ObjectPayload::Slice(Box::new(Face3dEntity {
            corners: *corners,
            invis_flags: *invis_flags,
        })),
        LegacyEntityKind::Dimension {
            kind,
            def_pt,
            text_midpt,
            clone_ins_pt,
            dim_flag,
            user_text,
            pt13,
            pt14,
            pt15,
            pt16,
            dim_rotation,
            oblique_angle,
            text_rotation,
            leader_len,
            extrusion,
            ..
        } => {
            let common = DimCommon {
                class_version: None,
                extrusion: *extrusion,
                text_midpt: *text_midpt,
                elevation,
                flag1: *dim_flag,
                user_text: user_text.clone().unwrap_or_default(),
                text_rotation: *text_rotation,
                horiz_dir: 0.0,
                ins_scale: [1.0, 1.0, 1.0],
                ins_rotation: 0.0,
                attachment: None,
                lspace_style: None,
                lspace_factor: None,
                act_measurement: None,
                flip_arrow1: false,
                flip_arrow2: false,
                clone_ins_pt: clone_ins_pt.unwrap_or([0.0, 0.0]),
                dimstyle_handle: dimstyle_handle.unwrap_or(0),
                block_handle: target_block.unwrap_or(0),
            };
            let p13 = pt13.unwrap_or([0.0, 0.0, 0.0]);
            let p14 = pt14.unwrap_or([0.0, 0.0, 0.0]);
            let p15 = pt15.unwrap_or([0.0, 0.0, 0.0]);
            let variant = match kind {
                LegacyDimensionKind::Linear => DimVariant::Linear {
                    xline1_pt: p13,
                    xline2_pt: p14,
                    def_pt: *def_pt,
                    oblique_angle: *oblique_angle,
                    dim_rotation: *dim_rotation,
                },
                LegacyDimensionKind::Aligned => DimVariant::Aligned {
                    xline1_pt: p13,
                    xline2_pt: p14,
                    def_pt: *def_pt,
                    oblique_angle: *oblique_angle,
                },
                LegacyDimensionKind::Ang3Pt => DimVariant::Ang3Pt {
                    def_pt: *def_pt,
                    xline1_pt: p13,
                    xline2_pt: p14,
                    center_pt: p15,
                },
                LegacyDimensionKind::Ang2Ln => DimVariant::Ang2Ln {
                    arc_pt: pt16.unwrap_or([0.0, 0.0]),
                    xline1_start: p13,
                    xline1_end: p14,
                    xline2_start: p15,
                    def_pt: *def_pt,
                },
                LegacyDimensionKind::Radius => DimVariant::Radius {
                    def_pt: *def_pt,
                    first_arc_pt: p15,
                    leader_len: *leader_len,
                },
                LegacyDimensionKind::Diameter => DimVariant::Diameter {
                    first_arc_pt: p15,
                    def_pt: *def_pt,
                    leader_len: *leader_len,
                },
                LegacyDimensionKind::Ordinate => DimVariant::Ordinate {
                    def_pt: *def_pt,
                    feature_pt: p13,
                    leader_endpt: p14,
                    flag2: *dim_flag,
                },
                LegacyDimensionKind::Unknown(_) => return None,
            };
            ObjectPayload::Slice(Box::new(DimensionData { common, variant }))
        }
        LegacyEntityKind::Viewport {
            center,
            width,
            height,
            ..
        } => ObjectPayload::Slice(Box::new(ViewportData {
            center: *center,
            width: *width,
            height: *height,
            view_target: [0.0, 0.0, 0.0],
            view_dir: [0.0, 0.0, 1.0],
            view_twist: 0.0,
            view_size: *height,
            lens_length: 50.0,
            front_z: 0.0,
            back_z: 0.0,
            view_center: [0.0, 0.0],
            status_flag: 0,
            style_sheet: String::new(),
            render_mode: 0,
            frozen_layers: Vec::new(),
            clip_boundary: None,
            named_ucs: None,
            base_ucs: None,
        })),
        LegacyEntityKind::Repeat
        | LegacyEntityKind::EndRep { .. }
        | LegacyEntityKind::Load { .. }
        | LegacyEntityKind::Jump { .. }
        | LegacyEntityKind::Unknown { .. } => return None,
    })
}

#[derive(Clone, Copy)]
struct EntityRecordTarget<'a> {
    key: ObjectKey,
    handle: u64,
    owner_handle: u64,
    chain: Option<&'a ChainLinks>,
}

fn build_entity_record(
    rctx: &EntityResolveCtx<'_>,
    block_handle_by_name: &BTreeMap<String, (u64, ObjIdx)>,
    ent: &LegacyEntity,
    target: EntityRecordTarget<'_>,
    stats: &mut LegacyModelStats,
) -> Result<ObjectRecord, CodecError> {
    let EntityRecordTarget {
        key,
        handle,
        owner_handle,
        chain,
    } = target;
    let doc = rctx.doc;
    let layer_handles = rctx.layer_handles;
    let ltype_handles = rctx.ltype_handles;
    let style_handles = rctx.style_handles;
    let dimstyle_handles = rctx.dimstyle_handles;
    let appid_handles = rctx.appid_handles;
    let block_handles = rctx.block_handles;
    let (type_code, type_tag) = legacy_entity_type_tag(&ent.kind);
    let layer_handle = if doc.header.version.has_table_directory() {
        resolve_table_index(layer_handles, ent.common.layer_index)
    } else {
        layer_handles.first().copied().flatten()
    };
    let (ltype_flags, ltype_handle) = match ent.common.ltype_index {
        None => (0_u8, None),
        Some(raw) if doc.header.version.has_r11_framing() && raw == 32767 => (0, None),
        Some(raw) if doc.header.version.has_r11_framing() && raw == 32766 => (1, None),
        Some(raw) if !doc.header.version.has_r11_framing() && (raw == -1 || raw == 255) => {
            (1, None)
        }
        Some(raw) if !doc.header.version.has_r11_framing() && (raw == -2 || raw == 256) => {
            (0, None)
        }
        Some(raw) => match resolve_table_index(ltype_handles, raw) {
            Some(h) => (3, Some(h)),
            None => (0, None),
        },
    };
    let target_block = match &ent.kind {
        LegacyEntityKind::Insert {
            block_index,
            block_name,
            ..
        } => block_index
            .and_then(|idx| resolve_table_index(block_handles, idx))
            .or_else(|| {
                block_name
                    .as_deref()
                    .and_then(|n| block_handle_by_name.get(n).map(|&(h, _)| h))
            }),
        LegacyEntityKind::Dimension { block_index, .. } => {
            resolve_table_index(block_handles, *block_index)
        }
        _ => None,
    };
    let style_handle = match &ent.kind {
        LegacyEntityKind::Text { style_index, .. }
        | LegacyEntityKind::AttDef { style_index, .. }
        | LegacyEntityKind::Attrib { style_index, .. }
        | LegacyEntityKind::Shape { style_index, .. } => {
            style_index.and_then(|idx| resolve_table_index(style_handles, i16::from(idx)))
        }
        _ => None,
    };
    let dimstyle_handle = match &ent.kind {
        LegacyEntityKind::Dimension { dimstyle_index, .. } => {
            dimstyle_index.and_then(|idx| resolve_table_index(dimstyle_handles, idx))
        }
        _ => None,
    };
    let color = DwgColor {
        index: ent.common.color_index.map_or(256, u16::from),
        ..DwgColor::default()
    };
    let eed = match ent.common.eed.as_ref() {
        Some(e) => {
            bump(&mut stats.eed_records, "eed record count")?;
            convert_eed(e, appid_handles)
        }
        None => Vec::new(),
    };

    if matches!(ent.kind, LegacyEntityKind::Viewport { .. }) {
        bump(&mut stats.viewport_entities, "viewport entity count")?;
    }

    let payload = match translate_payload(
        rctx,
        block_handle_by_name,
        ent,
        chain,
        target_block,
        style_handle,
        dimstyle_handle,
    ) {
        Some(typed) => typed,
        None => {
            let name = type_tag.name().into_owned();
            let count = stats.unmapped_entity_types.entry(name).or_insert(0);
            *count = count.checked_add(1).ok_or_else(|| {
                CodecError::Malformed("unmapped entity type count overflow".into())
            })?;
            ObjectPayload::Unparsed
        }
    };

    let unconsumed_bits = ent
        .common
        .trailing_bytes
        .checked_mul(8)
        .ok_or_else(|| CodecError::Malformed("trailing bit count overflow".into()))?;
    Ok(ObjectRecord {
        key,
        handle,
        type_code,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle,
            entmode: if ent.common.section == LegacyEntitySection::Blocks {
                0
            } else if ent.common.in_paper_space {
                1
            } else {
                2
            },
            owner: Some(owner_handle),
            layer: layer_handle,
            color,
            ltype_scale: 1.0,
            ltype_flags,
            ltype: ltype_handle,
            eed,
            ..CommonEntityData::default()
        })),
        payload,
        unconsumed_bits,
    })
}
