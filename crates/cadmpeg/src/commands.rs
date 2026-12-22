// SPDX-License-Identifier: Apache-2.0
//! Command execution, artifact writing, and human-readable reports.

pub(crate) mod reporting;

use reporting::{
    command_report_json, fidelity_diff, fidelity_differs, listing::FullReport, print_check_report,
    print_decode_report, print_dry_run, print_export_emission, print_fidelity_summary,
    print_id_delta, print_source_diff, write_command_report, write_json_report, CommandReportBody,
    Outputs, Payload, WrittenOutput,
};

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use anyhow::{anyhow, Context};
use cadmpeg_core::decode::{DecodeDemand, InspectOptions};
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use cadmpeg_registry::{
    build_encoder, resolve_and_inspect_with, ForcedInput, Format, InputCatalog, InspectError,
    Inspected,
};

use crate::application::artifact_store::{self, PayloadSpool, ReportDestination};
use crate::application::refusal::{ApplicationError, ConversionRefusal, RefusalStage};
use crate::application::transcoder::{
    self, emit_cadir_stdout, emit_export_plan, export_target, ConversionPolicy, DestinationPolicy,
    SourceRequest, StrictnessFlags, TargetSelection, Validation,
};
use crate::application::validators::validate_loaded;
use crate::design_diff::{combine_verdicts, verdict_name, DesignDiff, DesignReport};
use crate::edit::EditRequest;
use crate::loader;
use crate::measure::geometry_diff::{GeometryArgs, GeometryBody, GeometryDiff};
use crate::measure::require_design;
use crate::DecodeArgs;
use cadmpeg_measure::compare::Verdict;
use cadmpeg_registry::GeometryFindings;

type CommandResult<T> = std::result::Result<T, ApplicationError>;

/// CLI-facing conversion arguments assembled from argv.
pub(crate) struct ConversionArgs {
    /// The flags that set the decode's and the write's strictness.
    pub(crate) strictness: StrictnessFlags,
    /// The form of features whose states the target needs and the document
    /// lacks.
    pub(crate) missing_states: cadmpeg_ir::codec::write::MissingStateForm,
    /// Decode at full depth whatever depth the output format needs.
    pub(crate) full_decode: bool,
    /// Add the measurement findings that are warnings or information to the
    /// check, as `check` does.
    pub(crate) geometry_findings: bool,
    /// CAD output destination and its overwrite policy.
    pub(crate) destination: DestinationPolicy,
    /// Optional JSON command report destination.
    pub(crate) report: Option<ReportDestination>,
    /// Explicit input format selected by the user.
    pub(crate) forced_input: Option<ForcedInput>,
    /// Run every admission and the plan, and write no CAD file, temporary
    /// file, or decode sidecar.
    pub(crate) dry_run: bool,
}

/// A refusal of the command report's own destination. The command writes no
/// report for it.
#[derive(Debug)]
struct ReportDestinationRefused(String);

impl std::fmt::Display for ReportDestinationRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReportDestinationRefused {}

pub(crate) fn report_destination_refused(error: &anyhow::Error) -> ApplicationError {
    anyhow::Error::new(ReportDestinationRefused(format!("{error:#}"))).into()
}

/// Attempt to persist a semantic refusal without replacing it with a report
/// I/O failure. The original refusal controls the process exit status; report
/// persistence failure remains visible on stderr.
fn write_refusal<P: reporting::ReportBody>(
    input: &Path,
    output: Option<&ReportDestination>,
    command: &'static str,
    payload: &Payload<'_, P>,
    json: bool,
) {
    if let Err(error) = reporting::write_payload_report(input, output, command, payload) {
        eprintln!("warning: could not write {command} refusal report: {error:#}; preserving the original refusal");
    }
    if json {
        match reporting::payload_report_json(command, payload) {
            Ok(report) => println!("{report}"),
            Err(error) => eprintln!("warning: could not serialize {command} refusal report: {error:#}; preserving the original refusal"),
        }
    }
}

