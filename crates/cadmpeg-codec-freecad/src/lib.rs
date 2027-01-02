// SPDX-License-Identifier: Apache-2.0
//! Read and write ZIP-packaged `FreeCAD` `.FCStd` documents.
//!
//! [`FcstdCodec`] implements [`cadmpeg_ir::codec::Codec`] and
//! [`cadmpeg_ir::codec::write::Encoder`]. Decode reads `Document.xml` and side
//! entries for schemas 2, 3, and 4 into [`CadIr`]. A document that nobody
//! edited is written as its source file. Other retained writes patch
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
mod drawing_formats;
mod drawing_roles;
mod element_map;
mod enumeration;
mod facts;
mod framing;
mod gui;
mod joint;
/// Byte-offset constants generated from `docs/layouts/freecad.toml`.
mod layout;
mod ledger;
mod loss;
mod mutation;
mod native;
mod persistence;
mod placement;
mod process;
mod product;
mod property_type;
mod raw_member;
mod real_list;
mod type_names;
mod visibility;
mod writer;

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, Product, View};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, DecodeBody, Decoded};
use cadmpeg_ir::design::walk::Walk as _;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::{NativeConvertError, NativeNamespace, NativeToken};
use cadmpeg_ir::report::{
    check::{Check, Finding, RuleName},
    Severity as FindingSeverity,
};
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::ContainerSummary;
use cadmpeg_ir::SourceMeta;

use native::EntryFacts as _;

const NATIVE_RECORDS: RuleName = cadmpeg_ir::rule_name!("freecad/lib.native-records");
const NATIVE_IDENTITY: RuleName = cadmpeg_ir::rule_name!("freecad/lib.native-identity");
const NATIVE_LINKS: RuleName = cadmpeg_ir::rule_name!("freecad/lib.native-links");
const NATIVE_LEDGER: RuleName = cadmpeg_ir::rule_name!("freecad/lib.native-ledger");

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
#[doc(hidden)]
pub use writer::plan_brep_file;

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
        let Some(namespace) = ir.native.own(cadmpeg_ir::codec::Codec::native_token(self)) else {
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
        mutation::set_value_attribute(
            cadmpeg_ir::codec::Codec::native_token(self),
            ir,
            owner,
            property,
            value_order,
            attribute,
            value.into(),
        )
    }
}

fn object_findings(objects: &[native::ObjectRecord]) -> Vec<Finding> {
    let object_ids = objects
        .iter()
        .map(|record| record.id().as_str())
        .collect::<HashSet<_>>();
    let mut findings = Vec::new();
    if object_ids.len() != objects.len() {
        findings.push(finding(
            Check::Identity,
            NATIVE_IDENTITY,
            "duplicate FCStd native identity",
            None,
        ));
    }
    for object in objects {
        for dependency in &object.dependencies {
            if !object_ids.contains(dependency.as_str()) {
                findings.push(finding(
                    Check::ReferentialIntegrity,
                    NATIVE_LINKS,
                    format!("{} has missing dependency {dependency}", object.id()),
                    Some(object.id().clone()),
                ));
            }
        }
    }
    findings
}

fn validate_native(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
) -> Result<Vec<Finding>, CodecError> {
    cadmpeg_ir::native::validate_own_native(
        ir.native.own(token),
        NATIVE_RECORDS,
        "FCStd native records are invalid",
        |namespace| native_findings(ctx, namespace, ir),
    )
}

