// SPDX-License-Identifier: Apache-2.0
//! Package writer for STEP AP242 Business Object Model XML
//! (ISO/TS 10303-3001) and Domain Model XML (ISO/TS 10303-4442).
//!
//! Produces a deterministic `.stpxz` / `.stpA` ZIP package containing:
//! 1. `stpa.ini` declaring the root XML exchange member,
//! 2. the root AP242 XML document (`<Uos>` with `<Header>` and
//!    `<DataContainer xsi:type="n0:AP242DataContainer">`), and
//! 3. linked Part 21 `.stp` member(s) for each part definition that carries
//!    geometry bodies.
//!
//! When `StepWriteOptions::xml.standalone_xml` is `true`, only the root XML
//! document bytes are returned.
//!
//! Application protocol edition, XML schema version, and linked Part 21
//! schema edition are kept strictly independent. Domain Model XML supports
//! semantic PMI (`DiameterSize`, `PositionTolerance`, `Datum`, `DatumSystem`
//! with ordered datum precedence) anchored to emitted Part 21 face/surface
//! entity labels through explicit file-qualified `ExternalElementReference`
//! records. BO-Model XML omits Domain Model semantic PMI and charges
//! `step/pmi.annotation-not-written` for each omitted annotation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::{Cursor, Write};

use cadmpeg_container::member_options;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::xml::{escaped_xml, remove_omission_marks, XmlPlace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{FaceId, PmiId, ProductDefinitionId, SurfaceId};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{
    DimensionModifier, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiQuantity, PmiTarget,
};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::queries::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::report::export::{CensusBasis, EntityCensus};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;
use zip::{CompressionMethod, ZipWriter};

use super::schema;
use crate::dialect::StepSchema;
use crate::export::StepMemberRefs;
use crate::loss::StepLossCode;
use crate::options::{Ap242XmlSchemaVersion, StepWriteOptions};

const DEFAULT_PART_MEMBER_DIR: &str = "parts";
const STPA_INDEX_NAME: &str = "stpa.ini";
const DEFAULT_TIMESTAMP: &str = "1970-01-01T00:00:00";
/// Tolerance for recognizing equal-and-opposite deviations as a symmetric `±` band.
const SYMMETRIC_DEVIATION_EPS: f64 = 1e-12;

/// Serialized bytes, loss notes, and emitted entity references for one linked
/// Part 21 member.
pub(crate) struct WrittenPartMember {
    pub(crate) bytes: Vec<u8>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) refs: StepMemberRefs,
}

/// Target profile for AP242 XML package output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StpxWriteProfile {
    /// ISO/TS 10303-3001 Business Object Model XML (`step:ap242-bo-model-xml`).
    BoModel,
    /// ISO/TS 10303-4442 Domain Model XML (`step:ap242-domain-model-xml`).
    DomainModel,
}

impl StpxWriteProfile {
    const fn default_schema(self) -> Ap242XmlSchemaVersion {
        match self {
            Self::BoModel => Ap242XmlSchemaVersion::BoModelEd2,
            Self::DomainModel => Ap242XmlSchemaVersion::DomainModelEd5,
        }
    }

    const fn matches(self, version: Ap242XmlSchemaVersion) -> bool {
        match self {
            Self::BoModel => version.is_bo_model(),
            Self::DomainModel => version.is_domain_model(),
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::BoModel => "AP242 BO-Model XML",
            Self::DomainModel => "AP242 Domain Model XML",
        }
    }
}

/// Output of writing an AP242 XML package or standalone XML document.
pub(crate) struct StpxWriteOutcome {
    pub(crate) bytes: Vec<u8>,
    pub(crate) census: EntityCensus,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) notes: Vec<String>,
}

