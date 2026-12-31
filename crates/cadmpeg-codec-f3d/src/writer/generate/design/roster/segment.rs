// SPDX-License-Identifier: Apache-2.0
//! One segment of a Base Feature design: its type table, its records, and
//! the `MetaStream` that indexes them (f3d.md §1.4; §3.1, "Records of a
//! Base Feature design").

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use super::super::frames::DesignRecords;
use crate::metastream::RecordIndexEntry;
use crate::writer::generate::metastream::{GeneratedMetaStream, SegmentHeader};
use crate::writer::generate::presentation::{dynamic_class_tag, GeneratedDesignRegistry, TypeRow};
use crate::writer::generate::records::primary_record;
use cadmpeg_f3d_native::records::references::DesignClassTag;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::writer::generate) enum SegmentKind {
    Design,
    Act,
    Browser,
}

impl SegmentKind {
    pub(in crate::writer::generate) const fn id(self) -> u32 {
        match self {
            Self::Design => 0,
            Self::Act => 1,
            Self::Browser => 2,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Design => "FusionDesignSegmentType",
            Self::Act => "FusionACTSegmentType",
            Self::Browser => "FusionBrowserSegmentType",
        }
    }

    const fn code(self) -> u32 {
        match self {
            Self::Design => 1,
            Self::Act => 5,
            Self::Browser => 6,
        }
    }

    pub(super) fn folder(self) -> String {
        format!("{}1", self.name())
    }
}

pub(in crate::writer::generate) struct TypeTable {
    registry: GeneratedDesignRegistry,
}

impl TypeTable {
    pub(super) fn new(records: &[(u32, TypeRow)], known: &[TypeRow]) -> Result<Self, CodecError> {
        const DYNAMIC_CLASS_TAG_LIMIT: usize = 999 - 256;
        let mut ordered = records.to_vec();
        ordered.sort_by_key(|&(index, _)| index);
        let lookup = |guid: &str| {
            ordered
                .iter()
                .map(|(_, row)| row)
                .chain(known)
                .find(|row| row.guid.eq_ignore_ascii_case(guid))
                .copied()
        };
        let mut rows = Vec::<(TypeRow, Vec<u32>)>::new();
        let insert = |rows: &mut Vec<(TypeRow, Vec<u32>)>, row: TypeRow| {
            if let Some(position) = rows
                .iter()
                .position(|(known, _)| known.guid.eq_ignore_ascii_case(row.guid))
            {
                return position;
            }
            let position = rows.len();
            rows.push((row, Vec::new()));
            position
        };
        for (index, row) in &ordered {
            let position = insert(&mut rows, *row);
            rows[position].1.push(*index);
            let mut base = row.base;
            while let Some(guid) = base {
                let Some(ancestor) = lookup(guid) else {
                    break;
                };
                if rows
                    .iter()
                    .any(|(known, _)| known.guid.eq_ignore_ascii_case(ancestor.guid))
                {
                    break;
                }
                insert(&mut rows, ancestor);
                base = ancestor.base;
            }
        }
        for row in known {
            insert(&mut rows, *row);
        }
        if rows.len() > DYNAMIC_CLASS_TAG_LIMIT {
            return Err(CodecError::NotImplemented(
                "a Base Feature type table exceeds three-digit class tags".into(),
            ));
        }
        let mut registry = GeneratedDesignRegistry::from_types(Vec::new());
        for (row, indices) in rows {
            registry.register(row, &indices)?;
        }
        Ok(Self { registry })
    }

    fn position(&self, guid: &str) -> Option<usize> {
        self.registry.types.iter().position(|row| row.is_type(guid))
    }

    pub(in crate::writer::generate::design) fn write_configuration_root(
        &mut self,
        plan: crate::writer::generate::configuration_root::Plan,
        out: &mut DesignRecords,
    ) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
        let types = std::mem::take(&mut self.registry.types);
        self.registry = GeneratedDesignRegistry::from_types(types);
        let mut bulk = None;
        let losses = plan.without_source().write(&mut self.registry, &mut bulk)?;
        if let Some(bulk) = bulk {
            let start = out.bytes.len();
            for record in bulk.primary_records {
                let offset = usize::try_from(record.bulk_offset)
                    .ok()
                    .and_then(|offset| start.checked_add(offset))
                    .ok_or_else(|| {
                        CodecError::NotImplemented("Design record offset exceeds usize".into())
                    })?;
                out.primaries.push((record.entity_id, offset));
            }
            out.bytes.extend(bulk.bytes);
        }
        Ok(losses)
    }

    pub(super) fn next_entity(&self) -> Result<u64, CodecError> {
        self.registry
            .types
            .iter()
            .flat_map(|row| &row.entity_ids)
            .max()
            .map_or(Ok(0), |index| {
                index.checked_add(1).ok_or_else(|| {
                    CodecError::NotImplemented("F3D Design entity ID space is full".into())
                })
            })
    }

    pub(super) fn class(&self, guid: &str) -> Result<DesignClassTag, CodecError> {
        let position = self.position(guid).ok_or_else(|| {
            CodecError::malformed(format_args!("the type table lists no row {guid}"))
        })?;
        dynamic_class_tag(position)
    }
}

pub(in crate::writer::generate) struct Segment<'a> {
    pub(super) kind: SegmentKind,
    pub(super) table: &'a TypeTable,
    pub(super) records: &'a DesignRecords,
    pub(super) named: Vec<u32>,
    pub(super) next_entity: u64,
}

impl Segment<'_> {
    pub(super) fn members(&self) -> Result<[(String, Vec<u8>); 2], CodecError> {
        let folder = self.kind.folder();
        Ok([
            (format!("{folder}/MetaStream.dat"), self.metastream()?),
            (
                format!("{folder}/BulkStream.dat"),
                self.records.bytes.clone(),
            ),
        ])
    }

    fn metastream(&self) -> Result<Vec<u8>, CodecError> {
        GeneratedMetaStream {
            header: SegmentHeader {
                name: self.kind.name(),
                id: self.kind.id(),
                generation: [8, 36, 708_837_440],
                type_name: self.kind.name(),
                type_code: self.kind.code(),
            },
            types: &self.table.registry.types,
            named: &self.named,
            primary: &index(&self.records.primaries),
            secondary: &index(&self.records.secondaries),
            next_entity: self.next_entity,
        }
        .encode()
    }
}

pub(super) struct OwnedSegment {
    pub(super) kind: SegmentKind,
    pub(super) table: TypeTable,
    pub(super) records: DesignRecords,
    pub(super) named: Vec<u32>,
    pub(super) next_entity: u64,
}

impl OwnedSegment {
    pub(super) fn segment(&self) -> Segment<'_> {
        Segment {
            kind: self.kind,
            table: &self.table,
            records: &self.records,
            named: self.named.clone(),
            next_entity: self.next_entity,
        }
    }
}

fn index(records: &[(impl Into<u64> + Copy, usize)]) -> Vec<RecordIndexEntry> {
    let mut entries = records
        .iter()
        .map(|&(id, offset)| primary_record(id.into(), offset))
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.bulk_offset);
    entries
}
