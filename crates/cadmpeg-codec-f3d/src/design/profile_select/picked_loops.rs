// SPDX-License-Identifier: Apache-2.0
//! The profile loops of a Sketch that hold picked curves.

use crate::design::sketches::{SketchEntityUse, SpatialSketchProfile};
use cadmpeg_f3d_native::records::sketch_relations::SketchRelationOperand;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember,
};
use cadmpeg_ir::design::ids::{SketchEntityId, SpatialSketchEntityId};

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

pub(super) fn loops_using<'a, L: ProfileLoop>(
    loops: &'a [L],
    curve: &'a L::Curve,
) -> impl Iterator<Item = u32> + 'a {
    (0u32..)
        .zip(loops)
        .filter(|(_, profile)| profile.uses(curve))
        .map(|(index, _)| index)
}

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

pub(super) fn only_loop(using: &[u32]) -> Option<u32> {
    match using {
        [index] => Some(*index),
        _ => None,
    }
}

pub(super) fn sole_loop(mut using: impl Iterator<Item = u32>) -> Option<u32> {
    let only = using.next()?;
    using.next().is_none().then_some(only)
}

pub(super) fn member_run<'a>(
    group: &DesignExtrudeSelectionGroup,
    members: &'a [DesignExtrudeSelectionMember],
) -> Option<Vec<&'a DesignExtrudeSelectionMember>> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&group.id);
    let mut run: Vec<_> = members
        .iter()
        .filter(|member| {
            member.group_record_index == group.record_index
                && cadmpeg_f3d_native::ids::native_stream(&member.id) == stream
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