/// Serializes `ir` into an AP242 BO-Model or Domain Model XML package (or
/// standalone XML when `opts.xml.standalone_xml` is set).
pub(crate) fn write_stpx_package(
    ir: &CadIr,
    profile: StpxWriteProfile,
    opts: &StepWriteOptions,
    ctx: &DecodeContext<'_>,
    mut write_part: impl FnMut(
        &CadIr,
        StepSchema,
        &StepWriteOptions,
        &DecodeContext<'_>,
    ) -> Result<WrittenPartMember, CodecError>,
) -> Result<StpxWriteOutcome, CodecError> {
    let schema_version = resolve_schema_version(profile, ir, opts)?;
    let root_member_name = resolve_root_member_name(ir, opts)?;
    let ap_edition = opts
        .xml
        .application_protocol_edition
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            ir.source
                .as_ref()
                .and_then(|s| s.attributes.get("application_protocol_edition"))
                .cloned()
        });

    let mut losses = Vec::new();
    let mut notes = Vec::new();

    let schema_spec = schema::spec_for_version(schema_version);
    notes.push(format!(
        "xml_schema_version={}; xml_root_namespace={}",
        schema_version.version_id(),
        schema_version.namespace()
    ));
    notes.push(format!(
        "xml_schema_resource={}",
        schema_spec.schema_resource
    ));
    let imports_note = if schema_spec.imports.is_empty() {
        "none".to_owned()
    } else {
        schema_spec
            .imports
            .iter()
            .map(|imp| imp.schema_location)
            .collect::<Vec<_>>()
            .join(",")
    };
    notes.push(format!("xml_schema_imports={imports_note}"));
    if let Some(ap) = &ap_edition {
        notes.push(format!("application_protocol_edition={ap}"));
    }

    // Planning-time edition capability check for semantic PMI.
    // Editions whose Domain Model schema lacks semantic PMI types (Ed.1/2, Ed.3)
    // and BO-Model profiles record explicit per-record losses before writing so
    // lossless/strict requests fail at planning time.
    let mut pmi_edition_losses_recorded = false;
    if profile == StpxWriteProfile::DomainModel
        && !schema::edition_supports_semantic_pmi(schema_version)
    {
        pmi_edition_losses_recorded = true;
        for annotation in &ir.model.pmi {
            losses.push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                "AP242 Domain Model XML edition {} ({}) does not define semantic PMI type '{}'; omitted '{}'",
                schema_version.version_id(),
                schema_spec.schema_resource,
                pmi_kind_label(&annotation.definition),
                annotation.id
            )));
        }
    }

    let plan = plan_product_structure(ir, opts)?;
    let mut member_entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut part_files: BTreeMap<ProductDefinitionId, LinkedFile> = BTreeMap::new();
    let mut face_targets: HashMap<FaceId, ResolvedMemberTarget> = HashMap::new();
    let mut surface_targets: HashMap<SurfaceId, ResolvedMemberTarget> = HashMap::new();
    let mut product_file_uids: HashMap<ProductDefinitionId, String> = HashMap::new();
    let mut used_paths: BTreeSet<String> = BTreeSet::new();
    used_paths.insert(root_member_name.clone());
    used_paths.insert(STPA_INDEX_NAME.to_owned());

    let body_index = BodyIndex::new(&ir.geometry);
    let mut file_counter = 0usize;

    for def_idx in &plan.ordered_defs {
        let def = &ir.model.product_definitions[*def_idx];
        let is_assembly = plan.is_assembly[*def_idx];
        if is_assembly && !def.bodies.is_empty() {
            losses.push(StepLossCode::ExternalLinkBesideComponents.note(format!(
                "AP242 XML assembly '{}' holds {} body(ies) alongside child occurrences; writing components without duplicating bodies in an external assembly member",
                def.id,
                def.bodies.len()
            )));
            continue;
        }
        if is_assembly {
            continue;
        }

        let has_bodies = !def.bodies.is_empty();
        let ext_doc = match &def.storage {
            Storage::File { document, .. } | Storage::External(document) => Some(document),
            Storage::Embedded => None,
        };
        if !has_bodies && ext_doc.is_none_or(|doc| doc.path.is_none()) {
            continue;
        }

        file_counter = file_counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX file counter overflow"))?;
        let df_uid = format!("df-{file_counter}");
        let egm_uid = format!("egm-{file_counter}");
        let fli_uid = format!("fli-{file_counter}");
        let ei_uid = format!("ei-{file_counter}");
        let src_uid = format!("src-{file_counter}");

        let preferred_path = ext_doc
            .and_then(|d| d.path.as_ref())
            .map(NonBlankString::as_str);
        let member_path = allocate_member_path(preferred_path, def, &mut used_paths)?;
        let basename = member_path
            .rsplit('/')
            .next()
            .unwrap_or(&member_path)
            .to_owned();
        let document_id = ext_doc
            .and_then(|d| d.document_id.as_ref())
            .map_or_else(|| basename.clone(), |s| s.as_str().to_owned());
        let version = ext_doc
            .and_then(|d| d.version.as_ref())
            .map(|s| s.as_str().to_owned())
            .or_else(|| def.bom_properties.get("part_version").cloned());

        let linked = LinkedFile {
            df_uid: df_uid.clone(),
            egm_uid: egm_uid.clone(),
            fli_uid,
            ei_uid,
            src_uid,
            member_path: member_path.clone(),
            basename,
            document_id,
            version,
        };

        if has_bodies {
            let part21_schema = resolve_part21_schema(def, opts);
            let part_ir = build_part_ir(ir, def, &body_index);
            let part_opts = StepWriteOptions {
                product_name: def
                    .source_name
                    .as_deref()
                    .or(def.label.as_deref())
                    .or(def.part_number.as_deref())
                    .unwrap_or(&linked.basename)
                    .to_owned(),
                author: opts.author.clone(),
                organization: opts.organization.clone(),
                timestamp: opts.timestamp.clone(),
                originating_system: opts.originating_system.clone(),
                file_description: opts.file_description.clone(),
                preserve_source_product_ids: opts.preserve_source_product_ids,
                region_shells: Vec::new(),
                refuse_lossy_local_splines: opts.refuse_lossy_local_splines,
                manufacturing_links_policy: opts.manufacturing_links_policy,
                design_recipe_policy: opts.design_recipe_policy,
                configuration_control_policy: opts.configuration_control_policy,
                kinematics_policy: opts.kinematics_policy,
                harness_policy: opts.harness_policy,
                additive_manufacturing_policy: opts.additive_manufacturing_policy,
                laminate_policy: opts.laminate_policy,
                add_periodic_seams: opts.add_periodic_seams,
                xml: opts.xml.clone(),
            };
            let member = write_part(&part_ir, part21_schema, &part_opts, ctx)?;
            losses.extend(member.losses);
            notes.push(format!(
                "linked_part_member={}; part21_schema={}",
                member_path,
                part21_schema.descriptor().id
            ));

            for (face_id, entity_id) in member.refs.face_refs {
                face_targets.insert(
                    face_id,
                    ResolvedMemberTarget {
                        df_uid: df_uid.clone(),
                        entity_label: format!("#{entity_id}"),
                    },
                );
            }
            for (surface_id, entity_id) in member.refs.surface_refs {
                surface_targets.insert(
                    surface_id,
                    ResolvedMemberTarget {
                        df_uid: df_uid.clone(),
                        entity_label: format!("#{entity_id}"),
                    },
                );
            }
            product_file_uids.insert(def.id.clone(), df_uid.clone());

            if opts.xml.standalone_xml {
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML standalone output references external Part 21 member '{member_path}' without bundling it"
                )));
            } else {
                member_entries.push((member_path.clone(), member.bytes));
            }
        } else {
            losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                "AP242 XML part '{}' references external resource '{member_path}' with no local bodies to bundle",
                def.id
            )));
            product_file_uids.insert(def.id.clone(), df_uid.clone());
        }

        part_files.insert(def.id.clone(), linked);
    }

    let mut xml_doc = render_xml_document(XmlRenderInput {
        ir,
        profile,
        schema_version,
        root_member_name: &root_member_name,
        ap_edition: ap_edition.as_deref(),
        opts,
        plan: &plan,
        part_files: &part_files,
        pmi_targets: &PmiTargetLookup {
            faces: &face_targets,
            surfaces: &surface_targets,
            product_files: &product_file_uids,
        },
        losses: &mut losses,
        pmi_edition_losses_recorded,
    })?;

    if remove_omission_marks(&mut xml_doc) {
        losses.push(
            StepLossCode::TextCharactersOmitted.note(
                "a text holds characters that XML 1.0 has no form for; the document omits them",
            ),
        );
    }

    let bytes = if opts.xml.standalone_xml {
        xml_doc.into_bytes()
    } else {
        member_entries.sort_by(|a, b| a.0.cmp(&b.0));
        build_zip_package(&root_member_name, xml_doc.as_bytes(), &member_entries)?
    };

    Ok(StpxWriteOutcome {
        bytes,
        census: EntityCensus {
            counts: ir.census(),
            ..EntityCensus::new(CensusBasis::IrArenas)
        },
        losses,
        notes,
    })
}

fn resolve_schema_version(
    profile: StpxWriteProfile,
    ir: &CadIr,
    opts: &StepWriteOptions,
) -> Result<Ap242XmlSchemaVersion, CodecError> {
    if let Some(requested) = opts.xml.schema_version {
        if !profile.matches(requested) {
            return Err(CodecError::InvalidInput(format!(
                "XML schema version '{}' does not match target profile {}",
                requested.version_id(),
                profile.label()
            )));
        }
        return Ok(requested);
    }
    if let Some(source_ver) = ir
        .source
        .as_ref()
        .and_then(|s| s.attributes.get("xml_schema_version"))
        .and_then(|raw| Ap242XmlSchemaVersion::from_version_id(raw))
    {
        if profile.matches(source_ver) {
            return Ok(source_ver);
        }
    }
    Ok(profile.default_schema())
}

fn resolve_root_member_name(ir: &CadIr, opts: &StepWriteOptions) -> Result<String, CodecError> {
    if let Some(explicit) = opts
        .xml
        .root_member_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !is_safe_relative_path(explicit) {
            return Err(CodecError::InvalidInput(format!(
                "unsafe AP242 XML root member path: {explicit:?}"
            )));
        }
        return Ok(explicit.to_owned());
    }
    if let Some(source_root) = ir
        .source
        .as_ref()
        .and_then(|s| s.attributes.get("archive_root"))
        .map(String::as_str)
        .filter(|name| is_safe_relative_path(name) && has_stpx_extension(name))
    {
        return Ok(source_root.to_owned());
    }
    let stem = sanitize_filename(&opts.product_name, "assembly");
    Ok(format!("{stem}.stpx"))
}

fn resolve_part21_schema(def: &ProductDefinition, opts: &StepWriteOptions) -> StepSchema {
    if let Some(explicit) = opts.xml.part21_schema {
        return explicit;
    }
    if let Storage::File {
        source: Some(source),
        ..
    } = &def.storage
    {
        if let Some(layers) = source.dialects() {
            let primary = layers.primary().dialect().as_str();
            for schema in StepSchema::ALL {
                if schema.descriptor().id.as_str() == primary {
                    return schema;
                }
            }
        }
    }
    StepSchema::Ap242Edition3
}

struct ProductPlan {
    ordered_defs: Vec<usize>,
    is_assembly: Vec<bool>,
    def_idx_by_id: HashMap<ProductDefinitionId, usize>,
    part_uid_by_idx: Vec<String>,
    pv_uid_by_idx: Vec<String>,
    pvv_uid_by_idx: Vec<String>,
    occ_uid_by_idx: Vec<String>,
}

