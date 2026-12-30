// SPDX-License-Identifier: Apache-2.0
//! Component occurrence ownership and placements carried by paste scopes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use super::scope::DesignParameterScope;
use crate::layout::{
    copy_paste_identity_source_prefix as copy_identity_prefix, copy_paste_prefix as copy_prefix,
    cut_paste_prefix as cut_prefix,
};
use crate::records::body_ownership::COMPONENT_GUID;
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
                    .is_some_and(|index| before_scope(index) && has_type(index, COMPONENT_GUID))
            })
            && self
                .source_owner_component_record_index
                .is_none_or(|index| before_scope(index) && has_type(index, COMPONENT_GUID))
            && self
                .target_owner_component_record_index
                .is_none_or(|index| before_scope(index) && has_type(index, COMPONENT_GUID))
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
            has_type(owner.component, COMPONENT_GUID)
                && has_type(owner.context, CONTEXT_TYPE)
                && has_type(owner.collection, OWNER_TYPE)
                && before(owner.component, owner.context)
                && before(owner.context, owner.collection)
        };
        if !self.valid_for_scope(scope)
            || !has_type(self.occurrence_record_index, OCCURRENCE_PLACEMENT_TYPE_GUID)
            || !u32::try_from(self.component_record_index)
                .ok()
                .is_some_and(|index| has_type(index, COMPONENT_GUID))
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
        let target = (self.target_transform_offset, &self.target_transform);
        match &self.source {
            DesignOccurrenceTransferSource::Cut { .. } => {
                scope.kind_name() == "CutPaste"
                    && stored_or_identity(scope, target, |target| {
                        prefix_offsets(cut_prefix::LEN, 4).any(|at| at == target)
                    })
            }
            DesignOccurrenceTransferSource::Copy {
                source_transform,
                source_transform_offset,
            } => copy_placements_valid(scope, (*source_transform_offset, source_transform), target),
        }
    }
}

/// Whether a `CopyPaste` scope can store its source and its target placement at
/// the given offsets. A placement without an offset is the identity.
pub fn copy_placements_valid(
    scope: &DesignParameterScope,
    source: (Option<u64>, &SketchPlacementMatrix),
    target: (Option<u64>, &SketchPlacementMatrix),
) -> bool {
    scope.kind_name() == "CopyPaste"
        && match source.0 {
            None => {
                *source.1 == SketchPlacementMatrix::IDENTITY
                    && stored_or_identity(scope, target, |target| {
                        prefix_offsets(copy_identity_prefix::LEN, 3).any(|at| at == target)
                    })
            }
            Some(_) => prefix_offsets(copy_prefix::SOURCE_TRANSFORM, 1)
                .zip(prefix_offsets(copy_prefix::LEN, 3))
                .any(|(source_at, target_at)| {
                    stored_or_identity(scope, source, |source| source == source_at)
                        && stored_or_identity(scope, target, |target| target == target_at)
                }),
        }
}

/// Whether a placement is the identity that a flag states, or is stored at an
/// offset in its scope that `admits` accepts.
fn stored_or_identity(
    scope: &DesignParameterScope,
    (offset, matrix): (Option<u64>, &SketchPlacementMatrix),
    admits: impl Fn(u64) -> bool,
) -> bool {
    match offset {
        Some(at) => at.checked_sub(scope.byte_offset()).is_some_and(admits),
        None => *matrix == SketchPlacementMatrix::IDENTITY,
    }
}

/// The places of the member at `offset` behind `references` references, in each
/// form of the prologue and of the references.
fn prefix_offsets(offset: usize, references: usize) -> impl Iterator<Item = u64> {
    [0_usize, MARKED_PROLOGUE_BYTES]
        .into_iter()
        .flat_map(|marked| [(marked, 0_usize), (marked, TYPED_REFERENCE_BYTES)])
        .filter_map(move |(marked, typed)| {
            let total = offset
                .checked_add(marked)?
                .checked_add(references.checked_mul(typed)?)?;
            Some(u64_from_index(total))
        })
}

/// Bytes that the marked prologue of a paste scope adds before its references.
const MARKED_PROLOGUE_BYTES: usize = 4;
/// Bytes that a stated type adds to a local reference.
const TYPED_REFERENCE_BYTES: usize = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - 11;

#[cfg(test)]
mod tests;