/// Report any refusal or operational failure returned by a command,
/// including early admission and resource failures, except a refusal of the
/// report's own destination. Report I/O cannot replace the original exit
/// status.
///
/// `dry_run` records `"dry_run": true` on a failed `--dry-run`.
pub(crate) fn report_failure<T>(
    result: CommandResult<T>,
    input: &Path,
    output: Option<&ReportDestination>,
    command: &'static str,
    json: bool,
    dry_run: bool,
) -> CommandResult<T> {
    result.inspect_err(|error| {
        let Some(refusal) = error.refusal() else {
            if let ApplicationError::Operational(operational) = error {
                if operational
                    .downcast_ref::<ReportDestinationRefused>()
                    .is_none()
                {
                    let message = format!("{operational:#}");
                    write_refusal(
                        input,
                        output,
                        command,
                        &CommandReportBody::Failed(&message, dry_run).payload(),
                        json,
                    );
                }
            }
            return;
        };
        let reports = refusal.evidence().reports;
        if command == "convert" || command == "edit" {
            let mut stderr = io::stderr();
            let diagnostics = (|| -> io::Result<()> {
                if let Some(report) = reports.decode {
                    print_decode_report(&mut stderr, report, FullReport::of(output))?;
                    writeln!(stderr)?;
                }
                if let Some(report) = reports.check {
                    print_check_report(&mut stderr, report, FullReport::of(output))?;
                }
                Ok(())
            })();
            if let Err(error) = diagnostics {
                eprintln!("warning: could not write command diagnostics: {error}");
            }
        } else if command == "check" && !json {
            if let Some(report) = reports.check {
                if let Err(error) =
                    print_check_report(&mut io::stdout(), report, FullReport::of(output))
                {
                    eprintln!("warning: could not write check diagnostics: {error}");
                }
            }
        }
        write_refusal(
            input,
            output,
            command,
            &CommandReportBody::Refused(refusal, error.load_reports(), dry_run).payload(),
            json,
        );
    })
}

/// One input to a structural diff and its optional format override.
#[derive(Clone, Copy)]
pub(crate) struct DiffInput<'a> {
    /// Model path to load.
    pub(crate) path: &'a Path,
    /// Explicit reader selection for this input.
    pub(crate) forced: Option<ForcedInput>,
}

/// How the codec that read the inspected input was chosen.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum InputSelection {
    /// The caller forced the codec, so no detection ran.
    Forced,
    /// Content detection named the codec at this confidence.
    Detected {
        confidence: cadmpeg_ir::codec::Confidence,
    },
}

impl From<cadmpeg_registry::Selection> for InputSelection {
    fn from(selection: cadmpeg_registry::Selection) -> Self {
        match selection {
            cadmpeg_registry::Selection::Forced => Self::Forced,
            cadmpeg_registry::Selection::Detected { confidence } => Self::Detected { confidence },
        }
    }
}

impl InputSelection {
    /// Renders the selection the way the plain-text report states it.
    fn label(self) -> String {
        match self {
            Self::Forced => " (forced)".to_string(),
            Self::Detected { confidence } => format!(" (detected {confidence})"),
        }
    }
}

/// `inspect` payload. `summary` is `null` on a refusal, where no container
/// summary was produced.
#[derive(Serialize)]
struct InspectPayload<'a> {
    selection: InputSelection,
    summary: Option<&'a cadmpeg_ir::ContainerSummary>,
}

struct DiffReportPayload<'a> {
    diff: &'a cadmpeg_ir::IrDiff,
    source_fidelity: &'a reporting::FidelitySummary,
    geometry: Option<GeometryBody<'a>>,
    design: Option<&'a DesignReport>,
    verdict: Option<Verdict>,
    inputs: [crate::application::document::LoadReports<'a>; 2],
}

