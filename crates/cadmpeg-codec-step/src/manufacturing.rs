// SPDX-License-Identifier: Apache-2.0
//! STEP AP242 manufacturing operation history, work-instruction links,
//! inspection evidence, and task-method control graphs (`#5802`).
//!
//! Two native arenas keep actual executed operations strictly separate from
//! declared task-method plans:
//! - [`crate::native::MANUFACTURING_OPERATIONS_ARENA`] holds
//!   [`StepManufacturingOperationHistory`] records (executed/directed actions,
//!   explicitly-roled `ACTION_RELATIONSHIP` links, work-instruction documents
//!   and revisions, assigned responsibilities, and scoped inspection
//!   observations).
//! - [`crate::native::TASK_METHOD_GRAPHS_ARENA`] holds [`StepTaskMethodGraph`]
//!   records (`TASK_METHOD`, `TASK_METHOD_VERSION`, `TASK_INVOCATION`,
//!   `TASK_ELEMENT`, `TASK_ELEMENT_SEQUENCE`, `DECISION_POINT`,
//!   `LOOPING_ELEMENT`, `EXIT_LOOP`, `CONCURRENT_TASK_ELEMENT`, and explicit
//!   element/version relationships).
//!
//! Never infers chronology from Part 21 physical record order, never treats
//! every `ACTION_RELATIONSHIP` as precedence, never turns a legal
//! `LOOPING_ELEMENT` in a method graph into an illegal cycle in an action
//! precedence graph, and never executes a plan or spawns extra invocations
//! from a loop.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{Identity, IdentityKey};
use serde::{Deserialize, Serialize};

use crate::ids::{self, kind};

cadmpeg_core::named_optional_field!(deserialize_doc_id, String, "doc_id");
cadmpeg_core::named_optional_field!(deserialize_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_description, String, "description");
cadmpeg_core::named_optional_field!(deserialize_kind, String, "kind");
cadmpeg_core::named_optional_field!(deserialize_revision, String, "revision");
cadmpeg_core::named_optional_field!(deserialize_location, String, "location");
cadmpeg_core::named_optional_field!(deserialize_source_entity, String, "source_entity");
cadmpeg_core::named_optional_field!(deserialize_role, String, "role");
cadmpeg_core::named_optional_field!(deserialize_organization_id, String, "organization_id");
cadmpeg_core::named_optional_field!(deserialize_organization_name, String, "organization_name");
cadmpeg_core::named_optional_field!(deserialize_person_id, String, "person_id");
cadmpeg_core::named_optional_field!(deserialize_person_last_name, String, "person_last_name");
cadmpeg_core::named_optional_field!(deserialize_person_first_name, String, "person_first_name");
cadmpeg_core::named_optional_field!(deserialize_value_mm, f64, "value_mm");
cadmpeg_core::named_optional_field!(deserialize_raw_value, String, "raw_value");
cadmpeg_core::named_optional_field!(deserialize_unit, String, "unit");
cadmpeg_core::named_optional_field!(deserialize_directive, String, "directive");
cadmpeg_core::named_optional_field!(deserialize_method_key, String, "method_key");
cadmpeg_core::named_optional_field!(
    deserialize_document_overrides,
    Vec<String>,
    "document_overrides"
);
cadmpeg_core::named_optional_field!(deserialize_target_part, String, "target_part");
cadmpeg_core::named_optional_field!(deserialize_target_feature, String, "target_feature");
cadmpeg_core::named_optional_field!(
    deserialize_task_invocation_key,
    String,
    "task_invocation_key"
);
cadmpeg_core::named_optional_field!(deserialize_part_entity, String, "part_entity");
cadmpeg_core::named_optional_field!(
    deserialize_invoked_version_key,
    String,
    "invoked_version_key"
);
cadmpeg_core::named_optional_field!(deserialize_condition, String, "condition");
cadmpeg_core::named_optional_field!(deserialize_order_index, i64, "order_index");
cadmpeg_core::named_optional_field!(deserialize_source_edition, String, "source_edition");

/// Whether a STEP record family represents a usable graph or a retained opaque
/// summary when the declared or target schema lacks full graph support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MethodGraphRepresentation {
    /// Full typed task-method graph supported by the declared edition.
    UsableGraph,
    /// Retained opaque method record(s); target or declared edition cannot
    /// represent the full graph semantically.
    RetainedOpaque,
}

/// Concrete subtype of a STEP `ACTION` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepActionKind {
    Action,
    ExecutedAction,
    DirectedAction,
    ActionActual,
    ActionHappening,
}

