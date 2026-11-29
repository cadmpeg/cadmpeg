// SPDX-License-Identifier: Apache-2.0
//! Read and write ZIP-packaged `FreeCAD` `.FCStd` documents.
//!
//! [`FcstdCodec`] implements [`cadmpeg_ir::codec::Codec`] and
//! [`cadmpeg_ir::codec::write::Encoder`]. Retained writes preserve
//! unedited persistence records and named side entries. Other target bands and
//! edits without a lossless serializer are rejected explicitly.
//!
//! <!-- generated: capability fcstd -->
//! Support: L5 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#freecad-fcstd)).
//! <!-- /generated: capability fcstd -->

mod annotation;
mod application;
mod application_geometry;
mod attachment;
mod brep;
mod builder;
mod container;
mod design;
mod dialect;
mod drawing;
mod drawing_content;
mod element_map;
mod gui;
mod joint;
/// Byte-offset constants generated from `docs/layouts/freecad.toml`.
mod layout;
mod loss;
mod mutation;
mod native;
mod persistence;
mod placement;
mod product;
mod topology_transfer;
mod visibility;
mod writer;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::bytes::contains;
use cadmpeg_core::decode::{DecodeContext, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, DecodeBody, Decoded, FormatId};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::{
    check::{Check, Finding},
    Severity as FindingSeverity,
};
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::ContainerSummary;

use crate::loss::FreecadLossCode;

/// `FCStd` document codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct FcstdCodec;

#[doc(hidden)]
pub use builder::{FcstdDocumentBuilder, FcstdPropertyValue};
#[doc(hidden)]
pub use mutation::FcstdPropertyOwner;

impl FcstdCodec {
    /// Change one attribute on an ordered native property value.
    #[doc(hidden)]
    pub fn set_property_value_attribute(
        &self,
        ir: &mut CadIr,
        owner: FcstdPropertyOwner<'_>,
        property: &str,
        value_order: usize,
        attribute: &str,
        value: impl Into<String>,
    ) -> Result<(), CodecError> {
        mutation::set_value_attribute(ir, owner, property, value_order, attribute, value.into())
    }
}

