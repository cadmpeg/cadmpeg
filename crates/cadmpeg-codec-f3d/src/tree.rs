// SPDX-License-Identifier: Apache-2.0
//! The placed instance tree of a design's occurrences.
//!
//! The decoder builds the tree expanded: the root definition places the
//! top-level occurrences, and a definition that more than one occurrence
//! places lists the child occurrences of each placement. A child's identity
//! extends its parent's ([`cadmpeg_f3d_native::ids::nested_occurrence_id`]), or, in an
//! archive, carries the scope of the member instance it belongs to, so the
//! parent of each child is recovered exactly. [`own_once`] then states the
//! tree as CADIR's products do (§8.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::arenas::home::EntityRewrite;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::{Transform, TransformError};
use cadmpeg_ir::ExternalDocument;

use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope_joint::{OperandContainer, ScopeJoint};
use cadmpeg_f3d_native::records::scene::{DisplayPose, SceneBinding};

pub(crate) mod operand_keys;
use operand_keys::{insert_key, KeyedChildren, Named, OperandKeys};

pub(crate) fn file_root_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

pub(crate) fn state_root_definition(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    if ctx.container_only() {
        return Ok(losses);
    }
    let design = match ir.native.own(token) {
        Some(namespace) => cadmpeg_f3d_native::native::iter_xref_designs(ctx, namespace)
            .next()
            .transpose()?,
        None => None,
    };
    let document = design.as_ref().map(crate::xref::document_identity);
    if let Some(root) =
        ir.state_root_definition(ctx, file_root_id(), ExternalDocument::default())?
    {
        let root_id = root.id.clone();
        retarget_meshes(&mut ir.model, &file_root_id(), &root_id);
        let root = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.id == root_id)
            .ok_or_else(|| CodecError::malformed("F3D root definition was not stated"))?;
        if let (Some(identity), Storage::File { document, .. }) = (document, &mut root.storage) {
            if let Err((kept, other)) =
                crate::xref::merge_identity_value(&mut document.document_id, identity.document_id)
            {
                losses.push(F3dLossCode::XrefLineageDisagrees.note(format!(
                    "file root lineage {:?} (manifest terminal) disagrees with design ordinal 0 lineage {:?}; the manifest terminal supplies the root lineage",
                    kept.as_str(),
                    other.as_str()
                )));
            }
            if let Err((kept, other)) =
                crate::xref::merge_identity_value(&mut document.version, identity.version)
            {
                losses.push(F3dLossCode::XrefLineageDisagrees.note(format!(
                    "file root version {:?} (manifest terminal) disagrees with design ordinal 0 version {:?}; the manifest terminal supplies the root version",
                    kept.as_str(),
                    other.as_str()
                )));
            }
        }
    }
    Ok(losses)
}

pub(crate) fn retarget_meshes(
    model: &mut Model,
    from: &ProductDefinitionId,
    to: &ProductDefinitionId,
) {
    if from == to {
        return;
    }
    for mesh in &mut model.tessellations {
        if let cadmpeg_ir::tessellation::Meshed::Definition { definition, .. } = &mut mesh.of {
            if definition == from {
                *definition = to.clone();
            }
        }
    }
}

pub(crate) fn file_root(model: &mut Model) -> &mut ProductDefinition {
    let id = file_root_id();
    let position = match model
        .product_definitions
        .iter()
        .position(|definition| definition.id == id)
    {
        Some(position) => position,
        None => {
            let position = model.product_definitions.len();
            model
                .product_definitions
                .push(ProductDefinition::root(id, ExternalDocument::default()));
            position
        }
    };
    &mut model.product_definitions[position]
}

pub(crate) fn place_top_level(model: &mut Model, occurrence: OccurrenceId) {
    let root = file_root(model);
    if !root.occurrences.contains(&occurrence) {
        root.occurrences.push(occurrence);
    }
}

pub(crate) fn place_in_if_new(
    definition: &mut ProductDefinition,
    occurrence: OccurrenceId,
    is_new: impl FnOnce(&ProductDefinition, &OccurrenceId) -> bool,
) -> bool {
    if is_new(definition, &occurrence) {
        definition.occurrences.push(occurrence);
        true
    } else {
        false
    }
}

pub(crate) fn place_in(model: &mut Model, owner: &ProductDefinitionId, occurrence: OccurrenceId) {
    if let Some(definition) = model
        .product_definitions
        .iter_mut()
        .find(|definition| &definition.id == owner)
    {
        place_in_if_new(definition, occurrence, |definition, occurrence| {
            !definition.occurrences.contains(occurrence)
        });
    }
}

pub(crate) fn place_under(
    model: &mut Model,
    parent: Option<&OccurrenceId>,
    child: OccurrenceId,
) -> Option<LossNote> {
    let owner = parent.and_then(|parent| {
        model
            .occurrences
            .iter()
            .find(|occurrence| &occurrence.id == parent)
            .map(|occurrence| occurrence.prototype.clone())
    });
    match owner {
        Some(owner) => {
            place_in(model, &owner, child);
            None
        }
        None => {
            let loss = parent.map(|parent| {
                F3dLossCode::LocalOccurrenceOwnerUnbound.note(format!(
                    "occurrence {} names absent parent {}; placed at the top level",
                    child.as_str(),
                    parent.as_str()
                ))
            });
            place_top_level(model, child);
            loss
        }
    }
}

pub(crate) struct Projected {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    pub(crate) placements: Vec<(OccurrenceId, Option<OccurrenceId>)>,
}

