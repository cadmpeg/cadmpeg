// SPDX-License-Identifier: Apache-2.0
//! The timelines of a Fusion design as ordered containers (§5.2), and one
//! feature per timeline item.
//!
//! The feature of an item is the feature of the scope that is the item's
//! record, else of the scope that the stream's authored order places at the
//! item's position: an object's owned `Base Feature` scope takes the object's
//! position, and a `JointOrigin` scope takes the position of the `Assemble`
//! envelope bound to it. A linked scope that is no item and that repeats the
//! operation of an item in another component is a member of its own before the
//! item that follows it, with the name, the suppression and the rolled-back
//! flag of the item that links it. An item with no such
//! scope is a feature of the family its record type establishes, or a native
//! feature named by that type. A timeline group item is no feature: each
//! group is a folder over the run of its member items.
//!
//! The rolled-back flags of the items' scope tails place the rollback marker
//! of a timeline before its first rolled-back item. A timeline whose items
//! carry no rolled-back flag is built through its last item.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, TimelineMarker};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::IdentityKeyTail;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;

use super::operation::{self, Family};
use crate::design::feature_project::scope_order::{timeline_item_ordinals, TimelineRun};
use crate::design::features::Feature as Stored;
use crate::ids::{document_prefix, native_stream};
use crate::loss::F3dLossCode;
use crate::records::entity_header::{DesignFeatureTimeline, SegmentType};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};
use crate::records::feature::timeline_group::DesignTimelineGroup;

/// The containers and features of one document's timelines.
#[derive(Default)]
pub(super) struct Projected {
    /// One ordered timeline per timeline record that lists an item, in
    /// stream and `MetaStream` order, with the timelines of a flat pattern
    /// after those of the design.
    pub(super) containers: Vec<Container>,
    /// The features of the items, in member order.
    pub(super) features: Vec<Feature>,
    /// The stream and scope record of the item of each feature.
    pub(super) items: BTreeMap<FeatureId, (String, u64)>,
}

impl Projected {
    /// Keep the authored order and the built prefix of the delivered joints.
    /// Returns whether this removed any modeling features.
    pub(super) fn retain_assembly(&mut self) -> bool {
        let count = self.features.len();
        self.features.retain(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Joint(_) | FeatureOperation::RigidGroup(_)
            )
        });

        let kept = self.features.iter().map(|f| &f.id).collect::<HashSet<_>>();
        for container in &mut self.containers {
            let keep = |member: &Member| matches!(member, Member::Feature(id) if kept.contains(id));
            match container {
                Container::Ordered {
                    members,
                    rollback,
                    folders,
                    ..
                } => {
                    if let Some(Rollback::Before(marker)) = rollback {
                        *rollback = Some(
                            members
                                .iter()
                                .skip_while(|m| *m != marker)
                                .find(|m| keep(m))
                                .cloned()
                                .map_or(Rollback::End, Rollback::Before),
                        );
                    }
                    (*folders, _) = Folder::keep_members(folders.iter(), members.iter().map(keep));
                    members.retain(keep);
                }
                Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                    members.retain(keep);
                }
            }
        }
        count != self.features.len()
    }

    pub(super) fn roots(&self) -> Vec<ContainerId> {
        let nested = self
            .containers
            .iter()
            .flat_map(|container| match container {
                Container::Ordered { members, .. } => members.iter().collect::<Vec<_>>(),
                Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                    members.iter().collect()
                }
            })
            .filter_map(|member| match member {
                Member::Container(id) => Some(id),
                Member::Feature(_) => None,
            })
            .collect::<HashSet<_>>();
        self.containers
            .iter()
            .filter(|container| !nested.contains(container.id()))
            .map(|container| container.id().clone())
            .collect()
    }
}

