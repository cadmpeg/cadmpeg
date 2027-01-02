// SPDX-License-Identifier: Apache-2.0
//! Command execution, artifact writing, and human-readable reports.

use crate::reporting::{
    admit_report_destination, command_report_json, fidelity_diff, fidelity_differs,
    listing::FullReport, print_check_report, print_decode_report, print_dry_run,
    print_export_emission, print_fidelity_summary, print_id_delta, print_source_diff,
    report_destination_refused, report_failure, write_payload_report, CommandReportBody,
    CommandResult, FailureOptions, Outputs, Payload, ReportCommand, WrittenOutput,
    REPORT_ON_STDOUT_ADVICE,
};

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use anyhow::{anyhow, Context};
use cadmpeg_core::decode::{DecodeDemand, DecodeDepth, InspectOptions};
use cadmpeg_ir::report::strictness::code_name;
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use cadmpeg_registry::{
    resolve_and_inspect_with, ForcedInput, InputCatalog, InspectError, Inspected,
};

use crate::application::artifact_store::{self, ReportDestination};
use crate::application::refusal::{ApplicationError, ConversionRefusal, RefusalStage};
use crate::application::validators::validate_loaded;
use crate::design_diff::{combine_verdicts, verdict_name, DesignDiff, DesignReport};
use crate::edit::EditRequest;
use crate::loader;
use crate::measure::geometry_diff::{GeometryArgs, GeometryBody, GeometryDiff};
use crate::measure::require_depth;
use crate::transcoder::{
    self, export_target, ConversionPolicy, DestinationPolicy, SourceRequest, StrictnessFlags,
    TargetSelection, Validation,
};
use crate::DecodeArgs;
use cadmpeg_measure::compare::Verdict;
use cadmpeg_registry::GeometryFindings;

fn check_destination_and_report(
    input: &Path,
    destination: Option<(&DestinationPolicy, &str)>,
    report: Option<&ReportDestination>,
) -> Result<(), ApplicationError> {
    if let Some((DestinationPolicy::File(file), _)) = destination {
        artifact_store::check_output_directory(&file.path)?;
    }
    if let Some(report_file) = report.and_then(ReportDestination::file) {
        report_file
            .check(input)
            .map_err(|e| report_destination_refused(&e))?;
        if let Some((DestinationPolicy::File(file), label)) = destination {
            artifact_store::check_distinct_output_paths(
                &file.path,
                label,
                &report_file.path,
                "command report",
            )
            .map_err(|e| report_destination_refused(&e))?;
        }
    }
    Ok(())
}

