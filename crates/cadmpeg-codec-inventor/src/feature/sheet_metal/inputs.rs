// SPDX-License-Identifier: Apache-2.0
//! Historical attachment edges selected through exact stored revisions.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::{decode::DecodeContext, CodecError};

use super::operands;
use crate::feature::node::Node;
use crate::feature::operation::{
    operands::{EdgeRead, InputEdge},
    Operation, Operations,
};
use crate::feature::FeatureInventory;

pub(in crate::feature) fn project(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    operations: &mut Operations,
    inventory: &FeatureInventory,
) -> Result<(), CodecError> {
    let sources = crate::record_identity::records_by_id(&inventory.features);
    let properties = crate::record_identity::record_index(&inventory.properties);
    let mut bends_by_plate =
        std::collections::HashMap::<cadmpeg_ir::design::ids::FeatureId, Vec<String>>::new();
    for node in nodes {
        if let Some(Operation::Bend(bend)) = node.operation(operations) {
            bends_by_plate
                .entry(bend.plate.clone())
                .or_default()
                .push(node.record.clone());
        }
    }
    let mut updates = Vec::new();
    for plate in nodes {
        let Some(Operation::AttachedPlate { attachment, .. }) = plate.operation(operations) else {
            continue;
        };
        let (native, historical) = match attachment {
            EdgeRead::Generated { native, .. } => (native.clone(), false),
            EdgeRead::Historical { native, .. } => (native.clone(), true),
            EdgeRead::Native(_) => {
                return Err(CodecError::malformed(
                    "Inventor attached plate lost its proven input edges",
                ))
            }
        };
        let source = sources
            .get(&plate.record)
            .and_then(Option::as_ref)
            .ok_or_else(|| CodecError::malformed("Inventor attached plate has no source"))?;
        let token = source.identity.segment_token.as_str();
        let selected = operands::selection_sources(source, |reference| {
            properties
                .get(&(token, reference.record_ordinal()?))?
                .as_ref()
                .copied()
        })
        .ok_or_else(|| CodecError::malformed("Inventor attached plate lost its input selection"))?;
        let mut edges = Vec::new();
        for selector in selected {
            let key = (token.to_owned(), selector);
            let geometry = || inventory.edge_inputs.geometry.get(&key);
            let sample = if historical {
                inventory
                    .edge_inputs
                    .historical
                    .get(&key)
                    .map(|edge| &edge.geometry)
                    .or_else(geometry)
            } else {
                geometry()
            }
            .ok_or_else(|| {
                CodecError::malformed("Inventor attachment has no stored edge geometry")
            })?;
            edges.push(InputEdge {
                selector,
                sample: sample.clone(),
            });
        }
        updates.push((plate.id.clone(), plate.record.clone(), native, edges));
    }
    for (plate_id, plate_record, native, edges) in updates {
        let bend_records = bends_by_plate.remove(&plate_id).unwrap_or_default();
        for record in std::iter::once(plate_record).chain(bend_records) {
            let Some(operation) = operations.get_mut(&record) else {
                continue;
            };
            for attachment in operation.edges_mut() {
                *attachment = EdgeRead::Historical {
                    edges: edges.clone(),
                    native: native.clone(),
                };
            }
            let charge = 1_u64
                .checked_add(cadmpeg_core::decode::u64_from_index(edges.len()))
                .ok_or_else(|| {
                    CodecError::malformed("Inventor historical attachment charge overflow")
                })?;
            ctx.charge_entities(charge, "project Inventor historical attachment edges")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