/// The timeline containers and item features of every document of the
/// decode, keyed by the document's identity prefix (empty for the root
/// document, the definition key and `@` for a referenced design). A timeline
/// whose rollback marker the flags leave open charges a loss to `losses`.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    stored: &[Stored<'_>],
    scopes: &[DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    types: &[SegmentType],
    groups: &[DesignTimelineGroup],
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, Projected>, CodecError> {
    let mut streams = BTreeMap::<(bool, &str), Vec<&DesignFeatureTimeline>>::new();
    for timeline in timelines {
        if let Some(stream) = native_stream(timeline.id()) {
            streams
                .entry((crate::ids::is_flat_pattern_stream(stream), stream))
                .or_default()
                .push(timeline);
        }
    }
    let mut scopes_of = HashMap::<&str, Vec<&DesignParameterScope>>::new();
    for scope in scopes {
        if let Some(stream) = native_stream(&scope.id) {
            scopes_of.entry(stream).or_default().push(scope);
        }
    }
    let mut stored_of = HashMap::<&str, Vec<&Stored<'_>>>::new();
    for feature in stored {
        if let Some(stream) = native_stream(&feature.scope.id) {
            stored_of.entry(stream).or_default().push(feature);
        }
    }
    let mut groups_of = HashMap::<&str, Vec<&DesignTimelineGroup>>::new();
    for group in groups {
        if let Some(stream) = native_stream(&group.id) {
            groups_of.entry(stream).or_default().push(group);
        }
    }
    for groups in groups_of.values_mut() {
        groups.sort_by_key(|group| group.record_index);
    }
    let mut documents = BTreeMap::<String, Projected>::new();
    for ((_, stream), mut records) in streams {
        records.sort_by_key(|timeline| timeline.source_ordinal);
        let item_types = ItemTypes::new(types, stream);
        let stream_groups = groups_of.get(stream).map_or(&[][..], Vec::as_slice);
        let run = records
            .iter()
            .flat_map(|timeline| timeline.frame().items().iter().map(|item| item.value))
            .collect::<Vec<_>>();
        let order = StreamOrder::new(
            stored_of.get(stream).map_or(&[], Vec::as_slice),
            scopes_of.get(stream).map_or(&[], Vec::as_slice),
            &run,
        );
        for timeline in records {
            let items = timeline.frame().items();
            if items.is_empty() {
                continue;
            }
            let projected = documents
                .entry(document_prefix(stream).to_owned())
                .or_default();
            let mut members = Vec::with_capacity(items.len());
            let mut rolled_back = Vec::with_capacity(items.len());
            let mut positions = HashMap::<u64, (usize, usize)>::new();
            let mut states = HashMap::<u64, (Option<Dimension<bool>>, Option<bool>)>::new();
            let mut before = None;
            let entries = order.entries(&items.iter().map(|item| item.value).collect::<Vec<_>>());
            for entry in entries {
                ctx.charge_entities(1, "project F3D v11 timeline item")?;
                let record = entry.record();
                if matches!(entry, Entry::Item(_)) && item_types.is_group(record) {
                    continue;
                }
                let scope = order.scope(record);
                let stored = match entry {
                    Entry::Follower(record) => order.features.get(&record).copied(),
                    Entry::Item(record) => order.feature(record),
                };
                let tail = timeline.item_tail(record);
                let mut feature = match entry {
                    Entry::Follower(record) => match order.features.get(&record) {
                        Some(stored) => resolved_item(stored),
                        None => continue,
                    },
                    Entry::Item(record) => match order.feature(record) {
                        Some(stored) => resolved_item(stored),
                        None => {
                            unprojected_item(stream, timeline, record, &item_types, scope, losses)
                        }
                    },
                };
                if let Some(tail) = tail {
                    losses.extend(tail.assumption_notes(
                        &format!("feature {}", feature.id),
                        scope.is_some_and(DesignParameterScope::commits_no_history_state),
                    ));
                    if let Some(suppressed) =
                        tail_suppression(tail, scope, stored.map(|stored| stored.scope).or(scope))
                    {
                        feature.suppressed = Some(Dimension::Literal(suppressed));
                    }
                }
                let mut after_marker = scope
                    .and_then(|scope| scope.tail_flags)
                    .or_else(|| tail.copied())
                    .map(|flags| flags.rolled_back);
                match entry {
                    Entry::Item(record) => {
                        positions.insert(record, (members.len(), members.len()));
                        states.insert(record, (feature.suppressed.clone(), after_marker));
                        before = Some(record);
                    }
                    Entry::Follower(record) => {
                        if let Some((suppressed, rolled)) =
                            order.leaders.get(&record).and_then(|item| states.get(item))
                        {
                            feature.suppressed.clone_from(suppressed);
                            after_marker = *rolled;
                        }
                        if let Some((_, last)) = before.and_then(|item| positions.get_mut(&item)) {
                            *last = members.len();
                        }
                    }
                }
                rolled_back.push(after_marker);
                members.push(Member::Feature(feature.id.clone()));
                let tail_key = stored.map_or_else(
                    || (stream.to_owned(), record),
                    |stored| {
                        (
                            native_stream(&stored.scope.id).unwrap_or(stream).to_owned(),
                            u64::from(stored.scope.record_index),
                        )
                    },
                );
                projected.items.insert(feature.id.clone(), tail_key);
                projected.features.push(feature);
            }
            ctx.charge_entities(1, "project F3D v11 timeline")?;
            let id = container_id(timeline.id());
            let rollback = rollback(&id, &members, &rolled_back, losses);
            let listed = items.iter().map(|item| item.value).collect::<HashSet<_>>();
            let folders = folders(&id, stream_groups, &positions, &listed, losses);
            projected.containers.push(Container::Ordered {
                name: None,
                id,
                kind: OrderedKind::Timeline,
                members,
                folders,
                rollback: Some(rollback),
                placement: None,
            });
        }
    }
    Ok(documents)
}

/// The rollback marker of the timeline `id` from the rolled-back flag of each
/// of its `members` (`None` where the flags are unread): before the first
/// rolled-back item after the last built item, else after the last item. The
/// marker is one position, so an unread item that a read built item follows
/// stands before it, and an unread item after that first rolled-back item
/// stands after it. A loss names a marker the flags leave open: a built item
/// after a rolled-back item, an unread item after the last read built item of
/// a timeline that no rolled-back item ends, or an unread item directly before
/// the first rolled-back item.
fn rollback(
    id: &ContainerId,
    members: &[Member],
    rolled_back: &[Option<bool>],
    losses: &mut Vec<LossNote>,
) -> Rollback {
    let built_through = rolled_back
        .iter()
        .rposition(|flag| *flag == Some(false))
        .map_or(0, |last| last + 1);
    let contradicted = rolled_back
        .iter()
        .take(built_through)
        .any(|flag| *flag == Some(true));
    if contradicted {
        losses.push(F3dLossCode::HistoryRollbackUnread.note(format!(
            "timeline {id}: a built item follows a rolled-back item; the last built item and the unread items directly after it are stated before the marker (open item DR-523)"
        )));
    }
    let Some(first) = rolled_back
        .iter()
        .skip(built_through)
        .position(|flag| *flag == Some(true))
        .map(|after| built_through + after)
    else {
        if built_through < rolled_back.len() && !contradicted {
            losses.push(F3dLossCode::HistoryRollbackUnread.note(format!(
                "timeline {id}: rollback marker not read; stated built through its last item"
            )));
        }
        return Rollback::End;
    };
    if first
        .checked_sub(1)
        .and_then(|previous| rolled_back.get(previous))
        == Some(&None)
    {
        losses.push(F3dLossCode::HistoryRollbackBoundUnread.note(format!(
            "timeline {id}: the item before the first rolled-back item is unread; the rollback marker can stand before it"
        )));
    }
    members
        .get(first)
        .cloned()
        .map_or(Rollback::End, Rollback::Before)
}

/// The folders of the timeline `id` whose members of each item record, the
/// item and the linked scopes that follow it, are the run `positions`: one per
/// group of `groups` whose members are items of this
/// timeline, outermost first. A group whose members are not one run of the
/// timeline, or whose run crosses the run of another group, charges a loss
/// and has no folder. A group that no item of the timeline (`listed`) names
/// charges the nesting assumption.
fn folders(
    id: &ContainerId,
    groups: &[&DesignTimelineGroup],
    positions: &HashMap<u64, (usize, usize)>,
    listed: &HashSet<u64>,
    losses: &mut Vec<LossNote>,
) -> Vec<Folder> {
    let mut runs = Vec::new();
    for group in groups {
        let placed = group
            .members
            .iter()
            .filter_map(|member| positions.get(&u64::from(*member)).copied())
            .collect::<Vec<_>>();
        let (Some(first), Some(last)) = (
            placed.iter().map(|(first, _)| *first).min(),
            placed.iter().map(|(_, last)| *last).max(),
        ) else {
            continue;
        };
        let held = placed
            .iter()
            .map(|(first, last)| last - first + 1)
            .sum::<usize>();
        let (Ok(first), Ok(last)) = (u32::try_from(first), u32::try_from(last)) else {
            continue;
        };
        if placed.len() != group.members.len()
            || usize::try_from(last - first).ok() != Some(held - 1)
        {
            losses.push(F3dLossCode::HistoryTimelineGroupUnread.note(format!(
                "timeline {id}: the members of group {} are no run of its items; they stand in no folder",
                group.record_index
            )));
            continue;
        }
        if !listed.contains(&u64::from(group.record_index)) {
            losses.push(F3dLossCode::HistoryTimelineGroupNestingAssumed.note(format!(
                "timeline {id}: group {} is no item; its folder is stated nested in the folder of its containing group",
                group.record_index
            )));
        }
        let name = (!group.label.trim().is_empty() && !group.label.chars().any(char::is_control))
            .then(|| group.label.clone());
        runs.push(Folder { name, first, last });
    }
    runs.sort_by_key(|folder| (folder.first, std::cmp::Reverse(folder.last)));
    let mut folders = Vec::<Folder>::with_capacity(runs.len());
    for folder in runs {
        if folders.iter().any(|kept| kept.crosses(&folder)) {
            losses.push(F3dLossCode::HistoryTimelineGroupUnread.note(format!(
                "timeline {id}: the group run {}..={} crosses another group run; it stands in no folder",
                folder.first, folder.last
            )));
            continue;
        }
        folders.push(folder);
    }
    folders
}

/// One entry of a timeline's member run: an item, or a linked scope that is no
/// item, which stands before the item that follows it.
enum Entry {
    Item(u64),
    Follower(u64),
}

impl Entry {
    fn record(&self) -> u64 {
        match self {
            Self::Item(record) | Self::Follower(record) => *record,
        }
    }
}

/// The scopes of one Design stream, their features, and the authored positions
/// of the stream's timeline items and the linked scopes that follow them.
struct StreamOrder<'a> {
    scopes: HashMap<u64, &'a DesignParameterScope>,
    /// The feature of each scope record.
    features: HashMap<u64, &'a Stored<'a>>,
    /// The position of each item or follower record.
    records: HashMap<u64, u64>,
    /// The item of each follower that repeats the operation of the item.
    leaders: HashMap<u64, u64>,
    /// The features placed at each position, in record order.
    placed: HashMap<u64, Vec<&'a Stored<'a>>>,
}

