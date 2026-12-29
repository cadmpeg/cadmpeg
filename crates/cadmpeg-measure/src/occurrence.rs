// SPDX-License-Identifier: Apache-2.0
//! The instance space of one occurrence: its chain from the root, the
//! composed placement of the chain, and the bodies of its subtree.
//!
//! The chain climbs from the occurrence to the definition that owns it, then
//! to the one occurrence that places that definition, until it reaches the
//! root definition. Each occurrence's transform applies inside the one above
//! it, so the placement is `T(top) ∘ … ∘ T(occurrence)`. The subtree composes
//! the same way downward: an occurrence `C` that the prototype of `O` owns is
//! placed by `placement(O) ∘ T(C)`. `T` of an instance is the transform that
//! the outermost occurrence above it states for its path, where one does
//! (§8.1). A body that a subtree member shows is placed by its own transform
//! first, then by that member's placement. The queried occurrence ignores its
//! own suppression so it can be measured directly; descendant occurrences in
//! its subtree respect suppression and inactive definitions.

use crate::{fast_map_with_capacity, FastMap};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::products::{
    owner, sole, InstanceState, Occurrence, Placements, ProductDefinition, Storage,
};
use cadmpeg_ir::queries::placed::{PlacementRefusal, MAX_PLACED_INSTANCES};
use cadmpeg_ir::queries::presence::Presence;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::reason::UnavailableReason;
use crate::report::{DescendantMeasures, OccurrenceMeasures};
use crate::tolerance::COMPARE_OCCURRENCE_SCALE_DEVIATION;
use crate::value::Unavailable;

pub(crate) struct Space<'ir> {
    pub(crate) report: OccurrenceMeasures,
    pub(crate) placements: BTreeMap<&'ir str, Transform>,
    pub(crate) bodies: BTreeSet<&'ir str>,
}

impl Space<'_> {
    pub(crate) const fn placed(&self) -> bool {
        self.report.unavailable.is_none()
    }

    pub(crate) const fn unavailable(&self) -> Option<&Unavailable<()>> {
        self.report.unavailable.as_ref()
    }
}

pub(crate) fn chain<'ir>(
    ir: &'ir CadIr,
    above: &[&'ir Occurrence],
    occurrence: &'ir Occurrence,
) -> Option<Vec<&'ir Occurrence>> {
    let model = &ir.model;
    let mut listed: Vec<&'ir Occurrence> = above.to_vec();
    listed.push(occurrence);
    let mut seen = BTreeSet::new();
    for entry in &listed {
        if !seen.insert(entry.id.as_str()) {
            return None;
        }
    }
    let placements = Placements::new(&model.product_definitions, &model.occurrences);
    for pair in listed.windows(2) {
        let owner = placements.owner(&pair[1].id)?;
        if owner.id != pair[0].prototype {
            return None;
        }
    }
    let mut chain = placements.path_to(listed[0], ProductDefinition::is_root, sole)?;
    chain.extend(listed.into_iter().skip(1));
    Some(chain)
}

fn placed(path: &[&Occurrence]) -> Transform {
    InstanceState::of(path).transform.unwrap_or_default()
}

fn scaled(transform: Transform) -> bool {
    let rows = transform.affine_rows();
    (0..3).any(|column| {
        let length = rows
            .iter()
            .map(|row| row[column] * row[column])
            .sum::<f64>()
            .sqrt();
        (length - 1.0).abs() > COMPARE_OCCURRENCE_SCALE_DEVIATION
    })
}

#[derive(Default)]
struct FirstFailure(Option<Unavailable<()>>);

impl FirstFailure {
    fn note(&mut self, reason: UnavailableReason, entity: &str, message: &str) {
        if self.0.is_none() {
            self.0 = Some(Unavailable::new(reason, Some(entity), message));
        }
    }
}

struct Member<'ir> {
    occurrence: &'ir Occurrence,
    parent: &'ir str,
    placement: Option<Transform>,
    bodies: &'ir [BodyId],
}

