// SPDX-License-Identifier: Apache-2.0
//! Own component-path poses of the external occurrences of a document that merges no member.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::design::components::neutral_transform;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::scope_joint::ScopeJoint;
use crate::records::xref::{XrefOwnedPose, XrefReference};
use crate::xref::operation_pose::agree;
use crate::xref::{OccurrencePlacementFailure, XrefTable};
use crate::xref_compose::operation_pose::Projection;

/// The local owners of an instance, innermost first.
struct Owners {
    records: Vec<u64>,
    /// Whether every owner below the root occurrence has a record.
    complete: bool,
    /// The world pose of the innermost owner.
    world: Transform,
}

impl Owners {
    fn reached_by(&self, pose: &XrefOwnedPose) -> bool {
        crate::xref::owned_pose_reaches(pose, &self.records, self.complete)
    }
}

/// The instance tree of a document and the record of each local occurrence.
struct Tree<'a> {
    occurrences: &'a [Occurrence],
    index: BTreeMap<&'a OccurrenceId, usize>,
    parents: BTreeMap<OccurrenceId, OccurrenceId>,
    records: HashMap<String, u64>,
}

impl<'a> Tree<'a> {
    fn new(model: &'a Model, records: HashMap<String, u64>) -> Self {
        Self {
            occurrences: &model.occurrences,
            index: model
                .occurrences
                .iter()
                .enumerate()
                .map(|(position, occurrence)| (&occurrence.id, position))
                .collect(),
            parents: crate::tree::parent_ids(&model.product_definitions, &model.occurrences),
            records,
        }
    }

