// SPDX-License-Identifier: Apache-2.0
//! High-level Inventor structural decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod design_records;
mod presentation_native_projection;
mod rse_native_projection;

use crate::native::arena;
use cadmpeg_ir::eval::torus_sheet::state_spindle_sheets;
use cadmpeg_ir::ids::ProceduralSurfaceId;
use cadmpeg_ir::native::{native_record_id, NativeToken};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_asm::brep::annotations::annotate;
use cadmpeg_asm::brep::loss::{retain_records, settle_losses, AsmLoss, RetainedKind};
use cadmpeg_asm::brep::transfer::{transfer_into_ir, AsmTransferRemainder};
use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_container::property_set::value::Value;
use cadmpeg_container::property_set::{
    DOCUMENT_SUMMARY_INFORMATION, PID_APP_NAME, PID_AUTHOR, PID_CATEGORY, PID_REVISION_NUMBER,
    PID_THUMBNAIL, PID_TITLE, SUMMARY_INFORMATION,
};
use cadmpeg_core::decode::{index_from_u32, ArenaClass, DecodeContext, DecodeDepth, View};
use cadmpeg_core::text::lower_hex;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::ids::{AttributeId, IdentityKey, ProductDefinitionId, UnknownId};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{
    dropped_with, Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part,
};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{AnnotationBuilder, SourceFidelity, UnknownRecord};

use crate::container::{InventorContainer, ReferenceModel};
use crate::database::{RevisionPayload, VersionTuple};
use crate::dialect::classify_container;
use crate::external_reference::UfrxState;
use crate::feature::history_states::{History, Read};
use crate::feature::node::Nodes;
use crate::feature::operation::Operation;
use crate::kernel::ActiveCarrierState;
use crate::loss::InventorLossCode;
use crate::native::protein::{
    ProteinAssetRecord, ProteinAssetRecordWire, ProteinEntryRecord, ProteinRecord,
    ProteinRejectionRecord, ProteinRejectionRecordWire,
};
use crate::native::ufrx::{
    EmbeddedReferenceRecord, EmbeddedReferenceRecordWire, ExternalReferenceRecord,
    ExternalReferenceRecordWire, OccurrencePatternAgreement, UfrxModelStateParameterRecord,
    UfrxModelStateRecord, UfrxModelStateRecordWire, UfrxOccurrenceRecord, UfrxOccurrenceRecordWire,
    UfrxParsedPrefix, UfrxRecord, UfrxRepresentationRecord, UfrxRepresentationRecordWire,
};
use crate::native::{
    ActiveCarrierRecord, AssemblyConstraintRecord, AssemblyGroundingRecord,
    AssemblyOccurrenceRecord, AssemblyPlacementRecord, AssemblyPlacementRecordWire,
    ComponentInstanceRecord, DatabaseIssueRecord, DatabaseRecord, DatabaseReferenceRecord,
    DesignViewRepresentationRecord, DesignViewVisibilityOffRecord, PropertyRecord,
    PropertySectionRecord, PropertySetIssueRecord, PropertySetRecord, PropertyValueKind,
    RevisionPayloadForm, RevisionRecord, SegmentRegistryRecord, StorageBandRecord,
    StructuralIssueRecord, VersionTupleRecord,
};
use crate::property_set::{Property, PropertySection, PropertySetState, PropertyValue};
use crate::protein::ProteinState;
use crate::record_issue::{admit_or_issue, RecordIssue, RecordIssueFamily};
use crate::rse::{DatabaseState, DocumentKind, ParsedState};

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    decode_container(ctx, token, root, &InventorContainer::open(ctx, root)?)
}

