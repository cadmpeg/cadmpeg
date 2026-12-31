// SPDX-License-Identifier: Apache-2.0
//! Rigid-group member pose propagation into `Occurrence.transform`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::{Transform, TransformError};
use cadmpeg_ir::CadIr;

use super::{release_joint_placed, rigid_as_built_scope};
use crate::loss::F3dLossCode;
use crate::tree::operand_keys::{KeyedOccurrences, OperandKeys};
use crate::tree::{pose_below, InstanceTree, OwnerPoseError};
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::scope_joint::{
    first_by_scope, Connector, Operand, OperandContainer, ScopeJoint,
};
use cadmpeg_f3d_native::records::xref::XrefReference;

const POSE_TRANSLATION_MM: f64 = 1.0e-4;
const POSE_ROTATION: f64 = 1.0e-7;

pub(crate) fn state_member_poses(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    joints: &mut [ScopeJoint],
    (protected, superseded): (&BTreeSet<OccurrenceId>, &BTreeSet<String>),
    instance_scopes: &BTreeMap<OccurrenceId, String>,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    if joints.is_empty() || ir.model.occurrences.is_empty() {
        return Ok(0);
    }
    let Some(namespace) = ir.native.own(token) else {
        return Ok(0);
    };
    let scopes = cadmpeg_f3d_native::native::iter_parameter_scopes(ctx, namespace)
        .collect::<Result<Vec<_>, _>>()?;
    let carriers = cadmpeg_f3d_native::native::iter_component_occurrences(ctx, namespace)
        .collect::<Result<Vec<_>, _>>()?;
    let references = cadmpeg_f3d_native::native::iter_xref_references(ctx, namespace)
        .collect::<Result<Vec<_>, _>>()?;

    let scope_owners = scopes
        .iter()
        .filter_map(|scope| Some((scope.id.as_str(), scope.product_owner.as_ref()?)))
        .collect::<HashMap<_, _>>();
    let groups = scopes
        .iter()
        .filter(|scope| rigid_as_built_scope(scope))
        .map(|scope| {
            let inactive = scope
                .tail_flags
                .as_ref()
                .is_some_and(|flags| flags.suppressed() || flags.rolled_back || flags.no_result);
            (scope.id.as_str(), !inactive)
        })
        .collect::<BTreeMap<_, _>>();
    if groups.is_empty() {
        return Ok(0);
    }

    let explicit_pose_refs = explicit_pose_native_refs(&carriers, &references, superseded);
    let tree = InstanceTree::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        instance_scopes,
    );
    let parents = tree.parent_ids(&ir.model.occurrences);
    let keys = OperandKeys::new(&carriers, &references, &scopes);
    let children = keys
        .settled()
        .unwrap_or(keys)
        .children(&ir.model.occurrences, &parents);
    let primary = first_by_scope(joints);
    let mut by_scope: BTreeMap<&str, Vec<&ScopeJoint>> = BTreeMap::new();
    for joint in &*joints {
        if groups.contains_key(joint.scope.as_str()) {
            by_scope
                .entry(joint.scope.as_str())
                .or_default()
                .push(joint);
        }
    }

    let occ_index = ir
        .model
        .occurrences
        .iter()
        .enumerate()
        .map(|(idx, occ)| (&occ.id, idx))
        .collect::<HashMap<_, _>>();
    let identity = Transform::identity();
    let mut candidates: BTreeMap<usize, Vec<Transform>> = BTreeMap::new();
    let mut moved: BTreeMap<usize, Vec<(&str, Transform)>> = BTreeMap::new();
    let mut origins = BTreeMap::<String, OccurrenceId>::new();
    let mut unplaced = BTreeMap::<&str, usize>::new();

    for (scope_id, scope_joints) in by_scope {
        let Some(&first) = primary.get(scope_id) else {
            continue;
        };
        if first.refused {
            continue;
        }
        let scope_member = cadmpeg_f3d_native::ids::member_key(scope_id)
            .map(|key| format!("{}{key}", cadmpeg_f3d_native::ids::SCHEME_PREFIX));
        let mut connectors: Vec<&Connector> = vec![&first.connectors[0], &first.connectors[1]];
        for member in scope_joints {
            if member.id != first.id {
                connectors.push(&member.connectors[1]);
            }
        }
        let reached = connectors
            .iter()
            .map(|connector| {
                reach_occurrence(&children, &connector.operand)
                    .filter(|_| !connector.names_origin())
            })
            .collect::<Vec<_>>();
        let world_poses = |idx| {
            world_poses(
                &tree,
                &ir.model.occurrences,
                idx,
                scope_member.as_deref(),
                instance_scopes,
            )
        };
        let connects_origin = connectors.iter().any(|connector| connector.names_origin());
        let origin = match scope_owners.get(scope_id) {
            Some(DesignScopeOwner::Component(owner)) if connects_origin => {
                let placements = ir
                    .model
                    .occurrences
                    .iter()
                    .enumerate()
                    .filter(|(_, occurrence)| occurrence.prototype == *owner)
                    .filter_map(|(idx, occurrence)| {
                        let world = world_poses(idx).transpose()?.map(|(_, world)| world);
                        Some((&occurrence.id, world.ok()))
                    })
                    .collect::<Vec<_>>();
                origin_placement(&placements, &reached, &parents)
            }
            _ => OriginPlacement::root(),
        };
        let origin_pose = origin.pose.filter(|_| scope_member.is_none());
        if connects_origin {
            if let Some(occurrence) = origin.occurrence {
                if origin.assumed {
                    charge_assumed_origin(scope_id, occurrence, origin_pose.is_some(), losses);
                }
                origins.insert(scope_id.to_owned(), occurrence.clone());
            }
        }
        if groups.get(scope_id) != Some(&true) {
            continue;
        }
        let mut without_pose = usize::from(origin.unposed && scope_member.is_none());
        let mut resolved = Vec::with_capacity(connectors.len());
        for (connector, occ_id) in connectors.iter().copied().zip(reached) {
            if connector.names_origin() {
                let Some(pose) = origin_pose else {
                    continue;
                };
                let Ok(frame) = pose.compose(connector.frame) else {
                    without_pose = without_pose.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("rigid-group unplaced member count overflow")
                    })?;
                    continue;
                };
                resolved.push(ResolvedMember {
                    occ_idx: None,
                    parent_world: identity,
                    member_world: pose,
                    locator: connector.frame,
                    frame,
                    anchor_explicit: true,
                    unplaced_identity: false,
                });
                continue;
            }
            let Some(occ_id) = occ_id else {
                continue;
            };
            let Some(&idx) = occ_index.get(&occ_id) else {
                continue;
            };
            let posed = match world_poses(idx) {
                Ok(Some((parent_world, member_world))) => member_world
                    .compose(connector.frame)
                    .map(|frame| (parent_world, member_world, frame))
                    .ok(),
                Ok(None) => continue,
                Err(_) => None,
            };
            let Some((parent_world, member_world, frame)) = posed else {
                without_pose = without_pose.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("rigid-group unplaced member count overflow")
                })?;
                continue;
            };
            let occ = &ir.model.occurrences[idx];
            let has_explicit = !is_identity(occ.transform.unwrap_or(identity))
                || protected.contains(&occ.id)
                || occ
                    .native_ref
                    .as_ref()
                    .is_some_and(|r| explicit_pose_refs.contains(r.as_str()));
            resolved.push(ResolvedMember {
                occ_idx: Some(idx),
                parent_world,
                member_world,
                locator: connector.frame,
                frame,
                anchor_explicit: has_explicit,
                unplaced_identity: !has_explicit,
            });
        }

        if let Some(group_frame) = agreed_group_frame(&resolved) {
            for member in resolved {
                let Some(idx) = member.occ_idx.filter(|_| member.unplaced_identity) else {
                    continue;
                };
                let Some(local) = pose_in_frame(group_frame, member.parent_world, member.locator)
                else {
                    without_pose = without_pose.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("rigid-group unplaced member count overflow")
                    })?;
                    continue;
                };
                if !is_identity(local) {
                    candidates.entry(idx).or_default().push(local);
                }
            }
        } else {
            let foreign = |idx: usize| {
                let occurrence = &ir.model.occurrences[idx];
                places_linked_design(occurrence)
                    && (scope_member.is_none()
                        || instance_scopes.get(&occurrence.id) != scope_member.as_ref())
            };
            let (targets, unposed) = majority_targets(
                ir,
                &resolved,
                &connectors,
                &tree,
                &parents,
                protected,
                foreign,
            )?;
            without_pose = without_pose.checked_add(unposed).ok_or_else(|| {
                CodecError::malformed("rigid-group unplaced member count overflow")
            })?;
            for (idx, local) in targets {
                moved.entry(idx).or_default().push((scope_id, local));
            }
        }
        if without_pose != 0 {
            unplaced.insert(scope_id, without_pose);
        }
    }

    let mut updated = 0usize;
    let mut left_identity = 0usize;
    for (idx, proposed) in candidates {
        let Some(&first) = proposed.first() else {
            continue;
        };
        if !proposed
            .iter()
            .skip(1)
            .all(|other| frames_agree(first, *other))
        {
            if let Some(occ) = ir.model.occurrences.get(idx) {
                losses.push(F3dLossCode::AssemblyRigidGroupMemberUnplaced.note(format!(
                    "{}: rigid groups propose contradictory poses for this occurrence; it keeps its stored pose",
                    occ.id
                )));
            }
            continue;
        }
        if let Some(occ) = ir.model.occurrences.get_mut(idx) {
            if is_identity(occ.transform.unwrap_or(identity)) && !is_identity(first) {
                if crate::xref::is_document_definition(&occ.prototype) && in_host_document(occ) {
                    left_identity = left_identity.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("rigid-group placed occurrence count overflow")
                    })?;
                }
                occ.transform = Some(first);
                updated = updated.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("rigid-group updated occurrence count overflow")
                })?;
            }
        }
    }
    let mut assumed = BTreeMap::<&str, usize>::new();
    for (idx, proposed) in moved {
        let Some(&(scope_id, local)) = proposed.first() else {
            continue;
        };
        if !proposed
            .iter()
            .all(|(_, other)| frames_agree(local, *other))
        {
            if let Some(occ) = ir.model.occurrences.get(idx) {
                losses.push(F3dLossCode::AssemblyRigidGroupMemberUnplaced.note(format!(
                    "{}: rigid groups propose contradictory majority poses for this occurrence; it keeps its stored pose",
                    occ.id
                )));
            }
            continue;
        }
        if let Some(occ) = ir.model.occurrences.get_mut(idx) {
            if is_identity(occ.transform.unwrap_or(identity))
                && places_linked_design(occ)
                && in_host_document(occ)
            {
                left_identity = left_identity.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("rigid-group placed occurrence count overflow")
                })?;
            }
            occ.transform = Some(local);
            updated = updated.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("rigid-group updated occurrence count overflow")
            })?;
            let count = assumed.entry(scope_id).or_default();
            *count = count.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("rigid-group assumed member count overflow")
            })?;
        }
    }
    for (scope_id, count) in assumed {
        losses.push(
            F3dLossCode::AssemblyRigidGroupMajorityAssumed.note(format!(
                "{scope_id}: {count} rigid-group member(s) store a pose outside the frame that the other members share; they are placed in the shared frame"
            )),
        );
    }
    for (scope_id, count) in unplaced {
        losses.push(
            F3dLossCode::AssemblyRigidGroupMemberUnplaced.note(format!(
                "{scope_id}: {count} member(s) of the rigid group have no computable pose, because their owners hold each other, their records give different poses, or a pose is not finite or has no inverse; they keep the pose that they have, and the group does not place them"
            )),
        );
    }
    for joint in joints {
        let Some(origin) = origins.get(&joint.scope) else {
            continue;
        };
        for connector in &mut joint.connectors {
            connector.origin = connector
                .names_origin()
                .then(|| OperandContainer::Occurrence {
                    occurrence: origin.clone(),
                    occurrence_path: Vec::new(),
                });
        }
    }
    release_joint_placed(losses, left_identity);
    Ok(updated)
}

