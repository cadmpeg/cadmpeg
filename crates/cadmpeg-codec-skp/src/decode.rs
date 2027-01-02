// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` `.skp` document decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::Asset;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{CadIr, SourceFidelity};
use cadmpeg_ir::{SourceMeta, StreamName};

use crate::classic::{self, ClassicThumbnail};
use crate::container::{self, insert_attribute, OpenedKind};
use crate::dialect;
use crate::geometry;
use crate::ids::preview_asset_id;
use crate::looks;
use crate::loss::SkpLossCode;
use crate::model::{self, SkpModel};
use crate::notes;
use crate::structure;
use crate::vff;

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let skp_dialect = opened.dialect();
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = vec![(
        cadmpeg_core::nonblank_const!("skp_version"),
        opened.preamble.version.clone(),
    )];

    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("skp.format"),
        skp_dialect.format_label().to_owned(),
    );
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("skp.version"),
        opened.preamble.version.clone(),
    );

    let mut ir = CadIr::empty();
    let mut given_up = Vec::new();
    let retain_model = !ctx.container_only() && ctx.depth().scope().holds(ArenaClass::Model);

    match opened.kind {
        OpenedKind::Classic { header, root } => {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("skp.guid"),
                model::format_guid_uuid(header.model_guid),
            );
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("skp.saved_path"),
                header.saved_path.clone(),
            );
            if header.saved_timestamp != 0 {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("skp.saved_timestamp"),
                    header.saved_timestamp.to_string(),
                );
            }

            let scan = classic::scan_structure(root, &header);
            if scan.version_map.capped {
                losses.push(SkpLossCode::VersionMapCapped.note(
                    "classic CVersionMap scan reached its local work cap; trailing classes omitted",
                ));
            } else if !scan.version_map.terminated {
                losses.push(SkpLossCode::VersionMapUnreadable.note(
                    "classic CVersionMap ended before reaching End-Of-Version-Map terminator",
                ));
            }
            if scan.version_map.entry_count > 0 {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("skp.version_map_entries"),
                    scan.version_map.entry_count.to_string(),
                );
                declared.push((
                    cadmpeg_core::nonblank_const!("version_map_entries"),
                    scan.version_map.entry_count.to_string(),
                ));
            }

            if retain_model {
                match scan.thumbnail {
                    ClassicThumbnail::Absent => {}
                    ClassicThumbnail::Image { view, mime } => {
                        let name = match mime {
                            "image/jpeg" => "CDib.jpg",
                            "image/tiff" => "CDib.tiff",
                            "image/bmp" => "CDib.bmp",
                            "image/webp" => "CDib.webp",
                            "image/gif" => "CDib.gif",
                            _ => "CDib.png",
                        };
                        if let Err(error) = ctx.run_part(|| {
                            embed_preview_image(
                                ctx,
                                name,
                                view.window(),
                                mime,
                                &mut ir,
                                &mut losses,
                            )
                        })? {
                            given_up.push(
                                ctx.give_up_part(
                                    Part::new(
                                        FORMAT_ID,
                                        "preview-thumbnail",
                                        view,
                                        [ArenaClass::Model],
                                    )
                                    .named(name)
                                    .digest_only(),
                                    Cause::Unreadable,
                                    error,
                                )?,
                            );
                        }
                    }
                    ClassicThumbnail::Unreadable(reason) => {
                        losses.push(SkpLossCode::ThumbnailUnreadable.note(reason));
                    }
                }
            }

            if !ctx.container_only() {
                match ctx.run_part(|| {
                    classic::read_model(ctx, root, &header, &opened.preamble.version, &mut losses)
                })? {
                    Ok(mut skp_model) => {
                        if let Some(units) = structure::length_unit_name(&skp_model) {
                            insert_attribute(
                                &mut attributes,
                                cadmpeg_core::nonblank_const!("skp.units"),
                                units.to_owned(),
                            );
                        }
                        if let Err(error) = ctx.run_part(|| {
                            convert_model(ctx, token, &mut skp_model, &mut ir, &mut losses)
                        })? {
                            given_up.push(
                                ctx.give_up_part(
                                    Part::new(
                                        FORMAT_ID,
                                        "model-conversion",
                                        root,
                                        [ArenaClass::Model, ArenaClass::Design],
                                    )
                                    .named("model_stream")
                                    .digest_only(),
                                    Cause::Unreadable,
                                    error,
                                )?,
                            );
                        }
                    }
                    Err(error) => {
                        given_up.push(
                            ctx.give_up_part(
                                Part::new(
                                    FORMAT_ID,
                                    "classic-model-stream",
                                    root,
                                    [ArenaClass::Model, ArenaClass::Design],
                                )
                                .named("model_stream")
                                .digest_only(),
                                Cause::Unreadable,
                                error,
                            )?,
                        );
                    }
                }
            }
        }
        OpenedKind::Vff { header, snapshot } => {
            declared.push((
                cadmpeg_core::nonblank_const!("vff_major"),
                header.vff_major.to_string(),
            ));
            declared.push((
                cadmpeg_core::nonblank_const!("vff_minor"),
                header.vff_minor.to_string(),
            ));
            declared.push((
                cadmpeg_core::nonblank_const!("zip_offset"),
                header.zip_offset.to_string(),
            ));
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("skp.vff_version"),
                format!("{}.{}", header.vff_major, header.vff_minor),
            );

            let mut material_members = 0usize;
            let mut style_members = 0usize;
            for entry in snapshot.entries() {
                if entry.name.starts_with("materials/") && entry.name.ends_with("/material.xml") {
                    if let Some(next) = material_members.checked_add(1) {
                        material_members = next;
                    }
                } else if entry.name.starts_with("styles/") && entry.name.ends_with("/style.xml") {
                    if let Some(next) = style_members.checked_add(1) {
                        style_members = next;
                    }
                }
            }
            if material_members > 0 {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("skp.material_members"),
                    material_members.to_string(),
                );
            }
            if style_members > 0 {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("skp.style_members"),
                    style_members.to_string(),
                );
            }

            if !ctx.container_only() {
                let meta = match ctx.run_part(|| vff::read_meta_dat(ctx, &snapshot, &mut losses))? {
                    Ok(meta) => meta,
                    Err(error) => {
                        given_up.push(ctx.give_up_part(
                            named_part("meta-dat", vff::META_DAT_MEMBER, root, [ArenaClass::Model]),
                            Cause::Unreadable,
                            error,
                        )?);
                        None
                    }
                };
                if let Some(meta) = &meta {
                    record_vff_meta(meta, &mut attributes);
                    if meta.scan_capped {
                        losses.push(SkpLossCode::MetadataScanCapped.note(
                            "`meta/meta.dat` TLV walk reached its local work cap; metadata may be incomplete",
                        ));
                    }
                }

                if retain_model {
                    let preview = ctx.run_part(|| {
                        vff::read_preview_thumbnail(ctx, &snapshot, meta.as_ref(), &mut losses)
                    })?;
                    match preview {
                        Ok(Some(preview)) => {
                            if let Err(error) = ctx.run_part(|| {
                                embed_preview_image(
                                    ctx,
                                    &preview.name,
                                    preview.bytes.as_slice(),
                                    preview.mime,
                                    &mut ir,
                                    &mut losses,
                                )
                            })? {
                                given_up.push(ctx.give_up_part(
                                    named_part(
                                        "preview-thumbnail",
                                        &preview.name,
                                        root,
                                        [ArenaClass::Model],
                                    ),
                                    Cause::Unreadable,
                                    error,
                                )?);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            given_up.push(ctx.give_up_part(
                                named_part(
                                    "preview-thumbnail",
                                    vff::DEFAULT_PREVIEW_THUMBNAIL,
                                    root,
                                    [ArenaClass::Model],
                                ),
                                Cause::Unreadable,
                                error,
                            )?);
                        }
                    }
                }

                let model_result = ctx.run_part(|| {
                    vff::read_vff_model(
                        ctx,
                        &snapshot,
                        &opened.preamble.version,
                        &header,
                        meta.as_ref(),
                        &mut losses,
                    )
                })?;
                match model_result {
                    Ok(Some((mut skp_model, summary))) => {
                        insert_attribute(
                            &mut attributes,
                            cadmpeg_core::nonblank_const!("skp.model_sections"),
                            summary.section_count.to_string(),
                        );
                        if !attributes.contains_key(&cadmpeg_core::nonblank_const!("skp.units")) {
                            if let Some(units) = structure::length_unit_name(&skp_model) {
                                insert_attribute(
                                    &mut attributes,
                                    cadmpeg_core::nonblank_const!("skp.units"),
                                    units.to_owned(),
                                );
                            }
                        }
                        if summary.scan_capped {
                            losses.push(SkpLossCode::ModelScanCapped.note(
                                "`model.dat` top-level TLV section scan reached its local work cap",
                            ));
                        }
                        if let Err(error) = ctx.run_part(|| {
                            convert_model(ctx, token, &mut skp_model, &mut ir, &mut losses)
                        })? {
                            given_up.push(ctx.give_up_part(
                                named_part(
                                    "model-conversion",
                                    vff::MODEL_DAT_MEMBER,
                                    root,
                                    [ArenaClass::Model, ArenaClass::Design],
                                ),
                                Cause::Unreadable,
                                error,
                            )?);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        given_up.push(ctx.give_up_part(
                            named_part(
                                "model-dat",
                                vff::MODEL_DAT_MEMBER,
                                root,
                                [ArenaClass::Model, ArenaClass::Design],
                            ),
                            Cause::Unreadable,
                            error,
                        )?);
                    }
                }
            }
        }
    }

    sort_ir_arenas(&mut ir);

    ir.source = Some(SourceMeta::classified(
        dialect::layers(skp_dialect, declared),
        attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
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

const FORMAT_ID: &str = "skp";

fn named_part<'a>(
    kind: &'static str,
    name: &str,
    root: View<'a>,
    holds: impl IntoIterator<Item = ArenaClass>,
) -> Part<'a> {
    let part = Part::new(FORMAT_ID, kind, root, holds)
        .named(name)
        .digest_only();
    match StreamName::try_from(name.to_owned()) {
        Ok(stream) => part.in_stream(stream),
        Err(_) => part,
    }
}