fn decode_container<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
    container: &InventorContainer<'a>,
) -> Result<Decoded, CodecError> {
    let classified = classify_container(container)?;
    let dialects = classified.layers;
    let mut assembly_inventory = crate::assembly::inventory(ctx, &container.rse)?;
    let crate::assembly::constraints::ConstraintInventory {
        constraints: constraint_nodes,
        issues: constraint_issues,
    } = crate::assembly::constraints::inventory(
        ctx,
        &container.rse,
        crate::assembly::constraints::save_major(&container.rse),
    )?;
    assembly_inventory.issues.extend(constraint_issues);
    let mut presentation_inventory = crate::presentation::inventory(ctx, &container.rse)?;
    let (mut design_inventory, assembly_design) = design_records::inventory(ctx, &container.rse)?;
    let mut sketch_inventory = crate::sketch::inventory(ctx, &container.rse)?;
    let mut spatial_inventory = crate::sketch::spatial::inventory(ctx, &container.rse)?;
    sketch_inventory
        .issues
        .extend(std::mem::take(&mut spatial_inventory.issues));
    let history_framing = std::cell::OnceCell::new();
    let history = History::new(&container.rse.active_carrier, &history_framing);
    let mut feature_inventory = crate::feature::inventory(ctx, &container.rse, &history)?;
    let unparsed_derived_records = [
        &mut design_inventory.issues,
        &mut sketch_inventory.issues,
        &mut feature_inventory.issues,
    ]
    .into_iter()
    .map(|issues| crate::rse::take_derived_issues(&container.rse, issues))
    .sum::<usize>();
    let mut ir = CadIr::empty();
    let delivered = if ctx.container_only() {
        DecodeDepth::Container
    } else {
        ctx.depth()
    };
    let mut admitted_entities = cadmpeg_core::decode::u64_from_index(ir.entity_count());
    let mut attributes = BTreeMap::new();
    attributes.insert(
        "cfb_major_version".to_owned(),
        container.snapshot.major_version().to_string(),
    );
    let document_kind = container.document_kind();
    let mut metadata = MetadataProjection::default();
    let mut property_sets = Vec::new();
    let mut property_sections = Vec::new();
    let mut properties = Vec::new();
    let mut property_set_issues = Vec::new();
    let mut malformed_property_set_count = 0_usize;
    let mut assumed_property_code_pages = 0_usize;
    let mut length_unit_code: Option<i64> = None;
    let mut length_unit_conflict = false;
    let mut angle_unit_code: Option<i64> = None;
    let mut angle_unit_conflict = false;
    let mut dropped_previews = 0_usize;
    for descriptor in &container.property_sets {
        match &descriptor.state {
            PropertySetState::Unread => {
                let (_, detail) =
                    container
                        .streams
                        .failure(descriptor.stream)
                        .ok_or_else(|| {
                            CodecError::malformed("unread OLE property set has no stream outcome")
                        })?;
                admit_native_items(ctx, 1)?;
                let issue = project_property_set_issue(
                    descriptor.stream.directory_id(),
                    &descriptor.path,
                    detail,
                );
                malformed_property_set_count =
                    malformed_property_set_count.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("Inventor malformed property-set count overflows")
                    })?;
                property_set_issues.push(issue);
            }
            PropertySetState::Parsed(property_set) => {
                admit_native_items(ctx, 1)?;
                let document_properties =
                    crate::property_set::is_property_set_name(&descriptor.path);
                let id = format!("inventor:property:set#{}", descriptor.stream.directory_id());
                property_sets.push(PropertySetRecord {
                    id,
                    path: descriptor.path.clone(),
                    directory_id: descriptor.stream.directory_id(),
                    version: property_set.version,
                    system_identifier: property_set.system_identifier,
                    clsid: lower_hex(&property_set.clsid),
                    section_count: cadmpeg_core::decode::u64_from_index(
                        property_set.sections.iter().flatten().count(),
                    ),
                });
                for (section_ordinal, section) in property_set.sections.iter().enumerate() {
                    let Some(section) = section else { continue };
                    assumed_property_code_pages = assumed_property_code_pages
                        .checked_add(usize::from(section.code_page_assumed))
                        .ok_or_else(|| {
                            CodecError::malformed("Inventor assumed code-page count overflows")
                        })?;
                    let set_name = property_set_name(section);
                    if document_properties && section.fmtid == MODEL_INFORMATION_FMTID {
                        for property in &section.properties {
                            let code = match property.value {
                                PropertyValue::Typed {
                                    value: Value::Signed(value),
                                    ..
                                } => Some(value),
                                PropertyValue::Typed {
                                    value: Value::Unsigned(value),
                                    ..
                                } => i64::try_from(value).ok(),
                                _ => None,
                            };
                            match (property.id, code) {
                                (8, Some(code)) => {
                                    length_unit_conflict |= observe_first(
                                        &mut length_unit_code,
                                        length_unit_conflict,
                                        code,
                                        |value| value,
                                    );
                                }
                                (9, Some(code)) => {
                                    angle_unit_conflict |= observe_first(
                                        &mut angle_unit_code,
                                        angle_unit_conflict,
                                        code,
                                        |value| value,
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                    let identity_matches = set_name
                        .as_deref()
                        .and_then(known_property_set_fmtid)
                        .is_none_or(|expected| expected == section.fmtid);
                    if !identity_matches {
                        admit_native_items(ctx, 1)?;
                        let id = format!(
                            "inventor:property:set-identity#{}-{section_ordinal}",
                            descriptor.stream.directory_id()
                        );
                        property_set_issues.push(PropertySetIssueRecord {
                            id,
                            path: descriptor.path.clone(),
                            directory_id: descriptor.stream.directory_id(),
                            detail: "embedded property-set name does not match its FMTID".into(),
                        });
                    }
                    admit_native_items(ctx, 1)?;
                    let section_id = format!(
                        "inventor:property:section#{}-{section_ordinal}",
                        descriptor.stream.directory_id()
                    );
                    property_sections.push(PropertySectionRecord {
                        id: section_id,
                        set_path: descriptor.path.clone(),
                        ordinal: record_ordinal(
                            section_ordinal,
                            "Inventor property section ordinal",
                        )?,
                        fmtid: lower_hex(&section.fmtid),
                        code_page: section.code_page,
                        offsets_ordered: section.offsets_ordered,
                        dictionary_entries: cadmpeg_core::decode::u64_from_index(
                            section.dictionary_entries,
                        ),
                        property_count: cadmpeg_core::decode::u64_from_index(
                            section.properties.len(),
                        ),
                    });
                    let effective_set_name = set_name
                        .as_deref()
                        .or_else(|| known_property_set_name(&section.fmtid));
                    for property in &section.properties {
                        admit_native_items(ctx, 1)?;
                        let property_name = property.name.clone().or_else(|| {
                            identity_matches
                                .then_some(effective_set_name)
                                .flatten()
                                .and_then(|set_name| built_in_property_name(set_name, property.id))
                                .map(str::to_owned)
                        });
                        let key = IdentityKey::from(descriptor.stream.directory_id())
                            .dash(section_ordinal)
                            .dash(property.id);
                        if document_properties {
                            metadata.try_consider(
                                &section.fmtid,
                                &key,
                                property_name.as_deref(),
                                property,
                            )?;
                        }
                        let native_id = format!("inventor:property:value#{key}");
                        if is_preview(&section.fmtid, property.id, property_name.as_deref()) {
                            if let Some((bytes, media_type)) = preview_bytes(&property.value) {
                                let ordinal = ir.model.assets.len();
                                ir.model.assets.push(project_preview_asset(
                                    ctx,
                                    &mut admitted_entities,
                                    ordinal,
                                    &native_id,
                                    bytes,
                                    media_type,
                                )?);
                            } else {
                                dropped_previews =
                                    dropped_previews.checked_add(1).ok_or_else(|| {
                                        CodecError::malformed(
                                            "Inventor dropped preview count overflows",
                                        )
                                    })?;
                            }
                        }
                        properties.push(PropertyRecord {
                            id: native_id,
                            set_path: descriptor.path.clone(),
                            section_ordinal: record_ordinal(
                                section_ordinal,
                                "Inventor property section ordinal",
                            )?,
                            fmtid: lower_hex(&section.fmtid),
                            property_id: property.id,
                            name: property_name,
                            value_kind: property_value_kind(&property.value),
                            scalar_value: property.scalar.clone(),
                            raw_len: cadmpeg_core::decode::u64_from_index(
                                property.raw.window().len(),
                            ),
                            raw_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                                property.raw.window(),
                            ),
                        });
                    }
                }
            }
        }
    }
    design_inventory.display_units =
        crate::design::DocumentDisplayUnits::from_codes(length_unit_code, angle_unit_code);
    let protein_state = project_protein_state(ctx, &container.protein)?;
    let protein = container.protein.read_instances(ctx)?;
    let protein_parts = protein.give_ups(ctx)?;
    let protein_members_unread = !protein_parts.is_empty();
    let protein_instances = protein.members;
    let protein_definitions = protein.definitions;
    let crate::materials::ProjectedCatalog {
        catalog: mut material_catalog,
        physical: physical_materials,
        conflicts: conflicting_physical_materials,
        density_issues: material_density_issues,
    } = crate::materials::project_catalog(
        ctx,
        &protein_instances,
        &protein_definitions,
        &mut admitted_entities,
    )?;
    let ProteinNativeRecords {
        assets: protein_assets,
        rejections: protein_rejections,
        rejected: protein_rejected,
    } = project_protein_records(ctx, protein_instances)?;
    let mut ufrx_rejected = Rejections::default();
    ir.model.appearances = std::mem::take(&mut material_catalog.appearances);
    ir.model.physical_materials = physical_materials;
    let protein_appearance_count = ir.model.appearances.len();
    let ufrx = project_ufrx_state(ctx, &container.ufrx, &mut ufrx_rejected)?;
    let protein_issue_records = protein_rejected.records;
    let ufrx_issue_records = ufrx_rejected.records;
    let ufrx_issue_count = ufrx_rejected.issues.len();
    let mut structural_issues = protein_rejected.issues;
    structural_issues.extend(ufrx_rejected.issues);
    let ufrx_model_states = ufrx.model_states();
    let external_references = ufrx.external_references();
    let embedded_references = ufrx.embedded_references();
    let ufrx_occurrences = ufrx.occurrences();
    attributes.insert(
        "document_kind".to_owned(),
        document_kind.label().to_string(),
    );
    let omitted_controls = metadata.apply_attributes(&mut attributes);
    ir.source = Some(SourceMeta::classified(
        dialects,
        cadmpeg_core::text::named_entries("the inventor document", attributes)?,
    ));
    project_document_properties(
        ctx,
        &mut ir,
        &document_kind,
        &mut metadata,
        &mut admitted_entities,
    )?;
    let storage_bands = container
        .rse
        .databases
        .iter()
        .map(|database| -> Result<_, CodecError> {
            admit_native_items(ctx, 1)?;
            Ok(StorageBandRecord {
                id: format!("inventor:rse:storage-band#v{}", database.band.value()),
                band: database.band.value(),
                database_directory_id: database.stream.directory_id(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let databases = container
        .rse
        .databases
        .iter()
        .filter_map(|descriptor| {
            let DatabaseState::Parsed(database) = &descriptor.state else {
                return None;
            };
            Some((descriptor, database))
        })
        .map(|(descriptor, database)| -> Result<_, CodecError> {
            admit_native_items(ctx, 1)?;
            Ok(DatabaseRecord {
                id: format!("inventor:rse:database#v{}", descriptor.band.value()),
                band: descriptor.band.value(),
                database_id: lower_hex(&database.id),
                schema: database.schema.value(),
                created_by: version_record(database.created_by),
                created_filetime: database.created_filetime,
                saved_by: version_record(database.saved_by),
                saved_filetime: database.saved_filetime,
                note: database.note.clone(),
            })
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    let mut database_issues = Vec::new();
    for descriptor in &container.rse.databases {
        if let Some(detail) = descriptor.issue_detail() {
            admit_native_items(ctx, 1)?;
            database_issues.push(DatabaseIssueRecord {
                id: format!("inventor:rse:database-issue#v{}", descriptor.band.value()),
                band: descriptor.band.value(),
                detail,
            });
        }
    }
    let segment_registry = match &container.rse.registry {
        ParsedState::Parsed(registry) => registry
            .entries
            .iter()
            .enumerate()
            .map(|(ordinal, entry)| -> Result<_, CodecError> {
                admit_native_items(ctx, 1)?;
                Ok(SegmentRegistryRecord {
                    id: format!("inventor:rse:registry-entry#{ordinal}"),
                    ordinal: record_ordinal(ordinal, "Inventor registry ordinal")?,
                    display_name: entry.display_name.clone(),
                    segment_id: lower_hex(&entry.segment_id),
                    revision_id: lower_hex(&entry.revision_id),
                    type_name: entry.type_name.clone(),
                    object_count: cadmpeg_core::decode::u64_from_index(entry.objects.len()),
                    node_count: cadmpeg_core::decode::u64_from_index(entry.nodes.len()),
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        ParsedState::Absent | ParsedState::Unavailable(_) => Vec::new(),
    };
    let revisions = match &container.rse.revisions {
        ParsedState::Parsed(table) => table
            .entries
            .iter()
            .enumerate()
            .map(|(ordinal, entry)| -> Result<_, CodecError> {
                admit_native_items(ctx, 1)?;
                Ok(RevisionRecord {
                    id: format!("inventor:rse:revision#{ordinal}"),
                    ordinal: record_ordinal(ordinal, "Inventor revision ordinal")?,
                    revision_id: lower_hex(&entry.id),
                    flags: entry.flags,
                    kind: entry.kind,
                    payload_form: match entry.payload {
                        RevisionPayload::None => RevisionPayloadForm::None,
                        RevisionPayload::Short(..) => RevisionPayloadForm::Short,
                        RevisionPayload::Long(..) => RevisionPayloadForm::Long,
                    },
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        ParsedState::Absent | ParsedState::Unavailable(_) => Vec::new(),
    };
    let mut given_up = container.give_ups(ctx, false)?;
    given_up.extend(protein_parts);
    let mut issue_records = std::collections::BTreeSet::new();
    let registry_failure = match &container.rse.registry {
        ParsedState::Unavailable(detail) => Some(detail),
        ParsedState::Absent | ParsedState::Parsed(_) => None,
    };
    let revisions_failure = match &container.rse.revisions {
        ParsedState::Unavailable(detail) => Some(detail),
        ParsedState::Absent | ParsedState::Parsed(_) => None,
    };
    for (scope, detail) in [
        ("segment_registry", registry_failure),
        ("revision_table", revisions_failure),
    ] {
        if let Some(detail) = detail {
            structural_issues.push(structural_issue(ctx, scope, detail)?);
        }
    }
    let projection = rse_native_projection::project(ctx, container)?;
    structural_issues.extend(projection.identity_issues);
    let segment_pairs = projection.segment_pairs;
    let segment_meta = projection.segment_meta;
    let meta_sections = projection.meta_sections;
    let meta_types = projection.meta_types;
    let segment_meta_issues = projection.segment_meta_issues;
    let rse_records = projection.rse_records;
    let mut drawing_inventory = crate::drawing::inventory(ctx, container, Some(&rse_records))?;
    given_up.extend(drawing_inventory.section_give_ups(ctx, false)?);
    given_up.append(&mut drawing_inventory.given_up);
    let segment_bulk = projection.segment_bulk;
    let segment_bulk_issues = projection.segment_bulk_issues;
    let unpaired_segments = projection.unpaired_segments;
    admit_native_items(ctx, 1)?;
    let active_carrier = ActiveCarrierRecord::from_state(&container.rse.active_carrier);
    let assembly_occurrences = assembly_inventory
        .occurrences
        .iter()
        .map(|occurrence| AssemblyOccurrenceRecord::from_occurrence(ctx, occurrence))
        .collect::<Result<Vec<_>, CodecError>>()?;
    let assembly_placements = assembly_inventory
        .placements
        .iter()
        .map(|placement| {
            admit_assembly_placement(
                ctx,
                AssemblyPlacementRecordWire::from_placement(placement),
                &mut assembly_inventory.issues,
            )
        })
        .collect::<Result<Vec<_>, CodecError>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let design_view_representations = assembly_inventory
        .representations
        .iter()
        .map(|representation| {
            DesignViewRepresentationRecord::from_representation(ctx, representation)
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    let design_view_visibility = assembly_inventory
        .visibility_off
        .iter()
        .map(|state| DesignViewVisibilityOffRecord::from_state(ctx, state))
        .collect::<Result<Vec<_>, CodecError>>()?;
    let assembly_groundings = assembly_inventory
        .groundings
        .iter()
        .map(|grounding| AssemblyGroundingRecord::from_grounding(ctx, grounding))
        .collect::<Result<Vec<_>, CodecError>>()?;
    let component_instances = assembly_inventory
        .instances
        .iter()
        .map(|instance| ComponentInstanceRecord::from_instance(ctx, instance))
        .collect::<Result<Vec<_>, CodecError>>()?;
    let mut database_references = Vec::new();
    for descriptor in &container.rse.databases {
        let DatabaseState::Parsed(database) = &descriptor.state else {
            continue;
        };
        let Some(extension) = &database.extension else {
            continue;
        };
        for (ordinal, reference) in extension.references.iter().enumerate() {
            database_references.push(DatabaseReferenceRecord::from_reference(
                ctx,
                descriptor.band.value(),
                ordinal,
                reference,
                lower_hex(&reference.database_id),
            )?);
        }
    }
    let presentation_native =
        presentation_native_projection::project(ctx, &mut presentation_inventory)?;
    let pm_app_default_styles = presentation_native.default_styles;
    let pm_app_rendering_styles = presentation_native.rendering_styles;
    let pm_graphics_faces = presentation_native.graphics_faces;
    let pm_graphics_style_collections = presentation_native.graphics_style_collections;
    let pm_graphics_primary_color_styles = presentation_native.graphics_primary_color_styles;
    ctx.admit_entities(
        cadmpeg_core::decode::u64_from_index(ir.entity_count()),
        &mut admitted_entities,
        "admit Inventor pre-assembly entities",
    )?;
    let active_design_view = ufrx.active_design_view();
    let record_ordinals = crate::rse::RecordReferenceTargets::from_records(
        rse_records
            .iter()
            .map(|record| (record.token.as_str(), record.ordinal)),
        &container.rse.segment_majors(),
    );
    let assembly_projection = crate::assembly::project_assembly(
        ctx,
        &ufrx,
        &component_instances,
        &database_references,
        &assembly_occurrences,
        &assembly_placements,
        crate::assembly::OccurrenceStates {
            active_design_view,
            representations: &design_view_representations,
            visibility_off: &design_view_visibility,
            groundings: &assembly_groundings,
            record_ordinals: Some(&record_ordinals),
            every_record_read: assembly_inventory.every_occurrence_record_read
                && assembly_placements.len() == assembly_inventory.placements.len(),
            unread_entries: ufrx.unread_occurrence_count(),
        },
    )?;
    if let Some(root) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
    {
        root.occurrences = assembly_projection
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.clone())
            .collect();
    }
    ir.model
        .product_definitions
        .extend(assembly_projection.definitions);
    ir.model.occurrences = assembly_projection.occurrences;
    let namespace = ir.native.own_mut(token);
    namespace.set_arena(ctx, arena::STORAGE_BANDS, &storage_bands)?;
    namespace.set_arena(ctx, arena::DATABASES, &databases)?;
    namespace.set_arena(ctx, arena::DATABASE_ISSUES, &database_issues)?;
    namespace.set_arena(ctx, arena::SEGMENT_REGISTRY, &segment_registry)?;
    namespace.set_arena(ctx, arena::REVISIONS, &revisions)?;
    namespace.set_arena(ctx, arena::STRUCTURAL_ISSUES, &structural_issues)?;
    namespace.set_arena(ctx, arena::PROPERTY_SETS, &property_sets)?;
    namespace.set_arena(ctx, arena::PROPERTY_SECTIONS, &property_sections)?;
    namespace.set_arena(ctx, arena::PROPERTIES, &properties)?;
    namespace.set_arena(ctx, arena::PROPERTY_SET_ISSUES, &property_set_issues)?;
    protein_state.install(ctx, namespace)?;
    namespace.set_arena(ctx, arena::PROTEIN_ASSETS, &protein_assets)?;
    namespace.set_arena(ctx, arena::PROTEIN_REJECTIONS, &protein_rejections)?;
    ufrx.install(ctx, namespace)?;
    namespace.set_arena(ctx, arena::ASSEMBLY_OCCURRENCES, &assembly_occurrences)?;
    namespace.set_arena(ctx, arena::ASSEMBLY_PLACEMENTS, &assembly_placements)?;
    namespace.set_arena(
        ctx,
        arena::DESIGN_VIEW_REPRESENTATIONS,
        &design_view_representations,
    )?;
    namespace.set_arena(ctx, arena::DESIGN_VIEW_VISIBILITY, &design_view_visibility)?;
    namespace.set_arena(ctx, arena::ASSEMBLY_GROUNDINGS, &assembly_groundings)?;
    if !database_references.is_empty() {
        namespace.set_arena(ctx, arena::DATABASE_REFERENCES, &database_references)?;
    }
    if !component_instances.is_empty() {
        namespace.set_arena(ctx, arena::COMPONENT_INSTANCES, &component_instances)?;
    }
    if !constraint_nodes.is_empty() {
        let records = constraint_nodes
            .iter()
            .map(|node| AssemblyConstraintRecord::from_node(ctx, node))
            .collect::<Result<Vec<_>, CodecError>>()?;
        namespace.set_arena(ctx, arena::AM_DC_CONSTRAINTS, &records)?;
    }
    if !assembly_design.feature_items.is_empty() {
        namespace.set_arena(
            ctx,
            arena::AM_DC_FEATURE_ITEMS,
            &assembly_design.feature_items,
        )?;
    }
    if !assembly_design.work_planes.is_empty() {
        namespace.set_arena(ctx, arena::AM_DC_WORK_PLANES, &assembly_design.work_planes)?;
    }
    if !assembly_design.work_axes.is_empty() {
        namespace.set_arena(ctx, arena::AM_DC_WORK_AXES, &assembly_design.work_axes)?;
    }
    if !assembly_design.work_points.is_empty() {
        namespace.set_arena(ctx, arena::AM_DC_WORK_POINTS, &assembly_design.work_points)?;
    }
    namespace.set_arena(
        ctx,
        arena::ASSEMBLY_RECORD_ISSUES,
        &assembly_inventory.issues,
    )?;
    namespace.set_arena(ctx, arena::PM_APP_DEFAULT_STYLES, &pm_app_default_styles)?;
    namespace.set_arena(
        ctx,
        arena::PM_APP_RENDERING_STYLES,
        &pm_app_rendering_styles,
    )?;
    namespace.set_arena(ctx, arena::PM_GRAPHICS_FACES, &pm_graphics_faces)?;
    namespace.set_arena(
        ctx,
        arena::PM_GRAPHICS_STYLE_COLLECTIONS,
        &pm_graphics_style_collections,
    )?;
    namespace.set_arena(
        ctx,
        arena::PM_GRAPHICS_PRIMARY_COLOR_STYLES,
        &pm_graphics_primary_color_styles,
    )?;
    namespace.set_arena(
        ctx,
        arena::PRESENTATION_RECORD_ISSUES,
        &presentation_inventory.issues,
    )?;
    namespace.set_arena(ctx, arena::PM_DC_PARAMETERS, &design_inventory.parameters)?;
    namespace.set_arena(ctx, arena::PM_DC_EXPRESSIONS, &design_inventory.expressions)?;
    namespace.set_arena(ctx, arena::PM_DC_UNITS, &design_inventory.units)?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_PARAMETER_TABLES,
        &design_inventory.parameter_tables,
    )?;
    namespace.set_arena(ctx, arena::PM_DC_MODEL_ROOTS, &design_inventory.model_roots)?;
    namespace.set_arena(ctx, arena::DESIGN_RECORD_ISSUES, &design_inventory.issues)?;
    namespace.set_arena(ctx, arena::PM_DC_SKETCHES, &sketch_inventory.sketches)?;
    if !sketch_inventory.block_definitions.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SKETCH_BLOCK_DEFINITIONS,
            &sketch_inventory.block_definitions,
        )?;
    }
    if !spatial_inventory.records.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SPATIAL_SKETCHES,
            &spatial_inventory.records,
        )?;
    }
    if !spatial_inventory.arcs.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SPATIAL_SKETCH_ARCS,
            &spatial_inventory.arcs,
        )?;
    }
    if !spatial_inventory.constraints.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SPATIAL_SKETCH_CONSTRAINTS,
            &spatial_inventory.constraints,
        )?;
    }
    if !spatial_inventory.splines.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SPATIAL_SKETCH_SPLINES,
            &spatial_inventory.splines,
        )?;
    }
    if !spatial_inventory.routes.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SPATIAL_SKETCH_ROUTES,
            &spatial_inventory.routes,
        )?;
    }
    if !spatial_inventory.ellipse_arcs.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SPATIAL_SKETCH_ELLIPSE_ARCS,
            &spatial_inventory.ellipse_arcs,
        )?;
    }
    if !spatial_inventory.copied_curves.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SPATIAL_SKETCH_COPIED_CURVES,
            &spatial_inventory.copied_curves,
        )?;
    }
    namespace.set_arena(
        ctx,
        arena::PM_DC_SKETCH_ENTITIES,
        &sketch_inventory.entities,
    )?;
    namespace.set_arena(ctx, arena::PM_DC_TRANSFORMS, &sketch_inventory.transforms)?;
    namespace.set_arena(ctx, arena::PM_DC_DIRECTIONS, &sketch_inventory.directions)?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_SKETCH_CONSTRAINTS,
        &sketch_inventory.constraints,
    )?;
    namespace.set_arena(ctx, arena::SKETCH_RECORD_ISSUES, &sketch_inventory.issues)?;
    let pattern_operands = feature_inventory.pattern_operands.native_records()?;
    if !pattern_operands.is_empty() {
        namespace.set_arena(ctx, arena::PM_DC_PATTERN_OPERANDS, &pattern_operands)?;
    }
    namespace.set_arena(ctx, arena::PM_DC_FEATURES, &feature_inventory.features)?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_PATTERN_FEATURES,
        &feature_inventory.pattern_features,
    )?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_FEATURE_TERMINATORS,
        &feature_inventory.terminators,
    )?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_FEATURE_PROPERTIES,
        &feature_inventory.properties,
    )?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_FEATURE_DIMENSIONS,
        &feature_inventory.dimensions,
    )?;
    namespace.set_arena(ctx, arena::PM_DC_FEATURE_LABELS, &feature_inventory.labels)?;
    if !feature_inventory.thread_definitions.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_THREAD_DEFINITIONS,
            &feature_inventory.thread_definitions,
        )?;
    }
    if !feature_inventory.sheet_metal_unfold_rules.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_APP_SHEET_METAL_UNFOLD_RULES,
            &feature_inventory.sheet_metal_unfold_rules,
        )?;
    }
    if !feature_inventory.sheet_metal_unfold_selections.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_APP_SHEET_METAL_UNFOLD_SELECTIONS,
            &feature_inventory.sheet_metal_unfold_selections,
        )?;
    }
    if !feature_inventory.sheet_metal_styles.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SHEET_METAL_STYLES,
            &feature_inventory.sheet_metal_styles,
        )?;
    }
    if !feature_inventory.sheet_metal_flanges.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SHEET_METAL_FLANGES,
            &feature_inventory.sheet_metal_flanges,
        )?;
    }
    if !feature_inventory.sheet_metal_faces.is_empty() {
        namespace.set_arena(
            ctx,
            arena::PM_DC_SHEET_METAL_FACES,
            &feature_inventory.sheet_metal_faces,
        )?;
    }
    namespace.set_arena(
        ctx,
        arena::PM_DC_ENTITY_STYLE_LINKS,
        &feature_inventory.entity_style_links,
    )?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_KERNEL_ENTITY_LINKS,
        &feature_inventory.kernel_entity_links,
    )?;
    namespace.set_arena(
        ctx,
        arena::PM_DC_WORK_PLANES,
        &feature_inventory.work_planes,
    )?;
    namespace.set_arena(ctx, arena::FEATURE_RECORD_ISSUES, &feature_inventory.issues)?;
    namespace.set_arena(ctx, arena::SEGMENT_PAIRS, &segment_pairs)?;
    namespace.set_arena(ctx, arena::SEGMENT_META, &segment_meta)?;
    namespace.set_arena(ctx, arena::META_SECTIONS, &meta_sections)?;
    namespace.set_arena(ctx, arena::META_TYPES, &meta_types)?;
    namespace.set_arena(ctx, arena::SEGMENT_META_ISSUES, &segment_meta_issues)?;
    namespace.set_arena(ctx, arena::SEGMENT_BULK, &segment_bulk)?;
    namespace.set_arena(ctx, arena::RSE_RECORDS, &rse_records)?;
    namespace.set_arena(ctx, arena::SEGMENT_BULK_ISSUES, &segment_bulk_issues)?;
    namespace.set_arena(ctx, arena::UNPAIRED_SEGMENTS, &unpaired_segments)?;
    namespace.set_arena(
        ctx,
        arena::ACTIVE_CARRIER,
        std::slice::from_ref(&active_carrier),
    )?;

    drawing_inventory.write(ctx, namespace)?;
    let unread_streams: Vec<_> = container.streams.damaged().collect();
    let mut losses = crate::container::deviation_losses(&container.snapshot, &unread_streams);
    losses.extend(drawing_inventory.losses());
    let mut geometry_failure = None;
    let mut given_up_carrier = None;
    let mut carrier_cause = Cause::Unreadable;
    let mut carrier_given_up = false;
    let mut history_chain = None;
    let mut decoded_states = std::collections::BTreeMap::new();
    let mut held_bodies = Vec::new();
    let mut feature_history_states = Vec::new();
    let mut step_effects = std::collections::BTreeMap::new();
    let mut state_unknowns = Vec::new();
    let mut empty_kernel_stream = false;
    let mut kernel_withheld = Vec::new();
    let mut kernel_active = None;
    let kernel_brep = match &container.rse.active_carrier {
        ActiveCarrierState::Selected(carrier) => match carrier.header.as_ref() {
            Ok(header) => {
                match ctx.run_part(|| {
                    crate::kernel::decode_kernel_carrier(ctx, carrier, header).map_err(|failure| {
                        carrier_cause = failure.cause;
                        failure.error
                    })
                })? {
                    Ok(decoded) => {
                        empty_kernel_stream = decoded.model_records == 0;
                        kernel_withheld = decoded.withheld;
                        kernel_active = decoded.active;
                        apply_kernel_header(
                            &mut ir,
                            carrier.family,
                            &decoded.header.metadata,
                            &mut losses,
                        );
                        if let Some(text) = decoded.unread_tail {
                            losses.push(InventorLossCode::KernelRecordsUnread.note(text));
                        }
                        Some(decoded.brep)
                    }
                    Err(error) => {
                        carrier_cause = carrier_cause.of(&error);
                        geometry_failure = Some(format!("{error}"));
                        given_up_carrier = Some(carrier_part(carrier));
                        None
                    }
                }
            }
            Err(detail) => {
                geometry_failure = Some(detail.to_owned());
                given_up_carrier = Some(carrier_part(carrier));
                None
            }
        },
        ActiveCarrierState::Unreadable {
            segment_token,
            record_ordinal,
            payload_offset,
            payload,
            ..
        } => {
            given_up_carrier = Some((
                crate::rse::bulk_record_part(
                    "rse-record",
                    (segment_token, *record_ordinal),
                    *payload_offset,
                    payload.window(),
                    ArenaClass::Model,
                ),
                (segment_token.as_str().to_owned(), *record_ordinal),
            ));
            None
        }
        ActiveCarrierState::NotApplicable | ActiveCarrierState::Unavailable(_) => None,
    };
    let active_geometry = kernel_brep.is_some();
    let kernel_brep = kernel_brep.unwrap_or_else(AsmBrep::default);
    let body_keys = kernel_brep.body_native_keys.clone();
    let face_keys = kernel_brep
        .face_native_keys
        .iter()
        .filter_map(|record| record.asm_face_key.map(|key| (record.face.clone(), key)))
        .collect::<HashMap<_, _>>();
    let (_, remainder) = transfer_into_ir(ctx, &mut ir, token, kernel_brep)?;
    let kernel_losses = settle_losses(
        remainder.losses(),
        &ir.geometry.procedural_curves,
        kernel_loss,
    );
    let AsmTransferRemainder {
        unknowns: mut kernel_unknowns,
        stats: kernel_stats,
        annotation_records: mut kernel_annotations,
        retained_kinds: mut kernel_retained_kinds,
        ..
    } = remainder;
    let absent = Read::Absent;
    let history_read = if delivered >= DecodeDepth::Design {
        history.read(ctx, kernel_active)?
    } else {
        &absent
    };
    let state_views = match (&container.rse.active_carrier, history_read) {
        (ActiveCarrierState::Selected(carrier), Read::Closed(closed)) => {
            Some(crate::feature::history_views::StateViews::new(
                carrier,
                closed,
                crate::feature::history_views::MAX_STATE_VIEW_WORK,
            ))
        }
        _ => None,
    };
    let result_states: Option<&dyn crate::feature::history_views::ResultStates> = match &state_views
    {
        Some(views) => Some(views),
        None => None,
    };
    let mut projected = if delivered >= DecodeDepth::Design {
        Some(project_design(
            ctx,
            &ir,
            &container.rse,
            &DesignInventories {
                design: &design_inventory,
                assembly: &assembly_design,
            },
            &SketchInventories {
                sketch: &sketch_inventory,
                spatial: &spatial_inventory,
            },
            &feature_inventory,
            result_states,
        )?)
    } else {
        None
    };
    if let (DocumentKind::Part, Some(projected)) = (&document_kind, projected.as_mut()) {
        crate::feature::node::state_unlisted_sketches(
            ctx,
            &mut projected.nodes,
            &projected.sketches.reads,
            &spatial_inventory.records,
        )?;
    }
    let mut unresolved = projected
        .as_mut()
        .map(|projected| std::mem::take(&mut projected.unresolved))
        .unwrap_or_default();
    let mut projected_operations = projected
        .as_mut()
        .map(|projected| std::mem::take(&mut projected.operations))
        .unwrap_or_default();
    let projected_selection_reads = projected
        .as_mut()
        .map(|projected| std::mem::take(&mut projected.selection_reads))
        .unwrap_or_default();
    let mut results = projected
        .as_mut()
        .map(|projected| std::mem::take(&mut projected.results))
        .unwrap_or_default();
    let mut malformed_annotations = Vec::new();
    let mut needs_parameter = Vec::new();
    if delivered >= DecodeDepth::Geometry {
        let (annotation_losses, malformed, needs) = crate::annotation::project(
            ctx,
            &crate::annotation::Inputs {
                rse: &container.rse,
                labels: &feature_inventory.labels,
                parameters: &design_inventory.parameters,
                properties: &feature_inventory.properties,
            },
            &mut ir,
        )?;
        losses.extend(annotation_losses);
        malformed_annotations = malformed;
        needs_parameter = needs;
    }
    let nodes = projected
        .as_ref()
        .map_or(&[][..], |projected| projected.nodes.as_slice());
    let mut history_nodes = nodes.to_vec();
    if document_kind == DocumentKind::Assembly && delivered >= DecodeDepth::Design {
        history_nodes.extend(crate::assembly::work_geometry::nodes(
            ctx,
            &assembly_design,
            &mut losses,
        )?);
    }
    let mut stored_body_losses = Vec::new();
    let mut stored_options = BTreeMap::new();
    let mut resolved_derived = 0;
    if delivered >= DecodeDepth::Design && (!body_keys.is_empty() || result_states.is_some()) {
        let projection = crate::feature::base::project(
            ctx,
            &crate::feature::base::Inputs {
                document: &container.rse,
                inventory: &feature_inventory,
                design: &design_inventory,
                transforms: &sketch_inventory.transforms,
                keys: &body_keys,
                bodies: &ir.geometry.bodies,
                nodes,
                states: result_states,
                external_references,
            },
            &mut projected_operations,
        )?;
        unresolved.features = unresolved
            .features
            .checked_sub(projection.results.len())
            .ok_or_else(|| {
                CodecError::malformed("Inventor Base projection exceeds unresolved feature count")
            })?;
        stored_options.extend(projection.options);
        results.extend(projection.results);
        stored_body_losses = projection.losses;
        resolved_derived = projection.resolved_derived;
    }
    let composite_links = if delivered >= DecodeDepth::Design {
        crate::feature::composite::links(
            ctx,
            &container.rse,
            &feature_inventory,
            &design_inventory,
        )?
    } else {
        Vec::new()
    };
    let composite = crate::feature::composite::project(
        ctx,
        &crate::feature::composite::Inputs {
            inventory: &feature_inventory,
            members: &composite_links,
            carrier: &active_carrier,
            scope: &crate::feature::body_selection::Scope {
                metadata: &segment_meta,
                roots: &design_inventory.model_roots,
            },
            keys: if delivered >= DecodeDepth::Design {
                &body_keys
            } else {
                &[]
            },
            bodies: &ir.geometry.bodies,
            nodes,
        },
        &mut projected_operations,
    )?;
    unresolved.features = unresolved
        .features
        .checked_sub(composite.results.len())
        .ok_or_else(|| {
            CodecError::malformed("Inventor Composite projection exceeds unresolved feature count")
        })?;
    stored_options.extend(composite.options);
    results.extend(composite.results);
    let composite_losses = composite.losses;
    if !composite_links.is_empty() {
        ir.native
            .own_mut(token)
            .set_arena(ctx, arena::COMPOSITE_MEMBER_LINKS, &composite_links)?;
    }
    let mut joined = HashMap::new();
    if delivered >= DecodeDepth::Geometry {
        let links = crate::feature::body_selection::links(
            ctx,
            &container.rse,
            &feature_inventory,
            &design_inventory,
        )?;
        joined = crate::feature::body_selection::body_map(
            &feature_inventory.properties,
            &feature_inventory.kernel_entity_links,
            &links,
            &active_carrier,
            &body_keys,
            &ir.geometry,
            &crate::feature::body_selection::Scope {
                metadata: &segment_meta,
                roots: &design_inventory.model_roots,
            },
        );
        joined.extend(composite.bodies);
        crate::feature::body_selection::project(
            &mut ir.geometry,
            nodes,
            &results,
            &joined,
            &feature_inventory,
            &mut projected_operations,
        );
        if !links.is_empty() {
            ir.native
                .own_mut(token)
                .set_arena(ctx, arena::BODY_WRAPPER_LINKS, &links)?;
        }
        if let Some(outside) = crate::feature::body_selection::bodies_outside_final_solid(
            &ir.geometry,
            &feature_inventory.kernel_entity_links,
            &body_keys,
            &active_carrier,
        ) {
            losses.push(outside);
        }
        if delivered >= DecodeDepth::Design {
            if let ActiveCarrierState::Selected(carrier) = &container.rse.active_carrier {
                let history = crate::feature::history_states::project(
                    ctx,
                    carrier,
                    history_read,
                    &crate::feature::history_states::Inputs {
                        results: &results,
                        features: &feature_inventory.features,
                        nodes: Nodes {
                            nodes,
                            operations: &projected_operations,
                        },
                        kernel_links: &feature_inventory.kernel_entity_links,
                        wrapper_links: &links,
                        properties: &feature_inventory.properties,
                    },
                )?;
                if !history.records.is_empty() {
                    ir.native.own_mut(token).set_arena(
                        ctx,
                        arena::FEATURE_HISTORY_STATES,
                        &history.records,
                    )?;
                }
                losses.extend(crate::feature::history_states::losses(&history));
                if let Some(unread) = history.unread {
                    let why = crate::feature::history_states::unread_note(unread.reason);
                    if given_up_carrier.is_some() {
                        losses.push(why);
                    } else {
                        let cause = match unread.reason {
                            crate::feature::history_states::Unread::Unclosed => Cause::Unreadable,
                            crate::feature::history_states::Unread::Bounded => Cause::Undecoded,
                        };
                        let chain =
                            carrier.bytes.window().get(unread.start..).ok_or_else(|| {
                                CodecError::malformed(
                                    "Inventor history chain start is out of bounds",
                                )
                            })?;
                        let part = crate::rse::bulk_record_part(
                            "history-chain",
                            (&carrier.segment_token, carrier.record_ordinal),
                            carrier.stream_offset(unread.start)?,
                            chain,
                            ArenaClass::Design,
                        )
                        .costing("the features have no history states");
                        history_chain = Some((
                            part,
                            cause,
                            CodecError::malformed(format_args!("{}: {}", why.code, why.message)),
                        ));
                    }
                }
                feature_history_states = history.records;
                step_effects = history.step_effects;
                held_bodies = history.bodies.held;
                decoded_states = history.bodies.states;
                crate::feature::body_selection::name_states(
                    &mut decoded_states,
                    &joined,
                    &feature_inventory,
                );
                losses.extend(state_helix_losses(&decoded_states));
            }
            losses.extend(crate::feature::body_selection::native_losses(
                &results,
                &projected_operations,
                &joined,
            ));
        }
    }
    ir.set_native_unknowns(ctx, "inventor", &[])?;
    let mut geometry_transferred = ir.has_transferred_geometry();
    let body_ids = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    if geometry_transferred {
        for product in &mut ir.model.product_definitions {
            product.bodies.clone_from(&body_ids);
        }
    } else if matches!(
        &container.rse.active_carrier,
        ActiveCarrierState::Selected(_)
    ) && geometry_failure.is_none()
    {
        geometry_failure = Some(if empty_kernel_stream {
            "the part has no bodies: its active kernel carrier holds no model records".to_owned()
        } else {
            "the active kernel carrier decoded no geometry carriers".to_owned()
        });
    }
    let presentation_projection = crate::presentation::project_bindings(
        ctx,
        &presentation_inventory,
        &ir.model.appearances,
        &body_ids,
        &face_keys,
    )?;
    let face_color_appearance_count = presentation_projection.face_color_appearances;
    let projected_colors = presentation_projection
        .appearances
        .iter()
        .filter_map(|appearance| Some((appearance.id.clone(), appearance.base_color?)))
        .collect::<HashMap<_, _>>();
    ir.model
        .appearances
        .extend(presentation_projection.appearances);
    ir.model.appearance_bindings = presentation_projection.bindings;
    let face_colors = ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|binding| {
            if let cadmpeg_ir::appearance::AppearanceTarget::Face(face) = &binding.target.entity {
                projected_colors
                    .get(&binding.appearance)
                    .copied()
                    .map(|color| (face.clone(), color))
            } else {
                None
            }
        })
        .collect::<HashMap<_, _>>();
    colour_state_faces(&ir.geometry.faces, &mut decoded_states, &face_colors);
    let carrier_read_no_geometry = geometry_failure.is_some();
    if let Some((part, cause, error)) = history_chain {
        let part = if carrier_read_no_geometry {
            part.digest_only()
        } else {
            part
        };
        given_up.push(ctx.give_up_part(part, cause, error)?);
    }
    for (record, detail) in &protein_issue_records {
        losses.push(
            GivenUpRecord::new(
                cadmpeg_ir::ids::Identity::new(record)?,
                Cause::Undecoded,
                format_args!("a Protein native record does not admit: {detail}"),
            )
            .loss(),
        );
    }
    losses.extend(classified.losses);
    let mut changed_solid_stats = None;
    if document_kind == DocumentKind::Assembly
        && !ctx.container_only()
        && delivered >= DecodeDepth::Geometry
    {
        let curves_before = ir.geometry.procedural_curves.len();
        if let Some(remainder) = crate::assembly::changed_solids::emit(
            ctx,
            token,
            &container.rse,
            &mut ir,
            &mut losses,
            &mut given_up,
        )? {
            geometry_transferred = true;
            losses.extend(settle_losses(
                remainder.losses(),
                &ir.geometry.procedural_curves[curves_before..],
                kernel_loss,
            ));
            kernel_unknowns.extend(remainder.unknowns);
            kernel_retained_kinds.extend(remainder.retained_kinds);
            kernel_annotations.extend(remainder.annotation_records);
            changed_solid_stats = Some(remainder.stats);
        }
    }
    let mut referenced_companion_models = Vec::new();
    let mut assumed_companion_models = Vec::new();
    let (
        drawing_segment_count,
        drawing_sheet_count,
        drawing_view_count,
        presentation_segment_count,
    ) = if matches!(
        document_kind,
        DocumentKind::Drawing | DocumentKind::Presentation
    ) {
        (referenced_companion_models, assumed_companion_models) =
            collect_companion_referenced_models(
                &container.reference_models,
                external_references,
                &database_references,
                &drawing_inventory.records,
            );
        let drawing_segments = container
            .rse
            .segments
            .iter()
            .filter(|segment| matches!(segment.kind, crate::rse::SegmentKind::Drawing(_)))
            .count();
        let drawing_sheets = drawing_inventory
            .records
            .iter()
            .filter(|record| matches!(record.fields, crate::drawing::Fields::Sheet { .. }))
            .count();
        let drawing_views = drawing_inventory
            .records
            .iter()
            .filter(|record| matches!(record.fields, crate::drawing::Fields::View { .. }))
            .count();
        let presentation_segments = container
            .rse
            .segments
            .iter()
            .filter(|segment| matches!(segment.kind, crate::rse::SegmentKind::Presentation(_)))
            .count();
        if let Some(source) = ir.source.as_mut() {
            if let Some(clsid) = crate::container::format_class_id(container.snapshot.root_class())
            {
                source
                    .attributes
                    .insert(cadmpeg_core::nonblank_literal!("root_clsid"), clsid);
            }
            if let Some(db) = databases.first() {
                source.attributes.insert(
                    cadmpeg_core::nonblank_literal!("created_by_version"),
                    format!(
                        "{}.{}.{}",
                        db.created_by.major, db.created_by.minor, db.created_by.revision
                    ),
                );
                source.attributes.insert(
                    cadmpeg_core::nonblank_literal!("saved_by_version"),
                    format!(
                        "{}.{}.{}",
                        db.saved_by.major, db.saved_by.minor, db.saved_by.revision
                    ),
                );
            }
            if !referenced_companion_models.is_empty() {
                source.attributes.insert(
                    cadmpeg_core::nonblank_literal!("referenced_models"),
                    referenced_companion_models.join(", "),
                );
            }
            if document_kind == DocumentKind::Drawing {
                if drawing_segments > 0 {
                    source.attributes.insert(
                        cadmpeg_core::nonblank_literal!("drawing_segment_count"),
                        drawing_segments.to_string(),
                    );
                }
                if drawing_sheets > 0 {
                    source.attributes.insert(
                        cadmpeg_core::nonblank_literal!("drawing_sheet_count"),
                        drawing_sheets.to_string(),
                    );
                }
                if drawing_views > 0 {
                    source.attributes.insert(
                        cadmpeg_core::nonblank_literal!("drawing_view_count"),
                        drawing_views.to_string(),
                    );
                }
            } else if presentation_segments > 0 {
                source.attributes.insert(
                    cadmpeg_core::nonblank_literal!("presentation_segment_count"),
                    presentation_segments.to_string(),
                );
            }
        }
        if !ctx.container_only() {
            for (idx, path) in referenced_companion_models.iter().enumerate() {
                ctx.charge_entities(1, "admit Inventor companion referenced model")?;
                let mut definition = ProductDefinition::new(
                    ProductDefinitionId::compose(
                        &cadmpeg_ir::identity_namespace!(
                            "inventor",
                            "document",
                            "referenced-model"
                        ),
                        IdentityKey::from(idx),
                    ),
                    Storage::External(ExternalDocument::path(path)),
                );
                definition.source_name = Some(path_basename(path).to_owned());
                definition.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                ir.model.product_definitions.push(definition);
            }
        }
        (
            drawing_segments,
            drawing_sheets,
            drawing_views,
            presentation_segments,
        )
    } else {
        (0, 0, 0, 0)
    };
    if !ctx.container_only() {
        match document_kind {
            DocumentKind::Drawing => {
                losses.push(InventorLossCode::DrawingViewsNotTransferred.note(format!(
                    "Autodesk Inventor drawing document (.idw) contains {drawing_segment_count} \
                     drawing segment(s), {drawing_sheet_count} sheet record(s), and \
                     {drawing_view_count} view record(s); 2D drawing views, sheets, dimensions, \
                     annotations, and title blocks are not modeled in CADIR."
                )));
                if !referenced_companion_models.is_empty() {
                    losses.push(InventorLossCode::DrawingModelsExternal.note(format!(
                        "{} referenced model file(s) are external and not decoded: {}.",
                        referenced_companion_models.len(),
                        referenced_companion_models.join(", ")
                    )));
                }
            }
            DocumentKind::Presentation => {
                losses.push(
                    InventorLossCode::PresentationTweaksNotTransferred.note(format!(
                        "Autodesk Inventor presentation document (.ipn) contains \
                         {presentation_segment_count} presentation segment(s); exploded-view \
                         tweaks, tweak trails, camera paths, and storyboard timelines are not \
                         modeled in CADIR."
                    )),
                );
                if !referenced_companion_models.is_empty() {
                    losses.push(InventorLossCode::PresentationModelsExternal.note(format!(
                        "{} referenced model file(s) are external and not decoded: {}.",
                        referenced_companion_models.len(),
                        referenced_companion_models.join(", ")
                    )));
                }
            }
            _ => {}
        }
        if !assumed_companion_models.is_empty() {
            losses.push(InventorLossCode::ReferenceNameAssumed.note(format!(
                "{} model file name(s) in the reference streams can start or end at another \
                 place: {}.",
                assumed_companion_models.len(),
                assumed_companion_models.join(", ")
            )));
        }
        if container.unread_reference_name {
            losses.push(InventorLossCode::ReferenceNameUnread.note(
                "The reference streams hold a model file extension with no readable name before \
                 it, or with more text directly after it. Such an extension gives no external \
                 model.",
            ));
        }
    }
    if !ctx.container_only()
        && !matches!(
            document_kind,
            DocumentKind::Assembly | DocumentKind::Drawing | DocumentKind::Presentation
        )
        && !geometry_transferred
    {
        let detail = match geometry_failure {
            Some(detail) => detail,
            None => match &container.rse.active_carrier {
                ActiveCarrierState::Selected(_) => {
                    "The typed active kernel carrier has not been transferred.".to_owned()
                }
                ActiveCarrierState::Unavailable(detail)
                | ActiveCarrierState::Unreadable { detail, .. } => {
                    format!("The active Inventor kernel carrier is unavailable: {detail}")
                }
                ActiveCarrierState::NotApplicable => {
                    "Inventor geometry is not available for this document kind.".to_owned()
                }
            },
        };
        match given_up_carrier {
            Some((part, record)) => {
                if issue_records.insert(record) {
                    given_up.push(ctx.give_up_part(
                        part,
                        carrier_cause,
                        CodecError::Malformed(detail),
                    )?);
                    carrier_given_up = true;
                }
            }
            None => losses.push(InventorLossCode::GeometryKernelCarrierNotTransferred.note(detail)),
        }
    }
    let mut annotations = AnnotationBuilder::new();
    if !ctx.container_only() {
        if delivered >= DecodeDepth::Geometry {
            state_sheets(
                ctx,
                &mut ir,
                &mut decoded_states,
                &mut losses,
                &mut annotations,
            )?;
        }
        if let (ActiveCarrierState::Selected(carrier), false) =
            (&container.rse.active_carrier, carrier_given_up)
        {
            for (offset, record) in &kernel_withheld {
                given_up.push(ctx.give_up_part(
                    crate::rse::withheld_part(carrier, *offset, record),
                    record.cause,
                    record.error(),
                )?);
            }
        }
        losses.extend(kernel_losses);
        let mut untyped_sections = Vec::new();
        for section in meta_sections {
            if section.untyped_payload.is_some() && !untyped_sections.contains(&section.number) {
                untyped_sections.push(section.number);
            }
        }
        if !untyped_sections.is_empty() {
            losses.push(
                InventorLossCode::RseAuxiliarySectionUntyped
                    .note(crate::records::untyped_auxiliary_note(&untyped_sections)),
            );
        }
        let unread_pmdc_records = container
            .rse
            .segments
            .iter()
            .filter_map(|segment| segment.record_table())
            .map(|table| table.unread.len())
            .sum::<usize>();
        losses.extend(InventorLossCode::RsePmDcRecordUnread.counted(unread_pmdc_records, |unread_pmdc_records| format!(
                "Retained {unread_pmdc_records} record(s) of PmDc and PmBRep segments of major versions 10, 11, 12, and 13 whose type has no class-offset layout; their stored bytes are not read."
            )));
        let (past_table, unpaged) = container
            .rse
            .segments
            .iter()
            .filter_map(|segment| segment.record_table())
            .flat_map(|table| table.records.iter().chain(&table.unread))
            .filter(|record| record.selector_assumed)
            .try_fold((0_usize, 0_usize), |(past, unpaged), record| {
                if crate::records::paged_index(record.selector).is_some() {
                    past.checked_add(1).map(|past| (past, unpaged))
                } else {
                    unpaged.checked_add(1).map(|unpaged| (past, unpaged))
                }
            })
            .ok_or_else(|| CodecError::malformed("Inventor assumed selector count overflows"))?;
        losses.extend(InventorLossCode::RseRecordSelectorAssumed.counted(unpaged, |unpaged| format!(
                "Read the type of {unpaged} RSe record(s) from the selector low byte: the selector has page 0 or nonzero bits 16 to 31."
            )));
        losses.extend(InventorLossCode::RseRecordSelectorAssumed.counted(past_table, |past_table| format!(
                "Read the type of {past_table} RSe record(s) from the selector low byte: the paged index is past the type table."
            )));
        losses.extend(InventorLossCode::RsePmDcRecordUnread.counted(unparsed_derived_records, |unparsed_derived_records| format!(
                "Retained {unparsed_derived_records} record(s) of PmDc and PmBRep segments of major versions 10, 11, 12, and 13 that do not parse without their class-offset words; their stored bytes are not read."
            )));
        for segment in &container.rse.segments {
            if segment.kind != crate::rse::SegmentKind::PmDc {
                continue;
            }
            let Some(version) = segment.version_major() else {
                continue;
            };
            if crate::pmdc::record_version_supported(version) {
                continue;
            }
            let records = match segment.record_table() {
                Some(table) => {
                    let total = table
                        .records
                        .len()
                        .checked_add(table.unread.len())
                        .ok_or_else(|| {
                            CodecError::malformed("Inventor PmDc record count overflows")
                        })?;
                    format!("{total} stored record(s)")
                }
                None => "unframed records".to_owned(),
            };
            losses.push(InventorLossCode::RsePmDcVersionUnread.note(format!(
                "PmDc segment {} has segment major version {version}, which has no record grammar; its {records}, with the feature timeline, sketches, and parameters, are retained unread.",
                segment.pair.token.as_str()
            )));
        }
        if !segment_pairs.is_empty() {
            losses.push(InventorLossCode::RseSegmentPairUntyped.note(format!(
                "Retained {} structurally paired RSe segment(s) without record semantics.",
                segment_pairs.len()
            )));
        }
        give_up_issue_records(
            ctx,
            container,
            &assembly_inventory.issues,
            ("assembly", ArenaClass::Model),
            (&mut issue_records, &mut given_up),
        )?;
        give_up_issue_records(
            ctx,
            container,
            &presentation_inventory.issues,
            ("presentation", ArenaClass::Model),
            (&mut issue_records, &mut given_up),
        )?;
        give_up_issue_records(
            ctx,
            container,
            &design_inventory.issues,
            ("design", ArenaClass::Design),
            (&mut issue_records, &mut given_up),
        )?;
        give_up_issue_records(
            ctx,
            container,
            &sketch_inventory.issues,
            ("sketch", ArenaClass::Design),
            (&mut issue_records, &mut given_up),
        )?;
        let fixed_label_owners: HashSet<(cadmpeg_ir::ids::IdentityKey, u32)> = design_inventory
            .model_roots
            .iter()
            .map(|root| {
                (
                    root.identity.segment_token.clone(),
                    root.identity.record_ordinal,
                )
            })
            .chain(feature_inventory.terminators.iter().map(|record| {
                (
                    record.identity.segment_token.clone(),
                    record.identity.record_ordinal,
                )
            }))
            .collect();
        let unnamed_labels = feature_inventory.unnamed_optional_label_count(&fixed_label_owners);
        losses.extend(InventorLossCode::FeatureLabelUnusable.counted(unnamed_labels, |unnamed_labels| format!(
                "{unnamed_labels} optional feature label(s) have no display name; their exact native records are retained."
            )));
        let replaced_names = feature_inventory
            .labels
            .iter()
            .filter(|label| label.name_replaced())
            .count();
        losses.extend(InventorLossCode::FeatureLabelNameReplaced.counted(replaced_names, |replaced_names| format!(
                "{replaced_names} feature label name(s) store unpaired UTF-16 surrogates; their neutral names replace each with U+FFFD, and their exact native code units are retained."
            )));
        let patterns: std::collections::HashSet<_> = feature_inventory
            .pattern_features
            .iter()
            .map(|pattern| {
                (
                    pattern.identity.segment_token.as_str(),
                    pattern.identity.record_ordinal,
                )
            })
            .collect();
        let (kept, refused): (Vec<_>, Vec<_>) =
            feature_inventory.issues.iter().partition(|issue| {
                patterns.contains(&(issue.segment_token.as_str(), issue.record_ordinal))
            });
        if !kept.is_empty() {
            losses.push(InventorLossCode::FeatureRecordMalformed.note(format!(
                "{} typed Inventor feature record(s) could not be parsed exactly.",
                kept.len()
            )));
        }
        give_up_issue_records(
            ctx,
            container,
            refused,
            ("feature", ArenaClass::Design),
            (&mut issue_records, &mut given_up),
        )?;
        give_up_annotation_records(
            ctx,
            container,
            (&malformed_annotations, &needs_parameter),
            (&mut issue_records, &mut given_up),
            &mut losses,
        )?;
        unresolved.features = unresolved
            .features
            .checked_sub(crate::feature::tagging::non_solid_derived_result_count(
                &feature_inventory,
                &step_effects,
            ))
            .ok_or_else(|| {
                CodecError::malformed(
                    "Inventor non-solid Tagging selection exceeds unresolved feature count",
                )
            })?;
        losses.extend(InventorLossCode::FeatureOperationGraphOpen.counted(unresolved.features, |count| format!("{count} typed Inventor feature record(s) have an operation graph that is not closed: each is retained as a native record, has no history placement, has a chamfer edge group that is unresolved, or is typed with a native profile or section selection.")));
        losses.extend(stored_body_losses);
        losses.extend(crate::feature::derived::native_source_loss(
            &feature_inventory.labels,
            resolved_derived,
        )?);
        losses.extend(crate::feature::tagging::native_losses(&feature_inventory));
        let read = Nodes {
            nodes,
            operations: &projected_operations,
        };
        losses.extend(crate::feature::coil::native_losses(
            &feature_inventory,
            read,
        ));
        losses.extend(composite_losses);
        losses.extend(crate::feature::unrecognized_class_losses(read));
        losses.extend(crate::feature::boundary_patch::native_losses(read));
        if document_kind == DocumentKind::Part {
            losses.extend(crate::feature::face_draft::native_losses(read));
        }
        losses.extend(crate::feature::stitch::losses(
            projected_operations
                .values()
                .filter(|operation| matches!(operation, Operation::Stitch { .. }))
                .count(),
        ));
        losses.extend(crate::feature::sheet_metal::native_kind_losses(
            &feature_inventory,
            read,
        ));
        losses.extend(crate::feature::edge_selection::native_losses(
            &feature_inventory,
            read,
        ));
        losses.extend(crate::feature::face_selection::native_losses(
            &projected_operations,
        ));
        losses.extend(crate::feature::face_selection::assumption_losses(
            &projected_operations,
            &feature_inventory,
        ));
        losses.extend(crate::feature::sheet_metal::retained_control_losses(
            read,
            &unresolved.whole_edge_joints,
        ));
        losses.extend(crate::feature::sheet_metal::relief_form_losses(
            &feature_inventory,
            read,
        ));
        losses.extend(unresolved.extrusion_losses);
        losses.extend(unresolved.revolve_losses);
        losses.extend(crate::feature::delete_face::heal_loss(
            &projected_operations,
        ));
        losses.extend(unresolved.edge_treatment_losses);
        losses.extend(unresolved.loft_losses);
        losses.extend(unresolved.split_losses);
        losses.extend(unresolved.operand_losses);
        losses.extend(unresolved.plate_losses);
        losses.extend(unresolved.mirror_losses);
        losses.extend(crate::feature::work_plane::native_losses(&history_nodes));
        losses.extend(crate::feature::work_geometry::native_losses(&history_nodes));
        if delivered >= DecodeDepth::Design {
            losses.extend(crate::feature::pattern::native_losses(
                feature_inventory.pattern_features.iter(),
                read,
                &feature_inventory.properties,
            ));
            losses.extend(crate::feature::circpat::losses(
                feature_inventory.pattern_features.iter(),
                read,
                &feature_inventory.properties,
                &feature_inventory.circular_suppressions,
            ));
        }
        losses.extend(crate::feature::loft_sweep::retained_control_losses(
            read,
            &unresolved.refused_loft_sweeps,
        ));
        losses.extend(crate::feature::loft_sweep::native_path_losses(
            projected_operations.values(),
        ));
        let partial_threads = projected_operations
            .values()
            .filter(|operation| matches!(operation, Operation::Thread { .. }))
            .count();
        if let Some(loss) = crate::feature::thread::partial_loss(partial_threads) {
            losses.push(loss);
        }
        let partial_hole_threads = projected_operations
            .values()
            .filter(|operation| {
                matches!(operation, Operation::Hole(hole) if hole.thread.as_ref().is_some_and(crate::feature::thread::HoleThreadFields::is_partial))
            })
            .count();
        if let Some(loss) = crate::feature::thread::hole_partial_loss(partial_hole_threads) {
            losses.push(loss);
        }
        if let Some(loss) = crate::feature::thread::layout_native_loss(
            feature_inventory.thread_definition_layout_native,
        ) {
            losses.push(loss);
        }
        let decimal_comma_threads = projected_operations
            .values()
            .filter(|operation| {
                matches!(operation, Operation::Thread { decimal_comma_assumed: true, .. })
                    || matches!(operation, Operation::Hole(hole) if hole.thread.as_ref().is_some_and(|thread| thread.decimal_comma_assumed))
            })
            .count();
        if let Some(loss) = crate::feature::thread::decimal_comma_loss(decimal_comma_threads) {
            losses.push(loss);
        }
        losses.extend(crate::feature::thicken_operand_losses(read));
        let (full_shells, native_face_shells) = projected_operations
            .values()
            .filter(|operation| matches!(operation, Operation::Shell { .. }))
            .try_fold((0_usize, 0_usize), |(full, native), operation| {
                if operation
                    .all_faces()
                    .into_iter()
                    .any(crate::feature::face_selection::has_native_face)
                {
                    native.checked_add(1).map(|native| (full, native))
                } else {
                    full.checked_add(1).map(|full| (full, native))
                }
            })
            .ok_or_else(|| CodecError::malformed("Inventor shell count overflows"))?;
        losses.extend(InventorLossCode::FeatureShellDefinitionPartial.counted(full_shells, |count| format!(
                "Transferred {count} Inventor shell operation(s) with wall thickness, direction where read, removed-face selections, and unequal face thicknesses; corner and intersection controls remain native."
            )));
        losses.extend(InventorLossCode::FeatureShellDefinitionPartial.counted(native_face_shells, |count| format!(
                "Transferred {count} Inventor shell operation(s) with wall thickness and direction where read; unresolved removed-face or override selections and corner and intersection controls remain native."
            )));
        losses.extend(crate::feature::shell::direction_losses(
            projected_operations.values(),
        ));
        losses.extend(crate::feature::shell::extension_losses(
            &feature_inventory.features,
            &projected_operations,
        ));
        losses.extend(unresolved.profile_losses);
        losses.extend(InventorLossCode::FeatureProfileBodyUndecoded.counted(unresolved.profile_bodies, |count| format!("{count} PmDc profile body record(s) did not decode; extrusions whose profiles select them keep their native profile selection.")));
        losses.extend(InventorLossCode::FeatureStateUnresolved.counted(unresolved.feature_states, |count| format!("Transferred {count} Inventor operation(s) with unresolved suppression and dependency state.")));
        losses.extend(InventorLossCode::ParameterScopeUnresolved.counted(unresolved.parameter_scopes, |count| format!("Retained {count} Inventor parameter record(s) whose parameter table has no established owning model.")));
        losses.extend(InventorLossCode::ParameterGraphOpen.counted(unresolved.parameters, |count| format!("The unit or expression graph of {count} Inventor parameter record(s) is not closed: a parameter whose unit resolves transfers with its exact value and no expression text, and the others are retained natively.")));
        losses.extend(InventorLossCode::ParameterExpressionNative.counted(unresolved.value_only_parameters, |count| format!("Transferred {count} Inventor parameter(s) with their exact value and no expression text: the unit record of the root literal has an undefined base-unit type and stays native.")));
        losses.extend(crate::design::layout_assumed_loss(
            &unresolved.layout_assumed_parameters,
        ));
        losses.extend(InventorLossCode::ParameterFormulaValueMismatch.counted(unresolved.formula_mismatches, |count| format!("Transferred {count} Inventor parameter(s) with their stored value as a literal expression: the stored formula does not reproduce the stored value.")));
        losses.extend(crate::design::bounded_expression_loss(
            unresolved.bounded_parameters,
        ));
        if unresolved.display_assumed != (0, 0) {
            let (parameters, literals) = unresolved.display_assumed;
            losses.push(InventorLossCode::ParameterDisplayUnitAssumed.note(format!(
                "Transferred {parameters} Inventor parameter(s) and {literals} expression literal(s) in an assumed display unit: the model-information property set states no unit code for the dimension, a code no rule maps, or a code whose unit is not settled."
            )));
        }
        if unresolved.display_conflicts != (0, 0) {
            let (parameters, _) = unresolved.display_conflicts;
            losses.push(InventorLossCode::ParameterDisplayUnitConflict.note(format!(
                "Transferred {parameters} Inventor parameter(s) in the document's stated display unit against a unit record that states a different display unit."
            )));
        }
        losses.extend(crate::sketch::graph_loss(
            unresolved.sketches,
            unresolved.sketch_entities,
            unresolved.sketch_constraints,
        ));
        losses.extend(InventorLossCode::SketchConstraintMapNative.counted(unresolved.sketch_relation_map_native, |count| format!("Transferred {count} Inventor sketch relation(s) as native relations with their operands: the constraint maps stay native, their locus semantics outside the solved solver hints unresolved.")));
        losses.extend(InventorLossCode::SketchDimensionParameterNative.counted(unresolved.sketch_relation_parameter_native, |count| format!("Transferred {count} Inventor dimension relation(s) as native relations with their operands and no parameter binding: the parameter record stays native with its own loss.")));
        losses.extend(InventorLossCode::SketchConstructionUnresolved.counted(unresolved.sketch_construction, |count| format!("{count} Inventor sketch curve(s) carry entity flags whose construction meaning is unresolved; they project as geometry and stay out of the sketch profile tables.")));
        losses.extend(InventorLossCode::SketchProjectionSourceUnresolved.counted(unresolved.sketch_projection_sources, |count| format!("{count} Inventor projection link(s) name a curve whose source edge does not resolve; the curves project as free geometry.")));
        losses.extend(crate::sketch::carrier_conflict_loss(
            unresolved.sketch_carrier_conflicts,
        ));
        losses.extend(crate::sketch::degenerate_line_loss(
            unresolved.sketch_degenerate_lines,
        ));
        losses.extend(crate::sketch::rounded_line_loss(
            unresolved.sketch_rounded_lines,
        ));
        losses.extend(InventorLossCode::AssemblySketchFaceNative.counted(unresolved.assembly_face_sketches, |count| format!(
                "{count} Inventor assembly sketch(es) sit on a face of a component. Each is stated at its own stored frame, which was not checked against the face. The face and its component are not stated: the face-placement record stays native."
            )));
        losses.extend(InventorLossCode::AssemblySketchFaceUnresolved.counted(unresolved.assembly_face_unresolved, |count| format!(
                "{count} Inventor face-placement record(s) name no transform of a sketch record of their segment. Each stays native, and the sketch that it places is not known."
            )));
        losses.extend(crate::sketch::point_tail::paired_association_loss(
            unresolved.paired_associations,
        ));
        losses.extend(crate::sketch::curve::losses_from_summary(
            &unresolved.native_curve_summary,
            &sketch_inventory.entities,
            (delivered >= DecodeDepth::Design).then_some(&unresolved.stated_sketch_records),
        ));
        losses.extend(crate::sketch::curve::midpoint_loss(
            unresolved.native_midpoints,
        ));
        losses.extend(crate::sketch::curve::member_losses(
            &sketch_inventory,
            &container.rse,
            &unresolved.projected_text_members,
            unresolved.projected_text_count,
        ));
        losses.extend(crate::sketch::polygon_control_vertex_loss(
            &sketch_inventory.constraints,
        ));
        losses.extend(crate::sketch::circle_parameter::loss(
            &sketch_inventory.constraints,
        ));
        losses.extend(crate::sketch::spline::point_relation_loss(
            unresolved.native_spline_points,
        ));
        let kept = property_set_issues
            .len()
            .checked_sub(malformed_property_set_count)
            .ok_or_else(|| {
                CodecError::malformed("Inventor malformed property-set count exceeds issues")
            })?;
        losses.extend(
            InventorLossCode::PropertySetStreamMalformed.counted(kept, |kept| {
                format!("{kept} OLE property-set stream(s) are malformed.")
            }),
        );
        losses.extend(InventorLossCode::PropertySetCodePageAssumed.counted(assumed_property_code_pages, |assumed_property_code_pages| format!(
                "Decoded text in {assumed_property_code_pages} OLE property section(s) as Windows-1252 because the code-page property is absent."
            )));
        losses.extend(omitted_controls.into_iter().map(|name| {
            InventorLossCode::HeaderControlsOmitted.note(format!(
                "The control characters in the document {name} are left out of its source attribute."
            ))
        }));
        if length_unit_conflict || angle_unit_conflict {
            losses.push(
                InventorLossCode::ParameterDisplayUnitConflict.note(
                    "Conflicting _Private Model Information display unit codes were found; kept the first stated code.",
                ),
            );
        }
        losses.extend(
            InventorLossCode::MetadataPropertyUnmapped.counted(dropped_previews, |count| {
                format!("Retained {count} preview property value(s) with an unrecognized image encoding.")
            }),
        );
        losses.extend(
            InventorLossCode::MetadataPropertyUnmapped.counted(metadata.unmapped, |count| {
                format!("Retained {count} property value(s) without neutral metadata mapping.")
            }),
        );
        if !metadata.conflicts.is_empty() {
            let properties: Vec<&str> = metadata.conflicts.iter().copied().collect();
            losses.push(InventorLossCode::MetadataPropertyConflict.note(format!(
                "The records disagree on {}; kept the first stated value.",
                properties.join(", ")
            )));
        }
        match &container.protein {
            ProteinState::Package(_) => {
                for rejection in &protein_rejections {
                    losses.push(
                        GivenUpRecord::new(
                            cadmpeg_ir::ids::Identity::new(rejection.asset_id())?,
                            Cause::Undecoded,
                            format_args!(
                                "a Protein asset record does not decode: {}",
                                rejection.detail()
                            ),
                        )
                        .loss(),
                    );
                }
                if ir.model.appearances.is_empty() && !protein_members_unread {
                    losses.push(
                        InventorLossCode::ProteinAppearanceAbsent
                            .note("The Protein package contains no decoded appearance assets."),
                    );
                }
                if !material_catalog.ambiguous_textures.is_empty() {
                    losses.push(InventorLossCode::ProteinGuidAmbiguous.note(format!(
                        "The Protein catalog contains {} GUID(s) that name different textures; the first texture of each was used.",
                        material_catalog.ambiguous_textures.len()
                    )));
                }
                if !conflicting_physical_materials.is_empty() {
                    losses.push(InventorLossCode::ProteinGuidAmbiguous.note(format!(
                        "The Protein catalog contains {} conflicting physical material GUID(s) ({}); the first reading of each was used.",
                        conflicting_physical_materials.len(),
                        conflicting_physical_materials.join(", ")
                    )));
                }
                for issue in material_density_issues {
                    losses.push(InventorLossCode::MaterialDensityUnitUnrecognized.note(issue));
                }
                for conflict in &protein_definitions.conflicts {
                    losses.push(InventorLossCode::MaterialCatalogConflict.note(conflict.clone()));
                }
                losses.extend(
                    material_catalog
                        .unresolved_texture_messages()
                        .map(|message| InventorLossCode::MaterialTextureUnresolved.note(message)),
                );
                losses.extend(InventorLossCode::AppearanceAlphaRefused.counted(
                    material_catalog.refused_alphas.len(),
                    |count| {
                        format!(
                            "{count} Protein appearance(s) state a base colour alpha outside 0 to 1; the colour is kept opaque."
                        )
                    },
                ));
                if !material_catalog.invalid_transparencies.is_empty() {
                    losses.push(InventorLossCode::MaterialTransparencyInvalid.note(format!(
                        "{} Protein appearance(s) state a transparency outside [0, 1]; their base colors keep the opacity of the color member.",
                        material_catalog.invalid_transparencies.len()
                    )));
                }
                losses.extend(InventorLossCode::MaterialDistanceUnitUntyped.counted(material_catalog.untyped_distances, |count| format!("{count} Protein texture Distance property value(s) retain an untyped unit tag; their textures omit those distances.")));
            }
            ProteinState::Absent | ProteinState::Empty { .. } | ProteinState::Malformed { .. } => {}
        }
        if let Some(cause) = presentation_projection.unresolved_default {
            losses.push(InventorLossCode::AppearanceDefaultUnresolved.note(format!(
                "Could not resolve PmApp document-default appearance assignment: {}.",
                cause.description()
            )));
        }
        losses.extend(InventorLossCode::AppearanceAdditionalStyleNative.counted(
            presentation_projection.additional_style_bindings,
            |count| {
                format!("{count} PmGraphics face binding(s) retain additional style references without neutral channel assignments.")
            },
        ));
        losses.extend(InventorLossCode::AppearanceAlphaRefused.counted(
            presentation_projection.refused_alphas,
            |count| {
                format!("{count} rendering style color(s) state an alpha outside 0 to 1; the color is opaque.")
            },
        ));
        for (cause, count) in &presentation_projection.unresolved_face_overrides {
            losses.push(
                InventorLossCode::AppearanceFaceOverrideUnresolved.note(format!(
                    "Could not resolve {count} PmGraphics face appearance override(s): {}.",
                    cause.description()
                )),
            );
        }
        let kept = ufrx_issue_count
            .checked_sub(ufrx_issue_records.len())
            .ok_or_else(|| {
                CodecError::malformed("Inventor UFRx rejected record count exceeds issues")
            })?;
        losses.extend(InventorLossCode::UfrxTableMalformed.counted(kept, |kept| {
            format!("Skipped {kept} invalid UFRxDoc native record(s).")
        }));
        for (record, detail) in &ufrx_issue_records {
            losses.push(
                GivenUpRecord::new(
                    cadmpeg_ir::ids::Identity::new(record)?,
                    Cause::Undecoded,
                    format_args!("a UFRxDoc native record does not admit: {detail}"),
                )
                .loss(),
            );
        }
        losses.extend(family_member_unlinked_loss(
            crate::native::ufrx::FamilyMembers::of(external_references).unlinked(),
        ));
        let occurrence_table =
            matches!(container.ufrx, UfrxState::Parsed(_)) || !component_instances.is_empty();
        if occurrence_table && matches!(document_kind, DocumentKind::Assembly) {
            let component_references = external_references
                .len()
                .checked_add(database_references.len())
                .ok_or_else(|| {
                    CodecError::malformed("Inventor component reference count overflows")
                })?;
            losses.extend(InventorLossCode::AssemblyComponentExternal.counted(
                component_references,
                |component_references| {
                    format!(
                    "Retained {component_references} unresolved external component reference(s)."
                )
                },
            ));
            losses.extend(nested_visibility_loss(assembly_projection.nested_hidden));
            losses.extend(InventorLossCode::AssemblyVisibilityUnread.counted(
                assembly_inventory.visibility_unread,
                |count| format!("{count} visibility record(s) of a schema-26 design view are not read; no component instance is stated as hidden."),
            ));
            losses.extend(InventorLossCode::AssemblyDesignViewUnmatched.counted(
                assembly_projection.view_unmatched,
                |count| format!("Retained {count} visibility record(s) in native records: the document does not name exactly one stored design-view representation as active, so no occurrence is stated as hidden."),
            ));
            losses.extend(instance_state_loss(assembly_projection.state_unlinked));
            losses.extend(suppression_assumed_loss(
                assembly_projection.suppressed_flagged,
            ));
            losses.extend(occurrence_without_block_loss(assembly_projection.unblocked));
            losses.extend(occurrence_without_reference_loss(
                assembly_projection.unreferenced,
            ));
            losses.extend(occurrence_kind_conflict_loss(
                assembly_projection.kind_conflicts,
            ));
            if let UfrxState::Parsed(document) = &container.ufrx {
                losses.extend(document.occurrence_stop.as_ref().map(occurrence_stop_loss));
                losses.extend(InventorLossCode::AssemblyLodTableUnattributed.counted(document.extended_lod_table_entries, |count| format!("Read {count} extended level-of-detail table entries without neutral state semantics.")));
                losses.extend(occurrence_pattern_losses(
                    OccurrencePatternAgreement::new(
                        ufrx_model_states,
                        ufrx_occurrences,
                        external_references,
                    ),
                    document.section_versions[2],
                ));
                losses.extend(InventorLossCode::AssemblyOccurrencePatternCountAssumed.counted(document.pattern_counts_without_table, |states| format!(
                        "{states} UFRxDoc model state(s) store an occurrence-pattern count that is not zero, but with a pattern table the stream does not read, gives fewer occurrences or external references, or has only patterns that name no occurrence; it is read without one."
                    )));
                if document.lod_table_form_assumed {
                    losses.push(InventorLossCode::AssemblyLodTableFormAssumed.note(
                        "The model-state count of the UFRxDoc stream does not settle the form of its level-of-detail table; a form that fits is assumed.",
                    ));
                }
            }
            let mut kept = assembly_projection
                .unresolved_placements
                .iter()
                .map(|(cause, count)| (*cause, count.get()))
                .collect::<BTreeMap<_, _>>();
            for (_, cause) in &assembly_projection.unbuilt_placements {
                if let Some(count) = kept.get_mut(&cause.unresolved()) {
                    if let Some(left) = count.checked_sub(1) {
                        *count = left;
                    }
                }
            }
            for (cause, count) in kept.into_iter().filter(|(_, count)| *count != 0) {
                losses.push(
                    InventorLossCode::AssemblyPlacementNotTransferred.note(format!(
                        "Could not transfer {count} assembly occurrence placement(s): {}.",
                        cause.description()
                    )),
                );
            }
            let placed = assembly_placements
                .iter()
                .map(|placement| placement.occurrence_id)
                .collect::<std::collections::HashSet<_>>();
            let mut rejected = Vec::new();
            for placement in &assembly_inventory.placements {
                if placed.contains(&placement.occurrence_id) {
                    continue;
                }
                let Some(frame) = rse_record_frame(
                    container,
                    &placement.segment_token,
                    placement.record_ordinal,
                ) else {
                    continue;
                };
                let part = rse_record_part(frame, ArenaClass::Model);
                rejected.push((placement.occurrence_id, part.id()?.into()));
            }
            losses.extend(crate::assembly::unbuilt_losses(
                &assembly_projection.unbuilt_placements,
                &rejected,
            )?);
        }
    }
    let preview_asset_count = ir.model.assets.len();
    let mut source_fidelity = SourceFidelity::for_root(root);
    annotate(&mut annotations, &kernel_annotations, kernel_stream_name)?;
    for appearance in &ir.model.appearances {
        cadmpeg_protein::appearance::mark_mappings_inferred(&mut annotations, appearance)?;
    }
    source_fidelity.annotations = annotations.build();
    if let ActiveCarrierState::Selected(carrier) = &container.rse.active_carrier {
        if carrier_read_no_geometry && !carrier_given_up {
            let data = ctx.retained_copy(
                carrier.bytes.window(),
                "retain Inventor kernel carrier that read no geometry",
            )?;
            let record = UnknownRecord::retained(
                carrier_unknown_id(carrier),
                carrier.carrier_offset,
                data,
                vec![active_carrier.id().to_owned()],
            );
            source_fidelity.retain_unknown_records(
                format!("RSeStorage/B{}:expanded", carrier.segment_token),
                [if empty_kernel_stream {
                    record
                } else {
                    record.with_untyped([cadmpeg_core::decode::ArenaClass::Model])
                }],
            )?;
        }
    }
    retain_records(
        ctx,
        &mut ir,
        &mut source_fidelity,
        "inventor",
        kernel_unknowns,
        &kernel_retained_kinds,
    )?;
    let kernel_unknown_record_count = ir.native_unknowns("inventor")?.len();
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    let appearance_binding_count = ir.model.appearance_bindings.len();
    let transferred_occurrence_count = ir.model.occurrences.len();
    let design_parameter_count = projected
        .as_ref()
        .map_or(0, |projected| projected.parameters.len());
    let coverage_entries = [
        (crate::coverage::RSE_STORAGE_BANDS, storage_bands.len()),
        (crate::coverage::RSE_DATABASES, databases.len()),
        (
            crate::coverage::RSE_REGISTRY_ENTRIES,
            segment_registry.len(),
        ),
        (crate::coverage::RSE_REVISIONS, revisions.len()),
        (crate::coverage::RSE_SEGMENT_PAIRS, segment_pairs.len()),
        (crate::coverage::RSE_SEGMENT_META, segment_meta.len()),
        (crate::coverage::RSE_META_TYPES, meta_types.len()),
        (
            crate::coverage::RSE_SEGMENT_META_ISSUES,
            segment_meta_issues.len(),
        ),
        (crate::coverage::RSE_SEGMENT_BULK, segment_bulk.len()),
        (crate::coverage::RSE_RECORDS, rse_records.len()),
        (
            crate::coverage::RSE_SEGMENT_BULK_ISSUES,
            segment_bulk_issues.len(),
        ),
        (crate::coverage::PROPERTY_SETS, property_sets.len()),
        (crate::coverage::PROPERTIES, properties.len()),
        (crate::coverage::PREVIEW_ASSETS, preview_asset_count),
        (
            crate::coverage::PROTEIN_ENTRIES,
            protein_state.entries().len(),
        ),
        (crate::coverage::PROTEIN_ASSETS, protein_assets.len()),
        (
            crate::coverage::PROTEIN_REJECTIONS,
            protein_rejections.len(),
        ),
        (
            crate::coverage::PROTEIN_APPEARANCES,
            protein_appearance_count,
        ),
        (
            crate::coverage::APPEARANCE_BINDINGS_TRANSFERRED,
            appearance_binding_count,
        ),
        (
            crate::coverage::PM_APP_DEFAULT_STYLES,
            pm_app_default_styles.len(),
        ),
        (
            crate::coverage::PM_APP_RENDERING_STYLES,
            pm_app_rendering_styles.len(),
        ),
        (crate::coverage::PM_GRAPHICS_FACES, pm_graphics_faces.len()),
        (
            crate::coverage::PM_GRAPHICS_STYLE_COLLECTIONS,
            pm_graphics_style_collections.len(),
        ),
        (
            crate::coverage::PM_GRAPHICS_PRIMARY_COLOR_STYLES,
            pm_graphics_primary_color_styles.len(),
        ),
        (
            crate::coverage::FACE_COLOR_APPEARANCES,
            face_color_appearance_count,
        ),
        (
            crate::coverage::PRESENTATION_RECORD_ISSUES,
            presentation_inventory.issues.len(),
        ),
        (
            crate::coverage::PM_DC_PARAMETERS,
            design_inventory.parameters.len(),
        ),
        (
            crate::coverage::PM_DC_EXPRESSIONS,
            design_inventory.expressions.len(),
        ),
        (crate::coverage::PM_DC_UNITS, design_inventory.units.len()),
        (
            crate::coverage::PM_DC_PARAMETER_TABLES,
            design_inventory.parameter_tables.len(),
        ),
        (
            crate::coverage::PM_DC_MODEL_ROOTS,
            design_inventory.model_roots.len(),
        ),
        (
            crate::coverage::DESIGN_PARAMETERS_TRANSFERRED,
            design_parameter_count,
        ),
        (
            crate::coverage::DESIGN_RECORD_ISSUES,
            design_inventory.issues.len(),
        ),
        (
            crate::coverage::PM_DC_SKETCHES,
            sketch_inventory.sketches.len(),
        ),
        (
            crate::coverage::PM_DC_SKETCH_BLOCK_DEFINITIONS,
            sketch_inventory.block_definitions.len(),
        ),
        (
            crate::coverage::PM_DC_SPATIAL_SKETCHES,
            spatial_inventory.records.len(),
        ),
        (
            crate::coverage::PM_DC_SPATIAL_SKETCH_ARCS,
            spatial_inventory.arcs.len(),
        ),
        (
            crate::coverage::PM_DC_SPATIAL_SKETCH_CONSTRAINTS,
            spatial_inventory.constraints.len(),
        ),
        (
            crate::coverage::PM_DC_SPATIAL_SKETCH_SPLINES,
            spatial_inventory.splines.len(),
        ),
        (
            crate::coverage::PM_DC_SPATIAL_SKETCH_ROUTES,
            spatial_inventory.routes.len(),
        ),
        (
            crate::coverage::PM_DC_SPATIAL_SKETCH_ELLIPSE_ARCS,
            spatial_inventory.ellipse_arcs.len(),
        ),
        (
            crate::coverage::PM_DC_SPATIAL_SKETCH_COPIED_CURVES,
            spatial_inventory.copied_curves.len(),
        ),
        (
            crate::coverage::PM_DC_SKETCH_ENTITIES,
            sketch_inventory.entities.len(),
        ),
        (
            crate::coverage::PM_DC_TRANSFORMS,
            sketch_inventory.transforms.len(),
        ),
        (
            crate::coverage::PM_DC_DIRECTIONS,
            sketch_inventory.directions.len(),
        ),
        (
            crate::coverage::PM_DC_SKETCH_CONSTRAINTS,
            sketch_inventory.constraints.len(),
        ),
        (
            crate::coverage::SKETCH_RECORD_ISSUES,
            sketch_inventory.issues.len(),
        ),
        (
            crate::coverage::PM_DC_FEATURES,
            feature_inventory.features.len(),
        ),
        (
            crate::coverage::PM_DC_PATTERN_FEATURES,
            feature_inventory.pattern_features.len(),
        ),
        (
            crate::coverage::PM_DC_FEATURE_TERMINATORS,
            feature_inventory.terminators.len(),
        ),
        (
            crate::coverage::PM_DC_FEATURE_PROPERTIES,
            feature_inventory.properties.len(),
        ),
        (
            crate::coverage::PM_DC_FEATURE_LABELS,
            feature_inventory.labels.len(),
        ),
        (
            crate::coverage::PM_DC_ENTITY_STYLE_LINKS,
            feature_inventory.entity_style_links.len(),
        ),
        (
            crate::coverage::FEATURE_RECORD_ISSUES,
            feature_inventory.issues.len(),
        ),
        (
            crate::coverage::EXTERNAL_REFERENCES,
            external_references.len(),
        ),
        (
            crate::coverage::EMBEDDED_REFERENCES,
            embedded_references.len(),
        ),
        (crate::coverage::UFRX_MODEL_STATES, ufrx_model_states.len()),
        (crate::coverage::UFRX_OCCURRENCES, ufrx_occurrences.len()),
        (
            crate::coverage::ASSEMBLY_OCCURRENCES,
            assembly_occurrences.len(),
        ),
        (
            crate::coverage::ASSEMBLY_PLACEMENTS,
            assembly_placements.len(),
        ),
        (
            crate::coverage::ASSEMBLY_OCCURRENCES_TRANSFERRED,
            transferred_occurrence_count,
        ),
        (
            crate::coverage::ASSEMBLY_RECORD_ISSUES,
            assembly_inventory.issues.len(),
        ),
        (
            crate::coverage::ACTIVE_KERNEL_CARRIERS,
            usize::from(matches!(
                &container.rse.active_carrier,
                ActiveCarrierState::Selected(_)
            )),
        ),
        (
            crate::coverage::KERNEL_UNKNOWN_SURFACE_FACES,
            kernel_stats
                .unknown_surface_faces()
                .checked_add(
                    changed_solid_stats
                        .as_ref()
                        .map_or(0, cadmpeg_asm::brep::stats::Stats::unknown_surface_faces),
                )
                .ok_or_else(|| {
                    CodecError::malformed("Inventor unknown surface face count overflows")
                })?,
        ),
    ];
    let sheet_metal_coverage = [
        (
            crate::coverage::PM_DC_SHEET_METAL_STYLES,
            feature_inventory.sheet_metal_styles.len(),
        ),
        (
            crate::coverage::PM_DC_SHEET_METAL_FLANGES,
            feature_inventory.sheet_metal_flanges.len(),
        ),
        (
            crate::coverage::PM_DC_SHEET_METAL_FACES,
            feature_inventory.sheet_metal_faces.len(),
        ),
    ];
    let mut coverage: cadmpeg_ir::report::decode::Coverage = coverage_entries
        .into_iter()
        .chain(
            sheet_metal_coverage
                .into_iter()
                .filter(|(_, count)| *count != 0),
        )
        .collect();
    if ctx.container_only() {
        ir.geometry = Topology::default();
        ir.model = Model::default();
    }
    if let Some(root) =
        ir.state_root_definition(ctx, root_product_id(), ExternalDocument::default())?
    {
        if root.kind.is_none() {
            root.kind = match document_kind {
                DocumentKind::Part => Some(ProductDefinitionKind::Part),
                DocumentKind::Assembly => Some(ProductDefinitionKind::Assembly),
                _ => None,
            };
        }
        if matches!(
            document_kind,
            DocumentKind::Drawing | DocumentKind::Presentation
        ) {
            if root.title.is_none() {
                root.title.clone_from(&metadata.title);
            }
            if root.description.is_none() {
                root.description.clone_from(&metadata.description);
            }
            if root.part_number.is_none() {
                root.part_number.clone_from(&metadata.part_number);
            }
        }
    }
    if document_kind == DocumentKind::Part && ctx.depth() >= DecodeDepth::Design {
        let reads = match projected.as_ref() {
            Some(projected) => crate::design_v11::Reads {
                parameters: projected.parameters.as_slice(),
                sketches: &projected.sketches.reads,
                nodes: Nodes {
                    nodes,
                    operations: &projected_operations,
                },
            },
            None => crate::design_v11::Reads::EMPTY,
        };
        project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("inventor"),
            &mut ir,
            &mut losses,
            |ir, losses| {
                crate::design_v11::project(
                    ctx,
                    ir,
                    crate::design_v11::Inventories {
                        features: &feature_inventory,
                        spatial: &spatial_inventory,
                    },
                    crate::design_v11::ParameterRecords {
                        parameters: &design_inventory.parameters,
                        tables: &design_inventory.parameter_tables,
                    },
                    reads,
                    &projected_selection_reads,
                    losses,
                )?;
                if let Some(projected) = &projected {
                    crate::design_v11::feature_options::project(
                        ctx,
                        ir,
                        &projected.feature_options,
                        losses,
                    )?;
                }
                crate::design_v11::feature_options::project(ctx, ir, &stored_options, losses)?;
                crate::design_v11::step_effects::project(ctx, ir, &step_effects)?;
                crate::design_v11::evaluations::project(
                    ctx,
                    token,
                    ir,
                    crate::design_v11::evaluations::Evidence {
                        active: if active_geometry {
                            history_read.active_state()
                        } else {
                            None
                        },
                        bodies: &held_bodies,
                        features: &feature_history_states,
                        states: &decoded_states,
                    },
                    &source_fidelity,
                    &mut state_unknowns,
                    losses,
                )?;
                crate::design_v11::body_producers::project(ir, &results)?;
                crate::design_v11::outputs::project(ir, &results, &joined);
                crate::design_v11::omissions::charge(
                    (&ctx.policy().limits, token),
                    ir,
                    reads,
                    (&results, &joined),
                    &held_bodies,
                    crate::design_v11::omissions::ResultKeys {
                        history: &feature_history_states,
                        body_keys: &body_keys,
                        sole_part_key: sole_part_key(
                            &container.rse.active_carrier,
                            &feature_inventory,
                        ),
                    },
                    losses,
                );
                Ok(())
            },
        )?;
    }
    let state_unknown_record_count = state_unknowns.len();
    retain_history_unknowns(
        ctx,
        &mut ir,
        &mut source_fidelity,
        &decoded_states,
        state_unknowns,
    )?;
    coverage.record(
        crate::coverage::KERNEL_UNKNOWN_RECORDS,
        kernel_unknown_record_count
            .checked_add(state_unknown_record_count)
            .ok_or_else(|| CodecError::malformed("Inventor unknown record count overflows"))?,
    );
    let mut body = {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            delivered,
            geometry_transferred,
        ));
        body.coverage = coverage;
        body.losses = losses;
        body
    };
    if document_kind == DocumentKind::Assembly {
        crate::design_v11::assembly::project(
            ctx,
            &mut ir,
            &mut body,
            &assembly_projection.grounded,
        )?;
        if ctx.depth() >= DecodeDepth::Design {
            if let Some(projected) = &projected {
                project_layer(
                    ctx,
                    &cadmpeg_ir::codec_id!("inventor"),
                    &mut ir,
                    &mut body.losses,
                    |ir, losses| {
                        let records = crate::design_v11::ParameterRecords {
                            parameters: &design_inventory.parameters,
                            tables: &design_inventory.parameter_tables,
                        };
                        let reads = crate::design_v11::Reads {
                            parameters: &projected.parameters,
                            sketches: &projected.sketches.reads,
                            nodes: Nodes {
                                nodes: &history_nodes,
                                operations: &projected_operations,
                            },
                        };
                        if !crate::design_v11::assembly::stateless_history(
                            ctx,
                            token,
                            ir,
                            reads,
                            records,
                            (&results, &joined),
                            losses,
                        )? {
                            crate::design_v11::assembly::parameters(
                                ctx,
                                ir,
                                &projected.parameters,
                                records,
                                losses,
                            )?;
                        }
                        Ok(())
                    },
                )?;
            }
            project_layer(
                ctx,
                &cadmpeg_ir::codec_id!("inventor"),
                &mut ir,
                &mut body.losses,
                |ir, losses| {
                    crate::design_v11::assembly::constraints::project(
                        ctx,
                        ir,
                        &constraint_nodes,
                        losses,
                    )
                },
            )?;
            let joins = crate::assembly::features::joins(ctx, &container.rse, &assembly_design);
            let feature_counts = project_layer(
                ctx,
                &cadmpeg_ir::codec_id!("inventor"),
                &mut ir,
                &mut body.losses,
                |ir, losses| {
                    crate::design_v11::assembly::features::project(ctx, ir, &joins, losses)
                },
            )?
            .unwrap_or_default();
            feature_counts.record(&mut body.coverage);
        } else if !constraint_nodes.is_empty() {
            body.source_holds(ArenaClass::Design);
        }
    }
    if document_kind != DocumentKind::Part && ctx.depth() >= DecodeDepth::Design {
        let reads = match &projected {
            Some(projected) => crate::design_v11::Reads {
                parameters: &projected.parameters,
                sketches: &projected.sketches.reads,
                nodes: Nodes {
                    nodes: &history_nodes,
                    operations: &projected_operations,
                },
            },
            None => crate::design_v11::Reads::EMPTY,
        };
        crate::design_v11::omissions::charge_unprojected(
            &ir,
            reads,
            &spatial_inventory.records,
            &mut body.losses,
        );
    }
    body.coverage.record(
        crate::coverage::DESIGN_UNPRODUCED_BODIES,
        crate::design_v11::unproduced_bodies(&ir),
    );
    for (key, count) in [
        (
            crate::coverage::FEATURES_TRANSFERRED,
            ir.design.features.len(),
        ),
        (
            crate::coverage::SKETCHES_TRANSFERRED,
            ir.design.sketches.len(),
        ),
        (
            crate::coverage::SKETCH_ENTITIES_TRANSFERRED,
            ir.design.sketch_entities.len(),
        ),
        (
            crate::coverage::SKETCH_CONSTRAINTS_TRANSFERRED,
            ir.design.sketch_constraints.len(),
        ),
    ] {
        body.coverage.record(key, count);
    }
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn sole_part_key(
    carrier: &ActiveCarrierState<'_>,
    inventory: &crate::feature::FeatureInventory,
) -> Option<u64> {
    let ActiveCarrierState::Selected(carrier) = carrier else {
        return None;
    };
    let mut keys =
        crate::feature::step_effects::part_solid_keys(&inventory.kernel_entity_links, carrier)
            .into_iter();
    match (keys.next(), keys.next()) {
        (Some(key), None) => u64::try_from(key).ok(),
        _ => None,
    }
}