pub(crate) fn space<'ir>(
    ir: &'ir CadIr,
    above: &[OccurrenceId],
    id: &OccurrenceId,
) -> Option<Space<'ir>> {
    let model = &ir.model;
    let definitions = model.product_definitions.as_slice();
    let mut by_id: FastMap<&str, &'ir Occurrence> = fast_map_with_capacity(model.occurrences.len());
    for occurrence in &model.occurrences {
        by_id.insert(occurrence.id.as_str(), occurrence);
    }
    let mut owned: FastMap<&str, Vec<&'ir Occurrence>> = fast_map_with_capacity(definitions.len());
    let mut local = fast_map_with_capacity(definitions.len());
    for definition in definitions {
        if !matches!(definition.storage, Storage::External(_)) {
            local.entry(definition.id.as_str()).or_insert(definition);
        }
        owned.insert(
            definition.id.as_str(),
            definition
                .occurrences
                .iter()
                .filter_map(|child| by_id.get(child.as_str()).copied())
                .collect(),
        );
    }
    let occurrence = *by_id.get(id.as_str())?;
    let above = above
        .iter()
        .map(|id| by_id.get(id.as_str()).copied())
        .collect::<Option<Vec<_>>>()?;
    let name = occurrence.id.as_str();
    let definition = |entry: &Occurrence| local.get(entry.prototype.as_str()).copied();
    let prototype = definition(occurrence);
    let chain = chain(ir, &above, occurrence);
    let mut failure = FirstFailure::default();
    let mut world = None;
    let path = chain.clone().unwrap_or_else(|| vec![occurrence]);
    let root = owner(definitions, &path[0].id).filter(|_| chain.is_some());
    let shown = |path: &[&'ir Occurrence]| -> &'ir [BodyId] {
        let fallback = path.last().and_then(|last| definition(last));
        match (root, fallback) {
            (Some(root), Some(prototype)) => {
                crate::instances::resolve_shown_bodies(root, prototype, path, &local)
            }
            (_, Some(prototype)) => &prototype.bodies,
            _ => &[],
        }
    };
    let chain_transforms: Vec<Transform> = (1..=path.len()).map(|to| placed(&path[..to])).collect();
    match &chain {
        None => failure.note(
            UnavailableReason::PlacementOccurrenceChainBroken,
            name,
            "the occurrence's chain does not reach the root definition",
        ),
        Some(chain) => {
            if let Some((scaled, _)) = chain
                .iter()
                .zip(&chain_transforms)
                .find(|(_, transform)| scaled(**transform))
            {
                failure.note(
                    UnavailableReason::PlacementOccurrenceScale,
                    scaled.id.as_str(),
                    "an occurrence of the chain has a transform that scales",
                );
            } else if prototype.is_none() {
                failure.note(
                    UnavailableReason::PlacementPrototypeUnresolved,
                    name,
                    "the occurrence's prototype is external or does not resolve",
                );
            }
            let composed = chain_transforms
                .iter()
                .try_fold(Transform::identity(), |placed, member| {
                    placed.compose(*member)
                });
            match composed {
                Ok(composed) => world = Some(composed),
                Err(_) => failure.note(
                    UnavailableReason::PlacementNonFinite,
                    name,
                    "the occurrence chain does not compose to a finite placement",
                ),
            }
        }
    }

    let mut placements: BTreeMap<&'ir str, Transform> = BTreeMap::new();
    let mut bodies: BTreeSet<&'ir str> = BTreeSet::new();
    let mut place =
        |shown: &'ir [BodyId], placement: Option<Transform>, failure: &mut FirstFailure| {
            for body in shown {
                if !bodies.insert(body.as_str()) {
                    failure.note(
                        UnavailableReason::PlacementOccurrenceBodyRepeated,
                        body.as_str(),
                        "two occurrences of the subtree place the same body",
                    );
                }
                if let Some(placement) = placement {
                    placements.insert(body.as_str(), placement);
                }
            }
        };
    place(shown(&path), world, &mut failure);
    let presence = Presence::new(ir);
    let mut members: Vec<Member<'ir>> = Vec::new();
    let mut pending: VecDeque<(
        &'ir Occurrence,
        Option<Transform>,
        usize,
        Vec<&'ir Occurrence>,
    )> = VecDeque::from([(occurrence, world, 0, path)]);
    'subtree: while let Some((parent_occurrence, placement, depth, path)) = pending.pop_front() {
        let parent = parent_occurrence.id.as_str();
        let children = owned
            .get(parent_occurrence.prototype.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default();
        if depth > model.occurrences.len() && !children.is_empty() {
            failure.note(
                UnavailableReason::PlacementOccurrenceChainBroken,
                parent,
                "the subtree's definitions place one another",
            );
            break;
        }
        for &child in children {
            let child_name = child.id.as_str();
            if members.len() >= MAX_PLACED_INSTANCES {
                failure.note(
                    UnavailableReason::EvaluationWorkExhausted,
                    child_name,
                    PlacementRefusal::TooMany.message(),
                );
                members.clear();
                break 'subtree;
            }
            let mut child_path = path.clone();
            child_path.push(child);
            if presence.absence(&child_path).is_some() {
                continue;
            }
            let child_transform = placed(&child_path);
            if scaled(child_transform) {
                failure.note(
                    UnavailableReason::PlacementOccurrenceScale,
                    child_name,
                    "an occurrence of the subtree has a transform that scales",
                );
            }
            if definition(child).is_none() {
                failure.note(
                    UnavailableReason::PlacementPrototypeUnresolved,
                    child_name,
                    "an occurrence of the subtree has an external or unresolved prototype",
                );
            }
            let child_placement = placement.and_then(|placement| {
                placement
                    .compose(child_transform)
                    .map_err(|_| {
                        failure.note(
                            UnavailableReason::PlacementNonFinite,
                            child_name,
                            "the subtree placement does not compose to a finite placement",
                        );
                    })
                    .ok()
            });
            let child_bodies = shown(&child_path);
            place(child_bodies, child_placement, &mut failure);
            members.push(Member {
                occurrence: child,
                parent,
                placement: child_placement,
                bodies: child_bodies,
            });
            pending.push_back((child, child_placement, depth + 1, child_path));
        }
    }
    if bodies.is_empty() {
        failure.note(
            UnavailableReason::PlacementOccurrenceEmpty,
            name,
            "neither the prototype nor a prototype of the subtree lists a body",
        );
    }
    let unavailable = failure.0;
    let placed = unavailable.is_none();
    if !placed {
        placements.clear();
    }
    let rows =
        |placement: Option<Transform>| placement.filter(|_| placed).map(Transform::affine_rows);
    let descendants = members
        .iter()
        .map(|member| DescendantMeasures {
            occurrence: member.occurrence.id.as_str().to_owned(),
            parent: member.parent.to_owned(),
            prototype: definition(member.occurrence)
                .map(|definition| definition.id.as_str().to_owned()),
            transform: rows(member.placement),
            bodies: member
                .bodies
                .iter()
                .map(|body| body.as_str().to_owned())
                .collect(),
        })
        .collect();
    Some(Space {
        report: OccurrenceMeasures {
            occurrence: name.to_owned(),
            prototype: prototype.map(|definition| definition.id.as_str().to_owned()),
            chain: chain
                .unwrap_or_default()
                .iter()
                .map(|member| member.id.as_str().to_owned())
                .collect(),
            transform: rows(world),
            bodies: bodies.iter().map(|body| (*body).to_owned()).collect(),
            descendants,
            unavailable,
        },
        placements,
        bodies,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    use cadmpeg_ir::ExternalDocument;

    #[test]
    fn a_suppressed_or_inactive_child_occurrence_is_skipped() {
        let def_id =
            |k: &str| ProductDefinitionId::mint(format!("test:model:product#{k}")).unwrap();
        let occ_id = |k: &str| OccurrenceId::mint(format!("test:model:occurrence#{k}")).unwrap();
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body = ir.geometry.bodies[0].id.clone();

        let mut root = ProductDefinition::root(def_id("root"), ExternalDocument::default());
        root.occurrences.push(occ_id("parent"));
        let mut parent = ProductDefinition::new(def_id("parent"), Storage::Embedded);
        parent.occurrences.push(occ_id("active"));
        parent.occurrences.push(occ_id("suppressed"));
        parent.occurrences.push(occ_id("inactive"));
        let mut part = ProductDefinition::new(def_id("part"), Storage::Embedded);
        part.bodies.push(body.clone());
        let mut inactive_part = ProductDefinition::new(def_id("inactive_part"), Storage::Embedded);
        inactive_part.bodies.push(body.clone());
        inactive_part.active = Some(false);

        let mut suppressed_occ = Occurrence::new(occ_id("suppressed"), def_id("part"), None);
        suppressed_occ.suppressed = Some(true);

        ir.model.product_definitions = vec![root, parent, part, inactive_part];
        ir.model.occurrences = vec![
            Occurrence::new(occ_id("parent"), def_id("parent"), None),
            Occurrence::new(occ_id("active"), def_id("part"), None),
            suppressed_occ,
            Occurrence::new(occ_id("inactive"), def_id("inactive_part"), None),
        ];

        let found = super::space(&ir, &[], &occ_id("parent")).unwrap();
        assert!(
            found.placed(),
            "suppressed/inactive children must be ignored: {:?}",
            found.unavailable()
        );
        assert_eq!(found.bodies.len(), 1);
        assert!(found.bodies.contains(body.as_str()));
    }
}
