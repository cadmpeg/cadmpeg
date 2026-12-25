// SPDX-License-Identifier: Apache-2.0
//! The decode wrapper's give-up of a record a decoder stated (§2.8, §3.3).
//!
//! The wrapper gives up a record it cannot state: an id a decoder emitted
//! twice with different values (§2.8), and a record nested past a bound of
//! §2.5. A record given up this way has no source framing, so it is a part
//! whose kind is its arena's key, whose stream is its path in the document,
//! and whose retained bytes are its canonical JSON. It sits in no record, so
//! its `unknowns` stub links to the document.
//!
//! Giving a record up drops, transitively, each record that needs it, and
//! marks each record that holds it by a parent pointer or as a member whose
//! position states no value of the design (§3.3). A record whose type has a
//! stand-in is stated in it instead, so nothing needs the record that went.
//! The CADIR writer leaves a record past a bound out the same way, without
//! the part (§3.4).

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use cadmpeg_core::decode::{ArenaClass, DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use serde::Serialize;

use crate::annotations::Removed;
use crate::design::edit::listed::ListedBodies;
use crate::design::evaluation::StateDelta;
use crate::design::feature::FeatureOperation;
use crate::design::refs::{EntityRef, Member, RecordRef};
use crate::document::{ArenaHome, ArenaName, CadIr, Topology};
use crate::ids::{BodyId, ProductDefinitionId};
use crate::index::identities::FastBuildHasher;
use crate::native_refs;
use crate::products::RepresentationContent;
use crate::report::loss::LossNote;
use crate::schema::{ArenaRecord, EntitySchema};
use crate::source_fidelity::SourceFidelity;
use crate::topology::Coedge;
use crate::unknown::part::GivenUpPart;

mod restate;
pub(crate) mod stand_in;

use restate::{names, Restate, Schema};

/// The arena that holds a record.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Arena {
    /// The arena `field` of the home `home` (`geometry`, `model`, `design`,
    /// or `process`).
    Home {
        home: &'static str,
        field: &'static str,
    },
    /// The arena `arena` of the native namespace `codec`.
    Native { codec: String, arena: String },
}

impl Arena {
    /// The registered arena of `home` whose field is `field`.
    pub(crate) fn home(home: &str, field: &str) -> Option<Self> {
        let home = ArenaHome::parse(home)?;
        ArenaName::ALL
            .iter()
            .find(|arena| arena.home() == home && arena.key() == field)
            .map(|arena| Self::Home {
                home: home.as_str(),
                field: arena.key(),
            })
    }

    /// Whether the id of a record of this arena names that record. A scope
    /// has the id of the definition whose design it is.
    pub(crate) fn identifies(&self) -> bool {
        !matches!(
            self,
            Self::Home {
                home: "design",
                field: "scopes",
            }
        )
    }

    /// Whether this is an arena of stored states, whose records hold deltas.
    fn holds_states(&self) -> bool {
        self.is_evaluations()
            || matches!(
                self,
                Self::Home {
                    home: "process",
                    field: "states",
                }
            )
    }

    /// Whether this is the arena of the design's stored states.
    fn is_evaluations(&self) -> bool {
        matches!(
            self,
            Self::Home {
                home: "design",
                field: "evaluations",
            }
        )
    }

    /// The part kind of a record of this arena.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Home { field, .. } => field,
            Self::Native { .. } => "native",
        }
    }

    /// The classes of the records this arena holds. A native arena can hold
    /// any.
    fn classes(&self) -> Vec<ArenaClass> {
        match self {
            Self::Home { home, field } => ArenaName::ALL
                .iter()
                .filter(|arena| arena.home().as_str() == *home && arena.key() == *field)
                .map(|arena| arena.class())
                .collect(),
            Self::Native { .. } => ArenaClass::ALL.to_vec(),
        }
    }
}

impl std::fmt::Display for Arena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Home { home, field } => write!(f, "{home}.{field}"),
            Self::Native { codec, arena } => write!(f, "native.{codec}.{arena}"),
        }
    }
}

/// One record the wrapper gives up: every copy of `id` in `arena`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Seed {
    pub(crate) arena: Arena,
    pub(crate) id: String,
}

/// What removing one seed did to the document.
#[derive(Debug, Default)]
pub(crate) struct Released {
    /// The record's path in the document.
    pub(crate) path: String,
    /// The records dropped because they need the removed record, sorted.
    pub(crate) dropped: BTreeSet<String>,
    /// The records kept in a partial form or with a mark, sorted.
    pub(crate) marked: BTreeSet<String>,
    /// The records of the delta of each stored state that the delta dropped
    /// and marked, by the state's arena and id, each under the state's path.
    /// A record of a delta is the state's own: the document's record of the
    /// same id keeps its own outcome.
    pub(crate) states: BTreeMap<(Arena, String), Released>,
    /// The stored states dropped whole, each with the occurrences whose
    /// member entry names a removed definition: no delta states that an
    /// occurrence leaves a state (§5.4, §6.7).
    pub(crate) unstatable: BTreeMap<String, BTreeSet<String>>,
    /// Each record that named a removed record, with the removed ids it
    /// named: a record that names one by a reference, and a record that the
    /// removed one owns.
    pub(crate) needs: BTreeMap<String, BTreeSet<String>>,
}

/// The part a given-up seed leaves.
#[derive(Debug)]
pub(crate) struct Retained {
    /// The id of the part's `unknowns` stub.
    pub(crate) stub: String,
    /// The length of the retained text.
    pub(crate) length: usize,
}

impl Released {
    fn new(path: String) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    /// Adds what `other` released to what this one did.
    fn absorb(&mut self, other: Self) {
        self.dropped.extend(other.dropped);
        self.marked.extend(other.marked);
        self.marked.retain(|record| !self.dropped.contains(record));
        self.states.extend(other.states);
        self.states
            .retain(|(_, state), _| !self.dropped.contains(state));
        self.unstatable.extend(other.unstatable);
        for (record, named) in other.needs {
            self.needs.entry(record).or_default().extend(named);
        }
    }

    /// The `dropped=[..]; marked=[..]` tail of the loss of the given-up
    /// record `given_up`, which is dropped where it is not marked, followed
    /// by the [`Self::stated`] entries.
    pub(crate) fn tail(&self, given_up: &str) -> String {
        let dropped: BTreeSet<&str> = std::iter::once(given_up)
            .filter(|id| !self.marked.contains(*id))
            .chain(self.dropped.iter().map(String::as_str))
            .collect();
        let mut parts = vec![
            format!("dropped=[{}]", list(dropped)),
            format!("marked=[{}]", list(self.marked.iter().map(String::as_str))),
        ];
        parts.extend(self.stated());
        parts.join("; ")
    }

    /// One `delta of <state>: dropped=[..]; marked=[..]` entry for the delta
    /// of each stored state that changed, and one entry for each state
    /// dropped because its delta cannot state what leaves it.
    pub(crate) fn stated(&self) -> Vec<String> {
        let mut parts = Vec::new();
        for state in self.states.values() {
            parts.push(format!(
                "delta of {}: dropped=[{}]; marked=[{}]",
                state.path,
                list(state.dropped.iter().map(String::as_str)),
                list(state.marked.iter().map(String::as_str))
            ));
        }
        for (state, occurrences) in &self.unstatable {
            parts.push(format!(
                "state {state} dropped: its delta cannot state that [{}] leave it",
                list(occurrences.iter().map(String::as_str))
            ));
        }
        parts
    }
}

/// The ids of `ids`, separated by commas.
fn list<'a>(ids: impl IntoIterator<Item = &'a str>) -> String {
    ids.into_iter().collect::<Vec<_>>().join(", ")
}

/// One record that names an id the document no longer holds, with each path
/// at which it names one and the id it names there.
#[derive(Debug)]
pub(crate) struct Holder {
    pub(crate) arena: Arena,
    pub(crate) id: String,
    pub(crate) names: Vec<(String, String)>,
}

impl Holder {
    /// The holder `entity`, a record of `arena`, is, where it names an id
    /// that `lookup` finds, other than its own, as a value or as the key of
    /// a map. A record that has no JSON value names nothing.
    pub(crate) fn of<'k, T: Serialize>(
        arena: &Arena,
        id: &str,
        entity: &T,
        lookup: impl Fn(&str) -> Option<&'k str>,
    ) -> Option<Self> {
        let value = crate::hash::finite_json::to_json_value(entity).ok()?;
        let mut names = Vec::new();
        crate::reference_walk::visit_edges(
            &value,
            "",
            true,
            &|text| lookup(text).into_iter().collect(),
            &mut |path, target: &str| {
                names.push((path.to_owned(), target.to_owned()));
                true
            },
        );
        keys(&value, "", &lookup, &mut names);
        (!names.is_empty()).then(|| Self {
            arena: arena.clone(),
            id: id.to_owned(),
            names,
        })
    }

    /// The holder `entity`, a record of `arena`, is: for a neutral record,
    /// where a field the CADIR schema types as an id, a key of a map keyed
    /// by ids, or a `native_ref` names an id that `lookup` finds (§3.3), so
    /// that a label that equals an id names nothing; for a native record,
    /// by [`Self::of`]. A walk that reads no native record
    /// ([`NativeLinks::Unread`]) asks for no native holder. A walk that
    /// reads them ([`NativeLinks::Read`]) also names by [`Self::of`] for a
    /// record of an arena the schema does not hold.
    pub(crate) fn named<'k, T: Serialize>(
        native_links: NativeLinks,
        arena: &Arena,
        id: &str,
        entity: &T,
        lookup: impl Fn(&str) -> Option<&'k str>,
    ) -> Option<Self> {
        let Arena::Home { home, field } = arena else {
            return Self::of(arena, id, entity, lookup);
        };
        let schema = restate::Schema::cadir()?;
        if native_links == NativeLinks::Read && !schema.holds(home, field) {
            return Self::of(arena, id, entity, lookup);
        }
        let value = crate::hash::finite_json::to_json_value(entity).ok()?;
        let names = schema.references(home, field, &value, &lookup);
        (!names.is_empty()).then(|| Self {
            arena: arena.clone(),
            id: id.to_owned(),
            names,
        })
    }

    /// Whether every name lies under one of `prefixes`.
    fn names_only_under(&self, prefixes: &[&str]) -> bool {
        self.names
            .iter()
            .all(|(path, _)| prefixes.iter().any(|prefix| under(path, prefix)))
    }
}

/// Whether `path` is `prefix` or lies under it.
fn under(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Adds to `names` each key of a map below the root of `value` that
/// `lookup` finds, at the path of the map.
fn keys<'k>(
    value: &serde_json::Value,
    path: &str,
    lookup: &impl Fn(&str) -> Option<&'k str>,
    names: &mut Vec<(String, String)>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if !path.is_empty() {
                    if let Some(target) = lookup(key) {
                        names.push((path.to_owned(), target.to_owned()));
                    }
                }
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                keys(child, &child_path, lookup, names);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                keys(item, path, lookup, names);
            }
        }
        _ => {}
    }
}

/// Whether a native record names the ids its values state, for a release.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum NativeLinks {
    /// A native record names nothing (§2): the release of a decode or of a
    /// read, whose codec states what each of its native records needs
    /// (`dropped_with`).
    #[default]
    Unread,
    /// A native record, and a record of an arena the CADIR schema does not
    /// hold, names each id its values state: the drop of a write, which
    /// omits a native record that holds a reference the write does not
    /// resolve (Rule W1).
    Read,
}

