// SPDX-License-Identifier: Apache-2.0
//! The tools of a `Combine` whose body selections store the Design entities of
//! their bodies
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::{guid, take_record_reference, Reader};
use crate::container::ContainerScan;
use crate::design::decode::body_consumers::OPERAND_GROUP_TYPE_GUID;
use crate::layout::compact_owner_body_carrier as identity;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::combine::{
    DesignCombineToolEntity, DesignCombineToolPlaces,
};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;

pub(super) const DIRECT_SELECTION_TYPE_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
pub(super) const IDENTITY_TYPE_GUID: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";
const INDEXED_HEADER_LEN: usize = 11;
const ZERO_RUN: [u8; 10] = [0; 10];

/// Read the tools of each `Combine` that no body recipe operand holds.
pub(crate) fn bind(
    scan: &ContainerScan<'_>,
    scopes: &mut [DesignParameterScope],
    operands: &[DesignBodyRecipeOperand],
) -> Result<(), CodecError> {
    let mut recipes = None;
    let mut readers = HashMap::new();
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id).map(str::to_owned) else {
            continue;
        };
        let Some(combine) = scope.combine_operation() else {
            continue;
        };
        let recipes = recipes.get_or_insert_with(|| {
            operands
                .iter()
                .filter_map(|operand| {
                    let stream = native_stream(&operand.id)?;
                    Some((stream, operand.scope_record_index, operand.record_index()))
                })
                .collect::<HashSet<_>>()
        });
        let tools = combine
            .tools
            .iter()
            .filter(|tool| {
                tool.external_identity.is_none()
                    && tool.legacy_external_identity.is_none()
                    && !recipes.contains(&(stream.as_str(), scope.record_index, tool.record_index))
            })
            .map(|tool| tool.record_index)
            .collect::<HashSet<_>>();
        if tools.is_empty() {
            continue;
        }
        let reader = match readers.entry(stream) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => {
                let reader = Reader::open(scan, slot.key())?;
                slot.insert(reader)
            }
        };
        let Some(reader) = reader else {
            continue;
        };
        let references = scope.reference_members();
        let entities = references
            .values()
            .step_by(2)
            .zip(references.values().skip(1).step_by(2))
            .filter(|(_, selection)| tools.contains(*selection))
            .filter_map(|(operation, selection)| {
                reader.combine_tool(scope.record_index, *operation, *selection)
            })
            .collect();
        scope.combine_tool_entities = entities;
    }
    Ok(())
}

impl Reader<'_> {
    pub(super) fn combine_tool(
        &self,
        scope: u32,
        operation: u32,
        selection: u32,
    ) -> Option<DesignCombineToolEntity> {
        let (body_entity_suffix, context_id) = self.stored_entity(selection)?;
        Some(DesignCombineToolEntity {
            record_index: selection,
            body_entity_suffix,
            context_id,
            located: self.tool_places(scope, operation, selection),
        })
    }

    fn stored_entity(&self, selection: u32) -> Option<(u32, DesignRelaxedGuidText)> {
        let (start, end, _) = self.frame(selection, DIRECT_SELECTION_TYPE_GUID, |version| {
            version == 1
        })?;
        let bytes = self.bytes.get(..end)?;
        let mut at = start.checked_add(INDEXED_HEADER_LEN)?;
        let zero_end = at.checked_add(ZERO_RUN.len())?;
        if bytes.get(at..zero_end)? != ZERO_RUN {
            return None;
        }
        at = zero_end;
        let (record, _) = take_record_reference(bytes, &mut at)?;
        if View::u32_le_at(bytes, at)? != 1 {
            return None;
        }
        let (_, context_at) = guid(bytes, at.checked_add(4_usize)?)?;
        let (context, form_at) = guid(bytes, context_at)?;
        let form = [
            View::u32_le_at(bytes, form_at),
            View::u32_le_at(bytes, form_at.checked_add(4_usize)?),
            View::u32_le_at(bytes, form_at.checked_add(8_usize)?),
        ];
        if form != [Some(2), Some(0), Some(1)] {
            return None;
        }
        let (start, end, _) = self.frame(record, IDENTITY_TYPE_GUID, |version| version == 0)?;
        let record = self.bytes.get(start..end)?;
        if record.len() != identity::LEN
            || record.get(identity::ZERO_PREFIX..identity::BODY_SUFFIX)? != ZERO_RUN
        {
            return None;
        }
        let entity = View::u64_le_at(record, identity::BODY_SUFFIX)?;
        Some((u32::try_from(entity).ok()?, context))
    }

    fn tool_places(
        &self,
        scope: u32,
        operation: u32,
        selection: u32,
    ) -> Option<DesignCombineToolPlaces> {
        let (start, end, _) =
            self.frame(operation, OPERAND_GROUP_TYPE_GUID, |version| version == 1)?;
        let record = self.bytes.get(start..end)?;
        let count_at = PropertyBlock::read(record, 20)?.end();
        if View::u32_le_at(record, count_at)? != 1 {
            return None;
        }
        let mut at = count_at.checked_add(4_usize)?;
        let (member, _) = take_record_reference(record, &mut at)?;
        if member != selection {
            return None;
        }
        let (own, _) = take_record_reference(record, &mut at)?;
        let (tool, _) = take_record_reference(record, &mut at)?;
        let own = self.place(scope, own)?;
        let tool = self.place(scope, tool)?;
        Some(DesignCombineToolPlaces {
            context_id: tool.context,
            places: DesignProfilePlaces {
                group_record_index: operation,
                own: own.place,
                source: tool.place,
            },
        })
    }
}
