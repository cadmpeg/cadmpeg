// SPDX-License-Identifier: Apache-2.0
//! Human-readable and JSON command-report rendering.

use crate::application::refusal::ApplicationError;
use anyhow::anyhow;
use cadmpeg_registry::dialect_provenance;
use cadmpeg_registry::DialectProvenance;
use cadmpeg_registry::RegistryLoadError;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::Path;

use anyhow::Result;
use cadmpeg_core::decode::{ArenaClass, ContentScope, Omissions, Omitted};
use cadmpeg_ir::report::{check::ValidationReport, decode::DecodeReport, export::ExportReport};
use cadmpeg_ir::SourceFidelity;
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use crate::application::artifact_store::{ReportDestination, SidecarPersistOutcome};
use crate::application::refusal::ConversionRefusal;
use crate::transcoder::{EmittedArtifact, ExportEmission};

pub(crate) mod listing;

use cadmpeg_ir::report::loss::LossNote;
use listing::{Entry, FullReport};

pub(super) fn print_source_diff(source: &cadmpeg_ir::SourceDiff) -> Result<()> {
    if let Some(change) = &source.format_change {
        let before = change.before().unwrap_or("");
        let after = change.after().unwrap_or("");
        println!("  source format: {before} → {after}");
    }
    if let Some(change) = &source.dialects_change {
        println!(
            "  source dialect layers: {} → {}",
            render_dialect_layers(change.before())?,
            render_dialect_layers(change.after())?
        );
    }
    for change in &source.attributes {
        println!(
            "  source {}: {} → {}",
            change.key,
            render_attribute(change.left.as_deref()),
            render_attribute(change.right.as_deref())
        );
    }
    Ok(())
}

fn render_dialect_layers(
    layers: Option<&cadmpeg_core::dialect::DialectLayers>,
) -> Result<String, serde_json::Error> {
    layers.map_or_else(|| Ok("<absent>".to_owned()), serde_json::to_string)
}

fn render_attribute(value: Option<&str>) -> String {
    value.map_or_else(|| "<absent>".to_owned(), ToOwned::to_owned)
}

pub(super) fn render_scope(scope: ContentScope) -> String {
    render_classes(&scope.classes().collect())
}

fn join_or<T: std::fmt::Display>(items: impl IntoIterator<Item = T>, empty: &str) -> String {
    let joined = items
        .into_iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>();
    if joined.is_empty() {
        empty.to_owned()
    } else {
        joined.join(", ")
    }
}

pub(super) fn render_omissions(omitted: &Omissions) -> String {
    join_or(omitted.iter().map(Omitted::name), "none")
}

fn render_classes(classes: &BTreeSet<ArenaClass>) -> String {
    join_or(classes.iter(), "no class")
}

pub(super) enum FidelitySummary {
    None,
    OnlyLeft,
    OnlyRight,
    Both(FidelityDiff),
}

#[derive(Serialize)]
pub(super) struct FidelityDiff {
    annotations_changed: bool,
    retained_records_changed: bool,
    /// Classes the right-hand sidecar leaves unrepresented and the left does not.
    unrepresented_added: BTreeSet<ArenaClass>,
    /// Classes the left-hand sidecar leaves unrepresented and the right does not.
    unrepresented_removed: BTreeSet<ArenaClass>,
}

impl FidelityDiff {
    fn between(left: &SourceFidelity, right: &SourceFidelity) -> Self {
        let (before, after) = (left.unrepresented(), right.unrepresented());
        Self {
            annotations_changed: left.annotations != right.annotations,
            retained_records_changed: left.retained_records() != right.retained_records(),
            unrepresented_added: after.difference(&before).copied().collect(),
            unrepresented_removed: before.difference(&after).copied().collect(),
        }
    }

    fn is_empty(&self) -> bool {
        !self.annotations_changed
            && !self.retained_records_changed
            && self.unrepresented_added.is_empty()
            && self.unrepresented_removed.is_empty()
    }
}

impl Serialize for FidelitySummary {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_none(),
            Self::OnlyLeft | Self::OnlyRight => {
                let mut state = serializer.serialize_struct("FidelityPresence", 1)?;
                state.serialize_field(
                    "present",
                    if matches!(self, Self::OnlyLeft) {
                        "left_only"
                    } else {
                        "right_only"
                    },
                )?;
                state.end()
            }
            Self::Both(diff) => {
                let mut state = serializer.serialize_struct("FidelityComparison", 3)?;
                state.serialize_field("present", "both")?;
                state.serialize_field("different", &!diff.is_empty())?;
                state.serialize_field("diff", diff)?;
                state.end()
            }
        }
    }
}

