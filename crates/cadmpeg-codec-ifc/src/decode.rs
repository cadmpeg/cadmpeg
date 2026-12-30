// SPDX-License-Identifier: Apache-2.0
//! ISO 16739 IFC container inspection, dialect classification, and decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity};

use crate::container::{self, Package};
use crate::dialect::{self, IfcSchema};
use crate::loss::IfcLossCode;
use crate::parse::{self, HeaderMetadata, ParsedIfc, MAX_ENTITY_WORK};

const TOP_ENTITY_LIMIT: usize = 12;

pub(crate) fn classify(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<DialectLayers, CodecError> {
    let opened = container::open(ctx, root)?;
    let header = parse::parse_header(opened.text.window(), ctx)?;
    let (_, layers) = dialect::classify(&header);
    Ok(layers)
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = container::open(ctx, root)?;
    let work = WorkBudget::new(MAX_ENTITY_WORK);
    let parsed = parse::parse_exchange(opened.text.window(), ctx, &work)?;
    let (schema, layers) = dialect::classify(&parsed.header);
    let mut losses = parsed.losses.clone();
    append_semantic_losses(schema, &parsed, &mut losses);

    let mut logical_entries = vec![header_entry(&parsed.header, schema)];
    if parsed.inventory.section_count > 0 || parsed.inventory.total_entities > 0 {
        logical_entries.push(data_entry(&parsed.inventory));
    }
    let schema_label = if parsed.header.file_schema.is_empty() {
        "unspecified".to_owned()
    } else {
        parsed.header.file_schema.join(",")
    };
    let mut notes = vec![format!(
        "schema {schema_label}; dialect {}",
        layers.primary().dialect()
    )];

    match &opened.package {
        Package::Bare => Ok(ContainerSummary::new(
            layers,
            ContainerKind::Iso10303ClearText,
            logical_entries,
            losses,
            notes,
        )),
        Package::Zip(zip) => {
            let logical_names = logical_entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let mut entries = zip
                .archive
                .container_entries(|name| container::classify_entry(name, &zip.root_name));
            if let Some(root_entry) = entries.iter_mut().find(|entry| entry.name == zip.root_name) {
                root_entry
                    .attributes
                    .insert("logical_sections".to_owned(), logical_names);
                root_entry.attributes.insert(
                    "entity_count".to_owned(),
                    parsed.inventory.total_entities.to_string(),
                );
            }
            notes.push(format!("root {}", zip.root_name));
            notes.push(format!(
                "archive entries={}; root data offset={}",
                zip.archive.entries().len(),
                zip.data_start
            ));
            Ok(ContainerSummary::new(
                layers,
                ContainerKind::Iso10303Zip,
                entries,
                losses,
                notes,
            ))
        }
    }
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let (layers, losses, container_kind) = if ctx.container_only() {
        let header = parse::parse_header(opened.text.window(), ctx)?;
        let (schema, layers) = dialect::classify(&header);
        populate_header_attributes(&header, schema, &mut attributes);
        let kind = match &opened.package {
            Package::Bare => ContainerKind::Iso10303ClearText,
            Package::Zip(zip) => {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("archive_root"),
                    zip.root_name.clone(),
                );
                ContainerKind::Iso10303Zip
            }
        };
        (layers, header.losses, kind)
    } else {
        let work = WorkBudget::new(MAX_ENTITY_WORK);
        let parsed = parse::parse_exchange(opened.text.window(), ctx, &work)?;
        let (schema, layers) = dialect::classify(&parsed.header);
        populate_header_attributes(&parsed.header, schema, &mut attributes);
        populate_inventory_attributes(&parsed.inventory, &mut attributes);
        let mut losses = parsed.losses.clone();
        append_semantic_losses(schema, &parsed, &mut losses);
        let kind = match &opened.package {
            Package::Bare => ContainerKind::Iso10303ClearText,
            Package::Zip(zip) => {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("archive_root"),
                    zip.root_name.clone(),
                );
                attributes.insert(
                    cadmpeg_core::nonblank_const!("ifc.archive_entries"),
                    zip.archive.entries().len().to_string(),
                );
                ContainerKind::Iso10303Zip
            }
        };
        (layers, losses, kind)
    };
    attributes.insert(
        cadmpeg_core::nonblank_const!("container_kind"),
        container_kind.as_str().to_owned(),
    );

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(layers, attributes));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn header_entry(header: &HeaderMetadata, schema: Option<IfcSchema>) -> ContainerEntry {
    let mut attributes = BTreeMap::new();
    if let Some(schema) = schema {
        attributes.insert("schema_family".to_owned(), schema.family_label().to_owned());
    }
    if !header.file_schema.is_empty() {
        attributes.insert("file_schema".to_owned(), header.file_schema.join(","));
    }
    if let Some(level) = &header.implementation_level {
        attributes.insert("implementation_level".to_owned(), level.clone());
    }
    if !header.descriptions.is_empty() {
        attributes.insert(
            "file_description".to_owned(),
            header.descriptions.join("; "),
        );
    }
    if let Some(name) = &header.file_name {
        attributes.insert("file_name".to_owned(), name.clone());
    }
    if let Some(system) = &header.originating_system {
        attributes.insert("originating_system".to_owned(), system.clone());
    }
    ContainerEntry {
        name: "HEADER".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::unreported(VerbatimLabel::None),
        attributes,
    }
}

