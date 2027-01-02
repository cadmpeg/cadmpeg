// SPDX-License-Identifier: Apache-2.0
//! Select the face that the first prefix operand of a bounded-face recipe
//! names, for a recipe whose nodes bind no complete boundary, or that of a face
//! that the names of the recipe or its operation contradict.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};

use super::{FaceRecipeIndex, Lanes};
use crate::design::decode::dimension_frames::is_standard_recipe_reference_frame;
use crate::design::face_resolve::effective_faces;
use crate::history::body_closures::stable_ref;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignFaceName;
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_f3d_native::records::topology::face::{prefix_operand_ordinals, DesignFaceOperand};

struct OwnName<'a> {
    token_offset: u64,
    token: &'a str,
    token_integer: u32,
    discriminator: u32,
    design_references: Vec<i64>,
}

struct NamedFace {
    slot: i64,
    nodes: BTreeSet<usize>,
    names: BTreeSet<usize>,
}

impl NamedFace {
    fn outranks(&self, other: &Self) -> bool {
        self.nodes.is_superset(&other.nodes)
            && self.names.is_superset(&other.names)
            && (self.nodes != other.nodes || self.names != other.names)
    }
}

struct OwnOperand<'a> {
    references: Vec<&'a DesignRecipeReference>,
    across: Vec<usize>,
}

