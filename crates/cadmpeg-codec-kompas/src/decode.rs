// SPDX-License-Identifier: Apache-2.0
//! ASCON KOMPAS-3D L0 CADIR v11 decode: metadata projection, external
//! assembly/drawing references, drawing sheet stubs, and explicit typed losses.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::file_name;
use std::collections::BTreeMap;

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingSet, SetSheet, Sheet};
use cadmpeg_ir::ids::{DrawingId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{self, OpenedSource, StreamInventory};
use crate::dialect::{KompasDialect, KompasDocKind};
use crate::loss::KompasLossCode;
use crate::ole2;
use crate::xml::{ExternalRef, KompasMetadata};

// resource-cap: MAX_LISTED_REFS = 4
const MAX_LISTED_REFS: usize = 32;

/// Decodes a modern ZIP or legacy OLE2 ASCON KOMPAS-3D container into
/// validated CADIR v11 metadata, external references, and explicit typed losses.
pub(crate) fn decode<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Decoded, CodecError> {
    let mut opened = container::open(ctx, root)?;
    let mut ledger = StreamLedger::default();
    let mut attributes = BTreeMap::new();
    let mut declared = Vec::new();
    let mut meta = KompasMetadata::default();

    let (dialect, doc_kind, inventory) = match &opened.source {
        OpenedSource::Zip {
            dialect,
            doc_kind,
            snapshot,
            archive_view,
        } => {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("kompas.container_kind"),
                "zip".to_owned(),
            );
            let inv =
                container::inventory_zip(ctx, snapshot, *archive_view, !ctx.container_only())?;
            if !ctx.container_only() {
                meta = container::read_zip_metadata(ctx, snapshot, &mut opened.losses)?;
            }
            let effective_kind = meta.doc_kind.unwrap_or(*doc_kind);
            let effective_dialect = if ctx.container_only() {
                *dialect
            } else {
                KompasDialect::from_zip_kind(effective_kind)
            };
            declared.push((
                cadmpeg_core::nonblank_const!("kind"),
                effective_kind.label().to_owned(),
            ));
            (effective_dialect, Some(effective_kind), inv)
        }
        OpenedSource::Ole2 { snapshot } => {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("kompas.container_kind"),
                "ole2".to_owned(),
            );
            let inv = container::inventory_ole2(ctx, snapshot, !ctx.container_only())?;
            if !ctx.container_only() {
                meta = ole2::extract_ole2_metadata(ctx, snapshot, &mut ledger, &mut opened.losses)?;
            }
            opened
                .losses
                .extend(container::deviation_losses(snapshot, &ledger));
            let effective_kind = meta.doc_kind;
            if let Some(kind) = effective_kind {
                declared.push((
                    cadmpeg_core::nonblank_const!("kind"),
                    kind.label().to_owned(),
                ));
            }
            (KompasDialect::Ole2, effective_kind, inv)
        }
    };

    if let Some(kind) = doc_kind {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("kompas.document_kind"),
            kind.label().to_owned(),
        );
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("kompas.expected_extension"),
            kind.extension().to_owned(),
        );
    }

    if let Some(version) = &meta.kompas_version {
        declared.push((cadmpeg_core::nonblank_const!("version"), version.clone()));
    }

    record_inventory_attributes(&inventory, &mut attributes);
    if !ctx.container_only() {
        record_metadata_attributes(&meta, &mut attributes);
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(dialect.layers(declared), attributes));

    if !ctx.container_only() {
        emit_products(ctx, &mut ir, &meta, doc_kind)?;
        if doc_kind == Some(KompasDocKind::Drawing) || !meta.sheets.is_empty() {
            emit_drawings(ctx, &mut ir, &meta.sheets)?;
        }
        emit_pending_losses(doc_kind, &inventory, &meta, &mut opened.losses);
    }

    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = opened.losses;
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(
        ledger.give_ups(ctx, false)?,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;

    Ok(Decoded {
        ir,
        source_fidelity,
        body,
    })
}

fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}

fn record_inventory_attributes(
    inv: &StreamInventory,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("kompas.member_count"),
        inv.total_members.to_string(),
    );
    if !inv.model_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.model_stream_count"),
            inv.model_members.len().to_string(),
        );
    }
    if !inv.c3d_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.c3d_stream_count"),
            inv.c3d_members.len().to_string(),
        );
    }
    if !inv.graphic_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.graphic_stream_count"),
            inv.graphic_members.len().to_string(),
        );
    }
    if !inv.sheet_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.sheet_stream_count"),
            inv.sheet_members.len().to_string(),
        );
    }
    if !inv.preview_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.preview_stream_count"),
            inv.preview_members.len().to_string(),
        );
    }
    if !inv.c3d_markers.is_empty() {
        let joined = inv
            .c3d_markers
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.c3d_markers"),
            joined,
        );
    }
}

