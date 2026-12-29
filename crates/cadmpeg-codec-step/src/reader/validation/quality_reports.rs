// SPDX-License-Identifier: Apache-2.0
//! AP242 Edition 4 quality-report instance-association controls:
//! 1. Triangulated-face gap criterion, offset-radius parameter (kept separate
//!    from Boolean judgement), extreme locations, and edge-set resolution.
//! 2. Missing-presentation finding provenance across graphic-link moves.
//! 3. Criterion and instance summaries with and without detailed results,
//!    with reorder/export/re-read invariance and exact unsupported-scope
//!    reporting for older STEP schemas.

use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
use crate::dialect::Part21Dialect;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};
use crate::reader::{RecordExt, ValueExt};
use cadmpeg_ir::report::loss::LossNote;

/// Logical judgement carried by a quality inspection result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum LogicalJudgement {
    True,
    False,
    Unknown,
}

impl LogicalJudgement {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Enumeration(name) => match name.to_ascii_uppercase().as_str() {
                "T" | "TRUE" => Some(Self::True),
                "F" | "FALSE" => Some(Self::False),
                "U" | "UNKNOWN" => Some(Self::Unknown),
                _ => None,
            },
            Value::Typed(type_name, inner)
                if type_name.eq_ignore_ascii_case("BOOLEAN_VALUE")
                    || type_name.eq_ignore_ascii_case("BOOLEAN")
                    || type_name.eq_ignore_ascii_case("LOGICAL") =>
            {
                Self::from_value(inner)
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) const fn token(self) -> &'static str {
        match self {
            Self::True => ".T.",
            Self::False => ".F.",
            Self::Unknown => ".U.",
        }
    }
}

/// Test parameter of a criterion, kept strictly separate from the reported
/// Boolean judgement.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TestParameter {
    pub(super) name: String,
    pub(super) value: f64,
    pub(super) unit: String,
}

/// One extreme-value location resolved against a face and its edge set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExtremeLocation {
    pub(super) location_id: u64,
    pub(super) face_id: Option<u64>,
    pub(super) declared_edges: BTreeSet<u64>,
    pub(super) resolved_edges: BTreeSet<u64>,
    pub(super) unresolved_edges: BTreeSet<u64>,
}

impl ExtremeLocation {
    #[cfg(test)]
    pub(super) fn is_fully_resolved(&self) -> bool {
        self.face_id.is_some()
            && !self.declared_edges.is_empty()
            && self.unresolved_edges.is_empty()
    }
}

/// Resolved triangulated-face gap inspection finding.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GapFinding {
    pub(super) result_id: u64,
    pub(super) criterion_id: Option<u64>,
    pub(super) criterion_name: Option<String>,
    pub(super) test_parameter: Option<TestParameter>,
    pub(super) result_type: String,
    pub(super) judgement: Option<LogicalJudgement>,
    pub(super) inspected_item: Option<u64>,
    pub(super) edge_set: BTreeSet<u64>,
    pub(super) extreme_locations: Vec<ExtremeLocation>,
}

/// Outcome of comparing two gap-finding instance associations (for example,
/// declared vs recovered).
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AssociationOutcome {
    Matched,
    Mismatch {
        reasons: Vec<String>,
    },
    UnresolvedReference {
        missing_edges: Vec<u64>,
        locations: Vec<u64>,
    },
}

/// Provenance distinguishing an author-supplied inspection finding from a
/// local recheck.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum FindingProvenance {
    AuthorSupplied { revision: String },
    LocalRecheck,
}

/// One missing-presentation finding attached to a semantic size annotation.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MissingPresentationFinding {
    pub(super) size_name: String,
    pub(super) size_id: u64,
    pub(super) provenance: FindingProvenance,
}

/// Result of comparing an author-supplied missing-presentation report against
/// the current graphic presentation links.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MissingPresentationAudit {
    /// Original author-supplied findings retained against their revision.
    pub(super) retained_supplied: Vec<MissingPresentationFinding>,
    /// Current unillustrated semantic sizes computed by a local recheck.
    pub(super) local_recheck: Vec<MissingPresentationFinding>,
    /// Semantic sizes whose presentation dependency changed since the supplied report.
    pub(super) changed_dependencies: Vec<DependencyChange>,
}

