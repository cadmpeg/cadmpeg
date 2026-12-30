// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for STEP AP242 Business Object Model XML
//! (ISO/TS 10303-3001) and Domain Model XML (ISO/TS 10303-4442) documents
//! (`.stpx` and compressed `.stpxZ` / `.stpA`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeDepth, View};
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::graph::{Descent, Refusal};
use cadmpeg_core::text::{insert_attribute_text, NonBlankString};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{AttributeId, IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{ContainerKind, ContainerSummary, SourceFidelity};
use roxmltree::{Document, Node, ParsingOptions};

use crate::archive::{self, OpenedExchange, Package};
use crate::dialect::StepDialect;
use crate::ids::{self, key_word, kind};
use crate::loss::StepLossCode;
use crate::reader::product::{document_definition_id, MAX_OCCURRENCES};

mod pmi;
mod schema;
mod write;
pub(crate) mod xml;

pub(crate) use write::{write_stpx_package, StpxWriteProfile, WrittenPartMember};

const DEFAULT_XML_NODES_LIMIT: u32 = 2_000_000;

fn is_supported_or_benign_root(name: &str) -> bool {
    SUPPORTED_OR_BENIGN_ROOTS.contains(&name) || pmi::SUPPORTED_PMI_ROOTS.contains(&name)
}

/// Metadata-only or benign structural root element names inside
/// `AP242DataContainer` that do not carry geometry or PMI dropped by this
/// read-only product-structure decoder.
const SUPPORTED_OR_BENIGN_ROOTS: &[&str] = &[
    "Activity",
    "ActivityMethod",
    "Address",
    "ApplicationDomain",
    "Approval",
    "Certification",
    "Class",
    "Classification",
    "ComponentPlacement",
    "Contract",
    "CreationProperty",
    "DataEnvironment",
    "DateAndPerson",
    "DateTime",
    "Document",
    "Event",
    "ExchangeContext",
    "File",
    "FileCreation",
    "FileFormat",
    "InformationUsageRight",
    "Language",
    "Organization",
    "Part",
    "Person",
    "PersonInOrganization",
    "Project",
    "PropertyDefinition",
    "RepresentationContext",
    "SecurityClassification",
    "TimeInterval",
    "Unit",
    "ViewContext",
    "WorkOrder",
    "WorkRequest",
];

/// Identifies the AP242 XML model family and root namespace URI.
pub(crate) fn classify_stpx(bytes: &[u8]) -> DialectMatch {
    let (dialect, model) = if crate::encodings::is_ap242_bo_model_xml(bytes) {
        (StepDialect::Ap242BoModelXml, "bo_model")
    } else {
        (StepDialect::Ap242DomainModelXml, "domain_model")
    };
    let mut declared = BTreeMap::new();
    declared.insert(
        cadmpeg_core::nonblank_literal!("xml_schema_model"),
        model.to_owned(),
    );
    if let Some((ns, version)) = crate::encodings::matched_ap242_xml_schema(bytes) {
        if let Ok(text) = std::str::from_utf8(ns) {
            declared.insert(
                cadmpeg_core::nonblank_literal!("xml_root_namespace"),
                text.to_owned(),
            );
        }
        declared.insert(
            cadmpeg_core::nonblank_literal!("xml_schema_version"),
            version.to_owned(),
        );
    }
    DialectMatch::admitted(dialect.id()).with_declared(declared)
}

fn parse_document<'a>(
    bytes: &'a [u8],
    ctx: &DecodeContext<'_>,
) -> Result<Document<'a>, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| CodecError::malformed(format!("AP242 XML is not valid UTF-8: {error}")))?;
    let limit = u32::try_from(ctx.policy().limits.max_entities)
        .unwrap_or(DEFAULT_XML_NODES_LIMIT)
        .clamp(1, DEFAULT_XML_NODES_LIMIT);
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: limit,
        entity_resolver: None,
    };
    Document::parse_with_options(text, options)
        .map_err(|error| CodecError::malformed(format!("AP242 XML parse error: {error}")))
}

/// Inspects an opened `.stpx` or `.stpxZ`/`.stpA` AP242 XML document.
pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    _root: View<'_>,
    opened: &OpenedExchange<'_>,
) -> Result<ContainerSummary, CodecError> {
    let bytes = opened.text.window();
    let matched = classify_stpx(bytes);
    let doc = parse_document(bytes, ctx)?;
    let root_el = doc.root_element();
    let fallback_root_ns = matched.declared().get("xml_root_namespace").cloned();
    let root_ns = xml::root_ap242_namespace(root_el).or(fallback_root_ns.as_deref());

    let mut entries = Vec::new();
    let mut losses = Vec::new();
    let mut notes = Vec::new();

    if xml::child(root_el, "Header").is_some() {
        entries.push(ContainerEntry {
            name: "Header".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::unreported(VerbatimLabel::None),
            attributes: BTreeMap::default(),
        });
    }

    let mut container_count = 0usize;
    let mut part_count = 0usize;
    let mut file_count = 0usize;
    let mut unknown_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for container in xml::children(root_el, "DataContainer") {
        container_count = container_count
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("AP242 XML container count overflow"))?;
        let container_type = match xml::resolve_ap242_xsi_type(container, root_ns) {
            Ok(t) => t,
            Err(foreign) => {
                losses.push(StepLossCode::OpaqueRecordPreserved.note(format!(
                    "AP242 XML DataContainer has foreign or unbound xsi:type '{}' (namespace {:?}); not decoded",
                    foreign.raw, foreign.namespace
                )));
                continue;
            }
        };
        if container_type.is_some_and(|t| t != "AP242DataContainer") {
            let label = container_type.unwrap_or("unspecified");
            losses.push(StepLossCode::OpaqueRecordPreserved.note(format!(
                "AP242 XML DataContainer of type {label} is not decoded"
            )));
            continue;
        }
        for el in container.children().filter(Node::is_element) {
            let name = xml::local_name(el);
            match name {
                "Part" => {
                    part_count = part_count
                        .checked_add(1_usize)
                        .ok_or_else(|| CodecError::malformed("AP242 XML part count overflow"))?;
                }
                "File" => {
                    file_count = file_count
                        .checked_add(1_usize)
                        .ok_or_else(|| CodecError::malformed("AP242 XML file count overflow"))?;
                }
                _ if !is_supported_or_benign_root(name) => {
                    let count = unknown_counts.entry(name).or_default();
                    *count = count
                        .checked_add(1_usize)
                        .ok_or_else(|| CodecError::malformed("AP242 XML element count overflow"))?;
                }
                _ => {}
            }
        }
    }

    let mut attributes = BTreeMap::new();
    attributes.insert("containers".to_owned(), container_count.to_string());
    attributes.insert("parts".to_owned(), part_count.to_string());
    attributes.insert("files".to_owned(), file_count.to_string());
    if !unknown_counts.is_empty() {
        let joined = unknown_counts
            .iter()
            .map(|(name, count)| format!("{name}:{count}"))
            .collect::<Vec<_>>()
            .join(",");
        attributes.insert("unknown_elements".to_owned(), joined);
    }
    entries.push(ContainerEntry {
        name: "DataContainer".to_owned(),
        role: ContainerRole::EntityRecords,
        storage: EntryStorage::unreported(VerbatimLabel::None),
        attributes,
    });

    if let Some(ns) = matched.declared().get("xml_root_namespace") {
        notes.push(format!("schema {ns}; dialect {}", matched.dialect()));
    } else {
        notes.push(format!("dialect {}", matched.dialect()));
    }

    let kind = match &opened.package {
        Package::Bare => ContainerKind::Flat,
        Package::Gzip => ContainerKind::CompressedAscii,
        Package::Zip(zip) => {
            let mut zip_entries = zip
                .archive
                .container_entries(|name| archive::classify_entry(name, &zip.root_name));
            if let Some(root_entry) = zip_entries
                .iter_mut()
                .find(|entry| entry.name == zip.root_name)
            {
                root_entry.attributes.insert(
                    "logical_sections".to_owned(),
                    "Header,DataContainer".to_owned(),
                );
            }
            notes.insert(0, format!("root {}", zip.root_name));
            losses.extend(archive::recovery::losses(&zip.archive));
            losses.extend(archive::excluded_root_losses(zip));
            return Ok(ContainerSummary::new(
                DialectLayers::of(matched),
                ContainerKind::Zip,
                zip_entries,
                losses,
                notes,
            ));
        }
    };

    Ok(ContainerSummary::new(
        DialectLayers::of(matched),
        kind,
        entries,
        losses,
        notes,
    ))
}