fn record_metadata_attributes(
    meta: &KompasMetadata,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(version) = &meta.kompas_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.version"),
            version.clone(),
        );
    }
    if let Some(app) = &meta.application {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.application"),
            app.clone(),
        );
    }
    if let Some(title) = &meta.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.title"),
            title.clone(),
        );
    }
    if let Some(designation) = &meta.designation {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.designation"),
            designation.clone(),
        );
    }
    if let Some(subject) = &meta.subject {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.subject"),
            subject.clone(),
        );
    }
    if let Some(author) = &meta.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.author"),
            author.clone(),
        );
    }
    if let Some(org) = &meta.organization {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.organization"),
            org.clone(),
        );
    }
    if let Some(material) = &meta.material {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.material"),
            material.clone(),
        );
    }
    if let Some(mass) = &meta.mass {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.mass"),
            mass.clone(),
        );
    }
    if let Some(density) = &meta.density {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.density"),
            density.clone(),
        );
    }
    if let Some(volume) = &meta.volume {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.volume"),
            volume.clone(),
        );
    }
    if let Some(area) = &meta.area {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.area"),
            area.clone(),
        );
    }
    if let Some(units) = &meta.units {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.units"),
            units.clone(),
        );
    }
    if let Some(comments) = &meta.comments {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.comments"),
            comments.clone(),
        );
    }
    if let Some(keywords) = &meta.keywords {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.keywords"),
            keywords.clone(),
        );
    }
    if let Some(created) = &meta.created {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.created"),
            created.clone(),
        );
    }
    if let Some(modified) = &meta.modified {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.modified"),
            modified.clone(),
        );
    }
    if !meta.sheets.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.sheet_count"),
            meta.sheets.len().to_string(),
        );
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.sheet_names"),
            meta.sheets.join(", "),
        );
    }
    if !meta.external_refs.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.external_reference_count"),
            meta.external_refs.len().to_string(),
        );
        let paths: Vec<&str> = meta
            .external_refs
            .iter()
            .take(MAX_LISTED_REFS)
            .map(|r| r.path.as_str())
            .collect();
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("kompas.external_references"),
            paths.join("; "),
        );
    }
}

fn emit_products(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    meta: &KompasMetadata,
    doc_kind: Option<KompasDocKind>,
) -> Result<(), CodecError> {
    let has_root_identity = meta.title.is_some()
        || meta.designation.is_some()
        || meta.comments.is_some()
        || !meta.external_refs.is_empty();

    if !has_root_identity {
        return Ok(());
    }

    for (idx, ext_ref) in meta.external_refs.iter().enumerate() {
        ctx.charge_entities(1, "admit KOMPAS external document reference")?;
        let def_id = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("kompas", "document", "external-reference"),
            u64_from_index(idx),
        );
        let mut definition = ProductDefinition::new(
            def_id,
            Storage::External(ExternalDocument::path(&ext_ref.path)),
        );
        definition.source_name = external_source_name(ext_ref);
        definition.title.clone_from(&ext_ref.name);
        if let Some(designation) = &ext_ref.designation {
            definition.description = Some(format!("designation: {designation}"));
        }
        definition.unstated = Some(Unstated::Members);
        ir.model.product_definitions.push(definition);
    }

    let root_kind = doc_kind.map_or("document", KompasDocKind::label);
    let root_id = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("kompas", "document", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    if let Some(root_def) = ir.state_root_definition(ctx, root_id, ExternalDocument::default())? {
        root_def.title.clone_from(&meta.title);
        root_def.source_name = meta
            .designation
            .clone()
            .or_else(|| meta.title.clone())
            .or_else(|| Some(format!("kompas-{root_kind}")));
        root_def.description = build_root_description(meta);
    }

    Ok(())
}

fn external_source_name(ext_ref: &ExternalRef) -> Option<String> {
    if let Some(designation) = &ext_ref.designation {
        return Some(designation.clone());
    }
    if let Some(name) = &ext_ref.name {
        return Some(name.clone());
    }
    let base = path_basename(&ext_ref.path);
    (!base.is_empty()).then(|| base.to_owned())
}

fn path_basename(path: &str) -> &str {
    file_name(path).trim()
}