pub(super) fn fidelity_diff(
    left: Option<&SourceFidelity>,
    right: Option<&SourceFidelity>,
) -> FidelitySummary {
    match (left, right) {
        (Some(left), Some(right)) => FidelitySummary::Both(FidelityDiff::between(left, right)),
        (Some(_), None) => FidelitySummary::OnlyLeft,
        (None, Some(_)) => FidelitySummary::OnlyRight,
        (None, None) => FidelitySummary::None,
    }
}

pub(super) fn fidelity_differs(summary: &FidelitySummary) -> bool {
    match summary {
        FidelitySummary::None => false,
        FidelitySummary::OnlyLeft | FidelitySummary::OnlyRight => true,
        FidelitySummary::Both(diff) => !diff.is_empty(),
    }
}

pub(super) fn print_fidelity_summary(summary: &FidelitySummary) {
    let diff = match summary {
        FidelitySummary::None => return,
        FidelitySummary::OnlyLeft => {
            println!("  source fidelity: present on left only (not comparable)");
            return;
        }
        FidelitySummary::OnlyRight => {
            println!("  source fidelity: present on right only (not comparable)");
            return;
        }
        FidelitySummary::Both(diff) => diff,
    };
    if diff.is_empty() {
        println!("  source fidelity: identical");
        return;
    }
    println!("  source fidelity:");
    if diff.annotations_changed {
        println!("    annotations changed");
    }
    if diff.retained_records_changed {
        println!("    retained records changed");
    }
    if !diff.unrepresented_added.is_empty() {
        println!(
            "    unrepresented added: {}",
            render_classes(&diff.unrepresented_added)
        );
    }
    if !diff.unrepresented_removed.is_empty() {
        println!(
            "    unrepresented removed: {}",
            render_classes(&diff.unrepresented_removed)
        );
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Outputs<'a> {
    None,
    Planned(&'a [String]),
    Written(&'a [WrittenOutput]),
}

/// One file a command wrote.
#[derive(Debug, Serialize)]
pub(crate) struct WrittenOutput {
    path: String,
    /// `cad` for an output of the encode, `companion` for a file that such an
    /// output names, `decode_sidecar` for the decode sidecar beside a CADIR
    /// output.
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    entities: Option<usize>,
}

impl WrittenOutput {
    pub(crate) fn of(artifact: &EmittedArtifact) -> Vec<Self> {
        let EmittedArtifact::File { written, sidecar } = artifact else {
            return Vec::new();
        };
        let mut outputs = written
            .iter()
            .map(|file| Self {
                path: file.path.display().to_string(),
                kind: if file.companion { "companion" } else { "cad" },
                sha256: Some(file.sha256.to_string()),
                entities: (!file.companion).then_some(file.entities),
            })
            .collect::<Vec<_>>();
        if let SidecarPersistOutcome::Wrote(path) = sidecar {
            outputs.push(Self {
                path: path.display().to_string(),
                kind: "decode_sidecar",
                sha256: None,
                entities: None,
            });
        }
        outputs
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CommandReportBody<'a> {
    Ok {
        load: crate::application::document::LoadReports<'a>,
        check_report: Option<&'a ValidationReport>,
        export: Option<&'a ExportReport>,
        dry_run: bool,
        outputs: Outputs<'a>,
        edit: Option<&'a serde_json::Value>,
    },
    Refused(
        &'a ConversionRefusal,
        Option<crate::application::document::LoadReports<'a>>,
        bool,
    ),
    Failed(&'a str, bool),
}

/// Reports completed by a command.
#[derive(Serialize)]
pub(super) struct Reports<'a> {
    #[serde(flatten)]
    load: crate::application::document::LoadReports<'a>,
    check_report: Option<&'a ValidationReport>,
    export: Option<&'a ExportReport>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    dry_run: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    planned_outputs: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    written_outputs: Option<&'a [WrittenOutput]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edit: Option<&'a serde_json::Value>,
}

impl CommandReportBody<'_> {
    pub(super) fn payload(&self) -> Payload<'_, Reports<'_>> {
        match self {
            Self::Ok {
                load,
                check_report,
                export,
                dry_run,
                outputs,
                edit,
            } => Payload::Ok(Reports {
                load: *load,
                check_report: *check_report,
                export: *export,
                dry_run: *dry_run,
                planned_outputs: match outputs {
                    Outputs::Planned(paths) => Some(paths),
                    Outputs::None | Outputs::Written(_) => None,
                },
                written_outputs: match outputs {
                    Outputs::Written(files) => Some(files),
                    Outputs::None | Outputs::Planned(_) => None,
                },
                edit: *edit,
            }),
            Self::Refused(refusal, load, dry_run) => {
                let reports = refusal.evidence().reports;
                Payload::Refused(
                    Reports {
                        load: load.unwrap_or(crate::application::document::LoadReports {
                            decode_report: reports.decode,
                            read_report: None,
                            sidecar_stale: None,
                            simulation: None,
                        }),
                        check_report: reports.check,
                        export: reports.export,
                        dry_run: *dry_run,
                        planned_outputs: None,
                        written_outputs: None,
                        edit: None,
                    },
                    refusal,
                )
            }
            Self::Failed(message, dry_run) => Payload::Failed(
                Reports {
                    load: crate::application::document::LoadReports {
                        decode_report: None,
                        read_report: None,
                        sidecar_stale: None,
                        simulation: None,
                    },
                    check_report: None,
                    export: None,
                    dry_run: *dry_run,
                    planned_outputs: None,
                    written_outputs: None,
                    edit: None,
                },
                message,
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReportCommand {
    Inspect,
    Dump,
    Check,
    Convert,
    Edit,
    Diff,
    Measure,
    Query,
    Formats,
    Dialects,
    Repro,
}

impl ReportCommand {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Inspect => "inspect",
            Self::Dump => "dump",
            Self::Check => "check",
            Self::Convert => "convert",
            Self::Edit => "edit",
            Self::Diff => "diff",
            Self::Measure => "measure",
            Self::Query => "query",
            Self::Formats => "formats",
            Self::Dialects => "dialects",
            Self::Repro => "repro",
        }
    }
}

fn generator() -> String {
    format!(
        "cadmpeg {}+g{}",
        env!("CARGO_PKG_VERSION"),
        env!("CADMPEG_BUILD_GIT")
    )
}

pub(crate) fn print_export_emission(
    writer: &mut impl Write,
    emission: &ExportEmission,
    full: FullReport<'_>,
) -> io::Result<()> {
    let mut writer = io::BufWriter::new(writer);
    match &emission.artifact {
        EmittedArtifact::File { written, sidecar } => {
            match sidecar {
                SidecarPersistOutcome::Wrote(sidecar) => {
                    writeln!(writer, "wrote decode sidecar {}", sidecar.display())?;
                }
                SidecarPersistOutcome::RemovedStale(sidecar) => {
                    writeln!(writer, "removed stale decode sidecar {}", sidecar.display())?;
                }
                SidecarPersistOutcome::Absent => {}
            }
            for file in written.iter().filter(|file| !file.companion) {
                writeln!(
                    writer,
                    "wrote {} ({} entities, sha256 {})",
                    file.path.display(),
                    file.entities,
                    file.sha256
                )?;
            }
            let companions = written.iter().filter(|file| file.companion);
            let mut folders = std::collections::BTreeMap::new();
            for folder in companions.filter_map(|file| file.path.parent()) {
                *folders.entry(folder).or_insert(0_usize) += 1;
            }
            for (folder, count) in folders {
                writeln!(writer, "wrote {count} file(s) in {}", folder.display())?;
            }
        }
        EmittedArtifact::StdoutWithoutSidecar => {
            writeln!(
                writer,
                "note: CADIR written to stdout cannot carry its decode-fidelity sidecar"
            )?;
        }
        EmittedArtifact::Stdout => {}
    }
    write_export_notes(&mut writer, &emission.report, full)?;
    writer.flush()
}

pub(crate) fn print_dry_run(
    writer: &mut impl Write,
    report: &ExportReport,
    outputs: &[std::path::PathBuf],
    full: FullReport<'_>,
) -> io::Result<()> {
    let mut writer = io::BufWriter::new(writer);
    if outputs.is_empty() {
        writeln!(writer, "planned output: none")?;
    } else {
        for output in outputs {
            writeln!(writer, "planned output {}", output.display())?;
        }
    }
    write_export_notes(&mut writer, report, full)?;
    writer.flush()
}

fn write_export_notes(
    writer: &mut impl Write,
    report: &ExportReport,
    full: FullReport<'_>,
) -> io::Result<()> {
    if let Some(cause) = report.synthesis_cause() {
        writeln!(
            writer,
            "note: {} file synthesized from the document; {cause}",
            report.format()
        )?;
    }
    if !full.verbose() {
        return listing::write_summary(
            writer,
            &format!("{} export losses", report.format()),
            report.losses.iter().map(|loss| loss.severity),
        );
    }
    if !report.losses.is_empty() {
        writeln!(writer, "{} export losses:", report.format())?;
        if write_losses(writer, &report.losses)? {
            listing::write_full_report(writer, full)?;
        }
    }
    Ok(())
}

/// The outcome a command report states, which the exit status follows:
/// `ok` exits 0, `refused` 1, and `failed` 2.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum CommandStatus {
    Ok,
    Refused,
    Failed,
}

pub(crate) trait ReportBody: Serialize {}

impl ReportBody for Reports<'_> {}
impl ReportBody for serde_json::Value {}
impl<T: ReportBody + ?Sized> ReportBody for &T {}

pub(crate) enum Payload<'a, P: ReportBody> {
    Ok(P),
    Refused(P, &'a ConversionRefusal),
    Failed(P, &'a str),
}

impl<P: ReportBody> Serialize for Payload<'_, P> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Fields<'a, P> {
            status: CommandStatus,
            refusal: Option<crate::application::refusal::RefusalReport<'a>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            error: Option<&'a str>,
            #[serde(flatten)]
            payload: P,
        }
        let fields = match self {
            Self::Ok(payload) => Fields {
                status: CommandStatus::Ok,
                refusal: None,
                error: None,
                payload,
            },
            Self::Refused(payload, refusal) => Fields {
                status: if refusal.exit_code() == 1 {
                    CommandStatus::Refused
                } else {
                    CommandStatus::Failed
                },
                refusal: Some(refusal.report()),
                error: None,
                payload,
            },
            Self::Failed(payload, message) => Fields {
                status: CommandStatus::Failed,
                refusal: None,
                error: Some(message),
                payload,
            },
        };
        fields.serialize(serializer)
    }
}

cadmpeg_core::named_optional_field!(deserialize_input_format, String, "input_format");
cadmpeg_core::named_optional_field!(deserialize_max_input_bytes, u64, "max_input_bytes");

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub(crate) struct CheckReplay {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_input_format"
    )]
    pub(crate) input_format: Option<String>,
    #[serde(default)]
    pub(crate) container_only: bool,
    #[serde(default)]
    pub(crate) no_salvage: bool,
    pub(crate) limits: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_max_input_bytes"
    )]
    pub(crate) max_input_bytes: Option<u64>,
}

