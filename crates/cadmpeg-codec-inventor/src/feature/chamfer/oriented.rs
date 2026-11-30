// SPDX-License-Identifier: Apache-2.0
//! Unequal two-distance chamfers whose edge and support face join stored
//! revisions of one input body state.

use cadmpeg_core::{
    decode::{unique_index, DecodeContext},
    CodecError,
};
use cadmpeg_ir::scalar::{Length, PositiveLength};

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

/// Largest generator array of a support-face selector that the join admits.
const SUPPORT_GENERATOR_LIMIT: usize = 2;

/// The joined operands of one chamfer.
struct Joined {
    edge: InputEdge,
    face: InputFace,
    native: String,
    distances: [PositiveLength; 2],
}

/// Joins the one edge and the one support face of the chamfer. The face
/// revision that carries the first distance is the only matched owner of the
/// support selector that uses the edge revision. A selector with a repeated
/// matching attribute or an unshared generated-name family stays native,
/// because no note states those readings for a chamfer.
fn join<'a>(
    inventory: &FeatureInventory,
    source: &PmDcFeature,
    property: &impl Fn(&str, PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(&PmDcFeature, usize) -> Option<Length>,
) -> Option<Joined> {
    let token = source.identity.segment_token.as_str();
    let by_reference = |reference| property(token, reference);
    let operands =
        super::operands(source, by_reference, |slot| length(source, slot), |_| None).ok()?;
    let Operands {
        edges,
        distances: Some(distances),
        support: Some(support),
        ..
    } = operands
    else {
        return None;
    };
    if !super::explicit_selection_controls(source, by_reference) {
        return None;
    }
    let [(edge_item, edge_source)] = historical::selection_sources(edges, by_reference)?[..] else {
        return None;
    };
    let edge = inventory
        .edge_inputs
        .historical
        .get(&(token.to_owned(), edge_source))
        .filter(|edge| edge.item == edge_item && edge.owners == 1)?;
    let [first, second] = edge.faces?;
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
                && !face.repeated_attribute
                && !face.unshared_family
        })?;
    let mut uses_edge = face
        .owners
        .iter()
        .filter(|owner| **owner == first || **owner == second);
    uses_edge.next()?;
    if uses_edge.next().is_some() {
        return None;
    }
    Some(Joined {
        edge: InputEdge {
            id: historical::edge_id(token, edge_source).ok()?,
            selector: edge_source,
            sample: edge.geometry.clone(),
        },
        face: InputFace {
            id: face_selection::face_id(token, face_source).ok()?,
            selector: face_source,
        },
        native: edges.id(),
        distances,
    })
}

/// Replaces the native selection and unresolved dimensions of each unequal
/// two-distance chamfer whose edge and support face join. The support face is the face of the edge that
/// carries the first distance, in slot 2; the other face of the edge carries
/// the second, in slot 3.
pub(crate) fn project<'a>(
    ctx: &DecodeContext<'_>,
    nodes: &[Node],
    operations: &mut Operations,
    inventory: &FeatureInventory,
    property: impl Fn(&str, PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(&PmDcFeature, usize) -> Option<Length>,
) -> Result<(), CodecError> {
    if inventory.edge_inputs.historical.is_empty() || inventory.edge_inputs.faces.is_empty() {
        return Ok(());
    }
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    for node in nodes {
        let (Some(Some(source)), Some(operation)) = (
            sources.get(&node.record).copied(),
            operations.get_mut(&node.record),
        ) else {
            continue;
        };
        // The chamfer with an unread two-distance support side and the oriented
        // selection of its own record.
        let Operation::Chamfer {
            edges: EdgeRead::Native(native),
            size:
                ChamferSize::Unread {
                    values: UnreadChamfer::TwoDistances { .. },
                    ..
                },
            flip: true,
        } = operation
        else {
            continue;
        };
        if *native != source.id() {
            continue;
        }
        let Some(joined) = join(inventory, source, &property, &length) else {
            continue;
        };
        let [first, second] = joined.distances;
        *operation = Operation::Chamfer {
            edges: EdgeRead::Historical {
                state: historical::state_id(source)?,
                edges: vec![joined.edge],
                native: joined.native,
            },
            size: ChamferSize::TwoDistances {
                first,
                second,
                support: joined.face,
            },
            flip: true,
        };
        operation.definition()?;
        ctx.charge_entities(3, "project Inventor oriented chamfer")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
