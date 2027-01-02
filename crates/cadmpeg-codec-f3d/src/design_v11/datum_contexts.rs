// SPDX-License-Identifier: Apache-2.0
//! The contexts of the datums, of the body tools of a `Split`, of the inputs of
//! a datum, of the copied bodies and of the edges along which a pattern runs,
//! that a feature picks in another component (cadir-v11.md §5.8).

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, PickContext, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::design::walk::{VisitMut, WalkMut};

use super::body::Source;
use super::extrude::profile_place::{picked_record, state_split};
use super::read::{is_placed, InputReach, OperandReach};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;

/// State the component of each datum that `operation` picks in another
/// component than its own, of the bodies and the Sketch curves that split a body
/// or faces, of the body entities that a datum or the direction of a pattern
/// takes as its inputs, and of the bodies that an `Extract` copies. Returns the
/// operand groups whose places need no further charge: their members are all such
/// datums or bodies and stand as at the pick, or they are such curves.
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
        bodies: match operation {
            FeatureOperation::Split(_) => Bodies::Tools,
            FeatureOperation::Datum(_)
            | FeatureOperation::Extract(_)
            | FeatureOperation::Pattern(_) => Bodies::Inputs,
            _ => Bodies::Unplaced,
        },
        unplaced: BTreeSet::new(),
        unplaced_tools: BTreeSet::new(),
        unplaced_inputs: BTreeSet::new(),
        moved_inputs: BTreeSet::new(),
        standing: BTreeSet::new(),
    };
    operation.walk_mut(ctx, &mut contexts)?;
    let Contexts {
        unplaced,
        unplaced_tools,
        unplaced_inputs,
        moved_inputs,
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
    if !unplaced_inputs.is_empty() {
        source.assume(
            F3dLossCode::FeatureOccurrencePathUnresolved,
            format_args!("its inputs {unplaced_inputs:?} select in another component, and the design does not place that component by its body context and its locators; the picks state no component"),
        );
    }
    if !moved_inputs.is_empty() {
        source.assume(
            F3dLossCode::FeatureDesignOperandOmitted,
            format_args!("the components of the feature and of its inputs {moved_inputs:?} stood in another relative place at the pick; a pick states the present occurrence, or no component where both had one frame at the pick, and the design omits the earlier place"),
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

/// The native picks of an operation that select bodies of another component.
#[derive(Clone, Copy)]
enum Bodies {
    /// The body tools of a `Split`.
    Tools,
    /// The inputs with locators of their own.
    Inputs,
    /// Another rule places them.
    Unplaced,
}

struct Contexts<'s, 'a> {
    source: &'s Source<'a>,
    bodies: Bodies,
    /// The picked datums whose place is not stated.
    unplaced: BTreeSet<FeatureId>,
    /// The records of the body tools whose place is not stated.
    unplaced_tools: BTreeSet<u32>,
    /// The inputs whose component is not stated.
    unplaced_inputs: BTreeSet<u32>,
    /// The inputs whose component moved since the pick.
    moved_inputs: BTreeSet<u32>,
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
        let input = matches!(self.bodies, Bodies::Inputs)
            && matches!(pick.target, PickTarget::Native { within: None });
        if let Some(record) = record.filter(|_| input) {
            pick.context = self.input(record);
            return pick;
        }
        let reach = match &pick.target {
            PickTarget::Datum { feature, .. } => {
                read.datum_reach(scope, *component, (feature, record))
            }
            PickTarget::Native { within: None } if matches!(self.bodies, Bodies::Tools) => {
                record.and_then(|record| read.body_tool_reach(scope, *component, record))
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

    /// The component in which the input `record` selects, as seen from the
    /// component that the feature states.
    fn input(&mut self, record: u32) -> Option<PickContext> {
        let Source {
            read,
            scope,
            component,
            ..
        } = self.source;
        let InputReach {
            reach: OperandReach { context, stands },
            shared_frame,
        } = read.input_reach(scope, *component, record)?;
        let stated = component.unwrap_or(read.definition());
        if self.source.home() != Some(stated) || !is_placed(context.as_ref()) {
            self.unplaced_inputs.insert(record);
            return None;
        }
        if stands {
            return context;
        }
        self.moved_inputs.insert(record);
        context.filter(|_| !shared_frame)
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