fn plan_product_structure(ir: &CadIr, _opts: &StepWriteOptions) -> Result<ProductPlan, CodecError> {
    let defs = &ir.model.product_definitions;
    let mut def_idx_by_id = HashMap::with_capacity(defs.len());
    for (idx, def) in defs.iter().enumerate() {
        def_idx_by_id.insert(def.id.clone(), idx);
    }

    let occ_by_id: HashMap<_, _> = ir.model.occurrences.iter().map(|o| (&o.id, o)).collect();

    // Skip synthetic container wrapper root when it holds no bodies and wraps
    // a single real product definition without external metadata.
    let skip_wrapper = defs.iter().position(|def| {
        def.is_root()
            && def.bodies.is_empty()
            && def.part_number.is_none()
            && def.source_name.is_none()
            && def.occurrences.len() == 1
            && matches!(
                &def.storage,
                Storage::File { document, source: None }
                    if document.path.is_none() && document.document_id.is_none()
            )
            && occ_by_id
                .get(&def.occurrences[0])
                .is_some_and(|occ| def_idx_by_id.contains_key(&occ.prototype))
    });

    let mut ordered_defs = Vec::with_capacity(defs.len());
    let mut is_assembly = vec![false; defs.len()];
    let mut part_uid_by_idx = vec![String::new(); defs.len()];
    let mut pv_uid_by_idx = vec![String::new(); defs.len()];
    let mut pvv_uid_by_idx = vec![String::new(); defs.len()];
    let mut occ_uid_by_idx = vec![String::new(); defs.len()];

    for (idx, def) in defs.iter().enumerate() {
        if skip_wrapper == Some(idx) {
            continue;
        }
        let has_valid_child = def.occurrences.iter().any(|oid| {
            occ_by_id
                .get(oid)
                .is_some_and(|o| def_idx_by_id.contains_key(&o.prototype))
        });
        is_assembly[idx] = has_valid_child
            || matches!(
                def.kind,
                Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly)
            );
        ordered_defs.push(idx);
    }

    // Put assemblies before parts deterministically for clean reading.
    ordered_defs.sort_by_key(|&idx| (!is_assembly[idx], idx));

    let mut used_uids: BTreeSet<String> = BTreeSet::new();
    for (seq, &idx) in ordered_defs.iter().enumerate() {
        let ordinal = seq
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX product ordinal overflow"))?;
        let def = &defs[idx];
        let base = def
            .part_number
            .as_deref()
            .or(def.source_name.as_deref())
            .or(def.label.as_deref())
            .map_or_else(|| format!("item-{ordinal}"), |s| sanitize_xml_id(s, "item"));
        part_uid_by_idx[idx] = unique_uid(&format!("p-{base}"), &mut used_uids)?;
        pv_uid_by_idx[idx] = unique_uid(&format!("pv-{base}"), &mut used_uids)?;
        pvv_uid_by_idx[idx] = unique_uid(&format!("pvv-{base}"), &mut used_uids)?;
        occ_uid_by_idx[idx] = unique_uid(&format!("occ-{base}"), &mut used_uids)?;
    }

    Ok(ProductPlan {
        ordered_defs,
        is_assembly,
        def_idx_by_id,
        part_uid_by_idx,
        pv_uid_by_idx,
        pvv_uid_by_idx,
        occ_uid_by_idx,
    })
}

struct LinkedFile {
    df_uid: String,
    egm_uid: String,
    fli_uid: String,
    ei_uid: String,
    src_uid: String,
    member_path: String,
    basename: String,
    document_id: String,
    version: Option<String>,
}

struct ResolvedMemberTarget {
    df_uid: String,
    entity_label: String,
}

struct PmiTargetLookup<'a> {
    faces: &'a HashMap<FaceId, ResolvedMemberTarget>,
    surfaces: &'a HashMap<SurfaceId, ResolvedMemberTarget>,
    product_files: &'a HashMap<ProductDefinitionId, String>,
}

struct XmlRenderInput<'a> {
    ir: &'a CadIr,
    profile: StpxWriteProfile,
    schema_version: Ap242XmlSchemaVersion,
    root_member_name: &'a str,
    ap_edition: Option<&'a str>,
    opts: &'a StepWriteOptions,
    plan: &'a ProductPlan,
    part_files: &'a BTreeMap<ProductDefinitionId, LinkedFile>,
    pmi_targets: &'a PmiTargetLookup<'a>,
    losses: &'a mut Vec<LossNote>,
    pmi_edition_losses_recorded: bool,
}

