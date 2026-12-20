// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg measure`: geometric measurement of a loaded model.
//!
//! The command loads a native file or CADIR at geometry depth, measures the
//! selected rows under one session, and prints text, TSV or the JSON command
//! report. `--evaluation`, `--config`, and `--reject-stale` load at design
//! depth. A document whose scope holds no model class measures no body and
//! charges `measure:output.empty`, which `--reject-empty` refuses.

mod args;
pub(crate) mod geometry_diff;
mod history;
mod mesh;
mod render;
mod surface_diff;

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use anyhow::anyhow;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth};
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::report::strictness::{code_name, Strictness};
use cadmpeg_ir::DecodeOptions;
use cadmpeg_measure::report::MeasureReport;
use cadmpeg_measure::{MeasureError, MeasureInput, MeasureOptions, Measurer, WorkProfile};
use cadmpeg_registry::{ForcedInput, InputCatalog};
use serde::Serialize;

pub(crate) use args::{HistoryArgs, SelectionArgs};

use crate::application::artifact_store::ReportDestination;
use crate::application::document::{LoadOrigin, LoadedDocument};
use crate::application::refusal::{ApplicationError, ConversionRefusal, DepthReport, RefusalStage};
use crate::commands::report_failure;
use crate::commands::reporting::listing::FullReport;
use crate::commands::reporting::{command_report_json, print_decode_report, write_json_report};
use crate::loader;

/// How the command prints its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Output {
    /// Human-readable blocks.
    Text,
    /// One tab-separated table.
    Tsv,
    /// The JSON command report.
    Json,
}

/// One `measure` invocation.
pub(crate) struct MeasureCommand<'a> {
    pub(crate) path: &'a Path,
    pub(crate) selection: &'a SelectionArgs,
    pub(crate) output: Output,
    pub(crate) report: Option<&'a ReportDestination>,
    pub(crate) forced: Option<ForcedInput>,
    pub(crate) options: DecodeOptions,
    pub(crate) profile: WorkProfile,
    pub(crate) density: Option<cadmpeg_measure::Density>,
    /// Tessellate every body in scope and report each face.
    pub(crate) mesh: bool,
    /// Chord deviation of `--mesh`, in model length units.
    pub(crate) chord: Option<f64>,
    /// Angular tolerance of `--mesh`, in radians.
    pub(crate) angle: Option<f64>,
    /// Refuse a measurement that charges `measure:output.empty`.
    pub(crate) reject_empty: bool,
    pub(crate) history: &'a HistoryArgs,
}

/// Where the measured document came from.
#[derive(Serialize)]
struct InputSummary<'a> {
    format: Option<&'a str>,
    origin: &'static str,
    decode_depth: DecodeDepth,
}

#[derive(Serialize)]
struct MeasureBody<'a> {
    input: InputSummary<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<&'a history::MeasuredState>,
    #[serde(flatten)]
    report: &'a MeasureReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    mesh: Option<&'a mesh::MeshReport>,
}

/// The `measure` body of a command report.
#[derive(Serialize)]
pub(crate) struct MeasurePayload<'a> {
    #[serde(flatten)]
    load: crate::application::document::LoadReports<'a>,
    measure: MeasureBody<'a>,
}

fn input_summary(document: &LoadedDocument) -> InputSummary<'_> {
    InputSummary {
        format: document.decode_report().map(DecodeReport::format),
        origin: match document.origin {
            LoadOrigin::Neutral | LoadOrigin::Read { .. } => "neutral",
            LoadOrigin::Restored { .. } => "restored",
            LoadOrigin::Decoded { .. } => "decoded",
        },
        decode_depth: document.ir.scope().depth(),
    }
}

/// Measure a CAD file and print the result.
pub(crate) fn measure(
    inputs: &InputCatalog,
    command: &MeasureCommand<'_>,
) -> Result<ExitCode, ApplicationError> {
    let json = command.output == Output::Json;
    let result = (|| {
        crate::commands::admit_report_destination(
            command.report,
            Some(crate::commands::REPORT_ON_STDOUT_ADVICE),
        )?;
        if let Some(report) = command.report.and_then(ReportDestination::file) {
            report
                .check(command.path)
                .map_err(|error| crate::commands::report_destination_refused(&error))?;
        }
        if command.output == Output::Tsv && command.selection.levels() > 1 {
            return Err(
                anyhow!("--tsv prints one table; select one of faces, edges or surfaces").into(),
            );
        }
        let mut loaded =
            loader::load_artifact(inputs, command.path, &command.options, command.forced)?;
        if let Some(report) = loaded.decode_report() {
            print_decode_report(&mut io::stderr(), report, FullReport::of(command.report))?;
        }
        if command.history.needs_design() {
            require_design(&loaded, command.path)?;
        }
        let selected =
            history::select(&mut loaded, command.history, &command.options.policy.limits)?;
        let warning = match &selected {
            Some(state) => state.warning(),
            None => history::stale_current_warning(&loaded.ir),
        };
        if let Some(warning) = warning {
            eprintln!("{warning}");
        }
        if let Some(note) = selected.as_ref().and_then(history::MeasuredState::note) {
            eprintln!("{note}");
        }
        let selection = command.selection.resolve(&loaded.ir)?;
        let geometry_transferred = loaded
            .decode_report()
            .is_none_or(DecodeReport::geometry_transferred);
        let report = run(
            Session {
                options: &command.options,
                profile: command.profile,
                density: command.density,
                reject_empty: command.reject_empty,
            },
            &loaded,
            &selection,
            geometry_transferred,
        )?;
        for loss in report.losses() {
            eprintln!(
                "{}: {}: {}",
                loss.severity,
                code_name(&loss.code),
                loss.message
            );
        }
        if !geometry_transferred {
            eprintln!("note: the decode transferred no geometry");
        }
        if let Some(note) = command.selection.empty_note(&report) {
            eprintln!("{note}");
        }
        let mesh_report = command.mesh.then(|| {
            mesh::diagnose(
                &loaded.ir,
                &selection,
                &report,
                command.chord,
                command.angle,
            )
        });
        let payload = MeasurePayload {
            load: loaded.load_reports(),
            measure: MeasureBody {
                input: input_summary(&loaded),
                state: selected.as_ref(),
                report: &report,
                mesh: mesh_report.as_ref(),
            },
        };
        write_json_report(command.path, command.report, "measure", &payload)?;
        let mut stdout = io::stdout();
        match command.output {
            Output::Json => writeln!(stdout, "{}", command_report_json("measure", &payload)?)?,
            Output::Tsv => match &mesh_report {
                Some(mesh_report) => mesh::write_tsv(&mut stdout, mesh_report)?,
                None => write!(
                    stdout,
                    "{}",
                    render::tsv(&report, command.selection.level())
                )?,
            },
            Output::Text => {
                if let Some(state) = &selected {
                    writeln!(stdout, "{}", state.line())?;
                }
                render::text(&mut stdout, &report)?;
                if let Some(mesh_report) = &mesh_report {
                    mesh::write_text(&mut stdout, mesh_report)?;
                }
            }
        }
        Ok(ExitCode::SUCCESS)
    })();
    report_failure(result, command.path, command.report, "measure", json, false)
}

