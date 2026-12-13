// SPDX-License-Identifier: Apache-2.0
//! Command wrappers for the reproduction library.
use crate::application::{
    artifact_store::ReportDestination,
    refusal::{ApplicationError, ConversionRefusal},
};
use crate::commands::reporting::{
    command_report_json, payload_report_json, write_payload_report, Payload, ReportBody,
};
use anyhow::{bail, Context, Result};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::report::check::{Finding, ValidationReport};
use cadmpeg_registry::{
    repro::{check, cut, shrink, Bundle, CutOptions},
    InputCatalog,
};
use clap::Args;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

// resource-cap: MAX_REPRO_INPUT_BYTES = N
const MAX_REPRO_INPUT_BYTES: u64 = 256 * 1024 * 1024;

/// Select a finding from a persisted command report.
#[derive(Debug, Args)]
pub(crate) struct ReproArgs {
    /// Command report written by check.
    #[arg(long)]
    from: PathBuf,
    /// Zero-based finding index.
    #[arg(long)]
    finding: usize,
    /// Bundle destination.
    #[arg(short, long)]
    output: PathBuf,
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
    /// Write the shrink summary as JSON on standard output.
    #[arg(long, requires = "shrink")]
    json: bool,
}

/// Accept a finite shrink budget greater than zero.
fn parse_shrink_budget(text: &str) -> Result<f64, String> {
    let seconds: f64 = text
        .parse()
        .map_err(|_| format!("{text} is not a number"))?;
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err(format!(
            "{text} is not a finite number of seconds greater than 0"
        ));
    }
    if Duration::try_from_secs_f64(seconds).is_err() {
        return Err(format!("{text} is outside the time budget range"));
    }
    Ok(seconds)
}

pub(crate) fn run(inputs: &InputCatalog, args: &ReproArgs) -> Result<()> {
    if std::fs::symlink_metadata(&args.output).is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("output {} already exists", args.output.display()),
        )
        .into());
    }
    let text =
        crate::application::artifact_store::read_bounded_text(&args.from, MAX_REPRO_INPUT_BYTES)?;
    let report: serde_json::Value = serde_json::from_str(&text)?;
    let finding: Finding = json::from_value(
        report["check_report"]["findings"]
            .get(args.finding)
            .context("finding index is outside the report")?
            .clone(),
    )?;
    let input = report["input_path"]
        .as_str()
        .context("report needs input_path; run check --report with the current build")?;
    let document = crate::loader::load_artifact(
        inputs,
        Path::new(input),
        &cadmpeg_ir::codec::DecodeOptions::default(),
        None,
    )?;
    let mut bundle = cut(&document.ir, &finding, &CutOptions::default())?;
    let summary = if args.shrink {
        Some(shrink_bundle(&mut bundle, args.shrink_budget)?)
    } else {
        None
    };
    let bytes = bundle_bytes(&bundle)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args.output)?;
    output.write_all(&bytes)?;
    if let Some(reason) = &bundle.incomplete_reason {
        eprintln!("bundle written; incomplete: {reason}");
        if args.require_reproduction {
            bail!("bundle requires more context to reproduce its selected finding");
        }
    }
    if let Some(summary) = &summary {
        write_shrink_summary(summary, args.json)?;
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct ShrinkReport<'a> {
    shrink: &'a ShrinkSummary,
}

impl ReportBody for ShrinkReport<'_> {}

#[derive(serde::Serialize)]
struct ShrinkSummary {
    original_bytes: u64,
    shrunk_bytes: u64,
    bytes_removed: i64,
    original_records: u64,
    shrunk_records: u64,
    records_removed: i64,
    reproduced: bool,
    budget_seconds: f64,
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

fn removed(original: u64, shrunk: u64) -> Result<i64> {
    let original = i64::try_from(original).context("fragment size exceeds i64")?;
    let shrunk = i64::try_from(shrunk).context("fragment size exceeds i64")?;
    original
        .checked_sub(shrunk)
        .context("fragment size difference overflows")
}

fn byte_len(bytes: &[u8]) -> Result<u64> {
    u64::try_from(bytes.len()).context("fragment byte count exceeds u64")
}

fn shrink_bundle(bundle: &mut Bundle, budget_seconds: f64) -> Result<ShrinkSummary> {
    let original_records = record_count(bundle)?;
    let original_bytes = byte_len(&bundle_bytes(bundle)?)?;
    let budget = Duration::try_from_secs_f64(budget_seconds)
        .context("shrink budget is outside the time range")?;
    let signature = bundle.signature.clone();
    let shrunk = shrink(bundle, &signature, budget, &|| false);
    let reproduced = check(&shrunk)
        .iter()
        .any(|finding| signature.reproduces(finding));
    let shrunk_records = record_count(&shrunk)?;
    let shrunk_bytes = byte_len(&bundle_bytes(&shrunk)?)?;
    let summary = ShrinkSummary {
        original_bytes,
        shrunk_bytes,
        bytes_removed: removed(original_bytes, shrunk_bytes)?,
        original_records,
        shrunk_records,
        records_removed: removed(original_records, shrunk_records)?,
        reproduced,
        budget_seconds,
    };
    *bundle = shrunk;
    Ok(summary)
}

fn format_seconds(seconds: f64) -> String {
    match cadmpeg_core::convert::truncate_f64_to_u64(seconds) {
        Some(whole) if seconds.fract() == 0.0 => whole.to_string(),
        _ => seconds.to_string(),
    }
}

fn write_shrink_summary(summary: &ShrinkSummary, json: bool) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    if json {
        let text = command_report_json("repro", &ShrinkReport { shrink: summary })?;
        writeln!(stdout, "{text}")?;
    } else {
        writeln!(stdout, "original_bytes: {}", summary.original_bytes)?;
        writeln!(stdout, "shrunk_bytes: {}", summary.shrunk_bytes)?;
        writeln!(stdout, "bytes_removed: {}", summary.bytes_removed)?;
        writeln!(stdout, "original_records: {}", summary.original_records)?;
        writeln!(stdout, "shrunk_records: {}", summary.shrunk_records)?;
        writeln!(stdout, "records_removed: {}", summary.records_removed)?;
        let reproduced = if summary.reproduced { "yes" } else { "no" };
        writeln!(stdout, "reproduced: {reproduced}")?;
        writeln!(
            stdout,
            "budget_seconds: {}",
            format_seconds(summary.budget_seconds)
        )?;
    }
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
) -> Result<(), ApplicationError> {
    crate::commands::admit_report_destination(output, true)?;
    let text = crate::application::artifact_store::read_bounded_text(path, MAX_REPRO_INPUT_BYTES)?;
    let bundle: Bundle = serde_json::from_str(&text).map_err(anyhow::Error::from)?;
    if !bundle.document.fragment {
        return Err(anyhow::anyhow!("bundle document must carry fragment=true").into());
    }
    let findings = check(&bundle);
    let report = ValidationReport {
        entity_counts: bundle.document.census(),
        coverage: cadmpeg_ir::report::check::ValidationCoverage::for_document(&bundle.document),
        findings,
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
    write_payload_report(path, output, "check", &payload)?;
    if json {
        println!("{}", payload_report_json("check", &payload)?);
    } else {
        crate::commands::reporting::print_check_report(
            &mut std::io::stdout(),
            &report,
            crate::commands::reporting::listing::FullReport::of(output),
        )?;
    }
    match refusal {
        Some(refusal) => Err(refusal.into()),
        None => Ok(()),
    }
}