struct Vote {
    carrier: Option<usize>,
    parent_world: Transform,
    locator: Transform,
    frame: Transform,
    explicit: bool,
    kept: bool,
}

fn majority_targets(
    ir: &CadIr,
    resolved: &[ResolvedMember],
    connectors: &[&Connector],
    tree: &InstanceTree,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    protected: &BTreeSet<OccurrenceId>,
    foreign: impl Fn(usize) -> bool,
) -> Result<(Vec<(usize, Transform)>, usize), CodecError> {
    let mut unposed = 0_usize;
    let direct = resolved
        .iter()
        .filter_map(|member| member.occ_idx)
        .collect::<BTreeSet<_>>();
    let mut ballot = Vec::new();
    for member in resolved {
        let mut vote = Vote {
            carrier: member.occ_idx,
            parent_world: member.parent_world,
            locator: member.locator,
            frame: member.frame,
            explicit: member.anchor_explicit,
            kept: member
                .occ_idx
                .is_some_and(|idx| protected.contains(&ir.model.occurrences[idx].id)),
        };
        if let Some(idx) = member.occ_idx {
            let occ = &ir.model.occurrences[idx];
            if places_linked_design(occ)
                && connectors
                    .iter()
                    .any(|connector| reaches_into(&connector.operand, &occ.id, parents))
            {
                continue;
            }
            let mut carrier = idx;
            if let Some(holder) = tree.owners(idx).find(|&owner| foreign(owner)) {
                let Ok((parent_world, locator)) = carried_by(ir, tree, member, idx, holder) else {
                    unposed = unposed.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("rigid-group unplaced member count overflow")
                    })?;
                    continue;
                };
                carrier = holder;
                vote.carrier = Some(holder);
                vote.kept = false;
                vote.locator = locator;
                vote.parent_world = parent_world;
            }
            if tree
                .owners(carrier)
                .any(|owner| direct.contains(&owner) || foreign(owner))
            {
                continue;
            }
        }
        ballot.push(vote);
    }
    let sharing = |frame: Transform| {
        ballot
            .iter()
            .filter(|vote| frames_agree(vote.frame, frame))
            .map(|vote| vote.carrier)
            .collect::<BTreeSet<_>>()
    };
    let Some((shared, members)) = ballot
        .iter()
        .map(|vote| (vote.frame, sharing(vote.frame)))
        .max_by_key(|(_, members)| members.len())
    else {
        return Ok((Vec::new(), unposed));
    };
    let rivalled = ballot.iter().any(|vote| {
        !frames_agree(vote.frame, shared) && sharing(vote.frame).len() == members.len()
    });
    let anchored = ballot
        .iter()
        .any(|vote| vote.explicit && frames_agree(vote.frame, shared));
    if members.len() < 2 || rivalled || !anchored {
        return Ok((Vec::new(), unposed));
    }
    let mut targets = BTreeMap::<usize, Vec<Transform>>::new();
    for vote in ballot {
        let Some(carrier) = vote.carrier else {
            continue;
        };
        if vote.kept || members.contains(&vote.carrier) {
            continue;
        }
        let Some(local) = pose_in_frame(shared, vote.parent_world, vote.locator) else {
            unposed = unposed.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("rigid-group unplaced member count overflow")
            })?;
            continue;
        };
        targets.entry(carrier).or_default().push(local);
    }
    let mut resolved_targets = Vec::new();
    for (carrier, poses) in targets {
        if poses.iter().all(|pose| frames_agree(poses[0], *pose)) {
            resolved_targets.push((carrier, poses[0]));
        } else {
            unposed = unposed
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("F3D rigid group unposed count overflows"))?;
        }
    }
    Ok((resolved_targets, unposed))
}

