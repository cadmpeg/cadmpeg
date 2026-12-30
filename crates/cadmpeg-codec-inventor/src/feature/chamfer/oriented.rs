// SPDX-License-Identifier: Apache-2.0
//! Distance-angle and two-distance chamfers whose edges and support face join
//! stored revisions of one input body state.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::scalar::{Angle, InteriorAngle, Length, PositiveLength};

use super::Operands;
use crate::feature::{
    edge_selection::historical,
    face_selection,
    node::Node,
    operation::{
        operands::{ChamferSize, EdgeRead, InputEdge, InputFace, UnreadChamfer},
        Operation, Operations,
    },
    FeatureInventory, PmDcFeature, PmDcFeatureProperty,
};
use crate::pmdc::PmDcReference;

const SUPPORT_GENERATOR_LIMIT: usize = 2;

struct Joined {
    edges: Vec<InputEdge>,
    face: InputFace,
    native: String,
    distances: Option<[PositiveLength; 2]>,
    distance_angle: Option<(PositiveLength, InteriorAngle)>,
}

fn join<'a>(
    inventory: &FeatureInventory,
    source: &PmDcFeature,
    property: &impl Fn(&str, PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(&PmDcFeature, usize) -> Option<Length>,
    angle: &impl Fn(&PmDcFeature, usize) -> Option<Angle>,
) -> Option<Joined> {
    let token = source.identity.segment_token.as_str();
    let by_reference = |reference| property(token, reference);
    let operands = super::operands(
        source,
        by_reference,
        |slot| length(source, slot),
        |slot| angle(source, slot),
    )
    .ok()?;
    let Operands {
        edges,
        distances,
        distance_angle,
        support: Some(support),
        ..
    } = operands
    else {
        return None;
    };
    if distances.is_none() && distance_angle.is_none() {
        return None;
    }
    if !super::explicit_selection_controls(source, by_reference) {
        return None;
    }
    let mut joined = Vec::new();
    for (edge_item, edge_source) in
        historical::sources(edges, by_reference, historical::EmptyItems::Skip)?
    {
        let key = historical::EdgeKey::new(edge_item, edge_source)?;
        let edge = inventory
            .edge_inputs
            .historical
            .get(&(token.to_owned(), key))
            .filter(|edge| edge.owners == 1)?;
        let faces = edge.faces?;
        joined.push((key, edge, faces));
    }
    let collection = by_reference(*source.properties.references().get(1)?)?;
    let [(face_item, face_source)] =
        face_selection::selection_sources(collection, by_reference)?[..]
    else {
        return None;
    };
    if face_source != support {
        return None;
    }
    let face = inventory
        .edge_inputs
        .faces
        .get(&(token.to_owned(), face_source))
        .filter(|face| {
            face.item == face_item
                && face.state != face_selection::NAMING_STATE_MODIFIED
                && face.generators <= SUPPORT_GENERATOR_LIMIT
                && !face.unshared_family
        })?;
    for (_, _, [first, second]) in &joined {
        let mut uses_edge = face
            .owners
            .iter()
            .filter(|owner| **owner == *first || **owner == *second);
        uses_edge.next()?;
        if uses_edge.next().is_some() {
            return None;
        }
    }
    let mut edges_out = Vec::new();
    for (key, edge, _) in &joined {
        edges_out.push(InputEdge {
            selector: *key,
            sample: edge.geometry.clone(),
        });
    }
    Some(Joined {
        edges: edges_out,
        face: InputFace {
            sample: None,
            id: face_selection::face_id(token, face_source).ok()?,
            selector: face_source,
        },
        native: edges.id(),
        distances,
        distance_angle,
    })
}

pub(crate) fn project<'a>(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    operations: &mut Operations,
    inventory: &FeatureInventory,
    property: impl Fn(&str, PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(&PmDcFeature, usize) -> Option<Length>,
    angle: impl Fn(&PmDcFeature, usize) -> Option<Angle>,
) -> Result<(), CodecError> {
    if inventory.edge_inputs.historical.is_empty() || inventory.edge_inputs.faces.is_empty() {
        return Ok(());
    }
    let sources = crate::record_identity::records_by_id(&inventory.features);
    for node in nodes {
        let (Some(Some(source)), Some(operation)) = (
            sources.get(&node.record).copied(),
            operations.get_mut(&node.record),
        ) else {
            continue;
        };
        let Operation::Chamfer {
            edges: EdgeRead::Native(native),
            size: ChamferSize::Unread { values, .. },
            flip: true,
        } = operation
        else {
            continue;
        };
        if *native != source.id() {
            continue;
        }
        let values = *values;
        let Some(joined) = join(inventory, source, &property, &length, &angle) else {
            continue;
        };
        let size = match values {
            UnreadChamfer::TwoDistances { first, second } if joined.distances.is_some() => {
                ChamferSize::TwoDistances {
                    first,
                    second,
                    support: joined.face,
                }
            }
            UnreadChamfer::DistanceAngle { distance, angle } if joined.distance_angle.is_some() => {
                ChamferSize::DistanceAngle {
                    distance,
                    angle,
                    support: joined.face,
                }
            }
            _ => continue,
        };
        let charge = 2_u64
            .checked_add(cadmpeg_core::decode::u64_from_index(joined.edges.len()))
            .ok_or_else(|| {
                CodecError::malformed("Inventor oriented chamfer entity charge overflow")
            })?;
        *operation = Operation::Chamfer {
            edges: EdgeRead::Historical {
                edges: joined.edges,
                native: joined.native,
            },
            size,
            flip: true,
        };
        ctx.charge_entities(charge, "project Inventor oriented chamfer")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
