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
            &of_type(cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID),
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

/// The hidden-occurrence records that need a report after binding.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct HiddenBinding {
    /// Records that name no occurrence of the model.
    native: NamedRecords,
    /// Records whose hidden occurrence is not the last one of the path.
    order_assumed: NamedRecords,
}

impl HiddenBinding {
    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let note = |records: &NamedRecords, code: F3dLossCode, message: &str| {
            (!records.is_empty()).then(|| code.note_records(records, message))
        };
        [
            note(
                &self.native,
                F3dLossCode::OccurrenceVisibilityNative,
                "hidden occurrence path(s) retain unbound carriers in native records; admitted occurrence visibility is projected.",
            ),
            note(
                &self.order_assumed,
                F3dLossCode::OccurrenceVisibilityOrderAssumed,
                "hidden occurrence path(s) name an occurrence after the one that it contains; the decoder assumes that the record hides the occurrence inside all the others (DR-NNNN).",
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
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
) -> HiddenBinding {
    let targets = hidden
        .iter()
        .filter(|entry| entry.part == HiddenPart::Target)
        .map(|entry| {
            let mut path = entry.ancestors.clone();
            path.push(entry.target);
            (entry, path)
        })
        .collect::<Vec<_>>();
    let paths = targets
        .iter()
        .map(|(entry, path)| CarrierPath {
            stream: &entry.stream,
            carriers: path,
        })
        .collect::<Vec<_>>();
    let mut bound = BTreeSet::new();
    let mut order_assumed = BTreeSet::new();
    let mut named = BTreeSet::new();
    occurrences_of_paths(
        occurrences,
        parents_of,
        carriers,
        references,
        &paths,
        components,
        |position, path, last| {
            let id = targets[path].0.id.as_str();
            bound.insert(id);
            if !last {
                order_assumed.insert(id);
            }
            named.insert(position);
        },
    );
    for position in named {
        occurrences[position].visible = Some(false);
    }
    HiddenBinding {
        native: hidden
            .iter()
            .map(|entry| entry.id.as_str())
            .filter(|id| !bound.contains(id))
            .collect(),
        order_assumed: order_assumed.into_iter().collect(),
    }
}

/// An occurrence path of a Design stream by its carrier records, in the order
/// of the record that names them.
#[derive(Clone, Copy)]
pub(super) struct CarrierPath<'a> {
    pub(super) stream: &'a str,
    pub(super) carriers: &'a [u32],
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

/// Give `name` each occurrence that `paths` name, the position of its path,
/// and whether its carrier is the last one of the path. An occurrence is named
/// when it instantiates one carrier of the path, a local occurrence carrier or
/// the placement carrier of an external reference, and its containing
/// occurrences instantiate each other carrier of the path. A path with a
/// carrier that has no admitted occurrence names nothing.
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
    mut name: impl FnMut(usize, usize, bool),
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
        for carrier in path.carriers {
            paths_of
                .entry((path.stream, *carrier))
                .or_default()
                .push(index);
        }
    }
    for (position, occurrence) in occurrences.iter().enumerate() {
        let own = carrier_of(occurrence);
        let candidates = own
            .iter()
            .filter_map(|identity| paths_of.get(identity))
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
            let of_path = |carrier: &u32| (path.stream, *carrier);
            if path
                .carriers
                .iter()
                .map(of_path)
                .all(|carrier| own.contains(&carrier) || ancestors.contains(&carrier))
            {
                let last = path
                    .carriers
                    .last()
                    .is_some_and(|carrier| own.contains(&of_path(carrier)));
                name(position, index, last);
            }
        }
    }
}

#[cfg(test)]
mod tests;
