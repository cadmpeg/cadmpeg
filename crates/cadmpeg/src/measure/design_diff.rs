// SPDX-License-Identifier: Apache-2.0
//! `diff --design`: ID-free comparison of resolved parameters and features.
//!
//! Resolution follows `query params` and `query features`: the scope's active
//! configuration, else its arrangements and parameter cache, and the timeline
//! operation and suppression. A parameter owned by a feature, container, or
//! attribute whose name is unique in the scope matches as `owner.parameter`.
//! Two parameters with no cached value and different expressions are
//! inconclusive. An `agree` verdict matches that projection. It does not prove
//! that an edit rebuilds both files the same way. Correspondence that is not
//! unique is `inconclusive`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::Path;

use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_ir::design::configuration::{Arrangement, FeatureStateOverride};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{ConfiguredFeature, DesignDependencies};
use cadmpeg_ir::design::expr::{print, Expression, ExpressionToken};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::ids::{AttributeId, ProductDefinitionId};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::compare::Verdict;
use serde::ser::SerializeStruct;
use serde::Serialize;
use serde_json::Value;

use crate::application::refusal::ApplicationError;

/// Relative tolerance for two finite parameter caches.
const PARAMETER_VALUE_RELATIVE_TOLERANCE: f64 = 1.0e-6;
/// Absolute tolerance for two finite parameter caches, in the canonical unit.
const PARAMETER_VALUE_ABSOLUTE_TOLERANCE: f64 = 1.0e-9;
/// Printed on an `agree` verdict. Text output prefixes `note: `.
const EQUIVALENCE_NOTE: &str =
    "semantic projection match only; verify behavioral equivalence with parameter edits and rebuilds";

/// Verdict of a design projection comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignVerdict {
    /// Every matched parameter and feature agrees, and correspondence is unique.
    Agree,
    /// A matched value, kind, family, or suppression differs, or the design
    /// inventory differs without an ambiguous correspondence.
    Disagree,
    /// Correspondence is not unique, or neither document has design history.
    Inconclusive,
}

impl DesignVerdict {
    /// The same verdict in the geometry comparison vocabulary.
    pub(crate) const fn as_measure(self) -> Verdict {
        match self {
            Self::Agree => Verdict::Agree,
            Self::Disagree => Verdict::Disagree,
            Self::Inconclusive => Verdict::Inconclusive,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Agree => "agree",
            Self::Disagree => "disagree",
            Self::Inconclusive => "inconclusive",
        }
    }
}

/// Why a design comparison cannot decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InconclusiveReason {
    /// Neither document has parameters or timeline features.
    NoDesignHistory,
    /// A parameter name is blank or repeated in a scope.
    AmbiguousParameterCorrespondence,
    /// Both parameters lack a cached value, and their expressions or definitions differ.
    UncachedParameterMismatch,
    /// A feature name is blank or repeated, or feature trees do not align.
    AmbiguousFeatureCorrespondence,
    /// Scope counts differ, or more than one scope has no unique label.
    AmbiguousScopeCorrespondence,
    /// The same features occur in a different timeline order.
    FeatureOrderChanged,
}

impl InconclusiveReason {
    const fn label(self) -> &'static str {
        match self {
            Self::NoDesignHistory => "no_design_history",
            Self::AmbiguousParameterCorrespondence => "ambiguous_parameter_correspondence",
            Self::UncachedParameterMismatch => "uncached_parameter_mismatch",
            Self::AmbiguousFeatureCorrespondence => "ambiguous_feature_correspondence",
            Self::AmbiguousScopeCorrespondence => "ambiguous_scope_correspondence",
            Self::FeatureOrderChanged => "feature_order_changed",
        }
    }
}

/// Resolved design comparison of two documents.
pub(crate) struct DesignDiff {
    report: DesignReport,
}

