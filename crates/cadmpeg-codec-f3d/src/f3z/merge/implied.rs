// SPDX-License-Identifier: Apache-2.0
//! Placements of external occurrences that follow from the component paths of
//! the occurrences inside them
//! ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::transform::Transform;

use crate::tree::{pose_below, InstanceTree};
use crate::xref::operation_pose::agree;

pub(super) struct ImpliedPlacement {
    /// The implied placement in the owner's frame.
    pub(super) local: Transform,
    /// The placement that the external occurrence's own record stores.
    pub(super) stored: Transform,
    /// The contained occurrences whose component paths give the placement.
    pub(super) targets: BTreeSet<usize>,
}

impl ImpliedPlacement {
    /// `below`, the pose of `external` in an outer frame, with `external` at
    /// its stored placement.
    pub(super) fn stored_below(
        &self,
        occurrences: &[Occurrence],
        external: usize,
        below: Transform,
    ) -> Result<Transform, CodecError> {
        let local = occurrences
            .get(external)
            .and_then(|occurrence| occurrence.transform)
            .unwrap_or_default();
        below
            .compose(pose_below(local, self.stored)?)
            .map_err(|_| CodecError::malformed("F3Z contained source frame overflow"))
    }

    /// The world pose of `holder` when `pose`, the world pose that a component
    /// path states for the external occurrence, puts that occurrence at its
    /// stored placement in `holder`. `below` is the pose of the external
    /// occurrence in `holder`. `None` when `holder` then stands neither at its
    /// current pose nor at its source placement `source`.
    pub(super) fn holder_at_stored(
        &self,
        occurrences: &[Occurrence],
        tree: &InstanceTree,
        (external, below): (usize, Transform),
        pose: Transform,
        (holder, source): (usize, Option<Transform>),
    ) -> Result<Option<Transform>, CodecError> {
        let direct = self.stored_below(occurrences, external, below)?;
        if agree(direct, below) {
            return Ok(None);
        }
        let world = direct
            .try_inverse_affine()
            .and_then(|inverse| pose.compose(inverse))
            .map_err(|_| CodecError::malformed("F3Z contained pose is not invertible"))?;
        let owner = tree.owner_world(occurrences, holder, None)?;
        let current = occurrences
            .get(holder)
            .and_then(|occurrence| occurrence.transform)
            .unwrap_or_default();
        for placement in std::iter::once(current).chain(source) {
            let stated = owner
                .compose(placement)
                .map_err(|_| CodecError::malformed("F3Z contained source frame overflow"))?;
            if agree(stated, world) {
                return Ok(Some(world));
            }
        }
        Ok(None)
    }

    /// The local placements that keep the targets at their stated poses when a
    /// component path puts `external` back at its stored placement. Empty when
    /// `after` is another placement.
    pub(super) fn moved_targets(
        &self,
        occurrences: &[Occurrence],
        tree: &InstanceTree,
        external: usize,
        after: Transform,
    ) -> Result<Vec<(usize, Transform)>, CodecError> {
        let local = |position: usize| {
            occurrences
                .get(position)
                .and_then(|occurrence| occurrence.transform)
                .unwrap_or_default()
        };
        if !agree(local(external), self.local)
            || !agree(after, self.stored)
            || agree(after, self.local)
        {
            return Ok(Vec::new());
        }
        let shift = pose_below(after, self.local)?;
        let mut moved = Vec::new();
        for &target in &self.targets {
            // A target inside another target moves with it.
            if tree
                .owners(target)
                .take_while(|&owner| owner != external)
                .any(|owner| self.targets.contains(&owner))
            {
                continue;
            }
            let frame = tree.owner_world(occurrences, target, Some(external))?;
            let pose = shift
                .compose(frame)
                .and_then(|shifted| shifted.compose(local(target)))
                .map_err(|_| {
                    CodecError::malformed("F3Z contained occurrence transform is not finite")
                })?;
            moved.push((target, pose_below(frame, pose)?));
        }
        Ok(moved)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    use cadmpeg_ir::transform::Transform;

    use super::ImpliedPlacement;
    use crate::tree::InstanceTree;

    /// A quarter turn about z, then a move along x.
    fn turned(x: f64) -> Transform {
        Transform::affine([
            [0.0, -1.0, 0.0, x],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    }

    fn along(x: f64) -> Transform {
        Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    }

    /// An occurrence chain, each occurrence inside the one before it.
    fn chain(locals: &[Transform]) -> (Vec<Occurrence>, InstanceTree) {
        let mut occurrences = Vec::new();
        let mut definitions = Vec::<ProductDefinition>::new();
        for (depth, local) in locals.iter().enumerate() {
            let id = OccurrenceId::mint(format!("f3d:model:occurrence#{depth}")).unwrap();
            let definition =
                ProductDefinitionId::mint(format!("f3d:model:component#{depth}")).unwrap();
            if let Some(owner) = definitions.last_mut() {
                owner.occurrences.push(id.clone());
            }
            definitions.push(ProductDefinition::new(
                definition.clone(),
                Storage::Embedded,
            ));
            occurrences.push(Occurrence::new(id, definition, Some(*local)));
        }
        let tree = InstanceTree::new(&definitions, &occurrences, &BTreeMap::new());
        (occurrences, tree)
    }

    #[test]
    fn a_target_below_a_local_frame_keeps_its_pose_and_carries_the_target_inside_it() {
        let implied = ImpliedPlacement {
            local: along(30.0),
            stored: along(10.0),
            targets: BTreeSet::from([2, 3]),
        };
        let (occurrences, tree) = chain(&[along(30.0), turned(4.0), along(7.0), along(1.0)]);
        let moved = implied
            .moved_targets(&occurrences, &tree, 0, along(10.0))
            .unwrap();
        let [(2, local)] = moved.as_slice() else {
            panic!("{moved:?}");
        };
        let pose = |external: Transform, target: Transform| {
            external
                .compose(turned(4.0))
                .and_then(|frame| frame.compose(target))
                .unwrap()
        };
        assert!(pose(along(10.0), *local).agrees_with(pose(along(30.0), along(7.0)), 1e-9, 1e-9));
    }

    #[test]
    fn another_placement_and_a_later_move_leave_the_targets() {
        let implied = ImpliedPlacement {
            local: along(30.0),
            stored: along(10.0),
            targets: BTreeSet::from([1]),
        };
        for (stands, after) in [(30.0, 20.0), (25.0, 10.0)] {
            let (occurrences, tree) = chain(&[along(stands), along(7.0)]);
            let moved = implied
                .moved_targets(&occurrences, &tree, 0, along(after))
                .unwrap();
            assert!(moved.is_empty(), "{stands} to {after}: {moved:?}");
        }
    }
}
