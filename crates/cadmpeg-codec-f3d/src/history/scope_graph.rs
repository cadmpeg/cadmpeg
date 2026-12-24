// SPDX-License-Identifier: Apache-2.0
//! History-state index qualified by component-local Design and ASM history.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;

use crate::design::decode::meta::registers_other_component;
use crate::history_records::AsmHistory;
use crate::ids::native_stream;
use crate::records::bodies::DesignBodyBinding;
use crate::records::entity_header::SegmentType;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::recipes::DesignComponentNamingSpace;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;

/// The component of `naming_spaces` in the stream of the scope `id`, where all
/// are those of one component.
pub(crate) fn bound_component(
    naming_spaces: &[DesignComponentNamingSpace],
    id: &str,
) -> Option<u64> {
    let mut components = naming_spaces
        .iter()
        .filter(|space| native_stream(&space.id) == native_stream(id))
        .map(|space| space.component_record_index);
    let first = components.next()?;
    components
        .all(|component| component == first)
        .then_some(first)
}

/// The bound component of the stream of the scope `id`, where the stream
/// registers no other component in `types`.
pub(crate) fn sole_component(
    naming_spaces: &[DesignComponentNamingSpace],
    types: &[SegmentType],
    id: &str,
) -> Option<u64> {
    let component = bound_component(naming_spaces, id)?;
    (!registers_other_component(types, native_stream(id)?, component)).then_some(component)
}

/// Result of following one scope's preceding state through internal scopes.
pub(crate) enum ScopeHistoryPredecessor<'a> {
    /// The state chain reaches no projected parameter scope.
    None,
    /// The chain reaches one projected parameter scope.
    Scope(&'a DesignParameterScope),
    /// The state or history identity does not select one scope.
    Ambiguous,
}

pub(crate) enum ScopeHistoryBinding {
    Absent,
    Bound(HashMap<String, String>),
}

/// History-state index qualified by component-local Design and ASM history.
pub(crate) struct ScopeHistoryGraph<'a> {
    pub(crate) binding: ScopeHistoryBinding,
    pub(crate) component_namespaces: HashMap<String, ComponentHistoryNamespace>,
    pub(crate) scopes_by_state:
        HashMap<(String, ComponentHistoryNamespace, String, i64), Vec<&'a DesignParameterScope>>,
}

impl<'a> ScopeHistoryGraph<'a> {
    pub(crate) fn new(
        scopes: &'a [DesignParameterScope],
        body_bindings: &[DesignBodyBinding],
        body_recipe_operands: &[DesignBodyRecipeOperand],
        edge_recipes: crate::history::edge_recipe_scope::Sources<'_>,
        component_naming_spaces: &[DesignComponentNamingSpace],
        histories: &[AsmHistory],
        timelines: &[crate::records::entity_header::DesignFeatureTimeline],
    ) -> Self {
        let binding = if histories.is_empty() {
            ScopeHistoryBinding::Absent
        } else {
            ScopeHistoryBinding::Bound(crate::history::scope_histories::bind_scope_histories(
                scopes,
                body_bindings,
                body_recipe_operands,
                edge_recipes,
                histories,
                timelines,
                &mut Vec::new(),
            ))
        };
        let mut component_namespaces = HashMap::new();
        for scope in scopes {
            if let Some(namespace) = Self::component_namespace(scope, component_naming_spaces) {
                // discarded-value: each scope identity has one namespace.
                let _ = component_namespaces.insert(scope.id.clone(), namespace);
            }
        }
        let mut scopes_by_state: HashMap<_, Vec<_>> = HashMap::new();
        for scope in scopes {
            let (Some(stream), Some(state_id)) =
                (native_stream(&scope.id), scope.history_state_id())
            else {
                continue;
            };
            let history_id = match &binding {
                ScopeHistoryBinding::Absent => String::new(),
                ScopeHistoryBinding::Bound(bound) => {
                    let Some(history_id) = bound.get(&scope.id) else {
                        continue;
                    };
                    history_id.to_owned()
                }
            };
            let Some(component_namespace) = component_namespaces.get(&scope.id) else {
                continue;
            };
            let key = (
                stream.to_owned(),
                *component_namespace,
                history_id,
                state_id,
            );
            scopes_by_state.entry(key).or_default().push(scope);
        }
        Self {
            binding,
            component_namespaces,
            scopes_by_state,
        }
    }

    pub(crate) fn component_namespace(
        scope: &DesignParameterScope,
        component_naming_spaces: &[DesignComponentNamingSpace],
    ) -> Option<ComponentHistoryNamespace> {
        Self::component_namespace_at(&scope.id, scope.record_index, component_naming_spaces)
    }

