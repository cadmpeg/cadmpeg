// SPDX-License-Identifier: Apache-2.0
//! The owner record that a `Derived Base Feature` frame names.

use crate::container::ContainerScan;
use crate::layout::{
    derived_base_mirror_companion as companion, derived_base_mirror_scope as mirror,
    derived_base_owner_reference as owner,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::ids::{native_stream, DEFAULT_STREAM};
use cadmpeg_f3d_native::records::entity_header::{
    DesignFeatureTimeline, SegmentTypeData, DESIGN_MODULE_FUSION,
};
use cadmpeg_f3d_native::records::feature::component_item::can_change_bodies;
use cadmpeg_f3d_native::records::feature::derived_base::{
    is_derived_base, linked_scopes, owner_is_assumed, timeline_items, DesignDerivedBaseOwner,
    DesignDerivedBaseRun, DesignDerivedBaseSource, BODY_REFERENCE_LEN, CONTEXT_TYPE_GUID,
    REPEAT_FROM_END, TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::component_items::{local, names_any, registered};
use super::external_derive::EXTERNAL_DERIVE_TYPE;
use super::meta::{metadata_for_bulk_stream, scan_design_primary_frames, DesignPrimaryFrame};
use super::scopes::shared_frames::zero_run_end;
use crate::loss::F3dLossCode;

const MIRROR_COMPONENT: &str = "71BBEDD5-81F8-4585-816B-05908C207204";
const PRESENTATION: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";

/// The versions of the scope type in whose frames the reference after the body
/// run is read as the derive record that owns the scope.
const RUN_VERSIONS: [u32; 6] = [2, 3, 6, 7, 8, 10];

pub(crate) fn mark_derived_base_owners(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
) -> Result<(), CodecError> {
    for stream_entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = cadmpeg_f3d_native::ids::native_scope(&stream_entry.name);
        let in_stream = |scope: &DesignParameterScope| {
            cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream.as_str())
                && is_derived_base(scope)
        };
        let mut stream_view = None;
        for scope in scopes.iter_mut().filter(|scope| in_stream(scope)) {
            let view = match stream_view {
                Some(view) => view,
                None => {
                    *stream_view.insert(scan.entry_view(&stream_entry.name).ok_or_else(|| {
                        CodecError::malformed(format_args!("entry {} not found", stream_entry.name))
                    })?)
                }
            };
            let (Ok(start), Ok(end)) = (
                usize::try_from(scope.byte_offset()),
                usize::try_from(scope.paired_byte_offset()),
            ) else {
                continue;
            };
            scope.derived_base_owner = view
                .child(start, end)
                .and_then(|frame| derived_base_owner(frame.window(), start));
            scope.derived_base_source = view
                .child(start, end)
                .and_then(|frame| derived_base_source(frame.window(), start));
        }
        let Some(view) = stream_view else {
            continue;
        };
        let mut candidates = scopes
            .iter_mut()
            .filter(|scope| {
                in_stream(scope)
                    && scope.derived_base_owner.is_none()
                    && scope.frame_length() == u64_from_index(mirror::PAIRED_HEADER)
            })
            .peekable();
        if candidates.peek().is_none() {
            continue;
        }
        let Some(meta) = metadata_for_bulk_stream(scan, &stream_entry.name)? else {
            continue;
        };
        let Ok(frames) = scan_design_primary_frames(scan, &stream_entry.name, &meta) else {
            continue;
        };
        let mirror_components = frames
            .iter()
            .filter(|frame| registered_as(frame, MIRROR_COMPONENT, 0))
            .map(|frame| frame.entity_id)
            .collect::<HashSet<_>>();
        for scope in candidates {
            scope.derived_base_owner = mirror_owner(view, scope, &frames, &mirror_components);
        }
    }
    Ok(())
}

/// The timeline items that a body run can name as its owner.
struct RunOwners {
    mirrors: HashSet<u64>,
    derives: HashSet<u64>,
    /// The type version of each derived base scope of one of [`RUN_VERSIONS`].
    scopes: HashMap<u64, u32>,
}

/// The type version of each scope whose run is read with an assumed owner, by
/// stream and record index.
pub(crate) type AssumedRuns = HashMap<(String, u32), u32>;

