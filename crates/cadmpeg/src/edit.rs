// SPDX-License-Identifier: Apache-2.0
//! The `edit` command: one transactional parameter or configuration edit.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::num::NonZeroI8;
use std::path::Path;

use anyhow::anyhow;
use cadmpeg_ir::codec::write::{EditSupport, MissingStateForm};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::{DependencyNode, EditError, Literal};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::DecodeOptions;
use cadmpeg_registry::{ForcedInput, GeometryFindings, InputCatalog};
use serde::Serialize;

use crate::application::artifact_store::{self, ReportDestination};
use crate::application::document::OwnedLoadReports;
use crate::application::refusal::{ApplicationError, ConversionRefusal, RefusalStage};
use crate::application::transcoder::{
    self, export_target, ConversionPolicy, DestinationPolicy, ExportTarget, LossyFloor,
    SourceRequest, StrictnessFlags, TargetSelection, Validation,
};
use crate::commands::reporting::listing::FullReport;
use crate::commands::reporting::{
    print_check_report, print_decode_report, print_dry_run, print_export_emission,
    write_command_report, CommandReportBody,
};
use crate::commands::{admit_report_destination, report_failure};

const WRITE_CODES: &[&str] = &[
    "export:edit.dropped",
    "export:evaluation.stale",
    "export:edit.unverified",
];

/// Arguments of one `edit` invocation.
pub(crate) struct EditCommand<'a> {
    /// Input path.
    pub(crate) path: &'a Path,
    /// `--to FORMAT[:DIALECT]`.
    pub(crate) to: Option<&'a str>,
    /// CAD output and report destinations.
    pub(crate) destinations: &'a crate::application::transcoder::ConversionDestinations,
    /// Plan the export and write no CAD file or decode sidecar.
    pub(crate) dry_run: bool,
    /// `--set PARAM=VALUE`, in order.
    pub(crate) sets: &'a [String],
    /// `--config CONFIG`.
    pub(crate) config: Option<&'a str>,
    /// `--scope SCOPE`.
    pub(crate) scope: Option<&'a str>,
    /// `--input-format`.
    pub(crate) forced: Option<ForcedInput>,
    /// Decode options. The demand is design depth.
    pub(crate) options: DecodeOptions,
    /// The work profile of the check.
    pub(crate) work: cadmpeg_measure::WorkProfile,
}

struct Edited {
    document: CadIr,
    report: serde_json::Value,
}

enum Request {
    Parameters(Vec<ParameterEdit>),
    Configuration {
        scope: ProductDefinitionId,
        configuration: ConfigurationId,
    },
}

struct ParameterEdit {
    id: ParameterId,
    literal: Literal,
}

struct AppliedParameter {
    id: ParameterId,
    old: Option<ParameterValue>,
    literal: Literal,
}

enum Applied {
    Parameters(Vec<AppliedParameter>),
    Configuration {
        scope: ProductDefinitionId,
        old: Option<ConfigurationId>,
        new: ConfigurationId,
    },
}

enum Hit<T> {
    One(T),
    None,
    Many {
        kind: &'static str,
        ids: Vec<String>,
    },
}

enum TokenMatch<'a, T> {
    Empty,
    One(&'a T),
    None,
    AmbiguousName(Vec<String>),
    AmbiguousSuffix(Vec<String>),
}

struct ScopeRow {
    id: ProductDefinitionId,
    source_name: Option<String>,
    label: Option<String>,
}