#[derive(Serialize)]
struct CommandReport<'a, P: ReportBody> {
    ir_version: cadmpeg_ir::document::IrVersion,
    command: ReportCommand,
    generator: String,
    #[serde(flatten)]
    payload: &'a Payload<'a, P>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_path: Option<std::path::PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_sha256: Option<cadmpeg_ir::hash::digest::Sha256Digest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decode_options: Option<&'a CheckReplay>,
}

impl<'a, P: ReportBody> CommandReport<'a, P> {
    fn new(command: ReportCommand, payload: &'a Payload<'a, P>) -> Self {
        Self {
            ir_version: cadmpeg_ir::document::IrVersion,
            command,
            generator: generator(),
            input_path: None,
            input_sha256: None,
            decode_options: None,
            payload,
        }
    }
}

pub(crate) fn command_report_json<P: ReportBody>(
    command: ReportCommand,
    payload: P,
) -> Result<String> {
    payload_report_json(command, &Payload::Ok(payload))
}

pub(crate) fn payload_report_json<P: ReportBody>(
    command: ReportCommand,
    payload: &Payload<'_, P>,
) -> Result<String> {
    Ok(cadmpeg_ir::hash::finite_json::to_canonical_json_string(
        &CommandReport::new(command, payload),
    )?)
}