fn native_findings(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
    ir: &CadIr,
) -> Result<Vec<Finding>, NativeConvertError> {
    let objects = namespace.arena_as_for_decode::<native::ObjectRecord>(ctx, "objects")?;
    if ir.scope() == DecodeDepth::Geometry.scope() {
        native::entry_read::read_entries(ctx, namespace)?;
        return Ok(object_findings(&objects));
    }
    let properties = namespace.arena_as_for_decode::<native::PropertyRecord>(ctx, "properties")?;
    let extensions = namespace.arena_as_for_decode::<native::ExtensionRecord>(ctx, "extensions")?;
    let entries = native::entry_read::read_entries(ctx, namespace)?
        .into_iter()
        .map(|(entry, _)| entry)
        .collect::<Vec<_>>();
    let physical = namespace.arena_as_for_decode::<native::ArchiveSpan>(ctx, "physical_ledger")?;
    let logical = namespace.arena_as_for_decode::<native::LogicalSpan>(ctx, "logical_ledger")?;
    let coverage_records =
        namespace.arena_as_for_decode::<native::ByteCoverageRecord>(ctx, "byte_coverage")?;
    let mut string_table_records =
        namespace.arena_as_for_decode::<native::StringTableRecord>(ctx, "string_tables")?;
    string_table_records.sort_by_key(|left| left.index);
    let string_tables = native::StringTables::try_from(string_table_records)?;
    let string_tables = string_tables.as_slice();
    let element_maps = namespace
        .arena_as_for_decode::<native::element_map::ElementMapRecord>(ctx, "element_maps")?;
    let gui_providers = namespace
        .arena_as_for_decode::<native::GuiViewProviderRecord>(ctx, "gui_view_providers")?;
    let gui_documents =
        namespace.arena_as_for_decode::<native::GuiDocumentRecord>(ctx, "gui_documents")?;
    let gui_properties =
        namespace.arena_as_for_decode::<native::GuiPropertyRecord>(ctx, "gui_properties")?;
    let product_nodes =
        namespace.arena_as_for_decode::<native::ProductNodeRecord>(ctx, "product_nodes")?;
    let joints = namespace.arena_as_for_decode::<native::joint::JointRecord>(ctx, "joints")?;
    let drawings = namespace.arena_as_for_decode::<native::DrawingRecord>(ctx, "drawings")?;
    let annotations =
        namespace.arena_as_for_decode::<native::SemanticAnnotationRecord>(ctx, "annotations")?;
    let attachments =
        namespace.arena_as_for_decode::<native::AttachmentRecord>(ctx, "attachments")?;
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
            NATIVE_IDENTITY,
            "duplicate FCStd native identity",
            None,
        ));
    }
    let object_by_id = objects
        .iter()
        .map(|object| (object.id().as_str(), object))
        .collect::<HashMap<_, _>>();
    let applications_match =
        application::matches_native(ctx, namespace, &objects, &properties, &entries)?;
    if !applications_match {
        findings.push(finding(
            Check::PayloadIntegrity,
            cadmpeg_ir::rule_name!("freecad/lib.native-applications"),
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
                NATIVE_LINKS,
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
            NATIVE_LINKS,
            "FCStd attachment graph does not match the application property graph",
            None,
        )),
        Err(error) => findings.push(finding(
            Check::NativeLinks,
            NATIVE_LINKS,
            format!("FCStd attachment properties are malformed: {error}"),
            None,
        )),
        _ => {}
    }
    let gui_provider_ids = gui_providers
        .iter()
        .map(|provider| provider.id.as_str())
        .collect::<HashSet<_>>();
    let has_gui_entry =
        entry_names.contains("GuiDocument.xml") && entry_names.contains("Document.xml");
    if gui_documents.len() != usize::from(has_gui_entry) {
        findings.push(finding(
            Check::Counts,
            cadmpeg_ir::rule_name!("freecad/lib.native-counts"),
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
                NATIVE_LINKS,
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
                NATIVE_LINKS,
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
                NATIVE_LINKS,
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
                NATIVE_LINKS,
                format!("{} has a missing product-structure link", node.id),
                Some(node.id.clone()),
            ));
        }
        if cyclic_products.contains(node.object.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                NATIVE_LINKS,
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
                NATIVE_LINKS,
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
                NATIVE_LINKS,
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
                NATIVE_LINKS,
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
            NATIVE_IDENTITY,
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
                NATIVE_LINKS,
                format!("{} has missing owner {}", extension.id, extension.owner),
                Some(extension.id.clone()),
            ));
        }
        if !extension_names.insert((extension.owner.as_str(), extension.name.as_str())) {
            findings.push(finding(
                Check::Identity,
                NATIVE_IDENTITY,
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
                NATIVE_IDENTITY,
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
                NATIVE_LINKS,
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
                    NATIVE_LINKS,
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
                NATIVE_LINKS,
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
        .chain(ir.geometry.regions.iter().map(|entity| entity.id.as_str()))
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
                NATIVE_LINKS,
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
                        NATIVE_LINKS,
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
                    NATIVE_LINKS,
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
    let mut seen_references = HashSet::new();
    let mut expected_references = HashMap::<String, Vec<String>>::new();
    for property in &properties {
        for entry_name in property.side_entries() {
            let owners = expected_references.entry(entry_name.clone()).or_default();
            if seen_references.insert((entry_name.as_str(), property.id.as_str())) {
                owners.push(property.id.clone());
            }
        }
    }
    for property in &gui_properties {
        for entry_name in &property.side_entries {
            let owners = expected_references.entry(entry_name.clone()).or_default();
            if seen_references.insert((entry_name.as_str(), property.id.as_str())) {
                owners.push(property.id.clone());
            }
        }
    }
    for document in &gui_documents {
        for state in &document.states {
            for entry_name in &state.side_entries {
                let owners = expected_references.entry(entry_name.clone()).or_default();
                if seen_references.insert((entry_name.as_str(), state.id.as_str())) {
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
                    NATIVE_LINKS,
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
                NATIVE_LINKS,
                format!("{} has a stale side-entry reference relation", entry.id()),
                Some(entry.id().to_owned()),
            ));
        }
    }
    if !container::is_exact_chain(physical.iter().map(|span| span.span), None) {
        findings.push(finding(
            Check::PayloadIntegrity,
            NATIVE_LEDGER,
            "physical archive ledger has a gap, overlap, or invalid boundary",
            None,
        ));
    }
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
                NATIVE_LEDGER,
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
                NATIVE_LEDGER,
                format!("logical ledger omits nonempty entry {}", entry.name()),
                Some(entry.id().to_owned()),
            ));
        }
    }
    for (name, spans) in logical_by_entry {
        let exact = entry_lengths.get(name).is_some_and(|len| {
            container::is_exact_chain(spans.iter().map(|span| span.span), Some(*len))
        });
        if !exact {
            findings.push(finding(
                Check::PayloadIntegrity,
                NATIVE_LEDGER,
                format!("logical ledger for {name} has a gap, overlap, or invalid boundary"),
                None,
            ));
        }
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
            NATIVE_LEDGER,
            "FCStd byte coverage report is stale or does not prove exact closure",
            None,
        ));
    }
    Ok(findings)
}