/// The references of a document, from one walk of its records: the number
/// of records that hold each id, and the records that name each id.
#[derive(Debug, Default)]
pub(crate) struct References {
    pub(crate) native_links: NativeLinks,
    /// The index of each id that a record holds or that a removal names.
    ids: HashMap<String, usize, FastBuildHasher>,
    /// The number of records that hold each id, by its index.
    held: Vec<usize>,
    /// The holders that name each id, by its index, as slots of `holders`.
    named_by: Vec<Vec<usize>>,
    holders: Vec<(Arena, String)>,
    /// Whether every record is read through its JSON, so that a test can
    /// compare the typed walk with it.
    #[cfg(test)]
    json_walk: bool,
}

impl References {
    /// The references a walk that reads native records by `native_links`
    /// fills.
    pub(crate) fn new(native_links: NativeLinks) -> Self {
        Self {
            native_links,
            ..Self::default()
        }
    }

    /// The references a walk that reads native records by `native_links`
    /// fills, which reads every record through its JSON.
    #[cfg(test)]
    pub(crate) fn json_walk(native_links: NativeLinks) -> Self {
        Self {
            native_links,
            json_walk: true,
            ..Self::default()
        }
    }

    /// Empty references that a walk fills as it fills these.
    fn alike(&self) -> Self {
        Self {
            native_links: self.native_links,
            #[cfg(test)]
            json_walk: self.json_walk,
            ..Self::default()
        }
    }

    /// The index of `id`, which it is given where it has none.
    fn index(&mut self, id: &str) -> usize {
        if let Some(&index) = self.ids.get(id) {
            return index;
        }
        let index = self.held.len();
        self.ids.insert(id.to_owned(), index);
        self.held.push(0);
        self.named_by.push(Vec::new());
        index
    }

    /// The holders that name `id`, as slots of `holders`.
    fn named_by(&self, id: &str) -> &[usize] {
        self.ids
            .get(id)
            .map_or(&[], |&index| self.named_by[index].as_slice())
    }

    /// Counts one record, neutral or native, that holds `id`.
    pub(crate) fn hold(&mut self, id: &str) {
        self.hold_copies(id, 1);
    }

    /// Counts `copies` records that hold `id`.
    fn hold_copies(&mut self, id: &str, copies: usize) {
        let index = self.index(id);
        self.held[index] += copies;
    }

    /// Whether no record names an id.
    fn names_none(&self) -> bool {
        self.holders.is_empty()
    }

    /// Adds the names `entity`, a record of `arena`, holds of the ids
    /// counted so far. The caller counts every record first.
    pub(crate) fn add<T: Serialize>(&mut self, arena: &Arena, id: &str, entity: &T) {
        let ids = &self.ids;
        let Some(holder) = Holder::named(self.native_links, arena, id, entity, |text| {
            ids.get_key_value(text).map(|(key, _)| key.as_str())
        }) else {
            return;
        };
        let targets = holder
            .names
            .iter()
            .filter_map(|(_, target)| self.ids.get(target.as_str()).copied())
            .collect();
        self.push(arena, id, targets);
    }

    /// Adds the names that `records`, the records of `arena`, a neutral
    /// arena of `geometry` or `model`, hold of the ids counted so far, as
    /// [`Self::add`] adds them. The typed walk omits the name of a record's
    /// own id. The caller counts every record first.
    pub(crate) fn add_records<T: EntitySchema + ArenaRecord>(
        &mut self,
        arena: &Arena,
        records: &[T],
    ) {
        let walk = match arena {
            Arena::Home { home, field } => Walk::of(home, field),
            Arena::Native { .. } => Walk::Json,
        };
        #[cfg(test)]
        let walk = if self.json_walk { Walk::Json } else { walk };
        match walk {
            Walk::Json => {
                for entity in records {
                    self.add(arena, entity.record_identity(), entity);
                }
            }
            Walk::Typed => self.add_typed(arena, records),
            Walk::Skip => {}
        }
    }

    /// Adds the names of `records` by [`Walk::Typed`], in decode sessions of
    /// its own, so that the walk charges no budget of the decode. A record
    /// whose walk a session refuses is read through its JSON, and the
    /// records after it are walked in a new session.
    fn add_typed<T: EntitySchema + ArenaRecord>(&mut self, arena: &Arena, records: &[T]) {
        let policy = DecodePolicy::default();
        let mut rest = records;
        while !rest.is_empty() {
            let session = DecodeArena::new();
            let Ok((ctx, _)) = DecodeContext::from_root_bytes(&[], &session, &policy) else {
                for entity in rest {
                    self.add(arena, entity.record_identity(), entity);
                }
                return;
            };
            let mut walked = 0;
            for entity in rest {
                walked += 1;
                if let Some(targets) = typed_targets(&ctx, &self.ids, entity) {
                    self.push(arena, entity.record_identity(), targets);
                } else {
                    self.add(arena, entity.record_identity(), entity);
                    break;
                }
            }
            rest = &rest[walked..];
        }
    }

    /// Adds the holder `id`, a record of `arena`, where it names an id:
    /// `targets` are the indices of the ids it names.
    fn push(&mut self, arena: &Arena, id: &str, mut targets: Vec<usize>) {
        if targets.is_empty() {
            return;
        }
        targets.sort_unstable();
        targets.dedup();
        let slot = self.holders.len();
        self.holders.push((arena.clone(), id.to_owned()));
        for target in targets {
            self.named_by[target].push(slot);
        }
    }

    /// Names `id`, which no record holds, so that [`Self::add`] finds the
    /// records that name it.
    fn name(&mut self, id: &str) {
        self.index(id);
    }

    /// Whether a record holds `id`.
    fn holds(&self, id: &str) -> bool {
        self.ids.get(id).is_some_and(|&index| self.held[index] > 0)
    }

    /// Counts `copies` fewer records of `id` in `arena` and returns whether
    /// none is left.
    fn release(&mut self, arena: &Arena, id: &str, copies: usize) -> bool {
        if !arena.identifies() {
            return false;
        }
        self.ids.get(id).is_none_or(|&index| {
            let held = &mut self.held[index];
            *held = held.checked_sub(copies).unwrap_or_default();
            *held == 0
        })
    }

    /// The seeds of `candidates` that no record names other than one of
    /// `dropped` or of these seeds: a candidate that another record names
    /// is kept, and so is each candidate that a kept one names.
    fn unnamed(&self, candidates: Vec<Seed>, dropped: &[Seed]) -> Vec<Seed> {
        let dropped: BTreeSet<&str> = dropped.iter().map(|seed| seed.id.as_str()).collect();
        let left: BTreeSet<String> = candidates.iter().map(|seed| seed.id.clone()).collect();
        let mut dependents = BTreeMap::<&str, Vec<&str>>::new();
        let mut named = Vec::new();
        for id in &left {
            for &slot in self.named_by(id) {
                let holder = self.holders[slot].1.as_str();
                if dropped.contains(holder) {
                    continue;
                }
                if left.contains(holder) {
                    dependents.entry(holder).or_default().push(id);
                } else {
                    named.push(id.as_str());
                    break;
                }
            }
        }
        let mut reachable = BTreeSet::new();
        while let Some(id) = named.pop() {
            if reachable.insert(id) {
                if let Some(next) = dependents.remove(id) {
                    named.extend(next);
                }
            }
        }
        candidates
            .into_iter()
            .filter(|seed| !reachable.contains(seed.id.as_str()))
            .collect()
    }

    /// Each record that names an id of `gone`, once.
    fn naming(&self, gone: &BTreeSet<String>) -> BTreeSet<&(Arena, String)> {
        gone.iter()
            .flat_map(|id| self.named_by(id))
            .map(|slot| &self.holders[*slot])
            .collect()
    }
}

/// How [`References::add_records`] reads a record of an arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Walk {
    /// The record's JSON, by [`Holder::named`].
    Json,
    /// The record's typed references and its `native_ref` values: the
    /// names its JSON, typed by the CADIR schema, states.
    Typed,
    /// No walk: the CADIR schema holds no record of the arena, so a record
    /// of it names nothing.
    Skip,
}

impl Walk {
    /// The walk of the arena `field` of `home`.
    /// The typed walk of a topology leaves the ids local to it, which the
    /// schema types as ids, so an arena whose records can hold a topology
    /// is read through the JSON of its records.
    fn of(home: &'static str, field: &'static str) -> Self {
        static WALKS: OnceLock<HashMap<(&'static str, &'static str), Walk>> = OnceLock::new();
        WALKS
            .get_or_init(|| {
                ArenaName::ALL
                    .iter()
                    .map(|arena| {
                        let (home, field) = (arena.home().as_str(), arena.key());
                        let topology = Schema::cadir()
                            .and_then(|schema| schema.reaches(home, field, restate::TOPOLOGY));
                        let walk = match topology {
                            Some(false) => Self::Typed,
                            Some(true) => Self::Json,
                            None => Self::Skip,
                        };
                        ((home, field), walk)
                    })
                    .collect()
            })
            .get(&(home, field))
            .copied()
            .unwrap_or(Self::Json)
    }
}

/// The indices in `ids` of the ids that `entity` names by its typed
/// references and its `native_ref` values, other than its own, or `None`
/// where `ctx` refuses the walk or the serialization of `entity` fails.
fn typed_targets<T: EntitySchema>(
    ctx: &DecodeContext<'_>,
    ids: &HashMap<String, usize, FastBuildHasher>,
    entity: &T,
) -> Option<Vec<usize>> {
    let mut targets = Vec::new();
    let mut name = |target: &str| {
        if let Some(&index) = ids.get(target) {
            targets.push(index);
        }
    };
    entity
        .visit_references(ctx, &mut |target| {
            name(target);
            Ok(())
        })
        .ok()?;
    native_refs::of_record(entity, &mut |target: &str| {
        if target != entity.identity() {
            name(target);
        }
    })
    .ok()?;
    Some(targets)
}

/// Adds to the references `$references` the names the records `$records`
/// of the arena `$arena` of the home `$home` hold: by
/// [`References::add_records`] for a home whose records have typed
/// references, and by [`References::add`] otherwise.
macro_rules! add_references {
    (geometry, $references:ident, $arena:expr, $records:expr) => {
        $references.add_records($arena, $records)
    };
    (model, $references:ident, $arena:expr, $records:expr) => {
        $references.add_records($arena, $records)
    };
    ($home:ident, $references:ident, $arena:expr, $records:expr) => {
        for entity in $records {
            $references.add(
                $arena,
                $crate::schema::ArenaRecord::record_identity(entity),
                entity,
            );
        }
    };
}
pub(crate) use add_references;

/// The compact canonical JSON text of the copies of one record: the
/// record's own where there is one copy, and the array of the copies
/// otherwise. A value with no canonical JSON keeps its plain JSON text.
pub(crate) fn record_text<T: Serialize>(copies: &[T]) -> String {
    fn text<U: Serialize + ?Sized>(value: &U) -> String {
        crate::hash::finite_json::to_compact_canonical_json_string(value).unwrap_or_else(|_| {
            crate::hash::finite_json::to_json_value(value)
                .map(|value| value.to_string())
                .unwrap_or_default()
        })
    }
    match copies {
        [one] => text(one),
        copies => text(copies),
    }
}

