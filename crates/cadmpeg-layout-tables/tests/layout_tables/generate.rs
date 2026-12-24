// SPDX-License-Identifier: Apache-2.0
//! Rendering and code generation for the record-layout tables.
//!
//! Two emitters over one validated table: `render` writes the `<format>.md`
//! page the specification links to, and `emit_layout_rs` writes the owning
//! crate's `src/layout.rs` constants. Neither validates; both assume the table
//! already passed `validate`.

mod read_set;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::process::Command;

use crate::{
    decode_field_value, is_multibyte_scalar, normalize, parse_token_tag, rust_byte_array, rust_hex,
    rust_token_ty, token_const_name, type_width, DiscrepancyKind, Field, LayoutFile, Record,
    RecordKind, Source, TokenConst, TokenDecl,
};

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Render a layout file as the markdown page the specification links to.
pub(crate) fn render(file: &LayoutFile) -> String {
    let mut out = String::new();
    render_into(&mut out, file).expect("a String write cannot fail");
    out
}

fn render_into(out: &mut String, file: &LayoutFile) -> std::fmt::Result {
    writeln!(
        out,
        "<!-- Generated from docs/layouts/{}.toml by",
        file.format
    )?;
    writeln!(
        out,
        "     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;"
    )?;
    writeln!(
        out,
        "     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->"
    )?;
    writeln!(out)?;
    writeln!(out, "# `{}` record layouts", file.format)?;
    writeln!(out)?;
    writeln!(out, "Source of truth: [`{0}`](../../{0}).", file.spec)?;
    writeln!(out, "Table source: `docs/layouts/{}.toml`.", file.format)?;
    if !file.note.trim().is_empty() {
        writeln!(out)?;
        writeln!(out, "{}", file.note.trim())?;
    }

    if !file.types.is_empty() {
        writeln!(out, "\n## Composite types\n")?;
        writeln!(out, "| Type | Bytes | Endianness | Meaning |")?;
        writeln!(out, "| ---- | ----: | ---------- | ------- |")?;
        for decl in &file.types {
            writeln!(
                out,
                "| `{}` | {} | {} | {} |",
                decl.name,
                decl.bytes,
                decl.endianness,
                cell(&decl.note)
            )?;
        }
    }

    if !file.tokens.is_empty() {
        writeln!(out, "\n## Tag inventory\n")?;
        writeln!(out, "| Tag | Name | Payload | Meaning | Spec |")?;
        writeln!(out, "| --- | ---- | ------: | ------- | ---- |")?;
        for token in &file.tokens {
            let payload = token
                .payload_bytes
                .map_or_else(|| "variable".to_string(), |n| format!("{n} B"));
            writeln!(
                out,
                "| `{}` | {} | {} | {} | §{} |",
                token.tag,
                cell(&token.name),
                payload,
                cell(&token.note),
                token.section
            )?;
        }
    }

    for record in &file.records {
        writeln!(out, "\n## `{}`\n", record.name)?;
        let kind = match record.kind {
            RecordKind::Byte => "byte offsets",
            RecordKind::Slot => "ordered slots (no stated byte offsets)",
            RecordKind::Column => "1-based character columns",
        };
        let size = record
            .size
            .map_or_else(|| "not stated".to_string(), |s| format!("{s} B"));
        writeln!(
            out,
            "Spec §{} · layout: {kind} · size: {size}",
            record.section
        )?;
        if !record.dialects.is_empty() {
            writeln!(
                out,
                "\nDialects: {}",
                record
                    .dialects
                    .iter()
                    .map(|id| format!("`{id}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )?;
        }
        if !record.note.trim().is_empty() {
            writeln!(out, "\n{}", record.note.trim())?;
        }
        if !record.parsed_by.is_empty() {
            writeln!(out, "\nParsed by:")?;
            for path in &record.parsed_by {
                writeln!(out, "- `{path}`")?;
            }
        }
        writeln!(out)?;
        match record.kind {
            RecordKind::Byte => {
                writeln!(
                    out,
                    "| Offset | Size | Field | Type | Endian | Src | Meaning |"
                )?;
                writeln!(
                    out,
                    "| -----: | ---: | ----- | ---- | ------ | --- | ------- |"
                )?;
            }
            RecordKind::Slot => {
                writeln!(out, "| # | Slot | Type | Endian | Src | Meaning |")?;
                writeln!(out, "| -: | ---- | ---- | ------ | --- | ------- |")?;
            }
            RecordKind::Column => {
                writeln!(out, "| Columns | Field | Type | Src | Meaning |")?;
                writeln!(out, "| ------- | ----- | ---- | --- | ------- |")?;
            }
        }
        let custom: BTreeMap<String, u64> = file
            .types
            .iter()
            .map(|t| (t.name.clone(), t.bytes))
            .collect();
        let mut rows: Vec<(u64, String)> = Vec::new();
        for (index, field) in record.fields.iter().enumerate() {
            let endian = field
                .endianness
                .as_deref()
                .or(record.endianness.as_deref())
                .or(file.endianness.as_deref())
                .unwrap_or("—");
            let src = match field.source {
                Source::Spec => "spec",
                Source::Derived => "derived",
                Source::Code => "code",
            };
            let mut meaning = if field.note.trim().is_empty() {
                cell(&field.anchor)
            } else {
                cell(&field.note)
            };
            if let Some(raw) = &field.value {
                write!(meaning, " · value `{raw}`")?;
            }
            match record.kind {
                RecordKind::Byte => {
                    let offset = field.offset.unwrap_or(0);
                    let width = type_width(&field.ty, &custom)
                        .ok()
                        .flatten()
                        .map_or_else(|| "?".to_string(), |w| w.to_string());
                    rows.push((
                        offset,
                        format!(
                            "| {offset} | {width} | `{}` | `{}` | {endian} | {src} | {meaning} |",
                            field.name, field.ty
                        ),
                    ));
                }
                RecordKind::Slot => {
                    rows.push((
                        cadmpeg_core::decode::u64_from_index(index),
                        format!(
                            "| {index} | `{}` | `{}` | {endian} | {src} | {meaning} |",
                            field.name, field.ty
                        ),
                    ));
                }
                RecordKind::Column => {
                    let columns = field.columns.clone().unwrap_or_default();
                    let start = columns
                        .split_once('-')
                        .and_then(|(a, _)| a.trim().parse().ok())
                        .unwrap_or(0);
                    rows.push((
                        start,
                        format!(
                            "| {columns} | `{}` | `{}` | {src} | {meaning} |",
                            field.name, field.ty
                        ),
                    ));
                }
            }
        }
        if record.kind != RecordKind::Slot {
            rows.sort_by_key(|(key, _)| *key);
        }
        for (_, row) in &rows {
            writeln!(out, "{row}")?;
        }
        if !record.gaps.is_empty() {
            writeln!(out, "\nUnstated regions:\n")?;
            for gap in &record.gaps {
                writeln!(
                    out,
                    "- `{}..{}` ({} B): {}",
                    gap.offset,
                    gap.offset + gap.size,
                    gap.size,
                    gap.note.trim()
                )?;
            }
        }
        if !record.discrepancies.is_empty() {
            writeln!(out, "\n**Discrepancies:**\n")?;
            for item in &record.discrepancies {
                writeln!(out, "- {}", item.note.trim())?;
            }
        }
        if !record.code.is_empty() {
            writeln!(out, "\nCross-checked against code:\n")?;
            for check in &record.code {
                writeln!(out, "- `{}` — {}", check.path, check.note.trim())?;
            }
        }
    }

    if !file.not_applicable.is_empty() {
        writeln!(out, "\n## Not tabulated\n")?;
        writeln!(out, "| Area | Spec | Reason |")?;
        writeln!(out, "| ---- | ---- | ------ |")?;
        for entry in &file.not_applicable {
            writeln!(
                out,
                "| {} | §{} | {} |",
                cell(&entry.area),
                entry.section,
                cell(&entry.reason)
            )?;
        }
    }

    Ok(())
}

/// Escape a value for a markdown table cell.
fn cell(text: &str) -> String {
    normalize(text).replace('|', "\\|")
}

// ---------------------------------------------------------------------------
// Generated layout constants
// ---------------------------------------------------------------------------

/// Table stem → generated Rust path, repo-relative. `step` is absent because
/// it has no byte-layout records.
pub(crate) const GENERATED_LAYOUT_RS: &[(&str, &str)] = &[
    ("asm", "crates/cadmpeg-asm/src/layout.rs"),
    ("catia", "crates/cadmpeg-codec-catia/src/layout.rs"),
    ("creo", "crates/cadmpeg-codec-creo/src/layout.rs"),
    ("creo_view_pvz", "crates/cadmpeg-codec-pvz/src/layout.rs"),
    ("edrawings", "crates/cadmpeg-codec-edrawings/src/layout.rs"),
    ("f3d", "crates/cadmpeg-codec-f3d/src/layout.rs"),
    ("freecad", "crates/cadmpeg-codec-freecad/src/layout.rs"),
    ("iges", "crates/cadmpeg-codec-iges/src/layout.rs"),
    ("inventor", "crates/cadmpeg-codec-inventor/src/layout.rs"),
    ("ironcad", "crates/cadmpeg-codec-ironcad/src/layout.rs"),
    ("nx", "crates/cadmpeg-codec-nx/src/layout.rs"),
    ("parasolid", "crates/cadmpeg-parasolid/src/layout.rs"),
    (
        "property_set",
        "crates/cadmpeg-container/src/property_set/layout.rs",
    ),
    ("protein", "crates/cadmpeg-protein/src/layout.rs"),
    ("rhino", "crates/cadmpeg-codec-rhino/src/layout.rs"),
    ("sldprt", "crates/cadmpeg-codec-sldprt/src/layout.rs"),
    ("solidedge", "crates/cadmpeg-codec-solidedge/src/layout.rs"),
    ("usd", "crates/cadmpeg-codec-usd/src/layout.rs"),
    ("zip", "crates/cadmpeg-container/src/layout.rs"),
];

pub(crate) fn external_layout_files(
    format: &str,
    rendered: &mut String,
) -> Result<Vec<(String, String)>, String> {
    if format != "f3d" {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for module in [
        "base_feature_class_452_262_compact",
        "base_feature_class_452_262_expanded",
    ] {
        let opening = format!("pub(crate) mod {module} {{\n");
        let start = rendered.find(&opening).ok_or_else(|| {
            format!("external layout module {module} is absent from generated output")
        })?;
        let body_start = start + opening.len();
        let body_end = body_start
            + rendered[body_start..].find("\n}").ok_or_else(|| {
                format!("external layout module {module} has no closing boundary")
            })?;
        let mut body = rendered.lines().next().unwrap_or_default().to_string();
        body.push('\n');
        body.push_str(&rendered[body_start..body_end]);
        body.push('\n');
        files.push((format!("layout/{module}.rs"), body));
        rendered.replace_range(start..body_end + 2, &format!("pub(crate) mod {module};"));
    }
    Ok(files)
}

const RUST_KEYWORDS: &[&str] = &[
    "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "union", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

fn is_snake_case(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    let mut prev_underscore = false;
    for c in chars {
        if c == '_' {
            if prev_underscore {
                return false;
            }
            prev_underscore = true;
            continue;
        }
        if !c.is_ascii_lowercase() && !c.is_ascii_digit() {
            return false;
        }
        prev_underscore = false;
    }
    !prev_underscore
}

fn check_ident(kind: &str, name: &str, at: &str, errors: &mut Vec<String>) {
    if !is_snake_case(name) {
        errors.push(format!("{at}: {kind} `{name}` is not snake_case"));
    }
    if RUST_KEYWORDS.contains(&name) {
        errors.push(format!("{at}: {kind} `{name}` is a Rust keyword"));
    }
}

fn resolved_endian<'a>(
    file: &'a LayoutFile,
    record: &'a Record,
    field: &'a Field,
) -> Option<&'a str> {
    field
        .endianness
        .as_deref()
        .or(record.endianness.as_deref())
        .or(file.endianness.as_deref())
}

fn endian_phrase(endian: Option<&str>) -> Option<&'static str> {
    match endian {
        Some("little") => Some("little-endian"),
        Some("big") => Some("big-endian"),
        Some("unstated") => Some("endianness unstated"),
        _ => None,
    }
}

fn fence_text(text: &str) -> String {
    normalize(text).replace("```", "'''")
}

fn record_doc(record: &Record, text: &str) -> String {
    if record.rust_doc_attributes {
        format!("#[doc = {text:?}]")
    } else if text.is_empty() {
        "///".to_owned()
    } else {
        format!("/// {text}")
    }
}

/// Turn one validated table into the checked-in `layout.rs` source.
pub(crate) fn emit_layout_rs(
    file: &LayoutFile,
    source_root: &std::path::Path,
) -> Result<String, Vec<String>> {
    let reads = read_set::layout_reads(source_root).map_err(|error| vec![error])?;
    emit_layout_source(file, &reads).map_err(|failure| match failure {
        EmitFailure::Invalid(errors) => errors,
        EmitFailure::Format(error) => vec![error.to_string()],
    })
}

/// Why one layout module could not be emitted.
enum EmitFailure {
    /// The layout file states a name or an offset the emitter refuses.
    Invalid(Vec<String>),
    /// The emitter could not write its output.
    Format(std::fmt::Error),
}

impl From<std::fmt::Error> for EmitFailure {
    fn from(error: std::fmt::Error) -> Self {
        Self::Format(error)
    }
}

fn emit_layout_source(file: &LayoutFile, reads: &read_set::Reads) -> Result<String, EmitFailure> {
    let mut errors = Vec::new();
    let mut omitted = Vec::new();
    let mut modules = String::new();

    for record in &file.records {
        let at = format!("{}: record `{}`", file.format, record.name);
        if record.kind != RecordKind::Byte {
            continue;
        }
        if !record.discrepancies.is_empty() {
            let kinds: Vec<&str> = record
                .discrepancies
                .iter()
                .map(|d| match d.kind {
                    DiscrepancyKind::SizeMismatch => "size_mismatch",
                    DiscrepancyKind::Overlap => "overlap",
                })
                .collect();
            let note = record
                .discrepancies
                .first()
                .map(|d| fence_text(&d.note))
                .unwrap_or_default();
            omitted.push(format!(
                "// - `{}` ({}): {note}",
                record.name,
                kinds.join(", ")
            ));
            continue;
        }

        check_ident("record", &record.name, &at, &mut errors);
        let mut seen = BTreeSet::new();
        let mut fields_out = String::new();
        for field in &record.fields {
            let at = format!("{at}, field `{}`", field.name);
            if field.name == "len" {
                errors.push(format!(
                    "{at}: field name `len` collides with the record length constant `LEN`"
                ));
            }
            if !is_snake_case(&field.name) {
                errors.push(format!("{at}: field `{}` is not snake_case", field.name));
            }
            let const_name = field.name.to_ascii_uppercase();
            if !seen.insert(const_name.clone()) {
                errors.push(format!("{at}: constant `{const_name}` already emitted"));
            }
            let Some(offset) = field.offset else {
                errors.push(format!("{at}: byte field has no offset"));
                continue;
            };
            let ty_part = if is_multibyte_scalar(&field.ty) {
                match endian_phrase(resolved_endian(file, record, field)) {
                    Some(endian) => format!("`{}`, {endian}", field.ty),
                    None => format!("`{}`", field.ty),
                }
            } else {
                format!("`{}`", field.ty)
            };
            if reads.contains(&record.name, &const_name) {
                writeln!(
                    fields_out,
                    "    {}",
                    record_doc(
                        record,
                        &format!(
                            "Offset of `{}` ({ty_part}). Spec §{}.",
                            field.name, record.section
                        )
                    )
                )?;
                if reads.test_only(&record.name, &const_name) {
                    writeln!(fields_out, "    #[cfg(test)]")?;
                }
                writeln!(
                    fields_out,
                    "    pub(crate) const {const_name}: usize = {offset};"
                )?;
            }
            if let Some(raw) = &field.value {
                let value_name = format!("{const_name}_VALUE");
                if !seen.insert(value_name.clone()) {
                    errors.push(format!("{at}: constant `{value_name}` already emitted"));
                }
                let custom: BTreeMap<String, u64> = file
                    .types
                    .iter()
                    .map(|t| (t.name.clone(), t.bytes))
                    .collect();
                let width = type_width(&field.ty, &custom).ok().flatten();
                match decode_field_value(raw, &field.ty, width) {
                    Ok(binding) => {
                        if reads.contains(&record.name, &value_name) {
                            writeln!(
                                fields_out,
                                "    {}",
                                record_doc(
                                    record,
                                    &format!(
                                        "Stated value of `{}` (`{}`). Spec §{}.",
                                        field.name, field.ty, record.section
                                    )
                                )
                            )?;
                            if reads.test_only(&record.name, &value_name) {
                                writeln!(fields_out, "    #[cfg(test)]")?;
                            }
                            writeln!(fields_out, "    pub(crate) const {value_name}: {binding};")?;
                        }
                    }
                    Err(message) => errors.push(format!("{at}: {message}")),
                }
            }
        }

        for (name, read) in [
            ("TEMPLATE", reads.contains(&record.name, "TEMPLATE")),
            ("UNSTATED", reads.contains(&record.name, "UNSTATED")),
        ] {
            if !read {
                continue;
            }
            let (template, unstated) = match record_template(file, record) {
                Ok(parts) => parts,
                Err(message) => {
                    errors.push(format!("{at}: {message}"));
                    continue;
                }
            };
            let (doc, ty, value) = if name == "TEMPLATE" {
                (
                    "The record with each stated field value at its offset and zero bytes elsewhere.",
                    format!("[u8; {}]", template.len()),
                    rust_byte_array(&template),
                )
            } else {
                (
                    "The `(offset, width)` of each field with no stated value, the header included.",
                    format!("[(usize, usize); {}]", unstated.len()),
                    format!(
                        "[{}]",
                        unstated
                            .iter()
                            .map(|(offset, width)| format!("({offset}, {width})"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            };
            writeln!(
                fields_out,
                "    {}",
                record_doc(record, &format!("{doc} Spec §{}.", record.section))
            )?;
            if reads.test_only(&record.name, name) {
                writeln!(fields_out, "    #[cfg(test)]")?;
            }
            writeln!(fields_out, "    pub(crate) const {name}: {ty} = {value};")?;
        }

        if fields_out.is_empty() && !reads.contains(&record.name, "LEN") {
            continue;
        }
        writeln!(
            modules,
            "{}",
            record_doc(
                record,
                &format!("Byte offsets for the `{}` record.", record.name)
            )
        )?;
        writeln!(modules, "{}", record_doc(record, ""))?;
        match record.size {
            Some(size) => {
                writeln!(
                    modules,
                    "{}",
                    record_doc(
                        record,
                        &format!("Spec §{}. Record length {size} B.", record.section)
                    )
                )?;
            }
            None => {
                writeln!(
                    modules,
                    "{}",
                    record_doc(record, &format!("Spec §{}.", record.section))
                )?;
            }
        }
        if !record.dialects.is_empty() {
            writeln!(modules, "{}", record_doc(record, ""))?;
            writeln!(
                modules,
                "{}",
                record_doc(
                    record,
                    &format!(
                        "Dialects: {}.",
                        record
                            .dialects
                            .iter()
                            .map(|id| format!("`{id}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                )
            )?;
        }
        if !record.note.trim().is_empty() {
            writeln!(modules, "{}", record_doc(record, ""))?;
            writeln!(modules, "{}", record_doc(record, "```text"))?;
            writeln!(modules, "{}", record_doc(record, &fence_text(&record.note)))?;
            writeln!(modules, "{}", record_doc(record, "```"))?;
        }
        writeln!(modules, "pub(crate) mod {} {{", record.name)?;
        if let Some(size) = record.size.filter(|_| reads.contains(&record.name, "LEN")) {
            writeln!(
                modules,
                "    {}",
                record_doc(
                    record,
                    &format!("Record length in bytes. Spec §{}.", record.section)
                )
            )?;
            if reads.test_only(&record.name, "LEN") {
                writeln!(modules, "    #[cfg(test)]")?;
            }
            writeln!(modules, "    pub(crate) const LEN: usize = {size};")?;
        }
        modules.push_str(&fields_out);
        writeln!(modules, "}}")?;
        writeln!(modules)?;
    }

    if !errors.is_empty() {
        return Err(EmitFailure::Invalid(errors));
    }

    let mut token_mod = String::new();
    let mut token_consts: Vec<(String, TokenConst, &TokenDecl)> = Vec::new();
    for token in &file.tokens {
        let Some(value) = parse_token_tag(&token.tag) else {
            continue;
        };
        let Some(name) = token_const_name(&token.name) else {
            continue;
        };
        if reads.contains("token", &name) {
            token_consts.push((name, value, token));
        }
    }
    if !token_consts.is_empty() {
        writeln!(token_mod, "/// Tag constants from the table inventory.")?;
        writeln!(token_mod, "pub(crate) mod token {{")?;
        for (name, value, token) in &token_consts {
            writeln!(
                token_mod,
                "    /// `{}` (`{}`). Spec §{}.",
                token.name, token.tag, token.section
            )?;
            if reads.test_only("token", name) {
                writeln!(token_mod, "    #[cfg(test)]")?;
            }
            match value {
                TokenConst::Bytes(bytes) => {
                    writeln!(
                        token_mod,
                        "    pub(crate) const {name}: [u8; {}] = {};",
                        bytes.len(),
                        rust_byte_array(bytes)
                    )?;
                }
                other => {
                    writeln!(
                        token_mod,
                        "    pub(crate) const {name}: {} = {};",
                        rust_token_ty(other),
                        match other {
                            TokenConst::U8(v) => format!("{v}"),
                            TokenConst::U16(v) => rust_hex(u64::from(*v), 4),
                            TokenConst::U32(v) => rust_hex(u64::from(*v), 8),
                            TokenConst::U64(v) => rust_hex(*v, 16),
                            TokenConst::Bytes(_) => panic!("unexpected branch"),
                        }
                    )?;
                }
            }
        }
        writeln!(token_mod, "}}")?;
        writeln!(token_mod)?;
    }

    let mut out = String::new();
    writeln!(out, "// SPDX-License-Identifier: Apache-2.0")?;
    writeln!(
        out,
        "//! Byte-offset and value constants generated from `docs/layouts/{}.toml`.",
        file.format
    )?;
    writeln!(out, "//!")?;
    writeln!(out, "//! Do not edit by hand. Regenerate with:")?;
    writeln!(
        out,
        "//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`."
    )?;
    writeln!(out)?;
    if !omitted.is_empty() {
        writeln!(
            out,
            "// Records omitted because the table declares a contradiction."
        )?;
        writeln!(out, "//")?;
        for line in &omitted {
            writeln!(out, "{line}")?;
        }
        writeln!(out)?;
    }
    out.push_str(&token_mod);
    out.push_str(modules.trim_end());
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// A record template and the `(offset, width)` of its unstated slots.
type RecordTemplate = (Vec<u8>, Vec<(usize, usize)>);

/// A byte record's stated bytes: the record with each field that states a
/// `value` written at its offset and zero bytes elsewhere, and the
/// `(offset, width)` of every other field in offset order.
fn record_template(file: &LayoutFile, record: &Record) -> Result<RecordTemplate, String> {
    let size = record
        .size
        .ok_or("a record template needs the record size")?;
    let size = usize::try_from(size).map_err(|_| "record size exceeds usize")?;
    let custom: BTreeMap<String, u64> = file
        .types
        .iter()
        .map(|declared| (declared.name.clone(), declared.bytes))
        .collect();
    let mut template = vec![0u8; size];
    let mut unstated = Vec::new();
    for field in &record.fields {
        let offset = field
            .offset
            .ok_or_else(|| format!("field `{}` has no offset", field.name))?;
        let width = type_width(&field.ty, &custom)?
            .ok_or_else(|| format!("field `{}` has no fixed width", field.name))?;
        let (offset, width) = (
            usize::try_from(offset).map_err(|_| "offset exceeds usize")?,
            usize::try_from(width).map_err(|_| "width exceeds usize")?,
        );
        let slot = template
            .get_mut(offset..offset + width)
            .ok_or_else(|| format!("field `{}` ends past the record", field.name))?;
        match &field.value {
            Some(raw) => {
                let big = match resolved_endian(file, record, field) {
                    Some("big") => true,
                    Some("little") | None => false,
                    Some(other) => return Err(format!("field `{}` is {other}-endian", field.name)),
                };
                slot.copy_from_slice(&field_value_bytes(raw, &field.ty, width, big)?);
            }
            None => unstated.push((offset, width)),
        }
    }
    unstated.sort_unstable();
    Ok((template, unstated))
}

/// The bytes of a stated field value of type `ty`, `width` bytes wide.
fn field_value_bytes(
    raw: &toml::Value,
    ty: &str,
    width: usize,
    big: bool,
) -> Result<Vec<u8>, String> {
    let element = ty.split_once('[').map_or(ty, |(head, _)| head);
    let integer = || {
        raw.as_integer()
            .ok_or_else(|| "integer value required".to_string())
    };
    let float = || {
        raw.as_float()
            .or_else(|| {
                raw.as_integer()
                    .and_then(cadmpeg_core::convert::f64_from_i64)
            })
            .ok_or_else(|| "float value required".to_string())
    };
    let ordered = |mut bytes: Vec<u8>| {
        if big {
            bytes.reverse();
        }
        bytes
    };
    let fits = |error: std::num::TryFromIntError| format!("value does not fit `{ty}`: {error}");
    let bytes = match element {
        "bytes" => match raw {
            toml::Value::String(text) => text.as_bytes().to_vec(),
            toml::Value::Array(items) => items
                .iter()
                .map(|item| {
                    item.as_integer()
                        .and_then(|n| u8::try_from(n).ok())
                        .ok_or_else(|| format!("byte value {item} is out of 0..=255"))
                })
                .collect::<Result<Vec<u8>, _>>()?,
            _ => return Err("bytes value must be a string or an array of integers".into()),
        },
        "u8" | "enum8" | "bool8" | "char" => vec![u8::try_from(integer()?).map_err(fits)?],
        "i8" => i8::try_from(integer()?)
            .map_err(fits)?
            .to_le_bytes()
            .to_vec(),
        "u16" => ordered(
            u16::try_from(integer()?)
                .map_err(fits)?
                .to_le_bytes()
                .to_vec(),
        ),
        "i16" => ordered(
            i16::try_from(integer()?)
                .map_err(fits)?
                .to_le_bytes()
                .to_vec(),
        ),
        "u32" => ordered(
            u32::try_from(integer()?)
                .map_err(fits)?
                .to_le_bytes()
                .to_vec(),
        ),
        "i32" => ordered(
            i32::try_from(integer()?)
                .map_err(fits)?
                .to_le_bytes()
                .to_vec(),
        ),
        "u64" => ordered(
            u64::try_from(integer()?)
                .map_err(fits)?
                .to_le_bytes()
                .to_vec(),
        ),
        "i64" => ordered(integer()?.to_le_bytes().to_vec()),
        "f32" => ordered(
            cadmpeg_core::convert::f32_from_f64(float()?)
                .ok_or("value does not fit `f32`")?
                .to_le_bytes()
                .to_vec(),
        ),
        "f64" => ordered(float()?.to_le_bytes().to_vec()),
        _ => return Err(format!("value is not supported on type `{ty}`")),
    };
    if bytes.len() != width {
        return Err(format!(
            "value is {} bytes, type `{ty}` is {width} bytes",
            bytes.len()
        ));
    }
    Ok(bytes)
}

/// Format all generated files in one rustfmt invocation.
pub(crate) fn format_outputs(outputs: &mut [(std::path::PathBuf, String)]) {
    let directory = tempfile::tempdir().expect("create rustfmt directory");
    let paths: Vec<_> = outputs
        .iter()
        .enumerate()
        .map(|(index, (_, body))| {
            let path = directory.path().join(format!("{index}.rs"));
            std::fs::write(&path, body).expect("write rustfmt input");
            path
        })
        .collect();
    if paths.is_empty() {
        return;
    }
    let output = Command::new("rustfmt")
        .args([
            "--quiet",
            "--edition",
            "2021",
            "--config",
            "skip_children=true",
        ])
        .args(&paths)
        .output()
        .expect("spawn rustfmt");
    assert!(
        output.status.success(),
        "rustfmt rejected generated layout.rs:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for ((_, body), path) in outputs.iter_mut().zip(paths) {
        *body = std::fs::read_to_string(path).expect("read rustfmt output");
    }
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{emit_layout_rs, external_layout_files};
    use crate::LayoutFile;

    #[test]
    fn external_layout_modules_preserve_items_and_test_gates() {
        let mut source = "// SPDX-License-Identifier: Apache-2.0\npub(crate) mod base_feature_class_452_262_compact {\n    #[cfg(test)]\n    pub(crate) const VALUE: usize = 7;\n}\npub(crate) mod base_feature_class_452_262_expanded {\n    pub(crate) const VALUE: usize = 11;\n}\n".to_string();
        let files = external_layout_files("f3d", &mut source).unwrap();
        assert_eq!(files.len(), 2);
        let root = syn::parse_file(&source).unwrap();
        assert_eq!(root.items.len(), 2);
        assert!(root
            .items
            .iter()
            .all(|item| matches!(item, syn::Item::Mod(module) if module.content.is_none())));
        for ((_, body), expected) in files.iter().zip([7, 11]) {
            let file = syn::parse_file(body).unwrap();
            assert_eq!(file.items.len(), 1);
            let syn::Item::Const(item) = &file.items[0] else {
                panic!("constant item required")
            };
            let syn::Expr::Lit(value) = item.expr.as_ref() else {
                panic!("literal value required")
            };
            let syn::Lit::Int(value) = &value.lit else {
                panic!("integer value required")
            };
            assert_eq!(value.base10_parse::<u32>().unwrap(), expected);
            assert_eq!(item.attrs.len(), usize::from(expected == 7));
        }
    }

    #[test]
    fn external_layout_modules_reject_missing_boundaries() {
        for input in ["", "pub(crate) mod base_feature_class_452_262_compact {\n"] {
            assert!(external_layout_files("f3d", &mut input.to_string()).is_err());
        }
        let mut other = "pub(crate) mod ordinary {}".to_string();
        let original = other.clone();
        assert!(external_layout_files("demo", &mut other)
            .unwrap()
            .is_empty());
        assert_eq!(other, original);
    }

    fn integers(expr: &syn::Expr) -> Result<Vec<usize>, syn::Error> {
        match expr {
            syn::Expr::Array(array) => array.elems.iter().try_fold(Vec::new(), |mut all, e| {
                all.extend(integers(e)?);
                Ok(all)
            }),
            syn::Expr::Tuple(tuple) => tuple.elems.iter().try_fold(Vec::new(), |mut all, e| {
                all.extend(integers(e)?);
                Ok(all)
            }),
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(value),
                ..
            }) => Ok(vec![value.base10_parse()?]),
            _ => Err(syn::Error::new(
                proc_macro2::Span::call_site(),
                "integer literal",
            )),
        }
    }

    #[test]
    fn a_record_template_lays_out_stated_values_and_lists_unstated_slots(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let file: LayoutFile = toml::from_str(
            r#"
schema = 1
format = "demo"
spec = "demo.md"
endianness = "little"
[[record]]
name = "linked"
kind = "byte"
section = "1"
anchor = "linked"
size = 26
[[record.field]]
name = "header"
type = "bytes[11]"
offset = 0
source = "spec"
anchor = "header"
[[record.field]]
name = "count"
type = "u32"
offset = 11
value = 7
source = "spec"
anchor = "count"
[[record.field]]
name = "target"
type = "bytes[11]"
offset = 15
source = "spec"
anchor = "target"
"#,
        )?;
        let temporary = tempfile::tempdir()?;
        std::fs::write(
            temporary.path().join("lib.rs"),
            "use crate::layout::linked as l; const T: [u8; 26] = l::TEMPLATE; #[cfg(test)] mod tests { const U: [(usize, usize); 2] = super::l::UNSTATED; }",
        )?;
        let rendered =
            emit_layout_rs(&file, temporary.path()).map_err(|errors| errors.join("\n"))?;
        let mut expected = [0u8; 26];
        expected[11] = 7;
        let syntax = syn::parse_file(&rendered)?;
        let module = syntax
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Mod(module) if module.ident == "linked" => module.content.as_ref(),
                _ => None,
            })
            .ok_or("module `linked`")?;
        let constant = |name: &str| {
            module.1.iter().find_map(|item| match item {
                syn::Item::Const(constant) if constant.ident == name => Some(constant),
                _ => None,
            })
        };
        let template = constant("TEMPLATE").ok_or("TEMPLATE")?;
        assert_eq!(
            integers(&template.expr)?,
            expected.map(usize::from).to_vec()
        );
        assert!(template
            .attrs
            .iter()
            .all(|attribute| !attribute.path().is_ident("cfg")));
        let unstated = constant("UNSTATED").ok_or("UNSTATED")?;
        assert!(unstated
            .attrs
            .iter()
            .any(|attribute| attribute.path().is_ident("cfg")));
        assert_eq!(integers(&unstated.expr)?, [0, 11, 15, 11]);
        Ok(())
    }

    #[test]
    fn layout_emission_filters_records_values_tokens_and_test_reads(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut file: LayoutFile = toml::from_str(
            r#"
schema = 1
format = "demo"
spec = "demo.md"
[[record]]
name = "header"
kind = "byte"
section = "1"
anchor = "header"
size = 2
[[record.field]]
name = "magic"
type = "u8"
offset = 0
value = 7
source = "spec"
anchor = "magic"
[[record.field]]
name = "unread"
type = "u8"
offset = 1
source = "spec"
anchor = "unread"
[[record]]
name = "unread_record"
kind = "byte"
section = "1"
anchor = "unread record"
size = 1
[[record.field]]
name = "value"
type = "u8"
offset = 0
source = "spec"
anchor = "value"
[[token]]
tag = "0x01"
name = "used tag"
note = "tag"
section = "1"
anchor = "tag"
[[token]]
tag = "0x02"
name = "unused tag"
note = "tag"
section = "1"
anchor = "tag"
"#,
        )?;
        let temporary = tempfile::tempdir()?;
        std::fs::write(temporary.path().join("lib.rs"), "use crate::layout::{header as h, token}; const M: u8 = h::MAGIC_VALUE; const T: u8 = token::USED_TAG; #[cfg(test)] mod tests { const L: usize = super::h::LEN; }")?;
        let rendered =
            emit_layout_rs(&file, temporary.path()).map_err(|errors| errors.join("\n"))?;
        assert!(rendered.contains("pub(crate) const MAGIC_VALUE: u8 = 7;"));
        assert!(rendered.contains("pub(crate) const USED_TAG: u8 = 1;"));
        assert!(rendered.contains("#[cfg(test)]\n    pub(crate) const LEN: usize = 2;"));
        assert!(!rendered.contains("const MAGIC:"));
        assert!(!rendered.contains("UNREAD"));
        assert!(!rendered.contains("mod unread_record"));
        assert!(!rendered.contains("UNUSED_TAG"));
        assert!(!rendered.contains("allow("));
        assert!(rendered.contains("/// Byte offsets for the `header` record."));
        file.records[0].rust_doc_attributes = true;
        file.records[0].note = "The \"header\" note.".to_owned();
        let attributed =
            emit_layout_rs(&file, temporary.path()).map_err(|errors| errors.join("\n"))?;
        assert!(attributed.contains("#[doc = \"Byte offsets for the `header` record.\"]"));
        assert!(attributed.contains("#[doc = \"The \\\"header\\\" note.\"]"));
        assert!(attributed.contains("#[doc = \"Record length in bytes. Spec §1.\"]"));
        assert!(attributed.contains("#[doc = \"Stated value of `magic` (`u8`). Spec §1.\"]"));
        assert!(!attributed.contains("/// Byte offsets for the `header` record."));
        syn::parse_file(&attributed)?;
        Ok(())
    }
}
