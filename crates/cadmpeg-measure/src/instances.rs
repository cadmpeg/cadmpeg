// SPDX-License-Identifier: Apache-2.0
//! The placed instances of a document's bodies, with the refusals in the terms
//! of the measurement.

use cadmpeg_ir::products::placed::{placed_instances, PlacementRefusal};
use cadmpeg_ir::CadIr;

pub(crate) use cadmpeg_ir::products::placed::PlacedInstance;

use crate::reason::UnavailableReason;

#[derive(Debug, Clone)]
pub(crate) struct EnumerationFailure {
    pub(crate) reason: UnavailableReason,
    pub(crate) entity: Option<String>,
    pub(crate) message: &'static str,
}

pub(crate) fn enumerate_instances(
    ir: &CadIr,
) -> Result<Vec<PlacedInstance<'_>>, EnumerationFailure> {
    placed_instances(ir, &mut |_, _| {}).map_err(|failure| EnumerationFailure {
        reason: match failure.refusal {
            PlacementRefusal::TooMany => UnavailableReason::EvaluationWorkExhausted,
            PlacementRefusal::Cycle => UnavailableReason::PlacementOccurrenceChainBroken,
            PlacementRefusal::NonFinite => UnavailableReason::PlacementNonFinite,
        },
        entity: failure.entity,
        message: failure.refusal.message(),
    })
}

#[cfg(test)]
mod tests;
