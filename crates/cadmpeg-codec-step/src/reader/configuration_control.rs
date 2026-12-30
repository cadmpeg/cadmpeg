// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 reader for AP242 configuration control, revisions,
//! serial-number effectivity, scoped security classifications, delivery
//! manifests and signatures, interface connector versions, person
//! qualifications, approval scopes, and risk consequences (`#5567`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::configuration_control::{
    canonicalize_record, config_control_identity, sha256_hex, validate_configuration_control,
    StepApprovalTargetKind, StepClassificationScope, StepConfigDiagnostic,
    StepConfigurationControlRecord, StepConfigurationDesign, StepConfigurationItem,
    StepConnectorLinkKind, StepConnectorVersionKind, StepDeliveryManifest,
    StepEffectivityTargetKind, StepInspectionBinding, StepInterfaceConnector,
    StepInterfaceVersionLink, StepLinkedDocument, StepManagedOccurrence, StepManagedProduct,
    StepMemberIntegrityStatus, StepOpaqueConfigRecord, StepPackageMember, StepProductVersion,
    StepProductView, StepQualificationAssignment, StepQualifiedPerson, StepRevisionTolerance,
    StepRiskDisposition, StepRiskRecord, StepRiskScopeKind, StepScopedApproval,
    StepScopedClassification, StepSerialEffectivity, StepSignatureVerdict,
    StepSourceSignatureRecord,
};
use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::{RecordExt, ValueExt};

pub(super) struct ConfigurationControlDecodeOutput {
    pub(super) records: Vec<StepConfigurationControlRecord>,
    pub(super) claims: Claims,
    pub(super) losses: Vec<LossNote>,
}

const FORMATION_TYPES: &[&str] = &[
    "PRODUCT_DEFINITION_FORMATION",
    "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE",
];

const VIEW_TYPES: &[&str] = &[
    "PRODUCT_DEFINITION",
    "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS",
];

const EFFECTIVITY_TYPES: &[&str] = &[
    "SERIAL_NUMBERED_EFFECTIVITY",
    "CONFIGURATION_EFFECTIVITY",
    "DATED_EFFECTIVITY",
    "EFFECTIVITY",
];

const E4_GOVERNANCE_ENTITIES: &[&str] = &[
    "QUALIFICATION_TYPE",
    "QUALIFICATION_TYPE_ROLE",
    "APPLIED_QUALIFICATION_TYPE_ASSIGNMENT",
    "QUALIFICATION_TYPE_ASSIGNMENT",
    "RISK_CONSEQUENCE",
    "RISK_PERCEPTION",
    "RISK_ASSESSMENT",
    "RISK_PERCEPTION_FORMATION",
    "INTERFACE_CONNECTOR_DESIGN_TO_PLANNED",
    "INTERFACE_CONNECTOR_DESIGN_TO_REALIZED",
];

fn decode_str(exchange: &Exchange, value: &Value) -> Option<String> {
    match value {
        Value::String(bytes) => exchange.decode_string(bytes).ok(),
        _ => None,
    }
}

fn partial_str(
    exchange: &Exchange,
    record: &RawRecord,
    entity: &str,
    index: usize,
) -> Option<String> {
    record
        .partial(entity)
        .and_then(|p| p.parameters.get(index))
        .and_then(|v| decode_str(exchange, v))
}

fn partial_ref(record: &RawRecord, entity: &str, index: usize) -> Option<u64> {
    record
        .partial(entity)
        .and_then(|p| p.parameters.get(index))
        .and_then(ValueExt::reference)
}

fn partial_refs(record: &RawRecord, entity: &str, index: usize) -> Vec<u64> {
    record
        .partial(entity)
        .and_then(|p| p.parameters.get(index))
        .and_then(ValueExt::list)
        .map(|items| items.iter().filter_map(ValueExt::reference).collect())
        .unwrap_or_default()
}

fn has_partial(record: &RawRecord, entity: &str) -> bool {
    record.partial(entity).is_some()
}

fn has_any_partial(record: &RawRecord, entities: &[&str]) -> bool {
    record
        .partials
        .iter()
        .any(|p| entities.contains(&p.name.as_str()))
}

fn parse_serial(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "*" || trimmed == "$" {
        return None;
    }
    trimmed.parse::<u64>().ok().or_else(|| {
        trimmed
            .strip_prefix("SN")
            .or_else(|| trimmed.strip_prefix("sn"))
            .and_then(|rest| rest.trim().parse::<u64>().ok())
    })
}

fn parse_kv_map(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for part in text.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            map.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    map
}

fn parse_point3(record: &RawRecord) -> Option<[f64; 3]> {
    let coords = record
        .partial("CARTESIAN_POINT")?
        .parameters
        .get(1)?
        .list()?;
    if coords.len() != 3 {
        return None;
    }
    Some([
        coords[0].number()?,
        coords[1].number()?,
        coords[2].number()?,
    ])
}

const MIN_DIRECTION_NORM: f64 = 1.0e-12;

fn parse_direction3(record: &RawRecord) -> Option<[f64; 3]> {
    let ratios = record.partial("DIRECTION")?.parameters.get(1)?.list()?;
    if ratios.len() != 3 {
        return None;
    }
    let mut v = [
        ratios[0].number()?,
        ratios[1].number()?,
        ratios[2].number()?,
    ];
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > MIN_DIRECTION_NORM {
        v[0] /= len;
        v[1] /= len;
        v[2] /= len;
    }
    Some(v)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn placement_matrix(exchange: &Exchange, placement_id: u64, unit_scale: f64) -> [f64; 16] {
    let identity = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let Some(record) = exchange.records().get(placement_id) else {
        return identity;
    };
    let origin = partial_ref(record, "AXIS2_PLACEMENT_3D", 1)
        .and_then(|id| exchange.records().get(id))
        .and_then(parse_point3)
        .map_or([0.0; 3], |p| {
            [p[0] * unit_scale, p[1] * unit_scale, p[2] * unit_scale]
        });
    let z = partial_ref(record, "AXIS2_PLACEMENT_3D", 2)
        .and_then(|id| exchange.records().get(id))
        .and_then(parse_direction3)
        .unwrap_or([0.0, 0.0, 1.0]);
    let x = partial_ref(record, "AXIS2_PLACEMENT_3D", 3)
        .and_then(|id| exchange.records().get(id))
        .and_then(parse_direction3)
        .unwrap_or([1.0, 0.0, 0.0]);
    let y = cross(z, x);
    [
        x[0], y[0], z[0], origin[0], //
        x[1], y[1], z[1], origin[1], //
        x[2], y[2], z[2], origin[2], //
        0.0, 0.0, 0.0, 1.0,
    ]
}

fn declared_schema_supports_e4(exchange: &Exchange) -> bool {
    exchange.primary_schema_object_identifier().as_deref() == Some(&[1, 0, 10303, 442, 7, 1, 4])
}

fn declared_schema_is_ap203_e1(exchange: &Exchange) -> bool {
    exchange
        .schema_identifiers()
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case(StepSchema::Ap203Edition1.file_schema()))
}

fn extract_risk_scope(text: &str) -> StepRiskScopeKind {
    match text.to_ascii_lowercase().as_str() {
        "formation" | "version" | "revision" => StepRiskScopeKind::Formation,
        "product" | "whole_product" => StepRiskScopeKind::Product,
        "occurrence" | "usage" => StepRiskScopeKind::Occurrence,
        _ => StepRiskScopeKind::Other,
    }
}

fn extract_risk_disposition(text: &str) -> StepRiskDisposition {
    match text.to_ascii_lowercase().as_str() {
        "accepted" => StepRiskDisposition::Accepted,
        "mitigated" => StepRiskDisposition::Mitigated,
        "rejected" => StepRiskDisposition::Rejected,
        _ => StepRiskDisposition::Pending,
    }
}

fn extract_member_status(text: &str) -> StepMemberIntegrityStatus {
    match text.to_ascii_lowercase().as_str() {
        "verified" => StepMemberIntegrityStatus::Verified,
        "changed" => StepMemberIntegrityStatus::Changed,
        "missing" => StepMemberIntegrityStatus::Missing,
        _ => StepMemberIntegrityStatus::Unverified,
    }
}

fn extract_connector_version_kind(text: &str) -> StepConnectorVersionKind {
    match text.to_ascii_lowercase().as_str() {
        "planned" => StepConnectorVersionKind::Planned,
        "realized" => StepConnectorVersionKind::Realized,
        _ => StepConnectorVersionKind::Design,
    }
}