/// Edits parameters or the active configuration, then writes the target.
pub(crate) fn edit(
    inputs: &InputCatalog,
    command: &EditCommand<'_>,
) -> Result<(), ApplicationError> {
    let result = (|| {
        let destination = if command.dry_run {
            DestinationPolicy::DryRun {
                target_path: command
                    .destinations
                    .destination
                    .path()
                    .map(Path::to_path_buf),
            }
        } else {
            command.destinations.destination.clone()
        };
        admit_report_destination(
            command.destinations.report.as_ref(),
            matches!(destination, DestinationPolicy::Stdout { .. }),
        )?;
        if command.dry_run {
            eprintln!("dry-run: no CAD file or decode sidecar is written");
        }
        let policy = ConversionPolicy {
            strictness: StrictnessFlags {
                reject_errors: false,
                reject_empty: false,
                reject_lossy: None,
                lossy_floor: LossyFloor::Info,
                no_salvage: command.options.strictness.pinned,
            },
            missing_states: MissingStateForm::GeometryTrue,
            destination,
            write_codes: WRITE_CODES,
        };
        let selection = TargetSelection::resolve(command.to, policy.destination.path())?;
        let target = export_target(selection);
        if let Some(report_file) = command
            .destinations
            .report
            .as_ref()
            .and_then(ReportDestination::file)
        {
            report_file.check(command.path)?;
            if let DestinationPolicy::File(destination) = &policy.destination {
                artifact_store::check_distinct_output_paths(
                    &destination.path,
                    "CAD output",
                    &report_file.path,
                    "command report",
                )?;
            }
        }
        admit_persistence(&target, !command.sets.is_empty())?;
        let source = SourceRequest {
            path: command.path,
            forced: command.forced,
            options: command.options.clone(),
            work: command.work,
            geometry: GeometryFindings::Declared,
        };
        let mut opened = transcoder::open_conversion(inputs, &source, &target, &policy)?;
        let edited = {
            let result = (|| {
                let request = resolve(&opened.document.ir, command)?;
                edit_document(&opened.document.ir, &request)
            })();
            result.map_err(|error: ApplicationError| error.with_load(&opened.document))?
        };
        opened.document.ir = edited.document;
        opened.document.rendering = None;
        let edit_value = edited.report;
        let prepared = transcoder::prepare_opened(opened, inputs, &source, target, &policy)?;
        let planned = prepared.plan()?;
        if let DestinationPolicy::File(destination) = &policy.destination {
            artifact_store::check_plan_outputs(
                command.path,
                destination,
                command
                    .destinations
                    .report
                    .as_ref()
                    .and_then(ReportDestination::file),
                &planned.output_paths(),
            )?;
        }
        let reports = {
            let prepared = planned.prepared();
            let mut stderr = io::stderr();
            if let Some(report) = prepared.document.decode_report() {
                print_decode_report(
                    &mut stderr,
                    report,
                    FullReport::of(command.destinations.report.as_ref()),
                )?;
                writeln!(stderr)?;
            }
            match &prepared.validation {
                Validation::Complete(report) => {
                    print_check_report(
                        &mut stderr,
                        report,
                        FullReport::of(command.destinations.report.as_ref()),
                    )?;
                    let total = report.error_count();
                    if total > 0 {
                        writeln!(
                            stderr,
                            "check: {} of {total} error(s) in what the {} output writes",
                            planned.carried_errors(),
                            prepared.format().name()
                        )?;
                    }
                }
                Validation::Incomplete(reason) => {
                    writeln!(stderr, "check: did not run to its end: {reason}")?;
                }
            }
            command.destinations.report.as_ref().map(|destination| {
                (
                    destination,
                    OwnedLoadReports::from(prepared.document.load_reports()),
                    prepared.validation.report().cloned(),
                )
            })
        };
        if command.dry_run {
            let outputs = planned.output_paths();
            print_dry_run(
                &mut io::stderr(),
                planned.report(),
                &outputs,
                FullReport::of(command.destinations.report.as_ref()),
            )?;
            if let Some((destination, load, validation)) = reports {
                let planned_outputs = outputs
                    .iter()
                    .map(|output| output.display().to_string())
                    .collect::<Vec<_>>();
                write_command_report(
                    command.path,
                    Some(destination),
                    "edit",
                    CommandReportBody::Ok {
                        load: load.as_ref(),
                        check_report: validation.as_ref(),
                        export: Some(planned.report()),
                        dry_run: Some(true),
                        planned_outputs: Some(&planned_outputs),
                        edit: Some(&edit_value),
                    },
                )?;
            }
            return Ok(());
        }
        let emission = planned
            .write()
            .map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Export))?;
        print_export_emission(
            &mut io::stderr(),
            &emission,
            FullReport::of(command.destinations.report.as_ref()),
        )?;
        if let Some((destination, load, validation)) = reports {
            if let Err(error) = write_command_report(
                command.path,
                Some(destination),
                "edit",
                CommandReportBody::Ok {
                    load: load.as_ref(),
                    check_report: validation.as_ref(),
                    export: Some(&emission.report),
                    dry_run: None,
                    planned_outputs: None,
                    edit: Some(&edit_value),
                },
            ) {
                eprintln!(
                    "warning: CAD output was written, but the edit report could not be written: {error:#}"
                );
            }
        }
        Ok(())
    })();
    report_failure(
        result,
        command.path,
        command.destinations.report.as_ref(),
        "edit",
        false,
        command.dry_run,
    )
}

