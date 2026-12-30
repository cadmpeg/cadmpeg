// SPDX-License-Identifier: Apache-2.0
//! Component occurrences that a Remove takes out of the product.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::registrations::DATA_MODEL_BASE_TYPE;
use cadmpeg_f3d_native::bytes::{zeros_in, Utf16Controls};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{SourceProvenance, StreamName};

use super::hidden_occurrences::{occurrences_of_paths, stream_roots, CarrierPath};
use super::new_component::{
    supported, DATA_MODEL_BASE_TYPE as TIMELINE_ITEM_BASE, STEP_BASE as RELATION_BASE,
};
use super::scopes::derived_instance::settled_step;
use super::scopes::parameter_scope::family::PASTE_TYPE;
use super::scopes::parameter_scope::{item_tail_flags, ItemForm};
use crate::container::ContainerScan;
use crate::design::features::tail_flag_assumption_notes;
use crate::layout::derived_instance_reference::LEN as PLAIN_REFERENCE_LEN;
use crate::layout::{remove_instance_prefix as prefix, remove_instance_state_run as run};
use crate::loss::F3dLossCode;
use crate::metastream::{MetaStream, PrimaryRecordFrame, RecordIndex, MODERN_SERIALIZER_MAGIC};
use cadmpeg_f3d_native::bytes::utf16::Utf16View;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded_view, take_reference, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::records::entity_header::{DesignFeatureTimeline, SegmentTypeData};
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
    DesignOccurrenceTransferSource, OWNER_TYPE,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopeTailFlags};
use cadmpeg_f3d_native::records::xref::XrefReference;

/// Registered type of a `RemoveInstance` record.
const REMOVE_INSTANCE_TYPE_GUID: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
const REMOVE_INSTANCE_VERSIONS: [u32; 2] = [2, 3];
/// Occurrence key of a Remove that is no part of a `CutPaste`.
const NULL_KEY: &str = "00000000-0000-0000-0000-000000000000";
/// Zero bytes between the occurrence key and the history state.
const KEY_ZEROS: usize = run::HISTORY_STATE - run::ZERO_RUN_7;
/// The zero bytes between the indexed header and the source-relation
/// reference in the known form of the record.
const PREFIX_ZEROS: std::ops::Range<usize> = prefix::ZERO_RUN..prefix::SOURCE_RELATION_REFERENCE;
/// Most notes of one kind that each name their record.
// resource-cap: MAX_REMOVE_NOTES = 4
const MAX_REMOVE_NOTES: usize = 64;

/// A `RemoveInstance` record.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoveRecord {
    /// Name of the Design stream.
    entry: String,
    entity: u64,
    /// Offset of the record in the stream, when the record index has it.
    offset: Option<usize>,
}

impl RemoveRecord {
    fn note(&self, code: F3dLossCode, text: impl std::fmt::Display) -> LossNote {
        self.placed(code.note(format!("{self}: {text}")))
    }

    /// `note` at the position of the record.
    fn placed(&self, note: LossNote) -> LossNote {
        let position = StreamName::try_from(self.entry.clone())
            .ok()
            .zip(self.offset);
        match position {
            Some((stream, offset)) => note.with_provenance(SourceProvenance::in_stream(
                "f3d",
                stream,
                u64_from_index(offset),
            )),
            None => note,
        }
    }

    /// The note of a record without the specified form.
    fn unread(&self) -> LossNote {
        self.note(
            F3dLossCode::RemovedOccurrenceNative,
            "the record or its occurrence relation is not registered or does not have a form that the decoder reads; no occurrence is stated as suppressed for it.",
        )
    }
}

impl std::fmt::Display for RemoveRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "RemoveInstance record {} of {}",
            self.entity, self.entry
        )
    }
}