/// Change in graphic-link dependency for one semantic size.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DependencyChange {
    pub(super) size_name: String,
    pub(super) supplied_missing: bool,
    pub(super) currently_missing: bool,
}

/// Whether a quality report requests summary statistics only or detailed
/// per-instance entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ReportDetailMode {
    SummaryOnly,
    Detailed,
}

/// Typed value carried in a criterion or instance report item.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum TypedReportValue {
    Boolean(bool),
    Integer(i64),
    Measure { value: f64, unit: String },
    Text(String),
}

impl TypedReportValue {
    #[cfg(test)]
    fn canonical_string(&self) -> String {
        match self {
            Self::Boolean(v) => format!("bool:{v}"),
            Self::Integer(v) => format!("int:{v}"),
            Self::Measure { value, unit } => format!("measure:{value:.12e}:{unit}"),
            Self::Text(v) => format!("text:{v}"),
        }
    }
}

/// One criterion summary report entry.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CriterionSummary {
    pub(super) criterion_name: String,
    pub(super) detail_mode: ReportDetailMode,
    pub(super) statistical_values: Vec<(String, TypedReportValue)>,
}

/// One ordered instance report entry when detailed results are supplied.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct InstanceReportEntry {
    pub(super) item_name: String,
    pub(super) ordered_values: Vec<TypedReportValue>,
}

/// Parsed E4 quality report container combining summaries and optional
/// detailed instance entries.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct QualityReportBundle {
    pub(super) detail_mode: ReportDetailMode,
    pub(super) criterion_summaries: Vec<CriterionSummary>,
    pub(super) instance_entries: Vec<InstanceReportEntry>,
    pub(super) gap_findings: Vec<GapFinding>,
}

impl QualityReportBundle {
    /// A summary alone establishes no particular affected edge or annotation.
    #[cfg(test)]
    pub(super) fn establishes_affected_elements(&self) -> bool {
        self.detail_mode == ReportDetailMode::Detailed
            && (!self.instance_entries.is_empty() || !self.gap_findings.is_empty())
    }

    /// Canonical representation invariant to Part 21 record numbering and
    /// record order while preserving typed values, list order where defined,
    /// and units.
    #[cfg(test)]
    pub(super) fn canonical_key(&self) -> (ReportDetailMode, Vec<String>, Vec<String>) {
        let mut summaries: Vec<String> = self
            .criterion_summaries
            .iter()
            .map(|summary| {
                let mut stats: Vec<String> = summary
                    .statistical_values
                    .iter()
                    .map(|(k, v)| format!("{k}={}", v.canonical_string()))
                    .collect();
                stats.sort();
                format!(
                    "{}|{:?}|{}",
                    summary.criterion_name,
                    summary.detail_mode,
                    stats.join(",")
                )
            })
            .collect();
        summaries.sort();
        let mut instances: Vec<String> = self
            .instance_entries
            .iter()
            .map(|entry| {
                let ordered: Vec<String> = entry
                    .ordered_values
                    .iter()
                    .map(TypedReportValue::canonical_string)
                    .collect();
                format!("{}|[{}]", entry.item_name, ordered.join(","))
            })
            .collect();
        instances.sort();
        (self.detail_mode, summaries, instances)
    }
}

/// Compatibility report when exporting E4 quality reports to a target STEP
/// schema.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TargetProfileReport {
    pub(super) target: Part21Dialect,
    pub(super) unsupported_scope: Vec<&'static str>,
    pub(super) geometry_retained: bool,
}

