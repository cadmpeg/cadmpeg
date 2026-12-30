// SPDX-License-Identifier: Apache-2.0
//! The native picks of a design whose selection lost its reference.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, PickContext, PickResolution, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::design::walk::{Visit, VisitMut, Walk, WalkMut};
use cadmpeg_ir::report::loss::LossNote;

use super::exactness::{self, Mark};
use crate::design::decode::operands::lost_references::{uses_cache, LostReferences};
use crate::loss::F3dLossCode;

/// Withdraw the face of each pick whose selection uses cached geometry, and
/// charge each pick that stays native and whose selection is in `lost`. The
/// picks of the features in `history_faces` name ASM faces and no records.
pub(crate) fn settle(
    ctx: &DecodeContext<'_>,
    lost: &LostReferences,
    history_faces: &BTreeSet<FeatureId>,
    features: &mut [Feature],
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if lost.is_empty() {
        return Ok(());
    }
    let mut notes = Vec::new();
    for feature in features {
        if history_faces.contains(&feature.id) {
            continue;
        }
        let Some(selections) = feature
            .native_ref
            .as_ref()
            .and_then(|native| native_stream(native.as_str()))
            .and_then(|stream| lost.of_stream(stream))
        else {
            continue;
        };
        let cached = selections
            .iter()
            .filter(|(_, markers)| markers.iter().any(|marker| uses_cache(marker)))
            .map(|(record, _)| *record)
            .collect::<BTreeSet<_>>();
        if !cached.is_empty() {
            let mut faces = CachedFaces {
                records: &cached,
                withdrawn: false,
            };
            feature.definition.walk_mut(ctx, &mut faces)?;
            if faces.withdrawn {
                exactness::drop_absent_pick_marks(feature, marks)?;
            }
        }
        let mut picks = RecordPicks::default();
        feature.definition.walk(ctx, &mut picks)?;
        for record in picks.native.difference(&picks.found) {
            let Some(markers) = selections.get(record) else {
                continue;
            };
            if states_lost_member(losses, &feature.id, *record) {
                continue;
            }
            let markers = markers
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            notes.push(
                F3dLossCode::FeatureSelectionReferenceLost
                    .note(format!(
                        "feature {}: the status record of its pick {record} names {markers}: the design lost the reference of this selection, and the pick stays native.",
                        feature.id
                    ))
                    .about(&feature.id),
            );
        }
    }
    losses.extend(notes);
    Ok(())
}

fn states_lost_member(losses: &[LossNote], feature: &FeatureId, record: u32) -> bool {
    let start = format!("Feature {feature} profile member record {record}:");
    losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureProfileMemberReferenceLost.kind()
            && loss.message.starts_with(&start)
    })
}

/// The selection records that the picks of a feature name.
#[derive(Default)]
struct RecordPicks {
    /// The records of picks that stay native.
    native: BTreeSet<u32>,
    /// The records of picks that name an entity.
    found: BTreeSet<u32>,
}

impl RecordPicks {
    fn take(&mut self, pick: &Picked) {
        let Some(record) = selection_record(pick) else {
            return;
        };
        if stays_native(pick) {
            self.native.insert(record);
        } else {
            self.found.insert(record);
        }
    }
}

fn selection_record(pick: &Picked) -> Option<u32> {
    // A pick in a definition names a record of that definition's document.
    if matches!(pick.context, Some(PickContext::Definition(_))) {
        return None;
    }
    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
        return None;
    };
    let &[value] = values.as_slice() else {
        return None;
    };
    u32::try_from(value).ok()
}

/// Takes the face from each pick of the selection records `records`.
struct CachedFaces<'a> {
    records: &'a BTreeSet<u32>,
    withdrawn: bool,
}

impl CachedFaces<'_> {
    fn names_face(&self, pick: &Picked) -> bool {
        matches!(pick.target, PickTarget::Native { .. })
            && selection_record(pick).is_some_and(|record| self.records.contains(&record))
            && pick.resolved.as_ref().is_some_and(|entities| {
                !entities.is_empty()
                    && entities
                        .iter()
                        .all(|entity| matches!(entity, EntityRef::Face(_)))
            })
    }
}

impl VisitMut for CachedFaces<'_> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        let Picks::Named(members) = &mut selection.picks else {
            return Ok(());
        };
        if !members.as_slice().iter().any(|pick| self.names_face(pick)) {
            return Ok(());
        }
        let mut picks = std::mem::take(members).into_vec();
        for pick in &mut picks {
            if self.names_face(pick) {
                pick.resolved = None;
                pick.witness = None;
                self.withdrawn = true;
            }
        }
        *members = Members::new(picks).map_err(CodecError::malformed)?;
        Ok(())
    }
}

fn stays_native(pick: &Picked) -> bool {
    matches!(pick.target, PickTarget::Native { .. })
        && pick.resolved.as_ref().is_none_or(Vec::is_empty)
        && pick.resolution != Some(PickResolution::Alias)
}

impl<'a> Visit<'a> for RecordPicks {
    fn selection<O: MemberOrder>(&mut self, selection: &'a Selection<O>) -> Result<(), CodecError> {
        match &selection.picks {
            Picks::Unread => {}
            Picks::Named(members) => {
                for pick in members.as_slice() {
                    self.take(pick);
                }
            }
            Picks::Rule {
                terms,
                excluded,
                resolved,
            } => {
                let cached = resolved.as_ref().map_or(&[][..], Members::as_slice);
                // The entities of a rule stand for all of its seeds.
                if cached.is_empty() || cached.iter().any(stays_native) {
                    for term in terms.iter().chain(excluded) {
                        for pick in term.seeds.as_slice() {
                            self.take(pick);
                        }
                    }
                }
                for pick in cached {
                    self.take(pick);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