pub(crate) fn write_payload_report<P: ReportBody>(
    input: &Path,
    output: Option<&ReportDestination>,
    command: ReportCommand,
    payload: &Payload<'_, P>,
    replay: Option<&CheckReplay>,
) -> Result<()> {
    let Some(output) = output else {
        return Ok(());
    };
    let mut report = CommandReport::new(command, payload);
    if command == ReportCommand::Check
        && !crate::standard_input::is_spooled(input)
        && match payload {
            Payload::Ok(_) => true,
            Payload::Refused(_, refusal) => refusal.evidence().reports.check.is_some(),
            Payload::Failed(..) => false,
        }
    {
        report.input_path = Some(std::fs::canonicalize(input)?);
        report.input_sha256 = Some(crate::application::artifact_store::hash_file(input)?);
        report.decode_options = replay;
    }
    write_report_text(input, output, &report)
}

fn write_report_text<P: ReportBody>(
    input: &Path,
    output: &ReportDestination,
    report: &CommandReport<'_, P>,
) -> Result<()> {
    let mut bytes = Vec::new();
    cadmpeg_core::finite_json::write_pretty_json_erased(
        None,
        cadmpeg_core::finite_json::JsonFloats::Canonical,
        None,
        &mut bytes,
        &|serializer| report.serialize(serializer),
    )
    .map_err(cadmpeg_ir::hash::finite_json::CanonicalJsonError::from)?;
    bytes.push(b'\n');
    match output {
        ReportDestination::Stdout => {
            let mut stdout = io::stdout().lock();
            stdout.write_all(&bytes)?;
            stdout.flush()?;
        }
        ReportDestination::File(file) => {
            file.write_with(input, |writer| Ok(writer.write_all(&bytes)?))?;
            eprintln!("wrote report {}", file.path.display());
        }
    }
    Ok(())
}