fn admit_persistence(target: &ExportTarget, parameters: bool) -> Result<(), ApplicationError> {
    match target.edit_support() {
        EditSupport::VerifiedHistory => Ok(()),
        EditSupport::EvaluatedOnly if !parameters => Ok(()),
        EditSupport::EvaluatedOnly => Err(ConversionRefusal::EditRequiresHistory {
            message: format!("{} writes evaluated geometry only", target.format().name()),
        }
        .into()),
        EditSupport::UnverifiedHistory => Err(ConversionRefusal::EditTargetUnverified {
            message: "target format is not yet verified for cache-free edit reopen".to_owned(),
        }
        .into()),
    }
}

fn resolve(document: &CadIr, command: &EditCommand<'_>) -> Result<Request, ApplicationError> {
    match (command.config, command.sets.is_empty()) {
        (Some(_), false) => Err(operational("--set and --config cannot be combined")),
        (None, true) => Err(operational(
            "edit requires --set PARAM=VALUE or --config CONFIG",
        )),
        (Some(config), true) => {
            let scope = select_scope(document, command.scope, config)?;
            let configuration = select_configuration(document, &scope, config)?;
            Ok(Request::Configuration {
                scope,
                configuration,
            })
        }
        (None, false) => Ok(Request::Parameters(resolve_parameters(
            document,
            command.sets,
        )?)),
    }
}

fn select_scope(
    document: &CadIr,
    requested: Option<&str>,
    config: &str,
) -> Result<ProductDefinitionId, ApplicationError> {
    let rows = scope_rows(document);
    if rows.is_empty() {
        return Err(operational("the document has no design scope for --config"));
    }
    if let Some(token) = requested {
        return resolve_scope_token(token, &rows);
    }
    if let [row] = rows.as_slice() {
        return Ok(row.id.clone());
    }
    match configuration_hit(document, None, config)? {
        Hit::One(id) => document
            .design
            .configurations
            .iter()
            .find(|configuration| configuration.id == id)
            .map(|configuration| configuration.scope.clone())
            .ok_or_else(|| operational("the matched configuration is not in the document")),
        Hit::None => Err(operational(format!(
            "--config {config:?} matches no configuration id, name, or id suffix and the \
             document has more than one design scope; pass --scope; configurations: {}",
            configuration_list(document, None)
        ))),
        Hit::Many { kind, ids } => Err(operational(format!(
            "--config {config:?} matches more than one configuration {kind}; pass --scope: {}",
            ids.join(", ")
        ))),
    }
}

fn resolve_scope_token(
    token: &str,
    rows: &[ScopeRow],
) -> Result<ProductDefinitionId, ApplicationError> {
    match token_match(
        token,
        rows,
        |row| row.id.as_str(),
        |row| row.source_name.as_deref() == Some(token) || row.label.as_deref() == Some(token),
    ) {
        TokenMatch::Empty => Err(operational(format!("--scope {token:?} is empty"))),
        TokenMatch::One(row) => Ok(row.id.clone()),
        TokenMatch::None => Err(operational(format!(
            "--scope {token:?} matches no product definition id, source name, label, or id \
             suffix; scopes: {}",
            scope_list(rows)
        ))),
        TokenMatch::AmbiguousName(ids) => Err(operational(format!(
            "--scope {token:?} matches more than one product definition source name or label: {}",
            ids.join(", ")
        ))),
        TokenMatch::AmbiguousSuffix(ids) => Err(operational(format!(
            "--scope {token:?} matches more than one product definition id suffix: {}",
            ids.join(", ")
        ))),
    }
}