fn extract_classification_scope(
    exchange: &Exchange,
    target_ids: &[u64],
) -> StepClassificationScope {
    let mut scope = StepClassificationScope::Unknown;
    for &id in target_ids {
        let Some(rec) = exchange.records().get(id) else {
            continue;
        };
        let candidate = if has_partial(rec, "NEXT_ASSEMBLY_USAGE_OCCURRENCE")
            || has_partial(rec, "PRODUCT_DEFINITION_OCCURRENCE")
        {
            StepClassificationScope::Occurrence
        } else if has_any_partial(rec, FORMATION_TYPES) {
            StepClassificationScope::Formation
        } else if has_any_partial(rec, VIEW_TYPES) {
            StepClassificationScope::View
        } else if has_partial(rec, "PRODUCT") {
            StepClassificationScope::Product
        } else if has_partial(rec, "DOCUMENT") || has_partial(rec, "DOCUMENT_FILE") {
            StepClassificationScope::Document
        } else if has_partial(rec, "EXECUTED_ACTION") || has_partial(rec, "ACTION") {
            StepClassificationScope::Action
        } else {
            StepClassificationScope::Unknown
        };
        if scope == StepClassificationScope::Unknown {
            scope = candidate;
        } else if scope != candidate {
            return StepClassificationScope::Unknown;
        }
    }
    scope
}

fn extract_approval_target_kind(exchange: &Exchange, target_id: u64) -> StepApprovalTargetKind {
    let Some(rec) = exchange.records().get(target_id) else {
        return StepApprovalTargetKind::Other;
    };
    if has_partial(rec, "EXECUTED_ACTION") {
        StepApprovalTargetKind::ExecutedAction
    } else if has_partial(rec, "ACTION_METHOD") {
        StepApprovalTargetKind::ActionMethod
    } else if has_any_partial(rec, FORMATION_TYPES) {
        StepApprovalTargetKind::Formation
    } else if has_any_partial(rec, VIEW_TYPES) {
        StepApprovalTargetKind::View
    } else if has_partial(rec, "DOCUMENT") || has_partial(rec, "DOCUMENT_FILE") {
        StepApprovalTargetKind::Document
    } else {
        StepApprovalTargetKind::Other
    }
}

