// SPDX-License-Identifier: Apache-2.0
//! Check findings that compare the quantities a document declares for its
//! bodies with the quantities measured on them.
//!
//! Each declared measure resolves to its member bodies, and the pass
//! measures every member body once. A measured value agrees with the
//! declared value when they differ by at most its numeric error, model
//! uncertainty, and source representation error; a centroid compares by
//! distance. A source declaration or validation property disagreement is an
//! error. A saved-cache disagreement or an unavailable comparison is a
//! warning.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::{fast_map_with_capacity, FastMap};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::declared_measures::{
    CountSubject, DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, PmiId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::report::{BodyMeasures, MeasureReport, ShellRole};
use crate::select::Selection;
use crate::session::cut::BodyReads;
use crate::session::{MeasureError, MeasureInput, MeasureOptions, MeasureSession};
use crate::value::{Point, Quantity, Scalar};

/// Outcome class of comparing one declared measure against recovered model
/// data. Distinguishes missing targets, incomparable scopes, and mismatches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparisonResult {
    /// Declared and recovered values agree within allowance (or exact count).
    Matched,
    /// Declared and recovered values disagree beyond allowance.
    Mismatched,
    /// The declared target or required recovered record is missing.
    Missing,
    /// A comparison cannot be established from available data (for example,
    /// aggregate-only data where per-path declarations are absent, or an
    /// ambiguous scope).
    Incomparable,
}

/// Typed value carried in a [`ValidationComparison`].
#[derive(Debug, Clone, PartialEq)]
pub enum ComparisonValue {
    /// Continuous scalar quantity (volume in mm3, area in mm2).
    Scalar(f64),
    /// 3D point coordinate in mm.
    Point([f64; 3]),
    /// Discrete nonnegative count.
    Count(u64),
}

/// Signed difference (`recovered - declared`).
#[derive(Debug, Clone, PartialEq)]
pub enum SignedDelta {
    /// Scalar difference (`recovered - declared`).
    Scalar(f64),
    /// Per-axis vector difference (`recovered - declared`) in mm.
    Vector([f64; 3]),
    /// Signed integer count difference (`recovered - declared`).
    Count(i128),
}

/// Structured result for one declared validation check, preserving source
/// property, scope, units, declared and computed values, tolerance, signed
/// difference, and outcome classification.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationComparison {
    /// Source property record identity.
    pub source_property: String,
    /// Target scope (definition, occurrence, body list, state, or unresolved).
    pub scope: String,
    /// Source description label, when present.
    pub label: Option<String>,
    /// Units (`"mm3"`, `"mm2"`, `"mm"`, or `"count"`).
    pub units: &'static str,
    /// Value declared by the source.
    pub declared: ComparisonValue,
    /// Value computed from the decoded model, when available.
    pub computed: Option<ComparisonValue>,
    /// Combined allowed error (0 for exact counts).
    pub tolerance: f64,
    /// Signed difference (`recovered - declared`), when computed.
    pub signed_delta: Option<SignedDelta>,
    /// Outcome distinguishing matched, mismatched, missing, and incomparable.
    pub result: ComparisonResult,
    /// Machine-readable gap code when missing or incomparable.
    pub gap_code: Option<&'static str>,
    /// Check severity when the comparison emits a finding.
    pub severity: Option<Severity>,
    /// Human-readable description of the mismatch or gap.
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    TargetUnresolved,
    TargetState,
    TargetAssembly,
    NoMembers,
    VoidShell,
    NotReported,
    AggregateUnavailable,
    GeometryClass,
    PerPathUnavailable,
    SubjectUnavailable,
}

impl Gap {
    const fn code(self) -> &'static str {
        match self {
            Self::TargetUnresolved => "declared.target-unresolved",
            Self::TargetState => "declared.target-state",
            Self::TargetAssembly => "declared.target-assembly",
            Self::NoMembers => "declared.no-members",
            Self::VoidShell => "declared.void-shell",
            Self::NotReported => "declared.not-reported",
            Self::AggregateUnavailable => "declared.aggregate-unavailable",
            Self::GeometryClass => "declared.geometry-class",
            Self::PerPathUnavailable => "declared.per-path-unavailable",
            Self::SubjectUnavailable => "declared.subject-unavailable",
        }
    }

    const fn result(self) -> ComparisonResult {
        match self {
            Self::TargetUnresolved | Self::NoMembers | Self::NotReported => {
                ComparisonResult::Missing
            }
            Self::TargetState
            | Self::TargetAssembly
            | Self::VoidShell
            | Self::AggregateUnavailable
            | Self::GeometryClass
            | Self::PerPathUnavailable
            | Self::SubjectUnavailable => ComparisonResult::Incomparable,
        }
    }
}

#[derive(Debug)]
struct Unmeasured {
    code: &'static str,
    result: ComparisonResult,
    entity: Option<String>,
    message: String,
}

impl Unmeasured {
    fn gap(gap: Gap, message: impl Into<String>) -> Self {
        Self {
            code: gap.code(),
            result: gap.result(),
            entity: None,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Reading<T> {
    value: T,
    numeric_error: f64,
    model_uncertainty: f64,
}

#[derive(Debug)]
enum ResolvedMember<'ir> {
    Bodies {
        bodies: Vec<&'ir Body>,
        transform: Option<Transform>,
    },
    CountScope {
        definition: Option<&'ir ProductDefinition>,
        occurrence: Option<&'ir cadmpeg_ir::products::Occurrence>,
    },
}

pub(crate) struct ResolvedDeclared<'ir> {
    members: Vec<Result<ResolvedMember<'ir>, Unmeasured>>,
    pub(crate) scope: BTreeSet<&'ir str>,
}

pub(crate) fn resolve_declared(ir: &CadIr) -> ResolvedDeclared<'_> {
    let records = TopologyRecords::new(&ir.geometry);
    let mut definitions: FastMap<&str, &ProductDefinition> =
        fast_map_with_capacity(ir.model.product_definitions.len());
    for definition in &ir.model.product_definitions {
        definitions.insert(definition.id.as_str(), definition);
    }
    let mut occurrences: FastMap<&str, &cadmpeg_ir::products::Occurrence> =
        fast_map_with_capacity(ir.model.occurrences.len());
    for occurrence in &ir.model.occurrences {
        occurrences.insert(occurrence.id.as_str(), occurrence);
    }
    let members: Vec<Result<ResolvedMember<'_>, Unmeasured>> = ir
        .model
        .declared_measures
        .iter()
        .map(|measure| resolve_member(ir, &records, &definitions, &occurrences, measure))
        .collect();
    let scope: BTreeSet<&str> = members
        .iter()
        .filter_map(|entry| match entry {
            Ok(ResolvedMember::Bodies { bodies, .. }) => Some(bodies.iter()),
            _ => None,
        })
        .flatten()
        .map(|body| body.id.as_str())
        .collect();
    ResolvedDeclared { members, scope }
}

