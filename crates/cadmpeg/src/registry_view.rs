// SPDX-License-Identifier: Apache-2.0
//! Rendering of the registry tables for the terminal.
//!
//! `cadmpeg-registry` joins the identity registry and capability registry and
//! returns rows beside this build's encoder catalog. The column widths, the
//! word "yes", and the trailing pointer to another command are this crate's,
//! because they are what a terminal reader sees and nothing a library caller
//! should have to parse back out of a string.

use std::collections::BTreeSet;

use cadmpeg_ir::codec::write::EditSupport;
use cadmpeg_registry::{
    build_encoder, dialect_provenance, dialect_table, format_rows, DialectProvenance,
    DialectTableError, Format, FormatDialects, InputCatalog, RegistryLoadError,
};
use serde::Serialize;

use crate::commands::reporting::{command_report_json, ReportBody};

/// Prints the formats this build reads and writes.
///
/// READ and WRITE are separate columns because Inventor, CATIA, Creo, NX,
/// and SAT are read-only. EDIT is the encoder's edit support, or `no` for a
/// format without an encoder. `--json` writes the versioned command report
/// instead of this table.
pub(crate) fn print_formats(inputs: &InputCatalog, json: bool) -> anyhow::Result<()> {
    if json {
        println!(
            "{}",
            command_report_json("formats", &formats_report(inputs)?)?
        );
        return Ok(());
    }
    println!("FORMAT     READ   WRITE  EDIT                EXTENSIONS");
    for row in format_rows(inputs) {
        let edit = Format::from_name(row.id.as_str())?.map_or("no", |format| {
            edit_support_name(build_encoder(format).edit_support())
        });
        println!(
            "{:<10} {:<6} {:<6} {:<19} {}",
            row.id.as_str(),
            "yes",
            yes_no(row.write()?),
            edit,
            row.extensions.join(", ")
        );
    }
    println!();
    println!("`cadmpeg dialects [FORMAT]` lists the dialects of each format.");
    Ok(())
}

const fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

/// Prints the identity registry crossed with the capability registry.
///
/// `--json` writes the versioned command report instead of this table.
pub(crate) fn print_dialects(
    inputs: &InputCatalog,
    format: Option<&str>,
    json: bool,
) -> anyhow::Result<()> {
    if json {
        println!(
            "{}",
            command_report_json("dialects", &dialects_report(inputs, format)?)?
        );
        return Ok(());
    }
    for (index, section) in dialect_table(format)?.iter().enumerate() {
        if index > 0 {
            println!();
        }
        let name = &section.format;
        match section.catalog {
            Some(catalog) if !catalog.is_empty() => {
                let default = catalog
                    .default()
                    .map_or("none", |(_, target)| target.id.as_str());
                println!("{name}  (write targets in this build; default {default})");
            }
            Some(_) => println!("{name}  (this build writes it, with no dialect catalog)"),
            None => println!("{name}  (no encoder in this build)"),
        }
        println!(
            "  DIALECT                            READ                     WRITE                    TITLE"
        );
        for row in &section.rows {
            let is_target = section
                .catalog
                .is_some_and(|catalog| catalog.iter().any(|target| target.id == row.id));
            println!(
                "  {:<34} {:<24} {:<24} {}",
                row.id.as_str(),
                row.disposition.read.to_string(),
                if is_target {
                    format!("{} (target)", row.disposition.write)
                } else {
                    row.disposition.write.to_string()
                },
                row.title
            );
        }
    }
    Ok(())
}

const NO_EXTENSIONS: &[&str] = &[];

const fn edit_support_name(support: EditSupport) -> &'static str {
    match support {
        EditSupport::VerifiedHistory => "verified_history",
        EditSupport::UnverifiedHistory => "unverified_history",
        EditSupport::EvaluatedOnly => "evaluated_only",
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
    write_targets: Vec<String>,
    default_write_target: Option<String>,
    declared_dialect_count: usize,
}

fn formats_report(inputs: &InputCatalog) -> Result<FormatsPayload, DialectTableError> {
    let declared = dialect_table(None)?;
    let mut seen = BTreeSet::new();
    let mut formats = Vec::new();
    for row in format_rows(inputs) {
        let id = row.id.as_str().to_owned();
        seen.insert(id.clone());
        let writable = Format::from_name(&id)?;
        let compiled_writer = writable.is_some();
        let (edit_support, write_targets, default_write_target) = writable.map_or_else(
            || (None, Vec::new(), None),
            |format| {
                let encoder = build_encoder(format);
                let catalog = encoder.targets();
                (
                    Some(edit_support_name(encoder.edit_support())),
                    catalog
                        .iter()
                        .map(|target| target.id.as_str().to_owned())
                        .collect(),
                    catalog
                        .default()
                        .map(|(_, target)| target.id.as_str().to_owned()),
                )
            },
        );
        formats.push(FormatEntry {
            declared_dialect_count: declared
                .iter()
                .find(|section| section.format == id)
                .map_or(0, |section| section.rows.len()),
            format: id,
            compiled_reader: true,
            compiled_writer,
            edit_support,
            extensions: row.extensions,
            write_targets,
            default_write_target,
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
            extensions: NO_EXTENSIONS,
            write_targets: Vec::new(),
            default_write_target: None,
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
    default_write_target: Option<String>,
    write_targets: Vec<String>,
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
    let write_targets = section.catalog.map_or_else(Vec::new, |catalog| {
        catalog
            .iter()
            .map(|target| target.id.as_str().to_owned())
            .collect()
    });
    DialectSectionEntry {
        compiled_reader: inputs
            .descriptors()
            .any(|descriptor| descriptor.format_id().as_str() == section.format),
        compiled_writer: section.catalog.is_some(),
        default_write_target: section.catalog.and_then(|catalog| {
            catalog
                .default()
                .map(|(_, target)| target.id.as_str().to_owned())
        }),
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
        write_targets,
    }
}

/// The `dialect:` lines human-readable commands print.
///
/// Three sources in one sentence: the matched id, the declared read
/// disposition, and the write targets this build can synthesize. `None` when
/// the codec reported no dialects at all, which is the honest output for a
/// codec that does not classify.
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

/// The part of a dialect id after its format prefix.
fn suffix(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, rest)| rest)
}

#[cfg(test)]
mod tests {
    use super::dialect_lines;

    /// The provenance line names the id, the read disposition, and the
    /// catalog. It is what `cadmpeg inspect` prints, so a change to any of the
    /// three sources shows up here.
    #[cfg(feature = "rhino")]
    #[test]
    fn the_provenance_line_joins_the_match_the_registry_and_the_catalog() {
        use cadmpeg_core::dialect::{DialectLayers, DialectMatch};

        let dialects = DialectLayers::of(DialectMatch::admitted(cadmpeg_core::dialect_id!(
            "rhino:archive-50"
        )));
        let lines = dialect_lines(Some(&dialects)).expect("embedded registry loads");
        let line = &lines[0];
        assert!(line.starts_with("dialect: rhino:archive-50 — "), "{line}");
        assert!(line.contains("read "), "{line}");
        assert!(line.contains("write targets archive-50"), "{line}");
        assert!(line.contains("archive-80"), "{line}");
    }

    /// A codec that classified nothing prints no dialect line.
    #[test]
    fn no_dialects_is_no_line() {
        assert!(dialect_lines(None)
            .expect("embedded registry loads")
            .is_empty());
    }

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
