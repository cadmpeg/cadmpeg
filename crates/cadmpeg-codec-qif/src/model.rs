// SPDX-License-Identifier: Apache-2.0
//! Typed ISO 23952 QIF 3.0 exchange model retained in the `qif` native namespace.
//!
//! All inspection requirements, occurrences, assembly paths, resources, rules,
//! plans, results, statistical studies, external document references, and
//! signature metadata stay typed and distinct from neutral CADIR geometry.

use std::collections::BTreeMap;

#[cfg(test)]
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::ids::Identity;
use serde::{Deserialize, Serialize};

use crate::ids;

pub(crate) const ARENA_DOCUMENTS: &str = "documents";
pub(crate) const ARENA_PRODUCT_META: &str = "product_meta";
pub(crate) const ARENA_DATUMS: &str = "datums";
pub(crate) const ARENA_FEATURES: &str = "features";
pub(crate) const ARENA_CHARACTERISTICS: &str = "characteristics";
pub(crate) const ARENA_RESOURCES: &str = "resources";
pub(crate) const ARENA_RULES: &str = "rules";
pub(crate) const ARENA_PLANS: &str = "plans";
pub(crate) const ARENA_RESULTS: &str = "results";
pub(crate) const ARENA_STATISTICS: &str = "statistics";

pub(crate) const ALL_ARENAS: &[&str] = &[
    ARENA_DOCUMENTS,
    ARENA_PRODUCT_META,
    ARENA_DATUMS,
    ARENA_FEATURES,
    ARENA_CHARACTERISTICS,
    ARENA_RESOURCES,
    ARENA_RULES,
    ARENA_PLANS,
    ARENA_RESULTS,
    ARENA_STATISTICS,
];

/// Normalizes `-0.0` to `+0.0` and rejects non-finite scalars.
pub(crate) fn clean_finite(value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    Some(if value == 0.0 { 0.0 } else { value })
}

/// Complete typed QIF 3.0 exchange aggregate.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifExchangeDocument {
    pub(crate) context: QifDocumentContext,
    pub(crate) product_meta: QifProductMeta,
    pub(crate) datums: QifDatumSet,
    pub(crate) features: QifFeatureSet,
    pub(crate) characteristics: QifCharacteristicSet,
    pub(crate) resources: QifMeasurementResources,
    pub(crate) rules: QifRuleSets,
    pub(crate) plans: Vec<QifPlan>,
    pub(crate) results: Vec<QifMeasurementResults>,
    pub(crate) statistics: Vec<QifStatisticalStudy>,
}

/// Verification state of optional XML digital signatures.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QifVerificationState {
    #[default]
    Unsigned,
    /// `<Signature>` element is structurally present, not cryptographically verified.
    StructurallySignedNotVerified,
    /// Cryptographic verification was explicitly performed externally by the caller.
    VerifiedByCaller,
    /// Covered observation bytes were edited after prior verification.
    InvalidatedByEdit,
}

/// Metadata retained for an optional `<ds:Signature>` / `<Signature>` envelope.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifSignatureRecord {
    pub(crate) present: bool,
    pub(crate) namespace: Option<String>,
    pub(crate) signature_id: Option<String>,
    pub(crate) reference_uris: Vec<String>,
    pub(crate) digest_method: Option<String>,
    pub(crate) signature_method: Option<String>,
    pub(crate) verification_state: QifVerificationState,
}

/// An external QIF or AP242 document reference preserved without network fetching.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifExternalDocRef {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) uri: Option<String>,
    pub(crate) file_name: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) description: Option<String>,
    /// Always preserved as unresolved offline unless explicitly supplied by caller.
    pub(crate) resolved_offline: bool,
}

/// Scoped external entity reference (e.g., AP242 persistent ID / anchor).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifExternalEntityRef {
    pub(crate) document_ref_id: Option<u64>,
    pub(crate) entity_id: String,
    pub(crate) schema_or_standard: Option<String>,
    pub(crate) scope: Option<String>,
}

/// External characteristic/feature item reference (`Primitives.xsd` `ExternalItem`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifExternalItemRef {
    pub(crate) document_ref_id: u64,
    pub(crate) item_id: u64,
    pub(crate) item_qpid: Option<String>,
    pub(crate) expected_kind: Option<String>,
}

/// Alternative unit definition declared under `<FileUnits>/<OtherUnits>`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifOtherUnit {
    pub(crate) id: u64,
    pub(crate) kind: String,
    pub(crate) unit_name: Option<String>,
    pub(crate) si_unit_name: Option<String>,
    pub(crate) conversion_factor: Option<f64>,
}

