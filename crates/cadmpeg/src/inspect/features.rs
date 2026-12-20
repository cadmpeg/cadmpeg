// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg inspect features`: a bounded native feature listing.
//!
//! The command reads the format's feature listing through
//! [`cadmpeg_registry::scan_design`]. `--input-format` selects the reader
//! through [`cadmpeg_registry::scan_design_as`]. A reader with no feature
//! scan, a file whose format is not recognized, and a scan that stops before
//! detection selects a format are operational errors. A scan that stops on a
//! ceiling or a partial record keeps the admitted census and the stop reason.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits, View,
};
use cadmpeg_core::scan::{DesignScan, ScanLimits, StopReason, SystemClock};
use cadmpeg_core::CodecError;
use cadmpeg_registry::{InputCatalog, ResolvedSource};
use clap::Args;
use serde::Serialize;

use super::FileArg;
use crate::query::cell;
use crate::LimitProfile;

/// Arguments for `cadmpeg inspect features`.
#[derive(Debug, Args)]
pub(crate) struct FeaturesArgs {
    #[command(flatten)]
    pub(super) file: FileArg,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    pub(super) json: bool,
    /// Resource-limit profile of the read and of the scan.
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
/// exceeds the input cap, when the scan selects no reader, or when the
/// selected reader has no feature scan.
pub(super) fn run(args: &FeaturesArgs) -> Result<()> {
    let path = args.file.path();
    let admission = args.limits.limits(args.max_input_bytes);
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits: admission };
    let (_ctx, root) = DecodeContext::read_root(&mut file, &arena, &policy, DecodeDepth::Container)
        .map_err(|error| input_error(path, error))?;
    let clock = SystemClock::default();
    let limits = scan_limits(admission)?;
    let scan = match args.input_format {
        Some(descriptor) => cadmpeg_registry::scan_design_as(root, limits, &clock, descriptor),
        None => cadmpeg_registry::scan_design(root, limits, &clock),
    };
    if let Some(message) = unavailable(&scan, path, || detected_format(&policy, root.window())) {
        bail!("{}: {message}", path.display());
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

/// The scan ceilings of a limit profile: its expansion, retention, entity,
/// and recursion ceilings, and the default elapsed-time ceiling. A nested
/// document is read again from expanded bytes, so the read ceiling is the
/// input ceiling plus the expansion ceiling.
fn scan_limits(limits: ResourceLimits) -> Result<ScanLimits> {
    let source_bytes = limits
        .max_input_bytes
        .checked_add(limits.max_decompressed_bytes_total)
        .context("the input ceiling plus the expansion ceiling exceeds 2^64 bytes")?;
    Ok(ScanLimits {
        source_bytes,
        expanded_bytes: limits.max_decompressed_bytes_total,
        retained_bytes: limits.max_retained_bytes,
        feature_count: limits.max_entities,
        nesting_depth: limits.max_recursion_depth,
        ..ScanLimits::default()
    })
}

/// The format that full detection selects, for a file the scan cannot name.
fn detected_format(policy: &DecodePolicy, bytes: &[u8]) -> Option<String> {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, policy, DecodeDepth::Container);
    let mut source = Cursor::new(bytes);
    let prefix = cadmpeg_container::compound::read_detection_prefix(
        &ctx,
        &mut source,
        cadmpeg_registry::DETECTION_PREFIX_LEN,
    )
    .ok()?;
    let inputs = InputCatalog::with_builtins();
    let resolved =
        inputs.resolve_seekable_source(&ctx, View::over_retained(&prefix), &mut source, None);
    match resolved {
        Ok(ResolvedSource::Native { codec, .. }) => Some(codec.id().as_str().to_owned()),
        Ok(ResolvedSource::Cadir) => Some("cadir".to_owned()),
        Ok(ResolvedSource::Unrecognized) | Err(_) => None,
    }
}

fn input_error(path: &Path, error: CodecError) -> anyhow::Error {
    match error {
        CodecError::ResourceLimit(limit) => anyhow::Error::new(CodecError::ResourceLimit(limit)),
        other => anyhow!(other).context(format!("reading {}", path.display())),
    }
}

/// Why the scan lists nothing, or `None` when it lists the admitted rows.
///
/// `detect` names the format of a file the scan did not select a reader for.
fn unavailable(
    scan: &DesignScan,
    path: &Path,
    detect: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let format = || scan.format.clone().or_else(detect);
    let query = format!("run: cadmpeg query features {}", path.display());
    match &scan.stop_reason {
        Some(StopReason::Unrecognized) => Some(match format() {
            Some(format) => format!("{} has no bounded feature scan; {query}", cell(&format)),
            None => "the file format was not recognized".to_owned(),
        }),
        Some(StopReason::Unsupported(detail)) => Some(match format() {
            Some(format) => format!(
                "{} has no bounded feature scan ({}); {query}",
                cell(&format),
                cell(detail)
            ),
            None => format!("the file has no bounded feature scan ({})", cell(detail)),
        }),
        Some(reason) if scan.format.is_none() => Some(format!(
            "the scan stopped before it selected a reader: {}",
            stop_text(reason)
        )),
        Some(_) | None => None,
    }
}

fn render(scan: &DesignScan) -> String {
    let mut out = String::new();
    let format = scan.format.as_deref().unwrap_or("unrecognized");
    push(&mut out, &format!("format: {}", cell(format)));
    if let Some(version) = &scan.source_version {
        push(&mut out, &format!("source_version: {}", cell(version)));
    }
    if let Some(kind) = &scan.document_kind {
        push(&mut out, &format!("document_kind: {}", cell(kind)));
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
    push(&mut out, "ordinal\tkind");
    if let Some(census) = census {
        for row in &census.rows {
            push(&mut out, &format!("{}\t{}", row.ordinal, cell(&row.kind)));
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
        Some(detail) => format!("{kind}: {}", cell(detail)),
        None => kind.to_owned(),
    }
}

fn push(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use cadmpeg_core::scan::{FeatureCensus, FeatureRow, Readability, StopReason};

    use super::{render, unavailable, FeaturesReport};
    use crate::commands::reporting::command_report_json;

    fn partial() -> cadmpeg_core::scan::DesignScan {
        let mut counts = BTreeMap::new();
        counts.insert("a\tb\nc\rd".to_owned(), 1);
        cadmpeg_core::scan::DesignScan {
            format: Some("f3d".to_owned()),
            source_version: None,
            document_kind: None,
            readability: Readability::Unknown("FeatureCount".to_owned()),
            census: Some(FeatureCensus {
                total: None,
                counts_by_kind: counts,
                rows: vec![FeatureRow {
                    ordinal: 0,
                    kind: "a\tb\nc\rd".to_owned(),
                }],
                complete: false,
            }),
            declared_sizes: Vec::new(),
            bytes_read: 12,
            stop_reason: Some(StopReason::FeatureCount),
        }
    }

    #[test]
    fn text_escapes_controls_and_names_a_partial_stop() {
        let text = render(&partial());
        let row = text
            .lines()
            .find(|line| line.starts_with("0\t"))
            .expect("feature row");
        assert_eq!(row.split('\t').collect::<Vec<_>>(), ["0", "a\\tb\\nc\\rd"]);
        assert!(text.contains("format: f3d\n"));
        assert!(text.contains("scanned: 1\n"));
        assert!(text.contains("complete: no\n"));
        assert!(text.contains("stop: feature_count\n"));
        assert!(text.contains("\nordinal\tkind\n"));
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
        assert_eq!(value["scan"]["format"], "f3d");
        assert_eq!(value["scan"]["stop_reason"]["kind"], "feature_count");
        assert_eq!(
            value["scan"]["census"]["rows"][0],
            cadmpeg_core::json!({"ordinal": 0, "kind": "a\tb\nc\rd"})
        );
        assert_eq!(value["scan"]["census"]["complete"], false);
    }

    #[test]
    fn unavailable_names_the_format_and_the_query_view() {
        let path = Path::new("part.step");
        let mut scan = partial();
        scan.format = Some("step".to_owned());
        scan.census = None;
        scan.stop_reason = Some(StopReason::Unsupported(
            "reader has no design scan".to_owned(),
        ));
        assert_eq!(
            unavailable(&scan, path, || None).as_deref(),
            Some(
                "step has no bounded feature scan (reader has no design scan); \
                 run: cadmpeg query features part.step"
            )
        );
        scan.format = None;
        scan.stop_reason = Some(StopReason::Unsupported(
            "compound reader has no bounded feature scan".to_owned(),
        ));
        assert_eq!(
            unavailable(&scan, path, || Some("ironcad".to_owned())).as_deref(),
            Some(
                "ironcad has no bounded feature scan (compound reader has no bounded \
                 feature scan); run: cadmpeg query features part.step"
            )
        );
        scan.stop_reason = Some(StopReason::Unrecognized);
        assert_eq!(
            unavailable(&scan, path, || None).as_deref(),
            Some("the file format was not recognized")
        );
        scan.stop_reason = Some(StopReason::Truncated("ZIP end record".to_owned()));
        assert_eq!(
            unavailable(&scan, path, || None).as_deref(),
            Some("the scan stopped before it selected a reader: truncated: ZIP end record")
        );
        scan.format = Some("f3d".to_owned());
        assert_eq!(unavailable(&scan, path, || None), None);
    }
}