/// A Remove and the placement carrier of its selected occurrences.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedRemove {
    record: RemoveRecord,
    /// Native scope of the Design stream.
    stream: String,
    /// Record index of the placement carrier.
    target: u32,
    /// No decoded timeline lists the Remove, and a timeline of the stream is
    /// not decoded.
    timeline_unread: bool,
    /// The serializer generation of the stream and the versions of the record
    /// type and of the base types select a form that the decoder assumes.
    form_assumed: bool,
    /// Other bytes than those of the known form stand before the
    /// source-relation reference.
    prefix_assumed: bool,
}

/// What a note says beyond its loss code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    TailAssumed,
    InactiveFormAssumed,
    MovedAssumed,
    Suppressed {
        path_assumed: bool,
        timeline_assumed: bool,
        form_assumed: bool,
        prefix_assumed: bool,
        stated_before: bool,
    },
    Unread,
    Moved,
    Unlisted,
    RolledBackBeforeBuilt,
    RolledBackUnplaced,
    RootInstance,
    NoOccurrence,
}

/// Notes of which at most [`MAX_REMOVE_NOTES`] name their record.
#[derive(Debug, Default, PartialEq)]
struct CappedNotes {
    named: Vec<LossNote>,
    /// The first further note of each loss code and reason, and the count of
    /// the further records that give it.
    further: Vec<(Reason, LossNote, u64)>,
}

impl CappedNotes {
    fn push(&mut self, note: LossNote, reason: Reason) {
        if self.named.len() < MAX_REMOVE_NOTES {
            self.named.push(note);
        } else if let Some((_, _, count)) = self
            .further
            .iter_mut()
            .find(|(other, first, _)| *other == reason && first.code == note.code)
        {
            if let Some(next) = count.checked_add(1) {
                *count = next;
            }
        } else {
            self.further.push((reason, note, 1));
        }
    }

    fn into_losses(self) -> impl Iterator<Item = LossNote> {
        let further = self.further.into_iter().map(|(_, mut first, count)| {
            first.message = format!(
                "{count} more RemoveInstance record(s) give this loss; the first of them: {}",
                first.message
            );
            first.with_count(count)
        });
        self.named.into_iter().chain(further)
    }
}

/// The standalone Removes of a design.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Removals {
    applied: Vec<ResolvedRemove>,
    inactive: Vec<ResolvedRemove>,
    /// The `RemoveInstance` records that suppress no occurrence and whose
    /// state is not read as inactive or contradicts their timeline.
    native: CappedNotes,
    /// The assumptions under which an item tail is read.
    assumed: CappedNotes,
}

/// The declared occurrences selected by each Remove item, by stream and record.
#[derive(Debug, Default)]
pub(crate) struct RemovalTargets(pub(crate) BTreeMap<(String, u64), Vec<OccurrenceId>>);

impl RemovalTargets {
    /// Add the targets of `other` under the identities that `map` gives. Two
    /// targets that take one identity are one target.
    pub(crate) fn extend_mapped(
        &mut self,
        other: &Self,
        map: impl Fn(&str) -> String,
    ) -> Result<(), CodecError> {
        for ((stream, record), occurrences) in &other.0 {
            let mut mapped = Vec::with_capacity(occurrences.len());
            for id in occurrences {
                let id = OccurrenceId::mint(map(id.as_str())).map_err(CodecError::malformed)?;
                if !mapped.contains(&id) {
                    mapped.push(id);
                }
            }
            self.0.insert((map(stream), *record), mapped);
        }
        Ok(())
    }
}

/// Read each standalone Remove of the Design streams.
pub(crate) fn decode_removals(
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> Result<Removals, CodecError> {
    let mut out = Removals::default();
    let mut found = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = super::meta::metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let removals = remove_records(&meta);
        if !removals.is_empty() {
            let magic = scan.serializer_magic(&entry.name)?;
            found.push((entry, meta, magic, removals));
        }
    }
    if found.is_empty() {
        return Ok(out);
    }
    let mut stated = StreamScopes::by_stream(scopes, timelines);
    for (entry, meta, magic, removals) in found {
        let scope = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let stream = StreamRemovals {
            bytes: scan.entry_bytes(&entry.name)?,
            meta: &meta,
            entry: &entry.name,
            stated: stated.remove(scope.as_str()).unwrap_or_default(),
            scope: &scope,
            magic,
        };
        stream.read(&removals, &mut out)?;
    }
    Ok(out)
}

