// SPDX-License-Identifier: Apache-2.0
//! Own component-path poses of the external occurrences, and their placement
//! in a document that merges no member.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::design::components::neutral_affine;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use crate::tree::{pose_below, InstanceTree, OwnerRecords};
use crate::xref::operation_pose::agree;
use crate::xref_compose::operation_pose::Projection;
use cadmpeg_f3d_native::records::feature::scope_joint::ScopeJoint;
use cadmpeg_f3d_native::records::xref::{XrefOwnedPose, XrefReference};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PathPose {
    Placed { world: Transform, owners: usize },
    Disagrees,
}

pub(crate) fn path_pose(paths: &[(usize, Transform)]) -> Option<PathPose> {
    let owners = paths.iter().map(|(owners, _)| *owners).max()?;
    let mut poses = paths
        .iter()
        .filter(|(listed, _)| *listed == owners)
        .map(|(_, pose)| *pose);
    let world = poses.next()?;
    Some(if poses.all(|pose| agree(pose, world)) {
        PathPose::Placed { world, owners }
    } else {
        PathPose::Disagrees
    })
}

pub(crate) struct OwnPose {
    pub(crate) paths: Vec<usize>,
    pub(crate) pose: PathPose,
}

pub(crate) fn own_pose(
    reference: &XrefReference,
    source: Transform,
    reaches: impl Fn(&XrefOwnedPose) -> bool,
) -> Result<Option<OwnPose>, CodecError> {
    let mut paths = Vec::new();
    let mut poses = Vec::new();
    for (ordinal, path) in reference.owned_poses.iter().enumerate() {
        if !reaches(path) {
            continue;
        }
        let Some(stored) = neutral_affine(crate::xref::pose_rows(path.transform)) else {
            continue;
        };
        let world = source
            .compose(stored)
            .map_err(|_| CodecError::malformed("F3D own source pose overflow"))?;
        paths.push(ordinal);
        poses.push((path.owner_record_indices.len(), world));
    }
    Ok(path_pose(&poses).map(|pose| OwnPose { paths, pose }))
}

#[derive(Debug, Clone, Default)]
pub(crate) struct OwnPoseRecords {
    pub(crate) placed: NamedRecords,
    pub(crate) disagreeing: NamedRecords,
    pub(crate) unbound: NamedRecords,
}

impl OwnPoseRecords {
    pub(crate) fn charge(self, losses: &mut Vec<LossNote>) {
        let Self {
            placed,
            disagreeing,
            unbound,
        } = self;
        if !placed.is_empty() {
            losses.push(F3dLossCode::XrefOwnedPose.note_records(
                &placed,
                "external occurrence instance(s) below local owners take the pose their own component-path carriers store; their occurrence-placement matrices stay in the native frames.",
            ));
        }
        if !disagreeing.is_empty() {
            losses.push(F3dLossCode::XrefOwnedPoseDisagrees.note_records(
                &disagreeing,
                "external occurrence instance(s) below local owners keep their placement: the instance's own component-path carriers give different poses.",
            ));
        }
        if !unbound.is_empty() {
            losses.push(F3dLossCode::XrefOwnedPoseNative.note_records(
                &unbound,
                "own component-path carrier(s) of external occurrences place no instance below local owners: no instance has their owner chain, or a contained-occurrence carrier places the instance.",
            ));
        }
    }
}

pub(crate) fn carrier_name(reference: &str, carrier: u64) -> String {
    format!("{reference} carrier {carrier}")
}

#[derive(Clone, Copy)]
pub(crate) struct OwnPlaced {
    pub(crate) position: usize,
    pub(crate) frame: Option<usize>,
}

struct Placed {
    protected: BTreeSet<OccurrenceId>,
    own: Vec<OwnPlaced>,
}