fn record_ordinal(ordinal: usize, what: &'static str) -> Result<u32, CodecError> {
    u32::try_from(ordinal)
        .map_err(|_| CodecError::malformed(format_args!("{what} {ordinal} exceeds u32")))
}

#[derive(Debug, Default)]
struct UnresolvedDesign {
    parameters: usize,
    parameter_scopes: usize,
    bounded_parameters: usize,
    value_only_parameters: usize,
    layout_assumed_parameters: std::collections::BTreeMap<[u8; 16], usize>,
    formula_mismatches: usize,
    display_assumed: (usize, usize),
    display_conflicts: (usize, usize),
    sketches: usize,
    sketch_entities: usize,
    sketch_constraints: usize,
    sketch_relation_map_native: usize,
    sketch_relation_parameter_native: usize,
    features: usize,
    feature_states: usize,
    profile_bodies: usize,
    profile_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    sketch_construction: usize,
    sketch_projection_sources: usize,
    sketch_carrier_conflicts: usize,
    sketch_degenerate_lines: usize,
    sketch_rounded_lines: usize,
    /// Assembly sketches a face-placement record names. The face stays native
    /// (AS-05).
    assembly_face_sketches: usize,
    /// Face-placement records that name no transform of a sketch record.
    assembly_face_unresolved: usize,
    paired_associations: usize,
    native_spline_points: usize,
    native_midpoints: usize,
    stated_sketch_records: std::collections::HashSet<String>,
    native_curve_summary: crate::sketch::curve::NativeCurveSummary,
    projected_text_members: Vec<(String, u32)>,
    projected_text_count: usize,
    extrusion_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    revolve_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    edge_treatment_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    loft_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    refused_loft_sweeps: std::collections::HashSet<String>,
    whole_edge_joints: std::collections::HashSet<cadmpeg_ir::design::ids::FeatureId>,
    split_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    operand_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    plate_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    mirror_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

struct ProjectedDesign {
    unresolved: UnresolvedDesign,
    parameters: Vec<crate::design::ReadParameter>,
    sketches: crate::sketch::SketchProjection,
    operations: crate::feature::operation::Operations,
    selection_reads: BTreeMap<String, crate::feature::loft_sweep::ResolvedSelection>,
    nodes: Vec<crate::feature::node::Node>,
    results: Vec<crate::feature::result::FeatureResult>,
    feature_options:
        BTreeMap<cadmpeg_ir::design::ids::FeatureId, cadmpeg_ir::design::options::NativeOptions>,
}

struct SketchInventories<'a> {
    sketch: &'a crate::sketch::SketchInventory,
    spatial: &'a crate::sketch::spatial::Inventory,
}

