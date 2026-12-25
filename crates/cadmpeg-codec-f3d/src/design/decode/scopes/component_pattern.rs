// SPDX-License-Identifier: Apache-2.0
//! The seeds and the copies that the prologue of a component pattern lists.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{bounded_len, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::IdentityKey;

use crate::bytes::{lp_utf16_bounded, take_reference};
use crate::design::decode::meta::StreamTypes;
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::ids::native_stream;
use crate::layout::{
    component_pattern_copy_entry as entry_layout, component_pattern_prefix as prefix_layout,
    component_pattern_prefix_flagged as flagged_layout, derived_instance_matrix as matrix_layout,
    derived_instance_prefix as step_layout, derived_instance_reference as reference_layout,
    indexed_design_record_header as header_layout,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use crate::records::feature::patterns::{
    DesignComponentPatternCopy, DesignComponentPatternInstance, DesignComponentPatternRun,
    COMPONENT_PATTERN_SEED_KEY,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::mesh::DesignOccurrenceKey;

/// UTF-16 code units of a hyphenated GUID.
const GUID_UNITS: usize = 36;
/// Bytes of a counted hyphenated GUID.
const GUID_LEN: usize = 4 + 2 * GUID_UNITS;

/// The positions that the prologue lists, before any join.
struct Listing {
    /// Occurrence steps of the seeds, then of the copies.
    steps: Vec<u32>,
    entries: Vec<Entry>,
}

struct Entry {
    key: u32,
    /// The occurrence of each copy and of its seed.
    pairs: Vec<[DesignOccurrenceKey; 2]>,
}

/// The seeds and the placed copies of the component pattern `scope`. A copy
/// is placed where one of the occurrence steps of the scope names its
/// occurrence: the list also keeps the entries of copies that an edit of the
/// pattern removed.
pub(super) fn run(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    occurrences: &[DesignComponentOccurrence],
) -> Result<Option<DesignComponentPatternRun>, CodecError> {
    if !matches!(
        design_feature_family(&scope.kind()),
        Some(DesignFeatureFamily::RectangularPattern | DesignFeatureFamily::CircularPattern)
    ) {
        return Ok(None);
    }
    let Some(listing) = listing(bytes, scope, types) else {
        return Ok(None);
    };
    let pairs = listing.entries.iter().map(|entry| entry.pairs.len());
    ctx.retain_bytes(
        pairs
            .sum::<usize>()
            .checked_mul(std::mem::size_of::<DesignComponentPatternCopy>())
            .map(u64_from_index)
            .ok_or_else(|| CodecError::malformed("F3D component pattern storage overflows"))?,
        "F3D component pattern copies",
    )?;
    Ok(joined(bytes, records, scope, listing, occurrences))
}

fn listing(bytes: &[u8], scope: &DesignParameterScope, types: &StreamTypes<'_>) -> Option<Listing> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.reference_count_offset()).ok()?;
    let prologue = bytes.get(start..end)?;
    let mut at = steps_start(prologue)?;
    let mut steps = Vec::new();
    for _ in 0..counted(prologue, &mut at, reference_layout::LEN + 1)? {
        let step = local_target(prologue, &mut at, DERIVED_INSTANCE_RELATION_TYPE_GUID)?;
        if !types
            .get(u64::from(step))
            .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(DERIVED_INSTANCE_RELATION_TYPE_GUID))
        {
            return None;
        }
        // Flag `1` states the identity placement, and `0` precedes a matrix.
        let placement = match prologue.get(at)? {
            1 => 1,
            0 => matrix_layout::LEN + 1,
            _ => return None,
        };
        at = at
            .checked_add(placement)
            .filter(|at| *at <= prologue.len())?;
        steps.push(step);
    }
    let mut keys = HashSet::new();
    let mut entries = Vec::new();
    for _ in 0..counted(prologue, &mut at, entry_layout::LEN)? {
        let key = u32::try_from(View::u64_le_at(prologue, at)?).ok()?;
        at += entry_layout::PAIR_COUNT;
        let mut pairs = Vec::new();
        for _ in 0..counted(prologue, &mut at, 2 * GUID_LEN)? {
            pairs.push([guid(prologue, &mut at)?, guid(prologue, &mut at)?]);
        }
        if key == 0 || pairs.is_empty() || !keys.insert(key) {
            return None;
        }
        entries.push(Entry { key, pairs });
    }
    // The reference to the pattern payload follows the list.
    take_reference(prologue, &mut at)?.into_local()?;
    (!steps.is_empty()).then_some(Listing { steps, entries })
}

/// The offset of the step count: after eleven zero bytes, or after nine zero
/// bytes, the extension flag and five zero bytes.
fn steps_start(prologue: &[u8]) -> Option<usize> {
    let zero = |from: usize, to: usize| {
        prologue
            .get(from..to)
            .is_some_and(|run| run.iter().all(|byte| *byte == 0))
    };
    if !zero(header_layout::LEN, flagged_layout::EXTENSION_FLAG) {
        return None;
    }
    let count = match prologue.get(flagged_layout::EXTENSION_FLAG)? {
        0 => prefix_layout::STEP_COUNT,
        1 => flagged_layout::STEP_COUNT,
        _ => return None,
    };
    zero(flagged_layout::EXTENSION_FLAG + 1, count).then_some(count)
}

/// Take a u32 count of elements that each occupy at least `minimum` bytes.
fn counted(bytes: &[u8], at: &mut usize, minimum: usize) -> Option<usize> {
    let count = View::u32_le_at(bytes, *at)?;
    *at = at.checked_add(4)?;
    bounded_len(u64::from(count), minimum, bytes.len().checked_sub(*at)?)
}

/// Take a same-segment reference whose inline type, where it has one, is
/// `type_guid`.
fn local_target(bytes: &[u8], at: &mut usize, type_guid: &str) -> Option<u32> {
    let (target, stored) = take_reference(bytes, at)?.into_local()?;
    stored
        .is_none_or(|stored| stored.eq_ignore_ascii_case(type_guid))
        .then(|| u32::try_from(target).ok())
        .flatten()
}

fn guid(bytes: &[u8], at: &mut usize) -> Option<DesignOccurrenceKey> {
    let (text, end) = lp_utf16_bounded(bytes, *at, GUID_UNITS..=GUID_UNITS)?;
    *at = end;
    DesignOccurrenceKey::try_from(text).ok()
}

fn joined(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    listing: Listing,
    occurrences: &[DesignComponentOccurrence],
) -> Option<DesignComponentPatternRun> {
    let stream = native_stream(&scope.id)?;
    let mut carriers = HashMap::new();
    for occurrence in occurrences
        .iter()
        .filter(|occurrence| native_stream(&occurrence.id) == Some(stream))
    {
        carriers
            .entry(occurrence.record_index)
            .and_modify(|key| *key = None)
            .or_insert_with(|| Some(occurrence.occurrence_guid.identity_key()));
    }
    let mut placed = HashMap::<IdentityKey, u32>::new();
    let mut unlisted_steps = Vec::new();
    for step in &listing.steps {
        let occurrence = step_carrier(bytes, records, *step)
            .and_then(|carrier| carriers.get(&carrier).cloned().flatten());
        match occurrence {
            Some(occurrence) if !placed.contains_key(&occurrence) => {
                placed.insert(occurrence, *step);
            }
            _ => unlisted_steps.push(*step),
        }
    }
    let seeds = listing
        .entries
        .iter()
        .find(|entry| entry.key == COMPONENT_PATTERN_SEED_KEY)?
        .pairs
        .iter()
        .map(|[_, seed]| seed.clone())
        .collect::<Vec<_>>();
    for seed in &seeds {
        placed.remove(&seed.identity_key());
    }
    let mut instances = Vec::new();
    for entry in listing.entries {
        let of_the_seeds = entry.pairs.len() == seeds.len()
            && entry
                .pairs
                .iter()
                .zip(&seeds)
                .all(|([_, stored], seed)| stored.identity_key() == seed.identity_key());
        if entry.key == COMPONENT_PATTERN_SEED_KEY
            || !of_the_seeds
            || !entry
                .pairs
                .iter()
                .all(|[copy, _]| placed.contains_key(&copy.identity_key()))
        {
            continue;
        }
        let copies = entry
            .pairs
            .into_iter()
            .map(|[copy, _]| {
                let step_record_index = placed.remove(&copy.identity_key())?;
                Some(DesignComponentPatternCopy {
                    step_record_index,
                    occurrence_guid: copy,
                })
            })
            .collect::<Option<_>>()?;
        instances.push(DesignComponentPatternInstance {
            key: entry.key,
            copies,
        });
    }
    unlisted_steps.extend(placed.into_values());
    unlisted_steps.sort_unstable();
    Some(DesignComponentPatternRun {
        seeds,
        instances,
        unlisted_steps,
    })
}

/// The occurrence carrier that the occurrence step `step` names, where its
/// frames agree.
fn step_carrier(bytes: &[u8], records: &IndexedRecordOffsets, step: u32) -> Option<u32> {
    let mut carriers = records.offsets(step).iter().filter_map(|start| {
        let frame = bytes.get(*start..)?;
        let zeros = frame.get(header_layout::LEN..step_layout::REFERENCE_MARKER)?;
        if zeros.iter().any(|byte| *byte != 0) {
            return None;
        }
        local_target(
            frame,
            &mut { step_layout::REFERENCE_MARKER },
            OCCURRENCE_PLACEMENT_TYPE_GUID,
        )
    });
    let first = carriers.next()?;
    carriers.all(|carrier| carrier == first).then_some(first)
}

#[cfg(test)]
mod tests;
