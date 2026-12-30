// SPDX-License-Identifier: Apache-2.0
//! Exchanging the states that the current geometry holds (§5.4, §5.5).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::design::selection::OccurrencePath;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{relist, InstanceBodies, ProductDefinition};
use crate::queries::entities::{upsert, ExtentIndex};
use crate::queries::state_view::ResolvedState;
use crate::queries::EditError;
use crate::CadIr;

fn push_missing(bodies: &mut Vec<BodyId>, incoming: impl IntoIterator<Item = BodyId>) {
    let mut held: HashSet<BodyId> = bodies.iter().cloned().collect();
    for body in incoming {
        if held.insert(body.clone()) {
            bodies.push(body);
        }
    }
}

fn instance_owner<'a>(
    path: &OccurrencePath,
    members: &'a BTreeMap<OccurrenceId, ProductDefinitionId>,
    definitions: &'a [ProductDefinition],
) -> Option<&'a ProductDefinitionId> {
    let occurrence = path.first_occurrence_id()?;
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

    pub(super) fn drop_current_records(&mut self, leaving: &BTreeSet<String>) {
        if leaving.is_empty() {
            return;
        }
        self.geometry.retain_records(&|id| !leaving.contains(id));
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
    /// else the scope, each occurrence in `state.members` moves to its stated
    /// owner, and each other body is listed by its owner alone. The current
    /// states of the scope and the poses stay as they are.
    pub fn install_state(&mut self, scope: &ProductDefinitionId, state: ResolvedState) {
        let members = state.members;
        let incoming = state.state;
        let owned_members: Vec<(&OccurrenceId, &ProductDefinitionId)> = members.iter().collect();
        relist(
            &mut self.model.product_definitions,
            |definition| &mut definition.occurrences,
            &owned_members,
        );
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
                None => definition.instance_bodies.push(InstanceBodies {
                    bodies,
                    ..InstanceBodies::new(occurrence)
                }),
            }
        }
        upsert(&mut self.geometry, state.records.into_owned());
        self.design.names.entries_mut().extend(incoming.names);
    }
}
