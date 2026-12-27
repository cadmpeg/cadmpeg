// SPDX-License-Identifier: Apache-2.0
//! The placed instances of a document's bodies, with the refusals in the terms
//! of the measurement.

use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::placed::{placed_instances, PlacementRefusal};
use cadmpeg_ir::products::{instance_bodies, Occurrence, ProductDefinition};
use cadmpeg_ir::CadIr;

pub(crate) use cadmpeg_ir::products::placed::PlacedInstance;

use crate::reason::UnavailableReason;
use crate::FastMap;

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

pub(crate) fn path_cycles(path: &[&Occurrence]) -> bool {
    let Some((last, earlier)) = path.split_last() else {
        return false;
    };
    earlier.iter().any(|entry| entry.id == last.id)
}

pub(crate) fn resolve_shown_bodies<'ir>(
    from: &'ir ProductDefinition,
    definition: &'ir ProductDefinition,
    path: &[&'ir Occurrence],
    definitions: &FastMap<&'ir str, &'ir ProductDefinition>,
) -> &'ir [BodyId] {
    instance_bodies(from, path, |id| definitions.get(id.as_str()).copied())
        .unwrap_or(&definition.bodies)
}

pub(crate) fn owned_occurrences<'ir>(
    definition: &'ir ProductDefinition,
    occurrences: &FastMap<&'ir str, &'ir Occurrence>,
) -> Vec<&'ir Occurrence> {
    definition
        .occurrences
        .iter()
        .filter_map(|id| occurrences.get(id.as_str()).copied())
        .collect()
}

#[cfg(test)]
mod tests;
