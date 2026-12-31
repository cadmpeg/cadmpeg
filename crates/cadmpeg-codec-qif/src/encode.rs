// SPDX-License-Identifier: Apache-2.0
//! Deterministic ISO 23952 QIF 3.0 XML writer (`CADIR -> QIF`).

use std::fmt::Write as _;

macro_rules! put {
    ($out:expr, $($arg:tt)*) => {{
        // fmt::Write for String is infallible.
        if write!($out, $($arg)*).is_err() {}
    }};
}

macro_rules! putln {
    ($out:expr, $($arg:tt)*) => {{
        // fmt::Write for String is infallible.
        if writeln!($out, $($arg)*).is_err() {}
    }};
}

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::ResolvedWrite, ArenaCoverage, ArenaDisposition, ArenaDispositions,
    DesignArenaDispositions, EncodeInput, ExportBody, NativeDisposition, NativeDispositions,
    ProcessArenaDispositions,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::{NativeNamespace, NativeToken};
use cadmpeg_ir::products::ProductDefinitionKind;
use serde::de::DeserializeOwned;

use crate::dialect::{registry_ids::QIF_3_0, QIF3_NAMESPACE};
use crate::model::{
    QifCharacteristicRecord, QifDatumRecord, QifDocumentRecord, QifExchangeDocument,
    QifFeatureRecord, QifPlan, QifPlanActionKind, QifPlanElement, QifPlanRecord, QifPlanRef,
    QifProductMetaRecord, QifReadingSet, QifResourceRecord, QifResultsRecord, QifRuleGroup,
    QifRuleRecord, QifStatisticsRecord, ALL_ARENAS, ARENA_CHARACTERISTICS, ARENA_DATUMS,
    ARENA_DOCUMENTS, ARENA_FEATURES, ARENA_PLANS, ARENA_PRODUCT_META, ARENA_RESOURCES,
    ARENA_RESULTS, ARENA_RULES, ARENA_STATISTICS,
};
use crate::validate::XMLDSIG_NAMESPACE;

pub(crate) const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: QIF_3_0,
    aliases: &[],
}];

const COVERAGE: ArenaDispositions = {
    use ArenaDisposition::{Omitted, Reported, Written};
    ArenaDispositions {
        bodies: Omitted,
        regions: Omitted,
        shells: Omitted,
        faces: Omitted,
        loops: Omitted,
        coedges: Omitted,
        edges: Omitted,
        vertices: Omitted,
        points: Omitted,
        surfaces: Omitted,
        curves: Omitted,
        subds: Omitted,
        pcurves: Omitted,
        procedural_surfaces: Omitted,
        procedural_curves: Omitted,
        assets: Omitted,
        product_definitions: Written,
        occurrences: Written,
        drawings: Omitted,
        tessellations: Reported,
        appearances: Omitted,
        appearance_bindings: Omitted,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        point_clouds: Reported,
        saved_views: Omitted,
        design: DesignArenaDispositions::uniform(Omitted),
        process: ProcessArenaDispositions::uniform(Omitted),
    }
};

/// Encodes neutral `CadIr` (plus retained `qif` native arenas when present)
/// into a deterministic QIF 3.0 XML document.
pub(crate) fn encode(
    _ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    _resolved: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let exchange = input
        .ir()
        .native
        .own(token)
        .map(reconstruct_exchange_from_native)
        .transpose()?
        .unwrap_or_else(|| synthesize_from_neutral(input.ir()));

    let xml = write_qif_xml(&exchange, input.ir());
    let mut native_dispositions = NativeDispositions::dropped("which the QIF writer does not emit");
    for &arena_name in ALL_ARENAS {
        native_dispositions.arena("qif", arena_name, NativeDisposition::Written);
    }

    let mut body = ExportBody::synthesized(
        xml.into_bytes(),
        input.ir(),
        ArenaCoverage::Declared(COVERAGE),
        native_dispositions,
    );
    body.notes.push(
        "QIF 3.0 XML synthesized from typed QIF exchange records and neutral product structure"
            .to_owned(),
    );
    Ok(body)
}

/// Serializes a [`QifExchangeDocument`] directly to QIF 3.0 XML without going
/// through `CadIr` (used for offline study export with dependencies).
#[cfg(test)]
pub(crate) fn write_exchange_xml(doc: &QifExchangeDocument) -> String {
    let empty_ir = CadIr::empty();
    write_qif_xml(doc, &empty_ir)
}

fn reconstruct_exchange_from_native(
    namespace: &NativeNamespace,
) -> Result<QifExchangeDocument, CodecError> {
    let mut doc = QifExchangeDocument::default();

    if let Some(rec) = first_record::<QifDocumentRecord>(namespace, ARENA_DOCUMENTS)? {
        doc.context = rec.context;
    }
    if let Some(rec) = first_record::<QifProductMetaRecord>(namespace, ARENA_PRODUCT_META)? {
        doc.product_meta = rec.meta;
    }
    if let Some(rec) = first_record::<QifDatumRecord>(namespace, ARENA_DATUMS)? {
        doc.datums = rec.datums;
    }
    if let Some(rec) = first_record::<QifFeatureRecord>(namespace, ARENA_FEATURES)? {
        doc.features = rec.features;
    }
    if let Some(rec) = first_record::<QifCharacteristicRecord>(namespace, ARENA_CHARACTERISTICS)? {
        doc.characteristics = rec.characteristics;
    }
    if let Some(rec) = first_record::<QifResourceRecord>(namespace, ARENA_RESOURCES)? {
        doc.resources = rec.resources;
    }
    if let Some(rec) = first_record::<QifRuleRecord>(namespace, ARENA_RULES)? {
        doc.rules = rec.rules;
    }
    for rec in all_records::<QifPlanRecord>(namespace, ARENA_PLANS)? {
        doc.plans.push(rec.plan);
    }
    for rec in all_records::<QifResultsRecord>(namespace, ARENA_RESULTS)? {
        doc.results.push(rec.results);
    }
    for rec in all_records::<QifStatisticsRecord>(namespace, ARENA_STATISTICS)? {
        doc.statistics.push(rec.study);
    }

    Ok(doc)
}

fn first_record<T: DeserializeOwned>(
    namespace: &NativeNamespace,
    arena_name: &str,
) -> Result<Option<T>, CodecError> {
    let Some(arena) = namespace.arenas().get(arena_name) else {
        return Ok(None);
    };
    let Some(first) = arena.first() else {
        return Ok(None);
    };
    let mut fields = first
        .fields()
        .map_err(|e| CodecError::malformed(format!("QIF native arena `{arena_name}`: {e}")))?;
    fields.insert(
        "id".to_owned(),
        serde_json::Value::String(first.id().to_owned()),
    );
    let val = serde_json::Value::Object(fields);
    let parsed: T = cadmpeg_core::serde_erase::json::from_value(val)
        .map_err(|e| CodecError::malformed(format!("QIF native record `{arena_name}`: {e}")))?;
    Ok(Some(parsed))
}

fn all_records<T: DeserializeOwned>(
    namespace: &NativeNamespace,
    arena_name: &str,
) -> Result<Vec<T>, CodecError> {
    let Some(arena) = namespace.arenas().get(arena_name) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arena.len());
    for record in arena {
        let mut fields = record
            .fields()
            .map_err(|e| CodecError::malformed(format!("QIF native arena `{arena_name}`: {e}")))?;
        fields.insert(
            "id".to_owned(),
            serde_json::Value::String(record.id().to_owned()),
        );
        let val = serde_json::Value::Object(fields);
        let parsed: T = cadmpeg_core::serde_erase::json::from_value(val)
            .map_err(|e| CodecError::malformed(format!("QIF native record `{arena_name}`: {e}")))?;
        out.push(parsed);
    }
    Ok(out)
}

