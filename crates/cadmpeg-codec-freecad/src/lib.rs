// SPDX-License-Identifier: Apache-2.0
//! Read and write ZIP-packaged `FreeCAD` `.FCStd` documents.
//!
//! [`FcstdCodec`] implements [`cadmpeg_ir::codec::Codec`] and
//! [`cadmpeg_ir::codec::write::Encoder`]. Decode reads `Document.xml` and side
//! entries for schemas 2, 3, and 4 into [`CadIr`]. Retained writes patch
//! `Document.xml` and repack side entries deterministically while keeping
//! unedited XML records and named side entries intact.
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
mod facts;
mod gui;
mod joint;
/// Byte-offset constants generated from `docs/layouts/freecad.toml`.
mod layout;
mod loss;
mod mutation;
mod native;
mod parallel;
mod persistence;
mod placement;
mod process;
mod product;
mod topology_transfer;
mod visibility;
mod writer;

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::bytes::contains;
use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, Product, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, DecodeBody, Decoded, FormatId};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::report::{
    check::{Check, Finding},
    Severity as FindingSeverity,
};
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::ContainerSummary;

use native::EntryFacts as _;

/// The decode note of a `Geometry` decode, which keeps of the `fcstd` native
/// records only those the model names.
const GEOMETRY_NATIVE_NOTE: &str = "a geometry-depth decode keeps of the fcstd native records \
     only the document, its objects, and the entries of the model's assets; the source archive \
     holds the others";

/// `FCStd` document codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct FcstdCodec;

#[doc(hidden)]
pub use builder::{FcstdDocumentBuilder, FcstdPropertyValue};
#[doc(hidden)]
pub use mutation::FcstdPropertyOwner;