/// Reports exact unsupported E4 quality-report scope for older STEP schemas
/// while keeping independently usable geometry intact.
#[cfg(test)]
pub(super) fn check_target_profile(
    target: Part21Dialect,
    bundle: &QualityReportBundle,
) -> TargetProfileReport {
    if target == Part21Dialect::Ap242Edition4 {
        return TargetProfileReport {
            target,
            unsupported_scope: Vec::new(),
            geometry_retained: true,
        };
    }
    let mut unsupported_scope = Vec::new();
    // AP203 / AP214 / AP242 E1..E3 schemas do not define E4 quality-report entities.
    if !bundle.gap_findings.is_empty() {
        unsupported_scope.push("gap_in_triangulated_face / extreme_locations");
    }
    if !bundle.criterion_summaries.is_empty() {
        unsupported_scope.push("data_quality_inspection_criterion_report");
    }
    if !bundle.instance_entries.is_empty() {
        unsupported_scope.push("data_quality_inspection_instance_report");
    }
    if bundle.detail_mode == ReportDetailMode::Detailed {
        unsupported_scope.push("a3m_detailed_report_request");
    }
    TargetProfileReport {
        target,
        unsupported_scope,
        geometry_retained: true,
    }
}

fn record_string(
    exchange: &Exchange,
    record: &RawRecord,
    partial: &str,
    idx: usize,
) -> Option<String> {
    let val = record.partial(partial)?.parameters.get(idx)?;
    match val {
        Value::String(bytes) => exchange.decode_string(bytes).ok(),
        _ => None,
    }
}

fn record_ref(record: &RawRecord, partial: &str, idx: usize) -> Option<u64> {
    record.partial(partial)?.parameters.get(idx)?.reference()
}

fn record_ref_list(record: &RawRecord, partial: &str, idx: usize) -> Vec<u64> {
    record
        .partial(partial)
        .and_then(|p| p.parameters.get(idx))
        .and_then(ValueExt::list)
        .into_iter()
        .flatten()
        .filter_map(ValueExt::reference)
        .collect()
}

fn extract_unit_label(exchange: &Exchange, unit_ref: Option<u64>) -> String {
    let Some(unit_id) = unit_ref else {
        return "unspecified".to_owned();
    };
    let Some(record) = exchange.records().get(unit_id) else {
        return format!("#{unit_id}");
    };
    if let Some(si) = record.partial("SI_UNIT") {
        let prefix = si
            .parameters
            .first()
            .and_then(ValueExt::enumeration)
            .unwrap_or("");
        let name = si
            .parameters
            .get(1)
            .and_then(ValueExt::enumeration)
            .unwrap_or("");
        return match (prefix, name) {
            ("MILLI", "METRE") => "mm".to_owned(),
            ("", "METRE") => "m".to_owned(),
            (p, n) if !p.is_empty() && !n.is_empty() => format!("{p}_{n}").to_ascii_lowercase(),
            (_, n) if !n.is_empty() => n.to_ascii_lowercase(),
            _ => "unspecified".to_owned(),
        };
    }
    if let Some(text) = record_string(exchange, record, "CONVERSION_BASED_UNIT", 0) {
        return text;
    }
    format!("#{unit_id}")
}

fn extract_typed_value(exchange: &Exchange, record: &RawRecord) -> Option<TypedReportValue> {
    if let Some(mri) = record.partial("MEASURE_REPRESENTATION_ITEM") {
        let val = mri.parameters.get(1)?.typed_number()?;
        let unit = extract_unit_label(
            exchange,
            mri.parameters.get(2).and_then(ValueExt::reference),
        );
        return Some(TypedReportValue::Measure { value: val, unit });
    }
    if let Some(iri) = record.partial("INTEGER_REPRESENTATION_ITEM") {
        let val = iri.parameters.get(1)?.integer()?;
        return Some(TypedReportValue::Integer(val));
    }
    if record.partial("DESCRIPTIVE_REPRESENTATION_ITEM").is_some() {
        let text = record_string(exchange, record, "DESCRIPTIVE_REPRESENTATION_ITEM", 1)?;
        return Some(TypedReportValue::Text(text));
    }
    if let Some(val) = record
        .partial("VALUE_REPRESENTATION_ITEM")
        .and_then(|p| p.parameters.get(1))
    {
        if let Some(b) = LogicalJudgement::from_value(val) {
            return Some(TypedReportValue::Boolean(b == LogicalJudgement::True));
        }
        if let Some(i) = val.integer() {
            return Some(TypedReportValue::Integer(i));
        }
        if let Some(s) = match val {
            Value::String(bytes) => exchange.decode_string(bytes).ok(),
            _ => None,
        } {
            return Some(TypedReportValue::Text(s));
        }
    }
    None
}

