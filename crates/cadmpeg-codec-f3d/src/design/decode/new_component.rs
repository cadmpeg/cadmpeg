// SPDX-License-Identifier: Apache-2.0
//! The occurrence step of a new-component group.

use std::collections::HashMap;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, Rollback};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::container::ContainerScan;
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::layout::{indexed_design_record_header as header, new_component_group_prefix as prefix};
use crate::loss::F3dLossCode;
use crate::metastream::PrimaryRecordFrame;
use crate::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::assembly_features::{
    DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use crate::records::feature::new_component::{DesignNewComponent, DesignNewComponentRow};

use super::scope_tables::{stores_member_byte, Fields, RegisteredTypes, REFERENCE_LEN};
use super::scopes::{occurrence_step, OccurrenceStep};

const GROUP_TYPE: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
const GROUP_BASE: &str = "BADF6309-013D-48F0-9AB0-0C05FB086CF4";
const STEP_BASE: &str = "D0D7E795-ECF7-48A8-A7A3-F983C5A29F8B";

fn supported(row: &SegmentTypeData, guid: &str, base: &str, version: u32) -> bool {
    row.type_guid.as_str().eq_ignore_ascii_case(guid)
        && row
            .base_type_guid
            .value()
            .is_some_and(|value| value.as_str().eq_ignore_ascii_case(base))
        && row.version == version
        && row.module == DESIGN_MODULE_FUSION
}

/// The parts of a group before its item tail.
struct Group {
    rows: Vec<DesignNewComponentRow>,
    step: u64,
    inline_type: bool,
}

/// The group that `fields` starts with.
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

/// The records of one Design stream and the types that its type table registers.
struct Segment<'a> {
    bytes: &'a [u8],
    frames: HashMap<u64, &'a PrimaryRecordFrame>,
    types: RegisteredTypes<'a>,
}

impl Segment<'_> {
    /// The start and the members of the record `entity`, when its header
    /// selects the type row `tag`.
    fn record(&self, tag: usize, entity: u64) -> Option<(u64, &[u8])> {
        let frame = self.frames.get(&entity)?;
        let bytes = self.bytes.get(frame.start..frame.member_end)?;
        crate::metastream::indexed_header_selects(bytes, tag, entity)
            .then(|| (u64_from_index(frame.start), bytes))
    }

    /// The group `entity` and its step. `tags` are the type rows of the group,
    /// the step, and the carrier.
    fn read(
        &self,
        ctx: &DecodeContext<'_>,
        tags: [usize; 3],
        entity: u32,
    ) -> Result<Option<(Group, OccurrenceStep)>, CodecError> {
        let [group_tag, step_tag, carrier_tag] = tags;
        let Some((_, bytes)) = self.record(group_tag, u64::from(entity)) else {
            return Ok(None);
        };
        let Some(group) = read_group(ctx, Fields::after_header(bytes, &self.types)) else {
            return Ok(None);
        };
        let Some((_, bytes)) = self.record(step_tag, group.step) else {
            return Ok(None);
        };
        let Some(step) = occurrence_step(ctx, bytes, entity, GROUP_TYPE)? else {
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
            && self.record(carrier_tag, carrier).is_some();
        Ok(admitted.then_some((group, step)))
    }
}

/// The numbers of groups and steps that are read with an assumption (DR-4065C).
#[derive(Default)]
struct Assumed {
    rows: usize,
    inline_types: usize,
    member_bytes: usize,
    step_flags: usize,
    refused: usize,
}

impl Assumed {
    fn losses(&self) -> impl Iterator<Item = LossNote> {
        let step = F3dLossCode::HistoryNewComponentStepFlagAssumed;
        let form = F3dLossCode::HistoryNewComponentFormAssumed;
        [
            (
                form,
                self.rows,
                "new-component group(s) store rows of a path locator and an optional matrix before the step reference; the rows are kept and do not change the occurrence",
            ),
            (
                form,
                self.inline_types,
                "new-component group(s) have an inline type GUID in a reference of the group or the step; it is read as a plain reference with that GUID added, and the suppression and rollback flags of the group are read only when the references of its item tail are plain",
            ),
            (
                step,
                self.member_bytes,
                "new-component creation step(s) store or omit the byte of value 1 after the carrier reference although the one version of the scope-member type in the type table of the segment does not state that form; the byte is read as the scope-member byte, and the length of the step selects the form",
            ),
            (
                step,
                self.step_flags,
                "new-component creation step(s) set a byte that is read as the no-result flag or the rolled-back flag; the carrier reference still names the occurrence of the component",
            ),
            (
                F3dLossCode::HistoryNewComponentUnread,
                self.refused,
                "new-component group(s) have rows or references that the resource budget refuses; the group and its step are not read, and the timeline item keeps no occurrence",
            ),
        ]
        .into_iter()
        .filter(|(_, count, _)| *count != 0)
        .map(|(code, count, text)| code.note(format!("{count} {text} (DR-4065C).")))
    }
}

/// Read the group and its step only when both primary records and their
/// reciprocal links agree with the registered types.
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
        let ([(group_tag, group_type)], [(step_tag, step_type)], [(carrier_tag, carrier_type)]) =
            (groups.as_slice(), steps.as_slice(), carriers.as_slice())
        else {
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
        let frames = match crate::metastream::primary_record_frames(&meta, bytes.len()) {
            Ok(frames) => frames,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => continue,
        };
        let states_member_byte = stores_member_byte(&meta);
        let segment = Segment {
            bytes,
            frames: frames
                .iter()
                .map(|frame| (frame.entity_id, frame))
                .collect(),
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
            let (group, step) = match read {
                Ok(read) => read,
                Err(Rollback::Unfit) => {
                    assumed.refused += 1;
                    continue;
                }
                Err(Rollback::Failed(None)) => continue,
                Err(Rollback::Failed(Some(error))) => return Err(error),
            };
            let (Some((group_offset, _)), Some((step_offset, _))) = (
                segment.record(*group_tag, entity),
                segment.record(*step_tag, group.step),
            ) else {
                continue;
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
            assumed.rows += usize::from(has_rows);
            assumed.inline_types += usize::from(inline_type);
            assumed.member_bytes += usize::from(states_member_byte != Some(step.member_byte));
            assumed.step_flags += usize::from(no_result || rolled_back);
            out.push(record);
        }
    }
    losses.extend(assumed.losses());
    Ok(out)
}

#[cfg(test)]
mod tests;