fn carried_by(
    ir: &CadIr,
    tree: &InstanceTree,
    member: &ResolvedMember,
    idx: usize,
    holder: usize,
) -> Result<(Transform, Transform), TransformError> {
    let placed = |at: usize| ir.model.occurrences[at].transform.unwrap_or_default();
    let mut inner = placed(idx);
    for owner in tree.owners(idx).take_while(|&owner| owner != holder) {
        inner = placed(owner).compose(inner)?;
    }
    let inv_pose = placed(holder).compose(inner)?.try_inverse_affine()?;
    Ok((
        member.member_world.compose(inv_pose)?,
        inner.compose(member.locator)?,
    ))
}

fn pose_in_frame(
    frame: Transform,
    parent_world: Transform,
    locator: Transform,
) -> Option<Transform> {
    let world = frame.compose(locator.try_inverse_affine().ok()?).ok()?;
    pose_below(parent_world, world).ok()
}

fn ancestors<'a>(
    id: &'a OccurrenceId,
    parents: &'a BTreeMap<OccurrenceId, OccurrenceId>,
) -> impl Iterator<Item = &'a OccurrenceId> {
    std::iter::successors(parents.get(id), move |id| parents.get(*id)).take(parents.len())
}

fn reaches_into(
    operand: &Operand,
    holder: &OccurrenceId,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
) -> bool {
    let OperandContainer::Occurrence {
        occurrence,
        occurrence_path,
    } = &operand.container
    else {
        return false;
    };
    if ancestors(occurrence, parents).any(|id| id == holder) {
        return true;
    }
    let segments = std::iter::once(occurrence.as_str())
        .chain(occurrence_path.iter().map(String::as_str))
        .chain(operand.subelements.iter().map(String::as_str))
        .collect::<Vec<_>>();
    segments
        .iter()
        .position(|segment| {
            *segment == holder.as_str() || *segment == crate::tree::identity_segment(holder)
        })
        .is_some_and(|at| {
            at.checked_add(1_usize)
                .is_some_and(|next| next < segments.len())
        })
}