fn render_xml_document(input: XmlRenderInput<'_>) -> Result<String, CodecError> {
    let XmlRenderInput {
        ir,
        profile,
        schema_version,
        root_member_name,
        ap_edition,
        opts,
        plan,
        part_files,
        pmi_targets,
        losses,
        pmi_edition_losses_recorded,
    } = input;

    let mut out = String::with_capacity(4096);
    let ns = schema_version.namespace();
    writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#).ok();
    writeln!(
        out,
        r#"<n0:Uos xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:n0="{}">"#,
        escape_xml_attr(ns)
    )
    .ok();

    render_header(&mut out, ir, root_member_name, ap_edition, opts);

    writeln!(out, r#"  <DataContainer xsi:type="n0:AP242DataContainer">"#).ok();
    writeln!(out, r#"    <ExchangeContext uid="ec-1">"#).ok();
    writeln!(out, r#"      <DefaultUnit uidRef="u-len"/>"#).ok();
    writeln!(out, r"    </ExchangeContext>").ok();
    writeln!(out, r#"    <Unit uid="u-len">"#).ok();
    writeln!(
        out,
        r"      <Kind><ClassString>SI system</ClassString></Kind>"
    )
    .ok();
    writeln!(out, r"      <Name><ClassString>metre</ClassString></Name>").ok();
    writeln!(
        out,
        r"      <Prefix><ClassString>milli</ClassString></Prefix>"
    )
    .ok();
    writeln!(
        out,
        r"      <Quantity><ClassString>length</ClassString></Quantity>"
    )
    .ok();
    writeln!(out, r"    </Unit>").ok();

    // DigitalFile records (in deterministic order of ordered_defs).
    for &def_idx in &plan.ordered_defs {
        let def = &ir.model.product_definitions[def_idx];
        let Some(file) = part_files.get(&def.id) else {
            continue;
        };
        render_digital_file(&mut out, profile, file);
    }

    // RepresentationContext with ExternalGeometricModel entries.
    if !part_files.is_empty() {
        writeln!(
            out,
            r#"    <RepresentationContext uid="rc-1" xsi:type="n0:GeometricCoordinateSpace">"#
        )
        .ok();
        writeln!(out, r"      <Representations>").ok();
        for &def_idx in &plan.ordered_defs {
            let def = &ir.model.product_definitions[def_idx];
            let Some(file) = part_files.get(&def.id) else {
                continue;
            };
            writeln!(
                out,
                r#"        <Representation uid="{}" xsi:type="n0:ExternalGeometricModel">"#,
                escape_xml_attr(&file.egm_uid)
            )
            .ok();
            writeln!(
                out,
                r#"          <Id id="{}"/>"#,
                escape_xml_attr(&file.basename)
            )
            .ok();
            writeln!(
                out,
                r#"          <ExternalFile uidRef="{}"/>"#,
                escape_xml_attr(&file.df_uid)
            )
            .ok();
            writeln!(out, r"        </Representation>").ok();
        }
        writeln!(out, r"      </Representations>").ok();
        writeln!(out, r"      <DimensionCount>3</DimensionCount>").ok();
        writeln!(out, r"    </RepresentationContext>").ok();
    }

    // Part / PartVersion / PartView / SingleOccurrence / NextAssemblyOccurrenceUsage.
    let occ_by_id: HashMap<_, _> = ir.model.occurrences.iter().map(|o| (&o.id, o)).collect();
    let mut ct_counter = 0usize;
    let mut nauo_counter = 0usize;

    for &def_idx in &plan.ordered_defs {
        let def = &ir.model.product_definitions[def_idx];
        let is_assembly = plan.is_assembly[def_idx];
        let part_id = def
            .part_number
            .as_deref()
            .or(def.source_name.as_deref())
            .or(def.label.as_deref())
            .unwrap_or(def.id.as_str());
        let part_name = def.source_name.as_deref().or(def.label.as_deref());
        let part_version = def
            .bom_properties
            .get("part_version")
            .map(String::as_str)
            .or_else(|| part_files.get(&def.id).and_then(|f| f.version.as_deref()))
            .unwrap_or("A");
        let part_view_id = def
            .bom_properties
            .get("part_view")
            .map_or("design", String::as_str);

        writeln!(
            out,
            r#"    <Part uid="{}">"#,
            escape_xml_attr(&plan.part_uid_by_idx[def_idx])
        )
        .ok();
        writeln!(out, r#"      <Id id="{}"/>"#, escape_xml_attr(part_id)).ok();
        if let Some(name) = part_name {
            writeln!(
                out,
                r"      <Name><CharacterString>{}</CharacterString></Name>",
                escape_xml_text(name)
            )
            .ok();
        }
        if let Some(desc) = def.description.as_deref() {
            writeln!(
                out,
                r"      <Description><CharacterString>{}</CharacterString></Description>",
                escape_xml_text(desc)
            )
            .ok();
        }
        writeln!(
            out,
            r"      <PartTypes><ClassString>{}</ClassString></PartTypes>",
            if is_assembly { "assembly" } else { "part" }
        )
        .ok();
        writeln!(out, r"      <Versions>").ok();
        writeln!(
            out,
            r#"        <PartVersion uid="{}">"#,
            escape_xml_attr(&plan.pv_uid_by_idx[def_idx])
        )
        .ok();
        writeln!(
            out,
            r#"          <Id id="{}"/>"#,
            escape_xml_attr(part_version)
        )
        .ok();
        writeln!(out, r"          <Views>").ok();

        if is_assembly {
            writeln!(
                out,
                r#"            <PartView uid="{}" xsi:type="n0:AssemblyDefinition">"#,
                escape_xml_attr(&plan.pvv_uid_by_idx[def_idx])
            )
            .ok();
            writeln!(
                out,
                r#"              <Id id="{}"/>"#,
                escape_xml_attr(part_view_id)
            )
            .ok();
            for oid in &def.occurrences {
                let Some(occ) = occ_by_id.get(oid) else {
                    continue;
                };
                let Some(&child_idx) = plan.def_idx_by_id.get(&occ.prototype) else {
                    continue;
                };
                nauo_counter = nauo_counter
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("STPX occurrence counter overflow"))?;
                ct_counter = ct_counter
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("STPX transform counter overflow"))?;
                let rel_uid = format!("nauo-{nauo_counter}");
                let rel_id = occ
                    .name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map_or_else(|| format!("occ.{nauo_counter}"), str::to_owned);
                let transform = match occ.transform {
                    Some(t) => t,
                    None => {
                        losses.push(StepLossCode::NauoPlacementUnresolved.note(format!(
                            "AP242 XML occurrence '{rel_id}' has no resolved placement transform; writing identity"
                        )));
                        Transform::identity()
                    }
                };
                let rows = transform.affine_rows();
                writeln!(
                    out,
                    r#"              <ViewOccurrenceRelationship uid="{rel_uid}" xsi:type="n0:NextAssemblyOccurrenceUsage">"#
                )
                .ok();
                writeln!(
                    out,
                    r#"                <Id id="{}"/>"#,
                    escape_xml_attr(&rel_id)
                )
                .ok();
                writeln!(
                    out,
                    r#"                <Related uidRef="{}"/>"#,
                    escape_xml_attr(&plan.occ_uid_by_idx[child_idx])
                )
                .ok();
                writeln!(
                    out,
                    r"                <RelationType><ClassString>next assembly occurrence</ClassString></RelationType>"
                )
                .ok();
                writeln!(out, r"                <Placement>").ok();
                writeln!(
                    out,
                    r#"                  <CartesianTransformation uid="ct-{ct_counter}">"#
                )
                .ok();
                writeln!(
                    out,
                    r"                    <RotationMatrix>{} {} {} {} {} {} {} {} {}</RotationMatrix>",
                    fmt_num(rows[0][0]),
                    fmt_num(rows[0][1]),
                    fmt_num(rows[0][2]),
                    fmt_num(rows[1][0]),
                    fmt_num(rows[1][1]),
                    fmt_num(rows[1][2]),
                    fmt_num(rows[2][0]),
                    fmt_num(rows[2][1]),
                    fmt_num(rows[2][2]),
                )
                .ok();
                writeln!(
                    out,
                    r"                    <TranslationVector>{} {} {}</TranslationVector>",
                    fmt_num(rows[0][3]),
                    fmt_num(rows[1][3]),
                    fmt_num(rows[2][3]),
                )
                .ok();
                writeln!(out, r"                  </CartesianTransformation>").ok();
                writeln!(out, r"                </Placement>").ok();
                writeln!(out, r"              </ViewOccurrenceRelationship>").ok();
            }
            writeln!(out, r"            </PartView>").ok();
        } else {
            writeln!(
                out,
                r#"            <PartView uid="{}">"#,
                escape_xml_attr(&plan.pvv_uid_by_idx[def_idx])
            )
            .ok();
            writeln!(
                out,
                r#"              <Id id="{}"/>"#,
                escape_xml_attr(part_view_id)
            )
            .ok();
            if let Some(file) = part_files.get(&def.id) {
                writeln!(
                    out,
                    r#"              <DefiningGeometry uidRef="{}"/>"#,
                    escape_xml_attr(&file.egm_uid)
                )
                .ok();
            }
            writeln!(
                out,
                r#"              <Occurrence xsi:type="n0:SingleOccurrence" uid="{}">"#,
                escape_xml_attr(&plan.occ_uid_by_idx[def_idx])
            )
            .ok();
            writeln!(
                out,
                r#"                <Id id="{}"/>"#,
                escape_xml_attr(&format!("{part_id}.1"))
            )
            .ok();
            writeln!(out, r"              </Occurrence>").ok();
            writeln!(out, r"            </PartView>").ok();
        }

        writeln!(out, r"          </Views>").ok();
        writeln!(out, r"        </PartVersion>").ok();
        writeln!(out, r"      </Versions>").ok();
        writeln!(out, r"    </Part>").ok();
    }

    // Semantic PMI (Domain Model XML only; explicit loss in BO-Model XML).
    match profile {
        StpxWriteProfile::BoModel => {
            for annotation in &ir.model.pmi {
                losses.push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                    "AP242 BO-Model XML profile does not carry Domain Model semantic PMI; omitted '{}' ({})",
                    annotation.id,
                    pmi_kind_label(&annotation.definition)
                )));
            }
        }
        StpxWriteProfile::DomainModel => {
            if !pmi_edition_losses_recorded && schema::edition_supports_semantic_pmi(schema_version)
            {
                render_domain_model_pmi(&mut out, ir, pmi_targets, losses)?;
            }
        }
    }

    writeln!(out, r"  </DataContainer>").ok();
    writeln!(out, r"</n0:Uos>").ok();
    Ok(out)
}

fn render_header(
    out: &mut String,
    ir: &CadIr,
    root_member_name: &str,
    ap_edition: Option<&str>,
    opts: &StepWriteOptions,
) {
    let source_attrs = ir.source.as_ref().map(|s| &s.attributes);
    let ts = opts
        .timestamp
        .as_deref()
        .or_else(|| {
            source_attrs
                .and_then(|a| a.get("file_name.time_stamp"))
                .map(String::as_str)
        })
        .unwrap_or(DEFAULT_TIMESTAMP);

    writeln!(out, r"  <Header>").ok();
    writeln!(
        out,
        r"    <Name>{}</Name>",
        escape_xml_text(root_member_name)
    )
    .ok();
    writeln!(out, r"    <TimeStamp>{}</TimeStamp>", escape_xml_text(ts)).ok();
    if !opts.author.is_empty() {
        writeln!(
            out,
            r"    <Author><Name>{}</Name></Author>",
            escape_xml_text(&opts.author)
        )
        .ok();
    }
    if !opts.organization.is_empty() {
        writeln!(
            out,
            r"    <Organization><Name>{}</Name></Organization>",
            escape_xml_text(&opts.organization)
        )
        .ok();
    }
    writeln!(
        out,
        r"    <PreprocessorVersion>cadmpeg-step</PreprocessorVersion>"
    )
    .ok();
    if !opts.originating_system.is_empty() {
        writeln!(
            out,
            r"    <OriginatingSystem>{}</OriginatingSystem>",
            escape_xml_text(&opts.originating_system)
        )
        .ok();
    }
    for desc in &opts.file_description {
        writeln!(
            out,
            r"    <Documentation>{}</Documentation>",
            escape_xml_text(desc)
        )
        .ok();
    }
    if let Some(ap) = ap_edition {
        writeln!(
            out,
            r"    <Documentation>application_protocol_edition: {}</Documentation>",
            escape_xml_text(ap)
        )
        .ok();
    }
    if let Some(ns) = source_attrs.and_then(|a| a.get("header.uuid5namespace")) {
        writeln!(
            out,
            r"    <uuid5namespace>{}</uuid5namespace>",
            escape_xml_text(ns)
        )
        .ok();
    }
    writeln!(out, r"  </Header>").ok();
}