fn collect_products_and_versions(
    exchange: &Exchange,
    record: &mut StepConfigurationControlRecord,
    prod_id_by_ref: &mut BTreeMap<u64, String>,
    formation_key_by_ref: &mut BTreeMap<u64, (String, String, String)>,
    view_key_by_ref: &mut BTreeMap<u64, (String, String, String, String)>,
) {
    let mut product_ids: Vec<u64> = exchange.entities("PRODUCT").map(|(id, _)| id).collect();
    product_ids.sort_unstable();
    for id in product_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let pid = partial_str(exchange, raw, "PRODUCT", 0).unwrap_or_else(|| format!("#{id}"));
        let name = partial_str(exchange, raw, "PRODUCT", 1).unwrap_or_default();
        let description = partial_str(exchange, raw, "PRODUCT", 2).unwrap_or_default();
        prod_id_by_ref.insert(id, pid.clone());
        record.products.push(StepManagedProduct {
            product_id: pid,
            name,
            description,
        });
    }

    let mut form_ids: Vec<u64> = Vec::new();
    for ty in FORMATION_TYPES {
        form_ids.extend(exchange.entities(ty).map(|(id, _)| id));
    }
    form_ids.sort_unstable();
    form_ids.dedup();
    for id in form_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let partial_name = if has_partial(raw, "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE")
        {
            "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE"
        } else {
            "PRODUCT_DEFINITION_FORMATION"
        };
        let rev_id =
            partial_str(exchange, raw, partial_name, 0).unwrap_or_else(|| format!("#{id}"));
        let description = partial_str(exchange, raw, partial_name, 1).unwrap_or_default();
        let product_id = partial_ref(raw, partial_name, 2)
            .and_then(|pref| prod_id_by_ref.get(&pref).cloned())
            .unwrap_or_default();
        let formation_key = if product_id.is_empty() {
            format!("pdf:{rev_id}")
        } else {
            format!("{product_id}@{rev_id}")
        };
        let release_status = if description.starts_with("release_status=") {
            description
                .strip_prefix("release_status=")
                .map(str::to_owned)
        } else if description.contains("release_status=") {
            parse_kv_map(&description).remove("release_status")
        } else {
            None
        };
        formation_key_by_ref.insert(
            id,
            (formation_key.clone(), product_id.clone(), rev_id.clone()),
        );
        record.versions.push(StepProductVersion {
            formation_key,
            product_id,
            revision_id: rev_id,
            description,
            derived_from_revision: None,
            release_status,
            has_explicit_approval: false,
        });
    }

    // Track formation derivations from PRODUCT_DEFINITION_FORMATION_RELATIONSHIP.
    let mut rel_ids: Vec<u64> = exchange
        .entities("PRODUCT_DEFINITION_FORMATION_RELATIONSHIP")
        .map(|(id, _)| id)
        .collect();
    rel_ids.sort_unstable();
    for id in rel_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let name = partial_str(
            exchange,
            raw,
            "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP",
            1,
        )
        .unwrap_or_default();
        if !name.to_ascii_lowercase().contains("deriv")
            && !name.to_ascii_lowercase().contains("revis")
            && !name.to_ascii_lowercase().contains("super")
        {
            continue;
        }
        let relating = partial_ref(raw, "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP", 3)
            .and_then(|r| formation_key_by_ref.get(&r));
        let related = partial_ref(raw, "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP", 4)
            .and_then(|r| formation_key_by_ref.get(&r));
        if let (Some((_, _, src_rev)), Some((dst_key, _, _))) = (relating, related) {
            if let Some(v) = record
                .versions
                .iter_mut()
                .find(|v| v.formation_key == *dst_key)
            {
                v.derived_from_revision = Some(src_rev.clone());
            }
        }
    }

    let mut view_ids: Vec<u64> = Vec::new();
    for ty in VIEW_TYPES {
        view_ids.extend(exchange.entities(ty).map(|(id, _)| id));
    }
    view_ids.sort_unstable();
    view_ids.dedup();
    for id in view_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let partial_name = if has_partial(raw, "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS") {
            "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS"
        } else {
            "PRODUCT_DEFINITION"
        };
        let vid = partial_str(exchange, raw, partial_name, 0).unwrap_or_else(|| format!("#{id}"));
        let description = partial_str(exchange, raw, partial_name, 1).unwrap_or_default();
        let (formation_key, product_id, rev_id) = partial_ref(raw, partial_name, 2)
            .and_then(|fref| formation_key_by_ref.get(&fref).cloned())
            .unwrap_or_default();
        let (context_name, lifecycle_stage) = partial_ref(raw, partial_name, 3)
            .and_then(|cref| exchange.records().get(cref))
            .map(|ctx_rec| {
                (
                    partial_str(exchange, ctx_rec, "PRODUCT_DEFINITION_CONTEXT", 0)
                        .unwrap_or_default(),
                    partial_str(exchange, ctx_rec, "PRODUCT_DEFINITION_CONTEXT", 2)
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        let view_key = if formation_key.is_empty() {
            format!("pd:{vid}")
        } else {
            format!("{formation_key}:{vid}")
        };
        view_key_by_ref.insert(
            id,
            (
                view_key.clone(),
                formation_key.clone(),
                product_id.clone(),
                rev_id.clone(),
            ),
        );
        record.views.push(StepProductView {
            view_key,
            formation_key,
            product_id,
            revision_id: rev_id,
            context_name,
            lifecycle_stage,
            description,
        });
    }
}

fn collect_config_and_effectivity(
    exchange: &Exchange,
    record: &mut StepConfigurationControlRecord,
    claims: &mut Claims,
    prod_id_by_ref: &BTreeMap<u64, String>,
    formation_key_by_ref: &BTreeMap<u64, (String, String, String)>,
    view_key_by_ref: &BTreeMap<u64, (String, String, String, String)>,
    found_explicit_config: &mut bool,
) {
    let mut cfg_item_by_ref: BTreeMap<u64, String> = BTreeMap::new();
    let mut ci_ids: Vec<u64> = exchange
        .entities("CONFIGURATION_ITEM")
        .map(|(id, _)| id)
        .collect();
    ci_ids.sort_unstable();
    for id in ci_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        *found_explicit_config = true;
        claims.insert(id);
        let item_id =
            partial_str(exchange, raw, "CONFIGURATION_ITEM", 0).unwrap_or_else(|| format!("#{id}"));
        let name = partial_str(exchange, raw, "CONFIGURATION_ITEM", 1).unwrap_or_default();
        let purpose = partial_str(exchange, raw, "CONFIGURATION_ITEM", 4).unwrap_or_default();
        let product_id = partial_ref(raw, "CONFIGURATION_ITEM", 3)
            .and_then(|pref| prod_id_by_ref.get(&pref).cloned());
        cfg_item_by_ref.insert(id, item_id.clone());
        record.configuration_items.push(StepConfigurationItem {
            item_id,
            name,
            purpose,
            product_id,
        });
    }

    let mut cfg_design_by_ref: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
    let mut cd_ids: Vec<u64> = exchange
        .entities("CONFIGURATION_DESIGN")
        .map(|(id, _)| id)
        .collect();
    cd_ids.sort_unstable();
    for id in cd_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        *found_explicit_config = true;
        claims.insert(id);
        let config_item_id = partial_ref(raw, "CONFIGURATION_DESIGN", 0)
            .and_then(|cref| cfg_item_by_ref.get(&cref).cloned())
            .unwrap_or_default();
        let design_ref = partial_ref(raw, "CONFIGURATION_DESIGN", 1);
        let (formation_key, product_id, revision_id) = design_ref
            .and_then(|dref| formation_key_by_ref.get(&dref).cloned())
            .or_else(|| {
                design_ref
                    .and_then(|dref| view_key_by_ref.get(&dref))
                    .map(|(_, fk, pid, rev)| (fk.clone(), pid.clone(), rev.clone()))
            })
            .unwrap_or_default();
        let design_key = format!("{config_item_id}->{formation_key}");
        cfg_design_by_ref.insert(
            id,
            (
                config_item_id.clone(),
                formation_key.clone(),
                revision_id.clone(),
            ),
        );
        record.configuration_designs.push(StepConfigurationDesign {
            design_key,
            config_item_id,
            formation_key,
            revision_id,
            product_id,
        });
    }

    // Map APPLIED_EFFECTIVITY_ASSIGNMENT target lists by effectivity record ID.
    let mut targets_by_eff: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut aea_ids: Vec<u64> = exchange
        .entities("APPLIED_EFFECTIVITY_ASSIGNMENT")
        .map(|(id, _)| id)
        .collect();
    aea_ids.sort_unstable();
    for id in aea_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        *found_explicit_config = true;
        claims.insert(id);
        let Some(eff_ref) = partial_ref(raw, "APPLIED_EFFECTIVITY_ASSIGNMENT", 0) else {
            record.diagnostics.push(StepConfigDiagnostic::new(
                "configuration.missing-target",
                format!(
                    "APPLIED_EFFECTIVITY_ASSIGNMENT #{id} is missing its effectivity reference"
                ),
                vec![format!("#{id}")],
            ));
            continue;
        };
        if exchange.records().get(eff_ref).is_none() {
            record.diagnostics.push(StepConfigDiagnostic::new(
                "configuration.missing-target",
                format!(
                    "APPLIED_EFFECTIVITY_ASSIGNMENT #{id} references missing effectivity #{eff_ref}"
                ),
                vec![format!("#{id}"), format!("#{eff_ref}")],
            ));
            continue;
        }
        let items = partial_refs(raw, "APPLIED_EFFECTIVITY_ASSIGNMENT", 2);
        let fallback_items = if items.is_empty() {
            partial_refs(raw, "APPLIED_EFFECTIVITY_ASSIGNMENT", 1)
        } else {
            items
        };
        targets_by_eff
            .entry(eff_ref)
            .or_default()
            .extend(fallback_items);
    }

    let mut eff_ids: Vec<u64> = Vec::new();
    for ty in EFFECTIVITY_TYPES {
        eff_ids.extend(exchange.entities(ty).map(|(id, _)| id));
    }
    eff_ids.sort_unstable();
    eff_ids.dedup();
    for id in eff_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        if !has_partial(raw, "SERIAL_NUMBERED_EFFECTIVITY")
            && !has_partial(raw, "CONFIGURATION_EFFECTIVITY")
            && !targets_by_eff.contains_key(&id)
        {
            continue;
        }
        *found_explicit_config = true;
        claims.insert(id);
        let effectivity_id = partial_str(exchange, raw, "EFFECTIVITY", 0)
            .or_else(|| partial_str(exchange, raw, "SERIAL_NUMBERED_EFFECTIVITY", 0))
            .or_else(|| partial_str(exchange, raw, "CONFIGURATION_EFFECTIVITY", 0))
            .unwrap_or_else(|| format!("#{id}"));
        let (effectivity_kind, start_serial, end_serial, raw_interval, config_item_id, direct_cfg) =
            if has_partial(raw, "SERIAL_NUMBERED_EFFECTIVITY") {
                let is_complex = raw.partials.len() > 1;
                let s_idx = usize::from(!is_complex);
                let e_idx = s_idx + 1;
                let start_s = partial_str(exchange, raw, "SERIAL_NUMBERED_EFFECTIVITY", s_idx);
                let end_s = partial_str(exchange, raw, "SERIAL_NUMBERED_EFFECTIVITY", e_idx);
                let start = start_s.as_deref().and_then(parse_serial);
                let end = end_s.as_deref().and_then(parse_serial);
                let raw_iv = Some(format!(
                    "{}..{}",
                    start_s.as_deref().unwrap_or("*"),
                    end_s.as_deref().unwrap_or("*")
                ));
                ("serial_numbered".to_owned(), start, end, raw_iv, None, None)
            } else if has_partial(raw, "CONFIGURATION_EFFECTIVITY") {
                let cfg_ref = partial_ref(raw, "CONFIGURATION_EFFECTIVITY", 1)
                    .or_else(|| partial_ref(raw, "CONFIGURATION_EFFECTIVITY", 0));
                let cfg_item = cfg_ref
                    .and_then(|r| cfg_design_by_ref.get(&r))
                    .map(|(ci, _, _)| ci.clone());
                let kv = parse_kv_map(&effectivity_id);
                let start = kv.get("start").and_then(|s| parse_serial(s));
                let end = kv.get("end").and_then(|s| parse_serial(s));
                (
                    "configuration".to_owned(),
                    start,
                    end,
                    Some(effectivity_id.clone()),
                    cfg_item,
                    cfg_ref,
                )
            } else {
                ("effectivity".to_owned(), None, None, None, None, None)
            };

        let mut target_refs = targets_by_eff.remove(&id).unwrap_or_default();
        if let Some(dcfg) = direct_cfg {
            target_refs.push(dcfg);
        }
        let mut target_kind = StepEffectivityTargetKind::Missing;
        let mut resolved_formation_key = None;
        let mut resolved_revision_id = None;
        let mut resolved_target_labels = Vec::new();
        let mut is_missing_target = target_refs.is_empty();

        for tref in target_refs {
            if let Some((fk, _, rev)) = formation_key_by_ref.get(&tref) {
                target_kind = StepEffectivityTargetKind::Formation;
                resolved_formation_key = Some(fk.clone());
                resolved_revision_id = Some(rev.clone());
                resolved_target_labels.push(fk.clone());
            } else if let Some((vk, fk, _, rev)) = view_key_by_ref.get(&tref) {
                target_kind = StepEffectivityTargetKind::View;
                resolved_formation_key = Some(fk.clone());
                resolved_revision_id = Some(rev.clone());
                resolved_target_labels.push(vk.clone());
            } else if let Some((_, fk, rev)) = cfg_design_by_ref.get(&tref) {
                target_kind = StepEffectivityTargetKind::ConfigurationDesign;
                resolved_formation_key = Some(fk.clone());
                resolved_revision_id = Some(rev.clone());
                resolved_target_labels.push(fk.clone());
            } else if exchange
                .records()
                .get(tref)
                .is_some_and(|r| has_partial(r, "NEXT_ASSEMBLY_USAGE_OCCURRENCE"))
            {
                target_kind = StepEffectivityTargetKind::Occurrence;
                resolved_target_labels.push(format!("#{tref}"));
            } else {
                is_missing_target = true;
                resolved_target_labels.push(format!("#{tref}"));
            }
        }

        record.effectivities.push(StepSerialEffectivity {
            effectivity_id,
            effectivity_kind,
            start_serial,
            end_serial,
            raw_interval,
            config_item_id,
            target_kind,
            target_refs: resolved_target_labels,
            resolved_formation_key,
            resolved_revision_id,
            is_missing_target,
        });
    }
}

