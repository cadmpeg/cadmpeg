// SPDX-License-Identifier: Apache-2.0
//! Join of `PmDc` features to the `delta_state` history of the active kernel
//! carrier ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).
//!
//! The reader materializes no state. It walks the entity-version maps of the
//! chain, newest state first, and keeps for each state only the body keys of
//! its body records and, for each feature source index, the oldest state whose
//! live naming attributes list it.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;

use cadmpeg_asm::history::{
    archived_active_record_count, decode_record_archive_with_frames,
    frame_history_chain_with_preframed, historical_record_archive, insert_only_active_record_count,
    walk_entity_versions, walk_entity_versions_until, ChainFraming, DeltaStateView, EntityChange,
    FramedSpan, HistoryChain, RecordArchiveFrames,
};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::nurbs::toks::SubtypeTable;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::report::loss::LossNote;
use serde::{Deserialize, Serialize};

use super::body_selection::WrapperLink;
use super::{PmDcFeature, PmDcFeatureProperty, PmDcKernelEntityLink};
use crate::native::ActiveCarrierRecord;

/// Local work cap of one state-index read: the live records of the head state,
/// the changes that lead to each older state, and the body keys that the index
/// holds for each state.
// resource-cap: MAX_STATE_SCAN_WORK = 4
pub(crate) const MAX_STATE_SCAN_WORK: usize = 1 << 24;

/// Source tag of a Split feature that partitions one body.
pub(crate) const SPLIT_TAG: &str = "split_body";
/// Source tag of a stored-body base feature.
pub(crate) const BASE_TAG: &str = "base";
/// Kind of a base feature whose result body does not join the current model.
pub(crate) const NATIVE_BASE_KIND: &str = "native:Base";
/// Source tag of a derived stored-body feature.
pub(crate) const DERIVED_TAG: &str = "derived_part";

/// Whether features of `kind` create their result body: Base and derived
/// stored-body features, typed or native.
pub(crate) fn creates_body(kind: &str) -> bool {
    kind == BASE_TAG
        || kind == NATIVE_BASE_KIND
        || kind == DERIVED_TAG
        || kind
            .strip_prefix("native:InventorClass:")
            .is_some_and(|class| class == super::derived::CLASS_ID.to_string())
}
/// Source tag of a loft feature.
pub(crate) const LOFT_TAG: &str = "loft";

/// Schema-44 attribute families that carry source-name pairs.
const SCHEMA_44_FAMILIES: [&str; 6] = [
    "INV_NMX_GEN_TAG",
    "INV_NMX_SWEEPGENERATED_TAG",
    "INV_NMX_FLANGE_TAG",
    "INV_NMX_BEND_TAG",
    "INV_NMX_BLEND_TAG",
    "INV_NMX_FEATURE_TAG",
];
/// Class-chain suffix of the schema-38, -40, and -42 naming tags.
const NAMING_TAG_SUFFIX: &str = "NMx_Brep_tag-NamingMatching-attrib";
/// Integers that follow the family string of a schema-44 naming tag, before
/// the source-name count: the form 1 and the schema 44.
const SCHEMA_44_PREFIX: [i64; 2] = [1, 44];

/// One state of the chain, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexedState {
    /// State identifier of the `delta_state` header.
    pub(crate) state_id: i64,
    /// Sorted keys of the body records alive in the state.
    pub(crate) body_keys: Vec<i64>,
}

/// The states of a closed chain and the first state of each source index.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct StateIndex {
    /// States, oldest first.
    pub(crate) states: Vec<IndexedState>,
    /// Oldest-first ordinal of the oldest state whose live naming attributes
    /// list the source index.
    pub(crate) first: HashMap<u32, u32>,
    /// Source indices that a live naming attribute lists with a stored schema
    /// other than the carrier schema.
    pub(crate) schema_mismatch: BTreeSet<u32>,
}

/// Why a state index could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unread {
    /// The chain does not frame, does not close, or does not agree with the
    /// archived records.
    Unclosed,
    /// The scan passed its work cap.
    Bounded,
}

/// A chain that was not read, and the byte offset of its first `delta_state`
/// marker in the carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnreadChain {
    pub(crate) reason: Unread,
    pub(crate) start: usize,
}

/// Result of reading the history of a carrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reading {
    /// The chain was not read.
    Unread(Unread),
    /// The chain closed.
    Read(StateIndex),
}

/// Class of a record that a state scan keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Class {
    /// A body record with its key.
    Body(i64),
    /// A naming attribute with its stored schema and the source indices it lists.
    Naming(i64, Vec<u32>),
}

/// The integer at payload position `index`.
fn long(record: &Record, index: usize) -> Option<i64> {
    match record.chunk(index) {
        Some(Token::Long(value)) => Some(*value),
        _ => None,
    }
}

/// Source indices of the `count` pairs that start at payload position
/// `first`. A pair is a source index and a signed name value.
fn pairs(record: &Record, count_at: usize) -> Option<Vec<u32>> {
    let count = usize::try_from(long(record, count_at)?).ok()?;
    if count == 0 || count_at + 1 + count.checked_mul(2)? > record.chunk_len() {
        return None;
    }
    let mut sources = Vec::with_capacity(count);
    for pair in 0..count {
        let at = count_at + 1 + pair * 2;
        let source = u32::try_from(long(record, at)?).ok()?;
        long(record, at + 1)?;
        sources.push(source);
    }
    Some(sources)
}

