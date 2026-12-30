// SPDX-License-Identifier: Apache-2.0
//! Offline validation, semantic comparison, dependency export, and cross-file
//! binding checks for ISO 23952 QIF 3.0 exchange documents.
//!
//! Network fetches are unconditionally disabled: missing schema mappings and
//! absent external document references always produce explicit diagnostics.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::u64_from_index;
#[cfg(test)]
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use sha2::{Digest, Sha256};

use crate::loss::QifLossCode;
use crate::model::{
    QifCharacteristicItem, QifExchangeDocument, QifPlanRef, QifReadingSet, QifVerificationState,
};
#[cfg(test)]
use crate::model::{QifCharacteristicMeasurement, QifMeasurementDevice};

pub(crate) const XMLDSIG_SCHEMA_URI: &str =
    "http://www.w3.org/TR/2002/REC-xmldsig-core-20020212/xmldsig-core-schema.xsd";
pub(crate) const XMLDSIG_NAMESPACE: &str = "http://www.w3.org/2000/09/xmldsig#";

const REQUIRED_QIF3_SCHEMAS: &[&str] = &[
    "QIFDocument.xsd",
    "QIFLibrary.xsd",
    "QIFProduct.xsd",
    "QIFMeasurementResources.xsd",
    "QIFRules.xsd",
    "QIFPlan.xsd",
    "QIFResults.xsd",
    "QIFStatistics.xsd",
    "Statistics.xsd",
    "Primitives.xsd",
    XMLDSIG_SCHEMA_URI,
];

/// Computes lowercase hexadecimal SHA-256 digest of raw bytes.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

/// Offline schema catalog mapping imported schema URIs to local pinned schema IDs.
/// Network fallback is never performed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OfflineSchemaCatalog {
    mappings: BTreeMap<String, String>,
    allow_network: bool,
}

impl OfflineSchemaCatalog {
    pub(crate) fn empty() -> Self {
        Self {
            mappings: BTreeMap::new(),
            allow_network: false,
        }
    }

    pub(crate) fn default_qif3() -> Self {
        let mut catalog = Self::empty();
        for &uri in REQUIRED_QIF3_SCHEMAS {
            let local = uri.rsplit('/').next().unwrap_or(uri);
            catalog.insert(uri, local);
        }
        catalog
    }

    pub(crate) fn insert(&mut self, uri: impl Into<String>, local_ref: impl Into<String>) {
        self.mappings.insert(uri.into(), local_ref.into());
    }

    #[cfg(test)]
    pub(crate) fn remove(&mut self, uri: &str) -> Option<String> {
        self.mappings.remove(uri)
    }

    pub(crate) fn contains(&self, uri: &str) -> bool {
        self.mappings.contains_key(uri)
    }
}

/// One validation or cross-file diagnostic localized to a QIF record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QifDiagnostic {
    pub(crate) code: QifLossCode,
    pub(crate) record_id: Option<String>,
    pub(crate) message: String,
}

impl QifDiagnostic {
    pub(crate) fn new(
        code: QifLossCode,
        record_id: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            record_id,
            message: message.into(),
        }
    }

    pub(crate) fn to_loss_note(&self) -> LossNote {
        self.code.note(self.message.clone())
    }
}

/// Complete offline validation report distinguishing schema, structural, and
/// cryptographic verification outcomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QifValidationReport {
    pub(crate) schema_dependencies_ok: bool,
    pub(crate) structurally_valid: bool,
    pub(crate) network_used: bool,
    pub(crate) verification_state: QifVerificationState,
    pub(crate) original_bytes_sha256: Option<String>,
    pub(crate) current_bytes_sha256: Option<String>,
    pub(crate) diagnostics: Vec<QifDiagnostic>,
}

#[cfg(test)]
impl QifValidationReport {
    pub(crate) fn is_clean(&self) -> bool {
        self.schema_dependencies_ok && self.structurally_valid && self.diagnostics.is_empty()
    }
}

