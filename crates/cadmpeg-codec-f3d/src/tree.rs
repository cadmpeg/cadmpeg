// SPDX-License-Identifier: Apache-2.0
//! The placed instance tree of a design's occurrences.
//!
//! The decoder builds the tree expanded: the root definition places the
//! top-level occurrences, and a definition that more than one occurrence
//! places lists the child occurrences of each placement. A child's identity
//! extends its parent's ([`crate::ids::nested_occurrence_id`]), or, in an
//! archive, carries the scope of the member instance it belongs to, so the
//! parent of each child is recovered exactly. [`own_once`] then states the
//! tree as CADIR's products do (§8.1).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::document::{EntityRewrite, Model};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{
    ExternalDocument, NestedOverride, Occurrence, ProductDefinition, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::{Transform, TransformError};

use crate::loss::F3dLossCode;
use crate::records::feature::scope_joint::{OperandContainer, ScopeJoint};
use crate::records::scene::{DisplayPose, SceneBinding};

pub(crate) mod operand_keys;
use operand_keys::{carrier_key, insert_key, reference_key, KeyedChildren, Named};

/// The root definition of a decoded file where no one root component record
/// stands for it: the root component whose record is not read, or the
/// document that holds the root components of several Design streams.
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
        Some(namespace) => namespace
            .arena_iter_as_for_decode::<crate::records::xref::XrefDesign>(ctx, "xref_designs")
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
            // The manifest terminal supplies only the lineage; the version
            // always comes from design ordinal zero.
            if let (Some(kept), Some(other)) = (&document.document_id, &identity.document_id) {
                if kept != other {
                    losses.push(F3dLossCode::XrefLineageDisagrees.note(format!(
                        "file root lineage {:?} (manifest terminal) disagrees with design ordinal 0 lineage {:?}; the manifest terminal supplies the root lineage",
                        kept.as_str(),
                        other.as_str()
                    )));
                }
            }
            document.document_id = document.document_id.take().or(identity.document_id);
            document.version = document.version.take().or(identity.version);
        }
    }
    Ok(losses)
}

/// Makes the mesh bodies of `from` the mesh bodies of `to`.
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

/// The file's root definition in `model`, added when it is absent.
pub(crate) fn file_root(model: &mut Model) -> &mut ProductDefinition {
    let id = file_root_id();
    let position = match model
        .product_definitions
        .iter()
        .position(|definition| definition.id == id)
    {
        Some(position) => position,
        None => {
            model
                .product_definitions
                .push(ProductDefinition::root(id, ExternalDocument::default()));
            model.product_definitions.len() - 1
        }
    };
    &mut model.product_definitions[position]
}

/// Places `occurrence` at the top level of the file, after the occurrences
/// already there.
pub(crate) fn place_top_level(model: &mut Model, occurrence: OccurrenceId) {
    let root = file_root(model);
    if !root.occurrences.contains(&occurrence) {
        root.occurrences.push(occurrence);
    }
}

/// Lists `occurrence` among the occurrences of the definition `owner`.
pub(crate) fn place_in(model: &mut Model, owner: &ProductDefinitionId, occurrence: OccurrenceId) {
    if let Some(definition) = model
        .product_definitions
        .iter_mut()
        .find(|definition| &definition.id == owner)
    {
        if !definition.occurrences.contains(&occurrence) {
            definition.occurrences.push(occurrence);
        }
    }
}

/// Lists `child` inside `parent`: among the occurrences of the definition
/// `parent` places, or at the top level when `parent` is `None`.
pub(crate) fn place_under(model: &mut Model, parent: Option<&OccurrenceId>, child: OccurrenceId) {
    let owner = parent.and_then(|parent| {
        model
            .occurrences
            .iter()
            .find(|occurrence| &occurrence.id == parent)
            .map(|occurrence| occurrence.prototype.clone())
    });
    match owner {
        Some(owner) => place_in(model, &owner, child),
        None => place_top_level(model, child),
    }
}

/// Projected product structure: definitions, occurrences, and each
/// occurrence with the occurrence it sits in, `None` at the top level, in
/// their order among their siblings.
pub(crate) struct Projected {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    pub(crate) placements: Vec<(OccurrenceId, Option<OccurrenceId>)>,
}

