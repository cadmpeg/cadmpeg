// SPDX-License-Identifier: Apache-2.0
//! Leading ordinary PARTITION and current PMARK nodes.

use super::pmark_state::PmarkState;
use crate::xmt::NonNullXmt;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct PartitionState {
    xmt: NonNullXmt,
    current_pmark: NonNullXmt,
    highest_id: u32,
}

/// A leading partition node and the current mark it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "PrefixWire")]
pub struct PartitionPrefixState {
    partition: PartitionState,
    current_pmark: PmarkState,
}

#[derive(Deserialize)]
struct PrefixWire {
    partition: PartitionState,
    current_pmark: PmarkState,
}

impl TryFrom<PrefixWire> for PartitionPrefixState {
    type Error = &'static str;
    fn try_from(wire: PrefixWire) -> Result<Self, Self::Error> {
        if u32::from(wire.partition.current_pmark) != wire.current_pmark.xmt() {
            return Err("current_pmark: must name the following PMARK node");
        }
        if u32::from(wire.partition.xmt) == wire.current_pmark.xmt() {
            return Err("partition.xmt: must differ from the current PMARK identity");
        }
        Ok(Self {
            partition: wire.partition,
            current_pmark: wire.current_pmark,
        })
    }
}

impl PartitionPrefixState {
    pub(crate) fn new(
        xmt: NonNullXmt,
        current_pmark: NonNullXmt,
        highest_id: u32,
        mark: PmarkState,
    ) -> Option<Self> {
        Self::try_from(PrefixWire {
            partition: PartitionState {
                xmt,
                current_pmark,
                highest_id,
            },
            current_pmark: mark,
        })
        .ok()
    }

    /// The partition's current mark.
    #[must_use]
    pub const fn current_pmark(&self) -> PmarkState {
        self.current_pmark
    }
}
