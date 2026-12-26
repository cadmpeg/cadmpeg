// SPDX-License-Identifier: Apache-2.0
//! Rendering of the registry tables for the terminal.
//!
//! `cadmpeg-registry` joins the identity registry and capability registry and
//! returns rows beside this build's encoder catalog. The column widths, the
//! word "yes", and the trailing pointer to another command are this crate's,
//! because they are what a terminal reader sees and nothing a library caller
//! should have to parse back out of a string.

use std::collections::BTreeSet;

use cadmpeg_core::target::TargetCatalog;
use cadmpeg_ir::codec::write::EditSupport;
use cadmpeg_registry::{
    build_encoder, dialect_provenance, dialect_table, format_rows, DialectProvenance,
    DialectTableError, Format, FormatDialects, InputCatalog, RegistryLoadError,
};
use serde::Serialize;

use crate::commands::reporting::{command_report_json, ReportBody};

pub(crate) fn print_formats(inputs: &InputCatalog, json: bool) -> anyhow::Result<()> {
    let report = formats_report(inputs)?;
    if json {
        println!("{}", command_report_json("formats", &report)?);
        return Ok(());
    }
    println!("FORMAT     READ   WRITE  EDIT                EXTENSIONS");
    for row in report.formats.iter().filter(|row| row.compiled_reader) {
        println!(
            "{:<10} {:<6} {:<6} {:<19} {}",
            row.format,
            "yes",
            if row.compiled_writer { "yes" } else { "no" },
            row.edit_support.unwrap_or("no"),
            row.extensions.join(", ")
        );
    }
    println!();
    println!("`cadmpeg dialects [FORMAT]` lists the dialects of each format.");
    Ok(())
}

pub(crate) fn print_dialects(
    inputs: &InputCatalog,
    format: Option<&str>,
    json: bool,
) -> anyhow::Result<()> {
    let report = dialects_report(inputs, format)?;
    if json {
        println!("{}", command_report_json("dialects", &report)?);
        return Ok(());
    }
    for (index, section) in report.formats.iter().enumerate() {
        if index > 0 {
            println!();
        }
        let name = &section.format;
        let WriteTargets { ids, default } = &section.targets;
        if !section.compiled_writer {
            println!("{name}  (no encoder in this build)");
        } else if ids.is_empty() {
            println!("{name}  (this build writes it, with no dialect catalog)");
        } else {
            let default = default.as_deref().unwrap_or("none");
            println!("{name}  (write targets in this build; default {default})");
        }
        println!(
            "  DIALECT                            READ                     WRITE                    TITLE"
        );
        for row in &section.dialects {
            let target = if row.compiled_write_target {
                " (target)"
            } else {
                ""
            };
            println!(
                "  {:<34} {:<24} {:<24} {}",
                row.id,
                row.declared_read,
                format!("{}{target}", row.declared_write),
                row.title
            );
        }
    }
    Ok(())
}

const fn edit_support_name(support: EditSupport) -> &'static str {
    match support {
        EditSupport::VerifiedHistory => "verified_history",
        EditSupport::UnverifiedHistory => "unverified_history",
        EditSupport::EvaluatedOnly => "evaluated_only",
    }
}

/// The dialects this build writes for one format.
#[derive(Debug, Default, Serialize)]
struct WriteTargets {
    #[serde(rename = "write_targets")]
    ids: Vec<String>,
    #[serde(rename = "default_write_target")]
    default: Option<String>,
}

impl WriteTargets {
    fn of(catalog: TargetCatalog) -> Self {
        Self {
            ids: catalog
                .iter()
                .map(|target| target.id.as_str().to_owned())
                .collect(),
            default: catalog
                .default()
                .map(|(_, target)| target.id.as_str().to_owned()),
        }
    }
}

#[derive(Debug, Serialize)]
struct FormatsPayload {
    formats: Vec<FormatEntry>,
}

impl ReportBody for FormatsPayload {}

#[derive(Debug, Serialize)]
struct FormatEntry {
    format: String,
    compiled_reader: bool,
    compiled_writer: bool,
    edit_support: Option<&'static str>,
    extensions: &'static [&'static str],
    #[serde(flatten)]
    targets: WriteTargets,
    declared_dialect_count: usize,
}