impl<'a> OwnOperand<'a> {
    fn read(operand: &'a DesignFaceOperand) -> Option<Self> {
        if !is_standard_recipe_reference_frame(&operand.recipe_prefix_bytes) {
            return None;
        }
        let (ordinals, nodes) = FaceRecipeIndex::counted(operand)?;
        let across = nodes
            .iter()
            .map(|node| match [node.root, node.prelude[0]] {
                [0, other] | [other, 0] => usize::try_from(other).ok(),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let references = first_operand_with_ordinals(&operand.recipe_references, ordinals);
        Some(Self { references, across })
    }

    fn faces(&self) -> impl Iterator<Item = &'a cadmpeg_ir::ids::FaceId> + '_ {
        self.references
            .iter()
            .filter(|reference| reference.design_reference >= 0)
            .flat_map(|reference| effective_faces(reference))
    }
}

/// The faces of `topology` that the first prefix operand names, or `None` when
/// that operand cannot be read.
pub(in crate::history) fn read_named_faces(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
) -> Option<BTreeSet<i64>> {
    let own = OwnOperand::read(operand)?;
    Some(
        crate::history::selection::faces_in_topology(own.faces(), topology)
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .collect(),
    )
}

pub(in crate::history) fn named_faces(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
) -> BTreeSet<i64> {
    read_named_faces(operand, topology).unwrap_or_default()
}

/// Whether the first prefix operand of `operand` names a face of `topology`,
/// and no prefix operand names `face`. The names of such a recipe give its own
/// face and the faces around it, so `face` is neither.
pub(in crate::history) fn names_other_faces(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    face: i64,
) -> bool {
    let slots = |reference: &DesignRecipeReference| {
        effective_faces(reference)
            .iter()
            .filter_map(|face| stable_ref(face.as_str()))
            .collect::<Vec<_>>()
    };
    let Some(own) = OwnOperand::read(operand) else {
        return false;
    };
    own.references
        .iter()
        .copied()
        .flat_map(slots)
        .any(|slot| topology.faces.contains(&slot))
        && !operand
            .recipe_references
            .iter()
            .flat_map(slots)
            .any(|slot| slot == face)
}

/// Whether the first prefix operand of `operand` names a face that `admits`
/// accepts.
pub(in crate::history) fn own_operand_names(
    operand: &DesignFaceOperand,
    admits: impl Fn(i64) -> bool,
) -> bool {
    OwnOperand::read(operand).is_some_and(|own| {
        own.references
            .iter()
            .copied()
            .flat_map(effective_faces)
            .filter_map(|face| stable_ref(face.as_str()))
            .any(admits)
    })
}

/// The names of the face that the recipe of `operand` describes. `None` where
/// its prefix has another form, or where one of these names has a negative
/// Design reference.
pub(in crate::history) fn stored_own_names(
    operand: &DesignFaceOperand,
) -> Option<Vec<DesignFaceName>> {
    let references = own_references(operand)?;
    let positive = references
        .iter()
        .all(|reference| reference.design_reference >= 0);
    (positive && !references.is_empty()).then(|| {
        references
            .into_iter()
            .map(|reference| DesignFaceName {
                token: reference.token.clone(),
                token_integer: reference.token_integer,
                discriminator: reference.discriminator,
                design_reference: reference.design_reference,
            })
            .collect()
    })
}

/// The face of the current model that the recipe of `operand` describes, where
/// each of its names gives one face of this model. The names of the first
/// prefix operand give the face, each other operand gives another face, and the
/// nodes bind each of these operands.
pub(in crate::history) fn current_own_face(operand: &DesignFaceOperand) -> Option<i64> {
    let own = OwnOperand::read(operand)?;
    let ordinals = prefix_operand_ordinals(&operand.recipe_references)?;
    let mut faces = BTreeMap::<usize, i64>::new();
    for (reference, ordinal) in operand.recipe_references.iter().zip(ordinals) {
        let [face] = reference.candidate_faces.as_slice() else {
            return None;
        };
        let slot = stable_ref(face.as_str())?;
        let is_plain =
            reference.design_reference >= 0 && reference.alternate_selector_faces.is_empty();
        if !is_plain || *faces.entry(ordinal).or_insert(slot) != slot {
            return None;
        }
    }
    let bound = std::iter::once(0)
        .chain(own.across)
        .collect::<BTreeSet<_>>();
    let distinct = faces.values().collect::<BTreeSet<_>>();
    let complete = faces.keys().copied().eq(bound) && distinct.len() == faces.len();
    faces.get(&0).copied().filter(|_| complete)
}

/// Whether the first prefix operand of `operand` names faces of `topology` and
/// none of the resolved faces, also where the nodes of its recipe do not read.
pub(in crate::history) fn contradicts_resolved_faces(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
) -> bool {
    let named = own_references(operand)
        .into_iter()
        .flatten()
        .flat_map(effective_faces)
        .filter_map(|face| stable_ref(face.as_str()))
        .filter(|slot| topology.faces.contains(slot))
        .collect::<BTreeSet<_>>();
    let resolved = &operand.resolved_face_slots;
    !named.is_empty() && !resolved.is_empty() && !resolved.iter().any(|slot| named.contains(slot))
}

/// The references of the first prefix operand.
fn first_operand_references(
    references: &[DesignRecipeReference],
) -> Option<Vec<&DesignRecipeReference>> {
    let ordinals = prefix_operand_ordinals(references)?;
    Some(first_operand_with_ordinals(references, ordinals))
}

/// The references of the first prefix operand of a recipe with a standard
/// prefix.
fn own_references(operand: &DesignFaceOperand) -> Option<Vec<&DesignRecipeReference>> {
    if !is_standard_recipe_reference_frame(&operand.recipe_prefix_bytes) {
        return None;
    }
    first_operand_references(&operand.recipe_references)
}

fn first_operand_with_ordinals(
    references: &[DesignRecipeReference],
    ordinals: impl IntoIterator<Item = usize>,
) -> Vec<&DesignRecipeReference> {
    references
        .iter()
        .zip(ordinals)
        .filter(|(_, ordinal)| *ordinal == 0)
        .map(|(reference, _)| reference)
        .collect()
}

fn own_names<'a>(references: &[&'a DesignRecipeReference]) -> Vec<OwnName<'a>> {
    let mut names = Vec::<OwnName<'a>>::new();
    for reference in references {
        match names.last_mut() {
            Some(name) if name.token_offset == reference.token_offset => {
                name.design_references.push(reference.design_reference);
            }
            _ => names.push(OwnName {
                token_offset: reference.token_offset,
                token: &reference.token,
                token_integer: reference.token_integer,
                discriminator: reference.discriminator,
                design_references: vec![reference.design_reference],
            }),
        }
    }
    names
}