fn validate_native(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<Vec<Finding>, CodecError> {
    let Some(namespace) = ir.native.namespace("fcstd") else {
        return Ok(Vec::new());
    };
    macro_rules! arena {
        ($read:expr) => {
            match $read {
                Ok(records) => records,
                Err(cadmpeg_ir::native::NativeConvertError::Resource(error))
                    if matches!(error, CodecError::ResourceLimit(_)) =>
                {
                    return Err(error)
                }
                Err(error) => {
                    return Ok(vec![finding(Check::NativeLinks, error.to_string(), None)]);
                }
            }
        };
    }
    let objects = arena!(namespace.arena_as_for_decode::<native::ObjectRecord>(ctx, "objects"));
    let properties =
        arena!(namespace.arena_as_for_decode::<native::PropertyRecord>(ctx, "properties"));
    let extensions =
        arena!(namespace.arena_as_for_decode::<native::ExtensionRecord>(ctx, "extensions"));
    let entries = arena!(namespace.arena_as_for_decode::<native::EntryRecord>(ctx, "entries"));
    let physical =
        arena!(namespace.arena_as_for_decode::<native::ArchiveSpan>(ctx, "physical_ledger"));
    let logical =
        arena!(namespace.arena_as_for_decode::<native::LogicalSpan>(ctx, "logical_ledger"));
    let coverage_records =
        arena!(namespace.arena_as_for_decode::<native::ByteCoverageRecord>(ctx, "byte_coverage"));
    let mut string_table_records =
        arena!(namespace.arena_as_for_decode::<native::StringTableRecord>(ctx, "string_tables"));
    string_table_records.sort_by_key(|left| left.index);
    let string_tables = arena!(native::StringTables::try_from(string_table_records));
    let string_tables = string_tables.as_slice();
    let element_maps =
        arena!(namespace
            .arena_as_for_decode::<native::element_map::ElementMapRecord>(ctx, "element_maps"));
    let gui_providers =
        arena!(namespace
            .arena_as_for_decode::<native::GuiViewProviderRecord>(ctx, "gui_view_providers"));
    let gui_documents =
        arena!(namespace.arena_as_for_decode::<native::GuiDocumentRecord>(ctx, "gui_documents"));
    let gui_properties =
        arena!(namespace.arena_as_for_decode::<native::GuiPropertyRecord>(ctx, "gui_properties"));
    let product_nodes =
        arena!(namespace.arena_as_for_decode::<native::ProductNodeRecord>(ctx, "product_nodes"));
    let joints = arena!(namespace.arena_as_for_decode::<native::joint::JointRecord>(ctx, "joints"));
    let drawings = arena!(namespace.arena_as_for_decode::<native::DrawingRecord>(ctx, "drawings"));
    let annotations = arena!(
        namespace.arena_as_for_decode::<native::SemanticAnnotationRecord>(ctx, "annotations")
    );
    let attachments =
        arena!(namespace.arena_as_for_decode::<native::AttachmentRecord>(ctx, "attachments"));
    let shape_payloads =
        arena!(namespace.arena_as_for_decode::<brep::ShapePayloadRecord>(ctx, "shape_payloads"));
    let carrier_census =
        arena!(namespace.arena_as_for_decode::<native::CarrierCensusRecord>(ctx, "carrier_census"));
    let design_census =
        arena!(namespace.arena_as_for_decode::<native::DesignCensusRecord>(ctx, "design_census"));

    let mut findings = Vec::new();
    if carrier_census != brep::carrier_census(ctx, &shape_payloads)? {
        findings.push(finding(
            Check::PayloadIntegrity,
            "FCStd carrier census does not match parsed shape payloads",
            None,
        ));
    }
    let derived_census = (ir.scope().design && ir.model.omitted_arenas_held())
        .then(|| design::census(&objects, &ir.model.features));
    match derived_census {
        None => {}
        Some(Ok(expected)) if design_census == expected => {}
        Some(Ok(expected)) => {
            let detail = design_census
                .iter()
                .zip(&expected)
                .find(|(stored, derived)| stored != derived)
                .map_or_else(
                    || {
                        format!(
                            "stored {} records and derived {} records",
                            design_census.len(),
                            expected.len()
                        )
                    },
                    |(stored, derived)| format!("stored {stored:?} but derived {derived:?}"),
                );
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("FCStd design census does not match projected feature semantics: {detail}"),
                None,
            ));
        }
        Some(Err(error)) => findings.push(finding(
            Check::ReferentialIntegrity,
            error.to_string(),
            None,
        )),
    }
    let object_ids = objects
        .iter()
        .map(|record| record.id().as_str())
        .collect::<HashSet<_>>();
    let entry_names = entries
        .iter()
        .map(crate::native::EntryRecord::name)
        .collect::<HashSet<_>>();
    let property_ids = properties
        .iter()
        .map(|record| record.id.as_str())
        .collect::<HashSet<_>>();
    let extension_ids = extensions
        .iter()
        .map(|record| record.id.as_str())
        .collect::<HashSet<_>>();
    if object_ids.len() != objects.len()
        || property_ids.len() != properties.len()
        || extension_ids.len() != extensions.len()
    {
        findings.push(finding(
            Check::Identity,
            "duplicate FCStd native identity",
            None,
        ));
    }
    for object in &objects {
        for dependency in &object.dependencies {
            if !object_ids.contains(dependency.as_str()) {
                findings.push(finding(
                    Check::ReferentialIntegrity,
                    format!("{} has missing dependency {dependency}", object.id()),
                    Some(object.id().clone()),
                ));
            }
        }
    }
    let object_by_id = objects
        .iter()
        .map(|object| (object.id().as_str(), object))
        .collect::<HashMap<_, _>>();
    let applications_match =
        match application::matches_native(ctx, namespace, &objects, &properties, &entries) {
            Ok(matches) => matches,
            Err(cadmpeg_ir::native::NativeConvertError::Resource(CodecError::ResourceLimit(
                limit,
            ))) => {
                return Err(CodecError::ResourceLimit(limit));
            }
            Err(error) => return Ok(vec![finding(Check::NativeLinks, error.to_string(), None)]),
        };
    if !applications_match {
        findings.push(finding(
            Check::PayloadIntegrity,
            "FCStd application preservation records do not match authoritative bytes",
            None,
        ));
    }
    for attachment in &attachments {
        let missing_support = attachment.supports.iter().flatten().any(|support| {
            support.document().is_none()
                && support
                    .object()
                    .is_some_and(|object| !object_ids.contains(object))
        });
        if !object_ids.contains(attachment.object.as_str()) || missing_support {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "{} has an invalid attachment target or frame",
                    attachment.id
                ),
                Some(attachment.id.clone()),
            ));
        }
    }
    match attachment::transfer(&objects, &properties, &mut Vec::new()) {
        Ok(expected) if attachments != expected => findings.push(finding(
            Check::NativeLinks,
            "FCStd attachment graph does not match the application property graph",
            None,
        )),
        Err(error) => findings.push(finding(
            Check::NativeLinks,
            format!("FCStd attachment properties are malformed: {error}"),
            None,
        )),
        _ => {}
    }
    let mut primitive_properties =
        std::collections::HashMap::<&str, Vec<&native::PropertyRecord>>::new();
    for property in &properties {
        primitive_properties
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
    }
    let parent_map = product::ParentMap::new(&product_nodes, &objects, &primitive_properties);
    for feature in &ir.model.features {
        let operation = match feature.evaluation.definition() {
            cadmpeg_ir::features::FeatureDefinition::Operation(operation)
            | cadmpeg_ir::features::FeatureDefinition::PostProcess { operation, .. } => operation,
        };
        let cadmpeg_ir::features::FeatureOperation::Primitive { placement, .. } = operation else {
            continue;
        };
        let Some(object) = objects
            .iter()
            .find(|object| feature.native_ref.as_deref() == Some(object.id().as_str()))
        else {
            continue;
        };
        match design::primitive_placement::resolve(object, &parent_map, &primitive_properties) {
            Ok(expected)
                if expected == *placement
                    && (expected.is_some()
                        || !design::primitive_placement::carries_frame(
                            primitive_properties
                                .get(object.id().as_str())
                                .map_or(&[][..], Vec::as_slice),
                        )) => {}
            _ => findings.push(finding(
                Check::NativeLinks,
                "FCStd primitive placement does not match its resolved object and container frames",
                Some(object.id().to_owned()),
            )),
        }
    }
    let gui_provider_ids = gui_providers
        .iter()
        .map(|provider| provider.id.as_str())
        .collect::<HashSet<_>>();
    // The GUI document is read only beside the persistence document.
    let has_gui_entry =
        entry_names.contains("GuiDocument.xml") && entry_names.contains("Document.xml");
    if gui_documents.len() != usize::from(has_gui_entry) {
        findings.push(finding(
            Check::Counts,
            "FCStd GUI document record does not match GuiDocument.xml presence",
            None,
        ));
    }
    for document in &gui_documents {
        if document.states.iter().any(|state| {
            state
                .side_entries
                .iter()
                .any(|entry| !entry_names.contains(entry.as_str()))
        }) {
            findings.push(finding(
                Check::NativeLinks,
                format!("{} has a missing GUI state asset", document.id),
                Some(document.id.clone()),
            ));
        }
    }
    for provider in &gui_providers {
        if provider
            .object
            .as_ref()
            .is_some_and(|object| !object_ids.contains(object.as_str()))
        {
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("{} references a missing application object", provider.id),
                Some(provider.id.clone()),
            ));
        }
    }
    for property in &gui_properties {
        if !gui_provider_ids.contains(property.owner.as_str())
            || property
                .side_entries
                .iter()
                .any(|entry| !entry_names.contains(entry.as_str()))
        {
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("{} has a missing GUI owner or side entry", property.id),
                Some(property.id.clone()),
            ));
        }
    }
    let mut product_by_object = HashMap::new();
    for node in &product_nodes {
        product_by_object.insert(node.object.as_str(), node);
    }
    let cyclic_products = product::product_cycle_nodes(&product_by_object);
    for node in &product_nodes {
        if !object_ids.contains(node.object.as_str())
            || node
                .members()
                .iter()
                .any(|member| !object_ids.contains(member.as_str()))
            || node.prototype().is_some_and(|prototype| {
                !object_ids.contains(prototype) && node.external_document().is_none()
            })
            || node
                .placement_property()
                .is_some_and(|property| !property_ids.contains(property))
            || [node.copy_on_change_source(), node.copy_on_change_group()]
                .into_iter()
                .flatten()
                .filter(|target| target.document().is_none())
                .filter_map(|target| target.object())
                .chain(node.element_objects().iter().map(String::as_str))
                .any(|object| !object_ids.contains(object))
        {
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("{} has a missing product-structure link", node.id),
                Some(node.id.clone()),
            ));
        }
        if cyclic_products.contains(node.object.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                format!("{} participates in a product-structure cycle", node.id),
                Some(node.id.clone()),
            ));
        }
    }
    for joint in &joints {
        let missing_link = !object_ids.contains(joint.object())
            || joint.references().any(|reference| {
                reference.document().is_none()
                    && reference
                        .object()
                        .is_some_and(|object| !object_ids.contains(object))
            });
        if missing_link {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "{} has missing operands or invalid connector frames",
                    joint.id()
                ),
                Some(joint.id().to_owned()),
            ));
        }
    }
    for drawing in &drawings {
        let missing_object = !object_ids.contains(drawing.object.as_str())
            || drawing.sources.iter().flatten().any(|source| {
                source.document().is_none()
                    && source
                        .object()
                        .is_some_and(|object| !object_ids.contains(object))
            });
        let missing_entry = drawing
            .side_entries
            .iter()
            .any(|entry| !entry_names.contains(entry.as_str()));
        let missing_relationship = drawing
            .relationships
            .values()
            .flatten()
            .flatten()
            .any(|link| {
                link.document().is_none()
                    && link
                        .object()
                        .is_some_and(|object| !object_ids.contains(object))
            });
        if missing_object || missing_entry || missing_relationship {
            findings.push(finding(
                Check::NativeLinks,
                format!("{} has a missing drawing object or side entry", drawing.id),
                Some(drawing.id.clone()),
            ));
        }
    }
    for annotation in &annotations {
        let object = object_by_id.get(annotation.object.as_str());
        let missing_reference =
            annotation
                .references
                .values()
                .flatten()
                .flatten()
                .any(|reference| {
                    reference.document().is_none()
                        && reference
                            .object()
                            .is_some_and(|object| !object_ids.contains(object))
                });
        let missing_entry = annotation
            .side_entries
            .iter()
            .any(|entry| !entry_names.contains(entry.as_str()));
        if object.is_none_or(|object| object.type_name != annotation.kind.as_str())
            || missing_reference
            || missing_entry
        {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "{} has a missing annotation object, target, or asset",
                    annotation.id
                ),
                Some(annotation.id.clone()),
            ));
        }
    }
    let expected_annotation_objects = objects
        .iter()
        .filter(|object| annotation::is_annotation_type(&object.type_name))
        .map(|object| object.id().as_str())
        .collect::<HashSet<_>>();
    let annotation_objects = annotations
        .iter()
        .map(|annotation| annotation.object.as_str())
        .collect::<HashSet<_>>();
    if annotation_objects.len() != annotations.len()
        || annotation_objects != expected_annotation_objects
    {
        findings.push(finding(
            Check::Identity,
            "FCStd semantic annotation graph does not cover every annotation object exactly once",
            None,
        ));
    }
    let mut extension_names = HashSet::new();
    let mut extension_types = HashSet::new();
    for extension in &extensions {
        if !object_ids.contains(extension.owner.as_str()) {
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("{} has missing owner {}", extension.id, extension.owner),
                Some(extension.id.clone()),
            ));
        }
        if !extension_names.insert((extension.owner.as_str(), extension.name.as_str())) {
            findings.push(finding(
                Check::Identity,
                format!(
                    "{} duplicates extension name {}",
                    extension.id, extension.name
                ),
                Some(extension.id.clone()),
            ));
        }
        if !extension_types.insert((extension.owner.as_str(), extension.type_name.as_str())) {
            findings.push(finding(
                Check::Identity,
                format!(
                    "{} duplicates extension type {}",
                    extension.id, extension.type_name
                ),
                Some(extension.id.clone()),
            ));
        }
    }
    for property in &properties {
        if property.owner != native::native_id("document", "0")
            && !object_ids.contains(property.owner.as_str())
            && !extension_ids.contains(property.owner.as_str())
        {
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("{} has missing owner {}", property.id, property.owner),
                Some(property.id.clone()),
            ));
        }
        for target in property
            .links()
            .iter()
            .flatten()
            .filter_map(crate::native::LinkTarget::object)
        {
            if target.starts_with("fcstd:native:object#") && !object_ids.contains(target) {
                findings.push(finding(
                    Check::ReferentialIntegrity,
                    format!("{} has missing link target {target}", property.id),
                    Some(property.id.clone()),
                ));
            }
        }
    }
    for table in string_tables {
        if table
            .owner_property
            .as_ref()
            .is_some_and(|owner| !property_ids.contains(owner.as_str()))
            || table
                .source_entry
                .as_ref()
                .is_some_and(|entry| !entry_names.contains(entry.as_str()))
        {
            let table_id = table.id();
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("{table_id} has a missing property or side-entry link"),
                Some(table_id),
            ));
        }
    }
    let topology_ids = ir
        .geometry
        .vertices
        .iter()
        .map(|entity| entity.id.as_str())
        .chain(ir.geometry.edges.iter().map(|entity| entity.id.as_str()))
        .chain(ir.geometry.loops.iter().map(|entity| entity.id.as_str()))
        .chain(ir.geometry.faces.iter().map(|entity| entity.id.as_str()))
        .chain(ir.geometry.shells.iter().map(|entity| entity.id.as_str()))
        .chain(ir.geometry.bodies.iter().map(|entity| entity.id.as_str()))
        .collect::<HashSet<_>>();
    for map in &element_maps {
        if !property_ids.contains(map.property.as_str())
            || map
                .hasher_index
                .is_some_and(|index| index >= string_tables.len())
            || map
                .source_entry
                .as_ref()
                .is_some_and(|entry| !entry_names.contains(entry.as_str()))
        {
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!(
                    "{} has a missing property, string table, or side entry",
                    map.id
                ),
                Some(map.id.clone()),
            ));
        }
        let known_string_ids = map
            .hasher_index
            .and_then(|index| string_tables.get(index))
            .and_then(native::StringTableRecord::entries)
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| entry.string_id)
                    .collect::<HashSet<_>>()
            });
        for name in map
            .maps
            .root()
            .groups
            .iter()
            .flat_map(|group| &group.names)
            .flatten()
        {
            if let Some(known_ids) = &known_string_ids {
                if name.string_ids.iter().any(|id| !known_ids.contains(id)) {
                    findings.push(finding(
                        Check::ReferentialIntegrity,
                        format!("{} references a missing persistent string id", map.id),
                        Some(map.id.clone()),
                    ));
                }
            }
            if name
                .topology_ids
                .iter()
                .any(|id| !topology_ids.contains(id.as_str()))
            {
                findings.push(finding(
                    Check::ReferentialIntegrity,
                    format!("{} references missing neutral topology", map.id),
                    Some(map.id.clone()),
                ));
            }
        }
    }
    let mut entry_lengths = HashMap::new();
    let asset_owner_ids = property_ids
        .iter()
        .copied()
        .chain(gui_properties.iter().map(|property| property.id.as_str()))
        .chain(
            gui_documents
                .iter()
                .flat_map(|document| document.states.iter().map(|state| state.id.as_str())),
        )
        .collect::<HashSet<_>>();
    let mut expected_references = HashMap::<String, Vec<String>>::new();
    for property in &properties {
        for entry_name in property.side_entries() {
            let owners = expected_references.entry(entry_name.clone()).or_default();
            if !owners.contains(&property.id) {
                owners.push(property.id.clone());
            }
        }
    }
    for property in &gui_properties {
        for entry_name in &property.side_entries {
            let owners = expected_references.entry(entry_name.clone()).or_default();
            if !owners.contains(&property.id) {
                owners.push(property.id.clone());
            }
        }
    }
    for document in &gui_documents {
        for state in &document.states {
            for entry_name in &state.side_entries {
                let owners = expected_references.entry(entry_name.clone()).or_default();
                if !owners.contains(&state.id) {
                    owners.push(state.id.clone());
                }
            }
        }
    }
    for entry in &entries {
        entry_lengths.insert(entry.name(), entry.byte_len());
        for owner in entry.referenced_by() {
            if !asset_owner_ids.contains(owner.as_str()) {
                findings.push(finding(
                    Check::ReferentialIntegrity,
                    format!("{} has missing referencing record {owner}", entry.id()),
                    Some(entry.id().to_owned()),
                ));
            }
        }
        let expected = expected_references
            .get(entry.name())
            .map_or(&[][..], Vec::as_slice);
        if !entry
            .referenced_by()
            .iter()
            .map(String::as_str)
            .eq(expected.iter().map(String::as_str))
        {
            findings.push(finding(
                Check::ReferentialIntegrity,
                format!("{} has a stale side-entry reference relation", entry.id()),
                Some(entry.id().to_owned()),
            ));
        }
    }
    validate_span_chain("physical archive", &physical, &mut findings);
    let string_table_ids = string_tables
        .iter()
        .map(native::StringTableRecord::id)
        .collect::<Vec<_>>();
    let logical_owner_ids = property_ids
        .iter()
        .copied()
        .chain(gui_properties.iter().map(|record| record.id.as_str()))
        .chain(
            gui_documents
                .iter()
                .flat_map(|document| document.states.iter().map(|record| record.id.as_str())),
        )
        .chain(shape_payloads.iter().map(|record| record.id.as_str()))
        .chain(string_table_ids.iter().map(String::as_str))
        .chain(element_maps.iter().map(|record| record.id.as_str()))
        .chain(entries.iter().map(crate::native::EntryRecord::id))
        .collect::<HashSet<_>>();
    let mut logical_by_entry = BTreeMap::<&str, Vec<&native::LogicalSpan>>::new();
    for span in &logical {
        logical_by_entry.entry(&span.entry).or_default().push(span);
        let owner_valid = match &span.classification {
            native::LogicalClassification::Structural => true,
            native::LogicalClassification::Typed { owner }
            | native::LogicalClassification::NamedOpaque { owner } => {
                logical_owner_ids.contains(owner.as_str())
            }
        };
        if !entry_lengths.contains_key(span.entry.as_str()) || !owner_valid {
            findings.push(finding(
                Check::PayloadIntegrity,
                format!("{} has an invalid logical entry or owner", span.id),
                Some(span.id.clone()),
            ));
        }
    }
    let covered_entries = logical_by_entry.keys().copied().collect::<HashSet<_>>();
    for entry in &entries {
        if entry.byte_len() > 0 && !covered_entries.contains(entry.name()) {
            findings.push(finding(
                Check::PayloadIntegrity,
                format!("logical ledger omits nonempty entry {}", entry.name()),
                Some(entry.id().to_owned()),
            ));
        }
    }
    for (name, mut spans) in logical_by_entry {
        spans.sort_by_key(|left| left.span.start());
        let expected = entry_lengths.get(name).copied();
        validate_logical_chain(name, &spans, expected, &mut findings);
    }
    let expected_coverage = container::byte_coverage(
        &physical,
        &entries,
        &logical,
        physical
            .iter()
            .map(|span| span.span.end())
            .max()
            .unwrap_or_default(),
    );
    if coverage_records.as_slice() != [expected_coverage.clone()] || !expected_coverage.exact {
        findings.push(finding(
            Check::PayloadIntegrity,
            "FCStd byte coverage report is stale or does not prove exact closure",
            None,
        ));
    }
    Ok(findings)
}

