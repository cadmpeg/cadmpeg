use super::parameter_scope::ParameterScopeSources;
use crate::bytes::take_reference;
use crate::design::decode::sheet_metal_rule_record::{self, RuleValues};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, View};
use std::collections::HashMap;

pub(super) type Types<'a> = HashMap<u64, (&'a str, u32)>;
pub(super) const UNFOLD_GUID: &str = "EC187027-FF97-48A3-8031-F923807E630B";
pub(super) const SETTINGS_GUID: &str = "E75C86D6-76D8-4F1F-BC16-AB8CB74958B0";
pub(super) const RULE_GUID: &str = "B42ED662-8999-4C1B-A744-759D1D446D55";
pub(super) const PRESENTATION_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";

pub(super) fn typed(types: &Types<'_>, index: u32, guid: &str, version: u32) -> bool {
    types
        .get(&u64::from(index))
        .is_some_and(|(found, v)| found.eq_ignore_ascii_case(guid) && *v == version)
}

pub(super) fn local(
    view: &mut View<'_>,
    types: &Types<'_>,
    expected: Option<&str>,
) -> Option<Located<u32>> {
    let offset = u64_from_index(view.position());
    let mut at = 0;
    let reference = take_reference(view.unread(), &mut at)?;
    let (target, inline) = reference.local()?;
    let target = u32::try_from(target).ok()?;
    if let Some(inline) = inline {
        if expected.is_some_and(|guid| !guid.eq_ignore_ascii_case(inline))
            || types
                .get(&u64::from(target))
                .is_some_and(|(guid, _)| !guid.eq_ignore_ascii_case(inline))
        {
            return None;
        }
    }
    if expected.is_some_and(|expected| {
        types
            .get(&u64::from(target))
            .is_some_and(|(guid, _)| !guid.eq_ignore_ascii_case(expected))
    }) {
        return None;
    }
    view.skip(at)?;
    Some(Located {
        value: target,
        offset,
    })
}

/// The rule index of the one decoded settings record that has this record
/// index and this owner in the owner's stream, and whether the order of that
/// record is assumed.
fn decoded_settings_rule(
    sources: &ParameterScopeSources<'_>,
    owner_scope: &DesignParameterScope,
    index: u32,
) -> Option<(u32, bool)> {
    let stream = crate::ids::native_stream(&owner_scope.id)?;
    let mut matching = sources.sheet_metal_settings.iter().filter(|settings| {
        settings.record_index == u64::from(index)
            && settings.owner_record_index == u64::from(owner_scope.record_index)
            && crate::ids::native_stream(settings.id()) == Some(stream)
    });
    let settings = matching.next()?;
    let rule = u32::try_from(settings.rule_record_index).ok()?;
    (matching.next().is_none()).then_some((rule, settings.mask_order_assumed))
}

/// The rule link of a settings record, and whether it is assumed. A decoded
/// settings record gives the exact index; a frame that is not decoded falls
/// back to the frame scan.
pub(super) fn linked_settings_rule(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &Types<'_>,
    index: u32,
    owner_scope: &DesignParameterScope,
    owner_guid: &str,
    sources: &ParameterScopeSources<'_>,
) -> Option<(u32, bool)> {
    if let Some(rule) = decoded_settings_rule(sources, owner_scope, index) {
        return Some(rule);
    }
    settings_rule(
        bytes,
        records,
        types,
        index,
        owner_scope.record_index,
        owner_guid,
    )
}