/// Validates a parsed [`QifExchangeDocument`] offline against `catalog` and
/// checks internal reference closure, units, exclusions, actual components,
/// external references, and signature verification state.
pub(crate) fn validate_offline(
    doc: &QifExchangeDocument,
    catalog: &OfflineSchemaCatalog,
) -> QifValidationReport {
    let mut diagnostics = Vec::new();
    let mut schema_dependencies_ok = true;

    // 1. Offline schema dependency check (always checked even for unsigned docs).
    assert!(!catalog.allow_network, "network fallback must be disabled");
    for &required in REQUIRED_QIF3_SCHEMAS {
        if !catalog.contains(required) {
            schema_dependencies_ok = false;
            diagnostics.push(QifDiagnostic::new(
                QifLossCode::SchemaDependencyUnresolved,
                Some(required.to_owned()),
                format!(
                    "offline schema catalog is missing required dependency `{required}` (network fallback disabled)"
                ),
            ));
        }
    }

    // 2. Signature verification status (never silently verified).
    let verification_state = doc.context.verification_state;
    if let Some(sig) = &doc.context.signature {
        if sig.present && sig.verification_state != QifVerificationState::VerifiedByCaller {
            let reason = match sig.verification_state {
                QifVerificationState::InvalidatedByEdit => {
                    "covered observation bytes were edited after prior verification"
                }
                _ => "XML signature is structurally present but not cryptographically verified by the codec",
            };
            diagnostics.push(QifDiagnostic::new(
                QifLossCode::SignatureNotVerified,
                sig.signature_id.clone(),
                reason,
            ));
        }
    } else if verification_state == QifVerificationState::InvalidatedByEdit {
        diagnostics.push(QifDiagnostic::new(
            QifLossCode::SignatureNotVerified,
            doc.context.qpid.clone(),
            "prior verification was invalidated by editing covered bytes",
        ));
    }

    // 3. Index known IDs for offline reference closure checks.
    let char_item_ids: BTreeSet<u64> = doc.characteristics.items.iter().map(|i| i.id).collect();
    let feature_item_ids: BTreeSet<u64> = doc.features.items.iter().map(|i| i.id).collect();
    let device_ids: BTreeSet<u64> = doc.resources.devices.iter().map(|d| d.id).collect();
    let fixture_ids: BTreeSet<u64> = doc.resources.fixtures.iter().map(|f| f.id).collect();
    let plan_ids: BTreeSet<u64> = doc.plans.iter().map(|p| p.id).collect();
    let plan_element_ids: BTreeSet<u64> = doc
        .plans
        .iter()
        .flat_map(|p| p.elements.iter().map(|e| e.id))
        .collect();
    let other_unit_ids: BTreeSet<u64> = doc.context.other_units.iter().map(|u| u.id).collect();
    let external_doc_ids: BTreeSet<u64> = doc
        .context
        .external_documents
        .iter()
        .map(|d| d.id)
        .collect();

    // 4. Unit reference checks (`OtherUnits`).
    for def in &doc.characteristics.definitions {
        if let Some(uid) = def.unit_id {
            if !other_unit_ids.contains(&uid) {
                diagnostics.push(QifDiagnostic::new(
                    QifLossCode::UnitsUnrecognized,
                    Some(format!("characteristic-definition:{0}", def.id)),
                    format!(
                        "CharacteristicDefinition id={} references unknown OtherUnits id={uid}",
                        def.id
                    ),
                ));
            }
        }
    }

    // 5. External document references kept without fetching.
    for ext_doc in &doc.context.external_documents {
        if !ext_doc.resolved_offline {
            diagnostics.push(QifDiagnostic::new(
                QifLossCode::ExternalReferenceUnresolved,
                Some(format!("external-doc:{}", ext_doc.id)),
                format!(
                    "external document reference id={} ({}) is absent offline and kept without fetching",
                    ext_doc.id,
                    ext_doc
                        .uri
                        .as_deref()
                        .or(ext_doc.file_name.as_deref())
                        .unwrap_or("unspecified")
                ),
            ));
        }
    }

    // 6. Plans: ordered AND unordered item references + method fixtures.
    for plan in &doc.plans {
        for elem in &plan.elements {
            let order_label = if elem.ordered { "ordered" } else { "unordered" };
            for &cid in &elem.characteristic_item_ids {
                if !char_item_ids.contains(&cid) {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::PlanReferenceUnresolved,
                        Some(format!("plan-element:{}", elem.id)),
                        format!(
                            "{order_label} PlanElement id={} references nonexistent CharacteristicItem id={cid}",
                            elem.id
                        ),
                    ));
                }
            }
            for &fid in &elem.feature_item_ids {
                if !feature_item_ids.contains(&fid) {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::PlanReferenceUnresolved,
                        Some(format!("plan-element:{}", elem.id)),
                        format!(
                            "{order_label} PlanElement id={} references nonexistent FeatureItem id={fid}",
                            elem.id
                        ),
                    ));
                }
            }
            if let Some(pref) = &elem.plan_ref {
                validate_plan_ref(
                    pref,
                    &plan_ids,
                    &external_doc_ids,
                    &format!("plan-element:{}", elem.id),
                    &mut diagnostics,
                );
            }
        }
        for method in &plan.action_methods {
            for &fix_id in &method.fixture_ids {
                if !fixture_ids.contains(&fix_id) {
                    let role = if method.selected {
                        "selected"
                    } else if method.is_preferred {
                        "preferred"
                    } else {
                        "alternate"
                    };
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::FixtureReferenceUnresolved,
                        Some(format!("action-method:{}", method.id)),
                        format!(
                            "{role} ActionMethod id={} references missing Fixture id={fix_id}",
                            method.id
                        ),
                    ));
                }
            }
            for &did in &method.device_ids {
                if !device_ids.contains(&did) {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::DeviceReferenceUnresolved,
                        Some(format!("action-method:{}", method.id)),
                        format!(
                            "ActionMethod id={} references missing Device id={did}",
                            method.id
                        ),
                    ));
                }
            }
        }
    }

    // 7. Results: plan refs, actual components (never point to plan item!), devices, revisions.
    let char_item_by_id: BTreeMap<u64, &QifCharacteristicItem> = doc
        .characteristics
        .items
        .iter()
        .map(|i| (i.id, i))
        .collect();
    for res in &doc.results {
        if let Some(pref) = &res.plan_ref {
            validate_plan_ref(
                pref,
                &plan_ids,
                &external_doc_ids,
                &format!("measurement-results:{}", res.id),
                &mut diagnostics,
            );
        }
        let actual_comp_ids: BTreeSet<u64> = res.actual_components.iter().map(|ac| ac.id).collect();
        for meas in &res.characteristic_measurements {
            if let Some(ac_id) = meas.actual_component_id {
                if !actual_comp_ids.contains(&ac_id) {
                    let points_to_plan =
                        plan_element_ids.contains(&ac_id) || char_item_ids.contains(&ac_id);
                    let detail = if points_to_plan {
                        format!(
                            "CharacteristicMeasurement id={} ActualComponent id={ac_id} points to a plan/item record instead of an actual component; nominal occurrence is not substituted",
                            meas.id
                        )
                    } else {
                        format!(
                            "CharacteristicMeasurement id={} references missing ActualComponent id={ac_id}; nominal occurrence is not substituted",
                            meas.id
                        )
                    };
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::ActualComponentInvalid,
                        Some(format!("measurement:{}", meas.id)),
                        detail,
                    ));
                }
            }
            for &did in &meas.actual_device_ids {
                if !device_ids.contains(&did) {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::DeviceReferenceUnresolved,
                        Some(format!("measurement:{}", meas.id)),
                        format!(
                            "CharacteristicMeasurement id={} actual device id={did} is absent and stays unknown",
                            meas.id
                        ),
                    ));
                }
            }
            if let (Some(cid), Some(meas_rev)) = (meas.characteristic_item_id, &meas.revision) {
                if let Some(item) = char_item_by_id.get(&cid) {
                    if let Some(item_rev) = &item.revision {
                        if item_rev != meas_rev {
                            diagnostics.push(QifDiagnostic::new(
                                QifLossCode::RevisionMismatch,
                                Some(format!("measurement:{}", meas.id)),
                                format!(
                                    "CharacteristicMeasurement id={} revision `{meas_rev}` differs from CharacteristicItem id={cid} revision `{item_rev}`; prior decision cannot be inherited",
                                    meas.id
                                ),
                            ));
                        }
                    }
                }
            }
            if let Some(ext_item) = &meas.external_item_ref {
                if !external_doc_ids.contains(&ext_item.document_ref_id) {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::ExternalReferenceUnresolved,
                        Some(format!("measurement:{}", meas.id)),
                        format!(
                            "CharacteristicMeasurement id={} references missing external document id={}",
                            meas.id, ext_item.document_ref_id
                        ),
                    ));
                }
            }
        }
    }

    // 8. Statistics: device evidence, positional index bounds, subgroup exclusion scoping.
    for study in &doc.statistics {
        for &did in &study.actual_device_ids {
            if !device_ids.contains(&did) {
                diagnostics.push(QifDiagnostic::new(
                    QifLossCode::DeviceReferenceUnresolved,
                    Some(format!("study:{}", study.id)),
                    format!(
                        "StatisticalStudy id={} references missing actual device id={did}; device remains unknown",
                        study.id
                    ),
                ));
            }
        }
        for ev in &study.device_evidence {
            if ev.is_actual {
                match ev.device_id {
                    None => diagnostics.push(QifDiagnostic::new(
                        QifLossCode::DeviceReferenceUnresolved,
                        Some(format!("study:{}", study.id)),
                        format!(
                            "StatisticalStudy id={} actual instrument evidence is absent and stays unknown",
                            study.id
                        ),
                    )),
                    Some(did) if !device_ids.contains(&did) => diagnostics.push(QifDiagnostic::new(
                        QifLossCode::DeviceReferenceUnresolved,
                        Some(format!("study:{}", study.id)),
                        format!(
                            "StatisticalStudy id={} actual instrument id={did} is absent and stays unknown",
                            study.id
                        ),
                    )),
                    _ => {}
                }
            }
        }
        for rset in &study.reading_sets {
            match rset {
                QifReadingSet::MeasuredValues { values, exclusions } => {
                    let len = u64_from_index(values.len());
                    for ex in exclusions {
                        if ex.index == 0 || ex.index > len {
                            diagnostics.push(QifDiagnostic::new(
                                QifLossCode::StatisticExclusionInvalid,
                                Some(format!("study:{}", study.id)),
                                format!(
                                    "StatisticalStudy id={} MeasuredValues exclusion index {} is out of 1..={len} range",
                                    study.id, ex.index
                                ),
                            ));
                        }
                    }
                }
                QifReadingSet::MeasuredIds {
                    measurements,
                    exclusions,
                } => {
                    let local_ids: BTreeSet<u64> =
                        measurements.iter().map(|m| m.measurement_id).collect();
                    for ex in exclusions {
                        if !local_ids.contains(&ex.measurement_id) {
                            diagnostics.push(QifDiagnostic::new(
                                QifLossCode::StatisticExclusionInvalid,
                                Some(format!("study:{}", study.id)),
                                format!(
                                    "StatisticalStudy id={} MeasuredIds exclusion references id={} not present in this reading set",
                                    study.id, ex.measurement_id
                                ),
                            ));
                        }
                    }
                }
            }
        }

        // Subgroup exclusion check: must resolve within THAT subgroup, not a sibling.
        let doc_all_subgroup_ids: BTreeSet<u64> = study
            .subgroups
            .iter()
            .flat_map(|sg| sg.measurement_ids.iter().copied())
            .collect();
        for sg in &study.subgroups {
            let local_ids: BTreeSet<u64> = sg.measurement_ids.iter().copied().collect();
            for ex in &sg.excluded_ids {
                if !local_ids.contains(&ex.measurement_id) {
                    let in_sibling = doc_all_subgroup_ids.contains(&ex.measurement_id);
                    let detail = if in_sibling {
                        format!(
                            "Subgroup id={} excludes measurement id={} which belongs only to a sibling subgroup",
                            sg.id, ex.measurement_id
                        )
                    } else {
                        format!(
                            "Subgroup id={} excludes measurement id={} not present in subgroup",
                            sg.id, ex.measurement_id
                        )
                    };
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::StatisticExclusionInvalid,
                        Some(format!("subgroup:{}", sg.id)),
                        detail,
                    ));
                }
            }
            let len = u64_from_index(sg.measurement_ids.len());
            for ex in &sg.excluded_indices {
                if ex.index == 0 || ex.index > len {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::StatisticExclusionInvalid,
                        Some(format!("subgroup:{}", sg.id)),
                        format!(
                            "Subgroup id={} exclusion index {} is out of 1..={len} range",
                            sg.id, ex.index
                        ),
                    ));
                }
            }
        }
    }

    let structurally_valid = diagnostics.iter().all(|d| {
        matches!(
            d.code,
            QifLossCode::ExternalReferenceUnresolved | QifLossCode::SignatureNotVerified
        )
    });

    QifValidationReport {
        schema_dependencies_ok,
        structurally_valid,
        network_used: false,
        verification_state,
        original_bytes_sha256: doc.context.original_bytes_sha256.clone(),
        current_bytes_sha256: doc.context.current_bytes_sha256.clone(),
        diagnostics,
    }
}

