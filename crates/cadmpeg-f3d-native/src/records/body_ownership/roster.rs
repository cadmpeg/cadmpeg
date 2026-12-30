// SPDX-License-Identifier: Apache-2.0
//! The owner roster between a Body-container owner and a component definition.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use super::{local_reference, Form, COUNT_BYTES, LOCAL_REFERENCE_BYTES};
use crate::layout::body_container_owner as owner_layout;
use crate::layout::body_container_owner_roster_head as roster_layout;

pub const OWNER_GUID: &str = "074F9459-89C2-4B7D-8AB4-DCE67AE944FE";
pub const OWNER_BASE_GUID: &str = "63D6AD42-466A-40B7-9CCD-EB21BC500EF6";
pub const ROSTER_GUID: &str = "7E84430B-74C7-4B67-92D0-4131A0B79109";

/// The roster references that join a Body-container owner to its component
/// definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnerRoster {
    pub record_index: u64,
    pub owner: NativeBytes<[u8; LOCAL_REFERENCE_BYTES]>,
    pub component: NativeBytes<[u8; LOCAL_REFERENCE_BYTES]>,
}

impl OwnerRoster {
    pub fn owner(&self) -> Option<u64> {
        target(&self.owner[..], 0)
    }

    pub fn component(&self) -> Option<u64> {
        target(&self.component[..], 0)
    }
}

fn target(bytes: &[u8], at: usize) -> Option<u64> {
    let mut cursor = at;
    local_reference(bytes, &mut cursor, "", Form::Local)
}

pub fn owner_links(record: &[u8]) -> Option<(u64, u64)> {
    (record.len() == owner_layout::LEN).then_some(())?;
    Some((
        target(record, owner_layout::BODY_CONTAINER)?,
        target(record, owner_layout::ROSTER)?,
    ))
}

pub struct RosterLinks<'a> {
    bytes: &'a [u8],
    owners: Vec<u64>,
    component: u64,
}

impl RosterLinks<'_> {
    pub fn owners(&self) -> &[u64] {
        &self.owners
    }

    pub fn component(&self) -> u64 {
        self.component
    }

    pub fn proof(&self, record_index: u64, ordinal: usize) -> Option<OwnerRoster> {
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

pub fn roster_links(record: &[u8]) -> Option<RosterLinks<'_>> {
    const ROSTER_FIXED_LEN: usize = roster_layout::LEN + LOCAL_REFERENCE_BYTES;
    let count = View::u32_le_at(record, roster_layout::OWNER_COUNT)?;
    let list = record.len().checked_sub(ROSTER_FIXED_LEN)?;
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

pub fn names_once(record: &[u8], record_index: u64) -> bool {
    let index = record_index.to_le_bytes();
    let mut matches = record.windows(LOCAL_REFERENCE_BYTES).filter(|reference| {
        reference[0] == 1
            && reference[1..=index.len()] == index
            && index
                .len()
                .checked_add(1)
                .is_some_and(|start| reference.get(start..) == Some(&[0, 0][..]))
    });
    matches.next().is_some() && matches.next().is_none()
}

const _: () = assert!(roster_layout::OWNER_COUNT + COUNT_BYTES == roster_layout::LEN);