fn collect_occurrences(
    exchange: &Exchange,
    record: &mut StepConfigurationControlRecord,
    view_key_by_ref: &BTreeMap<u64, (String, String, String, String)>,
    unit_scale: f64,
) {
    // Map NAUO placement transforms via PRODUCT_DEFINITION_SHAPE -> CONTEXT_DEPENDENT_SHAPE_REPRESENTATION.
    let mut placement_by_nauo: BTreeMap<u64, [f64; 16]> = BTreeMap::new();
    let mut pds_to_nauo: BTreeMap<u64, u64> = BTreeMap::new();
    for (id, raw) in exchange.entities("PRODUCT_DEFINITION_SHAPE") {
        if let Some(def_ref) = partial_ref(raw, "PRODUCT_DEFINITION_SHAPE", 2) {
            if exchange
                .records()
                .get(def_ref)
                .is_some_and(|r| has_partial(r, "NEXT_ASSEMBLY_USAGE_OCCURRENCE"))
            {
                pds_to_nauo.insert(id, def_ref);
            }
        }
    }
    for (_, raw) in exchange.entities("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
        let Some(rr_ref) = partial_ref(raw, "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", 0) else {
            continue;
        };
        let Some(pds_ref) = partial_ref(raw, "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", 1) else {
            continue;
        };
        let Some(&nauo_id) = pds_to_nauo.get(&pds_ref) else {
            continue;
        };
        let Some(rr) = exchange.records().get(rr_ref) else {
            continue;
        };
        let Some(idt_ref) = partial_ref(rr, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION", 0)
            .or_else(|| partial_ref(rr, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION", 4))
        else {
            continue;
        };
        let Some(idt) = exchange.records().get(idt_ref) else {
            continue;
        };
        if let Some(target_pl) = partial_ref(idt, "ITEM_DEFINED_TRANSFORMATION", 3) {
            placement_by_nauo.insert(nauo_id, placement_matrix(exchange, target_pl, unit_scale));
        }
    }

    let mut nauo_ids: Vec<u64> = exchange
        .entities("NEXT_ASSEMBLY_USAGE_OCCURRENCE")
        .map(|(id, _)| id)
        .collect();
    nauo_ids.sort_unstable();
    for id in nauo_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let occ_id = partial_str(exchange, raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 0)
            .unwrap_or_else(|| format!("#{id}"));
        let name =
            partial_str(exchange, raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 1).unwrap_or_default();
        let desc =
            partial_str(exchange, raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 2).unwrap_or_default();
        let parent_view_key = partial_ref(raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 3)
            .and_then(|r| view_key_by_ref.get(&r))
            .map(|(vk, _, _, _)| vk.clone())
            .unwrap_or_default();
        let (related_view_key, part_number) = partial_ref(raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 4)
            .and_then(|r| view_key_by_ref.get(&r))
            .map(|(vk, _, pid, _)| (vk.clone(), pid.clone()))
            .unwrap_or_default();
        let ref_des = partial_str(exchange, raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 5);
        let physical_item_id = parse_kv_map(&desc).remove("physical_item");
        let transform = placement_by_nauo.get(&id).copied().unwrap_or([
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ]);
        record.occurrences.push(StepManagedOccurrence {
            occurrence_id: occ_id,
            parent_view_key,
            related_view_key,
            name,
            reference_designator: ref_des,
            part_number,
            transform,
            physical_item_id,
        });
    }
}

fn collect_documents_and_inspections(
    exchange: &Exchange,
    record: &mut StepConfigurationControlRecord,
    formation_key_by_ref: &BTreeMap<u64, (String, String, String)>,
    view_key_by_ref: &BTreeMap<u64, (String, String, String, String)>,
    action_id_by_ref: &mut BTreeMap<u64, String>,
    found_explicit_config: &mut bool,
) {
    let mut doc_bindings: BTreeMap<u64, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for (_, raw) in exchange.entities("APPLIED_DOCUMENT_REFERENCE") {
        let Some(doc_ref) = partial_ref(raw, "APPLIED_DOCUMENT_REFERENCE", 0) else {
            continue;
        };
        let entry = doc_bindings.entry(doc_ref).or_default();
        for item in partial_refs(raw, "APPLIED_DOCUMENT_REFERENCE", 2) {
            if let Some((fk, _, _)) = formation_key_by_ref.get(&item) {
                entry.0.push(fk.clone());
            } else if let Some((vk, _, _, _)) = view_key_by_ref.get(&item) {
                entry.1.push(vk.clone());
            }
        }
    }

    let mut doc_ids: Vec<u64> = exchange
        .entities("DOCUMENT")
        .chain(exchange.entities("DOCUMENT_FILE"))
        .map(|(id, _)| id)
        .collect();
    doc_ids.sort_unstable();
    doc_ids.dedup();
    for id in doc_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let doc_id = partial_str(exchange, raw, "DOCUMENT", 0)
            .or_else(|| partial_str(exchange, raw, "DOCUMENT_FILE", 0))
            .unwrap_or_else(|| format!("#{id}"));
        let name = partial_str(exchange, raw, "DOCUMENT", 1)
            .or_else(|| partial_str(exchange, raw, "DOCUMENT_FILE", 1))
            .unwrap_or_default();
        let desc = partial_str(exchange, raw, "DOCUMENT", 2)
            .or_else(|| partial_str(exchange, raw, "DOCUMENT_FILE", 2))
            .unwrap_or_default();
        let kv = parse_kv_map(&desc);
        let is_released = kv
            .get("status")
            .is_some_and(|s| s.eq_ignore_ascii_case("released"));
        let revision = kv.get("rev").cloned();
        let (bound_formation_keys, bound_view_keys) = doc_bindings.remove(&id).unwrap_or_default();
        if is_released || !bound_formation_keys.is_empty() {
            record.documents.push(StepLinkedDocument {
                doc_id,
                doc_kind: if has_partial(raw, "DOCUMENT_FILE") {
                    "document_file".to_owned()
                } else {
                    "document".to_owned()
                },
                name,
                revision,
                is_released,
                bound_formation_keys,
                bound_view_keys,
            });
        }
    }

    // Decode action methods and executed inspection actions.
    let mut method_name_by_ref: BTreeMap<u64, String> = BTreeMap::new();
    for (id, raw) in exchange.entities("ACTION_METHOD") {
        let mname =
            partial_str(exchange, raw, "ACTION_METHOD", 0).unwrap_or_else(|| format!("#{id}"));
        method_name_by_ref.insert(id, mname);
    }

    let mut action_targets: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (_, raw) in exchange.entities("APPLIED_ACTION_ASSIGNMENT") {
        if let Some(aref) = partial_ref(raw, "APPLIED_ACTION_ASSIGNMENT", 0) {
            action_targets.entry(aref).or_default().extend(partial_refs(
                raw,
                "APPLIED_ACTION_ASSIGNMENT",
                2,
            ));
        }
    }

    let mut exec_ids: Vec<u64> = exchange
        .entities("EXECUTED_ACTION")
        .map(|(id, _)| id)
        .collect();
    exec_ids.sort_unstable();
    for id in exec_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let name =
            partial_str(exchange, raw, "EXECUTED_ACTION", 0).unwrap_or_else(|| format!("#{id}"));
        let desc = partial_str(exchange, raw, "EXECUTED_ACTION", 1).unwrap_or_default();
        let method_id = partial_ref(raw, "EXECUTED_ACTION", 2)
            .and_then(|mref| method_name_by_ref.get(&mref).cloned());
        let kv = parse_kv_map(&desc);
        let result_summary = kv.get("result").cloned().unwrap_or(desc);
        let mut formation_key = None;
        let mut revision_id = None;
        let mut occurrence_id = None;
        if let Some(targets) = action_targets.get(&id) {
            for &tref in targets {
                if let Some((fk, _, rev)) = formation_key_by_ref.get(&tref) {
                    formation_key = Some(fk.clone());
                    revision_id = Some(rev.clone());
                } else if let Some((_, fk, _, rev)) = view_key_by_ref.get(&tref) {
                    formation_key = Some(fk.clone());
                    revision_id = Some(rev.clone());
                } else if let Some(occ_raw) = exchange.records().get(tref) {
                    if has_partial(occ_raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
                        occurrence_id =
                            partial_str(exchange, occ_raw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 0);
                    }
                }
            }
        }
        action_id_by_ref.insert(id, name.clone());
        *found_explicit_config = true;
        if let Some(existing) = record
            .inspections
            .iter_mut()
            .find(|i| i.inspection_id == name)
            .filter(|i| {
                i.formation_key.is_none()
                    || formation_key.is_none()
                    || i.formation_key == formation_key
            })
        {
            if existing.formation_key.is_none() {
                existing.formation_key = formation_key;
            }
            if existing.revision_id.is_none() {
                existing.revision_id = revision_id;
            }
            if existing.occurrence_id.is_none() {
                existing.occurrence_id = occurrence_id;
            }
            if existing.method_id.is_none() {
                existing.method_id = method_id;
            }
        } else {
            record.inspections.push(StepInspectionBinding {
                inspection_id: name.clone(),
                name,
                is_executed: true,
                method_id,
                formation_key,
                revision_id,
                occurrence_id,
                result_summary,
            });
        }
    }
}

