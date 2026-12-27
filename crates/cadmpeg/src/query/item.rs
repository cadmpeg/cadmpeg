// SPDX-License-Identifier: Apache-2.0
//! Single-record lookup by arena and ID for `cadmpeg query item`.
//!
//! Default output is pretty-printed JSON records (blank-line separated), not
//! TSV: nested records do not fit the other views' table convention.
//! `--fields` projects a closed list of dotted paths as TSV; cell escaping is
//! projection-specific (see [`project_fields`]). `--where` keeps records whose
//! field equals a typed scalar and applies before `--head`.

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::str::FromStr;

use anyhow::{bail, Context, Result};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::{ArenaHome, ArenaName};
use clap::Args;
use serde::de::{Error as _, IgnoredAny, SeqAccess};
use serde::Deserialize;
use serde_json::value::RawValue;

use super::document::{visit_arenas, ArenaSelection, ArenaSink, CadirDocument, RecordSelection};
use super::field_path::{
    collect_parent_keys, finish_missing_paths, missing_path_message, numbers_equal, reach,
    FieldPath, PathCheck, Reached,
};
use super::output::{Output, OutputArgs};
use super::print_json;
use crate::selection::resolve_ids;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ArenaTarget {
    Neutral { home: ArenaHome, arena: String },
    Native { codec: String, arena: String },
}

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

