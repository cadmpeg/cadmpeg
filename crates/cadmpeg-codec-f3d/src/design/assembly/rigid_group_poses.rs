// SPDX-License-Identifier: Apache-2.0
//! Rigid-group member pose propagation into `Occurrence.transform`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::operand_keys::OperandKeys;
use super::{release_joint_placed, rigid_as_built_scope};
use crate::loss::F3dLossCode;
use crate::pose_agreement::transforms_agree;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_joint::{
    first_by_scope, Connector, Operand, OperandContainer, ScopeJoint,
};
use crate::records::xref::XrefReference;

const POSE_TRANSLATION_MM: f64 = 1.0e-4;
const POSE_ROTATION: f64 = 1.0e-7;

/// Derive `Occurrence.transform` for unplaced identity members of active Fusion
/// rigid groups from the group's agreed frame and each member's stored locator.
///
/// Explicit carriers (`current_pose`, `contained_poses`, `owned_poses`,
/// `operation_pose`, `XrefReference.transform`, `protected`, or an already
/// non-identity `Occurrence.transform`) take precedence and act as anchors. A
/// carrier in `superseded` has no `current_pose`: the record is older than the
/// present container of the occurrence.
///
/// A connector on the origin of the component that owns the group is an anchor
/// at the pose of that component ([`origin_placement`]). Where several
/// occurrences place the component, the connector of `joints` keeps the
/// occurrence. In a group of an archive member, that connector is no anchor.
///
/// Where the anchors disagree, the members that share a frame carry along each
/// member outside it ([`majority_targets`]).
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
    let scopes = namespace
        .arena_iter_as_for_decode::<DesignParameterScope>(ctx, "design_parameter_scopes")
        .collect::<Result<Vec<_>, _>>()?;
    let carriers = namespace
        .arena_iter_as_for_decode::<DesignComponentOccurrence>(ctx, "design_component_occurrences")
        .collect::<Result<Vec<_>, _>>()?;
    let references = namespace
        .arena_iter_as_for_decode::<XrefReference>(ctx, "xref_references")
        .collect::<Result<Vec<_>, _>>()?;

    let scope_owners = scopes
        .iter()
        .filter_map(|scope| Some((scope.id.as_str(), scope.product_owner.as_ref()?)))
        .collect::<HashMap<_, _>>();
    // Whether each group is active, by scope id.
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
    let keys = OperandKeys::new(&carriers, &references, &scopes);
    let parents = crate::tree::parent_ids_in_members(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        instance_scopes,
    );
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

    for (scope_id, scope_joints) in by_scope {
        let Some(&first) = primary.get(scope_id) else {
            continue;
        };
        if first.refused {
            continue;
        }
        let scope_member = crate::ids::member_key(scope_id)
            .map(|key| format!("{}{key}", crate::ids::SCHEME_PREFIX));
        let mut connectors: Vec<&Connector> = vec![&first.connectors[0], &first.connectors[1]];
        for member in scope_joints {
            if member.id != first.id {
                connectors.push(&member.connectors[1]);
            }
        }
        let reached = connectors
            .iter()
            .map(|connector| {
                reach_occurrence(&keys, &ir.model.occurrences, &parents, &connector.operand)
                    .filter(|_| !connector.names_origin())
            })
            .collect::<Vec<_>>();
        let origin = match scope_owners.get(scope_id) {
            Some(DesignScopeOwner::Component(owner)) => {
                let mut placements = Vec::new();
                for occurrence in &ir.model.occurrences {
                    if occurrence.prototype != *owner {
                        continue;
                    }
                    let Some(parent_world) = compose_parent_world(
                        &occurrence.id,
                        scope_member.as_deref(),
                        &parents,
                        &occ_index,
                        &ir.model.occurrences,
                        instance_scopes,
                    )?
                    else {
                        continue;
                    };
                    let world = parent_world
                        .compose(occurrence.transform.unwrap_or(identity))
                        .map_err(|_| {
                            CodecError::malformed("F3D rigid-group owner transform overflow")
                        })?;
                    placements.push((&occurrence.id, world));
                }
                origin_placement(&placements, &reached, &parents)
            }
            Some(DesignScopeOwner::Document) | None => OriginPlacement::root(),
        };
        let origin_pose = origin.pose.filter(|_| scope_member.is_none());
        if connectors.iter().any(|connector| connector.names_origin()) {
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
        let mut resolved = Vec::with_capacity(connectors.len());
        for (connector, occ_id) in connectors.iter().copied().zip(reached) {
            if connector.names_origin() {
                let Some(pose) = origin_pose else {
                    continue;
                };
                resolved.push(ResolvedMember {
                    occ_idx: None,
                    parent_world: identity,
                    member_world: pose,
                    locator: connector.frame,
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
            let Some(parent_world) = compose_parent_world(
                &occ_id,
                scope_member.as_deref(),
                &parents,
                &occ_index,
                &ir.model.occurrences,
                instance_scopes,
            )?
            else {
                continue;
            };
            let occ = &ir.model.occurrences[idx];
            let local = occ.transform.unwrap_or(identity);
            let member_world = parent_world.compose(local).map_err(|_| {
                CodecError::malformed("F3D rigid-group occurrence transform overflow")
            })?;
            let has_explicit = !is_identity(local)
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
                anchor_explicit: has_explicit,
                unplaced_identity: !has_explicit,
            });
        }

        let Some(group_frame) = agreed_group_frame(&resolved)? else {
            let foreign = |id: &OccurrenceId| {
                occ_index
                    .get(id)
                    .is_some_and(|&idx| places_linked_design(&ir.model.occurrences[idx]))
                    && (scope_member.is_none() || instance_scopes.get(id) != scope_member.as_ref())
            };
            for (idx, local) in
                majority_targets(ir, &resolved, &connectors, &parents, protected, foreign)?
            {
                moved.entry(idx).or_default().push((scope_id, local));
            }
            continue;
        };
        for member in resolved {
            let Some(idx) = member.occ_idx else {
                continue;
            };
            if !member.unplaced_identity {
                continue;
            }
            let Ok(inv_locator) = member.locator.try_inverse_affine() else {
                continue;
            };
            let Ok(inv_parent) = member.parent_world.try_inverse_affine() else {
                continue;
            };
            let target_world = group_frame
                .compose(inv_locator)
                .map_err(|_| CodecError::malformed("F3D rigid-group solved pose overflow"))?;
            let local = inv_parent
                .compose(target_world)
                .map_err(|_| CodecError::malformed("F3D rigid-group local pose overflow"))?;
            if !is_identity(local) {
                candidates.entry(idx).or_default().push(local);
            }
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
            continue;
        }
        if let Some(occ) = ir.model.occurrences.get_mut(idx) {
            if is_identity(occ.transform.unwrap_or(identity)) && !is_identity(first) {
                if crate::xref::is_document_definition(&occ.prototype) && in_host_document(occ) {
                    left_identity += 1;
                }
                occ.transform = Some(first);
                updated += 1;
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
            continue;
        }
        if let Some(occ) = ir.model.occurrences.get_mut(idx) {
            if is_identity(occ.transform.unwrap_or(identity))
                && places_linked_design(occ)
                && in_host_document(occ)
            {
                left_identity += 1;
            }
            occ.transform = Some(local);
            updated += 1;
            *assumed.entry(scope_id).or_default() += 1;
        }
    }
    for (scope_id, count) in assumed {
        losses.push(
            F3dLossCode::AssemblyRigidGroupMajorityAssumed.note(format!(
                "{scope_id}: {count} rigid-group member(s) store a pose outside the frame that the other members share; they are placed in the shared frame"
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

/// A connector of a group with the body that its locator follows.
struct Vote {
    /// The occurrence that carries the connector's object along, or `None` for
    /// the group's owner.
    carrier: Option<usize>,
    /// The world pose of the occurrence that holds `carrier`.
    parent_world: Transform,
    /// The connector's frame in `carrier`.
    locator: Transform,
    /// The connector's frame in world coordinates.
    frame: Transform,
    explicit: bool,
    /// Whether the pose of `carrier` is stated by an operation and `carrier`
    /// is the member itself, not a holder that a contained member carries.
    kept: bool,
}

/// The poses that the members of a group with disagreeing anchors take from the
/// frame that more members share than any other.
///
/// The sharing members number at least two and include an explicit anchor. A
/// linked design takes part through the connectors of its contained
/// occurrences, which carry their holder along. The holder's own connector
/// takes part only where the group names no contained occurrence, because its
/// locator dates from the insertion.
fn majority_targets(
    ir: &CadIr,
    resolved: &[ResolvedMember],
    connectors: &[&Connector],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    protected: &BTreeSet<OccurrenceId>,
    foreign: impl Fn(&OccurrenceId) -> bool,
) -> Result<Vec<(usize, Transform)>, CodecError> {
    let overflow = |_| CodecError::malformed("F3D rigid-group majority frame overflow");
    let direct = resolved
        .iter()
        .filter_map(|member| member.occ_idx)
        .map(|idx| &ir.model.occurrences[idx].id)
        .collect::<BTreeSet<_>>();
    let mut ballot = Vec::new();
    for member in resolved {
        let mut vote = Vote {
            carrier: member.occ_idx,
            parent_world: member.parent_world,
            locator: member.locator,
            frame: member
                .member_world
                .compose(member.locator)
                .map_err(overflow)?,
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
            let mut carrier = &occ.id;
            let mut inner = occ.transform.unwrap_or_default();
            for id in ancestors(&occ.id, parents) {
                let Some(at) = ir.model.occurrences.iter().position(|occ| &occ.id == id) else {
                    break;
                };
                let local = ir.model.occurrences[at].transform.unwrap_or_default();
                if !foreign(id) {
                    inner = local.compose(inner).map_err(overflow)?;
                    continue;
                }
                let Ok(inv_pose) = local.compose(inner).map_err(overflow)?.try_inverse_affine()
                else {
                    break;
                };
                carrier = id;
                vote.carrier = Some(at);
                vote.kept = false;
                vote.locator = inner.compose(member.locator).map_err(overflow)?;
                vote.parent_world = member.member_world.compose(inv_pose).map_err(overflow)?;
                break;
            }
            if ancestors(carrier, parents).any(|id| direct.contains(id) || foreign(id)) {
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
        return Ok(Vec::new());
    };
    let rivalled = ballot.iter().any(|vote| {
        !frames_agree(vote.frame, shared) && sharing(vote.frame).len() == members.len()
    });
    let anchored = ballot
        .iter()
        .any(|vote| vote.explicit && frames_agree(vote.frame, shared));
    if members.len() < 2 || rivalled || !anchored {
        return Ok(Vec::new());
    }
    let mut targets = BTreeMap::<usize, Vec<Transform>>::new();
    for vote in ballot {
        let Some(carrier) = vote.carrier else {
            continue;
        };
        if vote.kept || members.contains(&vote.carrier) {
            continue;
        }
        let (Ok(inv_locator), Ok(inv_parent)) = (
            vote.locator.try_inverse_affine(),
            vote.parent_world.try_inverse_affine(),
        ) else {
            continue;
        };
        let world = shared.compose(inv_locator).map_err(overflow)?;
        targets
            .entry(carrier)
            .or_default()
            .push(inv_parent.compose(world).map_err(overflow)?);
    }
    Ok(targets
        .into_iter()
        .filter(|(_, poses)| poses.iter().all(|pose| frames_agree(poses[0], *pose)))
        .map(|(carrier, poses)| (carrier, poses[0]))
        .collect())
}

/// The occurrences that hold `id`, innermost first.
fn ancestors<'a>(
    id: &'a OccurrenceId,
    parents: &'a BTreeMap<OccurrenceId, OccurrenceId>,
) -> impl Iterator<Item = &'a OccurrenceId> {
    std::iter::successors(parents.get(id), move |id| parents.get(*id)).take(parents.len())
}

/// Whether `operand` names an object inside `holder`.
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
        .is_some_and(|at| at + 1 < segments.len())
}

/// Whether `occurrence` places a linked design, before or after the archive
/// member that stores the design is merged.
fn places_linked_design(occurrence: &Occurrence) -> bool {
    crate::xref::is_document_definition(&occurrence.prototype)
        || crate::ids::member_definition_key(occurrence.prototype.as_str()).is_some()
}

/// Whether the host document holds `occurrence`. The host's note on
/// joint-placed occurrences does not count those of an archive member.
fn in_host_document(occurrence: &Occurrence) -> bool {
    crate::ids::member_key(occurrence.id.as_str()).is_none()
}

/// Where the origin of the component that owns a group stands.
struct OriginPlacement<'a> {
    /// The occurrence that places the component, where several do.
    occurrence: Option<&'a OccurrenceId>,
    /// Its world pose, where it gives the other members of the group a pose.
    pose: Option<Transform>,
    /// Whether no member of the group selects `occurrence`.
    assumed: bool,
}

impl OriginPlacement<'_> {
    /// The origin of a component without an occurrence.
    fn root() -> Self {
        Self {
            occurrence: None,
            pose: Some(Transform::identity()),
            assumed: false,
        }
    }
}

/// The placement of the component that owns a group, among its `placements` with
/// their world poses: the one that holds the occurrences `reached` that the group
/// connects. Where none or several hold them, the first placement with the
/// identity pose is assumed, or else the first placement, which then gives the
/// other members no pose.
fn origin_placement<'a>(
    placements: &[(&'a OccurrenceId, Transform)],
    reached: &[Option<OccurrenceId>],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
) -> OriginPlacement<'a> {
    let first = match *placements {
        [] => return OriginPlacement::root(),
        [(_, pose)] => {
            return OriginPlacement {
                pose: Some(pose),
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
            pose: Some(*pose),
            assumed: false,
        };
    }
    let unmoved = placements.iter().find(|(_, pose)| is_identity(*pose));
    OriginPlacement {
        occurrence: Some(unmoved.map_or(first, |(occurrence, _)| *occurrence)),
        pose: unmoved.map(|(_, pose)| *pose),
        assumed: true,
    }
}

/// Charge the group of `scope_id` for the assumed `occurrence` of its origin.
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

fn reach_occurrence(
    keys: &OperandKeys<'_>,
    occurrences: &[Occurrence],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    operand: &Operand,
) -> Option<OccurrenceId> {
    let OperandContainer::Occurrence {
        occurrence,
        occurrence_path,
    } = &operand.container
    else {
        return None;
    };
    let mut occurrence = occurrence.clone();
    let mut path = occurrence_path
        .iter()
        .chain(&operand.subelements)
        .cloned()
        .collect::<Vec<_>>();
    keys.descend(occurrences, parents, &mut occurrence, &mut path);
    path.is_empty().then_some(occurrence)
}

fn compose_parent_world(
    occ_id: &OccurrenceId,
    scope_member: Option<&str>,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    occ_index: &HashMap<&OccurrenceId, usize>,
    occurrences: &[Occurrence],
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Result<Option<Transform>, CodecError> {
    let mut chain = Vec::new();
    let mut at = occ_id;
    let mut in_scope = scope_member.is_none();
    while let Some(parent) = parents.get(at) {
        if chain.len() > occurrences.len() {
            return Err(CodecError::malformed("F3D rigid-group occurrence cycle"));
        }
        if let Some(expected_scope) = scope_member {
            if instance_scopes
                .get(parent)
                .is_some_and(|scope| scope == expected_scope)
            {
                in_scope = true;
                break;
            }
        }
        let Some(&idx) = occ_index.get(parent) else {
            return Ok(None);
        };
        chain.push(occurrences[idx].transform.unwrap_or_default());
        at = parent;
    }
    if !in_scope {
        // Fallback when `scope_member` root is already the top of `parents`.
        if let Some(expected_scope) = scope_member {
            let occ_scope = crate::ids::member_key(occ_id.as_str())
                .map(|key| format!("{}{key}", crate::ids::SCHEME_PREFIX));
            if occ_scope.as_deref() != Some(expected_scope) {
                return Ok(None);
            }
        }
    }
    chain
        .into_iter()
        .rev()
        .try_fold(Transform::identity(), |world, local| {
            world
                .compose(local)
                .map_err(|_| CodecError::malformed("F3D rigid-group parent transform overflow"))
        })
        .map(Some)
}

fn agreed_group_frame(resolved: &[ResolvedMember]) -> Result<Option<Transform>, CodecError> {
    let mut anchor_frames = resolved
        .iter()
        .filter(|member| member.anchor_explicit)
        .map(|member| member.member_world.compose(member.locator))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| CodecError::malformed("F3D rigid-group frame overflow"))?;
    if anchor_frames.is_empty() {
        anchor_frames = resolved
            .iter()
            .filter(|member| is_identity(member.locator))
            .map(|member| member.member_world.compose(member.locator))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| CodecError::malformed("F3D rigid-group frame overflow"))?;
    }
    let Some(&first) = anchor_frames.first() else {
        return Ok(None);
    };
    Ok(anchor_frames
        .iter()
        .skip(1)
        .all(|&other| frames_agree(first, other))
        .then_some(first))
}

fn is_identity(transform: Transform) -> bool {
    frames_agree(transform, Transform::identity())
}

fn frames_agree(left: Transform, right: Transform) -> bool {
    transforms_agree(left, right, POSE_TRANSLATION_MM, POSE_ROTATION)
}

#[cfg(test)]
mod tests;