/// Gives up each seed, in order, as a part (§3.3): states it in its stand-in
/// or removes it, and adds its `unknowns` stub to `codec`'s namespace and its
/// canonical JSON to `fidelity` as an `untyped` retained record. The
/// annotations of each record the give-ups remove go with it. `loss` states
/// the loss of each seed from what its give-up did.
///
/// # Errors
///
/// A resource refusal for the retained text or the stub, or
/// [`CodecError::Malformed`] where the stub's id is already present.
pub(crate) fn give_up(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    fidelity: &mut SourceFidelity,
    codec: &'static str,
    seeds: Vec<Seed>,
    mut loss: impl FnMut(&Seed, &Released, &Retained) -> LossNote,
) -> Result<Vec<LossNote>, CodecError> {
    let before = (!fidelity.annotations.is_empty()).then(|| Removed::before(ir));
    let mut cascade = Cascade::new(ctx, ir, NativeLinks::Unread, &BTreeSet::new())?;
    let mut losses = Vec::new();
    let mut stood_in = BTreeSet::new();
    for seed in seeds {
        let Some(text) = text(ir, &seed.arena, &seed.id) else {
            continue;
        };
        let Some(released) = unstate(ctx, ir, &mut cascade, &seed)? else {
            continue;
        };
        if released.marked.contains(&seed.id) {
            stood_in.insert(seed.id.clone());
        }
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(text.len()),
            "given-up record text",
        )?;
        let kind = seed.arena.kind();
        let retained = Retained {
            stub: GivenUpPart::record_id(codec, kind, &released.path)?
                .as_str()
                .to_owned(),
            length: text.len(),
        };
        let note = loss(&seed, &released, &retained);
        let part = GivenUpPart::of_record(
            codec,
            kind,
            &released.path,
            text.into_bytes(),
            seed.arena.classes(),
            note,
        )?;
        losses.push(part.commit(ctx, ir, fidelity)?);
    }
    if let Some(before) = before {
        fidelity
            .annotations
            .remove(&before.after(ir).and_stood_in(stood_in));
    }
    Ok(losses)
}

/// Removes each seed, in order: every copy of it, each record that needs
/// it, transitively, and each mark a record that holds it by a parent
/// pointer or as a member takes (§3.3). A seed an earlier seed's removal
/// dropped is skipped.
///
/// # Errors
///
/// A resource refusal for a rewritten `unknowns` arena or for the walk of
/// the carriers.
pub(crate) fn drop_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    seeds: Vec<Seed>,
) -> Result<Vec<(Seed, Released)>, CodecError> {
    release_records(ctx, ir, seeds, remove)
}

/// States each seed in its stand-in, and removes each seed that has none, as
/// [`drop_records`] does.
///
/// # Errors
///
/// A resource refusal for a rewritten `unknowns` arena or for the walk of
/// the carriers.
pub(crate) fn unstate_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    seeds: Vec<Seed>,
) -> Result<Vec<(Seed, Released)>, CodecError> {
    release_records(ctx, ir, seeds, unstate)
}

/// Releases one seed from the document, or reports that it releases nothing.
type Release =
    fn(&DecodeContext<'_>, &mut CadIr, &mut Cascade, &Seed) -> Result<Option<Released>, CodecError>;

/// Releases each seed, and returns the seeds that released something with what
/// they released.
fn release_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    seeds: Vec<Seed>,
    release: Release,
) -> Result<Vec<(Seed, Released)>, CodecError> {
    let mut cascade = Cascade::new(ctx, ir, NativeLinks::Read, &BTreeSet::new())?;
    let mut released_seeds = Vec::new();
    for seed in seeds {
        if let Some(released) = release(ctx, ir, &mut cascade, &seed)? {
            released_seeds.push((seed, released));
        }
    }
    Ok(released_seeds)
}

/// Removes from `ir` each seed as [`drop_records`] does, and each record of
/// `unnamed` that no record outside `seeds` and `unnamed` names, directly or
/// through records of `unnamed` it keeps; then each record that needs an id
/// of `gone`, which `ir` no longer holds, and each record that needs one of
/// those, transitively, as [`drop_records`] removes the records that need a
/// seed; then each carrier that the removals left with no user. Returns what
/// the removals released together. The seeds go first, so that a record that
/// needs a seed names the seed among its needs.
///
/// # Errors
///
/// A resource refusal for a rewritten `unknowns` arena or for the walk of
/// the carriers.
pub(crate) fn drop_records_needing(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    gone: BTreeSet<String>,
    seeds: Vec<Seed>,
    unnamed: Vec<Seed>,
) -> Result<Released, CodecError> {
    let mut cascade = Cascade::new(ctx, ir, NativeLinks::Read, &gone)?;
    let unnamed = cascade.references.unnamed(unnamed, &seeds);
    let mut released = Released::default();
    let mut removed_any = false;
    for seed in seeds.into_iter().chain(unnamed) {
        if let Some(removed) = remove(ctx, ir, &mut cascade, &seed)? {
            removed_any = true;
            released.absorb(removed);
        }
    }
    release(
        ctx,
        ir,
        &mut cascade.references,
        &cascade.lazy,
        gone,
        Vec::new(),
        &mut released,
    )?;
    if !removed_any && released.dropped.is_empty() && released.states.is_empty() {
        return Ok(released);
    }
    drop_orphans(
        ctx,
        ir,
        &mut cascade.references,
        &cascade.lazy,
        &cascade.unreached,
        &mut released,
    )?;
    release_listed(ir, &mut cascade.listed, &BTreeSet::new(), &mut released);
    Ok(released)
}

/// States `Source` each expression of the records of each seed whose tree
/// passes the bound of an expression (§2.5), the form §3.3 gives an
/// expression of which nothing is read, and returns the seeds whose records
/// it restated. The arenas are in identity order.
pub(crate) fn restate_past_the_bound(ir: &mut CadIr, seeds: &[Seed]) -> Vec<Seed> {
    let Some(schema) = Schema::cadir() else {
        return Vec::new();
    };
    let gone = BTreeSet::new();
    seeds
        .iter()
        .filter(|seed| {
            let Arena::Home { home, field } = &seed.arena else {
                return false;
            };
            let Some(restate) = Restate::new(schema, &gone, &seed.id, *home == "process") else {
                return false;
            };
            let restate = restate.past_the_bound();
            ir.rewrite_records(&seed.arena, &seed.id, &mut |record| {
                restate.record(home, field, record)
            })
        })
        .cloned()
        .collect()
}

/// The state of one batch of removals: the document's references, what
/// the batch reads once a record needs it, and the carriers no record
/// reached before the batch.
struct Cascade {
    references: References,
    lazy: Lazy,
    unreached: BTreeSet<String>,
    /// The listed bodies that the definitions that list them hold, or `None`
    /// where no representation lists a body.
    listed: Option<ListedBodies>,
}

/// What a batch of removals reads of the document once a record needs it.
#[derive(Default)]
struct Lazy {
    /// The stored states whose delta names each id, by id.
    stated: OnceCell<HashMap<String, BTreeSet<String>>>,
    /// The ids that the stored states name as their deltas stand, or `None`
    /// where a delta can have changed since they were read.
    stated_now: RefCell<Option<HashSet<String>>>,
    /// The entries of the name table whose entity or name holds each id, by
    /// id.
    names: OnceCell<HashMap<String, BTreeSet<EntityRef>>>,
    /// The ids the `unknowns` stubs of each codec link, or `None` for a
    /// codec whose stubs do not read. A removal only takes links from a
    /// stub, so each id a stub links later is among these.
    stub_links: OnceCell<Vec<(String, Option<HashSet<String>>)>>,
}

impl Lazy {
    /// Records that a record of `arena` changes or goes.
    fn touch(&self, arena: &Arena) {
        if arena.holds_states() {
            self.stated_now.replace(None);
        }
    }

    /// Removes from `ids` each id that a stored state of `ir` names.
    fn unname_stated(&self, ir: &CadIr, ids: &mut Vec<(Arena, String)>) {
        if ids.is_empty() {
            return;
        }
        let mut stated = self.stated_now.borrow_mut();
        let stated = stated.get_or_insert_with(|| {
            let mut named_ids = BTreeSet::new();
            for (_, delta) in stored(ir) {
                if let Ok(delta) = crate::hash::finite_json::to_json_value(delta) {
                    named(&delta, &mut named_ids);
                }
            }
            named_ids.into_iter().collect()
        });
        ids.retain(|(_, id)| !stated.contains(id));
    }
}

impl Cascade {
    /// The state of a batch of removals from `ir`, which it puts in
    /// identity order, walking native records by `native_links`, where
    /// `gone` holds the ids that records of `ir` name and `ir` no longer
    /// holds.
    fn new(
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        native_links: NativeLinks,
        gone: &BTreeSet<String>,
    ) -> Result<Self, CodecError> {
        ir.finalize();
        Self::filling(ctx, ir, References::new(native_links), gone)
    }

    /// The state of the release of `given_up`, records a read gave up whose
    /// ids are `lost`, from `ir`, which is in identity order, where no record
    /// of `given_up` comes with an id and no record of `ir` names an id of
    /// `lost` that `ir` does not hold, or `None` where one does. No such
    /// release drops a record (§3.3), so the references count and name only
    /// the ids of `lost`, and the batch walks no carrier. `named` states which
    /// fields of a record name an id.
    fn unnamed(
        ir: &CadIr,
        given_up: &[GivenUp],
        lost: &BTreeSet<String>,
        named: &References,
    ) -> Option<Self> {
        if given_up.iter().any(|record| !record.named.is_empty()) {
            return None;
        }
        let (gone, held): (Vec<_>, Vec<_>) = lost
            .iter()
            .map(|id| (id, ir.copies_of(id)))
            .partition(|(_, copies)| *copies == 0);
        let mut references = named.alike();
        for (id, _) in &gone {
            references.name(id);
        }
        if !gone.is_empty() {
            references = ir.names_of(references);
        }
        for (id, copies) in held {
            references.hold_copies(id, copies);
        }
        references.names_none().then(|| Self {
            references,
            lazy: Lazy::default(),
            unreached: BTreeSet::new(),
            listed: None,
        })
    }

    /// The state of a batch of removals from `ir`, which is in identity
    /// order, as [`Self::new`], whose walk of the references fills `named`.
    fn filling(
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        mut named: References,
        gone: &BTreeSet<String>,
    ) -> Result<Self, CodecError> {
        for id in gone {
            named.name(id);
        }
        Ok(Self {
            references: ir.references_from(named),
            lazy: Lazy::default(),
            unreached: unreached(ctx, ir)?,
            listed: ir.lists_bodies().then(|| ir.held_listed_bodies()),
        })
    }
}

/// States `seed` in its stand-in, or removes it as [`remove`] does where it
/// has none. Drops each carrier left with no user: a stand-in leaves one only
/// where it is a carrier that nothing names, or one that named another.
fn unstate(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    cascade: &mut Cascade,
    seed: &Seed,
) -> Result<Option<Released>, CodecError> {
    let Some((left_out, unnamed)) = state_stand_in(ir, seed) else {
        return remove(ctx, ir, cascade, seed);
    };
    let Cascade {
        references,
        lazy,
        unreached,
        ..
    } = cascade;
    lazy.touch(&seed.arena);
    references.release(&seed.arena, &seed.id, left_out);
    let mut released = Released::new(format!("{}/{}", seed.arena, seed.id));
    released.marked.insert(seed.id.clone());
    let carrier = matches!(
        seed.arena,
        Arena::Home {
            home: "geometry",
            ..
        }
    );
    let unused = || {
        references
            .naming(&BTreeSet::from([seed.id.clone()]))
            .is_empty()
    };
    if carrier && (unused() || unnamed.iter().any(|id| references.holds(id))) {
        drop_orphans(ctx, ir, references, lazy, unreached, &mut released)?;
    }
    Ok(Some(released))
}

