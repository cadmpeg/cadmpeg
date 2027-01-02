// SPDX-License-Identifier: Apache-2.0
//! The BREP blob that holds a history, a body or a face.
//!
//! The id of a history carries the escaped path of its blob. The id of an
//! entity carries the plain name of its blob, or no name where the design has
//! one model blob, the primary one.

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, FaceId};

use crate::brep::brep_identity_namespace;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_core::text::percent_decodes_to;
use cadmpeg_f3d_native::history_records::states::history_state_pair;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistory};
use cadmpeg_f3d_native::ids::{document_prefix, SCHEME_PREFIX};

pub(crate) fn historical_brep_source(state_id: &str) -> Option<&str> {
    state_id
        .rsplit_once("/BREP.")
        .or_else(|| state_id.rsplit_once("BREP."))?
        .1
        .split_once(":asm-")
        .map(|(source, _)| source)
}

pub(crate) fn entity_brep_source(id: &str) -> Option<&str> {
    id.strip_prefix(SCHEME_PREFIX)?
        .strip_prefix(document_prefix(id))?
        .strip_prefix("brep/")?
        .split_once('/')
        .map(|(source, _)| source)
}

/// The slot in its history that the id of an entity ends with.
pub(crate) fn entity_slot(id: &str) -> Option<i64> {
    id.rsplit_once(":entity#")?.1.parse().ok()
}

pub(crate) fn is_history_of_blob(id: &str, blob: &str) -> bool {
    historical_brep_source(id).is_some_and(|source| is_blob_of_source(blob, source))
}

pub(crate) fn is_blob_of_source(blob: &str, source: &str) -> bool {
    brep_identity_namespace(blob).is_some_and(|name| percent_decodes_to(source, name))
}

pub(crate) fn entity_in_brep_source(id: &str, source: &str) -> bool {
    entity_brep_source(id).is_some_and(|name| name == source || percent_decodes_to(source, name))
}

/// The identity of `face` in the blob with the plain name `name`.
pub(super) fn face_in_brep_source(face: &FaceId, name: &str) -> Result<FaceId, CodecError> {
    let id = face.as_str();
    let id = match id.strip_prefix("f3d:brep:") {
        Some(entity) => format!("{SCHEME_PREFIX}brep/{name}/brep:{entity}"),
        None => id.to_owned(),
    };
    FaceId::mint(id).map_err(CodecError::malformed)
}

#[derive(Clone, Copy)]
pub(super) enum FaceMatch {
    Any,
    All,
}

pub(super) fn entity_in_brep_source_or_primary(
    id: &str,
    source: &str,
    primary_brep: Option<&str>,
) -> bool {
    if id.starts_with("f3d:brep:entity#") {
        primary_brep
            .and_then(brep_identity_namespace)
            .is_some_and(|name| name == source || percent_decodes_to(source, name))
    } else {
        entity_in_brep_source(id, source)
    }
}

pub(super) fn faces_match_source(
    faces: &[&FaceId],
    source: &str,
    mode: FaceMatch,
    primary_brep: Option<&str>,
) -> bool {
    if faces.is_empty() {
        return false;
    }
    match mode {
        FaceMatch::Any => faces
            .iter()
            .any(|face| entity_in_brep_source_or_primary(face.as_str(), source, primary_brep)),
        FaceMatch::All => faces
            .iter()
            .all(|face| entity_in_brep_source_or_primary(face.as_str(), source, primary_brep)),
    }
}

pub(super) fn sole_history_for_faces<'a>(
    histories: impl IntoIterator<Item = &'a AsmHistory>,
    faces: &[&FaceId],
    mode: FaceMatch,
    primary_brep: Option<&str>,
) -> Option<&'a AsmHistory> {
    if faces.is_empty() {
        return None;
    }
    sole_history(histories, |source| {
        faces_match_source(faces, source, mode, primary_brep)
    })
}

pub(crate) fn active_brep_face_matches_source(face: &FaceId, source: &str) -> bool {
    face.as_str().starts_with("f3d:brep:entity#") || entity_in_brep_source(face.as_str(), source)
}

pub(super) fn sole_history<'a>(
    histories: impl IntoIterator<Item = &'a AsmHistory>,
    holds: impl Fn(&str) -> bool,
) -> Option<&'a AsmHistory> {
    exactly_one(
        histories
            .into_iter()
            .filter(|history| historical_brep_source(&history.id).is_some_and(&holds)),
    )
}

pub(super) fn history_of_source<'h>(
    histories: &'h [AsmHistory],
    document: &str,
    source: &str,
) -> Option<&'h AsmHistory> {
    exactly_one(histories.iter().filter(|history| {
        document_prefix(&history.id) == document
            && historical_brep_source(&history.id) == Some(source)
    }))
}

pub(super) fn output_history<'b>(
    bodies: impl IntoIterator<Item = &'b BodyId>,
    histories: &[AsmHistory],
    primary_brep: Option<&'b str>,
) -> Option<usize> {
    let name = output_source(bodies, primary_brep)?;
    exactly_one(
        histories
            .iter()
            .enumerate()
            .filter(|(_, history)| is_history_of(history, name))
            .map(|(position, _)| position),
    )
}

pub(super) fn output_state_pair<'a>(
    bodies: &[BodyId],
    (state_id, previous_state_id): (i64, i64),
    histories: &'a [AsmHistory],
    primary_brep: Option<&str>,
) -> Option<(&'a AsmHistory, &'a AsmDeltaState, &'a AsmDeltaState)> {
    let name = output_source(bodies, primary_brep)?;
    exactly_one(
        histories
            .iter()
            .filter(|history| is_history_of(history, name))
            .filter_map(|history| history_state_pair(history, state_id, previous_state_id, false)),
    )
}

fn is_history_of(history: &AsmHistory, name: &str) -> bool {
    historical_brep_source(&history.id).is_some_and(|source| percent_decodes_to(source, name))
}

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