/// The stored schema and the source indices of a naming attribute, or `None`
/// when the record is not a naming tag of a recognized form.
pub(crate) fn naming_tag(record: &Record) -> Option<(i64, Vec<u32>)> {
    if record.name == "ATTRIB_CUSTOM-attrib" {
        let Some(Token::Str(family)) = record.chunk(5) else {
            return None;
        };
        if !SCHEMA_44_FAMILIES.contains(&family.as_str()) {
            return None;
        }
        if SCHEMA_44_PREFIX
            .iter()
            .enumerate()
            .any(|(offset, expected)| long(record, 6 + offset) != Some(*expected))
        {
            return None;
        }
        return Some((44, pairs(record, 8)?));
    }
    if record.name.starts_with("NMx_") && record.name.ends_with(NAMING_TAG_SUFFIX) {
        return Some((long(record, 5)?, pairs(record, 6)?));
    }
    None
}

/// Class of one record, or `None` when a scan ignores it.
fn classify(record: &Record) -> Option<Class> {
    if record.head() == "body" {
        return Some(Class::Body(long(record, 1).filter(|key| *key >= 0)?));
    }
    naming_tag(record).map(|(schema, sources)| Class::Naming(schema, sources))
}

/// A framed chain together with the records it archives.
pub(crate) struct Chain<'a> {
    /// Views of the states, in stream order.
    pub(crate) views: Vec<DeltaStateView<'a>>,
    /// Framed active and archived records.
    pub(crate) frames: RecordArchiveFrames,
    /// Sorted revision identifiers of the archived records.
    pub(crate) archived_ids: Vec<i64>,
    /// Length of the active record table.
    pub(crate) active_count: i64,
}

/// Result of framing the chain of a carrier.
pub(crate) enum Prepared<'a> {
    /// The chain was not read.
    Unread(Unread),
    /// The chain frames and agrees with its archived records.
    Ready(Box<Chain<'a>>),
}

/// Framed `delta_state` chain paired with its preframed records keyed by byte
/// offset, so preparing the record archive reuses them without re-lexing.
pub(crate) struct FramedChain {
    chain: HistoryChain,
    preframed: RefCell<HashMap<usize, Record>>,
}

impl std::ops::Deref for FramedChain {
    type Target = HistoryChain;

    fn deref(&self) -> &Self::Target {
        &self.chain
    }
}

/// Frame the chain of `bytes` and check it against the archived records.
/// `active` holds the active records when the caller framed them already.
pub(crate) fn prepare<'a>(
    ctx: &DecodeContext<'_>,
    chain: &'a FramedChain,
    bytes: &'a [u8],
    width: RefWidth,
    active: Option<FramedSpan>,
) -> Result<Prepared<'a>, CodecError> {
    let views = chain.views(bytes);
    let mut preframed = chain.preframed.borrow_mut();
    let Some(frames) = decode_record_archive_with_frames(
        ctx,
        &views,
        bytes,
        width,
        active,
        Some(&mut *preframed),
    )?
    else {
        return Ok(Prepared::Unread(Unread::Unclosed));
    };
    let archived_ids = views
        .iter()
        .flat_map(|state| &state.records)
        .filter_map(|record| record.revision_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let active_count = archived_active_record_count(&views)?
        .or_else(|| insert_only_active_record_count(&views))
        .and_then(|count| i64::try_from(count).ok());
    let Some(active_count) = active_count else {
        return Ok(Prepared::Unread(Unread::Unclosed));
    };
    if frames.archived.len() != archived_ids.len()
        || i64::try_from(frames.active.len()).ok() != Some(active_count)
    {
        return Ok(Prepared::Unread(Unread::Unclosed));
    }
    Ok(Prepared::Ready(Box::new(Chain {
        views,
        frames,
        archived_ids,
        active_count,
    })))
}

/// Result of framing the `delta_state` chain of a stream.
pub(crate) enum Framing {
    /// The stream holds no `delta_state` record.
    Absent,
    /// The chain does not frame.
    Unread(UnreadChain),
    /// Every state frames.
    Framed(FramedChain),
}

impl Read<'_> {
    pub(crate) fn active_state(&self) -> Option<StateRef> {
        let Self::Closed(closed) = self else {
            return None;
        };
        let states = &closed.index.states;
        Some(StateRef {
            ordinal: u32::try_from(states.len().checked_sub(1)?).ok()?,
            state_id: states.last()?.state_id,
        })
    }
}

/// Frame the `delta_state` chain of `bytes` as a stream of the given reference width.
pub(crate) fn frame_chain(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    width: RefWidth,
) -> Result<Framing, CodecError> {
    let (framing, preframed) = frame_history_chain_with_preframed(ctx, bytes, width)?;
    Ok(match framing {
        ChainFraming::Absent => Framing::Absent,
        ChainFraming::Unframed { start } => Framing::Unread(UnreadChain {
            reason: Unread::Unclosed,
            start,
        }),
        ChainFraming::Framed(chain) => Framing::Framed(FramedChain {
            chain,
            preframed: RefCell::new(preframed),
        }),
    })
}

/// The classified records of the state that the walk visits, by slot, so that
/// the changes of one state update them without a scan of the whole table.
#[derive(Default)]
struct LiveClasses {
    /// The revision at each slot whose record has a class.
    slots: HashMap<i64, i64>,
    /// Live body records by body key.
    bodies: BTreeMap<i64, usize>,
    /// Live naming attributes by the source indices they list.
    sources: BTreeMap<u32, usize>,
}

impl LiveClasses {
    fn add(
        &mut self,
        slot: i64,
        revision: i64,
        class: &Class,
        schema: u32,
        schema_mismatch: &mut BTreeSet<u32>,
    ) {
        self.slots.insert(slot, revision);
        match class {
            Class::Body(key) => *self.bodies.entry(*key).or_default() += 1,
            Class::Naming(stored, sources) => {
                for &source in sources {
                    *self.sources.entry(source).or_default() += 1;
                    if *stored != i64::from(schema) {
                        schema_mismatch.insert(source);
                    }
                }
            }
        }
    }