fn select_configuration(
    document: &CadIr,
    scope: &ProductDefinitionId,
    token: &str,
) -> Result<ConfigurationId, ApplicationError> {
    match configuration_hit(document, Some(scope), token)? {
        Hit::One(id) => Ok(id),
        Hit::None => Err(operational(format!(
            "--config {token:?} matches no configuration id, name, or id suffix; \
             configurations: {}",
            configuration_list(document, Some(scope))
        ))),
        Hit::Many { kind, ids } => Err(operational(format!(
            "--config {token:?} matches more than one configuration {kind}: {}",
            ids.join(", ")
        ))),
    }
}

fn configuration_hit(
    document: &CadIr,
    scope: Option<&ProductDefinitionId>,
    token: &str,
) -> Result<Hit<ConfigurationId>, ApplicationError> {
    let rows: Vec<_> = document
        .design
        .configurations
        .iter()
        .filter(|configuration| scope.is_none_or(|scope| &configuration.scope == scope))
        .collect();
    Ok(
        match token_match(
            token,
            &rows,
            |configuration| configuration.id.as_str(),
            |configuration| {
                configuration
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == token)
            },
        ) {
            TokenMatch::Empty => {
                return Err(operational(format!("--config {token:?} is empty")));
            }
            TokenMatch::One(configuration) => Hit::One(configuration.id.clone()),
            TokenMatch::None => Hit::None,
            TokenMatch::AmbiguousName(ids) => Hit::Many { kind: "name", ids },
            TokenMatch::AmbiguousSuffix(ids) => Hit::Many {
                kind: "id suffix",
                ids,
            },
        },
    )
}

fn resolve_parameters(
    document: &CadIr,
    sets: &[String],
) -> Result<Vec<ParameterEdit>, ApplicationError> {
    let mut edits = Vec::with_capacity(sets.len());
    let mut seen = BTreeSet::new();
    for token in sets {
        let (parameter, value) = split_set(token)?;
        let id = resolve_parameter(document, parameter)?;
        if !seen.insert(id.clone()) {
            return Err(operational(format!(
                "duplicate --set target {}",
                id.as_str()
            )));
        }
        edits.push(ParameterEdit {
            id,
            literal: parse_literal(value)?,
        });
    }
    Ok(edits)
}

fn resolve_parameter(document: &CadIr, token: &str) -> Result<ParameterId, ApplicationError> {
    match token_match(
        token,
        &document.design.parameters,
        |parameter| parameter.id.as_str(),
        |parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == token)
        },
    ) {
        TokenMatch::Empty => Err(operational(format!("--set parameter {token:?} is empty"))),
        TokenMatch::One(parameter) => Ok(parameter.id.clone()),
        TokenMatch::None => Err(operational(format!(
            "--set parameter {token:?} matches no parameter id, name, or id suffix; \
             parameters: {}",
            parameter_list(document)
        ))),
        TokenMatch::AmbiguousName(ids) => Err(operational(format!(
            "--set parameter {token:?} matches more than one parameter name: {}",
            ids.join(", ")
        ))),
        TokenMatch::AmbiguousSuffix(ids) => Err(operational(format!(
            "--set parameter {token:?} matches more than one parameter id suffix: {}; pass a \
             longer suffix or the full id",
            ids.join(", ")
        ))),
    }
}

fn split_set(token: &str) -> Result<(&str, &str), ApplicationError> {
    let Some((parameter, value)) = token.split_once('=') else {
        return Err(operational(format!(
            "--set {token:?} has no '='; pass PARAM=VALUE"
        )));
    };
    if parameter.is_empty() || value.is_empty() {
        return Err(operational(format!(
            "--set {token:?} has an empty parameter or value"
        )));
    }
    Ok((parameter, value))
}