impl FcstdCodec {
    /// The carrier census of each exact-shape payload that the retained
    /// `fcstd` properties and entries of `ir` hold: its text or binary form,
    /// topology version, and recursive curve, surface, and topology family
    /// counts, one JSON object per payload in payload identity order.
    #[doc(hidden)]
    pub fn carrier_census(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
    ) -> Result<Vec<serde_json::Value>, CodecError> {
        let Some(namespace) = ir.native.namespace("fcstd") else {
            return Ok(Vec::new());
        };
        let properties =
            namespace.arena_as_for_decode::<native::PropertyRecord>(ctx, "properties")?;
        let entries = namespace.arena_as_for_decode::<native::EntryRecord>(ctx, "entries")?;
        brep::parsed_carrier_census(ctx, &properties, &entries)??
            .iter()
            .map(|record| {
                cadmpeg_core::serde_erase::json::to_value(record).map_err(CodecError::malformed)
            })
            .collect()
    }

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

/// The identity and dependency findings over the application objects.
fn object_findings(objects: &[native::ObjectRecord]) -> Vec<Finding> {
    let object_ids = objects
        .iter()
        .map(|record| record.id().as_str())
        .collect::<HashSet<_>>();
    let mut findings = Vec::new();
    if object_ids.len() != objects.len() {
        findings.push(finding(
            Check::Identity,
            "duplicate FCStd native identity",
            None,
        ));
    }
    for object in objects {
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
    findings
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
    if ir.scope() == DecodeDepth::Geometry.scope() {
        arena!(native::entry_read::read_entries(ctx, namespace));
        return Ok(object_findings(&objects));
    }
    let properties =
        arena!(namespace.arena_as_for_decode::<native::PropertyRecord>(ctx, "properties"));
    let extensions =
        arena!(namespace.arena_as_for_decode::<native::ExtensionRecord>(ctx, "extensions"));
    let entries = arena!(native::entry_read::read_entries(ctx, namespace))
        .into_iter()
        .map(|(entry, _)| entry)
        .collect::<Vec<_>>();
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
    let mut findings = object_findings(&objects);
    let object_ids = objects
        .iter()
        .map(|record| record.id().as_str())
        .collect::<HashSet<_>>();
    let entry_names = entries
        .iter()
        .map(native::EntryFacts::name)
        .collect::<HashSet<_>>();
    let property_ids = properties
        .iter()
        .map(|record| record.id.as_str())
        .collect::<HashSet<_>>();
    let extension_ids = extensions
        .iter()
        .map(|record| record.id.as_str())
        .collect::<HashSet<_>>();
    if property_ids.len() != properties.len() || extension_ids.len() != extensions.len() {
        findings.push(finding(
            Check::Identity,
            "duplicate FCStd native identity",
            None,
        ));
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
        .chain(string_table_ids.iter().map(String::as_str))
        .chain(element_maps.iter().map(|record| record.id.as_str()))
        .chain(entries.iter().map(native::EntryFacts::id))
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
        let mut design_native_losses = Vec::new();
        let mut gui_losses = Vec::new();
        let mut transfer_losses = Vec::new();
        let mut design_beyond_depth = false;
        let mut process_beyond_depth = false;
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
        if let Some((name, bytes)) = thumbnail.filter(|_| ctx.wants_native("fcstd")) {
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
        let keeps_native = ctx.depth() != DecodeDepth::Geometry && ctx.wants_native("fcstd");
        let mut omitted_history = false;
        let mut omitted_states = false;
        let mut native = cadmpeg_ir::native::NativeNamespace::default();
        let namespace = &mut native;
        if let Some(persistence) = &scan.persistence {
            namespace.set_arena(ctx, "document", std::slice::from_ref(&persistence.document))?;
        }
        if keeps_native {
            namespace.set_arena(ctx, "physical_ledger", &scan.ledger)?;
        }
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
                &|name| scan.data.contains_key(name),
                &scan.unreadable_names,
                &mut scan.losses,
            )?;
            let mut entry_records = container::entry_records(ctx, &scan, &graph.properties)?;
            let mut product_layer = product::transfer(
                ctx,
                &graph.objects,
                &graph.properties,
                &scan.data,
                &mut transfer_losses,
            )?;
            let deferred = std::mem::take(&mut product_layer.deferred);
            let joint_records =
                joint::transfer(ctx, &graph.objects, &graph.properties, &mut transfer_losses)?;
            let (shape_payloads, discarded_owners) = if ctx.wants(Product::StoredStates) {
                (
                    brep::parse_payloads(ctx, &graph.properties, &entry_records)?,
                    Vec::new(),
                )
            } else {
                parse_listed_payloads(
                    ctx,
                    &graph,
                    &entry_records,
                    &product_layer.records,
                    &joint_records,
                )?
            };
            omitted_states = ctx.depth() == DecodeDepth::Design && !discarded_owners.is_empty();
            omitted_history = ctx.depth() == DecodeDepth::Design
                && !ctx.wants(Product::ModelingHistory)
                && graph
                    .objects
                    .iter()
                    .any(|object| design::is_design_object(&object.type_name));
            let mut element_maps_given_up = Vec::new();
            let (string_tables, mut element_maps) =
                if keeps_native || ctx.wants(Product::ModelingHistory) {
                    element_map::parse(
                        ctx,
                        document_xml,
                        document.file_version.value(),
                        &graph.properties,
                        &entry_records,
                        &mut scan.losses,
                        &mut element_maps_given_up,
                    )?
                } else {
                    (native::StringTables::try_from(Vec::new())?, Vec::new())
                };
            namespace.set_arena(ctx, "objects", &graph.objects)?;
            if keeps_native {
                namespace.set_arena(ctx, "extensions", &graph.extensions)?;
                namespace.set_arena(ctx, "properties", &graph.properties)?;
                namespace.set_arena(ctx, "string_tables", string_tables.as_slice())?;
            }
            let product_nodes = &product_layer.records;
            if keeps_native {
                namespace.set_arena(ctx, "product_nodes", product_nodes)?;
                namespace.set_arena(ctx, "joints", &joint_records)?;
            }
            let drawings = drawing::transfer(ctx, &graph.objects, &graph.properties)?;
            let annotations = annotation::transfer(ctx, &graph.objects, &graph.properties)?;
            let link_targets = drawing::LinkTargets::new(&drawings)?;
            let hosts = annotation::hosts::Hosts::new(&drawings, &annotations, &link_targets);
            transfer_losses.extend(drawing::transfer_neutral(
                ctx,
                &mut ir.model,
                &drawings,
                &graph.properties,
                &scan.data,
                &link_targets,
                &hosts,
            )?);
            if keeps_native {
                namespace.set_arena(ctx, "drawings", &drawings)?;
            }
            drawing::content::enrich(
                ctx,
                &mut ir.model,
                &graph.properties,
                &scan.data,
                &mut scan.losses,
            )?;
            if keeps_native {
                namespace.set_arena(ctx, "annotations", &annotations)?;
                application::install(
                    ctx,
                    namespace,
                    &graph.objects,
                    &graph.properties,
                    &entry_records,
                )?;
            }
            let attachments =
                attachment::transfer(&graph.objects, &graph.properties, &mut transfer_losses)?;
            if keeps_native {
                namespace.set_arena(ctx, "attachments", &attachments)?;
            }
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
            let mut stored_sketches = design::v11::sketches::StoredSketches::default();
            let mut read_features = Vec::new();
            let mut read = design::FileParameters {
                parameters: Vec::new(),
                sheets: Vec::new(),
            };
            if ctx.wants(Product::ModelingHistory) {
                let design::Transfer {
                    cycle_affected,
                    losses: design_losses,
                    sketches,
                    parameters: stated,
                    features,
                    native_losses,
                } = design::transfer(
                    ctx,
                    &ir,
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
                stored_sketches = sketches;
                read = stated;
                read_features = features;
                design_native_losses = native_losses;
                transfer_losses.extend(design_losses);
                design::resolve::resolve_operation_selections(
                    &ir,
                    &mut read_features,
                    &graph.properties,
                    &topology_occurrences,
                    &cycle_affected,
                    &intermediate
                        .iter()
                        .map(|intermediate| crate::native::id_key(&intermediate.payload.id))
                        .collect(),
                );
            }
            let measurements = drawing_content::transfer(
                ctx,
                &mut ir,
                &graph.objects,
                &graph.properties,
                &scan.data,
                &mut transfer_losses,
            )?;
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
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(ir.entity_count()),
                &mut admitted_entities,
                "admit FCStd entities",
            )?;
            let mut gui_graph = if let Some(gui_view) = scan.data.get("GuiDocument.xml") {
                let sources = gui::GuiSources {
                    entries: &scan.data,
                    objects: &graph.objects,
                    properties: &graph.properties,
                    payloads: &shape_payloads,
                    topology_occurrences: &topology_occurrences,
                    requires_alpha_conversion: gui::requires_alpha_conversion(
                        document.program_version.as_deref(),
                    ),
                };
                let gui = gui::transfer(ctx, &mut ir, gui_view.window(), &sources)?;
                if ctx.depth() == DecodeDepth::Design && !discarded_owners.is_empty() {
                    unbound_styles(
                        ctx,
                        &mut ir,
                        &gui,
                        &sources,
                        &discarded_owners,
                        &entry_records,
                        gui_view.window(),
                    )?;
                }
                gui
            } else {
                gui::Graph::default()
            };
            annotation::pmi::transfer(
                ctx,
                &mut ir,
                &mut source_fidelity.annotations,
                &annotation::pmi::Sources {
                    records: &annotations,
                    properties: &graph.properties,
                    entries: &scan.data,
                    targets: &link_targets,
                    hosts: &hosts,
                    measurements: &measurements,
                    gui: &gui_graph,
                    program_version: document.program_version.as_deref(),
                },
                &mut transfer_losses,
            )?;
            if ctx.depth() < DecodeDepth::Design {
                let displayed = discarded_owners
                    .iter()
                    .filter(|owner| {
                        gui_graph.providers.iter().any(|provider| {
                            provider
                                .object
                                .as_ref()
                                .map(cadmpeg_core::text::NonBlankString::as_str)
                                == Some(**owner)
                        })
                    })
                    .count();
                if displayed > 0 {
                    transfer_losses.push(loss::FreecadLossCode::AppearanceStateNotTransferred.note(
                    format!(
                        "{displayed} shape(s) held outside the current geometry are not transferred below the design depth; their appearance state remains in the GUI document and their shapes in the side entries of their shape properties"
                    ),
                ));
                }
            }
            visibility::project(&mut ir, &gui_graph, &products.parents);
            design::hide_intermediate_bodies(&mut ir, &intermediate);
            if ctx.depth() < DecodeDepth::Design && !joint_records.is_empty() {
                design_beyond_depth = true;
            }
            if ctx.depth() < DecodeDepth::Design
                && process::holds_manufacturing(&graph.objects, &graph.properties)
            {
                process_beyond_depth = true;
            }
            if ctx.depth() >= DecodeDepth::Design {
                design::v11::project(
                    ctx,
                    &mut ir,
                    product::document_definition_id()?,
                    &design::v11::Document {
                        graph: &graph,
                        read: &read,
                        features: &read_features,
                    },
                    &design::v11::Assembly {
                        nodes: &product_layer,
                        joints: &joint_records,
                        topology: &topology_occurrences,
                    },
                    &stored_sketches,
                    &mut transfer_losses,
                )?;
                process::project(
                    &mut ir,
                    &graph.objects,
                    &graph.properties,
                    &entry_records,
                    &mut transfer_losses,
                )?;
            }
            drawing::resolve_targets(
                &mut ir,
                &products.parents,
                &graph.objects,
                &mut transfer_losses,
            );
            design_beyond_depth |=
                ctx.depth() < DecodeDepth::Design && drawing::targets_feature(&ir, &graph.objects);
            // `state` takes a discarded shape's records out of the geometry
            // and leaves its arenas in identity order, which the root
            // definition lists its bodies in. A shape discarded before
            // transfer leaves that order to this sort.
            if !discarded_owners.is_empty() {
                ir.geometry.finalize();
            }
            if ctx.wants(Product::StoredStates) {
                let pick_witnesses = design::resolve::collect_pick_witnesses(
                    &ir,
                    &graph.properties,
                    &topology_occurrences,
                );
                let mut state_ids = std::collections::HashMap::new();
                design::v11::states::state(
                    ctx,
                    &mut ir,
                    &intermediate,
                    &design::v11::states::NameSources {
                        objects: &graph.objects,
                        properties: &graph.properties,
                        element_maps: &element_maps,
                        occurrences: &topology_occurrences,
                    },
                    &mut transfer_losses,
                    &mut state_ids,
                )?;
                design::resolve::resolve_state_picks(
                    &mut ir,
                    &graph.properties,
                    &topology_occurrences,
                    &state_ids,
                    &pick_witnesses,
                )?;
            }
            let shape_entries = shape_payloads
                .into_iter()
                .map(|payload| payload.entry)
                .collect::<Vec<_>>();
            if ctx.wants(Product::ModelingHistory) {
                design::v11::omissions::charge(&ir, &read_features, &mut transfer_losses);
            }
            // A persistent name binds the record of the current model it names;
            // the records of other states are not bound.
            if keeps_native {
                let stated = design::v11::states::record_ids(&ir.geometry);
                element_map::bind_topology(
                    &mut element_maps,
                    topology_occurrences
                        .iter()
                        .filter(|occurrence| stated.contains(occurrence.topology_id.as_str())),
                );
            }
            drop(topology_occurrences);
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
            if keeps_native {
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
                native::set_arena_forked(&mut native, ctx, "entries", &entry_records, 1)?;
                native.set_arena(ctx, "gui_documents", &gui_graph.documents)?;
                native.set_arena(ctx, "gui_view_providers", &gui_graph.providers)?;
                native.set_arena(ctx, "gui_properties", &gui_graph.properties)?;
                let logical_ledger = container::logical_ledger(
                    &entry_records,
                    &graph.properties,
                    &gui_graph,
                    &shape_entries,
                    string_tables.as_slice(),
                    &element_maps,
                )?;
                native.set_arena(ctx, "logical_ledger", &logical_ledger)?;
                let physical_byte_len = scan.ledger.last().map_or(0, |span| span.span.end());
                let coverage = container::byte_coverage(
                    &scan.ledger,
                    &entry_records,
                    &logical_ledger,
                    physical_byte_len,
                );
                native.set_arena(ctx, "byte_coverage", std::slice::from_ref(&coverage))?;
                native.set_arena(ctx, "element_maps", &element_maps)?;
            } else {
                // Joint dimensions, sketch records and evaluations can name
                // individual properties even when the writer reads no archive.
                let design = &ir.design;
                let referenced = design
                    .parameters
                    .iter()
                    .filter_map(|v| v.native_ref.as_ref())
                    .chain(
                        design
                            .evaluations
                            .iter()
                            .filter_map(|v| v.native_ref.as_ref()),
                    )
                    .chain(
                        design
                            .sketch_entities
                            .iter()
                            .filter_map(|v| v.native_ref.as_ref()),
                    )
                    .chain(
                        design
                            .sketch_constraints
                            .iter()
                            .filter_map(|v| v.native_ref.as_ref()),
                    )
                    .chain(
                        design
                            .spreadsheets
                            .iter()
                            .filter_map(|v| v.native_ref.as_ref()),
                    )
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .collect::<HashSet<_>>();
                if !referenced.is_empty() {
                    native.set_arena_from(
                        ctx,
                        "properties",
                        graph
                            .properties
                            .iter()
                            .filter(|property| referenced.contains(property.id.as_str())),
                    )?;
                }
                let assets = ir
                    .model
                    .assets
                    .iter()
                    .filter_map(|asset| {
                        asset
                            .native_ref
                            .as_ref()
                            .map(cadmpeg_ir::ids::Identity::as_str)
                    })
                    .collect::<HashSet<_>>();
                entry_records.retain(|entry| assets.contains(entry.id()));
                if !entry_records.is_empty() {
                    native.set_arena(ctx, "entries", &entry_records)?;
                }
            }
        } else if decode_document && keeps_native {
            let entry_records = container::entry_records(ctx, &scan, &[])?;
            let logical_ledger = container::opaque_ledger(&entry_records)?;
            let physical_byte_len = scan.ledger.last().map_or(0, |span| span.span.end());
            let coverage = container::byte_coverage(
                &scan.ledger,
                &entry_records,
                &logical_ledger,
                physical_byte_len,
            );
            native.set_arena(ctx, "entries", &entry_records)?;
            native.set_arena(ctx, "logical_ledger", &logical_ledger)?;
            native.set_arena(ctx, "byte_coverage", std::slice::from_ref(&coverage))?;
        } else if !decode_document && keeps_native {
            let physical_byte_len = scan.ledger.last().map_or(0, |span| span.span.end());
            let coverage = container::byte_coverage::<native::EntryRecord>(
                &scan.ledger,
                &[],
                &[],
                physical_byte_len,
            );
            native.set_arena(ctx, "byte_coverage", std::slice::from_ref(&coverage))?;
        }
        if keeps_native || !native.arenas().is_empty() {
            ir.native
                .namespace_mut(cadmpeg_ir::codec_id!("fcstd"))
                .arenas_mut()
                .append(native.arenas_mut());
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
            gui_losses.extend(design_native_losses);
            gui_losses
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
        let mut body = {
            let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                ctx.depth(),
                geometry_transferred,
            ));
            body.losses = losses;
            body.notes = summary_notes;
            if omitted_history {
                body.omit(Product::ModelingHistory);
            }
            if omitted_states {
                body.omit(Product::StoredStates);
            }
            if ctx.depth() == DecodeDepth::Geometry {
                body.notes.push(GEOMETRY_NATIVE_NOTE.to_owned());
            }
            body
        };
        if design_beyond_depth {
            body.source_holds(cadmpeg_core::decode::ArenaClass::Design);
        }
        if process_beyond_depth {
            body.source_holds(cadmpeg_core::decode::ArenaClass::Process);
        }
        Ok(Decoded {
            ir,
            body,
            source_fidelity,
        })
    }

