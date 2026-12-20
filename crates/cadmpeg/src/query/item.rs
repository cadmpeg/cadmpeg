// SPDX-License-Identifier: Apache-2.0
//! Single-record lookup by arena and ID for `cadmpeg query item`.
//!
//! Default output is pretty-printed JSON records (blank-line separated), not
//! TSV: nested records do not fit the other views' table convention.
//! `--fields` projects a closed list of dotted paths as TSV; cell escaping is
//! projection-specific (see [`project_fields`]). `--where` keeps records whose
//! field equals a typed scalar and applies before `--head`.

use cadmpeg_core::serde_erase::json;
use std::fmt;
use std::io::{self, Write};
use std::str::FromStr;

use anyhow::{bail, Context, Result};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::{ArenaHome, ArenaName};
use clap::Args;
use serde::de::{DeserializeSeed, Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;

use super::document::{ArenaSelection, RecordSelection};
use super::output::{Output, OutputArgs};
use super::print_json;
use crate::selection::{ambiguous_message, miss_id_message, resolve_one, ResolveError};

/// Input selection for `query item`.
#[derive(Debug, Args)]
pub(crate) struct ItemArgs {
    /// CADIR document, native CAD file, or `-` for a JSON artifact on standard input.
    file: std::path::PathBuf,
    /// Arena address, optional record IDs, `--head`, and `--all`.
    #[command(flatten)]
    selection: ItemSelection,
    /// Keep records where PATH equals VALUE.
    ///
    /// Repeat to require every predicate. `null`, `true`, `false`, and a finite
    /// JSON number are typed (`1` matches `1.0`). Any other unquoted text is a
    /// string. A double-quoted value is a JSON string (`"true"`, `"null"`,
    /// `"42"`, `""`). A missing field matches nothing, including `null`.
    /// The filter runs before `--head`.
    #[arg(long = "where", value_name = "PATH=VALUE")]
    where_clauses: Vec<WhereClause>,
    /// Record output selection.
    #[command(flatten)]
    output: OutputArgs,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

#[derive(Debug)]
struct ItemSelection {
    arena: ArenaSelection,
    all: bool,
}

impl clap::Args for ItemSelection {
    fn augment_args(command: clap::Command) -> clap::Command {
        ArenaSelection::augment_args(command).arg(
            clap::Arg::new("all")
                .long("all")
                .help("Print every record in the arena (conflicts with --head and record IDs).")
                .action(clap::ArgAction::SetTrue)
                .conflicts_with("head"),
        )
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

impl clap::FromArgMatches for ItemSelection {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let arena = ArenaSelection::from_arg_matches(matches)?;
        let all = matches.get_flag("all");
        if all && !arena.ids.is_empty() {
            return Err(clap::Error::raw(
                clap::error::ErrorKind::ArgumentConflict,
                "the argument '--all' cannot be used with record IDs",
            ));
        }
        Ok(Self { arena, all })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

/// Where the requested arena lives in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ArenaTarget {
    Neutral { home: ArenaHome, arena: String },
    Native { codec: String, arena: String },
}

/// Result of parsing an arena address before inspecting a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ParsedArena {
    Target(ArenaTarget),
    UnknownBare(String),
}

impl ParsedArena {
    pub(super) fn parse(spec: &str) -> Result<Self> {
        if spec.is_empty() {
            bail!(unaddressable(spec));
        }
        if !spec.contains('.') {
            let homes = bare_arena_homes(spec);
            return match homes.as_slice() {
                [home] => Ok(Self::Target(ArenaTarget::Neutral {
                    home: *home,
                    arena: spec.to_owned(),
                })),
                [] => Ok(Self::UnknownBare(spec.to_owned())),
                _ => bail!(ambiguous_arena_message(spec, &homes)),
            };
        }
        let parts: Vec<&str> = spec.split('.').collect();
        match parts.as_slice() {
            [home, arena] if !arena.is_empty() => match ArenaHome::parse(home) {
                Some(home) => Ok(Self::Target(ArenaTarget::Neutral {
                    home,
                    arena: (*arena).to_owned(),
                })),
                None => bail!(unaddressable(spec)),
            },
            ["native", codec, arena] if !codec.is_empty() && !arena.is_empty() => {
                Ok(Self::Target(ArenaTarget::Native {
                    codec: (*codec).to_owned(),
                    arena: (*arena).to_owned(),
                }))
            }
            _ => bail!(unaddressable(spec)),
        }
    }
}

impl ArenaTarget {
    pub(super) fn dotted(&self) -> String {
        match self {
            Self::Neutral { home, arena } => format!("{home}.{arena}"),
            Self::Native { codec, arena } => format!("native.{codec}.{arena}"),
        }
    }
}

fn bare_arena_homes(spec: &str) -> Vec<ArenaHome> {
    let mut homes: Vec<ArenaHome> = ArenaName::ALL
        .iter()
        .copied()
        .filter(|name| name.key() == spec)
        .map(ArenaName::home)
        .collect();
    if spec == "names" && !homes.contains(&ArenaHome::Design) {
        homes.push(ArenaHome::Design);
    }
    homes
}

fn ambiguous_arena_message(spec: &str, homes: &[ArenaHome]) -> String {
    let options: Vec<String> = homes.iter().map(|home| format!("{home}.{spec}")).collect();
    format!(
        "arena name {spec:?} is ambiguous; specify one of: {}",
        options.join(", ")
    )
}

fn unaddressable(spec: &str) -> String {
    format!(
        "arena name {spec:?} is not addressable; use `<home>.<arena>` with home \
         `geometry`, `model`, `design`, or `process` (e.g. `geometry.faces`, \
         `design.features`), `native.<codec>.<arena>` (e.g. `native.step.unknowns`), \
         or a unique bare `<arena>` name (e.g. `faces`, `sketches`, `names`); \
         run `cadmpeg query counts FILE` for addressable arenas"
    )
}

fn last_segment(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

pub(super) fn did_you_mean(requested: &str, addressable: &[String]) -> Option<String> {
    let needle = last_segment(requested).to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let exact: Vec<&str> = addressable
        .iter()
        .map(String::as_str)
        .filter(|candidate| last_segment(candidate).to_ascii_lowercase() == needle)
        .take(crate::selection::SHOWN)
        .collect();
    let matches = if !exact.is_empty() || needle.len() < 3 {
        exact
    } else {
        addressable
            .iter()
            .map(String::as_str)
            .filter(|candidate| {
                let cand = last_segment(candidate).to_ascii_lowercase();
                cand.contains(&needle) || (cand.len() >= 3 && needle.contains(&cand))
            })
            .take(crate::selection::SHOWN)
            .collect()
    };
    if matches.is_empty() {
        None
    } else {
        Some(format!("did you mean: {}?", matches.join(", ")))
    }
}

/// Dotted object-key path (`kind`, `surface.kind`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FieldPath(String);

impl FieldPath {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for FieldPath {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        reject_empty_segment(text)?;
        Ok(Self(text.to_owned()))
    }
}

fn reject_empty_segment(path: &str) -> Result<(), String> {
    if path.is_empty() || path.split('.').any(str::is_empty) {
        return Err(format!(
            "field path {path:?} has an empty segment; use a dotted object-key path \
             such as kind or surface.kind"
        ));
    }
    Ok(())
}

/// One `PATH=VALUE` equality predicate.
#[derive(Debug, Clone)]
pub(super) struct WhereClause {
    path: FieldPath,
    expected: PredicateValue,
}

impl FromStr for WhereClause {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, String> {
        let Some((path, value)) = raw.split_once('=') else {
            return Err(format!(
                "predicate {raw:?} needs PATH=VALUE; split the path and the value on the first '='"
            ));
        };
        if path.is_empty() {
            return Err(format!("predicate {raw:?} has an empty path"));
        }
        reject_empty_segment(path)?;
        Ok(Self {
            path: FieldPath(path.to_owned()),
            expected: parse_predicate_value(value)?,
        })
    }
}

#[derive(Debug, Clone)]
enum PredicateValue {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
}

fn parse_predicate_value(value: &str) -> Result<PredicateValue, String> {
    if let Some(text) = quoted_string(value)? {
        return Ok(PredicateValue::String(text));
    }
    if value.chars().any(char::is_whitespace) {
        return Ok(PredicateValue::String(value.to_owned()));
    }
    match value {
        "null" => return Ok(PredicateValue::Null),
        "true" => return Ok(PredicateValue::Bool(true)),
        "false" => return Ok(PredicateValue::Bool(false)),
        _ => {}
    }
    if let Ok(number) = serde_json::from_str::<serde_json::Number>(value) {
        return Ok(PredicateValue::Number(number));
    }
    Ok(PredicateValue::String(value.to_owned()))
}

fn quoted_string(value: &str) -> Result<Option<String>, String> {
    if !value.starts_with('"') {
        return Ok(None);
    }
    if !value.ends_with('"') {
        return Err(format!(
            "predicate value {value:?} is not a JSON string; quote the whole value, as \"text\""
        ));
    }
    match serde_json::from_str::<String>(value) {
        Ok(text) => Ok(Some(text)),
        Err(_) => Err(format!(
            "predicate value {value:?} is not a JSON string; quote the whole value, as \"text\""
        )),
    }
}

impl WhereClause {
    /// Any value at the path equals the expected value. An absent field
    /// matches nothing, including `null`.
    fn matches(&self, record: &serde_json::Value) -> bool {
        reach(record, self.path.as_str())
            .values()
            .iter()
            .any(|found| self.expected.matches(found))
    }

    pub(super) fn path(&self) -> &str {
        self.path.as_str()
    }
}

impl PredicateValue {
    fn matches(&self, found: &serde_json::Value) -> bool {
        match (self, found) {
            (Self::Null, serde_json::Value::Null) => true,
            (Self::Bool(expected), serde_json::Value::Bool(found)) => expected == found,
            (Self::Number(expected), serde_json::Value::Number(found)) => {
                numbers_equal(expected, found)
            }
            (Self::String(expected), serde_json::Value::String(found)) => expected == found,
            _ => false,
        }
    }
}

/// Every predicate matches. An empty list matches every record.
pub(super) fn record_matches(record: &serde_json::Value, clauses: &[WhereClause]) -> bool {
    clauses.iter().all(|clause| clause.matches(record))
}

/// The integer a number states, also when it is written as a float (`1.0`, `1e2`).
pub(super) fn exact_integer(number: &serde_json::Number) -> Option<i128> {
    if let Some(value) = number.as_i64() {
        return Some(i128::from(value));
    }
    if let Some(value) = number.as_u64() {
        return Some(i128::from(value));
    }
    let float = number.as_f64()?;
    if float.fract() != 0.0 {
        return None;
    }
    cadmpeg_core::convert::truncate_f64_to_i128(float)
}

fn numbers_equal(left: &serde_json::Number, right: &serde_json::Number) -> bool {
    match (exact_integer(left), exact_integer(right)) {
        (Some(left), Some(right)) => left == right,
        _ => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => left.is_finite() && right.is_finite() && left == right,
            _ => false,
        },
    }
}

struct Capture<'a, 'de> {
    target: Option<&'a ArenaTarget>,
    addressable: Vec<String>,
    found: bool,
    where_clauses: &'a [WhereClause],
    paths: PathCheck<'a>,
    kept: Kept<'a, 'de>,
}

/// Whether each field path reaches a value in at least one record of an arena.
pub(super) struct PathCheck<'p> {
    paths: Vec<&'p str>,
    seen: Vec<bool>,
    parent_keys: Vec<std::collections::BTreeSet<String>>,
    records: u64,
}

impl<'p> PathCheck<'p> {
    pub(super) fn new(paths: impl IntoIterator<Item = &'p str>) -> Self {
        let paths: Vec<&str> = paths.into_iter().collect();
        Self {
            seen: vec![false; paths.len()],
            parent_keys: vec![std::collections::BTreeSet::new(); paths.len()],
            paths,
            records: 0,
        }
    }

    pub(super) fn observe(&mut self, record: &serde_json::Value) {
        self.records += 1;
        for ((path, seen), keys) in self
            .paths
            .iter()
            .zip(&mut self.seen)
            .zip(&mut self.parent_keys)
        {
            if *seen {
                continue;
            }
            if reach(record, path).values().is_empty() {
                let parents = match path.rsplit_once('.') {
                    Some((parent, _)) => reach(record, parent).values().to_vec(),
                    None => vec![record],
                };
                for map in parents.iter().filter_map(|node| node.as_object()) {
                    keys.extend(map.keys().cloned());
                }
            } else {
                *seen = true;
            }
        }
    }

    /// Refuses a path that reaches no value in any record. An empty arena
    /// refuses nothing.
    pub(super) fn finish(&self, arena: &str) -> Result<()> {
        if self.records == 0 {
            return Ok(());
        }
        let mut parts = Vec::new();
        for ((path, seen), keys) in self.paths.iter().zip(&self.seen).zip(&self.parent_keys) {
            if *seen {
                continue;
            }
            let observed = if keys.is_empty() {
                "; its parent path reaches no object".to_owned()
            } else {
                format!(
                    "; observed fields: {}",
                    keys.iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            parts.push(format!(
                "field path {path:?} reaches no value in any of the {} records of {arena}{observed}",
                self.records
            ));
        }
        if parts.is_empty() {
            return Ok(());
        }
        parts.push(LIST_FIELDS_HINT.to_owned());
        bail!("{}", parts.join("\n"))
    }
}

const LIST_FIELDS_HINT: &str = "list fields with `cadmpeg query schema file FILE ARENA` \
     (native records) or `cadmpeg query schema types <home>.<arena>` (IR types)";

enum Kept<'a, 'de> {
    Head {
        limit: usize,
        records: Vec<&'de RawValue>,
        skipped: u64,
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

struct SelectOutcome {
    values: Vec<serde_json::Value>,
    errors: Vec<String>,
    arena: String,
    skipped: u64,
}

fn project(args: &ItemArgs, bytes: &[u8]) -> Result<()> {
    let output = args.output.mode();
    let outcome = select(args, bytes)?;
    if !outcome.errors.is_empty() && (output == Output::Json || outcome.values.is_empty()) {
        bail!("{}", outcome.errors.join("\n"));
    }
    let emit_result = emit_values("item", output, &outcome.values);
    if emit_result.is_ok()
        && args.selection.arena.ids.is_empty()
        && args.where_clauses.is_empty()
        && args.selection.arena.head.is_none()
        && !args.selection.all
        && outcome.skipped > 0
    {
        let shown = cadmpeg_core::decode::u64_from_index(outcome.values.len());
        eprintln!(
            "showing {shown} of {} records in {}; pass --head N or --all to show more",
            shown + outcome.skipped,
            outcome.arena
        );
    }
    match (emit_result, outcome.errors.is_empty()) {
        (Ok(()), true) => Ok(()),
        (Ok(()), false) => bail!("{}", outcome.errors.join("\n")),
        (Err(err), true) => Err(err),
        (Err(err), false) => bail!("{err}\n{}", outcome.errors.join("\n")),
    }
}

fn select(args: &ItemArgs, bytes: &[u8]) -> Result<SelectOutcome> {
    let parsed = ParsedArena::parse(&args.selection.arena.arena)?;
    let text = std::str::from_utf8(bytes)
        .with_context(|| format!("{} is not valid UTF-8", args.file.display()))?;
    let target = match &parsed {
        ParsedArena::Target(target) => Some(target),
        ParsedArena::UnknownBare(_) => None,
    };
    let default_head = if args.selection.all || !args.where_clauses.is_empty() {
        usize::MAX
    } else {
        1
    };

    let mut capture = Capture {
        target,
        found: false,
        addressable: Vec::new(),
        where_clauses: &args.where_clauses,
        paths: PathCheck::new(args.where_clauses.iter().map(WhereClause::path)),
        kept: match args.selection.arena.selection(default_head) {
            RecordSelection::Head(limit) => Kept::Head {
                limit,
                records: Vec::new(),
                skipped: 0,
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

    let requested = match &parsed {
        ParsedArena::Target(target) => target.dotted(),
        ParsedArena::UnknownBare(name) => name.clone(),
    };
    if !capture.found {
        bail!(
            "{}",
            unknown_arena_message(&requested, &capture.addressable)
        );
    }
    capture.paths.finish(&requested)?;

    match capture.kept {
        Kept::Head {
            records, skipped, ..
        } => Ok(SelectOutcome {
            values: parse_kept(&records)?,
            errors: Vec::new(),
            arena: requested,
            skipped,
        }),
        Kept::Ids {
            requests,
            matched,
            all_ids,
            entry_count,
        } => {
            let (values, errors) = resolve_ids(
                requests,
                &matched,
                &all_ids,
                entry_count,
                &requested,
                &args.where_clauses,
            )?;
            Ok(SelectOutcome {
                values,
                errors,
                arena: requested,
                skipped: 0,
            })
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
    where_clauses: &[WhereClause],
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
                if record_matches(&value, where_clauses) {
                    values.push(value);
                } else {
                    let id = value
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(request.as_str());
                    errors.push(where_rejected_message(dotted, id));
                }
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

fn where_rejected_message(arena: &str, id: &str) -> String {
    format!("record {id} in {arena} does not match --where")
}

/// Pretty-print records, TSV `--fields`, or the `--json` envelope.
pub(super) fn emit_values(
    view: &str,
    output: Output<'_>,
    values: &[serde_json::Value],
) -> Result<()> {
    match output {
        Output::Json => print_json(view, values)?,
        Output::Tsv(paths) => {
            let empty_paths = project_fields(values, paths)?;
            if !empty_paths.is_empty() {
                bail!("{}", empty_fields_message(values, &empty_paths));
            }
        }
        Output::Pretty => {
            for (i, value) in values.iter().enumerate() {
                if i > 0 {
                    println!();
                }
                println!(
                    "{}",
                    json::to_string_pretty(value).context("serializing a record")?
                );
            }
        }
    }
    if values.is_empty() {
        eprintln!("(no matching records)");
    }
    Ok(())
}

pub(super) fn unknown_arena_message(requested: &str, addressable: &[String]) -> String {
    let list = if addressable.is_empty() {
        "(none — this document has no array arenas)".to_owned()
    } else {
        addressable.join(", ")
    };
    let hint = did_you_mean(requested, addressable)
        .map(|suggestion| format!(" {suggestion};"))
        .unwrap_or_default();
    format!(
        "unknown arena {requested};{hint} addressable arenas in this document: {list}; run \
         `cadmpeg query counts FILE` for entries per arena"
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
    parts.push(LIST_FIELDS_HINT.to_owned());
    parts.join("\n")
}

fn first_parent_keys(values: &[serde_json::Value], path: &str) -> Option<Vec<String>> {
    let parent = match path.rsplit_once('.') {
        Some((parent, _)) => parent,
        None => "",
    };
    for value in values {
        let parents = if parent.is_empty() {
            vec![value]
        } else {
            reach(value, parent).values().to_vec()
        };
        if let Some(map) = parents.iter().find_map(|node| node.as_object()) {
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
            let cell = path_cell(value, path).unwrap_or_else(|| {
                empty_counts[i] += 1;
                String::new()
            });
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

/// The values at a dotted path.
///
/// An array on the way fans out over its elements, so `members.kind` reaches
/// the `kind` of every object in `members`. `query schema file` prints paths in
/// this spelling.
pub(super) enum Reached<'a> {
    /// The path crosses no array: the value, or `None` when a key is absent.
    One(Option<&'a serde_json::Value>),
    /// The path crosses an array: every value it reaches, in record order.
    Many(Vec<&'a serde_json::Value>),
}

impl<'a> Reached<'a> {
    pub(super) fn values(&self) -> &[&'a serde_json::Value] {
        match self {
            Self::One(value) => value.as_slice(),
            Self::Many(values) => values,
        }
    }
}

pub(super) fn reach<'a>(value: &'a serde_json::Value, path: &str) -> Reached<'a> {
    let mut nodes = vec![value];
    let mut crossed = false;
    for key in path.split('.') {
        let mut next = Vec::new();
        for node in nodes {
            step(node, key, &mut next, &mut crossed);
        }
        nodes = next;
    }
    if crossed {
        Reached::Many(nodes)
    } else {
        Reached::One(nodes.first().copied())
    }
}

fn step<'a>(
    node: &'a serde_json::Value,
    key: &str,
    out: &mut Vec<&'a serde_json::Value>,
    crossed: &mut bool,
) {
    match node {
        serde_json::Value::Object(map) => out.extend(map.get(key)),
        serde_json::Value::Array(items) => {
            *crossed = true;
            for item in items {
                step(item, key, out, crossed);
            }
        }
        _ => {}
    }
}

/// The TSV cell of a value: scalars bare, strings through [`super::cell`],
/// arrays and objects as compact JSON, null empty.
pub(super) fn field_cell(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => super::cell(s),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            super::cell(&json::to_string(value).unwrap_or_default())
        }
    }
}

/// The TSV cell at `path`, or `None` when the path reaches no value or only null.
fn path_cell(value: &serde_json::Value, path: &str) -> Option<String> {
    match reach(value, path) {
        Reached::One(None | Some(serde_json::Value::Null)) => None,
        Reached::One(Some(found)) => Some(field_cell(found)),
        Reached::Many(found) if found.is_empty() => None,
        Reached::Many(found) => Some(super::cell(&json::to_string(&found).unwrap_or_default())),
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
        if self.capture.target != Some(&self.arena) {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            self.capture.addressable.push(self.arena.dotted());
            return Ok(());
        }
        self.capture.found = true;
        let Capture {
            where_clauses,
            paths,
            kept,
            ..
        } = &mut *self.capture;
        let where_clauses = *where_clauses;
        match kept {
            Kept::Head {
                limit,
                records,
                skipped,
            } => {
                while records.len() < *limit {
                    let Some(raw) = seq.next_element::<&RawValue>()? else {
                        return Ok(());
                    };
                    if where_clauses.is_empty() {
                        records.push(raw);
                        continue;
                    }
                    let value: serde_json::Value =
                        serde_json::from_str(raw.get()).map_err(A::Error::custom)?;
                    paths.observe(&value);
                    if record_matches(&value, where_clauses) {
                        records.push(raw);
                    }
                }
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    *skipped += 1;
                }
            }
            Kept::Ids {
                requests,
                matched,
                all_ids,
                entry_count,
            } => {
                while let Some(raw) = seq.next_element::<&RawValue>()? {
                    *entry_count += 1;
                    if !where_clauses.is_empty() {
                        let value: serde_json::Value =
                            serde_json::from_str(raw.get()).map_err(A::Error::custom)?;
                        paths.observe(&value);
                    }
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
    use clap::Parser;

    use super::{did_you_mean, field_cell, ArenaTarget, ParsedArena};

    #[test]
    fn arena_target_parses_shorthand_and_dotted() {
        assert_eq!(
            ParsedArena::parse("faces").unwrap(),
            ParsedArena::Target(ArenaTarget::Neutral {
                home: ArenaHome::Geometry,
                arena: "faces".to_owned(),
            })
        );
        assert_eq!(
            ParsedArena::parse("occurrences").unwrap(),
            ParsedArena::Target(ArenaTarget::Neutral {
                home: ArenaHome::Model,
                arena: "occurrences".to_owned(),
            })
        );
        assert_eq!(
            ParsedArena::parse("sketches").unwrap(),
            ParsedArena::Target(ArenaTarget::Neutral {
                home: ArenaHome::Design,
                arena: "sketches".to_owned(),
            })
        );
        assert_eq!(
            ParsedArena::parse("setups").unwrap(),
            ParsedArena::Target(ArenaTarget::Neutral {
                home: ArenaHome::Process,
                arena: "setups".to_owned(),
            })
        );
        assert_eq!(
            ParsedArena::parse("names").unwrap(),
            ParsedArena::Target(ArenaTarget::Neutral {
                home: ArenaHome::Design,
                arena: "names".to_owned(),
            })
        );
        for name in ["features", "parameters", "programs"] {
            let err = ParsedArena::parse(name).unwrap_err().to_string();
            assert!(
                err.contains("ambiguous")
                    && err.contains(&format!("design.{name}"))
                    && err.contains(&format!("process.{name}")),
                "{name}: {err}"
            );
        }
        assert_eq!(
            ParsedArena::parse("bogus").unwrap(),
            ParsedArena::UnknownBare("bogus".to_owned())
        );
        let bad = ParsedArena::parse("topology.faces")
            .unwrap_err()
            .to_string();
        assert!(
            bad.contains("geometry.faces") && bad.contains("native.step.unknowns"),
            "{bad}"
        );
        assert!(ParsedArena::parse("").is_err());
        match ParsedArena::parse("native.creo.curve_parameters").unwrap() {
            ParsedArena::Target(ArenaTarget::Native { codec, arena }) => {
                assert_eq!(codec, "creo");
                assert_eq!(arena, "curve_parameters");
            }
            other => panic!("expected native, got {other:?}"),
        }
        assert_eq!(
            did_you_mean(
                "unknowns",
                &[
                    "geometry.faces".to_owned(),
                    "native.rhino.unknowns".to_owned(),
                ]
            ),
            Some("did you mean: native.rhino.unknowns?".to_owned())
        );
        assert_eq!(
            did_you_mean("model.names", &["design.names".to_owned()]),
            Some("did you mean: design.names?".to_owned())
        );
        assert_eq!(
            did_you_mean("model.bogus", &["design.features".to_owned()]),
            None
        );
    }

    #[test]
    fn field_cell_escapes_tab_and_compacts_arrays() {
        assert_eq!(field_cell(&cadmpeg_core::json!("a\tb")), "a\\tb".to_owned());
        assert_eq!(field_cell(&cadmpeg_core::json!([1, 2])), "[1,2]".to_owned());
    }

    fn item_args(extra: &[&str]) -> super::ItemArgs {
        #[derive(clap::Parser, Debug)]
        struct Cmd {
            #[command(flatten)]
            args: super::ItemArgs,
        }
        let mut argv = vec!["cadmpeg", "doc.json", "model.rows"];
        argv.extend(extra);
        Cmd::try_parse_from(argv).expect("item arguments").args
    }

    fn parse_error(extra: &[&str]) -> String {
        #[derive(clap::Parser, Debug)]
        struct Cmd {
            #[command(flatten)]
            args: super::ItemArgs,
        }
        let mut argv = vec!["cadmpeg", "doc.json", "model.rows"];
        argv.extend(extra);
        Cmd::try_parse_from(argv)
            .expect_err("predicate")
            .to_string()
    }

    fn document(rows: &serde_json::Value) -> Vec<u8> {
        let mut root = cadmpeg_core::json!({ "model": { "rows": rows } });
        root["ir_version"] = cadmpeg_core::json!(cadmpeg_ir::IR_VERSION);
        root.to_string().into_bytes()
    }

    fn ids_of(values: &[serde_json::Value]) -> Vec<&str> {
        values
            .iter()
            .map(|value| value["id"].as_str().expect("id"))
            .collect()
    }

    fn float_number(value: f64) -> serde_json::Value {
        serde_json::Value::Number(serde_json::Number::from_f64(value).expect("finite"))
    }

    fn predicate_rows() -> serde_json::Value {
        let mut num_42f = cadmpeg_core::json!({"id": "num-42f"});
        num_42f["n"] = float_number(42.0);
        let mut num_1f = cadmpeg_core::json!({"id": "num-1f"});
        num_1f["n"] = float_number(1.0);
        cadmpeg_core::json!([
            {"id": "s-cyl", "kind": "cylinder"},
            {"id": "s-true", "kind": "true"},
            {"id": "b-true", "flag": true},
            {"id": "b-false", "flag": false},
            {"id": "s-flag", "flag": "true"},
            {"id": "n-null", "color": null},
            {"id": "s-null", "color": "null"},
            {"id": "absent", "kind": "other"},
            {"id": "num-42", "n": 42},
            num_42f,
            {"id": "s-42", "n": "42"},
            {"id": "num-1", "n": 1},
            num_1f,
            {"id": "num-15", "n": 1.5},
            {"id": "big", "n": 9_007_199_254_740_993_i64},
            {"id": "big-prev", "n": 9_007_199_254_740_992_i64},
            {"id": "nested", "meta": {"tag": "a"}},
            {"id": "both", "kind": "cylinder", "meta": {"tag": "a"}},
            {"id": "empty", "name": ""},
            {"id": "eq", "text": "a=b"},
            {"id": "sci", "n": 100},
            {"id": "spaced", "label": "hello world"}
        ])
    }

    #[test]
    fn where_predicate_matches_typed_scalars_and_quoted_strings() {
        let bytes = document(&predicate_rows());
        let cases = [
            (
                vec!["--head", "20", "--where", "kind=cylinder"],
                vec!["s-cyl", "both"],
            ),
            (
                vec!["--head", "20", "--where", "kind=\"true\""],
                vec!["s-true"],
            ),
            (vec!["--head", "20", "--where", "flag=true"], vec!["b-true"]),
            (
                vec!["--head", "20", "--where", "flag=false"],
                vec!["b-false"],
            ),
            (
                vec!["--head", "20", "--where", "flag=\"true\""],
                vec!["s-flag"],
            ),
            (
                vec!["--head", "20", "--where", "color=null"],
                vec!["n-null"],
            ),
            (
                vec!["--head", "20", "--where", "color=\"null\""],
                vec!["s-null"],
            ),
            (
                vec!["--head", "20", "--where", "n=42"],
                vec!["num-42", "num-42f"],
            ),
            (vec!["--head", "20", "--where", "n=\"42\""], vec!["s-42"]),
            (
                vec!["--head", "20", "--where", "n=1"],
                vec!["num-1", "num-1f"],
            ),
            (
                vec!["--head", "20", "--where", "n=1.0"],
                vec!["num-1", "num-1f"],
            ),
            (vec!["--head", "20", "--where", "n=1.5"], vec!["num-15"]),
            (
                vec!["--head", "20", "--where", "n=9007199254740993"],
                vec!["big"],
            ),
            (
                vec!["--head", "20", "--where", "meta.tag=a"],
                vec!["nested", "both"],
            ),
            (
                vec![
                    "--head",
                    "20",
                    "--where",
                    "kind=cylinder",
                    "--where",
                    "meta.tag=a",
                ],
                vec!["both"],
            ),
            (vec!["--head", "20", "--where", "name=\"\""], vec!["empty"]),
            (vec!["--head", "20", "--where", "name="], vec!["empty"]),
            (vec!["--head", "20", "--where", "text=\"a=b\""], vec!["eq"]),
            (vec!["--head", "20", "--where", "n=1e2"], vec!["sci"]),
            (
                vec!["--head", "20", "--where", "label=hello world"],
                vec!["spaced"],
            ),
        ];
        for (extra, expected) in cases {
            let args = item_args(&extra);
            let outcome = super::select(&args, &bytes).expect("select");
            assert!(outcome.errors.is_empty(), "{extra:?} {:?}", outcome.errors);
            assert_eq!(ids_of(&outcome.values), expected, "{extra:?}");
        }
    }

    #[test]
    fn where_rejects_a_bad_predicate() {
        let missing_eq = parse_error(&["--where", "kind"]);
        assert!(missing_eq.contains("PATH=VALUE"), "{missing_eq}");
        let empty_path = parse_error(&["--where", "=plane"]);
        assert!(empty_path.contains("empty path"), "{empty_path}");
        for predicate in ["a..b=1", ".a=1", "a.=1"] {
            let text = parse_error(&["--where", predicate]);
            assert!(text.contains("empty segment"), "{predicate}: {text}");
        }
        for bad_quote in [
            "kind=\"unterminated",
            "kind=\"plane\" ",
            "kind=\"plane\"\t",
            "kind=\"plane\"\n",
        ] {
            let quote = parse_error(&["--where", bad_quote]);
            assert!(quote.contains("JSON string"), "{bad_quote}: {quote}");
        }
    }

    #[test]
    fn where_runs_before_head() {
        let rows = (0..10)
            .map(|index| {
                cadmpeg_core::json!({
                    "id": format!("r{index}"),
                    "kind": if index < 8 { "other" } else { "cylinder" }
                })
            })
            .collect();
        let bytes = document(&rows);
        let args = item_args(&["--where", "kind=cylinder", "--head", "2"]);
        let outcome = super::select(&args, &bytes).expect("select");
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(ids_of(&outcome.values), ["r8", "r9"]);

        let every = item_args(&["--where", "kind=cylinder"]);
        let outcome = super::select(&every, &bytes).expect("select");
        assert_eq!(ids_of(&outcome.values), ["r8", "r9"]);
    }

    #[test]
    fn where_on_an_existing_id_names_the_record() {
        let bytes = document(&cadmpeg_core::json!([
            {"id": "f1", "kind": "cylinder"},
            {"id": "f2", "kind": "plane"}
        ]));
        let args = item_args(&["f1", "f2", "--where", "kind=plane"]);
        let outcome = super::select(&args, &bytes).expect("select");
        assert_eq!(ids_of(&outcome.values), ["f2"]);
        assert_eq!(
            outcome.errors,
            ["record f1 in model.rows does not match --where"]
        );

        let missing = item_args(&["gone", "--where", "kind=plane"]);
        let outcome = super::select(&missing, &bytes).expect("select");
        assert!(outcome.values.is_empty());
        assert!(
            outcome.errors[0].contains("no record in model.rows"),
            "{:?}",
            outcome.errors
        );
        assert!(!outcome.errors[0].contains("does not match --where"));
    }

    #[test]
    fn where_does_not_hide_an_ambiguous_suffix() {
        let bytes = document(&cadmpeg_core::json!([
            {"id": "aa:1", "kind": "plane"},
            {"id": "bb:1", "kind": "cylinder"}
        ]));
        let args = item_args(&["1", "--where", "kind=plane"]);
        let outcome = super::select(&args, &bytes).expect("select");
        assert!(outcome.values.is_empty());
        assert!(
            outcome.errors[0].contains("ambiguous id suffix"),
            "{:?}",
            outcome.errors
        );
    }
}