/// Parse triangulated-face gap findings from an exchange, resolving inspected
/// item, criterion, offset-radius parameter (separate from Boolean judgement),
/// result type, judgement, edge set, and extreme locations independently.
pub(super) fn parse_gap_findings(exchange: &Exchange) -> Vec<GapFinding> {
    let mut params_by_criterion: BTreeMap<u64, TestParameter> = BTreeMap::new();
    for (id, record) in
        exchange.entities("TSDQ_POSITIVE_LENGTH_MEASURE_FOR_GAP_IN_TRIANGULATED_FACE")
    {
        let criterion = record_ref(
            record,
            "TSDQ_POSITIVE_LENGTH_MEASURE_FOR_GAP_IN_TRIANGULATED_FACE",
            0,
        )
        .or_else(|| {
            record_ref(
                record,
                "A3M_DATA_QUALITY_CRITERION_SPECIFIC_APPLIED_VALUE",
                0,
            )
        });
        let raw_val = record
            .partial("TSDQ_POSITIVE_LENGTH_MEASURE_FOR_GAP_IN_TRIANGULATED_FACE")
            .and_then(|p| p.parameters.get(1))
            .or_else(|| {
                record
                    .partial("A3M_DATA_QUALITY_CRITERION_SPECIFIC_APPLIED_VALUE")
                    .and_then(|p| p.parameters.get(1))
            });
        let value = raw_val.and_then(ValueExt::typed_number);
        let unit_ref = record
            .partial("MEASURE_REPRESENTATION_ITEM")
            .and_then(|p| p.parameters.get(2).and_then(ValueExt::reference));
        let unit = if unit_ref.is_some() {
            extract_unit_label(exchange, unit_ref)
        } else {
            "mm".to_owned()
        };
        if let (Some(criterion_id), Some(value)) = (criterion, value) {
            let name = record_string(exchange, record, "REPRESENTATION_ITEM", 0)
                .or_else(|| record_string(exchange, record, "MEASURE_REPRESENTATION_ITEM", 0))
                .unwrap_or_else(|| format!("offset_radius#{id}"));
            params_by_criterion.insert(criterion_id, TestParameter { name, value, unit });
        }
    }

    let mut locations_by_item: BTreeMap<u64, Vec<ExtremeLocation>> = BTreeMap::new();
    for (loc_id, record) in exchange.entities("TSDQ_LOCATION_OF_EXTREME_VALUE") {
        let face_id = record_ref(record, "TSDQ_LOCATION_OF_EXTREME_VALUE", 1).filter(|id| {
            exchange.records().get(*id).is_some_and(|r| {
                r.partial("TRIANGULATED_FACE").is_some()
                    || r.partial("FACE_SURFACE").is_some()
                    || r.partial("FACE").is_some()
            })
        });
        let declared_edges: BTreeSet<u64> =
            record_ref_list(record, "TSDQ_LOCATION_OF_EXTREME_VALUE", 2)
                .into_iter()
                .collect();
        let mut resolved_edges = BTreeSet::new();
        let mut unresolved_edges = BTreeSet::new();
        for edge_id in &declared_edges {
            if exchange
                .records()
                .get(*edge_id)
                .is_some_and(|r| r.partial("EDGE").is_some() || r.partial("EDGE_CURVE").is_some())
            {
                resolved_edges.insert(*edge_id);
            } else {
                unresolved_edges.insert(*edge_id);
            }
        }
        let owner = record_ref(record, "TSDQ_LOCATION_OF_EXTREME_VALUE", 0).unwrap_or(loc_id);
        locations_by_item
            .entry(owner)
            .or_default()
            .push(ExtremeLocation {
                location_id: loc_id,
                face_id,
                declared_edges,
                resolved_edges,
                unresolved_edges,
            });
    }

    let mut findings = Vec::new();
    for entity in [
        "A3M_DATA_QUALITY_INSPECTION_RESULT",
        "SHAPE_DATA_QUALITY_INSPECTION_RESULT",
    ] {
        for (result_id, record) in exchange.entities(entity) {
            let criterion_id = record_ref(record, entity, 1)
                .or_else(|| record_ref(record, "DATA_QUALITY_INSPECTION_RESULT", 1));
            let criterion_name = criterion_id.and_then(|cid| {
                exchange.records().get(cid).and_then(|c| {
                    record_string(exchange, c, "DATA_QUALITY_CRITERION", 0)
                        .or_else(|| record_string(exchange, c, "GAP_IN_TRIANGULATED_FACE", 0))
                        .or_else(|| record_string(exchange, c, "REPRESENTATION_ITEM", 0))
                })
            });
            let test_parameter =
                criterion_id.and_then(|cid| params_by_criterion.get(&cid).cloned());
            let judgement = record
                .partial(entity)
                .and_then(|p| p.parameters.get(2))
                .and_then(LogicalJudgement::from_value);
            let inspected_item = record_ref(record, entity, 3);
            let mut extreme_locations = locations_by_item.remove(&result_id).unwrap_or_default();
            for (_item_id, item_rec) in
                exchange.entities("A3M_INSTANCE_REPORT_ITEM_WITH_EXTREME_INSTANCES")
            {
                if record_ref(
                    item_rec,
                    "A3M_INSTANCE_REPORT_ITEM_WITH_EXTREME_INSTANCES",
                    0,
                ) == Some(result_id)
                {
                    for loc_ref in record_ref_list(
                        item_rec,
                        "A3M_INSTANCE_REPORT_ITEM_WITH_EXTREME_INSTANCES",
                        1,
                    ) {
                        if let Some(locs) = locations_by_item.remove(&loc_ref) {
                            extreme_locations.extend(locs);
                        }
                    }
                }
            }
            let mut edge_set = BTreeSet::new();
            for loc in &extreme_locations {
                edge_set.extend(loc.resolved_edges.iter().copied());
            }
            extreme_locations.sort_by_key(|loc| loc.location_id);
            findings.push(GapFinding {
                result_id,
                criterion_id,
                criterion_name,
                test_parameter,
                result_type: entity.to_owned(),
                judgement,
                inspected_item,
                edge_set,
                extreme_locations,
            });
        }
    }
    findings.sort_by_key(|f| f.result_id);
    findings
}