pub(super) fn print_id_delta(label: &str, ids: &[String]) {
    const MAX: usize = 8;
    if ids.is_empty() {
        return;
    }
    let more = ids.len().checked_sub(MAX);
    let shown = ids
        .iter()
        .take(MAX)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if let Some(more) = more.filter(|more| *more > 0) {
        println!("      {label}: {shown} (+{more} more)");
    } else {
        println!("      {label}: {shown}");
    }
}

pub(crate) fn print_decode_report(
    writer: &mut impl Write,
    report: &DecodeReport,
    full: FullReport<'_>,
) -> io::Result<()> {
    let mut writer = io::BufWriter::new(writer);
    writeln!(
        writer,
        "decode report ({}): depth={}, geometry_transferred={}",
        report.format(),
        report.depth(),
        report.geometry_transferred()
    )?;
    let dialects = crate::reporting::dialect_lines(report.dialects()).map_err(io::Error::other)?;
    for line in listing::collapse_repeats(dialects) {
        writeln!(writer, "{line}")?;
    }
    if !full.verbose() {
        listing::write_summary(
            &mut writer,
            "losses",
            report.losses.iter().map(|loss| loss.severity),
        )?;
        if !report.notes.is_empty() {
            writeln!(
                writer,
                "notes: {}; --verbose lists them",
                report.notes.len()
            )?;
        }
        return writer.flush();
    }
    let mut shortened = false;
    if !report.losses.is_empty() {
        writeln!(writer, "losses:")?;
        shortened |= write_losses(&mut writer, &report.losses)?;
    }
    for note in &report.notes {
        shortened |= listing::write_note(&mut writer, note)?;
    }
    if shortened {
        listing::write_full_report(&mut writer, full)?;
    }
    writer.flush()
}

fn write_losses(writer: &mut impl Write, losses: &[LossNote]) -> io::Result<bool> {
    listing::write_entries(
        writer,
        losses.iter().map(|loss| Entry {
            severity: loss.severity,
            label: format!(
                "[{}/{}] {}",
                loss.severity,
                loss.code.category(),
                cadmpeg_ir::report::strictness::code_name(&loss.code)
            ),
            message: &loss.message,
            entity: None,
        }),
        "note",
    )
}

