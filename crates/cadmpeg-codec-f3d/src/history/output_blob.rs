// SPDX-License-Identifier: Apache-2.0
//! History binding through the BREP blob that holds a feature's outputs.

/// The state pair of the only history from the BREP blob that holds each of
/// `bodies`, the bodies that a feature's records state as its results.
/// Components of one design share state numbers, and each component's bodies
/// live in their own blob.
pub(super) fn output_blob_history_pair<'a>(
    bodies: &[cadmpeg_ir::ids::BodyId],
    state_id: i64,
    previous_state_id: i64,
    histories: &'a [crate::history_records::AsmHistory],
) -> Option<(
    &'a crate::history_records::AsmHistory,
    &'a crate::history_records::AsmDeltaState,
    &'a crate::history_records::AsmDeltaState,
)> {
    let source = brep_source(bodies)?;
    let mut matching = histories
        .iter()
        .filter(|history| {
            super::face_resolution::historical_brep_source(&history.id) == Some(source)
        })
        .filter_map(|history| {
            crate::history_records::states::history_state_pair(
                history,
                state_id,
                previous_state_id,
                false,
            )
        });
    matching.next().filter(|_| matching.next().is_none())
}

/// The BREP blob that holds every one of `bodies`, when there is exactly one.
fn brep_source(bodies: &[cadmpeg_ir::ids::BodyId]) -> Option<&str> {
    let mut sources = bodies.iter().map(|body| {
        body.as_str()
            .strip_prefix("f3d:brep/")
            .and_then(|rest| rest.split_once("/brep:"))
            .map(|(source, _)| source)
    });
    let first = sources.next()??;
    sources.all(|source| source == Some(first)).then_some(first)
}