/// Shared neutral IR conversion sequence used identically by both `skp:classic`
/// and `skp:vff`: normalise entity IDs, then run geometry, structure, looks,
/// notes, and late entity attributes.
fn convert_model(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    model: &mut SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let retain_model = !ctx.container_only() && ctx.depth().scope().holds(ArenaClass::Model);
    let retain_design = !ctx.container_only() && ctx.depth().scope().holds(ArenaClass::Design);
    if !retain_model && !retain_design {
        return Ok(());
    }

    model::normalise::normalise_entity_ids(ctx, model, losses)?;

    geometry::emit(ctx, model, ir, losses)?;
    if retain_model {
        structure::apply_structure(ctx, model, ir, losses)?;
        looks::apply(ctx, token, model, ir, losses)?;
    } else if retain_design {
        ensure_design_root_definition(ctx, model, ir)?;
    }
    notes::emit_notes(ctx, model, ir, losses)?;
    if retain_model {
        structure::emit_late_entity_attributes(ctx, model, ir, losses)?;
    }
    Ok(())
}

fn ensure_design_root_definition(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let has_datums = model.axes.is_some()
        || model.definitions.iter().any(|def| {
            !def.guide_lines.is_empty()
                || !def.guide_points.is_empty()
                || !def.section_planes.is_empty()
        });
    if has_datums {
        structure::ensure_root_definition(ctx, ir)?;
    }
    Ok(())
}

