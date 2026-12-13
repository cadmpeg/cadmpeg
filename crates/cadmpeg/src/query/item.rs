// SPDX-License-Identifier: Apache-2.0
//! Single-record lookup by arena and ID for `cadmpeg query item`.
//!
//! Default output is pretty-printed JSON records (blank-line separated), not
//! TSV: nested records do not fit the other views' table convention.
//! `--fields` projects a closed list of dotted paths as TSV; cell escaping is
//! projection-specific (see [`project_fields`]).

use cadmpeg_core::serde_erase::json;
use std::fmt;
use std::io::{self, Write};

use anyhow::{bail, Context, Result};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::{ArenaHome, ArenaName};
use clap::Args;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;

use super::document::{RecordArgs, RecordSelection};
use super::output::{Output, OutputArgs};
use super::print_json;
use crate::selection::{ambiguous_message, miss_id_message, resolve_one, ResolveError};

/// Input selection for `query item`.
#[derive(Debug, Args)]
pub(crate) struct ItemArgs {
    /// CADIR document, native CAD file, or `-` for a JSON artifact on standard input.
    file: std::path::PathBuf,
    /// Arena address: `<home>.<arena>` with home `geometry`, `model`,
    /// `design`, or `process`, `native.<codec>.<arena>`, or bare `<arena>` as
    /// shorthand for the arena in its home. Same dotted names as
    /// `query counts --json`.
    arena: String,
    /// Which records of the arena to print.
    #[command(flatten)]
    records: RecordArgs,
    /// Record output selection.
    #[command(flatten)]
    output: OutputArgs,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

/// Where the requested arena lives in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ArenaTarget {
    Neutral { home: ArenaHome, arena: String },
    Native { codec: String, arena: String },
}

impl ArenaTarget {
    pub(super) fn parse(spec: &str) -> Result<Self> {
        if !spec.contains('.') {
            return Ok(Self::Neutral {
                home: ArenaName::parse(spec).map_or(ArenaHome::Model, ArenaName::home),
                arena: spec.to_owned(),
            });
        }
        let parts: Vec<&str> = spec.split('.').collect();
        match parts.as_slice() {
            [home, arena] if !arena.is_empty() => match ArenaHome::parse(home) {
                Some(home) => Ok(Self::Neutral {
                    home,
                    arena: (*arena).to_owned(),
                }),
                None => bail!(unaddressable(spec)),
            },
            ["native", codec, arena] if !codec.is_empty() && !arena.is_empty() => {
                Ok(Self::Native {
                    codec: (*codec).to_owned(),
                    arena: (*arena).to_owned(),
                })
            }
            _ => bail!(unaddressable(spec)),
        }
    }

    pub(super) fn dotted(&self) -> String {
        match self {
            Self::Neutral { home, arena } => format!("{home}.{arena}"),
            Self::Native { codec, arena } => format!("native.{codec}.{arena}"),
        }
    }
}

fn unaddressable(spec: &str) -> String {
    format!(
        "arena name {spec:?} is not addressable; use `<home>.<arena>` with home \
         `geometry`, `model`, `design`, or `process`, `native.<codec>.<arena>`, or a \
         bare `<arena>` shorthand for the arena in its home (same names as \
         `cadmpeg query counts --json`)"
    )
}

struct Capture<'a, 'de> {
    target: &'a ArenaTarget,
    addressable: Vec<String>,
    found: bool,
    kept: Kept<'a, 'de>,
}