/// The decode policy and work profile one measurement session runs under.
#[derive(Clone, Copy)]
struct Session<'a> {
    options: &'a DecodeOptions,
    profile: WorkProfile,
    density: Option<cadmpeg_measure::Density>,
    /// Refuse a measurement that charges `measure:output.empty`.
    reject_empty: bool,
}

impl Session<'_> {
    /// The measurement's strictness.
    fn strictness(self) -> Strictness {
        if self.reject_empty {
            Strictness::default().with_code("measure:output.empty")
        } else {
            Strictness::default()
        }
    }
}

/// Refuse a document that holds no geometry, for `diff --geometry`. The
/// refusal names `path`.
fn require_geometry(loaded: &LoadedDocument, path: &Path) -> Result<(), ApplicationError> {
    if !loaded.ir.scope().model {
        return Err(
            ApplicationError::from(ConversionRefusal::InsufficientMeasureDepth {
                input: Some(path.display().to_string()),
                depth: DepthReport {
                    needed: DecodeDepth::Geometry,
                    recorded: DecodeDepth::Container,
                },
                decode_report: loaded.reported_decode().cloned(),
            })
            .with_load(loaded),
        );
    }
    Ok(())
}

/// Refuse a document whose recorded scope excludes design, for `diff --design`
/// and for `measure` with a history selector.
///
/// A native file decoded at design depth keeps `scope.design` even when its
/// design arenas are empty. Only a document that recorded a shallower scope
/// is refused. The refusal names `path`.
pub(crate) fn require_design(loaded: &LoadedDocument, path: &Path) -> Result<(), ApplicationError> {
    if loaded.ir.scope().design {
        return Ok(());
    }
    Err(
        ApplicationError::from(ConversionRefusal::InsufficientMeasureDepth {
            input: Some(path.display().to_string()),
            depth: DepthReport {
                needed: DecodeDepth::Design,
                recorded: loaded.ir.scope().depth(),
            },
            decode_report: loaded.reported_decode().cloned(),
        })
        .with_load(loaded),
    )
}

/// Measure the loaded document under one session.
fn run(
    session: Session<'_>,
    loaded: &LoadedDocument,
    selection: &cadmpeg_measure::Selection,
    geometry_transferred: bool,
) -> Result<MeasureReport, ApplicationError> {
    (|| {
        let arena = DecodeArena::new();
        let ctx =
            DecodeContext::for_loaded_input(&arena, &session.options.policy, loaded.input_bytes)
                .map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Measure))?;
        let input = MeasureInput {
            ir: &loaded.ir,
            fidelity: loaded.fidelity(),
            geometry_transferred,
        };
        let measured = Measurer::new(
            input,
            MeasureOptions {
                work: session.profile,
                density: session.density,
                strictness: session.strictness(),
            },
        )
        .measure(&ctx, selection);
        let finished = ctx.finish_session();
        let report = match measured {
            Ok(report) => report,
            Err(MeasureError::Codec(error)) => {
                return Err(ApplicationError::from(error).at_stage(RefusalStage::Measure))
            }
            Err(MeasureError::StrictRejected { report, entry }) => {
                return Err(ConversionRefusal::StrictMeasureRejected {
                    decode_report: loaded.reported_decode().cloned(),
                    loss: Box::new(report.losses()[entry].clone()),
                }
                .into())
            }
            Err(MeasureError::OutsideScope { entity }) => {
                return Err(anyhow!("{entity} is not in the --body scope").into())
            }
            Err(
                error @ (MeasureError::UnknownEntity { .. }
                | MeasureError::OutsideOccurrence { .. }
                | MeasureError::ConflictingSelection),
            ) => return Err(anyhow!("{error}").into()),
        };
        finished.map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Measure))?;
        Ok(report)
    })()
    .map_err(|error: ApplicationError| error.with_load(loaded))
}