pub(crate) fn mark_derived_base_runs(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
) -> Result<AssumedRuns, CodecError> {
    let mut assumed = AssumedRuns::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let mut unnamed = scopes
            .iter_mut()
            .filter(|scope| {
                cadmpeg_f3d_native::ids::native_stream(&scope.id) == Some(stream.as_str())
                    && is_derived_base(scope)
                    && scope.derived_base_source.is_none()
                    && scope
                        .derived_base_owner
                        .is_none_or(|owner| owner.result_body.is_none())
            })
            .peekable();
        if unnamed.peek().is_none() {
            continue;
        }
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let entities = |admits: &dyn Fn(&SegmentTypeData) -> bool| {
            meta.types
                .iter()
                .filter(|row| admits(row))
                .flat_map(|row| row.entities.values().copied())
                .collect::<HashSet<_>>()
        };
        let owners = RunOwners {
            mirrors: entities(&|row| registered(row, MIRROR_COMPONENT, &[0])),
            derives: entities(&|row| {
                row.module == DESIGN_MODULE_FUSION
                    && (row.is_type(EXTERNAL_DERIVE_TYPE) || row.is_type(CONTEXT_TYPE_GUID))
            }),
            scopes: meta
                .types
                .iter()
                .filter(|row| registered(row, TYPE_GUID, &RUN_VERSIONS))
                .flat_map(|row| row.entities.values().map(|entity| (*entity, row.version)))
                .collect(),
        };
        let view = scan
            .entry_view(&entry.name)
            .ok_or_else(|| CodecError::malformed(format_args!("entry {} not found", entry.name)))?;
        for scope in unnamed {
            let (Ok(start), Ok(end)) = (
                usize::try_from(scope.byte_offset()),
                usize::try_from(scope.paired_byte_offset()),
            ) else {
                continue;
            };
            if let Some(frame) = view.child(start, end) {
                if let Some(version) = mark_run(scope, frame.window(), start, &owners) {
                    assumed.insert((stream.clone(), scope.record_index), version);
                }
            }
        }
    }
    Ok(assumed)
}

