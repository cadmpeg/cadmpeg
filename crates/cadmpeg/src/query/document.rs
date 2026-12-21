// SPDX-License-Identifier: Apache-2.0
//! CADIR document index for graph, join, and inferred schema.
//!
//! Parses the document as JSON and inventories every array arena under
//! each neutral home and `native.<codec>`. Identity lookup is exact string
//! match against each record's top-level `id`.

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use cadmpeg_ir::ArenaHome;
use serde_json::Value;

use super::item::{unknown_arena_message, ArenaTarget, ParsedArena};
use super::{sniff_kind, ArtifactKind};
use crate::selection::{ambiguous_message, miss_id_message, resolve_one, ResolveError};

/// One addressable JSON-array arena and its records.
#[derive(Debug)]
pub(in crate::query) struct Arena {
    pub(super) target: ArenaTarget,
    pub(super) records: Vec<Value>,
}

/// A record location valid only in the document whose index constructed it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) struct RecordRef {
    arena: usize,
    rec: usize,
}

/// CADIR document arenas and optional graph identity lookup.
#[derive(Debug)]
pub(super) struct CadirDocument {
    arenas: Vec<Arena>,
    /// Exact ID to each record location that carries it, populated for graph walks.
    by_id: BTreeMap<String, Vec<RecordRef>>,
}