struct DesignInventories<'a> {
    design: &'a crate::design::DesignInventory,
    assembly: &'a crate::assembly::AssemblyDesignRecords,
}

fn project_design(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    rse: &crate::rse::RseInventory<'_>,
    designs: &DesignInventories<'_>,
    sketches: &SketchInventories<'_>,
    feature: &crate::feature::FeatureInventory,
    result_states: Option<&dyn crate::feature::history_views::ResultStates>,
) -> Result<ProjectedDesign, CodecError> {
    let design = designs.design;
    let sketch = sketches.sketch;
    let spatial = sketches.spatial;
    let mut admitted_entities = 0_u64;
    let mut scopes =
        crate::design::parameter_scopes(design, &designs.assembly.roots, &designs.assembly.tables)?;
    crate::design::scope::resolve_annotation_layout_scopes(
        rse,
        &design.parameter_tables,
        &mut scopes,
    );
    let parameters = crate::design::project_parameters(
        ctx,
        design,
        &scopes,
        &design.display_units,
        &ir.tolerances,
        &mut admitted_entities,
    )?;
    let mut sketches = crate::sketch::project(ctx, sketch, &parameters.reads)?;
    crate::sketch::block::attach_folders(&mut sketches, sketch, &feature.labels);
    let face_placed =
        crate::sketch::face_placed(&sketches.reads, sketch, &designs.assembly.face_placements);
    let profile_bodies = crate::feature::profile::decode_profile_bodies(ctx, rse)?;
    let features = crate::feature::project(
        ctx,
        feature,
        design,
        sketch,
        spatial,
        &parameters.reads,
        &crate::feature::ProjectedSketches {
            sketches: &sketches.reads.sketches,
            entities: &sketches.reads.entities,
            open_sketches: &sketches.reads.partial_sketches,
            open_entities: &sketches.reads.open_entities,
            profile_bodies: &profile_bodies.bodies,
            result_model: Some(ir),
            result_states,
        },
    )?;
    let first_model_ordinal = features
        .nodes
        .iter()
        .map(|node| node.ordinal)
        .max()
        .map_or(Some(0), |ordinal| ordinal.checked_add(1))
        .ok_or_else(|| CodecError::malformed("Inventor feature ordinal overflows"))?;
    let model_nodes = crate::feature::node::project_model_nodes(
        ctx,
        &design.model_roots,
        &design.brep_segments,
        first_model_ordinal,
    )?;
    let mut nodes = features.nodes;
    nodes.extend(model_nodes);
    Ok(ProjectedDesign {
        unresolved: UnresolvedDesign {
            parameters: parameters.unresolved,
            parameter_scopes: parameters.unresolved_scopes,
            bounded_parameters: parameters.bounded,
            value_only_parameters: parameters.value_only,
            layout_assumed_parameters: parameters.layout_assumed,
            formula_mismatches: parameters.formula_mismatches,
            display_assumed: parameters.display_assumed,
            display_conflicts: parameters.display_conflicts,
            sketches: sketches.unresolved_sketches,
            sketch_entities: sketches.unresolved_entities,
            sketch_constraints: sketches.unresolved_constraints,
            sketch_relation_map_native: sketches.relation_map_native,
            sketch_relation_parameter_native: sketches.relation_parameter_native,
            features: features.unresolved_features,
            feature_states: features.unresolved_states,
            profile_bodies: profile_bodies.undecoded,
            profile_losses: profile_bodies.bounded,
            sketch_construction: sketches.unresolved_construction,
            sketch_projection_sources: sketches.unresolved_projection_sources,
            sketch_carrier_conflicts: sketches.native_carrier_conflicts,
            sketch_degenerate_lines: sketches.native_degenerate_lines,
            sketch_rounded_lines: sketches.native_rounded_lines,
            assembly_face_sketches: face_placed.sketches,
            assembly_face_unresolved: face_placed.unresolved,
            paired_associations: sketches.unprojected_paired,
            native_spline_points: sketches.native_spline_points,
            native_midpoints: sketches.native_midpoints,
            stated_sketch_records: std::mem::take(&mut sketches.stated_records),
            native_curve_summary: std::mem::take(&mut sketches.native_curve_summary),
            projected_text_members: sketches.reads.projected_text_members.clone(),
            projected_text_count: sketches.reads.texts.len(),
            extrusion_losses: features.extrusion_losses,
            revolve_losses: features.revolve_losses,
            edge_treatment_losses: features.edge_treatment_losses,
            loft_losses: features.loft_losses,
            refused_loft_sweeps: features.refused_loft_sweeps,
            whole_edge_joints: features.whole_edge_joints,
            split_losses: features.split_losses,
            operand_losses: features.operand_losses,
            plate_losses: features.plate_losses,
            mirror_losses: features.mirror_losses,
        },
        parameters: parameters.reads,
        sketches,
        operations: features.operations,
        selection_reads: features.selection_reads,
        nodes,
        results: features.results,
        feature_options: features.feature_options,
    })
}

