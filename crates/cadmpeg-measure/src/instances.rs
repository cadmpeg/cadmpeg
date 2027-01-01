// SPDX-License-Identifier: Apache-2.0
//! The placed instances of a document's bodies, with the refusals in the terms
//! of the measurement.

use std::collections::BTreeSet;

use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::queries::placed::{placed_instances, PlacementRefusal};
use cadmpeg_ir::queries::{CurrentProducts, Shows, Standing, Unsettled};
use cadmpeg_ir::CadIr;

pub(crate) use cadmpeg_ir::queries::placed::PlacedInstance;

use crate::reason::UnavailableReason;

#[derive(Debug, Clone)]
pub(crate) struct EnumerationFailure {
    pub(crate) reason: UnavailableReason,
    pub(crate) entity: Option<String>,
    pub(crate) message: &'static str,
}

/// The placed bodies of a document.
pub(crate) struct Instances<'ir> {
    pub(crate) placed: Vec<Standing<'ir, PlacedInstance<'ir>>>,
    /// The records that leave an instance open, also one that the product does
    /// not show as the records hold it.
    pub(crate) open_by: BTreeSet<Unsettled<'ir>>,
}

pub(crate) fn enumerate_instances(ir: &CadIr) -> Result<Instances<'_>, EnumerationFailure> {
    let mut open_by = BTreeSet::new();
    let placed = placed_instances(ir, &mut |visited| open_by.extend(visited.reason()));
    let placed = placed.map_err(|failure| EnumerationFailure {
        reason: match failure.refusal {
            PlacementRefusal::TooMany => UnavailableReason::EvaluationWorkExhausted,
            PlacementRefusal::Cycle => UnavailableReason::PlacementOccurrenceChainBroken,
            PlacementRefusal::NonFinite => UnavailableReason::PlacementNonFinite,
        },
        entity: failure.entity,
        message: failure.refusal.message(),
    })?;
    Ok(Instances { placed, open_by })
}

/// Visits the bodies that each instance of `products` shows, as the records
/// hold it, from the entry `top` at the path `above`, an outer instance before
/// those inside it.
///
/// # Errors
///
/// The first error of `visit`.
pub(crate) fn each_shown<'ir, E, Visit>(
    products: &CurrentProducts<'ir>,
    top: usize,
    above: &[&'ir OccurrenceId],
    visit: &mut Visit,
) -> Result<(), E>
where
    Visit: FnMut(&[&'ir OccurrenceId], &'ir [BodyId]) -> Result<(), E>,
{
    let mut path = above.to_vec();
    let mut pending = vec![(above.len(), None, top)];
    while let Some((depth, occurrence, entry)) = pending.pop() {
        path.truncate(depth);
        path.extend(occurrence);
        let shown = &products.definitions[entry];
        visit(&path, shown.bodies.or_as_held())?;
        for inside in shown.occurrences.iter().rev() {
            if let Shows::Definition(entry) = inside.state.or_as_held().shows {
                pending.push((path.len(), Some(&inside.stored.id), entry));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
