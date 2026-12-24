// SPDX-License-Identifier: Apache-2.0
//! Sketch-text profiles of `Extrude` scopes.

use crate::design::extrusions::Extrusion;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketches::SketchEntity;
use crate::ids::native_stream;
use crate::records::sketch_geometry::SketchText;
use cadmpeg_ir::report::loss::LossNote;

/// One sketch-profile operand whose `N+3` record is a text selection.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SketchTextPick {
    /// Record index of the Sketch entity named by the operand.
    pub(crate) sketch_entity: u64,
    /// Record index named by the text selection.
    pub(crate) text_record: u32,
}

/// An Extrude whose every sketch-profile operand carries a text selection.
#[derive(Debug)]
pub(crate) struct SketchTextExtrudeCandidate {
    /// Parameter scope that owns the operands.
    pub(crate) scope_id: String,
    /// The picks, in operand order.
    pub(crate) picks: Vec<SketchTextPick>,
}

/// Give each Extrude whose picks name Sketch texts of the operand's Sketch a
/// profile of those text entities.
///
/// A candidate whose picks do not all name such a text keeps its profile. When
/// it has several operands, it gets the unresolved group-composition loss.
pub(crate) fn bind_sketch_text_extrude_profiles(
    extrusions: &mut [Extrusion<'_>],
    candidates: &[SketchTextExtrudeCandidate],
    texts: &[SketchText],
    sketch_entities: &[SketchEntity],
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for candidate in candidates {
        let stream = native_stream(&candidate.scope_id);
        let Some(picked) = candidate
            .picks
            .iter()
            .map(|pick| {
                unique(texts.iter().filter(|text| {
                    native_stream(&text.id) == stream
                        && text.record_index == pick.text_record
                        && u64::from(text.owner_reference) == pick.sketch_entity
                }))
            })
            .collect::<Option<Vec<_>>>()
        else {
            if candidate.picks.len() > 1 {
                let owner = extrusions
                    .iter()
                    .find(|extrusion| extrusion.scope.id == candidate.scope_id)
                    .map_or(candidate.scope_id.as_str(), |extrusion| {
                        extrusion.feature.as_str()
                    });
                losses.push(
                    crate::design::decode::operands::sketch_profiles::unresolved_profile_group_loss(
                        owner,
                        candidate.picks.len(),
                    ),
                );
            }
            continue;
        };
        let text_profile = picked
            .iter()
            .map(|text| {
                unique(
                    sketch_entities
                        .iter()
                        .filter(|entity| entity.native_ref.as_deref() == Some(text.id.as_str())),
                )
            })
            .collect::<Option<Vec<_>>>()
            .and_then(|entities| {
                let sketch = &entities.first()?.sketch;
                if entities.iter().any(|entity| &entity.sketch != sketch) {
                    return None;
                }
                PlanarProfileRef::sketch_entities(
                    sketch.clone(),
                    entities.iter().map(|entity| entity.id().clone()).collect(),
                )
                .ok()
            });
        let mut bound = false;
        for extrusion in extrusions
            .iter_mut()
            .filter(|extrusion| extrusion.scope.id == candidate.scope_id)
        {
            bound = text_profile.is_some();
            extrusion.profile = ProfileRef::Planar(
                text_profile
                    .clone()
                    .unwrap_or_else(|| PlanarProfileRef::Native(candidate.scope_id.clone())),
            );
        }
        if !bound {
            losses.push(
                crate::loss::F3dLossCode::FeatureExtrudeSketchTextSkipped.note(format!(
                    "{} sketch-text extrude profile(s) were skipped.",
                    candidate.picks.len(),
                )),
            );
        }
    }
    losses
}

fn unique<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests;