/// Compare a declared gap finding against a recovered gap finding independently
/// verifying inspected item, criterion, offset-radius parameter (never merged
/// with judgement), judgement, edge set, and extreme-location face binding.
#[cfg(test)]
pub(super) fn compare_gap_associations(
    declared: &GapFinding,
    recovered: &GapFinding,
) -> AssociationOutcome {
    let mut missing_edges = Vec::new();
    let mut affected_locations = Vec::new();
    for loc in &recovered.extreme_locations {
        if !loc.unresolved_edges.is_empty() {
            affected_locations.push(loc.location_id);
            missing_edges.extend(loc.unresolved_edges.iter().copied());
        }
    }
    if !missing_edges.is_empty() {
        missing_edges.sort_unstable();
        missing_edges.dedup();
        return AssociationOutcome::UnresolvedReference {
            missing_edges,
            locations: affected_locations,
        };
    }

    let mut reasons = Vec::new();
    if declared.inspected_item != recovered.inspected_item {
        reasons.push(format!(
            "inspected item changed from {:?} to {:?}",
            declared.inspected_item, recovered.inspected_item
        ));
    }
    if declared.criterion_name != recovered.criterion_name {
        reasons.push(format!(
            "criterion changed from {:?} to {:?}",
            declared.criterion_name, recovered.criterion_name
        ));
    }
    if declared.test_parameter != recovered.test_parameter {
        reasons.push(format!(
            "test parameter changed from {:?} to {:?}",
            declared.test_parameter, recovered.test_parameter
        ));
    }
    if declared.judgement != recovered.judgement {
        reasons.push(format!(
            "logical judgement changed from {:?} to {:?}",
            declared.judgement, recovered.judgement
        ));
    }
    if declared.edge_set != recovered.edge_set {
        reasons.push(format!(
            "edge set changed from {:?} to {:?}",
            declared.edge_set, recovered.edge_set
        ));
    }
    let declared_faces: BTreeSet<Option<u64>> = declared
        .extreme_locations
        .iter()
        .map(|l| l.face_id)
        .collect();
    let recovered_faces: BTreeSet<Option<u64>> = recovered
        .extreme_locations
        .iter()
        .map(|l| l.face_id)
        .collect();
    if declared_faces != recovered_faces {
        reasons.push(format!(
            "extreme location face association changed from {declared_faces:?} to {recovered_faces:?}"
        ));
    }
    if reasons.is_empty() {
        AssociationOutcome::Matched
    } else {
        AssociationOutcome::Mismatch { reasons }
    }
}

