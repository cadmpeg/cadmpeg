// SPDX-License-Identifier: Apache-2.0
//! Authored scope ordinals, the scope history graph and parameter-scope order.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::feature_project::linked_items;
use crate::design::feature_project::reverse_normal;
use crate::design::feature_project::thread_companions;

use crate::design::decode::scopes::position::has_no_references;
use crate::design::design_feature_family;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Default)]
pub(crate) struct ScopeOrder<'a> {
    pub(crate) positions: HashMap<(&'a str, u32), u64>,
    pub(crate) datum_envelopes: HashMap<(&'a str, u32), u32>,
    pub(crate) items: HashMap<(&'a str, u64), u64>,
    pub(crate) leaders: HashMap<(&'a str, u32), u32>,
    /// The item of each linked scope that states the operation of that item.
    pub(crate) operations: HashMap<(&'a str, u32), u32>,
    /// The positions that `linked_items::release_parts` took from linked
    /// scopes.
    pub(crate) released: HashMap<(&'a str, u32), u64>,
    pub(crate) unread_streams: Vec<(&'a str, String)>,
}

impl<'a> ScopeOrder<'a> {
    /// The positions that the timelines give, before a release.
    pub(crate) fn authored_positions(&self) -> HashMap<(&'a str, u32), u64> {
        let mut positions = self.positions.clone();
        positions.extend(&self.released);
        positions
    }

    pub(crate) fn item_position(&self, stream: &str, record: u32) -> Option<u64> {
        let own = *self.positions.get(&(stream, record))?;
        let item = self.items.get(&(stream, u64::from(record))).copied();
        Some(item.unwrap_or(own))
    }

    pub(crate) fn is_item(&self, stream: &str, record: u32) -> bool {
        let own = self.positions.get(&(stream, record)).copied();
        own.is_some() && own == self.item_position(stream, record)
    }
}

#[derive(Default)]
pub(crate) struct TimelineRun {
    pub(crate) ordinals: HashMap<u64, u64>,
    pub(crate) items: HashMap<u64, u64>,
    pub(crate) leaders: HashMap<u32, u32>,
    pub(crate) operations: HashMap<u32, u32>,
}

pub(crate) fn authored_scope_ordinals_per_stream<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> Result<HashMap<(&'a str, u32), u64>, CodecError> {
    let mut streams = HashMap::<&str, Vec<&DesignParameterScope>>::new();
    for scope in scopes {
        let stream = native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM);
        if !streams.contains_key(stream) {
            streams.insert(stream, Vec::new());
        }
        streams
            .get_mut(stream)
            .ok_or_else(|| CodecError::malformed("authored stream index lost its key"))?
            .push(scope);
    }
    let mut out = HashMap::new();
    for stream_scopes in streams.into_values() {
        for (key, ordinal) in
            authored_scope_ordinals_for_stream(&stream_scopes, timelines)?.positions
        {
            if out.insert(key, ordinal).is_some() {
                return Err(CodecError::Malformed(
                    "Design scope record identity is not unique".into(),
                ));
            }
        }
    }
    Ok(out)
}

/// The number of Position scopes without ordered references in each stream
/// scope without a timeline, where they have no place (f3d-open-items.md
/// DR-4471).
pub(crate) fn unplaced_positions(
    scopes: &[DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> BTreeMap<String, usize> {
    let with_timeline: HashSet<_> = timelines
        .iter()
        .filter_map(|timeline| native_stream(timeline.id()))
        .collect();
    let mut streams = scopes
        .iter()
        .filter(|scope| has_no_references(scope))
        .filter_map(|scope| native_stream(&scope.id))
        .filter(|stream| !with_timeline.contains(stream))
        .collect::<Vec<_>>();
    streams.sort_unstable();
    streams
        .chunk_by(|left, right| left == right)
        .map(|run| (run[0].to_owned(), run.len()))
        .collect()
}

fn without_unlisted_positions<'a>(
    scopes: &[&'a DesignParameterScope],
) -> Vec<&'a DesignParameterScope> {
    scopes
        .iter()
        .copied()
        .filter(|scope| !has_no_references(scope))
        .collect()
}

pub(crate) fn authored_scope_ordinals_for_stream<'a>(
    scopes: &[&'a DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> Result<ScopeOrder<'a>, CodecError> {
    let mut out = HashMap::new();
    let mut datum_envelopes = HashMap::new();
    let ordered_without_timeline = without_unlisted_positions(scopes);
    let Some(first_scope) = scopes.first().copied() else {
        return Ok(ScopeOrder::default());
    };
    let stream = native_stream(&first_scope.id).unwrap_or(ids::DEFAULT_STREAM);
    let mut scopes_by_record = HashMap::<u32, &DesignParameterScope>::new();
    for scope in scopes {
        if scopes_by_record
            .insert(scope.record_index, *scope)
            .is_some()
        {
            return Err(CodecError::Malformed(
                "Design scope record identity is not unique".into(),
            ));
        }
    }
    for scope in scopes {
        let Some(target_record_index) = scope
            .assembly_alignment()
            .and_then(cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignment::joint_origin_scope_record_index)
        else {
            continue;
        };
        let Some(target) = scopes_by_record.get(&target_record_index) else {
            return Err(CodecError::Malformed(
                "Design assembly datum envelope has no JointOrigin target".into(),
            ));
        };
        if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble
            || target.kind()
                != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::JointOrigin
            || target.joint_origin_transform().is_none()
        {
            return Err(CodecError::Malformed(
                "Design assembly datum envelope has an invalid JointOrigin target".into(),
            ));
        }
    }

    let mut stream_timelines = Vec::new();
    for timeline in timelines
        .iter()
        .filter(|timeline| native_stream(timeline.id()).unwrap_or(ids::DEFAULT_STREAM) == stream)
    {
        stream_timelines.push(timeline);
    }
    stream_timelines.sort_by_key(|left| left.source_ordinal);
    if stream_timelines.is_empty() {
        let scopes = ordered_without_timeline.as_slice();
        let Some(first_scope) = scopes.first().copied() else {
            return Ok(ScopeOrder::default());
        };
        let first_family = design_feature_family(&first_scope.kind());
        let homogeneous = scopes.iter().all(|scope| {
            first_family.map_or_else(
                || scope.kind() == first_scope.kind(),
                |family| design_feature_family(&scope.kind()) == Some(family),
            )
        });
        let mut ordered = Vec::new();
        for &scope in scopes {
            ordered.push(scope);
        }
        ordered.sort_by_key(|left| left.feature_ordinal);
        let complete_ordinals = ordered.iter().enumerate().all(|(ordinal, scope)| {
            u32::try_from(ordinal)
                .ok()
                .and_then(|ordinal| ordinal.checked_add(1_u32))
                == Some(scope.feature_ordinal.get())
        });
        if !homogeneous || !complete_ordinals {
            return Err(CodecError::NotImplemented(
                "Design scopes have no complete authored timeline order".into(),
            ));
        }
        for (ordinal, scope) in ordered.into_iter().enumerate() {
            let ordinal = u64::try_from(ordinal)
                .map_err(|_| CodecError::Malformed("Design feature ordinal exceeds u64".into()))?;
            if out
                .insert(
                    (
                        native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM),
                        scope.record_index,
                    ),
                    ordinal,
                )
                .is_some()
            {
                return Err(CodecError::Malformed(
                    "Design scope record identity is not unique".into(),
                ));
            }
        }
        return Ok(ScopeOrder {
            positions: out,
            datum_envelopes,
            leaders: HashMap::new(),
            operations: HashMap::new(),
            released: HashMap::new(),
            items: HashMap::new(),
            unread_streams: Vec::new(),
        });
    }

    if !stream_timelines
        .iter()
        .enumerate()
        .all(|(ordinal, timeline)| u32::try_from(ordinal).ok() == Some(timeline.source_ordinal))
    {
        return Err(CodecError::Malformed(
            "Design timeline-record ordinals are not contiguous".into(),
        ));
    }
    if stream_timelines
        .iter()
        .filter(|timeline| !timeline.frame().items().is_empty())
        .count()
        > 1
    {
        return Err(CodecError::NotImplemented(
            "multiple nonempty Design timelines have no shared authored order".into(),
        ));
    }
    let mut items = Vec::new();
    for timeline in stream_timelines {
        items.extend(timeline.frame().items().iter().map(|item| item.value));
    }
    let TimelineRun {
        ordinals: item_ordinals,
        items: mut item_positions,
        leaders,
        operations,
    } = timeline_item_ordinals(scopes, &scopes_by_record, &items)?;
    for scope in scopes {
        if let Some(ordinal) = item_ordinals.get(&u64::from(scope.record_index)).copied() {
            // discarded-value: each scope is visited once in this stream.
            let _ = out.insert((stream, scope.record_index), ordinal);
        }
    }
    for (operation, item) in &operations {
        if let Some(ordinal) = out.remove(&(stream, *item)) {
            // discarded-value: the scope is no item, so it has no position yet.
            let _ = out.insert((stream, *operation), ordinal);
            // discarded-value: as above.
            let _ = item_positions.insert(u64::from(*operation), ordinal);
        }
    }
    for scope in scopes {
        let Some(owner) = scope.base_feature_construction().and_then(
            cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction::timeline_owner,
        ) else {
            continue;
        };
        if let Some(ordinal) = item_ordinals.get(&u64::from(owner)).copied() {
            // discarded-value: an owner that also forms a scope yields its position.
            let _ = out.remove(&(stream, owner));
            // discarded-value: each owned scope is visited once in this stream.
            let _ = out.insert((stream, scope.record_index), ordinal);
        }
    }
    cadmpeg_f3d_native::records::feature::derived_base::take_owner_positions(
        stream,
        scopes,
        &item_ordinals,
        &mut out,
    );
    for scope in scopes {
        let Some(target_record_index) = scope
            .assembly_alignment()
            .and_then(cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignment::joint_origin_scope_record_index)
        else {
            continue;
        };
        let target = scopes_by_record[&target_record_index];
        let source_key = (stream, scope.record_index);
        let Some(source_ordinal) = out.remove(&source_key) else {
            continue;
        };
        if items.contains(&u64::from(scope.record_index)) {
            datum_envelopes.insert(source_key, target.record_index);
        }
        let target_key = (stream, target.record_index);
        if item_ordinals.contains_key(&u64::from(target.record_index)) {
            continue;
        }
        if out.insert(target_key, source_ordinal).is_some() {
            return Err(CodecError::Malformed(
                "Design JointOrigin target has multiple authored timeline positions".into(),
            ));
        }
    }
    thread_companions::insert_positions(stream, &scopes_by_record, &mut out, &mut item_positions)?;
    Ok(ScopeOrder {
        positions: out,
        datum_envelopes,
        leaders: leaders
            .into_iter()
            .map(|(record, item)| ((stream, record), item))
            .collect(),
        operations: operations
            .into_iter()
            .map(|(record, item)| ((stream, record), item))
            .collect(),
        released: HashMap::new(),
        items: item_positions
            .into_iter()
            .map(|(record, position)| ((stream, record), position))
            .collect(),
        unread_streams: Vec::new(),
    })
}

pub(crate) fn timeline_item_ordinals(
    scopes: &[&DesignParameterScope],
    scopes_by_record: &HashMap<u32, &DesignParameterScope>,
    items: &[u64],
) -> Result<TimelineRun, CodecError> {
    let mut linked_scopes = reverse_normal::linked_scopes_outside(scopes, items);
    let unique_links = reverse_normal::unique_timeline_links(scopes_by_record, items);
    let listed = items.iter().copied().collect::<HashSet<_>>();
    let mut leaders = HashMap::<u32, u32>::new();
    let mut operations = HashMap::<u32, u32>::new();
    let mut item_ordinals = HashMap::<u64, u64>::new();
    let mut item_positions = HashMap::<u64, u64>::new();
    let mut next_ordinal = 0_u64;
    for &item in items {
        let scope = u32::try_from(item)
            .ok()
            .and_then(|record| scopes_by_record.get(&record));
        let mut followers = scope
            .and_then(|scope| reverse_normal::timeline_link(scope))
            .filter(|link| unique_links.contains(link))
            .and_then(|link| linked_scopes.remove(link))
            .unwrap_or_default();
        if let Some(scope) = scope {
            let is_free =
                |record: u32, leaders: &HashMap<u32, u32>, operations: &HashMap<u32, u32>| {
                    !listed.contains(&u64::from(record))
                        && !leaders.contains_key(&record)
                        && !operations.contains_key(&record)
                };
            if let Some(record) = linked_items::operation(scope, scopes_by_record) {
                if is_free(record, &leaders, &operations) {
                    // discarded-value: the guard admits an unseen record.
                    let _ = operations.insert(record, scope.record_index);
                }
            }
            for record in linked_items::followers(scope, scopes_by_record) {
                if is_free(record, &leaders, &operations) {
                    // discarded-value: the guard admits an unseen record.
                    let _ = leaders.insert(record, scope.record_index);
                    followers.push(u64::from(record));
                }
            }
        }
        let position = next_ordinal;
        for record in std::iter::once(item).chain(followers) {
            if item_ordinals.insert(record, next_ordinal).is_some() {
                return Err(CodecError::Malformed(
                    "Design timeline item identity is not unique".into(),
                ));
            }
            // discarded-value: the guard above admits each record once.
            let _ = item_positions.insert(record, position);
            next_ordinal = next_ordinal.checked_add(1_u64).ok_or_else(|| {
                CodecError::Malformed("Design feature ordinal exceeds u64".into())
            })?;
        }
    }
    Ok(TimelineRun {
        ordinals: item_ordinals,
        items: item_positions,
        leaders,
        operations,
    })
}
