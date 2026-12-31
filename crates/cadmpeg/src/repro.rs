// SPDX-License-Identifier: Apache-2.0
//! Command wrappers for the reproduction library.
use crate::application::{
    artifact_store::{FileDestination, ReportDestination},
    refusal::{ApplicationError, ConversionRefusal},
};
use crate::reporting::{
    command_report_json, payload_report_json, write_payload_report, Payload, ReportBody,
    ReportCommand,
};
use anyhow::{bail, Context, Result};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::report::check::{Finding, ValidationReport};
use cadmpeg_registry::{
    repro::{check, cut, shrink, Bundle, CutOptions, Signature},
    InputCatalog,
};
use clap::Args;
use std::cell::Cell;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// resource-cap: MAX_REPRO_INPUT_BYTES = N
const MAX_REPRO_INPUT_BYTES: u64 = 256 * 1024 * 1024;

/// The file `repro` writes the bundle to.
#[derive(Debug, Args)]
struct BundleDestination {
    /// Bundle destination.
    #[arg(short, long, value_name = "FILE")]
    output: PathBuf,
    /// Replace an existing bundle file.
    #[arg(long)]
    force: bool,
}

/// Select a finding from a persisted command report.
#[derive(Debug, Args)]
pub(crate) struct ReproArgs {
    /// Command report written by `check --report`.
    #[arg(long, value_name = "FILE")]
    report: PathBuf,
    /// Zero-based finding index: the `index` column of
    /// `cadmpeg query findings REPORT`.
    #[arg(long, value_name = "INDEX")]
    finding: usize,
    #[command(flatten)]
    bundle: BundleDestination,
    /// Return an error after writing a bundle that needs more context.
    #[arg(long)]
    require_reproduction: bool,
    /// Reduce the written fragment while its check still reproduces the
    /// finding signature. Reduction stops when the time budget ends. The
    /// result is not guaranteed to be minimal. Shrinking does not make the
    /// fragment anonymous.
    #[arg(long)]
    shrink: bool,
    /// Seconds `--shrink` may run. The value is a finite number greater than
    /// 0. When omitted, `--shrink` uses 10 seconds.
    #[arg(
        long,
        requires = "shrink",
        value_name = "SECS",
        value_parser = parse_shrink_budget,
        default_value = "10",
        allow_negative_numbers = true
    )]
    shrink_budget: f64,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
}

fn parse_shrink_budget(text: &str) -> Result<f64, String> {
    crate::parse_f64(
        text,
        |seconds| {
            (seconds > 0.0 && Duration::try_from_secs_f64(seconds).is_ok()).then_some(seconds)
        },
        "a number of seconds greater than 0 in the time budget range",
    )
}

pub(super) fn replay_decode_options(
    report: &serde_json::Value,
) -> Result<(
    cadmpeg_ir::codec::DecodeOptions,
    Option<cadmpeg_registry::ForcedInput>,
)> {
    let Some(value) = report.get("decode_options") else {
        return Ok((cadmpeg_ir::codec::DecodeOptions::default(), None));
    };
    let replay: crate::reporting::CheckReplay =
        json::from_value(value.clone()).context("parsing report decode_options")?;
    let profile = crate::LimitProfile::parse(&replay.limits)
        .with_context(|| format!("unknown limits profile {:?} in check report", replay.limits))?;
    let demand = if replay.container_only {
        cadmpeg_core::decode::DecodeDemand::at(cadmpeg_core::decode::DecodeDepth::Container)
    } else {
        cadmpeg_core::decode::DecodeDemand::everything()
    };
    let options = crate::DecodePolicyArgs {
        no_salvage: replay.no_salvage,
        limits: crate::LimitArgs {
            profile,
            max_input_bytes: replay.max_input_bytes,
        },
    }
    .options_for(demand);
    let forced = match replay.input_format.as_deref() {
        Some(name) => Some(
            cadmpeg_registry::forced_input(name)
                .map_err(anyhow::Error::from)?
                .with_context(|| format!("unknown input_format {name:?} in check report"))?,
        ),
        None => None,
    };
    Ok((options, forced))
}

