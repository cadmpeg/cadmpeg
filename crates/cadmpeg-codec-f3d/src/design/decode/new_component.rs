// SPDX-License-Identifier: Apache-2.0
//! The occurrence step of a new-component group.

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, Rollback};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::container::ContainerScan;
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::layout::{indexed_design_record_header as header, new_component_group_prefix as prefix};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use crate::metastream::RecordIndex;
use cadmpeg_f3d_native::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use cadmpeg_f3d_native::records::feature::new_component::{
    DesignNewComponent, DesignNewComponentRow,
};

use super::scope_tables::{stores_member_byte, Fields, RegisteredTypes, REFERENCE_LEN};
use super::scopes::{occurrence_step, OccurrenceStep};

const GROUP_TYPE: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
pub(super) const GROUP_BASE: &str = "BADF6309-013D-48F0-9AB0-0C05FB086CF4";
pub(super) const STEP_BASE: &str = "D0D7E795-ECF7-48A8-A7A3-F983C5A29F8B";

pub(super) fn supported(row: &SegmentTypeData, guid: &str, base: &str, version: u32) -> bool {
    row.is_registered_as((guid, version, DESIGN_MODULE_FUSION)) && row.has_base(base)
}

struct Group {
    rows: Vec<DesignNewComponentRow>,
    step: u64,
    inline_type: bool,
}

fn read_group(ctx: &DecodeContext<'_>, mut fields: Fields<'_>) -> Option<Group> {
    fields.zeros(prefix::FLAG - header::LEN)?;
    if fields.flag()? {
        fields.zeros(4)?;
    }
    let count = fields.count(REFERENCE_LEN + 1)?;
    ctx.retain_bytes(
        u64_from_index(count.checked_mul(std::mem::size_of::<DesignNewComponentRow>())?),
        "retain the rows of an F3D new-component group",
    )
    .ok()?;
    let mut rows = Vec::new();
    for _ in 0..count {
        let locator = fields.reference_to(OPERAND_PATH_LOCATOR_TYPE_GUID)?;
        let matrix = if fields.flag()? {
            None
        } else {
            let mut matrix = [FiniteReal::ZERO; 16];
            for value in &mut matrix {
                *value = FiniteReal::try_from(f64::from_bits(fields.u64()?)).ok()?;
            }
            Some(matrix)
        };
        rows.push(DesignNewComponentRow {
            locator_record_index: u32::try_from(locator).ok()?,
            matrix,
        });
    }
    Some(Group {
        rows,
        step: fields.reference_to(DERIVED_INSTANCE_RELATION_TYPE_GUID)?,
        inline_type: fields.inline_type,
    })
}

struct Segment<'a> {
    index: RecordIndex<'a>,
    types: RegisteredTypes<'a>,
}

struct Creation {
    group: Group,
    group_offset: u64,
    step: OccurrenceStep,
    step_offset: u64,
}

impl Segment<'_> {
    fn read(
        &self,
        ctx: &DecodeContext<'_>,
        tags: [usize; 3],
        entity: u32,
    ) -> Result<Option<Creation>, CodecError> {
        let [group_tag, step_tag, carrier_tag] = tags;
        let Some(group_record) = self.index.record(u64::from(entity), group_tag) else {
            return Ok(None);
        };
        let fields = Fields::after_header(group_record.members, &self.types);
        let Some(group) = read_group(ctx, fields) else {
            return Ok(None);
        };
        let Some(step_record) = self.index.record(group.step, step_tag) else {
            return Ok(None);
        };
        let Some(step) = occurrence_step(ctx, step_record.members, entity, GROUP_TYPE)? else {
            return Ok(None);
        };
        let relation = &step.relation;
        let carrier = relation.carrier_reference.target;
        let typed = [
            &relation.carrier_reference,
            &relation.middle_reference,
            &relation.scope_reference,
        ]
        .into_iter()
        .all(|reference| {
            reference
                .type_guid
                .as_ref()
                .is_none_or(|guid| self.types.has(reference.target, guid.as_str()))
        });
        let admitted = typed
            && self.types.has(carrier, OCCURRENCE_PLACEMENT_TYPE_GUID)
            && self.index.record(carrier, carrier_tag).is_some();
        Ok(admitted.then_some(Creation {
            group,
            group_offset: u64_from_index(group_record.frame.start),
            step,
            step_offset: u64_from_index(step_record.frame.start),
        }))
    }
}

/// The numbers of groups and steps that are read with an assumption (DR-4065C).
#[derive(Default)]
struct Assumed {
    rows: NamedRecords,
    inline_types: NamedRecords,
    member_bytes: NamedRecords,
    step_flags: NamedRecords,
    refused: NamedRecords,
    unregistered: NamedRecords,
}

