// SPDX-License-Identifier: Apache-2.0
//! Component occurrence ownership and placements carried by paste scopes.

use super::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use super::scope::DesignParameterScope;
use crate::layout::{
    copy_paste_identity_source_prefix as copy_identity_prefix, copy_paste_prefix as copy_prefix,
    cut_paste_prefix as cut_prefix,
};
use crate::records::mesh::DesignRelaxedGuidText;
use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_core::decode::u64_from_index;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(
    deserialize_target_owner_collection_record_index,
    u32,
    "target_owner_collection_record_index"
);

pub const CONTEXT_TYPE: &str = "C3423E04-7E85-4B44-8E31-A5FA9C100052";
pub const OWNER_TYPE: &str = "3A6D1E62-99F8-4E32-BAAA-DBA0A2CFB27C";
pub const COMPONENT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignOccurrenceTransferMode {
    Copy,
    Reparent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignOccurrenceTransferIntent {
    pub mode: DesignOccurrenceTransferMode,
    pub relation_record_index: Option<u32>,
    pub occurrence_record_index: Option<u32>,
    pub component_record_index: Option<u64>,
    pub source_owner_component_record_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_owner_collection_record_index"
    )]
    pub target_owner_collection_record_index: Option<u32>,
    pub target_owner_component_record_index: Option<u32>,
    pub source_transform: Option<SketchPlacementMatrix>,
    pub target_transform: Option<SketchPlacementMatrix>,
}

impl DesignOccurrenceTransferIntent {
    pub fn valid_for_scope(&self, scope: &DesignParameterScope) -> bool {
        let family_matches = match self.mode {
            DesignOccurrenceTransferMode::Copy => scope.kind_name() == "CopyPaste",
            DesignOccurrenceTransferMode::Reparent => scope.kind_name() == "CutPaste",
        };
        let relation_matches = self
            .relation_record_index
            .is_none_or(|index| scope.reference_members().values().copied().eq([index]));
        let mode_fields_match = match self.mode {
            DesignOccurrenceTransferMode::Copy => {
                self.source_owner_component_record_index.is_none()
            }
            DesignOccurrenceTransferMode::Reparent => true,
        };
        let indices_nonzero = [
            self.relation_record_index,
            self.occurrence_record_index,
            self.source_owner_component_record_index,
            self.target_owner_component_record_index,
            self.target_owner_collection_record_index,
        ]
        .into_iter()
        .flatten()
        .all(|index| index != 0)
            && self
                .component_record_index
                .is_none_or(|index| index != 0 && u32::try_from(index).is_ok());
        family_matches
            && indices_nonzero
            && relation_matches
            && mode_fields_match
            && self
                .occurrence_record_index
                .is_none_or(|_| self.relation_record_index.is_some())
            && self
                .component_record_index
                .is_none_or(|_| self.occurrence_record_index.is_some())
            && self
                .target_owner_component_record_index
                .is_none_or(|_| self.relation_record_index.is_some())
            && self
                .target_owner_collection_record_index
                .is_none_or(|_| self.relation_record_index.is_some())
            && self
                .source_owner_component_record_index
                .is_none_or(|_| self.mode == DesignOccurrenceTransferMode::Reparent)
    }