/// Decodes an opened `.stpx` or `.stpxZ`/`.stpA` AP242 XML document into
/// neutral `CadIr` product structure, placements, and external part references.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
    opened: &OpenedExchange<'_>,
) -> Result<Decoded, CodecError> {
    let bytes = opened.text.window();
    let matched = classify_stpx(bytes);
    let source_digest = Sha256Digest::digest(root.window());

    let mut source_attributes = BTreeMap::new();
    match &opened.package {
        Package::Bare => {}
        Package::Gzip => {
            source_attributes.insert(
                cadmpeg_core::nonblank_literal!("container_kind"),
                ContainerKind::CompressedAscii.as_str().to_owned(),
            );
            source_attributes.insert(
                cadmpeg_core::nonblank_literal!("compression"),
                "gzip".to_owned(),
            );
        }
        Package::Zip(zip) => {
            source_attributes.insert(
                cadmpeg_core::nonblank_literal!("container_kind"),
                ContainerKind::Zip.as_str().to_owned(),
            );
            source_attributes.insert(
                cadmpeg_core::nonblank_literal!("archive_root"),
                zip.root_name.clone(),
            );
        }
    }
    for (key, value) in matched.declared() {
        source_attributes.insert(key.clone(), value.clone());
    }

    let mut body = DecodeBody::new(if ctx.container_only() {
        DecodeTransfer::ContainerOnly {}
    } else {
        DecodeTransfer::at(DecodeDepth::Design, false)
    });

    let mut ir = CadIr::empty();
    let mut source_fidelity = SourceFidelity::new(source_digest);

    if ctx.container_only() {
        ir.source = Some(SourceMeta::classified(
            DialectLayers::of(matched),
            source_attributes,
        ));
        return Ok(Decoded {
            ir,
            body,
            source_fidelity,
        });
    }

    let doc = parse_document(bytes, ctx)?;
    let root_el = doc.root_element();
    let fallback_root_ns = matched.declared().get("xml_root_namespace").cloned();
    let root_ns = xml::root_ap242_namespace(root_el).or(fallback_root_ns.as_deref());
    extract_header_attributes(root_el, &mut source_attributes, &mut body.losses);

    let mut index = XmlIndex {
        root_ns,
        ..XmlIndex::default()
    };
    let mut pmi_collector = pmi::PmiCollector::default();
    pmi_collector.set_root_namespace(root_ns);
    let mut parts: Vec<Node<'_, '_>> = Vec::new();
    let mut unsupported_counts: BTreeMap<&str, usize> = BTreeMap::new();

    for container in xml::children(root_el, "DataContainer") {
        let container_type = match xml::resolve_ap242_xsi_type(container, root_ns) {
            Ok(t) => t,
            Err(foreign) => {
                body.losses.push(StepLossCode::OpaqueRecordPreserved.note(format!(
                    "AP242 XML DataContainer has foreign or unbound xsi:type '{}' (namespace {:?}); refusing to decode as AP242DataContainer",
                    foreign.raw, foreign.namespace
                )));
                continue;
            }
        };
        if container_type.is_some_and(|t| t != "AP242DataContainer") {
            let label = container_type.unwrap_or("unspecified");
            body.losses
                .push(StepLossCode::OpaqueRecordPreserved.note(format!(
                    "AP242 XML DataContainer of type {label} is not decoded"
                )));
            continue;
        }
        for el in container.children().filter(Node::is_element) {
            let name = xml::local_name(el);
            match name {
                "Unit" => index.add_unit(el),
                "ExchangeContext" => index.add_exchange_context(el),
                "File" => index.add_file(el),
                "Document" => index.add_document(el),
                "RepresentationContext" => index.add_representation_context(el),
                "ComponentPlacement" => index.add_component_placement(el),
                "Part" => parts.push(el),
                _ if pmi::SUPPORTED_PMI_ROOTS.contains(&name) => {
                    pmi_collector.visit_container_child(el);
                }
                _ if !SUPPORTED_OR_BENIGN_ROOTS.contains(&name) => {
                    let count = unsupported_counts.entry(name).or_default();
                    *count = count.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("AP242 XML unsupported element count overflow")
                    })?;
                }
                _ => {}
            }
        }
        pmi_collector.scan_nested_pmi(container);
    }

    let (default_units, default_scale_to_mm, unit_stated) = index.default_length_unit();

    let mut views: Vec<ParsedView<'_, '_>> = Vec::new();
    let mut view_by_uid: HashMap<&str, usize> = HashMap::new();
    let mut occ_owner: HashMap<&str, usize> = HashMap::new();
    let mut occ_defining_geom: HashMap<&str, &str> = HashMap::new();

    let mut view_counter = 0usize;
    let mut used_def_ids: BTreeSet<String> = BTreeSet::new();

    for part in parts {
        let part_uid = xml::uid(part);
        let part_number = xml::read_id(part).map(str::to_owned);
        let part_name = xml::child(part, "Name")
            .and_then(xml::read_text_select)
            .or_else(|| part_number.clone());
        let part_description = xml::child(part, "Description").and_then(xml::read_text_select);
        let part_type = xml::child(part, "PartTypes").and_then(xml::read_class_select);

        let versions_el = xml::child(part, "Versions");
        let mut had_view = false;
        if let Some(versions_el) = versions_el {
            for version in xml::children(versions_el, "PartVersion") {
                let version_id = xml::read_id(version).map(str::to_owned);
                let version_desc =
                    xml::child(version, "Description").and_then(xml::read_text_select);
                let Some(views_el) = xml::child(version, "Views") else {
                    continue;
                };
                for view in xml::children(views_el, "PartView") {
                    had_view = true;
                    let idx = views.len();
                    let v_uid = xml::uid(view);
                    let v_id = xml::read_id(view).map(str::to_owned);
                    let v_desc = xml::child(view, "Description").and_then(xml::read_text_select);
                    let is_assembly_type = match xml::resolve_ap242_xsi_type(view, root_ns) {
                        Ok(Some("AssemblyDefinition")) => true,
                        Ok(_) => false,
                        Err(foreign) => {
                            body.losses.push(StepLossCode::OpaqueRecordPreserved.note(format!(
                                "AP242 XML PartView '{}' has foreign or unbound xsi:type '{}' (namespace {:?})",
                                v_uid.unwrap_or("<unnamed>"),
                                foreign.raw,
                                foreign.namespace
                            )));
                            false
                        }
                    };
                    let def_id = allocate_def_id(v_uid, view_counter, &mut used_def_ids);
                    view_counter = view_counter
                        .checked_add(1_usize)
                        .ok_or_else(|| CodecError::malformed("AP242 XML view counter overflow"))?;
                    if let Some(u) = v_uid {
                        if index.record_uid(u, view) {
                            view_by_uid.insert(u, idx);
                        } else {
                            view_by_uid.remove(u);
                        }
                    }
                    let mut single_occ_geoms = Vec::new();
                    for occ in xml::children(view, "Occurrence") {
                        register_occurrence(
                            occ,
                            idx,
                            &mut index,
                            &mut occ_owner,
                            &mut occ_defining_geom,
                            &mut single_occ_geoms,
                        );
                    }
                    let defining_geom = xml::child(view, "DefiningGeometry").and_then(xml::uid_ref);
                    let doc_assignments = collect_doc_assignments(view);
                    let mut bom_properties = BTreeMap::new();
                    if let Some(ver) = &version_id {
                        insert_bom(&mut bom_properties, "part_version", ver);
                    }
                    if let Some(vid) = &v_id {
                        insert_bom(&mut bom_properties, "part_view", vid);
                    }
                    if let Some(pt) = &part_type {
                        insert_bom(&mut bom_properties, "part_type", pt);
                    }
                    let usages = xml::children(view, "ViewOccurrenceRelationship").collect();
                    views.push(ParsedView {
                        uid: v_uid,
                        def_id,
                        part_number: part_number.clone(),
                        source_name: part_name.clone(),
                        description: v_desc
                            .or_else(|| version_desc.clone())
                            .or_else(|| part_description.clone()),
                        is_assembly_type,
                        defining_geom,
                        single_occ_geoms,
                        doc_assignments,
                        bom_properties,
                        usages,
                        has_children: false,
                        has_external_storage: false,
                    });
                }
            }
        }
        if !had_view {
            let def_id = allocate_def_id(part_uid, view_counter, &mut used_def_ids);
            view_counter = view_counter
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("AP242 XML view counter overflow"))?;
            let mut bom_properties = BTreeMap::new();
            if let Some(pt) = &part_type {
                insert_bom(&mut bom_properties, "part_type", pt);
            }
            views.push(ParsedView {
                uid: part_uid,
                def_id,
                part_number,
                source_name: part_name,
                description: part_description,
                is_assembly_type: false,
                defining_geom: None,
                single_occ_geoms: Vec::new(),
                doc_assignments: collect_doc_assignments(part),
                bom_properties,
                usages: Vec::new(),
                has_children: false,
                has_external_storage: false,
            });
        }
    }

    // Collect assembly usage edges first so root detection and assembly flags
    // are exact before populating IR definitions.
    let mut edges_by_parent: Vec<Vec<UsageEdge<'_>>> =
        (0..views.len()).map(|_| Vec::new()).collect();
    let mut referenced_as_child: BTreeSet<usize> = BTreeSet::new();
    let mut any_translation = false;

    for (parent_idx, view) in views.iter().enumerate() {
        for rel in &view.usages {
            let rel_uid = xml::uid(*rel);
            let rel_type = match xml::resolve_ap242_xsi_type(*rel, root_ns) {
                Ok(t) => t,
                Err(foreign) => {
                    body.losses.push(StepLossCode::OpaqueRecordPreserved.note(format!(
                        "AP242 XML ViewOccurrenceRelationship '{}' has foreign or unbound xsi:type '{}' (namespace {:?}); not decoded",
                        rel_uid.unwrap_or("<unnamed>"),
                        foreign.raw,
                        foreign.namespace
                    )));
                    continue;
                }
            };
            let rel_kind_str = xml::child(*rel, "RelationType").and_then(xml::read_class_select);
            let is_supported = match rel_type {
                Some("NextAssemblyOccurrenceUsage" | "PromissoryUsage") => true,
                Some(_) => false,
                None => rel_kind_str.as_deref().is_some_and(|k| {
                    let lower = k.to_ascii_lowercase();
                    lower.contains("next assembly") || lower.contains("promissory")
                }),
            };
            if !is_supported {
                let label = rel_type
                    .or(rel_kind_str.as_deref())
                    .unwrap_or("unspecified");
                body.losses
                    .push(StepLossCode::OpaqueRecordPreserved.note(format!(
                        "AP242 XML ViewOccurrenceRelationship of type {label} is not decoded"
                    )));
                continue;
            }
            let Some(related_uid) = xml::child(*rel, "Related").and_then(xml::uid_ref) else {
                body.losses.push(
                    StepLossCode::OccurrenceNoLocalProduct
                        .note("AP242 XML usage relationship is missing Related uidRef"),
                );
                continue;
            };
            if index.duplicate_uids.contains(related_uid) {
                body.losses
                    .push(StepLossCode::OccurrenceNoLocalProduct.note(format!(
                        "AP242 XML usage relationship references duplicate uid {related_uid:?}"
                    )));
                continue;
            }
            let Some(&child_idx) = occ_owner
                .get(related_uid)
                .or_else(|| view_by_uid.get(related_uid))
            else {
                body.losses
                    .push(StepLossCode::OccurrenceNoLocalProduct.note(format!(
                        "AP242 XML usage relationship references unknown target {related_uid:?}"
                    )));
                continue;
            };
            let occ_name = xml::read_id(*rel).map(str::to_owned);
            let (placement, placement_diagnosed) = resolve_usage_placement(
                *rel,
                related_uid,
                view.uid,
                &index,
                default_scale_to_mm,
                &mut body.losses,
            );
            if placement.is_some_and(|t| {
                let rows = t.affine_rows();
                rows[0][3] != 0.0 || rows[1][3] != 0.0 || rows[2][3] != 0.0
            }) {
                any_translation = true;
            }
            edges_by_parent[parent_idx].push(UsageEdge {
                rel_uid,
                name: occ_name,
                child_idx,
                transform: placement,
                placement_diagnosed,
            });
            referenced_as_child.insert(child_idx);
        }
    }

    if any_translation && !unit_stated {
        body.losses.push(StepLossCode::DocumentLengthUnitAssumed.note(
            "AP242 XML declares no ExchangeContext.DefaultUnit; translation vectors assumed to be millimetres",
        ));
    }

    for (idx, edges) in edges_by_parent.iter().enumerate() {
        if !edges.is_empty() {
            views[idx].has_children = true;
        }
    }

    // Build IR ProductDefinitions and resolve external document links.
    let mut admitted_ir_entities = 0u64;
    let mut extra_attributes = Vec::new();
    let mut attr_counter = 0usize;

    for view in &mut views {
        let is_assembly = view.is_assembly_type || view.has_children;
        let external_link = resolve_external_link(view, &index, &mut body.losses);
        let mut storage = Storage::Embedded;
        if let Some((doc, secondary_docs)) = external_link {
            if is_assembly {
                body.losses.push(StepLossCode::ExternalLinkBesideComponents.note(format!(
                    "AP242 XML assembly '{}' has child occurrences and also references external file '{}'; keeping components and storing the link as a source attribute",
                    view.def_id,
                    doc.path.as_ref().map_or("", NonBlankString::as_str)
                )));
                extra_attributes.push(make_document_attribute(&view.def_id, &doc, attr_counter));
                attr_counter = attr_counter
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("AP242 XML attribute counter overflow"))?;
            } else {
                storage = Storage::External(doc);
                view.has_external_storage = true;
            }
            for sec in secondary_docs {
                extra_attributes.push(make_document_attribute(&view.def_id, &sec, attr_counter));
                attr_counter = attr_counter
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("AP242 XML attribute counter overflow"))?;
            }
        }
        let mut def = ProductDefinition::new(view.def_id.clone(), storage);
        def.kind = Some(if is_assembly {
            ProductDefinitionKind::Assembly
        } else {
            ProductDefinitionKind::Part
        });
        def.source_name.clone_from(&view.source_name);
        def.label.clone_from(&view.source_name);
        def.description.clone_from(&view.description);
        def.part_number.clone_from(&view.part_number);
        def.bom_properties = std::mem::take(&mut view.bom_properties);
        def.units.clone_from(&default_units);
        ir.model.product_definitions.push(def);
    }

    ir.model.attributes.extend(extra_attributes);

    // Determine root views.
    let roots: Vec<usize> = (0..views.len())
        .filter(|idx| !referenced_as_child.contains(idx))
        .collect();

    let mut owned: BTreeMap<usize, Vec<OccurrenceId>> = BTreeMap::new();
    let mut used_occ_ids: BTreeSet<String> = BTreeSet::new();
    let mut occ_counter = 0usize;

    let wrap_in_doc_root = match roots.as_slice() {
        [] => false,
        [sole] => views[*sole].has_external_storage,
        _ => true,
    };

    if wrap_in_doc_root {
        let doc_id = document_definition_id();
        let mut root_def = ProductDefinition::root(doc_id, ExternalDocument::default());
        for &root_idx in &roots {
            if ir.model.occurrences.len() >= MAX_OCCURRENCES {
                body.losses.push(
                    StepLossCode::OccurrenceExpansionOutputTruncated.note(format!(
                        "AP242 XML occurrence decoding stopped at its limit of {MAX_OCCURRENCES} occurrences"
                    )),
                );
                break;
            }
            let occ_id = allocate_occ_id(None, occ_counter, &mut used_occ_ids);
            occ_counter = occ_counter
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("AP242 XML occurrence counter overflow"))?;
            let proto = views[root_idx].def_id.clone();
            ir.model.occurrences.push(Occurrence::new(
                occ_id.clone(),
                proto,
                Some(Transform::identity()),
            ));
            root_def.occurrences.push(occ_id);
            ctx.admit_entities(
                u64_from_index(ir.entity_count()),
                &mut admitted_ir_entities,
                "stpx_root_occurrence",
            )?;
        }
        ir.model.product_definitions.push(root_def);
    } else if let [sole] = roots.as_slice() {
        ir.model.product_definitions[*sole].storage = Storage::File {
            document: ExternalDocument::default(),
            source: None,
        };
    }

    // Walk assembly hierarchy with cycle and depth bounds.
    let depth_limit = ctx.policy().limits.max_recursion_depth;
    let mut walk = Descent::new(depth_limit);
    let mut truncated = false;
    let mut depth_truncated = 0usize;
    let mut cycle_count = 0usize;

    'roots: for &root_idx in &roots {
        if truncated {
            break;
        }
        walk.start(root_idx);
        while let Some((parent_idx, next)) = walk.next_edge(|idx| edges_by_parent[idx].len()) {
            let edge = &edges_by_parent[parent_idx][next];
            match walk.enter(edge.child_idx) {
                Ok(()) => {}
                Err(Refusal::Depth) => {
                    depth_truncated = depth_truncated.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("AP242 XML depth truncation counter overflow")
                    })?;
                    continue;
                }
                Err(Refusal::Cycle) => {
                    cycle_count = cycle_count
                        .checked_add(1_usize)
                        .ok_or_else(|| CodecError::malformed("AP242 XML cycle counter overflow"))?;
                    continue;
                }
            }
            if ir.model.occurrences.len() >= MAX_OCCURRENCES {
                truncated = true;
                break 'roots;
            }
            let occ_id = allocate_occ_id(edge.rel_uid, occ_counter, &mut used_occ_ids);
            occ_counter = occ_counter
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("AP242 XML occurrence counter overflow"))?;
            let proto = views[edge.child_idx].def_id.clone();
            if edge.transform.is_none() && !edge.placement_diagnosed {
                body.losses
                    .push(StepLossCode::NauoPlacementUnresolved.note(format!(
                        "AP242 XML occurrence '{occ_id}' has no resolved placement transform"
                    )));
            }
            let mut occurrence = Occurrence::new(occ_id.clone(), proto, edge.transform);
            occurrence.name.clone_from(&edge.name);
            ir.model.occurrences.push(occurrence);
            owned.entry(parent_idx).or_default().push(occ_id);
            ctx.admit_entities(
                u64_from_index(ir.entity_count()),
                &mut admitted_ir_entities,
                "stpx_assembly_occurrence",
            )?;
        }
    }

    for (parent_idx, occs) in owned {
        ir.model.product_definitions[parent_idx]
            .occurrences
            .extend(occs);
    }

    if truncated {
        body.losses.push(
            StepLossCode::OccurrenceExpansionOutputTruncated.note(format!(
                "AP242 XML occurrence decoding stopped at its limit of {MAX_OCCURRENCES} occurrences"
            )),
        );
    }
    if depth_truncated > 0 {
        body.losses.push(StepLossCode::DecodeWarning.note(format!(
            "AP242 XML omitted {depth_truncated} occurrence(s) past the recursion depth limit of {depth_limit}"
        )));
    }
    if cycle_count > 0 {
        body.losses.push(StepLossCode::DecodeWarning.note(format!(
            "AP242 XML omitted {cycle_count} occurrence(s) closing an assembly cycle"
        )));
    }
    for (name, count) in unsupported_counts {
        body.losses
            .push(StepLossCode::OpaqueRecordPreserved.note(format!(
            "AP242 XML element {name} ({count}) is not decoded by this product-structure reader"
        )));
    }

    ir.source = Some(SourceMeta::classified(
        DialectLayers::of(matched),
        source_attributes,
    ));

    let target_registry = resolve_external_part21_members(
        ctx,
        token,
        &opened.package,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
        &mut body.notes,
    )?;

    let view_def_by_uid: HashMap<&str, ProductDefinitionId> = views
        .iter()
        .filter_map(|v| {
            v.uid
                .filter(|u| !index.duplicate_uids.contains(u))
                .map(|u| (u, v.def_id.clone()))
        })
        .collect();
    let pmi_ctx = pmi::PmiDecodeContext {
        collector: &pmi_collector,
        index: &index,
        package: &opened.package,
        targets: &target_registry,
        view_def_by_uid: &view_def_by_uid,
        external_duplicate_uids: &index.duplicate_uids,
        default_scale_to_mm,
        default_unit_stated: unit_stated,
    };
    pmi::decode_pmi(ctx, &pmi_ctx, &mut ir, &mut body.losses);

    let mut decoded = Decoded {
        ir,
        body,
        source_fidelity,
    };

    if let Package::Zip(zip) = &opened.package {
        decoded.body.notes.push(format!(
            "container root {}; archive entries={}",
            zip.root_name,
            zip.archive.entries().len()
        ));
        decoded
            .body
            .losses
            .extend(archive::recovery::losses(&zip.archive));
        decoded
            .body
            .losses
            .extend(archive::excluded_root_losses(zip));
        archive::recovery::retain(ctx, &zip.archive, root, &mut decoded)?;
    }

    Ok(decoded)
}