fn places_linked_design(occurrence: &Occurrence) -> bool {
    crate::xref::is_document_definition(&occurrence.prototype)
        || cadmpeg_f3d_native::ids::member_definition_key(occurrence.prototype.as_str()).is_some()
}

fn in_host_document(occurrence: &Occurrence) -> bool {
    cadmpeg_f3d_native::ids::member_key(occurrence.id.as_str()).is_none()
}

struct OriginPlacement<'a> {
    occurrence: Option<&'a OccurrenceId>,
    pose: Option<Transform>,
    assumed: bool,
    unposed: bool,
}

impl OriginPlacement<'_> {
    fn root() -> Self {
        Self {
            occurrence: None,
            pose: Some(Transform::identity()),
            assumed: false,
            unposed: false,
        }
    }
}

fn origin_placement<'a>(
    placements: &[(&'a OccurrenceId, Option<Transform>)],
    reached: &[Option<OccurrenceId>],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
) -> OriginPlacement<'a> {
    let first = match *placements {
        [] => return OriginPlacement::root(),
        [(_, pose)] => {
            return OriginPlacement {
                pose,
                unposed: pose.is_none(),
                ..OriginPlacement::root()
            }
        }
        [(first, _), ..] => first,
    };
    let holding = reached
        .iter()
        .flatten()
        .filter_map(|member| {
            ancestors(member, parents)
                .find_map(|id| placements.iter().position(|(placed, _)| *placed == id))
        })
        .collect::<BTreeSet<_>>();
    let held = holding.first().and_then(|&at| placements.get(at));
    if let (Some((occurrence, pose)), 1) = (held, holding.len()) {
        return OriginPlacement {
            occurrence: Some(*occurrence),
            pose: *pose,
            assumed: false,
            unposed: pose.is_none(),
        };
    }
    let unmoved = placements
        .iter()
        .find(|(_, pose)| pose.is_some_and(is_identity));
    OriginPlacement {
        occurrence: Some(unmoved.map_or(first, |(occurrence, _)| *occurrence)),
        pose: unmoved.and_then(|(_, pose)| *pose),
        assumed: true,
        unposed: false,
    }
}