fn finding(check: Check, message: impl Into<String>, entity: Option<String>) -> Finding {
    Finding {
        related: Vec::new(),
        check,
        rule: cadmpeg_ir::rule_name!("freecad/lib.native-records"),
        severity: FindingSeverity::Error,
        message: message.into(),
        entity,
    }
}

fn validate_span_chain(label: &str, spans: &[native::ArchiveSpan], findings: &mut Vec<Finding>) {
    let mut ordered = spans.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|left| left.span.start());
    let valid = ordered.first().is_some_and(|span| span.span.start() == 0)
        && ordered
            .windows(2)
            .all(|pair| pair[0].span.end() == pair[1].span.start());
    if !valid {
        findings.push(finding(
            Check::PayloadIntegrity,
            format!("{label} ledger has a gap, overlap, or invalid boundary"),
            None,
        ));
    }
}

fn validate_logical_chain(
    name: &str,
    spans: &[&native::LogicalSpan],
    expected_end: Option<u64>,
    findings: &mut Vec<Finding>,
) {
    let valid = expected_end.is_some()
        && spans.first().is_some_and(|span| span.span.start() == 0)
        && spans
            .windows(2)
            .all(|pair| pair[0].span.end() == pair[1].span.start())
        && expected_end.is_some_and(|end| spans.last().is_some_and(|span| span.span.end() == end));
    if !valid {
        findings.push(finding(
            Check::PayloadIntegrity,
            format!("logical ledger for {name} has a gap, overlap, or invalid boundary"),
            None,
        ));
    }
}