/// Document-level context and provenance.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifDocumentContext {
    pub(crate) version_qif: Option<String>,
    pub(crate) namespace: Option<String>,
    pub(crate) id_max: Option<u64>,
    pub(crate) qpid: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) report_number: Option<String>,
    pub(crate) time_created: Option<String>,
    pub(crate) linear_unit_name: Option<String>,
    pub(crate) linear_si_unit_name: Option<String>,
    pub(crate) linear_conversion_factor: Option<f64>,
    pub(crate) angular_unit_name: Option<String>,
    pub(crate) angular_conversion_factor: Option<f64>,
    pub(crate) other_units: Vec<QifOtherUnit>,
    pub(crate) external_documents: Vec<QifExternalDocRef>,
    pub(crate) schema_locations: Vec<String>,
    pub(crate) signature: Option<QifSignatureRecord>,
    pub(crate) original_bytes_sha256: Option<String>,
    pub(crate) current_bytes_sha256: Option<String>,
    pub(crate) verification_state: QifVerificationState,
    pub(crate) header_name: Option<String>,
    pub(crate) header_description: Option<String>,
    pub(crate) header_model_number: Option<String>,
    pub(crate) header_scope: Option<String>,
    pub(crate) header_timestamp: Option<String>,
    pub(crate) application_name: Option<String>,
    pub(crate) application_org: Option<String>,
    pub(crate) author_name: Option<String>,
    pub(crate) author_org: Option<String>,
    pub(crate) standards: Vec<QifStandardRef>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifStandardRef {
    pub(crate) id: u64,
    pub(crate) organization: Option<String>,
    pub(crate) designator: Option<String>,
}

/// Wrapper record for `ARENA_DOCUMENTS`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifDocumentRecord {
    pub(crate) id: Identity,
    pub(crate) context: QifDocumentContext,
}

impl QifDocumentRecord {
    pub(crate) fn from_context(context: QifDocumentContext) -> Self {
        Self {
            id: ids::native_record("document", 0),
            context,
        }
    }
}

/// Assembly path mapping local path ID to ordered component IDs and persistent names.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifAssemblyPath {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) component_ids: Vec<u64>,
    pub(crate) component_qpids: Vec<String>,
}

/// Metadata retained for one QIF `<Part>` or `<Assembly>`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifProductNodeMeta {
    pub(crate) id: u64,
    pub(crate) is_assembly: bool,
    pub(crate) name: Option<String>,
    pub(crate) qpid: Option<String>,
    pub(crate) model_number: Option<String>,
    pub(crate) revision: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) body_ids: Vec<u64>,
    pub(crate) component_ids: Vec<u64>,
    pub(crate) external_ref: Option<String>,
}

/// Metadata retained for one QIF `<Component>`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifComponentMeta {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) qpid: Option<String>,
    pub(crate) target_part_id: Option<u64>,
    pub(crate) target_assembly_id: Option<u64>,
    pub(crate) transform_id: Option<u64>,
    pub(crate) hidden: Option<bool>,
}

/// Occurrence / assembly-path metadata kept alongside neutral `ProductDefinition`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifProductMeta {
    pub(crate) nodes: Vec<QifProductNodeMeta>,
    pub(crate) components: Vec<QifComponentMeta>,
    pub(crate) assembly_paths: Vec<QifAssemblyPath>,
}

/// Wrapper record for `ARENA_PRODUCT_META`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifProductMetaRecord {
    pub(crate) id: Identity,
    pub(crate) meta: QifProductMeta,
}

impl QifProductMetaRecord {
    pub(crate) fn new(meta: QifProductMeta) -> Self {
        Self {
            id: ids::native_record("product-meta", 0),
            meta,
        }
    }
}

/// Datum definition, targets, and ordered datum reference frames.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifDatumSet {
    pub(crate) definitions: Vec<QifDatumDefinition>,
    pub(crate) targets: Vec<QifDatumTarget>,
    pub(crate) reference_frames: Vec<QifDatumReferenceFrame>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifDatumDefinition {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) feature_nominal_ids: Vec<u64>,
    pub(crate) target_ids: Vec<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifDatumTarget {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) datum_id: Option<u64>,
    pub(crate) form: Option<String>,
    pub(crate) feature_nominal_id: Option<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifDrfDatumRef {
    /// 1-based datum precedence order (`primary = 1`, `secondary = 2`, `tertiary = 3`).
    pub(crate) precedence: Option<u32>,
    pub(crate) datum_id: u64,
    pub(crate) material_condition: Option<String>,
    pub(crate) modifiers: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifDatumReferenceFrame {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    /// Ordered sequence of datum references.
    pub(crate) datums: Vec<QifDrfDatumRef>,
}

/// Wrapper record for `ARENA_DATUMS`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifDatumRecord {
    pub(crate) id: Identity,
    pub(crate) datums: QifDatumSet,
}