enum Kept<'a, 'de> {
    Head {
        limit: usize,
        records: Vec<&'de RawValue>,
    },
    Ids {
        requests: &'a [String],
        matched: Vec<(String, &'de RawValue)>,
        all_ids: Vec<String>,
        entry_count: u64,
    },
}

/// Tolerant id probe: an absent or non-string `id` becomes `None` instead of
/// failing the element. `Value` spells an absent key and a stated `null` the
/// same way, so the probe carries one datum.
#[derive(Deserialize)]
struct IdProbe {
    #[serde(default)]
    id: serde_json::Value,
}

fn string_id(raw: &RawValue) -> Option<String> {
    let probe: IdProbe = serde_json::from_str(raw.get()).ok()?;
    match probe.id {
        serde_json::Value::String(s) => Some(s),
        _ => None,
    }
}

/// Runs `query item` against one CADIR document or native CAD file.
pub(super) fn run(
    inputs: &cadmpeg_registry::InputCatalog,
    args: &ItemArgs,
) -> Result<(), crate::application::refusal::ApplicationError> {
    let bytes = super::load::load_cadir_bytes(inputs, &args.file, &args.decode, "item")?;
    project(args, &bytes).map_err(crate::application::refusal::ApplicationError::from)
}

fn project(args: &ItemArgs, bytes: &[u8]) -> Result<()> {
    let output = args.output.mode();
    let target = ArenaTarget::parse(&args.arena)?;
    let text = std::str::from_utf8(bytes)
        .with_context(|| format!("{} is not valid UTF-8", args.file.display()))?;

    let mut capture = Capture {
        target: &target,
        found: false,
        addressable: Vec::new(),
        kept: match args.records.selection() {
            RecordSelection::Head(limit) => Kept::Head {
                limit,
                records: Vec::new(),
            },
            RecordSelection::Ids(requests) => Kept::Ids {
                requests,
                matched: Vec::new(),
                all_ids: Vec::new(),
                entry_count: 0,
            },
        },
    };
    ArenaMap {
        level: Level::Document,
        capture: &mut capture,
    }
    .deserialize(&mut serde_json::Deserializer::from_str(text))
    .with_context(|| format!("parsing the CADIR document {}", args.file.display()))?;

    if !capture.found {
        bail!("{}", unknown_arena_message(&target, &capture.addressable));
    }

    match capture.kept {
        Kept::Head { records, .. } => {
            let values = parse_kept(&records)?;
            emit_values("item", output, &values)
        }
        Kept::Ids {
            requests,
            matched,
            all_ids,
            entry_count,
        } => {
            let (values, errors) =
                resolve_ids(requests, &matched, &all_ids, entry_count, &target.dotted())?;
            match (emit_values("item", output, &values), errors.is_empty()) {
                (Ok(()), true) => Ok(()),
                (Ok(()), false) => bail!("{}", errors.join("\n")),
                (Err(err), true) => Err(err),
                (Err(err), false) => bail!("{err}\n{}", errors.join("\n")),
            }
        }
    }
}

fn parse_kept(kept: &[&RawValue]) -> Result<Vec<serde_json::Value>> {
    kept.iter()
        .map(|raw| {
            serde_json::from_str(raw.get())
                .with_context(|| "parsing a retained arena record as JSON")
        })
        .collect()
}

/// Selects the requested records out of the capture's matched records, each
/// of which already carries the id the capture parsed out of it.
fn resolve_ids(
    ids: &[String],
    matched: &[(String, &RawValue)],
    all_ids: &[String],
    entry_count: u64,
    dotted: &str,
) -> Result<(Vec<serde_json::Value>, Vec<String>)> {
    let mut values = Vec::new();
    let mut errors = Vec::new();

    for request in ids {
        match resolve_one(
            request,
            matched.iter().map(|(id, raw)| (Some(id.as_str()), *raw)),
        ) {
            Ok(raw) => {
                let value: serde_json::Value = serde_json::from_str(raw.get())
                    .with_context(|| format!("parsing record for id {request:?}"))?;
                values.push(value);
            }
            Err(ResolveError::Ambiguous(matches)) => {
                errors.push(ambiguous_message(request, dotted, &matches));
            }
            Err(ResolveError::Missing) => {
                errors.push(miss_id_message(dotted, request, entry_count, all_ids));
            }
        }
    }
    Ok((values, errors))
}

/// Pretty-print records, TSV `--fields`, or the `--json` envelope.
pub(super) fn emit_values(
    view: &str,
    output: Output<'_>,
    values: &[serde_json::Value],
) -> Result<()> {
    if output == Output::Json {
        print_json(view, values)?;
        return Ok(());
    }
    // Empty arena / no matches: empty stdout (no TSV header), exit 0 unless a
    // caller layers ID or --fields teaching errors on top.
    if values.is_empty() {
        return Ok(());
    }
    if let Output::Tsv(paths) = output {
        let empty_paths = project_fields(values, paths)?;
        if !empty_paths.is_empty() {
            bail!("{}", empty_fields_message(values, &empty_paths));
        }
        return Ok(());
    }
    for (i, value) in values.iter().enumerate() {
        if i > 0 {
            println!();
        }
        println!(
            "{}",
            json::to_string_pretty(value).context("serializing a record")?
        );
    }
    Ok(())
}

pub(super) fn unknown_arena_message(target: &ArenaTarget, addressable: &[String]) -> String {
    let list = if addressable.is_empty() {
        "(none — this document has no array arenas)".to_owned()
    } else {
        addressable.join(", ")
    };
    format!(
        "unknown arena {}; addressable arenas in this document: {}; run \
         `cadmpeg query counts FILE` for entries per arena",
        target.dotted(),
        list
    )
}

fn empty_fields_message(values: &[serde_json::Value], empty_paths: &[String]) -> String {
    let mut parts = Vec::new();
    for path in empty_paths {
        let keys = first_parent_keys(values, path);
        let key_note = match keys {
            Some(keys) if !keys.is_empty() => format!("; observed fields: {}", keys.join(", ")),
            Some(_) => "; parent object has no fields".to_owned(),
            None => "; parent path is absent or not an object in every row".to_owned(),
        };
        parts.push(format!(
            "field path {path:?} was empty in every projected row{key_note}"
        ));
    }
    parts.push(
        "list fields with `cadmpeg query schema file FILE ARENA` (native records) or \
         `cadmpeg query schema types <home>.<arena>` (IR types)"
            .to_owned(),
    );
    parts.join("\n")
}

fn first_parent_keys(values: &[serde_json::Value], path: &str) -> Option<Vec<String>> {
    let parent = match path.rsplit_once('.') {
        Some((parent, _)) => parent,
        None => "",
    };
    for value in values {
        let node = if parent.is_empty() {
            Some(value)
        } else {
            navigate(value, parent)
        };
        if let Some(serde_json::Value::Object(map)) = node {
            return Some(map.keys().cloned().collect());
        }
    }
    None
}

/// Projects records to TSV. Returns every path that was empty in all rows.
///
/// Cell rules (projection-specific; not the other views' [`super::cell`]):
/// JSON strings/numbers/bools are bare; tab/newline in a string become `\t`/
/// `\n`; null or absent is an empty cell; arrays/objects are compact JSON.
fn project_fields(values: &[serde_json::Value], paths: &[String]) -> Result<Vec<String>> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())?;
    if paths.is_empty() {
        bail!("--fields requires at least one dotted path");
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(out, "{}", paths.join("\t"))?;
    let mut empty_counts = ctx.alloc_filled(paths.len(), 0usize, "cli query field counts")?;
    let row_count = values.len();
    for value in values {
        for (i, path) in paths.iter().enumerate() {
            if i > 0 {
                out.write_all(b"\t")?;
            }
            let cell = match navigate(value, path) {
                None | Some(serde_json::Value::Null) => {
                    empty_counts[i] += 1;
                    String::new()
                }
                Some(v) => field_cell(v),
            };
            out.write_all(cell.as_bytes())?;
        }
        out.write_all(b"\n")?;
    }

    let empty_paths = if row_count == 0 {
        Vec::new()
    } else {
        paths
            .iter()
            .zip(empty_counts.iter())
            .filter(|&(_, &count)| count == row_count)
            .map(|(path, _)| path.clone())
            .collect()
    };
    out.flush()?;
    Ok(empty_paths)
}