/// States one record in the stand-in of the copies of `seed`, and returns the
/// number of copies it leaves out and each text they hold that it does not, or
/// `None` where a copy has no stand-in, or is it, or where the copies have
/// different ones.
fn state_stand_in(ir: &mut CadIr, seed: &Seed) -> Option<(usize, BTreeSet<String>)> {
    let arena = seed.arena.to_string();
    let fitted = construction_states_a_fit(ir, seed);
    let mut stated = None;
    let mut copies: usize = 0;
    let (mut before, mut after) = (BTreeSet::new(), BTreeSet::new());
    let replaced = ir.rewrite_records(&seed.arena, &seed.id, &mut |record| {
        copies += 1;
        let Some(mut form) = stand_in::stand_in(&arena, &mut |path| {
            path.split('.')
                .try_fold(&*record, |value, key| value.get(key))
                .cloned()
                .map_or(stand_in::Stated::Absent, stand_in::Stated::Value)
        }) else {
            return false;
        };
        if record.pointer("/geometry/kind") == Some(&"procedural".into()) {
            form["geometry"] = cadmpeg_core::json!({"kind": "procedural", "value": {
                "construction": record.pointer("/geometry/value/construction")
            }});
            if fitted {
                form["geometry"]["value"]["cache"] = cadmpeg_core::json!({"kind": "unknown"});
            }
        }
        if *record == form {
            return false;
        }
        named(record, &mut before);
        named(&form, &mut after);
        record.clone_from(&form);
        *stated.get_or_insert_with(|| form.clone()) == form
    });
    let left_out = copies.checked_sub(1).filter(|_| replaced)?;
    if left_out > 0 {
        ir.repeated_ids(crate::document::DifferingCopies::Keep);
    }
    Some((left_out, before.difference(&after).cloned().collect()))
}

/// Whether the construction that the carrier `seed` names states the fit of a
/// solved cache.
fn construction_states_a_fit(ir: &CadIr, seed: &Seed) -> bool {
    let geometry = &ir.geometry;
    match seed.arena {
        Arena::Home {
            home: "geometry",
            field: "surfaces",
        } => records(&geometry.surfaces, &seed.id)
            .iter()
            .filter_map(|surface| surface.geometry.procedural_construction())
            .flat_map(|id| records(&geometry.procedural_surfaces, id.as_str()))
            .any(|construction| construction.cache_fit_tolerance().is_some()),
        Arena::Home {
            home: "geometry",
            field: "curves",
        } => records(&geometry.curves, &seed.id)
            .iter()
            .filter_map(|curve| curve.geometry.procedural_construction())
            .flat_map(|id| records(&geometry.procedural_curves, id.as_str()))
            .any(|construction| construction.cache_fit_tolerance().is_some()),
        _ => false,
    }
}

/// Removes every copy of `seed` and releases it, then drops each carrier
/// that the removal leaves with no user, or returns `None` where its arena
/// holds none.
fn remove(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    cascade: &mut Cascade,
    seed: &Seed,
) -> Result<Option<Released>, CodecError> {
    let Cascade {
        references,
        lazy,
        unreached,
        listed,
    } = cascade;
    let parents = parents(ir, &seed.arena, &seed.id);
    let owned = owned(ir, &seed.arena, &seed.id);
    close_rings(ir, &seed.arena, &BTreeSet::from([seed.id.clone()]));
    let copies = take(ir, &seed.arena, &seed.id);
    if copies == 0 {
        return Ok(None);
    }
    lazy.touch(&seed.arena);
    let mut released = Released::new(format!("{}/{}", seed.arena, seed.id));
    for (_, record) in &owned {
        released
            .needs
            .entry(record.clone())
            .or_default()
            .insert(seed.id.clone());
    }
    mark_parents(ir, &parents, &mut released.marked);
    let gone = references.release(&seed.arena, &seed.id, copies);
    release(
        ctx,
        ir,
        references,
        lazy,
        gone.then(|| seed.id.clone()).into_iter().collect(),
        owned,
        &mut released,
    )?;
    let geometric = matches!(
        seed.arena,
        Arena::Home {
            home: "geometry" | "model",
            ..
        }
    );
    if geometric || !released.dropped.is_empty() || !released.states.is_empty() {
        drop_orphans(ctx, ir, references, lazy, unreached, &mut released)?;
    }
    if seed.arena.is_evaluations() || !released.dropped.is_empty() || !released.states.is_empty() {
        release_listed(ir, listed, &BTreeSet::new(), &mut released);
    }
    Ok(Some(released))
}

/// Takes `content` from each representation that lists a body which its
/// definition held by `listed`, or which a given-up stored state named, and
/// holds no longer (§8.1), marks the definition, and records it in `released`.
/// A listed id that the document does not hold for another reason stays.
fn release_listed(
    ir: &mut CadIr,
    listed: &mut Option<ListedBodies>,
    named: &BTreeSet<String>,
    released: &mut Released,
) {
    let Some(held) = listed else {
        return;
    };
    let now = ir.held_listed_bodies();
    for definition in &mut ir.model.product_definitions {
        let id = &definition.id;
        let mut lost = false;
        for representation in definition.representations.iter_mut().flatten() {
            let Some(RepresentationContent::Listed(content)) = &representation.content else {
                continue;
            };
            let gone = content.bodies.iter().any(|body| {
                let entry = (id.clone(), body.clone());
                !now.contains(&entry) && (held.contains(&entry) || named.contains(body.as_str()))
            });
            if gone {
                representation.content = None;
                lost = true;
            }
        }
        if lost {
            definition.unstated = Some(crate::topology::Unstated::Members);
            released.marked.insert(definition.id.as_str().to_owned());
        }
    }
    *held = now;
}

/// A record a read gave up before it reached the document.
pub(crate) struct GivenUp {
    /// Its id.
    pub(crate) id: String,
    /// Each text it held.
    pub(crate) named: BTreeSet<String>,
    /// Whether it was a stored state of the design, which holds bodies.
    pub(crate) state: bool,
}

impl GivenUp {
    /// The given-up record `id`, of whose text nothing is known.
    pub(crate) const fn unnamed(id: String) -> Self {
        Self {
            id,
            named: BTreeSet::new(),
            state: false,
        }
    }
}

/// Releases each id of `ids`, records a read gave up before they reached
/// `ir`, as [`remove`] releases a removed seed: drops each record that needs
/// one, transitively, marks each record that holds one, and drops each
/// carrier left with no user (§3.3). An id a record of `ir` holds names that
/// record, so nothing needs the given-up one, and it releases nothing. Each
/// record comes with the ids it named: a carrier, edge, or
/// vertex among them goes where nothing else reaches it, and only where one
/// does, or the release drops a record, is `ir` walked for them again.
/// Where no record comes with an id and no record of `ir` names a given-up
/// id that `ir` does not hold, no release drops a record, and the walk counts
/// and names only the given-up ids. `references`, empty, states which fields
/// of a record name an id.
///
/// Each release goes into `released` as it runs, so `released` holds what
/// left `ir` also when a release stops on an error.
///
/// # Errors
///
/// A refusal of a rewritten `unknowns` arena, or a resource refusal for the
/// walk of the carriers.
pub(crate) fn release_lost(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    given_up: &[GivenUp],
    references: References,
    released: &mut Vec<(String, Released)>,
) -> Result<(), CodecError> {
    let lost: BTreeSet<String> = given_up.iter().map(|record| record.id.clone()).collect();
    close_open_rings(ir, &lost);
    ir.finalize();
    let mut cascade = match Cascade::unnamed(ir, given_up, &lost, &references) {
        Some(cascade) => cascade,
        None => Cascade::filling(ctx, ir, references, &lost)?,
    };
    let Cascade {
        references,
        lazy,
        unreached,
        listed,
    } = &mut cascade;
    for GivenUp { id, named, state } in given_up {
        let held = references.holds(id);
        let gone = std::iter::once(id.clone()).filter(|_| !held).collect();
        let carriers = named.iter().filter(|id| unreached.remove(*id)).count();
        let mut release_of = Released::new(id.clone());
        let outcome = release(ctx, ir, references, lazy, gone, Vec::new(), &mut release_of)
            .and_then(|_| {
                if release_of.dropped.is_empty() && release_of.states.is_empty() && carriers == 0 {
                    return Ok(());
                }
                drop_orphans(ctx, ir, references, lazy, unreached, &mut release_of)
            });
        if *state {
            release_listed(ir, listed, named, &mut release_of);
        } else if !release_of.dropped.is_empty() || !release_of.states.is_empty() {
            release_listed(ir, listed, &BTreeSet::new(), &mut release_of);
        }
        if !held {
            release_of.dropped.insert(id.clone());
        }
        released.push((id.clone(), release_of));
        outcome?;
    }
    Ok(())
}

/// Drops each carrier, edge, and vertex that the releases so far left with
/// no user, until none is left, recording each in `released`.
fn drop_orphans(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    references: &mut References,
    lazy: &Lazy,
    unreached: &BTreeSet<String>,
    released: &mut Released,
) -> Result<(), CodecError> {
    loop {
        let mut orphans = orphans(ctx, ir, unreached)?;
        lazy.unname_stated(ir, &mut orphans);
        if orphans.is_empty() {
            return Ok(());
        }
        release(
            ctx,
            ir,
            references,
            lazy,
            BTreeSet::new(),
            orphans,
            released,
        )?;
    }
}

/// Each carrier, edge, and vertex that [`unreached`] finds, other than those
/// of `before`.
fn orphans(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    before: &BTreeSet<String>,
) -> Result<Vec<(Arena, String)>, CodecError> {
    let mut orphans = unreached(ctx, ir)?;
    orphans.retain(|id| !before.contains(id));
    let geometry = &ir.geometry;
    Ok(orphans
        .into_iter()
        .filter_map(|id| {
            let field = if !records(&geometry.surfaces, &id).is_empty() {
                "surfaces"
            } else if !records(&geometry.curves, &id).is_empty() {
                "curves"
            } else if !records(&geometry.pcurves, &id).is_empty() {
                "pcurves"
            } else if !records(&geometry.points, &id).is_empty() {
                "points"
            } else if !records(&geometry.edges, &id).is_empty() {
                "edges"
            } else if !records(&geometry.vertices, &id).is_empty() {
                "vertices"
            } else {
                return None;
            };
            Some((
                Arena::Home {
                    home: "geometry",
                    field,
                },
                id,
            ))
        })
        .collect())
}