impl StepActionKind {
    pub(crate) const fn entity_name(self) -> &'static str {
        match self {
            Self::Action => "ACTION",
            Self::ExecutedAction => "EXECUTED_ACTION",
            Self::DirectedAction => "DIRECTED_ACTION",
            Self::ActionActual => "ACTION_ACTUAL",
            Self::ActionHappening => "ACTION_HAPPENING",
        }
    }
}

/// Explicit semantic role of an `ACTION_RELATIONSHIP`.
///
/// Only [`Self::Precedence`] and [`Self::Sequence`] participate in precedence
/// cycle detection; rework, inspection, reference, trace, and unknown roles
/// never imply chronological ordering.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ActionRelationshipRole {
    Precedence,
    Sequence,
    Rework,
    Inspection,
    Reference,
    Trace,
    Other { value: String },
}

impl ActionRelationshipRole {
    /// Classifies an explicit relationship role from `name`, `description`, or
    /// `ROLE_ASSOCIATION` text. Unknown/generic roles stay [`Self::Other`].
    pub(crate) fn classify(
        name: &str,
        description: Option<&str>,
        role_label: Option<&str>,
    ) -> Self {
        for candidate in [role_label, Some(name), description].into_iter().flatten() {
            let norm = candidate.trim().to_ascii_lowercase();
            if norm.is_empty() {
                continue;
            }
            if matches!(
                norm.as_str(),
                "precedence" | "precedes" | "predecessor" | "before" | "prior to" | "must precede"
            ) || norm.contains("precedence")
                || norm.contains("predecessor")
            {
                return Self::Precedence;
            }
            if matches!(
                norm.as_str(),
                "sequence" | "sequential" | "follows" | "followed by" | "next" | "after"
            ) || norm.contains("sequence")
            {
                return Self::Sequence;
            }
            if norm.contains("rework") {
                return Self::Rework;
            }
            if norm.contains("inspect") || norm.contains("verif") {
                return Self::Inspection;
            }
            if norm.contains("trace") || norm.contains("lineage") {
                return Self::Trace;
            }
            if norm.contains("reference") || norm.contains("document") || norm.contains("basis") {
                return Self::Reference;
            }
        }
        let fallback = role_label
            .filter(|s| !s.trim().is_empty())
            .or_else(|| (!name.trim().is_empty()).then_some(name))
            .or_else(|| description.filter(|s| !s.trim().is_empty()))
            .unwrap_or("unspecified");
        Self::Other {
            value: fallback.to_owned(),
        }
    }

    pub(crate) const fn is_precedence(&self) -> bool {
        matches!(self, Self::Precedence | Self::Sequence)
    }

    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Precedence => "precedence",
            Self::Sequence => "sequence",
            Self::Rework => "rework",
            Self::Inspection => "inspection",
            Self::Reference => "reference",
            Self::Trace => "trace",
            Self::Other { value } => value.as_str(),
        }
    }
}

/// One work-instruction document (or unresolved dangling reference stub).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepWorkInstructionDoc {
    /// Deterministic key unique within this history (e.g. `doc_id@revision` or `#id`).
    pub(crate) key: String,
    /// Document identifier (`DOCUMENT.id` / `DOCUMENT_FILE.id`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_doc_id"
    )]
    pub(crate) doc_id: Option<String>,
    /// Document name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub(crate) name: Option<String>,
    /// Document description.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    /// Document kind (`DOCUMENT_TYPE.product_data_type`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_kind"
    )]
    pub(crate) kind: Option<String>,
    /// Document revision from `APPLIED_IDENTIFICATION_ASSIGNMENT` (role `version`)
    /// or version metadata.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_revision"
    )]
    pub(crate) revision: Option<String>,
    /// External file location, when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_location"
    )]
    pub(crate) location: Option<String>,
    /// Source Part 21 entity label (`#id`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
    /// `false` when referenced by an action method or document reference whose
    /// target entity was missing from the exchange.
    pub(crate) resolved: bool,
}

/// One `ACTION_METHOD` or `ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepActionMethod {
    /// Deterministic method key (independent of Part 21 entity numbering).
    pub(crate) key: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    pub(crate) consequence: String,
    pub(crate) purpose: String,
    /// Keys of associated [`StepWorkInstructionDoc`] entries (sorted).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) document_keys: Vec<String>,
    /// Whether the source entity was `ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS_CONSTRAINED`.
    #[serde(default)]
    pub(crate) constrained: bool,
    /// Optional method role from `ACTION_METHOD_ASSIGNMENT` / `ACTION_METHOD_ROLE`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_role"
    )]
    pub(crate) role: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// Assigned organization or person-and-organization responsibility for an operation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepOperationResponsibility {
    pub(crate) role: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_organization_id"
    )]
    pub(crate) organization_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_organization_name"
    )]
    pub(crate) organization_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_person_id"
    )]
    pub(crate) person_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_person_last_name"
    )]
    pub(crate) person_last_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_person_first_name"
    )]
    pub(crate) person_first_name: Option<String>,
    pub(crate) is_person_and_organization: bool,
}

