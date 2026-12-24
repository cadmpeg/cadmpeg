// SPDX-License-Identifier: Apache-2.0
//! Rigid-group member pose propagation into `Occurrence.transform`.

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
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_joint::{
    first_by_scope, Connector, Operand, OperandContainer, ScopeJoint,
};
use crate::records::xref::XrefReference;
use crate::tree::operand_keys::{KeyedOccurrences, OperandKeys};
use crate::tree::{pose_below, InstanceTree, OwnerPoseError};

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
///
/// A member whose pose cannot be computed keeps the pose that it has, is no
/// anchor, and is charged as `assembly.rigid-group-member-unplaced`.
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
    let tree = InstanceTree::new(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        instance_scopes,
    );
    let parents = tree.parent_ids(&ir.model.occurrences);
    let children =
        OperandKeys::new(&carriers, &references, &scopes).children(&ir.model.occurrences, &parents);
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
                    without_pose += 1;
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
                without_pose += 1;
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
                    without_pose += 1;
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
            );
            without_pose += unposed;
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
    for (scope_id, count) in unplaced {
        losses.push(
            F3dLossCode::AssemblyRigidGroupMemberUnplaced.note(format!(
                "{scope_id}: {count} member(s) of the rigid group have no computable pose, because their owners hold each other or a pose is not finite or has no inverse; they keep the pose that they have, and the group does not place them"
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
/// frame that more members share than any other, and the number of members whose
/// pose cannot be computed.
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
    tree: &InstanceTree,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    protected: &BTreeSet<OccurrenceId>,
    foreign: impl Fn(usize) -> bool,
) -> (Vec<(usize, Transform)>, usize) {
    let mut unposed = 0;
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
                    unposed += 1;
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
        return (Vec::new(), unposed);
    };
    let rivalled = ballot.iter().any(|vote| {
        !frames_agree(vote.frame, shared) && sharing(vote.frame).len() == members.len()
    });
    let anchored = ballot
        .iter()
        .any(|vote| vote.explicit && frames_agree(vote.frame, shared));
    if members.len() < 2 || rivalled || !anchored {
        return (Vec::new(), unposed);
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
            unposed += 1;
            continue;
        };
        targets.entry(carrier).or_default().push(local);
    }
    let targets = targets
        .into_iter()
        .filter(|(_, poses)| poses.iter().all(|pose| frames_agree(poses[0], *pose)))
        .map(|(carrier, poses)| (carrier, poses[0]))
        .collect();
    (targets, unposed)
}

/// For `member`, the occurrence at `idx` that `holder` holds: the pose of the
/// frame that `holder` is placed in, and the connector's frame in `holder`.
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

/// The placement, in the frame at `parent_world`, that brings a connector whose
/// frame in the placed object is `locator` to `frame`.
fn pose_in_frame(
    frame: Transform,
    parent_world: Transform,
    locator: Transform,
) -> Option<Transform> {
    let world = frame.compose(locator.try_inverse_affine().ok()?).ok()?;
    pose_below(parent_world, world).ok()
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
    /// Whether the world pose of the placement cannot be computed.
    unposed: bool,
}

impl OriginPlacement<'_> {
    /// The origin of a component without an occurrence.
    fn root() -> Self {
        Self {
            occurrence: None,
            pose: Some(Transform::identity()),
            assumed: false,
            unposed: false,
        }
    }
}

/// The placement of the component that owns a group, among its `placements` with
/// their world poses, `None` where the pose cannot be computed: the one that
/// holds the occurrences `reached` that the group connects. Where none or several
/// hold them, the first placement with the identity pose is assumed, or else the
/// first placement, which then gives the other members no pose.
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
    /// The connector's frame in world coordinates.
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
    (descent.consumed == occurrence_path.len() + operand.subelements.len())
        .then(|| descent.occurrence.clone())
}

/// The pose of the frame that the occurrence at `idx` is placed in, and the pose
/// of the occurrence, both relative to the archive member `scope_member`, or to
/// the root of the document. `None` for an occurrence outside the member.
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
        // The root of the member can be the top of the tree.
        let in_member = crate::ids::member_key(occurrences[idx].id.as_str())
            .is_some_and(|key| scope.strip_prefix(crate::ids::SCHEME_PREFIX) == Some(key));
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