fn validate_plan_ref(
    pref: &QifPlanRef,
    plan_ids: &BTreeSet<u64>,
    external_doc_ids: &BTreeSet<u64>,
    record_id: &str,
    diagnostics: &mut Vec<QifDiagnostic>,
) {
    match pref {
        QifPlanRef::Local { plan_id, .. } => {
            if !plan_ids.contains(plan_id) {
                diagnostics.push(QifDiagnostic::new(
                    QifLossCode::PlanReferenceUnresolved,
                    Some(record_id.to_owned()),
                    format!("{record_id} references nonexistent local Plan id={plan_id}"),
                ));
            }
        }
        QifPlanRef::External {
            document_ref_id,
            plan_qpid,
            ..
        } => {
            if !external_doc_ids.contains(document_ref_id) {
                diagnostics.push(QifDiagnostic::new(
                    QifLossCode::PlanReferenceUnresolved,
                    Some(record_id.to_owned()),
                    format!(
                        "{record_id} references external plan {plan_qpid:?} via missing document reference id={document_ref_id}"
                    ),
                ));
            }
        }
    }
}

#[cfg(test)]
type DeviceSemanticKey = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// Canonical semantic signature of one measurement association, independent of
/// row order and file-local integer ID renumbering.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SemanticMeasurementKey {
    pub(crate) characteristic_nominal_qpid_or_name: String,
    pub(crate) assembly_path_signature: Vec<String>,
    pub(crate) value_bits: Option<u64>,
    pub(crate) unit_name: Option<String>,
    pub(crate) reported_decision: Option<String>,
    pub(crate) report_number: Option<String>,
    pub(crate) actual_device_keys: Vec<DeviceSemanticKey>,
    pub(crate) is_reevaluation: bool,
}