impl<'a> StreamOrder<'a> {
    /// The order of a stream that holds `stored` and `scopes` and whose
    /// timeline items are `run`.
    fn new(stored: &[&'a Stored<'a>], scopes: &[&'a DesignParameterScope], run: &[u64]) -> Self {
        let by_record = scopes
            .iter()
            .map(|scope| (scope.record_index, *scope))
            .collect::<HashMap<_, _>>();
        // A stream whose items state no order places no feature either.
        let TimelineRun {
            ordinals: records,
            leaders,
            ..
        } = timeline_item_ordinals(scopes, &by_record, run).unwrap_or_default();
        let records = beside_thread_companions(records, stored);
        let mut placed = HashMap::<u64, Vec<&Stored<'_>>>::new();
        let mut features = HashMap::new();
        for feature in stored.iter().copied() {
            features.insert(u64::from(feature.scope.record_index), feature);
            placed.entry(feature.ordinal).or_default().push(feature);
        }
        for placed in placed.values_mut() {
            placed.sort_unstable_by_key(|feature| feature.scope.record_index);
        }
        Self {
            scopes: scopes
                .iter()
                .map(|scope| (u64::from(scope.record_index), *scope))
                .collect(),
            features,
            records,
            leaders: leaders
                .into_iter()
                .map(|(record, item)| (u64::from(record), u64::from(item)))
                .collect(),
            placed,
        }
    }

    fn scope(&self, record: u64) -> Option<&'a DesignParameterScope> {
        self.scopes.get(&record).copied()
    }

