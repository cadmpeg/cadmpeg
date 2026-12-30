// SPDX-License-Identifier: Apache-2.0
//! The design scope of a definition, stated where a document has none.

use crate::design::container::{Container, Folder, OrderedKind, Rollback, UnorderedKind};
use crate::design::feature::Feature;
use crate::design::ids::ContainerId;
use crate::design::refs::Member;
use crate::design::scope::DesignScope;
use crate::document::{CadIr, Design};
use crate::ids::ProductDefinitionId;

impl Design {
    /// Adds `features` and the unordered group `id` that lists them: records
    /// of a source that states no order between them.
    pub fn add_feature_group(&mut self, id: ContainerId, features: Vec<Feature>) {
        self.containers.push(Container::Unordered {
            id,
            name: None,
            kind: UnorderedKind::Group,
            members: features
                .iter()
                .map(|feature| Member::Feature(feature.id.clone()))
                .collect(),
        });
        self.features.extend(features);
    }
}

impl CadIr {
    /// The design scope of `definition`. A document without one takes a scope
    /// after its others that states no design, and as unproduced the bodies
    /// that the document holds for it.
    pub fn scope_entry(&mut self, definition: &ProductDefinitionId) -> &mut DesignScope {
        let scopes = &self.design.scopes;
        let held = scopes
            .iter()
            .position(|scope| &scope.definition == definition);
        let at = held.unwrap_or_else(|| {
            let mut scope = DesignScope::new(definition.clone());
            scope.unproduced = self.unproduced_bodies(&scope);
            self.design.scopes.push(scope);
            self.design.scopes.len() - 1
        });
        &mut self.design.scopes[at]
    }

    /// Adds `features` as the unordered group `id` at the root of the design
    /// scope of `definition`: assembly records that belong to no part history.
    pub fn add_scope_group(
        &mut self,
        definition: &ProductDefinitionId,
        id: ContainerId,
        features: Vec<Feature>,
    ) {
        self.design.add_feature_group(id.clone(), features);
        self.scope_entry(definition).roots.push(id);
    }

    /// Adds `features` as the ordered timeline container `id` at the root of
    /// the design scope of `definition`.
    pub fn add_scope_timeline(
        &mut self,
        definition: &ProductDefinitionId,
        id: ContainerId,
        features: Vec<Feature>,
        folders: Vec<Folder>,
        rollback: Option<Rollback>,
    ) {
        self.design.containers.push(Container::Ordered {
            id: id.clone(),
            name: None,
            kind: OrderedKind::Timeline,
            members: features
                .iter()
                .map(|feature| Member::Feature(feature.id.clone()))
                .collect(),
            folders,
            rollback,
            placement: None,
        });
        self.design.features.extend(features);
        self.scope_entry(definition).roots.push(id);
    }
}