fn finding(
    check: Check,
    rule: RuleName,
    message: impl Into<String>,
    entity: Option<String>,
) -> Finding {
    Finding {
        entity,
        ..Finding::new(check, rule, FindingSeverity::Error, message.into())
    }
}

impl CodecBackend for FcstdCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn validate_native(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &CadIr,
        _source: Option<&cadmpeg_ir::SourceFidelity>,
    ) -> Result<Vec<Finding>, CodecError> {
        crate::validate_native(ctx, token, ir)
    }

    fn detect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        container::confidence(ctx, prefix.window())
    }

    fn is_package(members: &[&str]) -> bool {
        members
            .iter()
            .any(|name| container::is_document_member(name))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let side = cadmpeg_core::decode::DecodeArena::new();
        let scan = container::scan(ctx, root, &side)?;
        container::summarize(ctx, scan)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let side = cadmpeg_core::decode::DecodeArena::new();
        let mut scan = container::scan(ctx, root, &side)?;
        let mut admitted_entities = 0_u64;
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
        let mut design_native_losses = Vec::new();
        let mut gui_losses = Vec::new();
        let mut transfer_losses = Vec::new();
        let mut design_beyond_depth = false;
        let mut process_beyond_depth = false;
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
        let keeps_native = native::keeps_native(ctx);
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
                &|name| scan.data.contains_key(name) || scan.shapes.contains_key(name),
                &scan.unreadable_names,
                &mut scan.losses,
            )?;
            drawing::give_up_malformed(&graph.objects, &mut graph.properties, &mut scan.losses)?;
            let gui = scan.data.get("GuiDocument.xml").map(|view| view.window());
            let escaped = gui.is_some_and(|xml| cadmpeg_core::bytes::contains(xml, b"&#"));
            let mut shapes = std::mem::take(&mut scan.shapes);
            let mut dedicated = HashSet::new();
            let mut shared = HashSet::new();
            for property in &graph.properties {
                let names = if property.type_name == "Part::PropertyPartShape" {
                    &mut dedicated
                } else {
                    &mut shared
                };
                names.extend(property.side_entries().iter().map(String::as_str));
            }
            shapes.retain(|name, bytes| {
                if dedicated.contains(name.as_str())
                    && !shared.contains(name.as_str())
                    && !escaped
                    && !gui.is_some_and(|xml| {
                        name.contains(['&', '<', '>', '"', '\''])
                            || cadmpeg_core::bytes::contains(xml, name.as_bytes())
                    })
                {
                    return true;
                }
                let bytes = side.alloc(std::mem::take(bytes).into_boxed_slice());
                scan.data.insert(name.clone(), View::over_retained(bytes));
                false
            });
            let entry_records = container::entry_records(ctx, &scan, &shapes, &graph.properties)?;
            let mut product_layer = product::transfer(
                ctx,
                &graph.objects,
                &graph.properties,
                &scan.data,
                &mut transfer_losses,
            )?;
            product::copies::transfer(
                ctx,
                &mut product_layer,
                product::copies::CopySources {
                    objects: &graph.objects,
                    properties: &graph.properties,
                    entries: &scan.data,
                    shapes: &entry_records,
                },
                design::is_design_object,
                &mut transfer_losses,
            )?;
            let document_bytes = scan
                .data
                .get("Document.xml")
                .map_or(&[][..], |view| view.window());
            let mut document_given_up = Vec::new();
            let deferred = std::mem::take(&mut product_layer.deferred);
            let joint_records = run_document_part(
                ctx,
                "joint-table",
                document_bytes,
                [
                    cadmpeg_core::decode::ArenaClass::Model,
                    cadmpeg_core::decode::ArenaClass::Design,
                ],
                &mut transfer_losses,
                &mut document_given_up,
                |losses| joint::transfer(&graph.objects, &graph.properties, losses),
            )?
            .unwrap_or_default();
            let coordinate_systems = graph
                .objects
                .iter()
                .filter(|object| object.type_name == "PartDesign::CoordinateSystem")
                .map(|object| object.id().as_str())
                .collect::<HashSet<_>>();
            let (mut shapes_read, discarded_shapes) = if ctx.wants(Product::StoredStates) {
                brep::pipeline::read(ctx, &graph.properties, &entry_records, |property| {
                    !product::copies::repeats_copies(property, &product_layer.records)
                        && !coordinate_systems.contains(property.owner.as_str())
                })?
            } else {
                parse_listed_payloads(
                    ctx,
                    &graph,
                    &entry_records,
                    &product_layer.records,
                    &joint_records,
                )?
            };
            omitted_states = ctx.depth() == DecodeDepth::Design
                && discarded_shapes.iter().any(|shape| {
                    !product::copies::repeats_copies(shape, &product_layer.records)
                        && !coordinate_systems.contains(shape.owner.as_str())
                });
            omitted_history = ctx.depth() == DecodeDepth::Design
                && !ctx.wants(Product::ModelingHistory)
                && (graph.objects.iter().any(|object| {
                    design::is_design_object(&object.type_name) || object.type_name == "App::VarSet"
                }) || !design::draft::features(&graph.objects, &graph.properties).is_empty());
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
            let (drawings, link_targets) = run_document_part(
                ctx,
                "drawing-table",
                document_bytes,
                [cadmpeg_core::decode::ArenaClass::Model],
                &mut transfer_losses,
                &mut document_given_up,
                |_| {
                    let drawings = drawing::transfer(&graph.objects, &graph.properties)?;
                    let link_targets = drawing_roles::LinkTargets::new(&drawings)?;
                    Ok((drawings, link_targets))
                },
            )?
            .unwrap_or_default();
            let annotations = annotation::transfer(&graph.objects, &graph.properties);
            let hosts = annotation::hosts::Hosts::new(&drawings, &annotations, &link_targets);
            // discarded-value: failed drawing transfer is recorded via document_given_up
            let _ = run_document_part(
                ctx,
                "drawing-neutral",
                document_bytes,
                [cadmpeg_core::decode::ArenaClass::Model],
                &mut transfer_losses,
                &mut document_given_up,
                |losses| {
                    losses.extend(drawing::transfer_neutral(
                        ctx,
                        &mut ir.model,
                        &drawings,
                        &graph.properties,
                        &scan.data,
                        &link_targets,
                        &hosts,
                    )?);
                    Ok(())
                },
            )?;
            if keeps_native {
                namespace.set_arena(ctx, "drawings", &drawings)?;
            }
            // discarded-value: failed drawing content enrichment is recorded via document_given_up
            let _ = run_document_part(
                ctx,
                "drawing-content",
                document_bytes,
                [cadmpeg_core::decode::ArenaClass::Model],
                &mut scan.losses,
                &mut document_given_up,
                |losses| drawing::content::enrich(ctx, &mut ir.model, &graph.properties, losses),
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
            let attachments = run_document_part(
                ctx,
                "attachment-graph",
                document_bytes,
                [
                    cadmpeg_core::decode::ArenaClass::Model,
                    cadmpeg_core::decode::ArenaClass::Design,
                ],
                &mut transfer_losses,
                &mut document_given_up,
                |losses| attachment::transfer(&graph.objects, &graph.properties, losses),
            )?
            .unwrap_or_default();
            if keeps_native {
                namespace.set_arena(ctx, "attachments", &attachments)?;
            }
            shapes_read.install_tables(&mut ir);
            application_geometry::transfer(
                ctx,
                &mut ir,
                &graph.properties,
                &entry_records,
                &mut admitted_entities,
            )?;
            let (shape_payloads, topology_occurrences) =
                shapes_read.install_topology(&mut ir, &mut transfer_losses);
            let link_selections = product::selections::project(
                ctx,
                &mut ir,
                product_nodes,
                &graph.properties,
                &entry_records,
                &mut transfer_losses,
            )?;
            let (mut entry_records, mut archived) = native::entry_read::Archived::split(
                entry_records,
                &scan.data,
                &scan.deflated,
                keeps_native,
            );
            let compared = scan
                .data
                .get("GuiDocument.xml")
                .map(|gui| {
                    gui::compared_shape_entries(gui.window(), &graph.objects, &graph.properties)
                })
                .unwrap_or_default();
            shapes.retain(|name, _| compared.contains(name.as_str()));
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
                    in_cycle,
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
                        topology: &topology_occurrences,
                        dropped: &graph.dropped,
                        consumed_path_arrays: &product_layer.consumed_path_arrays,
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
                    &in_cycle,
                    &intermediate
                        .iter()
                        .map(|intermediate| crate::native::id_key(&intermediate.payload.id))
                        .collect(),
                );
            }
            let measurements = run_document_part(
                ctx,
                "drawing-measurements",
                document_bytes,
                [cadmpeg_core::decode::ArenaClass::Model],
                &mut transfer_losses,
                &mut document_given_up,
                |losses| {
                    drawing_content::transfer(
                        ctx,
                        &mut ir,
                        &graph.objects,
                        &graph.properties,
                        &scan.data,
                        losses,
                    )
                },
            )?
            .unwrap_or_default();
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
            let products = run_document_part(
                ctx,
                "product-structure",
                document_bytes,
                [cadmpeg_core::decode::ArenaClass::Model],
                &mut transfer_losses,
                &mut document_given_up,
                |losses| {
                    product::transfer_neutral(
                        ctx,
                        &product::Sources {
                            nodes: &product_layer,
                            joints: &joint_records,
                            objects: &graph.objects,
                            properties: &graph.properties,
                            payloads: &shape_payloads,
                            bodies: &ir.geometry.bodies,
                            tessellations: &ir.model.tessellations,
                            selections: &link_selections,
                        },
                        deferred,
                        losses,
                    )
                },
            )?
            .unwrap_or_default();
            product::localize_definition_bodies(&products, &mut ir.geometry.bodies);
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
                    shapes: &shapes,
                    objects: &graph.objects,
                    properties: &graph.properties,
                    payloads: &shape_payloads,
                    discarded: if ctx.depth() == DecodeDepth::Design {
                        &discarded_shapes
                    } else {
                        &[]
                    },
                    topology_occurrences: &topology_occurrences,
                    requires_alpha_conversion: gui::color::requires_alpha_conversion(
                        document.program_version.as_deref(),
                    ),
                };
                gui::transfer(ctx, &mut ir, gui_view.window(), &sources)?
            } else {
                gui::Graph::default()
            };
            // discarded-value: failed PMI transfer is recorded via document_given_up
            let _ = run_document_part(
                ctx,
                "pmi-annotations",
                document_bytes,
                [cadmpeg_core::decode::ArenaClass::Model],
                &mut transfer_losses,
                &mut document_given_up,
                |losses| {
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
                        losses,
                    )
                },
            )?;
            if ctx.depth() < DecodeDepth::Design {
                let displayed = discarded_shapes
                    .iter()
                    .filter(|shape| {
                        !product::copies::repeats_copies(shape, product_nodes)
                            && !coordinate_systems.contains(shape.owner.as_str())
                    })
                    .filter(|shape| {
                        gui_graph.providers.iter().any(|provider| {
                            provider
                                .object
                                .as_ref()
                                .map(cadmpeg_core::text::NonBlankString::as_str)
                                == Some(shape.owner.as_str())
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
            // discarded-value: failed GUI link override projection is recorded via document_given_up
            let _ = run_document_part(
                ctx,
                "gui-link-overrides",
                document_bytes,
                [cadmpeg_core::decode::ArenaClass::Model],
                &mut transfer_losses,
                &mut document_given_up,
                |_| {
                    gui::link_override::project(
                        &mut ir,
                        &mut gui_graph,
                        &graph.objects,
                        &products.parents,
                        gui::color::requires_alpha_conversion(document.program_version.as_deref()),
                    )
                },
            )?;
            visibility::project(
                &mut ir,
                &gui_graph,
                &graph.properties,
                &shape_payloads,
                &products.parents,
            );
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
                let definition = native::document_definition_id()?;
                let projection = project_layer(
                    ctx,
                    &cadmpeg_ir::codec_id!("fcstd"),
                    &mut ir,
                    &mut transfer_losses,
                    |ir, losses| {
                        design::v11::project(
                            ctx,
                            ir,
                            definition,
                            &design::v11::Document {
                                graph: &graph,
                                read: &read,
                                features: &read_features,
                                entries: &scan.data,
                            },
                            &design::v11::Assembly {
                                nodes: &product_layer,
                                joints: &joint_records,
                                topology: &topology_occurrences,
                            },
                            &stored_sketches,
                            losses,
                        )
                    },
                )?
                .unwrap_or_default();
                design_native_losses.retain(|loss| {
                    loss.feature
                        .as_ref()
                        .is_none_or(|feature| !projection.texts.contains(feature))
                });
                let mut builder = cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(
                    &mut source_fidelity.annotations,
                ));
                for unfold in design::v11::unfolds::derived(&ir.design.features).into_values() {
                    builder.exactness(unfold, cadmpeg_ir::Exactness::Derived);
                }
                source_fidelity.annotations = builder.build();
                let read = run_document_part(
                    ctx,
                    "process-plan",
                    document_bytes,
                    [cadmpeg_core::decode::ArenaClass::Process],
                    &mut transfer_losses,
                    &mut document_given_up,
                    |losses| {
                        process::project(
                            &mut ir,
                            graph.schema,
                            &graph.objects,
                            &graph.properties,
                            &entry_records,
                            losses,
                        )
                    },
                )?
                .unwrap_or_default();
                transfer_losses.extend(
                    projection
                        .unheld
                        .into_iter()
                        .filter(|(object, _)| !read.contains(object))
                        .map(|(_, note)| note),
                );
            }
            drawing::resolve_targets(
                &mut ir,
                &products.parents,
                &graph.objects,
                &mut transfer_losses,
            );
            design_beyond_depth |= ctx.depth() < DecodeDepth::Design
                && drawing::targets_feature(&ir, &graph.objects, &graph.properties);
            if !discarded_shapes.is_empty() {
                ir.geometry.finalize();
            }
            if ctx.wants(Product::StoredStates) {
                let pick_witnesses = design::resolve::collect_pick_witnesses(
                    ctx,
                    &ir,
                    &graph.properties,
                    &topology_occurrences,
                )?;
                let mut state_ids = std::collections::HashMap::new();
                design::v11::states::state(
                    ctx,
                    &mut ir,
                    &intermediate,
                    &design::v11::states::NameSources {
                        schema: graph.schema,
                        objects: &graph.objects,
                        properties: &graph.properties,
                        element_maps: &element_maps,
                        occurrences: &topology_occurrences,
                    },
                    &mut transfer_losses,
                    &mut state_ids,
                )?;
                design::resolve::resolve_state_picks(
                    ctx,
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
            GivenUpPart::commit_all(
                document_given_up,
                ctx,
                &mut ir,
                &mut source_fidelity,
                &mut transfer_losses,
            )?;
            GivenUpPart::commit_all(
                element_maps_given_up,
                ctx,
                &mut ir,
                &mut source_fidelity,
                &mut scan.losses,
            )?;
            GivenUpPart::commit_all(
                gui_graph.given_up.take(),
                ctx,
                &mut ir,
                &mut source_fidelity,
                &mut gui_graph.losses,
            )?;
            gui_losses = std::mem::take(&mut gui_graph.losses);
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(ir.entity_count()),
                &mut admitted_entities,
                "admit FCStd entities",
            )?;
            if keeps_native {
                let mut entries = archived
                    .iter_mut()
                    .rev()
                    .map(|entry| (entry.name().to_owned(), entry))
                    .collect::<HashMap<_, _>>();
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
                    if let Some(entry) = entries.get_mut(entry_name) {
                        entry.add_reference(owner)?;
                    }
                }
                native.set_arena_forked(ctx, Schedule::default(), "entries", &archived, 1)?;
                let members = archived
                    .iter()
                    .map(|entry| (entry.name(), entry.stored()))
                    .chain(
                        scan.unreadable
                            .iter()
                            .map(|entry| (entry.name.as_str(), entry.stored)),
                    )
                    .collect();
                if let Some((id, framing)) =
                    framing::record(ctx, &scan.ledger, root.window(), members)?
                {
                    source_fidelity.insert_retained_record(id, framing)?;
                }
                native.set_arena(ctx, "gui_documents", &gui_graph.documents)?;
                native.set_arena(ctx, "gui_view_providers", &gui_graph.providers)?;
                native.set_arena(ctx, "gui_properties", &gui_graph.properties)?;
                let logical_ledger = ledger::logical_ledger(
                    &archived,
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
                    &archived,
                    &logical_ledger,
                    physical_byte_len,
                );
                native.set_arena(ctx, "byte_coverage", std::slice::from_ref(&coverage))?;
                native.set_arena(ctx, "element_maps", &element_maps)?;
            } else {
                let design = &ir.design;
                let stubs = ir.native_unknowns("fcstd")?;
                let mut referenced =
                    cadmpeg_ir::native_refs::targets(&ir.model, design, &ir.process);
                entry_records.retain(|entry| referenced.contains(entry.id()));
                referenced.extend(
                    stubs
                        .iter()
                        .flat_map(|stub| &stub.links)
                        .map(cadmpeg_ir::ids::Identity::as_str),
                );
                let property_ids = graph
                    .properties
                    .iter()
                    .map(|property| property.id.as_str())
                    .collect::<HashSet<_>>();
                let mut selections = SelectionPropertyRefs {
                    property_ids: &property_ids,
                    referenced: &mut referenced,
                };
                for feature in &design.features {
                    feature.walk(ctx, &mut selections)?;
                }
                for entity in &design.sketch_entities {
                    if let Some(cadmpeg_ir::design::options::NativeOption::Text(
                        cadmpeg_ir::design::dimension::Dimension::Literal(text),
                    )) = entity.source_settings.get("fcstd:external_link_property")
                    {
                        if let Some(&id) = property_ids.get(text.as_str()) {
                            referenced.insert(id);
                        }
                    }
                }
                let mut properties = graph
                    .properties
                    .iter()
                    .filter(|property| referenced.contains(property.id.as_str()))
                    .peekable();
                if properties.peek().is_some() {
                    native.set_arena_from(ctx, "properties", properties)?;
                }
                if !entry_records.is_empty() {
                    native.set_arena(ctx, "entries", &entry_records)?;
                }
            }
        } else if decode_document && keeps_native {
            let entry_records = container::entry_records(ctx, &scan, &scan.shapes, &[])?;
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
                .own_mut(token)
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
            gui_losses.extend(design_native_losses.into_iter().map(|loss| loss.note));
            gui_losses
        };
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
            native::document_definition_id()?,
            cadmpeg_ir::ExternalDocument::default(),
        )?;
        design::v11::state_unproduced(&mut ir);
        let mut body = {
            let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                ctx.depth(),
                ir.has_transferred_geometry(),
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

    fn record_codec_digests(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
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
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::UnverifiedHistory;
    const COMPARES_UNEDITED: bool = false;
    type Target = Catalog;
    const TARGET: Catalog =
        cadmpeg_ir::write_catalog!(dialect::TARGETS, None).with_replay_rows(dialect::REPLAY_ROWS);

    fn plan_resolved(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        writer::target::plan(ctx, token, input, &target)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;

fn is_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    characters
        .next()
        .is_some_and(|character| character == '_' || character.is_ascii_alphabetic())
        && characters.all(|character| {
            character == '_'
                || character == '-'
                || character == '.'
                || character.is_ascii_alphanumeric()
        })
}

/// A decode without stored states keeps the current geometry and drops each
/// intermediate shape (§5.4) that no product definition lists. Parse the
/// payload of every other shape property, and return those payloads with the
/// property of each shape left out. The shapes left out stay in their side
/// entries.
fn parse_listed_payloads<'g>(
    ctx: &DecodeContext<'_>,
    graph: &'g persistence::Graph,
    entries: &[native::EntryRecord],
    records: &[native::ProductNodeRecord],
    joints: &[native::joint::JointRecord],
) -> Result<(brep::pipeline::Read, Vec<&'g native::PropertyRecord>), CodecError> {
    let listed =
        product::definition_shape_owners(records, joints, &graph.objects, &graph.properties)?;
    let intermediate = design::intermediate_shape_owners(&graph.objects, &graph.properties);
    brep::pipeline::read(ctx, &graph.properties, entries, |property| {
        !product::copies::repeats_copies(property, records)
            && (!design::holds_intermediate(property, &intermediate)
                || (property.name == "Shape" && listed.contains(property.owner.as_str())))
    })
}

struct SelectionPropertyRefs<'a, 'b> {
    property_ids: &'a HashSet<&'b str>,
    referenced: &'a mut HashSet<&'b str, cadmpeg_ir::identity_hash::FastBuildHasher>,
}

impl cadmpeg_ir::design::walk::Visit<'_> for SelectionPropertyRefs<'_, '_> {
    fn selection<O: cadmpeg_ir::design::selection::MemberOrder>(
        &mut self,
        selection: &cadmpeg_ir::design::selection::Selection<O>,
    ) -> Result<(), CodecError> {
        if let Some(native) = &selection.native {
            for text in native.iter() {
                if let Some(&id) = self.property_ids.get(text.as_str()) {
                    self.referenced.insert(id);
                }
            }
        }
        Ok(())
    }
}

fn run_document_part<T, const N: usize>(
    ctx: &DecodeContext<'_>,
    kind: &'static str,
    document_xml: &[u8],
    classes: [cadmpeg_core::decode::ArenaClass; N],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    given_up: &mut Vec<GivenUpPart>,
    decode: impl FnOnce(&mut Vec<cadmpeg_ir::report::loss::LossNote>) -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    let mut part_losses = Vec::new();
    match ctx.run_part(|| decode(&mut part_losses))? {
        Ok(value) => {
            losses.extend(part_losses);
            Ok(Some(value))
        }
        Err(error) => {
            let cause = match error {
                CodecError::NotImplemented(_) | CodecError::ResourceLimit(_) => {
                    cadmpeg_ir::unknown::part::Cause::Undecoded
                }
                _ => cadmpeg_ir::unknown::part::Cause::Unreadable,
            };
            let part = cadmpeg_ir::unknown::part::Part::at(
                dialect::registry_ids::FORMAT,
                kind,
                0,
                document_xml,
                classes,
            )
            .named("Document.xml")
            .in_stream(cadmpeg_ir::stream_name!("Document.xml"))
            .digest_only();
            given_up.push(cadmpeg_ir::unknown::part::DecodeParts::give_up_part(
                ctx, part, cause, error,
            )?);
            Ok(None)
        }
    }
}

#[cfg(test)]
mod test_support;