/// JSON `design` member of a `diff` report.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct DesignReport {
    verdict: DesignVerdict,
    inconclusive_reasons: Vec<InconclusiveReason>,
    notes: Vec<String>,
    parameters: ParameterReport,
    features: FeatureReport,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct ParameterReport {
    matched: Vec<MatchedParameter>,
    only_in_a: Vec<String>,
    only_in_b: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct MatchedParameter {
    name: String,
    a_value: Value,
    b_value: Value,
    a_expr: String,
    b_expr: String,
    expression_differs: bool,
    value_agrees: bool,
    kind_agrees: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct FeatureReport {
    matched: Vec<MatchedFeature>,
    only_in_a: Vec<FeatureSide>,
    only_in_b: Vec<FeatureSide>,
}

#[derive(Debug, Clone, PartialEq)]
struct MatchedFeature {
    name: String,
    a_family: String,
    b_family: String,
    a_suppressed: bool,
    b_suppressed: bool,
}

impl MatchedFeature {
    fn family_agrees(&self) -> bool {
        self.a_family == self.b_family
    }

    fn suppression_agrees(&self) -> bool {
        self.a_suppressed == self.b_suppressed
    }
}

impl Serialize for MatchedFeature {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row = serializer.serialize_struct("MatchedFeature", 7)?;
        row.serialize_field("name", &self.name)?;
        row.serialize_field("a_family", &self.a_family)?;
        row.serialize_field("b_family", &self.b_family)?;
        row.serialize_field("family_agrees", &self.family_agrees())?;
        row.serialize_field("a_suppressed", &self.a_suppressed)?;
        row.serialize_field("b_suppressed", &self.b_suppressed)?;
        row.serialize_field("suppression_agrees", &self.suppression_agrees())?;
        row.end()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct FeatureSide {
    name: String,
    family: String,
    suppressed: bool,
}

/// Combined verdict. `disagree` wins over `inconclusive`.
pub(crate) fn combine_verdicts(geometry: Verdict, design: DesignVerdict) -> Verdict {
    match (geometry, design.as_measure()) {
        (Verdict::Disagree, _) | (_, Verdict::Disagree) => Verdict::Disagree,
        (Verdict::Inconclusive, _) | (_, Verdict::Inconclusive) => Verdict::Inconclusive,
        (Verdict::Agree, Verdict::Agree) => Verdict::Agree,
    }
}

impl DesignDiff {
    /// Compare the resolved design projections of `left` and `right`.
    pub(crate) fn compare(left: &CadIr, right: &CadIr) -> Result<Self, ApplicationError> {
        build(left, right)
            .map(|report| Self { report })
            .map_err(ApplicationError::from)
    }

    /// The design verdict.
    pub(crate) const fn verdict(&self) -> DesignVerdict {
        self.report.verdict
    }

    /// The JSON body.
    pub(crate) const fn report(&self) -> &DesignReport {
        &self.report
    }

    /// Write the human-readable comparison to standard output.
    pub(crate) fn print(&self, paths: [&Path; 2]) -> io::Result<()> {
        self.write_report(&mut io::stdout().lock(), paths)
    }

    fn write_report(&self, out: &mut impl Write, paths: [&Path; 2]) -> io::Result<()> {
        let report = &self.report;
        writeln!(out, "design diff: {}", report.verdict.label())?;
        writeln!(out, "  a: {}", paths[0].display())?;
        writeln!(out, "  b: {}", paths[1].display())?;
        writeln!(
            out,
            "  parameters: {} matched, {} only in a, {} only in b",
            report.parameters.matched.len(),
            report.parameters.only_in_a.len(),
            report.parameters.only_in_b.len()
        )?;
        writeln!(
            out,
            "  features: {} matched, {} only in a, {} only in b",
            report.features.matched.len(),
            report.features.only_in_a.len(),
            report.features.only_in_b.len()
        )?;
        write_parameter_rows(out, report)?;
        write_feature_rows(out, report)?;
        for reason in &report.inconclusive_reasons {
            writeln!(out, "inconclusive: {}", reason.label())?;
        }
        for note in &report.notes {
            writeln!(out, "note: {note}")?;
        }
        Ok(())
    }
}

fn write_parameter_rows(out: &mut impl Write, report: &DesignReport) -> io::Result<()> {
    for row in &report.parameters.matched {
        if !row.value_agrees {
            writeln!(
                out,
                "  parameter {}: value {} vs {}",
                row.name,
                value_text(&row.a_value),
                value_text(&row.b_value)
            )?;
        }
        if !row.kind_agrees {
            writeln!(out, "  parameter {}: kind differs", row.name)?;
        }
        if row.expression_differs && row.value_agrees && row.kind_agrees {
            writeln!(out, "  parameter {}: expression differs", row.name)?;
        }
    }
    for name in &report.parameters.only_in_a {
        writeln!(out, "  parameter only in a: {name}")?;
    }
    for name in &report.parameters.only_in_b {
        writeln!(out, "  parameter only in b: {name}")?;
    }
    Ok(())
}

fn write_feature_rows(out: &mut impl Write, report: &DesignReport) -> io::Result<()> {
    for row in &report.features.matched {
        if !row.family_agrees() {
            writeln!(
                out,
                "  feature {}: family {} vs {}",
                row.name, row.a_family, row.b_family
            )?;
        }
        if !row.suppression_agrees() {
            writeln!(
                out,
                "  feature {}: suppressed {} vs {}",
                row.name,
                yes_no(row.a_suppressed),
                yes_no(row.b_suppressed)
            )?;
        }
    }
    for feature in &report.features.only_in_a {
        writeln!(out, "  feature only in a: {}", feature_text(feature))?;
    }
    for feature in &report.features.only_in_b {
        writeln!(out, "  feature only in b: {}", feature_text(feature))?;
    }
    Ok(())
}

fn feature_text(feature: &FeatureSide) -> String {
    format!(
        "{} ({}, suppressed {})",
        feature.name,
        feature.family,
        yes_no(feature.suppressed)
    )
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        other => other.to_string(),
    }
}

fn build(left: &CadIr, right: &CadIr) -> Result<DesignReport, anyhow::Error> {
    let left_dependencies = left.design_dependencies()?;
    let right_dependencies = right.design_dependencies()?;
    let left_scopes = resolve_document(left, &left_dependencies)?;
    let right_scopes = resolve_document(right, &right_dependencies)?;
    Ok(compare_resolved(&left_scopes, &right_scopes))
}

struct ResolvedScope {
    label: Option<String>,
    parameters: Vec<ResolvedParameter>,
    features: Vec<ResolvedFeature>,
}

struct ResolvedParameter {
    name: String,
    kind: Option<ValueKind>,
    unit: Option<Unit>,
    value: Option<ParameterValue>,
    expression: String,
    definition: ParameterDefinition,
}

#[derive(Clone)]
struct ResolvedFeature {
    name: String,
    family: String,
    suppressed: bool,
}

fn resolve_document(
    ir: &CadIr,
    dependencies: &DesignDependencies,
) -> Result<Vec<ResolvedScope>, anyhow::Error> {
    let mut scopes = Vec::new();
    for scope in &ir.design.scopes {
        scopes.push(resolve_scope(ir, dependencies, scope)?);
    }
    Ok(scopes)
}

fn resolve_scope(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    scope: &DesignScope,
) -> Result<ResolvedScope, anyhow::Error> {
    Ok(ResolvedScope {
        label: definition_label(ir, &scope.definition),
        parameters: resolve_parameters(ir, dependencies, scope)?,
        features: resolve_features(ir, dependencies, scope)?,
    })
}

fn definition_label(ir: &CadIr, id: &ProductDefinitionId) -> Option<String> {
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| &definition.id == id)?;
    definition
        .label
        .clone()
        .or_else(|| definition.source_name.clone())
        .filter(|name| !name.is_empty())
}

fn resolve_parameters(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    scope: &DesignScope,
) -> Result<Vec<ResolvedParameter>, anyhow::Error> {
    let mut records: Vec<_> = ir
        .design
        .parameters
        .iter()
        .filter(|record| record.scope == scope.definition)
        .collect();
    records.sort_by(|left, right| left.id.cmp(&right.id));
    let owner_names = owner_name_counts(ir, dependencies, scope);
    let configured = match &scope.active_configuration {
        Some(configuration) => Some(ir.configured_parameters(&scope.definition, configuration)?),
        None => None,
    };
    let arrangements = if configured.is_some() {
        Vec::new()
    } else {
        arrangements_in_force(ir, scope)
    };
    let mut parameters = Vec::new();
    for record in records {
        let state = configured
            .as_ref()
            .and_then(|configured| configured.get(&record.id));
        let arranged = arrangements
            .iter()
            .find_map(|arrangement| arrangement.overrides.parameters.get(&record.id));
        let expression = match state {
            Some(state) => state.expression.as_ref(),
            None => arranged
                .and_then(|entry| entry.expression.as_ref())
                .or_else(|| base_expression(&record.definition)),
        };
        let value = match state {
            Some(state) => state.value.clone(),
            None => match arranged {
                Some(entry) => entry.value.clone(),
                None => ir.parameter_cache(&record.id, None)?.cloned(),
            },
        };
        parameters.push(ResolvedParameter {
            name: parameter_key(ir, record, &owner_names),
            kind: record.kind.clone(),
            unit: record.unit.clone(),
            value,
            expression: expression_text(ir, expression),
            definition: record.definition.clone(),
        });
    }
    Ok(parameters)
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NamedOwner {
    Feature(FeatureId),
    Container(ContainerId),
    Attribute(AttributeId),
}

fn owner_name_counts(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    scope: &DesignScope,
) -> BTreeMap<String, u32> {
    let mut owners = BTreeSet::new();
    for entry in dependencies.scope_timeline(&scope.definition) {
        owners.insert(NamedOwner::Feature(entry.feature));
    }
    for container in containers_of_scope(ir, scope) {
        owners.insert(NamedOwner::Container(container));
    }
    for record in ir
        .design
        .parameters
        .iter()
        .filter(|record| record.scope == scope.definition)
    {
        if let Some(owner) = &record.owner {
            owners.insert(named_owner(owner));
        }
    }
    let mut counts = BTreeMap::<String, u32>::new();
    for owner in owners {
        let Some(name) = owner_label(ir, &owner) else {
            continue;
        };
        let count = counts.entry(name).or_insert(0);
        *count = count.checked_add(1).unwrap_or(2);
    }
    counts
}

fn named_owner(owner: &ParameterOwner) -> NamedOwner {
    match owner {
        ParameterOwner::Feature(id) => NamedOwner::Feature(id.clone()),
        ParameterOwner::Container(id) => NamedOwner::Container(id.clone()),
        ParameterOwner::Attribute(id) => NamedOwner::Attribute(id.clone()),
    }
}

fn parameter_key(ir: &CadIr, record: &DesignParameter, counts: &BTreeMap<String, u32>) -> String {
    let Some(name) = trimmed_label(
        record
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
    ) else {
        return String::new();
    };
    let Some(owner) = record.owner.as_ref() else {
        return name;
    };
    let Some(owner_name) = owner_label(ir, &named_owner(owner)) else {
        return String::new();
    };
    if counts.get(&owner_name) == Some(&1) {
        format!("{owner_name}.{name}")
    } else {
        String::new()
    }
}

fn owner_label(ir: &CadIr, owner: &NamedOwner) -> Option<String> {
    let raw = match owner {
        NamedOwner::Feature(id) => ir
            .design
            .features
            .iter()
            .find(|feature| &feature.id == id)
            .and_then(|feature| feature.name.as_deref()),
        NamedOwner::Container(id) => container_label(ir, id),
        NamedOwner::Attribute(id) => ir
            .model
            .attributes
            .iter()
            .find(|attribute| &attribute.id == id)
            .map(|attribute| attribute.name.as_str()),
    };
    trimmed_label(raw)
}

fn container_label<'a>(ir: &'a CadIr, id: &ContainerId) -> Option<&'a str> {
    let container = ir
        .design
        .containers
        .iter()
        .find(|container| container.id() == id)?;
    match container {
        Container::Ordered { name, .. } | Container::Unordered { name, .. } => name.as_deref(),
        Container::Unstated { .. } => None,
    }
}

fn containers_of_scope(ir: &CadIr, scope: &DesignScope) -> Vec<ContainerId> {
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    let mut pending = scope.roots.clone();
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(container) = ir
            .design
            .containers
            .iter()
            .find(|container| container.id() == &id)
        else {
            continue;
        };
        ordered.push(id);
        match container {
            Container::Ordered { members, .. } => push_child_containers(members, &mut pending),
            Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                push_child_containers(members, &mut pending);
            }
        }
    }
    ordered
}

fn push_child_containers<'a>(
    members: impl IntoIterator<Item = &'a Member>,
    pending: &mut Vec<ContainerId>,
) {
    for member in members {
        if let Member::Container(child) = member {
            pending.push(child.clone());
        }
    }
}

fn trimmed_label(name: Option<&str>) -> Option<String> {
    let name = name?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

fn base_expression(definition: &ParameterDefinition) -> Option<&Expression> {
    match definition {
        ParameterDefinition::Expression(expression) => Some(expression),
        ParameterDefinition::Driven
        | ParameterDefinition::Assigned(_)
        | ParameterDefinition::Unset => None,
    }
}

fn arrangements_in_force<'a>(ir: &'a CadIr, scope: &DesignScope) -> Vec<&'a Arrangement> {
    let mut in_force = Vec::new();
    for id in &scope.active_arrangements {
        let Some(arrangement) = ir
            .design
            .arrangements
            .iter()
            .find(|candidate| &candidate.id == id)
        else {
            continue;
        };
        let replaced = in_force
            .iter()
            .any(|held: &&Arrangement| held.kind.is_some() && held.kind == arrangement.kind);
        if !replaced {
            in_force.push(arrangement);
        }
    }
    in_force
}

fn resolve_features(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    scope: &DesignScope,
) -> Result<Vec<ResolvedFeature>, anyhow::Error> {
    let states = match &scope.active_configuration {
        Some(configuration) => {
            Some(ir.configured_feature_states(&scope.definition, configuration)?)
        }
        None => None,
    };
    let arrangements = if states.is_some() {
        Vec::new()
    } else {
        arrangements_in_force(ir, scope)
    };
    let mut features = Vec::new();
    for entry in dependencies.scope_timeline(&scope.definition) {
        let feature = timeline_feature(ir, &entry.feature)?;
        let configured = states
            .as_ref()
            .and_then(|states| states.get(&entry.feature));
        let arrangement = if states.is_some() {
            None
        } else {
            arrangements
                .iter()
                .find_map(|item| item.overrides.features.get(&entry.feature))
        };
        let operation = effective_operation(feature, configured, arrangement);
        features.push(ResolvedFeature {
            name: feature.name.clone().unwrap_or_default(),
            family: family_label(operation),
            suppressed: suppression(
                ir,
                feature,
                configured,
                arrangement,
                &arrangements,
                states.is_some(),
            )?,
        });
    }
    Ok(features)
}

fn timeline_feature<'a>(ir: &'a CadIr, id: &FeatureId) -> Result<&'a Feature, anyhow::Error> {
    ir.design
        .features
        .iter()
        .find(|feature| &feature.id == id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "feature {} is in the timeline and not in the document",
                id.as_str()
            )
        })
}