pub(crate) fn run(inputs: &InputCatalog, args: &ReproArgs) -> Result<()> {
    let destination = FileDestination::new(args.bundle.output.clone(), args.bundle.force);
    destination.check(&args.report)?;
    let text =
        crate::application::artifact_store::read_bounded_text(&args.report, MAX_REPRO_INPUT_BYTES)
            .map_err(|error| crate::application::artifact_store::read_error(&args.report, error))?;
    let report: serde_json::Value = serde_json::from_str(&text)?;
    let finding: Finding = json::from_value(
        report["check_report"]["findings"]
            .get(args.finding)
            .context("finding index is outside the report")?
            .clone(),
    )?;
    let input = report["input_path"].as_str().context(
        "the report has no input_path; run check --report on a file with the current build",
    )?;
    let input_path = Path::new(input);
    let (decode_options, forced) = replay_decode_options(&report)?;
    if let Some(expected) = report.get("input_sha256") {
        let expected: cadmpeg_ir::hash::digest::Sha256Digest =
            json::from_value(expected.clone()).context("parsing report input_sha256")?;
        let actual = crate::application::artifact_store::hash_file(input_path)?;
        if actual != expected {
            bail!(
                "input {} changed since check --report recorded sha256 {expected} (now {actual})",
                input_path.display()
            );
        }
    }
    let document = crate::loader::load_artifact(inputs, input_path, &decode_options, forced)?;
    let mut bundle = cut(document.ir(), &finding, &CutOptions::default())?;
    let summary = if args.shrink {
        Some(shrink_bundle(&mut bundle, &finding, args.shrink_budget)?)
    } else {
        None
    };
    destination.write(&args.report, &bundle_bytes(&bundle)?)?;
    if let Some(reason) = &bundle.incomplete_reason {
        eprintln!("bundle written; incomplete: {reason}");
    }
    if args.json {
        let text = command_report_json(
            ReportCommand::Repro,
            &ReproReport {
                bundle: args.bundle.output.display().to_string(),
                incomplete_reason: bundle.incomplete_reason.as_deref(),
                shrink: summary.as_ref(),
            },
        )?;
        writeln!(std::io::stdout().lock(), "{text}")?;
    } else if let Some(summary) = &summary {
        write_shrink_summary(summary)?;
    }
    if args.require_reproduction {
        if bundle.incomplete_reason.is_some() {
            bail!("bundle requires more context to reproduce its selected finding");
        }
        if summary.is_some_and(|summary| !summary.reproduced) {
            bail!("the shrunk fragment does not reproduce the selected finding");
        }
    }
    Ok(())
}

/// The `repro` body of a command report.
#[derive(serde::Serialize)]
struct ReproReport<'a> {
    /// The bundle file the command wrote.
    bundle: String,
    /// Why the bundle needs more context to reproduce its finding.
    incomplete_reason: Option<&'a str>,
    /// The `--shrink` summary; absent without `--shrink`.
    shrink: Option<&'a ShrinkSummary>,
}

impl ReportBody for ReproReport<'_> {}

#[derive(serde::Serialize)]
struct ShrinkSummary {
    original_bytes: u64,
    shrunk_bytes: u64,
    original_records: u64,
    shrunk_records: u64,
    /// A finding of the shrunk fragment has the selected finding's rule and
    /// signature.
    reproduced: bool,
    /// The entity of the selected finding.
    finding_entity: Option<String>,
    /// The entity of the reproducing finding in the shrunk fragment.
    reproduced_entity: Option<String>,
    /// Findings of the shrunk fragment whose signature the unshrunk fragment
    /// does not report.
    new_findings: Vec<String>,
    budget_seconds: f64,
    /// Reduction stopped because the time budget ended.
    budget_exhausted: bool,
}

fn bundle_bytes(bundle: &Bundle) -> Result<Vec<u8>> {
    let mut bytes = cadmpeg_ir::hash::finite_json::to_canonical_json_string(bundle)?.into_bytes();
    bytes.push(b'\n');
    Ok(bytes)
}

fn record_count(bundle: &Bundle) -> Result<u64> {
    bundle.manifest.iter().try_fold(0u64, |total, entry| {
        total
            .checked_add(entry.rows)
            .context("fragment record count overflows")
    })
}

