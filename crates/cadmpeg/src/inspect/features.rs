// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg inspect features`: a bounded native feature listing.
//!
//! The command reads the format's feature listing through
//! [`cadmpeg_registry::scan_design`]. `--input-format` selects the reader
//! through [`cadmpeg_registry::scan_design_as`]. A reader with no feature
//! scan, and a file whose format is not recognized, are operational errors.
//! A scan that stops on a ceiling or a partial record keeps the admitted
//! census, the operand state, and the stop reason.

use std::fs::File;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits};
use cadmpeg_core::scan::{DesignScan, Operands, ScanLimits, StopReason, Suppressed, SystemClock};
use cadmpeg_core::CodecError;
use clap::Args;
use serde::Serialize;

use super::FileArg;
use crate::LimitProfile;

/// Arguments for `cadmpeg inspect features`.
#[derive(Debug, Args)]
pub(crate) struct FeaturesArgs {
    #[command(flatten)]
    file: FileArg,
    /// Write the scan as JSON.
    #[arg(long)]
    pub(super) json: bool,
    /// Resource-limit profile applied while reading the file.
    #[arg(long, value_enum, default_value_t = LimitProfile::Desktop)]
    limits: LimitProfile,
    /// Override the profile's maximum number of physical input bytes.
    #[arg(long)]
    max_input_bytes: Option<u64>,
    /// Treat the input as this native format.
    #[arg(long, visible_alias = "from", value_parser = crate::input_format::native_input_parser())]
    input_format: Option<&'static cadmpeg_registry::NativeDescriptor>,
}

#[derive(Serialize)]
struct FeaturesReport<'a> {
    subcommand: &'static str,
    scan: &'a DesignScan,
}

impl crate::commands::reporting::ReportBody for FeaturesReport<'_> {}

/// Runs `inspect features`.
///
/// # Errors
///
/// Returns an operational error when the file cannot be read, when the file
/// exceeds the input cap, when detection selects no reader, or when the
/// selected reader has no feature scan.
pub(super) fn run(args: &FeaturesArgs) -> Result<()> {
    let (admission, limits) = budgets(args.limits, args.max_input_bytes);
    let scan = scan_file(args.file.path(), args.input_format, admission, limits)?;
    if let Some(message) = unavailable(&scan) {
        anyhow::bail!("{message}");
    }
    if args.json {
        let payload = FeaturesReport {
            subcommand: "features",
            scan: &scan,
        };
        println!(
            "{}",
            crate::commands::reporting::command_report_json("inspect", &payload)?
        );
        return Ok(());
    }
    print!("{}", render(&scan));
    Ok(())
}

fn budgets(profile: LimitProfile, max_input_bytes: Option<u64>) -> (ResourceLimits, ScanLimits) {
    let admission = profile.limits(max_input_bytes);
    let mut scan = ScanLimits::default();
    if admission.max_input_bytes < scan.source_bytes {
        scan.source_bytes = admission.max_input_bytes;
    }
    (admission, scan)
}

fn scan_file(
    path: &Path,
    forced: Option<&cadmpeg_registry::NativeDescriptor>,
    admission: ResourceLimits,
    limits: ScanLimits,
) -> Result<DesignScan> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits: admission };
    let (_ctx, root) = DecodeContext::read_root(&mut file, &arena, &policy, DecodeDepth::Container)
        .map_err(|error| input_error(path, error))?;
    let clock = SystemClock::default();
    Ok(match forced {
        Some(descriptor) => cadmpeg_registry::scan_design_as(root, limits, &clock, descriptor),
        None => cadmpeg_registry::scan_design(root, limits, &clock),
    })
}

fn input_error(path: &Path, error: CodecError) -> anyhow::Error {
    match error {
        CodecError::ResourceLimit(limit) => anyhow::Error::new(CodecError::ResourceLimit(limit)),
        other => anyhow!(other).context(format!("reading {}", path.display())),
    }
}

fn unavailable(scan: &DesignScan) -> Option<String> {
    match &scan.stop_reason {
        Some(StopReason::Unrecognized) => Some(
            "the file format was not recognized, so there is no bounded feature scan".to_owned(),
        ),
        Some(StopReason::Unsupported(detail)) => {
            let detail = sanitize(detail);
            Some(match scan.format.as_deref() {
                Some(format) => {
                    format!("{} has no bounded feature scan: {detail}", sanitize(format))
                }
                None => format!("the file has no bounded feature scan: {detail}"),
            })
        }
        Some(
            StopReason::SourceBytes
            | StopReason::ExpandedBytes
            | StopReason::RetainedBytes
            | StopReason::ElapsedTime
            | StopReason::FeatureCount
            | StopReason::NestingDepth
            | StopReason::Cancelled
            | StopReason::Truncated(_)
            | StopReason::Malformed(_),
        )
        | None => None,
    }
}