/// One inspection observation attached to an operation (e.g. `10.02 mm` on a bore).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepInspectionObservation {
    /// Scoped identity incorporating part scope, operation key, and observation key.
    pub(crate) id: Identity,
    /// Observation key unique within the owning operation.
    pub(crate) observation_key: String,
    /// Measured characteristic name (e.g. `bore_diameter`).
    pub(crate) characteristic: String,
    /// Numeric value normalized to millimetres when unit is a length measure.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value_mm"
    )]
    pub(crate) value_mm: Option<f64>,
    /// Original raw text value when non-numeric.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_raw_value"
    )]
    pub(crate) raw_value: Option<String>,
    /// Original unit label reported in the exchange (e.g. `mm`, `m`, `inch`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unit"
    )]
    pub(crate) unit: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// One executed or directed manufacturing operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepManufacturingOperation {
    /// Deterministic key unique within the history (from `local_id` or `label`).
    pub(crate) key: String,
    /// Scoped identity incorporating `part_scope` and `key`.
    pub(crate) id: Identity,
    /// Local operation identifier from `ID_ATTRIBUTE` (or `label` when absent).
    pub(crate) local_id: String,
    /// Operation label (`ACTION.name`).
    pub(crate) label: String,
    /// Subtype of `ACTION`.
    pub(crate) action_kind: StepActionKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_directive"
    )]
    pub(crate) directive: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    /// Key of the [`StepActionMethod`] used by this operation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_method_key"
    )]
    pub(crate) method_key: Option<String>,
    /// Per-operation override for work-instruction documents.
    ///
    /// When `Some`, overrides the shared method's `document_keys` for this
    /// operation only without mutating the shared method or sibling operations.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_document_overrides"
    )]
    pub(crate) document_overrides: Option<Vec<String>>,
    /// Directly attached document references from `APPLIED_DOCUMENT_REFERENCE`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) direct_document_keys: Vec<String>,
    /// Serialized part / product target identifier.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_part"
    )]
    pub(crate) target_part: Option<String>,
    /// Target feature / `SHAPE_ASPECT` (e.g. bore identifier or name).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_feature"
    )]
    pub(crate) target_feature: Option<String>,
    /// Assigned organization / person-and-organization responsibilities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) responsibilities: Vec<StepOperationResponsibility>,
    /// Distinct inspection observations recorded during this operation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) observations: Vec<StepInspectionObservation>,
    /// Optional link to a task-method invocation element (kept separate from the graph).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_task_invocation_key"
    )]
    pub(crate) task_invocation_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// One directed `ACTION_RELATIONSHIP` edge between two operations.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepActionRelationship {
    pub(crate) key: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    pub(crate) role: ActionRelationshipRole,
    pub(crate) role_label: String,
    pub(crate) from_key: String,
    pub(crate) to_key: String,
    /// Mirrors `role.is_precedence()`. Only `true` edges participate in
    /// precedence cycle detection.
    pub(crate) is_precedence: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// Structured diagnostic for an incomplete or invalid operation-history or
/// task-method-graph link.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepManufacturingDiagnostic {
    /// Machine-readable rule identifier.
    pub(crate) code: String,
    /// Affected operation, element, or relationship identifier(s).
    pub(crate) affected: Vec<String>,
    /// Human-readable explanation.
    pub(crate) message: String,
}

/// Operation history for one part in the `manufacturing_operations` native arena.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepManufacturingOperationHistory {
    pub(crate) id: Identity,
    /// Deterministic part scope used to isolate observations across parts.
    pub(crate) part_scope: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_part_entity"
    )]
    pub(crate) part_entity: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) target_features: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) documents: Vec<StepWorkInstructionDoc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) methods: Vec<StepActionMethod>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) operations: Vec<StepManufacturingOperation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) relationships: Vec<StepActionRelationship>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepManufacturingDiagnostic>,
}

