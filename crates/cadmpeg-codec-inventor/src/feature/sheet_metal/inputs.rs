// SPDX-License-Identifier: Apache-2.0
//! Historical attachment edges selected through exact stored revisions.

use cadmpeg_core::{
    decode::{unique_index, DecodeContext},
    CodecError,
};
use cadmpeg_ir::features::evaluation::{FeatureInputTopology, HistoricalEdgeGeometry};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::Feature;
use cadmpeg_ir::ids::{FeatureInputTopologyId, HistoricalEdgeId};

use super::operands;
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
    features: &mut [Feature],
    operations: &mut Operations,
    inventory: &FeatureInventory,
) -> Result<Vec<FeatureInputTopology>, CodecError> {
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
    let mut states = Vec::new();
    for position in 0..features.len() {
        let Some(Operation::AttachedPlate { attachment, .. }) = features[position]
            .native_ref
            .as_deref()
            .and_then(|record| operations.get(record))
        else {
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
        let source = features[position]
            .native_ref
            .as_deref()
            .and_then(|id| sources.get(id))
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
        let mut geometry = Vec::new();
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
            geometry.push(HistoricalEdgeGeometry {
                edge: edge.clone(),
                start: Some(sample.start),
                end: Some(sample.end),
                interior: sample.interior,
                tangent: Some(sample.tangent),
                faces: DistinctMembers::default(),
                carrier: None,
                supports: Vec::new(),
            });
            edges.push(InputEdge {
                id: edge,
                selector: source,
                sample: sample.clone(),
            });
        }
        let plate_id = features[position].id.clone();
        for (target, feature) in features.iter_mut().enumerate() {
            let Some(record) = feature.native_ref.clone() else {
                continue;
            };
            let Some(operation) = operations.get_mut(&record) else {
                continue;
            };
            let attaches = target == position
                || matches!(operation, Operation::Bend(bend) if bend.plate == plate_id);
            if !attaches {
                continue;
            }
            let source = sources
                .get(record.as_str())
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
            operation.copy_to(feature)?;
            ctx.charge_entities(
                1 + cadmpeg_core::decode::u64_from_index(geometry.len()),
                "project Inventor historical attachment edges",
            )?;
            states.push(FeatureInputTopology {
                face_owners: Vec::new(),
                face_geometry: Vec::new(),
                body_writers: Vec::new(),
                id,
                input_of: feature.id.clone(),
                bodies: DistinctMembers::default(),
                faces: DistinctMembers::default(),
                edges: edges
                    .iter()
                    .map(|edge| edge.id.clone())
                    .collect::<Vec<_>>()
                    .try_into()
                    .map_err(CodecError::malformed)?,
                vertices: DistinctMembers::default(),
                edge_geometry: geometry.clone(),
                native_ref: Some(native.clone()),
            });
        }
    }
    Ok(states)
}

#[cfg(test)]
mod tests;