fn render_digital_file(out: &mut String, profile: StpxWriteProfile, file: &LinkedFile) {
    writeln!(
        out,
        r#"    <File xsi:type="n0:DigitalFile" uid="{}">"#,
        escape_xml_attr(&file.df_uid)
    )
    .ok();
    writeln!(
        out,
        r#"      <Id id="{}"/>"#,
        escape_xml_attr(&file.document_id)
    )
    .ok();
    if let Some(ver) = &file.version {
        writeln!(out, r#"      <VersionId id="{}"/>"#, escape_xml_attr(ver)).ok();
    }
    match profile {
        StpxWriteProfile::BoModel => {
            // CAx-IF BO-Model XML Assembly Structure v2.1 §9.1 uses Locations/ExternalItem.
            writeln!(out, r"      <Locations>").ok();
            writeln!(
                out,
                r#"        <ExternalItem uid="{}">"#,
                escape_xml_attr(&file.ei_uid)
            )
            .ok();
            writeln!(
                out,
                r#"          <Id id="{}"/>"#,
                escape_xml_attr(&file.basename)
            )
            .ok();
            if let Some((dir, _)) = file.member_path.rsplit_once('/') {
                writeln!(
                    out,
                    r#"          <Source><Identifier uid="{}" id="{}"/></Source>"#,
                    escape_xml_attr(&file.src_uid),
                    escape_xml_attr(dir)
                )
                .ok();
            }
            writeln!(out, r"        </ExternalItem>").ok();
            writeln!(out, r"      </Locations>").ok();
        }
        StpxWriteProfile::DomainModel => {
            writeln!(out, r"      <FileLocations>").ok();
            writeln!(
                out,
                r#"        <FileLocationIdentification uid="{}">"#,
                escape_xml_attr(&file.fli_uid)
            )
            .ok();
            writeln!(
                out,
                r"          <ExternalId>{}</ExternalId>",
                escape_xml_text(&file.document_id)
            )
            .ok();
            writeln!(
                out,
                r"          <SourceId>{}</SourceId>",
                escape_xml_text(&file.member_path)
            )
            .ok();
            writeln!(out, r"          <SourceType>local</SourceType>").ok();
            writeln!(out, r"        </FileLocationIdentification>").ok();
            writeln!(out, r"      </FileLocations>").ok();
        }
    }
    writeln!(out, r"    </File>").ok();
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum TargetRef {
    MemberEntity {
        df_uid: String,
        entity_label: String,
    },
    MemberProduct {
        df_uid: String,
    },
    External {
        document: String,
        object: String,
    },
}

struct PmiEmitter<'a> {
    out: &'a mut String,
    lookup: &'a PmiTargetLookup<'a>,
    losses: &'a mut Vec<LossNote>,
    shape_uid_by_target: HashMap<TargetRef, String>,
    shape_counter: usize,
    eer_counter: usize,
    datum_counter: usize,
    datum_feat_counter: usize,
    ds_counter: usize,
    dim_counter: usize,
    gt_counter: usize,
}

impl PmiEmitter<'_> {
    fn resolve_target(&mut self, annotation_id: &PmiId, target: &PmiTarget) -> Option<TargetRef> {
        match target {
            PmiTarget::Face { face } => match self.lookup.faces.get(face) {
                Some(entry) => Some(TargetRef::MemberEntity {
                    df_uid: entry.df_uid.clone(),
                    entity_label: entry.entity_label.clone(),
                }),
                None => {
                    self.losses.push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                        "AP242 XML PMI '{annotation_id}' target face '{face}' was not written to any linked Part 21 member"
                    )));
                    None
                }
            },
            PmiTarget::Surface { surface } => match self.lookup.surfaces.get(surface) {
                Some(entry) => Some(TargetRef::MemberEntity {
                    df_uid: entry.df_uid.clone(),
                    entity_label: entry.entity_label.clone(),
                }),
                None => {
                    self.losses.push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                        "AP242 XML PMI '{annotation_id}' target surface '{surface}' was not written to any linked Part 21 member"
                    )));
                    None
                }
            },
            PmiTarget::Product { product } => match self.lookup.product_files.get(product) {
                Some(df_uid) => Some(TargetRef::MemberProduct {
                    df_uid: df_uid.clone(),
                }),
                None => {
                    self.losses.push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                        "AP242 XML PMI '{annotation_id}' target product '{product}' has no linked Part 21 member"
                    )));
                    None
                }
            },
            PmiTarget::External { document, object } => Some(TargetRef::External {
                document: document.as_str().to_owned(),
                object: object.as_str().to_owned(),
            }),
            PmiTarget::Unresolved { native } => {
                let label = native_name_text(native).unwrap_or("unresolved");
                self.losses
                    .push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                        "AP242 XML PMI '{annotation_id}' has unresolved target '{label}'"
                    )));
                None
            }
            _ => {
                self.losses.push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                    "AP242 XML PMI '{annotation_id}' uses a target kind not supported by the Domain Model XML writer"
                )));
                None
            }
        }
    }

    fn write_eer(&mut self, indent: &str, target: &TargetRef) -> Result<(), CodecError> {
        self.eer_counter = self
            .eer_counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX element reference counter overflow"))?;
        let eer_uid = format!("eer-{}", self.eer_counter);
        writeln!(
            self.out,
            r#"{indent}<ExternalElementReference uid="{eer_uid}">"#
        )
        .ok();
        match target {
            TargetRef::MemberEntity {
                df_uid,
                entity_label,
            } => {
                writeln!(
                    self.out,
                    r#"{indent}  <ExternalFile uidRef="{}"/>"#,
                    escape_xml_attr(df_uid)
                )
                .ok();
                writeln!(
                    self.out,
                    r"{indent}  <EntityLabel>{}</EntityLabel>",
                    escape_xml_text(entity_label)
                )
                .ok();
            }
            TargetRef::MemberProduct { df_uid } => {
                writeln!(
                    self.out,
                    r#"{indent}  <ExternalFile uidRef="{}"/>"#,
                    escape_xml_attr(df_uid)
                )
                .ok();
            }
            TargetRef::External { document, object } => {
                writeln!(
                    self.out,
                    r"{indent}  <SourceFile>{}</SourceFile>",
                    escape_xml_text(document)
                )
                .ok();
                writeln!(
                    self.out,
                    r"{indent}  <EntityLabel>{}</EntityLabel>",
                    escape_xml_text(object)
                )
                .ok();
            }
        }
        writeln!(self.out, r"{indent}</ExternalElementReference>").ok();
        Ok(())
    }

    fn ensure_shape_element(&mut self, target: TargetRef) -> Result<String, CodecError> {
        if let Some(existing) = self.shape_uid_by_target.get(&target) {
            return Ok(existing.clone());
        }
        self.shape_counter = self
            .shape_counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX shape element counter overflow"))?;
        let se_uid = format!("se-{}", self.shape_counter);
        writeln!(self.out, r#"    <ShapeElement uid="{se_uid}">"#).ok();
        self.write_eer("      ", &target)?;
        writeln!(self.out, r"    </ShapeElement>").ok();
        self.shape_uid_by_target.insert(target, se_uid.clone());
        Ok(se_uid)
    }
}