pub(crate) fn assemble(
    model: &mut Model,
    local: Projected,
    external: Option<crate::xref::ExternalOccurrenceProjection>,
) -> Vec<LossNote> {
    let (external, mut losses) = match external {
        Some(external) => (
            Projected {
                definitions: external.definitions,
                occurrences: external.occurrences,
                placements: external.placements,
            },
            external.losses,
        ),
        None => (
            Projected {
                definitions: Vec::new(),
                occurrences: Vec::new(),
                placements: Vec::new(),
            },
            Vec::new(),
        ),
    };
    model.product_definitions.extend(external.definitions);
    model.occurrences.extend(external.occurrences);
    model.product_definitions.extend(local.definitions);
    model.occurrences.extend(local.occurrences);
    let (top, nested): (Vec<_>, Vec<_>) = external
        .placements
        .into_iter()
        .partition(|(_, parent)| parent.is_none());
    for (occurrence, parent) in top.into_iter().chain(local.placements).chain(nested) {
        losses.extend(place_under(model, parent.as_ref(), occurrence));
    }
    losses
}

pub(crate) fn is_top_level(definitions: &[ProductDefinition], occurrence: &OccurrenceId) -> bool {
    cadmpeg_ir::products::owner(definitions, occurrence).is_none_or(ProductDefinition::is_root)
}

fn owners(definitions: &[ProductDefinition]) -> HashMap<&OccurrenceId, &ProductDefinition> {
    let mut owners = HashMap::new();
    for definition in definitions {
        for child in &definition.occurrences {
            owners.entry(child).or_insert(definition);
        }
    }
    owners
}

