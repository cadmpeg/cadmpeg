// SPDX-License-Identifier: Apache-2.0
//! Hidden-occurrence records: the display visibility of a component
//! occurrence.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::container::ContainerScan;
use crate::records::entity_header::SegmentType;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::hidden_occurrences::{
    DesignHiddenOccurrence, HiddenPart, HIDDEN_OCCURRENCE_TYPE_GUID,
};
use crate::records::xref::XrefReference;

use super::meta::stream_types_by_entity;
use crate::metastream::IndexedRecordOffsets;

/// Bytes between the indexed header and the marker of the reference count.
const ZERO_RUN: usize = 8;
/// Bytes of a marked reference that follow its marker and u32 index.
const REFERENCE_ZEROS: usize = 4;

/// Decode every hidden-occurrence record of every Design `BulkStream`.
pub(crate) fn decode_hidden_occurrences(
    scan: &ContainerScan<'_>,
    types: &[SegmentType],
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
) -> Result<Vec<DesignHiddenOccurrence>, CodecError> {
    let mut out = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let stream_types = stream_types_by_entity(types, &entry.name);
        let entities = stream_types
            .iter()
            .filter(|(_, (guid, _))| guid.eq_ignore_ascii_case(HIDDEN_OCCURRENCE_TYPE_GUID))
            .filter_map(|(entity, _)| u32::try_from(*entity).ok())
            .collect::<BTreeSet<_>>();
        if entities.is_empty() {
            continue;
        }
        let stream = crate::ids::native_scope(&entry.name);
        let occurrences = carriers
            .iter()
            .filter(|carrier| crate::ids::native_stream(&carrier.id) == Some(stream.as_str()))
            .map(|carrier| carrier.record_index)
            .chain(
                references
                    .iter()
                    .filter_map(|reference| reference.placement_source.as_ref())
                    .filter(|source| source.stream == stream)
                    .filter_map(|source| u32::try_from(source.carrier_record_index).ok()),
            )
            .chain(
                stream_types
                    .iter()
                    .filter(|(_, (guid, _))| {
                        guid.eq_ignore_ascii_case(
                    crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID,
                )
                    })
                    .filter_map(|(entity, _)| u32::try_from(*entity).ok()),
            )
            .collect::<BTreeSet<_>>();
        let bytes = scan.entry_bytes(&entry.name)?;
        let records = scan.design_record_offsets(&entry.name)?;
        out.extend(decode_stream_with_records(
            bytes,
            &records,
            &stream,
            &entities,
            &occurrences,
        ));
    }
    Ok(out)
}

/// The hidden-occurrence records of one stream. `entities` holds the record
/// indexes of the type's entities; `occurrences` the record indexes of the
/// stream's occurrence carriers.
#[cfg(test)]
pub(super) fn decode_stream(
    bytes: &[u8],
    stream: &str,
    entities: &BTreeSet<u32>,
    occurrences: &BTreeSet<u32>,
) -> Vec<DesignHiddenOccurrence> {
    let records = IndexedRecordOffsets::build(bytes);
    decode_stream_with_records(bytes, &records, stream, entities, occurrences)
}

fn decode_stream_with_records(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    stream: &str,
    entities: &BTreeSet<u32>,
    occurrences: &BTreeSet<u32>,
) -> Vec<DesignHiddenOccurrence> {
    let mut out = Vec::new();
    for &entity in entities {
        let Some(&start) = records.offsets(entity).first() else {
            continue;
        };
        let end = records.next_offset(start + 1).unwrap_or(bytes.len());
        let Some(body) = bytes.get(start + 11..end) else {
            continue;
        };
        // A path that reaches into the design an external occurrence places
        // hides an occurrence there, not the external occurrence.
        if let Some(path) = crate::xref::contained_component_path(&bytes[start..end]) {
            let (Ok(target), Ok(ancestors)) = (
                u32::try_from(path.placement_record_index),
                path.owner_record_indices
                    .iter()
                    .map(|&owner| u32::try_from(owner))
                    .collect::<Result<Vec<_>, _>>(),
            ) else {
                continue;
            };
            if occurrences.contains(&target) {
                out.push(DesignHiddenOccurrence {
                    id: format!("{stream}:design-hidden-occurrence#{entity}"),
                    stream: stream.to_owned(),
                    record_index: entity,
                    target,
                    ancestors,
                    part: path
                        .contained_record_index
                        .map_or(HiddenPart::Nested, HiddenPart::Contained),
                });
            }
            continue;
        }
        let Some(path) = occurrence_path(body, occurrences) else {
            continue;
        };
        let Some((&target, ancestors)) = path.split_last() else {
            continue;
        };
        let mut distinct = Vec::new();
        for &ancestor in ancestors {
            if ancestor != target && !distinct.contains(&ancestor) {
                distinct.push(ancestor);
            }
        }
        out.push(DesignHiddenOccurrence {
            id: format!("{stream}:design-hidden-occurrence#{entity}"),
            stream: stream.to_owned(),
            record_index: entity,
            target,
            ancestors: distinct,
            part: HiddenPart::Target,
        });
    }
    out
}

