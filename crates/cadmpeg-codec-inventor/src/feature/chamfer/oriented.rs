// SPDX-License-Identifier: Apache-2.0
//! Unequal two-distance chamfers whose edge and support face join stored
//! revisions of one input body state.

use cadmpeg_core::{
    decode::{unique_index, DecodeContext},
    CodecError,
};
use cadmpeg_ir::features::edge_treatments::ChamferSpec;
use cadmpeg_ir::features::evaluation::{FeatureInputTopology, HistoricalEdgeGeometry};
use cadmpeg_ir::features::selections::{DistinctMembers, EdgeSelection};
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::scalar::{Length, PositiveLength};

use super::Operands;
use crate::feature::{
    edge_selection::historical,
    face_selection,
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
/// two-distance chamfer whose edge and support face join, and returns the
/// input states that hold them. The support face is the face of the edge that
/// carries the first distance, in slot 2; the other face of the edge carries
/// the second, in slot 3.
pub(crate) fn project<'a>(
    ctx: &DecodeContext<'_>,
    features: &mut [Feature],
    operations: &mut Operations,
    inventory: &FeatureInventory,
    property: impl Fn(&str, PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(&PmDcFeature, usize) -> Option<Length>,
) -> Result<Vec<FeatureInputTopology>, CodecError> {
    if inventory.edge_inputs.historical.is_empty() || inventory.edge_inputs.faces.is_empty() {
        return Ok(Vec::new());
    }
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let mut states = Vec::new();
    for feature in features {
        let Some((source, operation)) = feature
            .native_ref
            .as_deref()
            .and_then(|native| Some(((*sources.get(native)?)?, operations.get_mut(native)?)))
        else {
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
        let state = historical::state_id(source)?;
        let [first, second] = joined.distances;
        *operation = Operation::Chamfer {
            edges: EdgeRead::Historical {
                state: state.clone(),
                edges: vec![joined.edge.clone()],
                native: joined.native,
            },
            size: ChamferSize::TwoDistances {
                first,
                second,
                support: joined.face.clone(),
            },
            flip: true,
        };
        operation.copy_to(feature)?;
        ctx.charge_entities(3, "project Inventor oriented chamfer")?;
        states.push(FeatureInputTopology {
            face_owners: Vec::new(),
            face_geometry: Vec::new(),
            body_writers: Vec::new(),
            id: state,
            input_of: feature.id.clone(),
            bodies: DistinctMembers::default(),
            faces: vec![joined.face.id.clone()]
                .try_into()
                .map_err(CodecError::malformed)?,
            edges: vec![joined.edge.id.clone()]
                .try_into()
                .map_err(CodecError::malformed)?,
            vertices: DistinctMembers::default(),
            edge_geometry: vec![HistoricalEdgeGeometry {
                edge: joined.edge.id,
                start: Some(joined.edge.sample.start),
                end: Some(joined.edge.sample.end),
                interior: joined.edge.sample.interior,
                tangent: Some(joined.edge.sample.tangent),
                faces: vec![joined.face.id]
                    .try_into()
                    .map_err(CodecError::malformed)?,
                carrier: None,
                supports: Vec::new(),
            }],
            native_ref: Some(source.id()),
        });
    }
    Ok(states)
}

/// Whether a joined two-distance chamfer holds its support face in its input
/// state: the state lists that face once, and the sample of the edge names it
/// as the only face. Other chamfers pass.
pub(crate) fn valid(
    feature: &Feature,
    source: &PmDcFeature,
    expected: &Operands<'_>,
    states: &[FeatureInputTopology],
) -> bool {
    let FeatureDefinition::Operation(FeatureOperation::Chamfer { groups, .. }) =
        feature.evaluation.definition()
    else {
        return true;
    };
    let [group] = groups.as_slice() else {
        return true;
    };
    let (EdgeSelection::Historical { state, edges, .. }, ChamferSpec::TwoDistances { .. }) =
        (&group.edges, group.spec)
    else {
        return true;
    };
    if expected
        .distances
        .is_none_or(|[first, second]| first == second)
    {
        return true;
    }
    let token = source.identity.segment_token.as_str();
    let Some(face) = expected
        .support
        .and_then(|selector| face_selection::face_id(token, selector).ok())
    else {
        return false;
    };
    let mut rows = states
        .iter()
        .filter(|row| row.id == *state && row.input_of == feature.id);
    let Some(row) = rows.next() else {
        return false;
    };
    rows.next().is_none()
        && row.faces.as_slice() == [face.clone()]
        && edges.iter().all(|edge| {
            row.edge_geometry
                .iter()
                .filter(|sample| sample.edge == *edge)
                .all(|sample| sample.faces.as_slice() == [face.clone()])
        })
}

#[cfg(test)]
mod tests;
