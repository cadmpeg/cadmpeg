// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` `.vwx` document decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};
use memchr::memmem;

use crate::container::{self, BodyCompression, BodyEndianness, HeaderKind};
use crate::dialect;
use crate::loss::VwxLossCode;
use crate::records::{RecordHeaderLayout, RecordTree};
use crate::shapes;
use crate::snappy::{self, ExpandOutcome};
use crate::structure::{self, OwnerHintTarget, SolidOwnerHint, StructureInputs};
use crate::tables::{self, DocumentTables, LayerKind};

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
use cadmpeg_ir::assets::PNG_MAGIC as PNG_SIGNATURE;

#[derive(Debug, Default)]
struct PayloadInventory {
    parasolid_stream_count: u64,
    parasolid_schemas: BTreeSet<String>,
    png_image_count: u64,
    capped: bool,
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
    let mut given_up: Vec<GivenUpPart> = Vec::new();
    ir.up_axis = Some(UpAxis::Z);
    let mut parsed_doc_header = None;

    if opened.header.kind == HeaderKind::Modern148 {
        let doc_len = opened.doc_view.window().len();
        if tables::doc_header_layout_verified(opened.header.format_version, doc_len) {
            match ctx.run_part(|| tables::parse_doc_header(ctx, opened.doc_view))? {
                Ok(Ok(doc_header)) => {
                    let [origin_x, origin_y] = doc_header.user_origin_mm;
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
                        origin_x.to_string(),
                    );
                    attributes.insert(
                        cadmpeg_core::nonblank_const!("vwx.user_origin_mm_y"),
                        origin_y.to_string(),
                    );
                    if let Some(length) = doc_header.primary_units.to_length_symbol() {
                        let mut root_def = ProductDefinition::root(
                            dialect::root_definition_id(),
                            ExternalDocument::default(),
                        );
                        root_def.units = Some(UnitSystem {
                            angle: doc_header.angle_unit.to_unit_symbol(),
                            ..UnitSystem::new(length)
                        });
                        ir.model.product_definitions.push(root_def);
                    }
                    if doc_header.legacy_text_unverified {
                        losses.push(VwxLossCode::RecordFieldsIncomplete.note(
                            "legacy document header contains non-ASCII text with no declared codepage; decoded as Latin-1",
                        ));
                    }
                    parsed_doc_header = Some(doc_header);
                }
                Ok(Err(loss)) => losses.push(loss),
                Err(error) => {
                    let part = Part::new("vwx", "doc-header", opened.doc_view, [ArenaClass::Model]);
                    given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                }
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
            if matches!(opened.header.format_version, 200..=202) {
                losses.push(VwxLossCode::LayoutUnsupported.note(format!(
                    "record header layout for format version {} is unverified; reading with the format 203+ layout",
                    opened.header.format_version
                )));
            }
            attributes.insert(
                cadmpeg_core::nonblank_const!("vwx.record_header_len"),
                layout.header_len().to_string(),
            );
            let work = WorkBudget::new(MAX_BODY_SCAN_WORK.max(root.window().len()));
            let unpacked: Option<View<'_>> = match opened.header.compression {
                BodyCompression::Uncompressed => Some(opened.body_raw),
                BodyCompression::SnappyBlocks => {
                    match ctx.run_part(|| snappy::decompress_stream(ctx, opened.body_raw, &work))? {
                        Ok(ExpandOutcome::Expanded(view)) => Some(view),
                        Ok(ExpandOutcome::Unreadable(reason)) => {
                            losses.push(VwxLossCode::BodyUnreadable.note(reason));
                            None
                        }
                        Ok(ExpandOutcome::WorkCapped) => {
                            losses.push(VwxLossCode::BodyScanCapped.note(
                                "Snappy body expansion reached its work bound; body records were not scanned",
                            ));
                            None
                        }
                        Err(error) => {
                            let part = Part::new(
                                "vwx",
                                "body-stream",
                                opened.body_raw,
                                [ArenaClass::Model, ArenaClass::Design],
                            );
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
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
                let tree =
                    match ctx.run_part(|| RecordTree::parse(ctx, body_view, layout, &work))? {
                        Ok(tree) => Some(tree),
                        Err(error) => {
                            let part = Part::new(
                                "vwx",
                                "record-tree",
                                opened.body_raw,
                                [ArenaClass::Model, ArenaClass::Design],
                            );
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                            None
                        }
                    };
                if let Some(tree) = tree {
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

                    let doc_tables = match ctx.run_part(|| {
                        DocumentTables::parse(ctx, &tree, opened.header.format_version, &work)
                    })? {
                        Ok(doc_tables) => Some(doc_tables),
                        Err(error) => {
                            let part = Part::new(
                                "vwx",
                                "document-tables",
                                opened.body_raw,
                                [ArenaClass::Model],
                            );
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                            None
                        }
                    };
                    if let Some(mut doc_tables) = doc_tables {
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
                                            CodecError::Malformed(
                                                "class color counter overflow".into(),
                                            )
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
                                    if let Some(ud) = crate::tables::UserData::parse(rec.payload())
                                    {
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
                                            CodecError::Malformed(
                                                "layer child counter overflow".into(),
                                            )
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

                        let skip_layers: BTreeSet<u32> = doc_tables
                            .layers
                            .iter()
                            .filter(|l| l.kind != LayerKind::Design || l.is_private)
                            .map(|l| l.record_index)
                            .collect();

                        let solids_outcome = match ctx.run_part(|| {
                            crate::solids::decode_solids(
                                &crate::solids::SolidsInputs {
                                    ctx,
                                    tree: &tree,
                                    skip_layers: &skip_layers,
                                    format_version: opened.header.format_version,
                                    work: &work,
                                },
                                &mut ir,
                                &mut source_fidelity,
                                &mut losses,
                            )
                        })? {
                            Ok(outcome) => outcome,
                            Err(error) => {
                                losses.push(
                                    Cause::Unreadable
                                        .of(&error)
                                        .note(format!("3D solids decode failed: {error}")),
                                );
                                crate::solids::SolidsOutcome::default()
                            }
                        };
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
                        let mut solid_hints: Vec<SolidOwnerHint> = Vec::new();
                        if !solids_outcome.emitted.is_empty() {
                            let mut linked_symdef = 0_u64;
                            let mut linked_layer = 0_u64;
                            for entry in &solids_outcome.emitted {
                                match &entry.geometry {
                                    crate::solids::EmittedGeometry::Body(id) => {
                                        solid_hints.push(SolidOwnerHint {
                                            record_index: entry.record_index,
                                            target: OwnerHintTarget::Body(id.clone()),
                                        });
                                    }
                                    crate::solids::EmittedGeometry::Tessellation(id) => {
                                        solid_hints.push(SolidOwnerHint {
                                            record_index: entry.record_index,
                                            target: OwnerHintTarget::Tessellation(id.clone()),
                                        });
                                    }
                                }
                                if entry.owner_layer_record.is_some() {
                                    linked_layer =
                                        linked_layer.checked_add(1).ok_or_else(|| {
                                            CodecError::Malformed(
                                                "linked layer counter overflow".into(),
                                            )
                                        })?;
                                }
                                if entry.owner_symdef_record.is_some() {
                                    linked_symdef =
                                        linked_symdef.checked_add(1).ok_or_else(|| {
                                            CodecError::Malformed(
                                                "linked symdef counter overflow".into(),
                                            )
                                        })?;
                                }
                            }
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

                        let shapes_outcome = match ctx.run_part(|| {
                            shapes::decode_shapes_and_steps(
                                &shapes::ShapesInputs {
                                    ctx,
                                    tree: &tree,
                                    tables: &doc_tables,
                                    solids_emitted: &solids_outcome.emitted,
                                    format_version: opened.header.format_version,
                                    work: &work,
                                },
                                &mut ir,
                                &mut losses,
                            )
                        })? {
                            Ok(outcome) => outcome,
                            Err(error) => {
                                losses.push(
                                    Cause::Unreadable
                                        .of(&error)
                                        .note(format!("shapes and steps decode failed: {error}")),
                                );
                                shapes::ShapesOutcome {
                                    wire_bodies: 0,
                                    sketches: 0,
                                    owner_hints: Vec::new(),
                                }
                            }
                        };
                        if shapes_outcome.wire_bodies > 0 {
                            attributes.insert(
                                cadmpeg_core::nonblank_const!("vwx.wire_body_count"),
                                shapes_outcome.wire_bodies.to_string(),
                            );
                        }
                        if !ir.design.features.is_empty() {
                            attributes.insert(
                                cadmpeg_core::nonblank_const!("vwx.feature_count"),
                                ir.design.features.len().to_string(),
                            );
                        }
                        if shapes_outcome.sketches > 0 {
                            attributes.insert(
                                cadmpeg_core::nonblank_const!("vwx.sketch_count"),
                                shapes_outcome.sketches.to_string(),
                            );
                        }
                        solid_hints.extend(shapes_outcome.owner_hints);

                        let structure_outcome = match ctx.run_part(|| {
                            structure::decode_structure(
                                &StructureInputs {
                                    ctx,
                                    tree: &tree,
                                    doc_header: parsed_doc_header.as_ref(),
                                    tables: &doc_tables,
                                    format_version: opened.header.format_version,
                                    solid_hints: &solid_hints,
                                    work: &work,
                                },
                                &mut ir,
                                &mut losses,
                            )
                        })? {
                            Ok(outcome) => outcome,
                            Err(error) => {
                                losses.push(
                                    Cause::Unreadable
                                        .of(&error)
                                        .note(format!("structure decode failed: {error}")),
                                );
                                structure::StructureOutcome {
                                    embedded_119_records: BTreeSet::new(),
                                }
                            }
                        };
                        shapes::reconcile_scope_bodies(&mut ir);

                        if let Err(error) = ctx.run_part(|| {
                            crate::sheets::project(
                                &crate::sheets::ProjectEnv {
                                    ctx,
                                    token,
                                    tree: &tree,
                                    tables: &doc_tables,
                                    embedded_119_records: &structure_outcome.embedded_119_records,
                                    format_version: opened.header.format_version,
                                    work: &work,
                                },
                                &mut ir,
                                &mut losses,
                            )
                        })? {
                            losses.push(
                                Cause::Unreadable
                                    .of(&error)
                                    .note(format!("sheets projection failed: {error}")),
                            );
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
                        if solids_outcome.undecoded_parasolid_streams > 0 {
                            losses.push(VwxLossCode::BodiesPending.note(format!(
                                "{} embedded Parasolid transmit stream(s) remain undecoded",
                                solids_outcome.undecoded_parasolid_streams
                            )));
                        }
                        let unread_records = count_unread_records(&tree)?;
                        if !unread_records.is_empty() {
                            let total: u64 =
                                unread_records.values().try_fold(0_u64, |acc, &n| {
                                    acc.checked_add(n).ok_or_else(|| {
                                        CodecError::Malformed("unread record total overflow".into())
                                    })
                                })?;
                            let detail = unread_records
                                .iter()
                                .map(|(rt, n)| format!("{rt}={n}"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            losses.push(VwxLossCode::ScenePending.note(format!(
                        "{total} Vectorworks record(s) of unread type(s) remain unparsed: {detail}"
                    )));
                        }
                    }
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
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    if ctx.replaced_text() {
        losses.push(VwxLossCode::TextReplaced.note(
            "a stored string holds a UTF-16 code unit that does not decode; U+FFFD stands for it",
        ));
    }
    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn count_unread_records(tree: &RecordTree<'_>) -> Result<BTreeMap<u8, u64>, CodecError> {
    use crate::records::kind;
    let mut unread: BTreeMap<u8, u64> = BTreeMap::new();
    for rec in tree.iter() {
        let rt = rec.rec_type();
        let handled = matches!(
            rt,
            kind::END
                | kind::LINE
                | kind::RECTANGLE
                | kind::OVAL
                | kind::POLYGON
                | kind::ARC
                | kind::LOCUS_3D
                | kind::TEXT
                | kind::GROUP
                | kind::ROUNDED_RECTANGLE
                | 14 // placed bitmap
                | kind::SYMBOL
                | kind::SYMBOL_DEFINITION
                | kind::LOCUS
                | kind::WORKSHEET
                | 19 // material (reported via VW-05)
                | kind::POLYLINE
                | kind::EXTRUDE
                | kind::POLYGON_3D
                | kind::LAYER
                | kind::REF_TABLE
                | kind::SWEEP
                | kind::MULTIPLE_EXTRUDE
                | kind::MESH
                | kind::MESH_FACE
                | kind::PROFILE_GRID
                | kind::VIEW
                | kind::RECORD_FORMAT
                | kind::RECORD
                | kind::SAVED_VIEW
                | kind::NAME_LIST
                | 56 // worksheet placement
                | kind::CLASS_LIST
                | 60 // worksheet subrow
                | kind::DIMENSION
                | kind::HATCH
                | kind::WALL
                | kind::SLAB
                | 74 // font table (read by sheets::annotations)
                | kind::USER_DATA
                | 83 // roof
                | kind::CSG_SOLID
                | kind::POLY_MESH
                | kind::PLUG_IN_OBJECT
                | 92 // symbol folder
                | 93 // shader bitmap container
                | kind::CLASS
                | kind::SOLID
                | kind::LINE_TYPE
                | kind::TEXTURE
                | 108 // tile
                | 109 // text style
                | 110 // associative constraint (reported via ConstraintUnread)
                | kind::NURBS_CURVE
                | 112 // print paper dimensions (intentionally skipped; see §7.2)
                | kind::NURBS_SURFACE
                | kind::BODY
                | kind::BITMAP_FILL
                | kind::GRADIENT
                | kind::VIEWPORT
        );
        if !handled {
            let entry = unread.entry(rt).or_default();
            *entry = entry
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("unread record counter overflow".into()))?;
        }
    }
    Ok(unread)
}

fn inventory_payloads(
    tree: &RecordTree<'_>,
    work: &WorkBudget,
) -> Result<PayloadInventory, CodecError> {
    let mut inv = PayloadInventory::default();
    let ps_finder = memmem::Finder::new(PARASOLID_MAGIC);
    let transmit_finder = memmem::Finder::new(PARASOLID_TRANSMIT_MARKER);
    let schema_finder = memmem::Finder::new(PARASOLID_SCHEMA_PREFIX);
    let png_finder = memmem::Finder::new(&PNG_SIGNATURE);

    for rec in tree.iter() {
        let payload = rec.payload();
        // Keep a single monotonic transmit-marker cursor so dense `PS\0\0` bytes
        // cannot trigger repeated 256-byte window scans (O(n) total per payload).
        let mut next_tx: Option<usize> = None;
        for offset in ps_finder.find_iter(payload) {
            if !work.charge() {
                inv.capped = true;
                return Ok(inv);
            }
            let window_end = offset
                .checked_add(MAX_PARASOLID_HEADER_WINDOW)
                .map_or(payload.len(), |end| end.min(payload.len()));
            if next_tx.is_none_or(|tx| tx < offset) {
                let Some(tail) = payload.get(offset..) else {
                    break;
                };
                match transmit_finder.find(tail) {
                    Some(rel) => next_tx = offset.checked_add(rel),
                    None => break,
                }
            }
            if next_tx.is_some_and(|tx| tx < window_end) {
                inv.parasolid_stream_count =
                    inv.parasolid_stream_count.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("Parasolid stream counter overflow".into())
                    })?;
            }
        }

        let mut schema_skip_until = 0_usize;
        for offset in schema_finder.find_iter(payload) {
            if offset < schema_skip_until {
                continue;
            }
            if !work.charge() {
                inv.capped = true;
                return Ok(inv);
            }
            if let Some(token) = parse_schema_token(payload, offset) {
                schema_skip_until = offset.checked_add(token.len()).unwrap_or(payload.len());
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

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::loss::VwxLossCode;
    use crate::records::{kind, RecordHeaderLayout};
    use crate::test_support::{build_doc_header, build_record, build_vwx, VwxFixtureSpec};
    use crate::VwxCodec;

    #[test]
    fn count_unread_records_excludes_types_42_74_and_112() {
        let layout = RecordHeaderLayout::V200;
        let mut body = Vec::new();
        body.extend_from_slice(&build_record(
            layout,
            kind::PROFILE_GRID,
            0,
            0,
            0x1000,
            [0; 16],
            &[0; 8],
        ));
        body.extend_from_slice(&build_record(layout, 74, 0, 0, 0x1000, [0; 16], &[0; 2]));
        body.extend_from_slice(&build_record(layout, 112, 0, 0, 0x1000, [0; 16], &[0; 8]));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            0x1000,
            [0; 16],
            &[0; 8],
        ));
        let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
        let file = build_vwx(&VwxFixtureSpec {
            version_banner: "VectorWorks 210",
            format_version: 210,
            doc_header_override: Some(&doc_hdr),
            body_bytes: &body,
            ..VwxFixtureSpec::default()
        });
        let decoded = VwxCodec
            .decode(&mut Cursor::new(&file), &DecodeOptions::default())
            .unwrap();
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|l| VwxLossCode::ScenePending.matches(l)),
            "unexpected losses: {:#?}",
            decoded.report().losses
        );
    }

    #[test]
    fn snappy_part_limit_preserves_header_metadata_without_aborting() {
        use cadmpeg_core::decode::{DecodePolicy, ResourceLimits};

        let blk =
            crate::test_support::snappy_block_from_literal(b"0123456789abcdefghijklmnopqrstuvwxyz");
        let mut body = Vec::new();
        body.extend_from_slice(&u32::try_from(blk.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&blk);
        let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
        let file = build_vwx(&VwxFixtureSpec {
            version_banner: "VectorWorks 210",
            format_version: 210,
            compression: 1,
            doc_header_override: Some(&doc_hdr),
            body_bytes: &body,
            ..VwxFixtureSpec::default()
        });
        let options = DecodeOptions {
            policy: DecodePolicy {
                limits: ResourceLimits {
                    max_decompressed_bytes_per_expand: 4,
                    ..ResourceLimits::default()
                },
                ..DecodePolicy::default()
            },
            ..DecodeOptions::default()
        };
        let decoded = VwxCodec
            .decode(&mut Cursor::new(&file), &options)
            .expect("part-scoped snappy limit must preserve header metadata");
        let meta = decoded.ir().source.as_ref().expect("source metadata");
        assert_eq!(
            meta.attributes.get("vwx.header_kind").map(String::as_str),
            Some("modern-148")
        );
        assert_eq!(
            meta.attributes.get("vwx.primary_unit").map(String::as_str),
            Some("Millimeters")
        );
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| VwxLossCode::BodyUnreadable.matches(l)));
    }
}