fn render_domain_model_pmi(
    out: &mut String,
    ir: &CadIr,
    lookup: &PmiTargetLookup<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.model.pmi.is_empty() {
        return Ok(());
    }

    let mut datums: Vec<&PmiAnnotation> = Vec::new();
    let mut datum_systems: Vec<&PmiAnnotation> = Vec::new();
    let mut diameters: Vec<(&PmiAnnotation, &PmiDimension)> = Vec::new();
    let mut positions: Vec<&PmiAnnotation> = Vec::new();

    for annotation in &ir.model.pmi {
        match &annotation.definition {
            PmiDefinition::Datum { .. } => datums.push(annotation),
            PmiDefinition::DatumSystem { .. } => datum_systems.push(annotation),
            PmiDefinition::Dimension(dim) if dim.dimension == PmiDimensionKind::Diameter => {
                diameters.push((annotation, dim));
            }
            PmiDefinition::GeometricTolerance {
                tolerance: GeometricToleranceKind::Position,
                ..
            } => positions.push(annotation),
            other => {
                losses.push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                    "AP242 Domain Model XML writer does not emit '{}' ({})",
                    annotation.id,
                    pmi_kind_label(other)
                )));
            }
        }
    }

    let mut emitter = PmiEmitter {
        out,
        lookup,
        losses,
        shape_uid_by_target: HashMap::new(),
        shape_counter: 0,
        eer_counter: 0,
        datum_counter: 0,
        datum_feat_counter: 0,
        ds_counter: 0,
        dim_counter: 0,
        gt_counter: 0,
    };

    // Pass 1: Pre-create ShapeElements referenced by DiameterSize / PositionTolerance.
    let mut diam_shape_uids: Vec<(usize, Vec<String>)> = Vec::with_capacity(diameters.len());
    for (idx, (ann, _)) in diameters.iter().enumerate() {
        let mut uids = Vec::new();
        for t in &ann.targets {
            if let Some(tr) = emitter.resolve_target(&ann.id, &t.entity) {
                uids.push(emitter.ensure_shape_element(tr)?);
            }
        }
        diam_shape_uids.push((idx, uids));
    }
    let mut pos_shape_uids: Vec<(usize, Vec<String>)> = Vec::with_capacity(positions.len());
    for (idx, ann) in positions.iter().enumerate() {
        let mut uids = Vec::new();
        for t in &ann.targets {
            if let Some(tr) = emitter.resolve_target(&ann.id, &t.entity) {
                uids.push(emitter.ensure_shape_element(tr)?);
            }
        }
        pos_shape_uids.push((idx, uids));
    }

    // Pass 2: Datums and their DatumFeatures.
    let mut datum_uid_by_ir_id: HashMap<PmiId, String> = HashMap::new();
    for ann in datums {
        let PmiDefinition::Datum { identification } = &ann.definition else {
            continue;
        };
        let Some(label) = identification
            .as_ref()
            .map(NonBlankString::as_str)
            .or(ann.name.as_deref())
            .filter(|s| !s.trim().is_empty())
        else {
            emitter
                .losses
                .push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                    "AP242 Domain Model XML Datum '{}' has no identification label",
                    ann.id
                )));
            continue;
        };
        emitter.datum_counter = emitter
            .datum_counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX datum counter overflow"))?;
        let dat_uid = format!("dat-{}", emitter.datum_counter);
        writeln!(emitter.out, r#"    <Datum uid="{dat_uid}">"#).ok();
        writeln!(
            emitter.out,
            r"      <Identification>{}</Identification>",
            escape_xml_text(label)
        )
        .ok();
        if let Some(name) = ann.name.as_deref().filter(|n| *n != label) {
            writeln!(
                emitter.out,
                r"      <Name><CharacterString>{}</CharacterString></Name>",
                escape_xml_text(name)
            )
            .ok();
        }
        writeln!(emitter.out, r"    </Datum>").ok();

        for t in &ann.targets {
            if let Some(tr) = emitter.resolve_target(&ann.id, &t.entity) {
                emitter.datum_feat_counter = emitter
                    .datum_feat_counter
                    .checked_add(1_usize)
                    .ok_or_else(|| CodecError::malformed("STPX datum feature counter overflow"))?;
                let df_uid = format!("df-feat-{}", emitter.datum_feat_counter);
                writeln!(emitter.out, r#"    <DatumFeature uid="{df_uid}">"#).ok();
                writeln!(emitter.out, r#"      <OfDatum uidRef="{dat_uid}"/>"#).ok();
                emitter.write_eer("      ", &tr)?;
                writeln!(emitter.out, r"    </DatumFeature>").ok();
            }
        }
        datum_uid_by_ir_id.insert(ann.id.clone(), dat_uid);
    }

    // Pass 3: DatumSystems (preserving exact precedence order).
    let mut ds_uid_by_ir_id: HashMap<PmiId, String> = HashMap::new();
    for ann in datum_systems {
        let PmiDefinition::DatumSystem { references } = &ann.definition else {
            continue;
        };
        let mut sorted: Vec<_> = references.iter().enumerate().collect();
        sorted.sort_by_key(|(idx, r)| (r.precedence.get(), *idx));

        let mut emitted_refs = Vec::with_capacity(sorted.len());
        let mut missing_datum = false;
        for (_, r) in sorted {
            let Some(dat_uid) = datum_uid_by_ir_id.get(&r.datum) else {
                missing_datum = true;
                emitter
                    .losses
                    .push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                        "AP242 Domain Model XML DatumSystem '{}' references omitted datum '{}'",
                        ann.id, r.datum
                    )));
                continue;
            };
            emitted_refs.push((r.precedence.get(), dat_uid, &r.modifiers));
        }
        if missing_datum || emitted_refs.is_empty() {
            continue;
        }
        emitter.ds_counter = emitter
            .ds_counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX datum system counter overflow"))?;
        let ds_uid = format!("ds-{}", emitter.ds_counter);
        writeln!(emitter.out, r#"    <DatumSystem uid="{ds_uid}">"#).ok();
        if let Some(name) = ann.name.as_deref() {
            writeln!(
                emitter.out,
                r"      <Name><CharacterString>{}</CharacterString></Name>",
                escape_xml_text(name)
            )
            .ok();
        }
        writeln!(emitter.out, r"      <Constituents>").ok();
        // One element for each compartment; a common datum lists its datums,
        // each with its own modifiers.
        for compartment in emitted_refs.chunk_by(|a, b| a.0 == b.0) {
            let Some(&(prec, ..)) = compartment.first() else {
                continue;
            };
            writeln!(
                emitter.out,
                r#"        <DatumReference precedence="{prec}">"#
            )
            .ok();
            if let [(_, dat_uid, modifiers)] = compartment {
                writeln!(emitter.out, r#"          <Datum uidRef="{dat_uid}"/>"#).ok();
                write_datum_modifiers(&mut emitter, "          ", modifiers, &ann.id);
            } else {
                for (_, dat_uid, modifiers) in compartment {
                    writeln!(emitter.out, r#"          <Datum uidRef="{dat_uid}">"#).ok();
                    write_datum_modifiers(&mut emitter, "            ", modifiers, &ann.id);
                    writeln!(emitter.out, r"          </Datum>").ok();
                }
            }
            writeln!(emitter.out, r"        </DatumReference>").ok();
        }
        writeln!(emitter.out, r"      </Constituents>").ok();
        writeln!(emitter.out, r"    </DatumSystem>").ok();
        ds_uid_by_ir_id.insert(ann.id.clone(), ds_uid);
    }

    // Pass 4: DiameterSize dimensions.
    for (idx, se_uids) in diam_shape_uids {
        let (ann, dim) = diameters[idx];
        let nominal = dim.literal_nominal();
        let Some(nom_val) = nominal else {
            emitter
                .losses
                .push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                    "AP242 Domain Model XML DiameterSize '{}' has no literal length nominal value",
                    ann.id
                )));
            continue;
        };
        if nom_val.quantity != PmiQuantity::Length {
            emitter
                .losses
                .push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                    "AP242 Domain Model XML DiameterSize '{}' has non-length quantity {:?}",
                    ann.id, nom_val.quantity
                )));
            continue;
        }
        emitter.dim_counter = emitter
            .dim_counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX dimension counter overflow"))?;
        let dim_uid = format!("dim-{}", emitter.dim_counter);
        writeln!(emitter.out, r#"    <DiameterSize uid="{dim_uid}">"#).ok();
        if let Some(name) = ann.name.as_deref() {
            writeln!(
                emitter.out,
                r"      <Name><CharacterString>{}</CharacterString></Name>",
                escape_xml_text(name)
            )
            .ok();
        }
        for se_uid in se_uids {
            writeln!(emitter.out, r#"      <Target uidRef="{se_uid}"/>"#).ok();
        }
        writeln!(
            emitter.out,
            r"      <NominalValue>{}</NominalValue>",
            fmt_num(nom_val.value.get())
        )
        .ok();
        let geometry_type = diameter_geometry_type(ir, ann);
        writeln!(
            emitter.out,
            r"      <GeometryType>{geometry_type}</GeometryType>"
        )
        .ok();
        if let Some(tol) = &dim.tolerance {
            if let Some(devs) = tol.deviations() {
                let lo = devs.lower.get();
                let hi = devs.upper.get();
                writeln!(emitter.out, r"      <PlusMinusTolerance>").ok();
                if hi > 0.0 && (lo + hi).abs() <= SYMMETRIC_DEVIATION_EPS {
                    writeln!(
                        emitter.out,
                        r"        <ToleranceValue>{}</ToleranceValue>",
                        fmt_num(hi)
                    )
                    .ok();
                } else {
                    writeln!(
                        emitter.out,
                        r"        <LowerDeviation>{}</LowerDeviation>",
                        fmt_num(lo)
                    )
                    .ok();
                    writeln!(
                        emitter.out,
                        r"        <UpperDeviation>{}</UpperDeviation>",
                        fmt_num(hi)
                    )
                    .ok();
                }
                writeln!(emitter.out, r"      </PlusMinusTolerance>").ok();
            } else {
                emitter
                    .losses
                    .push(StepLossCode::PmiAnnotationReduced.note(format!(
                        "AP242 Domain Model XML DiameterSize '{}' tolerance form is not written",
                        ann.id
                    )));
            }
        }
        if !dim.modifiers.is_empty() {
            let mut emitted_mods = Vec::new();
            for m in &dim.modifiers {
                if let Some(word) = dimension_modifier_word(m, &ann.id, emitter.losses) {
                    emitted_mods.push(word);
                }
            }
            if !emitted_mods.is_empty() {
                writeln!(emitter.out, r"      <Modifiers>").ok();
                for word in emitted_mods {
                    writeln!(
                        emitter.out,
                        r"        <Modifier>{}</Modifier>",
                        escape_xml_text(word)
                    )
                    .ok();
                }
                writeln!(emitter.out, r"      </Modifiers>").ok();
            }
        }
        writeln!(emitter.out, r"    </DiameterSize>").ok();
    }

    // Pass 5: PositionTolerance geometric tolerances.
    for (idx, se_uids) in pos_shape_uids {
        let ann = positions[idx];
        let PmiDefinition::GeometricTolerance {
            magnitude,
            datum_system,
            modifiers,
            displacement,
            maximum_upper,
            composite_of,
            zones,
            ..
        } = &ann.definition
        else {
            continue;
        };
        let Some(mag) = magnitude else {
            emitter
                .losses
                .push(StepLossCode::PmiAnnotationNotWritten.note(format!(
                    "AP242 Domain Model XML PositionTolerance '{}' has no magnitude",
                    ann.id
                )));
            continue;
        };
        if displacement.is_some() || maximum_upper.is_some() || composite_of.is_some() {
            emitter.losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                "AP242 Domain Model XML PositionTolerance '{}' omitted unsupported displacement, maximum_upper, or composite_of fields",
                ann.id
            )));
        }
        emitter.gt_counter = emitter
            .gt_counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX geometric tolerance counter overflow"))?;
        let gt_uid = format!("gt-{}", emitter.gt_counter);
        writeln!(emitter.out, r#"    <PositionTolerance uid="{gt_uid}">"#).ok();
        if let Some(name) = ann.name.as_deref() {
            writeln!(
                emitter.out,
                r"      <Name><CharacterString>{}</CharacterString></Name>",
                escape_xml_text(name)
            )
            .ok();
        }
        for se_uid in se_uids {
            writeln!(emitter.out, r#"      <Target uidRef="{se_uid}"/>"#).ok();
        }
        writeln!(
            emitter.out,
            r"      <Magnitude>{}</Magnitude>",
            fmt_num(mag.get().value.get())
        )
        .ok();
        for zone in zones {
            match &zone.form {
                ToleranceZoneForm::CylindricalOrCircular => {
                    writeln!(
                        emitter.out,
                        r"      <ToleranceZone><Form>cylindrical</Form></ToleranceZone>"
                    )
                    .ok();
                }
                ToleranceZoneForm::Spherical => {
                    writeln!(
                        emitter.out,
                        r"      <ToleranceZone><Form>spherical</Form></ToleranceZone>"
                    )
                    .ok();
                }
                other @ ToleranceZoneForm::Native(_) => {
                    emitter.losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                        "AP242 Domain Model XML PositionTolerance '{}' zone form {other:?} is not written",
                        ann.id
                    )));
                }
            }
        }
        if let Some(ds_ir_id) = datum_system {
            if let Some(ds_uid) = ds_uid_by_ir_id.get(ds_ir_id) {
                writeln!(emitter.out, r#"      <DatumSystem uidRef="{ds_uid}"/>"#).ok();
            } else {
                emitter.losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                    "AP242 Domain Model XML PositionTolerance '{}' references omitted DatumSystem '{ds_ir_id}'",
                    ann.id
                )));
            }
        }
        if !modifiers.is_empty() {
            let mut emitted_mods = Vec::new();
            for modifier in modifiers {
                if let Some(w) = tolerance_modifier_word(modifier, &ann.id, emitter.losses) {
                    emitted_mods.push(w);
                }
            }
            if !emitted_mods.is_empty() {
                writeln!(emitter.out, r"      <Modifiers>").ok();
                for word in emitted_mods {
                    writeln!(
                        emitter.out,
                        r"        <Modifier>{}</Modifier>",
                        escape_xml_text(word)
                    )
                    .ok();
                }
                writeln!(emitter.out, r"      </Modifiers>").ok();
            }
        }
        writeln!(emitter.out, r"    </PositionTolerance>").ok();
    }
    Ok(())
}