impl DiffReportPayload<'_> {
    /// Whether the inputs differ: a comparison disagrees, or, with no
    /// comparison, the documents or their source fidelity differ. An
    /// inconclusive comparison does not make the inputs different.
    fn different(&self) -> bool {
        match self.verdict {
            Some(verdict) => verdict == Verdict::Disagree,
            None => !self.diff.is_empty() || fidelity_differs(self.source_fidelity),
        }
    }

    /// The verdict: the comparison's, or, with no comparison, `agree`
    /// where the inputs do not differ and `disagree` where they do.
    fn verdict(&self) -> Verdict {
        self.verdict.unwrap_or(if self.different() {
            Verdict::Disagree
        } else {
            Verdict::Agree
        })
    }
}

impl Serialize for DiffReportPayload<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut fields = 5;
        if self.geometry.is_some() {
            fields += 1;
        }
        if self.design.is_some() {
            fields += 1;
        }
        let mut state = serializer.serialize_struct("DiffReportPayload", fields)?;
        state.serialize_field("different", &self.different())?;
        state.serialize_field("verdict", &self.verdict())?;
        state.serialize_field("diff", self.diff)?;
        state.serialize_field("source_fidelity", self.source_fidelity)?;
        state.serialize_field("inputs", &self.inputs)?;
        if let Some(geometry) = &self.geometry {
            state.serialize_field("geometry", geometry)?;
        }
        if let Some(design) = self.design {
            state.serialize_field("design", design)?;
        }
        state.end()
    }
}

/// How `diff` prints its result.
#[derive(Clone, Copy)]
pub(crate) struct DiffOutput {
    /// Write the JSON report to standard output.
    pub(crate) json: bool,
    /// Compare the measured geometry of both models.
    pub(crate) geometry: Option<GeometryArgs>,
    /// Compare resolved parameters and features without entity IDs.
    pub(crate) design: bool,
}

/// Inspect a native container and print its entries.
pub(crate) fn inspect(
    inputs: &InputCatalog,
    path: &Path,
    forced: Option<&'static cadmpeg_registry::NativeDescriptor>,
    json: bool,
    report_path: Option<&ReportDestination>,
    limits: cadmpeg_core::decode::ResourceLimits,
) -> CommandResult<()> {
    let mut refusal_selection = None;
    let result: CommandResult<()> = (|| {
        admit_report_destination(report_path, Some(REPORT_ON_STDOUT_ADVICE))?;
        let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let Inspected {
            selection, summary, ..
        } = match resolve_and_inspect_with(
            inputs,
            &mut file,
            forced.map(ForcedInput::Codec),
            &InspectOptions { limits },
        ) {
            Ok(inspected) => inspected,
            Err(InspectError::Io(error)) => {
                return Err(inspect_io_error(path, limits.max_input_bytes, error).into());
            }
            Err(InspectError::Detection(error)) => return Err(error.into()),
            Err(InspectError::Unresolved(cadmpeg_registry::ResolveSourceError::Codec(error))) => {
                return Err(error.into())
            }
            Err(InspectError::Unresolved(error)) => {
                return Err(loader::detection_failure(&error).into());
            }
            Err(InspectError::Cadir | InspectError::Unrecognized) => {
                return Err(inspect_unrecognized(inputs, path).into());
            }
            Err(InspectError::Codec {
                format,
                selection: selected,
                error,
            }) => {
                refusal_selection = Some(selected.into());
                return Err(ApplicationError::from_codec_failure(
                    path,
                    format,
                    "inspecting",
                    error,
                ));
            }
            Err(error) => return Err(anyhow::Error::new(error).into()),
        };
        let selection = InputSelection::from(selection);
        let payload = InspectPayload {
            selection,
            summary: Some(&summary),
        };
        write_json_report(path, report_path, "inspect", &payload)?;
        if json {
            println!("{}", command_report_json("inspect", &payload)?);
            return Ok(());
        }
        println!(
            "format: {}{}\ncontainer: {}\nentries: {}",
            summary.format(),
            selection.label(),
            summary.container_kind,
            summary.entries.len()
        );
        for line in crate::registry_view::dialect_lines(summary.dialects())? {
            println!("{line}");
        }
        println!();
        for entry in &summary.entries {
            let size =
                |size: Option<u64>| size.map_or_else(|| "-".to_string(), |size| size.to_string());
            println!(
                "  {:<14} {:>10} → {:<10}  {}",
                entry.role,
                size(entry.stored_size()),
                size(entry.expanded_size()),
                entry.name
            );
            for (key, value) in &entry.attributes {
                println!("        {key} = {value}");
            }
        }
        if !summary.notes.is_empty() {
            println!("\nnotes:");
            for note in &summary.notes {
                println!("  - {note}");
            }
        }
        Ok(())
    })();
    result.inspect_err(|error| {
        if let Some(refusal) = error.refusal() {
            if let Some(selection) = refusal_selection {
                let payload = InspectPayload {
                    selection,
                    summary: None,
                };
                write_refusal(
                    path,
                    report_path,
                    "inspect",
                    &Payload::Refused(&payload, refusal),
                    json,
                );
            } else {
                write_refusal(
                    path,
                    report_path,
                    "inspect",
                    &Payload::Refused(cadmpeg_core::json!({ "summary": null }), refusal),
                    json,
                );
            }
        }
    })
}