impl StepManufacturingOperationHistory {
    /// Returns the effective document keys for `op`: `op.document_overrides` if
    /// set, otherwise the union of the shared method's `document_keys` and any
    /// `op.direct_document_keys`.
    pub(crate) fn effective_document_keys(&self, op: &StepManufacturingOperation) -> Vec<String> {
        if let Some(overrides) = &op.document_overrides {
            let mut out = overrides.clone();
            out.sort();
            out.dedup();
            return out;
        }
        let mut keys = BTreeSet::new();
        if let Some(method_key) = op.method_key.as_deref() {
            if let Some(method) = self.methods.iter().find(|m| m.key == method_key) {
                for key in &method.document_keys {
                    keys.insert(key.clone());
                }
            }
        }
        for key in &op.direct_document_keys {
            keys.insert(key.clone());
        }
        keys.into_iter().collect()
    }

    /// Changes only the document(s) used at the named operation while leaving
    /// the shared method and sibling operations intact.
    #[cfg(test)]
    pub(crate) fn set_operation_documents(
        &mut self,
        operation_key: &str,
        document_keys: Vec<String>,
    ) -> bool {
        let Some(op) = self.operations.iter_mut().find(|o| o.key == operation_key) else {
            return false;
        };
        let mut sorted = document_keys;
        sorted.sort();
        sorted.dedup();
        op.document_overrides = Some(sorted);
        self.diagnostics = validate_operation_history(self);
        true
    }

    /// Sorts every collection canonically so output is independent of Part 21
    /// physical record order.
    pub(crate) fn canonicalize(&mut self) {
        self.target_features.sort();
        self.target_features.dedup();
        self.documents.sort_by(|a, b| a.key.cmp(&b.key));
        for method in &mut self.methods {
            method.document_keys.sort();
            method.document_keys.dedup();
        }
        self.methods.sort_by(|a, b| a.key.cmp(&b.key));
        for op in &mut self.operations {
            op.direct_document_keys.sort();
            op.direct_document_keys.dedup();
            if let Some(overrides) = &mut op.document_overrides {
                overrides.sort();
                overrides.dedup();
            }
            op.responsibilities.sort();
            op.responsibilities.dedup();
            op.observations
                .sort_by(|a, b| a.observation_key.cmp(&b.observation_key));
        }
        self.operations.sort_by(|a, b| a.key.cmp(&b.key));
        self.relationships.sort_by(|a, b| {
            (
                a.from_key.as_str(),
                a.to_key.as_str(),
                a.role.label(),
                a.name.as_str(),
                a.key.as_str(),
            )
                .cmp(&(
                    b.from_key.as_str(),
                    b.to_key.as_str(),
                    b.role.label(),
                    b.name.as_str(),
                    b.key.as_str(),
                ))
        });
        self.diagnostics = validate_operation_history(self);
    }
}

/// Concrete subtype of an AP242 E4 task-method element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TaskElementKind {
    TaskElement,
    TaskElementSequence,
    DecisionPoint,
    LoopingElement,
    ExitLoop,
    ConcurrentTaskElement,
    SimultaneousTaskElement,
    TaskInvocation,
}

impl TaskElementKind {
    pub(crate) const fn entity_name(self) -> &'static str {
        match self {
            Self::TaskElement => "TASK_ELEMENT",
            Self::TaskElementSequence => "TASK_ELEMENT_SEQUENCE",
            Self::DecisionPoint => "DECISION_POINT",
            Self::LoopingElement => "LOOPING_ELEMENT",
            Self::ExitLoop => "EXIT_LOOP",
            Self::ConcurrentTaskElement => "CONCURRENT_TASK_ELEMENT",
            Self::SimultaneousTaskElement => "SIMULTANEOUS_TASK_ELEMENT",
            Self::TaskInvocation => "TASK_INVOCATION",
        }
    }
}

/// Explicit semantic role of a relationship inside a task-method graph.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum TaskRelationRole {
    Membership,
    Sequence,
    DecisionAlternative,
    LoopBody,
    LoopExit,
    Invocation,
    MethodVersion,
    Precedence,
    Other { value: String },
}

