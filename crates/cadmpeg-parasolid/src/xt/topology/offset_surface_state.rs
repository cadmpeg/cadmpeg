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

#[cfg(test)]
mod tests {
    use super::OffsetSurfaceState;

    #[test]
    fn offset_state_preserves_signed_distance_and_checks_support() {
        for distance in [0.0, -0.0, -2.5, f64::MAX] {
            let state = OffsetSurfaceState::new(6, distance).unwrap();
            let wire = serde_json::to_string(&state).unwrap();
            assert_eq!(
                wire,
                format!(
                    "{{\"support_xmt\":6,\"distance\":{}}}",
                    serde_json::to_string(&distance).unwrap()
                )
            );
            let decoded: OffsetSurfaceState = serde_json::from_str(&wire).unwrap();
            assert_eq!(decoded.distance().get().to_bits(), distance.to_bits());
        }
        for support in [0, 1] {
            let wire = format!("{{\"support_xmt\":{support},\"distance\":2.5}}");
            assert!(serde_json::from_str::<OffsetSurfaceState>(&wire)
                .unwrap_err()
                .to_string()
                .contains("support_xmt"));
        }
        for distance in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(OffsetSurfaceState::new(6, distance)
                .unwrap_err()
                .contains("distance"));
        }
    }
}
