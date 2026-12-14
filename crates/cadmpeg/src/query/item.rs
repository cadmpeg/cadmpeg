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
    if let Some(number) = finite_number(value) {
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

fn finite_number(value: &str) -> Option<serde_json::Number> {
    let number: serde_json::Number = serde_json::from_str(value).ok()?;
    match number.as_f64() {
        Some(float) if float.is_finite() => Some(number),
        Some(_) => None,
        None if number.as_i64().is_some() || number.as_u64().is_some() => Some(number),
        None => None,
    }
}

impl WhereClause {
    fn matches(&self, record: &serde_json::Value) -> bool {
        let Some(found) = navigate(record, self.path.as_str()) else {
            // Absent is not JSON null, and it matches no predicate.
            return false;
        };
        self.expected.matches(found)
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

pub(super) fn exact_integer(number: &serde_json::Number) -> Option<i128> {
    if let Some(value) = number.as_i64() {
        return Some(i128::from(value));
    }
    if let Some(value) = number.as_u64() {
        return Some(i128::from(value));
    }
    // serde_json stores `1.0` and `1e2` as floats. The printed decimal is the integer.
    integer_from_decimal(&number.to_string())
}

fn integer_from_decimal(text: &str) -> Option<i128> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(body) => (true, body),
        None => (false, text),
    };
    let (coeff, exponent) = split_exponent(body)?;
    let (digits, frac_len) = significand_digits(coeff)?;
    let scale = exponent.checked_sub(frac_len)?;
    signed_i128(negative, &shift_digits(&digits, scale)?)
}

fn split_exponent(text: &str) -> Option<(&str, i32)> {
    match text.find(['e', 'E']) {
        Some(index) => {
            let exponent = &text[index + 1..];
            if exponent.is_empty() {
                return None;
            }
            Some((&text[..index], exponent.parse().ok()?))
        }
        None => Some((text, 0)),
    }
}

fn significand_digits(coeff: &str) -> Option<(String, i32)> {
    if coeff.is_empty() || coeff.starts_with('.') || coeff.ends_with('.') {
        return None;
    }
    let mut digits = String::new();
    let mut frac_len = 0_i32;
    let mut seen_dot = false;
    for byte in coeff.bytes() {
        match byte {
            b'0'..=b'9' => {
                digits.push(char::from(byte));
                if seen_dot {
                    frac_len = frac_len.checked_add(1)?;
                }
            }
            b'.' if !seen_dot => seen_dot = true,
            _ => return None,
        }
    }
    if digits.is_empty() {
        return None;
    }
    Some((digits, frac_len))
}

fn shift_digits(digits: &str, scale: i32) -> Option<String> {
    if digits.bytes().all(|byte| byte == b'0') {
        return Some(String::new());
    }
    if scale >= 0 {
        let extra = usize::try_from(scale).ok()?;
        if digits.len().checked_add(extra)? > 39 {
            return None;
        }
        let mut shifted = String::with_capacity(digits.len() + extra);
        shifted.push_str(digits);
        for _ in 0..extra {
            shifted.push('0');
        }
        return Some(shifted);
    }
    let drop = usize::try_from(scale.checked_neg()?).ok()?;
    if drop > digits.len() {
        return None;
    }
    let (head, tail) = digits.split_at(digits.len() - drop);
    tail.bytes()
        .all(|byte| byte == b'0')
        .then(|| head.to_owned())
}

fn signed_i128(negative: bool, digits: &str) -> Option<i128> {
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(0);
    }
    let magnitude: u128 = digits.parse().ok()?;
    if !negative {
        return i128::try_from(magnitude).ok();
    }
    if magnitude == 1_u128 << 127 {
        return Some(i128::MIN);
    }
    i128::try_from(magnitude).ok()?.checked_neg()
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
    target: &'a ArenaTarget,
    addressable: Vec<String>,
    found: bool,
    where_clauses: &'a [WhereClause],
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
    let (values, errors) = select(args, bytes)?;
    match (emit_values("item", output, &values), errors.is_empty()) {
        (Ok(()), true) => Ok(()),
        (Ok(()), false) => bail!("{}", errors.join("\n")),
        (Err(err), true) => Err(err),
        (Err(err), false) => bail!("{err}\n{}", errors.join("\n")),
    }
}