/// Result of comparing two QIF exchange documents by semantic associations.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QifComparisonReport {
    pub(crate) equivalent: bool,
    pub(crate) differences: Vec<String>,
    pub(crate) revision_warnings: Vec<QifDiagnostic>,
}

/// Compares two QIF exchange documents by semantic association rather than row
/// order, display name, or repeated file-local integer IDs.
#[cfg(test)]
pub(crate) fn compare_exchange(
    left: &QifExchangeDocument,
    right: &QifExchangeDocument,
) -> QifComparisonReport {
    let mut differences = Vec::new();
    let mut revision_warnings = Vec::new();

    if left.context.revision != right.context.revision {
        let msg = format!(
            "document revision changed ({:?} -> {:?}); previous decisions must not be inherited",
            left.context.revision, right.context.revision
        );
        differences.push(msg.clone());
        revision_warnings.push(QifDiagnostic::new(
            QifLossCode::RevisionMismatch,
            right.context.qpid.clone(),
            msg,
        ));
    }

    let left_meas = canonical_measurement_set(left);
    let right_meas = canonical_measurement_set(right);
    if left_meas != right_meas {
        differences.push(format!(
            "measurement associations differ ({} vs {} canonical entries)",
            left_meas.len(),
            right_meas.len()
        ));
    }

    // Compare statistical studies including actual device semantic identity
    // (never conflating display name or local device ID!).
    let left_studies = canonical_study_keys(left);
    let right_studies = canonical_study_keys(right);
    if left_studies != right_studies {
        differences.push("statistical study associations or device identities differ".to_owned());
    }

    // Compare rule sets (creation vs refinement separately).
    if left.rules.plan_creation_rules.len() != right.rules.plan_creation_rules.len()
        || left.rules.refinement_rules.len() != right.rules.refinement_rules.len()
    {
        differences.push("rule set separation counts differ".to_owned());
    }

    QifComparisonReport {
        equivalent: differences.is_empty(),
        differences,
        revision_warnings,
    }
}

