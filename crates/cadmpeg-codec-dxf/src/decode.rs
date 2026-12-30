// SPDX-License-Identifier: Apache-2.0
//! `AutoCAD` `.dxf` container inspection and document decode.

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, ContainerSummary, SourceFidelity};

use crate::dialect;
use crate::loss::DxfLossCode;
use crate::lower;
use crate::sections::{self, DxfDocument, MAX_PAIR_WORK};
use crate::stream;

pub(crate) fn summary(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let bytes = root.window();
    let Some(encoding) = stream::detect_encoding(bytes) else {
        return Err(CodecError::WrongFormat(
            "not an AutoCAD DXF drawing: no valid ASCII SECTION or binary DXF sentinel".to_owned(),
        ));
    };
    let work = WorkBudget::new(MAX_PAIR_WORK.max(bytes.len()));
    let doc = sections::scan(bytes, encoding, false, &work);
    let version = doc.header.version();
    let declared = declared_entries(&doc);

    let mut entries = Vec::new();
    for name in &doc.sections {
        let mut attrs = BTreeMap::new();
        let role = section_role(name);
        match name.as_str() {
            "CLASSES" => {
                attrs.insert("classes".to_owned(), doc.class_count.to_string());
            }
            "TABLES" => {
                attrs.insert("tables".to_owned(), doc.table_count.to_string());
                attrs.insert("layers".to_owned(), doc.layer_count.to_string());
            }
            "BLOCKS" => {
                attrs.insert("blocks".to_owned(), doc.block_count.to_string());
            }
            "ENTITIES" => {
                attrs.insert("entities".to_owned(), doc.entity_count.to_string());
            }
            "OBJECTS" => {
                attrs.insert("objects".to_owned(), doc.object_count.to_string());
            }
            "THUMBNAILIMAGE" => {
                attrs.insert(
                    "thumbnail_bytes".to_owned(),
                    doc.thumbnail_bytes.to_string(),
                );
            }
            "ACDSDATA" => {
                attrs.insert("schemas".to_owned(), doc.acds_schema_count.to_string());
                attrs.insert("sab_payloads".to_owned(), doc.acds_sab_count.to_string());
                attrs.insert("sab_bytes".to_owned(), doc.acds_sab_bytes.to_string());
            }
            _ => {}
        }
        entries.push(ContainerEntry {
            name: name.clone(),
            role,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, 0),
            attributes: attrs,
        });
    }

    let notes = vec![format!(
        "AutoCAD DXF {} ({}, {}, {} section(s), {} entity/entities)",
        doc.header.version_tag.as_deref().unwrap_or("unversioned"),
        version.release_label(),
        encoding.label(),
        doc.sections.len(),
        doc.entity_count,
    )];

    Ok(ContainerSummary::new(
        dialect::layers(version, declared),
        encoding.container_kind(),
        entries,
        doc.losses,
        notes,
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let bytes = root.window();
    let Some(encoding) = stream::detect_encoding(bytes) else {
        return Err(CodecError::WrongFormat(
            "not an AutoCAD DXF drawing: no valid ASCII SECTION or binary DXF sentinel".to_owned(),
        ));
    };
    let work = WorkBudget::new(MAX_PAIR_WORK.max(bytes.len()));
    let doc = sections::scan(bytes, encoding, ctx.container_only(), &work);
    let version = doc.header.version();
    let declared = declared_entries(&doc);
    let mut losses = doc.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();

    attributes.insert(
        cadmpeg_core::nonblank_const!("dxf.encoding"),
        encoding.label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("dxf.release"),
        version.release_label().to_owned(),
    );
    if let Some(tag) = &doc.header.version_tag {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.version_tag"),
            tag.clone(),
        );
    }
    if let Some(maint) = doc.header.maint_ver {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.acad_maint_ver"),
            maint.to_string(),
        );
    }
    if let Some(cp) = &doc.header.codepage {
        attributes.insert(cadmpeg_core::nonblank_const!("dxf.codepage"), cp.clone());
    }
    if let Some(units) = doc.header.insunits {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.insunits"),
            units.to_string(),
        );
        if let Some(label) = dialect::insunits_label(units) {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.insunits_label"),
                label.to_owned(),
            );
        }
    }
    if let Some(meas) = doc.header.measurement {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.measurement"),
            meas.to_string(),
        );
    }
    if let Some(lunits) = doc.header.lunits {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.lunits"),
            lunits.to_string(),
        );
    }
    if let Some(handseed) = &doc.header.handseed {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.handseed"),
            handseed.clone(),
        );
    }
    if let Some(extmin) = format_point(doc.header.extmin) {
        attributes.insert(cadmpeg_core::nonblank_const!("dxf.extmin"), extmin);
    }
    if let Some(extmax) = format_point(doc.header.extmax) {
        attributes.insert(cadmpeg_core::nonblank_const!("dxf.extmax"), extmax);
    }

    if !ctx.container_only() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.section_count"),
            doc.sections.len().to_string(),
        );
        if !doc.sections.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.sections"),
                doc.sections.join(","),
            );
        }
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.class_count"),
            doc.class_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.table_count"),
            doc.table_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.layer_count"),
            doc.layer_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.block_count"),
            doc.block_count.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.entity_count"),
            doc.entity_count.to_string(),
        );
        if !doc.entity_type_counts.is_empty() {
            let summary = doc
                .entity_type_counts
                .iter()
                .map(|(k, v)| format!("{k}:{v}"))
                .collect::<Vec<_>>()
                .join(",");
            attributes.insert(cadmpeg_core::nonblank_const!("dxf.entity_types"), summary);
        }
        attributes.insert(
            cadmpeg_core::nonblank_const!("dxf.object_count"),
            doc.object_count.to_string(),
        );
        if doc.thumbnail_bytes > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.thumbnail_bytes"),
                doc.thumbnail_bytes.to_string(),
            );
        }
        if doc.acis_entity_count > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.acis_entity_count"),
                doc.acis_entity_count.to_string(),
            );
        }
        if doc.acis_sat_bytes > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.acis_sat_bytes"),
                doc.acis_sat_bytes.to_string(),
            );
        }
        if let Some(sat_ver) = &doc.acis_sat_version {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.acis_sat_version"),
                sat_ver.clone(),
            );
        }
        if doc.acds_schema_count > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.acds_schema_count"),
                doc.acds_schema_count.to_string(),
            );
        }
        if doc.acds_sab_count > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.acds_sab_count"),
                doc.acds_sab_count.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.acds_sab_bytes"),
                doc.acds_sab_bytes.to_string(),
            );
        }

        if doc.has_acis() {
            losses.push(DxfLossCode::AcisPending.note(format!(
                "DXF contains {} ACIS entity/entities (inline SAT {} bytes, ACDSDATA SAB {} payload(s) / {} bytes); ACIS/ASM body decoding is pending",
                doc.acis_entity_count, doc.acis_sat_bytes, doc.acds_sab_count, doc.acds_sab_bytes
            )));
        }
        if doc.has_unsupported_entities() {
            let summary = doc
                .unsupported_entity_counts
                .iter()
                .map(|(k, v)| format!("{k}:{v}"))
                .collect::<Vec<_>>()
                .join(",");
            losses.push(
                DxfLossCode::EntitiesPending
                    .note(format!("DXF contains unlowered entity type(s): {summary}")),
            );
        }
    }

    let mut ir = CadIr::empty();
    let mut transferred = false;
    if !ctx.container_only() {
        let stats = lower::lower_document(ctx, &doc, &mut ir, &mut losses)?;
        transferred = stats.transferred;
        if let Some(unit) = stats.unit_label {
            attributes.insert(
                cadmpeg_core::nonblank_const!("dxf.canonical_unit"),
                unit.to_owned(),
            );
        }
    }
    ir.source = Some(SourceMeta::classified(
        dialect::layers(version, declared),
        attributes,
    ));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn declared_entries(doc: &DxfDocument) -> Vec<(NonBlankString, String)> {
    let mut declared = vec![(
        cadmpeg_core::nonblank_const!("encoding"),
        doc.encoding.label().to_owned(),
    )];
    if let Some(tag) = &doc.header.version_tag {
        declared.push((cadmpeg_core::nonblank_const!("version_tag"), tag.clone()));
    }
    declared.push((
        cadmpeg_core::nonblank_const!("release"),
        doc.header.version().release_label().to_owned(),
    ));
    if let Some(cp) = &doc.header.codepage {
        declared.push((cadmpeg_core::nonblank_const!("codepage"), cp.clone()));
    }
    declared
}

fn section_role(name: &str) -> ContainerRole {
    match name {
        "HEADER" | "CLASSES" | "TABLES" | "OBJECTS" => ContainerRole::Metadata,
        "THUMBNAILIMAGE" => ContainerRole::Image,
        "BLOCKS" | "ENTITIES" => ContainerRole::ModelData,
        "ACDSDATA" => ContainerRole::AcisBinary,
        _ => ContainerRole::Auxiliary,
    }
}

fn format_point(coords: [Option<f64>; 3]) -> Option<String> {
    let [Some(x), Some(y), z] = coords else {
        return None;
    };
    Some(match z {
        Some(z) => format!("{x},{y},{z}"),
        None => format!("{x},{y}"),
    })
}