/// Arena address and optional record selection for `query item` and `query graph`.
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
    /// The IDs, else the first `--head` records, else the first `default_head`.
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
        command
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
                clap::Arg::new("arena_flag")
                    .long("arena")
                    .value_name("ARENA")
                    .help(
                        "Arena address: `<home>.<arena>` (`geometry`, `model`, `design`, \
                         `process`), `native.<codec>.<arena>`, or a unique bare `<arena>` \
                         (same names as `query counts --json`).",
                    )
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
        let (arena, ids) = match (matches.get_one::<String>("arena_flag"), operands.as_slice()) {
            (Some(arena), ids) => (arena.clone(), ids.to_vec()),
            (None, [arena, ids @ ..]) => (arena.clone(), ids.to_vec()),
            (None, []) => {
                return Err(clap::Error::raw(
                    clap::error::ErrorKind::MissingRequiredArgument,
                    "missing required argument: ARENA (pass positional ARENA or --arena ARENA)",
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
    /// Loads `path` as CADIR JSON, or decodes a native CAD file at design depth,
    /// then indexes every array arena.
    pub(super) fn open(
        inputs: &cadmpeg_registry::InputCatalog,
        path: &Path,
        decode: &super::load::QueryDecodeArgs,
        view: &str,
    ) -> Result<Self, crate::application::refusal::ApplicationError> {
        let bytes = super::load::load_cadir_bytes(inputs, path, decode, view)?;
        Self::from_bytes(&bytes, path).map_err(crate::application::refusal::ApplicationError::from)
    }

    pub(super) fn from_bytes(bytes: &[u8], path: &Path) -> Result<Self> {
        let root: Value = json::from_slice(bytes)
            .with_context(|| format!("parsing the CADIR document {}", path.display()))?;
        Ok(Self::from_value(root))
    }

    pub(super) fn from_value(mut root: Value) -> Self {
        let mut arenas = Vec::new();
        for home in ArenaHome::ALL {
            let Some(arenas_in_home) = root.get_mut(home.as_str()).and_then(Value::as_object_mut)
            else {
                continue;
            };
            for (name, value) in arenas_in_home {
                if let Some(arr) = value.as_array_mut() {
                    arenas.push(Arena {
                        target: ArenaTarget::Neutral {
                            home,
                            arena: name.clone(),
                        },
                        records: std::mem::take(arr),
                    });
                }
            }
        }
        if let Some(native) = root.get_mut("native").and_then(Value::as_object_mut) {
            for (codec, namespace) in native {
                let Some(native_arenas) = namespace.as_object_mut() else {
                    continue;
                };
                for (name, value) in native_arenas {
                    if let Some(arr) = value.as_array_mut() {
                        arenas.push(Arena {
                            target: ArenaTarget::Native {
                                codec: codec.clone(),
                                arena: name.clone(),
                            },
                            records: std::mem::take(arr),
                        });
                    }
                }
            }
        }

        Self {
            arenas,
            by_id: BTreeMap::new(),
        }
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

    pub(super) fn all_ids(&self) -> std::collections::BTreeSet<&str> {
        self.records()
            .filter_map(|(_, record)| record_id(record))
            .collect()
    }

    /// Returns each record with its indexed location.
    pub(super) fn records(&self) -> impl Iterator<Item = (RecordRef, &Value)> {
        self.arenas.iter().enumerate().flat_map(|(ai, arena)| {
            arena
                .records
                .iter()
                .enumerate()
                .map(move |(ri, record)| (RecordRef { arena: ai, rec: ri }, record))
        })
    }

    /// Returns a record using a location constructed by this document only.
    pub(super) fn record(&self, location: RecordRef) -> &Value {
        &self.arenas[location.arena].records[location.rec]
    }

    /// Formats a location constructed by this document only.
    pub(super) fn locator(&self, location: RecordRef) -> String {
        let arena = &self.arenas[location.arena];
        match record_id(self.record(location)) {
            Some(id) => format!("{}#{id}", arena.target.dotted()),
            None => format!("{}#{}", arena.target.dotted(), location.rec),
        }
    }

    /// Selects indexed records by first-N, exact ID, or unique ID suffix.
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

        let indexed = arena
            .records
            .iter()
            .enumerate()
            .map(|(rec, value)| (record_id(value), RecordRef { arena: ai, rec }));

        let mut records = Vec::new();
        let mut errors = Vec::new();
        let mut all_ids = None;
        for request in ids {
            match resolve_one(request, indexed.clone()) {
                Ok(record) => records.push(record),
                Err(ResolveError::Ambiguous(matches)) => {
                    errors.push(ambiguous_message(request, &arena.target.dotted(), &matches));
                }
                Err(ResolveError::Missing) => {
                    let all_ids = all_ids.get_or_insert_with(|| {
                        indexed
                            .clone()
                            .filter_map(|(id, _)| id.map(str::to_owned))
                            .collect::<Vec<_>>()
                    });
                    errors.push(miss_id_message(
                        &arena.target.dotted(),
                        request,
                        cadmpeg_core::decode::u64_from_index(arena.records.len()),
                        all_ids,
                    ));
                }
            }
        }
        Ok((records, errors))
    }
}

/// Top-level JSON-string `id`, if present.
fn record_id(record: &Value) -> Option<&str> {
    record.get("id").and_then(Value::as_str)
}

/// Admits a CADIR document of this build's `IR_VERSION` and refuses the other
/// two artifact kinds with the dump-then-query recipe for `view`.
///
/// Decides on the top-level keys alone, so a caller that goes on to index the
/// document parses the body once.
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
    use super::{CadirDocument, RecordSelection};
    use cadmpeg_core::json;

    #[test]
    fn indexes_neutral_and_native_arenas_and_skips_non_arrays() {
        let mut doc = CadirDocument::from_value(json!({
            "ir_version": cadmpeg_ir::IR_VERSION,
            "geometry": {
                "faces": [{"id": "f1"}, {"id": "f2"}]
            },
            "model": {
                "empty": [],
                "null_arena": null
            },
            "native": {
                "rhino": {"unknowns": [{"id": "n1"}]}
            }
        }));
        doc.index_ids();
        let names: Vec<String> = doc.arenas.iter().map(|a| a.target.dotted()).collect();
        assert!(names.contains(&"geometry.faces".to_owned()));
        assert!(names.contains(&"model.empty".to_owned()));
        assert!(names.contains(&"native.rhino.unknowns".to_owned()));
        assert!(!names.iter().any(|n| n.contains("null")));
        let location = doc.by_id["f1"][0];
        assert_eq!(doc.arenas[location.arena].target.dotted(), "geometry.faces");
        assert_eq!(location.rec, 0);
        assert_eq!(doc.locator(location), "geometry.faces#f1");
    }

    #[test]
    fn id_collision_keeps_every_hit() {
        let mut doc = CadirDocument::from_value(json!({
            "model": {
                "a": [{"id": "dup"}],
                "b": [{"id": "dup"}]
            }
        }));
        doc.index_ids();
        assert_eq!(doc.by_id["dup"].len(), 2);
    }

    #[test]
    fn select_head_and_suffix_and_ambiguous() {
        let doc = CadirDocument::from_value(json!({
            "geometry": {"faces": [
                {"id": "other:face#1"},
                {"id": "other:face#2"},
                {"id": "other:face#802"},
                {"id": "other:coedge#802"}
            ]}
        }));
        let target = doc.resolve_target("faces").unwrap();
        let (idx, err) = doc
            .select_records(&target, RecordSelection::Head(2))
            .unwrap();
        assert_eq!(
            idx.iter().map(|location| location.rec).collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert!(err.is_empty());

        let (idx, err) = doc
            .select_records(&target, RecordSelection::Ids(&["face#2".to_owned()]))
            .unwrap();
        assert_eq!(
            idx.iter().map(|location| location.rec).collect::<Vec<_>>(),
            vec![1]
        );
        assert!(err.is_empty());

        let (_, err) = doc
            .select_records(&target, RecordSelection::Ids(&["#802".to_owned()]))
            .unwrap();
        assert_eq!(err.len(), 1);
        assert!(err[0].contains("ambiguous"));
    }
}
