// SPDX-License-Identifier: Apache-2.0
//! Offset-surface support and finite signed distance in model millimetres.

use crate::xmt::NonNullXmt;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

/// The checked support and signed distance of one offset surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StateWire", into = "StateWire")]
pub struct OffsetSurfaceState {
    support: NonNullXmt,
    distance: FiniteReal,
}

impl OffsetSurfaceState {
    pub(super) fn new(support: u32, distance: f64) -> Result<Self, &'static str> {
        let distance = FiniteReal::new(distance).ok_or("distance: must be finite")?;
        Ok(Self {
            support: support
                .try_into()
                .map_err(|_| "support_xmt: must exceed one")?,
            distance,
        })
    }
    /// The non-null support surface reference.
    pub fn support(self) -> u32 {
        self.support.into()
    }
    /// The signed offset distance in model millimetres.
    pub fn distance(self) -> FiniteReal {
        self.distance
    }
}

#[derive(Serialize, Deserialize)]
struct StateWire {
    support_xmt: u32,
    distance: f64,
}

impl From<OffsetSurfaceState> for StateWire {
    fn from(state: OffsetSurfaceState) -> Self {
        Self {
            support_xmt: state.support(),
            distance: state.distance().get(),
        }
    }
}

impl TryFrom<StateWire> for OffsetSurfaceState {
    type Error = &'static str;
    fn try_from(wire: StateWire) -> Result<Self, Self::Error> {
        Self::new(wire.support_xmt, wire.distance)
    }
}
