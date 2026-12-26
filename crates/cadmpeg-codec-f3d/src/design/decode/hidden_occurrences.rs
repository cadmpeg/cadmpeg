// SPDX-License-Identifier: Apache-2.0
//! Hidden-occurrence records: the display visibility of a component
//! occurrence.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::CodecError;

use crate::container::ContainerScan;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use cadmpeg_f3d_native::records::hidden_occurrences::{
    DesignHiddenOccurrence, HiddenPart, HIDDEN_OCCURRENCE_TYPE_GUID,
};
use cadmpeg_f3d_native::records::xref::XrefReference;
use cadmpeg_ir::report::loss::LossNote;

use super::meta::stream_types_by_entity;
use crate::metastream::IndexedRecordOffsets;

pub(crate) fn decode_hidden_occurrences(
    scan: &ContainerScan<'_>,
    types: &[SegmentType],
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignHiddenOccurrence>, CodecError> {
    let mut out = Vec::new();
    let mut unread = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream_types = stream_types_by_entity(types, &entry.name);
        let of_type = |type_guid: &str| {
            stream_types
                .iter()
                .filter(|(_, (guid, _))| guid.eq_ignore_ascii_case(type_guid))
                .filter_map(|(entity, _)| u32::try_from(entity).ok())
                .collect::<BTreeSet<_>>()
        };
        let entities = of_type(HIDDEN_OCCURRENCE_TYPE_GUID);
        if entities.is_empty() {
            continue;
        }
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let occurrences = carriers
            .iter()
            .filter(|carrier| {
                cadmpeg_f3d_native::ids::native_stream(&carrier.id) == Some(stream.as_str())
            })
            .map(|carrier| carrier.record_index)
            .chain(
                references
                    .iter()
                    .filter_map(|reference| reference.placement_source.as_ref())
                    .filter(|source| source.stream == stream)
                    .filter_map(|source| u32::try_from(source.carrier_record_index).ok()),
            )
            .chain(of_type(OCCURRENCE_PLACEMENT_TYPE_GUID))
            .collect::<BTreeSet<_>>();
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        out.extend(decode_stream_with_records(
            bytes,
            &records,
            &stream,
            &entities,
            &occurrences,
            &of_type(crate::xref::ROOT_COMPONENT_TYPE_GUID),
            &mut unread,
        ));
    }
    if !unread.is_empty() {
        losses.push(F3dLossCode::OccurrenceVisibilityNative.note_records(
            &unread.iter().map(String::as_str).collect(),
            "hidden-occurrence record(s) state no path that the decoder reads; the occurrences they hide stay shown.",
        ));
    }
    Ok(out)
}

#[cfg(test)]
pub(super) fn decode_stream(
    bytes: &[u8],
    stream: &str,
    entities: &BTreeSet<u32>,
    occurrences: &BTreeSet<u32>,
    definitions: &BTreeSet<u32>,
) -> (Vec<DesignHiddenOccurrence>, Vec<String>) {
    let records = IndexedRecordOffsets::build(bytes);
    let mut unread = Vec::new();
    let read = decode_stream_with_records(
        bytes,
        &records,
        stream,
        entities,
        occurrences,
        definitions,
        &mut unread,
    );
    (read, unread)
}

fn decode_stream_with_records(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream: &str,
    entities: &BTreeSet<u32>,
    occurrences: &BTreeSet<u32>,
    definitions: &BTreeSet<u32>,
    unread: &mut Vec<String>,
) -> Vec<DesignHiddenOccurrence> {
    let mut out = Vec::new();
    for &entity in entities {
        let id = format!("{stream}:design-hidden-occurrence#{entity}");
        let read = records.offsets(entity).first().and_then(|&start| {
            let end = records.next_offset(start + 1).unwrap_or(bytes.len());
            hidden_path(&bytes[start..end], occurrences, definitions)
        });
        let Some((target, ancestors, part)) = read else {
            unread.push(id);
            continue;
        };
        out.push(DesignHiddenOccurrence {
            id,
            stream: stream.to_owned(),
            record_index: entity,
            target,
            ancestors,
            part,
        });
    }
    out
}

/// The occurrence a record hides, the occurrences that contain it, and the
/// hidden part of it. A path member that is neither an occurrence carrier nor
/// a component definition leaves the whole path unread: without that member
/// the path would hide more than the record states.
fn hidden_path(
    record: &[u8],
    occurrences: &BTreeSet<u32>,
    definitions: &BTreeSet<u32>,
) -> Option<(u32, Vec<u32>, HiddenPart)> {
    if let Some(path) = crate::xref::contained_component_path(record) {
        let target = u32::try_from(path.placement_record_index).ok()?;
        let ancestors = path
            .owner_record_indices
            .iter()
            .map(|&owner| u32::try_from(owner).ok())
            .collect::<Option<Vec<_>>>()?;
        let part = path
            .contained_record_index
            .map_or(HiddenPart::Nested, HiddenPart::Contained);
        return occurrences
            .contains(&target)
            .then_some((target, ancestors, part));
    }
    let mut path = Vec::new();
    for member in crate::xref::local_component_path(record)? {
        let member = u32::try_from(member).ok()?;
        if occurrences.contains(&member) {
            path.push(member);
        } else if !definitions.contains(&member) {
            return None;
        }
    }
    let target = path.pop()?;
    let mut ancestors = Vec::new();
    for ancestor in path {
        if ancestor != target && !ancestors.contains(&ancestor) {
            ancestors.push(ancestor);
        }
    }
    Some((target, ancestors, HiddenPart::Target))
}