fn inspect_unrecognized(inputs: &InputCatalog, path: &Path) -> anyhow::Error {
    anyhow!(
        "no codec recognized {}; inspect reads native CAD files, not CADIR documents; \
         supported formats: {}; `cadmpeg formats` lists their extensions; use \
         --input-format to override detection",
        path.display(),
        loader::supported_formats(inputs, false)
    )
}

fn inspect_io_error(path: &Path, max_input_bytes: u64, error: io::Error) -> anyhow::Error {
    if error.kind() == io::ErrorKind::FileTooLarge {
        anyhow!(
            "{} exceeds the configured {}-byte input limit",
            path.display(),
            max_input_bytes
        )
    } else {
        anyhow!(error).context(format!("inspecting {}", path.display()))
    }
}

/// The advice of a `--report -` refusal on a command that prints its result
/// on standard output.
pub(crate) const REPORT_ON_STDOUT_ADVICE: &str =
    "pass --json to write the report to standard output instead of the text";

/// Refuses a standard-output report when the command's primary output goes to
/// standard output. `stdout_advice` is then the advice of the refusal.
///
/// `-` is the JSON report on standard output. It is admitted only when the
/// command's primary bytes go somewhere else: a named CAD file, or a convert
/// dry-run that writes no CAD bytes.
pub(crate) fn admit_report_destination(
    report: Option<&ReportDestination>,
    stdout_advice: Option<&str>,
) -> Result<(), ApplicationError> {
    if let (Some(advice), Some(ReportDestination::Stdout)) = (stdout_advice, report) {
        return Err(report_destination_refused(&anyhow!(
            "refusing --report -: standard output already receives this command's primary \
             output; {advice}"
        )));
    }
    Ok(())
}