fn did_you_mean(requested: &str, addressable: &[String]) -> Option<String> {
    let needle = last_segment(requested).to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let exact: Vec<&str> = addressable
        .iter()
        .map(String::as_str)
        .filter(|candidate| last_segment(candidate).to_ascii_lowercase() == needle)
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
            .collect()
    };
    (!matches.is_empty()).then(|| {
        let shown = crate::selection::listed(&matches, |name| (*name).to_owned());
        format!("did you mean: {shown}?")
    })
}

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
        Ok(Self {
            path: path.parse()?,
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

pub(super) fn record_matches(record: &serde_json::Value, clauses: &[WhereClause]) -> bool {
    clauses.iter().all(|clause| clause.matches(record))
}

struct Capture<'a, 'de> {
    target: Option<&'a ArenaTarget>,
    addressable: Vec<String>,
    found: bool,
    where_clauses: &'a [WhereClause],
    paths: PathCheck<'a>,
    kept: Kept<'a, 'de>,
}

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

pub(super) fn run(
    inputs: &cadmpeg_registry::InputCatalog,
    args: &ItemArgs,
) -> Result<(), crate::application::refusal::ApplicationError> {
    let input = super::load::load_cadir(inputs, &args.file, &args.decode, "item")?;
    Ok(project(args, input)?)
}

pub(super) fn finish_emit(emit_result: Result<()>, errors: &[String]) -> Result<()> {
    match (emit_result, errors.is_empty()) {
        (Ok(()), true) => Ok(()),
        (Ok(()), false) => bail!("{}", errors.join("\n")),
        (Err(err), true) => Err(err),
        (Err(err), false) => bail!("{err}\n{}", errors.join("\n")),
    }
}

struct SelectOutcome {
    values: Vec<serde_json::Value>,
    errors: Vec<String>,
    arena: String,
    skipped: u64,
}

fn project(args: &ItemArgs, input: super::load::CadirInput) -> Result<()> {
    let output = args.output.mode();
    let outcome = match input {
        super::load::CadirInput::Bytes(bytes) => select(args, &bytes)?,
        super::load::CadirInput::Value(value) => select_from_value(args, value)?,
    };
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
    finish_emit(emit_result, &outcome.errors)
}

fn select_from_value(args: &ItemArgs, value: serde_json::Value) -> Result<SelectOutcome> {
    let document = CadirDocument::from_value(value)
        .with_context(|| format!("walking the CADIR document {}", args.file.display()))?;
    let target = document.resolve_target(&args.selection.arena.arena)?;
    let arena = document.require_arena(&target)?;
    let requested = target.dotted();
    let default_head = if args.selection.all || !args.where_clauses.is_empty() {
        usize::MAX
    } else {
        1
    };
    let mut paths = PathCheck::new(args.where_clauses.iter().map(WhereClause::path));
    match args.selection.arena.selection(default_head) {
        RecordSelection::Head(limit) => {
            let mut values = Vec::new();
            let mut skipped = 0u64;
            for record in &arena.records {
                if values.len() >= limit {
                    skipped += 1;
                    continue;
                }
                if !args.where_clauses.is_empty() {
                    paths.observe(record);
                }
                if record_matches(record, &args.where_clauses) {
                    values.push(record.clone());
                }
            }
            paths.finish(&requested)?;
            Ok(SelectOutcome {
                values,
                errors: Vec::new(),
                arena: requested,
                skipped,
            })
        }
        RecordSelection::Ids(requests) => {
            if !args.where_clauses.is_empty() {
                for record in &arena.records {
                    paths.observe(record);
                }
            }
            paths.finish(&requested)?;
            let (refs, mut errors) =
                document.select_records(&target, RecordSelection::Ids(requests))?;
            let mut values = Vec::new();
            for record_ref in refs {
                let record = document.record(record_ref);
                if record_matches(record, &args.where_clauses) {
                    values.push(record.clone());
                } else {
                    let id = record
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    errors.push(where_rejected_message(&requested, id));
                }
            }
            Ok(SelectOutcome {
                values,
                errors,
                arena: requested,
                skipped: 0,
            })
        }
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
    visit_arenas(&mut serde_json::Deserializer::from_str(text), &mut capture)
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
            let resolved = resolve_ids(
                requests,
                &requested,
                entry_count,
                matched.iter().map(|(id, raw)| (id.as_str(), *raw)),
                &all_ids.iter().map(String::as_str),
            );
            let (values, errors) =
                read_matches(requests, resolved, &requested, &args.where_clauses)?;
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

fn read_matches(
    ids: &[String],
    resolved: Vec<Result<&RawValue, String>>,
    dotted: &str,
    where_clauses: &[WhereClause],
) -> Result<(Vec<serde_json::Value>, Vec<String>)> {
    let mut values = Vec::new();
    let mut errors = Vec::new();
    for (request, resolved) in ids.iter().zip(resolved) {
        let raw = match resolved {
            Ok(raw) => raw,
            Err(message) => {
                errors.push(message);
                continue;
            }
        };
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
    Ok((values, errors))
}

fn where_rejected_message(arena: &str, id: &str) -> String {
    format!("record {id} in {arena} does not match --where")
}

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
                let parts = empty_paths
                    .iter()
                    .map(|path| {
                        let mut keys = BTreeSet::new();
                        for value in values {
                            collect_parent_keys(value, path, &mut keys);
                        }
                        missing_path_message(
                            path,
                            &format!("in any of the {} projected rows", values.len()),
                            &keys,
                        )
                    })
                    .collect();
                finish_missing_paths(parts)?;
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
    format!(
        "{} addressable arenas in this document: {list}; run \
         `cadmpeg query counts FILE` for entries per arena",
        unknown_arena(requested, addressable)
    )
}

pub(super) fn unknown_arena(requested: &str, addressable: &[String]) -> String {
    let hint = did_you_mean(requested, addressable)
        .map(|suggestion| format!(" {suggestion};"))
        .unwrap_or_default();
    format!("unknown arena {requested};{hint}")
}

fn project_fields(values: &[serde_json::Value], paths: &[String]) -> Result<Vec<String>> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())?;
    if paths.is_empty() {
        bail!("--fields requires at least one dotted path");
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    super::write_tsv_row(&mut out, paths)?;
    let mut empty_counts = ctx.alloc_filled(paths.len(), 0usize, "cli query field counts")?;
    let row_count = values.len();
    for value in values {
        for (i, path) in paths.iter().enumerate() {
            if i > 0 {
                out.write_all(b"\t")?;
            }
            let cell = raw_path_cell(value, path).unwrap_or_else(|| {
                empty_counts[i] += 1;
                String::new()
            });
            super::write_cell(&mut out, &cell)?;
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

pub(super) fn raw_field_cell(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            json::to_string(value).unwrap_or_default()
        }
    }
}

fn raw_path_cell(value: &serde_json::Value, path: &str) -> Option<String> {
    match reach(value, path) {
        Reached::One(None | Some(serde_json::Value::Null)) => None,
        Reached::One(Some(found)) => Some(raw_field_cell(found)),
        Reached::Many(found) if found.is_empty() => None,
        Reached::Many(found) => Some(json::to_string(&found).unwrap_or_default()),
    }
}

impl<'de> ArenaSink<'de> for Capture<'_, 'de> {
    fn visit_arena<A: SeqAccess<'de>>(
        &mut self,
        arena: ArenaTarget,
        mut seq: A,
    ) -> Result<(), A::Error> {
        if self.target != Some(&arena) {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            self.addressable.push(arena.dotted());
            return Ok(());
        }
        self.found = true;
        let Capture {
            where_clauses,
            paths,
            kept,
            ..
        } = self;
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
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::ArenaHome;
    use clap::Parser;

    use super::{did_you_mean, ArenaTarget, ParsedArena};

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