fn effective_operation<'a>(
    feature: &'a Feature,
    configured: Option<&'a ConfiguredFeature>,
    arrangement: Option<&'a FeatureStateOverride>,
) -> &'a FeatureOperation {
    arrangement
        .and_then(|entry| entry.definition.as_ref())
        .or_else(|| configured.and_then(|state| state.definition.as_ref()))
        .map_or(&feature.definition.operation, |definition| {
            &definition.operation
        })
}

fn suppression(
    ir: &CadIr,
    feature: &Feature,
    configured: Option<&ConfiguredFeature>,
    arrangement: Option<&FeatureStateOverride>,
    arrangements: &[&Arrangement],
    configuration: bool,
) -> Result<bool, anyhow::Error> {
    if configuration {
        return Ok(configured.is_some_and(|state| state.suppressed));
    }
    if let Some(value) = arrangement.and_then(|entry| entry.suppressed) {
        return Ok(value);
    }
    match &feature.suppressed {
        None => Ok(false),
        Some(Dimension::Literal(value)) => Ok(*value),
        Some(Dimension::Parameter(id)) => cached_bool(ir, arrangements, id, false),
        Some(Dimension::Negated(id)) => cached_bool(ir, arrangements, id, true),
    }
}

fn cached_bool(
    ir: &CadIr,
    arrangements: &[&Arrangement],
    id: &ParameterId,
    negated: bool,
) -> Result<bool, anyhow::Error> {
    if let Some(value) = arranged_bool(arrangements, id, negated) {
        return Ok(value);
    }
    Ok(match ir.parameter_cache(id, None)? {
        Some(ParameterValue::Boolean(value)) => *value != negated,
        _ => false,
    })
}

fn arranged_bool(arrangements: &[&Arrangement], id: &ParameterId, negated: bool) -> Option<bool> {
    arrangements.iter().find_map(|arrangement| {
        let entry = arrangement.overrides.parameters.get(id)?;
        Some(match entry.value.as_ref() {
            Some(ParameterValue::Boolean(value)) => *value != negated,
            None
            | Some(
                ParameterValue::Number(_) | ParameterValue::Integer(_) | ParameterValue::Text(_),
            ) => false,
        })
    })
}

fn family_label(operation: &FeatureOperation) -> String {
    match operation {
        FeatureOperation::Native { .. } => "native".to_owned(),
        FeatureOperation::Stored { origin, .. } => match origin {
            StoredOrigin::Imported {} | StoredOrigin::Linked(_) => "import".to_owned(),
            StoredOrigin::Base {} | StoredOrigin::Snapshot {} => "stored".to_owned(),
        },
        FeatureOperation::Unresolved { family, .. } => family_name(*family),
        other => typed_kind(other),
    }
}

fn family_name(family: OperationFamily) -> String {
    match to_value(family) {
        Ok(Value::String(name)) => name,
        _ => "native".to_owned(),
    }
}

fn typed_kind(operation: &FeatureOperation) -> String {
    let Ok(value) = to_value(operation) else {
        return "native".to_owned();
    };
    value
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("native")
        .to_owned()
}

fn is_parametric(family: &str) -> bool {
    !matches!(family, "import" | "stored" | "native")
}

#[derive(Clone, Copy)]
enum Fact {
    NoHistory,
    ParameterAmbiguous,
    ParameterUncached,
    FeatureAmbiguous,
    ScopeAmbiguous,
    OrderChanged,
    ValueOrKind,
    FamilyDiffers,
    SuppressionDiffers,
    ParameterExtras,
    Frozen,
    MissingHistory,
}

fn fact_bit(fact: Fact) -> u16 {
    match fact {
        Fact::NoHistory => 0x0001,
        Fact::ParameterAmbiguous => 0x0002,
        Fact::ParameterUncached => 0x0800,
        Fact::FeatureAmbiguous => 0x0004,
        Fact::ScopeAmbiguous => 0x0008,
        Fact::OrderChanged => 0x0010,
        Fact::ValueOrKind => 0x0020,
        Fact::FamilyDiffers => 0x0040,
        Fact::SuppressionDiffers => 0x0080,
        Fact::ParameterExtras => 0x0100,
        Fact::Frozen => 0x0200,
        Fact::MissingHistory => 0x0400,
    }
}

#[derive(Default)]
struct Accum {
    facts: u16,
    matched_params: Vec<MatchedParameter>,
    only_params_a: Vec<String>,
    only_params_b: Vec<String>,
    matched_features: Vec<MatchedFeature>,
    only_features_a: Vec<FeatureSide>,
    only_features_b: Vec<FeatureSide>,
    expression_notes: Vec<String>,
}

impl Accum {
    fn mark(&mut self, fact: Fact) {
        self.facts |= fact_bit(fact);
    }

    fn marked(&self, fact: Fact) -> bool {
        self.facts & fact_bit(fact) != 0
    }
}

fn compare_resolved(left: &[ResolvedScope], right: &[ResolvedScope]) -> DesignReport {
    let mut accum = Accum::default();
    let left_design = has_design(left);
    let right_design = has_design(right);
    if !left_design && !right_design {
        accum.mark(Fact::NoHistory);
        return finish(accum);
    }
    if !left_design || !right_design {
        accum.mark(Fact::MissingHistory);
        if left_design {
            dump_inventory(left, &mut accum.only_params_a, &mut accum.only_features_a);
        }
        if right_design {
            dump_inventory(right, &mut accum.only_params_b, &mut accum.only_features_b);
        }
        return finish(accum);
    }
    match pair_scopes(left, right) {
        ScopePairs::Ambiguous => {
            accum.mark(Fact::ScopeAmbiguous);
            dump_inventory(left, &mut accum.only_params_a, &mut accum.only_features_a);
            dump_inventory(right, &mut accum.only_params_b, &mut accum.only_features_b);
            finish(accum)
        }
        ScopePairs::Ready(pairs) => {
            let several = pairs.len() > 1;
            for (left_index, right_index) in pairs {
                let scope = if several {
                    left[left_index].label.as_deref()
                } else {
                    None
                };
                compare_parameters(
                    &left[left_index].parameters,
                    &right[right_index].parameters,
                    scope,
                    &mut accum,
                );
                compare_features(
                    &left[left_index].features,
                    &right[right_index].features,
                    scope,
                    &mut accum,
                );
            }
            finish(accum)
        }
    }
}

fn has_design(scopes: &[ResolvedScope]) -> bool {
    scopes
        .iter()
        .any(|scope| !scope.parameters.is_empty() || !scope.features.is_empty())
}

fn dump_inventory(
    scopes: &[ResolvedScope],
    names: &mut Vec<String>,
    features: &mut Vec<FeatureSide>,
) {
    for scope in scopes {
        for parameter in &scope.parameters {
            push_name(names, &parameter.name);
        }
        features.extend(scope.features.iter().map(FeatureSide::from));
    }
}

fn push_name(names: &mut Vec<String>, name: &str) {
    if name.is_empty() || names.iter().any(|held| held == name) {
        return;
    }
    names.push(name.to_owned());
}

enum ScopePairs {
    Ready(Vec<(usize, usize)>),
    Ambiguous,
}

fn pair_scopes(left: &[ResolvedScope], right: &[ResolvedScope]) -> ScopePairs {
    if left.len() != right.len() {
        return ScopePairs::Ambiguous;
    }
    if left.len() <= 1 {
        return ScopePairs::Ready((0..left.len()).map(|index| (index, index)).collect());
    }
    pair_by_label(left, right)
}

fn pair_by_label(left: &[ResolvedScope], right: &[ResolvedScope]) -> ScopePairs {
    let Some(left_labels) = unique_labels(left) else {
        return ScopePairs::Ambiguous;
    };
    let Some(right_labels) = unique_labels(right) else {
        return ScopePairs::Ambiguous;
    };
    let mut remaining: Vec<usize> = (0..right.len()).collect();
    let mut pairs = Vec::new();
    for (left_index, label) in left_labels.iter().enumerate() {
        let Some(hit) = single_label(&remaining, &right_labels, label) else {
            return ScopePairs::Ambiguous;
        };
        remaining.retain(|index| *index != hit);
        pairs.push((left_index, hit));
    }
    if remaining.is_empty() {
        ScopePairs::Ready(pairs)
    } else {
        ScopePairs::Ambiguous
    }
}

fn unique_labels(scopes: &[ResolvedScope]) -> Option<Vec<String>> {
    let mut seen = BTreeSet::new();
    let mut labels = Vec::new();
    for scope in scopes {
        let label = scope.label.as_ref()?;
        if !seen.insert(label.clone()) {
            return None;
        }
        labels.push(label.clone());
    }
    Some(labels)
}

fn single_label(remaining: &[usize], labels: &[String], label: &str) -> Option<usize> {
    let mut found = None;
    for index in remaining {
        if labels[*index] == label {
            if found.is_some() {
                return None;
            }
            found = Some(*index);
        }
    }
    found
}

struct NameUse {
    unnamed: bool,
    duplicate: bool,
    unique: BTreeMap<String, usize>,
}

fn name_use(names: &[String]) -> NameUse {
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut unnamed = false;
    for name in names {
        if name.is_empty() {
            unnamed = true;
        } else {
            let count = counts.entry(name.as_str()).or_insert(0);
            *count = count.checked_add(1).unwrap_or(2);
        }
    }
    let duplicate = counts.values().copied().any(|count| count > 1);
    let mut unique = BTreeMap::new();
    for (index, name) in names.iter().enumerate() {
        if !name.is_empty() && counts.get(name.as_str()) == Some(&1) {
            unique.insert(name.clone(), index);
        }
    }
    NameUse {
        unnamed,
        duplicate,
        unique,
    }
}

fn present_names(parameters: &[ResolvedParameter]) -> BTreeSet<String> {
    parameters
        .iter()
        .map(|parameter| parameter.name.clone())
        .filter(|name| !name.is_empty())
        .collect()
}