fn root_product_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "document", "product"),
        cadmpeg_ir::identity_key!("root"),
    )
}

fn project_root_product(
    ctx: &DecodeContext<'_>,
    document_kind: &DocumentKind,
    metadata: &MetadataProjection,
    entity_count: usize,
    admitted_entities: &mut u64,
) -> Result<ProductDefinition, CodecError> {
    let next_entities = cadmpeg_core::decode::u64_from_index(entity_count)
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("Inventor entity count overflows"))?;
    ctx.admit_entities(
        next_entities,
        admitted_entities,
        "admit Inventor root product",
    )?;
    let mut definition = ProductDefinition::root(root_product_id(), ExternalDocument::default());
    definition.kind = Some(if *document_kind == DocumentKind::Assembly {
        ProductDefinitionKind::Assembly
    } else {
        ProductDefinitionKind::Part
    });
    definition.title.clone_from(&metadata.title);
    definition.description.clone_from(&metadata.description);
    definition.part_number.clone_from(&metadata.part_number);
    if let Some(category) = &metadata.category {
        definition.bom_properties.insert(
            cadmpeg_core::nonblank_literal!("Category"),
            category.clone(),
        );
    }
    Ok(definition)
}

fn project_document_properties(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    document_kind: &DocumentKind,
    metadata: &mut MetadataProjection,
    admitted_entities: &mut u64,
) -> Result<(), CodecError> {
    let target = if matches!(document_kind, DocumentKind::Part | DocumentKind::Assembly) {
        let entity_count = ir.entity_count();
        ir.model.product_definitions.push(project_root_product(
            ctx,
            document_kind,
            metadata,
            entity_count,
            admitted_entities,
        )?);
        AttributeTarget::ProductDefinition(root_product_id())
    } else {
        metadata.unmapped = metadata
            .unmapped
            .checked_add(usize::from(metadata.category.is_some()))
            .ok_or_else(|| CodecError::malformed("Inventor unmapped property count overflows"))?;
        AttributeTarget::Document
    };
    let named = std::mem::take(&mut metadata.named);
    let total_entities = cadmpeg_core::decode::u64_from_index(ir.entity_count())
        .checked_add(cadmpeg_core::decode::u64_from_index(named.len()))
        .ok_or_else(|| CodecError::malformed("Inventor entity count overflows"))?;
    ctx.admit_entities(
        total_entities,
        admitted_entities,
        "admit Inventor document properties",
    )?;
    ir.model
        .attributes
        .extend(named.into_iter().map(|property| SourceAttribute {
            values: vec![Some(property.value)],
            ..SourceAttribute::new(
                AttributeId::compose(
                    &cadmpeg_ir::identity_namespace!("inventor", "property", "attribute"),
                    property.key,
                ),
                target.clone().into(),
                property.name,
            )
        }));
    Ok(())
}