/// The records that a type-table row of `meta` registers as `RemoveInstance`.
fn remove_records(meta: &MetaStream) -> BTreeSet<u64> {
    registered(meta, REMOVE_INSTANCE_TYPE_GUID).collect()
}

/// The records that the type-table rows of `meta` with the type `guid`
/// register.
fn registered<'a>(meta: &'a MetaStream, guid: &'a str) -> impl Iterator<Item = u64> + 'a {
    meta.types
        .iter()
        .filter(move |row| row.is_type(guid))
        .flat_map(|row| row.entities.values().copied())
}

/// What the timelines tell of the items after a rolled-back item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Following {
    /// Each later item is rolled back.
    #[default]
    RolledBack,
    /// No later item is known to be built, and the flag of a later one is not
    /// read.
    Unread,
    /// A later item is built.
    Built,
}

/// What the scopes and the timelines of a stream state about its
/// `RemoveInstance` records.
#[derive(Default)]
struct StreamScopes {
    /// The records that a `CutPaste` states.
    cut: BTreeSet<u64>,
    /// The `CutPaste` scopes that do not state their removal.
    partial: BTreeSet<u64>,
    /// The other decoded scopes of the paste type.
    pasted: BTreeSet<u64>,
    /// The rolled-back flag of each item that stores one.
    rolled_back: HashMap<u64, bool>,
    /// What follows each item of the decoded timelines.
    items: HashMap<u64, Following>,
    /// How many timelines are decoded.
    timelines: usize,
}

impl StreamScopes {
    /// The statements by the native scope of their stream.
    fn by_stream<'a>(
        scopes: &'a [DesignParameterScope],
        timelines: &'a [DesignFeatureTimeline],
    ) -> HashMap<&'a str, Self> {
        let mut out = HashMap::<_, Self>::new();
        for scope in scopes {
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&scope.id) else {
                continue;
            };
            let stated = out.entry(stream).or_default();
            if let Some(flags) = scope.tail_flags {
                stated
                    .rolled_back
                    .insert(u64::from(scope.record_index), flags.rolled_back);
            }
            let record = u64::from(scope.record_index);
            match scope.kind_name() {
                "CutPaste" => {}
                "CopyPaste" => {
                    stated.pasted.insert(record);
                    continue;
                }
                _ => continue,
            }
            match scope.occurrence_transfer.as_ref().map(|cut| &cut.source) {
                Some(DesignOccurrenceTransferSource::Cut {
                    removal_record_index,
                    ..
                }) => {
                    stated.cut.insert(u64::from(*removal_record_index));
                    stated.pasted.insert(record);
                }
                _ => {
                    stated.partial.insert(record);
                }
            }
        }
        for timeline in timelines {
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(timeline.id()) else {
                continue;
            };
            let stated = out.entry(stream).or_default();
            let items = timeline.frame().items().iter().map(|item| item.value);
            for item in items.clone() {
                if let Some(flags) = timeline.item_tail(item) {
                    stated.rolled_back.entry(item).or_insert(flags.rolled_back);
                }
            }
            stated.list(items);
        }
        out
    }

    /// Add the items of one timeline in their order.
    fn list(&mut self, items: impl Iterator<Item = u64>) {
        let run = items.collect::<Vec<_>>();
        let mut later = Following::default();
        for item in run.into_iter().rev() {
            let flag = self.rolled_back.get(&item).copied();
            let following = self.items.entry(item).or_default();
            *following = later.max(*following);
            later = later.max(match flag {
                Some(false) => Following::Built,
                Some(true) => Following::RolledBack,
                None => Following::Unread,
            });
        }
        if let Some(next) = self.timelines.checked_add(1) {
            self.timelines = next;
        }
    }

    /// Why the timelines do not support the state of the Remove `entity`,
    /// which is not suppressed. `timeline_unread` when a timeline of the
    /// stream is not decoded.
    fn refuse(
        &self,
        entity: u64,
        rolled_back: bool,
        timeline_unread: bool,
    ) -> Option<(Reason, &'static str)> {
        let unplaced = (
            Reason::RolledBackUnplaced,
            "the record is rolled back, and its timeline is not decoded or does not tell for each item after it whether that item is built (open item DR-523); no occurrence is stated as suppressed for it.",
        );
        match (self.items.get(&entity), rolled_back) {
            (None, true) => timeline_unread.then_some(unplaced),
            (None, false) => (!timeline_unread).then_some((
                Reason::Unlisted,
                "no timeline of the stream lists the record; no occurrence is stated as suppressed for it.",
            )),
            (Some(Following::Built), true) => Some((
                Reason::RolledBackBeforeBuilt,
                "the record is rolled back and a built item follows it in its timeline (open item DR-523); no occurrence is stated as suppressed for it.",
            )),
            (Some(Following::Unread), true) => Some(unplaced),
            (Some(Following::RolledBack), true) | (Some(_), false) => None,
        }
    }
}

