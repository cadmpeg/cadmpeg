// SPDX-License-Identifier: Apache-2.0
//! The profile loops of a Sketch that hold picked curves.

use crate::design::sketches::{SketchEntityUse, SpatialSketchProfile};
use crate::records::sketch_relations::SketchRelationOperand;
use crate::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember,
};
use cadmpeg_ir::design::ids::{SketchEntityId, SpatialSketchEntityId};

/// A closed profile loop of a Sketch.
pub(super) trait ProfileLoop {
    /// The identity of a curve of the Sketch.
    type Curve;

    /// Whether the loop uses `curve`.
    fn uses(&self, curve: &Self::Curve) -> bool;
}

impl ProfileLoop for Vec<SketchEntityUse> {
    type Curve = SketchEntityId;

    fn uses(&self, curve: &SketchEntityId) -> bool {
        self.iter().any(|use_| use_.entity == *curve)
    }
}

impl ProfileLoop for SpatialSketchProfile {
    type Curve = SpatialSketchEntityId;

    fn uses(&self, curve: &SpatialSketchEntityId) -> bool {
        self.boundary.iter().any(|use_| use_.entity == *curve)
    }
}

/// The indices of the loops that use `curve`, in loop order.
pub(super) fn loops_using<'a, L: ProfileLoop>(
    loops: &'a [L],
    curve: &'a L::Curve,
) -> impl Iterator<Item = u32> + 'a {
    (0u32..)
        .zip(loops)
        .filter(|(_, profile)| profile.uses(curve))
        .map(|(index, _)| index)
}

/// The loops of a pick of curves, each once and in the order of the pick.
/// `choose` gets the loops that use one curve and takes one of them. When it
/// takes none, the pick has no loops.
pub(super) fn loops_of_curves<L: ProfileLoop>(
    loops: &[L],
    curves: &[L::Curve],
    choose: impl Fn(&[u32]) -> Option<u32>,
) -> Option<Vec<u32>> {
    let mut picked = Vec::new();
    let mut using = Vec::new();
    for curve in curves {
        using.clear();
        using.extend(loops_using(loops, curve));
        let chosen = choose(&using)?;
        if !picked.contains(&chosen) {
            picked.push(chosen);
        }
    }
    (!picked.is_empty()).then_some(picked)
}

/// The loop of a curve that one loop uses.
pub(super) fn only_loop(using: &[u32]) -> Option<u32> {
    match using {
        [index] => Some(*index),
        _ => None,
    }
}

/// The members of `group` in member order, when they are the members that the
/// group counts.
pub(super) fn member_run<'a>(
    group: &DesignExtrudeSelectionGroup,
    members: &'a [DesignExtrudeSelectionMember],
) -> Option<Vec<&'a DesignExtrudeSelectionMember>> {
    let stream = crate::ids::native_stream(&group.id);
    let mut run: Vec<_> = members
        .iter()
        .filter(|member| {
            member.group_record_index == group.record_index
                && crate::ids::native_stream(&member.id) == stream
        })
        .collect();
    run.sort_by_key(|member| member.group_member_ordinal);
    (run.len() == group.members().len()
        && run
            .iter()
            .zip(group.members())
            .all(|(member, counted)| member.record_index() == counted.value))
    .then_some(run)
}

/// The persistent identities of the Sketch curve that `member` picks.
pub(super) fn picked_curve(member: &DesignExtrudeSelectionMember) -> Option<(u64, u64)> {
    match member.resolved_geometry.as_ref()? {
        SketchRelationOperand::Curve {
            primary_id,
            secondary_id,
            ..
        } => Some((*primary_id, *secondary_id)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