fn data_entry(inventory: &parse::DataInventory) -> ContainerEntry {
    let mut attributes = BTreeMap::new();
    attributes.insert(
        "section_count".to_owned(),
        inventory.section_count.to_string(),
    );
    attributes.insert(
        "entity_count".to_owned(),
        inventory.total_entities.to_string(),
    );
    attributes.insert(
        "unique_entity_types".to_owned(),
        inventory.entity_counts.len().to_string(),
    );
    attributes.insert(
        "product_count".to_owned(),
        inventory.product_count.to_string(),
    );
    attributes.insert(
        "geometry_count".to_owned(),
        inventory.geometry_count.to_string(),
    );
    attributes.insert(
        "property_count".to_owned(),
        inventory.property_count.to_string(),
    );
    let top = top_entities(inventory);
    if !top.is_empty() {
        attributes.insert("top_entities".to_owned(), top);
    }
    ContainerEntry {
        name: "DATA".to_owned(),
        role: ContainerRole::EntityRecords,
        storage: EntryStorage::unreported(VerbatimLabel::None),
        attributes,
    }
}

fn populate_header_attributes(
    header: &HeaderMetadata,
    schema: Option<IfcSchema>,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(schema) = schema {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.schema_family"),
            schema.family_label().to_owned(),
        );
    }
    if !header.file_schema.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.file_schema"),
            header.file_schema.join(","),
        );
    }
    if let Some(level) = &header.implementation_level {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.implementation_level"),
            level.clone(),
        );
    }
    if !header.descriptions.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.file_description"),
            header.descriptions.join("; "),
        );
    }
    if let Some(name) = &header.file_name {
        attributes.insert(cadmpeg_core::nonblank_const!("ifc.file_name"), name.clone());
    }
    if let Some(ts) = &header.time_stamp {
        attributes.insert(cadmpeg_core::nonblank_const!("ifc.time_stamp"), ts.clone());
    }
    if !header.authors.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.authors"),
            header.authors.join(", "),
        );
    }
    if !header.organizations.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.organizations"),
            header.organizations.join(", "),
        );
    }
    if let Some(preproc) = &header.preprocessor_version {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.preprocessor_version"),
            preproc.clone(),
        );
    }
    if let Some(system) = &header.originating_system {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.originating_system"),
            system.clone(),
        );
    }
    if let Some(auth) = &header.authorization {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.authorization"),
            auth.clone(),
        );
    }
}