pub(crate) fn print_check_report(
    writer: &mut impl Write,
    report: &ValidationReport,
    full: FullReport<'_>,
) -> io::Result<()> {
    let mut writer = io::BufWriter::new(writer);
    write!(
        writer,
        "check: {}",
        if report.is_ok() { "OK" } else { "FAILED" }
    )?;
    let coverage = &report.coverage;
    if !coverage.is_complete() {
        let skipped = coverage
            .excluded_classes
            .iter()
            .map(ToString::to_string)
            .chain(coverage.omitted.iter().map(ToString::to_string))
            .chain(
                coverage
                    .skipped_native
                    .iter()
                    .map(|id| format!("native.{id}")),
            )
            .collect::<Vec<_>>();
        write!(writer, " (partial — not checked: {})", skipped.join(", "))?;
    }
    writeln!(
        writer,
        " ({} error(s), {} warning(s))",
        report.error_count(),
        report.warning_count()
    )?;
    if full.verbose() {
        for (kind, count) in &report.entity_counts {
            if *count > 0 {
                writeln!(writer, "  {kind}: {count}")?;
            }
        }
    } else {
        let kinds = report
            .entity_counts
            .values()
            .filter(|count| **count > 0)
            .count();
        let total: usize = report.entity_counts.values().sum();
        writeln!(writer, "  entities: {total} in {kinds} kind(s)")?;
    }
    let shortened = listing::write_entries(
        &mut writer,
        report.findings.iter().map(|finding| Entry {
            severity: finding.severity,
            label: format!("[{}/{}] {}", finding.severity, finding.check, finding.rule),
            message: &finding.message,
            entity: Some(finding.entity.as_deref().unwrap_or("-")),
        }),
        "finding",
    )?;
    if shortened {
        listing::write_full_report(&mut writer, full)?;
    }
    writer.flush()
}

#[derive(Clone, Copy)]
pub(crate) struct FailureOptions<'a> {
    pub(crate) output: Option<&'a ReportDestination>,
    pub(crate) command: ReportCommand,
    pub(crate) json: bool,
    pub(crate) verbose: bool,
    pub(crate) dry_run: bool,
    pub(crate) replay: Option<&'a CheckReplay>,
    pub(crate) refusal_payload: Option<&'a serde_json::Value>,
}

impl<'a> FailureOptions<'a> {
    pub(crate) const fn new(output: Option<&'a ReportDestination>, command: ReportCommand) -> Self {
        Self {
            output,
            command,
            json: false,
            verbose: false,
            dry_run: false,
            replay: None,
            refusal_payload: None,
        }
    }
}

pub(crate) fn report_failure<T>(
    result: CommandResult<T>,
    input: &Path,
    options: FailureOptions<'_>,
) -> CommandResult<T> {
    let FailureOptions {
        output,
        command,
        json,
        verbose,
        dry_run,
        replay,
        refusal_payload,
    } = options;
    let full = FullReport::of(output, verbose);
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
                        replay,
                    );
                }
            }
            return;
        };
        let reports = refusal.evidence().reports;
        match command {
            ReportCommand::Convert | ReportCommand::Edit => {
                let mut stderr = io::stderr();
                let diagnostics = (|| -> io::Result<()> {
                    if let Some(report) = reports.decode {
                        print_decode_report(&mut stderr, report, full)?;
                        writeln!(stderr)?;
                    }
                    if let Some(report) = reports.check {
                        print_check_report(&mut stderr, report, full)?;
                    }
                    Ok(())
                })();
                if let Err(error) = diagnostics {
                    eprintln!("warning: could not write command diagnostics: {error}");
                }
            }
            ReportCommand::Check if !json => {
                if let Some(report) = reports.check {
                    if let Err(error) = print_check_report(&mut io::stdout(), report, full) {
                        eprintln!("warning: could not write check diagnostics: {error}");
                    }
                }
            }
            _ => {}
        }
        if let Some(payload) = refusal_payload {
            write_refusal(
                input,
                output,
                command,
                &Payload::Refused(payload, refusal),
                json,
                replay,
            );
        } else {
            write_refusal(
                input,
                output,
                command,
                &CommandReportBody::Refused(refusal, error.load_reports(), dry_run).payload(),
                json,
                replay,
            );
        }
    })
}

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

pub(crate) const REPORT_ON_STDOUT_ADVICE: &str =
    "pass --json to write the report to standard output instead of the text";

pub(crate) fn report_destination_refused(error: &anyhow::Error) -> ApplicationError {
    anyhow::Error::new(ReportDestinationRefused(format!("{error:#}"))).into()
}

#[derive(Debug)]
struct ReportDestinationRefused(String);

