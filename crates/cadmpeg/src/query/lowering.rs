// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query lowering`.
//!
//! Reads `export.lowering` from a command report.

use std::path::Path;

use anyhow::{bail, Context, Result};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::report::export::{
    FeatureLowering, FeatureOperationKind, FreezeBoundary, LoweringOutcome, LoweringReport,
};
use cadmpeg_registry::InputCatalog;
use serde::Serialize;
use serde_json::Value;

use crate::application::refusal::ApplicationError;

use super::{cell, print_json, read_input, sniff_kind, ArtifactKind, QueryArgs};

const ACCEPTS: &str = "a convert or edit command report";

/// Projects `export.lowering` from a command report.
pub(super) fn run(inputs: &InputCatalog, args: &QueryArgs) -> Result<(), ApplicationError> {
    super::load::refuse_native(inputs, &args.file, "lowering", ACCEPTS)
        .map_err(ApplicationError::from)?;
    let bytes = read_input(&args.file).map_err(ApplicationError::from)?;
    let loaded = load(&bytes, &args.file).map_err(ApplicationError::from)?;
    project(&loaded, args.json).map_err(ApplicationError::from)
}

struct Loaded {
    command: Option<String>,
    target: Option<String>,
    dry_run: bool,
    lowering: LoweringReport,
}

#[derive(Default)]
struct ReportEnvelope {
    command: Option<String>,
    target: Option<String>,
    dry_run: Option<bool>,
    export: Option<ExportField>,
}

enum ExportField {
    Object(ExportProbe),
    Other,
}

#[derive(Default)]
struct ExportProbe {
    identity: Option<IdentityProbe>,
    lowering: Option<Value>,
}

#[derive(Default)]
struct IdentityProbe {
    kind: Option<String>,
    target: Option<String>,
}

impl<'de> serde::Deserialize<'de> for ReportEnvelope {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct EnvelopeVisitor;

        impl<'de> serde::de::Visitor<'de> for EnvelopeVisitor {
            type Value = ReportEnvelope;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a command report JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut envelope = ReportEnvelope::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "command" => envelope.command = map.next_value()?,
                        "target" => envelope.target = map.next_value()?,
                        "dry_run" => envelope.dry_run = map.next_value()?,
                        "export" => envelope.export = map.next_value()?,
                        _ => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(envelope)
            }
        }

        deserializer.deserialize_map(EnvelopeVisitor)
    }
}

impl<'de> serde::Deserialize<'de> for IdentityProbe {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct IdentityVisitor;

        impl<'de> serde::de::Visitor<'de> for IdentityVisitor {
            type Value = IdentityProbe;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an export identity JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut probe = IdentityProbe::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "kind" => probe.kind = map.next_value()?,
                        "target" => probe.target = map.next_value()?,
                        _ => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(probe)
            }
        }

        deserializer.deserialize_map(IdentityVisitor)
    }
}

impl<'de> serde::Deserialize<'de> for ExportField {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ExportVisitor;

        impl<'de> serde::de::Visitor<'de> for ExportVisitor {
            type Value = ExportField;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an export JSON value")
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut probe = ExportProbe::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "identity" => probe.identity = map.next_value()?,
                        "lowering" => probe.lowering = map.next_value()?,
                        _ => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(ExportField::Object(probe))
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(ExportField::Other)
            }

            fn visit_bool<E>(self, _: bool) -> std::result::Result<Self::Value, E> {
                Ok(ExportField::Other)
            }

            fn visit_i64<E>(self, _: i64) -> std::result::Result<Self::Value, E> {
                Ok(ExportField::Other)
            }

            fn visit_u64<E>(self, _: u64) -> std::result::Result<Self::Value, E> {
                Ok(ExportField::Other)
            }

            fn visit_f64<E>(self, _: f64) -> std::result::Result<Self::Value, E> {
                Ok(ExportField::Other)
            }

            fn visit_str<E>(self, _: &str) -> std::result::Result<Self::Value, E> {
                Ok(ExportField::Other)
            }

            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(ExportField::Other)
            }
        }

        deserializer.deserialize_any(ExportVisitor)
    }
}

fn load(bytes: &[u8], path: &Path) -> Result<Loaded> {
    match sniff_kind(bytes, path)? {
        ArtifactKind::Cadir => bail!(
            "a CADIR document has no lowering report; \
             run: cadmpeg convert FILE --to FORMAT --dry-run --report - | cadmpeg query lowering -"
        ),
        ArtifactKind::Sidecar => bail!(
            "a decode sidecar has no lowering report; \
             run: cadmpeg convert FILE --to FORMAT --dry-run --report - | cadmpeg query lowering -"
        ),
        ArtifactKind::Report => {}
    }
    let report: ReportEnvelope = json::from_slice(bytes)
        .with_context(|| format!("parsing the command report {}", path.display()))?;
    let export = match report.export {
        Some(ExportField::Object(export)) => export,
        Some(ExportField::Other) | None => {
            bail!("{}: the report has no export section", path.display())
        }
    };
    let target = target_label(export.identity.as_ref(), report.target.as_deref());
    let lowering = match export.lowering {
        None | Some(Value::Null) => bail!("{}", missing_lowering(path, target.as_deref())),
        Some(value) => json::from_value::<LoweringReport>(value)
            .with_context(|| format!("parsing export.lowering in {}", path.display()))?,
    };
    Ok(Loaded {
        command: report.command,
        target,
        dry_run: report.dry_run.unwrap_or(false),
        lowering,
    })
}

