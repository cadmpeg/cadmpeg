// SPDX-License-Identifier: Apache-2.0
//! The component that each side of a joint moves with.
//!
//! A connector names a component by its path from the definition that owns the
//! joint, or, with no path, that definition itself. The definition is the
//! world where no occurrence places it, else the component that places it.
//!
//! A component moves with the component that holds it where the source says so:
//! a component with a stated rigid body holds every component inside it that
//! has none of its own, and a subassembly that is stated not to be flexible
//! holds every component inside it.

use std::collections::BTreeSet;

use crate::design::feature::Feature;
use crate::design::ops::shared::{Joint, JointConnector};
use crate::design::selection::OccurrencePath;
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::physics::PhysicsTarget;
use crate::products::{sole, InstanceState, Occurrence, Placements};
use crate::queries::design::DesignRecords;
use crate::queries::presence::Presence;
use crate::transform::Transform;

/// What a path from the definition that owns a joint reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attached<'ir> {
    /// The fixed world.
    World,
    /// The one placed instance of a component.
    Component(&'ir OccurrenceId),
    /// A component that the document places more than once.
    Repeated(&'ir OccurrenceId),
    /// Nothing that the product shows.
    Absent,
}

/// A side of a joint that a component or the world holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointSide<'ir> {
    /// The component that the side moves with; `None` is the world.
    pub component: Option<&'ir OccurrenceId>,
    /// The frame of the connector in the coordinates of the definition that
    /// the component places, or of the document.
    pub frame: Transform,
}

/// The structure of a document that resolves the sides of its joints.
pub struct JointSides<'ir> {
    records: DesignRecords<'ir>,
    placements: Placements<'ir>,
    presence: Presence<'ir>,
    rigid: BTreeSet<&'ir OccurrenceId>,
    inflexible: BTreeSet<&'ir OccurrenceId>,
}

impl<'ir> JointSides<'ir> {
    /// Reads the structure of `ir`.
    #[must_use]
    pub fn new(ir: &'ir CadIr) -> Self {
        let placements = Placements::new(&ir.model.product_definitions, &ir.model.occurrences);
        let mut rigid = BTreeSet::new();
        for body in &ir.model.rigid_bodies {
            match &body.target.entity {
                PhysicsTarget::Occurrence { occurrence } => {
                    rigid.insert(occurrence);
                }
                PhysicsTarget::Definition { definition } => {
                    rigid.extend(placements.of(definition).iter().map(|placed| &placed.id));
                }
                PhysicsTarget::Body { .. } => {}
            }
        }
        let inflexible = ir
            .design
            .scopes
            .iter()
            .flat_map(|scope| &scope.occurrences)
            .filter(|(_, state)| state.flexible == Some(false))
            .map(|(occurrence, _)| occurrence)
            .collect();
        Self {
            records: DesignRecords::new(ir),
            placements,
            presence: Presence::new(ir),
            rigid,
            inflexible,
        }
    }

    /// The definition that owns `feature`; `None` where the design states
    /// none.
    #[must_use]
    pub fn owner(&self, feature: &Feature) -> Option<&'ir ProductDefinitionId> {
        self.records.owner_definition(feature.id.as_str())
    }

    /// What `path` reaches from `owner`. No path is `owner` itself.
    #[must_use]
    pub fn attached(
        &self,
        owner: Option<&'ir ProductDefinitionId>,
        path: Option<&OccurrencePath>,
    ) -> Attached<'ir> {
        let last = match path.filter(|path| !path.0.is_empty()) {
            Some(path) => path
                .last_occurrence_id()
                .and_then(|id| self.records.occurrences.get(id.as_str()).copied()),
            None => match owner.map(|owner| self.placements.of(owner)) {
                None | Some([]) => return Attached::World,
                Some(placed) => placed.first().copied(),
            },
        };
        let Some(last) = last else {
            return Attached::Absent;
        };
        match self.chain(last) {
            None => Attached::Repeated(&last.id),
            Some(chain) => {
                let absent =
                    (1..=chain.len()).any(|depth| self.presence.absence(&chain[..depth]).is_some());
                if absent {
                    Attached::Absent
                } else {
                    Attached::Component(&chain[self.holder(&chain)].id)
                }
            }
        }
    }

    /// The side of a joint of `owner` at `connector`. `None` where the
    /// connector states no frame on one component or on the world.
    #[must_use]
    pub fn side(
        &self,
        owner: Option<&'ir ProductDefinitionId>,
        connector: &JointConnector,
    ) -> Option<JointSide<'ir>> {
        let (path, frame) = connector.component_frame()?;
        let component = match self.attached(owner, path) {
            Attached::World => None,
            Attached::Component(component) => Some(component),
            Attached::Repeated(_) | Attached::Absent => return None,
        };
        let named = path
            .and_then(OccurrencePath::last_occurrence_id)
            .and_then(|id| self.records.occurrences.get(id.as_str()).copied());
        let frame = match (component, named) {
            (Some(holder), Some(named)) if *holder != named.id => {
                self.inside(holder, named)?.compose(frame).ok()?
            }
            _ => frame,
        };
        Some(JointSide { component, frame })
    }

    /// The two sides of a joint. `None` where one of them has no frame on one
    /// component or on the world.
    #[must_use]
    pub fn of(&self, feature: &Feature, joint: &Joint) -> Option<[JointSide<'ir>; 2]> {
        let owner = self.owner(feature);
        let [first, second] = &joint.connectors;
        Some([self.side(owner, first)?, self.side(owner, second)?])
    }

    /// The place in the document of the coordinates of a side's `component`.
    /// `None` for one that the document places more than once.
    #[must_use]
    pub fn placement(&self, component: Option<&OccurrenceId>) -> Option<Transform> {
        let Some(component) = component else {
            return Some(Transform::identity());
        };
        let placed = self.records.occurrences.get(component.as_str()).copied()?;
        placement(&self.chain(placed)?, 0)
    }

    /// The occurrences from a definition that no occurrence places down to
    /// `occurrence`. `None` where the document places it more than once.
    fn chain(&self, occurrence: &'ir Occurrence) -> Option<Vec<&'ir Occurrence>> {
        if self.placements.owner(&occurrence.id).is_none() {
            return Some(vec![occurrence]);
        }
        self.placements.path_to(
            occurrence,
            |owner| self.placements.of(&owner.id).is_empty(),
            sole,
        )
    }

    /// The index in `chain` of the component that its last one moves with.
    fn holder(&self, chain: &[&Occurrence]) -> usize {
        chain
            .iter()
            .rposition(|step| self.rigid.contains(&step.id))
            .or_else(|| {
                chain
                    .iter()
                    .position(|step| self.inflexible.contains(&step.id))
            })
            .unwrap_or(chain.len() - 1)
    }

    /// The place of `inner` in the coordinates of `holder`.
    fn inside(&self, holder: &OccurrenceId, inner: &'ir Occurrence) -> Option<Transform> {
        let chain = self.chain(inner)?;
        let from = chain.iter().position(|step| step.id == *holder)? + 1;
        placement(&chain, from)
    }
}

/// The place of the last of `chain` in the definition of the one before
/// `from`, or in the document.
fn placement(chain: &[&Occurrence], from: usize) -> Option<Transform> {
    (from + 1..=chain.len()).try_fold(Transform::identity(), |placed, depth| {
        let step = InstanceState::of(&chain[..depth]).transform;
        placed.compose(step.unwrap_or_default()).ok()
    })
}

#[cfg(test)]
mod tests;
