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
    FramedSpan, HistoryChain, PreframedRecords, RecordArchiveFrames,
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
use super::naming_attribute::{chain_ends_with, is_custom, leading_class, NamingAttribute};
use super::{PmDcFeature, PmDcFeatureProperty, PmDcKernelEntityLink};
use crate::native::ActiveCarrierRecord;

// resource-cap: MAX_STATE_SCAN_WORK = 4
pub(crate) const MAX_STATE_SCAN_WORK: usize = 1 << 24;

pub(crate) const SPLIT_TAG: &str = "split_body";
pub(crate) const BASE_TAG: &str = "base";
pub(crate) const NATIVE_BASE_KIND: &str = "native:Base";
pub(crate) const DERIVED_TAG: &str = "derived_part";

pub(crate) fn creates_body(kind: &str) -> bool {
    kind == BASE_TAG
        || kind == NATIVE_BASE_KIND
        || kind == DERIVED_TAG
        || kind
            .strip_prefix("native:InventorClass:")
            .is_some_and(|class| class == super::derived::CLASS_ID.to_string())
}
pub(crate) const LOFT_TAG: &str = "loft";

const SCHEMA_44_FAMILIES: [&str; 8] = [
    "INV_NMX_GEN_TAG",
    "INV_NMX_BASE_TAG",
    "INV_NMX_IMPORT_TAG",
    "INV_NMX_SWEEPGENERATED_TAG",
    "INV_NMX_FLANGE_TAG",
    "INV_NMX_BEND_TAG",
    "INV_NMX_BLEND_TAG",
    "INV_NMX_FEATURE_TAG",
];
const NAMING_TAG_CHAIN: [&str; 3] = ["NMx_Brep_tag", "NamingMatching", "attrib"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexedState {
    pub(crate) state_id: i64,
    pub(crate) body_keys: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct StateIndex {
    pub(crate) states: Vec<IndexedState>,
    pub(crate) first: HashMap<u32, u32>,
    pub(crate) schema_mismatch: BTreeSet<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unread {
    Unclosed,
    Bounded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnreadChain {
    pub(crate) reason: Unread,
    pub(crate) start: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reading {
    Unread(Unread),
    Read(StateIndex),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Class {
    Body(i64),
    Naming(i64, Vec<u32>),
}

fn long(record: &Record, index: usize) -> Option<i64> {
    match record.chunk(index) {
        Some(Token::Long(value)) => Some(*value),
        _ => None,
    }
}

pub(crate) fn naming_tag(record: &Record) -> Option<(i64, Vec<u32>)> {
    let named = is_custom(record)
        || (leading_class(record)?.starts_with("NMx_")
            && chain_ends_with(record, &NAMING_TAG_CHAIN));
    if !named {
        return None;
    }
    let naming = NamingAttribute::of_record(record)?;
    if naming.custom && !SCHEMA_44_FAMILIES.contains(&naming.family) {
        return None;
    }
    Some((naming.schema, naming.sources()?))
}

fn classify(record: &Record) -> Option<Class> {
    if record.head() == "body" {
        return Some(Class::Body(long(record, 1).filter(|key| *key >= 0)?));
    }
    naming_tag(record).map(|(schema, sources)| Class::Naming(schema, sources))
}

pub(crate) struct Chain<'a> {
    pub(crate) views: Vec<DeltaStateView<'a>>,
    pub(crate) frames: RecordArchiveFrames,
    pub(crate) archived_ids: Vec<i64>,
    pub(crate) active_count: i64,
}

pub(crate) enum Prepared<'a> {
    Unread(Unread),
    Ready(Box<Chain<'a>>),
}

pub(crate) struct FramedChain {
    chain: HistoryChain,
    preframed: RefCell<PreframedRecords>,
}

impl std::ops::Deref for FramedChain {
    type Target = HistoryChain;

    fn deref(&self) -> &Self::Target {
        &self.chain
    }
}

pub(crate) fn prepare<'a>(
    ctx: &DecodeContext<'_>,
    chain: &'a FramedChain,
    bytes: &'a [u8],
    width: RefWidth,
    active: Option<FramedSpan>,
) -> Result<Prepared<'a>, CodecError> {
    let views = chain.views(bytes);
    let mut preframed = chain.preframed.borrow_mut();
    let frames = if let Some(header) = cadmpeg_asm::kernel_header::BinaryHeader::parse(bytes)
        .filter(|header| header.family == cadmpeg_asm::kernel_header::KernelFamily::Acis)
    {
        decode_acis_archive_frames(ctx, &header, &views, bytes, width, active, &mut preframed)?
    } else {
        decode_record_archive_with_frames(ctx, &views, bytes, width, active, Some(&mut *preframed))?
    };
    let Some(frames) = frames else {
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

/// Frames the active and archived records of an `ACIS BinaryFile` history
/// stream. `cadmpeg_asm::history::decode_record_archive_with_frames` locates
/// the active span via `asm_header`, which only parses `ASM BinaryFile`
/// magics, so ACIS carriers resolve the solved span via
/// [`cadmpeg_asm::kernel_header::BinaryHeader`].
fn decode_acis_archive_frames(
    ctx: &DecodeContext<'_>,
    header: &cadmpeg_asm::kernel_header::BinaryHeader,
    states: &[DeltaStateView<'_>],
    bytes: &[u8],
    width: RefWidth,
    active: Option<FramedSpan>,
    preframed: &mut PreframedRecords,
) -> Result<Option<cadmpeg_asm::history::RecordArchiveFrames>, CodecError> {
    const TERMINATOR_TAG: u8 = 0x11;

    let Some(start) = header.record_stream_start(bytes) else {
        return Ok(None);
    };
    let solved = start..header.solved_record_limit(bytes).unwrap_or(bytes.len());
    let frame_span = |span: std::ops::Range<usize>| match cadmpeg_asm::sab::frame(
        ctx, bytes, span.start, span.end, width,
    ) {
        Ok(records) => Ok(Some(records)),
        Err(
            error @ (cadmpeg_asm::stream_error::StreamFailure::Resource(_)
            | cadmpeg_asm::stream_error::StreamFailure::Operation(_)),
        ) => Err(error.into_codec_error(ctx, CodecError::malformed)),
        Err(_) => Ok(None),
    };
    let framed = match active {
        Some(span) if (span.start..span.limit) == solved && span.width == width => {
            Some(span.records)
        }
        _ => frame_span(solved)?,
    };
    let Some(mut framed) = framed else {
        return Ok(None);
    };
    let insert_only = insert_only_active_record_count(states);
    let archived_count = archived_active_record_count(states)?;
    let Some(active_count) = archived_count.or(insert_only) else {
        return Ok(None);
    };
    let holds_active =
        framed.len() == active_count || (archived_count.is_some() && framed.len() > active_count);
    if !holds_active {
        return Ok(None);
    }
    framed.truncate(active_count);
    let estimated_archived = states.iter().map(|state| state.records.len()).sum();
    let mut archived_frames = HashMap::with_capacity(estimated_archived);
    for record in states
        .iter()
        .flat_map(|state| &state.records)
        .filter(|record| record.revision_id.is_some())
    {
        let Some(revision_id) = record.revision_id else {
            return Ok(None);
        };
        let Some(offset) = usize::try_from(record.byte_offset).ok() else {
            return Ok(None);
        };
        let Some(limit) = offset.checked_add(record.raw_bytes.len()) else {
            return Ok(None);
        };
        if bytes.get(offset..limit) != Some(record.raw_bytes) {
            return Ok(None);
        }
        let reused = preframed
            .remove(&offset)
            .filter(|rec| rec.len == record.raw_bytes.len() && rec.name == record.name)
            .filter(|_| bytes.get(offset..limit).and_then(<[u8]>::last) == Some(&TERMINATOR_TAG));
        let archived = if let Some(mut pre) = reused {
            let mut admitted = 0_u64;
            ctx.admit_entities(1, &mut admitted, "admit SAB native record")?;
            pre.index = 0;
            pre
        } else {
            let Some(mut records) = frame_span(offset..limit)? else {
                return Ok(None);
            };
            if records.len() != 1 {
                return Ok(None);
            }
            let Some(rec) = records.pop().filter(|rec| rec.name == record.name) else {
                return Ok(None);
            };
            rec
        };
        if archived_frames.insert(revision_id, archived).is_some() {
            return Ok(None);
        }
    }
    if framed
        .iter()
        .enumerate()
        .any(|(index, record)| record.index != index)
    {
        return Ok(None);
    }
    Ok(Some(cadmpeg_asm::history::RecordArchiveFrames {
        active: framed,
        archived: archived_frames,
    }))
}

pub(crate) enum Framing {
    Absent,
    Unread(UnreadChain),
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

#[derive(Default)]
struct LiveClasses {
    slots: HashMap<i64, i64>,
    bodies: BTreeMap<i64, usize>,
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

pub(crate) struct Inputs<'a> {
    pub(crate) results: &'a [super::result::FeatureResult],
    pub(crate) features: &'a [PmDcFeature],
    pub(crate) nodes: super::node::Nodes<'a>,
    pub(crate) kernel_links: &'a [PmDcKernelEntityLink],
    pub(crate) wrapper_links: &'a [WrapperLink],
    pub(crate) properties: &'a [PmDcFeatureProperty],
}

pub(crate) fn class_of(kind: &str) -> crate::label::ClassId {
    if kind == DERIVED_TAG || kind.ends_with(&super::derived::CLASS_ID.to_string()) {
        super::derived::CLASS_ID
    } else {
        super::BASE_CLASS_ID
    }
}

fn body_checked(kind: &str) -> bool {
    kind == SPLIT_TAG || creates_body(kind)
}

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

pub(crate) fn join(index: &StateIndex, inputs: &Inputs<'_>) -> Vec<FeatureHistoryState> {
    let features = crate::record_identity::records_by_id(inputs.features);
    let links = crate::record_identity::records_by_id(inputs.kernel_links);
    let wrappers = inputs
        .wrapper_links
        .iter()
        .map(|join| (join.wrapper.as_str(), join))
        .collect::<HashMap<_, _>>();
    let properties = crate::record_identity::record_index(inputs.properties);
    let results = cadmpeg_core::decode::unique_index(
        inputs
            .results
            .iter()
            .map(|result| (&result.output_of, result)),
    );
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
                .and_then(|join| *links.get(join.link.as_str())?)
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
        let Some(Some(feature)) = features.get(native) else {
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
                    *properties.get(&(feature.identity.segment_token.as_str(), ordinal))?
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
            .and_then(|id| *links.get(id)?)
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
                id: feature.identity.id("feature-history-state"),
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

pub(crate) struct VisitedState<'v, 'c> {
    pub(crate) ordinal: u32,
    pub(crate) view: &'c DeltaStateView<'c>,
    pub(crate) versions: &'v BTreeMap<i64, i64>,
}

pub(crate) enum Cut {
    Bounded,
    Refused(CodecError),
}

impl From<CodecError> for Cut {
    fn from(error: CodecError) -> Self {
        Self::Refused(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Walked {
    All,
    Bounded,
}

/// The readers whose walk a local work limit can cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateReader {
    TreatmentEdges,
    PlateEdges,
    ContourAttachments,
    StepEffects,
}

impl StateReader {
    fn loss(self, features: usize) -> LossNote {
        let read = match self {
            Self::TreatmentEdges => {
                "take the edges of the join over all stored records and not those of their input state"
            }
            Self::PlateEdges => "have sheet-metal input edges that no history state confirms",
            Self::ContourAttachments => "have contour-flange attachment edges that stay unread",
            Self::StepEffects => "have no known effect of their history step on the part solid",
        };
        crate::loss::InventorLossCode::FeatureInputStateBounded.note(format!(
            "The walk over the history states reached the local work limit: {features} feature(s) {read}."
        ))
    }
}

pub(crate) struct Closed<'a> {
    pub(crate) views: Vec<DeltaStateView<'a>>,
    pub(crate) archived_ids: Vec<i64>,
    pub(crate) active_count: i64,
    pub(crate) index: StateIndex,
    save_format_version: Option<u32>,
    frames: RefCell<Option<RecordArchiveFrames>>,
    archive: OnceCell<Option<HashMap<i64, Record>>>,
    subtypes: OnceCell<SubtypeTable>,
    cut: RefCell<Vec<(StateReader, usize)>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Stream<'c> {
    pub(crate) archive: &'c HashMap<i64, Record>,
    pub(crate) subtypes: &'c SubtypeTable,
}

pub(crate) fn stream_subtype_table(
    archive: &HashMap<i64, Record>,
    save_format_version: Option<u32>,
) -> SubtypeTable {
    let mut records: Vec<&Record> = archive.values().collect();
    records.sort_by_key(|record| (record.offset, record.index));
    SubtypeTable::from_record_refs(&records).with_save_format_version(save_format_version)
}

impl<'a> Closed<'a> {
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
            cut: RefCell::default(),
        }
    }

    /// Records that a work limit left `features` features without the states
    /// that `reader` needs.
    pub(crate) fn note_cut(&self, reader: StateReader, features: usize) {
        if features > 0 {
            self.cut.borrow_mut().push((reader, features));
        }
    }

    pub(crate) fn take_cut(&self) -> Vec<(StateReader, usize)> {
        self.cut.take()
    }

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

    pub(crate) fn archive(&self) -> Option<&HashMap<i64, Record>> {
        self.archive
            .get_or_init(|| {
                let frames = self.frames.take()?;
                historical_record_archive(&self.views, frames)
            })
            .as_ref()
    }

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

pub(crate) enum Read<'a> {
    Absent,
    Unread(UnreadChain),
    Closed(Box<Closed<'a>>),
}

pub(crate) struct History<'a> {
    carrier: Option<&'a crate::kernel::ActiveCarrier<'a>>,
    framing: &'a OnceCell<Framing>,
    read: OnceCell<Read<'a>>,
    selectors: OnceCell<HashMap<String, Vec<super::edge_selection::historical::StoredSelector>>>,
}

impl<'a> History<'a> {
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
            selectors: OnceCell::new(),
        }
    }

    pub(in crate::feature) fn selectors_or_init(
        &self,
        init: impl FnOnce() -> Result<
            HashMap<String, Vec<super::edge_selection::historical::StoredSelector>>,
            CodecError,
        >,
    ) -> Result<&HashMap<String, Vec<super::edge_selection::historical::StoredSelector>>, CodecError>
    {
        if let Some(selectors) = self.selectors.get() {
            return Ok(selectors);
        }
        let parsed = init()?;
        Ok(self.selectors.get_or_init(|| parsed))
    }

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

fn frame_carrier(
    ctx: &DecodeContext<'_>,
    carrier: &crate::kernel::ActiveCarrier<'_>,
) -> Result<Framing, CodecError> {
    let Ok(header) = carrier.header.as_ref() else {
        return Ok(Framing::Absent);
    };
    frame_chain(ctx, carrier.bytes.window(), header.width)
}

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

pub(crate) struct Projection {
    pub(crate) records: Vec<FeatureHistoryState>,
    pub(crate) unread: Option<UnreadChain>,
    pub(crate) cut: Vec<(StateReader, usize)>,
    pub(crate) schema_assumed: usize,
    pub(crate) bodies: super::history_bodies::Built,
    pub(crate) step_effects: BTreeMap<String, super::step_effects::StepEffect>,
}

impl Projection {
    fn without_records(unread: Option<UnreadChain>) -> Self {
        Self {
            records: Vec::new(),
            unread,
            cut: Vec::new(),
            schema_assumed: 0,
            bodies: super::history_bodies::Built::default(),
            step_effects: BTreeMap::new(),
        }
    }
}

fn schema_assumed(records: &[FeatureHistoryState], index: &StateIndex) -> usize {
    records
        .iter()
        .filter(|record| {
            record.state_after.is_some() && index.schema_mismatch.contains(&record.source_index)
        })
        .count()
}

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
    let part_keys = super::step_effects::part_solid_keys(inputs.kernel_links, carrier);
    let step_effects = super::step_effects::classify(
        ctx,
        closed,
        &records,
        &part_keys,
        super::step_effects::MAX_STEP_EFFECT_WORK,
    )?;
    let bodies = super::history_bodies::build(
        ctx,
        carrier,
        closed,
        &records,
        &step_effects,
        inputs.nodes.nodes,
    )?;
    Ok(Projection {
        records,
        unread: None,
        cut: closed.take_cut(),
        schema_assumed,
        bodies,
        step_effects,
    })
}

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

pub(crate) fn losses(projection: &Projection) -> Vec<LossNote> {
    use crate::loss::InventorLossCode;
    let mut notes = projection
        .cut
        .iter()
        .map(|&(reader, features)| reader.loss(features))
        .collect::<Vec<_>>();
    notes.extend(InventorLossCode::KernelHistoryTagSchemaAssumed.counted(projection.schema_assumed, |count| format!("{count} feature(s) retain a history state from a naming tag whose stored schema differs from the carrier schema, including features that the body check leaves unbound; the state assumes that the tag still names the feature.")));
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
            "the body is not a solid or sheet body with a face",
        ),
        Unbuilt::NotClosed(Open::Edge) => (
            InventorLossCode::FeatureHistoryBodyNotClosed,
            "the body has an edge whose coedges do not close a solid or a sheet",
        ),
        Unbuilt::NotClosed(Open::Rule) => (
            InventorLossCode::FeatureHistoryBodyNotClosed,
            "a record of the body breaks a rule of a closed topology",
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

fn body_losses(outcome: &super::history_bodies::Outcome) -> Vec<LossNote> {
    use crate::loss::InventorLossCode;
    let mut notes = Vec::new();
    notes.extend(InventorLossCode::FeatureHistoryBodyUndecoded.counted(outcome.undecoded, |count| format!("{count} history state(s) of Split and Base features did not materialize or decode to the body of the feature; those bodies have no history body.")));
    if outcome.not_closed() > 0 {
        let [reference, kind, edge, rule] = outcome.open;
        notes.push(InventorLossCode::FeatureHistoryBodyNotClosed.note(format!(
            "{} body(ies) of Split and Base features are not closed solids or sheets in their history state ({reference} with a reference outside the body, {kind} not a solid or sheet body with a face, {edge} with an edge whose coedges do not close a solid or a sheet, {rule} with a record that breaks a rule of a closed topology); those bodies have no history body.",
            outcome.not_closed()
        )));
    }
    notes.extend(InventorLossCode::FeatureHistoryBodyUnlinked.counted(outcome.unlinked, |count| format!("{count} decoded body(ies) of Split and Base features belong to a feature that is not projected; those bodies have no history body.")));
    notes.extend(InventorLossCode::FeatureHistoryBodyBounded.counted(outcome.bounded, |count| format!("{count} body(ies) of Split and Base features reached a history body resource limit; those bodies have no history body.")));
    notes
}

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