fn mismatch_severity(measure: &DeclaredMeasure) -> Severity {
    match &measure.quantity {
        DeclaredQuantity::Count {
            subject: CountSubject::Children,
            ..
        } => match measure.basis {
            Some(MeasureBasis::Cache) => Severity::Warning,
            None | Some(MeasureBasis::Validation) => Severity::Error,
        },
        DeclaredQuantity::Count { .. } => Severity::Warning,
        _ => match measure.basis {
            Some(MeasureBasis::Cache) => Severity::Warning,
            None | Some(MeasureBasis::Validation) => Severity::Error,
        },
    }
}

fn declared_comparison_value(quantity: &DeclaredQuantity) -> ComparisonValue {
    match quantity {
        DeclaredQuantity::Volume { value }
        | DeclaredQuantity::SolidArea { value }
        | DeclaredQuantity::WettedArea { value }
        | DeclaredQuantity::SheetArea { value } => ComparisonValue::Scalar(value.get()),
        DeclaredQuantity::SolidCentroid { value } | DeclaredQuantity::SheetCentroid { value } => {
            let p = value.get();
            ComparisonValue::Point([p.x, p.y, p.z])
        }
        DeclaredQuantity::Count { value, .. } => ComparisonValue::Count(*value),
    }
}

fn scope_label(target: &DeclaredTarget) -> String {
    match target {
        DeclaredTarget::Definition { definition } => definition.to_string(),
        DeclaredTarget::Bodies { bodies } => bodies
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(","),
        DeclaredTarget::Occurrence { occurrence } => occurrence.to_string(),
        DeclaredTarget::State(state) => format!("state:{:?}", state.of),
        DeclaredTarget::Unresolved => "unresolved".to_owned(),
    }
}

/// Compare every declared measure against `rows` and return structured
/// [`ValidationComparison`] records alongside any emitted [`Finding`]s.
fn evaluate_all(
    ir: &CadIr,
    resolved: ResolvedDeclared<'_>,
    rows: &BTreeMap<&str, &BodyMeasures>,
) -> (Vec<ValidationComparison>, Vec<Finding>) {
    let mut comparisons = Vec::with_capacity(ir.model.declared_measures.len());
    let mut findings = Vec::new();
    let existing_occurrences: BTreeSet<&str> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.id.as_str())
        .collect();
    let target_referenced_datums: BTreeSet<&str> = ir
        .model
        .pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::DatumTarget {
                datum: Some(datum), ..
            } => Some(datum.as_str()),
            _ => None,
        })
        .collect();
    let view_measures: Vec<(usize, &DeclaredMeasure, u64)> = ir
        .model
        .declared_measures
        .iter()
        .enumerate()
        .filter_map(|(idx, measure)| match measure.quantity {
            DeclaredQuantity::Count {
                subject: CountSubject::Views,
                value,
            } => Some((idx, measure, value)),
            _ => None,
        })
        .collect();
    let view_aggregate = aggregate_view_counts(ir, &view_measures);

    for (index, (measure, member)) in ir
        .model
        .declared_measures
        .iter()
        .zip(resolved.members)
        .enumerate()
    {
        let related = match &member {
            Ok(ResolvedMember::Bodies { bodies, .. }) if !bodies.is_empty() => {
                bodies.iter().map(|body| body.id.to_string()).collect()
            }
            _ => target_ids(&measure.target),
        };
        let declared_value = declared_comparison_value(&measure.quantity);
        let scope = scope_label(&measure.target);
        let units = measure.quantity.unit_name();

        let outcome = if let Some(view_outcome) = view_aggregate.get(&index) {
            match view_outcome {
                Ok(outcome) => Ok(outcome.clone()),
                Err((gap, msg)) => Err(Unmeasured::gap(*gap, msg.clone())),
            }
        } else {
            member.and_then(|resolved_member| match resolved_member {
                ResolvedMember::Bodies { bodies, transform } => {
                    compare_bodies(measure, &bodies, transform, rows)
                }
                ResolvedMember::CountScope {
                    definition,
                    occurrence,
                } => compare_count(
                    ir,
                    measure,
                    definition,
                    occurrence,
                    &existing_occurrences,
                    &target_referenced_datums,
                ),
            })
        };

        match outcome {
            Ok(eval) => {
                let is_mismatch = eval.mismatch.is_some();
                let severity = is_mismatch.then(|| mismatch_severity(measure));
                if let (Some(message), Some(severity)) = (&eval.mismatch, severity) {
                    findings.push(Finding {
                        entity: Some(measure.id.to_string()),
                        related,
                        ..Finding::new(
                            Check::DeclaredMeasure,
                            cadmpeg_ir::rule_name!("measure/declared.declared-quantity-differs"),
                            severity,
                            message.clone(),
                        )
                    });
                }
                comparisons.push(ValidationComparison {
                    source_property: measure.id.to_string(),
                    scope,
                    label: measure.label.clone(),
                    units,
                    declared: declared_value,
                    computed: Some(eval.computed),
                    tolerance: eval.tolerance,
                    signed_delta: Some(eval.signed_delta),
                    result: if is_mismatch {
                        ComparisonResult::Mismatched
                    } else {
                        ComparisonResult::Matched
                    },
                    gap_code: None,
                    severity,
                    message: eval.mismatch,
                });
            }
            Err(unmeasured) => {
                let mut related = related;
                if let Some(entity) = unmeasured.entity {
                    if !related.contains(&entity) {
                        related.push(entity);
                    }
                }
                let formatted = format!(
                    "declared {} {} is not compared ({}): {}",
                    quantity_description(measure),
                    declared_text(&measure.quantity),
                    unmeasured.code,
                    unmeasured.message
                );
                findings.push(Finding {
                    entity: Some(measure.id.to_string()),
                    related,
                    ..Finding::new(
                        Check::DeclaredMeasure,
                        cadmpeg_ir::rule_name!("measure/declared.declared-not-compared"),
                        Severity::Warning,
                        formatted.clone(),
                    )
                });
                comparisons.push(ValidationComparison {
                    source_property: measure.id.to_string(),
                    scope,
                    label: measure.label.clone(),
                    units,
                    declared: declared_value,
                    computed: None,
                    tolerance: 0.0,
                    signed_delta: None,
                    result: unmeasured.result,
                    gap_code: Some(unmeasured.code),
                    severity: Some(Severity::Warning),
                    message: Some(formatted),
                });
            }
        }
    }
    (comparisons, findings)
}

#[derive(Clone)]
struct Evaluated {
    computed: ComparisonValue,
    tolerance: f64,
    signed_delta: SignedDelta,
    mismatch: Option<String>,
}