fn populate_inventory_attributes(
    inventory: &parse::DataInventory,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    attributes.insert(
        cadmpeg_core::nonblank_const!("ifc.data_sections"),
        inventory.section_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("ifc.entity_count"),
        inventory.total_entities.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("ifc.unique_entity_types"),
        inventory.entity_counts.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("ifc.product_count"),
        inventory.product_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("ifc.geometry_count"),
        inventory.geometry_count.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("ifc.property_count"),
        inventory.property_count.to_string(),
    );
    let top = top_entities(inventory);
    if !top.is_empty() {
        attributes.insert(cadmpeg_core::nonblank_const!("ifc.top_entities"), top);
    }
    if !inventory.projects.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.project_count"),
            inventory.projects.len().to_string(),
        );
        let first = &inventory.projects[0];
        if let Some(id) = &first.global_id {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.project.global_id"),
                id.clone(),
            );
        }
        if let Some(name) = &first.name {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.project.name"),
                name.clone(),
            );
        }
        if let Some(desc) = &first.description {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.project.description"),
                desc.clone(),
            );
        }
    }
    if inventory.site_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.site_count"),
            inventory.site_count.to_string(),
        );
        if !inventory.site_names.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.site_names"),
                inventory.site_names.join(", "),
            );
        }
    }
    if inventory.building_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.building_count"),
            inventory.building_count.to_string(),
        );
        if !inventory.building_names.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.building_names"),
                inventory.building_names.join(", "),
            );
        }
    }
    if inventory.storey_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.storey_count"),
            inventory.storey_count.to_string(),
        );
        if !inventory.storey_names.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.storey_names"),
                inventory.storey_names.join(", "),
            );
        }
    }
    if inventory.space_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.space_count"),
            inventory.space_count.to_string(),
        );
    }
    if inventory.facility_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.facility_count"),
            inventory.facility_count.to_string(),
        );
    }
    if !inventory.si_units.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.si_units"),
            inventory.si_units.join(","),
        );
    }
    if !inventory.conversion_units.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.conversion_units"),
            inventory.conversion_units.join(","),
        );
    }
    if let Some(app) = inventory.applications.first() {
        if let Some(name) = &app.full_name {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.application.name"),
                name.clone(),
            );
        }
        if let Some(version) = &app.version {
            attributes.insert(
                cadmpeg_core::nonblank_const!("ifc.application.version"),
                version.clone(),
            );
        }
    }
    if inventory.duplicate_entity_ids > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("ifc.duplicate_entity_ids"),
            inventory.duplicate_entity_ids.to_string(),
        );
    }
}

fn append_semantic_losses(
    schema: Option<IfcSchema>,
    parsed: &ParsedIfc,
    losses: &mut Vec<LossNote>,
) {
    if schema.is_none() {
        let declared = if parsed.header.file_schema.is_empty() {
            "none".to_owned()
        } else {
            parsed.header.file_schema.join(",")
        };
        losses.push(IfcLossCode::SchemaUnknown.note(format!(
            "FILE_SCHEMA ({declared}) is not a recognized IFC schema family"
        )));
    }
    let inv = &parsed.inventory;
    if inv.geometry_count > 0 || inv.product_count > 0 {
        losses.push(IfcLossCode::GeometryPending.note(format!(
            "{} product entity(s) and {} geometry/representation entity(s) found; 3D geometry transfer is pending",
            inv.product_count, inv.geometry_count
        )));
    }
    if inv.property_count > 0 {
        losses.push(IfcLossCode::PropertiesPending.note(format!(
            "{} property/quantity/material/relationship entity(s) found; semantic property transfer is pending",
            inv.property_count
        )));
    }
    let spatial_total = [
        inv.projects.len(),
        inv.site_count,
        inv.building_count,
        inv.storey_count,
        inv.space_count,
        inv.facility_count,
    ]
    .into_iter()
    .try_fold(0usize, usize::checked_add);
    match spatial_total {
        Some(total) if total > 0 => {
            losses.push(IfcLossCode::SpatialPending.note(format!(
                "{total} spatial-structure entity(s) found; CADIR product/assembly projection is pending"
            )));
        }
        Some(_) => {}
        None => {
            losses.push(IfcLossCode::SpatialPending.note(
                "spatial-structure entities found (count overflowed usize); CADIR product/assembly projection is pending",
            ));
        }
    }
}

fn top_entities(inventory: &parse::DataInventory) -> String {
    let mut ranked: Vec<(&str, usize)> = inventory
        .entity_counts
        .iter()
        .map(|(name, count)| (name.as_str(), *count))
        .collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
    ranked.truncate(TOP_ENTITY_LIMIT);
    ranked
        .into_iter()
        .map(|(name, count)| format!("{name}:{count}"))
        .collect::<Vec<_>>()
        .join(",")
}
