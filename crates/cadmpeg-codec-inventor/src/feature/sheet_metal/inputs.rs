// SPDX-License-Identifier: Apache-2.0
//! Historical attachment edges selected through exact stored revisions.

use cadmpeg_core::{
    decode::{unique_index, DecodeContext},
    CodecError,
};
use cadmpeg_ir::ids::{FeatureInputTopologyId, HistoricalEdgeId};

use super::operands;
use crate::feature::node::Node;
use crate::feature::operation::{
    operands::{EdgeRead, InputEdge},
    Operation, Operations,
};
use crate::feature::{FeatureInventory, PmDcFeature};

fn state_id(source: &PmDcFeature) -> Result<FeatureInputTopologyId, CodecError> {
    Ok(FeatureInputTopologyId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "feature-input"),
        source.identity.key()?,
    ))
}

pub(in crate::feature) fn project(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    operations: &mut Operations,
    inventory: &FeatureInventory,
) -> Result<(), CodecError> {
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let properties = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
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
        for source in selected {
            let key = (token.to_owned(), source);
            let sample = if historical {
                inventory
                    .edge_inputs
                    .historical
                    .get(&key)
                    .map(|edge| &edge.geometry)
            } else {
                inventory.edge_inputs.geometry.get(&key)
            }
            .ok_or_else(|| {
                CodecError::malformed("Inventor attachment has no stored edge geometry")
            })?;
            let edge = HistoricalEdgeId::mint(format!("inventor:input-edge#{token}-{source}"))
                .map_err(CodecError::malformed)?;
            edges.push(InputEdge {
                id: edge,
                selector: source,
                sample: sample.clone(),
            });
        }
        for node in nodes {
            let Some(operation) = operations.get_mut(&node.record) else {
                continue;
            };
            let attaches = node.id == plate.id
                || matches!(operation, Operation::Bend(bend) if bend.plate == plate.id);
            if !attaches {
                continue;
            }
            let source = sources
                .get(&node.record)
                .and_then(Option::as_ref)
                .ok_or_else(|| {
                    CodecError::malformed("Inventor sheet-metal feature has no source")
                })?;
            let id = state_id(source)?;
            for attachment in operation.edges_mut() {
                *attachment = EdgeRead::Historical {
                    state: id.clone(),
                    edges: edges.clone(),
                    native: native.clone(),
                };
            }
            operation.definition()?;
            ctx.charge_entities(
                1 + cadmpeg_core::decode::u64_from_index(edges.len()),
                "project Inventor historical attachment edges",
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
