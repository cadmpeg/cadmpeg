// SPDX-License-Identifier: Apache-2.0
//! Native operation-state slot-lane metadata and wire admission.

use super::{OmOperationStateRecord, StateFrameWire};
use crate::om::state_index::StateIndexToken;
use crate::om::state_slot_lane::StateSlotLane;
use crate::om::state_slots::StateSlots;
use serde::{Deserialize, Serialize};

pub(in crate::native) type OmOperationStateSlotLane = OmOperationStateRecord<StateSlotLane<u64>>;

#[derive(Serialize)]
pub(crate) struct SlotLaneFieldsRef<'a> {
    slots: &'a StateSlots<Option<StateIndexToken>>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SlotLaneFieldsWire {
    slots: StateSlots<Option<StateIndexToken>>,
}

impl StateFrameWire for StateSlotLane<u64> {
    type Ref<'a> = SlotLaneFieldsRef<'a>;
    type Wire = SlotLaneFieldsWire;
    const END_OFFSET_ERR: &'static str = "end_offset: disagrees with the slot-lane tokens";

    fn offset(&self) -> u64 {
        self.offset()
    }

    fn end_offset(&self) -> u64 {
        self.end_offset()
    }

    fn as_ref_wire(&self) -> Self::Ref<'_> {
        SlotLaneFieldsRef {
            slots: self.slots(),
        }
    }

    #[cfg(test)]
    fn into_wire(self) -> Self::Wire {
        SlotLaneFieldsWire {
            slots: self.into_slots(),
        }
    }

    fn from_wire(source_offset: u64, wire: Self::Wire) -> Result<Self, String> {
        Self::new(source_offset, wire.slots).map_err(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::OmOperationStateSlotLane;
    use crate::test_support::test_wire::assert_canonical_wire;
    use crate::test_support::test_wire::assert_extent_bounds;

    #[test]
    fn wire_end_is_derived_from_slots_and_fixed_framing() {
        let json = r#"{"id":"lane","section_link":"section","ordinal":0,"slots":[],"source_entry":"om","source_offset":10,"end_offset":15}"#;
        assert_canonical_wire::<OmOperationStateSlotLane>(json);
        assert_extent_bounds::<OmOperationStateSlotLane>(
            json,
            ("end_offset", 16),
            &[("source_offset", u64::MAX - 5), ("end_offset", u64::MAX)],
            &[("source_offset", u64::MAX - 4)],
        );
    }
}
