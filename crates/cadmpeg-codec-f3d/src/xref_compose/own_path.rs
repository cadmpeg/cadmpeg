// SPDX-License-Identifier: Apache-2.0
//! Own component-path poses of the external occurrences of a document that merges no member.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::design::components::neutral_transform;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::xref::XrefReference;
use crate::xref::operation_pose::agree;

/// Places the external occurrences at the poses of their own component paths,
/// relative to their owners. Returns `protected` with the occurrences that it
/// places.
pub(crate) fn place(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    mut protected: BTreeSet<OccurrenceId>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<OccurrenceId>, CodecError> {
    let Some(namespace) = ir.native.own(token).filter(|_| !ctx.container_only()) else {
        return Ok(protected);
    };
    let mut references = BTreeMap::new();
    for reference in namespace.arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references") {
        let reference = reference?;
        if !reference.owned_poses.is_empty() {
            references.insert(reference.id.clone(), reference);
        }
    }
    if references.is_empty() {
        return Ok(protected);
    }
    let records = namespace
        .arena_iter_as_for_decode::<DesignComponentOccurrence>(ctx, "design_component_occurrences")
        .map(|carrier| carrier.map(|carrier| (carrier.id, u64::from(carrier.record_index))))
        .collect::<Result<HashMap<_, _>, _>>()?;
    let model = &ir.model;
    let parents = crate::tree::parent_ids(&model.product_definitions, &model.occurrences);
    let index = model
        .occurrences
        .iter()
        .enumerate()
        .map(|(position, occurrence)| (&occurrence.id, position))
        .collect::<BTreeMap<_, _>>();
    let mut bound = BTreeSet::new();
    let mut placed = Vec::new();
    let mut disagreeing = 0_usize;
    for (position, occurrence) in model.occurrences.iter().enumerate() {
        let native_ref = occurrence.native_ref.as_ref();
        let Some(reference) = native_ref.and_then(|id| references.get(id.as_str())) else {
            continue;
        };
        let mut owners = Vec::new();
        let mut world = Transform::identity();
        let mut listed = true;
        let mut at = parents.get(&occurrence.id);
        let mut steps = 0;
        while let Some(owner) = at.and_then(|id| index.get(id)) {
            steps += 1;
            if steps > model.occurrences.len() {
                return Err(CodecError::malformed("F3D occurrence owner cycle"));
            }
            let owner = &model.occurrences[*owner];
            world = owner
                .transform
                .unwrap_or_default()
                .compose(world)
                .map_err(|_| CodecError::malformed("F3D own pose owner overflow"))?;
            let native_ref = owner.native_ref.as_ref();
            match native_ref.and_then(|id| records.get(id.as_str())) {
                Some(record) if listed => owners.push(*record),
                _ => listed = false,
            }
            at = parents.get(&owner.id);
        }
        let reaching = reference
            .owned_poses
            .iter()
            .enumerate()
            .filter(|(_, pose)| crate::xref::owned_pose_reaches(pose, &owners))
            .collect::<Vec<_>>();
        for (ordinal, _) in &reaching {
            bound.insert((reference.id.as_str(), *ordinal));
        }
        // The poses that list the most owners place the instance.
        let most = reaching
            .iter()
            .map(|(_, pose)| pose.owner_record_indices.len())
            .max();
        let poses = reaching
            .into_iter()
            .filter(|(_, pose)| Some(pose.owner_record_indices.len()) == most)
            .map(|(_, pose)| neutral_transform(super::pose_rows(pose.transform)))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(&first) = poses.first() else {
            continue;
        };
        if !poses.iter().all(|pose| agree(*pose, first)) {
            disagreeing += 1;
            continue;
        }
        let local = world
            .try_inverse_affine()
            .and_then(|inverse| inverse.compose(first))
            .map_err(|_| CodecError::malformed("F3D own pose is not invertible"))?;
        placed.push((position, local));
    }
    let own_poses = references
        .values()
        .map(|reference| reference.owned_poses.len())
        .sum::<usize>();
    let unbound = own_poses - bound.len();
    let count = placed.len();
    let identity = Transform::identity().rows();
    let mut left_identity = 0;
    for (position, local) in placed {
        if let Some(occurrence) = ir.model.occurrences.get_mut(position) {
            if occurrence.transform.unwrap_or_default().rows() == identity
                && local.rows() != identity
            {
                left_identity += 1;
            }
            protected.insert(occurrence.id.clone());
            occurrence.transform = Some(local);
        }
    }
    crate::design::assembly::release_joint_placed(losses, left_identity);
    if count != 0 {
        losses.push(F3dLossCode::XrefOwnedPose.note(format!(
            "{count} external occurrence instance(s) below local owners take the pose their own component-path carriers store; their occurrence-placement matrices stay in the native frames"
        )));
    }
    if disagreeing != 0 {
        losses.push(F3dLossCode::XrefOwnedPoseDisagrees.note(format!(
            "{disagreeing} external occurrence instance(s) below local owners keep their placement: the instance's own component-path carriers give different poses"
        )));
    }
    if unbound != 0 {
        losses.push(F3dLossCode::XrefOwnedPoseNative.note(format!(
            "{unbound} own component-path carrier(s) of external occurrences place no instance below local owners: no instance has their owner chain"
        )));
    }
    Ok(protected)
}