    /// Only this codec's writer reads this digest, and only a `Design`
    /// document retains the archive entries it patches, so the serialization
    /// and hash are not paid below that depth.
    fn record_codec_digests(
        &self,
        ctx: &DecodeContext<'_>,
        decoded: &mut Decoded,
    ) -> Result<(), CodecError> {
        if ctx.depth() == DecodeDepth::Design && ctx.wants_native("fcstd") {
            let digest = writer::target::uncarried_digest(ctx, &decoded.ir)?;
            decoded.source_fidelity.codec_digests.insert(
                cadmpeg_core::nonblank_const!(writer::target::UNCARRIED_DIGEST),
                digest,
            );
        }
        Ok(())
    }
}

impl EncoderBackend for FcstdCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "FCStd";
    /// Reads design records for retained-document patches and uses neutral
    /// topology when no `FCStd` graph is present.
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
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

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;

/// Retiring a shape removes its bindings, but the unbound styles still
/// belong to the model. Uniform colors need only the presence of each
/// subshape kind, not the intermediate shape's geometry or placements.
fn unbound_styles(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    graph: &gui::Graph,
    sources: &gui::GuiSources<'_, '_>,
    discarded: &[&str],
    entries: &[native::EntryRecord],
    gui_xml: &[u8],
) -> Result<(), CodecError> {
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::ids::{AppearanceId, IdentityKey};
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::topology::Color;

    let owners = discarded.iter().copied().collect::<HashSet<_>>();
    let listed = sources
        .payloads
        .iter()
        .map(|p| p.property.as_str())
        .collect::<HashSet<_>>();
    let shapes = sources
        .properties
        .iter()
        .filter(|p| {
            p.name == "Shape"
                && owners.contains(p.owner.as_str())
                && !listed.contains(p.id.as_str())
        })
        .map(|p| (p.owner.as_str(), p))
        .collect::<HashMap<_, _>>();
    let mut styles = HashMap::<_, HashMap<_, _>>::new();
    for property in &graph.properties {
        styles
            .entry(property.owner.as_str())
            .or_default()
            .insert(property.name.as_str(), property);
    }
    let color = |value: u32| {
        let [r, g, b, a] = value.to_be_bytes();
        Color::from_rgba8(
            r,
            g,
            b,
            if sources.requires_alpha_conversion {
                255 - a
            } else {
                a
            },
        )
    };
    let mut indexed = HashSet::new();
    for provider in &graph.providers {
        let Some(shape) = provider
            .object
            .as_ref()
            .and_then(|id| shapes.get(id.as_str()))
        else {
            continue;
        };
        let Some(properties) = styles.get(provider.id.as_str()) else {
            continue;
        };
        let Some(entry) = brep::direct_shape_entry(ctx, shape)? else {
            continue;
        };
        let Some(bytes) = sources
            .entries
            .get(&entry)
            .map(|view| view.window())
            .filter(|bytes| !bytes.is_empty())
        else {
            continue;
        };
        let side = |name: &str| {
            let file = properties.get(name)?.side_entries.first()?;
            sources.entries.get(file).map(|view| view.window())
        };
        // Indexed colors and materials require the actual occurrence map.
        let Some(table) = cadmpeg_core::bytes::find(bytes, b"TShapes").filter(|_| {
            !entry.to_ascii_lowercase().ends_with(".bin")
                && !properties.contains_key("ShapeAppearance")
                && ["DiffuseColor", "LineColorArray", "PointColorArray"]
                    .iter()
                    .all(|name| side(name).is_none_or(|bytes| bytes.len() <= 8))
        }) else {
            indexed.insert(shape.id.as_str());
            continue;
        };
        let name = &provider.name;
        let key = IdentityKey::encode_segment(name);
        let scalar = |name: &str| {
            properties
                .get(name)?
                .values
                .first()?
                .attributes
                .get("value")
        };
        for (token, kind, label, array, primitive) in [
            (b"Fa", "face", "Face", "DiffuseColor", None),
            (
                b"Ed",
                "edge",
                "Edge",
                "LineColorArray",
                Some((
                    "LineColor",
                    "line",
                    "LineWidth",
                    cadmpeg_core::nonblank_literal!("line_width"),
                )),
            ),
            (
                b"Ve",
                "vertex",
                "Vertex",
                "PointColorArray",
                Some((
                    "PointColor",
                    "point",
                    "PointSize",
                    cadmpeg_core::nonblank_literal!("point_size"),
                )),
            ),
        ] {
            if !bytes[table..]
                .split(u8::is_ascii_whitespace)
                .any(|part| part == token)
            {
                continue;
            }
            let mut appearance = Appearance {
                id: AppearanceId::mint(format!("fcstd:appearance:{kind}#{key}:1"))
                    .map_err(CodecError::malformed)?,
                name: Some(format!("{name} {label}1 appearance")),
                schema: Some(format!("FCStd {array}")),
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                category: None,
                base_color: None,
                textures: Vec::new(),
                properties: BTreeMap::new(),
            };
            if let Some((source, style, size, property)) = primitive {
                if let Some(packed) = scalar(source).and_then(|s| s.parse().ok()) {
                    if let Some(value) = scalar(size)
                        .and_then(|s| s.parse().ok())
                        .and_then(FiniteReal::new)
                        .filter(|v| v.get() >= 0.0)
                    {
                        appearance.properties.insert(property, value);
                    }
                    ir.model.appearances.push(Appearance {
                        id: AppearanceId::mint(format!("fcstd:appearance:{kind}#{key}"))
                            .map_err(CodecError::malformed)?,
                        name: Some(format!("{name} {style} appearance")),
                        schema: Some(format!("FCStd ViewProvider {style} style")),
                        base_color: Some(color(packed)),
                        ..appearance.clone()
                    });
                }
            }
            // The GUI reader has already checked the count and byte length.
            if let Some([_, _, _, _, r, g, b, a]) = side(array) {
                appearance.base_color = Some(color(u32::from_le_bytes([*r, *g, *b, *a])));
                ir.model.appearances.push(appearance);
            }
        }
    }
    if !indexed.is_empty() {
        let (payloads, _) = brep::parse_payloads_where(ctx, sources.properties, entries, |p| {
            indexed.contains(p.id.as_str())
        })?;
        let mut display = CadIr::empty();
        let occurrences = topology_transfer::transfer(
            ctx,
            &mut display,
            &payloads,
            sources.properties,
            &mut Vec::new(),
        )?;
        gui::transfer(
            ctx,
            &mut display,
            gui_xml,
            &gui::GuiSources {
                payloads: &payloads,
                topology_occurrences: &occurrences,
                ..*sources
            },
        )?;
        let current = ir
            .model
            .appearances
            .iter()
            .map(|a| a.id.clone())
            .collect::<HashSet<_>>();
        ir.model.appearances.extend(
            display
                .model
                .appearances
                .into_iter()
                .filter(|a| !current.contains(&a.id)),
        );
    }
    Ok(())
}

/// A decode without stored states keeps the current geometry and drops each
/// intermediate shape (§5.4) that no product definition lists. Parse the
/// payload of every other shape property, and return those payloads with the
/// owner of each shape left out. The shapes left out stay in their side
/// entries.
fn parse_listed_payloads<'g>(
    ctx: &DecodeContext<'_>,
    graph: &'g persistence::Graph,
    entries: &[native::EntryRecord],
    records: &[native::ProductNodeRecord],
    joints: &[native::joint::JointRecord],
) -> Result<(Vec<brep::ShapePayloadRecord>, Vec<&'g str>), CodecError> {
    let listed =
        product::definition_shape_owners(records, joints, &graph.objects, &graph.properties)?;
    let intermediate = design::intermediate_shape_owners(&graph.objects, &graph.properties);
    let (payloads, left_out) =
        brep::parse_payloads_where(ctx, &graph.properties, entries, |property| {
            !design::holds_intermediate(property, &intermediate)
                || (property.name == "Shape" && listed.contains(property.owner.as_str()))
        })?;
    Ok((
        payloads,
        left_out
            .into_iter()
            .map(|property| property.owner.as_str())
            .collect(),
    ))
}

#[cfg(test)]
mod test_support;
