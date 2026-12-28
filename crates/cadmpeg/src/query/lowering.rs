// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query lowering`.
//!
//! Reads `export.lowering` from a command report.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use cadmpeg_core::serde_erase::json;
use cadmpeg_registry::InputCatalog;
use clap::Args;
use serde::{Deserialize, Serialize};

use crate::application::refusal::ApplicationError;

use super::{detect, print_json, read_input, Artifact, ExportIdentityProbe, ReportProbe};

const ACCEPTS: &str = "a convert or edit command report";
const PRODUCE: &str =
    "cadmpeg convert FILE --to FORMAT --dry-run --report - | cadmpeg query lowering -";

/// Input selection and output format for `query lowering`.
#[derive(Debug, Args)]
pub(crate) struct LoweringArgs {
    /// JSON file, or `-` for standard input.
    file: PathBuf,
    /// Print one row per freeze boundary instead of one row per source feature.
    #[arg(long, conflicts_with = "json")]
    freeze_boundaries: bool,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
}

pub(super) fn run(inputs: &InputCatalog, args: &LoweringArgs) -> Result<(), ApplicationError> {
    super::load::refuse_native(inputs, &args.file, "lowering", ACCEPTS, PRODUCE)
        .map_err(ApplicationError::from)?;
    let bytes = read_input(&args.file, None).map_err(ApplicationError::from)?;
    let artifact = detect(&bytes, &args.file).map_err(ApplicationError::from)?;
    project(&artifact, &args.file, args).map_err(ApplicationError::from)
}

cadmpeg_core::named_optional_field!(deserialize_source_feature, String, "source_feature");
cadmpeg_core::named_optional_field!(deserialize_source_name, String, "source_name");
cadmpeg_core::named_optional_field!(
    deserialize_source_operation,
    OperationProbe,
    "source_operation"
);
cadmpeg_core::named_optional_field!(deserialize_outcome, String, "outcome");
cadmpeg_core::named_optional_field!(deserialize_operation_value, String, "value");
cadmpeg_core::named_optional_field!(deserialize_trigger_feature, String, "trigger_feature");

/// Lenient `export.lowering`: absent lists are empty and unknown keys are ignored.
#[derive(Default, Deserialize)]
pub(super) struct LoweringProbe {
    #[serde(default)]
    features: Vec<FeatureProbe>,
    #[serde(default)]
    freeze_boundaries: Vec<BoundaryProbe>,
}

#[derive(Deserialize, Serialize)]
struct FeatureProbe {
    #[serde(default, deserialize_with = "deserialize_source_feature")]
    source_feature: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_name"
    )]
    source_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_source_operation")]
    source_operation: Option<OperationProbe>,
    #[serde(default, deserialize_with = "deserialize_outcome")]
    outcome: Option<String>,
    #[serde(default)]
    target_features: Vec<String>,
}

/// Wire operation kind: `{ kind, value }`, with a family name as the value
/// of `typed` and `unresolved`.
#[derive(Deserialize, Serialize)]
struct OperationProbe {
    kind: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operation_value"
    )]
    value: Option<String>,
}

impl OperationProbe {
    fn label(&self) -> &str {
        self.value.as_deref().unwrap_or(&self.kind)
    }
}

#[derive(Deserialize, Serialize)]
struct BoundaryProbe {
    #[serde(default, deserialize_with = "deserialize_trigger_feature")]
    trigger_feature: Option<String>,
    #[serde(default)]
    boundary_targets: Vec<String>,
    #[serde(default)]
    frozen_features: Vec<String>,
    #[serde(default)]
    severed_parameters: Vec<String>,
    #[serde(default)]
    severed_features: Vec<String>,
    #[serde(default)]
    live_downstream_features: Vec<String>,
}

