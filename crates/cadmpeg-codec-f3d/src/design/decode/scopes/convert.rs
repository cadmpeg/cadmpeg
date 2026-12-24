// SPDX-License-Identifier: Apache-2.0
//! The point pick and the rule of a `ConvertToSheetMetal` scope.

use super::parameter_scope::ParameterScopeSources;
use super::point_data::POINT_DATA_TYPE_GUID;
use super::sheet_metal_rule::{local, rule_values, typed};
use crate::design::decode::meta::StreamTypes;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::geometric_relationship::SELECTION_TYPE;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::sheet_metal::convert::{DesignConvertOperation, DesignConvertRule};
use crate::records::sheet_metal_settings::{CONVERT_GUID, RULE_GUID};
use cadmpeg_core::decode::View;

/// The end of the name of a rule that a conversion makes.
const RULE_NAME_END: &str = "(Convert)";
const INDEXED_HEADER: usize = 11;

fn is_type(types: &StreamTypes<'_>, index: u32, guid: &str) -> bool {
    types
        .get(&u64::from(index))
        .is_some_and(|(found, _)| found.eq_ignore_ascii_case(guid))
}

/// The bytes after the indexed header of the recipe that `selection` names.
fn recipe<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    selection: u32,
) -> Option<&'a [u8]> {
    let (guid, version) = types.get(&u64::from(selection))?;
    if !guid.eq_ignore_ascii_case(SELECTION_TYPE) {
        return None;
    }
    let zeros = match version {
        2 => 10,
        3 => 11,
        _ => return None,
    };
    let (start, end) = records.frames(selection).next()?;
    let mut view = View::over_retained(bytes).child(start, end)?;
    view.skip(INDEXED_HEADER)?;
    if view.take(zeros)?.iter().any(|byte| *byte != 0) || view.u8()? > 1 {
        return None;
    }
    let recipe = local(&mut view, types, None)?.value;
    let start = *records.offsets(recipe).first()?;
    let end = records
        .next_offset(start.checked_add(1)?)
        .unwrap_or(bytes.len());
    let mut view = View::over_retained(bytes).child(start, end)?;
    view.skip(INDEXED_HEADER)?;
    (!view.is_empty()).then(|| view.unread())
}

/// Whether the point pick of `scope` selects by the recipe of its first face
/// group, and the second face group by another.
fn point_pick_repeats_first_face(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    scope: &DesignParameterScope,
) -> bool {
    let members = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let &[_, first, _, second, point, picked] = members.as_slice() else {
        return false;
    };
    let recipe = |selection| recipe(bytes, records, types, selection);
    is_type(types, point, POINT_DATA_TYPE_GUID)
        && recipe(picked)
            .is_some_and(|picked| recipe(first) == Some(picked) && recipe(second) != Some(picked))
}

/// The one rule whose name says that a conversion made it, where the design
/// holds one conversion, the name of every rule reads, and no settings record
/// binds that conversion to another rule.
fn rule(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
    scope: &DesignParameterScope,
) -> Option<DesignConvertRule> {
    let of_type = |expected: &'static str| {
        types
            .iter()
            .filter(move |(_, (guid, _))| guid.eq_ignore_ascii_case(expected))
            .map(|(index, _)| *index)
    };
    if of_type(CONVERT_GUID).count() != 1 {
        return None;
    }
    let mut made = None;
    for index in of_type(RULE_GUID) {
        let index = u32::try_from(index).ok()?;
        let values = rule_values(bytes, records, types, index)?;
        if values.name.as_deref()?.ends_with(RULE_NAME_END)
            && made.replace((index, values)).is_some()
        {
            return None;
        }
    }
    let (index, values) = made?;
    let stream = crate::ids::native_stream(&scope.id)?;
    let conversion = Some(u64::from(scope.record_index));
    if sources.sheet_metal_settings.iter().any(|settings| {
        crate::ids::native_stream(settings.id()) == Some(stream)
            && settings.converted_by() == conversion
            && settings.rule_record_index != u64::from(index)
    }) {
        return None;
    }
    Some(DesignConvertRule {
        record_index: index,
        thickness: values.thickness,
        bend_radius: values.bend_radius,
        k_factor: values.k_factor,
        reliefs: values.reliefs,
        values_assumed: values.assumed && values.any_from_version_one(),
        name: values.name,
    })
}

pub(super) fn bind(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
    scopes: &mut [DesignParameterScope],
) {
    for scope in scopes.iter_mut().filter(|scope| {
        scope.kind() == DesignFeatureKind::ConvertToSheetMetal
            && typed(types, scope.record_index, CONVERT_GUID, 0)
    }) {
        let operation = DesignConvertOperation {
            point_pick_repeats_first_face: point_pick_repeats_first_face(
                bytes, records, types, scope,
            ),
            rule: rule(bytes, records, types, sources, scope),
        };
        if let DesignScopePayloadMut::ConvertToSheetMetal(slot) = scope.payload_mut() {
            *slot = Some(operation);
        }
    }
}

#[cfg(test)]
mod tests;