/// For documents with multiple definitions stating `number of views`, sum
/// agreed counts per definition and compare against total saved views in the
/// document (since CADIR views do not record an owning definition).
fn aggregate_view_counts(
    ir: &CadIr,
    view_measures: &[(usize, &DeclaredMeasure, u64)],
) -> BTreeMap<usize, Result<Evaluated, (Gap, String)>> {
    let mut results = BTreeMap::new();
    if view_measures.len() <= 1 {
        return results;
    }
    let mut by_scope: BTreeMap<String, Vec<(usize, u64)>> = BTreeMap::new();
    for &(idx, measure, value) in view_measures {
        by_scope
            .entry(scope_label(&measure.target))
            .or_default()
            .push((idx, value));
    }
    let mut agreed_total: Option<u64> = Some(0);
    let mut conflicting_scopes: BTreeSet<String> = BTreeSet::new();
    for (scope, entries) in &by_scope {
        let first = entries[0].1;
        if entries.iter().all(|&(_, value)| value == first) {
            agreed_total = agreed_total.and_then(|sum| sum.checked_add(first));
        } else {
            conflicting_scopes.insert(scope.clone());
            agreed_total = None;
        }
    }
    let actual = cadmpeg_core::decode::u64_from_index(
        ir.model
            .drawings
            .iter()
            .filter(|d| matches!(d.definition, DrawingDefinition::View(_)))
            .count(),
    );
    for (scope, entries) in by_scope {
        if conflicting_scopes.contains(&scope) {
            for (idx, _) in entries {
                results.insert(
                    idx,
                    Err((
                        Gap::SubjectUnavailable,
                        format!("conflicting number of views stated for scope {scope}"),
                    )),
                );
            }
            continue;
        }
        let Some(total) = agreed_total else {
            for (idx, _) in entries {
                results.insert(
                    idx,
                    Err((
                        Gap::SubjectUnavailable,
                        "number of views could not be summed across definitions".to_owned(),
                    )),
                );
            }
            continue;
        };
        let mismatch = (total != actual).then(|| {
            format!(
                "declared number of views (sum across definitions): stated {total}, recovered {actual}"
            )
        });
        let Some(delta) = i128::from(actual).checked_sub(i128::from(total)) else {
            for (idx, _) in entries {
                results.insert(
                    idx,
                    Err((
                        Gap::SubjectUnavailable,
                        "view count difference overflow".to_owned(),
                    )),
                );
            }
            continue;
        };
        for (idx, _) in entries {
            results.insert(
                idx,
                Ok(Evaluated {
                    computed: ComparisonValue::Count(actual),
                    tolerance: 0.0,
                    signed_delta: SignedDelta::Count(delta),
                    mismatch: mismatch.clone(),
                }),
            );
        }
    }
    results
}

pub(crate) fn findings_from_rows(
    ir: &CadIr,
    resolved: ResolvedDeclared<'_>,
    rows: &BTreeMap<&str, &BodyMeasures>,
) -> Vec<Finding> {
    let (_, mut findings) = evaluate_all(ir, resolved, rows);
    findings.extend(aggregate_only_occurrence_findings(ir));
    findings
}

/// Emit `declared.per-path-unavailable` warnings when a document supplies a
/// root-level aggregate centroid for an assembly with multiple occurrences of
/// the same prototype but supplies no per-occurrence declared measures.
fn aggregate_only_occurrence_findings(ir: &CadIr) -> Vec<Finding> {
    let mut has_root_aggregate_centroid = false;
    let mut declared_occurrences: BTreeSet<&str> = BTreeSet::new();
    for measure in &ir.model.declared_measures {
        match &measure.target {
            DeclaredTarget::Definition { definition }
                if matches!(
                    measure.quantity,
                    DeclaredQuantity::SolidCentroid { .. } | DeclaredQuantity::SheetCentroid { .. }
                ) && ir
                    .model
                    .product_definitions
                    .iter()
                    .any(|p| p.id == *definition && p.occurrences.len() >= 2) =>
            {
                has_root_aggregate_centroid = true;
            }
            DeclaredTarget::Occurrence { occurrence } => {
                declared_occurrences.insert(occurrence.as_str());
            }
            _ => {}
        }
    }
    if !has_root_aggregate_centroid || !declared_occurrences.is_empty() {
        return Vec::new();
    }
    let mut shared_prototypes: BTreeMap<&str, usize> = BTreeMap::new();
    for occ in &ir.model.occurrences {
        let slot = shared_prototypes.entry(occ.prototype.as_str()).or_default();
        if let Some(next) = slot.checked_add(1_usize) {
            *slot = next;
        }
    }
    if shared_prototypes.values().any(|&count| count >= 2) {
        vec![Finding::new(
            Check::DeclaredMeasure,
            cadmpeg_ir::rule_name!("measure/declared.declared-not-compared"),
            Severity::Warning,
            format!(
                "per-path placement check unavailable ({}): root aggregate centroid cannot detect \
                 exchanged placements between repeated occurrences without per-occurrence declared measures",
                Gap::PerPathUnavailable.code()
            ),
        )]
    } else {
        Vec::new()
    }
}

/// The `check` findings that compare each declared measure of `ir` with
/// the measured quantity of its member bodies, under one measurement pass
/// of `options`. A document without declared measures is not measured. A
/// session refusal of `ctx` is the error.
pub fn declared_findings(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    options: MeasureOptions,
) -> Result<Vec<Finding>, CodecError> {
    declared_findings_inner(ctx, ir, None, options)
}

/// [`declared_findings`] reusing a prebuilt [`cadmpeg_ir::index::ModelIndex`]
/// for `ir` instead of constructing a second index.
pub fn declared_findings_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: &cadmpeg_ir::index::ModelIndex<'ir>,
    options: MeasureOptions,
) -> Result<Vec<Finding>, CodecError> {
    declared_findings_inner(ctx, ir, Some(index), options)
}

/// Structured comparison results for each declared measure of `ir`.
/// Distinguishes matched, mismatched, missing, and incomparable results.
pub fn compare_declared(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    options: MeasureOptions,
) -> Result<Vec<ValidationComparison>, CodecError> {
    compare_declared_inner(ctx, ir, None, options)
}

/// [`compare_declared`] reusing a prebuilt [`cadmpeg_ir::index::ModelIndex`].
pub fn compare_declared_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: &cadmpeg_ir::index::ModelIndex<'ir>,
    options: MeasureOptions,
) -> Result<Vec<ValidationComparison>, CodecError> {
    compare_declared_inner(ctx, ir, Some(index), options)
}