struct ParsedView<'a, 'input> {
    uid: Option<&'a str>,
    def_id: ProductDefinitionId,
    part_number: Option<String>,
    source_name: Option<String>,
    description: Option<String>,
    is_assembly_type: bool,
    defining_geom: Option<&'a str>,
    single_occ_geoms: Vec<&'a str>,
    doc_assignments: Vec<DocAssignment<'a>>,
    bom_properties: BTreeMap<NonBlankString, String>,
    usages: Vec<Node<'a, 'input>>,
    has_children: bool,
    has_external_storage: bool,
}

struct UsageEdge<'a> {
    rel_uid: Option<&'a str>,
    name: Option<String>,
    child_idx: usize,
    transform: Option<Transform>,
    placement_diagnosed: bool,
}

struct DocAssignment<'a> {
    target_uid: &'a str,
    role: Option<String>,
}

#[derive(Default)]
struct XmlIndex<'a> {
    root_ns: Option<&'a str>,
    seen_uids: HashMap<&'a str, roxmltree::NodeId>,
    duplicate_uids: BTreeSet<&'a str>,
    units: HashMap<&'a str, xml::ParsedUnit>,
    default_unit_uid: Option<&'a str>,
    files: HashMap<&'a str, FileInfo>,
    documents: HashMap<&'a str, DocumentInfo>,
    external_models: HashMap<&'a str, ExternalModelInfo<'a>>,
    rep_rels: HashMap<&'a str, RepRelInfo<'a>>,
    cartesians: HashMap<&'a str, xml::ParsedCartesian>,
    axis_placements: HashMap<&'a str, Result<xml::ParsedAxisPlacement, xml::AxisPlacementError>>,
    component_placements: Vec<ComponentPlacementInfo<'a>>,
}