fn synthesize_from_neutral(ir: &CadIr) -> QifExchangeDocument {
    let mut doc = QifExchangeDocument::default();
    doc.context.version_qif = Some("3.0.0".to_owned());
    doc.context.namespace = Some(QIF3_NAMESPACE.to_owned());
    doc.context.linear_si_unit_name = Some("meter".to_owned());
    doc.context.linear_unit_name = Some("mm".to_owned());
    doc.context.linear_conversion_factor = Some(0.001);
    doc.context.angular_unit_name = Some("degree".to_owned());
    doc.context.angular_conversion_factor =
        Some(cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0);

    for (next_id, def) in (1_u64..).zip(&ir.model.product_definitions) {
        let is_assembly = def.kind == Some(ProductDefinitionKind::Assembly);
        doc.product_meta
            .nodes
            .push(crate::model::QifProductNodeMeta {
                id: next_id,
                is_assembly,
                name: def.source_name.clone(),
                qpid: def.bom_properties.get("qif.qpid").cloned(),
                model_number: def.part_number.clone(),
                revision: None,
                description: def.description.clone(),
                body_ids: Vec::new(),
                component_ids: Vec::new(),
                external_ref: None,
            });
    }
    doc
}

fn compute_id_max(doc: &QifExchangeDocument) -> u64 {
    let mut max_id = doc.context.id_max.unwrap_or(0);
    let bump = |m: &mut u64, v: u64| {
        if v > *m {
            *m = v;
        }
    };
    for u in &doc.context.other_units {
        bump(&mut max_id, u.id);
    }
    for s in &doc.context.standards {
        bump(&mut max_id, s.id);
    }
    for e in &doc.context.external_documents {
        bump(&mut max_id, e.id);
    }
    for n in &doc.product_meta.nodes {
        bump(&mut max_id, n.id);
    }
    for c in &doc.product_meta.components {
        bump(&mut max_id, c.id);
    }
    for p in &doc.product_meta.assembly_paths {
        bump(&mut max_id, p.id);
    }
    for d in &doc.datums.definitions {
        bump(&mut max_id, d.id);
    }
    for t in &doc.datums.targets {
        bump(&mut max_id, t.id);
    }
    for drf in &doc.datums.reference_frames {
        bump(&mut max_id, drf.id);
    }
    for f in &doc.features.definitions {
        bump(&mut max_id, f.id);
    }
    for f in &doc.features.nominals {
        bump(&mut max_id, f.id);
    }
    for f in &doc.features.items {
        bump(&mut max_id, f.id);
    }
    for c in &doc.characteristics.definitions {
        bump(&mut max_id, c.id);
    }
    for c in &doc.characteristics.nominals {
        bump(&mut max_id, c.id);
    }
    for c in &doc.characteristics.items {
        bump(&mut max_id, c.id);
    }
    for d in &doc.resources.devices {
        bump(&mut max_id, d.id);
        for cal in &d.calibrations {
            bump(&mut max_id, cal.id);
        }
    }
    for f in &doc.resources.fixtures {
        bump(&mut max_id, f.id);
    }
    for s in &doc.resources.sensors {
        bump(&mut max_id, s.id);
    }
    for r in &doc.resources.rooms {
        bump(&mut max_id, r.id);
    }
    for r in doc
        .rules
        .plan_creation_rules
        .iter()
        .chain(doc.rules.refinement_rules.iter())
    {
        bump(&mut max_id, r.id);
    }
    for p in &doc.plans {
        bump(&mut max_id, p.id);
        for el in &p.elements {
            bump(&mut max_id, el.id);
        }
        for m in &p.action_methods {
            bump(&mut max_id, m.id);
        }
    }
    for res in &doc.results {
        bump(&mut max_id, res.id);
        for ac in &res.actual_components {
            bump(&mut max_id, ac.id);
        }
        for mf in &res.measured_features {
            bump(&mut max_id, mf.id);
        }
        for cm in &res.characteristic_measurements {
            bump(&mut max_id, cm.id);
        }
    }
    for st in &doc.statistics {
        bump(&mut max_id, st.id);
        for sg in &st.subgroups {
            bump(&mut max_id, sg.id);
        }
    }
    max_id.max(1)
}