/// Dump a native CAD file and write CADIR JSON.
pub(crate) fn dump(
    inputs: &InputCatalog,
    path: &Path,
    destination: &DestinationPolicy,
    report_path: Option<&ReportDestination>,
    forced: Option<ForcedInput>,
    args: &DecodeArgs,
) -> CommandResult<()> {
    let result = (|| {
        admit_report_destination(
            report_path,
            matches!(destination, DestinationPolicy::Stdout { .. })
                .then_some("pass -o FILE for the CADIR output"),
        )?;
        let destination = destination.resolve(path)?;
        if let Some(out) = destination.path() {
            artifact_store::check_output_directory(out)?;
        }
        if let Some(report_file) = report_path.and_then(ReportDestination::file) {
            report_file
                .check(path)
                .map_err(|error| report_destination_refused(&error))?;
            if let Some(out) = destination.path() {
                artifact_store::check_distinct_output_paths(
                    out,
                    "CADIR output",
                    &report_file.path,
                    "command report",
                )
                .map_err(|error| report_destination_refused(&error))?;
            }
        }
        let spool = destination.path().and_then(PayloadSpool::beside);
        let readers = if destination.path().is_some() {
            loader::DigestReaders::Any
        } else {
            loader::DigestReaders::None
        };
        let loaded = loader::load_artifact_spooled(
            inputs,
            path,
            &args.options(),
            forced,
            spool.as_ref(),
            readers,
        )?;
        let emission = if matches!(
            destination,
            crate::application::transcoder::ResolvedDestination::Stdout
        ) {
            let input = loaded
                .encode_input()
                .with_limits(args.options().policy.limits)
                .with_bounds_clean(loaded.bounds_clean);
            let plan = cadmpeg_ir::codec::write::CadirEncoder
                .plan_stream(input)
                .map_err(|error| {
                    ApplicationError::from(error)
                        .at_stage(RefusalStage::Plan)
                        .with_load(&loaded)
                })?;
            emit_cadir_stdout(plan, &loaded.origin)
                .map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Export))?
        } else {
            let encoder = build_encoder(Format::Cadir);
            let mut input = loaded
                .encode_input()
                .with_limits(args.options().policy.limits)
                .with_borrowed_annotations();
            if let Some(spool) = &spool {
                input = input.with_spool(spool, loaded.rendering.as_ref());
            }
            let plan = encoder.plan(input).map_err(|error| {
                ApplicationError::from(error)
                    .at_stage(RefusalStage::Plan)
                    .with_load(&loaded)
            })?;
            emit_export_plan(plan, Format::Cadir, &destination, &loaded.origin, spool)
                .map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Export))?
        };
        print_export_emission(&mut io::stderr(), &emission, FullReport::of(report_path))?;
        if let Some(report) = loaded.decode_report() {
            print_decode_report(&mut io::stderr(), report, FullReport::of(report_path))?;
        }
        // Dump does not check. Convert/check compose validate_neutral +
        // fidelity + native; salvage mode may emit IR with findings.
        eprintln!("check: not run (a successful dump is not a checked model; run `cadmpeg check`)");
        write_command_report(
            path,
            report_path,
            "dump",
            CommandReportBody::Ok {
                load: loaded.load_reports(),
                check_report: None,
                export: Some(&emission.report),
                dry_run: false,
                outputs: Outputs::Written(&WrittenOutput::of(&emission.artifact)),
                edit: None,
            },
        )?;
        Ok(())
    })();
    report_failure(result, path, report_path, "dump", false, false)
}

/// Load and check CADIR, printing a human-readable or JSON report.
pub(crate) fn check_cmd(
    inputs: &InputCatalog,
    path: &Path,
    forced: Option<ForcedInput>,
    args: &DecodeArgs,
    json: bool,
    report_path: Option<&ReportDestination>,
) -> CommandResult<()> {
    let result = (|| {
        admit_report_destination(report_path, Some(REPORT_ON_STDOUT_ADVICE))?;
        if let Some(report_file) = report_path.and_then(ReportDestination::file) {
            report_file
                .check(path)
                .map_err(|error| report_destination_refused(&error))?;
        }
        let loaded = loader::load_artifact_spooled(
            inputs,
            path,
            &args.options(),
            forced,
            None,
            loader::DigestReaders::None,
        )?;
        let mut stdout = io::stdout();
        if let Some(report) = loaded.decode_report() {
            print_decode_report(&mut io::stderr(), report, FullReport::of(report_path))?;
        }
        let report = validate_loaded(
            inputs,
            &loaded,
            &args.options().policy,
            args.policy.limits.work_profile(),
            GeometryFindings::All,
        )
        .map_err(|error| error.with_load(&loaded))?;
        if !report.is_ok() {
            let refusal = ConversionRefusal::CheckFailed {
                decode_report: loaded.reported_decode().cloned(),
                validation: report,
            };
            return Err(ApplicationError::from(refusal).with_load(&loaded));
        }
        let body = CommandReportBody::Ok {
            load: loaded.load_reports(),
            check_report: Some(&report),
            export: None,
            dry_run: false,
            outputs: Outputs::None,
            edit: None,
        };
        write_command_report(path, report_path, "check", body)?;
        if json {
            writeln!(
                stdout,
                "{}",
                reporting::payload_report_json("check", &body.payload())?
            )?;
        } else {
            print_check_report(&mut stdout, &report, FullReport::of(report_path))?;
        }
        Ok(())
    })();
    report_failure(result, path, report_path, "check", json, false)
}