    /// The feature of the item `record`: the feature of its scope, else the
    /// feature that the order places at its position.
    fn feature(&self, record: u64) -> Option<&'a Stored<'a>> {
        self.features.get(&record).copied().or_else(|| {
            self.placed
                .get(self.records.get(&record)?)?
                .first()
                .copied()
        })
    }

    /// The members of one timeline whose items are `items`: each item in run
    /// order, each follower before the first item that stands after it, and
    /// those after the last item at the end.
    fn entries(&self, items: &[u64]) -> Vec<Entry> {
        let listed = items.iter().copied().collect::<HashSet<_>>();
        let mut followers = self
            .records
            .iter()
            .filter(|(record, _)| !listed.contains(*record))
            .map(|(record, ordinal)| (*ordinal, *record))
            .collect::<Vec<_>>();
        followers.sort_unstable();
        let mut followers = followers.into_iter().peekable();
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            if let Some(at) = self.records.get(item) {
                while let Some((_, record)) = followers.next_if(|(ordinal, _)| ordinal < at) {
                    entries.push(Entry::Follower(record));
                }
            }
            entries.push(Entry::Item(*item));
        }
        entries.extend(followers.map(|(_, record)| Entry::Follower(record)));
        entries
    }
}

/// The positions of `records` among the features of `stored`: the thread
/// companion of a Hole takes a position of its own after the Hole and is no
/// item.
fn beside_thread_companions(
    records: HashMap<u64, u64>,
    stored: &[&Stored<'_>],
) -> HashMap<u64, u64> {
    let companions = stored
        .iter()
        .filter(|feature| !records.contains_key(&u64::from(feature.scope.record_index)))
        .filter(|feature| {
            feature
                .scope
                .thread_construction()
                .is_some_and(|thread| thread.form.hole_reference().is_some())
        })
        .map(|feature| feature.ordinal)
        .collect::<HashSet<_>>();
    let mut records = records.into_iter().collect::<Vec<_>>();
    records.sort_unstable_by_key(|(_, position)| *position);
    records
        .into_iter()
        .map(|(record, _)| record)
        .zip((0..).filter(|position| !companions.contains(position)))
        .collect()
}

/// The suppression that the item tail `tail` gives the feature of an item
/// whose own scope is `item` and whose feature has the scope `feature`. A
/// suppression that the item's scope stores, or that the active configuration
/// gives either scope, stands. Clear state bytes state none beside a feature
/// scope that stores its own, or for an `Assemble` feature, whose joint can
/// store another suppression.
fn tail_suppression(
    tail: &DesignScopeTailFlags,
    item: Option<&DesignParameterScope>,
    feature: Option<&DesignParameterScope>,
) -> Option<bool> {
    let stored = |scope: &DesignParameterScope| scope.stored_suppression().is_some();
    let configured = |scope: &DesignParameterScope| scope.configured_suppression.is_some();
    if item.is_some_and(stored) || item.into_iter().chain(feature).any(configured) {
        return None;
    }
    let suppressed = tail.suppressed();
    let joint = |scope: &DesignParameterScope| scope.kind() == DesignFeatureKind::Assemble;
    let kept = feature.is_some_and(|scope| stored(scope) || joint(scope));
    (suppressed || !kept).then_some(suppressed)
}

fn resolved_item(stored: &Stored<'_>) -> Feature {
    let family = operation::family(&stored.scope.kind());
    stated_item(stored, family_operation(family))
}

/// The member that `stored` states, with `operation`.
pub(super) fn stated_item(stored: &Stored<'_>, operation: FeatureOperation) -> Feature {
    Feature {
        unstated: None,
        id: stored.id.clone(),
        name: Some(stored.name.clone()),
        suppressed: Some(Dimension::Literal(stored.suppressed)),
        definition: definition(operation),
        placement: None,
        component: None,
        driven_by: None,
        native_ref: native_record_id(stored.scope.id.clone()),
    }
}

/// The type of a timeline item that removes an occurrence of a component.
const REMOVE_INSTANCE_TYPE: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";

/// The feature of an item that no feature of a scope states: its record type's
/// family, or a native operation named by that type, suppressed as its scope
/// states. A loss names the `Remove` of an occurrence, which has no neutral
/// operation.
fn unprojected_item(
    stream: &str,
    timeline: &DesignFeatureTimeline,
    record: u64,
    types: &ItemTypes<'_>,
    scope: Option<&DesignParameterScope>,
    losses: &mut Vec<LossNote>,
) -> Feature {
    let id = item_feature_id(stream, record);
    if let Some((scope, flags)) = scope.and_then(|scope| Some((scope, scope.tail_flags?))) {
        losses.extend(
            flags.assumption_notes(&format!("feature {id}"), scope.commits_no_history_state()),
        );
    }
    let guid = types.guid(record);
    if guid.is_some_and(|guid| guid.eq_ignore_ascii_case(REMOVE_INSTANCE_TYPE)) {
        losses.push(F3dLossCode::FeatureNativeValueOmitted.note(format!(
            "feature {id}: the design operation is the Remove of a component occurrence and does not state which occurrence it removes."
        )));
    }
    Feature {
        unstated: None,
        id,
        name: None,
        suppressed: scope
            .and_then(DesignParameterScope::stored_suppression)
            .map(Dimension::Literal),
        definition: definition(family_operation(guid.map_or_else(
            || Family::Native("timeline-item".to_owned(), None),
            operation::type_family,
        ))),
        placement: None,
        component: None,
        driven_by: None,
        native_ref: native_record_id(timeline.id().clone()),
    }
}

fn family_operation(family: Family) -> FeatureOperation {
    match family {
        Family::Typed(family) => FeatureOperation::unresolved(family),
        Family::Native(kind, marker) => native(&kind, marker),
    }
}

pub(super) fn definition(operation: FeatureOperation) -> FeatureDefinition {
    FeatureDefinition {
        operation,
        assembly: None,
        refine: None,
        fuzzy_tolerance: None,
    }
}

/// A native operation of source kind `kind`, written `f3d:<kind>`.
fn native(kind: &str, marker: Option<TimelineMarker>) -> FeatureOperation {
    let kind = CodecName::new(
        &cadmpeg_ir::codec_id!("f3d"),
        kind.strip_prefix("f3d:").unwrap_or(kind),
    )
    .unwrap_or_else(|| cadmpeg_ir::codec_name!("f3d:timeline-item"));
    FeatureOperation::Native {
        kind,
        marker,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }
}

/// The type GUID of each record of one Design stream, from its `MetaStream`
/// type table.
struct ItemTypes<'a>(HashMap<u64, &'a str>);