/// One Design stream whose standalone Removes are read.
struct StreamRemovals<'a> {
    bytes: &'a [u8],
    meta: &'a MetaStream,
    entry: &'a str,
    /// Native scope of the stream.
    scope: &'a str,
    stated: StreamScopes,
    /// The serializer magic of the stream.
    magic: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RecordKind {
    Remove,
    Relation,
}

impl RecordKind {
    /// The kind that the type-table row `row` registers.
    fn of(row: &SegmentTypeData) -> Option<Self> {
        if REMOVE_INSTANCE_VERSIONS
            .into_iter()
            .any(|version| supported(row, REMOVE_INSTANCE_TYPE_GUID, TIMELINE_ITEM_BASE, version))
        {
            Some(Self::Remove)
        } else if supported(row, DERIVED_INSTANCE_RELATION_TYPE_GUID, RELATION_BASE, 0) {
            Some(Self::Relation)
        } else {
            None
        }
    }
}

/// A record that one type-table row registers and its indexed header selects.
struct RegisteredRecord<'a> {
    /// The class members, without the paired header.
    members: &'a [u8],
    /// The version of the type-table row.
    version: u32,
    /// The owner collection that the paired header names.
    owner: u64,
}

impl<'a> StreamRemovals<'a> {
    /// Read the records `removals`, which [`remove_records`] gives.
    fn read(&self, removals: &BTreeSet<u64>, out: &mut Removals) -> Result<(), CodecError> {
        let index = readable(RecordIndex::new(self.bytes, self.meta))?;
        let starts = index
            .iter()
            .flat_map(RecordIndex::frames)
            .filter(|frame| removals.contains(&frame.entity_id))
            .map(|frame| (frame.entity_id, frame.start))
            .collect::<HashMap<_, _>>();
        let records = index.map_or_else(HashMap::new, |index| self.records(&index));
        let form = ItemForm::of(self.meta);
        let timelines = self
            .meta
            .types
            .iter()
            .filter(|row| row.is_type(super::meta::FEATURE_TIMELINE_TYPE_GUID))
            .map(|row| row.entities.len())
            .sum::<usize>();
        let timeline_unread = self.stated.timelines < timelines;
        let mut moved = Vec::new();
        for &entity in removals.difference(&self.stated.cut) {
            let record = RemoveRecord {
                entry: self.entry.to_owned(),
                entity,
                offset: starts.get(&entity).copied(),
            };
            let removal = records
                .get(&(RecordKind::Remove, entity))
                .and_then(|record| Some((read_removal(record.members, form)?, record)));
            let Some((removal, stored)) = removal else {
                out.native.push(record.unread(), Reason::Unread);
                continue;
            };
            let form_assumed = self.magic != MODERN_SERIALIZER_MAGIC
                || (stored.version, form) != (3, Some(ItemForm::Marked));
            let mut prefix_assumed = false;
            let (state, target) = match removal {
                Removal::Moved => {
                    moved.push(record);
                    continue;
                }
                Removal::Inactive {
                    state,
                    relation,
                    form,
                } => {
                    if let Some(target) = relation
                        .and_then(|relation| carrier(&records, relation, form, stored.owner))
                    {
                        out.inactive.push(ResolvedRemove {
                            record: record.clone(),
                            stream: self.scope.to_owned(),
                            target,
                            timeline_unread: false,
                            form_assumed,
                            prefix_assumed: false,
                        });
                    }
                    (state, None)
                }
                Removal::Applied {
                    relation,
                    form,
                    state,
                    other_prefix,
                } => {
                    prefix_assumed = other_prefix;
                    let Some(target) = carrier(&records, relation, form, stored.owner) else {
                        out.native.push(record.unread(), Reason::Unread);
                        continue;
                    };
                    (state, Some(target))
                }
            };
            if !state.suppressed() {
                if let Some((reason, text)) =
                    self.stated
                        .refuse(entity, state.rolled_back, timeline_unread)
                {
                    let note = record.note(F3dLossCode::RemovedOccurrenceNative, text);
                    out.native.push(note, reason);
                    continue;
                }
            }
            for note in tail_flag_assumption_notes(&state, &record.to_string(), false) {
                out.assumed.push(record.placed(note), Reason::TailAssumed);
            }
            let Some(target) = target else {
                if form_assumed {
                    let note = record.note(
                        F3dLossCode::RemovedOccurrenceAssumed,
                        format_args!("the Remove is read as not applied, and no occurrence is stated as suppressed for it.{FORM_ASSUMED}"),
                    );
                    out.assumed.push(note, Reason::InactiveFormAssumed);
                }
                continue;
            };
            out.applied.push(ResolvedRemove {
                record,
                stream: self.scope.to_owned(),
                target,
                timeline_unread: timeline_unread && !self.stated.items.contains_key(&entity),
                form_assumed,
                prefix_assumed,
            });
        }
        // Each CutPaste scope without a decoded removal can be the scope of one
        // record, and a scope that is not decoded can be one.
        let open = registered(self.meta, PASTE_TYPE)
            .filter(|record| !self.stated.pasted.contains(record))
            .chain(self.stated.partial.iter().copied())
            .collect::<BTreeSet<_>>();
        if moved.len() > open.len() {
            for record in moved {
                out.native.push(record.note(
                    F3dLossCode::RemovedOccurrenceNative,
                    "its occurrence key is not null, as in the removal half of a CutPaste, and no decoded CutPaste scope of the stream states it; no occurrence is stated as suppressed for it.",
                ), Reason::Moved);
            }
        } else {
            for record in moved {
                out.assumed.push(record.note(
                    F3dLossCode::RemovedOccurrenceAssumed,
                    "its occurrence key is not null, and the record is assumed to be the removal half of a CutPaste scope that the decoder does not read or reads without its removal (open item DR-4344); no occurrence is stated as suppressed for it.",
                ), Reason::MovedAssumed);
            }
        }
        Ok(())
    }