fn collect_bore_tolerances(
    exchange: &Exchange,
    record: &mut StepConfigurationControlRecord,
    formation_key_by_ref: &BTreeMap<u64, (String, String, String)>,
    view_key_by_ref: &BTreeMap<u64, (String, String, String, String)>,
    unit_scale: f64,
    found_explicit_config: &mut bool,
) {
    let mut tol_ids: Vec<u64> = exchange
        .entities("POSITION_TOLERANCE")
        .map(|(id, _)| id)
        .collect();
    tol_ids.sort_unstable();
    for id in tol_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let name = partial_str(exchange, raw, "POSITION_TOLERANCE", 0)
            .or_else(|| partial_str(exchange, raw, "GEOMETRIC_TOLERANCE", 0))
            .unwrap_or_else(|| format!("#{id}"));
        let desc = partial_str(exchange, raw, "POSITION_TOLERANCE", 1)
            .or_else(|| partial_str(exchange, raw, "GEOMETRIC_TOLERANCE", 1))
            .unwrap_or_default();
        let kv = parse_kv_map(&desc);
        let Some(feature_name) = kv.get("feature").cloned() else {
            continue;
        };
        let value_mm = partial_ref(raw, "POSITION_TOLERANCE", 2)
            .or_else(|| partial_ref(raw, "GEOMETRIC_TOLERANCE", 2))
            .and_then(|mref| exchange.records().get(mref))
            .and_then(|mraw| {
                mraw.partial("LENGTH_MEASURE_WITH_UNIT")
                    .or_else(|| mraw.partial("MEASURE_WITH_UNIT"))
                    .and_then(|p| p.parameters.first())
                    .and_then(ValueExt::typed_number)
            })
            .map_or(0.0, |v| v * unit_scale);
        let target_ref = partial_ref(raw, "POSITION_TOLERANCE", 3)
            .or_else(|| partial_ref(raw, "GEOMETRIC_TOLERANCE", 3));
        let (formation_key, revision_id) = target_ref
            .and_then(|tref| formation_key_by_ref.get(&tref))
            .map(|(fk, _, rev)| (fk.clone(), rev.clone()))
            .or_else(|| {
                target_ref
                    .and_then(|tref| view_key_by_ref.get(&tref))
                    .map(|(_, fk, _, rev)| (fk.clone(), rev.clone()))
            })
            .unwrap_or_else(|| {
                (
                    kv.get("formation").cloned().unwrap_or_default(),
                    kv.get("rev").cloned().unwrap_or_default(),
                )
            });
        *found_explicit_config = true;
        record.bore_tolerances.push(StepRevisionTolerance {
            tolerance_id: name,
            feature_name,
            formation_key,
            revision_id,
            tolerance_kind: "position".to_owned(),
            value_mm,
        });
    }
}

fn collect_security_and_delivery(
    input: &[u8],
    exchange: &Exchange,
    record: &mut StepConfigurationControlRecord,
    found_explicit_config: &mut bool,
) {
    // Map optional responsible person/org role assignments pointing at security classifications.
    let mut role_by_target: BTreeMap<u64, (String, String)> = BTreeMap::new();
    for (_, raw) in exchange.entities("APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT") {
        let Some(pao_ref) = partial_ref(raw, "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT", 0)
        else {
            continue;
        };
        let role_name = partial_ref(raw, "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT", 1)
            .and_then(|rref| exchange.records().get(rref))
            .and_then(|rraw| partial_str(exchange, rraw, "PERSON_AND_ORGANIZATION_ROLE", 0))
            .unwrap_or_default();
        let actor_id = exchange
            .records()
            .get(pao_ref)
            .and_then(|pao| partial_ref(pao, "PERSON_AND_ORGANIZATION", 0))
            .and_then(|pref| exchange.records().get(pref))
            .and_then(|praw| partial_str(exchange, praw, "PERSON", 0))
            .unwrap_or_else(|| format!("#{pao_ref}"));
        for item in partial_refs(raw, "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT", 2) {
            role_by_target.insert(item, (role_name.clone(), actor_id.clone()));
        }
    }

    let mut asgn_ids: Vec<u64> = exchange
        .entities("APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT")
        .chain(exchange.entities("CC_DESIGN_SECURITY_CLASSIFICATION"))
        .map(|(id, _)| id)
        .collect();
    asgn_ids.sort_unstable();
    asgn_ids.dedup();
    for id in asgn_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let entity = if has_partial(raw, "APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT") {
            "APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT"
        } else {
            "CC_DESIGN_SECURITY_CLASSIFICATION"
        };
        let Some(sc_ref) = partial_ref(raw, entity, 0) else {
            continue;
        };
        let Some(sc_raw) = exchange.records().get(sc_ref) else {
            continue;
        };
        let sc_name = partial_str(exchange, sc_raw, "SECURITY_CLASSIFICATION", 0)
            .unwrap_or_else(|| format!("#{sc_ref}"));
        let purpose =
            partial_str(exchange, sc_raw, "SECURITY_CLASSIFICATION", 1).unwrap_or_default();
        let level = partial_ref(sc_raw, "SECURITY_CLASSIFICATION", 2)
            .and_then(|lref| exchange.records().get(lref))
            .and_then(|lraw| partial_str(exchange, lraw, "SECURITY_CLASSIFICATION_LEVEL", 0))
            .unwrap_or_default();
        let item_refs = partial_refs(raw, entity, 1);
        let scope_kind = extract_classification_scope(exchange, &item_refs);
        let target_ids: Vec<String> = item_refs
            .iter()
            .map(|&tref| {
                exchange
                    .records()
                    .get(tref)
                    .and_then(|traw| {
                        partial_str(exchange, traw, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 0)
                            .or_else(|| partial_str(exchange, traw, "PRODUCT", 0))
                            .or_else(|| {
                                partial_str(exchange, traw, "PRODUCT_DEFINITION_FORMATION", 0)
                            })
                            .or_else(|| partial_str(exchange, traw, "PRODUCT_DEFINITION", 0))
                    })
                    .unwrap_or_else(|| format!("#{tref}"))
            })
            .collect();
        let (responsible_role, responsible_actor_id) = role_by_target
            .get(&sc_ref)
            .cloned()
            .map_or((None, None), |(r, a)| (Some(r), Some(a)));
        let kv = parse_kv_map(&purpose);
        let lost_scope_note = kv.get("lost_scope").cloned();
        *found_explicit_config = true;
        record
            .security_classifications
            .push(StepScopedClassification {
                classification_id: sc_name,
                name: sc_name_fallback(&purpose, sc_ref),
                purpose,
                level,
                scope_kind,
                target_ids,
                responsible_role,
                responsible_actor_id,
                lost_scope_note,
            });
    }

    // Preserve source SIGNATURE; sections with exact byte ranges and caller-owned verdict.
    let mut signatures: Vec<StepSourceSignatureRecord> = Vec::new();
    for (idx, range) in exchange.signatures().iter().enumerate() {
        let slice = input.get(range.start..range.end).unwrap_or(&[]);
        signatures.push(StepSourceSignatureRecord {
            signature_id: format!("step:file:signature#{idx}"),
            byte_start: u64::try_from(range.start).unwrap_or(0),
            byte_end: u64::try_from(range.end).unwrap_or(0),
            cms_digest_hex: sha256_hex(slice),
            cms_byte_len: slice.len(),
            belongs_to_package: "package:primary".to_owned(),
            is_derivative: false,
            caller_verdict: StepSignatureVerdict::Indeterminate,
        });
    }

    // Read delivery manifest metadata carried in DESCRIPTIVE_REPRESENTATION_ITEM('config.package', ...).
    let mut manifests: BTreeMap<String, StepDeliveryManifest> = BTreeMap::new();
    for (_, raw) in exchange.entities("DESCRIPTIVE_REPRESENTATION_ITEM") {
        let Some(name) = partial_str(exchange, raw, "DESCRIPTIVE_REPRESENTATION_ITEM", 0) else {
            continue;
        };
        let Some(desc) = partial_str(exchange, raw, "DESCRIPTIVE_REPRESENTATION_ITEM", 1) else {
            continue;
        };
        if name == "config.package" {
            let kv = parse_kv_map(&desc);
            if let Some(pkg_id) = kv.get("id") {
                *found_explicit_config = true;
                manifests
                    .entry(pkg_id.clone())
                    .or_insert_with(|| StepDeliveryManifest {
                        package_id: pkg_id.clone(),
                        revision_id: kv.get("rev").cloned().unwrap_or_default(),
                        origin_package_id: kv.get("origin").cloned(),
                        members: Vec::new(),
                        signatures: Vec::new(),
                    });
            }
        } else if name == "config.package_member" {
            let kv = parse_kv_map(&desc);
            if let (Some(pkg_id), Some(member_name), Some(expected_sha256)) =
                (kv.get("pkg"), kv.get("name"), kv.get("sha256"))
            {
                *found_explicit_config = true;
                let manifest =
                    manifests
                        .entry(pkg_id.clone())
                        .or_insert_with(|| StepDeliveryManifest {
                            package_id: pkg_id.clone(),
                            revision_id: String::new(),
                            origin_package_id: None,
                            members: Vec::new(),
                            signatures: Vec::new(),
                        });
                manifest.members.push(StepPackageMember {
                    name: member_name.clone(),
                    expected_sha256: expected_sha256.clone(),
                    actual_sha256: kv.get("actual_sha256").cloned(),
                    size_bytes: kv
                        .get("size")
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0),
                    is_original_reference: kv.get("original").is_some_and(|v| v == "true"),
                    status: kv
                        .get("status")
                        .map_or(StepMemberIntegrityStatus::Unverified, |s| {
                            extract_member_status(s)
                        }),
                });
            }
        }
    }

    if !signatures.is_empty() {
        if let Some(first_manifest) = manifests.values_mut().next() {
            first_manifest.signatures.extend(signatures);
        } else if *found_explicit_config {
            manifests.insert(
                "package:primary".to_owned(),
                StepDeliveryManifest {
                    package_id: "package:primary".to_owned(),
                    revision_id: String::new(),
                    origin_package_id: None,
                    members: Vec::new(),
                    signatures,
                },
            );
        }
    }
    record.delivery_packages.extend(manifests.into_values());
}

