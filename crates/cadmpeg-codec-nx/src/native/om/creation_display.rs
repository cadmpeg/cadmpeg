// SPDX-License-Identifier: Apache-2.0
//! Class-selected creation-display rows and their optional target resolutions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{rmfastload_target_object_id, RmFastLoadObjectId};
use crate::container::Container;
use crate::om::column_row::scan::{linked_rows, target_rows};
use crate::om::column_row::{IndexRow, LinkedRow, TargetRow};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};
use RmCreationDisplayDataEncoding::{Linked, Target};

mod borrowed_wires;
mod wire;
const CLASS_NAME: &str = "UGS::RM_creation_display_data";

#[derive(Debug, Clone, PartialEq, Eq)]
enum RmCreationDisplayDataEncoding {
    Index(IndexRow<(), u64>),
    Linked {
        row: LinkedRow<(), u64>,
        target_object_id: Option<String>,
    },
    Target {
        row: TargetRow<(), u64>,
        target_object_id: Option<String>,
    },
}

impl RmCreationDisplayDataEncoding {
    fn offset(&self) -> u64 {
        match self {
            Self::Index(row) => row.offset(),
            Self::Linked { row, .. } => row.offset(),
            Self::Target { row, .. } => row.offset(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "wire::RmCreationDisplayDataRelationWire")]
pub(in crate::native) struct RmCreationDisplayDataRelation {
    id: String,
    ordinal: u32,
    class_definition: String,
    encoding: RmCreationDisplayDataEncoding,
    source_entry: String,
}

fn push_relation(
    relations: &mut Vec<RmCreationDisplayDataRelation>,
    encoding: RmCreationDisplayDataEncoding,
    entry_index: usize,
    definition_offset: usize,
    source_entry: &str,
) {
    relations.push(RmCreationDisplayDataRelation {
        id: String::new(),
        ordinal: 0,
        class_definition: format!("nx:om-entry-{entry_index}:class#{definition_offset}"),
        encoding,
        source_entry: source_entry.to_owned(),
    });
}

fn finalize_relations(
    relations: Vec<RmCreationDisplayDataRelation>,
) -> Result<Vec<RmCreationDisplayDataRelation>, CodecError> {
    super::finalize_rm_records(
        relations,
        |relation| relation.encoding.offset(),
        "nx:rm-creation-display-data-relations:relation#",
        "NX creation display ordinal overflows u32",
        |relation, ordinal, id| {
            relation.ordinal = ordinal;
            relation.id = id;
        },
    )
}

pub(in crate::native) fn rm_creation_display_data_relations(
    container: &Container,
    object_ids: &[RmFastLoadObjectId],
) -> Result<Vec<RmCreationDisplayDataRelation>, CodecError> {
    let mut relations = Vec::new();
    for (entry, section) in container
        .om_sections()?
        .into_iter()
        .filter(|(entry, _)| entry.name == "/Root/FastLoad/RMFastLoad")
    {
        let Some(record_area) = section.record_area else {
            continue;
        };

        let record_area_offset = record_area.offset;
        let record_area = record_area.bytes;
        let Some((class_ordinal, definition)) = section
            .types
            .iter()
            .enumerate()
            .find(|(_, definition)| definition.name == CLASS_NAME)
        else {
            continue;
        };
        let Ok(class_ordinal) = u32::try_from(class_ordinal) else {
            continue;
        };
        let entry_index = entry.index();
        let entry_offset = entry.file_span().map_or(0, |(offset, _)| offset);
        let source_base = entry_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(record_area_offset))
            .ok_or_else(|| CodecError::malformed("NX creation display source base overflows"))?;
        for row in crate::om::column_row::scan::index_rows(record_area) {
            if row.indices()[3].atom.value() != class_ordinal {
                continue;
            }
            let Some(row) = row.into_absolute(source_base) else {
                continue;
            };
            push_relation(
                &mut relations,
                RmCreationDisplayDataEncoding::Index(row),
                entry_index,
                definition.offset,
                &entry.name,
            );
        }
        let rows = linked_rows(record_area)
            .into_iter()
            .map(|r| {
                (
                    r.indices()[2].atom.value(),
                    r.target_index().atom.value(),
                    r.into_absolute(source_base).map(|row| Linked {
                        row,
                        target_object_id: None,
                    }),
                )
            })
            .chain(target_rows(record_area).into_iter().map(|r| {
                (
                    r.indices()[2].atom.value(),
                    r.target_index().atom.value(),
                    r.into_absolute(source_base).map(|row| Target {
                        row,
                        target_object_id: None,
                    }),
                )
            }));
        for (class_index, target_index, encoding) in rows {
            if class_index != class_ordinal {
                continue;
            }
            let Some(mut encoding) = encoding else {
                continue;
            };
            let target = rmfastload_target_object_id(object_ids, target_index);
            if let Linked {
                target_object_id, ..
            }
            | Target {
                target_object_id, ..
            } = &mut encoding
            {
                *target_object_id = target;
            }
            push_relation(
                &mut relations,
                encoding,
                entry_index,
                definition.offset,
                &entry.name,
            );
        }
    }
    finalize_relations(relations)
}