fn navigate<'a>(value: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut cur = value;
    for part in path.split('.') {
        cur = cur.as_object()?.get(part)?;
    }
    Some(cur)
}

pub(super) fn field_cell(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => s.replace('\t', "\\t").replace('\n', "\\n"),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            json::to_string(value).unwrap_or_default()
        }
    }
}

// --- DeserializeSeed capture ------------------------------------------------

enum Level {
    Document,
    Native,
    Home(ArenaHome),
    Codec(String),
}

struct ArenaMap<'a, 'q, 'de> {
    level: Level,
    capture: &'a mut Capture<'q, 'de>,
}

impl<'de> DeserializeSeed<'de> for ArenaMap<'_, '_, 'de> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for ArenaMap<'_, '_, 'de> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a CADIR document, namespace or arena map")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            let arena = match &self.level {
                Level::Document => {
                    let level = match ArenaHome::parse(&key) {
                        Some(home) => Level::Home(home),
                        None if key == "native" => Level::Native,
                        None => {
                            map.next_value::<IgnoredAny>()?;
                            continue;
                        }
                    };
                    map.next_value_seed(ArenaMap {
                        level,
                        capture: self.capture,
                    })?;
                    continue;
                }
                Level::Native => {
                    map.next_value_seed(ArenaMap {
                        level: Level::Codec(key),
                        capture: self.capture,
                    })?;
                    continue;
                }
                Level::Home(home) => ArenaTarget::Neutral {
                    home: *home,
                    arena: key,
                },
                Level::Codec(codec) => ArenaTarget::Native {
                    codec: codec.clone(),
                    arena: key,
                },
            };
            map.next_value_seed(ArenaValue {
                arena,
                capture: self.capture,
            })?;
        }
        Ok(())
    }
}