    /// Remove the record at `slot` and push each source index that no live
    /// naming attribute lists any more onto `released`.
    fn remove(&mut self, slot: i64, classes: &HashMap<i64, Class>, released: &mut Vec<u32>) {
        let Some(class) = self
            .slots
            .remove(&slot)
            .and_then(|revision| classes.get(&revision))
        else {
            return;
        };
        match class {
            Class::Body(key) => {
                release(&mut self.bodies, *key);
            }
            Class::Naming(_, sources) => {
                for &source in sources {
                    if release(&mut self.sources, source) {
                        released.push(source);
                    }
                }
            }
        }
    }
}

/// Decrement the count of `key`; true when the count reaches zero.
fn release<K: Ord>(counts: &mut BTreeMap<K, usize>, key: K) -> bool {
    let std::collections::btree_map::Entry::Occupied(mut entry) = counts.entry(key) else {
        return false;
    };
    *entry.get_mut() -= 1;
    if *entry.get() == 0 {
        entry.remove();
        return true;
    }
    false
}

/// Read the state index of a prepared chain with a work cap of `limit`, as
/// [`MAX_STATE_SCAN_WORK`] counts it.
pub(crate) fn index_chain(chain: &Chain<'_>, schema: u32, limit: usize) -> Reading {
    let Chain {
        views,
        frames,
        archived_ids,
        active_count,
    } = chain;
    let active_count = *active_count;

    let mut classes = HashMap::new();
    for (revision, record) in frames.active.iter().enumerate() {
        let (Ok(revision), Some(class)) = (i64::try_from(revision), classify(record)) else {
            continue;
        };
        classes.insert(revision, class);
    }
    for (&revision, record) in &frames.archived {
        if let Some(class) = classify(record) {
            classes.insert(revision, class);
        }
    }

    let work = WorkBudget::new(limit);
    let mut scanned = Vec::<IndexedState>::new();
    let mut latest = HashMap::<u32, usize>::new();
    let mut schema_mismatch = BTreeSet::new();
    let mut bounded = false;
    let mut live = LiveClasses::default();
    let mut previous: Option<usize> = None;
    let mut touched = Vec::<i64>::new();
    let mut released = Vec::new();
    let closed = walk_entity_versions(views, active_count, archived_ids, |ordinal, versions| {
        if bounded {
            return;
        }
        let records = previous.map_or(versions.len(), |previous| views[previous].changes.len());
        if !work.charge_by(work_units(records)) {
            bounded = true;
            return;
        }
        let visit = scanned.len();
        let mut admit = |live: &mut LiveClasses, slot, revision| {
            if let Some(class) = classes.get(&revision) {
                live.add(slot, revision, class, schema, &mut schema_mismatch);
            }
        };
        match previous {
            None => {
                for (&slot, &revision) in versions {
                    admit(&mut live, slot, revision);
                }
            }
            Some(previous) => {
                touched.clear();
                touched.extend(views[previous].changes.iter().map(|change| match *change {
                    EntityChange::Insert { new } | EntityChange::Update { new, .. } => new,
                    EntityChange::Delete { old } => old,
                }));
                touched.sort_unstable();
                touched.dedup();
                released.clear();
                for &slot in &touched {
                    live.remove(slot, &classes, &mut released);
                }
                for &slot in &touched {
                    if let Some(&revision) = versions.get(&slot) {
                        admit(&mut live, slot, revision);
                    }
                }
                for &source in &released {
                    if !live.sources.contains_key(&source) {
                        latest.insert(source, visit - 1);
                    }
                }
            }
        }
        if !work.charge_by(live.bodies.values().sum()) {
            bounded = true;
            return;
        }
        previous = Some(ordinal);
        scanned.push(IndexedState {
            state_id: views[ordinal].state_id,
            body_keys: live
                .bodies
                .iter()
                .flat_map(|(&key, &count)| std::iter::repeat_n(key, count))
                .collect(),
        });
    });
    if bounded {
        return Reading::Unread(Unread::Bounded);
    }
    if !closed || scanned.len() != views.len() {
        return Reading::Unread(Unread::Unclosed);
    }
    let last = scanned.len() - 1;
    for &source in live.sources.keys() {
        latest.insert(source, last);
    }
    let mut first = HashMap::with_capacity(latest.len());
    for (source, visit) in latest {
        let Ok(ordinal) = u32::try_from(last - visit) else {
            return Reading::Unread(Unread::Unclosed);
        };
        first.insert(source, ordinal);
    }
    scanned.reverse();
    Reading::Read(StateIndex {
        states: scanned,
        first,
        schema_mismatch,
    })
}

/// A state of the chain by oldest-first ordinal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StateRef {
    /// Oldest-first ordinal in the chain.
    pub(crate) ordinal: u32,
    /// State identifier of the `delta_state` header.
    pub(crate) state_id: i64,
}

/// Why a feature has no bound state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UnboundReason {
    /// No live naming attribute of any state lists the source index.
    NoTag,
    /// The state that adds the tag is the oldest state.
    NoPredecessor,
    /// The body key of a Split or Base feature does not resolve.
    BodyKeyUnresolved,
    /// The body key does not change between the two states as the feature requires.
    BodyKeyMismatch,
}

/// Outcome of the join of one feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum Binding {
    /// The feature has a state pair and, for Split and Base, a confirmed body key.
    Bound,
    /// The feature has no bound state.
    Unbound {
        /// Reason for the refusal.
        reason: UnboundReason,
    },
}

/// Body check that a feature kind requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    None,
    Split,
    Base,
}