fn give_up_issue_records<'a>(
    ctx: &DecodeContext<'_>,
    container: &InventorContainer<'_>,
    issues: impl IntoIterator<Item = &'a RecordIssue>,
    (family, holds): (&str, ArenaClass),
    (named, parts): (
        &mut std::collections::BTreeSet<(String, u32)>,
        &mut Vec<GivenUpPart>,
    ),
) -> Result<(), CodecError> {
    for issue in issues {
        let token = issue.segment_token.as_str();
        if !named.insert((token.to_owned(), issue.record_ordinal)) {
            continue;
        }
        let Some(frame) = rse_record_frame(container, token, issue.record_ordinal) else {
            continue;
        };
        let part = rse_record_part(frame, holds);
        parts.push(ctx.give_up_part(
            part,
            Cause::Undecoded,
            CodecError::malformed(format_args!(
                "a typed {family} record does not parse: {}",
                issue.detail
            )),
        )?);
    }
    Ok(())
}

fn give_up_annotation_records(
    ctx: &DecodeContext<'_>,
    container: &InventorContainer<'_>,
    (malformed, needs): (
        &[crate::annotation::Malformed],
        &[crate::annotation::NeedsParameter],
    ),
    (named, parts): (
        &mut std::collections::BTreeSet<(String, u32)>,
        &mut Vec<GivenUpPart>,
    ),
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for record in malformed {
        let token = record.segment_token.as_str();
        let Some(frame) = rse_record_frame(container, token, record.record_ordinal) else {
            continue;
        };
        let part = rse_record_part(frame, ArenaClass::Model);
        if let Some(annotation) = &record.annotation {
            losses.push(dropped_with(annotation, part.id()?));
        }
        if named.insert((token.to_owned(), record.record_ordinal)) {
            parts.push(ctx.give_up_part(
                part,
                Cause::Undecoded,
                CodecError::malformed(format_args!(
                    "an annotation record is outside the established grammar: {}",
                    record.detail
                )),
            )?);
        }
    }
    for need in needs {
        let Some(frame) = rse_record_frame(container, need.segment_token.as_str(), need.parameter)
        else {
            continue;
        };
        let part = rse_record_part(frame, ArenaClass::Design);
        losses.push(dropped_with(&need.annotation, part.id()?));
    }
    Ok(())
}

fn rse_record_part<'s>(
    (key, frame): (
        &'s cadmpeg_ir::ids::IdentityKey,
        &'s crate::records::RseRecordFrame<'_>,
    ),
    holds: ArenaClass,
) -> Part<'s> {
    crate::rse::bulk_record_part(
        "rse-record",
        (key, frame.ordinal),
        frame.payload_offset,
        frame.stored().window(),
        holds,
    )
}

fn rse_record_frame<'s, 'a>(
    container: &'s InventorContainer<'a>,
    token: &str,
    ordinal: u32,
) -> Option<(
    &'s cadmpeg_ir::ids::IdentityKey,
    &'s crate::records::RseRecordFrame<'a>,
)> {
    let segment = container
        .rse
        .segments
        .iter()
        .find(|segment| segment.pair.token.as_str() == token)?;
    let table = segment.record_table()?;
    let frame = table
        .records
        .iter()
        .chain(&table.unread)
        .find(|record| record.ordinal == ordinal)?;
    Some((segment.pair.token.key(), frame))
}

fn carrier_part<'a>(carrier: &crate::kernel::ActiveCarrier<'a>) -> (Part<'a>, (String, u32)) {
    let part = crate::rse::bulk_record_part(
        "kernel-carrier",
        (&carrier.segment_token, carrier.record_ordinal),
        carrier.carrier_offset,
        carrier.bytes.window(),
        ArenaClass::Model,
    );
    (
        part,
        (
            carrier.segment_token.as_str().to_owned(),
            carrier.record_ordinal,
        ),
    )
}

fn carrier_unknown_id(carrier: &crate::kernel::ActiveCarrier<'_>) -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "kernel", "carrier"),
        carrier.segment_token.clone().dash(carrier.record_ordinal),
    )
}

pub(crate) fn state_sheets(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    states: &mut BTreeMap<u32, crate::feature::history_bodies::StateRecords>,
    losses: &mut Vec<LossNote>,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    let mut stated = Vec::new();
    sheets_of_current(ctx, ir, &mut stated, annotations)?;
    for state in states.values_mut() {
        std::mem::swap(&mut ir.geometry, &mut state.geometry);
        let mut found = Vec::new();
        // Historical state deltas carry no qualified annotation keys.
        let mut state_annotations = AnnotationBuilder::new();
        let outcome = sheets_of_current(ctx, ir, &mut found, &mut state_annotations);
        std::mem::swap(&mut ir.geometry, &mut state.geometry);
        outcome?;
        found.retain(|loss| !stated.contains(loss));
        stated.append(&mut found);
    }
    losses.append(&mut stated);
    Ok(())
}

fn sheets_of_current(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    state_spindle_sheets(
        ctx,
        ir,
        losses,
        annotations,
        |surface, _| {
            ProceduralSurfaceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "brep", "torus-sheet"),
                surface.key(),
            )
        },
        |message| InventorLossCode::SurfaceTorusSheetUnresolved.note(message),
        |message| InventorLossCode::SurfaceTorusSheetAssumed.note(message),
    )
}

/// A binding colours a face by its identity, so a state holds such a face as
/// the current geometry does, without a colour of its own. A face that only a
/// state holds has no current record to show, and holds the colour itself.
pub(crate) fn colour_state_faces(
    current: &[cadmpeg_ir::topology::Face],
    states: &mut BTreeMap<u32, crate::feature::history_bodies::StateRecords>,
    colours: &HashMap<cadmpeg_ir::ids::FaceId, cadmpeg_ir::topology::Color>,
) {
    let current = current.iter().map(|face| &face.id).collect::<HashSet<_>>();
    let faces = states
        .values_mut()
        .flat_map(|state| state.geometry.faces.iter_mut())
        .filter(|face| !current.contains(&face.id));
    for face in faces {
        if face.color.is_none() {
            face.color = colours.get(&face.id).copied();
        }
    }
}

pub(crate) fn retain_history_unknowns(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    decoded_states: &BTreeMap<u32, crate::feature::history_bodies::StateRecords>,
    state_unknowns: Vec<(u32, UnknownRecord)>,
) -> Result<(), CodecError> {
    if state_unknowns.is_empty() {
        return Ok(());
    }
    let mut located = HashMap::<(u32, &str), Vec<_>>::new();
    for (&ordinal, state) in decoded_states {
        for record in &state.provenance {
            located
                .entry((ordinal, record.id.as_str()))
                .or_default()
                .push(record);
        }
    }
    let mut provenance = AnnotationBuilder::new();
    annotate(
        &mut provenance,
        state_unknowns
            .iter()
            .filter_map(|(ordinal, record)| located.get(&(*ordinal, record.id().as_str())))
            .flatten()
            .copied(),
        kernel_stream_name,
    )?;
    source_fidelity
        .annotations
        .provenance
        .extend(provenance.build().provenance);
    let mut retained_kinds = BTreeMap::new();
    for (ordinal, record) in &state_unknowns {
        if let Some(kind) = decoded_states
            .get(ordinal)
            .and_then(|state| state.retained_kinds.get(record.id()))
            .copied()
        {
            retained_kinds.insert(record.id().clone(), kind);
        }
    }
    let records = state_unknowns
        .into_iter()
        .map(|(_, record)| record)
        .collect();
    retain_records(
        ctx,
        ir,
        source_fidelity,
        "inventor",
        records,
        &retained_kinds,
    )
}

fn kernel_stream_name(stream: &str) -> cadmpeg_ir::StreamName {
    cadmpeg_ir::stream_name!("inventor:").with_suffix(stream)
}

fn project_property_set_issue(
    directory_id: u32,
    path: &str,
    detail: &str,
) -> PropertySetIssueRecord {
    PropertySetIssueRecord {
        id: format!("inventor:property:set-issue#{directory_id}"),
        path: path.to_owned(),
        directory_id,
        detail: detail.to_owned(),
    }
}

fn project_preview_asset(
    ctx: &DecodeContext<'_>,
    admitted_entities: &mut u64,
    ordinal: usize,
    native_id: &str,
    bytes: &[u8],
    media_type: &str,
) -> Result<Asset, CodecError> {
    let next_admitted = admitted_entities
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("Inventor admitted entity count overflows"))?;
    ctx.admit_entities(
        next_admitted,
        admitted_entities,
        "admit Inventor preview asset entity",
    )?;
    let mut asset = Asset::embed(
        ctx,
        "retain Inventor preview asset",
        AssetId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "document", "asset"),
            cadmpeg_ir::identity_key!("preview-").then(ordinal),
        ),
        Some("document preview"),
        Some(media_type),
        bytes,
    )?
    .ok_or_else(|| CodecError::malformed("asset data must not be empty"))?;
    asset.native_ref = native_record_id(native_id.to_owned());
    Ok(asset)
}