    fn owners(&self, instance: &OccurrenceId) -> Result<Owners, CodecError> {
        let mut owners = Owners {
            records: Vec::new(),
            complete: true,
            world: Transform::identity(),
        };
        let mut listed = true;
        let mut at = self.parents.get(instance);
        let mut steps = 0;
        while let Some(owner) = at.and_then(|id| self.index.get(id)) {
            steps += 1;
            if steps > self.occurrences.len() {
                return Err(CodecError::malformed("F3D occurrence owner cycle"));
            }
            let owner = &self.occurrences[*owner];
            owners.world = owner
                .transform
                .unwrap_or_default()
                .compose(owners.world)
                .map_err(|_| CodecError::malformed("F3D own pose owner overflow"))?;
            at = self.parents.get(&owner.id);
            let native_ref = owner.native_ref.as_ref();
            match native_ref.and_then(|id| self.records.get(id.as_str())) {
                Some(record) if listed => owners.records.push(*record),
                record => {
                    listed = false;
                    // The root occurrence has no record.
                    owners.complete &= record.is_none() && native_ref.is_none() && at.is_none();
                }
            }
        }
        Ok(owners)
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
/// two-element component path gives no pose.
pub(crate) fn place_with_rigid_groups(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    joints: &mut [ScopeJoint],
    (operations, superseded): (Projection, &BTreeSet<String>),
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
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
    })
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
    let parents = if placed.is_empty() {
        Vec::new()
    } else {
        parent_positions(&ir.model, instance_scopes)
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
            let owner = owner_pose(occurrences, &parents, own)?;
            Ok((own, owner, local_of(occurrences, own)))
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    place_groups(ir)?;
    for (own, owner, local) in before {
        let moved = owner_pose(&ir.model.occurrences, &parents, own)?;
        if moved == owner || local_of(&ir.model.occurrences, own) != local {
            continue;
        }
        let pose = owner
            .compose(local)
            .map_err(|_| CodecError::malformed("F3D own pose overflow"))?;
        let local = below(moved, pose)?;
        if let Some(occurrence) = ir.model.occurrences.get_mut(own.position) {
            occurrence.transform = Some(local);
        }
    }
    Ok(())
}

/// The position of the occurrence that holds each occurrence.
fn parent_positions(
    model: &Model,
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Vec<Option<usize>> {
    let index = model
        .occurrences
        .iter()
        .enumerate()
        .map(|(position, occurrence)| (&occurrence.id, position))
        .collect::<BTreeMap<_, _>>();
    let parents = crate::tree::parent_ids_in_members(
        &model.product_definitions,
        &model.occurrences,
        instance_scopes,
    );
    model
        .occurrences
        .iter()
        .map(|occurrence| index.get(parents.get(&occurrence.id)?).copied())
        .collect()
}

/// The pose of the owner of an instance in the frame of its stored pose.
fn owner_pose(
    occurrences: &[Occurrence],
    parents: &[Option<usize>],
    own: OwnPlaced,
) -> Result<Transform, CodecError> {
    let mut pose = Transform::identity();
    let mut at = own.position;
    for _ in 0..=occurrences.len() {
        let owner = parents.get(at).copied().flatten();
        let Some(owner) = owner.filter(|owner| Some(*owner) != own.frame) else {
            return Ok(pose);
        };
        pose = occurrences
            .get(owner)
            .and_then(|occurrence| occurrence.transform)
            .unwrap_or_default()
            .compose(pose)
            .map_err(|_| CodecError::malformed("F3D own pose owner overflow"))?;
        at = owner;
    }
    Err(CodecError::malformed("F3D occurrence owner cycle"))
}

fn below(owner: Transform, world: Transform) -> Result<Transform, CodecError> {
    owner
        .try_inverse_affine()
        .and_then(|inverse| inverse.compose(world))
        .map_err(|_| CodecError::malformed("F3D own pose is not invertible"))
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
    let tree = Tree::new(model, records);
    let mut bound = BTreeSet::new();
    let mut disagreeing = 0_usize;
    let mut posed = Vec::new();
    for (position, occurrence) in model.occurrences.iter().enumerate() {
        let native_ref = occurrence.native_ref.as_ref();
        let Some(reference) = native_ref.and_then(|id| references.get(id.as_str())) else {
            continue;
        };
        let owners = tree.owners(&occurrence.id)?;
        if at_chain_pose(reference, occurrence, &owners) {
            let chain = reference
                .owned_poses
                .iter()
                .position(|pose| crate::xref::owned_path_states_chain(&pose.frame_bytes));
            bound.extend(chain.map(|ordinal| (reference.id.as_str(), ordinal)));
        }
        let reaching = reference
            .owned_poses
            .iter()
            .enumerate()
            .filter(|(_, pose)| owners.reached_by(pose))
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
        let Some(&world) = poses.first() else {
            continue;
        };
        if !poses.iter().all(|pose| agree(*pose, world)) {
            disagreeing += 1;
            continue;
        }
        let lists_every_owner = owners.complete && most == Some(owners.records.len());
        posed.push((position, below(owners.world, world)?, lists_every_owner));
    }
    let own_poses = references
        .values()
        .map(|reference| reference.owned_poses.len())
        .sum::<usize>();
    let unbound = own_poses - bound.len();
    let count = posed.len();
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
    Ok(placed)
}

/// Whether an instance stands at the document root at the pose of its own path
/// with an owner chain, because its owner is not known.
fn at_chain_pose(reference: &XrefReference, instance: &Occurrence, owners: &Owners) -> bool {
    owners.complete
        && owners.records.is_empty()
        && super::stands_at_chain_pose(reference, instance.transform)
}

/// The compact legacy placements of `table` whose own component paths all name
/// owners and leave an instance at the insertion frame.
pub(crate) fn unreached_placements<'t>(
    model: &Model,
    table: &'t XrefTable,
    carriers: &[DesignComponentOccurrence],
) -> Result<Vec<&'t OccurrencePlacementFailure>, CodecError> {
    if table.path_posed.is_empty() {
        return Ok(Vec::new());
    }
    let records = carriers
        .iter()
        .map(|carrier| (carrier.id.clone(), u64::from(carrier.record_index)))
        .collect();
    let tree = Tree::new(model, records);
    let mut unreached = Vec::new();
    for (stream, failure) in &table.path_posed {
        let reference = table.references.iter().find(|reference| {
            reference.placement_source.as_ref().is_some_and(|source| {
                source.stream == *stream
                    && Some(source.carrier_record_index) == failure.carrier_record_index
            })
        });
        let Some(reference) = reference.filter(|reference| {
            reference.current_pose.is_none() && super::chain_poses(reference).next().is_some()
        }) else {
            continue;
        };
        for instance in model.occurrences.iter().filter(|instance| {
            let native_ref = instance.native_ref.as_ref();
            native_ref.is_some_and(|id| id.as_str() == reference.id)
        }) {
            let owners = tree.owners(&instance.id)?;
            let reached = reference
                .owned_poses
                .iter()
                .any(|pose| owners.reached_by(pose))
                || reference
                    .contained_poses
                    .iter()
                    .any(|pose| owners.records.starts_with(&pose.owner_record_indices));
            if !reached && !at_chain_pose(reference, instance, &owners) {
                unreached.push(failure);
                break;
            }
        }
    }
    Ok(unreached)
}