impl TaskRelationRole {
    pub(crate) fn classify(name: &str, description: Option<&str>) -> Self {
        for candidate in [Some(name), description].into_iter().flatten() {
            let norm = candidate.trim().to_ascii_lowercase();
            if norm.is_empty() {
                continue;
            }
            if norm.contains("exit") {
                return Self::LoopExit;
            }
            if norm.contains("loop") || norm.contains("repeat") {
                return Self::LoopBody;
            }
            if norm.contains("alternative") || norm.contains("decision") || norm.contains("branch")
            {
                return Self::DecisionAlternative;
            }
            if norm.contains("invok") {
                return Self::Invocation;
            }
            if norm.contains("version") {
                return Self::MethodVersion;
            }
            if norm.contains("sequence") || norm.contains("next") || norm.contains("step order") {
                return Self::Sequence;
            }
            if norm.contains("precede") || norm.contains("before") || norm.contains("after") {
                return Self::Precedence;
            }
            if norm.contains("member")
                || norm.contains("component")
                || norm.contains("concurrent")
                || norm.contains("simultaneous")
                || norm.contains("contains")
                || norm.contains("subtask")
                || norm.contains("task element")
            {
                return Self::Membership;
            }
        }
        let fallback = if name.trim().is_empty() {
            description.unwrap_or("unspecified")
        } else {
            name
        };
        Self::Other {
            value: fallback.to_owned(),
        }
    }

    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Membership => "membership",
            Self::Sequence => "sequence",
            Self::DecisionAlternative => "decision_alternative",
            Self::LoopBody => "loop_body",
            Self::LoopExit => "loop_exit",
            Self::Invocation => "invocation",
            Self::MethodVersion => "method_version",
            Self::Precedence => "precedence",
            Self::Other { value } => value.as_str(),
        }
    }

    pub(crate) const fn is_precedence(&self) -> bool {
        matches!(self, Self::Precedence | Self::Sequence)
    }
}

/// One `TASK_METHOD` declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepTaskMethod {
    pub(crate) key: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    pub(crate) consequence: String,
    pub(crate) purpose: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// One `TASK_METHOD_VERSION` declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepTaskMethodVersion {
    pub(crate) key: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_method_key"
    )]
    pub(crate) method_key: Option<String>,
    pub(crate) version_id: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    pub(crate) consequence: String,
    pub(crate) purpose: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// One node in an AP242 E4 task-method control graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepTaskElement {
    pub(crate) key: String,
    pub(crate) id: Identity,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    pub(crate) consequence: String,
    pub(crate) purpose: String,
    pub(crate) kind: TaskElementKind,
    /// Selected `TASK_METHOD_VERSION` key when `kind == TaskElementKind::TaskInvocation`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_invoked_version_key"
    )]
    pub(crate) invoked_version_key: Option<String>,
    /// Explicit branch/exit condition text (kept inert; never executed).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_condition"
    )]
    pub(crate) condition: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// One directed relationship inside a task-method graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepTaskElementRelationship {
    pub(crate) key: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub(crate) description: Option<String>,
    pub(crate) role: TaskRelationRole,
    pub(crate) role_label: String,
    pub(crate) from_key: String,
    pub(crate) to_key: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_condition"
    )]
    pub(crate) condition: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_order_index"
    )]
    pub(crate) order_index: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_entity"
    )]
    pub(crate) source_entity: Option<String>,
}

/// Separate AP242 E4 task-method graph stored in the `task_method_graphs` arena.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepTaskMethodGraph {
    pub(crate) id: Identity,
    pub(crate) representation: MethodGraphRepresentation,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_edition"
    )]
    pub(crate) source_edition: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) task_methods: Vec<StepTaskMethod>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) task_method_versions: Vec<StepTaskMethodVersion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) elements: Vec<StepTaskElement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) relationships: Vec<StepTaskElementRelationship>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepManufacturingDiagnostic>,
}

impl StepTaskMethodGraph {
    /// Changes only the `TASK_METHOD_VERSION` selected by `invocation_key`,
    /// keeping earlier invocations and executed operations untouched.
    #[cfg(test)]
    pub(crate) fn set_invocation_version(
        &mut self,
        invocation_key: &str,
        version_key: String,
    ) -> bool {
        let Some(element) = self
            .elements
            .iter_mut()
            .find(|el| el.key == invocation_key && el.kind == TaskElementKind::TaskInvocation)
        else {
            return false;
        };
        element.invoked_version_key = Some(version_key.clone());
        let mut updated_edge = false;
        for rel in &mut self.relationships {
            if rel.from_key == invocation_key && rel.role == TaskRelationRole::Invocation {
                rel.to_key.clone_from(&version_key);
                updated_edge = true;
            }
        }
        if !updated_edge {
            self.relationships.push(StepTaskElementRelationship {
                key: format!("{invocation_key}->invoked->{version_key}"),
                name: "invoked task method version".to_owned(),
                description: Some("invocation".to_owned()),
                role: TaskRelationRole::Invocation,
                role_label: "invocation".to_owned(),
                from_key: invocation_key.to_owned(),
                to_key: version_key,
                condition: None,
                order_index: None,
                source_entity: None,
            });
        }
        self.canonicalize();
        true
    }