/// Converts a CAD file to another format, after `edit` when it is given:
/// one load, an optional edit, the check, the export plan, and the write.
pub(crate) fn convert(
    inputs: &InputCatalog,
    path: &Path,
    to: Option<&str>,
    conversion: &ConversionArgs,
    args: &DecodeArgs,
    edit: Option<&EditRequest<'_>>,
) -> CommandResult<()> {
    let command = if edit.is_some() { "edit" } else { "convert" };
    let result = (|| {
        admit_report_destination(
            conversion.report.as_ref(),
            (matches!(conversion.destination, DestinationPolicy::Stdout { .. })
                && !conversion.dry_run)
                .then_some("pass -o FILE for the CAD output, or --dry-run"),
        )?;
        if conversion.dry_run {
            eprintln!("dry-run: no CAD file or decode sidecar is written");
        }
        let policy = ConversionPolicy {
            strictness: conversion.strictness,
            missing_states: conversion.missing_states,
            destination: conversion.destination.clone(),
            dry_run: conversion.dry_run,
        };
        let selection = TargetSelection::resolve(to, policy.destination.path())?;
        let target = export_target(selection);
        if let DestinationPolicy::File(destination) = &policy.destination {
            artifact_store::check_output_directory(&destination.path)?;
        }
        if let Some(report_file) = conversion.report.as_ref().and_then(ReportDestination::file) {
            report_file
                .check(path)
                .map_err(|error| report_destination_refused(&error))?;
            if let DestinationPolicy::File(destination) = &policy.destination {
                artifact_store::check_distinct_output_paths(
                    &destination.path,
                    "CAD output",
                    &report_file.path,
                    "command report",
                )
                .map_err(|error| report_destination_refused(&error))?;
            }
        }
        if let Some(edit) = edit {
            target.admit_edit(&edit.document_edit())?;
        }

        let options = if edit.is_some()
            || conversion.full_decode
            || conversion.strictness.needs_full_decode()
        {
            args.policy.options_for(DecodeDemand::everything())
        } else {
            args.options_for(target.demand())
        };
        let source = SourceRequest {
            path,
            forced: conversion.forced_input,
            options: cadmpeg_ir::DecodeOptions {
                strictness: conversion.strictness.decode(),
                ..options
            },
            work: args.policy.limits.work_profile(),
            geometry: if conversion.geometry_findings {
                GeometryFindings::All
            } else {
                GeometryFindings::Declared
            },
        };
        let mut opened = transcoder::open_conversion(inputs, &source, &target, &policy)?;
        let edited = match edit {
            Some(edit) => Some(
                crate::edit::apply(&mut opened.document, edit)
                    .map_err(|error| error.with_load(&opened.document))?,
            ),
            None => None,
        };
        let prepared = transcoder::prepare_opened(opened, inputs, &source, target, &policy)?;
        let planned = prepared.plan().map_err(|error| match &edited {
            Some(edited) => error.after_edit(&edited.affected),
            None => error,
        })?;
        if let DestinationPolicy::File(destination) = &policy.destination {
            artifact_store::check_plan_outputs(
                path,
                destination,
                conversion.report.as_ref().and_then(ReportDestination::file),
                &planned.output_paths(),
            )?;
        }

        let full = FullReport::of(conversion.report.as_ref());
        let reports = {
            let prepared = planned.prepared();
            let mut stderr = io::stderr();
            if let Some(report) = prepared.document.decode_report() {
                print_decode_report(&mut stderr, report, full)?;
                writeln!(stderr)?;
            }
            for line in edited.iter().flat_map(|edited| &edited.summary) {
                writeln!(stderr, "{line}")?;
            }
            match &prepared.validation {
                Validation::Complete(report) => {
                    print_check_report(&mut stderr, report, full)?;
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
            conversion.report.as_ref().map(|destination| {
                (
                    destination,
                    crate::application::document::OwnedLoadReports::from(
                        prepared.document.load_reports(),
                    ),
                    prepared.validation.report().cloned(),
                )
            })
        };
        let edit_report = edited.as_ref().map(|edited| &edited.report);
        if conversion.dry_run {
            let mut outputs = planned.output_paths();
            outputs.extend(planned.sidecar_path());
            print_dry_run(&mut io::stderr(), planned.report(), &outputs, full)?;
            if let Some((destination, load, validation)) = reports {
                let planned_outputs = outputs
                    .iter()
                    .map(|output| output.display().to_string())
                    .collect::<Vec<_>>();
                write_command_report(
                    path,
                    Some(destination),
                    command,
                    CommandReportBody::Ok {
                        load: load.as_ref(),
                        check_report: validation.as_ref(),
                        export: Some(planned.report()),
                        dry_run: true,
                        outputs: Outputs::Planned(&planned_outputs),
                        edit: edit_report,
                    },
                )?;
            }
            return Ok(());
        }
        let emission = planned
            .write()
            .map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Export))?;
        print_export_emission(&mut io::stderr(), &emission, full)?;
        if let Some((destination, load, validation)) = reports {
            let written = WrittenOutput::of(&emission.artifact);
            if let Err(error) = write_command_report(
                path,
                Some(destination),
                command,
                CommandReportBody::Ok {
                    load: load.as_ref(),
                    check_report: validation.as_ref(),
                    export: Some(&emission.report),
                    dry_run: false,
                    outputs: Outputs::Written(&written),
                    edit: edit_report,
                },
            ) {
                eprintln!(
                    "warning: CAD output was written, but the {command} report could not be written: {error:#}"
                );
            }
        }
        Ok(())
    })();
    report_failure(
        result,
        path,
        conversion.report.as_ref(),
        command,
        false,
        conversion.dry_run,
    )
}