/// Audit missing-presentation findings against the current graphic links of
/// semantic size dimensions, retaining the author-supplied finding against its
/// original revision and exposing changed dependencies.
#[cfg(test)]
pub(super) fn audit_missing_presentations(
    semantic_sizes: &[(u64, String)],
    graphic_links: &BTreeSet<u64>,
    supplied: &[MissingPresentationFinding],
) -> MissingPresentationAudit {
    let mut local_recheck = Vec::new();
    let supplied_missing_ids: BTreeSet<u64> = supplied.iter().map(|f| f.size_id).collect();
    let mut changed_dependencies = Vec::new();
    for (size_id, size_name) in semantic_sizes {
        let currently_missing = !graphic_links.contains(size_id);
        let supplied_missing = supplied_missing_ids.contains(size_id);
        if currently_missing {
            local_recheck.push(MissingPresentationFinding {
                size_name: size_name.clone(),
                size_id: *size_id,
                provenance: FindingProvenance::LocalRecheck,
            });
        }
        if currently_missing != supplied_missing {
            changed_dependencies.push(DependencyChange {
                size_name: size_name.clone(),
                supplied_missing,
                currently_missing,
            });
        }
    }
    MissingPresentationAudit {
        retained_supplied: supplied.to_vec(),
        local_recheck,
        changed_dependencies,
    }
}

/// Inspect any AP242 E4 quality-report entities present in `exchange` and
/// report unresolved extreme-location edge references without dropping geometry.
pub(super) fn check_exchange(exchange: &Exchange, losses: &mut Vec<LossNote>) {
    let has_e4_quality = exchange.has_entity("A3M_DATA_QUALITY_INSPECTION_RESULT")
        || exchange.has_entity("SHAPE_DATA_QUALITY_INSPECTION_RESULT")
        || exchange.has_entity("DATA_QUALITY_INSPECTION_CRITERION_REPORT")
        || exchange.has_entity("DATA_QUALITY_INSPECTION_INSTANCE_REPORT")
        || exchange.has_entity("TSDQ_LOCATION_OF_EXTREME_VALUE");
    if !has_e4_quality {
        return;
    }
    let bundle = parse_quality_report_bundle(exchange);
    for finding in &bundle.gap_findings {
        if let Some(param) = &finding.test_parameter {
            if !param.value.is_finite() || param.value <= 0.0 {
                losses.push(StepLossCode::ValidationItemUnsupported.note(format!(
                    "quality inspection result #{} criterion {:?} ({:?}) has non-positive parameter {} {} ({})",
                    finding.result_id,
                    finding.criterion_id,
                    finding.criterion_name,
                    param.value,
                    param.unit,
                    finding.result_type,
                )));
            }
        }
        for loc in &finding.extreme_locations {
            if !loc.unresolved_edges.is_empty() {
                losses.push(StepLossCode::ValidationItemUnsupported.note(format!(
                    "quality inspection result #{} (item {:?}, judgement {:?}, edges {:?}) extreme location #{} (face {:?}, declared {:?}, resolved {:?}) references unresolved edge(s): {:?}",
                    finding.result_id,
                    finding.inspected_item,
                    finding.judgement,
                    finding.edge_set,
                    loc.location_id,
                    loc.face_id,
                    loc.declared_edges,
                    loc.resolved_edges,
                    loc.unresolved_edges,
                )));
            }
        }
    }
    for summary in &bundle.criterion_summaries {
        if summary.detail_mode == ReportDetailMode::SummaryOnly
            && summary.statistical_values.is_empty()
        {
            losses.push(StepLossCode::ValidationItemUnsupported.note(format!(
                "quality criterion summary '{}' carries no statistical values",
                summary.criterion_name,
            )));
        }
    }
    for entry in &bundle.instance_entries {
        if entry.ordered_values.is_empty() {
            losses.push(StepLossCode::ValidationItemUnsupported.note(format!(
                "quality instance report '{}' carries no typed values",
                entry.item_name,
            )));
        }
    }
}