impl QifDatumRecord {
    pub(crate) fn new(datums: QifDatumSet) -> Self {
        Self {
            id: ids::native_record("datums", 0),
            datums,
        }
    }
}

/// Three-tier QIF feature model (`Definitions`, `Nominals`, `Items`).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifFeatureSet {
    pub(crate) definitions: Vec<QifFeatureDefinition>,
    pub(crate) nominals: Vec<QifFeatureNominal>,
    pub(crate) items: Vec<QifFeatureItem>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifFeatureDefinition {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) size: Option<f64>,
    pub(crate) unit_id: Option<u64>,
    pub(crate) unit_name: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifFeatureNominal {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) definition_id: Option<u64>,
    /// Internal topology IDs (e.g., two split cylindrical faces of one bore).
    pub(crate) entity_internal_ids: Vec<u64>,
    /// Scoped external IDs (e.g., AP242 persistent IDs / anchors).
    pub(crate) entity_external_ids: Vec<QifExternalEntityRef>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifFeatureItem {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) definition_id: Option<u64>,
    pub(crate) nominal_id: Option<u64>,
    pub(crate) assembly_path_id: Option<u64>,
    pub(crate) component_id: Option<u64>,
    pub(crate) entity_internal_ids: Vec<u64>,
    pub(crate) entity_external_ids: Vec<QifExternalEntityRef>,
}

/// Wrapper record for `ARENA_FEATURES`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifFeatureRecord {
    pub(crate) id: Identity,
    pub(crate) features: QifFeatureSet,
}

impl QifFeatureRecord {
    pub(crate) fn new(features: QifFeatureSet) -> Self {
        Self {
            id: ids::native_record("features", 0),
            features,
        }
    }
}

/// Three-tier QIF characteristic model (`Definitions`, `Nominals`, `Items`).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifCharacteristicSet {
    pub(crate) formal_standard_id: Option<u64>,
    pub(crate) formal_standard: Option<String>,
    pub(crate) definitions: Vec<QifCharacteristicDefinition>,
    pub(crate) nominals: Vec<QifCharacteristicNominal>,
    pub(crate) items: Vec<QifCharacteristicItem>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifCharacteristicDefinition {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) tolerance_value: Option<f64>,
    pub(crate) unit_id: Option<u64>,
    pub(crate) unit_name: Option<String>,
    pub(crate) zone_shape: Option<String>,
    pub(crate) material_condition: Option<String>,
    pub(crate) datum_reference_frame_id: Option<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifCharacteristicNominal {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) definition_id: Option<u64>,
    pub(crate) nominal_value: Option<f64>,
    pub(crate) unit_id: Option<u64>,
    pub(crate) unit_name: Option<String>,
    pub(crate) datum_reference_frame_id: Option<u64>,
    pub(crate) feature_nominal_ids: Vec<u64>,
    pub(crate) external_entity_refs: Vec<QifExternalEntityRef>,
    pub(crate) revision: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifCharacteristicItem {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) definition_id: Option<u64>,
    pub(crate) nominal_id: Option<u64>,
    pub(crate) feature_item_ids: Vec<u64>,
    pub(crate) assembly_path_id: Option<u64>,
    pub(crate) component_id: Option<u64>,
    pub(crate) revision: Option<String>,
    pub(crate) key_characteristic: Option<bool>,
    pub(crate) external_item_ref: Option<QifExternalItemRef>,
}

/// Wrapper record for `ARENA_CHARACTERISTICS`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifCharacteristicRecord {
    pub(crate) id: Identity,
    pub(crate) characteristics: QifCharacteristicSet,
}

impl QifCharacteristicRecord {
    pub(crate) fn new(characteristics: QifCharacteristicSet) -> Self {
        Self {
            id: ids::native_record("characteristics", 0),
            characteristics,
        }
    }
}

