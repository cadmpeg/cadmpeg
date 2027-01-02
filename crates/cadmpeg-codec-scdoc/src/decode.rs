// SPDX-License-Identifier: Apache-2.0
//! `SpaceClaim` / Discovery OPC package metadata and inventory decode.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::container::{
    self, insert_attribute, APP_PROPS_MEMBER, CONTENT_TYPES_MEMBER, DISCOVERY_CORE_MEMBER,
    DOCUMENT_MEMBER, FACETS_MEMBER, MAX_DOCUMENT_XML_BYTES, MAX_METADATA_XML_BYTES,
    PACKAGE_SCHEMA_MEMBER, THUMBNAIL_MEMBER, VERSIONS_MEMBER,
};
use crate::dialect::ScdocDialect;
use crate::geometry::{self, MAX_STREAM_PROBE_BYTES};
use crate::loss::ScdocLossCode;
use crate::xml::{self, DocumentInventory};

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let snapshot = &opened.snapshot;
    let mut losses = opened.losses;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

    let inventory = ArchiveInventory::scan(ctx, root, snapshot)?;
    inventory.record_attributes(&mut attributes);

    let app_props = container::read_xml_optional(
        ctx,
        snapshot,
        APP_PROPS_MEMBER,
        MAX_METADATA_XML_BYTES,
        xml::parse_app_properties,
        &mut losses,
    )?;
    let content_types = container::read_xml_optional(
        ctx,
        snapshot,
        CONTENT_TYPES_MEMBER,
        MAX_METADATA_XML_BYTES,
        xml::parse_content_types,
        &mut losses,
    )?;

    let has_parasolid_hint = inventory.xb_count > 0
        || content_types
            .as_ref()
            .and_then(|ct| ct.modeler.as_deref())
            .is_some_and(|m| m.eq_ignore_ascii_case("parasolid"));
    let has_acis_hint = inventory.sab_count > 0
        || content_types
            .as_ref()
            .and_then(|ct| ct.modeler.as_deref())
            .is_some_and(|m| m.eq_ignore_ascii_case("acis"));
    let dialect = ScdocDialect::classify(
        inventory.discovery_count > 0,
        app_props.as_ref().and_then(|p| p.application.as_deref()),
        has_parasolid_hint,
        has_acis_hint,
    );

    if let Some(app) = &app_props {
        if let Some(value) = &app.application {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("scdoc.application"),
                value.clone(),
            );
            declared.push((cadmpeg_core::nonblank_const!("application"), value.clone()));
        }
        if let Some(value) = &app.app_version {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("scdoc.app_version"),
                value.clone(),
            );
            declared.push((cadmpeg_core::nonblank_const!("app_version"), value.clone()));
        }
        if let Some(value) = &app.length_type {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("scdoc.app_length_type"),
                value.clone(),
            );
        }
        if let Some(value) = &app.length_scale {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("scdoc.app_length_scale"),
                value.clone(),
            );
        }
    }

    if let Some(ct) = &content_types {
        if let Some(value) = &ct.modeler {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("scdoc.modeler"),
                value.clone(),
            );
            declared.push((cadmpeg_core::nonblank_const!("modeler"), value.clone()));
        }
        if let Some(value) = &ct.modeler_version {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("scdoc.modeler_version"),
                value.clone(),
            );
            declared.push((
                cadmpeg_core::nonblank_const!("modeler_version"),
                value.clone(),
            ));
        }
    }

    let document = if ctx.container_only() {
        None
    } else {
        decode_design_metadata(ctx, snapshot, &mut attributes, &mut declared, &mut losses)?
    };

    if !ctx.container_only() {
        emit_pending_losses(&inventory, document.as_ref(), &mut losses)?;
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(dialect.layers(declared), attributes));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;

    Ok(Decoded {
        ir,
        source_fidelity: SourceFidelity::for_root(root),
        body,
    })
}