/// One `PmDc` feature joined to its history states.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FeatureHistoryState {
    /// Identifier of this record.
    pub(crate) id: String,
    /// Native identifier of the feature record.
    pub(crate) feature: String,
    /// Source index of the feature header.
    pub(crate) source_index: u32,
    /// Source tag of the neutral feature that the record projects to.
    pub(crate) kind: String,
    /// Oldest state whose live naming attributes list the source index.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_state_after"
    )]
    pub(crate) state_after: Option<StateRef>,
    /// Ordinal of the next older state.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_state_before"
    )]
    pub(crate) state_before: Option<u32>,
    /// Body key that a Split or Base check used, or that the single result
    /// wrapper of another feature selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_body_key"
    )]
    pub(crate) body_key: Option<i64>,
    /// Body key that the result wrappers of the feature's own record state
    /// and that a body record live in the state after the feature holds.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_result_key"
    )]
    pub(crate) result_key: Option<i64>,
    /// Join outcome.
    #[serde(flatten)]
    pub(crate) binding: Binding,
}

cadmpeg_core::named_optional_field!(deserialize_state_after, StateRef, "state_after");
cadmpeg_core::named_optional_field!(deserialize_state_before, u32, "state_before");
cadmpeg_core::named_optional_field!(deserialize_body_key, i64, "body_key");
cadmpeg_core::named_optional_field!(deserialize_result_key, i64, "result_key");

/// Records the join reads.
pub(crate) struct Inputs<'a> {
    /// Stored result collections of the projected features.
    pub(crate) results: &'a [super::result::FeatureResult],
    /// `PmDc` feature records.
    pub(crate) features: &'a [PmDcFeature],
    /// History nodes, and the operation records keyed by their record id.
    pub(crate) nodes: super::node::Nodes<'a>,
    /// Kernel-entity links.
    pub(crate) kernel_links: &'a [PmDcKernelEntityLink],
    /// Joins of wrappers to kernel-entity links.
    pub(crate) wrapper_links: &'a [WrapperLink],
    /// Feature property records, which include the surface-body wrappers.
    pub(crate) properties: &'a [PmDcFeatureProperty],
}

/// Feature-label class whose wrappers a body-creating `kind` uses.
pub(crate) fn class_of(kind: &str) -> super::ClassId {
    if kind == DERIVED_TAG || kind.ends_with(&super::derived::CLASS_ID.to_string()) {
        super::derived::CLASS_ID
    } else {
        super::BASE_CLASS_ID
    }
}

/// Whether features of `kind` need a body-key check to bind.
fn body_checked(kind: &str) -> bool {
    kind == SPLIT_TAG || creates_body(kind)
}

/// Kind of a feature node: the tag of its operation, with the native family
/// of a feature whose operands are not read.
fn node_kind(node: &super::node::Node, operations: &super::operation::Operations) -> String {
    match (
        node.operation(operations),
        node.native(operations).unwrap_or_default(),
    ) {
        (Some(operation), _) => operation.tag(node).to_owned(),
        (None, family) => format!("native:{family}"),
    }
}

fn target_wrapper<'a>(
    node: &super::node::Node,
    operations: &'a super::operation::Operations,
) -> Option<&'a str> {
    node.operation(operations)?.split_target_native()
}

/// Join the features that the neutral model projects from `PmDc` feature
/// records to the states of `index`.
pub(crate) fn join(index: &StateIndex, inputs: &Inputs<'_>) -> Vec<FeatureHistoryState> {
    let features = inputs
        .features
        .iter()
        .map(|feature| (feature.id(), feature))
        .collect::<HashMap<_, _>>();
    let links = inputs
        .kernel_links
        .iter()
        .map(|link| (link.id(), link))
        .collect::<HashMap<_, _>>();
    let wrappers = inputs
        .wrapper_links
        .iter()
        .map(|join| (join.wrapper.as_str(), join))
        .collect::<HashMap<_, _>>();
    let properties = inputs
        .properties
        .iter()
        .map(|property| {
            (
                (
                    property.identity.segment_token.as_str(),
                    property.identity.record_ordinal,
                ),
                property,
            )
        })
        .collect::<HashMap<_, _>>();
    let results = cadmpeg_core::decode::unique_index(
        inputs
            .results
            .iter()
            .map(|result| (&result.output_of, result)),
    );
    // The body key that a feature's own result wrappers state, joined through
    // the current-model join. A feature states a key when every wrapper its
    // result records name joins, and all of them join to one distinct key.
    let mut by_feature = HashMap::<&FeatureId, Vec<&super::result::FeatureResult>>::new();
    for result in inputs.results {
        by_feature
            .entry(&result.output_of)
            .or_default()
            .push(result);
    }
    let mut stated_keys = HashMap::new();
    for (feature, results) in by_feature {
        let mut keys = BTreeSet::new();
        let mut joined = true;
        for wrapper in results.iter().flat_map(|result| result.bodies.iter()) {
            match wrappers
                .get(wrapper.as_str())
                .and_then(|join| links.get(join.link.as_str()))
                .map(|link| i64::from(link.entity_id))
            {
                Some(key) => {
                    keys.insert(key);
                }
                None => {
                    joined = false;
                    break;
                }
            }
        }
        if joined {
            let mut keys = keys.iter();
            if let (Some(&key), None) = (keys.next(), keys.next()) {
                stated_keys.insert(feature.clone(), key);
            }
        }
    }
    let mut records = Vec::new();
    for node in inputs.nodes.nodes {
        let native = node.record.as_str();
        let Some(feature) = features.get(native) else {
            continue;
        };
        let kind = node_kind(node, inputs.nodes.operations);
        let (check, wrapper) = match kind.as_str() {
            SPLIT_TAG => (
                Check::Split,
                target_wrapper(node, inputs.nodes.operations).map(str::to_owned),
            ),
            _ if creates_body(&kind) => (
                Check::Base,
                super::base::wrappers(feature, class_of(&kind), |ordinal| {
                    properties
                        .get(&(feature.identity.segment_token.as_str(), ordinal))
                        .copied()
                })
                .map(|(_, output)| output.id()),
            ),
            _ => (
                Check::None,
                results.get(&node.id).copied().flatten().and_then(|result| {
                    match result.bodies.as_slice() {
                        [wrapper] => Some(wrapper.as_str().to_owned()),
                        _ => None,
                    }
                }),
            ),
        };
        let link = wrapper
            .as_deref()
            .and_then(|wrapper| wrappers.get(wrapper))
            .map(|join| join.link.as_str());
        let key = link
            .and_then(|id| links.get(id))
            .map(|link| i64::from(link.entity_id));
        let stated = if check == Check::None {
            stated_keys.get(&node.id).copied()
        } else {
            None
        };
        let source_index = feature.header.source_index;
        records.push(bind(
            index,
            FeatureHistoryState {
                id: format!(
                    "inventor:pmdc:feature-history-state#{}-{}",
                    feature.identity.segment_token, feature.identity.record_ordinal
                ),
                feature: native.to_owned(),
                source_index,
                kind,
                state_after: None,
                state_before: None,
                body_key: None,
                result_key: None,
                binding: Binding::Bound,
            },
            check,
            key,
            stated,
        ));
    }
    records
}