fn declared_findings_inner<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: Option<&cadmpeg_ir::index::ModelIndex<'ir>>,
    options: MeasureOptions,
) -> Result<Vec<Finding>, CodecError> {
    if ir.model.declared_measures.is_empty() {
        return Ok(Vec::new());
    }
    let resolved = resolve_declared(ir);
    let report = measure_scope(ctx, ir, index, options, &resolved)?;
    let rows: BTreeMap<&str, &BodyMeasures> = report
        .iter()
        .flat_map(MeasureReport::bodies)
        .map(|row| (row.body().as_str(), row))
        .collect();
    Ok(findings_from_rows(ir, resolved, &rows))
}

fn compare_declared_inner<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: Option<&cadmpeg_ir::index::ModelIndex<'ir>>,
    options: MeasureOptions,
) -> Result<Vec<ValidationComparison>, CodecError> {
    if ir.model.declared_measures.is_empty() {
        return Ok(Vec::new());
    }
    let resolved = resolve_declared(ir);
    let report = measure_scope(ctx, ir, index, options, &resolved)?;
    let rows: BTreeMap<&str, &BodyMeasures> = report
        .iter()
        .flat_map(MeasureReport::bodies)
        .map(|row| (row.body().as_str(), row))
        .collect();
    let (mut comparisons, _) = evaluate_all(ir, resolved, &rows);
    for finding in aggregate_only_occurrence_findings(ir) {
        comparisons.push(ValidationComparison {
            source_property: "per-path-placement-check".to_owned(),
            scope: "assembly".to_owned(),
            label: None,
            units: "mm",
            declared: ComparisonValue::Point([0.0, 0.0, 0.0]),
            computed: None,
            tolerance: 0.0,
            signed_delta: None,
            result: ComparisonResult::Incomparable,
            gap_code: Some(Gap::PerPathUnavailable.code()),
            severity: Some(finding.severity),
            message: Some(finding.message),
        });
    }
    Ok(comparisons)
}

fn measure_scope<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: Option<&cadmpeg_ir::index::ModelIndex<'ir>>,
    options: MeasureOptions,
    resolved: &ResolvedDeclared<'ir>,
) -> Result<Option<MeasureReport>, CodecError> {
    let reads = body_reads(ir, resolved);
    if resolved.scope.is_empty() {
        return Ok(None);
    }
    let selection = Selection {
        bodies: ir
            .geometry
            .bodies
            .iter()
            .filter(|body| resolved.scope.contains(body.id.as_str()))
            .map(|body| body.id.clone())
            .collect(),
        ..Selection::default()
    };
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let measurer = match index {
        Some(index) => MeasureSession::with_index(input, options, index),
        None => MeasureSession::new(input, options),
    };
    measurer
        .measure_reading(ctx, &selection, Some(&reads))
        .map(Some)
        .map_err(|error| match error {
            MeasureError::Codec(error) => error,
            other => CodecError::Malformed(other.to_string()),
        })
}

pub(crate) fn body_reads<'ir>(
    ir: &CadIr,
    resolved: &ResolvedDeclared<'ir>,
) -> BTreeMap<&'ir str, BodyReads> {
    let mut reads: BTreeMap<&'ir str, BodyReads> = BTreeMap::new();
    for (measure, member) in ir.model.declared_measures.iter().zip(&resolved.members) {
        let read = match measure.quantity {
            DeclaredQuantity::Volume { .. } | DeclaredQuantity::SolidCentroid { .. } => BodyReads {
                volume: true,
                ..BodyReads::default()
            },
            DeclaredQuantity::SolidArea { .. }
            | DeclaredQuantity::SheetArea { .. }
            | DeclaredQuantity::WettedArea { .. } => BodyReads {
                area: true,
                ..BodyReads::default()
            },
            DeclaredQuantity::SheetCentroid { .. } => BodyReads {
                every: true,
                ..BodyReads::default()
            },
            DeclaredQuantity::Count { .. } => continue,
        };
        if let Ok(ResolvedMember::Bodies { bodies, .. }) = member {
            for &body in bodies {
                let entry = reads.entry(body.id.as_str()).or_default();
                *entry = entry.union(read);
            }
        }
    }
    reads
}

fn target_ids(target: &DeclaredTarget) -> Vec<String> {
    match target {
        DeclaredTarget::Definition { definition } => vec![definition.to_string()],
        DeclaredTarget::Bodies { bodies } => bodies.iter().map(ToString::to_string).collect(),
        DeclaredTarget::Occurrence { occurrence } => vec![occurrence.to_string()],
        DeclaredTarget::State(_) | DeclaredTarget::Unresolved => Vec::new(),
    }
}

fn resolve_member<'ir>(
    ir: &'ir CadIr,
    records: &TopologyRecords<'ir>,
    definitions_by_id: &FastMap<&'ir str, &'ir ProductDefinition>,
    occurrences_by_id: &FastMap<&'ir str, &'ir cadmpeg_ir::products::Occurrence>,
    measure: &DeclaredMeasure,
) -> Result<ResolvedMember<'ir>, Unmeasured> {
    if measure.quantity.is_count() {
        return match &measure.target {
            DeclaredTarget::Unresolved => Err(Unmeasured::gap(
                Gap::TargetUnresolved,
                "the source names a target that is not a body, occurrence, or definition of the document",
            )),
            DeclaredTarget::State(_) => Err(Unmeasured::gap(
                Gap::TargetState,
                "the target is a state of the design",
            )),
            DeclaredTarget::Bodies { .. } => Err(Unmeasured::gap(
                Gap::GeometryClass,
                "a count target must be a definition or an occurrence",
            )),
            DeclaredTarget::Definition { definition } => {
                let Some(found) = definitions_by_id.get(definition.as_str()).copied() else {
                    return Err(Unmeasured::gap(
                        Gap::TargetUnresolved,
                        format!("the target definition {definition} is not in the document"),
                    ));
                };
                Ok(ResolvedMember::CountScope {
                    definition: Some(found),
                    occurrence: None,
                })
            }
            DeclaredTarget::Occurrence { occurrence } => {
                let Some(found) = occurrences_by_id.get(occurrence.as_str()).copied() else {
                    return Err(Unmeasured::gap(
                        Gap::TargetUnresolved,
                        format!("the target occurrence {occurrence} is not in the document"),
                    ));
                };
                Ok(ResolvedMember::CountScope {
                    definition: None,
                    occurrence: Some(found),
                })
            }
        };
    }

    if let DeclaredTarget::Occurrence { occurrence } = &measure.target {
        return resolve_occurrence_bodies(ir, records, occurrences_by_id, occurrence, measure);
    }

    member_bodies(records, definitions_by_id, measure).map(|bodies| ResolvedMember::Bodies {
        bodies,
        transform: None,
    })
}