fn decode_design_metadata<'ctx>(
    ctx: &DecodeContext<'ctx>,
    snapshot: &ArchiveSnapshot<'ctx>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DocumentInventory>, CodecError> {
    if let Some(release) = container::read_xml_optional(
        ctx,
        snapshot,
        PACKAGE_SCHEMA_MEMBER,
        MAX_METADATA_XML_BYTES,
        xml::parse_package_schema_release,
        losses,
    )?
    .flatten()
    {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.schema_release"),
            release.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("schema_release"), release));
    }

    if let Some(history) = container::read_xml_optional(
        ctx,
        snapshot,
        VERSIONS_MEMBER,
        MAX_METADATA_XML_BYTES,
        xml::parse_version_history,
        losses,
    )? {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.version_count"),
            history.version_count.to_string(),
        );
        if let Some(min_rel) = history.min_release {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.min_release"),
                min_rel.to_string(),
            );
        }
        if let Some(max_rel) = history.max_release {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.max_release"),
                max_rel.to_string(),
            );
        }
    }

    if let Some(core_entry) = snapshot
        .entries()
        .iter()
        .find(|entry| container::is_core_properties_member(&entry.name))
    {
        let core_name = core_entry.name.clone();
        if let Some(props) = container::read_xml_optional(
            ctx,
            snapshot,
            &core_name,
            MAX_METADATA_XML_BYTES,
            xml::parse_core_properties,
            losses,
        )? {
            record_core_properties(&props, attributes);
        }
    }

    if let Some(disc) = container::read_xml_optional(
        ctx,
        snapshot,
        DISCOVERY_CORE_MEMBER,
        MAX_METADATA_XML_BYTES,
        xml::parse_discovery_core,
        losses,
    )? {
        if let Some(root_tag) = disc.root_tag {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.discovery_root_tag"),
                root_tag,
            );
        }
        if let Some(last_save) = disc.last_save_time {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.discovery_last_save"),
                last_save,
            );
        }
    }

    let document = read_document(ctx, snapshot, losses)?;
    if let Some(doc) = &document {
        record_document_metadata(doc, attributes, declared);
    }

    Ok(document)
}

fn read_document<'ctx>(
    ctx: &DecodeContext<'ctx>,
    snapshot: &ArchiveSnapshot<'ctx>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DocumentInventory>, CodecError> {
    let Some(entry) = container::find_member(snapshot, DOCUMENT_MEMBER) else {
        losses.push(
            ScdocLossCode::DocumentUnreadable
                .note("archive does not contain `SpaceClaim/document.xml`"),
        );
        return Ok(None);
    };
    let view_outcome = ctx.run_part(|| {
        container::read_member_bytes(ctx, snapshot, entry, MAX_DOCUMENT_XML_BYTES)
            .and_then(|opt| opt.ok_or_else(|| CodecError::malformed("document unreadable")))
    })?;
    let view = match view_outcome {
        Ok(view) => view,
        Err(error) => {
            losses.push(ScdocLossCode::DocumentUnreadable.note(format!(
                "`SpaceClaim/document.xml` exceeds admission bounds, is encrypted, or uses an unsupported method: {error}"
            )));
            return Ok(None);
        }
    };
    match ctx.run_part(|| xml::parse_document(ctx, view.window()))? {
        Ok(inventory) => Ok(Some(inventory)),
        Err(error) => {
            losses.push(ScdocLossCode::DocumentUnreadable.note(format!(
                "`SpaceClaim/document.xml` could not be parsed: {error}"
            )));
            Ok(None)
        }
    }
}

fn record_core_properties(
    props: &xml::CoreProperties,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    for (key, value) in [
        (cadmpeg_core::nonblank_const!("scdoc.title"), &props.title),
        (
            cadmpeg_core::nonblank_const!("scdoc.creator"),
            &props.creator,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.subject"),
            &props.subject,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.description"),
            &props.description,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.keywords"),
            &props.keywords,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.last_modified_by"),
            &props.last_modified_by,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.created"),
            &props.created,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.modified"),
            &props.modified,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.revision"),
            &props.revision,
        ),
        (
            cadmpeg_core::nonblank_const!("scdoc.core_version"),
            &props.version,
        ),
    ] {
        if let Some(value) = value {
            insert_attribute(attributes, key, value.clone());
        }
    }
}

