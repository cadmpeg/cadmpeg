// SPDX-License-Identifier: Apache-2.0
//! The instance space of one occurrence: its chain from the root, the
//! composed placement of the chain, and the bodies of its subtree.
//!
//! The chain is the one path in the current state of the document from a root
//! definition to the occurrence. Each occurrence's transform applies inside
//! the one above it, so the placement is `T(top) ∘ … ∘ T(occurrence)`. The
//! subtree composes the same way downward: an occurrence `C` in the part that
//! `O` places is placed by `placement(O) ∘ T(C)`. An occurrence without a
//! stated placement is measured at the origin of its owner, and the space
//! names it. An occurrence whose values the document leaves open is measured as
//! the records hold it, and the space names what leaves it open. A body that a
//! subtree member shows is placed by its own transform first, then by that
//! member's placement. The queried occurrence ignores its
//! own suppression so it can be measured directly; descendant occurrences in
//! its subtree respect suppression and inactive definitions.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::queries::placed::{PlacementRefusal, MAX_PLACED_INSTANCES};
use cadmpeg_ir::queries::{Placement, ShownInstance, Shows, Unsettled};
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
    /// The records that leave an occurrence of the space open.
    pub(crate) open_by: BTreeSet<Unsettled<'ir>>,
}

impl Space<'_> {
    pub(crate) const fn placed(&self) -> bool {
        self.report.unavailable.is_none()
    }

    pub(crate) const fn unavailable(&self) -> Option<&Unavailable<()>> {
        self.report.unavailable.as_ref()
    }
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
    occurrence: &'ir str,
    parent: &'ir str,
    prototype: Option<&'ir str>,
    placement: Option<Transform>,
    bodies: &'ir [BodyId],
}

/// The occurrences that a space takes at the origin of their owners.
#[derive(Default)]
struct AtOrigin(Vec<String>);

impl AtOrigin {
    fn or_origin(&mut self, occurrence: &str, placement: Placement) -> Transform {
        match placement {
            Placement::At(placement) => placement,
            Placement::Unstated => {
                self.0.push(occurrence.to_owned());
                Transform::identity()
            }
        }
    }
}

/// The space of the occurrence `id` below those of `above`. `None` where the
/// document holds one of them not.
pub(crate) fn space<'ir>(
    ir: &'ir CadIr,
    above: &[OccurrenceId],
    id: &OccurrenceId,
) -> Option<Space<'ir>> {
    let held = |id: &OccurrenceId| {
        let mut occurrences = ir.model.occurrences.iter();
        occurrences
            .find(|occurrence| &occurrence.id == id)
            .map(|occurrence| &occurrence.id)
    };
    let target = held(id)?;
    for id in above {
        held(id)?;
    }
    let name = target.as_str();
    let chain = ir.path_from_root(above, target);
    let mut failure = FirstFailure::default();
    let mut at_origin = AtOrigin::default();
    let path = chain.clone().unwrap_or_else(|| vec![target]);
    let instance = ir.current_instance(&path)?;
    let products = instance.products;
    let mut open_by = BTreeSet::from_iter(instance.shown.reason());
    let ShownInstance {
        placements: steps,
        prototype,
        entry,
    } = instance.shown.or_as_held();
    let local =
        |definition: &ProductDefinition| !matches!(definition.storage, Storage::External(_));
    let mut world = None;
    let entry = entry.map(|entry| (entry, &products.definitions[entry]));
    let prototype = entry
        .filter(|(_, shown)| local(shown.stored))
        .map(|_| prototype.as_str());
    match &chain {
        None => failure.note(
            UnavailableReason::PlacementOccurrenceChainBroken,
            name,
            "the occurrence's chain does not reach the root definition",
        ),
        Some(chain) => {
            let transforms: Vec<Transform> = chain
                .iter()
                .zip(&steps)
                .map(|(id, placement)| at_origin.or_origin(id.as_str(), *placement))
                .collect();
            if let Some((scaled, _)) = chain
                .iter()
                .zip(&transforms)
                .find(|(_, transform)| scaled(**transform))
            {
                failure.note(
                    UnavailableReason::PlacementOccurrenceScale,
                    scaled.as_str(),
                    "an occurrence of the chain has a transform that scales",
                );
            } else if prototype.is_none() {
                failure.note(
                    UnavailableReason::PlacementPrototypeUnresolved,
                    name,
                    "the occurrence's prototype is external or does not resolve",
                );
            }
            let composed = transforms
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
    if let Some((_, shown)) = entry.filter(|_| prototype.is_some()) {
        place(shown.bodies.or_as_held(), world, &mut failure);
    }
    let mut members: Vec<Member<'ir>> = Vec::new();
    let mut pending = VecDeque::from_iter(entry.map(|(entry, _)| (name, entry, world)));
    'subtree: while let Some((parent, entry, placement)) = pending.pop_front() {
        for child in &products.definitions[entry].occurrences {
            let child_name = child.stored.id.as_str();
            open_by.extend(child.state.reason());
            let child = child.state.or_as_held();
            let shown = match child.shows {
                Shows::Nothing(_) => continue,
                Shows::Definition(entry) => Some((entry, &products.definitions[entry])),
                Shows::Unheld => None,
                Shows::Cyclic => {
                    failure.note(
                        UnavailableReason::PlacementOccurrenceChainBroken,
                        parent,
                        "the subtree's definitions place one another",
                    );
                    continue;
                }
            };
            if members.len() >= MAX_PLACED_INSTANCES {
                failure.note(
                    UnavailableReason::EvaluationWorkExhausted,
                    child_name,
                    PlacementRefusal::TooMany.message(),
                );
                members.clear();
                break 'subtree;
            }
            let child_transform = at_origin.or_origin(child_name, child.placement);
            if scaled(child_transform) {
                failure.note(
                    UnavailableReason::PlacementOccurrenceScale,
                    child_name,
                    "an occurrence of the subtree has a transform that scales",
                );
            }
            let held = shown.filter(|(_, shown)| local(shown.stored));
            if held.is_none() {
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
            let child_bodies = held.map_or(&[][..], |(_, shown)| shown.bodies.or_as_held());
            place(child_bodies, child_placement, &mut failure);
            members.push(Member {
                occurrence: child_name,
                parent,
                prototype: held.map(|_| child.prototype.as_str()),
                placement: child_placement,
                bodies: child_bodies,
            });
            pending.extend(shown.map(|(entry, _)| (child_name, entry, child_placement)));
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
            occurrence: member.occurrence.to_owned(),
            parent: member.parent.to_owned(),
            prototype: member.prototype.map(str::to_owned),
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
            prototype: prototype.map(str::to_owned),
            chain: chain
                .unwrap_or_default()
                .iter()
                .map(|member| member.as_str().to_owned())
                .collect(),
            transform: rows(world),
            unstated_placements: at_origin.0,
            bodies: bodies.iter().map(|body| (*body).to_owned()).collect(),
            descendants,
            unavailable,
        },
        placements,
        bodies,
        open_by,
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