/// Parse criterion and instance summaries (with or without detailed results)
/// from an exchange, preserving typed values, list order where defined, and
/// units.
pub(super) fn parse_quality_report_bundle(exchange: &Exchange) -> QualityReportBundle {
    let has_detailed_request = exchange.has_entity("A3M_DETAILED_REPORT_REQUEST")
        || exchange.has_entity("DETAILED_REPORT_REQUEST");
    let detail_mode = if has_detailed_request {
        ReportDetailMode::Detailed
    } else {
        ReportDetailMode::SummaryOnly
    };
    let mut criterion_summaries = Vec::new();
    for (_id, record) in exchange.entities("DATA_QUALITY_INSPECTION_CRITERION_REPORT") {
        let criterion_name = record_string(
            exchange,
            record,
            "DATA_QUALITY_INSPECTION_CRITERION_REPORT",
            0,
        )
        .or_else(|| record_string(exchange, record, "REPRESENTATION_ITEM", 0))
        .unwrap_or_default();
        let stat_refs = record_ref_list(record, "DATA_QUALITY_INSPECTION_CRITERION_REPORT", 1);
        let mut statistical_values = Vec::new();
        for stat_id in stat_refs {
            if let Some(stat_rec) = exchange.records().get(stat_id) {
                let key = record_string(exchange, stat_rec, "REPRESENTATION_ITEM", 0)
                    .or_else(|| record_string(exchange, stat_rec, "MEASURE_REPRESENTATION_ITEM", 0))
                    .or_else(|| record_string(exchange, stat_rec, "INTEGER_REPRESENTATION_ITEM", 0))
                    .or_else(|| record_string(exchange, stat_rec, "VALUE_REPRESENTATION_ITEM", 0))
                    .or_else(|| {
                        record_string(exchange, stat_rec, "DESCRIPTIVE_REPRESENTATION_ITEM", 0)
                    })
                    .unwrap_or_else(|| format!("#{stat_id}"));
                if let Some(val) = extract_typed_value(exchange, stat_rec) {
                    statistical_values.push((key, val));
                }
            }
        }
        criterion_summaries.push(CriterionSummary {
            criterion_name,
            detail_mode,
            statistical_values,
        });
    }
    let mut instance_entries = Vec::new();
    if detail_mode == ReportDetailMode::Detailed {
        for (_id, record) in exchange.entities("DATA_QUALITY_INSPECTION_INSTANCE_REPORT") {
            let item_name = record_string(
                exchange,
                record,
                "DATA_QUALITY_INSPECTION_INSTANCE_REPORT",
                0,
            )
            .or_else(|| record_string(exchange, record, "REPRESENTATION_ITEM", 0))
            .unwrap_or_default();
            let value_refs = record_ref_list(record, "DATA_QUALITY_INSPECTION_INSTANCE_REPORT", 1);
            let mut ordered_values = Vec::new();
            for val_id in value_refs {
                if let Some(val_rec) = exchange.records().get(val_id) {
                    if let Some(val) = extract_typed_value(exchange, val_rec) {
                        ordered_values.push(val);
                    }
                }
            }
            instance_entries.push(InstanceReportEntry {
                item_name,
                ordered_values,
            });
        }
    }
    let gap_findings = parse_gap_findings(exchange);
    QualityReportBundle {
        detail_mode,
        criterion_summaries,
        instance_entries,
        gap_findings,
    }
}