fn resolve_occurrence_bodies<'ir>(
    ir: &'ir CadIr,
    records: &TopologyRecords<'ir>,
    occurrences_by_id: &FastMap<&'ir str, &'ir cadmpeg_ir::products::Occurrence>,
    occurrence_id: &OccurrenceId,
    measure: &DeclaredMeasure,
) -> Result<ResolvedMember<'ir>, Unmeasured> {
    if !occurrences_by_id.contains_key(occurrence_id.as_str()) {
        return Err(Unmeasured::gap(
            Gap::TargetUnresolved,
            format!("the target occurrence {occurrence_id} is not in the document"),
        ));
    }
    let Some(space) = crate::occurrence::space(ir, &[], occurrence_id) else {
        return Err(Unmeasured::gap(
            Gap::PerPathUnavailable,
            format!("occurrence {occurrence_id} has no resolvable root placement chain"),
        ));
    };
    if let Some(unavailable) = space.unavailable() {
        return Err(Unmeasured::gap(
            Gap::PerPathUnavailable,
            format!(
                "occurrence {occurrence_id} placement unavailable: {}",
                unavailable.message()
            ),
        ));
    }
    let class = match measure.quantity {
        DeclaredQuantity::SheetArea { .. } | DeclaredQuantity::SheetCentroid { .. } => {
            BodyKind::Sheet
        }
        _ => BodyKind::Solid,
    };
    let bodies: Vec<&'ir Body> = space
        .bodies
        .iter()
        .filter_map(|id| records.bodies(id))
        .filter(|body| body.kind == class && body.visible != Some(false))
        .collect();
    // Apply the first resolved body placement (for a shared prototype placed
    // once at this occurrence) or identity if bodies carry independent world
    // placements.
    let transform = if bodies.len() == 1 {
        space.placements.get(bodies[0].id.as_str()).copied()
    } else {
        None
    };
    Ok(ResolvedMember::Bodies { bodies, transform })
}

fn member_bodies<'ir>(
    records: &TopologyRecords<'ir>,
    definitions_by_id: &FastMap<&'ir str, &'ir ProductDefinition>,
    measure: &DeclaredMeasure,
) -> Result<Vec<&'ir Body>, Unmeasured> {
    let lookup = |id: &BodyId| {
        records.bodies(id.as_str()).ok_or_else(|| {
            Unmeasured::gap(
                Gap::TargetUnresolved,
                format!("the target body {id} is not in the document"),
            )
        })
    };
    match &measure.target {
        DeclaredTarget::Unresolved => Err(Unmeasured::gap(
            Gap::TargetUnresolved,
            "the source names a target that is not a body or a definition of the document",
        )),
        DeclaredTarget::State(_) => Err(Unmeasured::gap(
            Gap::TargetState,
            "the target is a state of the design, whose bodies the current geometry need not hold",
        )),
        DeclaredTarget::Occurrence { occurrence } => Err(Unmeasured::gap(
            Gap::PerPathUnavailable,
            format!("occurrence {occurrence} requires placement resolution"),
        )),
        DeclaredTarget::Bodies { bodies } => {
            if bodies.is_empty() {
                return Err(Unmeasured::gap(
                    Gap::TargetUnresolved,
                    "the target lists no bodies",
                ));
            }
            bodies
                .iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(lookup)
                .collect()
        }
        DeclaredTarget::Definition { definition } => {
            let Some(found) = definitions_by_id.get(definition.as_str()).copied() else {
                return Err(Unmeasured::gap(
                    Gap::TargetUnresolved,
                    format!("the target definition {definition} is not in the document"),
                ));
            };
            if !found.occurrences.is_empty() {
                return Err(Unmeasured::gap(
                    Gap::TargetAssembly,
                    format!("the target definition {definition} places child occurrences"),
                ));
            }
            let class = match measure.quantity {
                DeclaredQuantity::Volume { .. }
                | DeclaredQuantity::SolidArea { .. }
                | DeclaredQuantity::WettedArea { .. }
                | DeclaredQuantity::SolidCentroid { .. } => BodyKind::Solid,
                DeclaredQuantity::SheetArea { .. } | DeclaredQuantity::SheetCentroid { .. } => {
                    BodyKind::Sheet
                }
                DeclaredQuantity::Count { .. } => BodyKind::Solid,
            };
            let resolved: Vec<&'ir Body> = found
                .bodies
                .iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(lookup)
                .collect::<Result<_, _>>()?;
            Ok(resolved
                .into_iter()
                .filter(|body| body.kind == class && body.visible != Some(false))
                .collect())
        }
    }
}