fn diff_exit_code(verdict: Verdict) -> ExitCode {
    if verdict == Verdict::Agree {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

pub(crate) struct ConversionArgs {
    pub(crate) strictness: StrictnessFlags,
    pub(crate) missing_states: cadmpeg_ir::codec::write::MissingStateForm,
    pub(crate) simulation: Option<transcoder::Simulation>,
    pub(crate) full_decode: bool,
    pub(crate) geometry: GeometryFindings,
    pub(crate) destination: DestinationPolicy,
    pub(crate) report: Option<ReportDestination>,
    pub(crate) forced_input: Option<ForcedInput>,
    pub(crate) dry_run: bool,
    pub(crate) verbose: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct DiffInput<'a> {
    pub(crate) path: &'a Path,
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
    source_fidelity: &'a crate::reporting::FidelitySummary,
    geometry: Option<GeometryBody<'a>>,
    design: Option<&'a DesignReport>,
    verdict: Option<Verdict>,
    inputs: [crate::application::document::LoadReports<'a>; 2],
}

impl DiffReportPayload<'_> {
    fn different(&self) -> bool {
        match self.verdict {
            Some(verdict) => verdict == Verdict::Disagree,
            None => !self.diff.is_empty() || fidelity_differs(self.source_fidelity),
        }
    }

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

#[derive(Clone, Copy)]
pub(crate) struct DiffOutput {
    pub(crate) json: bool,
    pub(crate) geometry: Option<GeometryArgs>,
    pub(crate) design: bool,
}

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
        check_destination_and_report(path, None, report_path)?;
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
            Err(
                InspectError::Detection(error)
                | InspectError::Unresolved(cadmpeg_registry::ResolveSourceError::Codec(error)),
            ) => {
                return Err(ApplicationError::from_detection_codec_failure(path, error));
            }
            Err(InspectError::Unresolved(error)) => {
                return Err(loader::detection_refusal(path, error));
            }
            Err(InspectError::Cadir) => {
                return Err(inspect_cadir(inputs, path).into());
            }
            Err(InspectError::Unrecognized) => {
                if file
                    .metadata()
                    .is_ok_and(|metadata| metadata.len() > limits.max_input_bytes)
                {
                    let limit = cadmpeg_core::decode::ResourceLimit::budget_exceeded(
                        cadmpeg_core::decode::ResourceDimension::InputBytes,
                        limits.max_input_bytes,
                        limits.max_input_bytes,
                        1,
                        "complete input",
                    );
                    return Err(ApplicationError::from(
                        cadmpeg_core::CodecError::ResourceLimit(limit),
                    ));
                }
                return Err(inspect_unrecognized(inputs, path).into());
            }
            Err(InspectError::Codec {
                format,
                selection: selected,
                error,
            }) => {
                refusal_selection = Some(InputSelection::from(selected));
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
        write_payload_report(
            path,
            report_path,
            ReportCommand::Inspect,
            &Payload::Ok(&payload),
            None,
        )?;
        if json {
            println!("{}", command_report_json(ReportCommand::Inspect, &payload)?);
            return Ok(());
        }
        println!(
            "format: {}{}\ncontainer: {}\nentries: {}",
            summary.format(),
            selection.label(),
            summary.container_kind,
            summary.entries.len()
        );
        for line in crate::reporting::dialect_lines(summary.dialects())? {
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
    let refusal_payload = result.as_ref().err().and_then(|error| {
        error.refusal()?;
        Some(match refusal_selection {
            Some(selection) => cadmpeg_core::serde_erase::json::to_value(InspectPayload {
                selection,
                summary: None,
            })
            .unwrap_or_else(|_| cadmpeg_core::json!({ "summary": null })),
            None => cadmpeg_core::json!({ "summary": null }),
        })
    });
    report_failure(
        result,
        path,
        FailureOptions {
            json,
            refusal_payload: refusal_payload.as_ref(),
            ..FailureOptions::new(report_path, ReportCommand::Inspect)
        },
    )
}

fn inspect_unrecognized_message(inputs: &InputCatalog, path: &Path) -> String {
    format!(
        "no codec recognized {}; inspect reads native CAD files, not CADIR documents; \
         supported formats: {}; `cadmpeg formats` lists their extensions; use \
         --input-format to override detection",
        path.display(),
        loader::supported_formats(inputs, false)
    )
}

fn inspect_cadir(inputs: &InputCatalog, path: &Path) -> ConversionRefusal {
    ConversionRefusal::UnsupportedInputFormat {
        format: cadmpeg_ir::format_id!("cadir"),
        message: inspect_unrecognized_message(inputs, path),
    }
}

fn inspect_unrecognized(inputs: &InputCatalog, path: &Path) -> ConversionRefusal {
    ConversionRefusal::UnrecognizedInput {
        message: inspect_unrecognized_message(inputs, path),
    }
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

fn drop_loaded_parallel(loaded: crate::application::document::LoadedDocument) {
    use crate::application::document::Content;
    type Job = Box<dyn FnOnce() + Send>;
    let workers = cadmpeg_core::parallelism();
    if workers <= 1 || cfg!(target_arch = "wasm32") {
        drop(loaded);
        return;
    }
    let (ir, kept): (_, Option<(Box<cadmpeg_ir::SourceFidelity>, Job)>) = match loaded.content {
        Content::Neutral(ir) => (ir, None),
        Content::Read {
            ir,
            report,
            fidelity,
        } => (ir, Some((fidelity, Box::new(move || drop(report))))),
        Content::Restored {
            ir,
            report,
            fidelity,
        } => (ir, Some((fidelity, Box::new(move || drop(report))))),
        Content::Decoded { result, .. } => {
            let (ir, report, fidelity) = result.into_parts();
            (
                ir,
                Some((Box::new(fidelity), Box::new(move || drop(report)))),
            )
        }
    };
    let large_ir = ir.entity_count() >= 4096
        || ir.design.evaluations.len() >= 16
        || ir.process.states.len() >= 16;
    let jobs = kept.and_then(|(mut fidelity, report)| {
        if !large_ir
            && fidelity.annotations.provenance.len() < 1024
            && fidelity.codec_digests.len() < 1024
        {
            return None;
        }
        let provenance = std::mem::take(&mut fidelity.annotations.provenance);
        let codec_digests = std::mem::take(&mut fidelity.codec_digests);
        let jobs: Vec<Job> = vec![
            Box::new(move || drop(provenance)),
            Box::new(move || drop(codec_digests)),
            Box::new(move || drop(fidelity)),
            report,
        ];
        Some(jobs)
    });
    match jobs {
        None => ir.drop_parallel(),
        Some(jobs) => ir.drop_parallel_with(jobs),
    }
}

pub(crate) fn dump(
    inputs: &InputCatalog,
    path: &Path,
    destination: &DestinationPolicy,
    report_path: Option<&ReportDestination>,
    forced: Option<ForcedInput>,
    args: &DecodeArgs,
    verbose: bool,
) -> CommandResult<()> {
    let full = FullReport::of(report_path, verbose);
    let result = (|| {
        admit_report_destination(
            report_path,
            matches!(destination, DestinationPolicy::Stdout { .. })
                .then_some("pass -o FILE for the CADIR output"),
        )?;
        check_destination_and_report(path, Some((destination, "CADIR output")), report_path)?;
        let policy = ConversionPolicy {
            strictness: StrictnessFlags::default(),
            missing_states: cadmpeg_ir::codec::write::MissingStateForm::default(),
            simulation: None,
            destination: destination.clone(),
            dry_run: false,
        };
        let target = export_target(TargetSelection::resolve(Some("cadir"), None)?);
        let source = SourceRequest {
            path,
            forced,
            options: args.options(),
            work: args.policy.limits.profile.work_profile(),
            geometry: GeometryFindings::Declared,
        };
        let opened = transcoder::open_conversion(inputs, &source, &target, &policy)?;
        let (loaded, emission) = opened.emit_cadir(source.options.policy.limits)?;
        print_export_emission(&mut io::stderr(), &emission, full)?;
        if let Some(report) = loaded.decode_report() {
            print_decode_report(&mut io::stderr(), report, full)?;
        }
        eprintln!("check: not run (a successful dump is not a checked model; run `cadmpeg check`)");
        write_payload_report(
            path,
            report_path,
            ReportCommand::Dump,
            &CommandReportBody::Ok {
                load: loaded.load_reports(),
                check_report: None,
                export: Some(&emission.report),
                dry_run: false,
                outputs: Outputs::Written(&WrittenOutput::of(&emission.artifact)),
                edit: None,
            }
            .payload(),
            None,
        )?;
        drop_loaded_parallel(loaded);
        Ok(())
    })();
    report_failure(
        result,
        path,
        FailureOptions {
            verbose,
            ..FailureOptions::new(report_path, ReportCommand::Dump)
        },
    )
}

pub(crate) fn check_cmd(
    inputs: &InputCatalog,
    path: &Path,
    forced: Option<ForcedInput>,
    args: &DecodeArgs,
    json: bool,
    report_path: Option<&ReportDestination>,
    verbose: bool,
) -> CommandResult<()> {
    let full = FullReport::of(report_path, verbose);
    let replay = args.replay_options(forced);
    let result = (|| {
        admit_report_destination(report_path, Some(REPORT_ON_STDOUT_ADVICE))?;
        check_destination_and_report(path, None, report_path)?;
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
            print_decode_report(&mut io::stderr(), report, full)?;
        }
        let report = validate_loaded(
            inputs,
            &loaded,
            &args.options().policy,
            args.policy.limits.profile.work_profile(),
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
        let payload = body.payload();
        write_payload_report(
            path,
            report_path,
            ReportCommand::Check,
            &payload,
            Some(&replay),
        )?;
        if json {
            writeln!(
                stdout,
                "{}",
                crate::reporting::payload_report_json(ReportCommand::Check, &payload)?
            )?;
        } else {
            print_check_report(&mut stdout, &report, full)?;
        }
        drop_loaded_parallel(loaded);
        Ok(())
    })();
    report_failure(
        result,
        path,
        FailureOptions {
            json,
            verbose,
            replay: Some(&replay),
            ..FailureOptions::new(report_path, ReportCommand::Check)
        },
    )
}

pub(crate) fn convert(
    inputs: &InputCatalog,
    path: &Path,
    to: Option<&str>,
    conversion: &ConversionArgs,
    args: &DecodeArgs,
    edit: Option<&EditRequest<'_>>,
) -> CommandResult<()> {
    let command = if edit.is_some() {
        ReportCommand::Edit
    } else {
        ReportCommand::Convert
    };
    let full = FullReport::of(conversion.report.as_ref(), conversion.verbose);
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
            simulation: conversion.simulation,
            destination: conversion.destination.clone(),
            dry_run: conversion.dry_run,
        };
        let selection = TargetSelection::resolve(to, policy.destination.path())?;
        let target = export_target(selection);
        check_destination_and_report(
            path,
            Some((&policy.destination, "CAD output")),
            conversion.report.as_ref(),
        )?;
        if let Some(edit) = edit {
            target.admit_edit(&edit.document_edit())?;
        }
        if conversion.simulation.is_some() {
            target.admit_simulation()?;
        }

        let options = if edit.is_some()
            || conversion.full_decode
            || conversion.simulation.is_some()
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
            work: args.policy.limits.profile.work_profile(),
            geometry: conversion.geometry,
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
            match planned.validation() {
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
            for loss in prepared
                .document
                .load_reports()
                .simulation
                .unwrap_or_default()
            {
                writeln!(
                    stderr,
                    "simulation: {}: {}: {}",
                    loss.severity,
                    code_name(&loss.code),
                    loss.message
                )?;
            }
            conversion.report.as_ref().map(|destination| {
                (
                    destination,
                    crate::application::document::OwnedLoadReports::from(
                        prepared.document.load_reports(),
                    ),
                    planned.validation().report().cloned(),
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
                write_payload_report(
                    path,
                    Some(destination),
                    command,
                    &CommandReportBody::Ok {
                        load: load.as_ref(),
                        check_report: validation.as_ref(),
                        export: Some(planned.report()),
                        dry_run: true,
                        outputs: Outputs::Planned(&planned_outputs),
                        edit: edit_report,
                    }
                    .payload(),
                    None,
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
            if let Err(error) = write_payload_report(
                path,
                Some(destination),
                command,
                &CommandReportBody::Ok {
                    load: load.as_ref(),
                    check_report: validation.as_ref(),
                    export: Some(&emission.report),
                    dry_run: false,
                    outputs: Outputs::Written(&written),
                    edit: edit_report,
                }
                .payload(),
                None,
            ) {
                eprintln!(
                    "warning: CAD output was written, but the {} report could not be written: {error:#}",
                    command.name()
                );
            }
        }
        Ok(())
    })();
    report_failure(
        result,
        path,
        FailureOptions {
            verbose: conversion.verbose,
            dry_run: conversion.dry_run,
            ..FailureOptions::new(conversion.report.as_ref(), command)
        },
    )
}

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
            require_depth(&left, a.path, DecodeDepth::Design)?;
            require_depth(&right, b.path, DecodeDepth::Design)?;
            Some(DesignDiff::compare(left.ir(), right.ir())?)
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
            return Ok(diff_exit_code(verdict.unwrap_or(Verdict::Agree)));
        }
        let result = cadmpeg_ir::diff(left.ir(), right.ir());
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
        write_payload_report(
            a.path,
            report_path,
            ReportCommand::Diff,
            &Payload::Ok(&payload),
            None,
        )?;
        let status = diff_exit_code(payload.verdict());
        if json {
            println!("{}", command_report_json(ReportCommand::Diff, &payload)?);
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
                crate::reporting::render_scope(before),
                crate::reporting::render_scope(after)
            );
        }
        if let Some((before, after)) = &result.omitted_change {
            println!(
                "  omitted: {} → {}",
                crate::reporting::render_omissions(before),
                crate::reporting::render_omissions(after)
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
        if status == ExitCode::SUCCESS {
            println!("  identical");
        }
        Ok(status)
    })();
    report_failure(
        result,
        a.path,
        FailureOptions {
            json,
            ..FailureOptions::new(report_path, ReportCommand::Diff)
        },
    )
}

impl crate::reporting::ReportBody for InspectPayload<'_> {}
impl crate::reporting::ReportBody for DiffReportPayload<'_> {}
