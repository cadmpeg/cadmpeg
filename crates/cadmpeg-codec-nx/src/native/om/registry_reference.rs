// SPDX-License-Identifier: Apache-2.0
//! Class-terminal joins to bounded raw reference declarations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::ClassDefinition;
use crate::container::Container;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

/// Raw declaration selected by the class's one-based reference token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RegistryReferenceDeclaration {
    name: String,
    code: u8,
    source_offset: u64,
}

impl RegistryReferenceDeclaration {
    pub(super) fn validate(&self, class: &ClassDefinition) -> Result<(), String> {
        let end = self
            .source_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(self.name.len()))
            .and_then(|end| end.checked_add(2));
        if self.name.len() > 254
            || !self.name.starts_with("UGS::")
            || !self.name.bytes().all(|byte| (0x20..0x7f).contains(&byte))
            || self.source_offset < class.definition.section_offset
            || end.is_none_or(|end| end > class.definition.source_offset)
        {
            return Err(
                "ClassDefinition registry_reference_declaration is not a preceding raw declaration"
                    .into(),
            );
        }
        Ok(())
    }
}

pub(super) fn join_references(
    container: &Container,
    classes: &mut [ClassDefinition],
) -> Result<(), CodecError> {
    let mut start = 0;
    while start < classes.len() {
        let first = &classes[start];
        let count = classes[start..]
            .iter()
            .take_while(|class| {
                class.definition.source_entry == first.definition.source_entry
                    && class.definition.section_offset == first.definition.section_offset
            })
            .count();
        let end = start
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("nx registry reference run end overflow"))?;
        let Some(span) = first
            .definition
            .source_offset
            .checked_sub(first.definition.section_offset)
        else {
            start = end;
            continue;
        };
        let Some(bytes) = container.bounded_entry_bytes(first.definition.section_offset, span)
        else {
            start = end;
            continue;
        };
        if let Some(references) = crate::om::registry::reference_declarations(bytes) {
            for class in &mut classes[start..end] {
                let Some(layout) = class.registry_layout() else {
                    continue;
                };
                let Some(reference) = layout
                    .reference
                    .get()
                    .checked_sub(1_u32)
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| references.get(index))
                else {
                    continue;
                };
                let source_offset = class
                    .definition
                    .section_offset
                    .checked_add(cadmpeg_core::decode::u64_from_index(reference.offset))
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "{} exceeds its local bound",
                            "nx registry reference source offset"
                        ))
                    })?;
                class.registry_reference_declaration = Some(RegistryReferenceDeclaration {
                    name: (reference.name).to_owned(),
                    code: reference.code,
                    source_offset,
                });
            }
        }
        start = end;
    }
    Ok(())
}