pub(crate) fn place_with_rigid_groups(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    joints: &mut [ScopeJoint],
    (operations, superseded): (Projection, &BTreeSet<String>),
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<OccurrenceId>, CodecError> {
    let mut placed = place(ctx, token, ir, operations.occurrences, losses)?;
    placed.own.extend(operations.own_placed);
    keep_own_poses(ir, &BTreeMap::new(), &placed.own, |ir| {
        crate::design::assembly::rigid_group_poses::state_member_poses(
            ctx,
            token,
            ir,
            joints,
            (&placed.protected, superseded),
            &BTreeMap::new(),
            losses,
        )
    })?;
    Ok(placed.protected)
}

pub(crate) fn keep_own_poses(
    ir: &mut cadmpeg_ir::CadIr,
    instance_scopes: &BTreeMap<OccurrenceId, String>,
    placed: &[OwnPlaced],
    place_groups: impl FnOnce(&mut cadmpeg_ir::CadIr) -> Result<usize, CodecError>,
) -> Result<(), CodecError> {
    if placed.is_empty() {
        place_groups(ir)?;
        return Ok(());
    }
    let tree = InstanceTree::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        instance_scopes,
    );
    let owner_pose = |occurrences: &[Occurrence], own: OwnPlaced| {
        tree.owner_world(occurrences, own.position, own.frame)
    };
    let local_of = |occurrences: &[Occurrence], own: OwnPlaced| {
        occurrences
            .get(own.position)
            .and_then(|occurrence| occurrence.transform)
            .unwrap_or_default()
    };
    let before = placed
        .iter()
        .map(|&own| {
            let occurrences = &ir.model.occurrences;
            Ok((
                own,
                owner_pose(occurrences, own)?,
                local_of(occurrences, own),
            ))
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    place_groups(ir)?;
    for (own, owner, local) in before {
        let moved = owner_pose(&ir.model.occurrences, own)?;
        if moved == owner || local_of(&ir.model.occurrences, own) != local {
            continue;
        }
        let pose = owner
            .compose(local)
            .map_err(|_| CodecError::malformed("F3D own pose overflow"))?;
        let local = pose_below(moved, pose)?;
        if let Some(occurrence) = ir.model.occurrences.get_mut(own.position) {
            occurrence.transform = Some(local);
        }
    }
    Ok(())
}

fn place(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    protected: BTreeSet<OccurrenceId>,
    losses: &mut Vec<LossNote>,
) -> Result<Placed, CodecError> {
    let mut placed = Placed {
        protected,
        own: Vec::new(),
    };
    let Some(namespace) = ir.native.own(token).filter(|_| !ctx.container_only()) else {
        return Ok(placed);
    };
    let mut references = BTreeMap::new();
    for reference in cadmpeg_f3d_native::native::iter_xref_references(ctx, namespace) {
        let reference = reference?;
        if !reference.owned_poses.is_empty() {
            references.insert(reference.id.clone(), reference);
        }
    }
    if references.is_empty() {
        return Ok(placed);
    }
    let records = cadmpeg_f3d_native::native::iter_component_occurrences(ctx, namespace)
        .map(|carrier| carrier.map(|carrier| (carrier.id, u64::from(carrier.record_index))))
        .collect::<Result<HashMap<_, _>, _>>()?;
    let model = &ir.model;
    let tree = InstanceTree::new(
        &model.product_definitions,
        &model.occurrences,
        &BTreeMap::new(),
    );
    let mut bound = BTreeSet::new();
    let mut counts = OwnPoseRecords::default();
    let mut posed = Vec::new();
    for (position, occurrence) in model.occurrences.iter().enumerate() {
        let native_ref = occurrence.native_ref.as_ref();
        let Some(reference) = native_ref.and_then(|id| references.get(id.as_str())) else {
            continue;
        };
        let owners = tree.owner_records(&model.occurrences, position, None, |owner| {
            records.get(owner.native_ref.as_ref()?.as_str()).copied()
        })?;
        let owner_world = tree.owner_world(&model.occurrences, position, None)?;
        if at_chain_pose(reference, occurrence, &owners) {
            let chain = reference
                .owned_poses
                .iter()
                .position(|pose| crate::xref::owned_path_states_chain(&pose.frame_bytes));
            bound.extend(chain.map(|ordinal| (reference.id.as_str(), ordinal)));
        }
        let Some(own) = own_pose(reference, Transform::identity(), |pose| {
            crate::xref::owned_pose_reaches(pose, &owners.records, owners.complete)
        })?
        else {
            continue;
        };
        bound.extend(
            own.paths
                .into_iter()
                .map(|ordinal| (reference.id.as_str(), ordinal)),
        );
        match own.pose {
            PathPose::Placed {
                world,
                owners: listed,
            } => {
                counts.placed.push(occurrence.id.as_str());
                posed.push((
                    position,
                    pose_below(owner_world, world)?,
                    owners.complete && listed == owners.records.len(),
                ));
            }
            PathPose::Disagrees => counts.disagreeing.push(occurrence.id.as_str()),
        }
    }
    for reference in references.values() {
        for (ordinal, pose) in reference.owned_poses.iter().enumerate() {
            if !bound.contains(&(reference.id.as_str(), ordinal)) {
                counts
                    .unbound
                    .push(&carrier_name(&reference.id, pose.carrier_record_index));
            }
        }
    }
    let identity = Transform::identity().rows();
    let mut left_identity = 0_usize;
    for (position, local, lists_every_owner) in posed {
        if let Some(occurrence) = ir.model.occurrences.get_mut(position) {
            if occurrence.transform.unwrap_or_default().rows() == identity
                && local.rows() != identity
            {
                left_identity = left_identity
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("F3D posed occurrence count overflow"))?;
            }
            placed.protected.insert(occurrence.id.clone());
            occurrence.transform = Some(local);
        }
        if lists_every_owner {
            placed.own.push(OwnPlaced {
                position,
                frame: None,
            });
        }
    }
    crate::design::assembly::release_joint_placed(losses, left_identity);
    counts.charge(losses);
    Ok(placed)
}

fn at_chain_pose(
    reference: &XrefReference,
    instance: &Occurrence,
    owners: &OwnerRecords<u64>,
) -> bool {
    owners.complete
        && owners.records.is_empty()
        && super::stands_at_chain_pose(reference, instance.transform)
}

#[cfg(test)]
mod tests {
    use super::{own_pose, path_pose, PathPose};
    use cadmpeg_ir::transform::Transform;

    fn at(x: f64) -> Transform {
        let mut rows = Transform::identity().affine_rows();
        rows[0][3] = x;
        Transform::affine(rows).unwrap()
    }

    #[test]
    fn the_paths_with_the_most_owners_give_the_pose() {
        assert_eq!(path_pose(&[]), None);
        assert_eq!(
            path_pose(&[(1, at(5.0)), (2, at(7.0)), (2, at(7.0))]),
            Some(PathPose::Placed {
                world: at(7.0),
                owners: 2
            })
        );
        assert_eq!(
            path_pose(&[(1, at(5.0)), (2, at(7.0)), (2, at(8.0))]),
            Some(PathPose::Disagrees)
        );
    }

    #[test]
    fn a_mirrored_source_placement_mirrors_the_pose_of_the_path() {
        let reference: cadmpeg_f3d_native::records::xref::XrefReference =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": "f3d:xref:reference#0",
                "ordinal": 0,
                "from": "root.f3d",
                "relative_path": "part.f3d",
                "neutron_role": "role",
                "neutron_data": "",
                "owned_poses": [{"carrier_record_index": 1, "owner_record_indices": [2]}]
            }))
            .unwrap();
        let mirror = Transform::affine([
            [-1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let own = own_pose(&reference, mirror, |_| true).unwrap().unwrap();
        assert_eq!(own.paths, [0]);
        assert_eq!(
            own.pose,
            PathPose::Placed {
                world: mirror,
                owners: 1
            }
        );
    }
}