/// Adds the local and external product structure to `model`, each
/// occurrence listed by the definition its parent places, and returns the
/// external projection's losses. The external placements at the top level
/// come first, as the source numbers them; the others sit in local
/// occurrences.
pub(crate) fn assemble(
    model: &mut Model,
    local: Projected,
    external: Option<crate::xref::ExternalOccurrenceProjection>,
) -> Vec<LossNote> {
    let (external, losses) = match external {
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
        place_under(model, parent.as_ref(), occurrence);
    }
    losses
}

/// Whether `occurrence` sits at the top level: the file's root definition,
/// or no definition, lists it.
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

/// The placement among `candidates` that `child` sits in. Where the definition
/// that owns `child` has several placements, it is the one with the longest
/// identity that the identity of `child` extends, or else the only one in the
/// archive member instance (`instance_scopes`) of `child`.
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

/// The occurrence that holds each occurrence of a model, by position.
///
/// A tree stays valid while the occurrences keep their order, so a pass that
/// only moves occurrences reads one tree from start to end.
pub(crate) struct InstanceTree {
    parents: Vec<Option<usize>>,
}

impl InstanceTree {
    /// `instance_scopes` maps each occurrence that places an archive member
    /// instance to the identity scope of that instance, which names the
    /// placement of a member's own occurrences below a definition several
    /// occurrences place.
    pub(crate) fn new(
        definitions: &[ProductDefinition],
        occurrences: &[Occurrence],
        instance_scopes: &BTreeMap<OccurrenceId, String>,
    ) -> Self {
        let owners = owners(definitions);
        let mut placements = HashMap::<_, Vec<_>>::new();
        for (position, occurrence) in occurrences.iter().enumerate() {
            placements
                .entry(&occurrence.prototype)
                .or_default()
                .push(position);
        }
        let parents = occurrences
            .iter()
            .map(|occurrence| {
                let owner = owners
                    .get(&occurrence.id)
                    .filter(|owner| !owner.is_root())?;
                placement_of(
                    &occurrence.id,
                    placements.get(&owner.id)?,
                    occurrences,
                    instance_scopes,
                )
            })
            .collect();
        Self { parents }
    }

    /// The occurrence each nested occurrence of `occurrences` sits in.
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

    /// The occurrences that hold `position`, innermost first. Owners that form
    /// a cycle repeat up to the number of occurrences.
    pub(crate) fn owners(&self, position: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent(position), |&owner| self.parent(owner))
            .take(self.parents.len())
    }

    /// The records of the owners of `position` below its owner `outer`, or below
    /// the root of the document. The list ends at the first owner to which
    /// `record` gives none.
    pub(crate) fn owner_records<T>(
        &self,
        occurrences: &[Occurrence],
        position: usize,
        outer: Option<usize>,
        record: impl Fn(&Occurrence) -> Option<T>,
    ) -> OwnerRecords<T> {
        let mut owners = self
            .owners(position)
            .take_while(|&owner| Some(owner) != outer)
            .filter_map(|owner| occurrences.get(owner));
        let mut records = Vec::new();
        let complete = loop {
            let Some(owner) = owners.next() else {
                break true;
            };
            match record(owner) {
                Some(record) => records.push(record),
                // The root occurrence has no record.
                None => break owner.native_ref.is_none() && owners.next().is_none(),
            }
        };
        OwnerRecords { records, complete }
    }

    /// The pose of the frame that `position` is placed in, relative to the frame
    /// of its owner `outer`, or to the root of the document.
    pub(crate) fn owner_world(
        &self,
        occurrences: &[Occurrence],
        position: usize,
        outer: Option<usize>,
    ) -> Result<Transform, OwnerPoseError> {
        let mut chain = Vec::new();
        for owner in self.owners(position) {
            if Some(owner) == outer {
                return world_pose(&chain);
            }
            chain.push(
                occurrences
                    .get(owner)
                    .and_then(|occurrence| occurrence.transform)
                    .unwrap_or_default(),
            );
        }
        if !chain.is_empty() && chain.len() == self.parents.len() {
            return Err(OwnerPoseError::Cycle);
        }
        world_pose(&chain)
    }
}