fn project_protein_state(
    ctx: &DecodeContext<'_>,
    state: &ProteinState<'_>,
) -> Result<ProteinRecord, CodecError> {
    admit_native_items(ctx, 1)?;
    let id = "inventor:protein:state#root".to_owned();
    Ok(match state {
        ProteinState::Absent => ProteinRecord::Absent { id },
        ProteinState::Empty { stream } => ProteinRecord::Empty {
            id,
            directory_id: stream.directory_id(),
        },
        ProteinState::Malformed { stream, detail } => ProteinRecord::Malformed {
            id,
            directory_id: stream.directory_id(),
            detail: detail.to_owned(),
        },
        ProteinState::Package(package) => {
            let entries = package
                .archive
                .entries()
                .iter()
                .enumerate()
                .map(|(ordinal, entry)| -> Result<_, CodecError> {
                    admit_native_items(ctx, 1)?;
                    Ok(ProteinEntryRecord {
                        id: crate::protein::entry_id(ordinal),
                        ordinal: record_ordinal(ordinal, "Inventor Protein entry ordinal")?,
                        name: entry.name.clone(),
                        compression: entry.compression,
                        crc32: entry.crc32,
                        compressed_size: entry.compressed_size,
                        uncompressed_size: entry.uncompressed_size,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            ProteinRecord::Package {
                id,
                directory_id: package.stream.directory_id(),
                declared_len: package.declared_len,
                entries,
            }
        }
    })
}

struct ProteinNativeRecords {
    assets: Vec<ProteinAssetRecord>,
    rejections: Vec<ProteinRejectionRecord>,
    rejected: Rejections,
}

fn project_protein_records(
    ctx: &DecodeContext<'_>,
    instances: Vec<crate::protein::ProteinInstanceRecords>,
) -> Result<ProteinNativeRecords, CodecError> {
    let mut assets = Vec::new();
    let mut rejections = Vec::new();
    let mut rejected = Rejections::default();
    for instance in instances {
        if instance.records.is_empty() && instance.rejected.is_empty() {
            continue;
        }
        let entry_digest = sha256_hex(instance.entry_name.as_bytes());
        for asset in instance.records {
            let id = crate::native::protein::asset_id(&instance.entry_name, asset.ordinal);
            let entry_name = instance.entry_name.clone();
            let wire = ProteinAssetRecordWire {
                id,
                entry_name,
                ordinal: asset.ordinal,
                asset,
            };
            if let Some(record) = admit_protein_asset(ctx, wire, &mut rejected)? {
                assets.push(record);
            }
        }
        for rejection in instance.rejected {
            let id = format!(
                "inventor:protein:rejection#{}-{}",
                entry_digest, rejection.ordinal
            );
            let entry_name = instance.entry_name.clone();
            let wire = ProteinRejectionRecordWire {
                id,
                entry_name,
                ordinal: rejection.ordinal,
                detail: rejection.detail,
            };
            if let Some(record) = admit_protein_rejection(ctx, wire, &mut rejected)? {
                rejections.push(record);
            }
        }
    }
    Ok(ProteinNativeRecords {
        assets,
        rejections,
        rejected,
    })
}

pub(crate) fn nested_visibility_loss(nested_hidden: usize) -> Option<LossNote> {
    InventorLossCode::AssemblyVisibilityNestedNative.counted(nested_hidden, |nested_hidden| format!(
            "Retained {nested_hidden} hidden occurrence(s) below a root occurrence in native records."
        ))
}

pub(crate) fn instance_state_loss(unlinked: usize) -> Option<LossNote> {
    InventorLossCode::AssemblyInstanceStateUnlinked.counted(unlinked, |unlinked| format!(
        "Placed {unlinked} component instance(s) by the transform of the instance record: the graphics placement that joins the state record is missing or ambiguous, so suppression and grounding are not known."
    ))
}

pub(crate) fn suppression_assumed_loss(suppressed: usize) -> Option<LossNote> {
    InventorLossCode::AssemblySuppressionAssumed.counted(suppressed, |suppressed| format!(
            "Read {suppressed} occurrence(s) as suppressed from the suppression bit of their occurrence state record."
        ))
}

pub(crate) fn occurrence_without_block_loss(unblocked: usize) -> Option<LossNote> {
    InventorLossCode::AssemblyOccurrenceWithoutBlock.counted(unblocked, |unblocked| format!(
            "Retained {unblocked} occurrence identity record(s) that no UFRxDoc occurrence names in native records."
        ))
}

/// Section-version entry 2 of the known streams that store occurrence patterns.
const OCCURRENCE_PATTERN_VERSION: u16 = 17;

fn occurrence_pattern_losses(
    agreement: OccurrencePatternAgreement,
    section_version: u16,
) -> impl Iterator<Item = LossNote> {
    use InventorLossCode as Code;
    let OccurrencePatternAgreement {
        patterns,
        unlinked_ids,
        unmatched_grids,
        unlike_prototypes,
        other_states,
    } = agreement;
    let assumed = if section_version == OCCURRENCE_PATTERN_VERSION {
        0
    } else {
        patterns
    };
    [
        Code::AssemblyOccurrencePatternNative.counted(patterns, |count| format!(
            "Retained {count} occurrence pattern(s) of the UFRxDoc model states in native records; no component pattern states which occurrences they repeat."
        )),
        Code::AssemblyOccurrencePatternVersionAssumed.counted(assumed, |count| format!(
            "Read {count} occurrence pattern(s) in the layout of section-version entry 2 of {OCCURRENCE_PATTERN_VERSION}; the entry is {section_version}."
        )),
        Code::AssemblyOccurrencePatternIdUnlinked.counted(unlinked_ids, |count| format!(
            "Retained {count} occurrence id(s) of occurrence patterns that the read UFRxDoc occurrence table does not have exactly once; the occurrence that each names is not known."
        )),
        Code::AssemblyOccurrencePatternGridUnmatched.counted(unmatched_grids, |count| format!(
            "Retained {count} occurrence pattern(s) as stored that do not fill the grid of their extents once, or that name an occurrence more than once."
        )),
        Code::AssemblyOccurrencePatternPrototypeMismatch.counted(unlike_prototypes, |count| format!(
            "Retained {count} occurrence pattern(s) as stored in which a source and its copies instantiate more than one external reference."
        )),
        Code::AssemblyOccurrencePatternStateUnattributed.counted(other_states, |count| format!(
            "Retained {count} copy record(s) of occurrence patterns as stored whose state word is not 1; the meaning of the word is unknown."
        )),
    ]
    .into_iter()
    .flatten()
}

fn occurrence_without_reference_loss(unreferenced: usize) -> Option<LossNote> {
    InventorLossCode::AssemblyOccurrenceWithoutReference.counted(unreferenced, |unreferenced| {
        format!(
            "Retained {unreferenced} assembly occurrence(s) that name no external reference in native records."
        )
    })
}

fn family_member_unlinked_loss(unlinked: usize) -> Option<LossNote> {
    InventorLossCode::AssemblyFamilyMemberUnlinked.counted(unlinked, |unlinked| {
        format!(
            "Retained {unlinked} external reference(s) with an unclear family link in native records: a family member whose value names no single reference that can be its factory, or a reference whose factory flag does not agree with the members that name it. A member without a factory counts for no reference."
        )
    })
}

fn occurrence_kind_conflict_loss(conflicts: usize) -> Option<LossNote> {
    InventorLossCode::AssemblyOccurrenceKindConflict.counted(conflicts, |conflicts| {
        format!(
            "Read {conflicts} UFRxDoc record(s) as assembly occurrences because they have an AmDc occurrence, but their kind says that they stand for a document."
        )
    })
}

fn occurrence_stop_loss(stop: &crate::external_reference::UfrxOccurrenceStop) -> LossNote {
    InventorLossCode::AssemblyOccurrenceRecordUnread.note(format!(
        "Occurrence record {} of {} at offset {} does not match the known layout; the table read ends there and {} occurrence(s) before it are kept: {}",
        stop.index, stop.count, stop.offset, stop.index, stop.detail
    ))
}

fn project_ufrx_state(
    ctx: &DecodeContext<'_>,
    state: &UfrxState<'_>,
    rejected: &mut Rejections,
) -> Result<UfrxRecord, CodecError> {
    admit_native_items(ctx, 1)?;
    Ok(match state {
        UfrxState::Absent => UfrxRecord::Absent {
            id: "inventor:ufrx:state#root".to_owned(),
        },
        UfrxState::Malformed { stream, detail } => UfrxRecord::Malformed {
            id: "inventor:ufrx:state#root".to_owned(),
            directory_id: stream.directory_id(),
            detail: detail.to_owned(),
        },
        UfrxState::Unsupported {
            stream,
            schema,
            section_versions,
            source,
            detail,
        } => UfrxRecord::Unsupported {
            id: "inventor:ufrx:state#root".to_owned(),
            directory_id: stream.directory_id(),
            schema: *schema,
            section_versions: section_versions.clone(),
            tail_len: cadmpeg_core::decode::u64_from_index(source.window().len()),
            tail_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(source.window()),
            detail: detail.to_owned(),
        },
        UfrxState::Parsed(document) => {
            let mut model_states = Vec::new();
            for (ordinal, state) in document.model_states.iter().enumerate() {
                if let Some(record) = project_ufrx_model_state(ctx, ordinal, state, rejected)? {
                    model_states.push(record);
                }
            }
            let mut references = Vec::new();
            for (ordinal, reference) in document.references.iter().enumerate() {
                if let Some(record) =
                    project_ufrx_external_reference(ctx, ordinal, reference, rejected)?
                {
                    references.push(record);
                }
            }
            let mut embedded = Vec::new();
            for (ordinal, reference) in document.embedded_references.iter().enumerate() {
                if let Some(record) =
                    project_ufrx_embedded_reference(ctx, ordinal, reference, rejected)?
                {
                    embedded.push(record);
                }
            }
            let mut occurrences = Vec::new();
            for (ordinal, occurrence) in document.occurrences.iter().enumerate() {
                if let Some(record) = project_ufrx_occurrence(ctx, ordinal, occurrence, rejected)? {
                    occurrences.push(record);
                }
            }
            let representation = document
                .representation
                .as_ref()
                .map(|state| project_ufrx_representation(ctx, state, rejected))
                .transpose()?
                .flatten();
            UfrxRecord::ParsedPrefix(Box::new(UfrxParsedPrefix {
                id: "inventor:ufrx:state#root".to_owned(),
                directory_id: document.stream.directory_id(),
                schema: document.schema,
                section_versions: { document.section_versions.clone() },
                original_file_name: document.original_file_name.clone(),
                caption: document.caption.clone(),
                representation,
                legacy_active_design_view: document.legacy_active_design_view.clone(),
                model_states,
                levels_of_detail: project_ufrx_levels_of_detail(&document.levels_of_detail),
                external_references: references,
                embedded_references: embedded,
                occurrences,
                unread_occurrence_count: document
                    .occurrence_stop
                    .as_ref()
                    .map(|stop| {
                        stop.count.checked_sub(stop.index).ok_or_else(|| {
                            CodecError::malformed(
                                "Inventor UFRx occurrence stop index exceeds count",
                            )
                        })
                    })
                    .transpose()?
                    .and_then(|remaining| {
                        std::num::NonZeroU64::new(cadmpeg_core::decode::u64_from_index(remaining))
                    }),
                tail_len: cadmpeg_core::decode::u64_from_index(
                    document.unparsed_tail.window().len(),
                ),
                tail_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                    document.unparsed_tail.window(),
                ),
            }))
        }
    })
}

fn project_ufrx_levels_of_detail(
    levels: &[crate::external_reference::UfrxLevelOfDetail],
) -> Vec<crate::native::ufrx::UfrxLevelOfDetailRecord> {
    use crate::external_reference::UfrxLevelOfDetailMemberKind;
    use crate::native::ufrx::{UfrxLevelOfDetailMemberRecord, UfrxLevelOfDetailRecord};
    levels
        .iter()
        .map(|level| UfrxLevelOfDetailRecord {
            prefix: level.prefix,
            name: level.name.clone(),
            state: level.state,
            members: level
                .members
                .iter()
                .map(|member| {
                    let (kind, nested_state, nested_level_of_detail) = match &member.kind {
                        UfrxLevelOfDetailMemberKind::Listed => (1, None, None),
                        UfrxLevelOfDetailMemberKind::Nested {
                            state,
                            level_of_detail,
                        } => (2, Some(*state), Some(level_of_detail.clone())),
                    };
                    UfrxLevelOfDetailMemberRecord {
                        occurrence: member.occurrence.clone(),
                        kind,
                        nested_state,
                        nested_level_of_detail,
                    }
                })
                .collect(),
        })
        .collect()
}

fn project_ufrx_model_state(
    ctx: &DecodeContext<'_>,
    ordinal: usize,
    state: &crate::external_reference::UfrxModelState<'_>,
    rejected: &mut Rejections,
) -> Result<Option<UfrxModelStateRecord>, CodecError> {
    let parameters = state
        .parameters
        .iter()
        .map(|parameter| -> Result<_, CodecError> {
            ctx.charge_entities(1, "admit Inventor UFRx state parameter")?;
            Ok(UfrxModelStateParameterRecord {
                name: parameter.name.clone(),
                tag: parameter.tag,
                kind: parameter.kind,
                state: parameter.state,
                value: parameter.value.clone(),
                trailer: parameter.trailer,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let admitted = UfrxModelStateRecord::try_from(UfrxModelStateRecordWire {
        id: format!("inventor:ufrx:model-state#{ordinal}"),
        ordinal: record_ordinal(ordinal, "Inventor UFRx model-state ordinal")?,
        prefix: state.prefix,
        name: state.name.clone(),
        state: state.state,
        prefix_count: state.prefix_count,
        parameters,
        occurrence_patterns: state.occurrence_patterns.clone(),
        suffix_len: cadmpeg_core::decode::u64_from_index(state.suffix.window().len()),
        suffix_sha256: String::from(cadmpeg_ir::hash::digest::Sha256Digest::digest(
            state.suffix.window(),
        )),
    });
    let scope = format!("ufrx-model-state-{ordinal}");
    let record = format!("inventor:ufrx:model-state#{ordinal}");
    admit_ufrx_record(ctx, admitted, (&scope, Some(&record)), rejected)
}

fn project_ufrx_external_reference(
    ctx: &DecodeContext<'_>,
    ordinal: usize,
    reference: &crate::external_reference::InventorExternalReference,
    rejected: &mut Rejections,
) -> Result<Option<ExternalReferenceRecord>, CodecError> {
    let admitted = ExternalReferenceRecord::try_from(ExternalReferenceRecordWire {
        id: format!("inventor:ufrx:external-reference#{ordinal}"),
        ordinal: record_ordinal(ordinal, "Inventor UFRx external ordinal")?,
        path: reference.path.clone(),
        library_id: reference.library_id,
        library_name: reference.library_name.clone(),
        display_name: reference.display_name.clone(),
        state_groups: reference.state_groups.clone(),
        state: reference.state,
        document_id: Some(lower_hex(&reference.document_id)),
        database_id: lower_hex(&reference.database_id),
        reference_id: reference.reference_id,
        occurrence_count: reference.occurrence_count,
        version: reference.version,
        flags: reference.flags,
        member_row: reference.member.as_ref().map(|member| member.row.clone()),
        member_value: reference.member.as_ref().map(|member| member.value),
    });
    let scope = format!("ufrx-external-reference-{ordinal}");
    let record = format!("inventor:ufrx:external-reference#{ordinal}");
    admit_ufrx_record(ctx, admitted, (&scope, Some(&record)), rejected)
}

fn project_ufrx_embedded_reference(
    ctx: &DecodeContext<'_>,
    ordinal: usize,
    reference: &crate::external_reference::InventorEmbeddedReference<'_>,
    rejected: &mut Rejections,
) -> Result<Option<EmbeddedReferenceRecord>, CodecError> {
    let admitted = EmbeddedReferenceRecord::try_from(EmbeddedReferenceRecordWire {
        id: format!("inventor:ufrx:embedded-reference#{ordinal}"),
        ordinal: record_ordinal(ordinal, "Inventor UFRx embedded ordinal")?,
        value_0: reference.value_0,
        filetime: reference.filetime,
        value_1: reference.value_1,
        extended_value: reference.extended_value,
        value_2: reference.value_2,
        path: reference.path.clone(),
        library_id: reference.library_id,
        library_name: reference.library_name.clone(),
        state: reference.state,
        display_name: reference.display_name.clone(),
        state_values: reference.state_values.into(),
        record_len: cadmpeg_core::decode::u64_from_index(reference.source.window().len()),
        record_sha256: String::from(cadmpeg_ir::hash::digest::Sha256Digest::digest(
            reference.source.window(),
        )),
    });
    let scope = format!("ufrx-embedded-reference-{ordinal}");
    let record = format!("inventor:ufrx:embedded-reference#{ordinal}");
    admit_ufrx_record(ctx, admitted, (&scope, Some(&record)), rejected)
}

fn project_ufrx_occurrence(
    ctx: &DecodeContext<'_>,
    ordinal: usize,
    occurrence: &crate::external_reference::UfrxOccurrence<'_>,
    rejected: &mut Rejections,
) -> Result<Option<UfrxOccurrenceRecord>, CodecError> {
    let admitted = UfrxOccurrenceRecord::try_from(UfrxOccurrenceRecordWire {
        id: format!("inventor:ufrx:occurrence#{ordinal}"),
        ordinal: record_ordinal(ordinal, "Inventor UFRx occurrence ordinal")?,
        reference_id: occurrence.reference_id,
        occurrence_id: occurrence.occurrence_id,
        occurrence_key: occurrence.occurrence_key,
        header_value: occurrence.header_value,
        title: occurrence.title.as_deref().map(str::to_owned),
        header_padding_words: occurrence.header_padding_words,
        prototype_document_id: occurrence
            .prototype_document_id
            .map(cadmpeg_ir::native::bytes::NativeBytes::from),
        component_name: occurrence.component_name.clone(),
        document: occurrence.document.as_ref().map(|document| {
            crate::native::ufrx::UfrxOccurrenceDocumentRecord {
                name: document.name.clone(),
                id: document.id.into(),
            }
        }),
        record_len: cadmpeg_core::decode::u64_from_index(occurrence.source.window().len()),
        record_sha256: String::from(cadmpeg_ir::hash::digest::Sha256Digest::digest(
            occurrence.source.window(),
        )),
    });
    let scope = format!("ufrx-occurrence-{ordinal}");
    let record = format!("inventor:ufrx:occurrence#{ordinal}");
    admit_ufrx_record(ctx, admitted, (&scope, Some(&record)), rejected)
}

fn project_ufrx_representation(
    ctx: &DecodeContext<'_>,
    state: &crate::external_reference::UfrxRepresentationState,
    rejected: &mut Rejections,
) -> Result<Option<UfrxRepresentationRecord>, CodecError> {
    let design_views = state.design_views.as_ref().map(|views| {
        views
            .iter()
            .map(|(name, kind)| crate::native::ufrx::UfrxDesignView {
                name: name.to_owned(),
                kind: kind.to_owned(),
            })
            .collect()
    });
    let wire = UfrxRepresentationRecordWire {
        prefix: state.prefix,
        design_views,
        secondary_active_lod_state: state.secondary_active_lod_state,
        active_design_view: state.active_design_view.clone(),
        active_design_view_state: state.active_design_view_state,
    };
    admit_ufrx_record(
        ctx,
        UfrxRepresentationRecord::try_from(wire),
        ("ufrx-representation", None),
        rejected,
    )
}

fn admit_native_items(ctx: &DecodeContext<'_>, count: usize) -> Result<(), CodecError> {
    let count = cadmpeg_core::decode::u64_from_index(count);
    ctx.charge_entities(count, "admit Inventor native structural records")
}

fn version_record(version: VersionTuple) -> VersionTupleRecord {
    VersionTupleRecord {
        revision: version.revision,
        minor: version.minor,
        major: version.major,
        state: lower_hex(&version.state),
    }
}

fn apply_kernel_header(
    ir: &mut CadIr,
    family: cadmpeg_asm::kernel_header::KernelFamily,
    header: &cadmpeg_asm::kernel_header::KernelHeader,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    header.state_tolerances(&mut ir.tolerances);
    for field in header.unreadable_product_fields() {
        losses.push(
            InventorLossCode::KernelHeaderMetadataUnresolved.note(format!(
                "kernel header {field} is unreadable; independent geometry retained"
            )),
        );
    }
    for (name, value) in header.refused_tolerances() {
        losses.push(InventorLossCode::KernelHeaderToleranceUnresolved.note(format!(
            "kernel {name} tolerance {value} cannot supply a positive finite tolerance; keeping the default"
        )));
    }
    let Some(source) = ir.source.as_mut() else {
        return;
    };
    if let Some(version) = header.save_format_version {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("kernel_save_format_version"),
            format!("{version}"),
        );
    }
    if let Some(flags) = header.flags {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("kernel_flags"),
            format!("{flags}"),
        );
    }
    if let Some(family) = &header.product_family {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("kernel_product_family"),
            family.clone(),
        );
    }
    if let Some(version) = &header.product_version {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("kernel_product_version"),
            version.clone(),
        );
    }
    source.attributes.insert(
        cadmpeg_core::nonblank_literal!("kernel_family"),
        family.token().to_owned(),
    );
}

/// Keeps the first stated value; returns `true` only on the first disagreement.
fn observe_first<T, U>(
    slot: &mut Option<T>,
    already_conflicted: bool,
    value: U,
    to_owned: impl FnOnce(U) -> T,
) -> bool
where
    T: PartialEq<U>,
{
    if already_conflicted {
        return false;
    }
    match slot {
        Some(existing) if existing == &value => false,
        Some(_) => true,
        None => {
            *slot = Some(to_owned(value));
            false
        }
    }
}

fn admit_ufrx_record<T>(
    ctx: &DecodeContext<'_>,
    admitted: Result<T, String>,
    (scope, record): (&str, Option<&str>),
    rejected: &mut Rejections,
) -> Result<Option<T>, CodecError> {
    admit_or_issue(
        ctx,
        admitted,
        "admit Inventor native record",
        |detail| {
            if let Some(record) = record {
                rejected.records.push((record.to_owned(), detail.clone()));
            }
            structural_issue(ctx, scope, &detail)
        },
        &mut rejected.issues,
    )
}

#[derive(Default)]
struct Rejections {
    issues: Vec<StructuralIssueRecord>,
    records: Vec<(String, String)>,
}

fn admit_protein_asset(
    ctx: &DecodeContext<'_>,
    wire: ProteinAssetRecordWire,
    rejected: &mut Rejections,
) -> Result<Option<ProteinAssetRecord>, CodecError> {
    let scope = wire.id.clone();
    admit_ufrx_record(
        ctx,
        ProteinAssetRecord::try_from(wire),
        (&scope, Some(&scope)),
        rejected,
    )
}

fn admit_protein_rejection(
    ctx: &DecodeContext<'_>,
    wire: ProteinRejectionRecordWire,
    rejected: &mut Rejections,
) -> Result<Option<ProteinRejectionRecord>, CodecError> {
    let scope = wire.id.clone();
    admit_ufrx_record(
        ctx,
        ProteinRejectionRecord::try_from(wire),
        (&scope, Some(&scope)),
        rejected,
    )
}

fn admit_assembly_placement(
    ctx: &DecodeContext<'_>,
    wire: AssemblyPlacementRecordWire,
    issues: &mut Vec<RecordIssue>,
) -> Result<Option<AssemblyPlacementRecord>, CodecError> {
    let segment_token = wire.segment_token.clone();
    let record_ordinal = wire.record_ordinal;
    admit_or_issue(
        ctx,
        AssemblyPlacementRecord::try_from(wire),
        "admit Inventor native assembly placement",
        |detail| {
            ctx.charge_entities(1, "admit Inventor placement conversion issue")?;
            Ok(RecordIssue {
                family: RecordIssueFamily::Assembly,
                segment_token: cadmpeg_ir::ids::IdentityKey::try_new(segment_token)
                    .map_err(CodecError::malformed)?,
                record_ordinal,
                detail,
            })
        },
        issues,
    )
}

fn structural_issue(
    ctx: &DecodeContext<'_>,
    scope: &str,
    detail: &str,
) -> Result<StructuralIssueRecord, CodecError> {
    ctx.charge_entities(1, "admit Inventor structural issue")?;
    Ok(StructuralIssueRecord {
        id: format!("inventor:rse:structural-issue#{scope}"),
        scope: scope.to_owned(),
        detail: detail.to_owned(),
    })
}

const FMTID_INVENTOR_SUMMARY: [u8; 16] = [
    0x39, 0xde, 0x38, 0x3d, 0x88, 0x05, 0x14, 0x4c, 0xbb, 0x37, 0x18, 0xf4, 0xd5, 0xdd, 0x31, 0xc7,
];
const FMTID_DESIGN_TRACKING: [u8; 16] = [
    0x0f, 0x3f, 0x85, 0x32, 0x44, 0x34, 0xd1, 0x11, 0x9e, 0x93, 0x00, 0x60, 0xb0, 0x3c, 0x1c, 0xa6,
];
const FMTID_DESIGN_TRACKING_CONTROL: [u8; 16] = [
    0x30, 0xfb, 0x61, 0xd8, 0x36, 0x31, 0xd1, 0x11, 0x9e, 0x92, 0x00, 0x60, 0xb0, 0x3c, 0x1c, 0xa6,
];

const FMTID_DOCUMENT_SUMMARY: [u8; 16] = [
    0x00, 0x80, 0xf5, 0x8c, 0x66, 0xda, 0xe6, 0x4a, 0x8f, 0xf0, 0x7b, 0x58, 0x40, 0x6f, 0xb0, 0x49,
];

const SECTION_CODE_PAGE: u32 = 1;
const SECTION_SET_NAME: u32 = 255;
const SECTION_LOCALE: u32 = 0x8000_0000;

#[derive(Default)]
struct MetadataProjection {
    title: Option<String>,
    author: Option<String>,
    description: Option<String>,
    part_number: Option<String>,
    category: Option<String>,
    revision: Option<String>,
    project: Option<String>,
    creating_application: Option<String>,
    last_updated_with: Option<String>,
    build_version: Option<String>,
    /// Properties whose records disagree. Each keeps its first stated value.
    conflicts: BTreeSet<&'static str>,
    named: Vec<NamedProperty>,
    stated: HashSet<(String, std::mem::Discriminant<AttributeValue>, String)>,
    unmapped: usize,
}

struct NamedProperty {
    key: IdentityKey,
    name: String,
    value: AttributeValue,
}

impl MetadataProjection {
    #[cfg(test)]
    fn consider(
        &mut self,
        fmtid: &[u8; 16],
        key: &IdentityKey,
        name: Option<&str>,
        property: &Property<'_>,
    ) {
        self.try_consider(fmtid, key, name, property)
            .expect("test metadata projection count does not overflow");
    }

    fn try_consider(
        &mut self,
        fmtid: &[u8; 16],
        key: &IdentityKey,
        name: Option<&str>,
        property: &Property<'_>,
    ) -> Result<(), CodecError> {
        let Some(text) = property.scalar.as_deref().filter(|text| !text.is_empty()) else {
            return Ok(());
        };
        if is_section_parameter(property.id) || is_control_identifier(fmtid, property.id) {
            return Ok(());
        }
        // A property without a slot of its own stays a named attribute too.
        let (slot, key_name, named) = match (fmtid, property.id) {
            (&FMTID_INVENTOR_SUMMARY | &SUMMARY_INFORMATION, PID_TITLE) => {
                (&mut self.title, "title", false)
            }
            (&FMTID_INVENTOR_SUMMARY | &SUMMARY_INFORMATION, PID_AUTHOR) => {
                (&mut self.author, "author", false)
            }
            (&FMTID_DOCUMENT_SUMMARY | &DOCUMENT_SUMMARY_INFORMATION, PID_CATEGORY) => {
                (&mut self.category, "category", false)
            }
            (&FMTID_DESIGN_TRACKING, 5) => (&mut self.part_number, "part_number", false),
            (&FMTID_DESIGN_TRACKING, 29) => (&mut self.description, "description", false),
            (&FMTID_INVENTOR_SUMMARY | &SUMMARY_INFORMATION, PID_REVISION_NUMBER) => {
                (&mut self.revision, "revision", true)
            }
            (&FMTID_INVENTOR_SUMMARY | &SUMMARY_INFORMATION, PID_APP_NAME) => {
                (&mut self.creating_application, "creating_application", true)
            }
            (&FMTID_DESIGN_TRACKING, 7) => (&mut self.project, "project", true),
            (&FMTID_DESIGN_TRACKING, 67) => {
                (&mut self.last_updated_with, "last_updated_with", true)
            }
            (&FMTID_DESIGN_TRACKING_CONTROL, 22) => {
                (&mut self.build_version, "build_version", true)
            }
            _ => return self.observe_named(key, name, text, property),
        };
        let already_conflicted = self.conflicts.contains(key_name);
        if observe_first(slot, already_conflicted, text, str::to_owned) {
            self.conflicts.insert(key_name);
        }
        if named {
            return self.observe_named(key, name, text, property);
        }
        Ok(())
    }

    fn observe_named(
        &mut self,
        key: &IdentityKey,
        name: Option<&str>,
        text: &str,
        property: &Property<'_>,
    ) -> Result<(), CodecError> {
        let (Some(name), Some(value)) = (name, property.attribute_value()) else {
            self.unmapped = self.unmapped.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor unmapped property count overflows")
            })?;
            return Ok(());
        };
        let kind = std::mem::discriminant(&value);
        if self.stated.insert((name.to_owned(), kind, text.to_owned())) {
            self.named.push(NamedProperty {
                key: key.clone(),
                name: name.to_owned(),
                value,
            });
        }
        Ok(())
    }

    fn apply_attributes(&self, attributes: &mut BTreeMap<String, String>) -> Vec<&'static str> {
        let mut omitted = Vec::new();
        for (name, value) in [
            ("title", &self.title),
            ("author", &self.author),
            ("description", &self.description),
            ("part_number", &self.part_number),
            ("revision", &self.revision),
            ("project", &self.project),
            ("creating_application", &self.creating_application),
            ("last_updated_with", &self.last_updated_with),
            ("build_version", &self.build_version),
        ] {
            if let Some(value) = value {
                if cadmpeg_core::text::insert_attribute_text(attributes, name.into(), value) {
                    omitted.push(name);
                }
            }
        }
        omitted
    }
}