/// Each surface, curve, pcurve, and point of `ir` that no record reaches
/// (part 10, carrier reachability), each edge that no coedge and no shell
/// holds, and each vertex that no edge, loop, or shell holds. A fragment
/// states none, since what it holds may be reached from outside it.
fn unreached(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<BTreeSet<String>, CodecError> {
    let mut unreached = crate::validate::carriers_parameterization::unreached_carriers(ctx, ir)?;
    if ir.fragment {
        return Ok(unreached);
    }
    let geometry = &ir.geometry;
    let mut edges: BTreeSet<&str> = geometry.edges.iter().map(|edge| edge.id.as_str()).collect();
    let mut vertices: BTreeSet<&str> = geometry
        .vertices
        .iter()
        .map(|vertex| vertex.id.as_str())
        .collect();
    for coedge in &geometry.coedges {
        edges.remove(coedge.edge.as_str());
    }
    for shell in &geometry.shells {
        for edge in shell.wire_edges() {
            edges.remove(edge.as_str());
        }
        for vertex in shell.free_vertices() {
            vertices.remove(vertex.as_str());
        }
    }
    for edge in &geometry.edges {
        if let Some(ends) = &edge.ends {
            vertices.remove(ends.start.as_str());
            vertices.remove(ends.end.as_str());
        }
    }
    for held in &geometry.loops {
        for vertex in held.vertices() {
            vertices.remove(vertex.as_str());
        }
    }
    unreached.extend(edges.into_iter().chain(vertices).map(str::to_owned));
    Ok(unreached)
}

/// Closes the radial rings past the records of `ids`, where `arena` holds
/// the coedges.
fn close_rings(ir: &mut CadIr, arena: &Arena, ids: &BTreeSet<String>) {
    let Arena::Home {
        home: "geometry",
        field: "coedges",
    } = arena
    else {
        return;
    };
    let removed: Vec<_> = ids
        .iter()
        .flat_map(|id| records(&ir.geometry.coedges, id))
        .map(|coedge| (coedge.id.clone(), coedge.radial_next.clone()))
        .collect();
    crate::topology::radial_rings::close(
        &mut ir.geometry.coedges,
        removed.iter().map(|(id, next)| (id.as_str(), next)),
    );
}

/// Closes the radial ring of each edge past its coedges of `lost`, which `ir`
/// does not hold. The coedges left form runs, each ending at a name no coedge
/// holds: one run closes on itself, and two close on each other, the one cyclic
/// order of either. The order of more was not read, so they stay open.
fn close_open_rings(ir: &mut CadIr, lost: &BTreeSet<String>) {
    let coedges = &ir.geometry.coedges;
    let next: BTreeMap<&str, &str> = coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), coedge.radial_next.as_str()))
        .collect();
    let mut tails: BTreeMap<&str, Vec<&Coedge>> = BTreeMap::new();
    for coedge in coedges {
        if !next.contains_key(coedge.radial_next.as_str()) {
            tails.entry(coedge.edge.as_str()).or_default().push(coedge);
        }
    }
    tails.retain(|_, tails| {
        tails
            .iter()
            .all(|tail| lost.contains(tail.radial_next.as_str()))
    });
    if tails.is_empty() {
        return;
    }
    let previous: BTreeMap<&str, &Coedge> = coedges
        .iter()
        .map(|coedge| (coedge.radial_next.as_str(), coedge))
        .collect();
    let head = |tail: &Coedge| {
        let mut head = &tail.id;
        for _ in 0..coedges.len() {
            match previous.get(head.as_str()) {
                Some(coedge) => head = &coedge.id,
                None => break,
            }
        }
        head.clone()
    };
    let mut closed = BTreeMap::new();
    for tails in tails.values() {
        match tails[..] {
            [tail] => {
                closed.insert(tail.id.as_str().to_owned(), head(tail));
            }
            [first, second] => {
                closed.insert(first.id.as_str().to_owned(), head(second));
                closed.insert(second.id.as_str().to_owned(), head(first));
            }
            _ => {}
        }
    }
    for coedge in &mut ir.geometry.coedges {
        if let Some(next) = closed.remove(coedge.id.as_str()) {
            coedge.radial_next = next;
        }
    }
}

/// The canonical JSON text of the copies of `id` in `arena`, or `None`
/// where the arena holds none.
fn text(ir: &CadIr, arena: &Arena, id: &str) -> Option<String> {
    match arena {
        Arena::Home { home, field } => ir.record_text(home, field, id),
        Arena::Native { codec, arena } => ir.native.record_text(codec, arena, id),
    }
}

/// Removes every copy of `id` from `arena`, returning the number removed.
fn take(ir: &mut CadIr, arena: &Arena, id: &str) -> usize {
    match arena {
        Arena::Home { home, field } => ir.remove_records(home, field, id),
        Arena::Native { codec, arena } => ir.native.remove_records(codec, arena, id),
    }
}

/// The records of `id` in `records`, which are in identity order.
pub(crate) fn records<'a, T: ArenaRecord>(records: &'a [T], id: &str) -> &'a [T] {
    let start = records.partition_point(|record| record.record_identity() < id);
    let length = records[start..]
        .iter()
        .take_while(|record| record.record_identity() == id)
        .count();
    &records[start..start + length]
}

/// The records of `id` in `records`, which are in identity order, to change.
pub(crate) fn records_mut<'a, T: ArenaRecord>(records: &'a mut [T], id: &str) -> &'a mut [T] {
    let start = records.partition_point(|record| record.record_identity() < id);
    let length = records[start..]
        .iter()
        .take_while(|record| record.record_identity() == id)
        .count();
    &mut records[start..start + length]
}

/// The parents a copy of `id` in `arena` names by its parent pointer: a
/// face's shell and a region's body.
fn parents(ir: &CadIr, arena: &Arena, id: &str) -> Vec<String> {
    let Arena::Home {
        home: "geometry",
        field,
    } = arena
    else {
        return Vec::new();
    };
    match *field {
        "faces" => records(&ir.geometry.faces, id)
            .iter()
            .map(|face| face.shell.as_str().to_owned())
            .collect(),
        "regions" => records(&ir.geometry.regions, id)
            .iter()
            .map(|region| region.body.as_str().to_owned())
            .collect(),
        _ => Vec::new(),
    }
}

/// The records that the copies of `id` in `arena` own, which the document
/// states none of without their owner: the procedural construction of a
/// curve or a surface.
fn owned(ir: &CadIr, arena: &Arena, id: &str) -> Vec<(Arena, String)> {
    let Arena::Home { home, field } = arena else {
        return Vec::new();
    };
    let owned: Vec<(&str, &str, String)> = match (*home, *field) {
        ("geometry", "curves") => records(&ir.geometry.curves, id)
            .iter()
            .filter_map(|curve| curve.geometry.procedural_construction())
            .map(|construction| {
                (
                    "geometry",
                    "procedural_curves",
                    construction.as_str().to_owned(),
                )
            })
            .collect(),
        ("geometry", "surfaces") => records(&ir.geometry.surfaces, id)
            .iter()
            .filter_map(|surface| surface.geometry.procedural_construction())
            .map(|construction| {
                (
                    "geometry",
                    "procedural_surfaces",
                    construction.as_str().to_owned(),
                )
            })
            .collect(),
        _ => Vec::new(),
    };
    owned
        .into_iter()
        .filter_map(|(home, field, id)| Some((Arena::home(home, field)?, id)))
        .collect()
}

/// Marks each shell and body of `parents` the document holds: it no longer
/// states each of its children (§5.6, Unstated children).
pub(crate) fn mark_parents(ir: &mut CadIr, parents: &[String], marked: &mut BTreeSet<String>) {
    for parent in parents {
        for shell in records_mut(&mut ir.geometry.shells, parent) {
            shell.unstated = Some(crate::topology::Unstated::Members);
            marked.insert(parent.clone());
        }
        for body in records_mut(&mut ir.geometry.bodies, parent) {
            body.unstated = Some(crate::topology::Unstated::Members);
            marked.insert(parent.clone());
        }
    }
}

/// Drops, transitively, each record that needs `gone`, ids no record of
/// `ir` holds, with `carried` and each construction a dropped carrier owns,
/// and marks each record that holds it in a form that keeps the rest,
/// recording both in `released`. A stored state loses only what of its
/// delta needs an id of `gone` that the delta does not hold itself. Then
/// removes every id it dropped from the collections keyed by id and from
/// the stubs' links, which no record needs, and returns every id that no
/// record holds after.
fn release(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    references: &mut References,
    lazy: &Lazy,
    mut gone: BTreeSet<String>,
    mut carried: Vec<(Arena, String)>,
    released: &mut Released,
) -> Result<BTreeSet<String>, CodecError> {
    if gone.is_empty() && carried.is_empty() {
        return Ok(gone);
    }
    let mut all_gone = gone.clone();
    loop {
        if gone.is_empty() && carried.is_empty() {
            break;
        }
        let mut drops: BTreeMap<Arena, BTreeSet<String>> = BTreeMap::new();
        for (arena, id) in carried.drain(..) {
            drops.entry(arena).or_default().insert(id);
        }
        for (arena, id) in references.naming(&gone) {
            lazy.touch(arena);
            let held = stated_ids(ir, arena, id);
            let unheld: BTreeSet<String>;
            let here = if held.is_empty() {
                &gone
            } else {
                unheld = gone.difference(&held).cloned().collect();
                &unheld
            };
            let Some(mut holder) = ir.holder(references.native_links, arena, id, here) else {
                continue;
            };
            released
                .needs
                .entry(holder.id.clone())
                .or_default()
                .extend(holder.names.iter().map(|(_, target)| target.clone()));
            if holder
                .names
                .iter()
                .any(|(path, _)| under(path, STATE_DELTA))
            {
                let unstatable = unstatable_members(ir, &holder, here);
                if !unstatable.is_empty() {
                    released.unstatable.insert(holder.id.clone(), unstatable);
                    drops.entry(holder.arena).or_default().insert(holder.id);
                    continue;
                }
                let changed = release_states(ctx, ir, references, lazy, &holder, here, released)?;
                holder.names.retain(|(path, _)| !under(path, STATE_DELTA));
                if holder.names.is_empty() {
                    if changed {
                        released.marked.insert(holder.id);
                    }
                    continue;
                }
            }
            let kept = clear_native_refs(ir, &mut holder)
                || keep_topology(ir, &holder)
                || keep_pmi(ir, &holder)
                || keep_drawing(ir, &holder)
                || restate(ir, &holder, here)
                || keep_feature(ir, &holder, here);
            if kept {
                released.marked.insert(holder.id);
            } else {
                drops.entry(holder.arena).or_default().insert(holder.id);
            }
        }
        let mut next = BTreeSet::new();
        for (arena, ids) in drops {
            lazy.touch(&arena);
            let parents: Vec<String> = ids.iter().flat_map(|id| parents(ir, &arena, id)).collect();
            close_rings(ir, &arena, &ids);
            for id in &ids {
                for (owned_arena, record) in owned(ir, &arena, id) {
                    released
                        .needs
                        .entry(record.clone())
                        .or_default()
                        .insert(id.clone());
                    carried.push((owned_arena, record));
                }
            }
            for (id, copies) in ir.remove_ids(&arena, &ids) {
                if references.release(&arena, &id, copies) {
                    next.insert(id.clone());
                }
                released.dropped.insert(id);
            }
            mark_parents(ir, &parents, &mut released.marked);
        }
        all_gone.extend(next.iter().cloned());
        gone = next;
    }
    release_names(ir, lazy, &all_gone);
    release_stub_links(ctx, ir, lazy, &all_gone)?;
    released
        .marked
        .retain(|record| !released.dropped.contains(record));
    released
        .states
        .retain(|(_, state), _| !released.dropped.contains(state));
    Ok(all_gone)
}

/// The occurrences whose member entry, in the delta of a copy of `holder`,
/// names an id of `gone` while the occurrence stays. A state holds no
/// occurrence without its owner (§8.1), and no delta states that an
/// occurrence leaves a state (§5.4, §6.7), so such a state has no form.
fn unstatable_members(ir: &CadIr, holder: &Holder, gone: &BTreeSet<String>) -> BTreeSet<String> {
    deltas(ir, &holder.arena, &holder.id)
        .into_iter()
        .flat_map(|delta| &delta.members)
        .filter(|(occurrence, owner)| {
            !gone.contains(occurrence.as_str())
                && owner
                    .as_ref()
                    .is_some_and(|owner| gone.contains(owner.as_str()))
        })
        .map(|(occurrence, _)| occurrence.as_str().to_owned())
        .collect()
}

/// The path in a stored state of its delta.
const STATE_DELTA: &str = "content.delta";