fn compare_count(
    ir: &CadIr,
    measure: &DeclaredMeasure,
    definition: Option<&ProductDefinition>,
    occurrence: Option<&cadmpeg_ir::products::Occurrence>,
    existing_occurrences: &BTreeSet<&str>,
    target_referenced_datums: &BTreeSet<&str>,
) -> Result<Evaluated, Unmeasured> {
    let DeclaredQuantity::Count { subject, value } = measure.quantity else {
        return Err(Unmeasured::gap(
            Gap::SubjectUnavailable,
            "expected a count quantity",
        ));
    };
    let declared = value;
    let (scope_desc, actual) = match (subject, definition, occurrence) {
        (CountSubject::Children, Some(def), _) => {
            let count = def
                .occurrences
                .iter()
                .filter(|id| existing_occurrences.contains(id.as_str()))
                .count();
            (
                format!("definition '{}'", def.id),
                cadmpeg_core::decode::u64_from_index(count),
            )
        }
        (CountSubject::Children, None, Some(occ)) => {
            return Err(Unmeasured::gap(
                Gap::SubjectUnavailable,
                format!(
                    "number of children applies to a definition, not occurrence '{}'",
                    occ.id
                ),
            ));
        }
        (CountSubject::Views, Some(def), _) => {
            let count = ir
                .model
                .drawings
                .iter()
                .filter(|d| matches!(d.definition, DrawingDefinition::View(_)))
                .count();
            (
                format!("definition '{}'", def.id),
                cadmpeg_core::decode::u64_from_index(count),
            )
        }
        (CountSubject::Attributes, Some(def), _) => {
            let count = ir
                .model
                .attributes
                .iter()
                .filter(|attr| {
                    matches!(
                        &attr.target.entity,
                        cadmpeg_ir::attributes::AttributeTarget::ProductDefinition(id)
                            if *id == def.id
                    )
                })
                .count();
            (
                format!("definition '{}'", def.id),
                cadmpeg_core::decode::u64_from_index(count),
            )
        }
        (CountSubject::Attributes, None, Some(occ)) => {
            let count = ir
                .model
                .attributes
                .iter()
                .filter(|attr| {
                    matches!(
                        &attr.target.entity,
                        cadmpeg_ir::attributes::AttributeTarget::Occurrence(id)
                            if *id == occ.id
                    )
                })
                .count();
            (
                format!("occurrence '{}'", occ.id),
                cadmpeg_core::decode::u64_from_index(count),
            )
        }
        (subject, None, Some(occ)) => {
            let occ_pmi: Vec<&cadmpeg_ir::pmi::PmiAnnotation> = ir
                .model
                .pmi
                .iter()
                .filter(|annotation| {
                    annotation.targets.iter().any(|target| {
                        target.path.as_ref().is_some_and(|path| {
                            path.0
                                .iter()
                                .any(|step| step.occurrence.occurrence_id() == Some(&occ.id))
                        })
                    })
                })
                .collect();
            if occ_pmi.is_empty() {
                return Err(Unmeasured::gap(
                    Gap::PerPathUnavailable,
                    format!(
                        "occurrence '{}' has no per-path PMI associations for {}",
                        occ.id,
                        subject.label()
                    ),
                ));
            }
            let count = count_pmi_slice(&occ_pmi, subject, target_referenced_datums)?;
            (format!("occurrence '{}'", occ.id), count)
        }
        (subject, Some(def), None) => {
            if ir.model.product_definitions.len() > 1 {
                return Err(Unmeasured::gap(
                    Gap::SubjectUnavailable,
                    format!(
                        "cannot isolate {} for definition '{}' in a multi-definition document without per-definition ownership links",
                        subject.label(),
                        def.id
                    ),
                ));
            }
            let all_pmi: Vec<&cadmpeg_ir::pmi::PmiAnnotation> = ir.model.pmi.iter().collect();
            let count = count_pmi_slice(&all_pmi, subject, target_referenced_datums)?;
            (format!("definition '{}'", def.id), count)
        }
        (_, Some(_), Some(_)) => {
            return Err(Unmeasured::gap(
                Gap::SubjectUnavailable,
                "count target cannot name both a definition and an occurrence",
            ));
        }
        (_, None, None) => {
            return Err(Unmeasured::gap(
                Gap::TargetUnresolved,
                "count target did not resolve",
            ));
        }
    };

    let delta = i128::from(actual)
        .checked_sub(i128::from(declared))
        .ok_or_else(|| Unmeasured::gap(Gap::SubjectUnavailable, "count difference overflow"))?;
    let mismatch = (actual != declared).then(|| {
        format!(
            "declared {} for {scope_desc}: stated {declared}, recovered {actual}",
            subject.label()
        )
    });
    Ok(Evaluated {
        computed: ComparisonValue::Count(actual),
        tolerance: 0.0,
        signed_delta: SignedDelta::Count(delta),
        mismatch,
    })
}

fn count_pmi_slice(
    pmi: &[&cadmpeg_ir::pmi::PmiAnnotation],
    subject: CountSubject,
    target_referenced_datums: &BTreeSet<&str>,
) -> Result<u64, Unmeasured> {
    let count = match subject {
        CountSubject::Annotations => pmi
            .iter()
            .filter(|a| matches!(a.definition, PmiDefinition::Presentation(_)))
            .count(),
        CountSubject::DatumTargets => pmi
            .iter()
            .filter(|a| matches!(a.definition, PmiDefinition::DatumTarget { .. }))
            .count(),
        CountSubject::Datums => {
            let has_target_referenced = pmi.iter().any(|a| {
                matches!(a.definition, PmiDefinition::Datum { .. })
                    && target_referenced_datums.contains(a.id.as_str())
            });
            if has_target_referenced {
                return Err(Unmeasured::gap(
                    Gap::SubjectUnavailable,
                    "datum-feature-only count cannot separate feature datums from target-only datums without source links",
                ));
            }
            pmi.iter()
                .filter(|a| matches!(a.definition, PmiDefinition::Datum { .. }))
                .count()
        }
        CountSubject::GeometricTolerances => pmi
            .iter()
            .filter(|a| matches!(a.definition, PmiDefinition::GeometricTolerance { .. }))
            .count(),
        CountSubject::CompositeTolerances => {
            let uppers: BTreeSet<&PmiId> = pmi
                .iter()
                .filter_map(|a| match &a.definition {
                    PmiDefinition::GeometricTolerance {
                        composite_of: Some(upper),
                        ..
                    } => Some(upper),
                    _ => None,
                })
                .collect();
            uppers.len()
        }
        CountSubject::DimensionalLocations => {
            return Err(Unmeasured::gap(
                Gap::SubjectUnavailable,
                "dimensional location count requires source entity classification",
            ));
        }
        CountSubject::DimensionalSizes => {
            return Err(Unmeasured::gap(
                Gap::SubjectUnavailable,
                "dimensional size count requires source entity classification",
            ));
        }
        CountSubject::Plies => {
            return Err(Unmeasured::gap(
                Gap::SubjectUnavailable,
                "ply count is not represented in neutral geometry without composite layup transfer",
            ));
        }
        CountSubject::Children | CountSubject::Views | CountSubject::Attributes => {
            return Err(Unmeasured::gap(
                Gap::SubjectUnavailable,
                format!("unexpected count subject {}", subject.label()),
            ));
        }
    };
    Ok(cadmpeg_core::decode::u64_from_index(count))
}