fn project(artifact: &Artifact, path: &Path, args: &LoweringArgs) -> Result<()> {
    let report = match artifact {
        Artifact::Report(report) => report,
        Artifact::Cadir(_) => bail!(
            "a CADIR document has no lowering report; run: {}",
            PRODUCE.replace("FILE", "SOURCE")
        ),
        Artifact::Sidecar(_) => bail!(
            "a decode sidecar has no lowering report; run: {}",
            PRODUCE.replace("FILE", "SOURCE")
        ),
    };
    let refusal = refusal_text(report);
    let Some(export) = &report.export else {
        match &refusal {
            Some(refusal) => bail!(
                "{}: the {} report is refused ({refusal}) and has no export section",
                path.display(),
                report.command
            ),
            None => bail!(
                "{}: the {} report has no export section",
                path.display(),
                report.command
            ),
        }
    };
    let target = match &export.identity {
        Some(ExportIdentityProbe::Native { target }) => Some(target.as_str()),
        Some(ExportIdentityProbe::Cadir {}) => Some("cadir"),
        None => None,
    };
    let reported = export.lowering.as_ref().filter(|value| !value.is_null());
    let lowering = match reported {
        Some(value) => json::from_value::<LoweringProbe>(value.clone())
            .with_context(|| format!("parsing export.lowering in {}", path.display()))?,
        None => LoweringProbe::default(),
    };

    if args.json {
        print_json(
            "lowering",
            Payload {
                command: &report.command,
                report_status: &report.status,
                report_refusal: report
                    .refusal
                    .as_ref()
                    .and_then(|refusal| refusal.code.as_deref()),
                target,
                dry_run: report.dry_run.unwrap_or(false),
                reported: reported.is_some(),
                counts: counts(&lowering),
                features: &lowering.features,
                freeze_boundaries: &lowering.freeze_boundaries,
            },
        )?;
    } else if args.freeze_boundaries {
        print_boundaries(&lowering.freeze_boundaries)?;
    } else {
        print_features(&lowering.features)?;
    }

    if let Some(refusal) = refusal {
        eprintln!("(the {} report is refused: {refusal})", report.command);
    }
    if reported.is_none() {
        let writer = target.map_or_else(
            || "the writer".to_owned(),
            |target| format!("target writer \"{target}\""),
        );
        eprintln!("({writer} reports no feature lowering)");
    } else if args.freeze_boundaries {
        if lowering.freeze_boundaries.is_empty() {
            eprintln!("(no freeze boundaries)");
        }
    } else if lowering.features.is_empty() {
        eprintln!("(no feature lowering rows)");
    } else if !args.json && !lowering.freeze_boundaries.is_empty() {
        eprintln!(
            "({} freeze boundaries; --freeze-boundaries lists them)",
            lowering.freeze_boundaries.len()
        );
    }
    Ok(())
}

fn refusal_text(report: &ReportProbe) -> Option<String> {
    if report.status != "refused" {
        return None;
    }
    let refusal = report.refusal.as_ref();
    let code = refusal
        .and_then(|refusal| refusal.code.as_deref())
        .unwrap_or("refused");
    Some(
        match refusal.and_then(|refusal| refusal.message.as_deref()) {
            Some(message) => format!("{code}: {message}"),
            None => code.to_owned(),
        },
    )
}

#[derive(Serialize)]
struct Payload<'a> {
    command: &'a str,
    report_status: &'a str,
    report_refusal: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<&'a str>,
    dry_run: bool,
    reported: bool,
    counts: Counts,
    features: &'a [FeatureProbe],
    freeze_boundaries: &'a [BoundaryProbe],
}

#[derive(Serialize)]
struct Counts {
    total: usize,
    editable: usize,
    frozen: usize,
    omitted: usize,
    freeze_boundaries: usize,
}

fn counts(lowering: &LoweringProbe) -> Counts {
    let outcome = |name: &str| {
        lowering
            .features
            .iter()
            .filter(|feature| feature.outcome.as_deref() == Some(name))
            .count()
    };
    Counts {
        total: lowering.features.len(),
        editable: outcome("editable"),
        frozen: outcome("frozen"),
        omitted: outcome("omitted"),
        freeze_boundaries: lowering.freeze_boundaries.len(),
    }
}

fn print_features(features: &[FeatureProbe]) -> Result<()> {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    super::write_tsv_row(
        &mut out,
        [
            "source_feature",
            "source_name",
            "source_operation",
            "outcome",
            "target_features",
        ],
    )?;
    for feature in features {
        let targets = feature.target_features.join(",");
        super::write_tsv_row(
            &mut out,
            [
                feature.source_feature.as_deref().unwrap_or(""),
                feature.source_name.as_deref().unwrap_or(""),
                feature
                    .source_operation
                    .as_ref()
                    .map_or("", OperationProbe::label),
                feature.outcome.as_deref().unwrap_or(""),
                targets.as_str(),
            ],
        )?;
    }
    std::io::Write::flush(&mut out)?;
    Ok(())
}

fn print_boundaries(boundaries: &[BoundaryProbe]) -> Result<()> {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    super::write_tsv_row(
        &mut out,
        [
            "trigger_feature",
            "boundary_targets",
            "frozen_features",
            "severed_parameters",
            "severed_features",
            "live_downstream_features",
        ],
    )?;
    for boundary in boundaries {
        let boundary_targets = boundary.boundary_targets.join(",");
        let frozen_features = boundary.frozen_features.join(",");
        let severed_parameters = boundary.severed_parameters.join(",");
        let severed_features = boundary.severed_features.join(",");
        let live_downstream_features = boundary.live_downstream_features.join(",");
        super::write_tsv_row(
            &mut out,
            [
                boundary.trigger_feature.as_deref().unwrap_or(""),
                boundary_targets.as_str(),
                frozen_features.as_str(),
                severed_parameters.as_str(),
                severed_features.as_str(),
                live_downstream_features.as_str(),
            ],
        )?;
    }
    std::io::Write::flush(&mut out)?;
    Ok(())
}