/// Fill the states and the binding of one record.
fn bind(
    index: &StateIndex,
    mut record: FeatureHistoryState,
    check: Check,
    key: Option<i64>,
    stated: Option<i64>,
) -> FeatureHistoryState {
    let unbound = |reason| Binding::Unbound { reason };
    let Some(&after) = index.first.get(&record.source_index) else {
        record.binding = unbound(UnboundReason::NoTag);
        return record;
    };
    let Some(state) = usize::try_from(after)
        .ok()
        .and_then(|ordinal| index.states.get(ordinal))
    else {
        record.binding = unbound(UnboundReason::NoTag);
        return record;
    };
    record.state_after = Some(StateRef {
        ordinal: after,
        state_id: state.state_id,
    });
    record.state_before = after.checked_sub(1);
    if check == Check::None {
        // The result wrappers state one body key. That key states the result
        // when a body record live in the state after the feature holds it.
        // Other body keys in the same state do not erase it. A key that no
        // live body record has states nothing.
        record.body_key = key;
        if let Some(key) = stated.filter(|key| state.body_keys.binary_search(key).is_ok()) {
            record.result_key = Some(key);
        }
        return record;
    }
    let Some(key) = key else {
        record.binding = unbound(UnboundReason::BodyKeyUnresolved);
        return record;
    };
    record.body_key = Some(key);
    let Some(before) = record
        .state_before
        .and_then(|ordinal| usize::try_from(ordinal).ok())
        .and_then(|ordinal| index.states.get(ordinal))
    else {
        record.binding = unbound(UnboundReason::NoPredecessor);
        return record;
    };
    let in_after = state.body_keys.binary_search(&key).is_ok();
    let in_before = before.body_keys.binary_search(&key).is_ok();
    let confirmed = match check {
        Check::Split => in_before && !in_after,
        Check::Base => in_after && !in_before,
        Check::None => true,
    };
    if !confirmed {
        record.binding = unbound(UnboundReason::BodyKeyMismatch);
    }
    record
}

/// One state of a closed chain, as a walk gives it.
pub(crate) struct VisitedState<'v, 'c> {
    /// Oldest-first ordinal in the chain.
    pub(crate) ordinal: u32,
    /// The view of the state.
    pub(crate) view: &'c DeltaStateView<'c>,
    /// The revision that each live slot holds in the state.
    pub(crate) versions: &'v BTreeMap<i64, i64>,
}

/// Why a reader cuts its walk over the states of a chain.
pub(crate) enum Cut {
    /// The local work cap of the reader refuses the state.
    Bounded,
    /// The decode refuses the state.
    Refused(CodecError),
}

impl From<CodecError> for Cut {
    fn from(error: CodecError) -> Self {
        Self::Refused(error)
    }
}

/// How far a walk over the states of a chain went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Walked {
    /// To the oldest state that the reader asked for.
    All,
    /// To the state that the reader's local work cap refused.
    Bounded,
}

/// A closed chain with its state index. The archive of historical records is
/// built on first use, because only a nest or an evidence view reads it.
pub(crate) struct Closed<'a> {
    /// Views of the states, in stream order.
    pub(crate) views: Vec<DeltaStateView<'a>>,
    /// Sorted revision identifiers of the archived records.
    pub(crate) archived_ids: Vec<i64>,
    /// Length of the active record table.
    pub(crate) active_count: i64,
    /// States of the chain and the first state of each source index.
    pub(crate) index: StateIndex,
    /// The save format version of the carrier header.
    save_format_version: Option<u32>,
    frames: RefCell<Option<RecordArchiveFrames>>,
    archive: OnceCell<Option<HashMap<i64, Record>>>,
    subtypes: OnceCell<SubtypeTable>,
}

/// The records of the carrier stream that a state selects from.
#[derive(Clone, Copy)]
pub(crate) struct Stream<'c> {
    /// Records of every revision, by revision identifier.
    pub(crate) archive: &'c HashMap<i64, Record>,
    /// The subtype definitions of the stream, which `{ref N}` numbers in
    /// every state.
    pub(crate) subtypes: &'c SubtypeTable,
}

/// Subtype definitions of the carrier, in byte order: the active records,
/// then the archived revisions. A `{ref N}` in a history state names
/// definition `N` of this table, including a definition the state does not list.
pub(crate) fn stream_subtype_table(
    archive: &HashMap<i64, Record>,
    save_format_version: Option<u32>,
) -> SubtypeTable {
    let mut records: Vec<&Record> = archive.values().collect();
    records.sort_by_key(|record| (record.offset, record.index));
    SubtypeTable::from_record_refs(&records).with_save_format_version(save_format_version)
}

