// SPDX-License-Identifier: Apache-2.0
//! The BREP blob that holds a history, a body or a face.
//!
//! The id of a history carries the escaped path of its blob. The id of an
//! entity carries the plain name of its blob, or no name where the design has
//! one model blob, the primary one.

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, FaceId};

use crate::brep::brep_identity_namespace;
use crate::history_records::states::history_state_pair;
use crate::history_records::{AsmDeltaState, AsmHistory};
use crate::ids::{document_prefix, encoded_identity_key_component_matches, SCHEME_PREFIX};
use crate::records::feature::scope_layout::sole;

/// The blob name behind `BREP.` in the id of a history or of its state.
pub(crate) fn historical_brep_source(state_id: &str) -> Option<&str> {
    state_id
        .rsplit_once("/BREP.")
        .or_else(|| state_id.rsplit_once("BREP."))?
        .1
        .split_once(":asm-")
        .map(|(source, _)| source)
}

/// The blob name behind `BREP.` in the id of a B-rep entity that carries one.
pub(crate) fn entity_brep_source(id: &str) -> Option<&str> {
    id.strip_prefix(SCHEME_PREFIX)?
        .strip_prefix(document_prefix(id))?
        .strip_prefix("brep/")?
        .split_once('/')
        .map(|(source, _)| source)
}

/// Whether the history `id` is that of the blob `blob`, a file name.
pub(crate) fn is_history_of_blob(id: &str, blob: &str) -> bool {
    historical_brep_source(id)
        .zip(brep_identity_namespace(blob))
        .is_some_and(|(source, name)| encoded_identity_key_component_matches(source, name))
}

/// Whether the id of an entity carries `source`, the blob name of a history
/// or of a body binding.
pub(super) fn entity_in_brep_source(id: &str, source: &str) -> bool {
    entity_brep_source(id)
        .is_some_and(|name| name == source || encoded_identity_key_component_matches(source, name))
}

/// The identity of `face` in the blob `source`.
pub(super) fn face_in_brep_source(face: &FaceId, source: &str) -> Result<FaceId, CodecError> {
    let id = face.as_str();
    let id = match id.strip_prefix("f3d:brep:") {
        Some(entity) => format!("{SCHEME_PREFIX}brep/{source}/brep:{entity}"),
        None => id.to_owned(),
    };
    FaceId::mint(id).map_err(CodecError::malformed)
}

/// Whether a face of the current model can lie in the blob `source`: a face
/// whose id carries no blob can lie in each.
pub(crate) fn active_brep_face_matches_source(face: &FaceId, source: &str) -> bool {
    face.as_str().starts_with("f3d:brep:entity#") || entity_in_brep_source(face.as_str(), source)
}

/// The only history of `histories` whose blob name `holds` accepts.
pub(super) fn sole_history<'a>(
    histories: impl IntoIterator<Item = &'a AsmHistory>,
    holds: impl Fn(&str) -> bool,
) -> Option<&'a AsmHistory> {
    sole(
        histories
            .into_iter()
            .filter(|history| historical_brep_source(&history.id).is_some_and(&holds)),
    )
}

/// The position of the only history from the blob that holds each of `bodies`.
pub(super) fn output_history<'b>(
    bodies: impl IntoIterator<Item = &'b BodyId>,
    histories: &[AsmHistory],
    primary_brep: Option<&'b str>,
) -> Option<usize> {
    let name = output_source(bodies, primary_brep)?;
    sole(
        histories
            .iter()
            .enumerate()
            .filter(|(_, history)| is_history_of(history, name))
            .map(|(position, _)| position),
    )
}

/// The state pair of the only history from the blob that holds each of
/// `bodies`, the bodies that a feature's records state as its results.
/// Components of one design share state numbers, and each component's bodies
/// live in their own blob.
pub(super) fn output_state_pair<'a>(
    bodies: &[BodyId],
    (state_id, previous_state_id): (i64, i64),
    histories: &'a [AsmHistory],
    primary_brep: Option<&str>,
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    let name = output_source(bodies, primary_brep)?;
    sole(
        histories
            .iter()
            .filter(|history| is_history_of(history, name))
            .filter_map(|history| history_state_pair(history, state_id, previous_state_id, false)),
    )
}

fn is_history_of(history: &AsmHistory, name: &str) -> bool {
    historical_brep_source(&history.id)
        .is_some_and(|source| encoded_identity_key_component_matches(source, name))
}

/// The blob name that holds each of `bodies`. A body whose id carries none
/// lies in the primary blob.
fn output_source<'b>(
    bodies: impl IntoIterator<Item = &'b BodyId>,
    primary_brep: Option<&'b str>,
) -> Option<&'b str> {
    let mut names = bodies.into_iter().map(|body| {
        if body.as_str().starts_with("f3d:brep:") {
            brep_identity_namespace(primary_brep?)
        } else {
            entity_brep_source(body.as_str())
        }
    });
    let first = names.next()??;
    names.all(|name| name == Some(first)).then_some(first)
}

#[cfg(test)]
mod tests;
