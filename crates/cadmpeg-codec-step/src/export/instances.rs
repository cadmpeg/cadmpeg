// SPDX-License-Identifier: Apache-2.0
//! The product graph the writer emits: that of
//! [`cadmpeg_ir::queries::instances`] without the absent instances.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::queries::presence::{Absence, Presence};
use cadmpeg_ir::CadIr;

pub(super) use cadmpeg_ir::queries::instances::ProductGraph;

pub(super) fn lower(ir: &CadIr) -> ProductGraph<'_> {
    let (mut graph, origins) = cadmpeg_ir::queries::instances::expand(ir);
    let origins: HashMap<_, _> = graph
        .occurrences
        .iter()
        .zip(&origins)
        .map(|(occurrence, origin)| (occurrence.id.clone(), origin.clone()))
        .collect();
    let presence = Presence::new(ir);
    let origin = |id: &OccurrenceId| origins.get(id).cloned().unwrap_or_else(|| id.clone());
    let absent: HashMap<_, _> = graph
        .occurrences
        .iter()
        .filter_map(|occurrence| {
            let prototype = &occurrence.prototype;
            let absence = presence.absence_of(
                origins.get(&occurrence.id).unwrap_or(&occurrence.id),
                graph.shared_products.get(prototype).unwrap_or(prototype),
                occurrence.suppressed,
            )?;
            Some((occurrence.id.clone(), absence))
        })
        .collect();
    let dropped_without_suppression = (!absent.is_empty()).then(|| graph.dropped_definitions(ir));
    let removed = graph
        .definitions
        .iter()
        .flat_map(|definition| {
            definition.occurrences.iter().filter_map(|id| {
                let absence = *absent.get(id)?;
                Some((definition.id.clone(), id.clone(), absence))
            })
        })
        .collect::<Vec<_>>();
    if !absent.is_empty() {
        for definition in &mut graph.definitions {
            definition
                .to_mut()
                .occurrences
                .retain(|id| !absent.contains_key(id));
        }
        graph
            .occurrences
            .retain(|occurrence| !absent.contains_key(&occurrence.id));
    }
    graph.prune(ir);
    let kept: HashSet<_> = graph
        .definitions
        .iter()
        .map(|definition| &definition.id)
        .collect();
    graph
        .split
        .retain(|(definition, _)| kept.contains(definition));
    for (owner, id, absence) in removed {
        if kept.contains(&owner) {
            match absence {
                Absence::RolledBack => graph.rolled_back.push(origin(&id)),
                Absence::Suppressed | Absence::Inactive => graph.suppressed.push(origin(&id)),
            }
        }
    }
    if let Some(dropped) = dropped_without_suppression {
        graph.suppressed_definitions = graph
            .omitted
            .iter()
            .filter_map(|(id, _)| (!dropped.contains(id)).then_some(id.clone()))
            .collect();
    }
    graph
}
