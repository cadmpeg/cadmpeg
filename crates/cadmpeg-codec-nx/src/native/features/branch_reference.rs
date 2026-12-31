// SPDX-License-Identifier: Apache-2.0
//! The references of a counted construction branch in its stored native record.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::om::branch_items::BranchItems;
use crate::om::reference_index::PayloadIndexToken;
use serde::{Deserialize, Serialize};

pub(super) type Target = (PayloadIndexToken, Option<String>);

/// One numbered and located reference of a branch.
#[derive(Serialize, Deserialize)]
pub(super) struct BranchReference {
    pub(super) ordinal: u32,
    #[serde(flatten)]
    pub(super) token: PayloadIndexToken,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_data_block"
    )]
    pub(super) data_block: Option<String>,
    pub(super) source_offset: u64,
}

impl BranchReference {
    pub(super) fn take_target(&mut self) -> Target {
        (self.token, self.data_block.take())
    }
}

pub(super) fn take_branch_items(
    members: &mut [BranchReference],
) -> Result<BranchItems<Target>, String> {
    let mut targets = Vec::new();
    targets
        .try_reserve_exact(members.len())
        .map_err(|_| "members: allocation failed")?;
    targets.extend(members.iter_mut().map(BranchReference::take_target));
    BranchItems::new(targets).map_err(|error| format!("members: {error}"))
}

pub(super) fn check_references(
    declared_count: u8,
    members: &[BranchReference],
    last: (&str, &BranchReference),
    member_offsets: impl Iterator<Item = u64>,
    last_offset: u64,
) -> Result<(), String> {
    let Some(expected_last_ordinal) = declared_count.checked_sub(1) else {
        return Err("declared_count must equal members length plus one".to_owned());
    };
    if usize::from(expected_last_ordinal) != members.len() {
        return Err("declared_count must equal members length plus one".to_owned());
    }
    for ((member, ordinal), offset) in members.iter().zip(0_u32..).zip(member_offsets) {
        if member.ordinal != ordinal {
            return Err("members.ordinal must follow serialized order".to_owned());
        }
        if member.source_offset != offset {
            return Err("members.source_offset must follow the branch frame".to_owned());
        }
    }
    let (name, last) = last;
    if last.ordinal != u32::from(expected_last_ordinal) {
        return Err(format!("{name}.ordinal must equal members length"));
    }
    if last.source_offset != last_offset {
        return Err(format!("{name}.source_offset must follow the branch frame"));
    }
    Ok(())
}

cadmpeg_core::named_optional_field!(deserialize_data_block, String, "data_block");