impl<'a> Closed<'a> {
    /// Join a prepared chain to its state index.
    pub(crate) fn new(
        chain: Chain<'a>,
        index: StateIndex,
        save_format_version: Option<u32>,
    ) -> Self {
        let Chain {
            views,
            frames,
            archived_ids,
            active_count,
        } = chain;
        Self {
            views,
            archived_ids,
            active_count,
            index,
            save_format_version,
            frames: RefCell::new(Some(frames)),
            archive: OnceCell::new(),
            subtypes: OnceCell::new(),
        }
    }

    /// Give `visit` each state of the chain, from the newest to the one at the
    /// ordinal `oldest`, until it cuts the walk.
    pub(crate) fn walk_back_to<'c>(
        &'c self,
        oldest: u32,
        mut visit: impl FnMut(VisitedState<'_, 'c>) -> Result<(), Cut>,
    ) -> Result<Walked, CodecError> {
        let mut ordinals = (0..self.views.len()).rev();
        let mut cut = Ok(());
        let end = walk_entity_versions_until(
            &self.views,
            self.active_count,
            &self.archived_ids,
            |place, versions| {
                let next = ordinals.next();
                let Some(ordinal) = next.and_then(|ordinal| u32::try_from(ordinal).ok()) else {
                    return true;
                };
                cut = visit(VisitedState {
                    ordinal,
                    view: &self.views[place],
                    versions,
                });
                cut.is_ok() && ordinal > oldest
            },
        );
        debug_assert_ne!(
            end,
            ControlFlow::Continue(false),
            "the state index shows that the walk closes"
        );
        match cut {
            Ok(()) => Ok(Walked::All),
            Err(Cut::Bounded) => Ok(Walked::Bounded),
            Err(Cut::Refused(error)) => Err(error),
        }
    }

    /// Whether the archive was built.
    #[cfg(test)]
    pub(crate) fn archive_built(&self) -> bool {
        self.archive.get().is_some()
    }

    /// Records of every revision, by revision identifier. `None` when the
    /// archive does not close.
    pub(crate) fn archive(&self) -> Option<&HashMap<i64, Record>> {
        self.archive
            .get_or_init(|| {
                let frames = self.frames.take()?;
                historical_record_archive(&self.views, frames)
            })
            .as_ref()
    }

    /// The archive with its subtype definitions. `None` when the archive does
    /// not close.
    pub(crate) fn stream(&self) -> Option<Stream<'_>> {
        let archive = self.archive()?;
        Some(Stream {
            archive,
            subtypes: self
                .subtypes
                .get_or_init(|| stream_subtype_table(archive, self.save_format_version)),
        })
    }
}

/// The history of the active carrier as it was read.
pub(crate) enum Read<'a> {
    /// The carrier has no chain to read: it is not an ASM carrier, its header
    /// does not parse, or the stream holds no `delta_state` record.
    Absent,
    /// The chain was not read.
    Unread(UnreadChain),
    /// The chain closed.
    Closed(Box<Closed<'a>>),
}

/// The history of the active carrier, framed and read when a reader first asks
/// for it.
pub(crate) struct History<'a> {
    carrier: Option<&'a crate::kernel::ActiveCarrier<'a>>,
    framing: &'a OnceCell<Framing>,
    read: OnceCell<Read<'a>>,
}

impl<'a> History<'a> {
    /// The history of `carrier`, whose framed chain `framing` holds.
    pub(crate) fn new(
        carrier: &'a crate::kernel::ActiveCarrierState<'a>,
        framing: &'a OnceCell<Framing>,
    ) -> Self {
        Self {
            carrier: match carrier {
                crate::kernel::ActiveCarrierState::Selected(carrier) => Some(carrier),
                _ => None,
            },
            framing,
            read: OnceCell::new(),
        }
    }

    /// The history. `active` holds the active records that the kernel decode
    /// framed, which the first read takes.
    pub(crate) fn read(
        &self,
        ctx: &DecodeContext<'_>,
        active: Option<FramedSpan>,
    ) -> Result<&Read<'a>, CodecError> {
        if let Some(read) = self.read.get() {
            return Ok(read);
        }
        let first = match self.carrier {
            Some(carrier) => {
                let framed = frame_carrier(ctx, carrier)?;
                let framing = self.framing.get_or_init(|| framed);
                read(ctx, carrier, framing, active)?
            }
            None => Read::Absent,
        };
        Ok(self.read.get_or_init(|| first))
    }
}

/// Frame the `delta_state` chain of the active carrier.
fn frame_carrier(
    ctx: &DecodeContext<'_>,
    carrier: &crate::kernel::ActiveCarrier<'_>,
) -> Result<Framing, CodecError> {
    if carrier.family != cadmpeg_asm::kernel_header::KernelFamily::Asm {
        return Ok(Framing::Absent);
    }
    let Ok(header) = carrier.header.as_ref() else {
        return Ok(Framing::Absent);
    };
    frame_chain(ctx, carrier.bytes.window(), header.width)
}

/// Read the framed chain of the active carrier and its state index. `active`
/// holds the active records that the kernel decode framed.
fn read<'a>(
    ctx: &DecodeContext<'_>,
    carrier: &crate::kernel::ActiveCarrier<'a>,
    framed: &'a Framing,
    active: Option<FramedSpan>,
) -> Result<Read<'a>, CodecError> {
    let Framing::Framed(chain) = framed else {
        return Ok(match framed {
            Framing::Unread(unread) => Read::Unread(*unread),
            _ => Read::Absent,
        });
    };
    let Ok(header) = carrier.header.as_ref() else {
        return Ok(Read::Absent);
    };
    let start = chain.start;
    let chain = match prepare(ctx, chain, carrier.bytes.window(), header.width, active)? {
        Prepared::Unread(reason) => return Ok(Read::Unread(UnreadChain { reason, start })),
        Prepared::Ready(chain) => chain,
    };
    Ok(
        match index_chain(&chain, carrier.schema, MAX_STATE_SCAN_WORK) {
            Reading::Read(index) => Read::Closed(Box::new(Closed::new(
                *chain,
                index,
                header.metadata.save_format_version,
            ))),
            Reading::Unread(reason) => Read::Unread(UnreadChain { reason, start }),
        },
    )
}