/// The occurrence carriers a record body names, in order. The body starts
/// with eight zero bytes, `u8 1` and a u32 reference count; every marked
/// reference after them is `u8 1`, a u32 record index and four zero bytes.
fn occurrence_path(body: &[u8], occurrences: &BTreeSet<u32>) -> Option<Vec<u32>> {
    if body.get(..ZERO_RUN)? != [0; ZERO_RUN] || *body.get(ZERO_RUN)? != 1 {
        return None;
    }
    View::u32_le_at(body, ZERO_RUN + 1)?;
    let mut path = Vec::new();
    let mut at = ZERO_RUN + 5;
    while at + 5 + REFERENCE_ZEROS <= body.len() {
        if body[at] == 1 && body[at + 5..at + 5 + REFERENCE_ZEROS] == [0; REFERENCE_ZEROS] {
            if let Some(index) = View::u32_le_at(body, at + 1).filter(|i| occurrences.contains(i)) {
                path.push(index);
                at += 5 + REFERENCE_ZEROS;
                continue;
            }
        }
        at += 1;
    }
    (!path.is_empty()).then_some(path)
}

/// Record on each external occurrence the placement records of its design
/// whose occurrences a hidden-occurrence record hides inside it. A record
/// that also names local owners of the external occurrence is left out: it
/// hides the occurrence only inside some instances of those owners.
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

/// The stream and the record index of each occurrence carrier, by native
/// identity: a local occurrence, or the placement of an external reference.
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
                    crate::ids::native_stream(&carrier.id)?,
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

/// Mark each occurrence that a hidden-occurrence record names.
/// Return the number of paths that retain unbound carriers.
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
) -> usize {
    let paths = hidden
        .iter()
        .filter(|entry| entry.part == HiddenPart::Target)
        .map(|entry| CarrierPath {
            stream: &entry.stream,
            target: entry.target,
            ancestors: &entry.ancestors,
        })
        .collect::<Vec<_>>();
    let mut bound = BTreeSet::new();
    let mut named = BTreeSet::new();
    occurrences_of_paths(
        occurrences,
        parents_of,
        carriers,
        references,
        &paths,
        components,
        |position, path| {
            bound.insert(path);
            named.insert(position);
        },
    );
    for position in named {
        occurrences[position].visible = Some(false);
    }
    hidden.len() - bound.len()
}

/// An occurrence path of a Design stream by its carrier records.
#[derive(Clone, Copy)]
pub(super) struct CarrierPath<'a> {
    pub(super) stream: &'a str,
    pub(super) target: u32,
    pub(super) ancestors: &'a [u32],
}

/// The occurrences that place the root component of a Design stream, each with
/// the root instance records of that component.
pub(super) fn stream_roots<'a>(
    occurrences: &[cadmpeg_ir::products::Occurrence],
    components: &'a std::collections::BTreeMap<String, super::components::StreamComponents>,
) -> HashMap<cadmpeg_ir::ids::OccurrenceId, Vec<(&'a str, u32)>> {
    let present: BTreeSet<_> = occurrences
        .iter()
        .map(|occurrence| &occurrence.id)
        .collect();
    components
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
        .collect()
}

/// Give `name` each occurrence that `paths` name and the position of its path. An
/// occurrence is named when it instantiates the path's target carrier, a
/// local occurrence carrier or the placement carrier of an external
/// reference, and, for each ancestor of the path, one of its containing
/// occurrences instantiates that ancestor carrier. A path with an ancestor
/// that has no admitted occurrence names nothing.
/// `parents_of` names the occurrence each nested occurrence sits in.
pub(super) fn occurrences_of_paths(
    occurrences: &[cadmpeg_ir::products::Occurrence],
    parents_of: &std::collections::BTreeMap<
        cadmpeg_ir::ids::OccurrenceId,
        cadmpeg_ir::ids::OccurrenceId,
    >,
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    paths: &[CarrierPath<'_>],
    components: &std::collections::BTreeMap<String, super::components::StreamComponents>,
    mut name: impl FnMut(usize, usize),
) {
    if paths.is_empty() {
        return;
    }
    let by_id = carrier_records(carriers, references);
    let roots = stream_roots(occurrences, components);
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
    let mut paths_of: HashMap<(&str, u32), Vec<usize>> = HashMap::new();
    for (index, path) in paths.iter().enumerate() {
        paths_of
            .entry((path.stream, path.target))
            .or_default()
            .push(index);
    }
    for (position, occurrence) in occurrences.iter().enumerate() {
        let candidates = carrier_of(occurrence)
            .into_iter()
            .filter_map(|identity| paths_of.get(&identity))
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>();
        if candidates.is_empty() {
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
        for index in candidates {
            let path = &paths[index];
            if path
                .ancestors
                .iter()
                .all(|ancestor| ancestors.contains(&(path.stream, *ancestor)))
            {
                name(position, index);
            }
        }
    }
}

#[cfg(test)]
mod tests;
