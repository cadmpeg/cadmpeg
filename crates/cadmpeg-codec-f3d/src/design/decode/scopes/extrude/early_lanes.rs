// SPDX-License-Identifier: Apache-2.0
//! The variable part of the early distance-only Extrude prologue (§3.1): the
//! nullable reference slots behind the profile normal, and the counted lists up
//! to the ordered reference table.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::design::decode::scopes::prologue_fields::unit_normal_at;
use crate::design::decode::scopes::shared_frames::{zero_run_end, Members, MARKED_REFERENCE_LEN};
use crate::design::decode::text::fixed_guid_end;
use crate::layout::early_distance_extrude_absent_prefix as early_absent;

/// The profile normal, from the operation field.
pub(super) const PROFILE_NORMAL: usize = early_absent::PROFILE_NORMAL - early_absent::OPERATION;
/// The first reference slot, from the operation field.
pub(super) const REFERENCE_SLOTS: usize = early_absent::LEN - early_absent::OPERATION;

/// Whether the lanes can be `bytes` longer than those of one distance and one
/// body record. The reference to a second distance replaces one absent byte.
pub(super) fn lengthen_by(bytes: usize, two_distances: bool) -> bool {
    let second_distance = if two_distances {
        MARKED_REFERENCE_LEN - 1
    } else {
        0
    };
    bytes
        .checked_sub(second_distance)
        .is_some_and(|bodies| bodies.is_multiple_of(MARKED_REFERENCE_LEN))
}

pub(super) struct EarlyLanes {
    /// The place of the reference to the owner of `AgainstDistance`.
    pub(super) against_reference: Option<usize>,
}

/// Read the slots and the lists, which must fill the record up to its
/// reference count.
pub(super) fn read(
    bytes: &[u8],
    operation: usize,
    reference_count_at: usize,
    members: &[u32],
) -> Option<EarlyLanes> {
    unit_normal_at(bytes, operation.checked_add(PROFILE_NORMAL)?)?;
    let slots_at = operation.checked_add(REFERENCE_SLOTS)?;
    let mut view = View::over_retained(bytes);
    view.seek(slots_at)?;
    let mut lanes = Members(view);
    let mut slots = [None; 6];
    for slot in &mut slots {
        *slot = lanes.reference()?.record();
    }
    let [against, Some(_), Some(_), None, Some(_), None] = slots else {
        return None;
    };
    let [profiles, _created_bodies, _consumed_bodies, body_groups] =
        [lanes.run()?, lanes.run()?, lanes.run()?, lanes.run()?];
    let mut scope_records = slots.iter().flatten().chain(&profiles).chain(&body_groups);
    let table = zero_run_end(bytes, fixed_guid_end(bytes, lanes.0.position())?, 1)?;
    (profiles.len() == 1
        && table == reference_count_at
        && scope_records.all(|record| members.contains(record)))
    .then_some(EarlyLanes {
        against_reference: against.map(|_| slots_at),
    })
}