fn compare_parameters(
    left: &[ResolvedParameter],
    right: &[ResolvedParameter],
    scope: Option<&str>,
    accum: &mut Accum,
) {
    let left_names: Vec<String> = left
        .iter()
        .map(|parameter| parameter.name.clone())
        .collect();
    let right_names: Vec<String> = right
        .iter()
        .map(|parameter| parameter.name.clone())
        .collect();
    let left_use = name_use(&left_names);
    let right_use = name_use(&right_names);
    let ambiguous =
        left_use.unnamed || left_use.duplicate || right_use.unnamed || right_use.duplicate;
    if ambiguous {
        accum.mark(Fact::ParameterAmbiguous);
    }
    let mut matched = BTreeSet::new();
    for (name, left_index) in &left_use.unique {
        let Some(right_index) = right_use.unique.get(name) else {
            continue;
        };
        matched.insert(name.clone());
        let left_parameter = &left[*left_index];
        let right_parameter = &right[*right_index];
        let relation = value_relation(left_parameter, right_parameter);
        let reported = reported_name(scope, name);
        let row = match_parameter(left_parameter, right_parameter, &reported, relation);
        match relation {
            ValueRelation::Differ => accum.mark(Fact::ValueOrKind),
            ValueRelation::Uncached => accum.mark(Fact::ParameterUncached),
            ValueRelation::Agree => {}
        }
        if !row.kind_agrees {
            accum.mark(Fact::ValueOrKind);
        }
        if row.expression_differs
            && row.value_agrees
            && row.kind_agrees
            && left_parameter.value.is_some()
            && right_parameter.value.is_some()
        {
            accum.expression_notes.push(format!(
                "expression text differs for {reported} with equal resolved value"
            ));
        }
        accum.matched_params.push(row);
    }
    let left_present = present_names(left);
    let right_present = present_names(right);
    let mut only_a = Vec::new();
    let mut only_b = Vec::new();
    for name in &left_present {
        if !matched.contains(name) && !right_present.contains(name) {
            only_a.push(reported_name(scope, name));
        }
    }
    for name in &right_present {
        if !matched.contains(name) && !left_present.contains(name) {
            only_b.push(reported_name(scope, name));
        }
    }
    if !ambiguous && (!only_a.is_empty() || !only_b.is_empty()) {
        accum.mark(Fact::ParameterExtras);
    }
    accum.only_params_a.extend(only_a);
    accum.only_params_b.extend(only_b);
}

fn reported_name(scope: Option<&str>, name: &str) -> String {
    match scope {
        Some(scope) if !name.is_empty() => format!("{scope}::{name}"),
        _ => name.to_owned(),
    }
}

#[derive(Clone, Copy)]
enum ValueRelation {
    Agree,
    Differ,
    Uncached,
}

fn match_parameter(
    left: &ResolvedParameter,
    right: &ResolvedParameter,
    name: &str,
    relation: ValueRelation,
) -> MatchedParameter {
    MatchedParameter {
        name: name.to_owned(),
        a_value: parameter_json(left.value.as_ref()),
        b_value: parameter_json(right.value.as_ref()),
        a_expr: left.expression.clone(),
        b_expr: right.expression.clone(),
        expression_differs: left.expression != right.expression,
        value_agrees: matches!(relation, ValueRelation::Agree),
        kind_agrees: kinds_agree(left, right),
    }
}

fn compare_features(
    left: &[ResolvedFeature],
    right: &[ResolvedFeature],
    scope: Option<&str>,
    accum: &mut Accum,
) {
    if left.is_empty() && right.is_empty() {
        return;
    }
    let left_names: Vec<String> = left.iter().map(|feature| feature.name.clone()).collect();
    let right_names: Vec<String> = right.iter().map(|feature| feature.name.clone()).collect();
    let left_use = name_use(&left_names);
    let right_use = name_use(&right_names);
    let name_ambiguous =
        left_use.unnamed || left_use.duplicate || right_use.unnamed || right_use.duplicate;
    let empty_side = left.is_empty() || right.is_empty();
    if name_ambiguous || empty_side {
        accum.mark(Fact::FeatureAmbiguous);
    }
    let mut matched_names = BTreeSet::new();
    for (name, left_index) in &left_use.unique {
        let Some(right_index) = right_use.unique.get(name) else {
            continue;
        };
        matched_names.insert(name.clone());
        let row = match_feature(&left[*left_index], &right[*right_index], scope);
        if !row.family_agrees() {
            accum.mark(Fact::FamilyDiffers);
        }
        if !row.suppression_agrees() {
            accum.mark(Fact::SuppressionDiffers);
        }
        accum.matched_features.push(row);
    }
    let mut only_a = Vec::new();
    let mut only_b = Vec::new();
    for feature in left {
        if feature.name.is_empty() || !matched_names.contains(&feature.name) {
            only_a.push(feature_side(feature, scope));
        }
    }
    for feature in right {
        if feature.name.is_empty() || !matched_names.contains(&feature.name) {
            only_b.push(feature_side(feature, scope));
        }
    }
    if !name_ambiguous && !empty_side {
        if only_a.is_empty() && only_b.is_empty() {
            if left_names != right_names {
                accum.mark(Fact::OrderChanged);
            }
        } else if frozen_fallback(left, right) {
            accum.mark(Fact::Frozen);
        } else {
            accum.mark(Fact::FeatureAmbiguous);
        }
    } else if frozen_fallback(left, right) {
        accum.mark(Fact::Frozen);
    }
    accum.only_features_a.extend(only_a);
    accum.only_features_b.extend(only_b);
}

fn match_feature(
    left: &ResolvedFeature,
    right: &ResolvedFeature,
    scope: Option<&str>,
) -> MatchedFeature {
    MatchedFeature {
        name: reported_name(scope, &left.name),
        a_family: left.family.clone(),
        b_family: right.family.clone(),
        a_suppressed: left.suppressed,
        b_suppressed: right.suppressed,
    }
}

fn feature_side(feature: &ResolvedFeature, scope: Option<&str>) -> FeatureSide {
    FeatureSide {
        name: reported_name(scope, &feature.name),
        family: feature.family.clone(),
        suppressed: feature.suppressed,
    }
}

fn frozen_fallback(left: &[ResolvedFeature], right: &[ResolvedFeature]) -> bool {
    let left_parametric = left.iter().any(|feature| is_parametric(&feature.family));
    let right_parametric = right.iter().any(|feature| is_parametric(&feature.family));
    let left_frozen =
        !left.is_empty() && left.iter().all(|feature| !is_parametric(&feature.family));
    let right_frozen =
        !right.is_empty() && right.iter().all(|feature| !is_parametric(&feature.family));
    (left_parametric && right_frozen) || (right_parametric && left_frozen)
}

impl From<&ResolvedFeature> for FeatureSide {
    fn from(feature: &ResolvedFeature) -> Self {
        Self {
            name: feature.name.clone(),
            family: feature.family.clone(),
            suppressed: feature.suppressed,
        }
    }
}

fn finish(mut accum: Accum) -> DesignReport {
    let disagree = accum.marked(Fact::MissingHistory)
        || accum.marked(Fact::ValueOrKind)
        || accum.marked(Fact::ParameterExtras)
        || accum.marked(Fact::FamilyDiffers)
        || accum.marked(Fact::SuppressionDiffers)
        || accum.marked(Fact::Frozen);
    let mut reasons = Vec::new();
    if accum.marked(Fact::NoHistory) {
        reasons.push(InconclusiveReason::NoDesignHistory);
    }
    if accum.marked(Fact::ParameterAmbiguous) {
        reasons.push(InconclusiveReason::AmbiguousParameterCorrespondence);
    }
    if accum.marked(Fact::ParameterUncached) {
        reasons.push(InconclusiveReason::UncachedParameterMismatch);
    }
    if accum.marked(Fact::FeatureAmbiguous) {
        reasons.push(InconclusiveReason::AmbiguousFeatureCorrespondence);
    }
    if accum.marked(Fact::ScopeAmbiguous) {
        reasons.push(InconclusiveReason::AmbiguousScopeCorrespondence);
    }
    if accum.marked(Fact::OrderChanged) {
        reasons.push(InconclusiveReason::FeatureOrderChanged);
    }
    let verdict = if disagree {
        DesignVerdict::Disagree
    } else if reasons.is_empty() {
        DesignVerdict::Agree
    } else {
        DesignVerdict::Inconclusive
    };
    if disagree {
        reasons.clear();
    }
    accum
        .matched_params
        .sort_by(|left, right| left.name.cmp(&right.name));
    accum.only_params_a.sort();
    accum.only_params_b.sort();
    accum.expression_notes.sort();
    accum.expression_notes.dedup();
    let mut notes = Vec::new();
    if accum.marked(Fact::MissingHistory) {
        notes.push("one side has design parameters or features and the other has none".to_owned());
    }
    if accum.marked(Fact::Frozen) {
        notes.push(
            "one side is a parametric design and the other is import, stored, or native only"
                .to_owned(),
        );
    }
    notes.extend(accum.expression_notes);
    if verdict == DesignVerdict::Agree {
        notes.push(EQUIVALENCE_NOTE.to_owned());
    }
    DesignReport {
        verdict,
        inconclusive_reasons: reasons,
        notes,
        parameters: ParameterReport {
            matched: accum.matched_params,
            only_in_a: accum.only_params_a,
            only_in_b: accum.only_params_b,
        },
        features: FeatureReport {
            matched: accum.matched_features,
            only_in_a: accum.only_features_a,
            only_in_b: accum.only_features_b,
        },
    }
}

