// SPDX-License-Identifier: Apache-2.0
//! Inserting a new member into a container (§4).
//!
//! Insertion adds a member with the records it owns, and marks `Stale` every
//! evaluation and current state at or after the member's position, and every
//! one that depends on a feature at or after it.

use std::collections::BTreeSet;

use serde_json::Value as Json;

use crate::design::container::Container;
use crate::design::ids::ContainerId;
use crate::design::refs::Member;
use crate::document::Design;
use crate::queries::history::{currents, visit_owned_by_features, Graph, History, MemberOwner};
use crate::queries::{malformed, EditError};
use crate::CadIr;

pub(super) fn design_ids(design: &Design) -> Result<BTreeSet<String>, EditError> {
    let json = crate::hash::finite_json::to_json_value(design).map_err(malformed)?;
    let mut found = BTreeSet::new();
    for records in json
        .as_object()
        .into_iter()
        .flat_map(|arenas| arenas.values())
    {
        for record in records.as_array().into_iter().flatten() {
            if let Some(id) = record.get("id").and_then(Json::as_str) {
                found.insert(id.to_owned());
            }
        }
    }
    Ok(found)
}

fn new_member(records: &Design) -> Result<Member, EditError> {
    let refuse = |reason: String| Err(EditError::NotOneMember(reason));
    let others = [
        ("scopes", records.scopes.is_empty()),
        ("sheet_metal_rules", records.sheet_metal_rules.is_empty()),
        ("configurations", records.configurations.is_empty()),
        ("arrangements", records.arrangements.is_empty()),
        ("publications", records.publications.is_empty()),
        ("evaluations", records.evaluations.is_empty()),
        ("welds", records.welds.is_empty()),
        ("cable_routes", records.cable_routes.is_empty()),
        ("motion_studies", records.motion_studies.is_empty()),
        ("motion_traces", records.motion_traces.is_empty()),
        ("contact_sets", records.contact_sets.is_empty()),
        (
            "configuration_rules",
            records.configuration_rules.is_empty(),
        ),
        ("names", records.names.entries().is_empty()),
    ];
    if let Some((arena, _)) = others.iter().find(|(_, empty)| !empty) {
        return refuse(format!("{arena} hold records no member owns"));
    }
    let features: BTreeSet<&str> = records
        .features
        .iter()
        .map(|feature| feature.id.as_str())
        .collect();
    let containers: BTreeSet<&str> = records
        .containers
        .iter()
        .map(|container| container.id().as_str())
        .collect();
    let mut held = BTreeSet::new();
    for container in &records.containers {
        for member in container.members() {
            let known = match member {
                Member::Feature(feature) => features.contains(feature.as_str()),
                Member::Container(inner) => containers.contains(inner.as_str()),
            };
            if !known {
                return refuse(format!(
                    "{member:?} is a member of a container and not a record"
                ));
            }
            held.insert(member.clone());
        }
    }
    let mut tops = records
        .features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .chain(
            records
                .containers
                .iter()
                .map(|container| Member::Container(container.id().clone())),
        )
        .filter(|member| !held.contains(member));
    let (Some(member), None) = (tops.next(), tops.next()) else {
        return refuse("not exactly one feature or container is in no container".into());
    };
    let mut unowned = false;
    visit_owned_by_features(records, |_, _, owner| {
        if !matches!(
            owner,
            Some(MemberOwner::Feature(feature)) if features.contains(feature.as_str())
        ) && !matches!(
            owner,
            Some(MemberOwner::Container(container)) if containers.contains(container.as_str())
        ) {
            unowned = true;
        }
    });
    if unowned {
        return refuse("a record is owned by no feature or container of the records".into());
    }
    Ok(member)
}

impl CadIr {
    pub(super) fn features_after_edit(
        &self,
        history: &History,
        member: &Member,
    ) -> Result<BTreeSet<crate::design::ids::FeatureId>, EditError> {
        let graph = Graph::new(&self.design, history)?;
        let seeds = history
            .features_from(member)
            .into_iter()
            .map(crate::queries::history::DependencyNode::Feature);
        Ok(graph
            .dependents(history, &currents(&self.design), seeds)
            .features)
    }

    #[doc(hidden)]
    pub fn insert_member(
        &mut self,
        container: &ContainerId,
        index: usize,
        records: Design,
    ) -> Result<(), EditError> {
        let member = new_member(&records)?;
        let taken = design_ids(&self.design)?;
        if let Some(id) = design_ids(&records)?
            .into_iter()
            .find(|id| taken.contains(id))
        {
            return Err(EditError::DuplicateId(id));
        }
        let record = self
            .design
            .containers
            .iter_mut()
            .find(|candidate| candidate.id() == container)
            .ok_or_else(|| EditError::UnknownContainer(container.clone()))?;
        match record {
            Container::Ordered {
                members, folders, ..
            } => {
                if index > members.len() {
                    return Err(EditError::IndexOutOfRange {
                        container: container.clone(),
                        index,
                    });
                }
                for folder in folders.iter_mut() {
                    folder.insert_member(index);
                }
                members.insert(index, member.clone());
            }
            Container::Unordered { members, .. } => {
                members.insert(member.clone());
            }
            Container::Unstated { .. } => {
                return Err(EditError::Unstated(container.as_str().to_owned()));
            }
        }
        let design = &mut self.design;
        design.containers.extend(records.containers);
        design.features.extend(records.features);
        design.sketches.extend(records.sketches);
        design.sketch_entities.extend(records.sketch_entities);
        design.sketch_constraints.extend(records.sketch_constraints);
        design.spatial_sketches.extend(records.spatial_sketches);
        design
            .spatial_sketch_entities
            .extend(records.spatial_sketch_entities);
        design
            .spatial_sketch_constraints
            .extend(records.spatial_sketch_constraints);
        design.parameters.extend(records.parameters);
        design.spreadsheets.extend(records.spreadsheets);
        design.programs.extend(records.programs);
        design.finalize();
        let history = History::new(&self.design);
        let features = self.features_after_edit(&history, &member)?;
        self.mark_states_stale(&history, &features);
        Ok(())
    }
}