pub(crate) fn dialect_lines(
    dialects: Option<&cadmpeg_core::dialect::DialectLayers>,
) -> Result<Vec<String>, RegistryLoadError> {
    let Some(dialects) = dialects else {
        return Ok(Vec::new());
    };
    let DialectProvenance {
        id,
        read,
        write_targets,
        ..
    } = dialect_provenance(dialects)?;
    let id = id.as_str().to_owned();

    let mut clauses = Vec::new();
    if let Some(read) = read {
        clauses.push(format!("read {read}"));
    }
    if !write_targets.is_empty() {
        let targets = write_targets
            .iter()
            .map(|target| suffix(target.id.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        clauses.push(format!("write targets {targets}"));
    }
    let primary = if clauses.is_empty() {
        format!("dialect: {id}")
    } else {
        format!("dialect: {id} — {}", clauses.join(", "))
    };
    let mut carried: Vec<(&str, usize)> = Vec::new();
    for layer in dialects.iter().skip(1) {
        let dialect = layer.dialect().as_str();
        match carried.iter_mut().find(|(seen, _)| *seen == dialect) {
            Some((_, count)) => *count += 1,
            None => carried.push((dialect, 1)),
        }
    }
    Ok(std::iter::once(primary)
        .chain(carried.into_iter().map(|(dialect, count)| match count {
            1 => format!("dialect: {dialect}"),
            count => format!("dialect: {dialect} ({count} instances)"),
        }))
        .collect())
}

fn suffix(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, rest)| rest)
}

pub(crate) type CommandResult<T> = std::result::Result<T, ApplicationError>;

impl std::fmt::Display for ReportDestinationRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReportDestinationRefused {}

