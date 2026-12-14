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
/// Two columns, because reading and writing differ per format: Inventor,
/// CATIA, Creo, NX, and SAT are read-only, and one column would have to
/// misstate one half of each of them. `--json` writes the versioned command
/// report instead of this table.
pub(crate) fn print_formats(inputs: &InputCatalog, json: bool) -> anyhow::Result<()> {
    if json {
        println!(
            "{}",
            command_report_json("formats", &formats_report(inputs)?)?
        );
        return Ok(());
    }
    println!("FORMAT     READ   WRITE  EXTENSIONS");
    for row in format_rows(inputs) {
        println!(
            "{:<10} {:<6} {:<6} {}",
            row.id,
            "yes",
            yes_no(row.write()?),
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
                row.disposition.read,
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
    id: String,
    compiled_reader: bool,
    compiled_writer: bool,
    edit_support: Option<&'static str>,
    extensions: &'static [&'static str],
    write_dialects: Vec<String>,
    default_write_dialect: Option<String>,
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
        let (edit_support, write_dialects, default_write_dialect) = writable.map_or_else(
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
            id,
            compiled_reader: true,
            compiled_writer,
            edit_support,
            extensions: row.extensions,
            write_dialects,
            default_write_dialect,
        });
    }
    for section in declared {
        if seen.contains(&section.format) {
            continue;
        }
        formats.push(FormatEntry {
            declared_dialect_count: section.rows.len(),
            id: section.format,
            compiled_reader: false,
            compiled_writer: false,
            edit_support: None,
            extensions: NO_EXTENSIONS,
            write_dialects: Vec::new(),
            default_write_dialect: None,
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

    const EDIT_LEVELS: &[&str] = &["verified_history", "unverified_history", "evaluated_only"];

    fn formats_value() -> serde_json::Value {
        let inputs = cadmpeg_registry::InputCatalog::with_builtins();
        let text = crate::commands::reporting::command_report_json(
            "formats",
            super::formats_report(&inputs).expect("embedded registry loads"),
        )
        .expect("formats report serializes");
        serde_json::from_str(&text).expect("formats report is JSON")
    }

    fn row<'a>(value: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
        value["formats"]
            .as_array()
            .expect("formats array")
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("missing format {id}"))
    }

    #[test]
    fn formats_json_lists_compiled_readers_before_declared_formats() {
        let inputs = cadmpeg_registry::InputCatalog::with_builtins();
        let report = super::formats_report(&inputs).expect("embedded registry loads");
        let value = formats_value();
        assert_eq!(value["command"], "formats");
        assert_eq!(value["status"], "ok");
        assert!(value["refusal"].is_null());
        assert_eq!(value["ir_version"], cadmpeg_ir::IR_VERSION);
        assert!(value["generator"]
            .as_str()
            .is_some_and(|generator| generator.starts_with("cadmpeg ")));

        let compiled: Vec<&str> = report
            .formats
            .iter()
            .filter(|row| row.compiled_reader)
            .map(|row| row.id.as_str())
            .collect();
        let rows: Vec<&str> = cadmpeg_registry::format_rows(&inputs)
            .iter()
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(compiled, rows);
        let declared = cadmpeg_registry::dialect_table(None).expect("embedded registry loads");
        let declared_only: Vec<&str> = report
            .formats
            .iter()
            .filter(|row| !row.compiled_reader)
            .map(|row| row.id.as_str())
            .collect();
        let expected: Vec<&str> = declared
            .iter()
            .filter(|section| !rows.contains(&section.format.as_str()))
            .map(|section| section.format.as_str())
            .collect();
        assert_eq!(declared_only, expected);
        assert!(compiled.contains(&"cadir"));
        assert!(declared_only.contains(&"acis"));

        for row in &report.formats {
            assert_eq!(
                row.compiled_writer,
                row.edit_support.is_some(),
                "{}",
                row.id
            );
            if let Some(level) = row.edit_support {
                assert!(EDIT_LEVELS.contains(&level), "{level}");
            }
            if row.compiled_reader {
                continue;
            }
            assert!(!row.compiled_writer, "{}", row.id);
            assert!(row.extensions.is_empty(), "{}", row.id);
            assert!(row.write_dialects.is_empty(), "{}", row.id);
            assert!(row.default_write_dialect.is_none(), "{}", row.id);
            assert!(row.declared_dialect_count > 0, "{}", row.id);
        }

        let cadir = row(&value, "cadir");
        assert_eq!(cadir["compiled_reader"], true);
        assert_eq!(cadir["compiled_writer"], true);
        assert_eq!(cadir["edit_support"], "verified_history");
        assert_eq!(cadir["declared_dialect_count"], 0);
        assert_eq!(cadir["write_dialects"], cadmpeg_core::json!([]));
        assert!(cadir["default_write_dialect"].is_null());
        let extensions = cadir["extensions"].as_array().expect("extensions");
        assert!(extensions.iter().any(|extension| extension == "cadir"));
        assert!(extensions.iter().any(|extension| extension == "json"));

        let acis = row(&value, "acis");
        assert_eq!(acis["compiled_reader"], false);
        assert_eq!(acis["compiled_writer"], false);
        assert!(acis["edit_support"].is_null());
        assert_eq!(acis["extensions"], cadmpeg_core::json!([]));

        #[cfg(feature = "step")]
        {
            let step = row(&value, "step");
            assert_eq!(step["compiled_reader"], true);
            assert_eq!(step["compiled_writer"], true);
            assert_eq!(step["edit_support"], "evaluated_only");
            assert_eq!(step["default_write_dialect"], "step:ap214");
            let dialects = step["write_dialects"].as_array().expect("write dialects");
            assert!(dialects.iter().any(|id| id == "step:ap214"));
            assert!(dialects.iter().all(|id| id != "step:unknown"));
            let declared = step["declared_dialect_count"].as_u64().expect("count");
            let compiled_targets = u64::try_from(dialects.len()).expect("target count");
            assert!(declared > compiled_targets);
        }
    }

    #[test]
    fn dialects_json_separates_declared_dispositions_from_compiled_targets() {
        let inputs = cadmpeg_registry::InputCatalog::with_builtins();
        let report = super::dialects_report(&inputs, None).expect("embedded registry loads");
        let text = crate::commands::reporting::command_report_json("dialects", &report)
            .expect("dialects report serializes");
        let value: serde_json::Value =
            serde_json::from_str(&text).expect("dialects report is JSON");
        assert_eq!(value["command"], "dialects");
        assert_eq!(value["status"], "ok");
        assert!(value["refusal"].is_null());
        assert_eq!(value["ir_version"], cadmpeg_ir::IR_VERSION);

        let sections = value["formats"].as_array().expect("format sections");
        assert_eq!(sections.len(), report.formats.len());
        let acis = sections
            .iter()
            .find(|section| section["format"] == "acis")
            .expect("acis section");
        assert_eq!(acis["compiled_reader"], false);
        assert_eq!(acis["compiled_writer"], false);
        assert!(acis["default_write_target"].is_null());
        assert_eq!(acis["write_targets"], cadmpeg_core::json!([]));
        let acis_rows = acis["dialects"].as_array().expect("acis dialects");
        assert!(!acis_rows.is_empty());
        assert!(acis_rows
            .iter()
            .all(|row| row["compiled_write_target"] == false));
        assert!(acis_rows.iter().all(|row| {
            row["declared_read"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
                && row["declared_write"]
                    .as_str()
                    .is_some_and(|text| !text.is_empty() && !text.contains("(target)"))
        }));

        let step_only =
            super::dialects_report(&inputs, Some("step")).expect("step is a declared format");
        assert_eq!(step_only.formats.len(), 1);
        assert_eq!(step_only.formats[0].format, "step");
        let unknown = step_only.formats[0]
            .dialects
            .iter()
            .find(|row| row.id == "step:unknown")
            .expect("step:unknown");
        assert!(!unknown.compiled_write_target);
        assert!(!unknown.declared_read.is_empty());
        assert!(!unknown.declared_write.contains("(target)"));

        #[cfg(feature = "step")]
        {
            let step = &step_only.formats[0];
            assert!(step.compiled_reader);
            assert!(step.compiled_writer);
            assert_eq!(step.default_write_target.as_deref(), Some("step:ap214"));
            assert!(step.write_targets.iter().any(|id| id == "step:ap214"));
            let ap214 = step
                .dialects
                .iter()
                .find(|row| row.id == "step:ap214")
                .expect("step:ap214");
            assert!(ap214.compiled_write_target);
        }
        #[cfg(not(feature = "step"))]
        {
            let step = &step_only.formats[0];
            assert!(!step.compiled_reader);
            assert!(!step.compiled_writer);
            assert!(step.default_write_target.is_none());
            assert!(step.write_targets.is_empty());
            assert!(step.dialects.iter().all(|row| !row.compiled_write_target));
        }
    }

    #[test]
    fn dialects_json_rejects_an_unknown_format() {
        let inputs = cadmpeg_registry::InputCatalog::with_builtins();
        let error = super::dialects_report(&inputs, Some("nosuch"))
            .expect_err("an unknown format has no section");
        let message = error.to_string();
        assert!(message.contains("nosuch"), "{message}");
        assert!(
            message.contains("step") || message.contains("cadir"),
            "{message}"
        );
    }
}