/// The records of the occurrences that hold an instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnerRecords<T> {
    /// The records, innermost first.
    pub(crate) records: Vec<T>,
    /// Whether every owner below the root occurrence has a record.
    pub(crate) complete: bool,
}

/// Why an occurrence has no pose in the frame of its owner.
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

/// The product of the placements of nested frames, given innermost first.
pub(crate) fn world_pose(chain: &[Transform]) -> Result<Transform, OwnerPoseError> {
    chain
        .iter()
        .rev()
        .try_fold(Transform::identity(), |world, &local| world.compose(local))
        .map_err(|_| OwnerPoseError::NotFinite)
}

/// The placement below `owner` that gives `pose`, where both stand in one frame.
pub(crate) fn pose_below(owner: Transform, pose: Transform) -> Result<Transform, OwnerPoseError> {
    owner
        .try_inverse_affine()
        .and_then(|inverse| inverse.compose(pose))
        .map_err(|error| match error {
            TransformError::NonFinite => OwnerPoseError::NotFinite,
            _ => OwnerPoseError::NotInvertible,
        })
}

/// The occurrence each nested occurrence sits in.
pub(crate) fn parent_ids(
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
) -> BTreeMap<OccurrenceId, OccurrenceId> {
    InstanceTree::new(definitions, occurrences, &BTreeMap::new()).parent_ids(occurrences)
}

/// The final segment of an occurrence identity: the element that names the
/// occurrence in an operand `occurrence_path`.
pub(crate) fn identity_segment(identity: &OccurrenceId) -> &str {
    identity
        .as_str()
        .rsplit(['#', ':'])
        .next()
        .unwrap_or_default()
}

/// Whether the identity of `child` extends that of `parent`.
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

/// The archive member instance scope of an identity rescoped into it
/// (`f3d:<scope>` of `f3d:<scope>@<identity>`), or `None` outside an archive
/// member.
fn instance_scope(id: &str) -> Option<&str> {
    let key = crate::ids::member_key(id)?;
    Some(&id[..crate::ids::SCHEME_PREFIX.len() + key.len()])
}

/// Whether `occurrence` is the identity occurrence the component projection
/// gives a Design stream's root component.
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

/// One placed instance of the expanded tree.
struct Node {
    /// The expanded occurrence the node is.
    occurrence: usize,
    parent: Option<usize>,
    /// The definition whose child the occurrence is.
    owner: usize,
    /// The node of the occurrence it is an instance of once the definition
    /// owns its children once; itself for that occurrence's first instance.
    canonical: usize,
    /// A root component's identity occurrence, folded into the definition
    /// that places it.
    transparent: bool,
}

/// What [`own_once`] states beside the products.
pub(crate) struct Owned {
    pub(crate) losses: Vec<LossNote>,
    /// The id that states each definition folded into another, by the id
    /// that no definition has afterwards.
    pub(crate) folded: HashMap<String, String>,
}

/// What [`own_once`] could not state exactly.
#[derive(Default)]
struct OwnLosses {
    /// Children that only some placements of their definition hold.
    partial: usize,
    /// References to one instance of an occurrence that its definition's
    /// placements share.
    shared_references: usize,
}