fn parse_literal(value: &str) -> Result<Literal, ApplicationError> {
    let text = value.trim();
    if text.is_empty() {
        return Err(operational(format!("--set value {value:?} is empty")));
    }
    match text {
        "true" => return Ok(Literal::Boolean(true)),
        "false" => return Ok(Literal::Boolean(false)),
        _ => {}
    }
    if text.starts_with('"') {
        let text_value: String = serde_json::from_str(text).map_err(|error| {
            operational(format!(
                "--set value {value:?} is not a JSON string: {error}"
            ))
        })?;
        return Ok(Literal::Text(text_value));
    }
    parse_number(text)
}

fn parse_number(text: &str) -> Result<Literal, ApplicationError> {
    let bytes = text.as_bytes();
    let mut index = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        index = 1;
    }
    let mut digits = false;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        digits = true;
        index += 1;
    }
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            digits = true;
            index += 1;
        }
    }
    if !digits {
        return Err(number_syntax(text));
    }
    if index < bytes.len() && matches!(bytes[index], b'e' | b'E') {
        index += 1;
        if index < bytes.len() && matches!(bytes[index], b'+' | b'-') {
            index += 1;
        }
        let exponent = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == exponent {
            return Err(number_syntax(text));
        }
    }
    let number = &text[..index];
    let rest = text[index..].trim();
    let parsed: f64 = number.parse().map_err(|_| number_syntax(text))?;
    let Some(value) = FiniteReal::new(parsed) else {
        return Err(operational(format!(
            "--set value {text:?} is not a finite number"
        )));
    };
    let unit = if rest.is_empty() {
        Unit::default()
    } else {
        let Some(symbol) = UnitSymbol::ALL
            .iter()
            .copied()
            .find(|symbol| symbol.name() == rest)
        else {
            return Err(operational(format!(
                "--set value {text:?} has an unknown unit {rest:?}"
            )));
        };
        let Some(power) = NonZeroI8::new(1) else {
            return Err(operational("--set cannot state a unit power of 1"));
        };
        Unit(vec![UnitFactor { symbol, power }])
    };
    Ok(Literal::Number { value, unit })
}

fn edit_document(original: &CadIr, request: &Request) -> Result<Edited, ApplicationError> {
    let use_active = matches!(request, Request::Configuration { .. });
    let before_caches =
        parameter_caches(original, use_active, true).map_err(|error| rejected(&error))?;
    let before_currents = current_statuses(original);
    let before_evaluations = evaluation_statuses(original);
    let mut document = original.clone();
    let applied =
        apply(&mut document, request, &before_caches).map_err(|error| rejected(&error))?;
    let report = impact_report(
        original,
        &document,
        request,
        &before_caches,
        &before_currents,
        &before_evaluations,
        &applied,
    )?;
    Ok(Edited { document, report })
}

fn apply(
    document: &mut CadIr,
    request: &Request,
    before: &BTreeMap<String, Option<ParameterValue>>,
) -> Result<Applied, EditError> {
    match request {
        Request::Parameters(edits) => {
            let applied = edits
                .iter()
                .map(|edit| AppliedParameter {
                    id: edit.id.clone(),
                    old: before.get(edit.id.as_str()).cloned().unwrap_or_default(),
                    literal: edit.literal.clone(),
                })
                .collect();
            let mut editor = document.edit(&Strictness::default())?;
            for edit in edits {
                editor.set_dimension(&edit.id, edit.literal.clone())?;
            }
            Ok(Applied::Parameters(applied))
        }
        Request::Configuration {
            scope,
            configuration,
        } => {
            let old = document
                .design
                .scopes
                .iter()
                .find(|candidate| candidate.definition == *scope)
                .and_then(|candidate| candidate.active_configuration.clone());
            document
                .edit(&Strictness::default())?
                .set_active_configuration(scope, configuration)?;
            Ok(Applied::Configuration {
                scope: scope.clone(),
                old,
                new: configuration.clone(),
            })
        }
    }
}