fn diameter_geometry_type(ir: &CadIr, ann: &PmiAnnotation) -> &'static str {
    for target in &ann.targets {
        let surface_opt = match &target.entity {
            PmiTarget::Face { face } => ir
                .geometry
                .faces
                .iter()
                .find(|f| f.id == *face)
                .and_then(|f| ir.geometry.surfaces.iter().find(|s| s.id == f.surface)),
            PmiTarget::Surface { surface } => {
                ir.geometry.surfaces.iter().find(|s| s.id == *surface)
            }
            _ => None,
        };
        if let Some(surface) = surface_opt {
            if matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(_)
                )
            ) {
                return "spherical_diameter";
            }
        }
    }
    "circular_or_cylindrical_diameter"
}

fn pmi_kind_label(def: &PmiDefinition) -> &'static str {
    match def {
        PmiDefinition::Datum { .. } => "Datum",
        PmiDefinition::DatumSystem { .. } => "DatumSystem",
        PmiDefinition::Dimension(d) => match d.dimension {
            PmiDimensionKind::Diameter => "DiameterSize",
            _ => "Dimension",
        },
        PmiDefinition::GeometricTolerance { tolerance, .. } => match tolerance {
            GeometricToleranceKind::Position => "PositionTolerance",
            _ => "GeometricTolerance",
        },
        PmiDefinition::Note { .. } => "Note",
        _ => "PmiDefinition",
    }
}

fn native_name_text(name: &cadmpeg_ir::design::names::NativeName) -> Option<&str> {
    match &name.value {
        cadmpeg_ir::design::names::NativeNameValue::Text(text) => Some(text.as_str()),
        _ => None,
    }
}

fn dimension_modifier_word<'a>(
    modifier: &'a DimensionModifier,
    ann_id: &PmiId,
    losses: &mut Vec<LossNote>,
) -> Option<&'a str> {
    match modifier {
        DimensionModifier::Reference => Some("reference"),
        DimensionModifier::Statistical => Some("statistical"),
        DimensionModifier::ControlledRadius => Some("controlled radius"),
        DimensionModifier::Envelope => Some("envelope"),
        DimensionModifier::Independency => Some("independency"),
        DimensionModifier::TheoreticallyExact => Some("theoretically exact"),
        DimensionModifier::Native(name) => {
            if let Some(word) = native_name_text(name) {
                Some(word)
            } else {
                losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                    "AP242 Domain Model XML non-text dimension modifier on '{ann_id}' is not written"
                )));
                None
            }
        }
    }
}