    /// Sorts all collections deterministically independent of Part 21 physical
    /// record order.
    pub(crate) fn canonicalize(&mut self) {
        self.task_methods.sort_by(|a, b| a.key.cmp(&b.key));
        self.task_method_versions.sort_by(|a, b| a.key.cmp(&b.key));
        self.elements.sort_by(|a, b| a.key.cmp(&b.key));
        self.relationships.sort_by(|a, b| {
            (
                a.from_key.as_str(),
                a.role.label(),
                a.order_index,
                a.to_key.as_str(),
                a.name.as_str(),
                a.key.as_str(),
            )
                .cmp(&(
                    b.from_key.as_str(),
                    b.role.label(),
                    b.order_index,
                    b.to_key.as_str(),
                    b.name.as_str(),
                    b.key.as_str(),
                ))
        });
        self.diagnostics = validate_task_method_graph(self);
    }

    /// Returns the number of `TASK_INVOCATION` elements. Loops in a method
    /// never synthesize extra invocations.
    #[cfg(test)]
    pub(crate) fn invocation_count(&self) -> usize {
        self.elements
            .iter()
            .filter(|el| el.kind == TaskElementKind::TaskInvocation)
            .count()
    }
}

/// Converts arbitrary text into a safe lowercase `IdentityKey` component.
pub(crate) fn sanitize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("item");
    }
    out
}

fn identity_key_from(raw: &str) -> IdentityKey {
    let clean = sanitize_key(raw);
    IdentityKey::encode_segment(&clean)
}

pub(crate) fn history_identity(part_scope: &str) -> Identity {
    ids::data(kind!("mfg-history"), identity_key_from(part_scope))
}

pub(crate) fn operation_identity(part_scope: &str, op_key: &str) -> Identity {
    ids::data(
        kind!("mfg-operation"),
        identity_key_from(part_scope).dash(identity_key_from(op_key)),
    )
}

pub(crate) fn observation_identity(part_scope: &str, op_key: &str, obs_key: &str) -> Identity {
    ids::data(
        kind!("mfg-observation"),
        identity_key_from(part_scope)
            .dash(identity_key_from(op_key))
            .dash(identity_key_from(obs_key)),
    )
}

pub(crate) fn task_graph_identity(graph_key: &str) -> Identity {
    ids::data(kind!("task-method-graph"), identity_key_from(graph_key))
}

pub(crate) fn task_element_identity(graph_key: &str, element_key: &str) -> Identity {
    ids::data(
        kind!("task-element"),
        identity_key_from(graph_key).dash(identity_key_from(element_key)),
    )
}

/// Detects directed cycles strictly inside declared precedence edges
/// (`is_precedence == true`). Non-precedence relationships (such as `rework`,
/// `inspection`, `trace`, or `reference`) and AP242 E4 `LOOPING_ELEMENT` nodes
/// never contribute edges to this check.
pub(crate) fn detect_precedence_cycles(
    relationships: &[StepActionRelationship],
) -> Vec<Vec<String>> {
    let mut adj: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut nodes: BTreeSet<&str> = BTreeSet::new();
    for rel in relationships {
        if !rel.is_precedence {
            continue;
        }
        nodes.insert(rel.from_key.as_str());
        nodes.insert(rel.to_key.as_str());
        adj.entry(rel.from_key.as_str())
            .or_default()
            .insert(rel.to_key.as_str());
    }

    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut on_stack: BTreeSet<&str> = BTreeSet::new();
    let mut path: Vec<&str> = Vec::new();
    let mut found_keys: BTreeSet<Vec<String>> = BTreeSet::new();

    for start in nodes {
        if !visited.contains(start) {
            dfs_cycles(
                start,
                &adj,
                &mut visited,
                &mut on_stack,
                &mut path,
                &mut found_keys,
            );
        }
    }
    found_keys.into_iter().collect()
}

fn dfs_cycles<'a>(
    node: &'a str,
    adj: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    visited: &mut BTreeSet<&'a str>,
    on_stack: &mut BTreeSet<&'a str>,
    path: &mut Vec<&'a str>,
    cycles: &mut BTreeSet<Vec<String>>,
) {
    visited.insert(node);
    on_stack.insert(node);
    path.push(node);

    if let Some(neighbors) = adj.get(node) {
        for &next in neighbors {
            if on_stack.contains(next) {
                if let Some(pos) = path.iter().position(|&n| n == next) {
                    let mut cycle: Vec<String> =
                        path[pos..].iter().map(|s| (*s).to_owned()).collect();
                    cycle.push(next.to_owned());
                    cycles.insert(canonicalize_cycle(cycle));
                }
            } else if !visited.contains(next) {
                dfs_cycles(next, adj, visited, on_stack, path, cycles);
            }
        }
    }

    path.pop();
    on_stack.remove(node);
}