impl<'a> ItemTypes<'a> {
    fn new(types: &'a [SegmentType], stream: &str) -> Self {
        let prefix = document_prefix(stream);
        let Some(entry) = stream
            .strip_prefix("f3d:")
            .and_then(|local| local.strip_prefix(prefix))
            .and_then(crate::ids::decode_identity_key_component)
        else {
            return Self(HashMap::new());
        };
        let mut guids = HashMap::new();
        for design_type in types.iter().filter(|design_type| {
            native_stream(design_type.id()).is_some_and(|scope| {
                document_prefix(scope) == prefix
                    && scope
                        .strip_prefix("f3d:")
                        .and_then(|local| local.strip_prefix(prefix))
                        .is_some_and(|local| {
                            crate::design::decode::meta::meta_scope_matches_bulk(
                                &format!("f3d:{local}"),
                                &entry,
                            )
                        })
            })
        }) {
            for &entity in design_type.entities.values() {
                guids.insert(entity, design_type.type_guid.as_str());
            }
        }
        Self(guids)
    }

    fn guid(&self, record: u64) -> Option<&'a str> {
        self.0.get(&record).copied()
    }

    /// Whether `record` is a timeline group.
    fn is_group(&self, record: u64) -> bool {
        self.guid(record).is_some_and(|guid| {
            guid.eq_ignore_ascii_case(crate::design::decode::timeline_group::GROUP_TYPE)
        })
    }
}

