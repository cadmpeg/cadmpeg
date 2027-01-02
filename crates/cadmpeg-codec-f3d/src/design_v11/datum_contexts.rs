// SPDX-License-Identifier: Apache-2.0
//! The contexts of the datums and of the body tools of a `Split` that a feature
//! picks in another component (cadir-v11.md §5.8).

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::selection::{MemberOrder, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::design::walk::{VisitMut, WalkMut};

use super::body::Source;
use super::extrude::profile_place::{picked_record, state_split};
use super::read::{is_placed, OperandReach};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;

/// State the component of each datum that `operation` picks in another
/// component than its own, and of the bodies and the Sketch curves that split a
/// body or faces. Returns the operand groups whose places need no further charge:
/// their members are all such datums or bodies and stand as at the pick, or they
/// are such curves.
pub(super) fn state(
    ctx: &DecodeContext<'_>,
    operation: &mut FeatureOperation,
    source: &mut Source<'_>,
) -> Result<BTreeSet<u32>, CodecError> {
    let curves = match operation {
        FeatureOperation::Split(split) => state_split(split, source),
        _ => None,
    };
    let mut contexts = Contexts {
        source,
        splits: matches!(operation, FeatureOperation::Split(_)),
        unplaced: BTreeSet::new(),
        unplaced_tools: BTreeSet::new(),
        standing: BTreeSet::new(),
    };
    operation.walk_mut(ctx, &mut contexts)?;
    let Contexts {
        unplaced,
        unplaced_tools,
        standing,
        ..
    } = contexts;
    if !unplaced.is_empty() {
        let datums = unplaced
            .iter()
            .map(FeatureId::as_str)
            .collect::<NamedRecords>();
        source.assume(
            F3dLossCode::FeatureOccurrencePathUnresolved,
            format_args!("it picks {datums} in another component, and no single occurrence path places that component and the component of the feature; the picks state no place of these datums"),
        );
    }
    if !unplaced_tools.is_empty() {
        source.assume(
            F3dLossCode::FeatureOccurrencePathUnresolved,
            format_args!("its body tools {unplaced_tools:?} lie in another component, and no single occurrence path places that component and the component of the feature; the picks state no place of these bodies"),
        );
    }
    let groups = source.read.groups(source.scope).iter();
    Ok(groups
        .filter(|group| {
            let members = group.members();
            !members.is_empty()
                && members
                    .iter()
                    .all(|member| standing.contains(&member.value))
        })
        .map(|group| group.record_index)
        .chain(curves)
        .collect())
}

struct Contexts<'s, 'a> {
    source: &'s Source<'a>,
    /// Whether the operation is a `Split`.
    splits: bool,
    /// The picked datums whose place is not stated.
    unplaced: BTreeSet<FeatureId>,
    /// The records of the body tools whose place is not stated.
    unplaced_tools: BTreeSet<u32>,
    /// The records of the picks whose component stands as at the pick.
    standing: BTreeSet<u32>,
}

fn lacks_context(pick: &Picked) -> bool {
    pick.context.is_none()
        && matches!(
            pick.target,
            PickTarget::Datum { .. } | PickTarget::Native { within: None }
        )
}

impl Contexts<'_, '_> {
    fn placed(&mut self, mut pick: Picked) -> Picked {
        if pick.context.is_some() {
            return pick;
        }
        let record = picked_record(&pick);
        let Source {
            read,
            scope,
            component,
            ..
        } = self.source;
        let reach = match &pick.target {
            PickTarget::Datum { feature, .. } => {
                read.datum_reach(scope, *component, (feature, record))
            }
            PickTarget::Native { within: None } if self.splits => {
                record.and_then(|record| read.split_tool_reach(scope, *component, record))
            }
            _ => None,
        };
        let Some(OperandReach { context, stands }) = reach else {
            return pick;
        };
        if !is_placed(context.as_ref()) {
            match &pick.target {
                PickTarget::Datum { feature, .. } => {
                    self.unplaced.insert(feature.clone());
                }
                _ => self.unplaced_tools.extend(record),
            }
        } else if stands {
            self.standing.extend(record);
        }
        pick.context = context;
        pick
    }
}

impl VisitMut for Contexts<'_, '_> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        let Picks::Named(members) = &mut selection.picks else {
            return Ok(());
        };
        if !members.as_slice().iter().any(lacks_context) {
            return Ok(());
        }
        let picks = members.as_slice().iter().cloned();
        let picks = picks.map(|pick| self.placed(pick)).collect();
        if let Ok(placed) = Members::new(picks) {
            *members = placed;
        }
        Ok(())
    }
}
