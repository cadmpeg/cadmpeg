// SPDX-License-Identifier: Apache-2.0
//! The native picks of a design whose selection lost its reference.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, PickContext, PickResolution, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::design::walk::{Visit, Walk};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::decode::operands::lost_references::LostReferences;
use crate::loss::F3dLossCode;

/// Charge each pick that stays native and whose selection is in `lost`. The
/// picks of the features in `history_faces` name ASM faces and no records.
pub(crate) fn charge(
    ctx: &DecodeContext<'_>,
    lost: &LostReferences,
    history_faces: &BTreeSet<FeatureId>,
    features: &[Feature],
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
                .collect::<crate::loss::named_records::NamedRecords>();
            notes.push(
                F3dLossCode::FeatureSelectionReferenceLost
                    .note(format!(
                        "feature {}: the status record of its pick {record} names {markers}: the design lost the reference of this selection, and the pick stays native.",
                        feature.id
                    ))
                    .with_entity(feature.id.as_str()),
            );
        }
    }
    losses.extend(notes);
    Ok(())
}

fn states_lost_member(losses: &[LossNote], feature: &FeatureId, record: u32) -> bool {
    let record = record.to_string();
    losses.iter().any(|loss| {
        loss.code == F3dLossCode::FeatureProfileMemberReferenceLost.kind()
            && loss.is_about(feature)
            && loss
                .fields()
                .is_some_and(|fields| fields.iter().any(|field| **field == *record))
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
        // A pick in a definition names a record of that definition's document.
        if matches!(pick.context, Some(PickContext::Definition(_))) {
            return;
        }
        let Some(NativeNameValue::Integers(values)) =
            pick.native.as_ref().map(|native| &native.value)
        else {
            return;
        };
        let &[value] = values.as_slice() else {
            return;
        };
        let Ok(record) = u32::try_from(value) else {
            return;
        };
        if stays_native(pick) {
            self.native.insert(record);
        } else {
            self.found.insert(record);
        }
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
