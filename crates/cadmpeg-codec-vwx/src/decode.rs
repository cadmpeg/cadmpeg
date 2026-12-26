// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` `.vwx` document decode.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::{CadIr, SourceFidelity};
use memchr::memmem;

use crate::container::{self, BodyCompression, BodyEndianness, HeaderKind};
use crate::dialect;
use crate::loss::VwxLossCode;
use crate::records::{RecordHeaderLayout, RecordTree};
use crate::shapes;
use crate::snappy::{self, ExpandOutcome};
use crate::structure::{self, StructureInputs};
use crate::tables::{self, DocumentTables};

/// Base work allowance for unpacking and walking a `Vectorworks` body stream;
/// larger inputs scale with physical input byte length.
// resource-cap: MAX_BODY_SCAN_WORK = 4
const MAX_BODY_SCAN_WORK: usize = 256 * 1024;

/// Maximum distinct `Parasolid` schema tokens retained in `SourceMeta`.
// resource-cap: MAX_PARASOLID_SCHEMAS = 4
const MAX_PARASOLID_SCHEMAS: usize = 256;

/// Maximum byte length of a `SCH_*` `Parasolid` schema token.
// resource-cap: MAX_SCHEMA_TOKEN_LEN = 1
const MAX_SCHEMA_TOKEN_LEN: usize = 64;

/// Maximum forward scan window from `PS\0\0` to `TRANSMIT FILE`.
// resource-cap: MAX_PARASOLID_HEADER_WINDOW = 1
const MAX_PARASOLID_HEADER_WINDOW: usize = 256;