fn charge_assumed_origin(
    scope_id: &str,
    occurrence: &OccurrenceId,
    posed: bool,
    losses: &mut Vec<LossNote>,
) {
    let outcome = if posed {
        "which has no displacement"
    } else {
        "which gives the other members no pose"
    };
    losses.push(F3dLossCode::AssemblyRigidGroupOriginUnplaced.note(format!(
        "Rigid group {scope_id} connects the origin of its component, which several occurrences place, and no single one of them holds other members of the group; the origin is assumed in {occurrence}, {outcome}"
    )));
}

struct ResolvedMember {
    occ_idx: Option<usize>,
    parent_world: Transform,
    member_world: Transform,
    locator: Transform,
    frame: Transform,
    anchor_explicit: bool,
    unplaced_identity: bool,
}

fn explicit_pose_native_refs<'a>(
    carriers: &'a [DesignComponentOccurrence],
    references: &'a [XrefReference],
    superseded: &BTreeSet<String>,
) -> BTreeSet<&'a str> {
    let mut set = BTreeSet::new();
    for carrier in carriers {
        let current = carrier.current_pose.is_some() && !superseded.contains(&carrier.id);
        if current || carrier.operation_pose.is_some() {
            set.insert(carrier.id.as_str());
        }
    }
    for reference in references {
        if reference.transform.is_some()
            || reference.current_pose.is_some()
            || reference.operation_pose.is_some()
            || !reference.contained_poses.is_empty()
            || !reference.owned_poses.is_empty()
        {
            set.insert(reference.id.as_str());
        }
    }
    set
}