    /// The Remove and relation records of the stream by kind and entity id. A record
    /// that two rows register, whose header selects another row, or whose
    /// paired header names no owner collection, is absent.
    fn records(&self, index: &RecordIndex<'a>) -> HashMap<(RecordKind, u64), RegisteredRecord<'a>> {
        let row_of = self.meta.registrations();
        let mut out = HashMap::new();
        for frame in index.frames() {
            let entity = frame.entity_id;
            let Some(row) = row_of.get(&entity).copied().flatten() else {
                continue;
            };
            let Some(kind) = RecordKind::of(&self.meta.types[row]) else {
                continue;
            };
            let Some(record) = index.record(entity, row) else {
                continue;
            };
            let owner = self.owner(&record.frame).filter(|owner| {
                row_of
                    .get(owner)
                    .copied()
                    .flatten()
                    .is_some_and(|row| self.meta.types[row].is_type(OWNER_TYPE))
            });
            if let Some(owner) = owner {
                out.insert(
                    (kind, entity),
                    RegisteredRecord {
                        members: record.members,
                        version: record.design_type.version,
                        owner,
                    },
                );
            }
        }
        out
    }

    /// The owner collection that the paired header of `frame` names.
    fn owner(&self, frame: &PrimaryRecordFrame) -> Option<u64> {
        let (owner, inline) = super::scopes::component_context::paired_owner_reference(
            self.bytes.get(..frame.end)?,
            frame.member_end,
            u32::try_from(frame.entity_id).ok()?,
        )?;
        inline
            .is_none_or(|guid| guid.eq_ignore_ascii_case(OWNER_TYPE))
            .then_some(owner)
    }
}

/// The placement carrier that the relation `index` names. The relation has
/// the owner collection `owner` of its Remove.
fn carrier(
    records: &HashMap<(RecordKind, u64), RegisteredRecord<'_>>,
    index: u64,
    form: ItemForm,
    owner: u64,
) -> Option<u32> {
    let relation = records
        .get(&(RecordKind::Relation, index))
        .filter(|record| record.owner == owner)?;
    let (target, type_guid) = settled_step(relation.members, form)?.carrier;
    type_guid
        .is_none_or(|guid| guid.eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID))
        .then(|| u32::try_from(target).ok())?
}