/// Accepts the assumed owner of a run only for a scope that is no timeline item,
/// that no timeline item links, and that no component record gives to a PCB item or
/// can give to an item. Each other scope stays as it is without its run.
pub(crate) fn settle_assumed_runs(
    scopes: &mut [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    assumed: &AssumedRuns,
) -> Vec<LossNote> {
    let items = timeline_items(timelines);
    let claimed = {
        let linked = linked_scopes(scopes, &items);
        scopes
            .iter()
            .map(|scope| {
                let stream = native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
                let own = (stream, u64::from(scope.record_index));
                scope.component_item.is_some()
                    || scope.component_unread
                    || items.contains(&own)
                    || linked.contains(&own)
            })
            .collect::<Vec<_>>()
    };
    let mut read = BTreeMap::<_, Vec<_>>::new();
    for (scope, claimed) in scopes.iter_mut().zip(claimed) {
        if !owner_is_assumed(scope) {
            continue;
        }
        if claimed {
            scope.derived_base_run = None;
            continue;
        }
        let stream = native_stream(&scope.id)
            .unwrap_or(DEFAULT_STREAM)
            .to_owned();
        let key = (stream, scope.record_index);
        if let (Some(version), Some(run)) = (assumed.get(&key), &scope.derived_base_run) {
            read.entry((key.0, run.owner.value, *version))
                .or_default()
                .push(scope.record_index.to_string());
        }
    }
    read.into_iter()
        .map(|((stream, owner, version), scopes)| {
            let scopes = scopes.join(", ");
            F3dLossCode::FeatureDerivedBaseOwnerAssumed.note(format!(
                "{stream}: the derived base scopes {scopes} of type version {version} are read as scopes of the derive record {owner}, which the reference after their body references names, and the second half of these body references as their result bodies (DR-122)."
            ))
        })
        .collect()
}

/// Reads the body run of `scope`. Returns the type version of the scope where the
/// owner is a derive record.
fn mark_run(
    scope: &mut DesignParameterScope,
    frame: &[u8],
    start: usize,
    owners: &RunOwners,
) -> Option<u32> {
    let mirrors = &owners.mirrors;
    let version = owners
        .scopes
        .get(&u64::from(scope.record_index))
        .filter(|_| scope.derived_base_owner.is_none());
    let mut derive = None;
    scope.derived_base_run = derived_base_run(frame, start).filter(|run| {
        let owner = u64::from(run.owner.value);
        if owners.derives.contains(&owner) {
            derive = version.copied();
        }
        derive.is_some() || mirrors.contains(&owner)
    });
    if let Some(run) = &mut scope.derived_base_run {
        run.owner_assumed = derive.is_some();
    }
    scope.component_unread = (scope.derived_base_run.is_none() || derive.is_some())
        && scope.derived_base_owner.is_none()
        && can_change_bodies(scope)
        && names_any(frame, mirrors);
    derive
}

fn derived_base_run(frame: &[u8], start: usize) -> Option<DesignDerivedBaseRun> {
    use crate::layout::derived_base_source_pair_prefix as prefix;
    let header = crate::layout::indexed_design_record_header::LEN;
    let count = View::u32_le_at(frame, prefix::BODY_REFERENCE_COUNT)?;
    if zero_run_end(frame, header, prefix::BODY_MARKER.checked_sub(header)?).is_none()
        || frame.get(prefix::BODY_MARKER) != Some(&prefix::BODY_MARKER_VALUE)
        || !count.is_multiple_of(2)
    {
        return None;
    }
    let read = |at: usize| {
        let (value, end) = local(frame, at)?;
        let offset = u64_from_index(start.checked_add(at)?.checked_add(1)?);
        Some((Located { value, offset }, end))
    };
    let mut at = prefix::PARAMETER_BODY_RECORD.checked_sub(1)?;
    let mut results = Vec::new();
    for index in 0..count {
        let (body, end) = read(at)?;
        if index >= count / 2 {
            results.push(body);
        }
        at = zero_run_end(frame, end, 4)?;
    }
    if frame.get(at) != Some(&prefix::COPY_MARKER_VALUE)
        || zero_run_end(frame, at.checked_add(1)?, 4).is_none()
    {
        return None;
    }
    let (owner, end) = read(at.checked_add(5)?)?;
    let run = DesignDerivedBaseRun {
        owner,
        results,
        owner_assumed: false,
    };
    run.frame_holds(
        u64_from_index(start),
        u64_from_index(start.checked_add(end)?),
    )
    .then_some(run)
}

pub(crate) fn derived_base_source(frame: &[u8], start: usize) -> Option<DesignDerivedBaseSource> {
    use crate::layout::derived_base_source_pair_prefix as prefix;
    let frame = frame.get(..prefix::LEN)?;
    if frame.get(crate::layout::indexed_design_record_header::LEN..prefix::BODY_MARKER)? != [0; 8]
        || frame.get(prefix::BODY_MARKER) != Some(&prefix::BODY_MARKER_VALUE)
        || View::u32_le_at(frame, prefix::BODY_REFERENCE_COUNT)?
            != prefix::BODY_REFERENCE_COUNT_VALUE
        || frame.get(prefix::COPY_MARKER) != Some(&prefix::COPY_MARKER_VALUE)
        || View::u32_le_at(frame, prefix::COPY_ZERO)? != prefix::COPY_ZERO_VALUE
        || View::u32_le_at(frame, prefix::SOURCE_PAIR_COUNT)? != prefix::SOURCE_PAIR_COUNT_VALUE
        || frame.get(prefix::TERMINATOR) != Some(&prefix::TERMINATOR_VALUE)
    {
        return None;
    }
    let read = |at: usize, trailing: usize| {
        if frame.get(at.checked_sub(1)?) != Some(&1)
            || !zeros_in(frame, at.checked_add(8)?..at.checked_add(8 + trailing)?)
        {
            return None;
        }
        Some(Located {
            value: View::u64_le_at(frame, at)?,
            offset: u64_from_index(start.checked_add(at)?),
        })
    };
    let result_body = read(prefix::RESULT_BODY_RECORD, 6)?;
    let repeat = read(prefix::REPEAT_RECORD, 2)?;
    if result_body.value != repeat.value {
        return None;
    }
    Some(DesignDerivedBaseSource {
        parameter_body: read(prefix::PARAMETER_BODY_RECORD, 6)?,
        result_body,
        owner_record: read(prefix::OWNER_RECORD, 2)?,
        source_body: read(prefix::SOURCE_RECORD, 2)?,
        result_repeat_offset: repeat.offset,
        snapshot: None,
    })
}

fn registered_as(frame: &DesignPrimaryFrame<'_>, guid: &str, version: u32) -> bool {
    frame
        .design_type
        .is_registered_as((guid, version, DESIGN_MODULE_FUSION))
}

fn mirror_owner(
    view: View<'_>,
    scope: &DesignParameterScope,
    frames: &[DesignPrimaryFrame<'_>],
    mirror_components: &HashSet<u64>,
) -> Option<DesignDerivedBaseOwner> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let paired = usize::try_from(scope.paired_byte_offset()).ok()?;
    let index = frames
        .binary_search_by_key(&start, |frame| frame.start)
        .ok()?;
    let primary = frames.get(index)?;
    let presentation = frames.get(index.checked_add(1)?)?;
    if primary.entity_id != u64::from(scope.record_index)
        || primary.member_end != paired
        || start.checked_add(mirror::PAIRED_HEADER)? != paired
        || start.checked_add(mirror::LEN)? != primary.end
        || primary.end != presentation.start
        || !registered_as(primary, TYPE_GUID, 10)
        || !registered_as(presentation, PRESENTATION, 1)
        || presentation.start.checked_add(companion::LEN)? != presentation.member_end
        || presentation.member_end != presentation.end
    {
        return None;
    }
    let scope_frame = view.child(start, paired)?;
    let companion_frame = view.child(presentation.start, presentation.end)?;
    let owner_record = plain_reference(scope_frame, owner::MARKER)?;
    if !mirror_components.contains(&u64::from(owner_record))
        || u64::from(plain_reference(scope_frame, mirror::COMPANION_REFERENCE)?)
            != presentation.entity_id
        || scope_frame.window().get(mirror::CLOSING_ZEROES..) != Some(&[0, 0])
        || plain_reference(companion_frame, companion::OWNER_REFERENCE)? != owner_record
        || plain_reference(companion_frame, companion::SCOPE_REFERENCE)? != scope.record_index
        || plain_reference(companion_frame, companion::REPEATED_SCOPE_REFERENCE)?
            != scope.record_index
    {
        return None;
    }
    Some(DesignDerivedBaseOwner {
        record_index: Located {
            value: owner_record,
            offset: u64_from_index(start.checked_add(owner::RECORD_INDEX)?),
        },
        repeat_offset: u64_from_index(presentation.start.checked_add(companion::OWNER_REFERENCE)?),
        result_body: mirror_result_body(scope_frame),
    })
}

fn mirror_result_body(frame: View<'_>) -> Option<Located<u32>> {
    if View::u32_le_at(frame.window(), mirror::BODY_REFERENCE_COUNT)
        != Some(mirror::BODY_REFERENCE_COUNT_VALUE)
    {
        return None;
    }
    plain_reference(frame, mirror::FIRST_BODY_REFERENCE)?;
    Some(Located {
        value: plain_reference(frame, mirror::RESULT_BODY_REFERENCE)?,
        offset: u64_from_index(
            frame
                .start()
                .checked_add(mirror::RESULT_BODY_REFERENCE + 1)?,
        ),
    })
}

fn plain_reference(frame: View<'_>, at: usize) -> Option<u32> {
    let start = frame.start().checked_add(at)?;
    let mut reference = frame.child(start, start.checked_add(owner::LEN - owner::MARKER)?)?;
    if reference.u8()? != owner::MARKER_VALUE {
        return None;
    }
    let index = u32::try_from(reference.u64_le()?).ok()?;
    (index != 0 && reference.u16_le()? == 0).then_some(index)
}

pub(crate) fn derived_base_owner(frame: &[u8], start: usize) -> Option<DesignDerivedBaseOwner> {
    owner_at(frame, start, 0).or_else(|| owner_at(frame, start, further_bodies(frame)?))
}

fn further_bodies(frame: &[u8]) -> Option<usize> {
    use crate::layout::derived_base_source_pair_prefix as prefix;
    let count = usize::try_from(View::u32_le_at(frame, prefix::BODY_REFERENCE_COUNT)?).ok()?;
    if frame.get(prefix::BODY_MARKER) != Some(&prefix::BODY_MARKER_VALUE)
        || count < 4
        || !count.is_multiple_of(2)
    {
        return None;
    }
    let run = count.checked_mul(BODY_REFERENCE_LEN)?;
    let end = mirror::FIRST_BODY_REFERENCE.checked_add(run)?;
    let bodies = frame.get(mirror::FIRST_BODY_REFERENCE..end)?;
    let references = bodies.chunks_exact(BODY_REFERENCE_LEN).all(|body| {
        body.first() == Some(&1)
            && View::u64_le_at(body, 1).is_some_and(|record| record != 0)
            && body.get(9..) == Some(&[0; BODY_REFERENCE_LEN - 9])
    });
    let gap = owner::MARKER - prefix::COPY_MARKER;
    (references && frame.get(end..end.checked_add(gap)?)? == [1, 0, 0, 0, 0])
        .then(|| (count - 2) * BODY_REFERENCE_LEN)
}

fn owner_at(frame: &[u8], start: usize, shift: usize) -> Option<DesignDerivedBaseOwner> {
    let end = owner::LEN.checked_add(shift)?;
    let reference = frame.get(owner::MARKER.checked_add(shift)?..end)?;
    let repeat_at = frame.len().checked_sub(REPEAT_FROM_END)?;
    if repeat_at < end
        || frame.get(repeat_at..repeat_at.checked_add(owner::LEN - owner::MARKER)?)? != reference
        || frame.last() != Some(&0)
        || reference.first() != Some(&owner::MARKER_VALUE)
        || frame.get(owner::ZERO_RUN_2.checked_add(shift)?..end) != Some(&[0; 2])
    {
        return None;
    }
    let record_at = owner::RECORD_INDEX.checked_add(shift)?;
    let record_index = u32::try_from(View::u64_le_at(frame, record_at)?).ok()?;
    Some(DesignDerivedBaseOwner {
        record_index: Located {
            value: record_index,
            offset: u64_from_index(start.checked_add(record_at)?),
        },
        repeat_offset: u64_from_index(start.checked_add(repeat_at)?),
        result_body: None,
    })
}

#[cfg(test)]
mod tests;