impl CodecBackend for FcstdCodec {
    const FORMAT: FormatId = FormatId::new(dialect::registry_ids::FORMAT);

    fn validate_native(
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        _source: Option<&cadmpeg_ir::SourceFidelity>,
    ) -> Result<Vec<Finding>, CodecError> {
        crate::validate_native(ctx, ir)
    }

    fn detect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();
        if !prefix.starts_with(b"PK\x03\x04") {
            if cadmpeg_container::ArchiveSnapshot::has_footer(prefix) {
                match cadmpeg_container::ArchiveSnapshot::contains_matching_name(
                    ctx,
                    cadmpeg_core::decode::View::over_retained(prefix),
                    |name| name == "Document.xml",
                ) {
                    Ok(true) => return Ok(Confidence::Medium),
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Ok(false) | Err(_) => {}
                }
            }
            return Ok(Confidence::No);
        }
        if container::has_document_markers(ctx, prefix)? {
            Ok(Confidence::High)
        } else if contains(prefix, b"Document.xml") {
            Ok(Confidence::Medium)
        } else {
            Ok(Confidence::Low)
        }
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let scan = container::scan(ctx, root)?;
        container::summarize(ctx, scan)
    }

    fn decode_impl(&self, ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
        let mut scan = container::scan(ctx, root)?;
        let mut admitted_entities = 0_u64;
        // The thumbnail is a product reference of the persistence document.
        let thumbnail = scan.persistence.as_ref().and_then(|_| {
            scan.data
                .get("thumbnails/Thumbnail.png")
                .map(|view| ("thumbnails/Thumbnail.png", view.window()))
                .or_else(|| {
                    scan.data
                        .get("Thumbnail.png")
                        .map(|view| ("Thumbnail.png", view.window()))
                })
        });
        let mut source_fidelity = cadmpeg_ir::SourceFidelity::for_root(root);
        let mut geometry_transferred = false;
        let mut cycle_affected_design_objects = BTreeSet::new();
        let mut stored_sketches = design::v11::sketches::StoredSketches::default();
        let mut gui_losses = Vec::new();
        let mut transfer_losses = Vec::new();
        let mut joints_beyond_depth = false;
        // One `classify` call feeds the report identity, loss, and notes. A
        // given-up `Document.xml` declares no dialect, so the source is not
        // stated.
        let dialects = scan
            .persistence
            .as_ref()
            .map(|persistence| {
                dialect::FcstdDialect::classify(&persistence.document, &persistence.schema_version)
            })
            .map(cadmpeg_core::dialect::DialectLayers::of);
        let mut ir = match (&dialects, &scan.persistence) {
            (Some(dialects), Some(persistence)) => CadIr::decoded(SourceMeta::classified(
                dialects.clone(),
                container::source_attributes(&persistence.document)?,
            )),
            _ => CadIr::empty(),
        };
        if let Some((name, bytes)) = thumbnail {
            ctx.retain_bytes(
                cadmpeg_core::decode::u64_from_index(bytes.len()),
                "retain FCStd thumbnail",
            )?;
            source_fidelity.attach_native_unknown_records(
                &mut ir,
                "fcstd",
                [UnknownRecord::retained(
                    UnknownId::compose(
                        &cadmpeg_ir::identity_namespace!("fcstd", "native", "thumbnail"),
                        cadmpeg_ir::ids::IdentityKey::encode_segment(name),
                    ),
                    0,
                    bytes.to_vec(),
                    vec![native::native_id("document", "0")],
                )]
                .into(),
                ctx,
            )?;
        }
        let unreadable_losses_at = scan.losses.len();
        let mut unreadable_drops = std::collections::BTreeMap::new();
        let namespace = ir.native.namespace_mut(cadmpeg_ir::codec_id!("fcstd"));
        if let Some(persistence) = &scan.persistence {
            namespace.set_arena(ctx, "document", std::slice::from_ref(&persistence.document))?;
        }
        namespace.set_arena(ctx, "physical_ledger", &scan.ledger)?;
        let decode_document = !ctx.container_only();
        let read_persistence = scan.persistence.as_ref().filter(|_| decode_document);
        if let Some(container::Persistence {
            document,
            schema_version,
            xml: document_xml,
        }) = read_persistence
        {
            let mut graph = persistence::parse_document(
                document_xml,
                persistence::Vocabulary::from_declaration(schema_version)?,
            )?;
            scan.losses.extend(std::mem::take(&mut graph.losses));
            unreadable_drops =
                persistence::drop_unreadable(ctx, &mut graph, &scan.unreadable_names)?;
            persistence::resolve_side_entries(
                ctx,
                &mut graph.properties,
                &scan.data,
                &scan.unreadable_names,
                &mut scan.losses,
            )?;
            let mut entry_records = container::entry_records(ctx, &scan, &graph.properties)?;
            let shape_payloads = brep::parse_payloads(ctx, &graph.properties, &entry_records)?;
            let mut element_maps_given_up = Vec::new();
            let (string_tables, mut element_maps) = element_map::parse(
                ctx,
                document_xml,
                document.file_version.value(),
                &graph.properties,
                &entry_records,
                &mut scan.losses,
                &mut element_maps_given_up,
            )?;
            namespace.set_arena(ctx, "objects", &graph.objects)?;
            namespace.set_arena(ctx, "extensions", &graph.extensions)?;
            namespace.set_arena(ctx, "properties", &graph.properties)?;
            namespace.set_arena(ctx, "shape_payloads", &shape_payloads)?;
            namespace.set_arena(
                ctx,
                "carrier_census",
                &brep::carrier_census(ctx, &shape_payloads)?,
            )?;
            namespace.set_arena(ctx, "string_tables", string_tables.as_slice())?;
            let mut product_layer = product::transfer(
                ctx,
                &graph.objects,
                &graph.properties,
                &scan.data,
                &mut transfer_losses,
            )?;
            let deferred = std::mem::take(&mut product_layer.deferred);
            let product_nodes = &product_layer.records;
            namespace.set_arena(ctx, "product_nodes", product_nodes)?;
            let joint_records =
                joint::transfer(ctx, &graph.objects, &graph.properties, &mut transfer_losses)?;
            namespace.set_arena(ctx, "joints", &joint_records)?;
            let drawings = drawing::transfer(ctx, &graph.objects, &graph.properties)?;
            let annotations = annotation::transfer(ctx, &graph.objects, &graph.properties)?;
            let link_targets = drawing::LinkTargets::new(&drawings, &annotations)?;
            drawing::transfer_neutral(
                ctx,
                &mut ir.model,
                &drawings,
                &graph.properties,
                &link_targets,
            )?;
            namespace.set_arena(ctx, "drawings", &drawings)?;
            annotation::transfer_neutral(
                ctx,
                &mut ir.model,
                &annotations,
                &graph.properties,
                &link_targets,
            )?;
            drawing::content::enrich(
                ctx,
                &mut ir.model,
                &graph.properties,
                &scan.data,
                &mut scan.losses,
            )?;
            annotation::enrich_dimensions(ctx, &mut ir.model, &graph.properties, &mut scan.losses)?;
            namespace.set_arena(ctx, "annotations", &annotations)?;
            application::install(
                ctx,
                namespace,
                &graph.objects,
                &graph.properties,
                &entry_records,
            )?;
            let attachments =
                attachment::transfer(&graph.objects, &graph.properties, &mut transfer_losses)?;
            namespace.set_arena(ctx, "attachments", &attachments)?;
            let mut curve_transfer =
                brep::transfer_text_curves(ctx, &shape_payloads, &graph.properties)?;
            let surface_transfer = brep::transfer_text_surfaces(
                ctx,
                &shape_payloads,
                &graph.properties,
                &mut curve_transfer,
            )?;
            geometry_transferred =
                !curve_transfer.curves.is_empty() || !surface_transfer.surfaces.is_empty();
            ir.geometry.curves = curve_transfer.curves;
            ir.geometry
                .add_procedural_curves(curve_transfer.procedural)?
                .map_err(CodecError::malformed)?;
            ir.geometry.surfaces = surface_transfer.surfaces;
            ir.geometry
                .add_procedural_surfaces(surface_transfer.procedural)?
                .map_err(CodecError::malformed)?;
            geometry_transferred |= application_geometry::transfer(
                ctx,
                &mut ir,
                &graph.properties,
                &entry_records,
                &mut admitted_entities,
            )?;
            let topology_occurrences = topology_transfer::transfer(
                ctx,
                &mut ir,
                &shape_payloads,
                &graph.properties,
                &mut transfer_losses,
            )?;
            let intermediate =
                design::intermediate_payloads(&graph.objects, &graph.properties, &shape_payloads);
            if ctx.depth() >= DecodeDepth::Design {
                let (cycle_affected, design_losses, sketches) = design::transfer(
                    ctx,
                    &mut ir,
                    design::DesignObjects {
                        objects: &graph.objects,
                        extensions: &graph.extensions,
                        products: product_nodes,
                    },
                    &graph.properties,
                    &shape_payloads,
                    &entry_records,
                    document.program_version.as_deref(),
                )?;
                cycle_affected_design_objects = cycle_affected;
                stored_sketches = sketches;
                transfer_losses.extend(design_losses);
                design::resolve_operation_selections(
                    ctx,
                    &mut ir,
                    &graph.properties,
                    &entry_records,
                    &topology_occurrences,
                    &cycle_affected_design_objects,
                    &intermediate
                        .iter()
                        .map(|intermediate| crate::native::id_key(&intermediate.payload.id))
                        .collect(),
                )?;
            }
            transfer_losses.extend(drawing_content::transfer(
                ctx,
                &mut ir,
                &graph.properties,
                &scan.data,
            )?);
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(ir.entity_count()),
                &mut admitted_entities,
                "admit FCStd entities",
            )?;
            let link_occurrences =
                product::link_occurrence_count(product_nodes, &graph.objects, &graph.properties)?;
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(ir.entity_count())
                    .checked_add(link_occurrences)
                    .ok_or_else(|| CodecError::malformed("FCStd entity count overflows u64"))?,
                &mut admitted_entities,
                "admit FCStd link occurrences",
            )?;
            let products = match product::transfer_neutral(
                ctx,
                &product::Sources {
                    nodes: &product_layer,
                    joints: &joint_records,
                    objects: &graph.objects,
                    properties: &graph.properties,
                    payloads: &shape_payloads,
                    bodies: &ir.geometry.bodies,
                    tessellations: &ir.model.tessellations,
                },
                deferred,
                &mut transfer_losses,
            ) {
                Ok(products) => products,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                // The bodies keep their own placements; the document root
                // definition places nothing.
                Err(error) => {
                    let root = product::document_definition_id()?;
                    transfer_losses.push(
                        cadmpeg_ir::unknown::part::GivenUpRecord::new(
                            cadmpeg_ir::ids::Identity::try_from(root.as_str())
                                .map_err(CodecError::malformed)?,
                            cadmpeg_ir::unknown::part::Cause::Undecoded,
                            format_args!("the product structure does not project: {error}"),
                        )
                        .loss(),
                    );
                    product::Products::default()
                }
            };
            product::localize_definition_bodies(
                &products.definitions,
                &products.occurrences,
                &mut ir.geometry.bodies,
            );
            ir.model.product_definitions = products.definitions;
            ir.model.occurrences = products.occurrences;
            application_geometry::mesh_placement::project(
                ctx,
                &mut ir,
                &products.parents,
                &graph.properties,
                product_nodes,
                &mut transfer_losses,
                &mut admitted_entities,
            )?;
            ir.model.assembly_joints =
                joint::transfer_neutral(&joint_records, &ir.model.occurrences)?;
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(ir.entity_count()),
                &mut admitted_entities,
                "admit FCStd entities",
            )?;
            if ctx.depth() >= DecodeDepth::Design {
                let design_census = design::census(&graph.objects, &ir.model.features)?;
                ir.native
                    .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                    .set_arena(ctx, "design_census", &design_census)?;
            }
            let mut gui_graph = if let Some(gui_view) = scan.data.get("GuiDocument.xml") {
                gui::transfer(
                    ctx,
                    &mut ir,
                    gui_view.window(),
                    &gui::GuiSources {
                        entries: &scan.data,
                        objects: &graph.objects,
                        properties: &graph.properties,
                        payloads: &shape_payloads,
                        topology_occurrences: &topology_occurrences,
                        requires_alpha_conversion: gui::requires_alpha_conversion(
                            document.program_version.as_deref(),
                        ),
                    },
                )?
            } else {
                gui::Graph::default()
            };
            visibility::project(&mut ir, &gui_graph, &products.parents);
            design::hide_intermediate_bodies(&mut ir, &intermediate);
            if ctx.depth() < DecodeDepth::Design && !ir.model.assembly_joints.is_empty() {
                joints_beyond_depth = true;
                ir.model.assembly_joints.clear();
            }
            if ctx.depth() >= DecodeDepth::Design {
                design::v11::project(
                    ctx,
                    &mut ir,
                    product::document_definition_id()?,
                    &design::v11::Document {
                        graph: &graph,
                        entries: &entry_records,
                    },
                    &design::v11::Assembly {
                        nodes: &product_layer,
                        joints: &joint_records,
                        topology: &topology_occurrences,
                    },
                    &stored_sketches,
                    &mut transfer_losses,
                )?;
            }
            design::v11::states::state(
                ctx,
                &mut ir,
                &intermediate,
                &graph.objects,
                &graph.properties,
                &mut transfer_losses,
            )?;
            // A persistent name binds the record of the current model it names;
            // the records of other states are not bound.
            let stated = design::v11::states::record_ids(&ir.geometry)
                .into_iter()
                .collect::<HashSet<_>>();
            element_map::bind_topology(
                &mut element_maps,
                topology_occurrences
                    .iter()
                    .filter(|occurrence| stated.contains(&occurrence.topology_id)),
            );
            for part in element_maps_given_up {
                scan.losses
                    .push(part.commit(ctx, &mut ir, &mut source_fidelity)?);
            }
            if let Some(part) = gui_graph.given_up.take() {
                gui_graph
                    .losses
                    .push(part.commit(ctx, &mut ir, &mut source_fidelity)?);
            }
            gui_losses = std::mem::take(&mut gui_graph.losses);
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(ir.entity_count()),
                &mut admitted_entities,
                "admit FCStd entities",
            )?;
            for (entry_name, owner) in gui_graph
                .properties
                .iter()
                .flat_map(|property| {
                    property
                        .side_entries
                        .iter()
                        .map(move |entry| (entry.as_str(), property.id.as_str()))
                })
                .chain(gui_graph.documents.iter().flat_map(|document| {
                    document.states.iter().flat_map(|state| {
                        state
                            .side_entries
                            .iter()
                            .map(move |entry| (entry.as_str(), state.id.as_str()))
                    })
                }))
            {
                if let Some(entry) = entry_records
                    .iter_mut()
                    .find(|entry| entry.name() == entry_name)
                {
                    entry.add_reference(owner)?;
                }
            }
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "entries", &entry_records)?;
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "gui_documents", &gui_graph.documents)?;
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "gui_view_providers", &gui_graph.providers)?;
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "gui_properties", &gui_graph.properties)?;
            let logical_ledger = container::logical_ledger(
                &entry_records,
                &graph.properties,
                &gui_graph,
                &shape_payloads,
                string_tables.as_slice(),
                &element_maps,
            )?;
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "logical_ledger", &logical_ledger)?;
            let physical_byte_len = scan.ledger.last().map_or(0, |span| span.span.end());
            let coverage = container::byte_coverage(
                &scan.ledger,
                &entry_records,
                &logical_ledger,
                physical_byte_len,
            );
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "byte_coverage", std::slice::from_ref(&coverage))?;
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "element_maps", &element_maps)?;
        } else if decode_document {
            let entry_records = container::entry_records(ctx, &scan, &[])?;
            let logical_ledger = container::opaque_ledger(&entry_records)?;
            let physical_byte_len = scan.ledger.last().map_or(0, |span| span.span.end());
            let coverage = container::byte_coverage(
                &scan.ledger,
                &entry_records,
                &logical_ledger,
                physical_byte_len,
            );
            let namespace = ir.native.namespace_mut(cadmpeg_ir::codec_id!("fcstd"));
            namespace.set_arena(ctx, "entries", &entry_records)?;
            namespace.set_arena(ctx, "logical_ledger", &logical_ledger)?;
            namespace.set_arena(ctx, "byte_coverage", std::slice::from_ref(&coverage))?;
        } else {
            let physical_byte_len = scan.ledger.last().map_or(0, |span| span.span.end());
            let coverage = container::byte_coverage(&scan.ledger, &[], &[], physical_byte_len);
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .set_arena(ctx, "byte_coverage", std::slice::from_ref(&coverage))?;
        }
        for (index, entry) in std::mem::take(&mut scan.unreadable).into_iter().enumerate() {
            let drops = unreadable_drops.get(&entry.name);
            let loss = entry
                .give_up(ctx, drops)?
                .commit(ctx, &mut ir, &mut source_fidelity)?;
            scan.losses.insert(unreadable_losses_at + index, loss);
        }
        let mut losses = if ctx.container_only() {
            Vec::new()
        } else {
            semantic_losses(&ir, &cycle_affected_design_objects, gui_losses)
        };
        // Charged on both decode branches: a schema outside the declared rows
        // is read with the schema-4 strategy on either path, so the charge is
        // not conditioned on the branch.
        losses.extend(transfer_losses);
        let summary_notes = container::summary_notes(&scan);
        losses.extend(scan.losses);
        let dialect_losses = dialects
            .as_ref()
            .and_then(|dialects| dialect::FcstdDialect::dialect_loss(dialects.primary()));
        losses.extend(dialect_losses);
        ctx.admit_entities(
            cadmpeg_core::decode::u64_from_index(ir.entity_count()),
            &mut admitted_entities,
            "admit FCStd entities",
        )?;
        ir.state_root_definition(
            ctx,
            product::document_definition_id()?,
            cadmpeg_ir::products::ExternalDocument::default(),
        )?;
        design::v11::state_unproduced(&mut ir);
        // Only the FCStd writer reads this digest. Below `Full` it patches
        // without one and reports the edits unverified, so the serialization and
        // hash are not paid there.
        if ctx.depth() == DecodeDepth::Design {
            let digest = writer::target::uncarried_digest(ctx, &ir)?;
            source_fidelity.codec_digests.insert(
                cadmpeg_core::nonblank_const!(writer::target::UNCARRIED_DIGEST),
                digest,
            );
        }
        let mut body = DecodeBody {
            transfer: cadmpeg_ir::report::decode::DecodeTransfer::at(
                ctx.depth(),
                geometry_transferred,
            ),
            coverage: cadmpeg_ir::report::decode::Coverage::default(),
            losses,
            notes: summary_notes,
            transfer_ledger: cadmpeg_ir::report::decode::TransferLedger::default(),
        };
        if joints_beyond_depth {
            body.source_holds(cadmpeg_core::decode::ArenaClass::Design);
        }
        Ok(Decoded {
            ir,
            body,
            source_fidelity,
        })
    }
}