struct FileInfo {
    path: Option<String>,
    document_id: Option<String>,
    version: Option<String>,
}

struct DocumentInfo {
    path: Option<String>,
    document_id: Option<String>,
    version: Option<String>,
}

struct ExternalModelInfo<'a> {
    id: Option<String>,
    external_file_uid: Option<&'a str>,
    inline_item_path: Option<String>,
}

enum RepRelInfo<'a> {
    CartesianInline(xml::ParsedCartesian),
    CartesianRef(&'a str),
    PlacementPair { origin: &'a str, target: &'a str },
}

struct ComponentPlacementInfo<'a> {
    placed: &'a str,
    reference: &'a str,
    cartesian: Option<xml::ParsedCartesian>,
    rep_rel_ref: Option<&'a str>,
}

impl<'a> XmlIndex<'a> {
    fn record_uid(&mut self, uid: &'a str, node: Node<'a, 'a>) -> bool {
        if self.duplicate_uids.contains(uid) {
            return false;
        }
        if let Some(&existing_id) = self.seen_uids.get(uid) {
            if existing_id == node.id() {
                return true;
            }
            self.duplicate_uids.insert(uid);
            self.units.remove(uid);
            self.files.remove(uid);
            self.documents.remove(uid);
            self.external_models.remove(uid);
            self.rep_rels.remove(uid);
            self.cartesians.remove(uid);
            self.axis_placements.remove(uid);
            return false;
        }
        self.seen_uids.insert(uid, node.id());
        true
    }