fn target_label(identity: Option<&IdentityProbe>, fallback: Option<&str>) -> Option<String> {
    if let Some(identity) = identity {
        if let Some(target) = identity.target.as_deref() {
            return Some(target.to_owned());
        }
        if identity.kind.as_deref() == Some("cadir") {
            return Some("cadir".to_owned());
        }
    }
    fallback.map(str::to_owned)
}

fn missing_lowering(path: &Path, target: Option<&str>) -> String {
    match target {
        Some(target) => format!(
            "{}: target writer \"{target}\" does not report lowering",
            path.display()
        ),
        None => format!("{}: the writer does not report lowering", path.display()),
    }
}

fn project(loaded: &Loaded, json_output: bool) -> Result<()> {
    let counts = counts(&loaded.lowering);
    if json_output {
        print_json(
            "lowering",
            Payload {
                command: loaded.command.as_deref(),
                target: loaded.target.as_deref(),
                dry_run: loaded.dry_run,
                counts,
                features: &loaded.lowering.features,
                freeze_boundaries: &loaded.lowering.freeze_boundaries,
            },
        )?;
    } else {
        print_table(&loaded.lowering)?;
    }
    if loaded.lowering.features.is_empty() && loaded.lowering.freeze_boundaries.is_empty() {
        eprintln!("(no feature lowering rows)");
    }
    Ok(())
}

#[derive(Serialize)]
struct Payload<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<&'a str>,
    dry_run: bool,
    counts: Counts,
    features: &'a [FeatureLowering],
    freeze_boundaries: &'a [FreezeBoundary],
}

#[derive(Serialize)]
struct Counts {
    total: usize,
    editable: usize,
    frozen: usize,
    omitted: usize,
    freeze_boundaries: usize,
}

fn counts(lowering: &LoweringReport) -> Counts {
    let mut editable = 0;
    let mut frozen = 0;
    let mut omitted = 0;
    for feature in &lowering.features {
        match feature.outcome {
            LoweringOutcome::Editable => editable += 1,
            LoweringOutcome::Frozen => frozen += 1,
            LoweringOutcome::Omitted => omitted += 1,
        }
    }
    Counts {
        total: lowering.features.len(),
        editable,
        frozen,
        omitted,
        freeze_boundaries: lowering.freeze_boundaries.len(),
    }
}

fn print_table(lowering: &LoweringReport) -> Result<()> {
    println!("source_feature\tsource_name\tsource_operation\toutcome\ttarget_features");
    for feature in &lowering.features {
        let name = feature
            .source_name
            .as_ref()
            .map_or("", NonBlankString::as_str);
        println!(
            "{}\t{}\t{}\t{}\t{}",
            cell(feature.source_feature.as_str()),
            cell(name),
            cell(&operation_wire(feature.source_operation)?),
            outcome_wire(feature.outcome),
            join(feature.target_features.iter().map(NonBlankString::as_str)),
        );
    }
    if !lowering.freeze_boundaries.is_empty() {
        println!();
        println!(
            "trigger_feature\tboundary_targets\tfrozen_features\tsevered_parameters\tsevered_features\tlive_downstream_features"
        );
        for boundary in &lowering.freeze_boundaries {
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                cell(boundary.trigger_feature.as_str()),
                join(boundary.boundary_targets.iter().map(NonBlankString::as_str)),
                join_features(&boundary.frozen_features),
                join_parameters(&boundary.severed_parameters),
                join_features(&boundary.severed_features),
                join_features(&boundary.live_downstream_features),
            );
        }
    }
    Ok(())
}

fn operation_wire(kind: FeatureOperationKind) -> Result<String> {
    let family = match kind {
        FeatureOperationKind::Typed(family) | FeatureOperationKind::Unresolved(family) => family,
        FeatureOperationKind::Native => return Ok("native".to_owned()),
        FeatureOperationKind::Stored => return Ok("stored".to_owned()),
    };
    family_wire(family)
}

fn family_wire(family: OperationFamily) -> Result<String> {
    match json::to_value(family).context("reading an operation family wire name")? {
        Value::String(text) => Ok(text),
        _ => bail!("an operation family has a string wire name"),
    }
}

fn outcome_wire(outcome: LoweringOutcome) -> &'static str {
    match outcome {
        LoweringOutcome::Editable => "editable",
        LoweringOutcome::Frozen => "frozen",
        LoweringOutcome::Omitted => "omitted",
    }
}

fn join<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = String::new();
    for (index, item) in items.into_iter().enumerate() {
        if index != 0 {
            text.push(',');
        }
        text.push_str(&cell(item));
    }
    text
}

fn join_features(items: &[FeatureId]) -> String {
    join(items.iter().map(FeatureId::as_str))
}

fn join_parameters(items: &[ParameterId]) -> String {
    join(items.iter().map(ParameterId::as_str))
}