#[cfg(test)]
fn device_semantic_tuple(device: &QifMeasurementDevice) -> DeviceSemanticKey {
    (
        device.manufacturer.clone(),
        device.model_number.clone(),
        device.serial_number.clone(),
        device.qpid.clone(),
    )
}

#[cfg(test)]
fn canonical_measurement_set(doc: &QifExchangeDocument) -> BTreeSet<SemanticMeasurementKey> {
    let device_by_id: BTreeMap<u64, &QifMeasurementDevice> =
        doc.resources.devices.iter().map(|d| (d.id, d)).collect();
    let item_by_id: BTreeMap<u64, &QifCharacteristicItem> = doc
        .characteristics
        .items
        .iter()
        .map(|i| (i.id, i))
        .collect();
    let nominal_by_id: BTreeMap<u64, _> = doc
        .characteristics
        .nominals
        .iter()
        .map(|n| (n.id, n))
        .collect();
    let path_by_id: BTreeMap<u64, _> = doc
        .product_meta
        .assembly_paths
        .iter()
        .map(|p| (p.id, p))
        .collect();
    let comp_by_id: BTreeMap<u64, _> = doc
        .product_meta
        .components
        .iter()
        .map(|c| (c.id, c))
        .collect();

    let mut out = BTreeSet::new();
    for res in &doc.results {
        for m in &res.characteristic_measurements {
            out.insert(canonical_measurement_key(
                m,
                res.report_number.as_deref(),
                &device_by_id,
                &item_by_id,
                &nominal_by_id,
                &path_by_id,
                &comp_by_id,
            ));
        }
    }
    out
}