    fn add_unit(&mut self, el: Node<'a, 'a>) {
        if let Some(u) = xml::uid(el) {
            if !self.record_uid(u, el) {
                return;
            }
            if let Some(unit) = xml::parse_unit(el) {
                self.units.insert(u, unit);
            }
        }
    }

    fn add_exchange_context(&mut self, el: Node<'a, 'a>) {
        if self.default_unit_uid.is_none() {
            self.default_unit_uid = xml::child(el, "DefaultUnit").and_then(xml::uid_ref);
        }
    }

    fn default_length_unit(&self) -> (Option<UnitSystem>, f64, bool) {
        let mut length = None;
        let mut angle = None;
        if let Some(uid) = self.default_unit_uid {
            if let Some(xml::ParsedUnit::Length {
                symbol,
                scale_to_mm,
            }) = self.units.get(uid).copied()
            {
                length = Some((symbol, scale_to_mm));
            }
        }
        for unit in self.units.values() {
            if let xml::ParsedUnit::Angle(a) = unit {
                angle = Some(*a);
                break;
            }
        }
        match length {
            Some((symbol, scale_to_mm)) => {
                (Some(xml::unit_system(symbol, angle)), scale_to_mm, true)
            }
            None => (None, 1.0, false),
        }
    }

    fn add_file(&mut self, el: Node<'a, 'a>) {
        let Some(u) = xml::uid(el) else { return };
        if !self.record_uid(u, el) {
            return;
        }
        let file_id = xml::read_id(el).map(str::to_owned);
        let version = xml::child(el, "VersionId")
            .and_then(|v| {
                v.attribute("id").and_then(xml::meaningful).or_else(|| {
                    xml::children(v, "Identifier")
                        .find_map(|id| id.attribute("id").and_then(xml::meaningful))
                })
            })
            .map(str::to_owned);

        let mut ext_path: Option<String> = None;
        let mut ext_id: Option<String> = None;
        if let Some(locations) = xml::child(el, "Locations") {
            for item in xml::children(locations, "ExternalItem") {
                if let Some(id) = xml::read_id(item) {
                    let source = xml::child(item, "Source").and_then(|src| {
                        xml::child(src, "Identifier")
                            .and_then(|i| i.attribute("id"))
                            .and_then(xml::meaningful)
                            .or_else(|| {
                                xml::child(src, "CharacterString").and_then(xml::non_empty_text)
                            })
                    });
                    let path = join_source_and_name(source, id);
                    if ext_path.is_none() {
                        ext_path = Some(path);
                    }
                    if ext_id.is_none() && file_id.as_deref() != Some(id) {
                        ext_id.clone_from(&file_id);
                    }
                }
            }
        }
        if ext_path.is_none() {
            if let Some(flocs) = xml::child(el, "FileLocations") {
                for loc in xml::children(flocs, "FileLocationIdentification") {
                    let source_id = xml::child(loc, "SourceId")
                        .and_then(xml::non_empty_text)
                        .and_then(xml::meaningful);
                    let external_id = xml::child(loc, "ExternalId")
                        .and_then(xml::non_empty_text)
                        .and_then(xml::meaningful);
                    if let Some(src) = source_id {
                        ext_path = Some(src.to_owned());
                        if let Some(eid) = external_id {
                            ext_id = Some(eid.to_owned());
                        }
                        break;
                    }
                }
            }
        }
        let path = ext_path.or_else(|| file_id.clone());
        let document_id = ext_id.or_else(|| {
            let path_str = path.as_deref()?;
            let basename = path_str.rsplit(['/', '\\']).next().unwrap_or(path_str);
            file_id
                .as_deref()
                .filter(|id| *id != path_str && *id != basename)
                .map(str::to_owned)
        });
        self.files.insert(
            u,
            FileInfo {
                path,
                document_id,
                version,
            },
        );
    }

