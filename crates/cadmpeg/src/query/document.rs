// SPDX-License-Identifier: Apache-2.0
//! CADIR document index for graph, join, and inferred schema.
//!
//! Parses the document as JSON and inventories every array arena under
//! each neutral home and `native.<codec>`. Identity lookup is exact string
//! match against each record's top-level `id`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use anyhow::{bail, Context, Result};
use cadmpeg_ir::{ArenaHome, ArenaName};
use serde::de::value::SeqDeserializer;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserializer;
use serde_json::Value;

use super::item::{unknown_arena_message, ArenaTarget, ParsedArena};
use super::{sniff_kind, ArtifactKind};
use crate::selection::resolve_ids;

#[derive(Debug)]
pub(in crate::query) struct Arena {
    pub(super) target: ArenaTarget,
    pub(super) records: Vec<Value>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) struct RecordRef {
    arena: usize,
    rec: usize,
}

#[derive(Debug)]
pub(super) struct CadirDocument {
    arenas: Vec<Arena>,
    by_id: BTreeMap<String, Vec<RecordRef>>,
}

pub(super) const MISSING_ARENA: &str =
    "missing required argument: ARENA (pass positional ARENA or --arena ARENA)";

#[derive(Debug, clap::Args)]
struct ArenaFlag {
    /// Arena address: `<home>.<arena>` with home `geometry`, `model`,
    /// `design`, or `process`, `native.<codec>.<arena>`, or a unique bare
    /// `<arena>` name (including `names` for `design.names`). Same dotted names
    /// as `query counts --json`.
    #[arg(long = "arena", value_name = "ARENA")]
    arena_flag: Option<String>,
}

/// One arena address, positional or as `--arena`.
#[derive(Debug, clap::Args)]
pub(super) struct ArenaArg {
    /// Arena address (same spelling as `--arena`).
    #[arg(conflicts_with = "arena_flag")]
    arena: Option<String>,
    #[command(flatten)]
    flag: ArenaFlag,
}

impl ArenaArg {
    pub(super) fn given(&self) -> Option<&str> {
        self.arena.as_deref().or(self.flag.arena_flag.as_deref())
    }
}

#[derive(Debug)]
pub(super) struct ArenaSelection {
    pub(super) arena: String,
    pub(super) ids: Vec<String>,
    pub(super) head: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) enum RecordSelection<'a> {
    Ids(&'a [String]),
    Head(usize),
}

impl ArenaSelection {
    pub(super) fn selection(&self, default_head: usize) -> RecordSelection<'_> {
        if self.ids.is_empty() {
            RecordSelection::Head(self.head.unwrap_or(default_head))
        } else {
            RecordSelection::Ids(&self.ids)
        }
    }
}