fn sc_name_fallback(purpose: &str, sc_ref: u64) -> String {
    if purpose.is_empty() {
        format!("classification#{sc_ref}")
    } else {
        purpose.to_owned()
    }
}

struct GovernanceLookups<'a> {
    products: &'a BTreeMap<u64, String>,
    formations: &'a BTreeMap<u64, (String, String, String)>,
    actions: &'a BTreeMap<u64, String>,
}

fn collect_interfaces_qualifications_approvals_risks(
    exchange: &Exchange,
    record: &mut StepConfigurationControlRecord,
    claims: &mut Claims,
    lookups: &GovernanceLookups<'_>,
    unit_scale: f64,
    found_explicit_config: &mut bool,
) {
    let prod_id_by_ref = lookups.products;
    let formation_key_by_ref = lookups.formations;
    let action_id_by_ref = lookups.actions;
    // 1. Interface connectors & version links.
    let mut connector_id_by_ref: BTreeMap<u64, String> = BTreeMap::new();
    let mut icd_ids: Vec<u64> = exchange
        .entities("INTERFACE_CONNECTOR_DESIGN")
        .map(|(id, _)| id)
        .collect();
    icd_ids.sort_unstable();
    for id in icd_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        *found_explicit_config = true;
        claims.insert(id);
        let cid = partial_str(exchange, raw, "INTERFACE_CONNECTOR_DESIGN", 0)
            .unwrap_or_else(|| format!("#{id}"));
        let label = partial_str(exchange, raw, "INTERFACE_CONNECTOR_DESIGN", 1).unwrap_or_default();
        let desc = partial_str(exchange, raw, "INTERFACE_CONNECTOR_DESIGN", 2).unwrap_or_default();
        let kv = parse_kv_map(&desc);
        let version_kind = kv
            .get("version")
            .map_or(StepConnectorVersionKind::Design, |v| {
                extract_connector_version_kind(v)
            });
        let product_id = kv
            .get("product")
            .cloned()
            .or_else(|| {
                partial_ref(raw, "INTERFACE_CONNECTOR_DESIGN", 3)
                    .and_then(|r| prod_id_by_ref.get(&r).cloned())
            })
            .unwrap_or_default();
        let position = kv.get("pos").and_then(|s| {
            let parts: Vec<f64> = s
                .split(',')
                .filter_map(|p| p.trim().parse::<f64>().ok())
                .collect();
            (parts.len() == 3).then(|| {
                [
                    parts[0] * unit_scale,
                    parts[1] * unit_scale,
                    parts[2] * unit_scale,
                ]
            })
        });
        connector_id_by_ref.insert(id, cid.clone());
        record.interface_connectors.push(StepInterfaceConnector {
            connector_id: cid,
            label,
            version_kind,
            product_id,
            formation_key: kv.get("formation").cloned(),
            occurrence_id: kv.get("occurrence").cloned(),
            position,
        });
    }

    for (entity, link_kind) in [
        (
            "INTERFACE_CONNECTOR_DESIGN_TO_PLANNED",
            StepConnectorLinkKind::DesignToPlanned,
        ),
        (
            "INTERFACE_CONNECTOR_DESIGN_TO_REALIZED",
            StepConnectorLinkKind::DesignToRealized,
        ),
    ] {
        let mut ids: Vec<u64> = exchange.entities(entity).map(|(id, _)| id).collect();
        ids.sort_unstable();
        for id in ids {
            let Some(raw) = exchange.records().get(id) else {
                continue;
            };
            *found_explicit_config = true;
            claims.insert(id);
            let link_id = partial_str(exchange, raw, entity, 0).unwrap_or_else(|| format!("#{id}"));
            let src = partial_ref(raw, entity, 3)
                .and_then(|r| connector_id_by_ref.get(&r).cloned())
                .unwrap_or_default();
            let dst = partial_ref(raw, entity, 4)
                .and_then(|r| connector_id_by_ref.get(&r).cloned())
                .unwrap_or_default();
            record.interface_links.push(StepInterfaceVersionLink {
                link_id,
                relation_kind: link_kind,
                source_connector_id: src,
                target_connector_id: dst,
            });
        }
    }

    // Also allow planned->realized encoded via PRODUCT_DEFINITION_FORMATION_RELATIONSHIP with name='planned_to_realized'.
    for (id, raw) in exchange.entities("PRODUCT_DEFINITION_FORMATION_RELATIONSHIP") {
        let name = partial_str(
            exchange,
            raw,
            "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP",
            1,
        )
        .unwrap_or_default();
        if !name.eq_ignore_ascii_case("planned_to_realized") {
            continue;
        }
        let link_id = partial_str(
            exchange,
            raw,
            "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP",
            0,
        )
        .unwrap_or_else(|| format!("#{id}"));
        let src = partial_ref(raw, "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP", 3)
            .and_then(|r| connector_id_by_ref.get(&r).cloned())
            .unwrap_or_default();
        let dst = partial_ref(raw, "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP", 4)
            .and_then(|r| connector_id_by_ref.get(&r).cloned())
            .unwrap_or_default();
        *found_explicit_config = true;
        record.interface_links.push(StepInterfaceVersionLink {
            link_id,
            relation_kind: StepConnectorLinkKind::PlannedToRealized,
            source_connector_id: src,
            target_connector_id: dst,
        });
    }

    // 2. People & E4 qualification assignments (kept separate from signers).
    let mut person_id_by_ref: BTreeMap<u64, String> = BTreeMap::new();
    let mut person_ids: Vec<u64> = exchange.entities("PERSON").map(|(id, _)| id).collect();
    person_ids.sort_unstable();
    for id in person_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let pid = partial_str(exchange, raw, "PERSON", 0).unwrap_or_else(|| format!("#{id}"));
        let last = partial_str(exchange, raw, "PERSON", 1).unwrap_or_default();
        let first = partial_str(exchange, raw, "PERSON", 2).unwrap_or_default();
        let display_label = if first.is_empty() {
            last
        } else if last.is_empty() {
            first
        } else {
            format!("{first} {last}")
        };
        person_id_by_ref.insert(id, pid.clone());
        record.people.push(StepQualifiedPerson {
            person_id: pid,
            display_label,
            organization_id: None,
            is_signer: false,
        });
    }

    let mut aq_ids: Vec<u64> = exchange
        .entities("APPLIED_QUALIFICATION_TYPE_ASSIGNMENT")
        .chain(exchange.entities("QUALIFICATION_TYPE_ASSIGNMENT"))
        .map(|(id, _)| id)
        .collect();
    aq_ids.sort_unstable();
    aq_ids.dedup();
    for id in aq_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let entity = if has_partial(raw, "APPLIED_QUALIFICATION_TYPE_ASSIGNMENT") {
            "APPLIED_QUALIFICATION_TYPE_ASSIGNMENT"
        } else {
            "QUALIFICATION_TYPE_ASSIGNMENT"
        };
        *found_explicit_config = true;
        claims.insert(id);
        let qt_name = partial_ref(raw, entity, 0)
            .and_then(|r| exchange.records().get(r))
            .and_then(|qraw| partial_str(exchange, qraw, "QUALIFICATION_TYPE", 0))
            .unwrap_or_default();
        let qr_name = partial_ref(raw, entity, 1)
            .and_then(|r| exchange.records().get(r))
            .and_then(|rraw| partial_str(exchange, rraw, "QUALIFICATION_TYPE_ROLE", 0))
            .unwrap_or_default();
        let items = partial_refs(raw, entity, 2);
        for item in items {
            let (target_kind, resolved_person_id) = match exchange.records().get(item) {
                Some(trec) if has_partial(trec, "PERSON") => (
                    "PERSON".to_owned(),
                    person_id_by_ref
                        .get(&item)
                        .cloned()
                        .unwrap_or_else(|| format!("#{item}")),
                ),
                Some(trec) if has_partial(trec, "PERSON_AND_ORGANIZATION") => {
                    let pid = partial_ref(trec, "PERSON_AND_ORGANIZATION", 0)
                        .and_then(|pr| person_id_by_ref.get(&pr).cloned())
                        .unwrap_or_else(|| format!("#{item}"));
                    ("PERSON_AND_ORGANIZATION".to_owned(), pid)
                }
                Some(trec) => (
                    trec.partials.first().name.as_str().to_owned(),
                    format!("#{item}"),
                ),
                None => ("MISSING".to_owned(), format!("#{item}")),
            };
            record
                .qualification_assignments
                .push(StepQualificationAssignment {
                    assignment_id: format!("qual#{id}->{item}"),
                    person_id: resolved_person_id,
                    qualification_type: qt_name.clone(),
                    qualification_role: qr_name.clone(),
                    target_kind,
                });
        }
    }

    // 3. Scoped approvals (`APPLIED_APPROVAL_ASSIGNMENT`, `CC_DESIGN_APPROVAL`).
    let mut approval_role_by_ref: BTreeMap<u64, (String, String)> = BTreeMap::new();
    for (_, raw) in exchange.entities("APPROVAL_PERSON_ORGANIZATION") {
        let Some(app_ref) = partial_ref(raw, "APPROVAL_PERSON_ORGANIZATION", 1) else {
            continue;
        };
        let actor = partial_ref(raw, "APPROVAL_PERSON_ORGANIZATION", 0)
            .and_then(|pao_ref| exchange.records().get(pao_ref))
            .and_then(|pao| partial_ref(pao, "PERSON_AND_ORGANIZATION", 0))
            .and_then(|pref| person_id_by_ref.get(&pref).cloned())
            .unwrap_or_default();
        let role = partial_ref(raw, "APPROVAL_PERSON_ORGANIZATION", 2)
            .and_then(|rref| exchange.records().get(rref))
            .and_then(|rraw| partial_str(exchange, rraw, "APPROVAL_ROLE", 0))
            .unwrap_or_default();
        // Mark explicit signer/approver person distinct from qualification holders.
        if !actor.is_empty() {
            if let Some(p) = record.people.iter_mut().find(|p| p.person_id == actor) {
                p.is_signer = true;
            }
        }
        approval_role_by_ref.insert(app_ref, (role, actor));
    }

    let mut approval_date_by_ref: BTreeMap<u64, String> = BTreeMap::new();
    for (_, raw) in exchange.entities("APPROVAL_DATE_TIME") {
        let Some(app_ref) = partial_ref(raw, "APPROVAL_DATE_TIME", 1) else {
            continue;
        };
        if let Some(dt_ref) = partial_ref(raw, "APPROVAL_DATE_TIME", 0) {
            if let Some(dt_raw) = exchange.records().get(dt_ref) {
                let cal_ref = partial_ref(dt_raw, "DATE_AND_TIME", 0).unwrap_or(dt_ref);
                if let Some(cal_raw) = exchange.records().get(cal_ref) {
                    if let Some(cal) = cal_raw.partial("CALENDAR_DATE") {
                        let y = cal
                            .parameters
                            .first()
                            .and_then(ValueExt::integer)
                            .unwrap_or(0);
                        let d = cal
                            .parameters
                            .get(1)
                            .and_then(ValueExt::integer)
                            .unwrap_or(0);
                        let m = cal
                            .parameters
                            .get(2)
                            .and_then(ValueExt::integer)
                            .unwrap_or(0);
                        approval_date_by_ref.insert(app_ref, format!("{y:04}-{m:02}-{d:02}"));
                    }
                }
            }
        }
    }

    let mut aa_ids: Vec<u64> = exchange
        .entities("APPLIED_APPROVAL_ASSIGNMENT")
        .chain(exchange.entities("CC_DESIGN_APPROVAL"))
        .map(|(id, _)| id)
        .collect();
    aa_ids.sort_unstable();
    aa_ids.dedup();
    for id in aa_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let entity = if has_partial(raw, "APPLIED_APPROVAL_ASSIGNMENT") {
            "APPLIED_APPROVAL_ASSIGNMENT"
        } else {
            "CC_DESIGN_APPROVAL"
        };
        let Some(app_ref) = partial_ref(raw, entity, 0) else {
            continue;
        };
        let Some(app_raw) = exchange.records().get(app_ref) else {
            continue;
        };
        let status = partial_ref(app_raw, "APPROVAL", 0)
            .and_then(|sref| exchange.records().get(sref))
            .and_then(|sraw| partial_str(exchange, sraw, "APPROVAL_STATUS", 0))
            .unwrap_or_default();
        let decision = partial_str(exchange, app_raw, "APPROVAL", 1).unwrap_or_default();
        let (role, actor_id) = approval_role_by_ref
            .get(&app_ref)
            .cloned()
            .map_or((String::new(), None), |(r, a)| {
                (r, (!a.is_empty()).then_some(a))
            });
        let date = approval_date_by_ref.get(&app_ref).cloned();
        for item in partial_refs(raw, entity, 1) {
            let target_kind = extract_approval_target_kind(exchange, item);
            let target_id = if let Some(aid) = action_id_by_ref.get(&item) {
                aid.clone()
            } else if let Some((fk, _, _)) = formation_key_by_ref.get(&item) {
                if let Some(v) = record.versions.iter_mut().find(|v| v.formation_key == *fk) {
                    v.has_explicit_approval = true;
                }
                fk.clone()
            } else if let Some(trec) = exchange.records().get(item) {
                partial_str(exchange, trec, "ACTION_METHOD", 0)
                    .or_else(|| partial_str(exchange, trec, "DOCUMENT", 0))
                    .unwrap_or_else(|| format!("#{item}"))
            } else {
                format!("#{item}")
            };
            *found_explicit_config = true;
            record.approvals.push(StepScopedApproval {
                approval_id: format!("appr#{id}->{item}"),
                status: status.clone(),
                role: role.clone(),
                decision: decision.clone(),
                actor_id: actor_id.clone(),
                date: date.clone(),
                target_kind,
                target_id,
            });
        }
    }

    // 4. E4 risk consequences / assessments.
    let mut risk_ids: Vec<u64> = exchange
        .entities("RISK_CONSEQUENCE")
        .chain(exchange.entities("RISK_ASSESSMENT"))
        .chain(exchange.entities("RISK_PERCEPTION"))
        .map(|(id, _)| id)
        .collect();
    risk_ids.sort_unstable();
    risk_ids.dedup();
    for id in risk_ids {
        let Some(raw) = exchange.records().get(id) else {
            continue;
        };
        let entity = if has_partial(raw, "RISK_CONSEQUENCE") {
            "RISK_CONSEQUENCE"
        } else if has_partial(raw, "RISK_ASSESSMENT") {
            "RISK_ASSESSMENT"
        } else {
            "RISK_PERCEPTION"
        };
        *found_explicit_config = true;
        claims.insert(id);
        let label = partial_str(exchange, raw, entity, 0).unwrap_or_else(|| format!("#{id}"));
        let desc = partial_str(exchange, raw, entity, 1).unwrap_or_default();
        let kv = parse_kv_map(&desc);
        let risk_id = kv.get("id").cloned().unwrap_or_else(|| label.clone());
        let level = kv.get("level").cloned().unwrap_or_default();
        let evidence = kv.get("evidence").cloned().unwrap_or_default();
        let scope_kind = kv
            .get("scope")
            .map_or(StepRiskScopeKind::Other, |s| extract_risk_scope(s));
        let target_id = kv.get("target").cloned().unwrap_or_default();
        let disposition = kv
            .get("disposition")
            .map_or(StepRiskDisposition::Pending, |s| {
                extract_risk_disposition(s)
            });
        let owner_id = kv.get("owner").cloned().filter(|s| !s.is_empty());
        let derived_from = kv.get("derived_from").cloned().filter(|s| !s.is_empty());
        record.risk_assessments.push(StepRiskRecord {
            risk_id,
            level,
            evidence,
            label,
            scope_kind,
            target_id,
            disposition,
            owner_id,
            derived_from,
        });
    }

    // No extra opaque recovery needed here; retained statements are surfaced
    // by the parser and edition validator.
}

