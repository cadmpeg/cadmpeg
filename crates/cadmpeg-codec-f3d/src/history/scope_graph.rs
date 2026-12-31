// SPDX-License-Identifier: Apache-2.0
//! History-state index qualified by component-local Design and ASM history.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;

use crate::design::decode::meta::registers_other_component;
use crate::design::scope_histories::{HistoryDraft, ScopeHistories};
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;

fn bound_component(naming_spaces: &[DesignComponentNamingSpace], id: &str) -> Option<u64> {
    let mut components = naming_spaces
        .iter()
        .filter(|space| native_stream(&space.id) == native_stream(id))
        .map(|space| space.component_record_index);
    let first = components.next()?;
    components
        .all(|component| component == first)
        .then_some(first)
}

pub(crate) fn sole_component(
    naming_spaces: &[DesignComponentNamingSpace],
    types: &[SegmentType],
    id: &str,
) -> Option<u64> {
    let component = bound_component(naming_spaces, id)?;
    (!registers_other_component(types, native_stream(id)?, component)).then_some(component)
}

pub(crate) enum ScopeHistoryPredecessor<'a> {
    None,
    Scope(&'a DesignParameterScope),
    Ambiguous,
    Cyclic,
}

enum ScopeHistoryBinding<'a> {
    Absent,
    Derived(HistoryDraft),
    Settled(&'a ScopeHistories),
}

impl ScopeHistoryBinding<'_> {
    /// The history of a scope. The scopes of a document without histories
    /// share one unnamed history.
    fn of(&self, scope: &str) -> Option<&str> {
        match self {
            Self::Absent => Some(""),
            Self::Derived(draft) => draft.of(scope),
            Self::Settled(histories) => histories.of(scope),
        }
    }
}

pub(crate) struct ScopeHistoryGraph<'a> {
    binding: ScopeHistoryBinding<'a>,
    pub(crate) component_namespaces: HashMap<String, ComponentHistoryNamespace>,
    pub(crate) scopes_by_state:
        HashMap<(String, ComponentHistoryNamespace, String, i64), Vec<&'a DesignParameterScope>>,
}

impl<'a> ScopeHistoryGraph<'a> {
    /// The graph of the histories that the decoder settled.
    pub(crate) fn settled(native: &'a F3dNative, histories: &'a ScopeHistories) -> Self {
        let binding = if native.asm_histories.is_empty() {
            ScopeHistoryBinding::Absent
        } else {
            ScopeHistoryBinding::Settled(histories)
        };
        Self::of_binding(
            &native.design_parameter_scopes,
            &native.design_component_naming_spaces,
            binding,
        )
    }

    /// The graph of the histories that the native records alone give.
    pub(crate) fn new(
        scopes: &'a [DesignParameterScope],
        body_bindings: &[DesignBodyBinding],
        body_recipe_operands: &[DesignBodyRecipeOperand],
        edge_recipes: crate::history::edge_recipe_scope::Sources<'_>,
        component_naming_spaces: &[DesignComponentNamingSpace],
        histories: &[AsmHistory],
        timelines: &[cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline],
    ) -> Self {
        let binding = if histories.is_empty() {
            ScopeHistoryBinding::Absent
        } else {
            ScopeHistoryBinding::Derived(crate::history::scope_histories::read(
                scopes,
                body_bindings,
                body_recipe_operands,
                edge_recipes,
                histories,
                timelines,
                &mut Vec::new(),
            ))
        };
        Self::of_binding(scopes, component_naming_spaces, binding)
    }

    fn of_binding(
        scopes: &'a [DesignParameterScope],
        component_naming_spaces: &[DesignComponentNamingSpace],
        binding: ScopeHistoryBinding<'a>,
    ) -> Self {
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
            let Some(history_id) = binding.of(&scope.id).map(str::to_owned) else {
                continue;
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
        self.binding.of(&scope.id)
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
                return Ok(if visited.is_empty() {
                    ScopeHistoryPredecessor::None
                } else {
                    ScopeHistoryPredecessor::Cyclic
                });
            }
            if projected(candidate) {
                return Ok(ScopeHistoryPredecessor::Scope(candidate));
            }
            if !visited.insert(candidate.id.as_str()) {
                return Ok(ScopeHistoryPredecessor::Cyclic);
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
