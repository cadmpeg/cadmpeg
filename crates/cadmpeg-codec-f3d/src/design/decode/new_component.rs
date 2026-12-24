// SPDX-License-Identifier: Apache-2.0
//! The occurrence step of a new-component group.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::container::ContainerScan;
use crate::design::assembly::OPERAND_PATH_LOCATOR_TYPE_GUID;
use crate::layout::{indexed_design_record_header as header, new_component_group_prefix as prefix};
use crate::loss::F3dLossCode;
use crate::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::assembly_features::{
    DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use crate::records::feature::new_component::{DesignNewComponent, DesignNewComponentRow};

use super::scope_tables::{stores_member_byte, Fields, REFERENCE_LEN, SCOPE_MEMBER_BYTE};

const GROUP_TYPE: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
const GROUP_BASE: &str = "BADF6309-013D-48F0-9AB0-0C05FB086CF4";
const STEP_BASE: &str = "D0D7E795-ECF7-48A8-A7A3-F983C5A29F8B";
/// The zero bytes between the header of a step and its carrier reference.
const STEP_ZERO_RUN: usize = 10;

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

/// The occurrence step of a group.
struct Step {
    occurrence: u64,
    member_byte: bool,
    /// The no-result flag and the rolled-back flag.
    flags: [bool; 2],
    inline_type: bool,
}

/// The step that `fields` holds, when it names `group` and stores the
/// scope-member byte as `member_byte` states.
fn read_step(mut fields: Fields<'_>, group: u64, member_byte: bool) -> Option<Step> {
    fields.zeros(STEP_ZERO_RUN)?;
    let occurrence = fields.reference_to(OCCURRENCE_PLACEMENT_TYPE_GUID)?;
    if member_byte && fields.byte()? != SCOPE_MEMBER_BYTE {
        return None;
    }
    let flags = [fields.flag()?, fields.flag()?];
    fields.reference()?;
    fields.zeros(1)?;
    if fields.reference()? != group {
        return None;
    }
    fields.end()?;
    Some(Step {
        occurrence,
        member_byte,
        flags,
        inline_type: fields.inline_type,
    })
}

/// The numbers of groups and steps that are read with an assumption (DR-4065C).
#[derive(Default)]
struct Assumed {
    rows: usize,
    inline_types: usize,
    member_bytes: usize,
    step_flags: usize,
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
                "new-component creation step(s) store a byte of value 1 after the carrier reference in a segment whose type table does not have version 2 as its one row of the scope-member type; it is read as the scope-member byte",
            ),
            (
                step,
                self.step_flags,
                "new-component creation step(s) set a byte that is read as the no-result flag or the rolled-back flag; the carrier reference still names the occurrence of the component",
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
        let by_record = frames
            .iter()
            .map(|frame| (frame.entity_id, frame))
            .collect::<HashMap<_, _>>();
        let states_member_byte = stores_member_byte(&meta) == Some(true);
        let mut types = HashMap::new();
        for row in &meta.types {
            for entity in row.entities.values() {
                types.insert(*entity, row.type_guid.as_str());
            }
        }
        let step_entities = step_type.entities.values().copied().collect::<HashSet<_>>();
        let occurrence_entities = carrier_type
            .entities
            .values()
            .copied()
            .collect::<HashSet<_>>();
        for &entity in group_type.entities.values() {
            let Some(group) = by_record.get(&entity) else {
                continue;
            };
            let Some(group_bytes) = bytes.get(group.start..group.member_end) else {
                continue;
            };
            if !crate::metastream::indexed_header_selects(group_bytes, *group_tag, entity) {
                continue;
            }
            // A budget that refuses the rows leaves the group unread.
            let arena = DecodeArena::new();
            let Ok(read) = ctx.try_transaction(&arena, |task| {
                read_group(task, Fields::after_header(group_bytes, &types)).ok_or(())
            }) else {
                continue;
            };
            let step_index = read.step;
            if !step_entities.contains(&step_index) {
                continue;
            }
            let Some(step) = by_record.get(&step_index) else {
                continue;
            };
            let Some(step_bytes) = bytes.get(step.start..step.member_end) else {
                continue;
            };
            if !crate::metastream::indexed_header_selects(step_bytes, *step_tag, step_index) {
                continue;
            }
            let Some(group_index) = u32::try_from(entity).ok() else {
                continue;
            };
            let Some(step_read) = [false, true].into_iter().find_map(|member_byte| {
                read_step(
                    Fields::after_header(step_bytes, &types),
                    entity,
                    member_byte,
                )
            }) else {
                continue;
            };
            let occurrence = step_read.occurrence;
            if !occurrence_entities.contains(&occurrence) {
                continue;
            }
            let Some(carrier) = by_record.get(&occurrence) else {
                continue;
            };
            let Some(carrier_bytes) = bytes.get(carrier.start..carrier.member_end) else {
                continue;
            };
            if !crate::metastream::indexed_header_selects(carrier_bytes, *carrier_tag, occurrence) {
                continue;
            }
            let (Ok(step_index), Ok(occurrence_index), Ok(group_offset), Ok(step_offset)) = (
                u32::try_from(step_index),
                u32::try_from(occurrence),
                u64::try_from(group.start),
                u64::try_from(step.start),
            ) else {
                continue;
            };
            let [no_result, rolled_back] = step_read.flags;
            let id = super::text::design_record_id(
                &bulk_entry.name,
                ":design-new-component#",
                group_offset,
            );
            let has_rows = !read.rows.is_empty();
            let record = DesignNewComponent {
                id,
                byte_offset: group_offset,
                record_index: group_index,
                rows: read.rows,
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
            assumed.inline_types += usize::from(read.inline_type || step_read.inline_type);
            assumed.member_bytes += usize::from(step_read.member_byte && !states_member_byte);
            assumed.step_flags += usize::from(no_result || rolled_back);
            out.push(record);
        }
    }
    losses.extend(assumed.losses());
    Ok(out)
}

#[cfg(test)]
mod tests;
