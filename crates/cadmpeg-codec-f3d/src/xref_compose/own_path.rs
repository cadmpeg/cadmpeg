// SPDX-License-Identifier: Apache-2.0
//! Own component-path poses of the external occurrences, and their placement
//! in a document that merges no member.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::design::components::neutral_affine;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::scope_joint::ScopeJoint;
use crate::records::xref::{XrefOwnedPose, XrefReference};
use crate::tree::{pose_below, InstanceTree, OwnerRecords};
use crate::xref::operation_pose::agree;
use crate::xref_compose::operation_pose::Projection;

/// What the component paths of one instance give it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PathPose {
    /// The world pose that the paths with the most owners state.
    Placed {
        world: Transform,
        /// The number of owners that each of these paths lists.
        owners: usize,
    },
    /// The paths with the most owners state different poses.
    Disagrees,
}

/// The pose that `paths`, each with the number of owners that it lists, give
/// one instance. A path with fewer owners can keep the pose from before an
/// owner that it leaves out moved, so the paths with the most owners give the
/// pose.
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

/// The pose that the own component paths of a reference give one instance.
pub(crate) struct OwnPose {
    /// The positions of the paths that reach the instance.
    pub(crate) paths: Vec<usize>,
    pub(crate) pose: PathPose,
}

/// The pose that the own component paths of `reference` which `reaches` admits
/// give an instance. `source` is the world pose of the frame that the paths
/// state their poses in.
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
        let Some(stored) = neutral_affine(super::pose_rows(path.transform)) else {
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

/// What the own component paths of the external occurrences of a document give.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct OwnPoseCounts {
    /// The instances that take a pose.
    pub(crate) placed: usize,
    /// The instances whose paths disagree.
    pub(crate) disagreeing: usize,
    /// The paths that give no instance a pose.
    pub(crate) unbound: usize,
}

impl OwnPoseCounts {
    pub(crate) fn charge(self, losses: &mut Vec<LossNote>) {
        let Self {
            placed,
            disagreeing,
            unbound,
        } = self;
        if placed != 0 {
            losses.push(F3dLossCode::XrefOwnedPose.note(format!(
                "{placed} external occurrence instance(s) below local owners take the pose their own component-path carriers store; their occurrence-placement matrices stay in the native frames"
            )));
        }
        if disagreeing != 0 {
            losses.push(F3dLossCode::XrefOwnedPoseDisagrees.note(format!(
                "{disagreeing} external occurrence instance(s) below local owners keep their placement: the instance's own component-path carriers give different poses"
            )));
        }
        if unbound != 0 {
            losses.push(F3dLossCode::XrefOwnedPoseNative.note(format!(
                "{unbound} own component-path carrier(s) of external occurrences place no instance below local owners: no instance has their owner chain, or a contained-occurrence carrier places the instance"
            )));
        }
    }
}

/// An instance at a pose that a record of its complete occurrence chain
/// states: an own component path, or an operation table beside superseded own
/// component paths.
#[derive(Clone, Copy)]
pub(crate) struct OwnPlaced {
    pub(crate) position: usize,
    /// The occurrence whose frame the pose stands in; `None` for the root
    /// component of the document.
    pub(crate) frame: Option<usize>,
}

/// The external occurrences that their own component paths place.
struct Placed {
    /// The occurrences that a stored pose places, those of the operation
    /// tables included.
    protected: BTreeSet<OccurrenceId>,
    own: Vec<OwnPlaced>,
}

/// Places the external occurrences at the poses of their own component paths,
/// then the members of the rigid groups. `operations` is what the operation
/// tables placed, and `superseded` names the local occurrence carriers whose
/// two-element component path gives no pose. Returns the occurrences that a
/// stored pose places.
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

/// Runs `place_groups`, which places the members of the rigid groups. An
/// instance of `placed` keeps its pose when a group places one of its owners.
/// `instance_scopes` names the placement that each member occurrence sits in.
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

/// Places the external occurrences at the poses of their own component paths,
/// relative to their owners.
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
    for reference in namespace.arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references") {
        let reference = reference?;
        if !reference.owned_poses.is_empty() {
            references.insert(reference.id.clone(), reference);
        }
    }
    if references.is_empty() {
        return Ok(placed);
    }
    let records = namespace
        .arena_iter_as_for_decode::<DesignComponentOccurrence>(ctx, "design_component_occurrences")
        .map(|carrier| carrier.map(|carrier| (carrier.id, u64::from(carrier.record_index))))
        .collect::<Result<HashMap<_, _>, _>>()?;
    let model = &ir.model;
    let tree = InstanceTree::new(
        &model.product_definitions,
        &model.occurrences,
        &BTreeMap::new(),
    );
    let mut bound = BTreeSet::new();
    let mut counts = OwnPoseCounts::default();
    let mut posed = Vec::new();
    for (position, occurrence) in model.occurrences.iter().enumerate() {
        let native_ref = occurrence.native_ref.as_ref();
        let Some(reference) = native_ref.and_then(|id| references.get(id.as_str())) else {
            continue;
        };
        let owners = tree.owner_records(&model.occurrences, position, None, |owner| {
            records.get(owner.native_ref.as_ref()?.as_str()).copied()
        });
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
            } => posed.push((
                position,
                pose_below(owner_world, world)?,
                owners.complete && listed == owners.records.len(),
            )),
            PathPose::Disagrees => counts.disagreeing += 1,
        }
    }
    let own_poses = references
        .values()
        .map(|reference| reference.owned_poses.len())
        .sum::<usize>();
    counts.unbound = own_poses - bound.len();
    counts.placed = posed.len();
    let identity = Transform::identity().rows();
    let mut left_identity = 0;
    for (position, local, lists_every_owner) in posed {
        if let Some(occurrence) = ir.model.occurrences.get_mut(position) {
            if occurrence.transform.unwrap_or_default().rows() == identity
                && local.rows() != identity
            {
                left_identity += 1;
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

/// Whether an instance stands at the document root at the pose of its own path
/// with an owner chain, because its owner is not known.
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

    /// The stored matrix of a path is a rigid motion. A mirrored source
    /// placement mirrors the instance too.
    #[test]
    fn a_mirrored_source_placement_mirrors_the_pose_of_the_path() {
        let reference: crate::records::xref::XrefReference =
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