fn reach_occurrence(children: &KeyedOccurrences<'_>, operand: &Operand) -> Option<OccurrenceId> {
    let OperandContainer::Occurrence {
        occurrence,
        occurrence_path,
    } = &operand.container
    else {
        return None;
    };
    let descent = children.descend(
        occurrence,
        occurrence_path.iter().chain(&operand.subelements),
    );
    (occurrence_path.len().checked_add(operand.subelements.len()) == Some(descent.consumed))
        .then(|| descent.occurrence.clone())
}

fn world_poses(
    tree: &InstanceTree,
    occurrences: &[Occurrence],
    idx: usize,
    scope_member: Option<&str>,
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Result<Option<(Transform, Transform)>, OwnerPoseError> {
    let mut member = None;
    if let Some(scope) = scope_member {
        member = tree.owners(idx).find(|&owner| {
            instance_scopes
                .get(&occurrences[owner].id)
                .is_some_and(|instance| instance == scope)
        });
        let in_member = cadmpeg_f3d_native::ids::member_key(occurrences[idx].id.as_str())
            .is_some_and(|key| {
                scope.strip_prefix(cadmpeg_f3d_native::ids::SCHEME_PREFIX) == Some(key)
            });
        if member.is_none() && !in_member {
            return Ok(None);
        }
    }
    let parent = tree.owner_world(occurrences, idx, member)?;
    let own = parent
        .compose(occurrences[idx].transform.unwrap_or_default())
        .map_err(|_| OwnerPoseError::NotFinite)?;
    Ok(Some((parent, own)))
}

fn agreed_group_frame(resolved: &[ResolvedMember]) -> Option<Transform> {
    let frames = |anchor: fn(&ResolvedMember) -> bool| {
        resolved
            .iter()
            .filter(move |member| anchor(member))
            .map(|member| member.frame)
            .collect::<Vec<_>>()
    };
    let mut anchor_frames = frames(|member| member.anchor_explicit);
    if anchor_frames.is_empty() {
        anchor_frames = frames(|member| is_identity(member.locator));
    }
    let &first = anchor_frames.first()?;
    anchor_frames
        .iter()
        .skip(1)
        .all(|&other| frames_agree(first, other))
        .then_some(first)
}

fn is_identity(transform: Transform) -> bool {
    frames_agree(transform, Transform::identity())
}

fn frames_agree(left: Transform, right: Transform) -> bool {
    left.agrees_with(right, POSE_TRANSLATION_MM, POSE_ROTATION)
}

#[cfg(test)]
mod tests;