fn shrink_bundle(
    bundle: &mut Bundle,
    finding: &Finding,
    budget_seconds: f64,
) -> Result<ShrinkSummary> {
    let original_records = record_count(bundle)?;
    let original_bytes = u64::try_from(bundle_bytes(bundle)?.len())?;
    let budget = Duration::try_from_secs_f64(budget_seconds)
        .context("shrink budget is outside the time range")?;
    let signature = bundle.signature.clone();
    let before: Vec<Signature> = check(bundle)
        .iter()
        .map(|finding| Signature::new(finding, signature.codec.clone(), signature.stage))
        .collect();
    let start = Instant::now();
    let exhausted = Cell::new(false);
    let ended = || {
        let ended = start.elapsed() >= budget;
        exhausted.set(exhausted.get() || ended);
        ended
    };
    let shrunk = shrink(bundle, &signature, Duration::MAX, &ended);
    let after = check(&shrunk);
    let reproducing = after
        .iter()
        .find(|candidate| candidate.rule == finding.rule && signature.reproduces(candidate));
    let new_findings = after
        .iter()
        .filter(|candidate| {
            let candidate = Signature::new(candidate, signature.codec.clone(), signature.stage);
            !before.iter().any(|known| known.hash == candidate.hash)
        })
        .map(|candidate| format!("{}: {}", candidate.rule, candidate.message))
        .collect();
    let summary = ShrinkSummary {
        original_bytes,
        shrunk_bytes: u64::try_from(bundle_bytes(&shrunk)?.len())?,
        original_records,
        shrunk_records: record_count(&shrunk)?,
        reproduced: reproducing.is_some(),
        finding_entity: finding.entity.clone(),
        reproduced_entity: reproducing.and_then(|found| found.entity.clone()),
        new_findings,
        budget_seconds,
        budget_exhausted: exhausted.get(),
    };
    *bundle = shrunk;
    Ok(summary)
}

fn write_shrink_summary(summary: &ShrinkSummary) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    let yes_no = |value: bool| if value { "yes" } else { "no" };
    let entity = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
    writeln!(stdout, "original_bytes: {}", summary.original_bytes)?;
    writeln!(stdout, "shrunk_bytes: {}", summary.shrunk_bytes)?;
    writeln!(stdout, "original_records: {}", summary.original_records)?;
    writeln!(stdout, "shrunk_records: {}", summary.shrunk_records)?;
    writeln!(stdout, "reproduced: {}", yes_no(summary.reproduced))?;
    writeln!(
        stdout,
        "finding_entity: {}",
        entity(&summary.finding_entity)
    )?;
    writeln!(
        stdout,
        "reproduced_entity: {}",
        entity(&summary.reproduced_entity)
    )?;
    writeln!(stdout, "new_findings: {}", summary.new_findings.len())?;
    for finding in &summary.new_findings {
        writeln!(stdout, "  {}", crate::query::cell(finding))?;
    }
    writeln!(stdout, "budget_seconds: {}", summary.budget_seconds)?;
    writeln!(
        stdout,
        "budget_exhausted: {}",
        yes_no(summary.budget_exhausted)
    )?;
    Ok(())
}

#[derive(serde::Serialize)]
struct FragmentCheck<'a> {
    check_report: &'a ValidationReport,
}

impl ReportBody for FragmentCheck<'_> {}

pub(crate) fn check_fragment(
    path: &Path,
    json: bool,
    output: Option<&ReportDestination>,
    verbose: bool,
) -> Result<(), ApplicationError> {
    crate::reporting::admit_report_destination(
        output,
        Some(crate::reporting::REPORT_ON_STDOUT_ADVICE),
    )?;
    let text = crate::application::artifact_store::read_bounded_text(path, MAX_REPRO_INPUT_BYTES)
        .map_err(|error| crate::application::artifact_store::read_error(path, error))?;
    let bundle: Bundle = serde_json::from_str(&text).map_err(anyhow::Error::from)?;
    if !bundle.document.fragment {
        return Err(anyhow::anyhow!("bundle document must carry fragment=true").into());
    }
    let findings = check(&bundle);
    let report = ValidationReport {
        entity_counts: bundle.document.census(),
        findings,
        ..ValidationReport::new(cadmpeg_ir::report::check::ValidationCoverage::for_document(
            &bundle.document,
        ))
    };
    let body = FragmentCheck {
        check_report: &report,
    };
    let refusal = (!report.is_ok()).then(|| ConversionRefusal::CheckFailed {
        decode_report: None,
        validation: report.clone(),
    });
    let payload = match refusal.as_ref() {
        Some(refusal) => Payload::Refused(body, refusal),
        None => Payload::Ok(body),
    };
    write_payload_report(path, output, ReportCommand::Check, &payload, None)?;
    if json {
        println!("{}", payload_report_json(ReportCommand::Check, &payload)?);
    } else {
        crate::reporting::print_check_report(
            &mut std::io::stdout(),
            &report,
            crate::reporting::listing::FullReport::of(output, verbose),
        )?;
    }
    match refusal {
        Some(refusal) => Err(refusal.into()),
        None => Ok(()),
    }
}
