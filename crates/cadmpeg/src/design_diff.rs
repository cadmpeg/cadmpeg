// SPDX-License-Identifier: Apache-2.0
//! `diff --design`: ID-free comparison of resolved parameters and features.
//!
//! Each side resolves through [`crate::design_projection`], as `query
//! params` and `query features` do: the scope's active configuration, else
//! its base with the active arrangements. A parameter matches by the name
//! that selects it in its scope: its bare name where the scope holds it
//! once, else `owner.name`. A feature matches by its name where its timeline
//! holds it once. A record with no such name matches the record of the
//! other side that has the same id; a record that still has no partner is
//! an ambiguous correspondence. Two parameters with no cached value and
//! different expressions are inconclusive. An `agree` verdict matches that
//! projection. It does not prove that an edit rebuilds both files the same
//! way.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::Path;

use cadmpeg_ir::design::expr::format_unit;
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Unit, ValueKind};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::compare::Verdict;
use serde::ser::{SerializeMap, SerializeStruct};
use serde::Serialize;
use serde_json::Value;

use crate::application::refusal::ApplicationError;
use crate::design_projection::{
    expression_text, family_label, project, unit_quantity, value_json, value_text, DesignIndex,
};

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
}

/// The name of a verdict in text output.
pub(crate) const fn verdict_name(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Agree => "agree",
        Verdict::Disagree => "disagree",
        Verdict::Inconclusive => "inconclusive",
    }
}

/// Why a design comparison cannot decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum InconclusiveReason {
    /// Neither document has parameters or timeline features.
    NoDesignHistory,
    /// A parameter has no unique name in its scope and no partner with its id.
    AmbiguousParameterCorrespondence,
    /// Both parameters lack a cached value, and their expressions or definitions differ.
    UncachedParameterMismatch,
    /// A feature has no unique name and no partner with its id, or the
    /// feature trees do not align.
    AmbiguousFeatureCorrespondence,
    /// Scope counts differ, or more than one scope has no unique label.
    AmbiguousScopeCorrespondence,
    /// The same features occur in a different timeline order.
    FeatureOrderChanged,
}

impl InconclusiveReason {
    /// The reason code, in the `family.detail` vocabulary of `compare.*`.
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::NoDesignHistory => "design.no-history",
            Self::AmbiguousParameterCorrespondence => "design.ambiguous-parameter",
            Self::UncachedParameterMismatch => "design.uncached-parameter",
            Self::AmbiguousFeatureCorrespondence => "design.ambiguous-feature",
            Self::AmbiguousScopeCorrespondence => "design.ambiguous-scope",
            Self::FeatureOrderChanged => "design.feature-order",
        }
    }

    const fn next_step(self) -> &'static str {
        match self {
            Self::NoDesignHistory => {
                "neither input records design history; compare the geometry with --geometry"
            }
            Self::AmbiguousParameterCorrespondence | Self::UncachedParameterMismatch => {
                "compare these rows of `cadmpeg query params` on each input"
            }
            Self::AmbiguousFeatureCorrespondence | Self::FeatureOrderChanged => {
                "compare these rows of `cadmpeg query features` on each input"
            }
            Self::AmbiguousScopeCorrespondence => {
                "compare the scopes of `cadmpeg query history` on each input"
            }
        }
    }
}

impl Serialize for InconclusiveReason {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

/// Resolved design comparison of two documents.
pub(crate) struct DesignDiff {
    report: DesignReport,
}

/// JSON `design` member of a `diff` report.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignReport {
    verdict: DesignVerdict,
    inconclusive_reasons: Vec<InconclusiveReason>,
    subjects: BTreeMap<InconclusiveReason, Vec<String>>,
    notes: Vec<String>,
    parameters: ParameterReport,
    features: FeatureReport,
}