fn value_relation(left: &ResolvedParameter, right: &ResolvedParameter) -> ValueRelation {
    match (left.value.as_ref(), right.value.as_ref()) {
        (None, None) => {
            if uncached_same(left, right) {
                ValueRelation::Agree
            } else {
                ValueRelation::Uncached
            }
        }
        (Some(left_value), Some(right_value)) => {
            if values_agree(left_value, right_value) {
                ValueRelation::Agree
            } else {
                ValueRelation::Differ
            }
        }
        _ => ValueRelation::Differ,
    }
}

fn uncached_same(left: &ResolvedParameter, right: &ResolvedParameter) -> bool {
    if left.expression != right.expression {
        return false;
    }
    if !left.expression.is_empty() {
        return true;
    }
    left.definition == right.definition
}

fn values_agree(left: &ParameterValue, right: &ParameterValue) -> bool {
    match (left, right) {
        (ParameterValue::Number(left), ParameterValue::Number(right)) => {
            numbers_agree(left.get(), right.get())
        }
        (ParameterValue::Integer(left), ParameterValue::Integer(right)) => left == right,
        (ParameterValue::Boolean(left), ParameterValue::Boolean(right)) => left == right,
        (ParameterValue::Text(left), ParameterValue::Text(right)) => left == right,
        (
            ParameterValue::Number(_)
            | ParameterValue::Integer(_)
            | ParameterValue::Boolean(_)
            | ParameterValue::Text(_),
            _,
        ) => false,
    }
}

fn numbers_agree(left: f64, right: f64) -> bool {
    if !left.is_finite() || !right.is_finite() {
        return false;
    }
    let difference = (left - right).abs();
    if difference <= PARAMETER_VALUE_ABSOLUTE_TOLERANCE {
        return true;
    }
    let scale = left.abs().max(right.abs());
    difference <= PARAMETER_VALUE_RELATIVE_TOLERANCE * scale
}

fn kinds_agree(left: &ResolvedParameter, right: &ResolvedParameter) -> bool {
    if left.kind != right.kind {
        return false;
    }
    match (&left.unit, &right.unit) {
        (Some(left_unit), Some(right_unit)) => {
            match (unit_quantity(left_unit), unit_quantity(right_unit)) {
                (Some(left_quantity), Some(right_quantity)) => left_quantity == right_quantity,
                _ => false,
            }
        }
        _ => true,
    }
}

fn unit_quantity(unit: &Unit) -> Option<Quantity> {
    let mut length = 0_i8;
    let mut mass = 0_i8;
    let mut angle = 0_i8;
    let mut time = 0_i8;
    for factor in &unit.0 {
        let (_, quantity) = factor.symbol.canonical();
        let power = factor.power.get();
        length = checked_term(length, quantity.length, power)?;
        mass = checked_term(mass, quantity.mass, power)?;
        angle = checked_term(angle, quantity.angle, power)?;
        time = checked_term(time, quantity.time, power)?;
    }
    Some(Quantity::of(length, mass, angle, time))
}

fn checked_term(total: i8, exponent: i8, power: i8) -> Option<i8> {
    total.checked_add(exponent.checked_mul(power)?)
}

fn parameter_json(value: Option<&ParameterValue>) -> Value {
    match value {
        None => Value::Null,
        Some(ParameterValue::Number(number)) => json_number(number.get()),
        Some(ParameterValue::Integer(number)) => Value::Number(serde_json::Number::from(*number)),
        Some(ParameterValue::Boolean(value)) => Value::Bool(*value),
        Some(ParameterValue::Text(text)) => Value::String(text.clone()),
    }
}

fn json_number(value: f64) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn expression_text(ir: &CadIr, expression: Option<&Expression>) -> String {
    match expression {
        Some(Expression::Neutral(neutral)) => match print(&neutral.0) {
            Ok(wire) => substitute(&wire.text, &wire.refs, ir),
            Err(_) => String::new(),
        },
        Some(Expression::Source { tokens, .. }) => {
            tokens.iter().map(|token| token_text(ir, token)).collect()
        }
        None => String::new(),
    }
}

fn token_text(ir: &CadIr, token: &ExpressionToken<ParameterRef>) -> String {
    match token {
        ExpressionToken::Text(text) => text.clone(),
        ExpressionToken::Reference(reference) => reference_label(ir, reference),
    }
}

fn substitute(text: &str, refs: &[ParameterRef], ir: &CadIr) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index < text.len() {
        if text.as_bytes()[index] == b'"' {
            let end = quoted_end(text, index);
            out.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let rest = &text[index..];
        let special = rest.find(['$', '"']).unwrap_or(rest.len());
        if special > 0 {
            let end = index.checked_add(special).unwrap_or(text.len());
            out.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let tail = &text[index + 1..];
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            out.push('$');
            index = index.checked_add(1).unwrap_or(text.len());
            continue;
        }
        let number = &tail[..digits];
        match reference_at(number, refs, ir) {
            Some(name) => out.push_str(&name),
            None => {
                out.push('$');
                out.push_str(number);
            }
        }
        index = index
            .checked_add(1)
            .and_then(|next| next.checked_add(digits))
            .unwrap_or(text.len());
    }
    out
}

fn quoted_end(text: &str, open: usize) -> usize {
    let Some(body) = open.checked_add(1).and_then(|start| text.get(start..)) else {
        return text.len();
    };
    let mut chars = body.char_indices();
    while let Some((offset, character)) = chars.next() {
        let Some(at) = open
            .checked_add(1)
            .and_then(|start| start.checked_add(offset))
        else {
            return text.len();
        };
        if character == '\\' {
            if chars.next().is_none() {
                return text.len();
            }
            continue;
        }
        if character == '"' {
            return at.checked_add(character.len_utf8()).unwrap_or(text.len());
        }
    }
    text.len()
}

fn reference_at(number: &str, refs: &[ParameterRef], ir: &CadIr) -> Option<String> {
    let index = parse_index(number)?;
    refs.get(index)
        .map(|reference| reference_label(ir, reference))
}