pub(crate) fn record_contained(
    references: &mut [XrefReference],
    hidden: &[DesignHiddenOccurrence],
) {
    for entry in hidden {
        let HiddenPart::Contained(record) = entry.part else {
            continue;
        };
        if !entry.ancestors.is_empty() {
            continue;
        }
        for reference in references.iter_mut().filter(|reference| {
            reference.placement_source.as_ref().is_some_and(|source| {
                source.stream == entry.stream
                    && source.carrier_record_index == u64::from(entry.target)
            })
        }) {
            if !reference.hidden_contained.contains(&record) {
                reference.hidden_contained.push(record);
            }
        }
    }
}

pub(crate) fn carrier_records<'a>(
    carriers: &'a [DesignComponentOccurrence],
    references: &'a [XrefReference],
) -> HashMap<&'a str, (&'a str, u32)> {
    carriers
        .iter()
        .filter_map(|carrier| {
            Some((
                carrier.id.as_str(),
                (
                    cadmpeg_f3d_native::ids::native_stream(&carrier.id)?,
                    carrier.record_index,
                ),
            ))
        })
        .chain(references.iter().filter_map(|reference| {
            let source = reference.placement_source.as_ref()?;
            Some((
                reference.id.as_str(),
                (
                    source.stream.as_str(),
                    u32::try_from(source.carrier_record_index).ok()?,
                ),
            ))
        }))
        .collect()
}

pub(crate) fn apply_hidden_occurrences(
    occurrences: &mut [cadmpeg_ir::products::Occurrence],
    parents_of: &std::collections::BTreeMap<
        cadmpeg_ir::ids::OccurrenceId,
        cadmpeg_ir::ids::OccurrenceId,
    >,
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    hidden: &[DesignHiddenOccurrence],
    components: &std::collections::BTreeMap<String, super::components::StreamComponents>,
) -> NamedRecords {
    if hidden.is_empty() {
        return NamedRecords::default();
    }
    let by_id = carrier_records(carriers, references);
    let present: BTreeSet<_> = occurrences
        .iter()
        .map(|occurrence| &occurrence.id)
        .collect();
    let roots: HashMap<_, Vec<_>> = components
        .iter()
        .filter_map(|(stream, entries)| {
            let root = entries.roots.get(&entries.root_component?)?;
            let id = crate::design::components::root_occurrence_id(components, stream, root);
            if !present.contains(&id) {
                return None;
            }
            Some((
                id,
                entries
                    .root_instances
                    .iter()
                    .filter_map(|index| u32::try_from(*index).ok())
                    .map(|index| (stream.as_str(), index))
                    .collect(),
            ))
        })
        .collect();
    let carrier_of = |occurrence: &cadmpeg_ir::products::Occurrence| {
        occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|native| by_id.get(native).copied())
            .into_iter()
            .chain(roots.get(&occurrence.id).into_iter().flatten().copied())
            .collect::<Vec<_>>()
    };
    let parents: HashMap<cadmpeg_ir::ids::OccurrenceId, usize> = occurrences
        .iter()
        .enumerate()
        .map(|(position, occurrence)| (occurrence.id.clone(), position))
        .collect();
    let mut chosen = Vec::new();
    let mut bound = BTreeSet::new();
    for (position, occurrence) in occurrences.iter().enumerate() {
        let identities = carrier_of(occurrence);
        if identities.is_empty() {
            continue;
        }
        let mut ancestors = Vec::new();
        let mut current = occurrence;
        for _ in 0..occurrences.len() {
            let Some(parent) = parents_of.get(&current.id) else {
                break;
            };
            let Some(&next) = parents.get(parent) else {
                break;
            };
            current = &occurrences[next];
            ancestors.extend(carrier_of(current));
        }
        let mut named = false;
        for (index, entry) in hidden.iter().enumerate() {
            if entry.part == HiddenPart::Target
                && identities
                    .iter()
                    .any(|&(stream, record)| entry.stream == stream && entry.target == record)
                && entry
                    .ancestors
                    .iter()
                    .all(|ancestor| ancestors.contains(&(entry.stream.as_str(), *ancestor)))
            {
                bound.insert(index);
                named = true;
            }
        }
        if named {
            chosen.push(position);
        }
    }
    for position in chosen {
        occurrences[position].visible = Some(false);
    }
    hidden
        .iter()
        .enumerate()
        .filter(|(index, _)| !bound.contains(index))
        .map(|(_, entry)| entry.id.as_str())
        .collect()
}

pub(crate) fn native_visibility_loss(records: &NamedRecords) -> Option<LossNote> {
    (!records.is_empty()).then(|| {
        F3dLossCode::OccurrenceVisibilityNative.note_records(
            records,
            "hidden occurrence path(s) retain unbound carriers in native records; admitted occurrence visibility is projected.",
        )
    })
}

#[cfg(test)]
mod tests;