    fn add_document(&mut self, el: Node<'a, 'a>) {
        let Some(u) = xml::uid(el) else { return };
        if !self.record_uid(u, el) {
            return;
        }
        let doc_id = xml::read_id(el).map(str::to_owned);
        let mut version = None;
        if let Some(vers) = xml::child(el, "Versions") {
            if let Some(ver) = xml::child(vers, "DocumentVersion") {
                version = xml::read_id(ver).map(str::to_owned);
                if let Some(v_uid) = xml::uid(ver) {
                    if self.record_uid(v_uid, ver) {
                        self.documents.insert(
                            v_uid,
                            DocumentInfo {
                                path: doc_id.clone(),
                                document_id: doc_id.clone(),
                                version: version.clone(),
                            },
                        );
                    }
                }
                if let Some(views) = xml::child(ver, "Views") {
                    for dv in xml::children(views, "DocumentDefinition") {
                        if let Some(dv_uid) = xml::uid(dv) {
                            if self.record_uid(dv_uid, dv) {
                                let dv_id = xml::read_id(dv).map(str::to_owned);
                                self.documents.insert(
                                    dv_uid,
                                    DocumentInfo {
                                        path: dv_id.clone().or_else(|| doc_id.clone()),
                                        document_id: doc_id.clone(),
                                        version: version.clone(),
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
        if !self.duplicate_uids.contains(u) {
            self.documents.insert(
                u,
                DocumentInfo {
                    path: doc_id.clone(),
                    document_id: doc_id,
                    version,
                },
            );
        }
    }

    fn add_representation_context(&mut self, el: Node<'a, 'a>) {
        if let Some(items) = xml::child(el, "Items") {
            for item in xml::children(items, "RepresentationItem") {
                let Some(u) = xml::uid(item) else { continue };
                if !self.record_uid(u, item) {
                    continue;
                }
                match xml::resolve_ap242_xsi_type(item, self.root_ns) {
                    Ok(Some("CartesianTransformation")) => {
                        if let Some(ct) = xml::parse_cartesian_transformation(item) {
                            self.cartesians.insert(u, ct);
                        }
                    }
                    Ok(Some("AxisPlacement")) => {
                        self.axis_placements
                            .insert(u, xml::parse_axis_placement(item));
                    }
                    _ => {}
                }
            }
        }
        if let Some(reps) = xml::child(el, "Representations") {
            for rep in xml::children(reps, "Representation") {
                if let Some(u) = xml::uid(rep) {
                    let xtype = xml::resolve_ap242_xsi_type(rep, self.root_ns)
                        .ok()
                        .flatten()
                        .unwrap_or("");
                    if xtype.starts_with("External") && self.record_uid(u, rep) {
                        let external_file_uid =
                            xml::child(rep, "ExternalFile").and_then(xml::uid_ref);
                        let inline_item_path = xml::child(rep, "ExternalItem")
                            .and_then(xml::read_id)
                            .map(str::to_owned);
                        let id = xml::read_id(rep).map(str::to_owned);
                        self.external_models.insert(
                            u,
                            ExternalModelInfo {
                                id,
                                external_file_uid,
                                inline_item_path,
                            },
                        );
                    }
                }
                for rr in xml::children(rep, "RepresentationRelationship") {
                    let Some(u) = xml::uid(rr) else { continue };
                    if !self.record_uid(u, rr) {
                        continue;
                    }
                    match xml::resolve_ap242_xsi_type(rr, self.root_ns) {
                        Ok(Some(
                            "GeometricRepresentationRelationshipWithCartesianTransformation",
                        )) => {
                            if let Some(t_el) = xml::child(rr, "Transformation") {
                                if let Some(t_ref) = xml::uid_ref(t_el) {
                                    self.rep_rels.insert(u, RepRelInfo::CartesianRef(t_ref));
                                } else if let Some(ct) = xml::parse_cartesian_transformation(t_el) {
                                    if let Some(t_uid) = xml::uid(t_el) {
                                        if self.record_uid(t_uid, t_el) {
                                            self.cartesians.insert(t_uid, ct);
                                        }
                                    }
                                    self.rep_rels.insert(u, RepRelInfo::CartesianInline(ct));
                                }
                            }
                        }
                        Ok(Some(
                            "GeometricRepresentationRelationshipWithPlacementTransformation",
                        )) => {
                            if let (Some(origin), Some(target)) = (
                                xml::child(rr, "Origin").and_then(xml::uid_ref),
                                xml::child(rr, "Target").and_then(xml::uid_ref),
                            ) {
                                self.rep_rels
                                    .insert(u, RepRelInfo::PlacementPair { origin, target });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn add_component_placement(&mut self, el: Node<'a, 'a>) {
        let Some(placed) = xml::child(el, "PlacedComponent").and_then(xml::uid_ref) else {
            return;
        };
        let Some(reference) = xml::child(el, "ReferenceComponent").and_then(xml::uid_ref) else {
            return;
        };
        let placement_el = xml::child(el, "Placement");
        let cartesian = placement_el
            .and_then(|p| xml::child(p, "CartesianTransformation"))
            .and_then(xml::parse_cartesian_transformation);
        let rep_rel_ref = placement_el
            .and_then(|p| xml::child(p, "GeometricRepresentationRelationship"))
            .and_then(xml::uid_ref);
        self.component_placements.push(ComponentPlacementInfo {
            placed,
            reference,
            cartesian,
            rep_rel_ref,
        });
    }

    fn resolve_rep_rel(
        &self,
        uid: &str,
        length_scale_to_mm: f64,
    ) -> Result<(Transform, bool), String> {
        if self.duplicate_uids.contains(uid) {
            return Err(format!("duplicate placement relationship uid '{uid}'"));
        }
        let Some(rel) = self.rep_rels.get(uid) else {
            return Err(format!("placement relationship '{uid}' was not found"));
        };
        match rel {
            RepRelInfo::CartesianInline(ct) => {
                let t = ct.to_transform(length_scale_to_mm).ok_or_else(|| {
                    "CartesianTransformation produced a non-finite transform".to_owned()
                })?;
                Ok((t, !t.is_proper_rigid()))
            }
            RepRelInfo::CartesianRef(t_ref) => {
                if self.duplicate_uids.contains(t_ref) {
                    return Err(format!("duplicate CartesianTransformation uid '{t_ref}'"));
                }
                let ct = self
                    .cartesians
                    .get(t_ref)
                    .ok_or_else(|| format!("CartesianTransformation '{t_ref}' was not found"))?;
                let t = ct.to_transform(length_scale_to_mm).ok_or_else(|| {
                    format!("CartesianTransformation '{t_ref}' produced a non-finite transform")
                })?;
                Ok((t, !t.is_proper_rigid()))
            }
            RepRelInfo::PlacementPair { origin, target } => {
                let o = match self.axis_placements.get(origin) {
                    Some(Ok(ap)) => *ap,
                    Some(Err(err)) => {
                        return Err(format!(
                            "origin AxisPlacement '{origin}' field '{}' is invalid: {}",
                            err.field, err.reason
                        ));
                    }
                    None if self.duplicate_uids.contains(origin) => {
                        return Err(format!("origin AxisPlacement uid '{origin}' is duplicated"));
                    }
                    None => {
                        return Err(format!("origin AxisPlacement '{origin}' was not found"));
                    }
                };
                let tgt = match self.axis_placements.get(target) {
                    Some(Ok(ap)) => *ap,
                    Some(Err(err)) => {
                        return Err(format!(
                            "target AxisPlacement '{target}' field '{}' is invalid: {}",
                            err.field, err.reason
                        ));
                    }
                    None if self.duplicate_uids.contains(target) => {
                        return Err(format!("target AxisPlacement uid '{target}' is duplicated"));
                    }
                    None => {
                        return Err(format!("target AxisPlacement '{target}' was not found"));
                    }
                };
                let t = xml::placement_pair_transform(o, tgt, length_scale_to_mm).map_err(
                    |(role, err)| {
                        let ap_uid = match role {
                            "origin" => *origin,
                            "target" => *target,
                            _ => uid,
                        };
                        format!(
                            "{role} AxisPlacement '{ap_uid}' field '{}' is invalid: {}",
                            err.field, err.reason
                        )
                    },
                )?;
                Ok((t, false))
            }
        }
    }
}

fn register_occurrence<'a>(
    occ: Node<'a, 'a>,
    owner_idx: usize,
    index: &mut XmlIndex<'a>,
    occ_owner: &mut HashMap<&'a str, usize>,
    occ_defining_geom: &mut HashMap<&'a str, &'a str>,
    single_occ_geoms: &mut Vec<&'a str>,
) {
    if let Some(u) = xml::uid(occ) {
        if index.record_uid(u, occ) {
            occ_owner.insert(u, owner_idx);
            if let Some(dg) = xml::child(occ, "DefiningGeometry").and_then(xml::uid_ref) {
                occ_defining_geom.insert(u, dg);
                single_occ_geoms.push(dg);
            }
        } else {
            occ_owner.remove(u);
            occ_defining_geom.remove(u);
        }
    }
    for nested in xml::children(occ, "Occurrence") {
        register_occurrence(
            nested,
            owner_idx,
            index,
            occ_owner,
            occ_defining_geom,
            single_occ_geoms,
        );
    }
}

fn collect_doc_assignments<'a>(node: Node<'a, 'a>) -> Vec<DocAssignment<'a>> {
    let mut out = Vec::new();
    for da in xml::children(node, "DocumentAssignment") {
        let Some(target_uid) = xml::child(da, "AssignedDocument").and_then(xml::uid_ref) else {
            continue;
        };
        let role = xml::child(da, "Role").and_then(xml::read_class_select);
        out.push(DocAssignment { target_uid, role });
    }
    out
}

fn resolve_external_link(
    view: &ParsedView<'_, '_>,
    index: &XmlIndex<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(ExternalDocument, Vec<ExternalDocument>)> {
    let mut primary = None;
    let mut secondary = Vec::new();

    if let Some(dg_uid) = view.defining_geom {
        if let Some(model) = index.external_models.get(dg_uid) {
            primary = external_doc_from_model(model, index);
        }
    }
    if primary.is_none() && !view.single_occ_geoms.is_empty() {
        let mut unique = BTreeSet::new();
        for &dg_uid in &view.single_occ_geoms {
            unique.insert(dg_uid);
        }
        if unique.len() == 1 {
            let sole = unique.into_iter().next()?;
            if let Some(model) = index.external_models.get(sole) {
                primary = external_doc_from_model(model, index);
            }
        } else {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "AP242 XML PartView '{}' has occurrences referencing conflicting DefiningGeometry targets",
                view.def_id
            )));
        }
    }

    for da in &view.doc_assignments {
        let is_informative = da
            .role
            .as_deref()
            .is_some_and(|r| r.trim().eq_ignore_ascii_case("informative"));
        let doc = if let Some(file) = index.files.get(da.target_uid) {
            external_doc_from_file(file)
        } else if let Some(d) = index.documents.get(da.target_uid) {
            external_doc_from_doc_info(d)
        } else {
            continue;
        };
        if primary.is_none() && !is_informative {
            primary = Some(doc);
        } else {
            secondary.push(doc);
        }
    }

    primary.map(|doc| (doc, secondary))
}

fn external_doc_from_model(
    model: &ExternalModelInfo<'_>,
    index: &XmlIndex<'_>,
) -> Option<ExternalDocument> {
    if let Some(file_uid) = model.external_file_uid {
        if let Some(file) = index.files.get(file_uid) {
            return Some(external_doc_from_file(file));
        }
    }
    let path = model
        .inline_item_path
        .as_deref()
        .or(model.id.as_deref())
        .and_then(NonBlankString::new)?;
    Some(ExternalDocument {
        path: Some(path),
        ..ExternalDocument::default()
    })
}

fn external_doc_from_file(file: &FileInfo) -> ExternalDocument {
    ExternalDocument {
        path: file.path.as_deref().and_then(NonBlankString::new),
        document_id: file.document_id.as_deref().and_then(NonBlankString::new),
        version: file.version.as_deref().and_then(NonBlankString::new),
        ..ExternalDocument::default()
    }
}

fn external_doc_from_doc_info(doc: &DocumentInfo) -> ExternalDocument {
    ExternalDocument {
        path: doc.path.as_deref().and_then(NonBlankString::new),
        document_id: doc.document_id.as_deref().and_then(NonBlankString::new),
        version: doc.version.as_deref().and_then(NonBlankString::new),
        ..ExternalDocument::default()
    }
}

fn resolve_usage_placement(
    rel: Node<'_, '_>,
    related_uid: &str,
    parent_uid: Option<&str>,
    index: &XmlIndex<'_>,
    length_scale_to_mm: f64,
    losses: &mut Vec<LossNote>,
) -> (Option<Transform>, bool) {
    let occ_label = xml::uid(rel)
        .or_else(|| xml::read_id(rel))
        .unwrap_or(related_uid);
    if let Some(placement) = xml::child(rel, "Placement") {
        if let Some(ct_el) = xml::child(placement, "CartesianTransformation") {
            let Some(ct) = xml::parse_cartesian_transformation(ct_el) else {
                losses.push(
                    StepLossCode::DecodeWarning
                        .note("AP242 XML CartesianTransformation has invalid numeric values"),
                );
                return (None, false);
            };
            let Some(transform) = ct.to_transform(length_scale_to_mm) else {
                losses.push(
                    StepLossCode::DecodeWarning
                        .note("AP242 XML CartesianTransformation produced a non-finite transform"),
                );
                return (None, false);
            };
            if !transform.is_proper_rigid() {
                losses.push(StepLossCode::DecodeWarning.note(
                    "AP242 XML occurrence placement is non-rigid; affine matrix retained as stated",
                ));
            }
            return (Some(transform), false);
        }
        if let Some(rr_ref) =
            xml::child(placement, "GeometricRepresentationRelationship").and_then(xml::uid_ref)
        {
            match index.resolve_rep_rel(rr_ref, length_scale_to_mm) {
                Ok((transform, non_rigid)) => {
                    if non_rigid {
                        losses.push(StepLossCode::DecodeWarning.note(
                            "AP242 XML occurrence placement is non-rigid; affine matrix retained as stated",
                        ));
                    }
                    return (Some(transform), false);
                }
                Err(reason) => {
                    losses.push(StepLossCode::NauoPlacementUnresolved.note(format!(
                        "AP242 XML occurrence '{occ_label}' placement relationship '{rr_ref}' is unresolved: {reason}"
                    )));
                    return (None, true);
                }
            }
        }
    }
    if let Some(parent_uid) = parent_uid {
        if let Some(cp) = index
            .component_placements
            .iter()
            .find(|cp| cp.placed == related_uid && cp.reference == parent_uid)
        {
            if let Some(ct) = cp.cartesian {
                return (ct.to_transform(length_scale_to_mm), false);
            }
            if let Some(rr_ref) = cp.rep_rel_ref {
                return match index.resolve_rep_rel(rr_ref, length_scale_to_mm) {
                    Ok((t, _)) => (Some(t), false),
                    Err(reason) => {
                        losses.push(StepLossCode::NauoPlacementUnresolved.note(format!(
                            "AP242 XML occurrence '{occ_label}' component placement '{rr_ref}' is unresolved: {reason}"
                        )));
                        (None, true)
                    }
                };
            }
        }
    }
    (None, false)
}

fn extract_header_attributes(
    root: Node<'_, '_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) {
    let Some(header) = xml::child(root, "Header") else {
        return;
    };
    let mut put = |key: NonBlankString, value: &str| {
        if insert_attribute_text(attributes, key.clone(), value) {
            losses.push(StepLossCode::HeaderControlsOmitted.note(format!(
                "AP242 XML header attribute {key} contained control characters that were omitted."
            )));
        }
    };
    if let Some(v) = xml::child(header, "Name").and_then(xml::non_empty_text) {
        put(cadmpeg_core::nonblank_literal!("file_name.name"), v);
    }
    if let Some(v) = xml::child(header, "TimeStamp").and_then(xml::non_empty_text) {
        put(cadmpeg_core::nonblank_literal!("file_name.time_stamp"), v);
    }
    if let Some(v) = xml::child(header, "Author").and_then(xml::read_name_and_address) {
        put(cadmpeg_core::nonblank_literal!("file_name.author"), &v);
    }
    if let Some(v) = xml::child(header, "Organization").and_then(xml::read_name_and_address) {
        put(
            cadmpeg_core::nonblank_literal!("file_name.organization"),
            &v,
        );
    }
    if let Some(v) = xml::child(header, "PreprocessorVersion").and_then(xml::non_empty_text) {
        put(
            cadmpeg_core::nonblank_literal!("file_name.preprocessor_version"),
            v,
        );
    }
    if let Some(v) = xml::child(header, "OriginatingSystem").and_then(xml::non_empty_text) {
        put(
            cadmpeg_core::nonblank_literal!("file_name.originating_system"),
            v,
        );
    }
    if let Some(v) = xml::child(header, "Authorization").and_then(xml::non_empty_text) {
        put(
            cadmpeg_core::nonblank_literal!("file_name.authorization"),
            v,
        );
    }
    for (idx, doc) in xml::children(header, "Documentation").enumerate() {
        if let Some(v) = xml::non_empty_text(doc) {
            let key_str = if idx == 0 {
                "header.documentation".to_owned()
            } else {
                format!("header.documentation.{idx}")
            };
            if let Some(key) = NonBlankString::new(key_str) {
                put(key, v);
            }
        }
    }
    if let Some(v) = xml::child(header, "uuid5namespace").and_then(xml::non_empty_text) {
        put(cadmpeg_core::nonblank_literal!("header.uuid5namespace"), v);
    }
}

fn join_source_and_name(source: Option<&str>, name: &str) -> String {
    let Some(source) = source.map(str::trim).filter(|s| !s.is_empty()) else {
        return name.to_owned();
    };
    if source.ends_with('/')
        || source.ends_with('\\')
        || name.starts_with('/')
        || name.starts_with('\\')
    {
        format!("{source}{name}")
    } else {
        format!("{source}/{name}")
    }
}

fn insert_bom(map: &mut BTreeMap<NonBlankString, String>, key: &'static str, value: &str) {
    if let (Some(k), Some(v)) = (NonBlankString::new(key), xml::meaningful(value)) {
        map.insert(k, v.to_owned());
    }
}

fn allocate_def_id(
    uid: Option<&str>,
    fallback_index: usize,
    used: &mut BTreeSet<String>,
) -> ProductDefinitionId {
    let candidate = uid
        .and_then(|u| IdentityKey::try_from(u).ok())
        .filter(|key| !used.contains(key.as_str()));
    let key = match candidate {
        Some(key) => key,
        None => key_word!("stpx-view").dash(fallback_index),
    };
    used.insert(key.as_str().to_owned());
    ProductDefinitionId::from(ids::product(kind!("definition"), key))
}

fn allocate_occ_id(
    uid: Option<&str>,
    fallback_index: usize,
    used: &mut BTreeSet<String>,
) -> OccurrenceId {
    let candidate = uid
        .and_then(|u| IdentityKey::try_from(u).ok())
        .filter(|key| !used.contains(key.as_str()));
    let key = match candidate {
        Some(key) => key,
        None => key_word!("stpx-occ").dash(fallback_index),
    };
    used.insert(key.as_str().to_owned());
    OccurrenceId::from(ids::product(kind!("occurrence"), key))
}

fn make_document_attribute(
    def_id: &ProductDefinitionId,
    doc: &ExternalDocument,
    index: usize,
) -> SourceAttribute {
    SourceAttribute {
        values: vec![
            doc.document_id
                .as_ref()
                .map(|s| AttributeValue::String(s.as_str().to_owned())),
            doc.path
                .as_ref()
                .map(|s| AttributeValue::String(s.as_str().to_owned())),
            doc.version
                .as_ref()
                .map(|s| AttributeValue::String(s.as_str().to_owned())),
        ],
        ..SourceAttribute::new(
            AttributeId::from(ids::product(
                kind!("document_reference"),
                key_word!("stpx-doc").dash(index),
            )),
            AttributeTarget::ProductDefinition(def_id.clone()).into(),
            "document_reference".to_owned(),
        )
    }
}

enum ResolvedMember {
    Attached(ProductDefinitionId),
    Unavailable(String),
}

fn prefix_identity_scope(id: &str, prefix: &str) -> Option<String> {
    let (format, rest) = id.split_once(':')?;
    let cap = id.len().checked_add(prefix.len())?;
    let mut out = String::with_capacity(cap);
    out.push_str(format);
    out.push(':');
    out.push_str(prefix);
    out.push_str(rest);
    Some(out)
}

fn resolve_external_part21_members(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    package: &Package<'_>,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    losses: &mut Vec<LossNote>,
    notes: &mut Vec<String>,
) -> Result<pmi::Part21TargetRegistry, CodecError> {
    let initial_def_count = ir.model.product_definitions.len();
    let mut resolved_members: HashMap<String, ResolvedMember> = HashMap::new();
    let mut target_registry = pmi::Part21TargetRegistry::default();

    for def_idx in 0..initial_def_count {
        let doc = match &ir.model.product_definitions[def_idx].storage {
            Storage::External(doc) => doc.clone(),
            Storage::Embedded | Storage::File { .. } => continue,
        };
        let Some(raw_path) = doc.path.as_ref().map(NonBlankString::as_str) else {
            continue;
        };
        let view_def_id = ir.model.product_definitions[def_idx].id.clone();
        let Package::Zip(zip) = package else {
            losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                "AP242 XML external resource '{raw_path}' for '{view_def_id}' is unresolved: no package archive was supplied"
            )));
            continue;
        };
        let entry_name = match archive::resolve_package_member(zip, raw_path) {
            Ok(name) => name,
            Err(reason) => {
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML external resource '{raw_path}' for '{view_def_id}' is unresolved: {reason}"
                )));
                continue;
            }
        };
        match resolved_members.get(entry_name) {
            Some(ResolvedMember::Attached(first_id)) => {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "AP242 XML PartView '{view_def_id}' also references '{entry_name}', which was already resolved and attached to '{first_id}'; bodies are not duplicated"
                )));
                continue;
            }
            Some(ResolvedMember::Unavailable(reason)) => {
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML external resource '{entry_name}' for '{view_def_id}' is unresolved: {reason}"
                )));
                continue;
            }
            None => {}
        }

        let member_view = match zip.archive.open(ctx, entry_name) {
            Ok(view) => view,
            Err(err @ CodecError::ResourceLimit(_)) => return Err(err),
            Err(err) => {
                let reason = err.to_string();
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML external resource '{entry_name}' for '{view_def_id}' could not be opened: {reason}"
                )));
                resolved_members.insert(entry_name.to_owned(), ResolvedMember::Unavailable(reason));
                continue;
            }
        };
        let member_bytes = member_view.window();
        if let Err(err) = crate::dialect::refuse_alternate_encoding(member_bytes) {
            let reason = err.to_string();
            losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                "AP242 XML external resource '{entry_name}' for '{view_def_id}' is not a supported Part 21 exchange: {reason}"
            )));
            resolved_members.insert(entry_name.to_owned(), ResolvedMember::Unavailable(reason));
            continue;
        }
        if !crate::encodings::starts_with_step_magic(member_bytes) {
            let reason = "member is not a STEP Part 21 exchange".to_owned();
            losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                "AP242 XML external resource '{entry_name}' for '{view_def_id}' is unresolved: {reason}"
            )));
            resolved_members.insert(entry_name.to_owned(), ResolvedMember::Unavailable(reason));
            continue;
        }
        let (exchange, diagnostics) = match crate::parse::parse(member_bytes, ctx) {
            Ok(parsed) => parsed,
            Err(err @ CodecError::ResourceLimit(_)) => return Err(err),
            Err(err) => {
                let reason = err.to_string();
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML external resource '{entry_name}' for '{view_def_id}' failed to parse: {reason}"
                )));
                resolved_members.insert(entry_name.to_owned(), ResolvedMember::Unavailable(reason));
                continue;
            }
        };
        let member_hints = pmi::Part21MemberHints::from_exchange(&exchange);
        let mut part_decoded = match crate::reader::decode_exchange(
            member_bytes,
            exchange,
            &diagnostics,
            ctx,
            token,
            crate::reader::Packaging::Zip { root: entry_name },
            Sha256Digest::digest(member_bytes),
        ) {
            Ok(decoded) => decoded,
            Err(err @ CodecError::ResourceLimit(_)) => return Err(err),
            Err(err) => {
                let reason = err.to_string();
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML external resource '{entry_name}' for '{view_def_id}' failed to decode: {reason}"
                )));
                resolved_members.insert(entry_name.to_owned(), ResolvedMember::Unavailable(reason));
                continue;
            }
        };
        part_decoded.ir.state_root_definition(
            ctx,
            document_definition_id(),
            ExternalDocument::default(),
        )?;
        let Some(primary_idx) = part_decoded
            .ir
            .model
            .product_definitions
            .iter()
            .position(ProductDefinition::is_root)
            .or_else(|| (part_decoded.ir.model.product_definitions.len() == 1).then_some(0))
        else {
            let reason = "decoded Part 21 member has no root product definition".to_owned();
            losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                "AP242 XML external resource '{entry_name}' for '{view_def_id}' is unresolved: {reason}"
            )));
            resolved_members.insert(entry_name.to_owned(), ResolvedMember::Unavailable(reason));
            continue;
        };
        let primary_id = part_decoded.ir.model.product_definitions[primary_idx]
            .id
            .as_str()
            .to_owned();
        let file_key = view_def_id
            .as_str()
            .rsplit_once('#')
            .map_or(view_def_id.as_str(), |(_, key)| key);
        let member_prefix = format!("{file_key}@");
        let stream_prefix = format!("{file_key}@");
        let target_id = view_def_id.as_str().to_owned();
        let move_id = |id: &str| {
            if id == primary_id {
                Some(target_id.clone())
            } else {
                prefix_identity_scope(id, &member_prefix)
            }
        };
        let move_stream = |name: &str| Some(format!("{stream_prefix}{name}"));
        let mut part_decoded = part_decoded.rescoped(ctx, &move_id, &move_stream)?;

        let Some(moved_primary_idx) = part_decoded
            .ir
            .model
            .product_definitions
            .iter()
            .position(|def| def.id == view_def_id)
        else {
            let reason = "rescoped Part 21 root product definition was lost".to_owned();
            losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                "AP242 XML external resource '{entry_name}' for '{view_def_id}' is unresolved: {reason}"
            )));
            resolved_members.insert(entry_name.to_owned(), ResolvedMember::Unavailable(reason));
            continue;
        };
        let primary_def = part_decoded
            .ir
            .model
            .product_definitions
            .remove(moved_primary_idx);
        let part_source = part_decoded.ir.source.take();
        let part_file_key = part_source.as_ref().map(|_| &view_def_id);

        let view_def = &mut ir.model.product_definitions[def_idx];
        view_def.bodies.extend(primary_def.bodies);
        view_def.occurrences.extend(primary_def.occurrences);
        view_def.instance_bodies.extend(primary_def.instance_bodies);
        if view_def.representations.is_none() {
            view_def.representations = primary_def.representations;
        }
        if view_def.default_representation.is_none() {
            view_def.default_representation = primary_def.default_representation;
        }
        if view_def.general_tolerance.is_none() {
            view_def.general_tolerance = primary_def.general_tolerance;
        }
        match (&view_def.units, &primary_def.units) {
            (None, Some(part_units)) => view_def.units = Some(part_units.clone()),
            (Some(view_units), Some(part_units)) if view_units.length != part_units.length => {
                losses.push(StepLossCode::ConflictingRepresentationUnits.note(format!(
                    "AP242 XML PartView '{view_def_id}' declares length unit {:?} while linked Part 21 member '{entry_name}' declares {:?}",
                    view_units.length, part_units.length
                )));
            }
            _ => {}
        }
        for (key, value) in primary_def.bom_properties {
            view_def.bom_properties.entry(key).or_insert(value);
        }
        view_def.storage = match part_source {
            Some(source) => Storage::File {
                document: doc,
                source: Some(source),
            },
            None => Storage::Embedded,
        };

        let member_target_index = pmi::Part21TargetIndex::build(
            entry_name.to_owned(),
            view_def_id.clone(),
            member_hints,
            &part_decoded.ir,
        );
        target_registry.insert(member_target_index);

        let part_body = part_decoded.append_to(ir, source_fidelity, part_file_key)?;
        losses.extend(part_body.losses);
        notes.push(format!(
            "resolved external Part 21 member '{entry_name}' for '{view_def_id}'"
        ));
        resolved_members.insert(entry_name.to_owned(), ResolvedMember::Attached(view_def_id));
    }

    Ok(target_registry)
}

#[cfg(test)]
mod pmi_tests;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod write_tests;