fn impact_report(
    before: &CadIr,
    document: &CadIr,
    request: &Request,
    before_caches: &BTreeMap<String, Option<ParameterValue>>,
    before_currents: &BTreeMap<(ProductDefinitionId, Position), EvaluationStatus>,
    before_evaluations: &BTreeMap<EvaluationId, EvaluationStatus>,
    applied: &Applied,
) -> Result<serde_json::Value, ApplicationError> {
    let applied_edits = applied_json(applied)?;
    let use_active = matches!(request, Request::Configuration { .. });
    let after_caches =
        parameter_caches(document, use_active, false).map_err(|error| rejected(&error))?;
    let mut recomputed = Vec::new();
    let mut recomputed_ids = Vec::new();
    for (id, new_value) in &after_caches {
        let old_value = before_caches.get(id).cloned().unwrap_or_default();
        if old_value == *new_value {
            continue;
        }
        if let Some(parameter) = document
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == id)
        {
            recomputed_ids.push(parameter.id.clone());
        }
        recomputed.push(cadmpeg_core::json!({
            "parameter": id,
            "old_value": json_of(&old_value)?,
            "new_value": json_of(new_value)?,
        }));
    }
    let affected_features = affected_features(before, document, request, applied, &recomputed_ids)?;
    let invalidated_states = invalidated_json(
        before_currents,
        &current_statuses(document),
        before_evaluations,
        &evaluation_statuses(document),
    )?;
    Ok(cadmpeg_core::json!({
        "applied_edits": applied_edits,
        "recomputed_parameters": recomputed,
        "affected_features": affected_features,
        "invalidated_states": invalidated_states,
    }))
}

fn affected_features(
    before: &CadIr,
    document: &CadIr,
    request: &Request,
    applied: &Applied,
    recomputed: &[ParameterId],
) -> Result<Vec<String>, ApplicationError> {
    let seeds = match request {
        Request::Parameters(edits) => edits
            .iter()
            .map(|edit| DependencyNode::Parameter(edit.id.clone()))
            .collect::<Vec<_>>(),
        Request::Configuration { .. } => recomputed
            .iter()
            .cloned()
            .map(DependencyNode::Parameter)
            .collect(),
    };
    let impact = document
        .design_dependencies()
        .map_err(|error| rejected(&error))?
        .dependents(seeds);
    let mut features: BTreeSet<String> = impact
        .features
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    if let (
        Request::Configuration {
            scope,
            configuration,
        },
        Applied::Configuration { old, .. },
    ) = (request, applied)
    {
        let after_states = document
            .configured_feature_states(scope, configuration)
            .map_err(|error| rejected(&error))?;
        let before_states = match old {
            Some(old) => match before.configured_feature_states(scope, old) {
                Ok(states) => Some(states),
                Err(EditError::Unstated { .. }) => None,
                Err(error) => return Err(rejected(&error)),
            },
            None => None,
        };
        if let Some(before_states) = before_states {
            let ids = before_states
                .keys()
                .chain(after_states.keys())
                .cloned()
                .collect::<BTreeSet<FeatureId>>();
            for id in ids {
                if before_states.get(&id) != after_states.get(&id) {
                    features.insert(id.as_str().to_owned());
                }
            }
        } else {
            let base_features: BTreeMap<&FeatureId, &Feature> = before
                .design
                .features
                .iter()
                .map(|feature| (&feature.id, feature))
                .collect();
            for (id, after_state) in &after_states {
                let before_suppressed = match base_features.get(id) {
                    Some(feature) => base_feature_suppressed(before, feature)
                        .map_err(|error| rejected(&error))?,
                    None => false,
                };
                if before_suppressed != after_state.suppressed || after_state.definition.is_some() {
                    features.insert(id.as_str().to_owned());
                }
            }
        }
    }
    Ok(features.into_iter().collect())
}