/// The deltas of the copies of `id` in `arena`, where it is an arena of
/// stored states.
fn deltas<'a>(ir: &'a CadIr, arena: &Arena, id: &str) -> Vec<&'a StateDelta> {
    match arena {
        Arena::Home {
            home: "design",
            field: "evaluations",
        } => records(&ir.design.evaluations, id)
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref())
            .map(|content| &content.delta)
            .collect(),
        Arena::Home {
            home: "process",
            field: "states",
        } => records(&ir.process.states, id)
            .iter()
            .filter_map(|state| state.content.as_ref())
            .map(|content| &content.delta)
            .collect(),
        _ => Vec::new(),
    }
}

/// The deltas of the copies of `id` in `arena`, to change.
fn deltas_mut<'a>(ir: &'a mut CadIr, arena: &Arena, id: &str) -> Vec<&'a mut StateDelta> {
    match arena {
        Arena::Home {
            home: "design",
            field: "evaluations",
        } => records_mut(&mut ir.design.evaluations, id)
            .iter_mut()
            .filter_map(|evaluation| evaluation.content.as_mut())
            .map(|content| &mut content.delta)
            .collect(),
        Arena::Home {
            home: "process",
            field: "states",
        } => records_mut(&mut ir.process.states, id)
            .iter_mut()
            .filter_map(|state| state.content.as_mut())
            .map(|content| &mut content.delta)
            .collect(),
        _ => Vec::new(),
    }
}

/// The ids of the records the deltas of the copies of `id` in `arena`
/// hold: a reference in a delta names its own record of the id (§5.4).
fn stated_ids(ir: &CadIr, arena: &Arena, id: &str) -> BTreeSet<String> {
    deltas(ir, arena, id)
        .into_iter()
        .flat_map(|delta| delta.records.identities())
        .map(str::to_owned)
        .collect()
}

/// Releases `here` in the delta of each copy of `holder`, a stored state,
/// records what each delta dropped and marked under the state's path in
/// `released`, and returns whether a delta changed.
fn release_states(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    references: &References,
    lazy: &Lazy,
    holder: &Holder,
    here: &BTreeSet<String>,
    released: &mut Released,
) -> Result<bool, CodecError> {
    let naming = lazy.stated.get_or_init(|| states_naming(ir));
    let elsewhere = |id: &str| {
        naming
            .get(id)
            .is_some_and(|states| states.iter().any(|state| *state != holder.id))
    };
    let key = (holder.arena.clone(), holder.id.clone());
    let mut state = released
        .states
        .remove(&key)
        .unwrap_or_else(|| Released::new(format!("{}/{}", holder.arena, holder.id)));
    let plans: Vec<Withdrawn> = deltas(ir, &holder.arena, &holder.id)
        .into_iter()
        .map(|delta| withdrawn(ir, &holder.id, delta, here))
        .collect::<Result<_, _>>()?;
    let mut changed = false;
    for (delta, plan) in deltas_mut(ir, &holder.arena, &holder.id)
        .into_iter()
        .zip(&plans)
    {
        changed |= release_delta(ctx, references, lazy, &elsewhere, delta, plan, &mut state)?;
    }
    if !state.dropped.is_empty() || !state.marked.is_empty() {
        released.states.insert(key, state);
    }
    Ok(changed)
}

/// Drops from the delta of each copy of the stored state `holder` each of
/// its records of `ids` and each record of the delta that needs one, as §3.3
/// drops a record, and returns what the deltas dropped and marked, under the
/// state's path, or `None` where no delta changed.
///
/// # Errors
///
/// A resource refusal for the walk of the carriers.
pub(crate) fn drop_state_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    holder: &Seed,
    ids: BTreeSet<String>,
) -> Result<Option<Released>, CodecError> {
    let Cascade {
        references, lazy, ..
    } = Cascade::new(ctx, ir, NativeLinks::Read, &BTreeSet::new())?;
    let naming = lazy.stated.get_or_init(|| states_naming(ir));
    let elsewhere = |id: &str| {
        naming
            .get(id)
            .is_some_and(|states| states.iter().any(|state| *state != holder.id))
    };
    let plan = Withdrawn {
        gone: BTreeSet::new(),
        ids,
        removed: Vec::new(),
        names: Vec::new(),
        owners: Vec::new(),
    };
    let mut state = Released::new(format!("{}/{}", holder.arena, holder.id));
    let mut changed = false;
    for delta in deltas_mut(ir, &holder.arena, &holder.id) {
        changed |= release_delta(
            ctx,
            &references,
            &lazy,
            &elsewhere,
            delta,
            &plan,
            &mut state,
        )?;
    }
    Ok(changed.then_some(state))
}

/// What a stored state withdraws because an owner entry of its delta names
/// a gone definition: the state holds no body without its owner (§8.1).
struct Withdrawn {
    /// The gone ids with the withdrawn ids.
    gone: BTreeSet<String>,
    /// The withdrawn ids: the bodies and the records only they reach.
    ids: BTreeSet<String>,
    /// The withdrawn records that the document geometry or another stored
    /// state holds, which the delta lists as removed.
    removed: Vec<RecordRef>,
    /// The name entries of withdrawn entities that a base can hold.
    names: Vec<EntityRef>,
    /// The owner entries of withdrawn bodies that a base can hold.
    owners: Vec<BodyId>,
}

/// Resolve replacements by reference and clone only the final records for
/// the reach walk. As in upsert, only the last duplicate base slot changes.
fn withdrawal_arena<'a, T: ArenaRecord + Clone>(
    base: &'a [T],
    updates: impl Iterator<Item = &'a T>,
) -> Vec<T> {
    let mut updates = updates.peekable();
    if updates.peek().is_none() {
        return base.to_vec();
    }
    let mut slots: Vec<_> = base.iter().collect();
    let mut at: BTreeMap<_, _> = base
        .iter()
        .enumerate()
        .map(|(i, record)| (record.record_identity(), i))
        .collect();
    for record in updates {
        let index = *at.entry(record.record_identity()).or_insert(slots.len());
        if index == slots.len() {
            slots.push(record);
        } else {
            slots[index] = record;
        }
    }
    slots.into_iter().cloned().collect()
}

/// The plan of what `delta`, of the stored state `holder`, withdraws. A
/// body whose owner entry names an id of `gone` is withdrawn with the
/// records it reaches that no other body reaches (§5.6), in the document
/// geometry and the records of every stored state, as `remove_member`
/// removes an extent (§8.1). A base entry is cleared where the document's
/// name table or another stored state holds an entry of its key.
fn withdrawn(
    ir: &CadIr,
    holder: &str,
    delta: &StateDelta,
    gone: &BTreeSet<String>,
) -> Result<Withdrawn, CodecError> {
    use crate::design::edit::states::{ids, reached, record_refs, select};

    let named = |owner: Option<&ProductDefinitionId>| {
        owner.is_some_and(|owner| gone.contains(owner.as_str()))
    };
    let bodies: BTreeSet<String> = delta
        .owners
        .iter()
        .filter(|(_, owner)| named(owner.as_ref()))
        .map(|(body, _)| body.as_str().to_owned())
        .collect();
    let mut plan = Withdrawn {
        gone: gone.clone(),
        ids: BTreeSet::new(),
        removed: Vec::new(),
        names: Vec::new(),
        owners: Vec::new(),
    };
    if bodies.is_empty() {
        return Ok(plan);
    }
    let others: Vec<&StateDelta> = stored(ir)
        .filter(|(state, _)| *state != holder)
        .map(|(_, delta)| delta)
        .collect();
    let mut outside = ids(&ir.geometry);
    for other in &others {
        outside.extend(ids(&other.records));
    }
    macro_rules! overlay {
        ($($field:ident),*) => {
            Topology {
                $($field: withdrawal_arena(
                    &ir.geometry.$field,
                    others.iter().copied().chain(std::iter::once(delta))
                        .flat_map(|state| &state.records.$field),
                ),)*
            }
        };
    }
    let every = overlay!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
    let (leaving, staying): (Vec<BodyId>, Vec<BodyId>) = every
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .partition(|body| bodies.contains(body.as_str()));
    let malformed =
        |error: crate::design::edit::EditError| CodecError::Malformed(error.to_string());
    let kept = reached(&every, &staying).map_err(malformed)?;
    let leaving: BTreeSet<String> = reached(&every, &leaving)
        .map_err(malformed)?
        .into_iter()
        .filter(|id| !kept.contains(id))
        .collect();
    let held: BTreeSet<String> = leaving.intersection(&outside).cloned().collect();
    plan.removed = record_refs(&select(&every, &held));
    for record in record_refs(&select(&every, &leaving)) {
        let entity = match record {
            RecordRef::Body(id) => EntityRef::Body(id),
            RecordRef::Face(id) => EntityRef::Face(id),
            RecordRef::Edge(id) => EntityRef::Edge(id),
            RecordRef::Vertex(id) => EntityRef::Vertex(id),
            RecordRef::Surface(id) => EntityRef::Surface(id),
            RecordRef::Curve(id) => EntityRef::Curve(id),
            RecordRef::Subd(id) => EntityRef::Subd(id),
            _ => continue,
        };
        if ir.design.names.entries().contains_key(&entity)
            || others.iter().any(|delta| delta.names.contains_key(&entity))
        {
            plan.names.push(entity);
        }
    }
    plan.owners = delta
        .owners
        .keys()
        .filter(|body| bodies.contains(body.as_str()))
        .filter(|body| others.iter().any(|delta| delta.owners.contains_key(*body)))
        .cloned()
        .collect();
    plan.ids = bodies;
    plan.ids.extend(leaving);
    plan.gone.extend(plan.ids.iter().cloned());
    Ok(plan)
}

/// Whether the JSON of `value` names an id of `gone`.
fn mentions<T: Serialize + ?Sized>(value: &T, gone: &BTreeSet<String>) -> bool {
    crate::hash::finite_json::to_json_value(value).is_ok_and(|value| names(&value, gone))
}

/// The stored states of `ir` whose delta names each id, as a value or as a
/// key, by id.
fn states_naming(ir: &CadIr) -> HashMap<String, BTreeSet<String>> {
    let mut naming: HashMap<String, BTreeSet<String>> = HashMap::new();
    for (state, delta) in stored(ir) {
        let Ok(delta) = crate::hash::finite_json::to_json_value(delta) else {
            continue;
        };
        let mut ids = BTreeSet::new();
        named(&delta, &mut ids);
        for id in ids {
            naming.entry(id).or_default().insert(state.to_owned());
        }
    }
    naming
}

/// Removes each id of `gone`, which no record of the document holds, from
/// the collections keyed by their members' own ids: the current name table
/// (§3.3). An entry of the name table whose name names an id of `gone` keeps
/// its native name alone, and is released with its key where it has none
/// (§5.7).
fn release_names(ir: &mut CadIr, lazy: &Lazy, gone: &BTreeSet<String>) {
    let naming = lazy.names.get_or_init(|| names_naming(ir));
    let entities: BTreeSet<&EntityRef> = gone
        .iter()
        .filter_map(|id| naming.get(id))
        .flatten()
        .collect();
    let entries = ir.design.names.entries_mut();
    for entity in entities {
        if gone.contains(entity.id()) {
            entries.remove(entity);
            continue;
        }
        let Some(entry) = entries.get_mut(entity) else {
            continue;
        };
        let lost = entry.name.as_ref().is_some_and(|name| {
            crate::hash::finite_json::to_json_value(name).is_ok_and(|name| names(&name, gone))
        });
        if !lost {
            continue;
        }
        if entry.native.is_some() {
            entry.name = None;
        } else {
            entries.remove(entity);
        }
    }
}