fn placement_of(
    child: &OccurrenceId,
    candidates: &[usize],
    occurrences: &[Occurrence],
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Option<usize> {
    if let [only] = candidates {
        return Some(*only);
    }
    let id = |candidate: usize| &occurrences[candidate].id;
    let extended = candidates
        .iter()
        .copied()
        .filter(|&candidate| extends(child, id(candidate)))
        .max_by_key(|&candidate| id(candidate).as_str().len());
    if extended.is_some() {
        return extended;
    }
    let scope = instance_scope(child.as_str())?;
    let mut matching =
        candidates
            .iter()
            .copied()
            .filter(|&candidate| match instance_scopes.get(id(candidate)) {
                Some(instance) => instance == scope,
                None => instance_scope(id(candidate).as_str()) == Some(scope),
            });
    match (matching.next(), matching.next()) {
        (Some(placement), None) => Some(placement),
        _ => None,
    }
}

pub(crate) struct InstanceTree {
    parents: Vec<Option<usize>>,
}

impl InstanceTree {
    pub(crate) fn new(
        definitions: &[ProductDefinition],
        occurrences: &[Occurrence],
        instance_scopes: &BTreeMap<OccurrenceId, String>,
    ) -> Self {
        let owners = owners(definitions);
        let (definition_at, placements) = definition_placements(definitions, occurrences);
        let parents = occurrences
            .iter()
            .map(|occurrence| {
                let owner = owners
                    .get(&occurrence.id)
                    .filter(|owner| !owner.is_root())?;
                placement_of(
                    &occurrence.id,
                    placements.get(*definition_at.get(owner.id.as_str())?)?,
                    occurrences,
                    instance_scopes,
                )
            })
            .collect();
        Self { parents }
    }

    pub(crate) fn parent_ids(
        &self,
        occurrences: &[Occurrence],
    ) -> BTreeMap<OccurrenceId, OccurrenceId> {
        occurrences
            .iter()
            .zip(&self.parents)
            .filter_map(|(occurrence, parent)| {
                Some((
                    occurrence.id.clone(),
                    occurrences.get((*parent)?)?.id.clone(),
                ))
            })
            .collect()
    }

    pub(crate) fn parent(&self, position: usize) -> Option<usize> {
        self.parents.get(position).copied().flatten()
    }

    pub(crate) fn owners(&self, position: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent(position), |&owner| self.parent(owner))
            .take(self.parents.len())
    }

    /// The owners of an occurrence, innermost first, where they end.
    pub(crate) fn owner_chain(
        &self,
        position: usize,
    ) -> Result<impl Iterator<Item = usize> + '_, OwnerPoseError> {
        if self.parents.len() == self.owners(position).count() {
            return Err(OwnerPoseError::Cycle);
        }
        Ok(self.owners(position))
    }

    pub(crate) fn owner_records<T>(
        &self,
        occurrences: &[Occurrence],
        position: usize,
        outer: Option<usize>,
        record: impl Fn(&Occurrence) -> Option<T>,
    ) -> Result<OwnerRecords<T>, OwnerPoseError> {
        let mut owners = self
            .owner_chain(position)?
            .take_while(|&owner| Some(owner) != outer)
            .filter_map(|owner| occurrences.get(owner));
        let mut records = Vec::new();
        let complete = loop {
            let Some(owner) = owners.next() else {
                break true;
            };
            match record(owner) {
                Some(record) => records.push(record),
                None => break owner.native_ref.is_none() && owners.next().is_none(),
            }
        };
        Ok(OwnerRecords { records, complete })
    }

    pub(crate) fn owner_world(
        &self,
        occurrences: &[Occurrence],
        position: usize,
        outer: Option<usize>,
    ) -> Result<Transform, OwnerPoseError> {
        let chain = (self.owner_chain(position)?)
            .take_while(|&owner| Some(owner) != outer)
            .map(|owner| {
                (occurrences.get(owner))
                    .and_then(|occurrence| occurrence.transform)
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>();
        world_pose(&chain)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnerRecords<T> {
    pub(crate) records: Vec<T>,
    pub(crate) complete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerPoseError {
    Cycle,
    NotFinite,
    NotInvertible,
}

impl From<OwnerPoseError> for CodecError {
    fn from(error: OwnerPoseError) -> Self {
        Self::malformed(match error {
            OwnerPoseError::Cycle => "F3D occurrence owner cycle",
            OwnerPoseError::NotFinite => "F3D occurrence owner pose is not finite",
            OwnerPoseError::NotInvertible => "F3D occurrence owner pose is not invertible",
        })
    }
}

pub(crate) fn world_pose(chain: &[Transform]) -> Result<Transform, OwnerPoseError> {
    chain
        .iter()
        .rev()
        .try_fold(Transform::identity(), |world, &local| world.compose(local))
        .map_err(|_| OwnerPoseError::NotFinite)
}

pub(crate) fn pose_below(owner: Transform, pose: Transform) -> Result<Transform, OwnerPoseError> {
    owner
        .try_inverse_affine()
        .and_then(|inverse| inverse.compose(pose))
        .map_err(|error| match error {
            TransformError::NonFinite => OwnerPoseError::NotFinite,
            _ => OwnerPoseError::NotInvertible,
        })
}

pub(crate) fn parent_ids(
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
) -> BTreeMap<OccurrenceId, OccurrenceId> {
    InstanceTree::new(definitions, occurrences, &BTreeMap::new()).parent_ids(occurrences)
}

pub(crate) fn identity_segment(identity: &OccurrenceId) -> &str {
    identity
        .as_str()
        .rsplit(['#', ':'])
        .next()
        .unwrap_or_default()
}

fn extends(child: &OccurrenceId, parent: &OccurrenceId) -> bool {
    child
        .as_str()
        .strip_prefix(parent.as_str())
        .is_some_and(|rest| rest.starts_with(':'))
}

fn belongs_to_placement<T: PartialEq + Copy>(
    assigned: Option<T>,
    placement: T,
    first: Option<T>,
) -> bool {
    assigned.or(first).is_none_or(|parent| parent == placement)
}

fn instance_scope(id: &str) -> Option<&str> {
    let key = cadmpeg_f3d_native::ids::member_key(id)?;
    let end = cadmpeg_f3d_native::ids::SCHEME_PREFIX
        .len()
        .checked_add(key.len())?;
    id.get(..end)
}

pub(crate) fn is_root_component_occurrence(occurrence: &Occurrence) -> bool {
    let Some((_, key)) = occurrence.id.as_str().split_once('#') else {
        return false;
    };
    let root_key = key.starts_with("root-")
        || key.split_once(':').is_some_and(|(stream, rest)| {
            stream.starts_with("stream") && rest.starts_with("root-")
        });
    root_key
        && occurrence.native_ref.is_none()
        && occurrence
            .transform
            .is_none_or(|transform| transform.rows() == Transform::identity().rows())
}

struct Node {
    occurrence: usize,
    parent: Option<usize>,
    owner: usize,
    canonical: usize,
    transparent: bool,
}

pub(crate) struct Owned {
    pub(crate) losses: Vec<LossNote>,
    pub(crate) folded: HashMap<String, String>,
    /// The stated identity of each occurrence and definition that took another.
    pub(crate) renamed: HashMap<String, String>,
}

#[derive(Default)]
struct OwnLosses {
    partial: NamedRecords,
    shared_references: usize,
    shared_names: NamedRecords,
}

fn definition_placements<'a>(
    definitions: &'a [ProductDefinition],
    occurrences: &[Occurrence],
) -> (HashMap<&'a str, usize>, Vec<Vec<usize>>) {
    let definition_at = definitions
        .iter()
        .enumerate()
        .map(|(index, definition)| (definition.id.as_str(), index))
        .collect::<HashMap<_, _>>();
    let mut placements = vec![Vec::new(); definitions.len()];
    for (index, occurrence) in occurrences.iter().enumerate() {
        if let Some(&definition) = definition_at.get(occurrence.prototype.as_str()) {
            placements[definition].push(index);
        }
    }
    (definition_at, placements)
}

fn assigned_placements(
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
    placements: &[Vec<usize>],
    instance_scopes: &BTreeMap<OccurrenceId, String>,
    mut occurrence_index: impl FnMut(&str) -> Option<usize>,
    mut insert: impl FnMut(usize, usize),
) {
    for (definition, row) in definitions.iter().enumerate() {
        if placements[definition].len() < 2 {
            continue;
        }
        for child in &row.occurrences {
            let Some(child) = occurrence_index(child.as_str()) else {
                continue;
            };
            if let Some(placement) = placement_of(
                &occurrences[child].id,
                &placements[definition],
                occurrences,
                instance_scopes,
            ) {
                insert(child, placement);
            }
        }
    }
}

pub(crate) fn own_once(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    joints: &mut Vec<ScopeJoint>,
    scopes: &mut [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Result<Owned, CodecError> {
    let model = &ir.model;
    let roots = model
        .product_definitions
        .iter()
        .enumerate()
        .filter(|(_, definition)| definition.is_root())
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if roots.is_empty() {
        let losses = if model.occurrences.is_empty() {
            Vec::new()
        } else {
            vec![F3dLossCode::RootInstanceDefinitionUnbound.note(
                "occurrences exist without a root product definition; repeated owners were not folded",
            )]
        };
        return Ok(Owned {
            losses,
            folded: HashMap::new(),
            renamed: HashMap::new(),
        });
    }
    let definitions = &model.product_definitions;
    let occurrences = &model.occurrences;
    let occurrence_at = occurrences
        .iter()
        .enumerate()
        .map(|(index, occurrence)| (occurrence.id.as_str(), index))
        .collect::<HashMap<_, _>>();
    let (definition_at, placements) = definition_placements(definitions, occurrences);

    let folds = folds(
        definitions,
        occurrences,
        &occurrence_at,
        &definition_at,
        &placements,
    );
    let transparent = folds
        .values()
        .flat_map(|(_, rooted)| rooted)
        .copied()
        .collect::<BTreeSet<_>>();

    let mut assigned = std::collections::HashMap::<
        usize,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >::default();
    assigned_placements(
        definitions,
        occurrences,
        &placements,
        instance_scopes,
        |id| occurrence_at.get(id).copied(),
        |child, placement| {
            assigned.insert(child, placement);
        },
    );

    let mut nodes = Vec::<Node>::new();
    let mut visited = vec![false; occurrences.len()];
    let mut first_placement = std::collections::HashMap::<
        usize,
        Option<usize>,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >::default();
    let mut canonical_children = BTreeMap::<usize, Vec<usize>>::new();
    let mut by_relative = HashMap::<(usize, String), usize>::new();
    let mut identities = std::collections::HashMap::<
        usize,
        OccurrenceId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >::default();
    let mut used = BTreeSet::<OccurrenceId>::new();
    let mut losses = OwnLosses::default();
    let mut stack = Vec::new();
    for &root in roots.iter().rev() {
        for child in definitions[root].occurrences.iter().rev() {
            if let Some(&child) = occurrence_at.get(child.as_str()) {
                stack.push((child, None, root));
            }
        }
    }
    while let Some((occurrence, parent, owner)) = stack.pop() {
        if std::mem::replace(&mut visited[occurrence], true) {
            continue;
        }
        let node = nodes.len();
        let placement = parent.map(|parent: usize| nodes[parent].occurrence);
        let relative = relative_key(&occurrences[occurrence], placement.map(|p| &occurrences[p]));
        let first = *first_placement.entry(owner).or_insert(placement);
        let canonical = if first == placement {
            None
        } else {
            let found = by_relative.get(&(owner, relative.clone())).copied();
            if found.is_none() {
                losses.partial.push(occurrences[occurrence].id.as_str());
            }
            found
        };
        let canonical = match canonical {
            Some(canonical) => canonical,
            None => {
                by_relative.insert((owner, relative), node);
                canonical_children.entry(owner).or_default().push(node);
                let mut identity =
                    own_identity(&occurrences[occurrence], placement.map(|p| &occurrences[p]))?;
                if !used.insert(identity.clone()) {
                    identity = occurrences[occurrence].id.clone();
                    used.insert(identity.clone());
                }
                identities.insert(node, identity);
                node
            }
        };
        nodes.push(Node {
            occurrence,
            parent,
            owner,
            canonical,
            transparent: transparent.contains(&occurrence),
        });
        let Some(&prototype) = definition_at.get(occurrences[occurrence].prototype.as_str()) else {
            continue;
        };
        let several = placements[prototype].len() > 1;
        let first = first_placement.get(&prototype).copied().flatten();
        for child in definitions[prototype].occurrences.iter().rev() {
            let Some(&child) = occurrence_at.get(child.as_str()) else {
                continue;
            };
            let belongs =
                !several || belongs_to_placement(assigned.get(&child).copied(), occurrence, first);
            if belongs && !visited[child] {
                stack.push((child, Some(node), prototype));
            }
        }
    }

    let mut instances = BTreeMap::<usize, Vec<usize>>::new();
    for (index, node) in nodes.iter().enumerate() {
        instances.entry(node.canonical).or_default().push(index);
    }
    let folded_into = folds
        .iter()
        .map(|(&from, (into, _))| (from, *into))
        .collect::<BTreeMap<_, _>>();
    // A fold states the component's id, except where the file definition is
    // an archive member's: its key qualifies every record of the member (§2.2).
    let folded_id = folds
        .iter()
        .flat_map(|(&from, &(into, _))| {
            let kept =
                if cadmpeg_f3d_native::ids::member_definition_key(definitions[from].id.as_str())
                    .is_some()
                {
                    from
                } else {
                    into
                };
            [(from, kept), (into, kept)]
        })
        .collect::<BTreeMap<_, _>>();
    let definition_id = |index: usize| -> ProductDefinitionId {
        definitions[folded_id.get(&index).copied().unwrap_or(index)]
            .id
            .clone()
    };

    let mut stated = Vec::<Occurrence>::new();
    let mut stated_at = std::collections::HashMap::<
        usize,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >::default();
    for (&canonical, members) in &instances {
        let node = &nodes[canonical];
        if node.transparent {
            continue;
        }
        let source = &occurrences[node.occurrence];
        let mut occurrence = source.clone();
        occurrence.id = identities[&canonical].clone();
        if let Some(&prototype) = definition_at.get(source.prototype.as_str()) {
            occurrence.prototype = definition_id(prototype);
        }
        let values = members
            .iter()
            .map(|member| &occurrences[nodes[*member].occurrence])
            .collect::<Vec<_>>();
        occurrence.visible = common(values.iter().map(|value| value.visible));
        occurrence.suppressed = common(values.iter().map(|value| value.suppressed));
        occurrence.overrides.clear();
        stated_at.insert(canonical, stated.len());
        stated.push(occurrence);
    }

    let mut overrides = BTreeMap::<usize, Vec<NestedOverride>>::new();
    for (index, node) in nodes.iter().enumerate() {
        if node.transparent {
            continue;
        }
        let Some(&base) = stated_at.get(&node.canonical) else {
            continue;
        };
        let base = &stated[base];
        let value = &occurrences[node.occurrence];
        let transform = value.transform.filter(|transform| {
            index != node.canonical && !same_placement(base.transform, *transform)
        });
        let visible = value.visible.filter(|_| value.visible != base.visible);
        let suppressed = value
            .suppressed
            .filter(|_| value.suppressed != base.suppressed);
        if transform.is_none() && visible.is_none() && suppressed.is_none() {
            continue;
        }
        let mut chain = Vec::new();
        let mut current = Some(index);
        while let Some(at) = current {
            if !nodes[at].transparent {
                chain.push(nodes[at].canonical);
            }
            current = nodes[at].parent;
        }
        let Some((&top, path)) = chain.split_last() else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        let path = path
            .iter()
            .rev()
            .map(|step| identities[step].clone())
            .collect::<OccurrencePath>();
        let entries = overrides.entry(top).or_default();
        let position = match entries.iter().position(|entry| entry.path == path) {
            Some(position) => position,
            None => {
                let position = entries.len();
                entries.push(NestedOverride::new(path));
                position
            }
        };
        let entry = &mut entries[position];
        entry.transform = entry.transform.or(transform);
        entry.visible = entry.visible.or(visible);
        entry.suppressed = entry.suppressed.or(suppressed);
    }
    for (top, entries) in overrides {
        if let Some(&at) = stated_at.get(&top) {
            stated[at].overrides = entries;
        }
    }

    let listed = |owner: usize| -> Vec<OccurrenceId> {
        let mut out = Vec::new();
        let mut pending = canonical_children
            .get(&owner)
            .into_iter()
            .flatten()
            .rev()
            .copied()
            .collect::<Vec<_>>();
        while let Some(node) = pending.pop() {
            if nodes[node].transparent {
                let prototype = definition_at
                    .get(occurrences[nodes[node].occurrence].prototype.as_str())
                    .copied();
                pending.extend(
                    prototype
                        .and_then(|prototype| canonical_children.get(&prototype))
                        .into_iter()
                        .flatten()
                        .rev()
                        .copied(),
                );
            } else {
                out.push(identities[&node].clone());
            }
        }
        out
    };
    let reached_owners = nodes.iter().map(|node| node.owner).collect::<BTreeSet<_>>();
    let mut identity_map = HashMap::<String, String>::new();
    let mut shared = BTreeSet::<String>::new();
    for node in nodes.iter().filter(|node| !node.transparent) {
        let from = occurrences[node.occurrence].id.as_str();
        let to = identities[&node.canonical].as_str();
        if instances[&node.canonical].len() > 1 {
            shared.insert(from.to_owned());
        }
        if from != to {
            identity_map.insert(from.to_owned(), to.to_owned());
        }
    }
    let mut folded = HashMap::new();
    for (&from, &(into, _)) in &folds {
        let (lost, kept) = if folded_id[&from] == from {
            (into, from)
        } else {
            (from, into)
        };
        folded.insert(
            definitions[lost].id.as_str().to_owned(),
            definitions[kept].id.as_str().to_owned(),
        );
    }
    identity_map.extend(
        folded
            .iter()
            .map(|(lost, kept)| (lost.clone(), kept.clone())),
    );
    let mut ambiguous_scope_placements = Vec::new();
    for scope in scopes {
        let Some(placed) = &mut scope.placed_occurrences else {
            continue;
        };
        let mapped = placed
            .occurrences
            .iter()
            .map(|id| {
                identity_map.get(id.as_str()).map_or_else(
                    || Ok(id.clone()),
                    |target| OccurrenceId::mint(target.clone()).map_err(CodecError::malformed),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        if mapped.iter().collect::<BTreeSet<_>>().len() != mapped.len() {
            ambiguous_scope_placements.push(scope.id.clone());
            continue;
        }
        let seed = placed
            .mirror_seed
            .as_ref()
            .and_then(|seed| identity_map.get(seed.as_str()))
            .map(|target| OccurrenceId::mint(target.clone()).map_err(CodecError::malformed))
            .transpose()?;
        if mapped != placed.occurrences || seed.is_some() {
            placed.occurrences = mapped;
            if seed.is_some() {
                placed.mirror_seed = seed;
            }
        }
    }
    let renamed = |id: &str| identity_map.get(id).map_or(id, String::as_str).to_owned();

    let mut product_definitions = Vec::with_capacity(definitions.len());
    for (index, definition) in definitions.iter().enumerate() {
        if folded_into.contains_key(&index) {
            continue;
        }
        let mut definition = definition.clone();
        if let Some((&from, _)) = folds.iter().find(|(_, (into, _))| *into == index) {
            let placing = &definitions[from];
            definition.id = definition_id(from);
            definition.storage = placing.storage.clone();
            if definition.label.is_none() {
                definition.label.clone_from(&placing.label);
            }
            if definition.native_ref.is_none() {
                definition.native_ref.clone_from(&placing.native_ref);
            }
            for body in &placing.bodies {
                if !definition.bodies.contains(body) {
                    definition.bodies.push(body.clone());
                }
            }
            definition.occurrences = listed(from);
        } else if reached_owners.contains(&index) {
            definition.occurrences = listed(index);
        } else {
            for occurrence in &mut definition.occurrences {
                *occurrence = mint(renamed(occurrence.as_str()))?;
            }
        }
        product_definitions.push(definition);
    }
    let reached = nodes
        .iter()
        .map(|node| node.occurrence)
        .collect::<BTreeSet<_>>();
    let listed_by_reached = definitions
        .iter()
        .enumerate()
        .filter(|(index, _)| reached_owners.contains(index) || folded_into.contains_key(index))
        .flat_map(|(_, definition)| &definition.occurrences)
        .map(OccurrenceId::as_str)
        .collect::<BTreeSet<_>>();
    for (index, occurrence) in occurrences.iter().enumerate() {
        if reached.contains(&index) || listed_by_reached.contains(occurrence.id.as_str()) {
            continue;
        }
        let mut occurrence = occurrence.clone();
        occurrence.prototype = ProductDefinitionId::mint(renamed(occurrence.prototype.as_str()))
            .map_err(|error| CodecError::malformed(error.to_string()))?;
        stated.push(occurrence);
    }

    if !joints.is_empty() {
        let mut carriers = Vec::new();
        let mut references = Vec::new();
        let mut inserts = Vec::new();
        if let Some(namespace) = ir.native.own(token) {
            carriers = cadmpeg_f3d_native::native::iter_component_occurrences(ctx, namespace)
                .collect::<Result<_, _>>()?;
            references = cadmpeg_f3d_native::native::iter_xref_references(ctx, namespace)
                .collect::<Result<_, _>>()?;
            for scope in cadmpeg_f3d_native::native::iter_parameter_scopes(ctx, namespace) {
                let scope = scope?;
                if insert_key(&scope).is_some() {
                    inserts.push(scope);
                }
            }
        }
        let native_keys = OperandKeys::new(&carriers, &references, &inserts).among(occurrences);
        let native_key = |at: usize| {
            let source = &occurrences[nodes[at].occurrence];
            source
                .native_ref
                .as_ref()
                .and_then(|id| native_keys.key(id.as_str()))
                .map(str::to_owned)
                .or_else(|| {
                    let parent = nodes[at].parent.map(|p| &occurrences[nodes[p].occurrence]);
                    let relative = relative_key(source, parent);
                    let key = relative.strip_prefix(':').unwrap_or(&relative);
                    (source.native_ref.is_none() && !key.contains([':', '#']))
                        .then(|| key.to_owned())
                })
        };
        let mut keyed = KeyedChildren::new();
        for &at in instances.keys().filter(|&&at| !nodes[at].transparent) {
            if let Some(key) = native_key(at) {
                keyed.insert(definition_id(nodes[at].owner), &key, &identities[&at]);
            }
        }
        let mut selections = HashMap::new();
        for (index, node) in nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| !node.transparent)
        {
            let mut chain = Vec::new();
            let mut current = Some(index);
            while let Some(at) = current {
                if !nodes[at].transparent {
                    chain.push(at);
                }
                current = nodes[at].parent;
            }
            let Some(top) = chain.pop() else { continue };
            if chain.is_empty() || instances[&nodes[top].canonical].len() != 1 {
                continue;
            }
            let keys = chain
                .into_iter()
                .rev()
                .map(|at| {
                    let key = native_key(nodes[at].canonical)?;
                    let identity = &identities[&nodes[at].canonical];
                    let named = keyed.step(&definition_id(nodes[at].owner), &key);
                    (named == Some(Named::Child(identity)))
                        .then(|| identity_segment(identity).to_owned())
                })
                .collect::<Option<Vec<_>>>();
            if let Some(keys) = keys {
                selections.insert(
                    occurrences[node.occurrence].id.clone(),
                    (occurrences[nodes[top].occurrence].id.clone(), keys),
                );
            }
        }
        for container in joints
            .iter_mut()
            .flat_map(|joint| &mut joint.connectors)
            .flat_map(|connector| {
                std::iter::once(&mut connector.operand.container).chain(connector.origin.as_mut())
            })
        {
            if let OperandContainer::Occurrence {
                occurrence,
                occurrence_path,
            } = container
            {
                if let Some((top, keys)) = selections.get(occurrence) {
                    let mut path = keys.clone();
                    path.append(occurrence_path);
                    *occurrence = top.clone();
                    *occurrence_path = path;
                }
            }
        }
    }

    let mut rewrite = SharedIdentities {
        ctx,
        map: &identity_map,
        shared: &shared,
        count: 0,
        named: BTreeSet::new(),
    };
    let mut old = std::mem::take(&mut ir.model);
    old.product_definitions.clear();
    old.occurrences.clear();
    let mut placed_bindings = Vec::new();
    for (position, binding) in std::mem::take(&mut old.appearance_bindings)
        .into_iter()
        .enumerate()
    {
        if binding.target.path.is_some() {
            placed_bindings.push((position, binding));
        } else {
            old.appearance_bindings.push(binding);
        }
    }
    ir.model.extend_rewritten(old, &mut rewrite)?;
    let shared_references = (rewrite.count, rewrite.named.clone());
    for (position, binding) in placed_bindings {
        let binding = rewrite.rewrite(binding)?;
        ir.model.appearance_bindings.insert(position, binding);
    }
    (rewrite.count, rewrite.named) = shared_references;
    *joints = std::mem::take(joints)
        .into_iter()
        .map(|joint| rewrite.rewrite(joint))
        .collect::<Result<_, _>>()?;
    losses.shared_references = rewrite.count;
    losses.shared_names = rewrite.named.iter().copied().collect();
    rename_bound(ctx, token, ir, &identity_map)?;
    ir.model.product_definitions = product_definitions;
    ir.model.occurrences = stated;

    if identity_map.keys().any(|id| !folded.contains_key(id)) && ir.native.own(token).is_some() {
        let rename = |id: &str| {
            (!folded.contains_key(id))
                .then(|| identity_map.get(id).cloned())
                .flatten()
        };
        let ambiguous: BTreeSet<&str> = ambiguous_scope_placements
            .iter()
            .map(String::as_str)
            .collect();
        let namespace = ir.native.own_mut(token);
        if let Some((_, arena)) = namespace
            .arenas_mut()
            .iter_mut()
            .find(|(name, _)| name.as_str() == "design_parameter_scopes")
        {
            for record in arena {
                let orig_placed = ambiguous
                    .contains(record.id())
                    .then(|| record.field("placed_occurrences"))
                    .flatten();
                let updated = crate::native_ids::rescope_record_with_id(
                    ctx,
                    record,
                    "design_parameter_scopes",
                    record.identity().clone(),
                    &rename,
                )?;
                if let Some(orig) = orig_placed {
                    let mut fields = updated.copy_fields(ctx)?;
                    fields.insert("placed_occurrences".to_owned(), orig);
                    *record =
                        cadmpeg_ir::native::NativeRecord::new(updated.identity().clone(), fields)?;
                } else {
                    *record = updated;
                }
            }
        }
    }

    let mut notes = Vec::new();
    for scope in ambiguous_scope_placements {
        notes.push(F3dLossCode::FeatureOccurrencePathUnresolved.note(format!("{scope}: multiple placed occurrence references fold to one occurrence; the scope keeps its original references")));
    }
    if !losses.partial.is_empty() {
        notes.push(F3dLossCode::PlacementChildrenDiffer.note_records(
            &losses.partial,
            "nested occurrence(s) are held by only some placements of the definition that owns them; the definition owns each once, so every placement shows it.",
        ));
    }
    if losses.shared_references != 0 {
        notes.push(F3dLossCode::InstanceReferenceShared.note(format!(
            "{} reference(s) name one placed instance of a nested occurrence whose definition is placed more than once; each names the occurrence, which every placement shows. Occurrences: {}.",
            losses.shared_references, losses.shared_names
        )));
    }
    Ok(Owned {
        losses: notes,
        folded,
        renamed: identity_map,
    })
}

fn identity_parts(id: &OccurrenceId) -> Result<(&str, &str), CodecError> {
    id.as_str()
        .split_once('#')
        .ok_or_else(|| CodecError::malformed("F3D occurrence identity has no key"))
}

fn mint(id: String) -> Result<OccurrenceId, CodecError> {
    OccurrenceId::mint(id).map_err(|error| CodecError::malformed(error.to_string()))
}

fn common<T: PartialEq>(mut values: impl Iterator<Item = Option<T>>) -> Option<T> {
    let first = values.next().flatten()?;
    values
        .all(|value| value.as_ref() == Some(&first))
        .then_some(first)
}

const EPS_SAME_SHIFT_MM: f64 = 1.0e-4;
const EPS_SAME_LINEAR: f64 = 1.0e-6;

fn same_placement(base: Option<Transform>, other: Transform) -> bool {
    base.is_some_and(|base| base.agrees_with(other, EPS_SAME_SHIFT_MM, EPS_SAME_LINEAR))
}

fn folds(
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
    occurrence_at: &HashMap<&str, usize>,
    definition_at: &HashMap<&str, usize>,
    placements: &[Vec<usize>],
) -> BTreeMap<usize, (usize, Vec<usize>)> {
    let mut out = BTreeMap::new();
    for (index, definition) in definitions.iter().enumerate() {
        if !matches!(definition.storage, Storage::File { .. }) {
            continue;
        }
        let rooted = definition
            .occurrences
            .iter()
            .filter_map(|id| occurrence_at.get(id.as_str()).copied())
            .filter(|&occurrence| is_root_component_occurrence(&occurrences[occurrence]))
            .collect::<Vec<_>>();
        let components = rooted
            .iter()
            .map(|&occurrence| {
                definition_at
                    .get(occurrences[occurrence].prototype.as_str())
                    .copied()
            })
            .collect::<Option<BTreeSet<_>>>();
        let Some(components) = components else {
            continue;
        };
        let mut components = components.into_iter();
        let (Some(component), None) = (components.next(), components.next()) else {
            continue;
        };
        if component == index
            || !matches!(definitions[component].storage, Storage::Embedded)
            || !placements[component]
                .iter()
                .all(|placement| rooted.contains(placement))
            || rooted.len() != placements[index].len().max(1)
        {
            continue;
        }
        out.insert(index, (component, rooted));
    }
    out
}

fn relative_key(occurrence: &Occurrence, placement: Option<&Occurrence>) -> String {
    let id = occurrence.id.as_str();
    if let Some(tail) = placement
        .and_then(|placement| id.strip_prefix(placement.id.as_str()))
        .filter(|tail| tail.starts_with(':'))
    {
        return tail.to_owned();
    }
    match instance_scope(id) {
        Some(scope) => id[scope.len()..].to_owned(),
        None => id.to_owned(),
    }
}

fn own_identity(
    occurrence: &Occurrence,
    placement: Option<&Occurrence>,
) -> Result<OccurrenceId, CodecError> {
    let id = occurrence.id.as_str();
    let own = placement.and_then(|placement| {
        let (namespace, key) = id.split_once('#')?;
        let (_, parent) = placement.id.as_str().split_once('#')?;
        key.strip_prefix(parent)?
            .strip_prefix(':')
            .map(|tail| format!("{namespace}#{tail}"))
    });
    own.map_or_else(|| Ok(occurrence.id.clone()), mint)
}

struct SharedIdentities<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    map: &'a HashMap<String, String>,
    shared: &'a BTreeSet<String>,
    count: usize,
    named: BTreeSet<&'a str>,
}

impl EntityRewrite for SharedIdentities<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, CodecError> {
        let (map, shared) = (self.map, self.shared);
        let mut count = 0_usize;
        let named = &mut self.named;
        let rewritten = cadmpeg_ir::schema::rewrite::identities(self.ctx, entity, |id| {
            if let Some(shared) = shared.get(id) {
                count = count.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("F3D shared identity rewrite count overflow")
                })?;
                named.insert(shared.as_str());
            }
            Ok(map.get(id).cloned().unwrap_or_else(|| id.to_owned()))
        })?;
        self.count = self
            .count
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("F3D shared identity rewrite count overflow"))?;
        Ok(rewritten)
    }
}

pub(crate) struct Expanded {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    pub(crate) occurrence_of: BTreeMap<OccurrenceId, OccurrenceId>,
    pub(crate) parents: BTreeMap<OccurrenceId, OccurrenceId>,
}

#[derive(Debug)]
pub(crate) enum ExpandError {
    Cycle,
    EntityLimit,
    Codec(CodecError),
}

impl From<CodecError> for ExpandError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

pub(crate) fn expand(
    limits: &cadmpeg_core::decode::ResourceLimits,
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Result<Expanded, ExpandError> {
    struct Pending<'a> {
        occurrence: &'a OccurrenceId,
        parent: Option<OccurrenceId>,
        top: Option<&'a Occurrence>,
        path: Vec<OccurrenceId>,
        ancestors: Vec<usize>,
    }
    let occurrence_at = occurrences
        .iter()
        .enumerate()
        .map(|(index, occurrence)| (occurrence.id.as_str(), index))
        .collect::<HashMap<_, _>>();
    let (definition_at, placements) = definition_placements(definitions, occurrences);
    let owners = owners(definitions);
    let mut assigned = BTreeMap::new();
    assigned_placements(
        definitions,
        occurrences,
        &placements,
        instance_scopes,
        |id| occurrence_at.get(id).copied(),
        |child, placement| {
            assigned.insert(&occurrences[child].id, &occurrences[placement].id);
        },
    );
    let mut expanded = Expanded {
        definitions: definitions.to_vec(),
        occurrences: Vec::new(),
        occurrence_of: BTreeMap::new(),
        parents: BTreeMap::new(),
    };
    for definition in &mut expanded.definitions {
        if !definition.is_root() {
            definition.occurrences.clear();
        }
    }
    let mut stack = definitions
        .iter()
        .enumerate()
        .filter(|(_, definition)| definition.is_root())
        .flat_map(|(root, definition)| {
            definition
                .occurrences
                .iter()
                .map(move |occurrence| Pending {
                    occurrence,
                    parent: None,
                    top: None,
                    path: Vec::new(),
                    ancestors: vec![root],
                })
        })
        .collect::<Vec<_>>();
    stack.reverse();
    let mut seen = BTreeSet::new();
    while let Some(pending) = stack.pop() {
        let Some(&index) = occurrence_at.get(pending.occurrence.as_str()) else {
            continue;
        };
        let occurrence = &occurrences[index];
        let instance = match &pending.parent {
            None => occurrence.id.clone(),
            Some(parent) => {
                let ((_, own), (namespace, parent)) =
                    (identity_parts(&occurrence.id)?, identity_parts(parent)?);
                mint(format!("{namespace}#{parent}:{own}"))?
            }
        };
        if !seen.insert(instance.clone()) {
            continue;
        }
        if cadmpeg_core::decode::u64_from_index(seen.len()) > limits.max_entities {
            return Err(ExpandError::EntityLimit);
        }
        let mut copy = occurrence.clone();
        copy.id = instance.clone();
        copy.overrides.clear();
        if let Some(entry) = pending.top.and_then(|top| {
            top.overrides.iter().find(|entry| {
                entry.path.0.len() == pending.path.len()
                    && entry.path.0.iter().zip(&pending.path).all(|(step, id)| {
                        matches!(&step.occurrence, StepRef::Occurrence(step) if step == id)
                    })
            })
        }) {
            copy.transform = entry.transform.or(copy.transform);
            copy.visible = entry.visible.or(copy.visible);
            copy.suppressed = entry.suppressed.or(copy.suppressed);
        }
        if pending.parent.is_some() {
            if let Some(&owner) = owners
                .get(&occurrence.id)
                .and_then(|owner| definition_at.get(owner.id.as_str()))
            {
                expanded.definitions[owner]
                    .occurrences
                    .push(instance.clone());
            }
        }
        expanded
            .occurrence_of
            .insert(instance.clone(), occurrence.id.clone());
        if let Some(parent) = pending.parent {
            expanded.parents.insert(instance.clone(), parent);
        }
        expanded.occurrences.push(copy);
        let top = pending.top.unwrap_or(occurrence);
        if let Some(&prototype) = definition_at.get(occurrence.prototype.as_str()) {
            if pending.ancestors.contains(&prototype) {
                return Err(ExpandError::Cycle);
            }
            for child in definitions[prototype].occurrences.iter().rev() {
                if !belongs_to_placement(assigned.get(child).copied(), &occurrence.id, None) {
                    continue;
                }
                let mut path = pending.path.clone();
                path.push(child.clone());
                let mut ancestors = pending.ancestors.clone();
                ancestors.push(prototype);
                stack.push(Pending {
                    occurrence: child,
                    parent: Some(instance.clone()),
                    top: Some(top),
                    path,
                    ancestors,
                });
            }
        }
    }
    Ok(expanded)
}

#[cfg(test)]
pub(crate) fn stated(
    local: Projected,
    external: Option<crate::xref::ExternalOccurrenceProjection>,
) -> Model {
    let mut ir = cadmpeg_ir::CadIr::empty();
    assemble(&mut ir.model, local, external);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    own_once(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &mut Vec::new(),
        &mut [],
        &BTreeMap::new(),
    )
    .expect("own once");
    ir.model
}

#[cfg(test)]
pub(crate) fn world_poses(model: &Model) -> BTreeMap<OccurrenceId, Transform> {
    let expanded = expand(
        &cadmpeg_core::decode::ResourceLimits::default(),
        &model.product_definitions,
        &model.occurrences,
        &std::collections::BTreeMap::new(),
    )
    .expect("expand");
    let parents = &expanded.parents;
    let local = expanded
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence.transform.unwrap_or_default()))
        .collect::<BTreeMap<_, _>>();
    local
        .keys()
        .map(|&id| {
            let mut world = local[id];
            let mut current = id;
            while let Some(parent) = parents.get(current) {
                world = local[parent].compose(world).expect("compose");
                current = parent;
            }
            (id.clone(), world)
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn owned_by(
    occurrences: &mut [Occurrence],
    parents: &[Option<usize>],
) -> Vec<ProductDefinition> {
    let mut model = Model::default();
    for occurrence in occurrences.iter_mut() {
        occurrence.prototype =
            ProductDefinitionId::mint(format!("{}/definition", occurrence.id)).expect("identity");
        model.product_definitions.push(ProductDefinition::new(
            occurrence.prototype.clone(),
            Storage::Embedded,
        ));
    }
    model.occurrences = occurrences.to_vec();
    for (index, parent) in parents.iter().enumerate() {
        let parent = parent.map(|parent| occurrences[parent].id.clone());
        place_under(&mut model, parent.as_ref(), occurrences[index].id.clone());
    }
    model.product_definitions
}

pub(crate) fn rename_bound<S: std::hash::BuildHasher>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    renamed: &std::collections::HashMap<String, String, S>,
) -> Result<(), CodecError> {
    let Some(native) = ir.native.own(token) else {
        return Ok(());
    };
    let mut rows: Vec<DisplayPose> = cadmpeg_f3d_native::native::load_display_poses(ctx, native)?;
    let mut changed = false;
    for row in &mut rows {
        let SceneBinding::Bound { occurrence } = &mut row.binding else {
            continue;
        };
        if let Some(to) = renamed.get(occurrence.as_str()) {
            *occurrence = OccurrenceId::mint(to.clone()).map_err(CodecError::malformed)?;
            changed = true;
        }
    }
    if changed {
        ir.native
            .own_mut(token)
            .set_arena(ctx, "display_poses", &rows)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn listed<'m>(model: &'m Model, owner: &ProductDefinitionId) -> Vec<&'m OccurrenceId> {
    model
        .product_definitions
        .iter()
        .find(|definition| &definition.id == owner)
        .map(|definition| definition.occurrences.iter().collect())
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn owner_of<'m>(
    model: &'m Model,
    occurrence: &OccurrenceId,
) -> Option<&'m ProductDefinition> {
    cadmpeg_ir::products::owner(&model.product_definitions, occurrence)
}

#[cfg(test)]
impl From<crate::design::components::LocalComponentProjection> for Projected {
    fn from(local: crate::design::components::LocalComponentProjection) -> Self {
        Self {
            definitions: local.definitions,
            occurrences: local.occurrences,
            placements: local.placements,
        }
    }
}

#[cfg(test)]
mod tests;