impl clap::Args for ArenaSelection {
    fn augment_args(command: clap::Command) -> clap::Command {
        ArenaFlag::augment_args(command)
            .arg(
                clap::Arg::new("operands")
                    .value_name("ARENA ID")
                    .help(
                        "Arena address (unless --arena is passed), followed by optional \
                         record IDs (exact or unique suffix). Omit IDs for the first record.",
                    )
                    .num_args(0..)
                    .action(clap::ArgAction::Append)
                    .value_parser(clap::value_parser!(String)),
            )
            .arg(
                clap::Arg::new("head")
                    .long("head")
                    .value_name("N")
                    .help("Take the first N records in arena order.")
                    .value_parser(clap::value_parser!(usize)),
            )
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

impl clap::FromArgMatches for ArenaSelection {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let operands: Vec<String> = matches
            .get_many::<String>("operands")
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        let (arena, ids) = match (
            ArenaFlag::from_arg_matches(matches)?.arena_flag,
            operands.as_slice(),
        ) {
            (Some(arena), ids) => (arena, ids.to_vec()),
            (None, [arena, ids @ ..]) => (arena.clone(), ids.to_vec()),
            (None, []) => {
                return Err(clap::Error::raw(
                    clap::error::ErrorKind::MissingRequiredArgument,
                    MISSING_ARENA,
                ));
            }
        };
        let head = matches.get_one::<usize>("head").copied();
        if head.is_some() && !ids.is_empty() {
            return Err(clap::Error::raw(
                clap::error::ErrorKind::ArgumentConflict,
                "the argument '--head <N>' cannot be used with record IDs",
            ));
        }
        Ok(Self { arena, ids, head })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl CadirDocument {
    pub(super) fn open(
        inputs: &cadmpeg_registry::InputCatalog,
        path: &Path,
        decode: &super::load::QueryDecodeArgs,
        view: &str,
    ) -> Result<Self, crate::application::refusal::ApplicationError> {
        let bytes = super::load::load_cadir_bytes(inputs, path, decode, view)?;
        let text = std::str::from_utf8(&bytes)
            .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
        let mut arenas = Vec::new();
        visit_arenas(&mut serde_json::Deserializer::from_str(text), &mut arenas)
            .with_context(|| format!("parsing the CADIR document {}", path.display()))?;
        Ok(Self {
            arenas,
            by_id: BTreeMap::new(),
        })
    }

    #[cfg(test)]
    pub(super) fn from_value(root: Value) -> Result<Self> {
        let mut arenas = Vec::new();
        visit_arenas(root, &mut arenas)?;
        Ok(Self {
            arenas,
            by_id: BTreeMap::new(),
        })
    }

    pub(super) fn index_ids(&mut self) {
        self.by_id.clear();
        for (ai, arena) in self.arenas.iter().enumerate() {
            for (ri, rec) in arena.records.iter().enumerate() {
                if let Some(id) = record_id(rec) {
                    self.by_id
                        .entry(id.to_owned())
                        .or_default()
                        .push(RecordRef { arena: ai, rec: ri });
                }
            }
        }
    }

    pub(super) fn arenas(&self) -> &[Arena] {
        &self.arenas
    }

    pub(super) fn id_locations(&self, id: &str) -> Option<&[RecordRef]> {
        self.by_id.get(id).map(Vec::as_slice)
    }

    pub(super) fn addressable(&self) -> Vec<(String, u64)> {
        self.arenas
            .iter()
            .map(|arena| {
                (
                    arena.target.dotted(),
                    cadmpeg_core::decode::u64_from_index(arena.records.len()),
                )
            })
            .collect()
    }

    fn arena_names(&self) -> Vec<String> {
        self.arenas
            .iter()
            .map(|arena| arena.target.dotted())
            .collect()
    }

    fn unknown_arena(&self, requested: &str) -> anyhow::Error {
        anyhow::anyhow!(unknown_arena_message(requested, &self.arena_names()))
    }

    pub(super) fn resolve_target(&self, spec: &str) -> Result<ArenaTarget> {
        match ParsedArena::parse(spec)? {
            ParsedArena::Target(target) => Ok(target),
            ParsedArena::UnknownBare(name) => Err(self.unknown_arena(&name)),
        }
    }

    pub(super) fn require_arena(&self, target: &ArenaTarget) -> Result<&Arena> {
        self.arenas
            .iter()
            .find(|arena| &arena.target == target)
            .ok_or_else(|| self.unknown_arena(&target.dotted()))
    }

    pub(super) fn all_ids(&self) -> BTreeSet<&str> {
        self.records()
            .filter_map(|(_, record)| record_id(record))
            .collect()
    }

    pub(super) fn records(&self) -> impl Iterator<Item = (RecordRef, &Value)> {
        self.arenas.iter().enumerate().flat_map(|(ai, arena)| {
            arena
                .records
                .iter()
                .enumerate()
                .map(move |(ri, record)| (RecordRef { arena: ai, rec: ri }, record))
        })
    }

    pub(super) fn record(&self, location: RecordRef) -> &Value {
        &self.arenas[location.arena].records[location.rec]
    }

    pub(super) fn locator(&self, location: RecordRef) -> String {
        let arena = &self.arenas[location.arena];
        match record_id(self.record(location)) {
            Some(id) => format!("{}#{id}", arena.target.dotted()),
            None => format!("{}#{}", arena.target.dotted(), location.rec),
        }
    }

    pub(super) fn select_records(
        &self,
        target: &ArenaTarget,
        selection: RecordSelection<'_>,
    ) -> Result<(Vec<RecordRef>, Vec<String>)> {
        let (ai, arena) = self
            .arenas
            .iter()
            .enumerate()
            .find(|(_, arena)| &arena.target == target)
            .ok_or_else(|| self.unknown_arena(&target.dotted()))?;
        let ids = match selection {
            RecordSelection::Head(head) => {
                let end = head.min(arena.records.len());
                return Ok((
                    (0..end).map(|rec| RecordRef { arena: ai, rec }).collect(),
                    Vec::new(),
                ));
            }
            RecordSelection::Ids(ids) => ids,
        };

        let indexed = arena.records.iter().enumerate().filter_map(|(rec, value)| {
            record_id(value).map(|id| (id, RecordRef { arena: ai, rec }))
        });
        let mut records = Vec::new();
        let mut errors = Vec::new();
        for resolved in resolve_ids(
            ids,
            &arena.target.dotted(),
            cadmpeg_core::decode::u64_from_index(arena.records.len()),
            indexed.clone(),
            &indexed.map(|(id, _)| id),
        ) {
            match resolved {
                Ok(record) => records.push(record),
                Err(message) => errors.push(message),
            }
        }
        Ok((records, errors))
    }
}

fn record_id(record: &Value) -> Option<&str> {
    record.get("id").and_then(Value::as_str)
}

pub(super) trait ArenaSink<'de> {
    fn visit_arena<A: SeqAccess<'de>>(
        &mut self,
        arena: ArenaTarget,
        seq: A,
    ) -> Result<(), A::Error>;
}

impl<'de> ArenaSink<'de> for Vec<Arena> {
    fn visit_arena<A: SeqAccess<'de>>(
        &mut self,
        arena: ArenaTarget,
        mut seq: A,
    ) -> Result<(), A::Error> {
        let mut records = Vec::new();
        while let Some(value) = seq.next_element::<Value>()? {
            records.push(value);
        }
        self.push(Arena {
            target: arena,
            records,
        });
        Ok(())
    }
}

