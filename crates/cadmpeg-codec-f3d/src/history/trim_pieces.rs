// SPDX-License-Identifier: Apache-2.0
//! The faces that `SurfaceTrim` operations divide, and the numbers of their
//! pieces.

use crate::history_records::states::{
    bound_history_state_pair, effective_scope_previous_history_state_id, unique_history_state_pair,
};
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use crate::ids::native_stream;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::surface_ops::{
    DesignSurfaceTrimOperation, DesignSurfaceTrimPartition, DesignSurfaceTrimPiece,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use std::collections::{BTreeSet, HashMap};

/// State the partition of the face that each removed piece names.
pub(crate) fn bind(
    operations: &mut [DesignSurfaceTrimOperation],
    scopes: &[DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for operation in operations {
        let partitions = {
            let mut owners = scopes.iter().filter(|scope| {
                scope.kind() == DesignFeatureKind::SurfaceTrim
                    && scope.record_index == operation.scope_record_index
                    && native_stream(&scope.id) == native_stream(&operation.id)
            });
            let Some(scope) = owners.next().filter(|_| owners.next().is_none()) else {
                continue;
            };
            let states = scope
                .history_state_id()
                .zip(effective_scope_previous_history_state_id(scope, histories))
                .and_then(|(state, previous)| {
                    if scope_histories.contains_key(&scope.id) {
                        bound_history_state_pair(
                            &scope.id,
                            state,
                            previous,
                            scope_histories,
                            histories,
                        )
                    } else {
                        unique_history_state_pair(histories, state, previous)
                    }
                })
                .and_then(|(history, state, previous)| {
                    Some((history.topology(previous)?, history.topology(state)?))
                });
            let Some((before, after)) = states else {
                continue;
            };
            operation
                .removed_pieces
                .iter()
                .map(|piece| partition(piece, &operation.removed_pieces, &before, &after))
                .collect::<Vec<_>>()
        };
        for (piece, partition) in operation.removed_pieces.iter_mut().zip(partitions) {
            piece.partition = partition;
        }
    }
}

/// The faces of `topology` that carry the name of the face that `piece`
/// divides, each with the token integer of the name. A negative Design
/// reference marks a face that the feature changed and names none.
fn named_faces(
    piece: &DesignSurfaceTrimPiece,
    topology: &AsmHistoricalTopology,
) -> BTreeSet<(i64, u32)> {
    topology
        .persistent_subentity_tags
        .iter()
        .filter(|tag| {
            tag.entity_kind == AsmHistoricalEntityKind::Face
                && tag.token == piece.token
                && tag
                    .design_references
                    .iter()
                    .any(|reference| *reference >= 0 && piece.design_references.contains(reference))
                && topology.faces.contains(&tag.entity_ref)
        })
        .map(|tag| (tag.entity_ref, tag.token_integer))
        .collect()
}

/// The partition of the face that `piece` names. One face of the state before
/// the trim carries the name; its token integer is the number that an earlier
/// division gave it. The numbers of the removed pieces and of the faces that
/// the trim leaves are the numbers from one to the piece count, each once.
fn partition(
    piece: &DesignSurfaceTrimPiece,
    removed: &[DesignSurfaceTrimPiece],
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
) -> Option<DesignSurfaceTrimPartition> {
    let mut divided = named_faces(piece, before).into_iter();
    let (face_slot, _) = divided.next().filter(|_| divided.next().is_none())?;
    let same_face = |other: &&DesignSurfaceTrimPiece| {
        other.token == piece.token && other.design_references == piece.design_references
    };
    let mut numbers = removed
        .iter()
        .filter(same_face)
        .map(|other| other.number.get())
        .chain(
            named_faces(piece, after)
                .into_iter()
                .map(|(_, number)| number),
        )
        .collect::<Vec<_>>();
    numbers.sort_unstable();
    let piece_count = u32::try_from(numbers.len()).ok()?;
    (1..=piece_count)
        .eq(numbers)
        .then_some(DesignSurfaceTrimPartition {
            face_slot,
            piece_count,
        })
}

#[cfg(test)]
mod tests;