/// Records of the active carrier and the losses that the read reports.
pub(crate) struct Projection {
    /// Joined features; empty when the chain was not read.
    pub(crate) records: Vec<FeatureHistoryState>,
    /// Unread reading, if any.
    pub(crate) unread: Option<UnreadChain>,
    /// Features that retain a state from a naming tag with a stored schema
    /// other than the carrier schema, bound or not.
    pub(crate) schema_assumed: usize,
    /// History bodies of the joined features.
    pub(crate) bodies: super::history_bodies::Built,
    /// The classified effect of each joined feature's step on the part
    /// solids, keyed by the feature's native record id.
    pub(crate) step_effects: BTreeMap<String, super::step_effects::StepEffect>,
}

impl Projection {
    fn without_records(unread: Option<UnreadChain>) -> Self {
        Self {
            records: Vec::new(),
            unread,
            schema_assumed: 0,
            bodies: super::history_bodies::Built::default(),
            step_effects: BTreeMap::new(),
        }
    }
}

/// Features that retain a state derived from a naming tag whose stored schema
/// differs from the carrier schema, bound or left unbound by the body check.
fn schema_assumed(records: &[FeatureHistoryState], index: &StateIndex) -> usize {
    records
        .iter()
        .filter(|record| {
            record.state_after.is_some() && index.schema_mismatch.contains(&record.source_index)
        })
        .count()
}

/// Join the features to the history of the active carrier.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    carrier: &crate::kernel::ActiveCarrier<'_>,
    history: &Read<'_>,
    inputs: &Inputs<'_>,
) -> Result<Projection, CodecError> {
    let closed = match history {
        Read::Absent => return Ok(Projection::without_records(None)),
        Read::Unread(unread) => return Ok(Projection::without_records(Some(*unread))),
        Read::Closed(closed) => closed,
    };
    let records = join(&closed.index, inputs);
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(records.len()),
        "join Inventor features to history states",
    )?;
    let schema_assumed = schema_assumed(&records, &closed.index);
    let bodies = super::history_bodies::build(ctx, carrier, closed, &records, inputs.nodes.nodes)?;
    let part_keys = super::step_effects::part_solid_keys(inputs.kernel_links, carrier);
    let step_effects = super::step_effects::classify(
        ctx,
        closed,
        &records,
        &part_keys,
        super::step_effects::MAX_STEP_EFFECT_WORK,
    )?;
    Ok(Projection {
        records,
        unread: None,
        schema_assumed,
        bodies,
        step_effects,
    })
}

/// The loss of an unread chain whose carrier is not given up.
pub(crate) fn unread_note(unread: Unread) -> LossNote {
    use crate::loss::InventorLossCode;
    match unread {
        Unread::Unclosed => InventorLossCode::KernelHistoryUnclosed.note(
            "The kernel carrier's delta_state chain does not frame or close; features have no history states.",
        ),
        Unread::Bounded => InventorLossCode::KernelHistoryBounded.note(
            "The kernel carrier's delta_state chain passed the local scan cap; features have no history states.",
        ),
    }
}

/// Losses that a projection reports for Split and Base features without a
/// bound state.
pub(crate) fn losses(projection: &Projection) -> Vec<LossNote> {
    use crate::loss::InventorLossCode;
    let mut notes = Vec::new();
    if projection.schema_assumed > 0 {
        notes.push(InventorLossCode::KernelHistoryTagSchemaAssumed.note(format!(
            "{} feature(s) retain a history state from a naming tag whose stored schema differs from the carrier schema, including features that the body check leaves unbound; the state assumes that the tag still names the feature.",
            projection.schema_assumed
        )));
    }
    let mut counts = [0_usize; 4];
    for record in &projection.records {
        if !body_checked(&record.kind) {
            continue;
        }
        if let Binding::Unbound { reason } = record.binding {
            let slot = match reason {
                UnboundReason::NoTag => 0,
                UnboundReason::NoPredecessor => 1,
                UnboundReason::BodyKeyUnresolved => 2,
                UnboundReason::BodyKeyMismatch => 3,
            };
            counts[slot] += 1;
        }
    }
    let [no_tag, no_predecessor, unresolved, mismatch] = counts;
    if counts.iter().sum::<usize>() > 0 {
        notes.push(InventorLossCode::FeatureHistoryStateUnbound.note(format!(
            "Split and Base features have no bound history state: {no_tag} without a naming tag, {no_predecessor} at the oldest state, {unresolved} with an unresolved body key, {mismatch} with a body key that does not change as the feature requires."
        )));
    }
    notes.extend(body_losses(&projection.bodies.outcome));
    for (body, why, feature) in &projection.bodies.unbuilt {
        notes.push(body_given_up(body, *why, feature));
    }
    notes
}

