// SPDX-License-Identifier: Apache-2.0
//! Source-scoped addresses of consolidated allocations.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use crate::wire::bytes::{AllocationReference, AllocationReferenceEncoding};
use crate::wire::records::{
    parse_consolidated_allocation_record, records_are_contiguous, stated_journal_start,
    ConsolidatedRecord, SourceExtent,
};

#[derive(Debug, Clone, Copy)]
enum AddressTarget {
    Unique(usize),
    Ambiguous,
}

#[derive(Debug, Clone, Copy)]
struct AllocationLocation {
    scope: usize,
    address: Option<u64>,
    /// Whether no other record has the source offset or the address.
    unique: bool,
}

pub(crate) struct AllocationJournal<'a> {
    records: &'a [ConsolidatedRecord],
    locations: Vec<AllocationLocation>,
    targets: HashMap<(usize, u64), AddressTarget>,
    indices: HashMap<(usize, usize), AddressTarget>,
    source_prefix_scopes: HashSet<usize>,
}

impl<'a> AllocationJournal<'a> {
    #[cfg(test)]
    pub(crate) fn new(records: &'a [ConsolidatedRecord]) -> Self {
        Self::build(None, records)
    }

    /// Build an allocation journal that bridges skipped width-4 allocation
    /// frames (such as `Flag13` governing roots) across logical gaps inside
    /// a source stream while keeping the same source-prefix address scope. The
    /// addresses of a source that states its journal count from the journal
    /// start.
    pub(crate) fn with_sources(
        data: &[u8],
        sources: &[Vec<SourceExtent>],
        records: &'a [ConsolidatedRecord],
    ) -> Self {
        Self::build(Some((data, sources)), records)
    }

    fn build(
        backing: Option<(&[u8], &[Vec<SourceExtent>])>,
        records: &'a [ConsolidatedRecord],
    ) -> Self {
        let mut locations = Vec::with_capacity(records.len());
        let mut targets = HashMap::new();
        let mut indices = HashMap::new();
        let mut source_prefix_scopes = HashSet::new();
        let mut seen_sources = HashSet::new();
        let mut address = Some(0_u64);
        let mut scope = 0;
        let mut repeated = Vec::new();
        for (index, record) in records.iter().enumerate() {
            let key = (record.source_index(), record.source_range().start);
            repeated.extend(claim(indices.entry(key), index).into_iter().flatten());
            if index == 0 || !records_are_contiguous(&records[index - 1..=index]) {
                let previous = index
                    .checked_sub(1)
                    .map(|previous| &records[previous])
                    .filter(|previous| previous.source_index() == record.source_index());
                let bridged_increment = backing.and_then(|(data, sources)| {
                    let extents = sources.get(record.source_index())?;
                    let start = match previous {
                        Some(previous) => previous.source_range().end,
                        None => stated_journal_start(data, extents)?,
                    };
                    bridge_allocation_gap(data, extents, start, record.source_range().start)
                });
                if let (Some(_), Some(delta)) = (previous, bridged_increment) {
                    address = address.and_then(|value| apply_signed_delta(value, delta));
                } else {
                    scope = index;
                    address = apply_signed_delta(0, bridged_increment.unwrap_or(0));
                    if seen_sources.insert(record.source_index()) {
                        source_prefix_scopes.insert(scope);
                    }
                }
            }
            address = address
                .zip(record.token().allocation_delta())
                .and_then(|(value, delta)| apply_signed_delta(value, delta));
            let Some(value) = address else {
                locations.push(AllocationLocation {
                    scope,
                    address: None,
                    unique: true,
                });
                continue;
            };
            locations.push(AllocationLocation {
                scope,
                address: Some(value),
                unique: true,
            });
            repeated.extend(
                claim(targets.entry((scope, value)), index)
                    .into_iter()
                    .flatten(),
            );
        }
        for index in repeated {
            locations[index].unique = false;
        }
        Self {
            records,
            locations,
            targets,
            indices,
            source_prefix_scopes,
        }
    }

    pub(crate) fn index(&self, source: usize, source_offset: usize) -> Option<usize> {
        match self.indices.get(&(source, source_offset))? {
            AddressTarget::Unique(index) => Some(*index),
            AddressTarget::Ambiguous => None,
        }
    }