fn build_root_description(meta: &KompasMetadata) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(designation) = &meta.designation {
        parts.push(format!("designation: {designation}"));
    }
    if let Some(material) = &meta.material {
        parts.push(format!("material: {material}"));
    }
    if let Some(comments) = &meta.comments {
        parts.push(comments.clone());
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

fn emit_drawings(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    sheets: &[String],
) -> Result<(), CodecError> {
    if sheets.is_empty() {
        return Ok(());
    }
    let mut sheet_refs = Vec::with_capacity(sheets.len());
    for (idx, name) in sheets.iter().enumerate() {
        ctx.charge_entities(1, "admit KOMPAS drawing sheet")?;
        let id = DrawingId::compose(
            &cadmpeg_ir::identity_namespace!("kompas", "drawing", "sheet"),
            u64_from_index(idx),
        );
        let mut drawing = Drawing::new(id.clone(), DrawingDefinition::Sheet(Sheet::new()));
        drawing.name = Some(name.clone());
        drawing.unstated = Some(Unstated::Members);
        ir.model.drawings.push(drawing);
        let number = idx
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("KOMPAS drawing sheet index overflow"))?;
        sheet_refs.push(SetSheet {
            number: NonBlankString::new(number.to_string()),
            ..SetSheet::new(id)
        });
    }
    ctx.charge_entities(1, "admit KOMPAS drawing set")?;
    let set_id = DrawingId::compose(
        &cadmpeg_ir::identity_namespace!("kompas", "drawing", "set"),
        0u64,
    );
    ir.model.drawings.push(Drawing::new(
        set_id,
        DrawingDefinition::Set(DrawingSet {
            drawing_type: Some(cadmpeg_core::nonblank_const!("drawing")),
            sheets: sheet_refs,
            ..DrawingSet::new()
        }),
    ));
    Ok(())
}

fn emit_pending_losses(
    doc_kind: Option<KompasDocKind>,
    inv: &StreamInventory,
    meta: &KompasMetadata,
    losses: &mut Vec<LossNote>,
) {
    let is_3d = matches!(
        doc_kind,
        Some(KompasDocKind::Part | KompasDocKind::Assembly)
    ) || !inv.model_members.is_empty()
        || !inv.c3d_members.is_empty();
    let is_drawing = doc_kind == Some(KompasDocKind::Drawing)
        || !inv.graphic_members.is_empty()
        || !inv.sheet_members.is_empty()
        || !meta.sheets.is_empty();

    if is_3d {
        losses.push(KompasLossCode::C3dGeometryDecodePending.note(
            "KOMPAS-3D opaque C3D geometric kernel B-rep solids and surfaces are not decoded into neutral geometry",
        ));
        losses.push(KompasLossCode::FeatureTreeDecodePending.note(
            "KOMPAS-3D parametric feature tree, operations, and mates/constraints are not decoded",
        ));
        losses.push(KompasLossCode::SketchesDecodePending.note(
            "KOMPAS-3D 2D/3D sketches and sketch constraints are not decoded into neutral geometry",
        ));
    } else if !is_drawing {
        // Legacy OLE2 container whose document kind was not stated: report opaque model payload.
        losses.push(
            KompasLossCode::C3dGeometryDecodePending
                .note("KOMPAS-3D opaque model payload is not decoded into neutral geometry"),
        );
    }

    if is_drawing {
        losses.push(KompasLossCode::DrawingViewsDecodePending.note(
            "KOMPAS-3D 2D drawing sheets, projected views, and 2D vector geometry are not decoded",
        ));
        losses.push(KompasLossCode::DrawingAnnotationsDecodePending.note(
            "KOMPAS-3D 2D drawing dimensions, tolerances, title blocks (stamps), and annotations are not decoded",
        ));
    }

    if !meta.external_refs.is_empty() {
        losses.push(KompasLossCode::ExternalReferencesUnresolved.note(format!(
            "KOMPAS-3D container references {} external document(s) that are not opened or resolved in single-file decode",
            meta.external_refs.len()
        )));
    }

    if !inv.preview_members.is_empty() {
        losses.push(KompasLossCode::PreviewDecodePending.note(format!(
            "KOMPAS-3D container carries {} embedded preview image stream(s) not transferred",
            inv.preview_members.len()
        )));
    }

    if meta.capped || inv.probe_capped {
        losses.push(
            KompasLossCode::ScanCapped
                .note("KOMPAS-3D metadata or stream inventory probing exceeded per-decode bounds"),
        );
    }
}