pub(crate) fn sort_ir_arenas(ir: &mut CadIr) {
    ir.geometry
        .bodies
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .regions
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .shells
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .faces
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .loops
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .coedges
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .edges
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .vertices
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .points
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .surfaces
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.geometry
        .curves
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .product_definitions
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .occurrences
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .presentation_layers
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .appearances
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .appearance_bindings
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .attributes
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .assets
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .pmi
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .drawings
        .sort_unstable_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
}

fn record_vff_meta(meta: &vff::VffMetaSummary, attributes: &mut BTreeMap<NonBlankString, String>) {
    if let Some(guid) = meta.model_guid {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.guid"),
            model::format_guid_uuid(guid),
        );
    }
    if let Some(app_version) = &meta.app_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.meta_version"),
            app_version.clone(),
        );
    }
    if let (Some(major), Some(minor)) = (meta.schema_major, meta.schema_minor) {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.schema_version"),
            format!("{major}.{minor}"),
        );
    }
    if let Some(units) = &meta.units_name {
        let canonical = structure::canonical_unit_name(units).unwrap_or(units.as_str());
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.units"),
            canonical.to_owned(),
        );
    }
    if let Some(path) = &meta.saved_path {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.saved_path"),
            path.clone(),
        );
    }
    if let Some(client) = &meta.last_saved_by {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.last_saved_by"),
            client.clone(),
        );
    }
    if let Some(ts) = meta.last_saved_timestamp {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.saved_timestamp"),
            ts.to_string(),
        );
    }
}

fn embed_preview_image(
    ctx: &DecodeContext<'_>,
    name: &str,
    image_bytes: &[u8],
    mime: &str,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if u64_from_index(image_bytes.len()) > ctx.retained_bytes_available() {
        losses.push(SkpLossCode::ThumbnailOverBudget.note(format!(
            "`{name}` exceeds remaining retained-byte allowance"
        )));
        return Ok(());
    }
    ctx.charge_entities(1, "skp preview thumbnail")?;
    if let Some(asset) = Asset::embed(
        ctx,
        "retain SketchUp preview thumbnail",
        preview_asset_id(),
        Some(name),
        Some(mime),
        image_bytes,
    )? {
        ir.model.assets.push(asset);
        structure::ensure_root_definition(ctx, ir)?;
    }
    Ok(())
}
