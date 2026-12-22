// SPDX-License-Identifier: Apache-2.0
//! The owner roster between a Body-container owner and a component definition.

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use super::{local_reference, Form, COUNT_BYTES, LOCAL_REFERENCE_BYTES};
use crate::layout::body_container_owner as owner_layout;
use crate::layout::body_container_owner_roster_head as roster_layout;

pub(crate) const OWNER_GUID: &str = "074F9459-89C2-4B7D-8AB4-DCE67AE944FE";
pub(crate) const OWNER_BASE_GUID: &str = "63D6AD42-466A-40B7-9CCD-EB21BC500EF6";
pub(crate) const ROSTER_GUID: &str = "7E84430B-74C7-4B67-92D0-4131A0B79109";

/// The roster references that join a Body-container owner to its component
/// definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct OwnerRoster {
    pub(crate) record_index: u64,
    pub(crate) owner: NativeBytes<[u8; LOCAL_REFERENCE_BYTES]>,
    pub(crate) component: NativeBytes<[u8; LOCAL_REFERENCE_BYTES]>,
}

impl OwnerRoster {
    /// The owner record that the roster lists.
    pub(crate) fn owner(&self) -> Option<u64> {
        target(&self.owner[..], 0)
    }

    /// The component definition that the roster names.
    pub(crate) fn component(&self) -> Option<u64> {
        target(&self.component[..], 0)
    }
}

/// The untyped same-segment reference at `at`.
fn target(bytes: &[u8], at: usize) -> Option<u64> {
    let mut cursor = at;
    local_reference(bytes, &mut cursor, "", Form::Local)
}

/// The Body container and the roster that a Body-container owner record names.
pub(crate) fn owner_links(record: &[u8]) -> Option<(u64, u64)> {
    (record.len() == owner_layout::LEN).then_some(())?;
    Some((
        target(record, owner_layout::BODY_CONTAINER)?,
        target(record, owner_layout::ROSTER)?,
    ))
}

/// The listed owners of a roster record and the component definition that
/// ends it.
pub(crate) struct RosterLinks<'a> {
    bytes: &'a [u8],
    owners: Vec<u64>,
    component: u64,
}

impl RosterLinks<'_> {
    pub(crate) fn owners(&self) -> &[u64] {
        &self.owners
    }

    pub(crate) fn component(&self) -> u64 {
        self.component
    }

    /// The references that join the listed owner `ordinal` to the component
    /// definition.
    pub(crate) fn proof(&self, record_index: u64, ordinal: usize) -> Option<OwnerRoster> {
        let owner = ordinal
            .checked_mul(LOCAL_REFERENCE_BYTES)?
            .checked_add(roster_layout::LEN)?;
        let component = self.bytes.len().checked_sub(LOCAL_REFERENCE_BYTES)?;
        let reference = |at: usize| {
            self.bytes
                .get(at..at.checked_add(LOCAL_REFERENCE_BYTES)?)?
                .try_into()
                .ok()
                .map(NativeBytes::new)
        };
        (ordinal < self.owners.len()).then_some(())?;
        Some(OwnerRoster {
            record_index,
            owner: reference(owner)?,
            component: reference(component)?,
        })
    }
}

/// The bytes that the owners of `record` and their proofs retain at most.
pub(crate) fn roster_retained_bytes(record: &[u8]) -> usize {
    let per_owner =
        2 * std::mem::size_of::<u64>() + std::mem::size_of::<(u64, Option<OwnerRoster>)>();
    (record.len() / LOCAL_REFERENCE_BYTES).saturating_mul(per_owner)
}

/// Read the counted owner list and the closing component reference of a roster
/// record.
pub(crate) fn roster_links(record: &[u8]) -> Option<RosterLinks<'_>> {
    let count = View::u32_le_at(record, roster_layout::OWNER_COUNT)?;
    let list = record
        .len()
        .checked_sub(roster_layout::LEN + LOCAL_REFERENCE_BYTES)?;
    let count = cadmpeg_core::decode::bounded_len(u64::from(count), LOCAL_REFERENCE_BYTES, list)?;
    (count.checked_mul(LOCAL_REFERENCE_BYTES)? == list).then_some(())?;
    let mut at = roster_layout::LEN;
    let mut owners = Vec::new();
    let mut seen = BTreeSet::new();
    for _ in 0..count {
        let owner = local_reference(record, &mut at, "", Form::Local)?;
        seen.insert(owner).then_some(())?;
        owners.push(owner);
    }
    let component = local_reference(record, &mut at, "", Form::Local)?;
    (at == record.len()).then_some(RosterLinks {
        bytes: record,
        owners,
        component,
    })
}

/// Whether `record` stores exactly one untyped same-segment reference to
/// `record_index`.
pub(crate) fn names_once(record: &[u8], record_index: u64) -> bool {
    let index = record_index.to_le_bytes();
    let mut matches = record.windows(LOCAL_REFERENCE_BYTES).filter(|reference| {
        reference[0] == 1
            && reference[1..=index.len()] == index
            && reference[index.len() + 1..] == [0, 0]
    });
    matches.next().is_some() && matches.next().is_none()
}

const _: () = assert!(roster_layout::OWNER_COUNT + COUNT_BYTES == roster_layout::LEN);

#[cfg(test)]
mod tests;
