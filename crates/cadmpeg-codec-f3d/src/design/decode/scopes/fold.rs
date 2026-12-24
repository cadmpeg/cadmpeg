use super::parameter_scope::ParameterScopeSources;
use super::sheet_metal_rule::{linked_settings_rule, local, rule_values, typed, UNFOLD_GUID};
use crate::bytes::lp_utf16_bounded;
use crate::design::decode::meta::StreamTypes;
use crate::layout::sheet_metal_bend_line as line_layout;
use crate::layout::sheet_metal_fold_scope_prefix as prefix;
use crate::layout::sheet_metal_unfold_refold_group as group_layout;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::sheet_metal::fold::{
    DesignBendLine, DesignBendOperation, DesignRefoldOperation, DesignUnfoldOperation,
};
use crate::records::identity::Located;
use crate::records::sheet_metal_settings::SETTINGS_GUID;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;

const BEND_LINE_GUID: &str = "88277BC9-C80C-4758-9AD4-DE6CCBEA220A";
const REFOLD_GUID: &str = "483D584F-29AA-46DA-ABA2-F139B0ED8100";
const GROUP_GUID: &str = "99F375B3-8331-47DE-9E99-9A0882F2ED29";
pub(super) const SELECTION_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
/// Bytes of the count before the first bend-line reference.
const COUNT_LEN: usize = 4;
const WRAPPER_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";

/// The bytes of `scope` up to `end` after its header, nine zero bytes and its
/// nullable extension.
pub(super) fn scope_prefix<'a>(
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    end: u64,
) -> Option<View<'a>> {
    let mut view = View::over_retained(bytes).child(
        usize::try_from(scope.byte_offset()).ok()?,
        usize::try_from(end).ok()?,
    )?;
    view.skip(prefix::ZERO_RUN)?;
    if view
        .take(prefix::EXTENSION - prefix::ZERO_RUN)?
        .iter()
        .any(|byte| *byte != 0)
    {
        return None;
    }
    match view.u8()? {
        0 => {}
        1 if view.u32_le()? == 0 => {}
        _ => return None,
    }
    Some(view)
}

/// The first reference of `scope` to a bend-line record, and the counted run
/// that it opens.
fn bend_line_run<'a>(
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<(View<'a>, usize)> {
    let frame = View::over_retained(bytes).child(
        usize::try_from(scope.byte_offset()).ok()?,
        usize::try_from(scope.reference_count_offset()).ok()?,
    )?;
    let end = usize::try_from(scope.reference_count_offset()).ok()?;
    let first = (frame.position().checked_add(COUNT_LEN)?..end).find(|at| {
        let mut view = frame;
        view.seek(*at).is_some()
            && local(&mut view, types, Some(BEND_LINE_GUID))
                .is_some_and(|line| typed(types, line.value, BEND_LINE_GUID, 0))
    })?;
    let mut view = frame;
    view.seek(first.checked_sub(COUNT_LEN)?)?;
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), 11)?.get();
    Some((view, count))
}

/// The bend-line record that `record` names. It has no paired header, so its
/// frame ends at the next header of any record.
fn bend_line(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    record: Located<u32>,
) -> Option<DesignBendLine> {
    let mut lines = records.offsets(record.value).iter().filter_map(|start| {
        let end = records
            .next_offset(start.checked_add(1)?)
            .unwrap_or(bytes.len());
        let mut view = View::over_retained(bytes).child(*start, end)?;
        view.skip(line_layout::ZERO_RUN)?;
        if view.take(line_layout::CONTROL_BYTES - line_layout::ZERO_RUN)? != [0; 10] {
            return None;
        }
        let control_offset = u64_from_index(view.position());
        let control = view.take(line_layout::LINE_POSITION - line_layout::CONTROL_BYTES)?;
        let control_bytes = Located {
            value: NativeBytes::new(control.try_into().ok()?),
            offset: control_offset,
        };
        let position_offset = u64_from_index(view.position());
        let line_position = Located {
            value: view.u32_le()?,
            offset: position_offset,
        };
        let angle_owner = local(&mut view, types, None)?;
        let line_group = local(&mut view, types, Some(SELECTION_GUID))?;
        view.is_empty().then_some(DesignBendLine {
            record,
            control_bytes,
            line_position,
            angle_owner,
            line_group,
        })
    });
    let line = lines.next()?;
    lines.next().is_none().then_some(line)
}