fn canonicalize_cycle(mut cycle: Vec<String>) -> Vec<String> {
    if cycle.len() <= 2 {
        return cycle;
    }
    cycle.pop();
    let min_pos = cycle
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.cmp(b))
        .map_or(0, |(idx, _)| idx);
    cycle.rotate_left(min_pos);
    let first = cycle[0].clone();
    cycle.push(first);
    cycle
}

/// Validates one operation history, surfacing unresolved documents, missing
/// methods, dangling relationship endpoints, duplicate scoped observation IDs,
/// and precedence cycles.
pub(crate) fn validate_operation_history(
    history: &StepManufacturingOperationHistory,
) -> Vec<StepManufacturingDiagnostic> {
    let mut diagnostics = Vec::new();
    let docs_by_key: BTreeMap<&str, &StepWorkInstructionDoc> = history
        .documents
        .iter()
        .map(|d| (d.key.as_str(), d))
        .collect();
    let methods_by_key: BTreeMap<&str, &StepActionMethod> = history
        .methods
        .iter()
        .map(|m| (m.key.as_str(), m))
        .collect();
    let ops_by_key: BTreeSet<&str> = history.operations.iter().map(|o| o.key.as_str()).collect();
    let mut seen_obs_ids: BTreeMap<&str, &str> = BTreeMap::new();

    for op in &history.operations {
        if let Some(method_key) = op.method_key.as_deref() {
            if !methods_by_key.contains_key(method_key) {
                diagnostics.push(StepManufacturingDiagnostic {
                    code: "operation.method_missing".to_owned(),
                    affected: vec![op.key.clone(), method_key.to_owned()],
                    message: format!(
                        "operation '{}' references missing action method '{method_key}'",
                        op.key
                    ),
                });
            }
        }
        for doc_key in history.effective_document_keys(op) {
            match docs_by_key.get(doc_key.as_str()) {
                None => diagnostics.push(StepManufacturingDiagnostic {
                    code: "operation.document_unresolved".to_owned(),
                    affected: vec![op.key.clone(), doc_key.clone()],
                    message: format!(
                        "operation '{}' references unresolved work-instruction document '{doc_key}'",
                        op.key
                    ),
                }),
                Some(doc) if !doc.resolved => diagnostics.push(StepManufacturingDiagnostic {
                    code: "operation.document_unresolved".to_owned(),
                    affected: vec![op.key.clone(), doc_key.clone()],
                    message: format!(
                        "operation '{}' references missing work-instruction document '{doc_key}'",
                        op.key
                    ),
                }),
                Some(_) => {}
            }
        }
        for obs in &op.observations {
            let obs_id = obs.id.as_str();
            if let Some(prev_op) = seen_obs_ids.insert(obs_id, op.key.as_str()) {
                diagnostics.push(StepManufacturingDiagnostic {
                    code: "observation.identity_collision".to_owned(),
                    affected: vec![prev_op.to_owned(), op.key.clone(), obs_id.to_owned()],
                    message: format!(
                        "duplicate observation identity '{obs_id}' across operations '{prev_op}' and '{}'",
                        op.key
                    ),
                });
            }
        }
    }

    for rel in &history.relationships {
        if !ops_by_key.contains(rel.from_key.as_str()) || !ops_by_key.contains(rel.to_key.as_str())
        {
            diagnostics.push(StepManufacturingDiagnostic {
                code: "relationship.endpoint_missing".to_owned(),
                affected: vec![rel.key.clone(), rel.from_key.clone(), rel.to_key.clone()],
                message: format!(
                    "action relationship '{}' ({} -> {}) has a missing endpoint",
                    rel.key, rel.from_key, rel.to_key
                ),
            });
        }
    }

    for cycle in detect_precedence_cycles(&history.relationships) {
        diagnostics.push(StepManufacturingDiagnostic {
            code: "precedence.cycle".to_owned(),
            affected: cycle.clone(),
            message: format!(
                "declared precedence graph contains a cycle: {}",
                cycle.join(" -> ")
            ),
        });
    }

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}