/// The effect of a `RemoveInstance` record on the current design state.
#[derive(Debug, PartialEq)]
enum Removal {
    /// The removal half of a `CutPaste`: its occurrence key is not null.
    Moved,
    /// A Remove that is suppressed or stands after the rollback marker.
    Inactive {
        state: DesignScopeTailFlags,
        relation: Option<u64>,
        form: ItemForm,
    },
    /// A Remove of the occurrence that the relation names.
    Applied {
        relation: u64,
        /// The form of the relation and of the item tail.
        form: ItemForm,
        state: DesignScopeTailFlags,
        /// Other bytes than [`PREFIX_ZEROS`] stand between the indexed header
        /// and the reference.
        other_prefix: bool,
    },
}

/// The occurrence key of a `RemoveInstance` record and the members that follow
/// it.
pub(super) struct RemovalKey<'a> {
    /// The source-relation reference ends here.
    pub(super) at: usize,
    pub(super) key: Utf16View<'a>,
    /// The item tail starts here.
    pub(super) kind_end: usize,
}

impl RemovalKey<'_> {
    /// The relation that the reference before the key of `record` names, and
    /// whether [`PREFIX_ZEROS`] alone stand before that reference. `typed`
    /// admits a reference that states its type.
    pub(super) fn source_relation(&self, record: &[u8], typed: bool) -> Option<(u64, bool)> {
        [PLAIN_REFERENCE_LEN, TYPED_LOCAL_REFERENCE_LEN]
            .into_iter()
            .take(if typed { 2 } else { 1 })
            .find_map(|width| {
                let start = self.at.checked_sub(width)?;
                let mut at = start;
                let (relation, inline) = take_reference(record, &mut at)?.into_local()?;
                (at == self.at
                    && inline.is_none_or(|guid| {
                        guid.eq_ignore_ascii_case(DERIVED_INSTANCE_RELATION_TYPE_GUID)
                    }))
                .then(|| {
                    let known = start == PREFIX_ZEROS.end && zeros_in(record, PREFIX_ZEROS);
                    (relation, known)
                })
            })
    }
}