/// The arenas that a document omits from `home` while they are empty.
pub(super) fn omitted_while_empty(home: ArenaHome) -> impl Iterator<Item = &'static str> {
    ArenaName::ALL
        .iter()
        .filter(move |name| name.home() == home && name.omitted_while_empty())
        .map(|name| name.key())
}

/// Visits every array arena of a document. An arena that a home omits while it
/// is empty is visited as an empty array after the arenas the home holds.
pub(super) fn visit_arenas<'de, D, S>(deserializer: D, sink: &mut S) -> Result<(), D::Error>
where
    D: Deserializer<'de>,
    S: ArenaSink<'de>,
{
    ArenaMap {
        level: Level::Document,
        sink,
    }
    .deserialize(deserializer)
}

enum Level {
    Document,
    Native,
    Home(ArenaHome),
    Codec(String),
}

struct ArenaMap<'a, S> {
    level: Level,
    sink: &'a mut S,
}

impl<'de, S: ArenaSink<'de>> DeserializeSeed<'de> for ArenaMap<'_, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de, S: ArenaSink<'de>> Visitor<'de> for ArenaMap<'_, S> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a CADIR document, namespace or arena map")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut held = BTreeSet::new();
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
                        sink: self.sink,
                    })?;
                    continue;
                }
                Level::Native => {
                    map.next_value_seed(ArenaMap {
                        level: Level::Codec(key),
                        sink: self.sink,
                    })?;
                    continue;
                }
                Level::Home(home) => {
                    held.insert(key.clone());
                    ArenaTarget::Neutral {
                        home: *home,
                        arena: key,
                    }
                }
                Level::Codec(codec) => ArenaTarget::Native {
                    codec: codec.clone(),
                    arena: key,
                },
            };
            map.next_value_seed(ArenaValue {
                arena,
                sink: self.sink,
            })?;
        }
        if let (Level::Home(home), false) = (&self.level, held.is_empty()) {
            for arena in omitted_while_empty(*home).filter(|arena| !held.contains(*arena)) {
                self.sink.visit_arena(
                    ArenaTarget::Neutral {
                        home: *home,
                        arena: arena.to_owned(),
                    },
                    SeqDeserializer::<_, A::Error>::new(std::iter::empty::<u8>()),
                )?;
            }
        }
        Ok(())
    }
}

struct ArenaValue<'a, S> {
    arena: ArenaTarget,
    sink: &'a mut S,
}

impl<'de, S: ArenaSink<'de>> DeserializeSeed<'de> for ArenaValue<'_, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de, S: ArenaSink<'de>> Visitor<'de> for ArenaValue<'_, S> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an arena array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<(), A::Error> {
        self.sink.visit_arena(self.arena, seq)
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

pub(super) fn reject_non_cadir(bytes: &[u8], path: &Path, view: &str) -> Result<()> {
    match sniff_kind(bytes, path)? {
        ArtifactKind::Cadir => Ok(()),
        ArtifactKind::Report => bail!(
            "{} is a command report; reports have no arenas. Use \
             `cadmpeg query findings` / `cadmpeg query losses` on the report, or \
             `cadmpeg query {view} SOURCE` on the CAD file",
            path.display()
        ),
        ArtifactKind::Sidecar => bail!(
            "{} is a decode sidecar (`<stem>.fidelity.json`); sidecars have no \
             arenas. Run `cadmpeg query {view} SOURCE` on the CAD file, or \
             `cadmpeg query fidelity` on the sidecar",
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::CadirDocument;
    use cadmpeg_core::json;

    #[test]
    fn id_collision_keeps_every_hit() {
        let mut doc = CadirDocument::from_value(json!({
            "model": {
                "a": [{"id": "dup"}],
                "b": [{"id": "dup"}]
            }
        }))
        .unwrap();
        doc.index_ids();
        assert_eq!(doc.by_id["dup"].len(), 2);
    }
}
