// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` `.skp` document decode.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::classic::{self, ClassicThumbnail};
use crate::container::{self, format_hex_16, insert_attribute, OpenedKind};
use crate::dialect;
use crate::loss::SkpLossCode;
use crate::vff;

fn preview_asset_id() -> AssetId {
    AssetId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "model", "asset"),
        cadmpeg_ir::identity_key!("preview-thumbnail"),
    )
}

fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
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
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    let retain_model = !ctx.container_only() && ctx.depth().scope().holds(ArenaClass::Model);

    match opened.kind {
        OpenedKind::Classic { header, root } => {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("skp.guid"),
                format_hex_16(header.model_guid),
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
                    ClassicThumbnail::Png(png_view) => {
                        embed_preview_png(
                            ctx,
                            "CDib.png",
                            png_view.window(),
                            &mut ir,
                            &mut losses,
                        )?;
                    }
                    ClassicThumbnail::Unreadable(reason) => {
                        losses.push(SkpLossCode::ThumbnailUnreadable.note(reason));
                    }
                }
            }

            if !ctx.container_only() {
                losses.push(
                    SkpLossCode::GeometryPending
                        .note("SketchUp classic model geometry decoding is pending"),
                );
                losses.push(
                    SkpLossCode::AppearancePending
                        .note("SketchUp classic materials and styles decoding is pending"),
                );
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
                let meta = vff::read_meta_dat(ctx, &snapshot, &mut losses)?;
                if let Some(meta) = &meta {
                    record_vff_meta(meta, &mut attributes);
                    if meta.scan_capped {
                        losses.push(SkpLossCode::MetadataScanCapped.note(
                            "`meta/meta.dat` TLV walk reached its local work cap; metadata may be incomplete",
                        ));
                    }
                }

                if retain_model {
                    if let Some((name, png_view)) =
                        vff::read_preview_thumbnail(ctx, &snapshot, meta.as_ref(), &mut losses)?
                    {
                        embed_preview_png(ctx, &name, png_view.window(), &mut ir, &mut losses)?;
                    }
                }

                if let Some((_model, summary)) = vff::read_vff_model(
                    ctx,
                    &snapshot,
                    &opened.preamble.version,
                    &header,
                    meta.as_ref(),
                    &mut losses,
                )? {
                    insert_attribute(
                        &mut attributes,
                        cadmpeg_core::nonblank_const!("skp.model_sections"),
                        summary.section_count.to_string(),
                    );
                    if summary.scan_capped {
                        losses.push(SkpLossCode::ModelScanCapped.note(
                            "`model.dat` top-level TLV section scan reached its local work cap",
                        ));
                    }
                    losses.push(
                        SkpLossCode::GeometryPending
                            .note("SketchUp VFF `model.dat` geometry decoding is pending"),
                    );
                }

                if material_members > 0 || style_members > 0 {
                    losses.push(
                        SkpLossCode::AppearancePending
                            .note("SketchUp VFF materials and styles decoding is pending"),
                    );
                }
            }
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(skp_dialect, declared),
        attributes,
    ));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

fn record_vff_meta(meta: &vff::VffMetaSummary, attributes: &mut BTreeMap<NonBlankString, String>) {
    if let Some(guid) = meta.model_guid {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.guid"),
            format_hex_16(guid),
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
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("skp.units"),
            units.clone(),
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

fn embed_preview_png(
    ctx: &DecodeContext<'_>,
    name: &str,
    png_bytes: &[u8],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if u64_from_index(png_bytes.len()) > ctx.retained_bytes_available() {
        losses.push(SkpLossCode::ThumbnailUnreadable.note(format!(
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
        Some("image/png"),
        png_bytes,
    )? {
        ir.model.assets.push(asset);
        if ir.model.product_definitions.is_empty() {
            ctx.charge_entities(1, "skp root product definition")?;
            ir.model.product_definitions.push(ProductDefinition::root(
                root_definition_id(),
                ExternalDocument::default(),
            ));
        }
    }
    Ok(())
}