/// States the expanded instance tree as CADIR's products do (§8.1):
///
/// - The root component of the file, and of each archive member, is the
///   definition its file holds at its top: the definition that places it
///   only through its identity occurrence is folded into it, so it takes
///   that definition's storage, label, bodies, and other occurrences.
/// - A definition owns its child occurrences once. The first placement of a
///   definition, in instance order, gives each child its base values; a
///   placement whose instance differs states the difference as a nested
///   override on the top-level occurrence of its path. A nested occurrence
///   keeps the identity of its own carrier.
///
/// `instance_scopes` maps each occurrence that places an archive member
/// instance to that instance's identity scope. Every reference to an
/// expanded occurrence names its occurrence afterwards.
pub(crate) fn own_once(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    joints: &mut Vec<ScopeJoint>,
    scopes: &mut [crate::records::feature::scope::DesignParameterScope],
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Result<Owned, CodecError> {
    use crate::records::feature::assembly_features::DesignComponentOccurrence;

    let model = &ir.model;
    let roots = model
        .product_definitions
        .iter()
        .enumerate()
        .filter(|(_, definition)| definition.is_root())
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if roots.is_empty() {
        return Ok(Owned {
            losses: Vec::new(),
            folded: HashMap::new(),
        });
    }
    let definitions = &model.product_definitions;
    let occurrences = &model.occurrences;
    let occurrence_at = occurrences
        .iter()
        .enumerate()
        .map(|(index, occurrence)| (occurrence.id.as_str(), index))
        .collect::<HashMap<_, _>>();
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

    // The placement each child of a definition with several placements
    // belongs to.
    let mut assigned =
        std::collections::HashMap::<usize, usize, cadmpeg_ir::index::FastBuildHasher>::default();
    for (definition, row) in definitions.iter().enumerate() {
        if placements[definition].len() < 2 {
            continue;
        }
        for child in &row.occurrences {
            let Some(&child) = occurrence_at.get(child.as_str()) else {
                continue;
            };
            if let Some(placement) = placement_of(
                &occurrences[child].id,
                &placements[definition],
                occurrences,
                instance_scopes,
            ) {
                assigned.insert(child, placement);
            }
        }
    }

    let mut nodes = Vec::<Node>::new();
    let mut visited = vec![false; occurrences.len()];
    let mut first_placement = std::collections::HashMap::<
        usize,
        Option<usize>,
        cadmpeg_ir::index::FastBuildHasher,
    >::default();
    let mut canonical_children = BTreeMap::<usize, Vec<usize>>::new();
    let mut by_relative = HashMap::<(usize, String), usize>::new();
    let mut identities = std::collections::HashMap::<
        usize,
        OccurrenceId,
        cadmpeg_ir::index::FastBuildHasher,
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
                losses.partial += 1;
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

    // Each canonical node's instances.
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
            let kept = if crate::ids::member_definition_key(definitions[from].id.as_str()).is_some()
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
    let mut stated_at =
        std::collections::HashMap::<usize, usize, cadmpeg_ir::index::FastBuildHasher>::default();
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

    // Each instance that differs from its occurrence's base values.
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
                entries.push(NestedOverride {
                    path,
                    transform: None,
                    suppressed: None,
                    visible: None,
                    representation: None,
                });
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

    // The occurrences of each definition the tree reaches.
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
    let mut scope_placements = BTreeMap::new();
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
            scope_placements.insert(scope.id.clone(), placed.clone());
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
        let mut native_keys = BTreeMap::new();
        if let Some(namespace) = ir.native.own(token) {
            for carrier in namespace.arena_iter_as_for_decode::<DesignComponentOccurrence>(
                ctx,
                "design_component_occurrences",
            ) {
                let carrier = carrier?;
                let (id, key) = carrier_key(&carrier);
                native_keys.insert(id.to_owned(), key.to_owned());
            }
            for reference in namespace
                .arena_iter_as_for_decode::<crate::records::xref::XrefReference>(
                    ctx,
                    "xref_references",
                )
            {
                let reference = reference?;
                if let Some((id, key)) = reference_key(&reference) {
                    native_keys.insert(id.to_owned(), key.to_owned());
                }
            }
            for scope in namespace
                .arena_iter_as_for_decode::<crate::records::feature::scope::DesignParameterScope>(
                    ctx,
                    "design_parameter_scopes",
                )
            {
                let scope = scope?;
                if let Some((id, key)) = insert_key(&scope) {
                    native_keys.insert(id.to_owned(), key.to_owned());
                }
            }
        }
        let native_key = |at: usize| {
            let source = &occurrences[nodes[at].occurrence];
            source
                .native_ref
                .as_ref()
                .and_then(|id| native_keys.get(id.as_str()))
                .cloned()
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
    };
    let mut old = std::mem::take(&mut ir.model);
    old.product_definitions.clear();
    old.occurrences.clear();
    // The path of a binding names one instance, so a shared occurrence in it
    // loses nothing.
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
    let shared_references = rewrite.count;
    for (position, binding) in placed_bindings {
        let binding = rewrite.rewrite(binding)?;
        ir.model.appearance_bindings.insert(position, binding);
    }
    rewrite.count = shared_references;
    *joints = std::mem::take(joints)
        .into_iter()
        .map(|joint| rewrite.rewrite(joint))
        .collect::<Result<_, _>>()?;
    losses.shared_references = rewrite.count;
    rename_bound(ctx, token, ir, &identity_map)?;
    ir.model.product_definitions = product_definitions;
    ir.model.occurrences = stated;

    if !scope_placements.is_empty() && ir.native.own(token).is_some() {
        let namespace = ir.native.own_mut(token);
        if let Some((_, arena)) = namespace
            .arenas_mut()
            .iter_mut()
            .find(|(name, _)| name.as_str() == "design_parameter_scopes")
        {
            for record in arena {
                let Some(placed) = scope_placements.get(record.id()) else {
                    continue;
                };
                let mut fields = record.copy_fields(ctx)?;
                fields.insert(
                    "placed_occurrences".to_owned(),
                    cadmpeg_core::serde_erase::json::to_value(placed)
                        .map_err(CodecError::malformed)?,
                );
                let id = cadmpeg_ir::ids::Identity::new(record.id().to_owned())
                    .map_err(CodecError::malformed)?;
                *record = cadmpeg_ir::native::NativeRecord::new(id, fields)?;
            }
        }
    }

    let mut notes = Vec::new();
    for scope in ambiguous_scope_placements {
        notes.push(F3dLossCode::FeatureOccurrencePathUnresolved.note(format!("{scope}: multiple placed occurrence references fold to one occurrence; the scope keeps its original references")));
    }
    if losses.partial != 0 {
        notes.push(F3dLossCode::PlacementChildrenDiffer.note(format!(
            "{} nested occurrence(s) are held by only some placements of the definition that owns them; the definition owns each once, so every placement shows it",
            losses.partial
        )));
    }
    if losses.shared_references != 0 {
        notes.push(F3dLossCode::InstanceReferenceShared.note(format!(
            "{} reference(s) name one placed instance of a nested occurrence whose definition is placed more than once; each names the occurrence, which every placement shows",
            losses.shared_references
        )));
    }
    Ok(Owned {
        losses: notes,
        folded,
    })
}

/// The namespace and key of an occurrence identity.
fn identity_parts(id: &OccurrenceId) -> Result<(&str, &str), CodecError> {
    id.as_str()
        .split_once('#')
        .ok_or_else(|| CodecError::malformed("F3D occurrence identity has no key"))
}

fn mint(id: String) -> Result<OccurrenceId, CodecError> {
    OccurrenceId::mint(id).map_err(|error| CodecError::malformed(error.to_string()))
}

/// The value every instance states, or `None` where they differ.
fn common<T: PartialEq>(mut values: impl Iterator<Item = Option<T>>) -> Option<T> {
    let first = values.next().flatten()?;
    values
        .all(|value| value.as_ref() == Some(&first))
        .then_some(first)
}

/// A placement that moves less than this many millimetres, with a linear
/// block within [`EPS_SAME_LINEAR`], is the same placement.
const EPS_SAME_SHIFT_MM: f64 = 1.0e-4;
const EPS_SAME_LINEAR: f64 = 1.0e-6;

fn same_placement(base: Option<Transform>, other: Transform) -> bool {
    base.is_some_and(|base| base.agrees_with(other, EPS_SAME_SHIFT_MM, EPS_SAME_LINEAR))
}

/// The definitions that place a root component only through its identity
/// occurrence, each with the component it folds into and those occurrences.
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

/// The identity of `occurrence` relative to the placement it sits in, the
/// same for its instance under every placement of its definition.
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

/// The identity of an occurrence once its definition owns it once: the
/// identity of its own carrier, without the path of the placement it sits in.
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

/// Renames the expanded occurrences a model references, counting the
/// references to an instance of an occurrence that several placements share.
struct SharedIdentities<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    map: &'a HashMap<String, String>,
    shared: &'a BTreeSet<String>,
    count: usize,
}