/// Calibration snapshot on a measurement device.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifCalibrationRecord {
    pub(crate) id: u64,
    pub(crate) date: Option<String>,
    pub(crate) valid_until: Option<String>,
    pub(crate) is_current: bool,
    pub(crate) certificate_number: Option<String>,
    pub(crate) uncertainty: Option<f64>,
    pub(crate) status: Option<String>,
}

/// Measurement device with semantic identity (`manufacturer`, `model_number`, `serial_number`, `qpid`).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifMeasurementDevice {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) manufacturer: Option<String>,
    pub(crate) model_number: Option<String>,
    pub(crate) serial_number: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) calibrations: Vec<QifCalibrationRecord>,
}

impl QifMeasurementDevice {
    /// Returns a semantic key that never conflates display name or repeated local ID.
    #[cfg(test)]
    pub(crate) fn semantic_key(&self) -> (Option<&str>, Option<&str>, Option<&str>, Option<&str>) {
        (
            self.manufacturer.as_deref(),
            self.model_number.as_deref(),
            self.serial_number.as_deref(),
            self.qpid.as_deref(),
        )
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifFixture {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) model_number: Option<String>,
    pub(crate) serial_number: Option<String>,
    pub(crate) description: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifNamedResource {
    pub(crate) id: u64,
    pub(crate) kind: String,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) model_number: Option<String>,
    pub(crate) serial_number: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifMeasurementResources {
    pub(crate) devices: Vec<QifMeasurementDevice>,
    pub(crate) fixtures: Vec<QifFixture>,
    pub(crate) sensors: Vec<QifNamedResource>,
    pub(crate) rooms: Vec<QifNamedResource>,
}

/// Wrapper record for `ARENA_RESOURCES`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifResourceRecord {
    pub(crate) id: Identity,
    pub(crate) resources: QifMeasurementResources,
}

impl QifResourceRecord {
    pub(crate) fn new(resources: QifMeasurementResources) -> Self {
        Self {
            id: ids::native_record("resources", 0),
            resources,
        }
    }
}

/// Plan-creation rule sets kept distinct from refinement rule sets.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifRuleSets {
    pub(crate) plan_creation_rules: Vec<QifRuleGroup>,
    pub(crate) refinement_rules: Vec<QifRuleGroup>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifRuleGroup {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) kind: String,
    pub(crate) is_refinement: bool,
    pub(crate) description: Option<String>,
    pub(crate) rules_summary: Vec<String>,
}

/// Wrapper record for `ARENA_RULES`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifRuleRecord {
    pub(crate) id: Identity,
    pub(crate) rules: QifRuleSets,
}

impl QifRuleRecord {
    pub(crate) fn new(rules: QifRuleSets) -> Self {
        Self {
            id: ids::native_record("rules", 0),
            rules,
        }
    }
}

/// Both legal QIF plan-reference alternatives (`PlanId` vs `ExternalPlanRef`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum QifPlanRef {
    Local {
        plan_id: u64,
        plan_element_id: Option<u64>,
    },
    External {
        document_ref_id: u64,
        plan_qpid: Option<String>,
        plan_element_id: Option<u64>,
    },
}

/// Kind of inspection plan action, distinguishing acquisition from evaluation/re-evaluation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QifPlanActionKind {
    #[default]
    Container,
    MeasureFeature,
    EvaluateCharacteristic,
    ReEvaluateCharacteristic,
    MeasureEvaluateAll,
    MeasureEvaluateSpecified,
    ActionGroup,
}

/// Preferred or alternate measurement method with its own fixture/device bindings.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifActionMethod {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) is_preferred: bool,
    pub(crate) selected: bool,
    pub(crate) fixture_ids: Vec<u64>,
    pub(crate) device_ids: Vec<u64>,
    pub(crate) sensor_ids: Vec<u64>,
    pub(crate) alternate_method_ids: Vec<u64>,
    pub(crate) description: Option<String>,
}

/// Plan element retaining ordered vs unordered semantics and item references.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifPlanElement {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) ordered: bool,
    pub(crate) action_kind: QifPlanActionKind,
    pub(crate) is_reevaluation: bool,
    pub(crate) characteristic_item_ids: Vec<u64>,
    pub(crate) feature_item_ids: Vec<u64>,
    pub(crate) child_element_ids: Vec<u64>,
    pub(crate) action_method_ids: Vec<u64>,
    pub(crate) plan_ref: Option<QifPlanRef>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifPlan {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) root_element_id: Option<u64>,
    pub(crate) creation_rule_ids: Vec<u64>,
    pub(crate) refinement_rule_ids: Vec<u64>,
    pub(crate) elements: Vec<QifPlanElement>,
    pub(crate) action_methods: Vec<QifActionMethod>,
}

