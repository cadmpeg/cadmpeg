// SPDX-License-Identifier: Apache-2.0
//! Timeline group records (f3d.md §3.1 "A timeline group has type GUID").

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::layout::timeline_group_prefix as plain;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::entity_header::{SegmentTypeData, DESIGN_MODULE_FUSION};
use cadmpeg_f3d_native::records::feature::timeline_group::DesignTimelineGroup;

pub(crate) const GROUP_TYPE: &str = "A917FE80-93D6-45AD-B741-93BB1ACA5E61";
const GROUP_BASE: &str = "CB844AB6-240D-4FC9-9C9F-3679DC896D6F";
const LABEL_CODE_UNITS: std::ops::RangeInclusive<usize> = 0..=256;

fn trailing_flags(row: &SegmentTypeData) -> Option<usize> {
    let registered = super::meta::has_module_and_base(row, DESIGN_MODULE_FUSION, GROUP_BASE);
    match (registered, row.version) {
        (true, 1) => Some(1),
        (true, 2) => Some(2),
        _ => None,
    }
}

fn is_flag(byte: Option<&u8>) -> bool {
    matches!(byte, Some(0 | 1))
}

fn parse(record: &[u8], flags: usize) -> Option<(u32, Vec<u32>, String)> {
    let ordinal_at = empty_prologue_end(record, 0)?;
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
        let (target, _) =
            cadmpeg_f3d_native::bytes::take_reference(record, &mut cursor)?.into_local()?;
        members.push(u32::try_from(target).ok()?);
    }
    for _ in 0..flags {
        if !is_flag(record.get(cursor)) {
            return None;
        }
        cursor += 1;
    }
    let (label, end) =
        cadmpeg_f3d_native::bytes::lp_utf16_bounded(record, cursor, LABEL_CODE_UNITS)?;
    (count > 0 && end == record.len()).then_some((ordinal, members, label))
}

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
        let meta = scan.parsed_metastream(&entry.name)?;
        let rows = meta
            .types
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_type(GROUP_TYPE))
            .collect::<Vec<_>>();
        if rows.is_empty() {
            continue;
        }
        let Some(bulk_entry) = scan.paired_bulk(&entry.name) else {
            continue;
        };
        let bytes = scan.entry_bytes(&bulk_entry.name)?;
        let Some(index) = readable(crate::metastream::RecordIndex::new(bytes, &meta))? else {
            losses.push(F3dLossCode::HistoryTimelineGroupUnread.note(format!(
                "{}: record index cannot be read; its timeline groups stand in no folder",
                bulk_entry.name
            )));
            continue;
        };
        for (tag, row) in rows {
            let flags = trailing_flags(row);
            for &entity in row.entities.values() {
                let group = flags
                    .zip(index.record(entity, tag))
                    .and_then(|(flags, record)| {
                        let (ordinal, members, label) = parse(record.members, flags)?;
                        let offset = u64::try_from(record.frame.start).ok()?;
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
    use super::*;
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::with_decode_policy;
    use crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
    use cadmpeg_core::decode::DecodePolicy;

    #[test]
    fn an_unreadable_record_index_is_reported() {
        let meta = design_metastream_with_records(
            &[(GROUP_TYPE, GROUP_BASE, 1, "Fusion", &[40])],
            &[(40, 9999)],
        );
        let bytes = f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            b"",
            &[],
            &[0; 16],
            &meta,
        );
        let mut losses = Vec::new();
        let groups = with_decode_policy(&DecodePolicy::service(), |ctx| {
            let scan =
                crate::container::scan(ctx, cadmpeg_core::decode::View::over_retained(&bytes))
                    .unwrap();
            decode(ctx, &scan, &mut losses)
        })
        .unwrap();
        assert!(groups.is_empty());
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::HistoryTimelineGroupUnread.kind()));
    }
}