fn parse_index(number: &str) -> Option<usize> {
    let mut value = 0_usize;
    for byte in number.bytes() {
        let digit = usize::from(byte.checked_sub(b'0')?);
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    Some(value)
}

fn reference_label(ir: &CadIr, reference: &ParameterRef) -> String {
    match &reference.target {
        RefTarget::Parameter(id) => ir
            .design
            .parameters
            .iter()
            .find(|record| &record.id == id)
            .and_then(|record| record.name.as_ref())
            .map_or_else(|| id.as_str().to_owned(), |name| spell_name(name.as_str())),
        RefTarget::External { name, .. } => spell_name(name.as_str()),
    }
}

fn spell_name(name: &str) -> String {
    if is_identifier(name) {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {
            chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::num::NonZeroI8;
    use std::path::Path;

    use cadmpeg_core::serde_erase::json::to_value;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::configuration::{
        Arrangement, DesignConfiguration, FeatureStateOverride, Overrides, ParameterOverride,
    };
    use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
    use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{
        parse, Expression, ExpressionDialect, ExpressionToken, Neutral,
    };
    use cadmpeg_ir::design::feature::{
        Feature, FeatureDefinition, FeatureOperation, OperationFamily, StoredOrigin,
    };
    use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId, ParameterId};
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::design::parameter::{
        DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
    };
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::{CadIr, ProductDefinition, Storage};
    use cadmpeg_measure::compare::Verdict;

    use super::{
        combine_verdicts, DesignDiff, DesignVerdict, InconclusiveReason, EQUIVALENCE_NOTE,
    };

    fn compared(left: &CadIr, right: &CadIr) -> super::DesignReport {
        DesignDiff::compare(left, right)
            .unwrap_or_else(|error| panic!("design diff failed: {error}"))
            .report
            .clone()
    }

    #[test]
    fn agrees_when_ids_units_and_expressions_differ() {
        let left = model("left")
            .label("Bracket")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .length_ref("d", "d", 50.0, millimeters(), "2 * $0", "w")
            .extrude("pad", "Extrude1", false)
            .build();
        let right = model("right")
            .label("Part")
            .length("w", "w", 25.0, metres(), source_text("0.025[m]"))
            .length_ref("d", "d", 50.0, millimeters(), "$0 + $0", "w")
            .extrude("pad", "Extrude1", false)
            .build();
        let report = compared(&left, &right);
        assert_eq!(report.verdict, DesignVerdict::Agree);
        assert!(report.inconclusive_reasons.is_empty());
        assert_eq!(report.parameters.matched.len(), 2);
        let depth = &report.parameters.matched[0];
        let width = &report.parameters.matched[1];
        assert_eq!(depth.name, "d");
        assert!(depth.expression_differs);
        assert!(depth.value_agrees && depth.kind_agrees);
        assert_eq!(depth.a_value.as_f64(), Some(50.0));
        assert!(depth.a_expr.contains('w') && depth.b_expr.contains('w'));
        assert_ne!(depth.a_expr, depth.b_expr);
        assert_eq!(width.name, "w");
        assert!(width.expression_differs && width.value_agrees && width.kind_agrees);
        assert_eq!(width.a_value.as_f64(), Some(25.0));
        assert_eq!(width.b_value.as_f64(), Some(25.0));
        assert!(report.parameters.only_in_a.is_empty());
        assert!(report.parameters.only_in_b.is_empty());
        assert_eq!(report.features.matched.len(), 1);
        assert_eq!(report.features.matched[0].a_family, "extrude");
        assert!(report.features.matched[0].family_agrees());
        assert!(report.features.matched[0].suppression_agrees());
        let json = to_value(&report).unwrap();
        assert_eq!(json["features"]["matched"][0]["family_agrees"], true);
        assert_eq!(json["features"]["matched"][0]["a_suppressed"], false);
        assert_eq!(json["features"]["matched"][0]["suppression_agrees"], true);
        assert!(report.notes.iter().any(|note| note == EQUIVALENCE_NOTE));
        assert!(report
            .notes
            .iter()
            .any(|note| note.contains("expression text differs")));
        let mut text = Vec::new();
        DesignDiff {
            report: report.clone(),
        }
        .write_report(
            &mut text,
            [Path::new("a.cadir.json"), Path::new("b.cadir.json")],
        )
        .unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(text.starts_with("design diff: agree\n"));
        assert!(text.contains(&format!("note: {EQUIVALENCE_NOTE}")));
    }

    #[test]
    fn parameter_mismatches_disagree() {
        let base = model("left")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extrude("pad", "Extrude1", false)
            .build();
        let value = model("right")
            .length("w", "w", 30.0, millimeters(), literal("30[mm]"))
            .extrude("pad", "Extrude1", false)
            .build();
        let report = compared(&base, &value);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report.inconclusive_reasons.is_empty());
        assert!(!report.parameters.matched[0].value_agrees);

        let kind = model("right")
            .integer("w", "w", 25)
            .extrude("pad", "Extrude1", false)
            .build();
        let report = compared(&base, &kind);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(!report.parameters.matched[0].kind_agrees);

        let angle = model("right")
            .length("w", "w", 25.0, degrees(), source_text("25[deg]"))
            .extrude("pad", "Extrude1", false)
            .build();
        assert_eq!(compared(&base, &angle).verdict, DesignVerdict::Disagree);

        let flag = model("left").boolean("on", "on", true).build();
        let other = model("right").boolean("on", "on", false).build();
        let report = compared(&flag, &other);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(!report.parameters.matched[0].value_agrees);

        let extra = model("right")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .length("h", "h", 1.0, millimeters(), literal("1[mm]"))
            .build();
        let report = compared(&base, &extra);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert_eq!(report.parameters.only_in_b, vec!["h".to_owned()]);

        let near = model("right")
            .length("w", "w", 25.001, millimeters(), literal("25.001[mm]"))
            .build();
        assert_eq!(compared(&base, &near).verdict, DesignVerdict::Disagree);
        let wide_a = model("left")
            .length("w", "w", 1_000_000.0, millimeters(), literal("1000000[mm]"))
            .build();
        let wide_b = model("right")
            .length(
                "w",
                "w",
                1_000_000.5,
                millimeters(),
                literal("1000000.5[mm]"),
            )
            .build();
        assert_eq!(compared(&wide_a, &wide_b).verdict, DesignVerdict::Agree);
    }

    #[test]
    fn feature_family_and_suppression_disagree() {
        let left = model("left")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extrude("pad", "Extrude1", false)
            .build();
        let family = model("right")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .family("pad", "Extrude1", OperationFamily::Revolve, false)
            .build();
        let report = compared(&left, &family);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(!report.features.matched[0].family_agrees());
        assert_eq!(report.features.matched[0].b_family, "revolve");

        let suppressed = model("right")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extrude("pad", "Extrude1", true)
            .build();
        let report = compared(&left, &suppressed);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(!report.features.matched[0].suppression_agrees());
    }

    #[test]
    fn missing_history_and_frozen_import_disagree() {
        let designed = model("left").extrude("pad", "Extrude1", false).build();
        let empty = CadIr::empty();
        let report = compared(&designed, &empty);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report.inconclusive_reasons.is_empty());
        assert!(report.notes.iter().any(|note| note.contains("none")));
        assert_eq!(report.features.only_in_a.len(), 1);
        assert!(report.features.only_in_b.is_empty());

        let frozen = model("right").import("body", "Import1").build();
        let report = compared(&designed, &frozen);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report.notes.iter().any(|note| note.contains("import")));
        assert_eq!(report.features.only_in_b[0].family, "import");
        assert!(report.features.matched.is_empty());

        let both_frozen = model("left").import("body", "ImportA").build();
        let other_frozen = model("right").import("body", "ImportB").build();
        let report = compared(&both_frozen, &other_frozen);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::AmbiguousFeatureCorrespondence]
        );
    }

    #[test]
    fn no_design_history_is_inconclusive_even_when_scope_counts_differ() {
        let empty = CadIr::empty();
        let scoped = model("left").build();
        let report = compared(&empty, &scoped);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::NoDesignHistory]
        );
        let report = compared(&empty, &empty);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::NoDesignHistory]
        );
    }

    #[test]
    fn duplicate_and_unnamed_names_are_inconclusive() {
        let duplicate = model("left")
            .length("w1", "w", 25.0, millimeters(), literal("25[mm]"))
            .length("w2", "w", 25.0, millimeters(), literal("25[mm]"))
            .build();
        let one = model("right")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .build();
        let report = compared(&duplicate, &one);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::AmbiguousParameterCorrespondence]
        );
        assert!(report.parameters.matched.is_empty());

        let unnamed = model("left")
            .unnamed_length("w", 25.0)
            .extrude("pad", "Extrude1", false)
            .build();
        let named = model("right")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extrude("pad", "Extrude1", false)
            .build();
        let report = compared(&unnamed, &named);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert!(report
            .inconclusive_reasons
            .contains(&InconclusiveReason::AmbiguousParameterCorrespondence));

        let pads = model("left")
            .extrude("a", "Pad", false)
            .extrude("b", "Pad", false)
            .build();
        let pad = model("right").extrude("a", "Pad", false).build();
        let report = compared(&pads, &pad);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::AmbiguousFeatureCorrespondence]
        );
        assert!(report.features.matched.is_empty());
        assert_eq!(report.features.only_in_a.len(), 2);

        let clear_mismatch = model("left")
            .length("w1", "w", 1.0, millimeters(), literal("1[mm]"))
            .length("w2", "w", 1.0, millimeters(), literal("1[mm]"))
            .length("h", "h", 1.0, millimeters(), literal("1[mm]"))
            .build();
        let other_height = model("right")
            .length("w", "w", 1.0, millimeters(), literal("1[mm]"))
            .length("h", "h", 2.0, millimeters(), literal("2[mm]"))
            .build();
        let report = compared(&clear_mismatch, &other_height);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report.inconclusive_reasons.is_empty());
        assert!(!report.parameters.matched[0].value_agrees);
    }

    #[test]
    fn renamed_expanded_and_reordered_features_are_inconclusive() {
        let extrude = model("left").extrude("pad", "Extrude1", false).build();
        let pad = model("right").extrude("pad", "Pad1", false).build();
        let report = compared(&extrude, &pad);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::AmbiguousFeatureCorrespondence]
        );

        let expanded = model("right")
            .family("sketch", "Sketch1", OperationFamily::Sketch, false)
            .extrude("pad", "Extrude1", false)
            .build();
        let report = compared(&extrude, &expanded);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert!(report
            .inconclusive_reasons
            .contains(&InconclusiveReason::AmbiguousFeatureCorrespondence));
        assert_eq!(report.features.matched.len(), 1);
        assert_eq!(report.features.only_in_b.len(), 1);

        let forward = model("left")
            .family("sketch", "Sketch1", OperationFamily::Sketch, false)
            .extrude("pad", "Extrude1", false)
            .build();
        let reverse = model("right")
            .extrude("pad", "Extrude1", false)
            .family("sketch", "Sketch1", OperationFamily::Sketch, false)
            .build();
        let report = compared(&forward, &reverse);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::FeatureOrderChanged]
        );
        assert!(report
            .features
            .matched
            .iter()
            .all(super::MatchedFeature::family_agrees));
    }

    #[test]
    fn configuration_overrides_resolve_before_compare() {
        let overridden = model("left")
            .length("w", "w", 10.0, millimeters(), literal("10[mm]"))
            .override_value("w", 12.0)
            .extrude("pad", "Extrude1", false)
            .build();
        let cached = model("right")
            .length("w", "w", 12.0, millimeters(), literal("12[mm]"))
            .extrude("pad", "Extrude1", false)
            .build();
        let report = compared(&overridden, &cached);
        assert_eq!(report.verdict, DesignVerdict::Agree);
        assert_eq!(report.parameters.matched[0].a_value.as_f64(), Some(12.0));
        assert!(report.parameters.matched[0].expression_differs);
        assert!(report.parameters.matched[0].value_agrees);

        let base = model("right")
            .length("w", "w", 10.0, millimeters(), literal("10[mm]"))
            .extrude("pad", "Extrude1", false)
            .build();
        assert_eq!(
            compared(&overridden, &base).verdict,
            DesignVerdict::Disagree
        );

        let shown = model("left")
            .extrude("pad", "Extrude1", false)
            .override_suppressed("pad", true)
            .build();
        let open = model("right").extrude("pad", "Extrude1", false).build();
        let report = compared(&shown, &open);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report.features.matched[0].a_suppressed);
        assert!(!report.features.matched[0].b_suppressed);
    }

    #[test]
    fn scope_labels_pair_only_when_every_scope_is_named() {
        let left = model("left")
            .label("Bracket")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extra_scope("other", Some("Plate"), "h", 10.0)
            .build();
        let right = model("right")
            .label("Plate")
            .length("h", "h", 10.0, millimeters(), literal("10[mm]"))
            .extra_scope("main", Some("Bracket"), "w", 25.0)
            .build();
        let report = compared(&left, &right);
        assert_eq!(report.verdict, DesignVerdict::Agree, "{report:?}");
        assert_eq!(report.parameters.matched.len(), 2);

        let unlabeled = model("left")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extra_scope("other", None, "h", 10.0)
            .build();
        let other = model("right")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extra_scope("other", None, "h", 10.0)
            .build();
        let report = compared(&unlabeled, &other);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::AmbiguousScopeCorrespondence]
        );
        assert!(report.parameters.matched.is_empty());
    }

    #[test]
    fn uncached_parameters_agree_only_for_the_same_expression() {
        let ten = model("left").uncached("w", "w", "10[mm]").build();
        let other = model("right").uncached("w", "w", "999[mm]").build();
        let report = compared(&ten, &other);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::UncachedParameterMismatch]
        );
        assert!(!report.parameters.matched[0].value_agrees);
        assert!(report
            .notes
            .iter()
            .all(|note| !note.contains("with equal resolved value")));

        let same = model("right").uncached("w", "w", "10[mm]").build();
        let report = compared(&ten, &same);
        assert_eq!(report.verdict, DesignVerdict::Agree);
        assert!(report.parameters.matched[0].value_agrees);
        assert!(!report.parameters.matched[0].expression_differs);

        let driven = model("left")
            .defined("w", "w", ParameterDefinition::Driven)
            .build();
        let also = model("right")
            .defined("w", "w", ParameterDefinition::Driven)
            .build();
        assert_eq!(compared(&driven, &also).verdict, DesignVerdict::Agree);
        let unset = model("right")
            .defined("w", "w", ParameterDefinition::Unset)
            .build();
        let report = compared(&driven, &unset);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::UncachedParameterMismatch]
        );
    }

    #[test]
    fn feature_owned_parameters_match_by_owner_name() {
        let part = model("left")
            .extrude("pad", "Pad", false)
            .extrude("pocket", "Pocket", false)
            .owned_length("pad", "pad-d", "D1", 10.0)
            .owned_length("pocket", "pocket-d", "D1", 5.0)
            .build();
        let report = compared(&part, &part);
        assert_eq!(report.verdict, DesignVerdict::Agree, "{report:?}");
        assert_eq!(
            report
                .parameters
                .matched
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Pad.D1", "Pocket.D1"]
        );

        let changed = model("right")
            .extrude("pad", "Pad", false)
            .extrude("pocket", "Pocket", false)
            .owned_length("pad", "pad-d", "D1", 10.0)
            .owned_length("pocket", "pocket-d", "D1", 8.0)
            .build();
        let report = compared(&part, &changed);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        let pocket = report
            .parameters
            .matched
            .iter()
            .find(|row| row.name == "Pocket.D1")
            .expect("Pocket.D1");
        assert!(!pocket.value_agrees);

        let owned = model("left")
            .unnamed_extrude("pad")
            .owned_length("pad", "d", "D1", 10.0)
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .build();
        let scope_level = model("right")
            .length("d", "D1", 10.0, millimeters(), literal("10[mm]"))
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .build();
        let report = compared(&owned, &scope_level);
        assert_eq!(report.verdict, DesignVerdict::Inconclusive);
        assert!(report
            .inconclusive_reasons
            .contains(&InconclusiveReason::AmbiguousParameterCorrespondence));
        assert!(report.parameters.matched.iter().all(|row| row.name != "D1"));
        assert!(report
            .parameters
            .matched
            .iter()
            .any(|row| row.name == "w" && row.value_agrees));
    }

    #[test]
    fn unnamed_features_still_match_unique_names_and_frozen_boundaries() {
        let parametric = model("left").extrude("pad", "Extrude1", false).build();
        let frozen = model("right").unnamed_import("body").build();
        let report = compared(&parametric, &frozen);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report.inconclusive_reasons.is_empty());

        let left = model("left")
            .extrude("pad", "Extrude1", false)
            .unnamed_import("body")
            .build();
        let right = model("right")
            .family("pad", "Extrude1", OperationFamily::Revolve, false)
            .unnamed_import("body")
            .build();
        let report = compared(&left, &right);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report
            .features
            .matched
            .iter()
            .any(|row| row.name == "Extrude1" && !row.family_agrees()));
    }

    #[test]
    fn arrangement_parameter_override_resolves_suppression() {
        let arranged = model("left")
            .boolean("flag", "flag", false)
            .extrude("pad", "Extrude1", false)
            .bind_suppression("pad", "flag")
            .arrange_bool("flag", true)
            .build();
        let literal = model("right")
            .boolean("flag", "flag", true)
            .extrude("pad", "Extrude1", false)
            .build();
        let report = compared(&arranged, &literal);
        assert_eq!(report.verdict, DesignVerdict::Disagree);
        assert!(report.features.matched[0].a_suppressed);
        assert!(!report.features.matched[0].b_suppressed);
    }

    #[test]
    fn multi_scope_report_keeps_each_scope() {
        let left = model("left")
            .label("Bracket")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .length("h", "h", 1.0, millimeters(), literal("1[mm]"))
            .extra_scope("plate", Some("Plate"), "w", 25.0)
            .extra_parameter("plate", "h", 1.0)
            .build();
        let right = model("right")
            .label("Bracket")
            .length("w", "w", 25.0, millimeters(), literal("25[mm]"))
            .extra_scope("plate", Some("Plate"), "w", 25.0)
            .build();
        let report = compared(&left, &right);
        assert!(report
            .parameters
            .matched
            .iter()
            .any(|row| row.name == "Bracket::w"));
        assert!(report
            .parameters
            .matched
            .iter()
            .any(|row| row.name == "Plate::w"));
        assert_eq!(report.parameters.only_in_a.len(), 2);
        assert!(report
            .parameters
            .only_in_a
            .contains(&"Bracket::h".to_owned()));
        assert!(report.parameters.only_in_a.contains(&"Plate::h".to_owned()));
    }

    #[test]
    fn combine_verdicts_lets_disagree_win() {
        assert_eq!(
            combine_verdicts(Verdict::Agree, DesignVerdict::Agree),
            Verdict::Agree
        );
        assert_eq!(
            combine_verdicts(Verdict::Agree, DesignVerdict::Disagree),
            Verdict::Disagree
        );
        assert_eq!(
            combine_verdicts(Verdict::Disagree, DesignVerdict::Inconclusive),
            Verdict::Disagree
        );
        assert_eq!(
            combine_verdicts(Verdict::Agree, DesignVerdict::Inconclusive),
            Verdict::Inconclusive
        );
        assert_eq!(
            combine_verdicts(Verdict::Inconclusive, DesignVerdict::Agree),
            Verdict::Inconclusive
        );
    }

    struct Model {
        side: String,
        label: Option<String>,
        parameters: Vec<DesignParameter>,
        features: Vec<Feature>,
        members: Vec<Member>,
        configuration: Option<DesignConfiguration>,
        arrangement: Option<Arrangement>,
        extras: Vec<ExtraScope>,
    }

    struct ExtraScope {
        key: String,
        label: Option<String>,
        parameters: Vec<(String, f64)>,
    }

    fn model(side: &str) -> Model {
        Model {
            side: side.to_owned(),
            label: None,
            parameters: Vec::new(),
            features: Vec::new(),
            members: Vec::new(),
            configuration: None,
            arrangement: None,
            extras: Vec::new(),
        }
    }

    impl Model {
        fn label(mut self, label: &str) -> Self {
            self.label = Some(label.to_owned());
            self
        }

        fn length(
            mut self,
            key: &str,
            name: &str,
            cache: f64,
            unit: Unit,
            expression: Expression,
        ) -> Self {
            self.parameters.push(length_parameter(
                &self.side, key, name, cache, unit, expression,
            ));
            self
        }

        fn length_ref(
            self,
            key: &str,
            name: &str,
            cache: f64,
            unit: Unit,
            text: &str,
            reference: &str,
        ) -> Self {
            let expression = with_reference(&self.side, text, reference);
            self.length(key, name, cache, unit, expression)
        }

        fn unnamed_length(mut self, key: &str, cache: f64) -> Self {
            let mut parameter = length_parameter(
                &self.side,
                key,
                "unused",
                cache,
                millimeters(),
                literal("25[mm]"),
            );
            parameter.name = None;
            self.parameters.push(parameter);
            self
        }

        fn integer(mut self, key: &str, name: &str, value: i64) -> Self {
            self.parameters
                .push(integer_parameter(&self.side, key, name, value));
            self
        }

        fn boolean(mut self, key: &str, name: &str, value: bool) -> Self {
            self.parameters
                .push(boolean_parameter(&self.side, key, name, value));
            self
        }

        fn extrude(self, key: &str, name: &str, suppressed: bool) -> Self {
            self.family(key, name, OperationFamily::Extrude, suppressed)
        }

        fn family(
            mut self,
            key: &str,
            name: &str,
            family: OperationFamily,
            suppressed: bool,
        ) -> Self {
            self.push_feature(
                key,
                Some(name),
                FeatureOperation::unresolved(family),
                suppressed,
            );
            self
        }

        fn import(mut self, key: &str, name: &str) -> Self {
            self.push_feature(key, Some(name), stored_import(), false);
            self
        }

        fn override_value(mut self, key: &str, cache: f64) -> Self {
            let id = parameter_id(&self.side, key);
            let replaced = self.configuration().overrides.parameters.insert(
                id,
                ParameterOverride {
                    expression: None,
                    value: Some(ParameterValue::Number(real(cache))),
                },
            );
            assert!(replaced.is_none());
            self
        }

        fn override_suppressed(mut self, key: &str, suppressed: bool) -> Self {
            let id = feature_id(&self.side, key);
            let replaced = self.configuration().overrides.features.insert(
                id,
                FeatureStateOverride {
                    suppressed: Some(suppressed),
                    definition: None,
                },
            );
            assert!(replaced.is_none());
            self
        }

        fn uncached(mut self, key: &str, name: &str, text: &str) -> Self {
            let mut parameter =
                length_parameter(&self.side, key, name, 1.0, millimeters(), literal(text));
            parameter.value = None;
            self.parameters.push(parameter);
            self
        }

        fn defined(mut self, key: &str, name: &str, definition: ParameterDefinition) -> Self {
            let mut parameter =
                length_parameter(&self.side, key, name, 1.0, millimeters(), literal("0"));
            parameter.definition = definition;
            parameter.value = None;
            self.parameters.push(parameter);
            self
        }

        fn owned_length(mut self, owner: &str, key: &str, name: &str, cache: f64) -> Self {
            let mut parameter = length_parameter(
                &self.side,
                key,
                name,
                cache,
                millimeters(),
                literal("10[mm]"),
            );
            parameter.owner = Some(ParameterOwner::Feature(feature_id(&self.side, owner)));
            self.parameters.push(parameter);
            self
        }

        fn unnamed_extrude(mut self, key: &str) -> Self {
            self.push_feature(
                key,
                None,
                FeatureOperation::unresolved(OperationFamily::Extrude),
                false,
            );
            self
        }

        fn unnamed_import(mut self, key: &str) -> Self {
            self.push_feature(key, None, stored_import(), false);
            self
        }

        fn bind_suppression(mut self, feature: &str, parameter: &str) -> Self {
            let feature_id = feature_id(&self.side, feature);
            let parameter_id = parameter_id(&self.side, parameter);
            let found = self
                .features
                .iter_mut()
                .find(|item| item.id == feature_id)
                .expect("feature");
            found.suppressed = Some(Dimension::Parameter(parameter_id));
            self
        }

        fn arrange_bool(mut self, key: &str, value: bool) -> Self {
            let id = parameter_id(&self.side, key);
            let replaced = self.arrangement().overrides.parameters.insert(
                id,
                ParameterOverride {
                    expression: None,
                    value: Some(ParameterValue::Boolean(value)),
                },
            );
            assert!(replaced.is_none());
            self
        }

        fn extra_scope(
            mut self,
            key: &str,
            label: Option<&str>,
            parameter: &str,
            cache: f64,
        ) -> Self {
            self.extras.push(ExtraScope {
                key: key.to_owned(),
                label: label.map(str::to_owned),
                parameters: vec![(parameter.to_owned(), cache)],
            });
            self
        }

        fn extra_parameter(mut self, key: &str, name: &str, cache: f64) -> Self {
            let scope = self
                .extras
                .iter_mut()
                .find(|extra| extra.key == key)
                .expect("extra scope");
            scope.parameters.push((name.to_owned(), cache));
            self
        }

        fn configuration(&mut self) -> &mut DesignConfiguration {
            let side = self.side.clone();
            let definition = definition_id(&side, "part");
            self.configuration
                .get_or_insert_with(|| DesignConfiguration {
                    id: id(&side, "configuration", "active"),
                    scope: definition,
                    name: Some(NonBlankString::new("Active").unwrap()),
                    position: None,
                    parent: None,
                    comment: None,
                    overrides: Overrides::default(),
                    active_arrangements: BTreeSet::new(),
                    materials: Vec::new(),
                    unstated: None,
                    native_ref: None,
                })
        }

        fn arrangement(&mut self) -> &mut Arrangement {
            let side = self.side.clone();
            let definition = definition_id(&side, "part");
            self.arrangement.get_or_insert_with(|| Arrangement {
                id: id(&side, "arrangement", "shown"),
                scope: definition,
                name: Some(NonBlankString::new("Shown").unwrap()),
                kind: None,
                configuration: None,
                overrides: Overrides::default(),
                appearances: Vec::new(),
                moves: Vec::new(),
                nested: Vec::new(),
                unstated: None,
                native_ref: None,
            })
        }

        fn push_feature(
            &mut self,
            key: &str,
            name: Option<&str>,
            operation: FeatureOperation,
            suppressed: bool,
        ) {
            let feature_id = feature_id(&self.side, key);
            self.members.push(Member::Feature(feature_id.clone()));
            self.features.push(Feature {
                id: feature_id,
                name: name.map(str::to_owned),
                suppressed: Some(Dimension::Literal(suppressed)),
                definition: FeatureDefinition {
                    operation,
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        }

        fn build(self) -> CadIr {
            let mut ir = CadIr::empty();
            let definition = definition_id(&self.side, "part");
            ir.model
                .product_definitions
                .push(definition_record(definition.clone(), self.label.clone()));
            let container = container_id(&self.side, "timeline");
            ir.design
                .containers
                .push(timeline(container.clone(), self.members));
            let mut design_scope = scope_of(
                definition,
                container,
                self.configuration.as_ref().map(|item| item.id.clone()),
            );
            if let Some(arrangement) = &self.arrangement {
                design_scope
                    .active_arrangements
                    .insert(arrangement.id.clone());
            }
            ir.design.scopes.push(design_scope);
            ir.design.parameters = self.parameters;
            ir.design.features = self.features;
            if let Some(configuration) = self.configuration {
                ir.design.configurations.push(configuration);
            }
            if let Some(arrangement) = self.arrangement {
                ir.design.arrangements.push(arrangement);
            }
            for extra in self.extras {
                let definition = definition_id(&self.side, &extra.key);
                ir.model
                    .product_definitions
                    .push(definition_record(definition.clone(), extra.label));
                let container = container_id(&self.side, &extra.key);
                ir.design
                    .containers
                    .push(timeline(container.clone(), Vec::new()));
                ir.design
                    .scopes
                    .push(scope_of(definition.clone(), container, None));
                for (index, (name, cache)) in extra.parameters.iter().enumerate() {
                    ir.design.parameters.push(length_parameter(
                        &self.side,
                        &format!("{}-{index}", extra.key),
                        name,
                        *cache,
                        millimeters(),
                        literal("10[mm]"),
                    ));
                    let parameter = ir.design.parameters.last_mut().unwrap();
                    parameter.scope = definition.clone();
                }
            }
            ir.finalize();
            ir
        }
    }

    fn length_parameter(
        side: &str,
        key: &str,
        name: &str,
        cache: f64,
        unit: Unit,
        expression: Expression,
    ) -> DesignParameter {
        DesignParameter {
            id: parameter_id(side, key),
            scope: definition_id(side, "part"),
            owner: None,
            position: None,
            name: Some(NonBlankString::new(name).unwrap()),
            kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
            unit: Some(unit),
            definition: ParameterDefinition::Expression(expression),
            value: Some(ParameterValue::Number(real(cache))),
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }

    fn integer_parameter(side: &str, key: &str, name: &str, value: i64) -> DesignParameter {
        let mut parameter = length_parameter(side, key, name, 0.0, millimeters(), source_text("0"));
        parameter.kind = Some(ValueKind::Integer);
        parameter.unit = None;
        parameter.value = Some(ParameterValue::Integer(value));
        parameter
    }

    fn boolean_parameter(side: &str, key: &str, name: &str, value: bool) -> DesignParameter {
        let mut parameter = length_parameter(
            side,
            key,
            name,
            0.0,
            millimeters(),
            source_text(if value { "true" } else { "false" }),
        );
        parameter.kind = Some(ValueKind::Boolean);
        parameter.unit = None;
        parameter.value = Some(ParameterValue::Boolean(value));
        parameter
    }

    fn definition_record(id: ProductDefinitionId, label: Option<String>) -> ProductDefinition {
        let mut definition = ProductDefinition::new(id, Storage::Embedded);
        definition.label = label;
        definition
    }

    fn timeline(id: ContainerId, members: Vec<Member>) -> Container {
        Container::Ordered {
            name: None,
            id,
            kind: OrderedKind::Timeline,
            members,
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        }
    }

    fn scope_of(
        definition: ProductDefinitionId,
        container: ContainerId,
        active: Option<ConfigurationId>,
    ) -> DesignScope {
        DesignScope {
            definition,
            roots: vec![container],
            active_configuration: active,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        }
    }

    fn stored_import() -> FeatureOperation {
        FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Imported {},
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }
    }

    fn literal(text: &str) -> Expression {
        Expression::Neutral(Neutral(parse(text, &[], &[]).unwrap()))
    }

    fn with_reference(side: &str, text: &str, key: &str) -> Expression {
        let reference = ParameterRef {
            target: RefTarget::Parameter(parameter_id(side, key)),
            through: None,
        };
        Expression::Neutral(Neutral(parse(text, &[reference], &[]).unwrap()))
    }

    fn source_text(text: &str) -> Expression {
        Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Text(text.to_owned())],
            unplaced: Vec::new(),
        }
    }

    fn millimeters() -> Unit {
        Unit(vec![UnitFactor {
            symbol: UnitSymbol::Mm,
            power: NonZeroI8::new(1).unwrap(),
        }])
    }

    fn metres() -> Unit {
        Unit(vec![UnitFactor {
            symbol: UnitSymbol::M,
            power: NonZeroI8::new(1).unwrap(),
        }])
    }

    fn degrees() -> Unit {
        Unit(vec![UnitFactor {
            symbol: UnitSymbol::Deg,
            power: NonZeroI8::new(1).unwrap(),
        }])
    }

    fn real(value: f64) -> FiniteReal {
        FiniteReal::new(value).unwrap()
    }

    fn id<T>(side: &str, kind: &str, key: &str) -> T
    where
        T: TryFrom<String>,
        T::Error: std::fmt::Debug,
    {
        T::try_from(format!("test:design-diff:{kind}#{side}-{key}")).unwrap()
    }

    fn parameter_id(side: &str, key: &str) -> ParameterId {
        id(side, "parameter", key)
    }

    fn feature_id(side: &str, key: &str) -> FeatureId {
        id(side, "feature", key)
    }

    fn definition_id(side: &str, key: &str) -> ProductDefinitionId {
        id(side, "product-definition", key)
    }

    fn container_id(side: &str, key: &str) -> ContainerId {
        id(side, "container", key)
    }
}