/// The bend-line records of `scope`. `None` where one does not read.
fn bend(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Result<Option<DesignBendOperation>, CodecError> {
    let Some((mut view, count)) = bend_line_run(bytes, scope, types) else {
        return Ok(None);
    };
    let unread = Located {
        value: 0,
        offset: 0,
    };
    let unread = DesignBendLine {
        record: unread,
        control_bytes: Located {
            value: NativeBytes::new([0; 2]),
            offset: 0,
        },
        line_position: unread,
        angle_owner: unread,
        line_group: unread,
    };
    let mut lines = ctx.alloc_filled(count, unread, "bend-line records")?;
    for slot in &mut lines {
        let line = local(&mut view, types, Some(BEND_LINE_GUID))
            .filter(|line| typed(types, line.value, BEND_LINE_GUID, 0))
            .and_then(|line| bend_line(bytes, records, types, line));
        let Some(line) = line else {
            return Ok(None);
        };
        *slot = line;
    }
    let operation = DesignBendOperation { lines };
    Ok(operation.valid_for_scope(scope).then_some(operation))
}

fn unfold(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
) -> Option<DesignUnfoldOperation> {
    if !typed(types, scope.record_index, UNFOLD_GUID, 0) {
        return None;
    }
    let mut view = scope_prefix(bytes, scope, scope.paired_byte_offset())?;
    let control = Located {
        offset: u64_from_index(view.position()),
        value: view.u8()?,
    };
    let bend_group = local(&mut view, types, Some(SELECTION_GUID))?;
    let settings = local(&mut view, types, Some(SETTINGS_GUID))?;
    let wrapper = local(&mut view, types, Some(WRAPPER_GUID))?;
    let stationary_group = local(&mut view, types, Some(SELECTION_GUID))?;
    if [bend_group.value, settings.value, stationary_group.value]
        .iter()
        .any(|id| !scope.reference_members().values().any(|value| value == id))
    {
        return None;
    }
    let rule = linked_settings_rule(
        bytes,
        records,
        types,
        settings.value,
        scope,
        UNFOLD_GUID,
        sources,
    );
    let rule_record_index = rule.map(|(index, _)| index);
    let rule_reference_assumed = rule.is_some_and(|(_, assumed)| assumed);
    let values = rule_record_index.and_then(|rule| rule_values(bytes, records, types, rule));
    let rule_values_assumed = values
        .as_ref()
        .is_some_and(|values| values.assumed && values.k_factor.is_some());
    let rule_k_factor = values.and_then(|values| values.k_factor);
    Some(DesignUnfoldOperation {
        control,
        prefix_end: u64_from_index(view.position()),
        bend_group,
        settings,
        wrapper,
        stationary_group,
        rule_record_index,
        rule_reference_assumed,
        rule_values_assumed,
        rule_k_factor,
    })
}

fn group(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    end: usize,
    types: &StreamTypes<'_>,
    index: u32,
) -> Result<Option<DesignRefoldOperation>, CodecError> {
    let Some(mut view) = View::over_retained(bytes).child(start, end) else {
        return Ok(None);
    };
    let parsed = (|| {
        view.skip(group_layout::ZERO_RUN)?;
        if view.take(group_layout::NAME - group_layout::ZERO_RUN)? != [0; 10] {
            return None;
        }
        let (name, after_name) = lp_utf16_bounded(bytes, view.position(), 21..=21)?;
        if name != "UnfoldRefoldGroupMode" || after_name != start.checked_add(group_layout::MODE)? {
            return None;
        }
        view.seek(after_name)?;
        view.u32_le()?;
        if view.u8()? != 1 {
            return None;
        }
        let count = view.u32_le()?;
        view.counted(u64::from(count), 11)
    })();
    let Some(count) = parsed else {
        return Ok(None);
    };
    let mut members = ctx.alloc_filled_bounded(
        count,
        Located {
            value: 0,
            offset: 0,
        },
        "unfold/refold group members",
    )?;
    for member in &mut members {
        let Some(value) = local(&mut view, types, None) else {
            return Ok(None);
        };
        *member = value;
    }
    if view.take(5) != Some(&[0; 5][..]) || !view.is_empty() {
        return Ok(None);
    }
    Ok(Some(DesignRefoldOperation {
        group_record_index: index,
        group_byte_offset: u64_from_index(start),
        group_paired_byte_offset: u64_from_index(end),
        members,
        preceding_unfolds: Vec::new(),
    }))
}

pub(super) fn bind(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
    scopes: &mut [DesignParameterScope],
) -> Result<(), CodecError> {
    if !scopes.iter().any(|scope| {
        matches!(
            scope.kind(),
            DesignFeatureKind::Bend | DesignFeatureKind::Unfold | DesignFeatureKind::Refold
        )
    }) {
        return Ok(());
    }
    let mut groups = Vec::new();
    for (&index, &(guid, version)) in types {
        if !guid.eq_ignore_ascii_case(GROUP_GUID) || version != 0 {
            continue;
        }
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        for (start, end) in records.frames(index) {
            if let Some(group) = group(ctx, bytes, start, end, types, index)? {
                groups.push(group);
            }
        }
    }
    groups.sort_by_key(|group| (group.group_record_index, group.group_byte_offset));
    for scope in scopes {
        if scope.kind() == DesignFeatureKind::Bend {
            let value = bend(ctx, bytes, records, scope, types)?;
            if let DesignScopePayloadMut::Bend(slot) = scope.payload_mut() {
                *slot = value;
            }
        } else if scope.kind() == DesignFeatureKind::Unfold {
            let value = unfold(bytes, records, scope, types, sources);
            if let DesignScopePayloadMut::Unfold(slot) = scope.payload_mut() {
                *slot = value;
            }
        } else if typed(types, scope.record_index, REFOLD_GUID, 1) {
            let mut candidates = groups.iter().filter(|group| {
                group
                    .members
                    .iter()
                    .any(|member| member.value == scope.record_index)
            });
            let first = candidates.next();
            let value = first
                .filter(|first| {
                    candidates.all(|candidate| {
                        candidate
                            .members
                            .iter()
                            .map(|member| member.value)
                            .eq(first.members.iter().map(|member| member.value))
                    })
                })
                .cloned();
            let value = value.map(|mut group| {
                group.preceding_unfolds = group
                    .members
                    .iter()
                    .map(|member| member.value)
                    .take_while(|index| *index != scope.record_index)
                    .filter(|index| typed(types, *index, UNFOLD_GUID, 0))
                    .collect();
                group
            });
            if let DesignScopePayloadMut::Refold(slot) = scope.payload_mut() {
                *slot = value;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