/// Compare two CAD files.
pub(crate) fn diff(
    inputs: &InputCatalog,
    a: DiffInput<'_>,
    b: DiffInput<'_>,
    args: &DecodeArgs,
    output: DiffOutput,
    report_path: Option<&ReportDestination>,
) -> CommandResult<ExitCode> {
    let DiffOutput {
        json,
        geometry,
        design,
    } = output;
    let result = (|| {
        admit_report_destination(report_path, Some(REPORT_ON_STDOUT_ADVICE))?;
        if let Some(report_file) = report_path.and_then(ReportDestination::file) {
            report_file
                .check(a.path)
                .map_err(|error| report_destination_refused(&error))?;
            report_file
                .check(b.path)
                .map_err(|error| report_destination_refused(&error))?;
        }
        let left = loader::load_artifact(inputs, a.path, &args.options(), a.forced)?;
        let right = loader::load_artifact(inputs, b.path, &args.options(), b.forced)?;
        let measured = match &geometry {
            Some(geometry) => Some(GeometryDiff::measure(
                &left,
                &right,
                &args.options(),
                geometry,
                [a.path, b.path],
            )?),
            None => None,
        };
        let designed = if design {
            require_design(&left, a.path)?;
            require_design(&right, b.path)?;
            Some(DesignDiff::compare(&left.ir, &right.ir)?)
        } else {
            None
        };
        let verdict = match (&measured, &designed) {
            (Some(measured), Some(designed)) => {
                Some(combine_verdicts(measured.verdict(), designed.verdict()))
            }
            (Some(measured), None) => Some(measured.verdict()),
            (None, Some(designed)) => Some(designed.verdict().as_measure()),
            (None, None) => None,
        };
        let compared = measured.is_some() || designed.is_some();
        let print_compared = || -> io::Result<()> {
            let both = measured.is_some() && designed.is_some();
            if let (Some(measured), Some(geometry)) = (&measured, &geometry) {
                let label = if both { "geometry verdict" } else { "verdict" };
                measured.print(geometry, [a.path, b.path], label)?;
            }
            if let Some(designed) = &designed {
                let label = if both { "design verdict" } else { "verdict" };
                designed.print([a.path, b.path], label)?;
            }
            if let (true, Some(verdict)) = (both, verdict) {
                println!("verdict: {}", verdict_name(verdict));
            }
            Ok(())
        };
        if !json && report_path.is_none() && compared {
            print_compared()?;
            return Ok(ExitCode::from(u8::from(
                verdict.is_some_and(|verdict| verdict != Verdict::Agree),
            )));
        }
        let result = cadmpeg_ir::diff(&left.ir, &right.ir);
        let fidelity = fidelity_diff(left.fidelity(), right.fidelity());
        let payload = DiffReportPayload {
            diff: &result,
            source_fidelity: &fidelity,
            geometry: measured
                .as_ref()
                .map(|measured| measured.body(&left, &right)),
            design: designed.as_ref().map(DesignDiff::report),
            verdict,
            inputs: [left.load_reports(), right.load_reports()],
        };
        write_json_report(a.path, report_path, "diff", &payload)?;
        let status = if payload.verdict() == Verdict::Agree {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
        if json {
            println!("{}", command_report_json("diff", &payload)?);
            return Ok(status);
        }
        if compared {
            print_compared()?;
            return Ok(status);
        }
        println!("diff {} vs {}", a.path.display(), b.path.display());
        if let Some((before, after)) = &result.tolerance_change {
            println!("  tolerances: {before:?} → {after:?}");
        }
        if let Some((before, after)) = &result.up_axis_change {
            println!("  up axis: {before:?} → {after:?}");
        }
        if let Some((before, after)) = result.scope_change {
            println!(
                "  scope: {} → {}",
                reporting::render_scope(before),
                reporting::render_scope(after)
            );
        }
        if let Some((before, after)) = &result.omitted_change {
            println!(
                "  omitted: {} → {}",
                reporting::render_omissions(before),
                reporting::render_omissions(after)
            );
        }
        if let Some((before, after)) = result.fragment_change {
            println!("  fragment: {before} → {after}");
        }
        print_source_diff(&result.source)?;
        for arena in &result.per_arena {
            if arena.added.is_empty() && arena.removed.is_empty() && arena.modified.is_empty() {
                continue;
            }
            println!(
                "  {}: +{} -{} ~{}",
                arena.kind,
                arena.added.len(),
                arena.removed.len(),
                arena.modified.len()
            );
            print_id_delta("removed", &arena.removed);
            print_id_delta("added", &arena.added);
            let modified: Vec<String> = arena
                .modified
                .iter()
                .map(|item| format!("{} ({})", item.id, item.fields.join(", ")))
                .collect();
            print_id_delta("modified", &modified);
        }
        print_fidelity_summary(&fidelity);
        if payload.different() {
            Ok(ExitCode::from(1))
        } else {
            println!("  identical");
            Ok(ExitCode::SUCCESS)
        }
    })();
    report_failure(result, a.path, report_path, "diff", json, false)
}

#[cfg(test)]
mod tests {
    use super::{inspect, inspect_io_error};
    use cadmpeg_core::decode::ResourceLimits;
    use cadmpeg_registry::InputCatalog;
    use std::io;
    use std::path::Path;

    #[test]
    fn inspect_open_errors_name_the_path() {
        let path = Path::new("missing-inspect-input.3dm");
        let error = inspect(
            &InputCatalog::with_builtins(),
            path,
            None,
            false,
            None,
            ResourceLimits::desktop(),
        )
        .unwrap_err();

        assert_eq!(error.to_string(), "opening missing-inspect-input.3dm");
    }

    #[test]
    fn inspect_input_limit_errors_name_the_path_and_limit() {
        let path = Path::new("oversize.3dm");
        let error = inspect_io_error(
            path,
            2,
            io::Error::new(io::ErrorKind::FileTooLarge, "input limit exceeded"),
        );

        assert_eq!(
            error.to_string(),
            format!(
                "{} exceeds the configured 2-byte input limit",
                path.display()
            )
        );
    }
}