fn render(scan: &DesignScan) -> String {
    let mut out = String::new();
    let format = scan.format.as_deref().unwrap_or("unrecognized");
    push(&mut out, &format!("format: {}", sanitize(format)));
    if let Some(version) = &scan.source_version {
        push(&mut out, &format!("source_version: {}", sanitize(version)));
    }
    if let Some(kind) = &scan.document_kind {
        push(&mut out, &format!("document_kind: {}", sanitize(kind)));
    }
    push(&mut out, &format!("bytes_read: {}", scan.bytes_read));
    let census = scan.census.as_ref();
    let scanned = census.map_or(0, |census| census.rows.len());
    push(&mut out, &format!("scanned: {scanned}"));
    if let Some(total) = census.and_then(|census| census.total) {
        push(&mut out, &format!("total: {total}"));
    }
    let complete = census.is_some_and(|census| census.complete);
    push(
        &mut out,
        if complete {
            "complete: yes"
        } else {
            "complete: no"
        },
    );
    if let Some(reason) = &scan.stop_reason {
        push(&mut out, &format!("stop: {}", stop_text(reason)));
    }
    push(&mut out, "");
    push(&mut out, "ordinal\tkind\tsuppressed\toperands");
    if let Some(census) = census {
        for row in &census.rows {
            push(
                &mut out,
                &format!(
                    "{}\t{}\t{}\t{}",
                    row.ordinal,
                    sanitize(&row.kind),
                    suppression(row.suppressed),
                    operand_state(row.operands),
                ),
            );
        }
    }
    out
}

fn stop_text(reason: &StopReason) -> String {
    let (kind, detail) = match reason {
        StopReason::SourceBytes => ("source_bytes", None),
        StopReason::ExpandedBytes => ("expanded_bytes", None),
        StopReason::RetainedBytes => ("retained_bytes", None),
        StopReason::ElapsedTime => ("elapsed_time", None),
        StopReason::FeatureCount => ("feature_count", None),
        StopReason::NestingDepth => ("nesting_depth", None),
        StopReason::Cancelled => ("cancelled", None),
        StopReason::Truncated(detail) => ("truncated", Some(detail.as_str())),
        StopReason::Malformed(detail) => ("malformed", Some(detail.as_str())),
        StopReason::Unsupported(detail) => ("unsupported", Some(detail.as_str())),
        StopReason::Unrecognized => ("unrecognized", None),
    };
    match detail {
        Some(detail) => format!("{kind}: {}", sanitize(detail)),
        None => kind.to_owned(),
    }
}

fn suppression(value: Suppressed) -> &'static str {
    match value {
        Suppressed::Yes => "yes",
        Suppressed::No => "no",
        Suppressed::Unknown => "unknown",
    }
}

fn operand_state(value: Operands) -> &'static str {
    match value {
        Operands::Resolved => "resolved",
        Operands::Unresolved => "unresolved",
        Operands::Unknown => "unknown",
    }
}

fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

fn push(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_core::scan::{FeatureCensus, FeatureRow, Operands, Readability, Suppressed};

    use super::{render, unavailable, FeaturesReport};
    use crate::commands::reporting::command_report_json;

    fn partial() -> cadmpeg_core::scan::DesignScan {
        let mut counts = BTreeMap::new();
        counts.insert("a\tb\nc\rd".to_owned(), 1);
        cadmpeg_core::scan::DesignScan {
            format: Some("sldprt".to_owned()),
            source_version: None,
            document_kind: None,
            readability: Readability::Unknown("FeatureCount".to_owned()),
            census: Some(FeatureCensus {
                total: None,
                counts_by_kind: counts,
                rows: vec![FeatureRow {
                    ordinal: 0,
                    kind: "a\tb\nc\rd".to_owned(),
                    suppressed: Suppressed::No,
                    operands: Operands::Unknown,
                }],
                complete: false,
            }),
            declared_sizes: Vec::new(),
            bytes_read: 12,
            stop_reason: Some(cadmpeg_core::scan::StopReason::FeatureCount),
        }
    }

    #[test]
    fn text_escapes_controls_and_names_a_partial_stop() {
        let text = render(&partial());
        let row = text
            .lines()
            .find(|line| line.starts_with("0\t"))
            .expect("feature row");
        assert_eq!(
            row.split('\t').collect::<Vec<_>>(),
            ["0", "a\\tb\\nc\\rd", "no", "unknown"]
        );
        assert!(text.contains("format: sldprt\n"));
        assert!(text.contains("scanned: 1\n"));
        assert!(text.contains("complete: no\n"));
        assert!(text.contains("stop: feature_count\n"));
        assert!(!text.contains("total:"));
    }

    #[test]
    fn json_envelope_carries_the_scan() {
        let scan = partial();
        let report = command_report_json(
            "inspect",
            &FeaturesReport {
                subcommand: "features",
                scan: &scan,
            },
        )
        .expect("report");
        let value: serde_json::Value = serde_json::from_str(&report).expect("json");
        assert_eq!(value["ir_version"], cadmpeg_ir::IR_VERSION);
        assert_eq!(value["command"], "inspect");
        assert_eq!(value["status"], "ok");
        assert!(value["refusal"].is_null());
        assert_eq!(value["subcommand"], "features");
        assert_eq!(value["scan"]["format"], "sldprt");
        assert_eq!(value["scan"]["stop_reason"]["kind"], "feature_count");
        assert_eq!(value["scan"]["census"]["rows"][0]["kind"], "a\tb\nc\rd");
        assert_eq!(value["scan"]["census"]["rows"][0]["operands"], "unknown");
        assert_eq!(value["scan"]["census"]["complete"], false);
    }

    #[test]
    fn unavailable_names_the_detected_format() {
        let mut scan = partial();
        scan.format = Some("step".to_owned());
        scan.census = None;
        scan.stop_reason = Some(cadmpeg_core::scan::StopReason::Unsupported(
            "reader has no design scan".to_owned(),
        ));
        assert_eq!(
            unavailable(&scan).as_deref(),
            Some("step has no bounded feature scan: reader has no design scan")
        );
        scan.format = None;
        scan.stop_reason = Some(cadmpeg_core::scan::StopReason::Unrecognized);
        assert_eq!(
            unavailable(&scan).as_deref(),
            Some("the file format was not recognized, so there is no bounded feature scan")
        );
    }
}