/// Wrapper record for `ARENA_PLANS`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifPlanRecord {
    pub(crate) id: Identity,
    pub(crate) plan: QifPlan,
}

impl QifPlanRecord {
    pub(crate) fn new(plan: QifPlan) -> Self {
        Self {
            id: ids::native_record("plan", plan.id),
            plan,
        }
    }
}

/// Actual manufactured component instance in `<Results>`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifActualComponent {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) serial_number: Option<String>,
    pub(crate) part_id: Option<u64>,
    pub(crate) component_id: Option<u64>,
    pub(crate) assembly_path_id: Option<u64>,
    pub(crate) revision: Option<String>,
    pub(crate) status: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifMeasuredFeature {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) feature_item_id: Option<u64>,
    pub(crate) external_item_ref: Option<QifExternalItemRef>,
    pub(crate) assembly_path_id: Option<u64>,
    pub(crate) actual_component_id: Option<u64>,
    pub(crate) status: Option<String>,
    pub(crate) measured_time: Option<String>,
    pub(crate) actual_device_ids: Vec<u64>,
}

/// One measured characteristic observation preserving value, units, decision, and lineage.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifCharacteristicMeasurement {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) characteristic_item_id: Option<u64>,
    pub(crate) external_item_ref: Option<QifExternalItemRef>,
    pub(crate) assembly_path_id: Option<u64>,
    pub(crate) actual_component_id: Option<u64>,
    pub(crate) value: Option<f64>,
    pub(crate) unit_id: Option<u64>,
    pub(crate) unit_name: Option<String>,
    /// Author-reported status / decision (`PASS`, `FAIL`, `INDETERMINATE`, etc.). Never recomputed.
    pub(crate) reported_decision: Option<String>,
    pub(crate) is_reevaluation: bool,
    pub(crate) acquisition_id: Option<u64>,
    pub(crate) measured_time: Option<String>,
    pub(crate) planned_device_ids: Vec<u64>,
    pub(crate) actual_device_ids: Vec<u64>,
    pub(crate) fixture_ids: Vec<u64>,
    pub(crate) revision: Option<String>,
    pub(crate) feature_measurement_ids: Vec<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifMeasurementResults {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    /// Report number on this measurement set (distinct from document-level `report_number`).
    pub(crate) report_number: Option<String>,
    pub(crate) plan_ref: Option<QifPlanRef>,
    pub(crate) is_reevaluation: bool,
    pub(crate) inspection_status: Option<String>,
    pub(crate) actual_components: Vec<QifActualComponent>,
    pub(crate) measured_features: Vec<QifMeasuredFeature>,
    pub(crate) characteristic_measurements: Vec<QifCharacteristicMeasurement>,
}

/// Wrapper record for `ARENA_RESULTS`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifResultsRecord {
    pub(crate) id: Identity,
    pub(crate) results: QifMeasurementResults,
}

impl QifResultsRecord {
    pub(crate) fn new(results: QifMeasurementResults) -> Self {
        Self {
            id: ids::native_record("results", results.id),
            results,
        }
    }
}