impl Assumed {
    fn losses(&self) -> impl Iterator<Item = LossNote> + '_ {
        let step = F3dLossCode::HistoryNewComponentStepFlagAssumed;
        let form = F3dLossCode::HistoryNewComponentFormAssumed;
        [
            (
                form,
                &self.rows,
                "new-component group(s) store rows of a path locator and an optional matrix before the step reference; the rows are kept and do not change the occurrence",
            ),
            (
                form,
                &self.inline_types,
                "new-component group(s) have an inline type GUID in a reference of the group or the step; it is read as a plain reference with that GUID added, and the suppression and rollback flags of the group are read only when the references of its item tail are plain",
            ),
            (
                step,
                &self.member_bytes,
                "new-component creation step(s) store or omit the byte of value 1 after the carrier reference although the one version of the scope-member type in the type table of the segment does not state that form; the byte is read as the scope-member byte, and the length of the step selects the form",
            ),
            (
                step,
                &self.step_flags,
                "new-component creation step(s) set a byte that is read as the no-result flag or the rolled-back flag; the carrier reference still names the occurrence of the component",
            ),
            (
                F3dLossCode::HistoryNewComponentUnread,
                &self.unregistered,
                "new-component group(s) are in a segment that does not register the group, its step and the occurrence carrier with the one type row that the decoder reads for each; the group is not read, and the timeline item keeps no occurrence",
            ),
            (
                F3dLossCode::HistoryNewComponentUnread,
                &self.refused,
                "new-component group(s) have rows or references that the resource budget refuses; the group and its step are not read, and the timeline item keeps no occurrence",
            ),
        ]
        .into_iter()
        .filter(|(_, records, _)| !records.is_empty())
        .map(|(code, records, text)| code.note_records(records, &format!("{text} (DR-4065C).")))
    }
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignNewComponent>, CodecError> {
    let mut out = Vec::new();
    let mut assumed = Assumed::default();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Metastream))
    {
        let Some(prefix) = entry.name.strip_suffix("MetaStream.dat") else {
            continue;
        };
        let meta = scan.parsed_metastream(&entry.name)?;
        let groups = meta
            .types
            .iter()
            .enumerate()
            .filter(|(_, row)| supported(row, GROUP_TYPE, GROUP_BASE, 2))
            .collect::<Vec<_>>();
        let steps = meta
            .types
            .iter()
            .enumerate()
            .filter(|(_, row)| supported(row, DERIVED_INSTANCE_RELATION_TYPE_GUID, STEP_BASE, 0))
            .collect::<Vec<_>>();
        let carriers = meta
            .types
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.type_guid
                    .as_str()
                    .eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID)
            })
            .collect::<Vec<_>>();
        let ([(group_tag, group_type)], [(step_tag, _)], [(carrier_tag, _)]) =
            (groups.as_slice(), steps.as_slice(), carriers.as_slice())
        else {
            for row in meta.types.iter().filter(|row| row.is_type(GROUP_TYPE)) {
                for entity in row.entities.values() {
                    assumed
                        .unregistered
                        .push(&format!("record {entity} of {}", entry.name));
                }
            }
            continue;
        };
        let Some(bulk_entry) = scan
            .entries
            .iter()
            .find(|candidate| candidate.name.strip_prefix(prefix) == Some("BulkStream.dat"))
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&bulk_entry.name)?;
        let index = match RecordIndex::new(bytes, &meta) {
            Ok(index) => index,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => continue,
        };
        let states_member_byte = stores_member_byte(&meta);
        let segment = Segment {
            index,
            types: RegisteredTypes::new(&meta),
        };
        for &entity in group_type.entities.values() {
            let Ok(group_index) = u32::try_from(entity) else {
                continue;
            };
            let arena = DecodeArena::new();
            let read = ctx.try_transaction(&arena, |task| {
                match segment.read(task, [*group_tag, *step_tag, *carrier_tag], group_index) {
                    Ok(Some(read)) => Ok(read),
                    Ok(None) => Err(None),
                    Err(error) => Err(Some(error)),
                }
            });
            let Creation {
                group,
                group_offset,
                step,
                step_offset,
            } = match read {
                Ok(read) => read,
                Err(Rollback::Unfit) => {
                    assumed
                        .refused
                        .push(&format!("record {entity} of {}", bulk_entry.name));
                    continue;
                }
                Err(Rollback::Failed(None)) => continue,
                Err(Rollback::Failed(Some(error))) => return Err(error),
            };
            let (Ok(step_index), Ok(occurrence_index)) = (
                u32::try_from(group.step),
                u32::try_from(step.relation.carrier_reference.target),
            ) else {
                continue;
            };
            let [no_result, rolled_back] = step.flags;
            let inline_type = group.inline_type
                || step.relation.carrier_reference.type_guid.is_some()
                || step.relation.middle_reference.type_guid.is_some()
                || step.relation.scope_reference.type_guid.is_some();
            let id = super::text::design_record_id(
                &bulk_entry.name,
                ":design-new-component#",
                group_offset,
            );
            let has_rows = !group.rows.is_empty();
            let record = DesignNewComponent {
                id,
                byte_offset: group_offset,
                record_index: group_index,
                rows: group.rows,
                step_record_index: step_index,
                step_byte_offset: step_offset,
                occurrence_record_index: occurrence_index,
                no_result,
                rolled_back,
            };
            let Ok(record) = record.admit() else {
                continue;
            };
            ctx.charge_entities(1, "F3D new-component group")?;
            for (records, assumption) in [
                (&mut assumed.rows, has_rows),
                (&mut assumed.inline_types, inline_type),
                (
                    &mut assumed.member_bytes,
                    states_member_byte != Some(step.member_byte),
                ),
                (&mut assumed.step_flags, no_result || rolled_back),
            ] {
                if assumption {
                    records.push(&record.id);
                }
            }
            out.push(record);
        }
    }
    losses.extend(assumed.losses());
    Ok(out)
}

#[cfg(test)]
mod tests;