fn formats_report(inputs: &InputCatalog) -> Result<FormatsPayload, DialectTableError> {
    let declared = dialect_table(None)?;
    let mut seen = BTreeSet::new();
    let mut formats = Vec::new();
    for row in format_rows(inputs) {
        let id = row.id.as_str().to_owned();
        seen.insert(id.clone());
        let encoder = Format::from_name(&id)?.map(build_encoder);
        formats.push(FormatEntry {
            declared_dialect_count: declared
                .iter()
                .find(|section| section.format == id)
                .map_or(0, |section| section.rows.len()),
            format: id,
            compiled_reader: true,
            compiled_writer: encoder.is_some(),
            edit_support: encoder
                .as_ref()
                .map(|encoder| edit_support_name(encoder.edit_support())),
            extensions: row.extensions,
            targets: encoder.map_or_else(WriteTargets::default, |encoder| {
                WriteTargets::of(encoder.targets())
            }),
        });
    }
    for section in declared {
        if seen.contains(&section.format) {
            continue;
        }
        formats.push(FormatEntry {
            declared_dialect_count: section.rows.len(),
            format: section.format,
            compiled_reader: false,
            compiled_writer: false,
            edit_support: None,
            extensions: &[],
            targets: WriteTargets::default(),
        });
    }
    Ok(FormatsPayload { formats })
}

#[derive(Debug, Serialize)]
struct DialectsPayload {
    formats: Vec<DialectSectionEntry>,
}

impl ReportBody for DialectsPayload {}

#[derive(Debug, Serialize)]
struct DialectSectionEntry {
    format: String,
    compiled_reader: bool,
    compiled_writer: bool,
    #[serde(flatten)]
    targets: WriteTargets,
    dialects: Vec<DialectRowEntry>,
}

#[derive(Debug, Serialize)]
struct DialectRowEntry {
    id: String,
    title: String,
    declared_read: String,
    declared_write: String,
    compiled_write_target: bool,
}

fn dialects_report(
    inputs: &InputCatalog,
    format: Option<&str>,
) -> Result<DialectsPayload, DialectTableError> {
    Ok(DialectsPayload {
        formats: dialect_table(format)?
            .iter()
            .map(|section| dialect_section(inputs, section))
            .collect(),
    })
}

fn dialect_section(inputs: &InputCatalog, section: &FormatDialects) -> DialectSectionEntry {
    DialectSectionEntry {
        compiled_reader: inputs
            .descriptors()
            .any(|descriptor| descriptor.format_id().as_str() == section.format),
        compiled_writer: section.catalog.is_some(),
        dialects: section
            .rows
            .iter()
            .map(|row| DialectRowEntry {
                compiled_write_target: section
                    .catalog
                    .is_some_and(|catalog| catalog.iter().any(|target| target.id == row.id)),
                declared_read: row.disposition.read.to_string(),
                declared_write: row.disposition.write.to_string(),
                id: row.id.as_str().to_owned(),
                title: row.title.clone(),
            })
            .collect(),
        format: section.format.clone(),
        targets: section
            .catalog
            .map_or_else(WriteTargets::default, WriteTargets::of),
    }
}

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

#[cfg(test)]
mod tests {
    use super::dialect_lines;

    #[test]
    fn every_classified_layer_gets_a_human_line() {
        use cadmpeg_core::dialect::{DialectLayers, DialectMatch};

        let dialects = DialectLayers::of(DialectMatch::admitted(cadmpeg_core::dialect_id!(
            "sldprt:2024"
        )))
        .with(DialectMatch::admitted(cadmpeg_core::dialect_id!(
            "acis:sat-32"
        )))
        .expect("distinct dialect layer keys");
        assert_eq!(
            dialect_lines(Some(&dialects))
                .expect("embedded registry loads")
                .len(),
            2
        );
        assert_eq!(
            dialect_lines(Some(&dialects)).expect("embedded registry loads")[1],
            "dialect: acis:sat-32"
        );
    }
}