/// The give-up of the history body `body`.
fn body_given_up(
    body: &cadmpeg_ir::ids::Identity,
    why: super::history_bodies::Unbuilt,
    feature: &str,
) -> LossNote {
    use super::history_bodies::{Open, Unbuilt};
    use crate::loss::InventorLossCode;
    let (code, detail) = match why {
        Unbuilt::Undecoded => (
            InventorLossCode::FeatureHistoryBodyUndecoded,
            "the history state of the body did not materialize or decode",
        ),
        Unbuilt::Ambiguous => (
            InventorLossCode::FeatureHistoryBodyUndecoded,
            "more than one body of the state has the feature's body key",
        ),
        Unbuilt::Unsolved => (
            InventorLossCode::FeatureHistoryBodyUndecoded,
            "a carrier of the body has no solved form",
        ),
        Unbuilt::NotClosed(Open::Reference) => (
            InventorLossCode::FeatureHistoryBodyNotClosed,
            "the body has a reference outside the body",
        ),
        Unbuilt::NotClosed(Open::Kind) => (
            InventorLossCode::FeatureHistoryBodyNotClosed,
            "the body is not a solid body",
        ),
        Unbuilt::NotClosed(Open::Edge) => (
            InventorLossCode::FeatureHistoryBodyNotClosed,
            "the body has an edge that joins other than two coedges or one self-partnered coedge on an edge collapsed to a point",
        ),
        Unbuilt::Unlinked => (
            InventorLossCode::FeatureHistoryBodyUnlinked,
            "the feature of the body is not projected",
        ),
        Unbuilt::ResourceBounded(limit) => {
            let code = InventorLossCode::FeatureHistoryBodyBounded;
            return cadmpeg_ir::unknown::part::GivenUpRecord::new(
                body,
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                format_args!(
                    "{}: {feature} history body: {} during {}",
                    code.kind(),
                    CodecError::ResourceLimit(limit),
                    limit.operation
                ),
            )
            .loss();
        }
        Unbuilt::Bounded => (
            InventorLossCode::FeatureHistoryBodyBounded,
            "the body reached a history body resource limit",
        ),
    };
    cadmpeg_ir::unknown::part::GivenUpRecord::new(
        body,
        cadmpeg_ir::unknown::part::Cause::Undecoded,
        format_args!("{}: {detail}", code.kind()),
    )
    .loss()
}

/// Losses of the history bodies: bodies that were asked for and not produced.
fn body_losses(outcome: &super::history_bodies::Outcome) -> Vec<LossNote> {
    use crate::loss::InventorLossCode;
    let mut notes = Vec::new();
    if outcome.undecoded > 0 {
        notes.push(InventorLossCode::FeatureHistoryBodyUndecoded.note(format!(
            "{} history state(s) of Split and Base features did not materialize or decode to the body of the feature; those bodies have no history body.",
            outcome.undecoded
        )));
    }
    if outcome.not_closed() > 0 {
        let [reference, kind, edge] = outcome.open;
        notes.push(InventorLossCode::FeatureHistoryBodyNotClosed.note(format!(
            "{} body(ies) of Split and Base features are not closed manifold solids in their history state ({reference} with a reference outside the body, {kind} not solid bodies, {edge} with an edge that joins other than two coedges or one self-partnered coedge on an edge collapsed to a point); those bodies have no history body.",
            outcome.not_closed()
        )));
    }
    if outcome.unlinked > 0 {
        notes.push(InventorLossCode::FeatureHistoryBodyUnlinked.note(format!(
            "{} decoded body(ies) of Split and Base features belong to a feature that is not projected; those bodies have no history body.",
            outcome.unlinked
        )));
    }
    if outcome.bounded > 0 {
        notes.push(InventorLossCode::FeatureHistoryBodyBounded.note(format!(
            "{} body(ies) of Split and Base features reached a history body resource limit; those bodies have no history body.",
            outcome.bounded
        )));
    }
    notes
}

/// Findings of the references in an arena of joined features.
pub(crate) fn validate(
    records: &[FeatureHistoryState],
    features: &[PmDcFeature],
    carrier: &ActiveCarrierRecord,
) -> Vec<String> {
    let mut findings = Vec::new();
    let sources = features
        .iter()
        .map(|feature| (feature.id(), feature.header.source_index))
        .collect::<HashMap<_, _>>();
    if !records.is_empty() && !matches!(carrier, ActiveCarrierRecord::Selected { .. }) {
        findings.push("feature history states have no selected active carrier".to_owned());
    }
    let mut ids = BTreeSet::new();
    let mut joined = BTreeSet::new();
    for record in records {
        if !ids.insert(record.id.as_str()) {
            findings.push(format!("feature history state {} repeats an id", record.id));
        }
        if !joined.insert(record.feature.as_str()) {
            findings.push(format!(
                "feature {} has several history state records",
                record.feature
            ));
        }
        if sources.get(&record.feature) != Some(&record.source_index) {
            findings.push(format!(
                "feature history state {} names no feature with its source index",
                record.id
            ));
        }
        let ordered = match (record.state_after, record.state_before) {
            (Some(after), Some(before)) => after.ordinal.checked_sub(1) == Some(before),
            (Some(after), None) => after.ordinal == 0,
            (None, before) => before.is_none(),
        };
        if !ordered {
            findings.push(format!(
                "feature history state {} has inconsistent state ordinals",
                record.id
            ));
        }
        let bound = matches!(record.binding, Binding::Bound);
        if bound && record.state_after.is_none() {
            findings.push(format!(
                "bound feature history state {} has no state after",
                record.id
            ));
        }
        if bound
            && body_checked(&record.kind)
            && (record.body_key.is_none() || record.state_before.is_none())
        {
            findings.push(format!(
                "bound feature history state {} lacks its checked body key",
                record.id
            ));
        }
        if record.result_key.is_some() && (!bound || body_checked(&record.kind)) {
            findings.push(format!(
                "feature history state {} has a result key outside a bound unchecked feature",
                record.id
            ));
        }
        if record.result_key.is_some()
            && record.body_key.is_some()
            && record.result_key != record.body_key
        {
            findings.push(format!(
                "feature history state {} has a body key that differs from its result key",
                record.id
            ));
        }
    }
    findings
}

#[cfg(test)]
mod tests;
