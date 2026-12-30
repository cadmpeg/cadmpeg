// SPDX-License-Identifier: Apache-2.0
//! The `Combine` tools whose selections store the entities of their bodies.

use std::collections::HashMap;

use cadmpeg_core::decode::unique_index;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::Exactness;

use super::super::records::Records;
use super::{
    body_identity, integer_native_record, ExpectedKind, FeatureWalker, LiveState, OperandKey,
};
use crate::history::combine_tool_entity::entity_body;

/// The body whose entity a `Combine` tool stores, or why the design does not
/// name it.
pub(super) type ToolBody<'a> = Result<EntityBody<'a>, &'static str>;

#[derive(Clone, Copy)]
pub(super) struct EntityBody<'a> {
    body: &'a BodyId,
    /// Whether the locator of the tool names another component.
    disputed: bool,
}

pub(super) type ToolBodies<'a> = HashMap<OperandKey<'a>, Option<ToolBody<'a>>>;

pub(super) fn bodies(records: &Records) -> ToolBodies<'_> {
    let rows = std::cell::OnceCell::new();
    unique_index(records.design_parameter_scopes.iter().flat_map(|scope| {
        let rows = &rows;
        scope.combine_tool_entities.iter().filter_map(move |tool| {
            let stream = native_stream(&scope.id)?;
            let body = entity_body(
                stream,
                tool,
                rows.get_or_init(|| BodyRows::new(&records.design_body_bindings)),
                &records.design_component_naming_spaces,
            )
            .map(|body| EntityBody {
                body,
                disputed: tool.is_located_elsewhere(),
            });
            Some(((stream, scope.record_index, tool.record_index), body))
        })
    }))
}

impl FeatureWalker<'_, '_> {
    pub(super) fn stored_tool(
        &self,
        pick: &Picked,
        expected: ExpectedKind,
        asm_slot_direct: bool,
    ) -> Option<(u32, ToolBody<'_>)> {
        if asm_slot_direct
            || expected != ExpectedKind::Body
            || pick.resolved.is_some()
            || pick.target != (PickTarget::Native { within: None })
        {
            return None;
        }
        let record = integer_native_record(pick)?;
        let key = (self.stream, self.scope_record_index, record);
        let tool = self.slots.tool_bodies.get(&key).copied().flatten()?;
        Some((record, tool))
    }

    pub(super) fn resolve_stored_tool(
        &self,
        stored: &[&LiveState],
        (record, tool): (u32, ToolBody<'_>),
    ) -> Option<(Vec<EntityRef>, Exactness)> {
        let found = tool.and_then(|tool| {
            body_identity::bound(tool.body, &self.states.pool, stored)
                .map(|body| (body, tool.disputed))
                .ok_or("no input state of the Combine holds the body")
        });
        match found {
            Ok((body, disputed)) => {
                let exactness = if disputed {
                    Exactness::Inferred
                } else {
                    Exactness::Derived
                };
                Some((vec![EntityRef::Body(body)], exactness))
            }
            Err(reason) => {
                self.unbound_tools.borrow_mut().insert(record, reason);
                None
            }
        }
    }
}