/// The one face that `admits` accepts of the faces of `faces` that no other of
/// them outranks and that bind a node or repeat a name.
fn sole_leading(faces: &[NamedFace], admits: impl Fn(i64) -> bool) -> Option<i64> {
    let mut leading = faces
        .iter()
        .filter(|face| !(face.nodes.is_empty() && face.names.is_empty()))
        .filter(|face| !faces.iter().any(|other| other.outranks(face)))
        .map(|face| face.slot)
        .filter(|slot| admits(*slot));
    leading.next().filter(|_| leading.next().is_none())
}

fn carried_names(
    faces: &FastSet<i64>,
    names: &[OwnName<'_>],
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<BTreeMap<i64, BTreeSet<usize>>, BudgetExhausted> {
    let tags = &topology.persistent_subentity_tags;
    if !work.charge_by(tags.len()) {
        return Err(BudgetExhausted);
    }
    let mut carried = BTreeMap::<i64, BTreeSet<usize>>::new();
    for tag in tags {
        if tag.entity_kind != AsmHistoricalEntityKind::Face || !faces.contains(&tag.entity_ref) {
            continue;
        }
        if !work.charge_by(names.len()) {
            return Err(BudgetExhausted);
        }
        for (ordinal, name) in names.iter().enumerate() {
            if tag.token.as_ref() == name.token
                && tag.token_integer == name.token_integer
                && tag.discriminator == name.discriminator
                && tag.design_references.as_ref() == name.design_references.as_slice()
            {
                carried.entry(tag.entity_ref).or_default().insert(ordinal);
            }
        }
    }
    Ok(carried)
}

/// The one face of `topology` that repeats in full a name of the own face of
/// the recipe of `operand`, where every Design reference of these names is
/// negative.
pub(in crate::history) fn earlier_feature_name_face(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<Option<i64>, BudgetExhausted> {
    let Some(own) = OwnOperand::read(operand) else {
        return Ok(None);
    };
    if own
        .references
        .iter()
        .any(|reference| reference.design_reference >= 0)
    {
        return Ok(None);
    }
    let faces = topology.faces.iter().copied().collect();
    let carried = carried_names(&faces, &own_names(&own.references), topology, work)?;
    let mut faces = carried.into_keys();
    Ok(faces.next().filter(|_| faces.next().is_none()))
}

/// The one face of `topology` that repeats in full every name of the own face
/// of the recipe of `operand` without its negative Design references, where
/// such a reference stands beside positive ones. A negative reference marks a
/// feature that changes the face, so a state before that feature holds the face
/// under the positive references alone.
pub(in crate::history) fn face_before_change(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<Option<i64>, BudgetExhausted> {
    let Some(references) = own_references(operand) else {
        return Ok(None);
    };
    let positive = references
        .iter()
        .copied()
        .filter(|reference| reference.design_reference >= 0)
        .collect::<Vec<_>>();
    let names = own_names(&positive);
    if names.is_empty()
        || positive.len() == references.len()
        || names.len() != own_names(&references).len()
    {
        return Ok(None);
    }
    let faces = topology.faces.iter().copied().collect();
    let carried = carried_names(&faces, &names, topology, work)?;
    let mut faces = carried
        .into_iter()
        .filter(|(_, repeated)| repeated.len() == names.len())
        .map(|(face, _)| face);
    Ok(faces.next().filter(|_| faces.next().is_none()))
}

/// The face of `faces` that outranks every other, and these others.
fn rank_named_faces(mut faces: Vec<NamedFace>) -> Option<(NamedFace, Vec<NamedFace>)> {
    let best = (0..faces.len()).reduce(|best, face| {
        if faces[face].outranks(&faces[best]) {
            face
        } else {
            best
        }
    })?;
    let best = faces.swap_remove(best);
    let unique = faces.iter().all(|face| best.outranks(face));
    (unique && !(best.nodes.is_empty() && best.names.is_empty())).then_some((best, faces))
}

fn first_prefix_repeated_faces(
    operand: &DesignFaceOperand,
    faces: BTreeSet<i64>,
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
    require_standard_frame: bool,
    require_all: bool,
) -> Result<BTreeSet<i64>, BudgetExhausted> {
    let references = if require_standard_frame {
        let Some(references) = own_references(operand) else {
            return Ok(BTreeSet::new());
        };
        references
    } else {
        let Some(references) = first_operand_references(&operand.recipe_references) else {
            return Ok(BTreeSet::new());
        };
        references
    };
    let names = own_names(&references);
    let faces = faces.into_iter().collect();
    let carried = carried_names(&faces, &names, topology, work)?;
    Ok(carried
        .into_iter()
        .filter(|(_, repeated)| !require_all || repeated.len() == names.len())
        .map(|(face, _)| face)
        .collect())
}

/// The resolved faces of the simple recipe of `operand` whose tag groups repeat
/// every name of its first prefix operand in full.
pub(in crate::history) fn repeated_names(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<BTreeSet<i64>, BudgetExhausted> {
    first_prefix_repeated_faces(
        operand,
        operand.resolved_face_slots.iter().copied().collect(),
        topology,
        work,
        false,
        true,
    )
}

fn lanes_across<'a>(own: &OwnOperand<'_>, lanes: &'a [FastSet<i64>]) -> Vec<&'a FastSet<i64>> {
    own.across
        .iter()
        .filter_map(|&ordinal| lanes.get(ordinal))
        .collect()
}

/// The faces of `topology` that repeat in full a name of the first prefix
/// operand of `operand`, also where the nodes of its recipe do not read.
pub(in crate::history) fn faces_with_full_name(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<BTreeSet<i64>, BudgetExhausted> {
    first_prefix_repeated_faces(
        operand,
        topology.faces.iter().copied().collect(),
        topology,
        work,
        true,
        false,
    )
}

/// The faces of `topology` that repeat in full every name of the first prefix
/// operand of `operand`.
pub(in crate::history) fn faces_with_every_name(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<BTreeSet<i64>, BudgetExhausted> {
    first_prefix_repeated_faces(
        operand,
        topology.faces.iter().copied().collect(),
        topology,
        work,
        true,
        true,
    )
}

/// The face of [`faces_with_every_name`], where it is the only one and is one
/// of `deleted`.
pub(in crate::history) fn deleted_face_with_every_name<S: std::hash::BuildHasher>(
    operand: &DesignFaceOperand,
    topology: &AsmHistoricalTopology,
    deleted: &HashSet<i64, S>,
    work: &WorkBudget,
) -> Result<Option<i64>, BudgetExhausted> {
    let mut faces = faces_with_every_name(operand, topology, work)?.into_iter();
    let face = faces.next().filter(|_| faces.next().is_none());
    Ok(face.filter(|face| deleted.contains(face)))
}

impl FaceRecipeIndex {
    pub(in crate::history) fn resolve_own_name(
        &self,
        operand: &DesignFaceOperand,
        topology: &AsmHistoricalTopology,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let ranked = rank_named_faces(self.own_named_faces(operand, topology, work)?);
        Ok(ranked.map(|(own, _)| own.slot))
    }

    /// The one face that `admits` accepts of the named faces that no other
    /// named face outranks.
    pub(in crate::history) fn resolve_admitted_own_name(
        &self,
        operand: &DesignFaceOperand,
        topology: &AsmHistoricalTopology,
        admits: impl Fn(i64) -> bool,
        work: &WorkBudget,
    ) -> Result<Option<i64>, BudgetExhausted> {
        let faces = self.own_named_faces(operand, topology, work)?;
        Ok(sole_leading(&faces, admits))
    }

    /// The face of [`Self::resolve_own_name`], or, where the operation deletes
    /// the faces `deleted` and keeps it, the one of `deleted` that repeats the
    /// same stored names in full. Several such faces select none. Where no
    /// named face outranks every other, it is the one of `deleted` that no
    /// other outranks.
    ///
    /// The flag tells whether it is a deleted face that the first prefix operand
    /// names alone and that repeats each of its names in full.
    pub(in crate::history) fn resolve_deleted_own_name<S: std::hash::BuildHasher>(
        &self,
        operand: &DesignFaceOperand,
        topology: &AsmHistoricalTopology,
        deleted: &HashSet<i64, S>,
        work: &WorkBudget,
    ) -> Result<Option<(i64, bool)>, BudgetExhausted> {
        let faces = self.own_named_faces(operand, topology, work)?;
        let tied = sole_leading(&faces, |slot| deleted.contains(&slot));
        let Some((own, others)) = rank_named_faces(faces) else {
            return Ok(tied.map(|face| (face, false)));
        };
        if own.names.is_empty() || deleted.contains(&own.slot) {
            let sole = others.is_empty()
                && deleted.contains(&own.slot)
                && OwnOperand::read(operand)
                    .is_some_and(|read| own_names(&read.references).len() == own.names.len());
            return Ok(Some((own.slot, sole)));
        }
        let mut rivals = others
            .iter()
            .filter(|face| face.names == own.names && deleted.contains(&face.slot))
            .map(|face| face.slot);
        let face = match (rivals.next(), rivals.next()) {
            (None, _) => Some(own.slot),
            (rival, None) => rival,
            _ => None,
        };
        Ok(face.map(|face| (face, false)))
    }

    /// The faces that a positive name of the first prefix operand of `operand`
    /// gives, or none where the recipe or one of these faces is unreadable.
    fn own_named_faces(
        &self,
        operand: &DesignFaceOperand,
        topology: &AsmHistoricalTopology,
        work: &WorkBudget,
    ) -> Result<Vec<NamedFace>, BudgetExhausted> {
        let Some(own) = OwnOperand::read(operand) else {
            return Ok(Vec::new());
        };
        let Some(recipe) = self.prepare(operand, Lanes::Any) else {
            return Ok(Vec::new());
        };
        let unreadable = own.faces().any(|face| {
            stable_ref(face.as_str()).is_none_or(|slot| !self.boundaries.contains_key(&slot))
        });
        let Some(named) = recipe.lanes.first().filter(|_| !unreadable) else {
            return Ok(Vec::new());
        };
        let neighbors = lanes_across(&own, &recipe.lanes);
        let mut carried = carried_names(named, &own_names(&own.references), topology, work)?;
        let mut sorted_named: Vec<i64> = named.iter().copied().collect();
        sorted_named.sort_unstable();
        let mut faces = Vec::with_capacity(sorted_named.len());
        for slot in sorted_named {
            faces.push(NamedFace {
                slot,
                nodes: self.bound_nodes(slot, &neighbors, work)?,
                names: carried.remove(&slot).unwrap_or_default(),
            });
        }
        Ok(faces)
    }

    pub(in crate::history) fn closest_named_faces(
        &self,
        operand: &DesignFaceOperand,
        named: &BTreeSet<i64>,
        work: &WorkBudget,
    ) -> Result<Vec<i64>, BudgetExhausted> {
        let Some((own, recipe)) = OwnOperand::read(operand).zip(self.prepare(operand, Lanes::Any))
        else {
            return Ok(Vec::new());
        };
        let neighbors = lanes_across(&own, &recipe.lanes);
        let mut closest = Vec::new();
        let mut most = 0;
        for &face in named {
            let count = self.bound_nodes(face, &neighbors, work)?.len();
            if count > most {
                most = count;
                closest.clear();
            }
            if count == most {
                closest.push(face);
            }
        }
        Ok(closest)
    }

    fn bound_nodes(
        &self,
        face: i64,
        neighbors: &[&FastSet<i64>],
        work: &WorkBudget,
    ) -> Result<BTreeSet<usize>, BudgetExhausted> {
        let edges = self.boundaries.get(&face).unwrap_or(&[]);
        if !work.charge_by(edges.len()) {
            return Err(BudgetExhausted);
        }
        let mut around = FastSet::default();
        for edge in edges {
            if let Some([left, right]) = self.edge_faces.slice(*edge) {
                around.insert(if *left == face { *right } else { *left });
            }
        }
        let mut nodes = BTreeSet::new();
        for (ordinal, lane) in neighbors.iter().enumerate() {
            if !work.charge_by(around.len()) || !work.charge_by(lane.len()) {
                return Err(BudgetExhausted);
            }
            if !around.is_disjoint(lane) {
                nodes.insert(ordinal);
            }
        }
        Ok(nodes)
    }
}