/// Validates an AP242 E4 task-method graph independently of actual executed
/// operations.
///
/// Legal `LOOPING_ELEMENT` constructs are NOT reported as precedence cycles;
/// instead this checks structural completeness (`EXIT_LOOP`, selected
/// `TASK_METHOD_VERSION`, concurrent-element independence, and decision
/// alternatives).
pub(crate) fn validate_task_method_graph(
    graph: &StepTaskMethodGraph,
) -> Vec<StepManufacturingDiagnostic> {
    let mut diagnostics = Vec::new();
    let elements_by_key: BTreeMap<&str, &StepTaskElement> = graph
        .elements
        .iter()
        .map(|el| (el.key.as_str(), el))
        .collect();
    let versions_by_key: BTreeSet<&str> = graph
        .task_method_versions
        .iter()
        .map(|v| v.key.as_str())
        .collect();
    let methods_by_key: BTreeSet<&str> =
        graph.task_methods.iter().map(|m| m.key.as_str()).collect();

    for ver in &graph.task_method_versions {
        if let Some(method_key) = ver.method_key.as_deref() {
            if !methods_by_key.contains(method_key) {
                diagnostics.push(StepManufacturingDiagnostic {
                    code: "task_method_version.method_missing".to_owned(),
                    affected: vec![ver.key.clone(), method_key.to_owned()],
                    message: format!(
                        "TASK_METHOD_VERSION '{}' references missing TASK_METHOD '{method_key}'",
                        ver.key
                    ),
                });
            }
        }
    }

    for el in &graph.elements {
        match el.kind {
            TaskElementKind::LoopingElement => {
                let has_valid_exit = graph.relationships.iter().any(|rel| {
                    rel.from_key == el.key
                        && rel.role == TaskRelationRole::LoopExit
                        && elements_by_key
                            .get(rel.to_key.as_str())
                            .is_some_and(|target| target.kind == TaskElementKind::ExitLoop)
                }) || graph.relationships.iter().any(|rel| {
                    rel.to_key == el.key
                        && rel.role == TaskRelationRole::LoopExit
                        && elements_by_key
                            .get(rel.from_key.as_str())
                            .is_some_and(|target| target.kind == TaskElementKind::ExitLoop)
                });
                if !has_valid_exit {
                    diagnostics.push(StepManufacturingDiagnostic {
                        code: "loop.exit_missing".to_owned(),
                        affected: vec![el.key.clone()],
                        message: format!(
                            "LOOPING_ELEMENT '{}' has no valid EXIT_LOOP reference",
                            el.key
                        ),
                    });
                }
            }
            TaskElementKind::TaskInvocation => match el.invoked_version_key.as_deref() {
                None => diagnostics.push(StepManufacturingDiagnostic {
                    code: "task_invocation.version_missing".to_owned(),
                    affected: vec![el.key.clone()],
                    message: format!(
                        "TASK_INVOCATION '{}' is missing its selected TASK_METHOD_VERSION",
                        el.key
                    ),
                }),
                Some(ver_key) if !versions_by_key.contains(ver_key) => {
                    diagnostics.push(StepManufacturingDiagnostic {
                            code: "task_invocation.version_unresolved".to_owned(),
                            affected: vec![el.key.clone(), ver_key.to_owned()],
                            message: format!(
                                "TASK_INVOCATION '{}' references missing TASK_METHOD_VERSION '{ver_key}'",
                                el.key
                            ),
                        });
                }
                Some(_) => {}
            },
            TaskElementKind::DecisionPoint => {
                let alternatives = graph
                    .relationships
                    .iter()
                    .filter(|rel| {
                        rel.from_key == el.key && rel.role == TaskRelationRole::DecisionAlternative
                    })
                    .count();
                if alternatives == 0 {
                    diagnostics.push(StepManufacturingDiagnostic {
                        code: "decision.alternatives_missing".to_owned(),
                        affected: vec![el.key.clone()],
                        message: format!(
                            "DECISION_POINT '{}' declares no decision alternative branches",
                            el.key
                        ),
                    });
                }
            }
            TaskElementKind::ConcurrentTaskElement | TaskElementKind::SimultaneousTaskElement => {
                let members: BTreeSet<&str> = graph
                    .relationships
                    .iter()
                    .filter(|rel| {
                        rel.from_key == el.key && rel.role == TaskRelationRole::Membership
                    })
                    .map(|rel| rel.to_key.as_str())
                    .collect();
                for rel in &graph.relationships {
                    if rel.role.is_precedence()
                        && members.contains(rel.from_key.as_str())
                        && members.contains(rel.to_key.as_str())
                        && rel.from_key != rel.to_key
                    {
                        diagnostics.push(StepManufacturingDiagnostic {
                            code: "concurrent.unexpected_precedence".to_owned(),
                            affected: vec![
                                el.key.clone(),
                                rel.from_key.clone(),
                                rel.to_key.clone(),
                            ],
                            message: format!(
                                "concurrent element '{}' members '{}' and '{}' acquired a precedence edge '{}'",
                                el.key, rel.from_key, rel.to_key, rel.key
                            ),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}