fn record_document_metadata(
    doc: &DocumentInventory,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    if let Some(version) = &doc.format_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.format_version"),
            version.clone(),
        );
        declared.push((
            cadmpeg_core::nonblank_const!("format_version"),
            version.clone(),
        ));
    }
    if let Some(name) = &doc.design_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.design_name"),
            name.clone(),
        );
    }
    if let Some(value) = &doc.units.length_scale {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.unit_length_scale"),
            value.clone(),
        );
    }
    if let Some(value) = &doc.units.length_type {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.unit_length_type"),
            value.clone(),
        );
    }
    if let Some(value) = &doc.units.length_factor {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.unit_length_factor"),
            value.clone(),
        );
    }
    if let Some(value) = &doc.units.mass_factor {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.unit_mass_factor"),
            value.clone(),
        );
    }
    if let Some(value) = &doc.units.time_factor {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.unit_time_factor"),
            value.clone(),
        );
    }
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("scdoc.part_count"),
        doc.part_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("scdoc.body_count"),
        doc.body_count.to_string(),
    );
    if doc.midsurface_body_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.midsurface_body_count"),
            doc.midsurface_body_count.to_string(),
        );
    }
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("scdoc.face_count"),
        doc.face_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("scdoc.edge_count"),
        doc.edge_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("scdoc.component_count"),
        doc.component_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("scdoc.named_selection_count"),
        doc.named_selection_count.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("scdoc.layer_count"),
        doc.layer_count.to_string(),
    );
    if doc.material_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.material_count"),
            doc.material_count.to_string(),
        );
    }
    if doc.physics_object_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.physics_object_count"),
            doc.physics_object_count.to_string(),
        );
    }
    if doc.drawing_count > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.drawing_count"),
            doc.drawing_count.to_string(),
        );
    }
    if doc.has_encrypted_data_element {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.has_encrypted_data_element"),
            "true".to_owned(),
        );
    }
    if doc.scan_capped {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.document_scan_capped"),
            "true".to_owned(),
        );
    }
}