#[cfg(test)]
fn canonical_measurement_key(
    m: &QifCharacteristicMeasurement,
    report_number: Option<&str>,
    device_by_id: &BTreeMap<u64, &QifMeasurementDevice>,
    item_by_id: &BTreeMap<u64, &QifCharacteristicItem>,
    nominal_by_id: &BTreeMap<u64, &crate::model::QifCharacteristicNominal>,
    path_by_id: &BTreeMap<u64, &crate::model::QifAssemblyPath>,
    comp_by_id: &BTreeMap<u64, &crate::model::QifComponentMeta>,
) -> SemanticMeasurementKey {
    let nominal_label = m
        .characteristic_item_id
        .and_then(|cid| item_by_id.get(&cid))
        .and_then(|item| item.nominal_id)
        .and_then(|nid| nominal_by_id.get(&nid))
        .and_then(|nom| nom.qpid.clone().or_else(|| nom.name.clone()))
        .or_else(|| {
            m.characteristic_item_id
                .and_then(|cid| item_by_id.get(&cid))
                .and_then(|item| item.qpid.clone().or_else(|| item.name.clone()))
        })
        .unwrap_or_else(|| m.kind.clone());

    let path_id = m.assembly_path_id.or_else(|| {
        m.characteristic_item_id
            .and_then(|cid| item_by_id.get(&cid))
            .and_then(|item| item.assembly_path_id)
    });
    let assembly_path_signature = path_id
        .and_then(|pid| path_by_id.get(&pid))
        .map(|path| {
            if path.component_qpids.is_empty() {
                path.component_ids
                    .iter()
                    .filter_map(|cid| comp_by_id.get(cid))
                    .map(|c| {
                        c.qpid
                            .clone()
                            .or_else(|| c.name.clone())
                            .unwrap_or_default()
                    })
                    .collect()
            } else {
                path.component_qpids.clone()
            }
        })
        .unwrap_or_default();

    let mut actual_device_keys: Vec<_> = m
        .actual_device_ids
        .iter()
        .filter_map(|did| device_by_id.get(did))
        .map(|d| device_semantic_tuple(d))
        .collect();
    actual_device_keys.sort();

    SemanticMeasurementKey {
        characteristic_nominal_qpid_or_name: nominal_label,
        assembly_path_signature,
        value_bits: m.value.map(f64::to_bits),
        unit_name: m.unit_name.clone(),
        reported_decision: m.reported_decision.clone(),
        report_number: report_number.map(str::to_owned),
        actual_device_keys,
        is_reevaluation: m.is_reevaluation,
    }
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CanonicalStudyKey {
    study_qpid_or_name: String,
    kind: String,
    plan_version: Option<String>,
    actual_device_keys: Vec<DeviceSemanticKey>,
    planned_device_keys: Vec<DeviceSemanticKey>,
    reported_statistics: BTreeMap<String, String>,
}

#[cfg(test)]
fn canonical_study_keys(doc: &QifExchangeDocument) -> BTreeSet<CanonicalStudyKey> {
    let device_by_id: BTreeMap<u64, &QifMeasurementDevice> =
        doc.resources.devices.iter().map(|d| (d.id, d)).collect();
    let mut out = BTreeSet::new();
    for s in &doc.statistics {
        let mut actual_device_keys: Vec<_> = s
            .actual_device_ids
            .iter()
            .filter_map(|did| device_by_id.get(did))
            .map(|d| device_semantic_tuple(d))
            .collect();
        actual_device_keys.sort();
        let mut planned_device_keys: Vec<_> = s
            .planned_device_ids
            .iter()
            .filter_map(|did| device_by_id.get(did))
            .map(|d| device_semantic_tuple(d))
            .collect();
        planned_device_keys.sort();
        out.insert(CanonicalStudyKey {
            study_qpid_or_name: s
                .qpid
                .clone()
                .or_else(|| s.name.clone())
                .unwrap_or_else(|| s.kind.clone()),
            kind: s.kind.clone(),
            plan_version: s.plan_version.clone(),
            actual_device_keys,
            planned_device_keys,
            reported_statistics: s.reported_statistics.clone(),
        });
    }
    out
}

/// Exports one statistical study together with its referenced device records,
/// calibration snapshots, plan version, rule sets, and supplier results so
/// later edits to other studies or current calibrations cannot rewrite it.
#[cfg(test)]
pub(crate) fn export_study_with_dependencies(
    doc: &QifExchangeDocument,
    study_id: u64,
) -> Result<QifExchangeDocument, CodecError> {
    let Some(study) = doc.statistics.iter().find(|s| s.id == study_id).cloned() else {
        return Err(CodecError::malformed(format!(
            "QIF StatisticalStudy id={study_id} not found"
        )));
    };
    let mut needed_devices: BTreeSet<u64> = study
        .planned_device_ids
        .iter()
        .chain(study.actual_device_ids.iter())
        .copied()
        .collect();
    for ev in &study.device_evidence {
        if let Some(did) = ev.device_id {
            needed_devices.insert(did);
        }
    }
    let devices: Vec<_> = doc
        .resources
        .devices
        .iter()
        .filter(|d| needed_devices.contains(&d.id))
        .cloned()
        .collect();
    let plans: Vec<_> = study
        .plan_id
        .and_then(|pid| doc.plans.iter().find(|p| p.id == pid).cloned())
        .into_iter()
        .collect();

    Ok(QifExchangeDocument {
        context: doc.context.clone(),
        product_meta: doc.product_meta.clone(),
        datums: doc.datums.clone(),
        features: doc.features.clone(),
        characteristics: doc.characteristics.clone(),
        resources: crate::model::QifMeasurementResources {
            devices,
            fixtures: doc.resources.fixtures.clone(),
            sensors: doc.resources.sensors.clone(),
            rooms: doc.resources.rooms.clone(),
        },
        rules: doc.rules.clone(),
        plans,
        results: doc.results.clone(),
        statistics: vec![study],
    })
}

/// Cross-file binding check across multiple offline QIF documents:
/// - Resolves `ExternalItem` references against matching referenced documents.
/// - Detects characteristic-kind mismatches (e.g. diameter pointing to position).
/// - Detects shared `QPId` collisions with differing content without overwriting
///   or duplicating observations.
#[cfg(test)]
pub(crate) fn check_cross_file_bindings(docs: &[&QifExchangeDocument]) -> Vec<QifDiagnostic> {
    let mut diagnostics = Vec::new();
    let mut by_qpid: BTreeMap<&str, &QifExchangeDocument> = BTreeMap::new();

    for &doc in docs {
        if let Some(qpid) = doc.context.qpid.as_deref() {
            if let Some(existing) = by_qpid.get(qpid) {
                let cmp = compare_exchange(existing, doc);
                if !cmp.equivalent {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::SharedQpidConflict,
                        Some(qpid.to_owned()),
                        format!(
                            "two QIF documents share QPId `{qpid}` with differing content; originals retained without overwriting"
                        ),
                    ));
                }
            } else {
                by_qpid.insert(qpid, doc);
            }
        }
    }

    for &doc in docs {
        let ext_refs: BTreeMap<u64, _> = doc
            .context
            .external_documents
            .iter()
            .map(|r| (r.id, r))
            .collect();
        for res in &doc.results {
            for meas in &res.characteristic_measurements {
                let Some(ext_item) = &meas.external_item_ref else {
                    continue;
                };
                let Some(ext_ref) = ext_refs.get(&ext_item.document_ref_id) else {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::ExternalReferenceUnresolved,
                        Some(format!("measurement:{}", meas.id)),
                        format!(
                            "Measurement id={} references unknown document ref id={}",
                            meas.id, ext_item.document_ref_id
                        ),
                    ));
                    continue;
                };
                let Some(target_doc) = ext_ref.qpid.as_deref().and_then(|q| by_qpid.get(q)) else {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::ExternalReferenceUnresolved,
                        Some(format!("doc-ref:{}", ext_ref.id)),
                        format!(
                            "Measurement id={} external document ref id={} is absent offline",
                            meas.id, ext_ref.id
                        ),
                    ));
                    continue;
                };
                let Some(target_item) = target_doc
                    .characteristics
                    .items
                    .iter()
                    .find(|i| i.id == ext_item.item_id)
                else {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::ExternalReferenceUnresolved,
                        Some(format!("doc-ref:{}", ext_ref.id)),
                        format!(
                            "Measurement id={} external item id={} not found in document ref id={}",
                            meas.id, ext_item.item_id, ext_ref.id
                        ),
                    ));
                    continue;
                };
                if !characteristic_kinds_compatible(&meas.kind, &target_item.kind) {
                    diagnostics.push(QifDiagnostic::new(
                        QifLossCode::ExternalItemMismatch,
                        Some(format!("doc-ref:{}", ext_ref.id)),
                        format!(
                            "Measurement id={} ({}) points to external item id={} ({}) at document reference {}",
                            meas.id, meas.kind, ext_item.item_id, target_item.kind, ext_ref.id
                        ),
                    ));
                }
            }
        }
    }

    diagnostics
}