/// Evidence binding a statistical study to an actual instrument (distinct from planned resources).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifDeviceEvidence {
    pub(crate) role: String,
    pub(crate) device_id: Option<u64>,
    pub(crate) device_qpid: Option<String>,
    pub(crate) calibration_id: Option<u64>,
    pub(crate) calibration_date: Option<String>,
    /// `true` when this evidence came from actual execution rather than the plan.
    pub(crate) is_actual: bool,
    /// `true` when an actual device reference was absent or unresolvable (stays unknown).
    pub(crate) is_unknown: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifNumericReading {
    pub(crate) value: f64,
    pub(crate) unit_name: Option<String>,
    pub(crate) observation_tag: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifExclusionByIndex {
    /// 1-based index into `MeasuredValues::values`.
    pub(crate) index: u64,
    pub(crate) reason: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifMeasurementRef {
    pub(crate) measurement_id: u64,
    pub(crate) measurement_qpid: Option<String>,
    pub(crate) value: Option<f64>,
    pub(crate) unit_name: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QifExclusionById {
    pub(crate) measurement_id: u64,
    pub(crate) measurement_qpid: Option<String>,
    pub(crate) reason: Option<String>,
}

/// The two legal QIF statistics alternatives (`Statistics.xsd`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum QifReadingSet {
    /// Positional values with 1-based index exclusions.
    MeasuredValues {
        values: Vec<QifNumericReading>,
        exclusions: Vec<QifExclusionByIndex>,
    },
    /// Measurement ID references with ID-bound exclusions.
    MeasuredIds {
        measurements: Vec<QifMeasurementRef>,
        exclusions: Vec<QifExclusionById>,
    },
}

#[cfg(test)]
impl QifReadingSet {
    /// Evaluates retained observations and returns `(retained_values, check_mean)`.
    /// Does not modify excluded observations, reasons, or reported statistics.
    pub(crate) fn evaluate_retained(&self) -> (Vec<f64>, Option<f64>) {
        let retained: Vec<f64> = match self {
            Self::MeasuredValues { values, exclusions } => values
                .iter()
                .enumerate()
                .filter(|(idx, _)| {
                    let Some(one_based) = u64::try_from(*idx).ok().and_then(|v| v.checked_add(1))
                    else {
                        return false;
                    };
                    !exclusions.iter().any(|ex| ex.index == one_based)
                })
                .map(|(_, r)| r.value)
                .collect(),
            Self::MeasuredIds {
                measurements,
                exclusions,
            } => measurements
                .iter()
                .filter(|m| {
                    !exclusions
                        .iter()
                        .any(|ex| ex.measurement_id == m.measurement_id)
                })
                .filter_map(|m| m.value)
                .collect(),
        };
        if retained.is_empty() {
            return (retained, None);
        }
        let sum: f64 = retained.iter().copied().sum();
        let mean = u32::try_from(retained.len())
            .ok()
            .and_then(|count| clean_finite(sum / f64::from(count)));
        (retained, mean)
    }

    /// Moves reading at 0-based `from` to 0-based `to`:
    /// - For `MeasuredValues`, updates 1-based exclusion indices to track the moved reading.
    /// - For `MeasuredIds`, keeps exclusions attached to `measurement_id` unchanged.
    pub(crate) fn move_reading(&mut self, from: usize, to: usize) {
        match self {
            Self::MeasuredValues { values, exclusions } => {
                if from >= values.len() || to >= values.len() || from == to {
                    return;
                }
                let item = values.remove(from);
                values.insert(to, item);
                let (Some(from_1), Some(to_1)) = (
                    u64_from_index(from).checked_add(1),
                    u64_from_index(to).checked_add(1),
                ) else {
                    return;
                };
                for ex in exclusions.iter_mut() {
                    if ex.index == from_1 {
                        ex.index = to_1;
                    } else if from_1 < to_1 && ex.index > from_1 && ex.index <= to_1 {
                        ex.index -= 1;
                    } else if to_1 < from_1 && ex.index >= to_1 && ex.index < from_1 {
                        ex.index += 1;
                    }
                }
            }
            Self::MeasuredIds {
                measurements,
                exclusions: _,
            } => {
                if from >= measurements.len() || to >= measurements.len() || from == to {
                    return;
                }
                let item = measurements.remove(from);
                measurements.insert(to, item);
            }
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifSubgroup {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) measurement_ids: Vec<u64>,
    pub(crate) excluded_ids: Vec<QifExclusionById>,
    pub(crate) excluded_indices: Vec<QifExclusionByIndex>,
    pub(crate) reported_statistics: BTreeMap<String, String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifStatisticalStudy {
    pub(crate) id: u64,
    pub(crate) qpid: Option<String>,
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) plan_id: Option<u64>,
    pub(crate) plan_version: Option<String>,
    pub(crate) report_number: Option<String>,
    pub(crate) characteristic_item_ids: Vec<u64>,
    pub(crate) planned_device_ids: Vec<u64>,
    pub(crate) actual_device_ids: Vec<u64>,
    pub(crate) device_evidence: Vec<QifDeviceEvidence>,
    pub(crate) reading_sets: Vec<QifReadingSet>,
    pub(crate) subgroups: Vec<QifSubgroup>,
    /// Author/supplier reported statistics preserved verbatim.
    pub(crate) reported_statistics: BTreeMap<String, String>,
}

/// Wrapper record for `ARENA_STATISTICS`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct QifStatisticsRecord {
    pub(crate) id: Identity,
    pub(crate) study: QifStatisticalStudy,
}

impl QifStatisticsRecord {
    pub(crate) fn new(study: QifStatisticalStudy) -> Self {
        Self {
            id: ids::native_record("study", study.id),
            study,
        }
    }
}