/// Export a [`QualityReportBundle`] to standalone Part 21 data lines for
/// round-trip invariance testing.
#[cfg(test)]
pub(super) fn export_quality_report_p21(bundle: &QualityReportBundle) -> String {
    fn push_raw(lines: &mut Vec<String>, next_id: &mut u64, rhs: &str) -> u64 {
        let id = *next_id;
        *next_id += 1;
        lines.push(format!("#{id}={rhs};"));
        id
    }
    fn emit_typed(
        lines: &mut Vec<String>,
        next_id: &mut u64,
        mm_unit: u64,
        key: &str,
        val: &TypedReportValue,
    ) -> u64 {
        match val {
            TypedReportValue::Boolean(b) => push_raw(
                lines,
                next_id,
                &format!(
                    "VALUE_REPRESENTATION_ITEM('{key}',BOOLEAN_VALUE({}))",
                    if *b { ".T." } else { ".F." }
                ),
            ),
            TypedReportValue::Integer(i) => push_raw(
                lines,
                next_id,
                &format!("INTEGER_REPRESENTATION_ITEM('{key}',{i})"),
            ),
            TypedReportValue::Measure { value, unit } => {
                let u = if unit == "mm" {
                    mm_unit
                } else {
                    push_raw(
                        lines,
                        next_id,
                        "(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.))",
                    )
                };
                push_raw(
                    lines,
                    next_id,
                    &format!("MEASURE_REPRESENTATION_ITEM('{key}',LENGTH_MEASURE({value:?}),#{u})"),
                )
            }
            TypedReportValue::Text(t) => push_raw(
                lines,
                next_id,
                &format!("DESCRIPTIVE_REPRESENTATION_ITEM('{key}','{t}')"),
            ),
        }
    }

    let mut next_id = 1_u64;
    let mut lines = Vec::new();
    let mm_unit = push_raw(
        &mut lines,
        &mut next_id,
        "(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))",
    );
    let req_entity = match bundle.detail_mode {
        ReportDetailMode::SummaryOnly => "SUMMARY_REPORT_REQUEST",
        ReportDetailMode::Detailed => "A3M_DETAILED_REPORT_REQUEST",
    };
    push_raw(
        &mut lines,
        &mut next_id,
        &format!("{req_entity}('quality report')"),
    );
    for summary in &bundle.criterion_summaries {
        let mut refs = Vec::new();
        for (key, val) in &summary.statistical_values {
            let r = emit_typed(&mut lines, &mut next_id, mm_unit, key, val);
            refs.push(format!("#{r}"));
        }
        push_raw(
            &mut lines,
            &mut next_id,
            &format!(
                "DATA_QUALITY_INSPECTION_CRITERION_REPORT('{}',({}))",
                summary.criterion_name,
                refs.join(",")
            ),
        );
    }
    if bundle.detail_mode == ReportDetailMode::Detailed {
        for entry in &bundle.instance_entries {
            let mut refs = Vec::new();
            for val in &entry.ordered_values {
                let r = emit_typed(&mut lines, &mut next_id, mm_unit, "v", val);
                refs.push(format!("#{r}"));
            }
            push_raw(
                &mut lines,
                &mut next_id,
                &format!(
                    "DATA_QUALITY_INSPECTION_INSTANCE_REPORT('{}',({}))",
                    entry.item_name,
                    refs.join(",")
                ),
            );
        }
    }
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('E4 quality control'),'2;1');\n\
         FILE_NAME('e4_quality.stp','2026-01-01T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 7 1 4 }}'));\n\
         ENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n",
        lines.join("\n")
    )
}