impl Serialize for DesignReport {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Reasons<'a>(&'a DesignReport);
        struct Reason<'a>(InconclusiveReason, &'a [String]);
        impl Serialize for Reason<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("code", self.0.code())?;
                map.serialize_entry("subjects", self.1)?;
                map.serialize_entry("next_step", self.0.next_step())?;
                map.end()
            }
        }
        impl Serialize for Reasons<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_seq(
                    self.0
                        .inconclusive_reasons
                        .iter()
                        .map(|reason| Reason(*reason, self.0.subjects_of(*reason))),
                )
            }
        }
        let mut state = serializer.serialize_struct("DesignReport", 5)?;
        state.serialize_field("verdict", &self.verdict)?;
        state.serialize_field("inconclusive_reasons", &Reasons(self))?;
        state.serialize_field("notes", &self.notes)?;
        state.serialize_field("parameters", &self.parameters)?;
        state.serialize_field("features", &self.features)?;
        state.end()
    }
}

impl DesignReport {
    fn subjects_of(&self, reason: InconclusiveReason) -> &[String] {
        self.subjects.get(&reason).map_or(&[], Vec::as_slice)
    }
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
    a_unit: Option<String>,
    b_unit: Option<String>,
    #[serde(skip)]
    a_text: Option<String>,
    #[serde(skip)]
    b_text: Option<String>,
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
    a_suppressed: Option<bool>,
    b_suppressed: Option<bool>,
}

impl MatchedFeature {
    fn family_agrees(&self) -> bool {
        self.a_family == self.b_family
    }

    /// An unknown suppression agrees with any.
    fn suppression_agrees(&self) -> bool {
        match (self.a_suppressed, self.b_suppressed) {
            (Some(left), Some(right)) => left == right,
            _ => true,
        }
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
    suppressed: Option<bool>,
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

    /// Write the human-readable comparison to standard output. The last
    /// line starts with `label`: `verdict`, or `design verdict` beside a
    /// geometry comparison.
    pub(crate) fn print(&self, paths: [&Path; 2], label: &str) -> io::Result<()> {
        self.write_report(&mut io::stdout().lock(), paths, label)
    }

    fn write_report(&self, out: &mut impl Write, paths: [&Path; 2], label: &str) -> io::Result<()> {
        let report = &self.report;
        writeln!(
            out,
            "design diff {} vs {}",
            paths[0].display(),
            paths[1].display()
        )?;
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
            let subjects = report.subjects_of(*reason);
            if subjects.is_empty() {
                writeln!(
                    out,
                    "  inconclusive {}; {}",
                    reason.code(),
                    reason.next_step()
                )?;
            } else {
                writeln!(
                    out,
                    "  inconclusive {}: {}; {}",
                    reason.code(),
                    shown(subjects),
                    reason.next_step()
                )?;
            }
        }
        for note in &report.notes {
            writeln!(out, "  note: {note}")?;
        }
        let codes: Vec<&str> = report
            .inconclusive_reasons
            .iter()
            .map(|reason| reason.code())
            .collect();
        let verdict = verdict_name(report.verdict.as_measure());
        if codes.is_empty() {
            writeln!(out, "{label}: {verdict}")
        } else {
            writeln!(out, "{label}: {verdict} ({})", codes.join(", "))
        }
    }
}

fn shown(names: &[String]) -> String {
    const SHOWN: usize = 10;
    let mut text: Vec<&str> = names.iter().take(SHOWN).map(String::as_str).collect();
    let more = names.get(SHOWN..).map_or(0, <[String]>::len);
    let tail = format!("and {more} more");
    if more > 0 {
        text.push(&tail);
    }
    text.join(", ")
}

