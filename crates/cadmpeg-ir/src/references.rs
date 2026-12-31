// SPDX-License-Identifier: Apache-2.0
//! Instance targets.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::design::refs::StateRef;
use crate::design::selection::OccurrencePath;

/// A model-class target that can name an instance: an entity, the placed
/// instance whose prototype holds it, and the state whose geometry holds it.
///
/// A whole placed instance is its last occurrence as `entity` with the steps
/// above it as `path`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{E}InstanceTarget"))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(hand)]
pub struct InstanceTarget<E> {
    /// The targeted entity.
    pub entity: E,
    /// The placed instance whose prototype holds `entity`, outermost
    /// occurrence first. `None` targets the entity in the definition that
    /// owns it, and so in every placement of that definition.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path"
    )]
    pub path: Option<OccurrencePath>,
    /// The state whose geometry holds `entity`, in the scope of the
    /// definition that holds it. `None` is the current geometry, or, with a
    /// `path`, the geometry of the configuration that instance selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_state"
    )]
    pub state: Option<StateRef>,
}

walks!([E: crate::nodes::Entity] InstanceTarget<E>, this, visit => {
    let Self {
        entity,
        path,
        state,
    } = this;
    if visit.target(entity, path, state) {
        step!(visit, "entity", entity);
        step!(visit, "path", path);
        step!(visit, "state", state);
    }
});

impl crate::nodes::Entity for crate::ids::BodyId {
    fn topology(&self) -> Option<(&str, &str)> {
        Some(("bodies", self.as_str()))
    }
}

impl<E> InstanceTarget<E> {
    /// A target on `entity` in the definition that owns it, in the current
    /// geometry.
    #[must_use]
    pub const fn new(entity: E) -> Self {
        Self {
            entity,
            path: None,
            state: None,
        }
    }

    /// The entity, where the target names neither a placed instance nor a
    /// state, and so is the entity as the document holds it.
    #[must_use]
    pub fn current(&self) -> Option<&E> {
        (self.path.is_none() && self.state.is_none()).then_some(&self.entity)
    }
}

impl<E> InstanceTarget<E> {
    pub(crate) fn clear_design(&mut self) -> bool {
        let mut changed = self.state.take().is_some();
        for step in self.path.iter_mut().flat_map(|path| path.0.iter_mut()) {
            if step
                .configuration
                .as_ref()
                .is_some_and(crate::design::refs::ConfigurationRef::is_local)
            {
                step.configuration = None;
                changed = true;
            }
        }
        changed
    }
}

impl<E> From<E> for InstanceTarget<E> {
    fn from(entity: E) -> Self {
        Self::new(entity)
    }
}

cadmpeg_core::named_optional_field!(deserialize_path, OccurrencePath, "path");
cadmpeg_core::named_optional_field!(deserialize_state, StateRef, "state");

#[cfg(test)]
mod tests;
