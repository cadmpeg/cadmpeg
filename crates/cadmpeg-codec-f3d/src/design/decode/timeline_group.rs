// SPDX-License-Identifier: Apache-2.0
//! Timeline group records (f3d.md §3.1 "A timeline group has type GUID").

use std::collections::HashMap;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::layout::timeline_group_marked_prefix as marked;
use crate::layout::timeline_group_prefix as plain;
use crate::loss::F3dLossCode;
use crate::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use crate::records::feature::timeline_group::DesignTimelineGroup;
use cadmpeg_core::decode::View;

/// The registered type of a timeline group record.
pub(crate) const GROUP_TYPE: &str = "A917FE80-93D6-45AD-B741-93BB1ACA5E61";
const GROUP_BASE: &str = "CB844AB6-240D-4FC9-9C9F-3679DC896D6F";
const LABEL_CODE_UNITS: std::ops::RangeInclusive<usize> = 0..=256;

/// The number of flag bytes between the member references and the label of
/// a group of the registration `row`, `None` for a registration that the
/// group grammar does not cover.
fn trailing_flags(row: &SegmentTypeData) -> Option<usize> {
    let registered = row
        .base_type_guid
        .value()
        .is_some_and(|value| value.as_str().eq_ignore_ascii_case(GROUP_BASE))
        && row.module == DESIGN_MODULE_FUSION;
    match (registered, row.version) {
        (true, 1) => Some(1),
        (true, 2) => Some(2),
        _ => None,
    }
}

fn is_flag(byte: Option<&u8>) -> bool {
    matches!(byte, Some(0 | 1))
}

/// The ordinal, members, and label of the group record that is exactly
/// `record`, whose version stores `flags` flag bytes before its label.
fn parse(record: &[u8], flags: usize) -> Option<(u32, Vec<u32>, String)> {
    let ordinal_at = if record.get(plain::ZERO_RUN_10..plain::ORDINAL)? == [0; 10] {
        plain::ORDINAL
    } else if record.get(marked::ZERO_RUN_9..marked::MARKER)? == [0; 9]
        && record.get(marked::MARKER) == Some(&1)
        && record.get(marked::ZERO_U32..marked::ORDINAL)? == [0; 4]
    {
        marked::ORDINAL
    } else {
        return None;
    };
    let ordinal = View::u32_le_at(record, ordinal_at)?;
    let flag_at = ordinal_at + (plain::FLAG - plain::ORDINAL);
    let count_at = ordinal_at + (plain::MEMBER_COUNT - plain::ORDINAL);
    if ordinal == 0 || !is_flag(record.get(flag_at)) {
        return None;
    }
    let mut cursor = count_at + 4;
    let count = cadmpeg_core::decode::bounded_len(
        u64::from(View::u32_le_at(record, count_at)?),
        1,
        record.len().checked_sub(cursor)?,
    )?;
    let mut members = Vec::with_capacity(count);
    for _ in 0..count {
        let (target, _) = crate::bytes::take_reference(record, &mut cursor)?.into_local()?;
        members.push(u32::try_from(target).ok()?);
    }
    for _ in 0..flags {
        if !is_flag(record.get(cursor)) {
            return None;
        }
        cursor += 1;
    }
    let (label, end) = crate::bytes::lp_utf16_bounded(record, cursor, LABEL_CODE_UNITS)?;
    (count > 0 && end == record.len()).then_some((ordinal, members, label))
}

/// Read every timeline group record of every Design stream. A registered
/// group whose registration or primary record the group grammar does not
/// cover charges a loss to `losses`.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignTimelineGroup>, CodecError> {
    let mut out = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Metastream))
    {
        let Some(prefix) = entry.name.strip_suffix("MetaStream.dat") else {
            continue;
        };
        let meta = scan.parsed_metastream(&entry.name)?;
        let rows = meta
            .types
            .iter()
            .enumerate()
            .filter(|(_, row)| row.type_guid.as_str().eq_ignore_ascii_case(GROUP_TYPE))
            .collect::<Vec<_>>();
        if rows.is_empty() {
            continue;
        }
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
        for (tag, row) in rows {
            let flags = trailing_flags(row);
            for &entity in row.entities.values() {
                let group = flags
                    .zip(by_record.get(&entity))
                    .and_then(|(flags, frame)| {
                        let record = bytes.get(frame.start..frame.member_end)?;
                        if !crate::metastream::indexed_header_selects(record, tag, entity) {
                            return None;
                        }
                        let (ordinal, members, label) = parse(record, flags)?;
                        let offset = u64::try_from(frame.start).ok()?;
                        DesignTimelineGroup::try_new(
                            super::text::design_record_id(
                                &bulk_entry.name,
                                ":design-timeline-group#",
                                offset,
                            ),
                            offset,
                            u32::try_from(entity).ok()?,
                            ordinal,
                            members,
                            label,
                        )
                        .ok()
                    });
                let Some(group) = group else {
                    losses.push(F3dLossCode::HistoryTimelineGroupUnread.note(format!(
                        "{}: timeline group {entity} (type {GROUP_TYPE}) does not match the group grammar; its items stand in no folder",
                        bulk_entry.name
                    )));
                    continue;
                };
                ctx.charge_entities(1, "F3D timeline group")?;
                out.push(group);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};

    fn group(marked: bool, members: &[u32], flags: &[u8], label: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"300", 40);
        if marked {
            bytes.extend_from_slice(&[0; 9]);
            bytes.extend_from_slice(&[1, 0, 0, 0, 0]);
        } else {
            bytes.extend_from_slice(&[0; 10]);
        }
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
        for member in members {
            push_marked_reference(&mut bytes, *member);
        }
        bytes.extend_from_slice(flags);
        lp_utf16(&mut bytes, label);
        bytes
    }

    #[test]
    fn plain_and_marked_groups_store_ordinal_members_and_label() {
        for marked in [false, true] {
            assert_eq!(
                parse(&group(marked, &[41, 42], &[0, 1], "Holes"), 2),
                Some((3, vec![41, 42], "Holes".to_owned()))
            );
            assert_eq!(
                parse(&group(marked, &[41], &[0], ""), 1),
                Some((3, vec![41], String::new()))
            );
        }
    }

    #[test]
    fn a_group_ends_at_its_label() {
        let mut record = group(false, &[41], &[0], "A");
        assert!(parse(&record, 2).is_none());
        record.push(0);
        assert!(parse(&record, 1).is_none());
        assert!(parse(&group(false, &[], &[0], "A"), 1).is_none());
        assert!(parse(&group(false, &[41], &[2], "A"), 1).is_none());
    }
}
