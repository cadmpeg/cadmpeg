// SPDX-License-Identifier: Apache-2.0
//! The occurrence step of a new-component group.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::bytes::take_reference;
use crate::container::ContainerScan;
use crate::layout::new_component_group_prefix_flagged as flagged;
use crate::layout::{indexed_design_record_header, new_component_group_prefix};
use crate::loss::F3dLossCode;
use crate::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::assembly_features::{
    DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use crate::records::feature::new_component::DesignNewComponent;

const GROUP_TYPE: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
pub(super) const GROUP_BASE: &str = "BADF6309-013D-48F0-9AB0-0C05FB086CF4";
pub(super) const STEP_BASE: &str = "D0D7E795-ECF7-48A8-A7A3-F983C5A29F8B";

pub(super) fn supported(row: &SegmentTypeData, guid: &str, base: &str, version: u32) -> bool {
    row.type_guid.as_str().eq_ignore_ascii_case(guid)
        && row
            .base_type_guid
            .value()
            .is_some_and(|value| value.as_str().eq_ignore_ascii_case(base))
        && row.version == version
        && row.module == DESIGN_MODULE_FUSION
}

fn zeros(bytes: &[u8], range: std::ops::Range<usize>) -> bool {
    bytes
        .get(range)
        .is_some_and(|reserved| reserved.iter().all(|byte| *byte == 0))
}

/// The step of a plain group, or of a flagged group whose empty property block
/// moves the reference four bytes on.
fn step_reference(group: &[u8]) -> Option<u64> {
    let header = indexed_design_record_header::LEN;
    let (at, len) = if zeros(group, header..new_component_group_prefix::STEP_REFERENCE) {
        (
            new_component_group_prefix::STEP_REFERENCE,
            new_component_group_prefix::LEN,
        )
    } else if zeros(group, header..flagged::EXTENSION_FLAG)
        && group.get(flagged::EXTENSION_FLAG) == Some(&1)
        && zeros(group, flagged::EXTENSION_FLAG + 1..flagged::STEP_REFERENCE)
    {
        (flagged::STEP_REFERENCE, flagged::LEN)
    } else {
        return None;
    };
    let mut at = at;
    let (step, inline) = take_reference(group, &mut at)?.into_local()?;
    (inline.is_none() && at == len).then_some(step)
}

/// Read the group and its step only when both primary records and their
/// reciprocal links agree with the registered types.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignNewComponent>, CodecError> {
    let mut out = Vec::new();
    let mut flagged_steps = 0_usize;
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
            let Some(step_index) = step_reference(group_bytes) else {
                continue;
            };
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
            let Some((relation, flagged_step)) =
                super::scopes::group_relation(ctx, step_bytes, group_index, GROUP_TYPE)?
            else {
                continue;
            };
            if !relation
                .carrier_reference
                .matches_type(OCCURRENCE_PLACEMENT_TYPE_GUID)
                || !occurrence_entities.contains(&relation.carrier_reference.target)
            {
                continue;
            }
            let Some(carrier) = by_record.get(&relation.carrier_reference.target) else {
                continue;
            };
            let Some(carrier_bytes) = bytes.get(carrier.start..carrier.member_end) else {
                continue;
            };
            if !crate::metastream::indexed_header_selects(
                carrier_bytes,
                *carrier_tag,
                relation.carrier_reference.target,
            ) {
                continue;
            }
            let (Ok(step_index), Ok(occurrence_index), Ok(group_offset), Ok(step_offset)) = (
                u32::try_from(step_index),
                u32::try_from(relation.carrier_reference.target),
                u64::try_from(group.start),
                u64::try_from(step.start),
            ) else {
                continue;
            };
            let id = super::text::design_record_id(
                &bulk_entry.name,
                ":design-new-component#",
                group_offset,
            );
            let Ok(record) = DesignNewComponent::try_new(
                id,
                group_offset,
                group_index,
                step_index,
                step_offset,
                occurrence_index,
            ) else {
                continue;
            };
            ctx.charge_entities(1, "F3D new-component group")?;
            flagged_steps += usize::from(flagged_step);
            out.push(record);
        }
    }
    if flagged_steps != 0 {
        losses.push(F3dLossCode::HistoryNewComponentStepFlagAssumed.note(format!(
            "{flagged_steps} new-component creation step(s) store the flagged relation form; the flag byte is not interpreted and the carrier reference names the component's occurrence."
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::step_reference;
    use crate::layout::new_component_group_prefix as group;

    #[test]
    fn a_plain_group_reference_names_its_step_only_when_framed() {
        let mut bytes = vec![0; group::LEN];
        bytes[group::STEP_REFERENCE] = 1;
        bytes[group::STEP_REFERENCE + 1..group::STEP_REFERENCE + 9]
            .copy_from_slice(&123_u64.to_le_bytes());
        assert_eq!(step_reference(&bytes), Some(123));
        bytes[group::STEP_REFERENCE - 1] = 1;
        assert_eq!(step_reference(&bytes), None);
        bytes[group::STEP_REFERENCE - 1] = 0;
        assert_eq!(step_reference(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn a_flagged_group_reference_starts_four_bytes_on() {
        use crate::layout::new_component_group_prefix_flagged as flagged;
        let mut bytes = vec![0; flagged::LEN];
        bytes[flagged::EXTENSION_FLAG] = 1;
        bytes[flagged::STEP_REFERENCE] = 1;
        bytes[flagged::STEP_REFERENCE + 1..flagged::STEP_REFERENCE + 9]
            .copy_from_slice(&456_u64.to_le_bytes());
        assert_eq!(step_reference(&bytes), Some(456));
        bytes[flagged::STEP_REFERENCE - 1] = 1;
        assert_eq!(step_reference(&bytes), None);
        bytes[flagged::STEP_REFERENCE - 1] = 0;
        bytes[flagged::EXTENSION_FLAG] = 2;
        assert_eq!(step_reference(&bytes), None);
        bytes[flagged::EXTENSION_FLAG] = 1;
        assert_eq!(step_reference(&bytes[..flagged::LEN - 1]), None);
    }
}