fn applied_json(applied: &Applied) -> Result<Vec<serde_json::Value>, ApplicationError> {
    match applied {
        Applied::Parameters(edits) => edits
            .iter()
            .map(|edit| {
                Ok(cadmpeg_core::json!({
                    "parameter": edit.id.as_str(),
                    "old_value": json_of(&edit.old)?,
                    "new_value": literal_json(&edit.literal)?,
                }))
            })
            .collect(),
        Applied::Configuration { scope, old, new } => Ok(vec![cadmpeg_core::json!({
            "scope": scope.as_str(),
            "old_configuration": old.as_ref().map(ConfigurationId::as_str),
            "new_configuration": new.as_str(),
        })]),
    }
}

fn literal_json(literal: &Literal) -> Result<serde_json::Value, ApplicationError> {
    match literal {
        Literal::Boolean(value) => Ok(cadmpeg_core::json!({"kind": "boolean", "value": value})),
        Literal::Text(value) => Ok(cadmpeg_core::json!({"kind": "text", "value": value})),
        Literal::Number { value, unit } => Ok(cadmpeg_core::json!({
            "kind": "number",
            "value": value.get(),
            "unit": json_of(unit)?,
        })),
        _ => Err(operational("the literal has no report form")),
    }
}

fn invalidated_json(
    before_currents: &BTreeMap<(ProductDefinitionId, Position), EvaluationStatus>,
    after_currents: &BTreeMap<(ProductDefinitionId, Position), EvaluationStatus>,
    before_evaluations: &BTreeMap<EvaluationId, EvaluationStatus>,
    after_evaluations: &BTreeMap<EvaluationId, EvaluationStatus>,
) -> Result<Vec<serde_json::Value>, ApplicationError> {
    let mut states = Vec::new();
    for ((scope, position), old_status) in before_currents {
        let Some(new_status) = after_currents.get(&(scope.clone(), position.clone())) else {
            continue;
        };
        if new_status == old_status || *new_status == EvaluationStatus::Current {
            continue;
        }
        states.push(cadmpeg_core::json!({
            "kind": "current",
            "scope": scope.as_str(),
            "position": json_of(position)?,
            "old_status": json_of(old_status)?,
            "new_status": json_of(new_status)?,
        }));
    }
    for (id, old_status) in before_evaluations {
        let Some(new_status) = after_evaluations.get(id) else {
            continue;
        };
        if new_status == old_status || *new_status == EvaluationStatus::Current {
            continue;
        }
        states.push(cadmpeg_core::json!({
            "kind": "evaluation",
            "evaluation": id.as_str(),
            "old_status": json_of(old_status)?,
            "new_status": json_of(new_status)?,
        }));
    }
    Ok(states)
}

fn base_feature_suppressed(document: &CadIr, feature: &Feature) -> Result<bool, EditError> {
    match &feature.suppressed {
        None => Ok(false),
        Some(Dimension::Literal(value)) => Ok(*value),
        Some(Dimension::Parameter(parameter) | Dimension::Negated(parameter)) => {
            let negated = matches!(feature.suppressed, Some(Dimension::Negated(_)));
            let cache = document.parameter_cache(parameter, None)?;
            Ok(matches!(
                cache,
                Some(ParameterValue::Boolean(value)) if *value != negated
            ))
        }
    }
}

fn parameter_caches(
    document: &CadIr,
    use_active_configuration: bool,
    allow_unstated_active: bool,
) -> Result<BTreeMap<String, Option<ParameterValue>>, EditError> {
    let mut caches = BTreeMap::new();
    for parameter in &document.design.parameters {
        let active = if use_active_configuration {
            document
                .design
                .scopes
                .iter()
                .find(|scope| scope.definition == parameter.scope)
                .and_then(|scope| scope.active_configuration.as_ref())
        } else {
            None
        };
        let value = match document.parameter_cache(&parameter.id, active) {
            Ok(value) => value.cloned(),
            Err(EditError::Unstated { .. }) if allow_unstated_active => None,
            Err(error) => return Err(error),
        };
        caches.insert(parameter.id.as_str().to_owned(), value);
    }
    Ok(caches)
}

fn current_statuses(
    document: &CadIr,
) -> BTreeMap<(ProductDefinitionId, Position), EvaluationStatus> {
    document
        .design
        .scopes
        .iter()
        .flat_map(|scope| {
            scope
                .current
                .iter()
                .map(|state| ((scope.definition.clone(), state.at.clone()), state.status))
        })
        .collect()
}

