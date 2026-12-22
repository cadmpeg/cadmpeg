// SPDX-License-Identifier: Apache-2.0
//! Component occurrences that a Remove takes out of the product.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::CodecError;

use super::hidden_occurrences::{occurrences_of_paths, CarrierPath};
use super::scopes::parameter_scope::item_tail_flags;
use crate::bytes::{lp_utf16_bounded, take_reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::container::ContainerScan;
use crate::layout::{paste_occurrence_relation as relation, remove_instance_prefix as prefix};
use crate::metastream::MetaStream;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DERIVED_INSTANCE_RELATION_TYPE_GUID,
};
use crate::records::xref::XrefReference;

/// Registered type of a `RemoveInstance` record.
const REMOVE_INSTANCE_TYPE_GUID: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
const KIND: &str = "RemoveInstance";
/// Occurrence key of a Remove that is no part of a `CutPaste`.
const NULL_KEY: &str = "00000000-0000-0000-0000-000000000000";
/// Zero bytes between the occurrence key and the history state.
const KEY_ZEROS: usize = prefix::HISTORY_STATE - prefix::ZERO_RUN_7;

/// The placement carrier of an occurrence that an applied Remove takes out.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RemovedOccurrence {
    /// Native scope of the Design stream.
    stream: String,
    /// Record index of the placement carrier.
    target: u32,
}

/// The occurrences that an applied standalone Remove takes out.
pub(crate) fn decode_removed_occurrences(
    scan: &ContainerScan<'_>,
) -> Result<BTreeSet<RemovedOccurrence>, CodecError> {
    let mut out = BTreeSet::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta_name) = entry
            .name
            .strip_suffix("BulkStream.dat")
            .map(|stem| format!("{stem}MetaStream.dat"))
            .filter(|name| scan.entries.iter().any(|entry| entry.name == *name))
        else {
            continue;
        };
        let meta = scan.parsed_metastream(&meta_name)?;
        let stream = crate::ids::native_scope(&entry.name);
        out.extend(removed_in_stream(
            scan.entry_bytes(&entry.name)?,
            &meta,
            &stream,
        )?);
    }
    Ok(out)
}

fn removed_in_stream(
    bytes: &[u8],
    meta: &MetaStream,
    stream: &str,
) -> Result<Vec<RemovedOccurrence>, CodecError> {
    let entities = |guid: &str| {
        meta.types
            .iter()
            .filter(|row| row.type_guid.as_str().eq_ignore_ascii_case(guid))
            .flat_map(|row| row.entities.values().copied())
            .collect::<BTreeSet<_>>()
    };
    let removals = entities(REMOVE_INSTANCE_TYPE_GUID);
    if removals.is_empty() {
        return Ok(Vec::new());
    }
    let relations = entities(DERIVED_INSTANCE_RELATION_TYPE_GUID);
    let mut removed = Vec::new();
    let mut carrier_of = BTreeMap::new();
    for record in crate::metastream::primary_record_frames(meta, bytes.len())? {
        let Some(body) = bytes.get(record.start..record.member_end) else {
            continue;
        };
        if removals.contains(&record.entity_id) {
            removed.extend(applied_removal_relation(body));
        } else if relations.contains(&record.entity_id) {
            if let Some(carrier) = relation_carrier(body) {
                carrier_of.insert(record.entity_id, carrier);
            }
        }
    }
    Ok(removed
        .into_iter()
        .filter_map(|relation| {
            Some(RemovedOccurrence {
                stream: stream.to_owned(),
                target: u32::try_from(*carrier_of.get(&relation)?).ok()?,
            })
        })
        .collect())
}

/// Advance `at` over `count` zero bytes.
fn zeros(record: &[u8], at: &mut usize, count: usize) -> Option<()> {
    let end = at.checked_add(count)?;
    let run = record.get(*at..end)?;
    *at = end;
    run.iter().all(|byte| *byte == 0).then_some(())
}

/// The occurrence relation of a `RemoveInstance` record, without its paired
/// header, that stores the null occurrence key and whose item tail has a
/// result and stands before the rollback marker. The relation reference, the
/// key, seven zero bytes, the history state and the kind are contiguous, and
/// the kind occurs once. The removal half of a `CutPaste` stores the key of
/// the occurrence that moves.
fn applied_removal_relation(record: &[u8]) -> Option<u64> {
    let mut kind = Vec::new();
    kind.extend_from_slice(&u32::try_from(KIND.len()).ok()?.to_le_bytes());
    kind.extend(KIND.encode_utf16().flat_map(u16::to_le_bytes));
    let mut kinds = memchr::memmem::find_iter(record, &kind);
    let kind_at = kinds.next()?;
    if kinds.next().is_some() {
        return None;
    }
    let key_at = kind_at.checked_sub(prefix::KIND_LENGTH - prefix::OCCURRENCE_KEY)?;
    let (key, mut at) = lp_utf16_bounded(record, key_at, 36..=36)?;
    zeros(record, &mut at, KEY_ZEROS)?;
    if key != NULL_KEY || at + (prefix::KIND_LENGTH - prefix::HISTORY_STATE) != kind_at {
        return None;
    }
    let state = item_tail_flags(record, kind_at.checked_add(kind.len())?, record.len())?;
    if state.no_result || state.rolled_back {
        return None;
    }
    let ending_at_key = |width: usize| {
        let mut at = key_at.checked_sub(width)?;
        let (relation, _) = take_reference(record, &mut at)?.into_local()?;
        (at == key_at).then_some(relation)
    };
    ending_at_key(prefix::OCCURRENCE_KEY - prefix::SOURCE_RELATION_REFERENCE)
        .or_else(|| ending_at_key(TYPED_LOCAL_REFERENCE_LEN))
}

/// The placement carrier of an occurrence relation.
fn relation_carrier(record: &[u8]) -> Option<u64> {
    let mut at = relation::ZERO_RUN;
    zeros(
        record,
        &mut at,
        relation::OCCURRENCE_REFERENCE - relation::ZERO_RUN,
    )?;
    let (carrier, _) = take_reference(record, &mut at)?.into_local()?;
    Some(carrier)
}

/// Take each occurrence of a removed carrier out of the product.
/// Return the number of these occurrences.
pub(crate) fn apply_removed_occurrences(
    occurrences: &mut [cadmpeg_ir::products::Occurrence],
    parents_of: &BTreeMap<cadmpeg_ir::ids::OccurrenceId, cadmpeg_ir::ids::OccurrenceId>,
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    removed: &BTreeSet<RemovedOccurrence>,
    components: &BTreeMap<String, super::components::StreamComponents>,
) -> usize {
    let paths = removed
        .iter()
        .map(|entry| CarrierPath {
            stream: &entry.stream,
            target: entry.target,
            ancestors: &[],
        })
        .collect::<Vec<_>>();
    let named = occurrences_of_paths(
        occurrences,
        parents_of,
        carriers,
        references,
        &paths,
        components,
    )
    .into_iter()
    .map(|(position, _)| position)
    .collect::<BTreeSet<_>>();
    for &position in &named {
        occurrences[position].suppressed = Some(true);
    }
    named.len()
}

#[cfg(test)]
mod tests;
