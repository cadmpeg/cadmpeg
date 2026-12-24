// SPDX-License-Identifier: Apache-2.0
//! Exchanging the states that the current geometry holds (§5.4, §5.5).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::state_view::ResolvedState;
use super::states::{remove, upsert, ExtentIndex};
use super::EditError;
use crate::design::selection::{OccurrencePath, StepRef};
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{relist, InstanceBodies, ProductDefinition};
use crate::CadIr;

/// Appends to `bodies` each of `incoming` that it does not hold yet.
fn push_missing(bodies: &mut Vec<BodyId>, incoming: impl IntoIterator<Item = BodyId>) {
    let mut held: HashSet<BodyId> = bodies.iter().cloned().collect();
    for body in incoming {
        if held.insert(body.clone()) {
            bodies.push(body);
        }
    }
}

/// The definition whose instance the path starts at.
fn instance_owner<'a>(
    path: &OccurrencePath,
    members: &'a BTreeMap<OccurrenceId, ProductDefinitionId>,
    definitions: &'a [ProductDefinition],
) -> Option<&'a ProductDefinitionId> {
    let StepRef::Occurrence(occurrence) = &path.0.first()?.occurrence else {
        return None;
    };
    members.get(occurrence).or_else(|| {
        crate::products::owner(definitions, occurrence).map(|definition| &definition.id)
    })
}

impl CadIr {
    /// Removes `bodies` from the current geometry with the records only they
    /// reach, the names of the removed records, and the listings of the
    /// bodies on their definitions. A record that another body of the
    /// geometry reaches stays.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] where the references of a record cannot be read.
    pub fn retire_bodies(&mut self, bodies: &BTreeSet<BodyId>) -> Result<(), EditError> {
        let leaving = self.reached_only_by(bodies)?;
        self.drop_current_records(&leaving);
        Ok(())
    }

    /// The ids of the records of the current geometry that `bodies` reach and
    /// no other body of it reaches.
    pub(super) fn reached_only_by(
        &self,
        bodies: &BTreeSet<BodyId>,
    ) -> Result<BTreeSet<String>, EditError> {
        let (leaving, staying): (Vec<BodyId>, Vec<BodyId>) = self
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .partition(|body| bodies.contains(body));
        if leaving.is_empty() {
            return Ok(BTreeSet::new());
        }
        let extents = ExtentIndex::new(&self.geometry)?;
        let kept: HashSet<&str> = extents.ids(&staying)?.into_iter().collect();
        Ok(extents
            .ids(&leaving)?
            .into_iter()
            .filter(|id| !kept.contains(id))
            .map(str::to_owned)
            .collect())
    }

    /// Removes the records `leaving` from the current geometry, their names,
    /// and the listings of the bodies among them.
    pub(super) fn drop_current_records(&mut self, leaving: &BTreeSet<String>) {
        if leaving.is_empty() {
            return;
        }
        remove(&mut self.geometry, leaving);
        self.design
            .names
            .entries_mut()
            .retain(|entity, _| !leaving.contains(entity.id()));
        for definition in &mut self.model.product_definitions {
            definition
                .bodies
                .retain(|body| !leaving.contains(body.as_str()));
            for entry in &mut definition.instance_bodies {
                entry.bodies.retain(|body| !leaving.contains(body.as_str()));
            }
            definition
                .instance_bodies
                .retain(|entry| !entry.bodies.is_empty());
        }
    }

    /// Adds `state`, a stored state of `scope`, to the current geometry: its
    /// records replace the held records of the same ids, its names join
    /// [`Design::names`](crate::document::Design::names), each instance-body
    /// entry joins the definition that owns the first occurrence of its path,
    /// else the scope, and each other body is listed by its owner alone. The
    /// current states of the scope, the occurrence membership, and the poses
    /// stay as they are.
    pub fn install_state(&mut self, scope: &ProductDefinitionId, state: ResolvedState) {
        let members = state.members;
        let incoming = state.state;
        let instanced: HashSet<&BodyId> = incoming.instance_bodies.values().flatten().collect();
        let owned: Vec<(&BodyId, &ProductDefinitionId)> = state
            .records
            .bodies
            .iter()
            .filter(|body| !instanced.contains(&body.id))
            .map(|body| (&body.id, state.owners.get(&body.id).unwrap_or(scope)))
            .collect();
        if !instanced.is_empty() {
            for definition in &mut self.model.product_definitions {
                definition.bodies.retain(|body| !instanced.contains(body));
            }
        }
        relist(
            &mut self.model.product_definitions,
            |definition| &mut definition.bodies,
            &owned,
        );
        for (occurrence, bodies) in incoming.instance_bodies {
            let definitions = &mut self.model.product_definitions;
            let owner = instance_owner(&occurrence, &members, definitions)
                .unwrap_or(scope)
                .clone();
            let Some(definition) = definitions
                .iter_mut()
                .find(|definition| definition.id == owner)
            else {
                continue;
            };
            match definition
                .instance_bodies
                .iter_mut()
                .find(|entry| entry.occurrence == occurrence)
            {
                Some(entry) => push_missing(&mut entry.bodies, bodies),
                None => definition
                    .instance_bodies
                    .push(InstanceBodies { occurrence, bodies }),
            }
        }
        upsert(&mut self.geometry, state.records.into_owned());
        self.design.names.entries_mut().extend(incoming.names);
    }
}