fn select(args: &ItemArgs, bytes: &[u8]) -> Result<(Vec<serde_json::Value>, Vec<String>)> {
    let target = ArenaTarget::parse(&args.arena)?;
    let text = std::str::from_utf8(bytes)
        .with_context(|| format!("{} is not valid UTF-8", args.file.display()))?;

    let mut capture = Capture {
        target: &target,
        found: false,
        addressable: Vec::new(),
        where_clauses: &args.where_clauses,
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
        Kept::Head { records, .. } => Ok((parse_kept(&records)?, Vec::new())),
        Kept::Ids {
            requests,
            matched,
            all_ids,
            entry_count,
        } => resolve_ids(
            requests,
            &matched,
            &all_ids,
            entry_count,
            &target.dotted(),
            &args.where_clauses,
        ),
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

fn raw_matches_where(raw: &RawValue, clauses: &[WhereClause]) -> Result<bool, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(raw.get())?;
    Ok(record_matches(&value, clauses))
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

pub(super) fn navigate<'a>(
    value: &'a serde_json::Value,
    path: &str,
) -> Option<&'a serde_json::Value> {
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
        let where_clauses = self.capture.where_clauses;
        match &mut self.capture.kept {
            Kept::Head { limit, records } => {
                while records.len() < *limit {
                    let Some(raw) = seq.next_element::<&RawValue>()? else {
                        return Ok(());
                    };
                    if where_clauses.is_empty()
                        || raw_matches_where(raw, where_clauses).map_err(A::Error::custom)?
                    {
                        records.push(raw);
                    }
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
    use clap::Parser;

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
            let (values, errors) = super::select(&args, &bytes).expect("select");
            assert!(errors.is_empty(), "{extra:?} {errors:?}");
            assert_eq!(ids_of(&values), expected, "{extra:?}");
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
        let (values, errors) = super::select(&args, &bytes).expect("select");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(ids_of(&values), ["r8", "r9"]);

        let first = item_args(&["--where", "kind=cylinder"]);
        let (values, _) = super::select(&first, &bytes).expect("select");
        assert_eq!(ids_of(&values), ["r8"]);
    }

    #[test]
    fn where_on_an_existing_id_names_the_record() {
        let bytes = document(&cadmpeg_core::json!([
            {"id": "f1", "kind": "cylinder"},
            {"id": "f2", "kind": "plane"}
        ]));
        let args = item_args(&["f1", "f2", "--where", "kind=plane"]);
        let (values, errors) = super::select(&args, &bytes).expect("select");
        assert_eq!(ids_of(&values), ["f2"]);
        assert_eq!(errors, ["record f1 in model.rows does not match --where"]);

        let missing = item_args(&["gone", "--where", "kind=plane"]);
        let (values, errors) = super::select(&missing, &bytes).expect("select");
        assert!(values.is_empty());
        assert!(errors[0].contains("no record in model.rows"), "{errors:?}");
        assert!(!errors[0].contains("does not match --where"));
    }

    #[test]
    fn where_does_not_hide_an_ambiguous_suffix() {
        let bytes = document(&cadmpeg_core::json!([
            {"id": "aa:1", "kind": "plane"},
            {"id": "bb:1", "kind": "cylinder"}
        ]));
        let args = item_args(&["1", "--where", "kind=plane"]);
        let (values, errors) = super::select(&args, &bytes).expect("select");
        assert!(values.is_empty());
        assert!(errors[0].contains("ambiguous id suffix"), "{errors:?}");
    }
}