#[cfg(test)]
fn characteristic_kinds_compatible(measurement_kind: &str, item_kind: &str) -> bool {
    let m_stem = strip_characteristic_suffix(measurement_kind);
    let i_stem = strip_characteristic_suffix(item_kind);
    m_stem.eq_ignore_ascii_case(i_stem)
}

#[cfg(test)]
fn strip_characteristic_suffix(kind: &str) -> &str {
    for suffix in [
        "CharacteristicMeasurement",
        "CharacteristicItem",
        "CharacteristicNominal",
        "CharacteristicDefinition",
    ] {
        if let Some(stem) = kind.strip_suffix(suffix) {
            return stem;
        }
    }
    kind
}

/// Applies an observation edit and invalidates any prior caller verification
/// status so stale verification can never carry over to modified bytes.
#[cfg(test)]
pub(crate) fn record_observation_edit(doc: &mut QifExchangeDocument, new_bytes: &[u8]) {
    let new_digest = sha256_hex(new_bytes);
    if doc.context.verification_state == QifVerificationState::VerifiedByCaller {
        doc.context.verification_state = QifVerificationState::InvalidatedByEdit;
    }
    if let Some(sig) = doc.context.signature.as_mut() {
        if sig.verification_state == QifVerificationState::VerifiedByCaller {
            sig.verification_state = QifVerificationState::InvalidatedByEdit;
        }
    }
    doc.context.current_bytes_sha256 = Some(new_digest);
}