fn write_qif_xml(doc: &QifExchangeDocument, _ir: &CadIr) -> String {
    let mut out = String::with_capacity(4096);
    let version = doc.context.version_qif.as_deref().unwrap_or("3.0.0");
    let ns = doc.context.namespace.as_deref().unwrap_or(QIF3_NAMESPACE);
    let id_max = compute_id_max(doc);

    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    put!(
        &mut out,
        "<QIFDocument xmlns=\"{}\" versionQIF=\"{}\" idMax=\"{id_max}\"",
        escape_attr(ns),
        escape_attr(version)
    );
    if let Some(rev) = &doc.context.revision {
        put!(&mut out, " revision=\"{}\"", escape_attr(rev));
    }
    out.push_str(">\n");

    let ctx = &doc.context;
    opt_elem(&mut out, 2, "QPId", ctx.qpid.as_deref());
    opt_elem(&mut out, 2, "ReportNumber", ctx.report_number.as_deref());
    if ctx.time_created.is_some() || ctx.revision.is_some() {
        out.push_str("  <Version>\n");
        opt_elem(&mut out, 4, "TimeCreated", ctx.time_created.as_deref());
        opt_elem(&mut out, 4, "Revision", ctx.revision.as_deref());
        out.push_str("  </Version>\n");
    }

    if ctx.header_name.is_some()
        || ctx.header_description.is_some()
        || ctx.application_name.is_some()
        || ctx.author_name.is_some()
        || ctx.header_timestamp.is_some()
        || ctx.header_model_number.is_some()
        || ctx.header_scope.is_some()
    {
        out.push_str("  <Header>\n");
        if ctx.application_name.is_some() || ctx.application_org.is_some() {
            out.push_str("    <Application>\n");
            opt_elem(&mut out, 6, "Name", ctx.application_name.as_deref());
            opt_elem(&mut out, 6, "Organization", ctx.application_org.as_deref());
            out.push_str("    </Application>\n");
        }
        if ctx.author_name.is_some() || ctx.author_org.is_some() {
            out.push_str("    <Author>\n");
            opt_elem(&mut out, 6, "Name", ctx.author_name.as_deref());
            opt_elem(&mut out, 6, "Organization", ctx.author_org.as_deref());
            out.push_str("    </Author>\n");
        }
        opt_elem(&mut out, 4, "Name", ctx.header_name.as_deref());
        opt_elem(
            &mut out,
            4,
            "Description",
            ctx.header_description.as_deref(),
        );
        opt_elem(
            &mut out,
            4,
            "ModelNumber",
            ctx.header_model_number.as_deref(),
        );
        opt_elem(&mut out, 4, "Scope", ctx.header_scope.as_deref());
        opt_elem(&mut out, 4, "TimeStamp", ctx.header_timestamp.as_deref());
        out.push_str("  </Header>\n");
    }

    if !ctx.standards.is_empty() {
        putln!(
            &mut out,
            "  <StandardsDefinitions n=\"{}\">",
            ctx.standards.len()
        );
        for s in &ctx.standards {
            putln!(&mut out, "    <Standard id=\"{}\">", s.id);
            if let Some(org) = &s.organization {
                putln!(&mut out, "      <Organization><StandardsOrganizationEnum>{}</StandardsOrganizationEnum></Organization>",
                    escape_text(org)
                );
            }
            opt_elem(&mut out, 6, "Designator", s.designator.as_deref());
            out.push_str("    </Standard>\n");
        }
        out.push_str("  </StandardsDefinitions>\n");
    }

    // FileUnits
    if ctx.linear_unit_name.is_some()
        || ctx.angular_unit_name.is_some()
        || !ctx.other_units.is_empty()
    {
        out.push_str("  <FileUnits>\n");
        out.push_str("    <PrimaryUnits>\n");
        if ctx.linear_unit_name.is_some() || ctx.linear_conversion_factor.is_some() {
            out.push_str("      <LinearUnit>\n");
            opt_elem(
                &mut out,
                8,
                "SIUnitName",
                ctx.linear_si_unit_name.as_deref().or(Some("meter")),
            );
            opt_elem(&mut out, 8, "UnitName", ctx.linear_unit_name.as_deref());
            if let Some(factor) = ctx.linear_conversion_factor {
                putln!(
                    &mut out,
                    "        <UnitConversion><Factor>{factor}</Factor></UnitConversion>"
                );
            }
            out.push_str("      </LinearUnit>\n");
        }
        if ctx.angular_unit_name.is_some() || ctx.angular_conversion_factor.is_some() {
            out.push_str("      <AngularUnit>\n");
            out.push_str("        <SIUnitName>radian</SIUnitName>\n");
            opt_elem(&mut out, 8, "UnitName", ctx.angular_unit_name.as_deref());
            if let Some(factor) = ctx.angular_conversion_factor {
                putln!(
                    &mut out,
                    "        <UnitConversion><Factor>{factor}</Factor></UnitConversion>"
                );
            }
            out.push_str("      </AngularUnit>\n");
        }
        out.push_str("    </PrimaryUnits>\n");
        if !ctx.other_units.is_empty() {
            putln!(&mut out, "    <OtherUnits n=\"{}\">", ctx.other_units.len());
            for u in &ctx.other_units {
                putln!(&mut out, "      <{} id=\"{}\">", u.kind, u.id);
                opt_elem(&mut out, 8, "SIUnitName", u.si_unit_name.as_deref());
                opt_elem(&mut out, 8, "UnitName", u.unit_name.as_deref());
                if let Some(factor) = u.conversion_factor {
                    putln!(
                        &mut out,
                        "        <UnitConversion><Factor>{factor}</Factor></UnitConversion>"
                    );
                }
                putln!(&mut out, "      </{}>", u.kind);
            }
            out.push_str("    </OtherUnits>\n");
        }
        out.push_str("  </FileUnits>\n");
    }

    if !ctx.external_documents.is_empty() {
        putln!(
            &mut out,
            "  <ExternalQIFDocumentReferences n=\"{}\">",
            ctx.external_documents.len()
        );
        for ext in &ctx.external_documents {
            putln!(
                &mut out,
                "    <ExternalQIFDocumentReference id=\"{}\">",
                ext.id
            );
            opt_elem(&mut out, 6, "QPId", ext.qpid.as_deref());
            opt_elem(&mut out, 6, "URI", ext.uri.as_deref());
            opt_elem(&mut out, 6, "FileName", ext.file_name.as_deref());
            opt_elem(&mut out, 6, "Version", ext.version.as_deref());
            opt_elem(&mut out, 6, "Description", ext.description.as_deref());
            out.push_str("    </ExternalQIFDocumentReference>\n");
        }
        out.push_str("  </ExternalQIFDocumentReferences>\n");
    }

    write_datums(&mut out, doc);
    write_product_meta(&mut out, doc);
    write_features(&mut out, doc);
    write_characteristics(&mut out, doc);
    write_resources(&mut out, doc);
    write_rules(&mut out, doc);
    write_plans(&mut out, &doc.plans);
    write_results(&mut out, doc);
    write_statistics(&mut out, doc);

    if let Some(sig) = &ctx.signature {
        if sig.present {
            let sig_ns = sig.namespace.as_deref().unwrap_or(XMLDSIG_NAMESPACE);
            let id_attr = sig
                .signature_id
                .as_deref()
                .map(|id| format!(" Id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            putln!(
                &mut out,
                "  <Signature xmlns=\"{}\"{id_attr}>",
                escape_attr(sig_ns)
            );
            out.push_str("    <SignedInfo>\n");
            if let Some(sm) = &sig.signature_method {
                putln!(
                    &mut out,
                    "      <SignatureMethod Algorithm=\"{}\"/>",
                    escape_attr(sm)
                );
            }
            for uri in &sig.reference_uris {
                putln!(&mut out, "      <Reference URI=\"{}\">", escape_attr(uri));
                if let Some(dm) = &sig.digest_method {
                    putln!(
                        &mut out,
                        "        <DigestMethod Algorithm=\"{}\"/>",
                        escape_attr(dm)
                    );
                }
                out.push_str("      </Reference>\n");
            }
            out.push_str("    </SignedInfo>\n");
            out.push_str("  </Signature>\n");
        }
    }

    out.push_str("</QIFDocument>\n");
    out
}

fn write_datums(out: &mut String, doc: &QifExchangeDocument) {
    if !doc.datums.definitions.is_empty() {
        putln!(
            out,
            "  <DatumDefinitions n=\"{}\">",
            doc.datums.definitions.len()
        );
        for d in &doc.datums.definitions {
            putln!(out, "    <DatumDefinition id=\"{}\">", d.id);
            opt_elem(out, 6, "QPId", d.qpid.as_deref());
            opt_elem(out, 6, "DatumLabel", d.label.as_deref());
            write_id_list(out, 6, "FeatureNominalIds", &d.feature_nominal_ids);
            write_id_list(out, 6, "DatumTargetIds", &d.target_ids);
            out.push_str("    </DatumDefinition>\n");
        }
        out.push_str("  </DatumDefinitions>\n");
    }
    if !doc.datums.targets.is_empty() {
        putln!(out, "  <DatumTargets n=\"{}\">", doc.datums.targets.len());
        for t in &doc.datums.targets {
            let tag = t.form.as_deref().unwrap_or("DatumTarget");
            putln!(out, "    <{tag} id=\"{}\">", t.id);
            opt_elem(out, 6, "QPId", t.qpid.as_deref());
            opt_elem(out, 6, "DatumTargetLabel", t.label.as_deref());
            opt_id_ref(out, 6, "DatumDefinitionId", t.datum_id);
            opt_id_ref(out, 6, "FeatureNominalId", t.feature_nominal_id);
            putln!(out, "    </{tag}>");
        }
        out.push_str("  </DatumTargets>\n");
    }
    if !doc.datums.reference_frames.is_empty() {
        putln!(
            out,
            "  <DatumReferenceFrames n=\"{}\">",
            doc.datums.reference_frames.len()
        );
        for drf in &doc.datums.reference_frames {
            putln!(out, "    <DatumReferenceFrame id=\"{}\">", drf.id);
            opt_elem(out, 6, "QPId", drf.qpid.as_deref());
            opt_elem(out, 6, "Name", drf.name.as_deref());
            if !drf.datums.is_empty() {
                let mut ordered = drf.datums.clone();
                ordered.sort_by_key(|d| d.precedence);
                putln!(out, "      <Datums n=\"{}\">", ordered.len());
                for d in &ordered {
                    out.push_str("        <Datum>\n");
                    putln!(out, "          <Precedence>{}</Precedence>", d.precedence);
                    putln!(
                        out,
                        "          <SimpleDatum><DatumDefinitionId><Id>{}</Id></DatumDefinitionId>",
                        d.datum_id
                    );
                    opt_elem(out, 12, "MaterialModifier", d.material_condition.as_deref());
                    out.push_str("          </SimpleDatum>\n");
                    for m in &d.modifiers {
                        opt_elem(out, 10, "Modifier", Some(m.as_str()));
                    }
                    out.push_str("        </Datum>\n");
                }
                out.push_str("      </Datums>\n");
            }
            out.push_str("    </DatumReferenceFrame>\n");
        }
        out.push_str("  </DatumReferenceFrames>\n");
    }
}

fn write_product_meta(out: &mut String, doc: &QifExchangeDocument) {
    let pm = &doc.product_meta;
    if pm.nodes.is_empty() && pm.components.is_empty() && pm.assembly_paths.is_empty() {
        return;
    }
    out.push_str("  <Product>\n");
    let parts: Vec<_> = pm.nodes.iter().filter(|n| !n.is_assembly).collect();
    if !parts.is_empty() {
        putln!(out, "    <PartSet n=\"{}\">", parts.len());
        for p in parts {
            putln!(out, "      <Part id=\"{}\">", p.id);
            opt_elem(out, 8, "Name", p.name.as_deref());
            opt_elem(out, 8, "QPId", p.qpid.as_deref());
            opt_elem(out, 8, "ModelNumber", p.model_number.as_deref());
            opt_elem(out, 8, "Version", p.revision.as_deref());
            opt_elem(out, 8, "Description", p.description.as_deref());
            if let Some(ext) = &p.external_ref {
                putln!(out, "        <DefinitionExternal><ExternalFileReference><URI>{}</URI></ExternalFileReference></DefinitionExternal>",
                    escape_text(ext)
                );
            } else {
                out.push_str("        <DefinitionInternal>\n");
                write_id_list(out, 10, "BodyIds", &p.body_ids);
                out.push_str("        </DefinitionInternal>\n");
            }
            out.push_str("      </Part>\n");
        }
        out.push_str("    </PartSet>\n");
    }
    let asms: Vec<_> = pm.nodes.iter().filter(|n| n.is_assembly).collect();
    if !asms.is_empty() {
        putln!(out, "    <AssemblySet n=\"{}\">", asms.len());
        for a in asms {
            putln!(out, "      <Assembly id=\"{}\">", a.id);
            opt_elem(out, 8, "Name", a.name.as_deref());
            opt_elem(out, 8, "QPId", a.qpid.as_deref());
            opt_elem(out, 8, "ModelNumber", a.model_number.as_deref());
            opt_elem(out, 8, "Version", a.revision.as_deref());
            opt_elem(out, 8, "Description", a.description.as_deref());
            if let Some(ext) = &a.external_ref {
                putln!(out, "        <DefinitionExternal><ExternalFileReference><URI>{}</URI></ExternalFileReference></DefinitionExternal>",
                    escape_text(ext)
                );
            } else {
                out.push_str("        <DefinitionInternal>\n");
                write_id_list(out, 10, "ComponentIds", &a.component_ids);
                write_id_list(out, 10, "BodyIds", &a.body_ids);
                out.push_str("        </DefinitionInternal>\n");
            }
            out.push_str("      </Assembly>\n");
        }
        out.push_str("    </AssemblySet>\n");
    }
    if !pm.components.is_empty() {
        putln!(out, "    <ComponentSet n=\"{}\">", pm.components.len());
        for c in &pm.components {
            putln!(out, "      <Component id=\"{}\">", c.id);
            opt_elem(out, 8, "Name", c.name.as_deref());
            opt_elem(out, 8, "QPId", c.qpid.as_deref());
            opt_id_ref(out, 8, "Part", c.target_part_id);
            opt_id_ref(out, 8, "Assembly", c.target_assembly_id);
            opt_id_ref(out, 8, "Transform", c.transform_id);
            if let Some(hidden) = c.hidden {
                putln!(out, "        <Hidden>{hidden}</Hidden>");
            }
            out.push_str("      </Component>\n");
        }
        out.push_str("    </ComponentSet>\n");
    }
    if !pm.assembly_paths.is_empty() {
        putln!(
            out,
            "    <AssemblyPathSet n=\"{}\">",
            pm.assembly_paths.len()
        );
        for p in &pm.assembly_paths {
            putln!(out, "      <AssemblyPath id=\"{}\">", p.id);
            opt_elem(out, 8, "QPId", p.qpid.as_deref());
            opt_elem(out, 8, "Name", p.name.as_deref());
            write_id_list(out, 8, "ComponentIds", &p.component_ids);
            if !p.component_qpids.is_empty() {
                putln!(
                    out,
                    "        <ComponentQPIds n=\"{}\">",
                    p.component_qpids.len()
                );
                for q in &p.component_qpids {
                    opt_elem(out, 10, "QPId", Some(q.as_str()));
                }
                out.push_str("        </ComponentQPIds>\n");
            }
            out.push_str("      </AssemblyPath>\n");
        }
        out.push_str("    </AssemblyPathSet>\n");
    }
    out.push_str("  </Product>\n");
}

fn write_features(out: &mut String, doc: &QifExchangeDocument) {
    let f = &doc.features;
    if f.definitions.is_empty() && f.nominals.is_empty() && f.items.is_empty() {
        return;
    }
    out.push_str("  <Features>\n");
    if !f.definitions.is_empty() {
        putln!(
            out,
            "    <FeatureDefinitions n=\"{}\">",
            f.definitions.len()
        );
        for d in &f.definitions {
            putln!(out, "      <{} id=\"{}\">", d.kind, d.id);
            opt_elem(out, 8, "QPId", d.qpid.as_deref());
            if let Some(size) = d.size {
                putln!(out, "        <Diameter>{size}</Diameter>");
            }
            opt_id_ref(out, 8, "UnitId", d.unit_id);
            opt_elem(out, 8, "UnitName", d.unit_name.as_deref());
            putln!(out, "      </{}>", d.kind);
        }
        out.push_str("    </FeatureDefinitions>\n");
    }
    if !f.nominals.is_empty() {
        putln!(out, "    <FeatureNominals n=\"{}\">", f.nominals.len());
        for n in &f.nominals {
            putln!(out, "      <{} id=\"{}\">", n.kind, n.id);
            opt_elem(out, 8, "QPId", n.qpid.as_deref());
            opt_elem(out, 8, "Name", n.name.as_deref());
            opt_id_ref(out, 8, "FeatureDefinitionId", n.definition_id);
            write_id_list(out, 8, "EntityInternalIds", &n.entity_internal_ids);
            write_external_entities(out, 8, &n.entity_external_ids);
            putln!(out, "      </{}>", n.kind);
        }
        out.push_str("    </FeatureNominals>\n");
    }
    if !f.items.is_empty() {
        putln!(out, "    <FeatureItems n=\"{}\">", f.items.len());
        for it in &f.items {
            putln!(out, "      <{} id=\"{}\">", it.kind, it.id);
            opt_elem(out, 8, "QPId", it.qpid.as_deref());
            opt_elem(out, 8, "Name", it.name.as_deref());
            opt_id_ref(out, 8, "FeatureDefinitionId", it.definition_id);
            opt_id_ref(out, 8, "FeatureNominalId", it.nominal_id);
            opt_id_ref(out, 8, "AssemblyPathId", it.assembly_path_id);
            opt_id_ref(out, 8, "ComponentId", it.component_id);
            write_id_list(out, 8, "EntityInternalIds", &it.entity_internal_ids);
            write_external_entities(out, 8, &it.entity_external_ids);
            putln!(out, "      </{}>", it.kind);
        }
        out.push_str("    </FeatureItems>\n");
    }
    out.push_str("  </Features>\n");
}

fn write_characteristics(out: &mut String, doc: &QifExchangeDocument) {
    let c = &doc.characteristics;
    if c.definitions.is_empty() && c.nominals.is_empty() && c.items.is_empty() {
        return;
    }
    out.push_str("  <Characteristics>\n");
    if let Some(sid) = c.formal_standard_id {
        putln!(
            out,
            "    <FormalStandard><Standard><Id>{sid}</Id></Standard></FormalStandard>"
        );
    }
    if !c.definitions.is_empty() {
        putln!(
            out,
            "    <CharacteristicDefinitions n=\"{}\">",
            c.definitions.len()
        );
        for d in &c.definitions {
            putln!(out, "      <{} id=\"{}\">", d.kind, d.id);
            opt_elem(out, 8, "QPId", d.qpid.as_deref());
            opt_elem(out, 8, "Name", d.name.as_deref());
            if let Some(tol) = d.tolerance_value {
                if let Some(u) = &d.unit_name {
                    putln!(
                        out,
                        "        <ToleranceValue linearUnit=\"{}\">{tol}</ToleranceValue>",
                        escape_attr(u)
                    );
                } else {
                    putln!(out, "        <ToleranceValue>{tol}</ToleranceValue>");
                }
            }
            opt_id_ref(out, 8, "UnitId", d.unit_id);
            opt_elem(out, 8, "UnitName", d.unit_name.as_deref());
            opt_elem(out, 8, "ZoneShape", d.zone_shape.as_deref());
            opt_elem(out, 8, "MaterialCondition", d.material_condition.as_deref());
            opt_id_ref(out, 8, "DatumReferenceFrameId", d.datum_reference_frame_id);
            putln!(out, "      </{}>", d.kind);
        }
        out.push_str("    </CharacteristicDefinitions>\n");
    }
    if !c.nominals.is_empty() {
        putln!(
            out,
            "    <CharacteristicNominals n=\"{}\">",
            c.nominals.len()
        );
        for n in &c.nominals {
            putln!(out, "      <{} id=\"{}\">", n.kind, n.id);
            opt_elem(out, 8, "QPId", n.qpid.as_deref());
            opt_elem(out, 8, "Name", n.name.as_deref());
            opt_id_ref(out, 8, "CharacteristicDefinitionId", n.definition_id);
            if let Some(val) = n.nominal_value {
                putln!(out, "        <TargetValue>{val}</TargetValue>");
            }
            opt_id_ref(out, 8, "UnitId", n.unit_id);
            opt_elem(out, 8, "UnitName", n.unit_name.as_deref());
            opt_id_ref(out, 8, "DatumReferenceFrameId", n.datum_reference_frame_id);
            write_id_list(out, 8, "FeatureNominalIds", &n.feature_nominal_ids);
            write_external_entities(out, 8, &n.external_entity_refs);
            opt_elem(out, 8, "Revision", n.revision.as_deref());
            putln!(out, "      </{}>", n.kind);
        }
        out.push_str("    </CharacteristicNominals>\n");
    }
    if !c.items.is_empty() {
        putln!(out, "    <CharacteristicItems n=\"{}\">", c.items.len());
        for it in &c.items {
            putln!(out, "      <{} id=\"{}\">", it.kind, it.id);
            opt_elem(out, 8, "QPId", it.qpid.as_deref());
            opt_elem(out, 8, "Name", it.name.as_deref());
            opt_id_ref(out, 8, "CharacteristicDefinitionId", it.definition_id);
            opt_id_ref(out, 8, "CharacteristicNominalId", it.nominal_id);
            write_id_list(out, 8, "FeatureItemIds", &it.feature_item_ids);
            opt_id_ref(out, 8, "AssemblyPathId", it.assembly_path_id);
            opt_id_ref(out, 8, "ComponentId", it.component_id);
            opt_elem(out, 8, "Revision", it.revision.as_deref());
            if let Some(kc) = it.key_characteristic {
                putln!(out, "        <KeyCharacteristic>{kc}</KeyCharacteristic>");
            }
            if let Some(ext) = &it.external_item_ref {
                write_external_item(out, 8, ext);
            }
            putln!(out, "      </{}>", it.kind);
        }
        out.push_str("    </CharacteristicItems>\n");
    }
    out.push_str("  </Characteristics>\n");
}

fn write_resources(out: &mut String, doc: &QifExchangeDocument) {
    let r = &doc.resources;
    if r.devices.is_empty() && r.fixtures.is_empty() && r.sensors.is_empty() && r.rooms.is_empty() {
        return;
    }
    out.push_str("  <MeasurementResources>\n");
    if !r.devices.is_empty() {
        putln!(out, "    <MeasurementDevices n=\"{}\">", r.devices.len());
        for d in &r.devices {
            putln!(out, "      <MeasurementDevice id=\"{}\">", d.id);
            opt_elem(out, 8, "QPId", d.qpid.as_deref());
            opt_elem(out, 8, "Name", d.name.as_deref());
            opt_elem(out, 8, "Manufacturer", d.manufacturer.as_deref());
            opt_elem(out, 8, "ModelNumber", d.model_number.as_deref());
            opt_elem(out, 8, "SerialNumber", d.serial_number.as_deref());
            opt_elem(out, 8, "Description", d.description.as_deref());
            if !d.calibrations.is_empty() {
                putln!(out, "        <Calibrations n=\"{}\">", d.calibrations.len());
                for cal in &d.calibrations {
                    putln!(
                        out,
                        "          <Calibration id=\"{}\" isCurrent=\"{}\">",
                        cal.id,
                        cal.is_current
                    );
                    opt_elem(out, 12, "Date", cal.date.as_deref());
                    opt_elem(out, 12, "ValidUntil", cal.valid_until.as_deref());
                    opt_elem(
                        out,
                        12,
                        "CertificateNumber",
                        cal.certificate_number.as_deref(),
                    );
                    if let Some(u) = cal.uncertainty {
                        putln!(out, "            <Uncertainty>{u}</Uncertainty>");
                    }
                    opt_elem(out, 12, "Status", cal.status.as_deref());
                    out.push_str("          </Calibration>\n");
                }
                out.push_str("        </Calibrations>\n");
            }
            out.push_str("      </MeasurementDevice>\n");
        }
        out.push_str("    </MeasurementDevices>\n");
    }
    if !r.fixtures.is_empty() {
        putln!(out, "    <Fixtures n=\"{}\">", r.fixtures.len());
        for f in &r.fixtures {
            putln!(out, "      <Fixture id=\"{}\">", f.id);
            opt_elem(out, 8, "QPId", f.qpid.as_deref());
            opt_elem(out, 8, "Name", f.name.as_deref());
            opt_elem(out, 8, "ModelNumber", f.model_number.as_deref());
            opt_elem(out, 8, "SerialNumber", f.serial_number.as_deref());
            opt_elem(out, 8, "Description", f.description.as_deref());
            out.push_str("      </Fixture>\n");
        }
        out.push_str("    </Fixtures>\n");
    }
    if !r.sensors.is_empty() {
        putln!(out, "    <Sensors n=\"{}\">", r.sensors.len());
        for s in &r.sensors {
            putln!(out, "      <{} id=\"{}\">", s.kind, s.id);
            opt_elem(out, 8, "QPId", s.qpid.as_deref());
            opt_elem(out, 8, "Name", s.name.as_deref());
            opt_elem(out, 8, "ModelNumber", s.model_number.as_deref());
            opt_elem(out, 8, "SerialNumber", s.serial_number.as_deref());
            putln!(out, "      </{}>", s.kind);
        }
        out.push_str("    </Sensors>\n");
    }
    if !r.rooms.is_empty() {
        putln!(out, "    <MeasurementRooms n=\"{}\">", r.rooms.len());
        for room in &r.rooms {
            putln!(out, "      <{} id=\"{}\">", room.kind, room.id);
            opt_elem(out, 8, "QPId", room.qpid.as_deref());
            opt_elem(out, 8, "Name", room.name.as_deref());
            opt_elem(out, 8, "ModelNumber", room.model_number.as_deref());
            opt_elem(out, 8, "SerialNumber", room.serial_number.as_deref());
            putln!(out, "      </{}>", room.kind);
        }
        out.push_str("    </MeasurementRooms>\n");
    }
    out.push_str("  </MeasurementResources>\n");
}

fn write_rules(out: &mut String, doc: &QifExchangeDocument) {
    if doc.rules.plan_creation_rules.is_empty() && doc.rules.refinement_rules.is_empty() {
        return;
    }
    out.push_str("  <Rules>\n");
    if !doc.rules.plan_creation_rules.is_empty() {
        putln!(
            out,
            "    <PlanCreationRules n=\"{}\">",
            doc.rules.plan_creation_rules.len()
        );
        for rg in &doc.rules.plan_creation_rules {
            write_rule_group(out, 6, rg);
        }
        out.push_str("    </PlanCreationRules>\n");
    }
    if !doc.rules.refinement_rules.is_empty() {
        putln!(
            out,
            "    <RefinementRules n=\"{}\">",
            doc.rules.refinement_rules.len()
        );
        for rg in &doc.rules.refinement_rules {
            write_rule_group(out, 6, rg);
        }
        out.push_str("    </RefinementRules>\n");
    }
    out.push_str("  </Rules>\n");
}

fn write_rule_group(out: &mut String, indent: usize, rg: &QifRuleGroup) {
    let pad = " ".repeat(indent);
    putln!(out, "{pad}<{} id=\"{}\">", rg.kind, rg.id);
    opt_elem(out, indent + 2, "QPId", rg.qpid.as_deref());
    opt_elem(out, indent + 2, "Name", rg.name.as_deref());
    opt_elem(out, indent + 2, "Description", rg.description.as_deref());
    for summary in &rg.rules_summary {
        putln!(
            out,
            "{pad}  <Rule><Name>{}</Name></Rule>",
            escape_text(summary)
        );
    }
    putln!(out, "{pad}</{}>", rg.kind);
}

fn write_plans(out: &mut String, plans: &[QifPlan]) {
    let Some(plan) = plans.first() else {
        return;
    };
    putln!(out, "  <Plan id=\"{}\">", plan.id);
    opt_elem(out, 4, "QPId", plan.qpid.as_deref());
    opt_elem(out, 4, "Version", plan.version.as_deref());
    opt_elem(out, 4, "Name", plan.name.as_deref());
    write_id_list(out, 4, "PlanCreationRuleIds", &plan.creation_rule_ids);
    write_id_list(out, 4, "RefinementRuleIds", &plan.refinement_rule_ids);
    if !plan.action_methods.is_empty() {
        putln!(
            out,
            "    <ActionMethods n=\"{}\">",
            plan.action_methods.len()
        );
        for m in &plan.action_methods {
            putln!(
                out,
                "      <ActionMethod id=\"{}\" preferred=\"{}\" selected=\"{}\">",
                m.id,
                m.is_preferred,
                m.selected
            );
            opt_elem(out, 8, "QPId", m.qpid.as_deref());
            opt_elem(out, 8, "Name", m.name.as_deref());
            write_id_list(out, 8, "FixtureIds", &m.fixture_ids);
            write_id_list(out, 8, "MeasurementDeviceIds", &m.device_ids);
            write_id_list(out, 8, "SensorIds", &m.sensor_ids);
            write_id_list(out, 8, "AlternateMethodIds", &m.alternate_method_ids);
            opt_elem(out, 8, "Description", m.description.as_deref());
            out.push_str("      </ActionMethod>\n");
        }
        out.push_str("    </ActionMethods>\n");
    }
    if !plan.elements.is_empty() {
        putln!(out, "    <PlanElements n=\"{}\">", plan.elements.len());
        for el in &plan.elements {
            write_plan_element(out, 6, el);
        }
        out.push_str("    </PlanElements>\n");
    }
    out.push_str("  </Plan>\n");
}

fn write_plan_element(out: &mut String, indent: usize, el: &QifPlanElement) {
    let pad = " ".repeat(indent);
    let tag = match el.action_kind {
        QifPlanActionKind::MeasureFeature => "MeasureFeatureAction",
        QifPlanActionKind::EvaluateCharacteristic => "EvaluateCharacteristicAction",
        QifPlanActionKind::ReEvaluateCharacteristic => "ReEvaluateCharacteristicAction",
        QifPlanActionKind::MeasureEvaluateAll => "MeasureEvaluateAll",
        QifPlanActionKind::MeasureEvaluateSpecified => "MeasureEvaluateSpecified",
        QifPlanActionKind::ActionGroup => "ActionGroup",
        QifPlanActionKind::Container => {
            if el.ordered {
                "OrderedPlanElement"
            } else {
                "UnorderedPlanElement"
            }
        }
    };
    putln!(
        out,
        "{pad}<{tag} id=\"{}\" ordered=\"{}\" reEvaluation=\"{}\">",
        el.id,
        el.ordered,
        el.is_reevaluation
    );
    opt_elem(out, indent + 2, "QPId", el.qpid.as_deref());
    opt_elem(out, indent + 2, "Name", el.name.as_deref());
    write_id_list(
        out,
        indent + 2,
        "CharacteristicItemIds",
        &el.characteristic_item_ids,
    );
    write_id_list(out, indent + 2, "FeatureItemIds", &el.feature_item_ids);
    write_id_list(out, indent + 2, "ActionMethodIds", &el.action_method_ids);
    if let Some(pref) = &el.plan_ref {
        write_plan_ref(out, indent + 2, pref);
    }
    putln!(out, "{pad}</{tag}>");
}

fn write_results(out: &mut String, doc: &QifExchangeDocument) {
    if doc.results.is_empty() {
        return;
    }
    out.push_str("  <Results>\n");
    putln!(
        out,
        "    <MeasurementResultsSet n=\"{}\">",
        doc.results.len()
    );
    for res in &doc.results {
        putln!(
            out,
            "      <MeasurementResults id=\"{}\" reEvaluation=\"{}\">",
            res.id,
            res.is_reevaluation
        );
        opt_elem(out, 8, "QPId", res.qpid.as_deref());
        opt_elem(out, 8, "ReportNumber", res.report_number.as_deref());
        if let Some(pref) = &res.plan_ref {
            write_plan_ref(out, 8, pref);
        }
        if let Some(status) = &res.inspection_status {
            putln!(out, "        <InspectionStatus><InspectionStatusEnum>{}</InspectionStatusEnum></InspectionStatus>",
                escape_text(status)
            );
        }
        if !res.actual_components.is_empty() {
            putln!(
                out,
                "        <ActualComponentSet n=\"{}\">",
                res.actual_components.len()
            );
            for ac in &res.actual_components {
                putln!(out, "          <ActualComponent id=\"{}\">", ac.id);
                opt_elem(out, 12, "QPId", ac.qpid.as_deref());
                opt_elem(out, 12, "SerialNumber", ac.serial_number.as_deref());
                opt_id_ref(out, 12, "PartId", ac.part_id);
                opt_id_ref(out, 12, "ComponentId", ac.component_id);
                opt_id_ref(out, 12, "AssemblyPathId", ac.assembly_path_id);
                opt_elem(out, 12, "Revision", ac.revision.as_deref());
                opt_elem(out, 12, "Status", ac.status.as_deref());
                out.push_str("          </ActualComponent>\n");
            }
            out.push_str("        </ActualComponentSet>\n");
        }
        if !res.measured_features.is_empty() {
            putln!(
                out,
                "        <MeasuredFeatures n=\"{}\">",
                res.measured_features.len()
            );
            for mf in &res.measured_features {
                putln!(out, "          <{} id=\"{}\">", mf.kind, mf.id);
                opt_elem(out, 12, "QPId", mf.qpid.as_deref());
                opt_id_ref(out, 12, "FeatureItemId", mf.feature_item_id);
                if let Some(ext) = &mf.external_item_ref {
                    write_external_item(out, 12, ext);
                }
                opt_id_ref(out, 12, "AssemblyPathId", mf.assembly_path_id);
                opt_id_ref(out, 12, "ActualComponentId", mf.actual_component_id);
                opt_elem(out, 12, "MeasuredTime", mf.measured_time.as_deref());
                write_id_list(out, 12, "ActualDeviceIds", &mf.actual_device_ids);
                putln!(out, "          </{}>", mf.kind);
            }
            out.push_str("        </MeasuredFeatures>\n");
        }
        if !res.characteristic_measurements.is_empty() {
            out.push_str("        <MeasuredCharacteristics>\n");
            putln!(
                out,
                "          <CharacteristicMeasurements n=\"{}\">",
                res.characteristic_measurements.len()
            );
            for cm in &res.characteristic_measurements {
                putln!(
                    out,
                    "            <{} id=\"{}\" reEvaluation=\"{}\">",
                    cm.kind,
                    cm.id,
                    cm.is_reevaluation
                );
                opt_elem(out, 14, "QPId", cm.qpid.as_deref());
                opt_id_ref(out, 14, "CharacteristicItemId", cm.characteristic_item_id);
                if let Some(ext) = &cm.external_item_ref {
                    write_external_item(out, 14, ext);
                }
                opt_id_ref(out, 14, "AssemblyPathId", cm.assembly_path_id);
                opt_id_ref(out, 14, "ActualComponentId", cm.actual_component_id);
                if let Some(val) = cm.value {
                    if let Some(u) = &cm.unit_name {
                        putln!(
                            out,
                            "              <Value linearUnit=\"{}\">{val}</Value>",
                            escape_attr(u)
                        );
                    } else {
                        putln!(out, "              <Value>{val}</Value>");
                    }
                }
                opt_id_ref(out, 14, "UnitId", cm.unit_id);
                opt_elem(out, 14, "UnitName", cm.unit_name.as_deref());
                if let Some(dec) = &cm.reported_decision {
                    putln!(out, "              <Status><CharacteristicStatusEnum>{}</CharacteristicStatusEnum></Status>",
                        escape_text(dec)
                    );
                }
                opt_id_ref(out, 14, "AcquisitionId", cm.acquisition_id);
                opt_elem(out, 14, "MeasuredTime", cm.measured_time.as_deref());
                write_id_list(out, 14, "PlannedDeviceIds", &cm.planned_device_ids);
                write_id_list(out, 14, "ActualDeviceIds", &cm.actual_device_ids);
                write_id_list(out, 14, "FixtureIds", &cm.fixture_ids);
                opt_elem(out, 14, "Revision", cm.revision.as_deref());
                write_id_list(
                    out,
                    14,
                    "FeatureMeasurementIds",
                    &cm.feature_measurement_ids,
                );
                putln!(out, "            </{}>", cm.kind);
            }
            out.push_str("          </CharacteristicMeasurements>\n");
            out.push_str("        </MeasuredCharacteristics>\n");
        }
        out.push_str("      </MeasurementResults>\n");
    }
    out.push_str("    </MeasurementResultsSet>\n");
    out.push_str("  </Results>\n");
}

fn write_statistics(out: &mut String, doc: &QifExchangeDocument) {
    if doc.statistics.is_empty() {
        return;
    }
    out.push_str("  <Statistics>\n");
    putln!(
        out,
        "    <StatisticalStudiesResults n=\"{}\">",
        doc.statistics.len()
    );
    for st in &doc.statistics {
        putln!(out, "      <{} id=\"{}\">", st.kind, st.id);
        opt_elem(out, 8, "QPId", st.qpid.as_deref());
        opt_elem(out, 8, "Name", st.name.as_deref());
        opt_id_ref(out, 8, "PlanId", st.plan_id);
        opt_elem(out, 8, "PlanVersion", st.plan_version.as_deref());
        opt_elem(out, 8, "ReportNumber", st.report_number.as_deref());
        write_id_list(out, 8, "CharacteristicItemIds", &st.characteristic_item_ids);
        write_id_list(out, 8, "PlannedDeviceIds", &st.planned_device_ids);
        write_id_list(out, 8, "ActualDeviceIds", &st.actual_device_ids);
        if !st.device_evidence.is_empty() {
            putln!(
                out,
                "        <DeviceEvidence n=\"{}\">",
                st.device_evidence.len()
            );
            for ev in &st.device_evidence {
                out.push_str("          <Evidence>\n");
                opt_elem(out, 12, "Role", Some(ev.role.as_str()));
                opt_id_ref(out, 12, "DeviceId", ev.device_id);
                opt_elem(out, 12, "DeviceQPId", ev.device_qpid.as_deref());
                opt_id_ref(out, 12, "CalibrationId", ev.calibration_id);
                opt_elem(out, 12, "CalibrationDate", ev.calibration_date.as_deref());
                putln!(out, "            <IsActual>{}</IsActual>", ev.is_actual);
                putln!(out, "            <IsUnknown>{}</IsUnknown>", ev.is_unknown);
                out.push_str("          </Evidence>\n");
            }
            out.push_str("        </DeviceEvidence>\n");
        }
        for rset in &st.reading_sets {
            match rset {
                QifReadingSet::MeasuredValues { values, exclusions } => {
                    out.push_str("        <MeasuredValues>\n");
                    for v in values {
                        let u = v
                            .unit_name
                            .as_deref()
                            .map(|n| format!(" linearUnit=\"{}\"", escape_attr(n)))
                            .unwrap_or_default();
                        let tag = v
                            .observation_tag
                            .as_deref()
                            .map(|t| format!(" tag=\"{}\"", escape_attr(t)))
                            .unwrap_or_default();
                        putln!(out, "          <Value{u}{tag}>{}</Value>", v.value);
                    }
                    if !exclusions.is_empty() {
                        putln!(out, "          <Exclusions n=\"{}\">", exclusions.len());
                        for ex in exclusions {
                            putln!(out, "            <Exclusion index=\"{}\">", ex.index);
                            putln!(out, "              <Index>{}</Index>", ex.index);
                            opt_elem(out, 14, "Reason", ex.reason.as_deref());
                            out.push_str("            </Exclusion>\n");
                        }
                        out.push_str("          </Exclusions>\n");
                    }
                    out.push_str("        </MeasuredValues>\n");
                }
                QifReadingSet::MeasuredIds {
                    measurements,
                    exclusions,
                } => {
                    out.push_str("        <MeasuredIds>\n");
                    for m in measurements {
                        let q = m
                            .measurement_qpid
                            .as_deref()
                            .map(|s| format!(" qpid=\"{}\"", escape_attr(s)))
                            .unwrap_or_default();
                        let v = m
                            .value
                            .map(|val| format!(" value=\"{val}\""))
                            .unwrap_or_default();
                        let u = m
                            .unit_name
                            .as_deref()
                            .map(|s| format!(" linearUnit=\"{}\"", escape_attr(s)))
                            .unwrap_or_default();
                        putln!(out, "          <Id{q}{v}{u}>{}</Id>", m.measurement_id);
                    }
                    if !exclusions.is_empty() {
                        putln!(out, "          <Exclusions n=\"{}\">", exclusions.len());
                        for ex in exclusions {
                            putln!(
                                out,
                                "            <Exclusion measurementId=\"{}\">",
                                ex.measurement_id
                            );
                            opt_id_ref(out, 14, "MeasurementId", Some(ex.measurement_id));
                            opt_elem(out, 14, "MeasurementQPId", ex.measurement_qpid.as_deref());
                            opt_elem(out, 14, "Reason", ex.reason.as_deref());
                            out.push_str("            </Exclusion>\n");
                        }
                        out.push_str("          </Exclusions>\n");
                    }
                    out.push_str("        </MeasuredIds>\n");
                }
            }
        }
        if !st.subgroups.is_empty() {
            putln!(out, "        <Subgroups n=\"{}\">", st.subgroups.len());
            for sg in &st.subgroups {
                putln!(out, "          <Subgroup id=\"{}\">", sg.id);
                opt_elem(out, 12, "QPId", sg.qpid.as_deref());
                opt_elem(out, 12, "Name", sg.name.as_deref());
                write_id_list(out, 12, "MeasurementIds", &sg.measurement_ids);
                if !sg.excluded_ids.is_empty() || !sg.excluded_indices.is_empty() {
                    out.push_str("            <Exclusions>\n");
                    for ex in &sg.excluded_ids {
                        putln!(
                            out,
                            "              <Exclusion measurementId=\"{}\">",
                            ex.measurement_id
                        );
                        opt_id_ref(out, 16, "MeasurementId", Some(ex.measurement_id));
                        opt_elem(out, 16, "Reason", ex.reason.as_deref());
                        out.push_str("              </Exclusion>\n");
                    }
                    for ex in &sg.excluded_indices {
                        putln!(out, "              <Exclusion index=\"{}\">", ex.index);
                        putln!(out, "                <Index>{}</Index>", ex.index);
                        opt_elem(out, 16, "Reason", ex.reason.as_deref());
                        out.push_str("              </Exclusion>\n");
                    }
                    out.push_str("            </Exclusions>\n");
                }
                if !sg.reported_statistics.is_empty() {
                    out.push_str("            <ReportedStatistics>\n");
                    for (k, v) in &sg.reported_statistics {
                        opt_elem(out, 14, k, Some(v.as_str()));
                    }
                    out.push_str("            </ReportedStatistics>\n");
                }
                out.push_str("          </Subgroup>\n");
            }
            out.push_str("        </Subgroups>\n");
        }
        if !st.reported_statistics.is_empty() {
            out.push_str("        <ReportedStatistics>\n");
            for (k, v) in &st.reported_statistics {
                opt_elem(out, 10, k, Some(v.as_str()));
            }
            out.push_str("        </ReportedStatistics>\n");
        }
        putln!(out, "      </{}>", st.kind);
    }
    out.push_str("    </StatisticalStudiesResults>\n");
    out.push_str("  </Statistics>\n");
}

fn write_plan_ref(out: &mut String, indent: usize, pref: &QifPlanRef) {
    let pad = " ".repeat(indent);
    match pref {
        QifPlanRef::Local {
            plan_id,
            plan_element_id,
        } => {
            putln!(out, "{pad}<PlanId><Id>{plan_id}</Id></PlanId>");
            opt_id_ref(out, indent, "PlanElementId", *plan_element_id);
        }
        QifPlanRef::External {
            document_ref_id,
            plan_qpid,
            plan_element_id,
        } => {
            putln!(out, "{pad}<ExternalPlanRef>");
            putln!(
                out,
                "{pad}  <DocumentRefId><Id>{document_ref_id}</Id></DocumentRefId>"
            );
            opt_elem(out, indent + 2, "PlanQPId", plan_qpid.as_deref());
            opt_id_ref(out, indent + 2, "PlanElementId", *plan_element_id);
            putln!(out, "{pad}</ExternalPlanRef>");
        }
    }
}

fn write_external_item(out: &mut String, indent: usize, ext: &crate::model::QifExternalItemRef) {
    let pad = " ".repeat(indent);
    let kind_attr = ext
        .expected_kind
        .as_deref()
        .map(|k| format!(" kind=\"{}\"", escape_attr(k)))
        .unwrap_or_default();
    putln!(out, "{pad}<ExternalItem{kind_attr}>");
    putln!(
        out,
        "{pad}  <DocumentRefId><Id>{}</Id></DocumentRefId>",
        ext.document_ref_id
    );
    putln!(out, "{pad}  <ItemId><Id>{}</Id></ItemId>", ext.item_id);
    opt_elem(out, indent + 2, "QPId", ext.item_qpid.as_deref());
    putln!(out, "{pad}</ExternalItem>");
}

fn write_external_entities(
    out: &mut String,
    indent: usize,
    refs: &[crate::model::QifExternalEntityRef],
) {
    if refs.is_empty() {
        return;
    }
    let pad = " ".repeat(indent);
    putln!(out, "{pad}<EntityExternalIds n=\"{}\">", refs.len());
    for r in refs {
        let schema = r
            .schema_or_standard
            .as_deref()
            .map(|s| format!(" schema=\"{}\"", escape_attr(s)))
            .unwrap_or_default();
        let scope = r
            .scope
            .as_deref()
            .map(|s| format!(" scope=\"{}\"", escape_attr(s)))
            .unwrap_or_default();
        putln!(out, "{pad}  <EntityExternalId{schema}{scope}>");
        opt_id_ref(out, indent + 4, "DocumentRefId", r.document_ref_id);
        opt_elem(out, indent + 4, "EntityId", Some(r.entity_id.as_str()));
        putln!(out, "{pad}  </EntityExternalId>");
    }
    putln!(out, "{pad}</EntityExternalIds>");
}

fn write_id_list(out: &mut String, indent: usize, tag: &str, ids: &[u64]) {
    if ids.is_empty() {
        return;
    }
    let pad = " ".repeat(indent);
    putln!(out, "{pad}<{tag} n=\"{}\">", ids.len());
    for id in ids {
        putln!(out, "{pad}  <Id>{id}</Id>");
    }
    putln!(out, "{pad}</{tag}>");
}

fn opt_id_ref(out: &mut String, indent: usize, tag: &str, id: Option<u64>) {
    if let Some(id) = id {
        let pad = " ".repeat(indent);
        putln!(out, "{pad}<{tag}><Id>{id}</Id></{tag}>");
    }
}

fn opt_elem(out: &mut String, indent: usize, tag: &str, val: Option<&str>) {
    if let Some(v) = val {
        let pad = " ".repeat(indent);
        putln!(out, "{pad}<{tag}>{}</{tag}>", escape_text(v));
    }
}

fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