    pub(crate) fn record(&self, index: usize) -> Option<&'a ConsolidatedRecord> {
        self.records.get(index)
    }

    pub(crate) fn address(&self, index: usize) -> Option<u64> {
        self.locations
            .get(index)
            .filter(|location| location.unique)?
            .address
    }

    pub(crate) fn absolute_address(&self, index: usize) -> Option<u64> {
        self.source_prefix_scopes
            .contains(&self.locations.get(index)?.scope)
            .then(|| self.address(index))?
    }

    pub(crate) fn resolve_address(
        &self,
        origin: usize,
        address: u64,
    ) -> Option<&'a ConsolidatedRecord> {
        let location = self.locations.get(origin)?;
        location.address?;
        match self.targets.get(&(location.scope, address))? {
            AddressTarget::Unique(index) => self.records.get(*index),
            AddressTarget::Ambiguous => None,
        }
    }

    pub(crate) fn resolve_weighted_distance(
        &self,
        origin: usize,
        distance: u32,
    ) -> Option<&'a ConsolidatedRecord> {
        self.resolve_address(
            origin,
            self.address(origin)?.checked_sub(u64::from(distance))?,
        )
    }

    /// Resolve a payload reference of the record at `origin`. A backward form
    /// counts addresses back from the origin. A forward form names the address
    /// `value + 1` past the origin.
    pub(crate) fn resolve_reference(
        &self,
        origin: usize,
        reference: AllocationReference,
    ) -> Option<&'a ConsolidatedRecord> {
        let value = u64::from(reference.value);
        let Some(address) = self.locations.get(origin)?.address else {
            return self.resolve_unaddressed(origin, reference);
        };
        let target = match reference.encoding {
            AllocationReferenceEncoding::BackwardDistance
            | AllocationReferenceEncoding::WidthCoded => address.checked_sub(value)?,
            AllocationReferenceEncoding::OwnedChild
            | AllocationReferenceEncoding::TaggedU8
            | AllocationReferenceEncoding::TaggedU16
            | AllocationReferenceEncoding::TaggedU24 => {
                address.checked_add(value)?.checked_add(1)?
            }
            AllocationReferenceEncoding::Selector2 => return None,
        };
        self.resolve_address(origin, target)
    }

    /// Resolve a one-byte reference by record count in a run whose addresses
    /// are unknown.
    fn resolve_unaddressed(
        &self,
        origin: usize,
        reference: AllocationReference,
    ) -> Option<&'a ConsolidatedRecord> {
        let value = usize::try_from(reference.value).ok()?;
        let target = match reference.encoding {
            AllocationReferenceEncoding::BackwardDistance => origin.checked_sub(value)?,
            AllocationReferenceEncoding::OwnedChild => origin.checked_add(1)?.checked_add(value)?,
            AllocationReferenceEncoding::WidthCoded
            | AllocationReferenceEncoding::Selector2
            | AllocationReferenceEncoding::TaggedU8
            | AllocationReferenceEncoding::TaggedU16
            | AllocationReferenceEncoding::TaggedU24 => return None,
        };
        self.record_in_scope(origin, target)
    }

    fn record_in_scope(&self, origin: usize, target: usize) -> Option<&'a ConsolidatedRecord> {
        (self.locations.get(origin)?.scope == self.locations.get(target)?.scope)
            .then(|| self.records.get(target))?
    }
}

/// Bind `slot` to `index`. A slot that an earlier record holds becomes
/// ambiguous, and the result is this record with the earlier one.
fn claim<K>(slot: Entry<'_, K, AddressTarget>, index: usize) -> [Option<usize>; 2] {
    match slot {
        Entry::Vacant(slot) => {
            slot.insert(AddressTarget::Unique(index));
            [None; 2]
        }
        Entry::Occupied(mut slot) => match slot.insert(AddressTarget::Ambiguous) {
            AddressTarget::Unique(earlier) => [Some(earlier), Some(index)],
            AddressTarget::Ambiguous => [None, Some(index)],
        },
    }
}

/// Walk a logical byte gap inside one record source and return the signed sum
/// of its allocation deltas when every byte of the gap is closed by valid
/// consolidated allocation frames.
fn bridge_allocation_gap(
    data: &[u8],
    extents: &[SourceExtent],
    start: usize,
    end: usize,
) -> Option<i64> {
    if start >= end {
        return None;
    }
    let gap_len = end - start;
    // Copy only the bounded logical gap bytes (handles extent-spanning gaps too).
    let mut logical = 0usize;
    let mut gap = Vec::new();
    let mut borrowed: Option<&[u8]> = None;
    for extent in extents {
        let range = extent.range();
        let ext_len = range.end.checked_sub(range.start)?;
        let ext_end = logical.checked_add(ext_len)?;
        if ext_end > start && logical < end {
            let copy_start = start.max(logical) - logical;
            let copy_end = end.min(ext_end) - logical;
            let slice = data.get(range.start + copy_start..range.start + copy_end)?;
            if borrowed.is_none() && gap.is_empty() && slice.len() == gap_len {
                borrowed = Some(slice);
                break;
            }
            if gap.is_empty() {
                gap.reserve(gap_len);
            }
            gap.extend_from_slice(slice);
        }
        logical = ext_end;
        if logical >= end {
            break;
        }
    }
    let bytes = match borrowed {
        Some(slice) => slice,
        None if gap.len() == gap_len => gap.as_slice(),
        None => return None,
    };
    let mut pos = 0usize;
    let mut total = 0_i64;
    while pos < bytes.len() {
        let rec = parse_consolidated_allocation_record(bytes, pos, bytes.len())?;
        total = total.checked_add(rec.token().allocation_delta()?)?;
        let next = rec.range()?.end;
        if next <= pos {
            return None;
        }
        pos = next;
    }
    Some(total)
}

fn apply_signed_delta(address: u64, delta: i64) -> Option<u64> {
    if delta >= 0 {
        address.checked_add(u64::try_from(delta).ok()?)
    } else {
        address.checked_sub(delta.unsigned_abs())
    }
}

#[cfg(test)]
mod tests;