pub(crate) fn write_refusal<P: crate::reporting::ReportBody>(
    input: &Path,
    output: Option<&ReportDestination>,
    command: ReportCommand,
    payload: &Payload<'_, P>,
    json: bool,
    replay: Option<&CheckReplay>,
) {
    let name = command.name();
    if let Err(error) =
        crate::reporting::write_payload_report(input, output, command, payload, replay)
    {
        eprintln!("warning: could not write {name} refusal report: {error:#}; preserving the original refusal");
    }
    if json {
        match crate::reporting::payload_report_json(command, payload) {
            Ok(report) => println!("{report}"),
            Err(error) => eprintln!("warning: could not serialize {name} refusal report: {error:#}; preserving the original refusal"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FidelityDiff;
    use cadmpeg_core::decode::ArenaClass;
    use cadmpeg_core::serde_erase::json;

    struct RootRefused;

    impl cadmpeg_ir::codec::write::EncoderBackend for RootRefused {
        const FORMAT: cadmpeg_ir::ids::FormatId = cadmpeg_ir::format_id!("cadir");
        const NAME: &'static str = "CADIR";
        const DEMAND: cadmpeg_core::decode::DecodeDemand =
            cadmpeg_core::decode::DecodeDemand::at(cadmpeg_core::decode::DecodeDepth::Design);
        const REUSES_SOURCE: bool = false;
        const EDIT_SUPPORT: cadmpeg_ir::codec::write::EditSupport =
            cadmpeg_ir::codec::write::EditSupport::EvaluatedOnly;
        const DEFINITION_PER_FILE: bool = true;
        type Target = cadmpeg_ir::codec::write::target::DialectFree;
        const TARGET: Self::Target = cadmpeg_ir::codec::write::target::DialectFree;

        fn plan_resolved(
            &self,
            _: &cadmpeg_core::decode::DecodeContext<'_>,
            _token: cadmpeg_ir::native::NativeToken,
            input: cadmpeg_ir::codec::write::EncodeInput<'_>,
            (): (),
        ) -> Result<cadmpeg_ir::codec::write::ExportBody, cadmpeg_core::CodecError> {
            let root = input
                .ir()
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.is_root());
            if root.is_some_and(|root| root.id.as_str().ends_with("#root")) {
                return Err(cadmpeg_core::CodecError::malformed("the root is refused"));
            }
            Ok(cadmpeg_ir::codec::write::ExportBody::synthesized(
                b"part".to_vec(),
                input.ir(),
                cadmpeg_ir::codec::write::ArenaCoverage::Complete,
                cadmpeg_ir::codec::write::NativeDispositions::written(),
            ))
        }
    }

    #[test]
    fn an_output_that_is_not_written_is_not_reported_as_written() {
        use cadmpeg_ir::codec::write::{EncodeInput, Encoder, OutputNames, Outputs};
        use cadmpeg_ir::hash::digest::Sha256Digest;
        use sha2::Digest;

        let ir = crate::test_support::two_file_assembly();
        let dir = tempfile::tempdir().unwrap();
        let name = |name: &str| cadmpeg_core::text::NonBlankString::new(name).unwrap();
        let definitions = &ir.model.product_definitions;
        let names = OutputNames::from([
            (definitions[0].id.clone(), name("assembly.out")),
            (definitions[1].id.clone(), name("part.out")),
        ]);
        let plan = RootRefused
            .plan(EncodeInput::new(&ir, None).with_outputs(Outputs::Named(&names)))
            .unwrap();
        let censuses = plan.censuses().to_vec();
        assert_eq!(censuses.len(), 1);
        let destination = dir.path().join("assembly.out");
        let emission = crate::transcoder::emit_export_plan(
            plan,
            cadmpeg_registry::Format::Cadir,
            &crate::transcoder::ResolvedDestination::File(destination.clone()),
            &crate::application::document::LoadOrigin::Neutral,
            None,
        )
        .unwrap();
        assert!(!destination.exists());
        assert!(emission
            .report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "output.unwritten"));
        let mut printed = Vec::new();
        super::print_export_emission(&mut printed, &emission, super::FullReport::default())
            .unwrap();
        let printed = String::from_utf8(printed).unwrap();
        let part = dir.path().join("part.out");
        let digest = Sha256Digest::from_bytes(sha2::Sha256::digest(b"part").into());
        let wrote: Vec<&str> = printed
            .lines()
            .filter(|line| line.starts_with("wrote "))
            .collect();
        assert_eq!(
            wrote,
            [format!(
                "wrote {} ({} entities, sha256 {digest})",
                part.display(),
                censuses[0].total()
            )],
            "{printed}"
        );
    }

    #[test]
    fn a_fidelity_diff_names_the_classes_that_became_or_ceased_to_be_unrepresented() {
        use cadmpeg_ir::hash::digest::Sha256Digest;
        use cadmpeg_ir::{RetainedBytes, RetainedSourceRecord, SourceFidelity, StreamName};

        let retained = |classes: &[ArenaClass]| {
            let mut fidelity = SourceFidelity::new(Sha256Digest::digest(b""));
            fidelity
                .insert_retained_record(
                    cadmpeg_ir::ids::UnknownId::mint("test:source:part#1").unwrap(),
                    RetainedSourceRecord::from_bytes(
                        StreamName::try_from("part".to_owned()).unwrap(),
                        0,
                        RetainedBytes::Inline {
                            data: vec![1].into(),
                        },
                    )
                    .unwrap()
                    .with_untyped(classes.iter().copied()),
                )
                .unwrap();
            fidelity
        };
        let left = retained(&[ArenaClass::Model]);
        let right = retained(&[ArenaClass::Design]);
        let diff = FidelityDiff::between(&left, &right);
        assert!(!diff.is_empty());
        assert_eq!(
            json::to_value(&diff).unwrap(),
            cadmpeg_core::json!({
                "annotations_changed": false,
                "retained_records_changed": true,
                "unrepresented_added": ["design"],
                "unrepresented_removed": ["model"]
            })
        );
        assert!(FidelityDiff::between(&left, &left).is_empty());
    }

    #[test]
    fn listing_verbose_flag_is_scoped_to_each_call() {
        use cadmpeg_ir::report::decode::DecodeReport;
        use cadmpeg_ir::report::loss::LossNote;
        use cadmpeg_ir::report::Severity;

        let report = DecodeReport::of_cadir_read(
            vec![LossNote::new(
                cadmpeg_ir::source_fidelity::sidecar_stale_kind(),
                "synthetic loss message",
            )
            .with_severity(Severity::Warning)],
            cadmpeg_core::decode::DecodeDepth::Design,
        );
        let handles: Vec<_> = [true, false]
            .into_iter()
            .map(|verbose| {
                let report = report.clone();
                std::thread::spawn(move || {
                    let mut out = Vec::new();
                    super::print_decode_report(
                        &mut out,
                        &report,
                        super::FullReport::of(None, verbose),
                    )
                    .unwrap();
                    (verbose, String::from_utf8(out).unwrap())
                })
            })
            .collect();
        for handle in handles {
            let (verbose, text) = handle.join().unwrap();
            if verbose {
                assert!(
                    text.contains("synthetic loss message"),
                    "expected verbose listing, got:\n{text}"
                );
            } else {
                assert!(
                    text.contains("--verbose lists them"),
                    "expected summary line, got:\n{text}"
                );
            }
        }
    }
}