struct ArenaValue<'a, 'q, 'de> {
    arena: ArenaTarget,
    capture: &'a mut Capture<'q, 'de>,
}

impl<'de> DeserializeSeed<'de> for ArenaValue<'_, '_, 'de> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ArenaValue<'_, '_, 'de> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an arena array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        if self.arena != *self.capture.target {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            self.capture.addressable.push(self.arena.dotted());
            return Ok(());
        }
        self.capture.found = true;
        match &mut self.capture.kept {
            Kept::Head { limit, records } => {
                while records.len() < *limit {
                    let Some(raw) = seq.next_element::<&RawValue>()? else {
                        return Ok(());
                    };
                    records.push(raw);
                }
                while seq.next_element::<IgnoredAny>()?.is_some() {}
            }
            Kept::Ids {
                requests,
                matched,
                all_ids,
                entry_count,
            } => {
                while let Some(raw) = seq.next_element::<&RawValue>()? {
                    *entry_count += 1;
                    if let Some(id) = string_id(raw) {
                        if requests.iter().any(|req| id.ends_with(req)) {
                            matched.push((id.clone(), raw));
                        }
                        all_ids.push(id);
                    }
                }
            }
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(())
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::ArenaHome;

    use super::{field_cell, ArenaTarget};

    #[test]
    fn arena_target_parses_shorthand_and_dotted() {
        assert_eq!(
            ArenaTarget::parse("faces").unwrap(),
            ArenaTarget::Neutral {
                home: ArenaHome::Geometry,
                arena: "faces".to_owned(),
            }
        );
        assert_eq!(
            ArenaTarget::parse("features").unwrap(),
            ArenaTarget::Neutral {
                home: ArenaHome::Model,
                arena: "features".to_owned(),
            }
        );
        assert!(ArenaTarget::parse("topology.faces").is_err());
        match ArenaTarget::parse("native.creo.curve_parameters").unwrap() {
            ArenaTarget::Native { codec, arena } => {
                assert_eq!(codec, "creo");
                assert_eq!(arena, "curve_parameters");
            }
            ArenaTarget::Neutral { .. } => panic!("expected native"),
        }
    }

    #[test]
    fn field_cell_escapes_tab_and_compacts_arrays() {
        assert_eq!(field_cell(&cadmpeg_core::json!("a\tb")), "a\\tb".to_owned());
        assert_eq!(field_cell(&cadmpeg_core::json!([1, 2])), "[1,2]".to_owned());
    }
}