fn datum_modifier_word<'a>(
    modifier: &'a DatumModifier,
    ann_id: &PmiId,
    losses: &mut Vec<LossNote>,
) -> Option<&'a str> {
    match modifier {
        DatumModifier::MaximumMaterialRequirement => Some("MMC"),
        DatumModifier::LeastMaterialRequirement => Some("LMC"),
        DatumModifier::FreeState => Some("FREE STATE"),
        DatumModifier::Basic => Some("BASIC"),
        DatumModifier::Translation => Some("TRANSLATION"),
        DatumModifier::Orientation => Some("ORIENTATION"),
        DatumModifier::Native(name) => {
            if let Some(word) = native_name_text(name) {
                Some(word)
            } else {
                losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                    "AP242 Domain Model XML non-text datum modifier on '{ann_id}' is not written"
                )));
                None
            }
        }
        other => {
            losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                "AP242 Domain Model XML datum modifier {other:?} on '{ann_id}' is not written"
            )));
            None
        }
    }
}

fn tolerance_modifier_word<'a>(
    modifier: &'a ToleranceModifier,
    ann_id: &PmiId,
    losses: &mut Vec<LossNote>,
) -> Option<&'a str> {
    match modifier {
        ToleranceModifier::MaximumMaterialRequirement => Some("MMC"),
        ToleranceModifier::LeastMaterialRequirement => Some("LMC"),
        ToleranceModifier::FreeState => Some("FREE STATE"),
        ToleranceModifier::CommonZone => Some("COMMON ZONE"),
        ToleranceModifier::SeparateZones => Some("SEPARATE ZONES"),
        ToleranceModifier::TangentPlane => Some("TANGENT PLANE"),
        ToleranceModifier::AllAround => Some("ALL AROUND"),
        ToleranceModifier::ProjectedZone { length: None } => Some("PROJECTED ZONE"),
        ToleranceModifier::Native(name) => {
            if let Some(word) = native_name_text(name) {
                Some(word)
            } else {
                losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                    "AP242 Domain Model XML non-text tolerance modifier on '{ann_id}' is not written"
                )));
                None
            }
        }
        other => {
            losses.push(StepLossCode::PmiAnnotationReduced.note(format!(
                "AP242 Domain Model XML tolerance modifier {other:?} on '{ann_id}' is not written"
            )));
            None
        }
    }
}

fn build_part_ir<'a>(ir: &CadIr, def: &'a ProductDefinition, body_index: &BodyIndex<'a>) -> CadIr {
    let mut part_ir = CadIr::empty();
    part_ir.tolerances = ir.tolerances;

    let mut topology = body_index.part(def.bodies.iter().map(UsedRecord::Body));

    // Include any procedural constructions referenced by surfaces or curves.
    let mut proc_surface_ids: BTreeSet<String> = BTreeSet::new();
    let mut pending_ps: Vec<String> = topology
        .surfaces
        .iter()
        .filter_map(|s| match &s.geometry {
            cadmpeg_ir::geometry::SurfaceGeometry::Procedural { construction, .. } => {
                Some(construction.as_str().to_owned())
            }
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(_) => None,
        })
        .collect();
    while let Some(id) = pending_ps.pop() {
        if proc_surface_ids.insert(id.clone()) {
            if let Some(ps) = ir
                .geometry
                .procedural_surfaces
                .iter()
                .find(|p| p.id.as_str() == id)
            {
                topology.procedural_surfaces.push(ps.clone());
            }
        }
    }

    let mut proc_curve_ids: BTreeSet<String> = BTreeSet::new();
    for curve in &topology.curves {
        if let cadmpeg_ir::geometry::CurveGeometry::Procedural { construction, .. } =
            &curve.geometry
        {
            if proc_curve_ids.insert(construction.as_str().to_owned()) {
                if let Some(pc) = ir
                    .geometry
                    .procedural_curves
                    .iter()
                    .find(|p| p.id == *construction)
                {
                    topology.procedural_curves.push(pc.clone());
                }
            }
        }
    }

    part_ir.geometry = topology;

    let mut part_def = ProductDefinition::new(
        def.id.clone(),
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    );
    part_def.kind = def.kind;
    part_def.bodies.clone_from(&def.bodies);
    part_def.source_name.clone_from(&def.source_name);
    part_def.label.clone_from(&def.label);
    part_def.description.clone_from(&def.description);
    part_def.part_number.clone_from(&def.part_number);
    part_def.bom_properties.clone_from(&def.bom_properties);
    part_def.units.clone_from(&def.units);
    part_ir.model.product_definitions.push(part_def);
    part_ir
}

fn build_zip_package(
    root_member_name: &str,
    xml_bytes: &[u8],
    members: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, CodecError> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let zip_err = |err: zip::result::ZipError| {
        CodecError::malformed(format_args!("AP242 XML ZIP package: {err}"))
    };
    let stpa =
        format!("; root file of the STEP archive\n[root files]\nNames = \"{root_member_name}\"\n");
    zip.start_file(STPA_INDEX_NAME, member_options(CompressionMethod::Stored))
        .map_err(zip_err)?;
    zip.write_all(stpa.as_bytes()).map_err(CodecError::from)?;

    zip.start_file(
        root_member_name,
        member_options(CompressionMethod::Deflated),
    )
    .map_err(zip_err)?;
    zip.write_all(xml_bytes).map_err(CodecError::from)?;

    for (path, content) in members {
        zip.start_file(path, member_options(CompressionMethod::Deflated))
            .map_err(zip_err)?;
        zip.write_all(content).map_err(CodecError::from)?;
    }

    Ok(zip.finish().map_err(zip_err)?.into_inner())
}

fn allocate_member_path(
    preferred: Option<&str>,
    def: &ProductDefinition,
    used: &mut BTreeSet<String>,
) -> Result<String, CodecError> {
    let base_path = preferred
        .map(str::trim)
        .filter(|path| is_safe_relative_path(path) && has_part21_extension(path))
        .map_or_else(
            || {
                let raw = def
                    .part_number
                    .as_deref()
                    .or(def.source_name.as_deref())
                    .or(def.label.as_deref())
                    .unwrap_or("part");
                format!(
                    "{DEFAULT_PART_MEMBER_DIR}/{}.stp",
                    sanitize_filename(raw, "part")
                )
            },
            str::to_owned,
        );

    if used.insert(base_path.clone()) {
        return Ok(base_path);
    }
    let (stem, ext) = match base_path.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (base_path.as_str(), ".stp".to_owned()),
    };
    let mut counter = 2_usize;
    loop {
        let candidate = format!("{stem}_{counter}{ext}");
        if used.insert(candidate.clone()) {
            return Ok(candidate);
        }
        counter = counter
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX member path counter overflow"))?;
    }
}

fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path.contains(':')
        || path.contains('?')
        || path.contains('#')
        || path.contains('"')
    {
        return false;
    }
    path.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn has_part21_extension(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("stp")
            || ext.eq_ignore_ascii_case("step")
            || ext.eq_ignore_ascii_case("p21")
    })
}

fn has_stpx_extension(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("stpx"))
}

fn sanitize_filename(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if (ch.is_ascii_whitespace() || ch == '.') && !out.ends_with('_') && !out.is_empty()
        {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn sanitize_xml_id(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn unique_uid(base: &str, used: &mut BTreeSet<String>) -> Result<String, CodecError> {
    if used.insert(base.to_owned()) {
        return Ok(base.to_owned());
    }
    let mut n = 2_usize;
    loop {
        let candidate = format!("{base}-{n}");
        if used.insert(candidate.clone()) {
            return Ok(candidate);
        }
        n = n
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("STPX UID counter overflow"))?;
    }
}

fn fmt_num(value: f64) -> String {
    let cleaned = if value == 0.0 { 0.0 } else { value };
    let mut s = format!("{cleaned}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    s
}

fn write_datum_modifiers(
    emitter: &mut PmiEmitter<'_>,
    indent: &str,
    modifiers: &[DatumModifier],
    annotation: &PmiId,
) {
    if modifiers.is_empty() {
        return;
    }
    writeln!(emitter.out, "{indent}<Modifiers>").ok();
    for modifier in modifiers {
        if let Some(word) = datum_modifier_word(modifier, annotation, emitter.losses) {
            writeln!(
                emitter.out,
                "{indent}  <Modifier>{}</Modifier>",
                escape_xml_text(word)
            )
            .ok();
        }
    }
    writeln!(emitter.out, "{indent}</Modifiers>").ok();
}

fn escape_xml_text(raw: &str) -> String {
    escaped_xml(raw, XmlPlace::Content)
}

fn escape_xml_attr(raw: &str) -> String {
    escaped_xml(raw, XmlPlace::Attribute)
}