fn compare_bodies(
    measure: &DeclaredMeasure,
    bodies: &[&Body],
    transform: Option<Transform>,
    rows: &BTreeMap<&str, &BodyMeasures>,
) -> Result<Evaluated, Unmeasured> {
    if bodies.is_empty() {
        return Err(Unmeasured::gap(
            Gap::NoMembers,
            "the target has no member body of the declared geometry class",
        ));
    }
    let class = match measure.quantity {
        DeclaredQuantity::SheetArea { .. } | DeclaredQuantity::SheetCentroid { .. } => {
            BodyKind::Sheet
        }
        _ => BodyKind::Solid,
    };
    if let Some(body) = bodies.iter().find(|body| {
        body.kind != class && !matches!(measure.quantity, DeclaredQuantity::Volume { .. })
    }) {
        return Err(Unmeasured {
            code: Gap::GeometryClass.code(),
            result: ComparisonResult::Incomparable,
            entity: Some(body.id.to_string()),
            message: format!(
                "{} has a different geometry class from the declared quantity",
                body.id
            ),
        });
    }
    let rows: Vec<&BodyMeasures> = bodies
        .iter()
        .map(|body| {
            rows.get(body.id.as_str())
                .copied()
                .ok_or_else(|| Unmeasured {
                    code: Gap::TargetUnresolved.code(),
                    result: ComparisonResult::Missing,
                    entity: Some(body.id.to_string()),
                    message: format!("the measurement pass has no row for {}", body.id),
                })
        })
        .collect::<Result<_, _>>()?;
    let name = quantity_description(measure);
    let source_error = measure
        .precision
        .map_or(0.0, cadmpeg_ir::scalar::NonNegativeReal::get);
    let scalar_eval = |declared: f64, measured: Reading<f64>, unit: &str| {
        let allowed = combined_error_allowance(
            measured.numeric_error,
            measured.model_uncertainty,
            source_error,
        )?;
        let mismatch = scalar_disagreement(&name, declared, measured, unit, source_error)?;
        Ok(Evaluated {
            computed: ComparisonValue::Scalar(measured.value),
            tolerance: allowed,
            signed_delta: SignedDelta::Scalar(measured.value - declared),
            mismatch,
        })
    };
    let point_eval = |declared: Point3, mut measured: Reading<Point3>| {
        if let Some(placement) = transform {
            let Some(transformed) = placement.apply_point(measured.value) else {
                return Err(Unmeasured::gap(
                    Gap::AggregateUnavailable,
                    "the transformed centroid is not finite",
                ));
            };
            measured.value = transformed.get();
        }
        let source_tol = point_error(source_error);
        let allowed = combined_error_allowance(
            measured.numeric_error,
            measured.model_uncertainty,
            source_tol,
        )?;
        let delta = [
            measured.value.x - declared.x,
            measured.value.y - declared.y,
            measured.value.z - declared.z,
        ];
        let mismatch = point_disagreement(&name, declared, measured, source_tol)?;
        Ok(Evaluated {
            computed: ComparisonValue::Point([
                measured.value.x,
                measured.value.y,
                measured.value.z,
            ]),
            tolerance: allowed,
            signed_delta: SignedDelta::Vector(delta),
            mismatch,
        })
    };
    match &measure.quantity {
        DeclaredQuantity::Volume { value } => {
            let measured = sum(&rows, VOLUME)?;
            scalar_eval(value.get(), measured, "mm3")
        }
        DeclaredQuantity::SolidArea { value } | DeclaredQuantity::SheetArea { value } => {
            let measured = sum(&rows, AREA)?;
            scalar_eval(value.get(), measured, "mm2")
        }
        DeclaredQuantity::WettedArea { value } => {
            if let Some(row) = rows.iter().find(|row| {
                row.shells()
                    .iter()
                    .any(|shell| *shell.role() == ShellRole::Void)
            }) {
                return Err(Unmeasured {
                    code: Gap::VoidShell.code(),
                    result: ComparisonResult::Incomparable,
                    entity: Some(row.body().clone()),
                    message: format!(
                        "{} has a void shell; its measured area includes the void faces",
                        row.body()
                    ),
                });
            }
            let measured = sum(&rows, AREA)?;
            scalar_eval(value.get(), measured, "mm2")
        }
        DeclaredQuantity::SolidCentroid { value } => {
            let measured = centroid(&rows, VOLUME, CENTROID)?;
            point_eval(value.get(), measured)
        }
        DeclaredQuantity::SheetCentroid { value } => {
            let measured = centroid(&rows, AREA, AREA_CENTROID)?;
            point_eval(value.get(), measured)
        }
        DeclaredQuantity::Count { .. } => Err(Unmeasured::gap(
            Gap::SubjectUnavailable,
            "count quantities cannot compare against body geometry rows",
        )),
    }
}

type Field<T> = (&'static str, fn(&BodyMeasures) -> Option<&Quantity<T>>);

const VOLUME: Field<Scalar> = ("volume", |row| row.volume().as_ref());
const AREA: Field<Scalar> = ("area", |row| row.area().as_ref());
const CENTROID: Field<Point> = ("centroid", |row| row.centroid().as_ref());
const AREA_CENTROID: Field<Point> = ("area centroid", |row| row.area_centroid().as_ref());

fn measured<'a, T>(
    row: &BodyMeasures,
    name: &str,
    quantity: Option<&'a Quantity<T>>,
) -> Result<&'a crate::value::Measured<T>, Unmeasured> {
    match quantity {
        Some(Quantity::Measured(measured)) => Ok(measured),
        Some(Quantity::Unavailable(unavailable)) => Err(Unmeasured {
            code: unavailable.reason().code(),
            result: ComparisonResult::Incomparable,
            entity: Some(
                unavailable
                    .entity()
                    .map_or_else(|| row.body().clone(), str::to_owned),
            ),
            message: format!("{}: {}", row.body(), unavailable.message()),
        }),
        None => Err(Unmeasured {
            code: Gap::NotReported.code(),
            result: ComparisonResult::Missing,
            entity: Some(row.body().clone()),
            message: format!("the measurement reports no {name} for {}", row.body()),
        }),
    }
}

fn sum(
    rows: &[&BodyMeasures],
    (name, quantity): Field<Scalar>,
) -> Result<Reading<f64>, Unmeasured> {
    let mut total = Reading {
        value: 0.0,
        numeric_error: 0.0,
        model_uncertainty: 0.0,
    };
    for row in rows {
        let value = measured(row, name, quantity(row))?;
        total.value += value.value().value.get();
        total.numeric_error += value.numeric_error().get();
        total.model_uncertainty += value.model_uncertainty().get();
    }
    if !total.value.is_finite()
        || !total.numeric_error.is_finite()
        || !total.model_uncertainty.is_finite()
    {
        return Err(Unmeasured::gap(
            Gap::AggregateUnavailable,
            "the aggregate or its error allowance is not finite",
        ));
    }
    Ok(total)
}

fn centroid(
    rows: &[&BodyMeasures],
    (weight_name, weight): Field<Scalar>,
    (point_name, point): Field<Point>,
) -> Result<Reading<Point3>, Unmeasured> {
    let mut members = Vec::with_capacity(rows.len());
    for row in rows {
        let point = measured(row, point_name, point(row))?;
        let weight = measured(row, weight_name, weight(row))?;
        members.push((point, weight));
    }
    if let [(point, _)] = members.as_slice() {
        return Ok(Reading {
            value: point.value().value.get(),
            numeric_error: point.numeric_error().get(),
            model_uncertainty: point.model_uncertainty().get(),
        });
    }
    let total: f64 = members
        .iter()
        .map(|(_, weight)| weight.value().value.get())
        .sum();
    if members.is_empty() || total <= 0.0 || !total.is_finite() {
        return Err(Unmeasured::gap(
            Gap::NoMembers,
            "the target has no member body with a positive weight",
        ));
    }
    let weight_error: f64 = members
        .iter()
        .map(|(_, weight)| weight.numeric_error().get() + weight.model_uncertainty().get())
        .sum();
    let minimum_weight = total - weight_error;
    if minimum_weight <= 0.0 || !minimum_weight.is_finite() {
        return Err(Unmeasured::gap(
            Gap::AggregateUnavailable,
            "the combined weight uncertainty reaches zero weight",
        ));
    }
    let mut moment = [0.0; 3];
    for (point, weight) in &members {
        let at = point.value().value.get();
        let weight = weight.value().value.get();
        moment[0] += weight * at.x;
        moment[1] += weight * at.y;
        moment[2] += weight * at.z;
    }
    let value = Point3::new(moment[0] / total, moment[1] / total, moment[2] / total);
    let mut numeric_error = 0.0;
    let mut model_uncertainty = 0.0;
    for (point, weight) in &members {
        let lever = distance(point.value().value.get(), value);
        let mass = weight.value().value.get().abs()
            + weight.numeric_error().get()
            + weight.model_uncertainty().get();
        numeric_error += mass * point.numeric_error().get() + lever * weight.numeric_error().get();
        model_uncertainty +=
            mass * point.model_uncertainty().get() + lever * weight.model_uncertainty().get();
    }
    numeric_error /= minimum_weight;
    model_uncertainty /= minimum_weight;
    if ![value.x, value.y, value.z, numeric_error, model_uncertainty]
        .iter()
        .all(|value| value.is_finite())
    {
        return Err(Unmeasured::gap(
            Gap::AggregateUnavailable,
            "the centroid aggregate or its error allowance is not finite",
        ));
    }
    Ok(Reading {
        value,
        numeric_error,
        model_uncertainty,
    })
}