fn evaluation_statuses(document: &CadIr) -> BTreeMap<EvaluationId, EvaluationStatus> {
    document
        .design
        .evaluations
        .iter()
        .map(|evaluation| (evaluation.id.clone(), evaluation.status))
        .collect()
}

fn scope_rows(document: &CadIr) -> Vec<ScopeRow> {
    document
        .design
        .scopes
        .iter()
        .map(|scope| {
            let definition = document
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.id == scope.definition);
            ScopeRow {
                id: scope.definition.clone(),
                source_name: definition.and_then(|definition| definition.source_name.clone()),
                label: definition.and_then(|definition| definition.label.clone()),
            }
        })
        .collect()
}

fn parameter_list(document: &CadIr) -> String {
    if document.design.parameters.is_empty() {
        return "the document has no parameters".to_owned();
    }
    document
        .design
        .parameters
        .iter()
        .map(|parameter| match &parameter.name {
            Some(name) => format!("{} ({})", parameter.id.as_str(), name.as_str()),
            None => parameter.id.as_str().to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn configuration_list(document: &CadIr, scope: Option<&ProductDefinitionId>) -> String {
    let rows = document
        .design
        .configurations
        .iter()
        .filter(|configuration| scope.is_none_or(|scope| &configuration.scope == scope))
        .map(|configuration| match &configuration.name {
            Some(name) => format!("{} ({})", configuration.id.as_str(), name.as_str()),
            None => configuration.id.as_str().to_owned(),
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        "the document has no configurations".to_owned()
    } else {
        rows.join(", ")
    }
}

fn scope_list(rows: &[ScopeRow]) -> String {
    rows.iter()
        .map(
            |row| match (row.source_name.as_deref(), row.label.as_deref()) {
                (Some(source), Some(label)) if source != label => {
                    format!("{} ({source}, {label})", row.id.as_str())
                }
                (Some(name), _) | (_, Some(name)) => format!("{} ({name})", row.id.as_str()),
                (None, None) => row.id.as_str().to_owned(),
            },
        )
        .collect::<Vec<_>>()
        .join(", ")
}

fn sorted_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut ids = ids.map(ToOwned::to_owned).collect::<Vec<_>>();
    ids.sort();
    ids
}

fn token_match<'a, T>(
    token: &str,
    rows: &'a [T],
    id_of: impl Fn(&T) -> &str,
    name_matches: impl Fn(&T) -> bool,
) -> TokenMatch<'a, T> {
    if token.is_empty() {
        return TokenMatch::Empty;
    }
    if let Some(row) = rows.iter().find(|row| id_of(row) == token) {
        return TokenMatch::One(row);
    }
    let named: Vec<&T> = rows.iter().filter(|row| name_matches(row)).collect();
    match named.as_slice() {
        [row] => return TokenMatch::One(row),
        [] => {}
        many => {
            return TokenMatch::AmbiguousName(sorted_ids(many.iter().map(|row| id_of(row))));
        }
    }
    let suffix: Vec<&T> = rows
        .iter()
        .filter(|row| id_of(row).ends_with(token))
        .collect();
    match suffix.as_slice() {
        [row] => TokenMatch::One(row),
        [] => TokenMatch::None,
        many => TokenMatch::AmbiguousSuffix(sorted_ids(many.iter().map(|row| id_of(row)))),
    }
}

fn json_of(value: &impl Serialize) -> Result<serde_json::Value, ApplicationError> {
    cadmpeg_core::serde_erase::json::to_value(value).map_err(|error| anyhow!(error).into())
}

fn rejected(error: &EditError) -> ApplicationError {
    ConversionRefusal::EditRejected {
        message: error.to_string(),
    }
    .into()
}

fn operational(message: impl Into<String>) -> ApplicationError {
    anyhow::Error::msg(message.into()).into()
}

fn number_syntax(text: &str) -> ApplicationError {
    operational(format!(
        "--set value {text:?} is not a number with an optional unit"
    ))
}