/// The entries of the name table of `ir` by each id that their entity or
/// their name holds.
fn names_naming(ir: &CadIr) -> HashMap<String, BTreeSet<EntityRef>> {
    let mut naming: HashMap<String, BTreeSet<EntityRef>> = HashMap::new();
    for (entity, entry) in ir.design.names.entries() {
        let mut ids = BTreeSet::from([entity.id().to_owned()]);
        if let Some(Ok(name)) = entry
            .name
            .as_ref()
            .map(crate::hash::finite_json::to_json_value)
        {
            named(&name, &mut ids);
        }
        for id in ids {
            naming.entry(id).or_default().insert(entity.clone());
        }
    }
    naming
}

/// The id and delta of each stored state of `ir`: each evaluation and process
/// state with content.
pub(crate) fn stored(ir: &CadIr) -> impl Iterator<Item = (&str, &StateDelta)> {
    let evaluations = ir.design.evaluations.iter().filter_map(|evaluation| {
        let content = evaluation.content.as_ref()?;
        Some((evaluation.id.as_str(), &content.delta))
    });
    let states = ir.process.states.iter().filter_map(|state| {
        let content = state.content.as_ref()?;
        Some((state.id.as_str(), &content.delta))
    });
    evaluations.chain(states)
}

/// Adds to `ids` each text `value` holds, as a value or as a key.
pub(crate) fn named(value: &serde_json::Value, ids: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            ids.insert(text.clone());
        }
        serde_json::Value::Array(items) => {
            for item in items {
                named(item, ids);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                ids.insert(key.clone());
                named(item, ids);
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

/// Drops, transitively, each record of `delta` that needs a gone or
/// withdrawn id of `plan`, as [`release`] drops a record of the document,
/// and marks each that holds one in a form that keeps the rest, recording
/// both in `state`. Each record of the delta that `plan` withdraws is dropped with
/// them. A record the delta drops is gone for it where no record of the
/// document, as `references` counts them, holds its id. Then drops each
/// carrier of the delta that the drops leave with no user, other than one
/// the document holds or another stored state names (`elsewhere`). Then
/// removes each removal, name, owner, member, instance body, and pose of
/// the delta that names a gone or withdrawn id: each is an entry of a
/// collection keyed by its members' own ids (§3.3). An entry of the name
/// table whose name names one keeps its native name alone (§5.7). Then
/// lists the records `plan` withdraws as removed and clears the base
/// entries it names (§5.4). Returns whether the delta changed.
fn release_delta(
    ctx: &DecodeContext<'_>,
    references: &References,
    lazy: &Lazy,
    elsewhere: &dyn Fn(&str) -> bool,
    delta: &mut StateDelta,
    plan: &Withdrawn,
    state: &mut Released,
) -> Result<bool, CodecError> {
    let mut stated = CadIr::empty();
    stated.geometry = std::mem::take(&mut delta.records);
    stated.geometry.finalize();
    let before = unreached(ctx, &stated)?;
    let mut assigned = Vec::new();
    macro_rules! assign {
        ($($field:ident),* $(,)?) => {$(
            for id in &plan.ids {
                if !records(&stated.geometry.$field, id).is_empty() {
                    assigned.push((Arena::Home { home: "geometry", field: stringify!($field) }, id.clone()));
                }
            }
        )*};
    }
    assign!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves,
    );
    let mut local = references.alike();
    for id in &plan.gone {
        local.name(id);
    }
    for id in stated.geometry.identities() {
        if references.holds(id) {
            local.hold(id);
        }
    }
    let mut local = stated.references_from(local);
    let mut inner = Released::new(String::new());
    let mut all_gone = release(
        ctx,
        &mut stated,
        &mut local,
        lazy,
        plan.gone.clone(),
        assigned.clone(),
        &mut inner,
    )?;
    loop {
        let mut orphans = orphans(ctx, &stated, &before)?;
        orphans.retain(|(_, id)| !references.holds(id) && !elsewhere(id));
        if orphans.is_empty() {
            break;
        }
        all_gone.extend(release(
            ctx,
            &mut stated,
            &mut local,
            lazy,
            BTreeSet::new(),
            orphans,
            &mut inner,
        )?);
    }
    delta.records = stated.geometry;
    let changed = !inner.dropped.is_empty() || !inner.marked.is_empty() || !plan.ids.is_empty();
    state.dropped.extend(inner.dropped);
    state.marked.extend(inner.marked);
    let pruned = prune(delta, &all_gone);
    for record in &plan.removed {
        delta.removed.push(record.clone());
        state.dropped.insert(record.id().to_owned());
    }
    delta
        .names
        .extend(plan.names.iter().map(|entity| (entity.clone(), None)));
    delta
        .owners
        .extend(plan.owners.iter().map(|body| (body.clone(), None)));
    state
        .marked
        .retain(|record| !state.dropped.contains(record));
    Ok(pruned || changed)
}

/// Removes each entry of `delta` outside its records that names an id of
/// `gone`, and returns whether it removed or changed one. An entry of the
/// name table whose name names one keeps its native name alone, and is
/// removed where it has none.
fn prune(delta: &mut StateDelta, gone: &BTreeSet<String>) -> bool {
    let before = [
        delta.removed.len(),
        delta.names.len(),
        delta.owners.len(),
        delta.members.len(),
        delta.instance_bodies.len(),
        delta.poses.len(),
    ];
    let mut renamed = false;
    delta.removed.retain(|record| !mentions(record, gone));
    delta.names.retain(|entity, entry| {
        if gone.contains(entity.id()) {
            return false;
        }
        let Some(entry) = entry else {
            return true;
        };
        if !entry.name.as_ref().is_some_and(|name| mentions(name, gone)) {
            return true;
        }
        if entry.native.is_none() {
            return false;
        }
        entry.name = None;
        renamed = true;
        true
    });
    delta.owners.retain(|body, _| !gone.contains(body.as_str()));
    delta
        .members
        .retain(|occurrence, _| !gone.contains(occurrence.as_str()));
    delta
        .instance_bodies
        .retain(|path, bodies| !mentions(path, gone) && !mentions(bodies, gone));
    delta
        .poses
        .retain(|path, pose| !mentions(path, gone) && !mentions(pose, gone));
    let after = [
        delta.removed.len(),
        delta.names.len(),
        delta.owners.len(),
        delta.members.len(),
        delta.instance_bodies.len(),
        delta.poses.len(),
    ];
    renamed || before != after
}

/// Clears each `native_ref` of `holder`'s records that names a lost record:
/// the field states the source record a record projects, which no value of
/// the design needs. Removes those names from `holder` and returns whether
/// it names nothing else. A record whose JSON does not read back keeps its
/// names.
fn clear_native_refs(ir: &mut CadIr, holder: &mut Holder) -> bool {
    if !holder.names.iter().any(|(path, _)| path == "native_ref") {
        return false;
    }
    let cleared = ir.rewrite_records(&holder.arena, &holder.id, &mut |record| {
        if let Some(record) = record.as_object_mut() {
            record.remove("native_ref");
        }
        true
    });
    if !cleared {
        return false;
    }
    holder.names.retain(|(path, _)| path != "native_ref");
    holder.names.is_empty()
}

/// States `holder` in its topology's partial form where it names the ids it
/// lost only where that form leaves them unstated, and returns whether it
/// did: a region that loses a shell and a face that loses a loop are marked
/// (§5.6, Unstated children).
fn keep_topology(ir: &mut CadIr, holder: &Holder) -> bool {
    let Arena::Home {
        home: "geometry",
        field,
    } = &holder.arena
    else {
        return false;
    };
    let id = holder.id.as_str();
    let lost = || holder.names.iter().map(|(_, target)| target.as_str());
    match *field {
        "regions" if holder.names_only_under(&["shells", "unstated"]) => {
            for region in records_mut(&mut ir.geometry.regions, id) {
                for shell in lost() {
                    region.lose_shell(shell);
                }
            }
            true
        }
        "faces" if holder.names_only_under(&["loops"]) => {
            for face in records_mut(&mut ir.geometry.faces, id) {
                for lost_loop in lost() {
                    face.loops.lose(lost_loop);
                }
            }
            true
        }
        _ => false,
    }
}

/// Paths at which a PMI annotation may lose a record and remain. A datum
/// reference and a nominal parameter are absent: those losses drop the
/// annotation.
const PMI_CLEARABLE: &[&str] = &[
    "targets",
    "definition.basis",
    "definition.datum",
    "definition.zones",
    "definition.composite_of",
    "definition.datum_system",
    "definition.semantics",
    "definition.curves",
    "definition.assets",
    "definition.placement",
    "definition.measured",
    "definition.dimension",
];

/// Scrubs the lost records from each record of the model arena `field` that
/// `holder` names, where it names them only at `clearable` paths, and returns
/// whether no record then names one of them.
fn keep_scrubbed<T: ArenaRecord + Serialize>(
    arena: &mut [T],
    holder: &Holder,
    field: &'static str,
    clearable: &[&str],
    scrub: fn(&mut T, &BTreeSet<&str>),
) -> bool {
    if holder.arena
        != (Arena::Home {
            home: "model",
            field,
        })
        || !holder.names_only_under(clearable)
    {
        return false;
    }
    let lost: BTreeSet<&str> = holder.names.iter().map(|(_, id)| id.as_str()).collect();
    for record in records_mut(arena, &holder.id) {
        scrub(record, &lost);
    }
    let lookup = |text: &str| lost.get(text).copied();
    records(arena, &holder.id).iter().all(|record| {
        Holder::named(
            NativeLinks::Unread,
            &holder.arena,
            &holder.id,
            record,
            lookup,
        )
        .is_none()
    })
}

/// Removes each member of `holder` that names a lost record and can be
/// removed, marks the annotation, and returns whether it then names none of
/// them. An annotation that names a lost record where no member can be
/// removed is dropped.
fn keep_pmi(ir: &mut CadIr, holder: &Holder) -> bool {
    keep_scrubbed(
        &mut ir.model.pmi,
        holder,
        "pmi",
        PMI_CLEARABLE,
        scrub_lost_pmi,
    )
}

fn scrub_lost_pmi(annotation: &mut crate::pmi::PmiAnnotation, lost: &BTreeSet<&str>) {
    let before = annotation.targets.len();
    annotation
        .targets
        .retain(|target| !instance_lost(target, lost));
    let targets_lost = annotation.targets.len() != before;
    let mut changed = targets_lost;
    match &mut annotation.definition {
        crate::pmi::PmiDefinition::GeometricTolerance {
            composite_of,
            datum_system,
            zones,
            ..
        } => {
            changed |= clear_lost_id(composite_of, lost);
            changed |= clear_lost_id(datum_system, lost);
            for zone in zones.iter_mut() {
                for projection in &mut zone.projections {
                    for list in [&mut projection.boundaries, &mut projection.end] {
                        let count = list.len();
                        list.retain(|target| !instance_lost(target, lost));
                        changed |= list.len() != count;
                    }
                }
            }
        }
        crate::pmi::PmiDefinition::DatumTarget { basis, datum, .. } => {
            changed |= clear_lost_id(datum, lost);
            let count = basis.len();
            basis.retain(|target| !instance_lost(target, lost));
            changed |= basis.len() != count;
        }
        crate::pmi::PmiDefinition::Dimension(dimension) => {
            if targets_lost {
                dimension.first_side = None;
            }
            if let Some(
                crate::pmi::MeasuredIn::View(drawing) | crate::pmi::MeasuredIn::Sheet(drawing),
            ) = &dimension.measured
            {
                if lost.contains(drawing.as_str()) {
                    dimension.measured = None;
                    changed = true;
                }
            }
            if let crate::pmi::PmiDimensionKind::CurveLength { path } = &mut dimension.dimension {
                let count = path.len();
                path.retain(|target| !instance_lost(target, lost));
                changed |= path.len() != count;
            }
        }
        crate::pmi::PmiDefinition::Presentation(presentation) => {
            changed |= retain_lost(&mut presentation.semantics, lost, |id| id.as_str());
            changed |= retain_lost(&mut presentation.curves, lost, |id| id.as_str());
            changed |= retain_lost(&mut presentation.assets, lost, |id| id.as_str());
            if presentation
                .placement
                .as_ref()
                .is_some_and(|placement| placement_lost(placement, lost))
            {
                presentation.placement = None;
                changed = true;
            }
        }
        crate::pmi::PmiDefinition::Datum { .. } | crate::pmi::PmiDefinition::DatumSystem { .. } => {
        }
    }
    if changed {
        annotation.unstated = Some(crate::topology::Unstated::Members);
    }
}

fn clear_lost_id<T: AsRef<crate::ids::Identity>>(
    id: &mut Option<T>,
    lost: &BTreeSet<&str>,
) -> bool {
    if id
        .as_ref()
        .is_some_and(|id| lost.contains(id.as_ref().as_str()))
    {
        *id = None;
        true
    } else {
        false
    }
}

fn retain_lost<T>(items: &mut Vec<T>, lost: &BTreeSet<&str>, id: impl Fn(&T) -> &str) -> bool {
    let before = items.len();
    items.retain(|item| !lost.contains(id(item)));
    items.len() != before
}

fn instance_lost(
    target: &crate::references::InstanceTarget<crate::pmi::PmiTarget>,
    lost: &BTreeSet<&str>,
) -> bool {
    pmi_target_lost(&target.entity, lost)
        || target
            .path
            .as_ref()
            .is_some_and(|path| path.0.iter().any(|step| step_lost(step, lost)))
        || target
            .state
            .as_ref()
            .is_some_and(|state| state_lost(state, lost))
}

fn pmi_target_lost(target: &crate::pmi::PmiTarget, lost: &BTreeSet<&str>) -> bool {
    match target {
        crate::pmi::PmiTarget::Body { body } => lost.contains(body.as_str()),
        crate::pmi::PmiTarget::Face { face } => lost.contains(face.as_str()),
        crate::pmi::PmiTarget::Edge { edge } => lost.contains(edge.as_str()),
        crate::pmi::PmiTarget::Vertex { vertex } => lost.contains(vertex.as_str()),
        crate::pmi::PmiTarget::Point { point } => lost.contains(point.as_str()),
        crate::pmi::PmiTarget::Curve { curve } => lost.contains(curve.as_str()),
        crate::pmi::PmiTarget::Product { product } => lost.contains(product.as_str()),
        crate::pmi::PmiTarget::Occurrence { occurrence } => lost.contains(occurrence.as_str()),
        crate::pmi::PmiTarget::Surface { surface } => lost.contains(surface.as_str()),
        crate::pmi::PmiTarget::Subd { subd } => lost.contains(subd.as_str()),
        crate::pmi::PmiTarget::Tessellation { tessellation } => {
            lost.contains(tessellation.as_str())
        }
        crate::pmi::PmiTarget::Annotation { annotation } => lost.contains(annotation.as_str()),
        crate::pmi::PmiTarget::Feature { feature } => lost.contains(feature.as_str()),
        crate::pmi::PmiTarget::ViewElement { view, .. } => lost.contains(view.as_str()),
        crate::pmi::PmiTarget::External { .. } | crate::pmi::PmiTarget::Unresolved { .. } => false,
    }
}

fn step_lost(step: &crate::design::selection::PathStep, lost: &BTreeSet<&str>) -> bool {
    let occurrence = match &step.occurrence {
        crate::design::selection::StepRef::Occurrence(id) => lost.contains(id.as_str()),
        crate::design::selection::StepRef::Native(_) => false,
    };
    let configuration = match &step.configuration {
        Some(crate::design::refs::ConfigurationRef::Local(id)) => lost.contains(id.as_str()),
        Some(crate::design::refs::ConfigurationRef::Named(_)) | None => false,
    };
    occurrence || configuration
}

fn state_lost(state: &crate::design::refs::StateRef, lost: &BTreeSet<&str>) -> bool {
    state
        .configuration
        .as_ref()
        .is_some_and(|id| lost.contains(id.as_str()))
        || match &state.of {
            crate::design::refs::Evaluated::Tool(feature) => lost.contains(feature.as_str()),
            crate::design::refs::Evaluated::State(position) => position_lost(position, lost),
        }
}

fn position_lost(position: &crate::design::refs::Position, lost: &BTreeSet<&str>) -> bool {
    match position {
        crate::design::refs::Position::Start(container) => lost.contains(container.as_str()),
        crate::design::refs::Position::After(member) => match member {
            Member::Feature(feature) => lost.contains(feature.as_str()),
            Member::Container(container) => lost.contains(container.as_str()),
        },
    }
}

/// Paths at which a drawing may lose a record and remain. A listed item, a
/// set sheet, a `shows` entry, and an asset go. An optional link is cleared
/// and the kind stays.
const DRAWING_CLEARABLE: &[&str] = &[
    "definition.sheets",
    "definition.items",
    "definition.template",
    "definition.anchor",
    "definition.shows",
    "definition.derivation",
    "assets",
];

/// Removes each member of `holder` that names a lost record and can be
/// removed, marks the drawing, and returns whether it then names none of
/// them.
fn keep_drawing(ir: &mut CadIr, holder: &Holder) -> bool {
    keep_scrubbed(
        &mut ir.model.drawings,
        holder,
        "drawings",
        DRAWING_CLEARABLE,
        scrub_lost_drawing,
    )
}

fn scrub_lost_drawing(drawing: &mut crate::drawings::Drawing, lost: &BTreeSet<&str>) {
    use crate::drawings::DrawingDefinition;
    let mut changed = retain_lost(&mut drawing.assets, lost, |asset| asset.as_str());
    match &mut drawing.definition {
        DrawingDefinition::Set(set) => {
            changed |= retain_lost(&mut set.sheets, lost, |sheet| sheet.sheet.as_str());
        }
        DrawingDefinition::Sheet(sheet) => {
            changed |= clear_lost_id(&mut sheet.template, lost);
            changed |= retain_lost(&mut sheet.items, lost, |placed| placed.drawing.as_str());
        }
        DrawingDefinition::View(view) => {
            changed |= clear_derivation(&mut view.derivation, lost);
            changed |= retain_shows(&mut view.shows, lost);
        }
        DrawingDefinition::ProjectionGroup(group) => {
            changed |= retain_lost(&mut group.items, lost, |placed| placed.drawing.as_str());
            changed |= clear_lost_id(&mut group.anchor, lost);
            changed |= retain_shows(&mut group.shows, lost);
        }
        DrawingDefinition::Clip(clip) => {
            changed |= retain_lost(&mut clip.items, lost, |placed| placed.drawing.as_str());
        }
        DrawingDefinition::Template(_) | DrawingDefinition::Native { .. } => {}
    }
    if changed {
        drawing.unstated = Some(crate::topology::Unstated::Members);
    }
}

fn clear_derivation(
    derivation: &mut Option<crate::drawings::ViewDerivation>,
    lost: &BTreeSet<&str>,
) -> bool {
    let Some(derivation) = derivation else {
        return false;
    };
    let of = match derivation {
        crate::drawings::ViewDerivation::Projected { of }
        | crate::drawings::ViewDerivation::Section { of, .. }
        | crate::drawings::ViewDerivation::Detail { of, .. } => of,
    };
    clear_lost_id(of, lost)
}

fn retain_shows(
    shows: &mut Vec<crate::references::InstanceTarget<crate::pmi::PmiTarget>>,
    lost: &BTreeSet<&str>,
) -> bool {
    let before = shows.len();
    shows.retain(|target| !instance_lost(target, lost));
    shows.len() != before
}

fn placement_lost(placement: &crate::pmi::Placement, lost: &BTreeSet<&str>) -> bool {
    match placement {
        crate::pmi::Placement::Drawing { on, .. } => lost.contains(on.as_str()),
        crate::pmi::Placement::Annotation { on, .. } => lost.contains(on.as_str()),
        crate::pmi::Placement::Point(_) | crate::pmi::Placement::Plane { .. } => false,
    }
}

/// Restates `holder`, a record that names an id of `gone`, through its JSON
/// in the partial forms of its values (§3.3), and returns whether it names
/// none of them after.
fn restate(ir: &mut CadIr, holder: &Holder, gone: &BTreeSet<String>) -> bool {
    let Arena::Home { home, field } = &holder.arena else {
        return false;
    };
    let Some(schema) = Schema::cadir() else {
        return false;
    };
    let Some(restate) = Restate::new(schema, gone, &holder.id, *home == "process") else {
        return false;
    };
    ir.rewrite_records(&holder.arena, &holder.id, &mut |record| {
        restate.record(home, field, record)
    })
}

/// Restates `holder`, a feature whose operation needs an id of `gone`, and
/// returns whether it is a feature: the operation is `Unresolved` with its
/// family, or `Native` where it has none (§6), and the rest is restated as
/// [`restate`] restates it.
fn keep_feature(ir: &mut CadIr, holder: &Holder, gone: &BTreeSet<String>) -> bool {
    if holder.arena
        != (Arena::Home {
            home: "design",
            field: "features",
        })
    {
        return false;
    }
    for feature in records_mut(&mut ir.design.features, &holder.id) {
        let operation = &mut feature.definition.operation;
        *operation = match operation.family() {
            Some(family) => FeatureOperation::unresolved(family),
            None => FeatureOperation::Native {
                kind: crate::codec_name!("cadir:unread"),
                marker: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            },
        };
    }
    restate(ir, holder, gone);
    true
}

/// Removes each id of `gone` from the links of every `unknowns` stub: a
/// stub's links are a set. Reads the stubs of a codec only where one links
/// an id of `gone`.
fn release_stub_links(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    lazy: &Lazy,
    gone: &BTreeSet<String>,
) -> Result<(), CodecError> {
    if gone.is_empty() {
        return Ok(());
    }
    let linked = lazy.stub_links.get_or_init(|| stub_links(ir));
    for (codec, links) in linked {
        if links
            .as_ref()
            .is_some_and(|links| !gone.iter().any(|id| links.contains(id)))
        {
            continue;
        }
        let Ok(mut stubs) = ir.native_unknowns(codec) else {
            continue;
        };
        let mut changed = false;
        for stub in &mut stubs {
            let before = stub.links.len();
            stub.links.retain(|link| !gone.contains(link.as_str()));
            changed |= stub.links.len() != before;
        }
        if changed {
            ir.set_native_unknowns(ctx, codec, &stubs)?;
        }
    }
    Ok(())
}

/// The ids the `unknowns` stubs of each codec that holds them link.
fn stub_links(ir: &CadIr) -> Vec<(String, Option<HashSet<String>>)> {
    ir.native
        .0
        .iter()
        .filter(|(_, namespace)| namespace.arenas().contains_key("unknowns"))
        .map(|(codec, _)| {
            let links = ir.native_unknowns(codec.as_str()).ok().map(|stubs| {
                stubs
                    .into_iter()
                    .flat_map(|stub| stub.links)
                    .map(|link| link.as_str().to_owned())
                    .collect()
            });
            (codec.as_str().to_owned(), links)
        })
        .collect()
}

#[cfg(test)]
mod tests;