impl EntityRewrite for SharedIdentities<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, CodecError> {
        let (map, shared) = (self.map, self.shared);
        let mut count = 0;
        let rewritten = cadmpeg_ir::schema::rewrite::identities(self.ctx, entity, |id| {
            if shared.contains(id) {
                count += 1;
            }
            Ok(map.get(id).cloned().unwrap_or_else(|| id.to_owned()))
        })?;
        self.count += count;
        Ok(rewritten)
    }
}

/// The instance tree of a model whose definitions own their children once,
/// expanded as the decoder builds it: each placed instance is an occurrence
/// whose identity extends that of the instance it sits in.
pub(crate) struct Expanded {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    /// The occurrence each expanded instance is an instance of.
    pub(crate) occurrence_of: BTreeMap<OccurrenceId, OccurrenceId>,
    pub(crate) parents: BTreeMap<OccurrenceId, OccurrenceId>,
}

/// Expands the instance tree of `definitions` and `occurrences` as
/// [`own_once`] found it, each instance at the values its top-level
/// occurrence's overrides give it. The decode policy bounds the instance count.
pub(crate) fn expand(
    limits: &cadmpeg_core::decode::ResourceLimits,
    definitions: &[ProductDefinition],
    occurrences: &[Occurrence],
    instance_scopes: &BTreeMap<OccurrenceId, String>,
) -> Result<Expanded, CodecError> {
    /// One instance to expand: its occurrence, the instance it sits in, and
    /// its path below its top-level occurrence.
    struct Pending<'a> {
        occurrence: &'a OccurrenceId,
        parent: Option<OccurrenceId>,
        top: Option<&'a Occurrence>,
        path: Vec<OccurrenceId>,
    }
    let occurrence_at = occurrences
        .iter()
        .map(|occurrence| (occurrence.id.as_str(), occurrence))
        .collect::<HashMap<_, _>>();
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
    let owners = owners(definitions);
    let mut assigned = BTreeMap::new();
    for (definition, row) in definitions.iter().enumerate() {
        if placements[definition].len() < 2 {
            continue;
        }
        for child in &row.occurrences {
            let Some(&child) = occurrence_at.get(child.as_str()) else {
                continue;
            };
            if let Some(placement) = placement_of(
                &child.id,
                &placements[definition],
                occurrences,
                instance_scopes,
            ) {
                assigned.insert(&child.id, &occurrences[placement].id);
            }
        }
    }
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
        .filter(|definition| definition.is_root())
        .flat_map(|definition| &definition.occurrences)
        .map(|occurrence| Pending {
            occurrence,
            parent: None,
            top: None,
            path: Vec::new(),
        })
        .collect::<Vec<_>>();
    stack.reverse();
    let mut seen = BTreeSet::new();
    while let Some(pending) = stack.pop() {
        let Some(&occurrence) = occurrence_at.get(pending.occurrence.as_str()) else {
            continue;
        };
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
            return Err(CodecError::malformed(
                "the expanded F3D instance tree exceeds the entity limit",
            ));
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
            for child in definitions[prototype].occurrences.iter().rev() {
                if !belongs_to_placement(assigned.get(child).copied(), &occurrence.id, None) {
                    continue;
                }
                let mut path = pending.path.clone();
                path.push(child.clone());
                stack.push(Pending {
                    occurrence: child,
                    parent: Some(instance.clone()),
                    top: Some(top),
                    path,
                });
            }
        }
    }
    Ok(expanded)
}

/// The products a decode states from projected local and external structure.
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

/// The world placement of each placed instance of `model`, by the identity
/// [`expand`] gives it.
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

/// The definitions that state `parents` (the position of the occurrence each
/// occurrence sits in, `None` at the top level) as the decoder builds the
/// expanded tree: each occurrence places a definition of its own, which
/// lists the occurrences that sit in it.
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

/// The occurrences the definition `owner` lists.
/// Renames the occurrence each bound display pose names by `renamed`. A
/// pose's row keeps its full path, so a pose of one instance of a shared
/// occurrence names that occurrence.
pub(crate) fn rename_bound<S: std::hash::BuildHasher>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut cadmpeg_ir::CadIr,
    renamed: &std::collections::HashMap<String, String, S>,
) -> Result<(), CodecError> {
    let Some(native) = ir.native.own(token) else {
        return Ok(());
    };
    let mut rows: Vec<DisplayPose> = native.arena_as_for_decode(ctx, "display_poses")?;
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

/// The definition that lists `occurrence`.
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