/// Read the occurrence key of a `RemoveInstance` record without its paired
/// header. The key, seven zero bytes, the history state and the localized item
/// kind are contiguous, and the record has one such run.
pub(super) fn removal_key(record: &[u8]) -> Option<RemovalKey<'_>> {
    let length = 36_u32.to_le_bytes();
    let mut keys = memchr::memmem::find_iter(record, &length).filter_map(|key_at| {
        let (key, zeros_at) = lp_utf16_bounded_view(record, key_at, 36..=36, Utf16Controls::Allow)?;
        let history_at = zeros_at.checked_add(KEY_ZEROS)?;
        let kind_delta = run::KIND_LENGTH.checked_sub(run::HISTORY_STATE)?;
        let kind_at = history_at.checked_add(kind_delta)?;
        if !key.is_guid_hyphenated() || record.get(zeros_at..history_at)? != [0; KEY_ZEROS] {
            return None;
        }
        let (_, kind_end) = lp_utf16_bounded_view(record, kind_at, 1..=64, Utf16Controls::Reject)?;
        Some(RemovalKey {
            at: key_at,
            key,
            kind_end,
        })
    });
    let key = keys.next()?;
    keys.next().is_none().then_some(key)
}

/// Read a `RemoveInstance` record without its paired header. The relation
/// reference stands before the occurrence key, and the item tail ends the
/// record. `form` is the form of the item tail, when the stream states one.
fn read_removal(record: &[u8], form: Option<ItemForm>) -> Option<Removal> {
    let removal = removal_key(record)?;
    if !removal.key.chars().eq(NULL_KEY.chars()) {
        return Some(Removal::Moved);
    }
    let form = form?;
    let state = item_tail_flags(record, removal.kind_end, record.len(), form)?;
    let relation = removal.source_relation(record, form == ItemForm::Unslotted);
    if state.suppressed() || state.rolled_back {
        return Some(Removal::Inactive {
            state,
            relation: relation.map(|(relation, _)| relation),
            form,
        });
    }
    let (relation, known_prefix) = relation?;
    Some(Removal::Applied {
        relation,
        form,
        state,
        other_prefix: !known_prefix,
    })
}

/// What the losses say of a form that the decoder assumes.
const FORM_ASSUMED: &str = " The serializer generation of the stream and the versions of the record type and of its base types are assumed to select the forms of the item tail and of the source relation that the decoder reads (open item DR-4344).";

/// The occurrences of one placement carrier that a Remove names.
#[derive(Default)]
struct Removed {
    /// The carrier is a root instance of the stream.
    root: bool,
    /// The positions of the other occurrences.
    positions: Vec<usize>,
    /// How many of them stand below the root component.
    inner: usize,
    /// How many of them no other operation states as suppressed, until the
    /// first Remove of the carrier takes them.
    own: usize,
}