/// The feature of an unresolved item: its stream and record index, the
/// stream length-prefixed.
pub(super) fn item_feature_id(stream: &str, record: u64) -> FeatureId {
    let (namespace, stream) = crate::ids::derived(
        stream,
        cadmpeg_ir::identity_namespace!("f3d", "design", "timeline-item"),
    );
    let stream = IdentityKeyTail::percent_encode(&stream);
    FeatureId::compose(
        &namespace,
        cadmpeg_ir::ids::IdentityKey::from(stream.as_str().len())
            .then(cadmpeg_ir::identity_key!(":"))
            .with_tail(&stream)
            .colon(record),
    )
}

/// The container of the timeline record `native`.
pub(super) fn container_id(native: &str) -> ContainerId {
    let (namespace, native) = crate::ids::derived(
        native,
        cadmpeg_ir::identity_namespace!("f3d", "design", "timeline"),
    );
    let native = IdentityKeyTail::percent_encode(&native);
    ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &namespace,
        cadmpeg_ir::ids::IdentityKey::from(native.as_str().len())
            .then(cadmpeg_ir::identity_key!(":"))
            .with_tail(&native),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::entity_header::DesignTimelineFrame;
    use crate::records::feature::scope::DesignFeatureKind;
    use crate::records::identity::Located;

    #[test]
    fn member_base_features_use_their_scope_record_for_state_tails() {
        let streams = [
            "f3d:first@Design/BulkStream.dat",
            "f3d:second@Design/BulkStream.dat",
        ];
        let scopes = streams.map(|stream| {
            DesignParameterScope::empty(
                &format!("{stream}:design-parameter-scope#20"),
                DesignFeatureKind::BaseFeature,
                20,
            )
        });
        let stored = scopes
            .iter()
            .map(|scope| Stored {
                scope,
                id: crate::record_ids::neutral_feature_id(scope),
                ordinal: 0,
                name: "Base Feature".to_owned(),
                suppressed: false,
                sketch: None,
            })
            .collect::<Vec<_>>();
        let timelines = streams.map(|stream| {
            DesignFeatureTimeline::try_new(
                format!("{stream}:design-feature-timeline#0"),
                DesignTimelineFrame::test_items(
                    0,
                    vec![Located {
                        value: 10,
                        offset: 0,
                    }],
                ),
                crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
                std::num::NonZeroU64::new(1).unwrap(),
                0,
                std::num::NonZeroU64::new(1).unwrap(),
            )
            .unwrap()
        });
        let documents = crate::test_support::with_decode_context(|ctx| {
            project(ctx, &stored, &scopes, &timelines, &[], &[], &mut Vec::new())
        })
        .unwrap();
        for (index, prefix) in ["first@", "second@"].iter().enumerate() {
            let projected = &documents[*prefix];
            let feature = &stored[index].id;
            assert_eq!(projected.items[feature], (streams[index].to_owned(), 20));
        }
    }
    #[test]
    fn member_item_types_do_not_use_another_members_registration() {
        use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData};
        use crate::records::identity::ReferenceRun;
        let types = [
            ("first", "54F9ACE8-B5B8-4A6E-B582-64F629511DE4"),
            ("second", "BA3059E4-4B23-4D02-9D18-E7BB95C991F3"),
        ]
        .map(|(member, guid)| {
            SegmentType::try_new(
                format!("f3d:{member}@Design/MetaStream.dat:design-type#0"),
                SegmentTypeData {
                    byte_offset: 0,
                    type_guid: guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: BaseTypeGuid::Absent,
                    version: 1,
                    version_offset: 0,
                    module: "Fusion".into(),
                    entities: ReferenceRun::unlocated(vec![10]),
                },
            )
            .unwrap()
        });
        for (member, expected, marker) in [
            (
                "first",
                "NewComponent",
                Some(TimelineMarker::ComponentCreation),
            ),
            ("second", "CopyPasteBodies", None),
        ] {
            let stream = format!("f3d:{member}@Design/BulkStream.dat");
            let types = ItemTypes::new(&types, &stream);
            assert_eq!(
                operation::type_family(types.guid(10).unwrap()),
                Family::Native(expected.to_owned(), marker)
            );
            assert!(types.guid(20).is_none());
        }
    }
}
