// SPDX-License-Identifier: Apache-2.0
//! The faces that `SurfaceTrim` operations divide, and the numbers of their
//! pieces.

use crate::history_records::states::{histories_of_scope, scope_state_pair};
use crate::history_records::{
    AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology, AsmHistory,
};
use crate::ids::native_stream;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::surface_ops::{
    DesignSurfaceTrimOperation, DesignSurfaceTrimPartition, DesignSurfaceTrimPiece,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use std::collections::{BTreeSet, HashMap};

pub(super) struct TrimPieceJob {
    operation_index: usize,
    pub(super) state_index: usize,
    removed_pieces: Vec<DesignSurfaceTrimPiece>,
}

pub(super) struct TrimPieceOutcome {
    operation_index: usize,
    partitions: Vec<Option<DesignSurfaceTrimPartition>>,
}

pub(super) fn prepare_trim_pieces(
    operations: &[DesignSurfaceTrimOperation],
    scopes: &[DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> Vec<(usize, usize, TrimPieceJob)> {
    let mut jobs = Vec::new();
    for (operation_index, operation) in operations.iter().enumerate() {
        let mut owners = scopes.iter().filter(|scope| {
            scope.kind() == DesignFeatureKind::SurfaceTrim
                && scope.record_index == operation.scope_record_index
                && native_stream(&scope.id) == native_stream(&operation.id)
        });
        let Some(scope) = owners.next().filter(|_| owners.next().is_none()) else {
            continue;
        };
        let held = histories_of_scope(&scope.id, scope_histories, histories);
        let Some((history, state, previous)) = scope_state_pair(scope, held) else {
            continue;
        };
        let Some((history_index, previous_index)) =
            super::binding_histories::history_state_indexes(histories, history, previous)
        else {
            continue;
        };
        let Some(state_index) = history
            .states()
            .iter()
            .position(|candidate| std::ptr::eq(candidate, state))
        else {
            continue;
        };
        jobs.push((
            history_index,
            previous_index,
            TrimPieceJob {
                operation_index,
                state_index,
                removed_pieces: operation.removed_pieces.clone(),
            },
        ));
    }
    jobs
}

pub(super) fn visit_trim_piece_job(
    history: &AsmHistory,
    before: &AsmHistoricalTopology,
    after_opt: Option<&AsmHistoricalTopology>,
    job: &TrimPieceJob,
) -> Option<TrimPieceOutcome> {
    let owned;
    let after = match after_opt {
        Some(topo) => topo,
        None => {
            owned = history.topology(history.states().get(job.state_index)?)?;
            &owned
        }
    };
    let partitions = job
        .removed_pieces
        .iter()
        .map(|piece| partition(piece, &job.removed_pieces, before, after))
        .collect::<Vec<_>>();
    Some(TrimPieceOutcome {
        operation_index: job.operation_index,
        partitions,
    })
}

pub(super) fn finish_trim_pieces(
    outcomes: impl IntoIterator<Item = TrimPieceOutcome>,
    operations: &mut [DesignSurfaceTrimOperation],
) {
    for outcome in outcomes {
        if let Some(operation) = operations.get_mut(outcome.operation_index) {
            for (piece, partition) in operation.removed_pieces.iter_mut().zip(outcome.partitions) {
                piece.partition = partition;
            }
        }
    }
}

/// Whether `name` is a name of the face that `piece` divides or of one of its
/// pieces. A negative Design reference marks a face that the feature changed
/// and names none.
fn names_piece(piece: &DesignSurfaceTrimPiece, name: &AsmHistoricalPersistentSubentityTag) -> bool {
    name.token.as_ref() == piece.token
        && name
            .design_references
            .iter()
            .any(|reference| *reference >= 0 && piece.design_references.contains(reference))
}

/// The faces of `topology` that carry a name of `piece`.
fn named_faces(piece: &DesignSurfaceTrimPiece, topology: &AsmHistoricalTopology) -> BTreeSet<i64> {
    topology
        .persistent_subentity_tags
        .iter()
        .filter(|tag| {
            tag.entity_kind == AsmHistoricalEntityKind::Face
                && names_piece(piece, tag)
                && topology.faces.contains(&tag.entity_ref)
        })
        .map(|tag| tag.entity_ref)
        .collect()
}

/// The names of `face` in stored order.
fn face_names(
    topology: &AsmHistoricalTopology,
    face: i64,
) -> Vec<&AsmHistoricalPersistentSubentityTag> {
    let mut names = topology
        .persistent_subentity_tags
        .iter()
        .filter(|tag| {
            tag.entity_kind == AsmHistoricalEntityKind::Face
                && tag.entity_ref == face
                && tag
                    .design_references
                    .iter()
                    .any(|reference| *reference >= 0)
        })
        .collect::<Vec<_>>();
    names.sort_by_key(|name| name.ordinal);
    names
}

/// The numbers of the pieces that make up `face`, which the trim leaves. When
/// the divided face has the names `further` after its first name, each piece
/// keeps them, and only the first name of the piece has its number.
fn left_numbers(
    piece: &DesignSurfaceTrimPiece,
    further: &[&AsmHistoricalPersistentSubentityTag],
    after: &AsmHistoricalTopology,
    face: i64,
) -> Option<Vec<u32>> {
    let names = face_names(after, face);
    if further.is_empty() {
        return Some(
            names
                .into_iter()
                .filter(|name| names_piece(piece, name))
                .map(|name| name.token_integer)
                .collect(),
        );
    }
    let (first, kept) = names.split_first()?;
    let is_kept = |(name, stored): (
        &&AsmHistoricalPersistentSubentityTag,
        &&AsmHistoricalPersistentSubentityTag,
    )| {
        name.token == stored.token
            && name.token_integer == stored.token_integer
            && name.discriminator == stored.discriminator
            && name.design_references == stored.design_references
    };
    (names_piece(piece, first)
        && kept.len() == further.len()
        && kept.iter().zip(further).all(is_kept))
    .then(|| vec![first.token_integer])
}

/// The partition of the face that `piece` names. One face of the state before
/// the trim carries the name; its token integer is the number that an earlier
/// division gave it. The numbers of the removed pieces and of the pieces that
/// the trim leaves are the numbers from one to the piece count, each once.
fn partition(
    piece: &DesignSurfaceTrimPiece,
    removed: &[DesignSurfaceTrimPiece],
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
) -> Option<DesignSurfaceTrimPartition> {
    let mut divided = named_faces(piece, before).into_iter();
    let face_slot = divided.next().filter(|_| divided.next().is_none())?;
    let names = face_names(before, face_slot);
    let (first, further) = names.split_first()?;
    if !names_piece(piece, first) {
        return None;
    }
    let mut numbers = removed
        .iter()
        .filter(|other| {
            other.token == piece.token && other.design_references == piece.design_references
        })
        .map(|other| other.number.get())
        .collect::<Vec<_>>();
    for face in named_faces(piece, after) {
        numbers.extend(left_numbers(piece, further, after, face)?);
    }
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