const PARASOLID_MAGIC: &[u8] = b"PS\x00\x00";
const PARASOLID_TRANSMIT_MARKER: &[u8] = b"TRANSMIT FILE";
const PARASOLID_SCHEMA_PREFIX: &[u8] = b"SCH_";
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Default)]
struct PayloadInventory {
    parasolid_stream_count: u64,
    parasolid_schemas: BTreeSet<String>,
    png_image_count: u64,
    capped: bool,
}

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("vwx", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = container::declared_entries(&opened.header);

    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.header_kind"),
        opened.header.kind.label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.version_banner"),
        opened.header.version_banner.clone(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.format_version"),
        opened.header.format_version.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.body_endianness"),
        opened.header.endianness.label(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.compression"),
        opened.header.compression.label(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("vwx.doc_header_len"),
        opened.header.doc_header_len.to_string(),
    );
    if let Some(build) = &opened.header.build {
        attributes.insert(cadmpeg_core::nonblank_const!("vwx.build"), build.clone());
    }
    if let Some(framing) = opened.snappy_framing {
        attributes.insert(
            cadmpeg_core::nonblank_const!("vwx.snappy_block_count"),
            framing.block_count.to_string(),
        );
    }

    let mut ir = CadIr::empty();
    let mut source_fidelity = SourceFidelity::for_root(root);
    let mut transferred = false;
    ir.up_axis = Some(UpAxis::Z);
    let mut parsed_doc_header = None;

    if opened.header.kind == HeaderKind::Modern148 {
        let doc_len = opened.doc_view.window().len();
        if tables::doc_header_layout_verified(opened.header.format_version, doc_len) {
            match tables::parse_doc_header(ctx, opened.doc_view)? {
                Ok(doc_header) => {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.primary_unit"),
                        doc_header.primary_units.name.clone(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.angle_unit"),
                        doc_header.angle_unit.label().to_owned(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.user_origin_mm_x"),
                        doc_header.user_origin_mm[0].to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.user_origin_mm_y"),
                        doc_header.user_origin_mm[1].to_string(),
                    );
                    if let Some(length) = doc_header.primary_units.to_length_symbol() {
                        let mut root_def = ProductDefinition::root(
                            root_definition_id(),
                            ExternalDocument::default(),
                        );
                        root_def.units = Some(UnitSystem {
                            length,
                            angle: doc_header.angle_unit.to_unit_symbol(),
                            mass: None,
                            time: None,
                        });
                        ir.model.product_definitions.push(root_def);
                    }
                    parsed_doc_header = Some(doc_header);
                }
                Err(loss) => losses.push(loss),
            }
        } else {
            losses.push(VwxLossCode::LayoutUnsupported.note(format!(
                "document header layout (length 0x{doc_len:x}) for format version {} is not verified",
                opened.header.format_version
            )));
        }
    }

    if !ctx.container_only() && opened.header.kind == HeaderKind::Modern148 {
        if opened.header.endianness != BodyEndianness::Little {
            losses.push(VwxLossCode::LayoutUnsupported.note(format!(
                "body endianness flags 0x{:04x} are not yet supported",
                opened.header.body_flags
            )));
        } else if let Some(layout) =
            RecordHeaderLayout::for_format_version(opened.header.format_version)
        {
            attributes.insert(
                cadmpeg_core::nonblank_const!("vwx.record_header_len"),
                layout.header_len().to_string(),
            );
            let work = WorkBudget::new(MAX_BODY_SCAN_WORK.max(root.window().len()));
            let unpacked: Option<View<'_>> = match opened.header.compression {
                BodyCompression::Uncompressed => Some(opened.body_raw),
                BodyCompression::SnappyBlocks => {
                    match snappy::decompress_stream(ctx, opened.body_raw, &work)? {
                        ExpandOutcome::Expanded(view) => Some(view),
                        ExpandOutcome::Unreadable(reason) => {
                            losses.push(VwxLossCode::BodyUnreadable.note(reason));
                            None
                        }
                        ExpandOutcome::WorkCapped => {
                            losses.push(VwxLossCode::BodyScanCapped.note(
                                "Snappy body expansion reached its work bound; body records were not scanned",
                            ));
                            None
                        }
                    }
                }
                BodyCompression::LegacyUnspecified => None,
                BodyCompression::Unknown(flag) => {
                    losses.push(VwxLossCode::BodyUnreadable.note(format!(
                        "unsupported Vectorworks body compression flag {flag}"
                    )));
                    None
                }
            };

            if let Some(body_view) = unpacked {
                let tree = RecordTree::parse(ctx, body_view, layout, &work)?;
                let walk = tree.walk_report();
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.record_count"),
                    tree.len().to_string(),
                );
                if walk.tree_anomalies > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.tree_anomalies"),
                        walk.tree_anomalies.to_string(),
                    );
                    let detail = walk
                        .first_tree_anomaly
                        .clone()
                        .unwrap_or_else(|| "parent address anomaly".to_owned());
                    losses.push(VwxLossCode::RecordTreeAnomaly.note(format!(
                        "{} record tree parent-address anomaly(ies): {detail}",
                        walk.tree_anomalies
                    )));
                }
                if let Some(err) = &walk.error {
                    losses.push(VwxLossCode::RecordTruncated.note(err.describe()));
                }
                if walk.work_capped {
                    losses.push(VwxLossCode::BodyScanCapped.note(
                        "body record walk reached its work bound; record tree may be incomplete",
                    ));
                }

                let mut doc_tables =
                    DocumentTables::parse(ctx, &tree, opened.header.format_version, &work)?;
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.root_record_count"),
                    tree.roots().count().to_string(),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.name_count"),
                    doc_tables.names.len().to_string(),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.ref_table_slots"),
                    doc_tables.ref_table.slot_count().to_string(),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.ref_table_declared"),
                    doc_tables.ref_table.declared_count().to_string(),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.class_count"),
                    doc_tables.classes.len().to_string(),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.layer_count"),
                    doc_tables.layers.len().to_string(),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.palette_count"),
                    doc_tables.palette.len().to_string(),
                );
                if !doc_tables.palette.is_empty() {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.palette_in_use"),
                        doc_tables.palette.in_use().to_string(),
                    );
                    let mut class_colors_resolved = 0_u64;
                    for class in &doc_tables.classes {
                        if doc_tables.palette.color(class.fill_palette_idx).is_some()
                            && doc_tables.palette.color(class.pen_palette_idx).is_some()
                        {
                            class_colors_resolved =
                                class_colors_resolved.checked_add(1).ok_or_else(|| {
                                    CodecError::Malformed("class color counter overflow".into())
                                })?;
                        }
                    }
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.class_colors_resolved"),
                        class_colors_resolved.to_string(),
                    );
                }
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.user_data_count"),
                    doc_tables.user_data_count.to_string(),
                );
                let mut root_ud_tags = BTreeSet::new();
                for root_idx in tree.roots() {
                    if let Some(rec) = tree.get(root_idx) {
                        if rec.rec_type() == crate::records::kind::USER_DATA {
                            if let Some(ud) = crate::tables::UserData::parse(rec.payload()) {
                                let tag = ud.logical_tag();
                                if tag.iter().all(u8::is_ascii_graphic) {
                                    if let Ok(s) = std::str::from_utf8(&tag) {
                                        root_ud_tags.insert(s.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
                if !root_ud_tags.is_empty() {
                    let joined = root_ud_tags.into_iter().collect::<Vec<_>>().join(",");
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.root_user_data_tags"),
                        joined,
                    );
                }
                let mut layer_child_checks_ok = 0_u64;
                let mut layer_refs_indexed = 0_u64;
                for layer in &doc_tables.layers {
                    if doc_tables.ref_table.get(layer.ref_num).is_some()
                        && tree
                            .record_by_ref(layer.ref_num)
                            .is_some_and(|rec| rec.index() == layer.record_index)
                    {
                        layer_refs_indexed =
                            layer_refs_indexed.checked_add(1).ok_or_else(|| {
                                CodecError::Malformed("layer ref counter overflow".into())
                            })?;
                    }
                    for child_idx in tree.children(layer.record_index) {
                        if tree.layer_of(child_idx) == Some(layer.record_index) {
                            layer_child_checks_ok =
                                layer_child_checks_ok.checked_add(1).ok_or_else(|| {
                                    CodecError::Malformed("layer child counter overflow".into())
                                })?;
                        }
                    }
                }
                if layer_refs_indexed > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.layer_refs_indexed"),
                        layer_refs_indexed.to_string(),
                    );
                }
                if layer_child_checks_ok > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.layer_child_count"),
                        layer_child_checks_ok.to_string(),
                    );
                }
                losses.extend(std::mem::take(&mut doc_tables.losses));

                let (wire_bodies, features, sketches) = shapes::decode_shapes_and_steps(
                    ctx,
                    &tree,
                    &doc_tables,
                    opened.header.format_version,
                    &work,
                    &mut ir,
                    &mut losses,
                )?;
                if wire_bodies > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.wire_body_count"),
                        wire_bodies.to_string(),
                    );
                }
                if features > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.feature_count"),
                        features.to_string(),
                    );
                }
                if sketches > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.sketch_count"),
                        sketches.to_string(),
                    );
                }

                structure::decode_structure(
                    &StructureInputs {
                        ctx,
                        tree: &tree,
                        doc_header: parsed_doc_header.as_ref(),
                        tables: &doc_tables,
                        format_version: opened.header.format_version,
                        solid_hints: &[],
                        work: &work,
                    },
                    &mut ir,
                    &mut losses,
                )?;

                crate::sheets::project(
                    &crate::sheets::ProjectEnv {
                        ctx,
                        token,
                        tree: &tree,
                        tables: &doc_tables,
                        format_version: opened.header.format_version,
                        work: &work,
                    },
                    &mut ir,
                    &mut losses,
                )?;

                let solids_outcome = crate::solids::decode_solids(
                    ctx,
                    &tree,
                    opened.header.format_version,
                    &work,
                    &mut ir,
                    &mut source_fidelity,
                    &mut losses,
                )?;
                transferred = solids_outcome.has_geometry;
                if solids_outcome.emitted_body_count > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.emitted_body_count"),
                        solids_outcome.emitted_body_count.to_string(),
                    );
                }
                if solids_outcome.emitted_mesh_count > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.emitted_mesh_count"),
                        solids_outcome.emitted_mesh_count.to_string(),
                    );
                }
                if !solids_outcome.emitted.is_empty() {
                    let mut linked_symdef = 0_u64;
                    let mut linked_layer = 0_u64;
                    let mut linked_ids = 0_u64;
                    let mut body_ids = Vec::new();
                    for entry in &solids_outcome.emitted {
                        let has_identity = entry.uuid != [0_u8; 16]
                            || entry.ref_num != 0
                            || entry.record_index > 0;
                        let has_target = match &entry.geometry {
                            crate::solids::EmittedGeometry::Body(id) => {
                                body_ids.push(id.clone());
                                !id.as_str().is_empty()
                            }
                            crate::solids::EmittedGeometry::Tessellation(id) => {
                                !id.as_str().is_empty()
                            }
                        };
                        if has_identity && has_target && (entry.rec_type > 0 || entry.class_num > 0)
                        {
                            linked_ids += 1;
                        }
                        if entry.owner_layer_record.is_some() {
                            linked_layer += 1;
                        }
                        if entry.owner_symdef_record.is_some() {
                            linked_symdef += 1;
                        }
                    }
                    if !body_ids.is_empty() {
                        if ir.model.product_definitions.is_empty() {
                            ir.model.product_definitions.push(ProductDefinition::root(
                                root_definition_id(),
                                ExternalDocument::default(),
                            ));
                        }
                        if let Some(root_def) = ir.model.product_definitions.first_mut() {
                            root_def.bodies.extend(body_ids);
                        }
                    }
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.emitted_linked_count"),
                        linked_ids.to_string(),
                    );
                    if linked_layer > 0 {
                        attributes.insert(
                            cadmpeg_core::nonblank_const!("vwx.emitted_layer_linked_count"),
                            linked_layer.to_string(),
                        );
                    }
                    if linked_symdef > 0 {
                        attributes.insert(
                            cadmpeg_core::nonblank_const!("vwx.emitted_symdef_count"),
                            linked_symdef.to_string(),
                        );
                    }
                }

                let inv = inventory_payloads(&tree, &work)?;
                attributes.insert(
                    cadmpeg_core::nonblank_const!("vwx.parasolid_stream_count"),
                    inv.parasolid_stream_count.to_string(),
                );
                if !inv.parasolid_schemas.is_empty() {
                    let schemas = inv
                        .parasolid_schemas
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(",");
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.parasolid_schemas"),
                        schemas,
                    );
                }
                if inv.png_image_count > 0 {
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.png_image_count"),
                        inv.png_image_count.to_string(),
                    );
                }
                if inv.capped {
                    losses.push(VwxLossCode::BodyScanCapped.note(
                        "body payload scan reached its work bound; counts may be incomplete",
                    ));
                }
                if inv.parasolid_stream_count > 0 && !transferred {
                    losses.push(VwxLossCode::BodiesPending.note(format!(
                        "{} embedded Parasolid transmit stream(s) found; B-rep body decoding is pending",
                        inv.parasolid_stream_count
                    )));
                }
                if walk.record_count > 0 {
                    losses.push(VwxLossCode::ScenePending.note(format!(
                        "{} Vectorworks body record(s) found; scene object decoding is pending",
                        walk.record_count
                    )));
                }
            }
        } else {
            losses.push(VwxLossCode::LayoutUnsupported.note(format!(
                "record header layout for format version {} is not verified",
                opened.header.format_version
            )));
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(declared),
        attributes,
    ));
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn inventory_payloads(
    tree: &RecordTree<'_>,
    work: &WorkBudget,
) -> Result<PayloadInventory, CodecError> {
    let mut inv = PayloadInventory::default();
    let ps_finder = memmem::Finder::new(PARASOLID_MAGIC);
    let transmit_finder = memmem::Finder::new(PARASOLID_TRANSMIT_MARKER);
    let schema_finder = memmem::Finder::new(PARASOLID_SCHEMA_PREFIX);
    let png_finder = memmem::Finder::new(PNG_SIGNATURE);

    for rec in tree.iter() {
        let payload = rec.payload();
        for offset in ps_finder.find_iter(payload) {
            if !work.charge() {
                inv.capped = true;
                return Ok(inv);
            }
            let window_end = offset
                .checked_add(MAX_PARASOLID_HEADER_WINDOW)
                .map_or(payload.len(), |end| end.min(payload.len()));
            if let Some(window) = payload.get(offset..window_end) {
                if transmit_finder.find(window).is_some() {
                    inv.parasolid_stream_count =
                        inv.parasolid_stream_count.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("Parasolid stream counter overflow".into())
                        })?;
                }
            }
        }

        for offset in schema_finder.find_iter(payload) {
            if !work.charge() {
                inv.capped = true;
                return Ok(inv);
            }
            if let Some(token) = parse_schema_token(payload, offset) {
                if inv.parasolid_schemas.len() < MAX_PARASOLID_SCHEMAS {
                    inv.parasolid_schemas.insert(token);
                }
            }
        }

        for _offset in png_finder.find_iter(payload) {
            if !work.charge() {
                inv.capped = true;
                return Ok(inv);
            }
            inv.png_image_count = inv
                .png_image_count
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("PNG image counter overflow".into()))?;
        }
    }

    Ok(inv)
}

fn parse_schema_token(payload: &[u8], start: usize) -> Option<String> {
    if let Some(prev_idx) = start.checked_sub(1) {
        if let Some(&prev) = payload.get(prev_idx) {
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                return None;
            }
        }
    }
    let max_end = start
        .checked_add(MAX_SCHEMA_TOKEN_LEN)
        .map_or(payload.len(), |end| end.min(payload.len()));
    let tail = payload.get(start..max_end)?;
    let len = tail
        .iter()
        .take_while(|&&byte| byte.is_ascii_alphanumeric() || byte == b'_')
        .count();
    let token_bytes = tail.get(..len)?;
    let text = std::str::from_utf8(token_bytes).ok()?;
    let rest = text.strip_prefix("SCH_")?;
    let mut parts = rest.split('_');
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next()?;
    if first.is_empty()
        || second.is_empty()
        || third.is_empty()
        || parts.any(str::is_empty)
        || !third.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(text.to_owned())
}