    pub fn links_valid(
        &self,
        scope: &DesignParameterScope,
        before_scope: impl Fn(u32) -> bool,
        before: impl Fn(u32, u32) -> bool,
        has_type: impl Fn(u32, &str) -> bool,
    ) -> bool {
        self.valid_for_scope(scope)
            && self
                .target_owner_collection_record_index
                .is_none_or(|index| before_scope(index) && has_type(index, OWNER_TYPE))
            && self.relation_record_index.is_none_or(&before_scope)
            && self.occurrence_record_index.is_none_or(|index| {
                before_scope(index) && has_type(index, OCCURRENCE_PLACEMENT_TYPE_GUID)
            })
            && self.component_record_index.is_none_or(|index| {
                u32::try_from(index)
                    .ok()
                    .is_some_and(|index| before_scope(index) && has_type(index, COMPONENT_TYPE))
            })
            && self
                .source_owner_component_record_index
                .is_none_or(|index| before_scope(index) && has_type(index, COMPONENT_TYPE))
            && self
                .target_owner_component_record_index
                .is_none_or(|index| before_scope(index) && has_type(index, COMPONENT_TYPE))
            && self
                .occurrence_record_index
                .zip(self.relation_record_index)
                .is_none_or(|(occurrence, relation)| before(occurrence, relation))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignOccurrenceTransfer {
    pub relation_record_index: u32,
    pub occurrence_record_index: u32,
    pub component_record_index: u64,
    pub target_owner: DesignPasteOwner,
    pub target_transform: SketchPlacementMatrix,
    pub target_transform_offset: Option<u64>,
    pub source: DesignOccurrenceTransferSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesignOccurrenceTransferSource {
    Cut {
        removal_record_index: u32,
        source_relation_record_index: u32,
        source_owner: DesignPasteOwner,
        occurrence_key: DesignRelaxedGuidText,
    },
    Copy {
        source_transform: SketchPlacementMatrix,
        source_transform_offset: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignPasteOwner {
    /// Record index of the owner collection.
    pub collection: u32,
    /// Record index of the context that holds the collection.
    pub context: u32,
    /// Record index of the containing component aggregate.
    pub component: u32,
}

impl DesignPasteOwner {
    fn indices(&self) -> [u32; 3] {
        [self.component, self.context, self.collection]
    }
}

impl DesignOccurrenceTransfer {
    pub fn record_indices(&self) -> impl Iterator<Item = u32> {
        let source = match &self.source {
            DesignOccurrenceTransferSource::Cut {
                removal_record_index,
                source_relation_record_index,
                source_owner,
                ..
            } => [
                Some(*removal_record_index),
                Some(*source_relation_record_index),
                Some(source_owner.component),
                Some(source_owner.context),
                Some(source_owner.collection),
            ],
            DesignOccurrenceTransferSource::Copy { .. } => [None; 5],
        };
        [
            Some(self.relation_record_index),
            Some(self.occurrence_record_index),
            u32::try_from(self.component_record_index).ok(),
        ]
        .into_iter()
        .chain(source)
        .chain(self.target_owner.indices().map(Some))
        .flatten()
    }

    pub fn links_valid(
        &self,
        scope: &DesignParameterScope,
        record_offset: impl Fn(u32) -> Option<u64>,
        has_type: impl Fn(u32, &str) -> bool,
    ) -> bool {
        let before = |a, b| {
            record_offset(a)
                .zip(record_offset(b))
                .is_some_and(|(a, b)| a < b)
        };
        let owner_valid = |owner: &DesignPasteOwner| {
            has_type(owner.component, COMPONENT_TYPE)
                && has_type(owner.context, CONTEXT_TYPE)
                && has_type(owner.collection, OWNER_TYPE)
                && before(owner.component, owner.context)
                && before(owner.context, owner.collection)
        };
        if !self.valid_for_scope(scope)
            || !has_type(self.occurrence_record_index, OCCURRENCE_PLACEMENT_TYPE_GUID)
            || !u32::try_from(self.component_record_index)
                .ok()
                .is_some_and(|index| has_type(index, COMPONENT_TYPE))
            || !self
                .record_indices()
                .all(|index| record_offset(index).is_some_and(|at| at < scope.byte_offset()))
            || !before(self.occurrence_record_index, self.relation_record_index)
            || !owner_valid(&self.target_owner)
        {
            return false;
        }
        match &self.source {
            DesignOccurrenceTransferSource::Copy { .. } => true,
            DesignOccurrenceTransferSource::Cut {
                source_owner,
                removal_record_index,
                source_relation_record_index,
                ..
            } => {
                owner_valid(source_owner)
                    && before(self.occurrence_record_index, *source_relation_record_index)
                    && before(*source_relation_record_index, self.relation_record_index)
                    && before(self.relation_record_index, *removal_record_index)
            }
        }
    }

    pub fn valid_for_scope(&self, scope: &DesignParameterScope) -> bool {
        if self.record_indices().any(|index| index == 0)
            || self.component_record_index == 0
            || self.component_record_index > u64::from(u32::MAX)
            || !scope
                .reference_members()
                .values()
                .copied()
                .eq([self.relation_record_index])
            || self.occurrence_record_index == self.relation_record_index
            || self.relation_record_index == scope.record_index
        {
            return false;
        }
        if let DesignOccurrenceTransferSource::Cut {
            removal_record_index,
            source_relation_record_index,
            ..
        } = &self.source
        {
            let indices = [
                self.occurrence_record_index,
                *source_relation_record_index,
                self.relation_record_index,
                *removal_record_index,
                scope.record_index,
            ];
            if indices
                .iter()
                .enumerate()
                .any(|(at, index)| indices[..at].contains(index))
            {
                return false;
            }
        }
        let relative = |offset: Option<u64>, matrix: &SketchPlacementMatrix| match offset {
            Some(at) => at.checked_sub(scope.byte_offset()).map(Some),
            None => (*matrix == SketchPlacementMatrix::IDENTITY).then_some(None),
        };
        let Some(target_at) = relative(self.target_transform_offset, &self.target_transform) else {
            return false;
        };
        let mut layouts = [0, MARKED_PROLOGUE_BYTES]
            .into_iter()
            .flat_map(|marked| [(marked, 0), (marked, TYPED_REFERENCE_BYTES)]);
        let at = |offset: usize, (marked, typed): (usize, usize), references: usize| {
            u64_from_index(offset + marked + references * typed)
        };
        match (&self.source, scope.kind_name()) {
            (DesignOccurrenceTransferSource::Cut { .. }, "CutPaste") => target_at
                .is_none_or(|target| layouts.any(|form| target == at(cut_prefix::LEN, form, 4))),
            (
                DesignOccurrenceTransferSource::Copy {
                    source_transform,
                    source_transform_offset,
                },
                "CopyPaste",
            ) => match relative(*source_transform_offset, source_transform) {
                None => false,
                Some(None) => target_at.is_none_or(|target| {
                    layouts.any(|form| target == at(copy_identity_prefix::LEN, form, 3))
                }),
                Some(Some(source)) => layouts.any(|form| {
                    source == at(copy_prefix::SOURCE_TRANSFORM, form, 1)
                        && target_at.is_none_or(|target| target == at(copy_prefix::LEN, form, 3))
                }),
            },
            _ => false,
        }
    }
}

/// Bytes that the marked prologue of a paste scope adds before its references.
const MARKED_PROLOGUE_BYTES: usize = 4;
/// Bytes that a stated type adds to a local reference.
const TYPED_REFERENCE_BYTES: usize = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - 11;

#[cfg(test)]
mod tests;