fn emit_pending_losses(
    inventory: &ArchiveInventory,
    document: Option<&DocumentInventory>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let body_count = match document {
        Some(d) => d
            .body_count
            .checked_add(d.midsurface_body_count)
            .ok_or_else(|| CodecError::malformed("SpaceClaim document body count overflow"))?,
        None => 0,
    };
    if inventory.sab_count > 0 || inventory.xb_count > 0 || body_count > 0 {
        losses.push(ScdocLossCode::BodyDecodePending.note(format!(
            "geometry stream decoding is pending ({} ACIS .sab, {} Parasolid .x_b, {} nominal bodies)",
            inventory.sab_count, inventory.xb_count, body_count
        )));
    }
    if inventory.facets.is_some() {
        losses.push(
            ScdocLossCode::FacetsDecodePending
                .note("`SpaceClaim/Graphics/facets.bin` tessellation decoding is pending"),
        );
    }
    if let Some(doc) = document {
        if doc.component_count > 0 {
            losses.push(ScdocLossCode::AssemblyDecodePending.note(format!(
                "{} `ComponentDef` assembly placement(s) are not yet decoded",
                doc.component_count
            )));
        }
        if doc.named_selection_count > 0 {
            losses.push(ScdocLossCode::SelectionDecodePending.note(format!(
                "{} `NamedSelectionDef` group(s) are not yet decoded",
                doc.named_selection_count
            )));
        }
    }
    if inventory.discovery_count > 0 || document.is_some_and(|doc| doc.physics_object_count > 0) {
        losses.push(ScdocLossCode::SimulationDecodePending.note(format!(
            "Discovery simulation payload is not yet decoded ({} Discovery archive member(s))",
            inventory.discovery_count
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct ProbedMember {
    bytes: u64,
    valid_magic: bool,
}

#[derive(Debug, Default)]
struct ArchiveInventory {
    member_count: u64,
    sab_count: u64,
    sab_bytes: u64,
    sab_valid_magic_count: u64,
    xb_count: u64,
    xb_bytes: u64,
    xb_valid_magic_count: u64,
    xb_modeller_version: Option<String>,
    xb_schema_token: Option<String>,
    discovery_count: u64,
    facets: Option<ProbedMember>,
    thumbnail: Option<ProbedMember>,
}

fn inc_count(count: &mut u64, label: &str) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed(format!("{label} count overflow")))?;
    Ok(())
}

impl ArchiveInventory {
    fn scan(
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        snapshot: &ArchiveSnapshot<'_>,
    ) -> Result<Self, CodecError> {
        let mut inv = Self::default();
        for entry in snapshot.entries() {
            if entry.is_folder() {
                continue;
            }
            inc_count(&mut inv.member_count, "archive member")?;
            if container::is_geometry_sab(&entry.name) {
                inc_count(&mut inv.sab_count, "ACIS geometry")?;
                inv.sab_bytes = inv
                    .sab_bytes
                    .checked_add(entry.uncompressed_size)
                    .ok_or_else(|| CodecError::malformed("ACIS geometry byte count overflow"))?;
                if let Ok(Some(head)) = ctx.run_part(|| {
                    container::probe_member_head(ctx, root, entry, MAX_STREAM_PROBE_BYTES)
                })? {
                    if let Some(head) = head {
                        if geometry::probe_acis_sab(&head).valid_magic {
                            inc_count(&mut inv.sab_valid_magic_count, "ACIS valid-magic")?;
                        }
                    }
                }
            } else if container::is_geometry_xb(&entry.name) {
                inc_count(&mut inv.xb_count, "Parasolid geometry")?;
                inv.xb_bytes = inv
                    .xb_bytes
                    .checked_add(entry.uncompressed_size)
                    .ok_or_else(|| {
                        CodecError::malformed("Parasolid geometry byte count overflow")
                    })?;
                if let Ok(Some(head)) = ctx.run_part(|| {
                    container::probe_member_head(ctx, root, entry, MAX_STREAM_PROBE_BYTES)
                })? {
                    if let Some(head) = head {
                        let probe = geometry::probe_parasolid_xb(&head);
                        if probe.valid_magic {
                            inc_count(&mut inv.xb_valid_magic_count, "Parasolid valid-magic")?;
                        }
                        if inv.xb_modeller_version.is_none() {
                            inv.xb_modeller_version = probe.modeller_version;
                        }
                        if inv.xb_schema_token.is_none() {
                            inv.xb_schema_token = probe.schema_token;
                        }
                    }
                }
            } else if container::is_discovery_member(&entry.name) {
                inc_count(&mut inv.discovery_count, "Discovery member")?;
            } else if entry.name.eq_ignore_ascii_case(FACETS_MEMBER) {
                let valid_magic = ctx
                    .run_part(|| {
                        container::probe_member_head(ctx, root, entry, MAX_STREAM_PROBE_BYTES)
                    })?
                    .ok()
                    .flatten()
                    .is_some_and(|head| geometry::has_facets_magic(&head));
                inv.facets = Some(ProbedMember {
                    bytes: entry.uncompressed_size,
                    valid_magic,
                });
            } else if entry.name.eq_ignore_ascii_case(THUMBNAIL_MEMBER) {
                let valid_magic = ctx
                    .run_part(|| {
                        container::probe_member_head(ctx, root, entry, MAX_STREAM_PROBE_BYTES)
                    })?
                    .ok()
                    .flatten()
                    .is_some_and(|head| geometry::has_png_magic(&head));
                inv.thumbnail = Some(ProbedMember {
                    bytes: entry.uncompressed_size,
                    valid_magic,
                });
            }
        }
        Ok(inv)
    }

    fn record_attributes(&self, attributes: &mut BTreeMap<NonBlankString, String>) {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("scdoc.archive_member_count"),
            self.member_count.to_string(),
        );
        if self.sab_count > 0 {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.geometry_sab_count"),
                self.sab_count.to_string(),
            );
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.geometry_sab_bytes"),
                self.sab_bytes.to_string(),
            );
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.geometry_sab_valid_magic_count"),
                self.sab_valid_magic_count.to_string(),
            );
        }
        if self.xb_count > 0 {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.geometry_xb_count"),
                self.xb_count.to_string(),
            );
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.geometry_xb_bytes"),
                self.xb_bytes.to_string(),
            );
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.geometry_xb_valid_magic_count"),
                self.xb_valid_magic_count.to_string(),
            );
            if let Some(ver) = &self.xb_modeller_version {
                insert_attribute(
                    attributes,
                    cadmpeg_core::nonblank_const!("scdoc.parasolid_modeller_version"),
                    ver.clone(),
                );
            }
            if let Some(schema) = &self.xb_schema_token {
                insert_attribute(
                    attributes,
                    cadmpeg_core::nonblank_const!("scdoc.parasolid_schema"),
                    schema.clone(),
                );
            }
        }
        if self.discovery_count > 0 {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.discovery_member_count"),
                self.discovery_count.to_string(),
            );
        }
        if let Some(facets) = self.facets {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.facets_bytes"),
                facets.bytes.to_string(),
            );
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.facets_valid_magic"),
                facets.valid_magic.to_string(),
            );
        }
        if let Some(thumbnail) = self.thumbnail {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.thumbnail_bytes"),
                thumbnail.bytes.to_string(),
            );
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("scdoc.thumbnail_valid_png"),
                thumbnail.valid_magic.to_string(),
            );
        }
    }
}