/// The external models of a drawing or a presentation, each once, and those
/// that only doubtful names of the reference streams give, with all readings.
fn collect_companion_referenced_models(
    reference_models: &[ReferenceModel],
    external_references: &[ExternalReferenceRecord],
    database_references: &[DatabaseReferenceRecord],
    drawing_records: &[crate::drawing::Record],
) -> (Vec<String>, Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    let mut models = Vec::new();
    let mut push = |candidate: &str| {
        let trimmed = candidate.trim();
        let new = !trimmed.is_empty() && seen.insert(trimmed.to_ascii_lowercase());
        if new {
            models.push(trimmed.to_owned());
        }
        new
    };
    for reference in external_references {
        if !reference.path().is_empty() {
            push(reference.path());
        } else if !reference.display_name().is_empty() {
            push(reference.display_name());
        }
    }
    for reference in database_references {
        if !reference.path.is_empty() {
            push(&reference.path);
        } else if !reference.name.is_empty() {
            push(&reference.name);
        }
    }
    for record in drawing_records {
        if let crate::drawing::Fields::ModelReference { path, .. } = &record.fields {
            push(path);
        }
    }
    let stated: std::collections::BTreeSet<_> = reference_models
        .iter()
        .filter(|model| model.doubt.is_none())
        .map(|model| model.name.to_ascii_lowercase())
        .collect();
    let mut searched = std::collections::BTreeSet::new();
    let mut assumed = Vec::new();
    for ReferenceModel { name, doubt } in reference_models {
        let key = name.to_ascii_lowercase();
        if push(name) {
            searched.insert(key.clone());
        }
        if let (Some(shorter), true) = (doubt, searched.contains(&key) && !stated.contains(&key)) {
            let numbers: Vec<_> = shorter.iter().map(usize::to_string).collect();
            assumed.push(if numbers.is_empty() {
                format!("\"{name}\"")
            } else {
                let characters = if shorter == &[1] {
                    "character"
                } else {
                    "characters"
                };
                let numbers = numbers.join(" or ");
                format!("\"{name}\" (or without its first {numbers} {characters})")
            });
        }
    }
    (models, assumed)
}

fn path_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn is_section_parameter(property_id: u32) -> bool {
    matches!(
        property_id,
        SECTION_CODE_PAGE | SECTION_SET_NAME | SECTION_LOCALE
    )
}

fn is_control_identifier(fmtid: &[u8; 16], property_id: u32) -> bool {
    fmtid == &FMTID_DESIGN_TRACKING_CONTROL && matches!(property_id, 18 | 21)
}

fn normalize_property_name(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn property_set_name(section: &PropertySection<'_>) -> Option<String> {
    section
        .properties
        .iter()
        .find(|property| property.id == 255)
        .and_then(|property| property.scalar.clone())
}

const MODEL_INFORMATION_FMTID: [u8; 16] = [
    0x90, 0x69, 0x58, 0xbb, 0x3e, 0xaf, 0xd3, 0x11, 0x95, 0xa9, 0x00, 0xa0, 0xc9, 0xb6, 0xe3, 0x7a,
];

fn known_property_set_name(fmtid: &[u8; 16]) -> Option<&'static str> {
    if fmtid == &FMTID_INVENTOR_SUMMARY || fmtid == &SUMMARY_INFORMATION {
        Some("Inventor Summary Information")
    } else if fmtid == &FMTID_DOCUMENT_SUMMARY || fmtid == &DOCUMENT_SUMMARY_INFORMATION {
        Some("Inventor Document Summary Information")
    } else if fmtid == &FMTID_DESIGN_TRACKING {
        Some("Design Tracking Properties")
    } else if fmtid == &FMTID_DESIGN_TRACKING_CONTROL {
        Some("Design Tracking Control")
    } else if fmtid == &MODEL_INFORMATION_FMTID {
        Some("_Private Model Information")
    } else {
        None
    }
}

fn known_property_set_fmtid(set_name: &str) -> Option<[u8; 16]> {
    match set_name {
        "Design Tracking Control" => Some(FMTID_DESIGN_TRACKING_CONTROL),
        "Inventor User Defined Properties" => Some([
            0xb8, 0xad, 0x29, 0x99, 0x07, 0x64, 0x3e, 0x41, 0xb3, 0xdc, 0xcb, 0x9a, 0xd2, 0xf5,
            0x64, 0xb7,
        ]),
        "Inventor Summary Information" => Some(FMTID_INVENTOR_SUMMARY),
        "Inventor Document Summary Information" => Some(FMTID_DOCUMENT_SUMMARY),
        "Design Tracking Properties" => Some(FMTID_DESIGN_TRACKING),
        "_Private Model Information" => Some(MODEL_INFORMATION_FMTID),
        _ => None,
    }
}

fn built_in_property_name(set_name: &str, id: u32) -> Option<&'static str> {
    match (set_name, id) {
        (_, 1) => Some("Code Page"),
        (_, 255) => Some("Property Set Name"),
        ("Inventor Summary Information", 2) => Some("Title"),
        ("Inventor Summary Information", 3) => Some("Subject"),
        ("Inventor Summary Information", 4) => Some("Author"),
        ("Inventor Summary Information", 5) => Some("Keywords"),
        ("Inventor Summary Information", 6) => Some("Comments"),
        ("Inventor Summary Information", 8) => Some("Last Saved By"),
        ("Inventor Summary Information", 9) => Some("Revision"),
        ("Inventor Summary Information", 12) => Some("Creation Time"),
        ("Inventor Summary Information", 13) => Some("Last Saved Time"),
        ("Inventor Summary Information", 17) => Some("Thumbnail"),
        ("Inventor Summary Information", 18) => Some("Creating Application"),
        ("Inventor Document Summary Information", 2) => Some("Category"),
        ("Inventor Document Summary Information", 14) => Some("Manager"),
        ("Inventor Document Summary Information", 15) => Some("Company"),
        ("Design Tracking Control", 5) => Some("Checked Out By"),
        ("Design Tracking Control", 6) => Some("Checked Out Date"),
        ("Design Tracking Control", 7) => Some("Checked In By"),
        ("Design Tracking Control", 8) => Some("Checked In Date"),
        ("Design Tracking Control", 9) => Some("Check Out Workgroup"),
        ("Design Tracking Control", 11) => Some("Check Out Workspace"),
        ("Design Tracking Control", 12) => Some("Check Out Version"),
        ("Design Tracking Control", 13) => Some("Next Version"),
        ("Design Tracking Control", 14) => Some("Current Version"),
        ("Design Tracking Control", 15) => Some("Previous Version"),
        ("Design Tracking Control", 16) => Some("Last Saved By"),
        ("Design Tracking Control", 17) => Some("Last Saved Date"),
        ("Design Tracking Control", 19) => Some("Drawing Defer Update"),
        ("Design Tracking Control", 22) => Some("Build Version"),
        ("Design Tracking Properties", 4) => Some("Creation Date"),
        ("Design Tracking Properties", 5) => Some("Part Number"),
        ("Design Tracking Properties", 7) => Some("Project"),
        ("Design Tracking Properties", 9) => Some("Cost Center"),
        ("Design Tracking Properties", 10) => Some("Checked By"),
        ("Design Tracking Properties", 11) => Some("Date Checked"),
        ("Design Tracking Properties", 12) => Some("Engineering Approved By"),
        ("Design Tracking Properties", 13) => Some("Date Engineering Approved"),
        ("Design Tracking Properties", 17) => Some("User Status"),
        ("Design Tracking Properties", 20) => Some("Material"),
        ("Design Tracking Properties", 21) => Some("Part Property Revision Id"),
        ("Design Tracking Properties", 23) => Some("Catalog Web Link"),
        ("Design Tracking Properties", 28) => Some("Part Icon"),
        ("Design Tracking Properties", 29) => Some("Description"),
        ("Design Tracking Properties", 30) => Some("Vendor"),
        ("Design Tracking Properties", 31) => Some("Document Subtype"),
        ("Design Tracking Properties", 32) => Some("Document Type"),
        ("Design Tracking Properties", 33) => Some("Proxy Refresh Date"),
        ("Design Tracking Properties", 34) => Some("Manufacturing Approved By"),
        ("Design Tracking Properties", 35) => Some("Date Manufacturing Approved"),
        ("Design Tracking Properties", 36) => Some("Cost"),
        ("Design Tracking Properties", 37) => Some("Standard"),
        ("Design Tracking Properties", 40) => Some("Design Status"),
        ("Design Tracking Properties", 41) => Some("Designer"),
        ("Design Tracking Properties", 42) => Some("Engineer"),
        ("Design Tracking Properties", 43) => Some("Authority"),
        ("Design Tracking Properties", 44) => Some("Parameterized Template"),
        ("Design Tracking Properties", 45) => Some("Template Row"),
        ("Design Tracking Properties", 46) => Some("External Property Revision Id"),
        ("Design Tracking Properties", 47) => Some("Standard Revision"),
        ("Design Tracking Properties", 48) => Some("Manufacturer"),
        ("Design Tracking Properties", 49) => Some("Standards Organization"),
        ("Design Tracking Properties", 50) => Some("Language"),
        ("Design Tracking Properties", 51) => Some("Drawing Defer Update"),
        ("Design Tracking Properties", 52) => Some("Designation Size"),
        ("Design Tracking Properties", 55) => Some("Stock Number"),
        ("Design Tracking Properties", 56) => Some("Categories"),
        ("Design Tracking Properties", 57) => Some("Weld Material"),
        ("Design Tracking Properties", 58) => Some("Mass"),
        ("Design Tracking Properties", 59) => Some("Surface Area"),
        ("Design Tracking Properties", 60) => Some("Volume"),
        ("Design Tracking Properties", 61) => Some("Density"),
        ("Design Tracking Properties", 62) => Some("Valid Mass Properties"),
        ("Design Tracking Properties", 63) => Some("Flat Pattern Extents Width"),
        ("Design Tracking Properties", 64) => Some("Flat Pattern Extents Length"),
        ("Design Tracking Properties", 65) => Some("Flat Pattern Extents Area"),
        ("Design Tracking Properties", 66) => Some("Sheet Metal Rule"),
        ("Design Tracking Properties", 67) => Some("Last Updated With"),
        ("Design Tracking Properties", 68) => Some("Flat Pattern Width"),
        ("Design Tracking Properties", 69) => Some("Flat Pattern Length"),
        ("Design Tracking Properties", 70) => Some("Flat Pattern Area"),
        ("Design Tracking Properties", 71) => Some("Material Identifier"),
        ("Design Tracking Properties", 72) => Some("Appearance"),
        ("Design Tracking Properties", 73) => Some("Flat Pattern Defer Update"),
        ("_Private Model Information", 8) => Some("Length Units"),
        ("_Private Model Information", 9) => Some("Angle Units"),
        ("_Private Model Information", 10) => Some("Time Units"),
        ("_Private Model Information", 11) => Some("Mass Units"),
        ("_Private Model Information", 12) => Some("Length Display Precision"),
        ("_Private Model Information", 13) => Some("Angle Display Precision"),
        ("_Private Model Information", 14) => Some("Compacted"),
        ("_Private Model Information", 15) => Some("Assembly Available PVS"),
        ("_Private Model Information", 16) => Some("Part Active Color Style"),
        _ => None,
    }
}

fn property_value_kind(value: &PropertyValue<'_>) -> PropertyValueKind {
    let PropertyValue::Typed { type_code, value } = *value else {
        return PropertyValueKind::Dictionary;
    };
    match value {
        Value::Empty => PropertyValueKind::Empty { type_code },
        Value::Signed(_) => PropertyValueKind::Signed { type_code },
        Value::Unsigned(_) => PropertyValueKind::Unsigned { type_code },
        Value::Float(_) => PropertyValueKind::Float { type_code },
        Value::Bool(_) => PropertyValueKind::Bool { type_code },
        Value::Filetime(_) => PropertyValueKind::Filetime { type_code },
        Value::Text(_) => PropertyValueKind::String { type_code },
        Value::Guid(_) => PropertyValueKind::Guid { type_code },
        Value::Binary(data) => PropertyValueKind::Binary {
            type_code,
            len: data.window().len(),
        },
        Value::Clipboard { format, data } => PropertyValueKind::Clipboard {
            type_code,
            format,
            len: data.window().len(),
        },
        Value::Vector { len, .. } => PropertyValueKind::Vector {
            type_code,
            len: index_from_u32(len),
        },
        Value::Unknown => PropertyValueKind::Unknown { type_code },
    }
}

fn is_preview(fmtid: &[u8; 16], property_id: u32, name: Option<&str>) -> bool {
    if fmtid == &SUMMARY_INFORMATION && property_id == PID_THUMBNAIL {
        return true;
    }
    name.is_some_and(|name| {
        matches!(
            normalize_property_name(name).as_str(),
            "thumbnail" | "preview" | "previewimage"
        )
    })
}

fn preview_bytes<'a>(value: &PropertyValue<'a>) -> Option<(&'a [u8], &'static str)> {
    let PropertyValue::Typed { value, .. } = *value else {
        return None;
    };
    let bytes = match value {
        Value::Binary(view) => view.window(),
        Value::Clipboard { format, data } if format == u32::MAX => {
            let bytes = data.window();
            let mut header = View::over_retained(bytes);
            let image_kind = header.u32_le()?;
            let header_size = header.u16_le()?;
            let width = u32::from(header.u16_le()?);
            let height = u32::from(header.u16_le()?);
            let reserved = header.u16_le()?;
            let png = bytes.get(12..)?;
            let size = cadmpeg_core::image::png_size(png)?;
            if image_kind != 3
                || header_size != 8
                || width == 0
                || height == 0
                || reserved != 0
                || size != [width, height]
            {
                return None;
            }
            return Some((png, "image/png"));
        }
        _ => return None,
    };
    let media_type = cadmpeg_ir::assets::image_media_type_from_bytes(bytes)
        .filter(|mime| *mime != "image/webp")?;
    Some((bytes, media_type))
}

fn state_helix_losses(
    states: &std::collections::BTreeMap<u32, crate::feature::history_bodies::StateRecords>,
) -> impl Iterator<Item = LossNote> + '_ {
    states
        .iter()
        .filter(|(_, state)| state.helix_axes_assumed != 0)
        .map(|(ordinal, state)| {
            InventorLossCode::GeometryHelixAxisAssumed.note(format!(
                "history state {ordinal}: {} helix curve record(s) store the zero vector as the axis; each curve keeps its stored center, major, minor and pitch vectors, apex factor and interval, and its axis is stated as the unit vector of the stored major x minor.",
                state.helix_axes_assumed
            ))
        })
}

fn kernel_loss(loss: &AsmLoss<'_>) -> LossNote {
    let code = match loss {
        AsmLoss::FaceBoundaryUnstated(_) => {
            return InventorLossCode::TopologyFaceBoundaryUnstated.note(format!("ASM {loss}."))
        }
        AsmLoss::SurfaceUndecoded { faces } => {
            return InventorLossCode::GeometryProceduralSurfaceNotTransferred.note(format!(
                "{} face(s) use procedural surfaces without a decoded carrier.",
                faces.values().sum::<usize>()
            ))
        }
        AsmLoss::HelixAxisAssumed { curves } => {
            return InventorLossCode::GeometryHelixAxisAssumed.note(format!(
                "{curves} helix curve record(s) store the zero vector as the axis; each curve keeps its stored center, major, minor and pitch vectors, apex factor and interval, and its axis is stated as the unit vector of the stored major x minor."
            ))
        }
        AsmLoss::FacesWithoutSurface { .. } => InventorLossCode::TopologyFacesNotEmitted,
        AsmLoss::SurfaceDelegatedToMesh { .. } => {
            InventorLossCode::GeometryProceduralSurfaceNotTransferred
        }
        AsmLoss::CurveUndecoded { .. } => InventorLossCode::GeometryProceduralCurveUndecoded,
        AsmLoss::CurveApproximated(_) => InventorLossCode::GeometryProceduralCurveApproximated,
        AsmLoss::IntersectionWayAssumed { .. } => InventorLossCode::GeometryIntersectionWayAssumed,
        AsmLoss::PcurveUndecoded { .. } => InventorLossCode::GeometryPcurveUndecoded,
        AsmLoss::UseCurveIntervalInvalid { .. } => {
            InventorLossCode::GeometryUseCurveIntervalInvalid
        }
        AsmLoss::TolerantCoedgeExtensionUnsettled { .. } => {
            InventorLossCode::GeometryTolerantCoedgeExtensionUnsettled
        }
        AsmLoss::TolerantCoedgeExtensionTailUnread { .. } => {
            InventorLossCode::GeometryTolerantCoedgeExtensionTailUnread
        }
        AsmLoss::SurfaceCacheUntyped { .. } => InventorLossCode::GeometryProceduralSurfaceUntyped,
        AsmLoss::SurfaceFieldsUnprojected { .. } => {
            InventorLossCode::GeometryProceduralSurfaceFieldsUnprojected
        }
        AsmLoss::BlendSupportPartial { .. } => InventorLossCode::GeometryBlendSupportPartial,
        AsmLoss::RecordRetained(RetainedKind::Vertex) => {
            InventorLossCode::GeometryVertexToleranceUnresolved
        }
        AsmLoss::RecordRetained(RetainedKind::Edge) => {
            InventorLossCode::GeometryEdgeToleranceUnresolved
        }
        AsmLoss::RecordRetained(RetainedKind::Shell) => InventorLossCode::TopologyShellUnprojected,
        AsmLoss::RecordRetained(RetainedKind::Unnamed) => {
            InventorLossCode::KernelRecordNameUnresolved
        }
        AsmLoss::RecordsUnread(_) | AsmLoss::DuplicateRecordIndices { .. } => {
            InventorLossCode::KernelRecordsUnread
        }
        AsmLoss::PcurveTailFlagsDropped { .. } => {
            InventorLossCode::GeometryTolerantCoedgeExtensionTailUnread
        }
        AsmLoss::PcurveIntervalFallback { .. } => InventorLossCode::GeometryPcurveUndecoded,
        AsmLoss::UnmappedSupportChart { .. } | AsmLoss::SupportPcurveDropped { .. } => {
            return InventorLossCode::GeometrySupportChartUnresolved.note(loss.to_string())
        }
    };
    code.note(format!("{loss}."))
}

#[cfg(test)]
mod tests;