    pub(crate) fn component_namespace_at(
        id: &str,
        record_index: u32,
        component_naming_spaces: &[DesignComponentNamingSpace],
    ) -> Option<ComponentHistoryNamespace> {
        let stream = native_stream(id)?;
        let mut stream_spaces = component_naming_spaces
            .iter()
            .filter(|space| native_stream(&space.id) == Some(stream))
            .peekable();
        if stream_spaces.peek().is_none() {
            return Some(ComponentHistoryNamespace::Aggregate);
        }
        stream_spaces
            .filter(|space| space.component_record_index <= u64::from(record_index))
            .max_by_key(|space| space.component_record_index)
            .map(|space| ComponentHistoryNamespace::Component(space.component_record_index))
    }

    pub(crate) fn history_id(&self, scope: &DesignParameterScope) -> Option<&str> {
        match &self.binding {
            ScopeHistoryBinding::Absent => Some(""),
            ScopeHistoryBinding::Bound(bound) => bound.get(&scope.id).map(String::as_str),
        }
    }

    pub(crate) fn state_key(
        &self,
        scope: &DesignParameterScope,
        state_id: i64,
    ) -> Option<(String, ComponentHistoryNamespace, String, i64)> {
        let (Some(stream), Some(namespace), Some(history_id)) = (
            native_stream(&scope.id),
            self.component_namespaces.get(&scope.id),
            self.history_id(scope),
        ) else {
            return None;
        };
        Some((
            stream.to_owned(),
            *namespace,
            history_id.to_owned(),
            state_id,
        ))
    }

    /// The one scope accepted by `held` whose result is `state` of the history
    /// of `scope`.
    pub(crate) fn state_scope<F>(
        &self,
        scope: &DesignParameterScope,
        state: i64,
        held: F,
    ) -> Option<&'a DesignParameterScope>
    where
        F: Fn(&DesignParameterScope) -> bool,
    {
        let key = self.state_key(scope, state)?;
        let mut scopes = self
            .scopes_by_state
            .get(&key)?
            .iter()
            .copied()
            .filter(|scope| held(scope));
        let found = scopes.next()?;
        scopes.next().is_none().then_some(found)
    }

    /// Follow `scope.previous_history_state_id()` until a scope accepted by
    /// `projected` is reached. Internal scopes preserve state continuity but
    /// are not themselves authored top-level features.
    pub(crate) fn predecessor<F>(
        &self,
        scope: &DesignParameterScope,
        projected: F,
    ) -> Result<ScopeHistoryPredecessor<'a>, CodecError>
    where
        F: Fn(&DesignParameterScope) -> bool,
    {
        let Some(mut state_id) = scope.previous_history_state_id() else {
            return Ok(ScopeHistoryPredecessor::None);
        };
        let Some(stream) = native_stream(&scope.id) else {
            return Ok(ScopeHistoryPredecessor::Ambiguous);
        };
        let Some(history_id) = self.history_id(scope) else {
            return Ok(ScopeHistoryPredecessor::Ambiguous);
        };
        let mut visited = HashSet::new();
        loop {
            let Some(component_namespace) = self.component_namespaces.get(&scope.id) else {
                return Ok(ScopeHistoryPredecessor::Ambiguous);
            };
            let Some(candidates) = self.scopes_by_state.get(&(
                stream.to_owned(),
                *component_namespace,
                history_id.to_owned(),
                state_id,
            )) else {
                return Ok(ScopeHistoryPredecessor::None);
            };
            let [candidate] = candidates.as_slice() else {
                return Ok(ScopeHistoryPredecessor::Ambiguous);
            };
            if candidate.id == scope.id {
                if visited.is_empty() {
                    return Ok(ScopeHistoryPredecessor::None);
                }
                return Err(CodecError::Malformed(
                    "Design scope history-state dependency is cyclic".into(),
                ));
            }
            if projected(candidate) {
                return Ok(ScopeHistoryPredecessor::Scope(candidate));
            }
            if !visited.insert(candidate.id.as_str()) {
                return Err(CodecError::Malformed(
                    "Design scope history-state dependency is cyclic".into(),
                ));
            }
            let Some(previous_state_id) = candidate.previous_history_state_id() else {
                return Ok(ScopeHistoryPredecessor::None);
            };
            if candidate.history_state_id() == Some(previous_state_id) {
                return Ok(ScopeHistoryPredecessor::None);
            }
            state_id = previous_state_id;
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum ComponentHistoryNamespace {
    Aggregate,
    Component(u64),
}