fn write_parameter_rows(out: &mut impl Write, report: &DesignReport) -> io::Result<()> {
    for row in &report.parameters.matched {
        if !row.value_agrees {
            writeln!(
                out,
                "  parameter {}: value {} vs {}",
                row.name,
                row.a_text.as_deref().unwrap_or("none"),
                row.b_text.as_deref().unwrap_or("none")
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
                suppressed_text(row.a_suppressed),
                suppressed_text(row.b_suppressed)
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
        suppressed_text(feature.suppressed)
    )
}

fn suppressed_text(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

fn build(left: &CadIr, right: &CadIr) -> Result<DesignReport, anyhow::Error> {
    let left_scopes = resolve_document(left)?;
    let right_scopes = resolve_document(right)?;
    Ok(compare_resolved(&left_scopes, &right_scopes))
}

struct ResolvedScope {
    label: Option<String>,
    parameters: Vec<ResolvedParameter>,
    features: Vec<ResolvedFeature>,
}

struct ResolvedParameter {
    key: Option<String>,
    id: String,
    kind: Option<ValueKind>,
    unit: Option<Unit>,
    value: Option<ParameterValue>,
    expression: String,
    definition: ParameterDefinition,
}

#[derive(Clone)]
struct ResolvedFeature {
    key: Option<String>,
    id: String,
    family: String,
    suppressed: Option<bool>,
}

trait Keyed {
    fn key(&self) -> Option<&str>;
    fn id(&self) -> &str;
    fn name(&self) -> &str {
        self.key().unwrap_or_else(|| self.id())
    }
}

impl Keyed for ResolvedParameter {
    fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }
    fn id(&self) -> &str {
        &self.id
    }
}

impl Keyed for ResolvedFeature {
    fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }
    fn id(&self) -> &str {
        &self.id
    }
}

fn resolve_document(ir: &CadIr) -> Result<Vec<ResolvedScope>, anyhow::Error> {
    let dependencies = ir.design_dependencies()?;
    let index = DesignIndex::new(ir);
    let mut scopes = Vec::new();
    for scope in &ir.design.scopes {
        let projection = project(
            &index,
            &dependencies,
            &scope.definition,
            scope.active_configuration.as_ref(),
        )?;
        let parameters = projection
            .parameters
            .iter()
            .map(|parameter| ResolvedParameter {
                key: parameter.key.clone(),
                id: parameter.record.id.as_str().to_owned(),
                kind: parameter.record.kind.clone(),
                unit: parameter.record.unit.clone(),
                value: parameter.value.clone(),
                expression: parameter
                    .expression
                    .as_ref()
                    .map(|expression| expression_text(ir, expression))
                    .unwrap_or_default(),
                definition: parameter.record.definition.clone(),
            })
            .collect();
        let mut names = BTreeMap::<&str, usize>::new();
        for feature in &projection.features {
            if let Some(name) = feature.name() {
                *names.entry(name).or_insert(0) += 1;
            }
        }
        let features = projection
            .features
            .iter()
            .map(|feature| ResolvedFeature {
                key: feature
                    .name()
                    .filter(|name| names.get(name) == Some(&1))
                    .map(str::to_owned),
                id: feature.feature.id.as_str().to_owned(),
                family: family_label(feature.operation()),
                suppressed: feature.suppressed,
            })
            .collect();
        scopes.push(ResolvedScope {
            label: projection.label,
            parameters,
            features,
        });
    }
    Ok(scopes)
}

fn is_parametric(family: &str) -> bool {
    !matches!(family, "import" | "stored" | "native")
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fact {
    ValueOrKind,
    FamilyDiffers,
    SuppressionDiffers,
    ParameterExtras,
    Frozen,
    MissingHistory,
}

#[derive(Default)]
struct Accum {
    seen_subjects: BTreeMap<InconclusiveReason, BTreeSet<String>>,
    facts: BTreeSet<Fact>,
    reasons: BTreeMap<InconclusiveReason, Vec<String>>,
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
        self.facts.insert(fact);
    }

    fn marked(&self, fact: Fact) -> bool {
        self.facts.contains(&fact)
    }

    fn inconclusive(
        &mut self,
        reason: InconclusiveReason,
        subjects: impl IntoIterator<Item = String>,
    ) {
        let seen = self.seen_subjects.entry(reason).or_default();
        let held = self.reasons.entry(reason).or_default();
        for subject in subjects {
            if seen.insert(subject.clone()) {
                held.push(subject);
            }
        }
    }
}

fn compare_resolved(left: &[ResolvedScope], right: &[ResolvedScope]) -> DesignReport {
    let mut accum = Accum::default();
    let left_design = has_design(left);
    let right_design = has_design(right);
    if !left_design && !right_design {
        accum.inconclusive(InconclusiveReason::NoDesignHistory, []);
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
        None => {
            let labels = |scopes: &[ResolvedScope], side: &str| -> Vec<String> {
                scopes
                    .iter()
                    .map(|scope| {
                        format!(
                            "{side}: {}",
                            scope.label.as_deref().unwrap_or("(unlabeled scope)")
                        )
                    })
                    .collect()
            };
            let mut subjects = labels(left, "a");
            subjects.extend(labels(right, "b"));
            accum.inconclusive(InconclusiveReason::AmbiguousScopeCorrespondence, subjects);
            dump_inventory(left, &mut accum.only_params_a, &mut accum.only_features_a);
            dump_inventory(right, &mut accum.only_params_b, &mut accum.only_features_b);
            finish(accum)
        }
        Some(pairs) => {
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
    let mut seen: BTreeSet<_> = names.iter().cloned().collect();
    for scope in scopes {
        for parameter in &scope.parameters {
            let name = parameter.name().to_owned();
            if seen.insert(name.clone()) {
                names.push(name);
            }
        }
        features.extend(
            scope
                .features
                .iter()
                .map(|feature| feature_side(feature, None)),
        );
    }
}

/// Scope pairs by position when each side has at most one scope, else by
/// unique labels. `None` where the scopes do not pair.
fn pair_scopes(left: &[ResolvedScope], right: &[ResolvedScope]) -> Option<Vec<(usize, usize)>> {
    if left.len() != right.len() {
        return None;
    }
    if left.len() <= 1 {
        return Some((0..left.len()).map(|index| (index, index)).collect());
    }
    let labels = |scopes: &[ResolvedScope]| -> Option<BTreeMap<String, usize>> {
        let mut labels = BTreeMap::new();
        for (index, scope) in scopes.iter().enumerate() {
            if labels.insert(scope.label.clone()?, index).is_some() {
                return None;
            }
        }
        Some(labels)
    };
    let left_labels = labels(left)?;
    let mut right_labels = labels(right)?;
    let mut pairs = Vec::new();
    for (label, left_index) in &left_labels {
        pairs.push((*left_index, right_labels.remove(label)?));
    }
    pairs.sort_unstable();
    right_labels.is_empty().then_some(pairs)
}

/// The partners of two record lists: by name, then by id among records the
/// names leave unpaired.
struct Pairing {
    pairs: Vec<(usize, usize)>,
    only_a: Vec<usize>,
    only_b: Vec<usize>,
}

fn pair<T: Keyed>(left: &[T], right: &[T]) -> Pairing {
    let right_keys: BTreeMap<&str, usize> = right
        .iter()
        .enumerate()
        .filter_map(|(index, item)| Some((item.key()?, index)))
        .collect();
    let mut pairs = Vec::new();
    let mut taken = BTreeSet::new();
    let mut rest = Vec::new();
    for (index, item) in left.iter().enumerate() {
        match item.key().and_then(|key| right_keys.get(key)) {
            Some(&partner) => {
                pairs.push((index, partner));
                taken.insert(partner);
            }
            None => rest.push(index),
        }
    }
    let right_ids: BTreeMap<&str, usize> = right
        .iter()
        .enumerate()
        .filter(|(index, _)| !taken.contains(index))
        .map(|(index, item)| (item.id(), index))
        .collect();
    let mut only_a = Vec::new();
    for index in rest {
        let partner = right_ids
            .get(left[index].id())
            .filter(|partner| !taken.contains(*partner))
            .copied();
        match partner {
            Some(partner) if left[index].key().is_none() || right[partner].key().is_none() => {
                pairs.push((index, partner));
                taken.insert(partner);
            }
            _ => only_a.push(index),
        }
    }
    pairs.sort_unstable();
    let only_b = (0..right.len())
        .filter(|index| !taken.contains(index))
        .collect();
    Pairing {
        pairs,
        only_a,
        only_b,
    }
}

/// The records of `only` that have no name to match by.
fn unnamed<T: Keyed>(items: &[T], only: &[usize], scope: Option<&str>) -> Vec<String> {
    only.iter()
        .filter(|index| items[**index].key().is_none())
        .map(|index| reported_name(scope, items[*index].name()))
        .collect()
}

fn compare_parameters(
    left: &[ResolvedParameter],
    right: &[ResolvedParameter],
    scope: Option<&str>,
    accum: &mut Accum,
) {
    let pairing = pair(left, right);
    let mut ambiguous = unnamed(left, &pairing.only_a, scope);
    ambiguous.extend(unnamed(right, &pairing.only_b, scope));
    let is_ambiguous = !ambiguous.is_empty();
    if is_ambiguous {
        accum.inconclusive(
            InconclusiveReason::AmbiguousParameterCorrespondence,
            ambiguous,
        );
    }
    for &(left_index, right_index) in &pairing.pairs {
        let left_parameter = &left[left_index];
        let right_parameter = &right[right_index];
        let relation = value_relation(left_parameter, right_parameter);
        let reported = reported_name(scope, left_parameter.name());
        let row = match_parameter(left_parameter, right_parameter, &reported, relation);
        match relation {
            ValueRelation::Differ => accum.mark(Fact::ValueOrKind),
            ValueRelation::Uncached => accum.inconclusive(
                InconclusiveReason::UncachedParameterMismatch,
                [reported.clone()],
            ),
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
    let only_a: Vec<String> = pairing
        .only_a
        .iter()
        .map(|index| reported_name(scope, left[*index].name()))
        .collect();
    let only_b: Vec<String> = pairing
        .only_b
        .iter()
        .map(|index| reported_name(scope, right[*index].name()))
        .collect();
    if !is_ambiguous && (!only_a.is_empty() || !only_b.is_empty()) {
        accum.mark(Fact::ParameterExtras);
    }
    accum.only_params_a.extend(only_a);
    accum.only_params_b.extend(only_b);
}

fn reported_name(scope: Option<&str>, name: &str) -> String {
    match scope {
        Some(scope) => format!("{scope}::{name}"),
        None => name.to_owned(),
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
    let shown = |parameter: &ResolvedParameter| {
        parameter.value.as_ref().map(|value| {
            let text = value_text(value, parameter.unit.as_ref());
            match (&parameter.unit, value) {
                (Some(unit), ParameterValue::Number(_)) => format!("{text} {}", format_unit(unit)),
                _ => text,
            }
        })
    };
    MatchedParameter {
        name: name.to_owned(),
        a_value: left
            .value
            .as_ref()
            .map_or(Value::Null, |value| value_json(value, left.unit.as_ref())),
        b_value: right
            .value
            .as_ref()
            .map_or(Value::Null, |value| value_json(value, right.unit.as_ref())),
        a_unit: left.unit.as_ref().map(format_unit),
        b_unit: right.unit.as_ref().map(format_unit),
        a_text: shown(left),
        b_text: shown(right),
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
    let pairing = pair(left, right);
    let mut ambiguous = unnamed(left, &pairing.only_a, scope);
    ambiguous.extend(unnamed(right, &pairing.only_b, scope));
    let name_ambiguous = !ambiguous.is_empty();
    let empty_side = left.is_empty() || right.is_empty();
    if name_ambiguous {
        accum.inconclusive(
            InconclusiveReason::AmbiguousFeatureCorrespondence,
            ambiguous,
        );
    } else if empty_side {
        accum.inconclusive(InconclusiveReason::AmbiguousFeatureCorrespondence, []);
    }
    for &(left_index, right_index) in &pairing.pairs {
        let row = match_feature(&left[left_index], &right[right_index], scope);
        if !row.family_agrees() {
            accum.mark(Fact::FamilyDiffers);
        }
        if !row.suppression_agrees() {
            accum.mark(Fact::SuppressionDiffers);
        }
        accum.matched_features.push(row);
    }
    let only_a: Vec<FeatureSide> = pairing
        .only_a
        .iter()
        .map(|index| feature_side(&left[*index], scope))
        .collect();
    let only_b: Vec<FeatureSide> = pairing
        .only_b
        .iter()
        .map(|index| feature_side(&right[*index], scope))
        .collect();
    if !name_ambiguous && !empty_side {
        if only_a.is_empty() && only_b.is_empty() {
            let moved = moved(&pairing.pairs);
            if !moved.is_empty() {
                accum.inconclusive(
                    InconclusiveReason::FeatureOrderChanged,
                    moved
                        .into_iter()
                        .map(|index| reported_name(scope, left[index].name())),
                );
            }
        } else if frozen_fallback(left, right) {
            accum.mark(Fact::Frozen);
        } else {
            let names = only_a.iter().chain(&only_b).map(|side| side.name.clone());
            accum.inconclusive(InconclusiveReason::AmbiguousFeatureCorrespondence, names);
        }
    } else if frozen_fallback(left, right) {
        accum.mark(Fact::Frozen);
    }
    accum.only_features_a.extend(only_a);
    accum.only_features_b.extend(only_b);
}

/// The left indexes of pairs whose right partner comes before the partner
/// of an earlier left record.
fn moved(pairs: &[(usize, usize)]) -> Vec<usize> {
    let mut latest = None;
    let mut moved = Vec::new();
    for &(left, right) in pairs {
        match latest {
            Some(held) if right < held => moved.push(left),
            _ => latest = Some(right),
        }
    }
    moved
}

fn match_feature(
    left: &ResolvedFeature,
    right: &ResolvedFeature,
    scope: Option<&str>,
) -> MatchedFeature {
    MatchedFeature {
        name: reported_name(scope, left.name()),
        a_family: left.family.clone(),
        b_family: right.family.clone(),
        a_suppressed: left.suppressed,
        b_suppressed: right.suppressed,
    }
}

fn feature_side(feature: &ResolvedFeature, scope: Option<&str>) -> FeatureSide {
    FeatureSide {
        name: reported_name(scope, feature.name()),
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

fn finish(mut accum: Accum) -> DesignReport {
    let disagree = [
        Fact::MissingHistory,
        Fact::ValueOrKind,
        Fact::ParameterExtras,
        Fact::FamilyDiffers,
        Fact::SuppressionDiffers,
        Fact::Frozen,
    ]
    .into_iter()
    .any(|fact| accum.marked(fact));
    let verdict = if disagree {
        DesignVerdict::Disagree
    } else if accum.reasons.is_empty() {
        DesignVerdict::Agree
    } else {
        DesignVerdict::Inconclusive
    };
    if disagree {
        accum.reasons.clear();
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
        inconclusive_reasons: accum.reasons.keys().copied().collect(),
        subjects: accum.reasons,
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
        assert_eq!(width.b_value.as_f64(), Some(0.025));
        assert_eq!(width.b_unit.as_deref(), Some("m"));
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
            "verdict",
        )
        .unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(text.starts_with("design diff a.cadir.json vs b.cadir.json\n"));
        assert!(text.ends_with("\nverdict: agree\n"));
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
        assert_eq!(report.features.matched[0].a_suppressed, Some(true));
        assert_eq!(report.features.matched[0].b_suppressed, Some(false));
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
        assert_eq!(report.verdict, DesignVerdict::Inconclusive, "{report:?}");
        assert_eq!(
            report.inconclusive_reasons,
            vec![InconclusiveReason::AmbiguousFeatureCorrespondence],
            "the unnamed feature of A has no counterpart in B: {report:?}"
        );
        assert!(report
            .parameters
            .matched
            .iter()
            .any(|row| row.name == "D1" && row.value_agrees));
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
        assert_eq!(report.features.matched[0].a_suppressed, Some(true));
        assert_eq!(report.features.matched[0].b_suppressed, Some(false));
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