/// Decodes AP242 configuration control, revisions, effectivities, access scope,
/// delivery manifests/signatures, interface connector versions, qualifications,
/// approval scopes, and risk records from a Part 21 exchange.
pub(super) fn decode(
    input: &[u8],
    exchange: &Exchange,
    unit_scale: f64,
) -> ConfigurationControlDecodeOutput {
    let mut record = StepConfigurationControlRecord {
        id: config_control_identity("document"),
        scope: "document".to_owned(),
        products: Vec::new(),
        versions: Vec::new(),
        views: Vec::new(),
        configuration_items: Vec::new(),
        configuration_designs: Vec::new(),
        effectivities: Vec::new(),
        occurrences: Vec::new(),
        bore_tolerances: Vec::new(),
        documents: Vec::new(),
        inspections: Vec::new(),
        security_classifications: Vec::new(),
        delivery_packages: Vec::new(),
        interface_connectors: Vec::new(),
        interface_links: Vec::new(),
        people: Vec::new(),
        qualification_assignments: Vec::new(),
        approvals: Vec::new(),
        risk_assessments: Vec::new(),
        opaque_records: Vec::new(),
        diagnostics: Vec::new(),
    };
    let mut claims = Claims::default();
    let mut losses = Vec::new();
    let mut prod_id_by_ref = BTreeMap::new();
    let mut formation_key_by_ref = BTreeMap::new();
    let mut view_key_by_ref = BTreeMap::new();
    let mut action_id_by_ref = BTreeMap::new();
    let mut found_explicit_config = false;

    collect_products_and_versions(
        exchange,
        &mut record,
        &mut prod_id_by_ref,
        &mut formation_key_by_ref,
        &mut view_key_by_ref,
    );
    collect_config_and_effectivity(
        exchange,
        &mut record,
        &mut claims,
        &prod_id_by_ref,
        &formation_key_by_ref,
        &view_key_by_ref,
        &mut found_explicit_config,
    );
    collect_occurrences(exchange, &mut record, &view_key_by_ref, unit_scale);
    collect_documents_and_inspections(
        exchange,
        &mut record,
        &formation_key_by_ref,
        &view_key_by_ref,
        &mut action_id_by_ref,
        &mut found_explicit_config,
    );
    collect_bore_tolerances(
        exchange,
        &mut record,
        &formation_key_by_ref,
        &view_key_by_ref,
        unit_scale,
        &mut found_explicit_config,
    );
    collect_security_and_delivery(input, exchange, &mut record, &mut found_explicit_config);
    collect_interfaces_qualifications_approvals_risks(
        exchange,
        &mut record,
        &mut claims,
        &GovernanceLookups {
            products: &prod_id_by_ref,
            formations: &formation_key_by_ref,
            actions: &action_id_by_ref,
        },
        unit_scale,
        &mut found_explicit_config,
    );

    if !found_explicit_config || !record.has_material_content() {
        return ConfigurationControlDecodeOutput {
            records: Vec::new(),
            claims: Claims::default(),
            losses: Vec::new(),
        };
    }

    // Check schema compatibility for E4-only governance entities.
    let mut e4_entities_seen: BTreeSet<&'static str> = BTreeSet::new();
    for entity in E4_GOVERNANCE_ENTITIES {
        if exchange.entities(entity).next().is_some() {
            e4_entities_seen.insert(*entity);
        }
    }
    if !e4_entities_seen.is_empty() && !declared_schema_supports_e4(exchange) {
        let names: Vec<String> = e4_entities_seen.iter().map(|s| (*s).to_owned()).collect();
        let msg = format!(
            "E4 governance entities ({}) declared under non-E4 schema",
            names.join(", ")
        );
        record.diagnostics.push(StepConfigDiagnostic::new(
            "configuration.schema-mismatch",
            msg.clone(),
            names.clone(),
        ));
        for ent in &names {
            record.opaque_records.push(StepOpaqueConfigRecord {
                entity_id: ent.clone(),
                entity_name: ent.clone(),
                raw_reason: "declared schema precedes AP242 Edition 4".to_owned(),
            });
        }
        losses.push(StepLossCode::ConfigurationSchemaMismatch.note(msg));
    }

    if declared_schema_is_ap203_e1(exchange) && record.has_applied_configuration_assignments() {
        let msg =
            "APPLIED_* configuration assignments are not defined in AP203 Edition 1".to_owned();
        record.diagnostics.push(StepConfigDiagnostic::new(
            "configuration.schema-mismatch",
            msg.clone(),
            vec!["CONFIG_CONTROL_DESIGN".to_owned()],
        ));
        losses.push(StepLossCode::ConfigurationSchemaMismatch.note(msg));
    }

    record.diagnostics = validate_configuration_control(&record);
    canonicalize_record(&mut record);

    for diag in &record.diagnostics {
        let code = match diag.code.as_str() {
            "configuration.effectivity-ambiguous" => {
                StepLossCode::ConfigurationEffectivityAmbiguous
            }
            "configuration.missing-target" => StepLossCode::ConfigurationMissingTarget,
            "configuration.missing-responsible-role" => {
                StepLossCode::ConfigurationMissingResponsibleRole
            }
            "configuration.scope-lost" => StepLossCode::ConfigurationScopeLost,
            "configuration.delivery-unverified" => StepLossCode::ConfigurationDeliveryUnverified,
            "configuration.interface-product-mismatch" => {
                StepLossCode::ConfigurationInterfaceProductMismatch
            }
            "configuration.qualification-changed" => {
                StepLossCode::ConfigurationQualificationChanged
            }
            "configuration.approval-wrong-target-type" => {
                StepLossCode::ConfigurationApprovalWrongTargetType
            }
            "configuration.risk-scope-violation" => StepLossCode::ConfigurationRiskScopeViolation,
            "configuration.schema-mismatch" => continue,
            _ => continue,
        };
        losses.push(code.note(diag.message.clone()));
    }

    ConfigurationControlDecodeOutput {
        records: vec![record],
        claims,
        losses,
    }
}

/// Stores decoded configuration-control records in `native.step.configuration_control`.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: NativeToken,
    records: &[StepConfigurationControlRecord],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !ctx.wants_native(crate::dialect::registry_ids::FORMAT) || records.is_empty() {
        return Ok(());
    }
    ir.native
        .own_mut(token)
        .set_arena(ctx, crate::native::CONFIGURATION_CONTROL_ARENA, records)?;
    Ok(())
}