fn distance(a: Point3, b: Point3) -> f64 {
    (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z)
}

fn disagreement<T>(
    measured: &Reading<T>,
    difference: f64,
    source_error: f64,
    prefix: impl FnOnce() -> String,
) -> Result<Option<String>, Unmeasured> {
    let allowed = combined_error_allowance(
        measured.numeric_error,
        measured.model_uncertainty,
        source_error,
    )?;
    Ok((difference > allowed).then(|| {
        format!(
            "{}, more than its numeric error {} plus model uncertainty {} plus source error {}",
            prefix(),
            measured.numeric_error,
            measured.model_uncertainty,
            source_error,
        )
    }))
}

fn scalar_disagreement(
    name: &str,
    declared: f64,
    measured: Reading<f64>,
    unit: &str,
    source_error: f64,
) -> Result<Option<String>, Unmeasured> {
    let difference = (measured.value - declared).abs();
    disagreement(&measured, difference, source_error, || {
        format!(
            "declared {name} {declared} {unit} differs from the measured {value} {unit} by \
             {difference} {unit}",
            value = measured.value,
        )
    })
}

fn point_disagreement(
    name: &str,
    declared: Point3,
    measured: Reading<Point3>,
    source_error: f64,
) -> Result<Option<String>, Unmeasured> {
    let difference = distance(measured.value, declared);
    disagreement(&measured, difference, source_error, || {
        let delta = [
            measured.value.x - declared.x,
            measured.value.y - declared.y,
            measured.value.z - declared.z,
        ];
        format!(
            "declared {name} ({}, {}, {}) mm lies {difference} mm from the measured ({}, {}, {}) \
             mm (signed delta {:+}, {:+}, {:+} mm)",
            declared.x,
            declared.y,
            declared.z,
            measured.value.x,
            measured.value.y,
            measured.value.z,
            delta[0],
            delta[1],
            delta[2],
        )
    })
}

fn point_error(precision: f64) -> f64 {
    precision * 3.0_f64.sqrt()
}

fn combined_error_allowance(
    numeric_error: f64,
    model_uncertainty: f64,
    source_error: f64,
) -> Result<f64, Unmeasured> {
    let allowed = numeric_error + model_uncertainty + source_error;
    if !allowed.is_finite() {
        return Err(Unmeasured::gap(
            Gap::AggregateUnavailable,
            "the combined measured and source error allowance is not finite",
        ));
    }
    Ok(allowed)
}

fn quantity_name(quantity: &DeclaredQuantity) -> &'static str {
    match quantity {
        DeclaredQuantity::Volume { .. } => "volume",
        DeclaredQuantity::SolidArea { .. } => "solid area",
        DeclaredQuantity::WettedArea { .. } => "wetted area",
        DeclaredQuantity::SolidCentroid { .. } => "solid centroid",
        DeclaredQuantity::SheetArea { .. } => "sheet area",
        DeclaredQuantity::SheetCentroid { .. } => "sheet centroid",
        DeclaredQuantity::Count { subject, .. } => subject.label(),
    }
}

fn quantity_description(measure: &DeclaredMeasure) -> String {
    let quantity = quantity_name(&measure.quantity);
    measure.label.as_ref().map_or_else(
        || quantity.to_owned(),
        |label| format!("{quantity} ({label})"),
    )
}

fn declared_text(quantity: &DeclaredQuantity) -> String {
    match quantity {
        DeclaredQuantity::Volume { value } => format!("{} mm3", value.get()),
        DeclaredQuantity::SolidArea { value }
        | DeclaredQuantity::WettedArea { value }
        | DeclaredQuantity::SheetArea { value } => format!("{} mm2", value.get()),
        DeclaredQuantity::SolidCentroid { value } | DeclaredQuantity::SheetCentroid { value } => {
            let point = value.get();
            format!("({}, {}, {}) mm", point.x, point.y, point.z)
        }
        DeclaredQuantity::Count { value, .. } => format!("{value} count"),
    }
}

/// Both orientation findings ([`findings`]) and declared-measure findings
/// ([`crate::declared_findings`]) in a single measurement pass over `ir`.
///
/// A body that `ir.model.declared_measures` references is measured once, for
/// the comparison and for the orientation checks. The pass of the other bodies
/// measures the edges and faces that its own pass did not finish, so that a
/// declared measure never hides a check.
pub fn check_findings(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    options: MeasureOptions,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    check_findings_inner(ctx, ir, None, options)
}

/// [`check_findings`] reusing a prebuilt [`cadmpeg_ir::index::ModelIndex`]
/// for `ir` instead of constructing a second index.
pub fn check_findings_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: &cadmpeg_ir::index::ModelIndex<'ir>,
    options: MeasureOptions,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    check_findings_inner(ctx, ir, Some(index), options)
}

fn check_findings_inner<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: Option<&cadmpeg_ir::index::ModelIndex<'ir>>,
    options: MeasureOptions,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    let resolved = crate::declared::resolve_declared(ir);
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let measurer = match index {
        Some(index) => MeasureSession::with_index(input, options, index),
        None => MeasureSession::new(input, options),
    };
    let (mut all, body_rows) = measurer
        .combined_findings_and_rows(ctx, &resolved.scope)
        .map_err(CodecError::ResourceLimit)?;
    let rows: std::collections::BTreeMap<&str, &BodyMeasures> = body_rows
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    all.extend(crate::declared::findings_from_rows(ir, resolved, &rows));
    Ok(all)
}

#[cfg(test)]
mod tests;