/// Take each occurrence that an applied Remove names out of the product, and
/// return the losses of the Removes.
pub(crate) fn apply_removals(
    occurrences: &mut [Occurrence],
    parents_of: &BTreeMap<OccurrenceId, OccurrenceId>,
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    removals: Removals,
    components: &BTreeMap<String, super::components::StreamComponents>,
    targets: &mut RemovalTargets,
) -> Vec<LossNote> {
    let Removals {
        applied,
        inactive,
        mut native,
        assumed,
    } = removals;
    if applied.is_empty() && inactive.is_empty() {
        return [assumed, native]
            .into_iter()
            .flat_map(CappedNotes::into_losses)
            .collect();
    }
    let removed = applied
        .iter()
        .chain(&inactive)
        .map(|entry| (entry.stream.as_str(), entry.target))
        .collect::<BTreeSet<_>>();
    let paths = removed
        .iter()
        .map(|(stream, target)| CarrierPath {
            stream,
            carriers: std::slice::from_ref(target),
        })
        .collect::<Vec<_>>();
    let roots = stream_roots(occurrences, components);
    let mut placed = paths.iter().map(|_| Removed::default()).collect::<Vec<_>>();
    occurrences_of_paths(
        occurrences,
        parents_of,
        carriers,
        references,
        &paths,
        components,
        |position, path, _| {
            if roots.contains_key(&occurrences[position].id) {
                placed[path].root = true;
            } else {
                let removed = &mut placed[path];
                removed.positions.push(position);
                let occurrence = &occurrences[position];
                if let Some(next) = removed.inner.checked_add(usize::from(
                    parents_of
                        .get(&occurrence.id)
                        .is_some_and(|parent| !roots.contains_key(parent)),
                )) {
                    removed.inner = next;
                }
                if let Some(next) = removed
                    .own
                    .checked_add(usize::from(occurrence.suppressed != Some(true)))
                {
                    removed.own = next;
                }
            }
        },
    );
    let mut placed = removed.into_iter().zip(placed).collect::<BTreeMap<_, _>>();
    for remove in applied.iter().chain(&inactive) {
        if let Some(removed) = placed.get(&(remove.stream.as_str(), remove.target)) {
            let occurrences = removed
                .positions
                .iter()
                .filter_map(|position| {
                    occurrences
                        .get(*position)
                        .map(|occurrence| occurrence.id.clone())
                })
                .collect::<Vec<_>>();
            targets
                .0
                .insert((remove.stream.clone(), remove.record.entity), occurrences);
        }
    }
    let mut suppressed = CappedNotes::default();
    for remove in &applied {
        let target = remove.target;
        let Some(removed) = placed.get_mut(&(remove.stream.as_str(), target)) else {
            continue;
        };
        if removed.positions.is_empty() {
            let (reason, text) = if removed.root {
                (
                    Reason::RootInstance,
                    "is a root instance of the stream, which is not stated as suppressed.",
                )
            } else {
                (
                    Reason::NoOccurrence,
                    "is bound to no neutral occurrence; no occurrence is stated as suppressed.",
                )
            };
            native.push(
                remove.record.note(
                    F3dLossCode::RemovedOccurrenceNative,
                    format_args!("the placement carrier {target} {text}"),
                ),
                reason,
            );
            continue;
        }
        let own = std::mem::take(&mut removed.own);
        let path_assumed = removed.inner;
        let mut assumption = if path_assumed == 0 {
            String::new()
        } else {
            format!(
                " {path_assumed} of its occurrence record(s) stand in a component below the root component, and an operation table can store an occurrence path for the Remove; the path is not read, and the Remove is assumed to act on every placement of that component (open item DR-4344)."
            )
        };
        if remove.timeline_unread {
            assumption.push_str(" A timeline of the stream is not decoded; the Remove is read as an item that it lists.");
        }
        if remove.form_assumed {
            assumption.push_str(FORM_ASSUMED);
        }
        if remove.prefix_assumed {
            assumption.push_str(" The record does not store 22 zero bytes alone between its indexed header and its source-relation reference; the reference that ends before the occurrence key is assumed to be that reference (open item DR-4344).");
        }
        let count = removed.positions.len();
        let effect = if own == count {
            format!("{count} occurrence record(s) of it are stated as suppressed")
        } else {
            format!("{own} of its {count} occurrence record(s) are stated as suppressed for this Remove, and the others are stated so for another operation")
        };
        let code = if assumption.is_empty() {
            F3dLossCode::RemovedOccurrenceSuppressed
        } else {
            F3dLossCode::RemovedOccurrenceAssumed
        };
        suppressed.push(remove.record.note(
            code,
            format_args!(
                "the Remove takes the occurrence of the placement carrier {target} out of the design; {effect}, and no neutral operation states the Remove.{assumption}"
            ),
        ), Reason::Suppressed {
            path_assumed: path_assumed != 0,
            timeline_assumed: remove.timeline_unread,
            form_assumed: remove.form_assumed,
            prefix_assumed: remove.prefix_assumed,
            stated_before: own != count,
        });
    }
    for remove in &applied {
        if let Some(removed) = placed.get(&(remove.stream.as_str(), remove.target)) {
            for position in &removed.positions {
                if let Some(occurrence) = occurrences.get_mut(*position) {
                    occurrence.suppressed = Some(true);
                }
            }
        }
    }
    [assumed, suppressed, native]
        .into_iter()
        .flat_map(CappedNotes::into_losses)
        .collect()
}

#[cfg(test)]
mod tests;
