// SPDX-License-Identifier: Apache-2.0
//! The tools of a `Combine` whose body selections store the Design entities of
//! their bodies, and the components of the tools of a `Combine`
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;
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

/// The selections of a `Combine`, each with its operation record.
pub(crate) fn operations(scope: &DesignParameterScope) -> impl Iterator<Item = (u32, u32)> + '_ {
    let references = scope.reference_members();
    references
        .values()
        .copied()
        .step_by(2)
        .zip(references.values().copied().skip(1).step_by(2))
}

/// Read the tools of each `Combine` that no body recipe operand holds, and the
/// components of the other tools where their context is not that of the target.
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
                    let key = (stream, operand.scope_record_index, operand.record_index());
                    Some((key, operand.context_id.as_str()))
                })
                .collect::<HashMap<_, _>>()
        });
        let context = |record: u32| {
            recipes
                .get(&(stream.as_str(), scope.record_index, record))
                .copied()
        };
        let target = context(combine.target_record_index);
        let (mut tools, mut elsewhere) = (HashSet::new(), HashSet::new());
        for tool in combine.tools.iter().filter(|tool| {
            tool.external_identity.is_none() && tool.legacy_external_identity.is_none()
        }) {
            match context(tool.record_index) {
                None => {
                    tools.insert(tool.record_index);
                }
                Some(held) if !target.is_some_and(|target| target.eq_ignore_ascii_case(held)) => {
                    elsewhere.insert(tool.record_index);
                }
                Some(_) => {}
            }
        }
        if tools.is_empty() && elsewhere.is_empty() {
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
        let entities = operations(scope)
            .filter(|(_, selection)| tools.contains(selection))
            .filter_map(|(operation, selection)| {
                reader.combine_tool(scope.record_index, operation, selection)
            })
            .collect();
        let places = operations(scope)
            .filter(|(_, selection)| elsewhere.contains(selection))
            .filter_map(|(operation, selection)| {
                reader.tool_places(scope.record_index, operation, selection)
            })
            .filter(|located| located.places.own.keys != located.places.source.keys)
            .collect();
        scope.combine_tool_entities = entities;
        scope.combine_tool_places = places;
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
        if take_at(bytes, &mut at, ZERO_RUN.len())? != ZERO_RUN {
            return None;
        }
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

    pub(super) fn tool_places(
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