impl EncoderBackend for FcstdCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "FCStd";
    /// Writes the feature tree and patches retained sources, so it plans from
    /// the design records.
    const REQUEST: DecodeDepth = DecodeDepth::Design;
    const REUSES_SOURCE: bool = true;
    const REPORT_STALE_CURRENT: bool = false;
    type Target = Catalog;
    const TARGET: Catalog =
        Catalog::new(dialect::TARGETS, None).with_replay_rows(dialect::REPLAY_ROWS);

    fn plan_resolved(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        writer::target::plan(ctx, input, &target)
    }
}

fn semantic_losses(
    ir: &CadIr,
    cycle_affected_design_objects: &BTreeSet<String>,
    gui_losses: Vec<LossNote>,
) -> Vec<LossNote> {
    let mut losses = gui_losses;
    for feature in &ir.model.features {
        let definition = match feature.evaluation.definition() {
            cadmpeg_ir::features::FeatureDefinition::PostProcess { operation, .. }
            | cadmpeg_ir::features::FeatureDefinition::Operation(operation) => operation,
        };
        let cadmpeg_ir::features::FeatureOperation::Native { kind, .. } = definition else {
            continue;
        };
        let cycle_affected = feature
            .native_ref
            .as_ref()
            .is_some_and(|id| cycle_affected_design_objects.contains(id));
        let (code, suffix) = if cycle_affected {
            (
                FreecadLossCode::FeatureCyclicHistory,
                " is retained natively because neutral dependency ordering is cycle-affected",
            )
        } else if matches!(
            kind.as_str(),
            "PartDesign::Revolution" | "PartDesign::Groove" | "Part::Revolution"
        ) {
            (
                FreecadLossCode::FeatureRevolutionNotTransferred,
                " has an unsupported revolution type, axis, selection, flag, or angular extent and remains native",
            )
        } else {
            (
                FreecadLossCode::FeatureNativeKindRetained,
                " is retained natively but has no neutral semantics",
            )
        };
        push_semantic_loss(
            &mut losses,
            code,
            &["FCStd design operation ", kind.as_str(), suffix],
            feature.native_ref.as_deref(),
        );
    }
    for entity in &ir.model.sketch_entities {
        let cadmpeg_ir::sketches::SketchGeometryDefinition::Native { native_kind } =
            entity.geometry.definition()
        else {
            continue;
        };
        push_semantic_loss(
            &mut losses,
            if matches!(
                native_kind.as_str(),
                "Part::GeomBSplineCurve" | "BSplineCurve"
            ) {
                FreecadLossCode::SketchNurbsNative
            } else {
                FreecadLossCode::SketchNativeGeometry
            },
            &[
                "FCStd sketch geometry ",
                native_kind.as_str(),
                " is retained natively but is not neutralized",
            ],
            entity.native_ref.as_deref(),
        );
    }
    for constraint in &ir.model.sketch_constraints {
        let cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Native { native_kind, .. } =
            constraint.definition.kind()
        else {
            continue;
        };
        push_semantic_loss(
            &mut losses,
            FreecadLossCode::SketchNativeConstraint,
            &[
                "FCStd sketch constraint ",
                native_kind.as_str(),
                " is retained natively but is not neutralized",
            ],
            constraint.native_ref.as_deref(),
        );
    }
    losses
}

fn push_semantic_loss(
    losses: &mut Vec<LossNote>,
    code: FreecadLossCode,
    message_parts: &[&str],
    tag: Option<&str>,
) {
    let message = message_parts.join("");
    let tag = tag.map(ToOwned::to_owned);
    losses.push(
        code.note(message).with_provenance(
            cadmpeg_ir::SourceProvenance::in_stream(
                "fcstd",
                cadmpeg_ir::stream_name!("Document.xml"),
                0,
            )
            .with_optional_tag(tag),
        ),
    );
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