pub(super) fn settings_rule(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &Types<'_>,
    index: u32,
    owner: u32,
    owner_guid: &str,
) -> Option<(u32, bool)> {
    if let Some(rule) = exact_settings_rule(bytes, records, types, index, owner) {
        return Some(rule);
    }
    let (guid, version) = *types.get(&u64::from(index))?;
    if !guid.eq_ignore_ascii_case(SETTINGS_GUID) || !matches!(version, 1..=3) {
        return None;
    }
    let mut result = None;
    for (start, end) in records.frames(index) {
        let Some(frame) = View::over_retained(bytes).child(start, end) else {
            continue;
        };
        let mut prefix = frame;
        if prefix.skip(11).is_none() || prefix.take(10) != Some(&[0; 10][..]) {
            continue;
        }
        let mut owner_at = None;
        for width in [11, crate::bytes::TYPED_LOCAL_REFERENCE_LEN] {
            let Some(at) = end.checked_sub(width) else {
                continue;
            };
            let mut tail = frame;
            if tail.seek(at).is_none() {
                continue;
            }
            let Some(target) = local(&mut tail, types, Some(owner_guid)) else {
                continue;
            };
            if target.value != owner || !tail.is_empty() {
                continue;
            }
            if owner_at.replace(at).is_some() {
                return None;
            }
        }
        let Some(owner_at) = owner_at else {
            continue;
        };
        for at in prefix.position()..owner_at {
            let mut candidate = frame;
            candidate.seek(at)?;
            let Some(reference) = local(&mut candidate, types, Some(RULE_GUID)) else {
                continue;
            };
            if candidate.position() > owner_at
                || !(typed(types, reference.value, RULE_GUID, 0)
                    || typed(types, reference.value, RULE_GUID, 1))
            {
                continue;
            }
            if result.replace(reference.value).is_some() {
                return None;
            }
        }
    }
    result.map(|index| (index, true))
}

/// The rule of the one frame that closes, and whether it is a version-3 frame
/// that closes only with its mask before its optional references.
fn exact_settings_rule(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &Types<'_>,
    index: u32,
    owner: u32,
) -> Option<(u32, bool)> {
    let (guid, version) = *types.get(&u64::from(index))?;
    if !guid.eq_ignore_ascii_case(SETTINGS_GUID) {
        return None;
    }
    let slots = match version {
        1 => 6,
        2 => 7,
        3 => 9,
        _ => return None,
    };
    let orders: &[bool] = if version == 3 {
        &[false, true]
    } else {
        &[true]
    };
    let mut result = None;
    for (start, end) in records.frames(index) {
        let mut body = View::over_retained(bytes).child(start, end)?;
        body.skip(11)?;
        if body.take(10)?.iter().any(|byte| *byte != 0) {
            continue;
        }
        let parsed = orders.iter().find_map(|&mask_first| {
            let mut view = body;
            if mask_first {
                view.u32_le()?;
            }
            for _ in 0..slots {
                if view.unread().first() == Some(&0) {
                    view.skip(1)?;
                } else {
                    local(&mut view, types, None)?;
                }
            }
            if !mask_first {
                view.u32_le()?;
            }
            let rule = local(&mut view, types, Some(RULE_GUID))?.value;
            if version == 3 {
                match view.u8()? {
                    0 if view.u8()? == 0 => {}
                    1 if view.take(2)? == [0, 0] => {}
                    _ => return None,
                }
            } else if view.take(4)? != [0; 4] {
                return None;
            }
            local(&mut view, types, Some(PRESENTATION_GUID))?;
            if view.u8()? != 0 || local(&mut view, types, None)?.value != owner || !view.is_empty()
            {
                return None;
            }
            Some((rule, version == 3 && mask_first))
        });
        if let Some(rule) = parsed {
            if result.replace(rule).is_some() {
                return None;
            }
        }
    }
    result
}

/// The values of the one frame of rule record `index` that reads.
pub(super) fn rule_values(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &Types<'_>,
    index: u32,
) -> Option<RuleValues> {
    let (guid, version) = *types.get(&u64::from(index))?;
    if !guid.eq_ignore_ascii_case(RULE_GUID) {
        return None;
    }
    // A bend-allowance record has no paired header, so its frame ends at the
    // next header of any record.
    let frame = |index: u32| {
        let start = *records.offsets(index).first()?;
        let end = records
            .next_header(start.checked_add(1)?)
            .map_or(bytes.len(), |header| header.offset);
        View::over_retained(bytes).child(start, end)
    };
    let mut result = None;
    for (start, end) in records.frames(index) {
        let view = View::over_retained(bytes).child(start, end)?;
        if let Some(values) = sheet_metal_rule_record::read(view, version, types, frame) {
            if result.replace(values).is_some() {
                return None;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests;
