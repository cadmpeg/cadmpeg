use super::parameter_scope::ParameterScopeSources;
use super::sheet_metal_rule::{linked_settings_rule, local, rule_values, typed};
use crate::design::decode::meta::StreamTypes;
use crate::ids::native_stream;
use crate::layout::{
    sheet_metal_contour_compact_carrier as carrier_layout,
    sheet_metal_contour_short_prefix as prefix, sheet_metal_contour_vector_owner as vector_layout,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::sheet_metal::contour::{
    DesignContourFlangeOperation, DesignContourRule, DesignContourTravel,
};
use crate::records::identity::Located;
use crate::records::sheet_metal_settings::SETTINGS_GUID;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::units::NonzeroVector3;

const CONTOUR_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";
const CARRIER_GUID: &str = "CAA55628-037B-4D01-9C74-26118F70B63E";
const OWNER_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
const EPS_DIRECTION_SQUARED_NORM: f64 = 1.0e-9;

fn unit_vector(value: Vector3) -> Option<NonzeroVector3> {
    if (value.dot(value) - 1.0).abs() > EPS_DIRECTION_SQUARED_NORM {
        return None;
    }
    NonzeroVector3::new(value)
}

fn slot(
    frame: View<'_>,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    guid: &str,
    versions: &[u32],
) -> Option<(Located<u32>, usize)> {
    let mut result = None;
    for at in frame.position()..usize::try_from(scope.reference_count_offset()).ok()? {
        let mut view = frame;
        view.seek(at)?;
        let Some(reference) = local(&mut view, types, Some(guid)) else {
            continue;
        };
        if !versions
            .iter()
            .any(|version| typed(types, reference.value, guid, *version))
            || !scope
                .reference_members()
                .values()
                .any(|value| *value == reference.value)
        {
            continue;
        }
        if result.replace((reference, view.position())).is_some() {
            return None;
        }
    }
    result
}

/// Whether owner record `index` holds the parameter `kind` by assumption, or
/// `None` where it holds another parameter or is no owner.
fn distance_owner(
    scope: &DesignParameterScope,
    sources: &ParameterScopeSources<'_>,
    types: &StreamTypes<'_>,
    index: u32,
    kind: &str,
) -> Option<bool> {
    let stream = native_stream(&scope.id);
    let mut definitions = sources
        .parameters
        .iter()
        .filter(|parameter| {
            native_stream(&parameter.id) == stream && parameter.owner_record_index() == Some(index)
        })
        .peekable();
    if definitions.peek().is_some() {
        return definitions
            .all(|parameter| parameter.source_kind() == kind)
            .then_some(false);
    }
    if sources.parameter_owners.iter().any(|owner| {
        owner.record_index() == index
            && owner.scope_record_index() == scope.record_index
            && native_stream(owner.id()) == stream
            && !sources.parameters.iter().any(|parameter| {
                native_stream(&parameter.id) == stream
                    && parameter.record_index == owner.parameter_record_index()
            })
    }) {
        return Some(false);
    }
    types
        .get(&u64::from(index))
        .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(OWNER_GUID))
        .then_some(true)
}

fn travel(
    frame: View<'_>,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
    end: u64,
) -> Option<DesignContourTravel> {
    let mut result = None;
    for at in frame
        .position()
        .checked_add(vector_layout::OWNER_REFERENCE_PREFIX)?
        ..usize::try_from(end).ok()?
    {
        let mut owner_view = frame;
        owner_view.seek(at)?;
        let Some(owner) = local(&mut owner_view, types, None) else {
            continue;
        };
        if owner_view.position() > usize::try_from(end).ok()?
            || !scope
                .reference_members()
                .values()
                .any(|value| *value == owner.value)
        {
            continue;
        }
        let Some(owner_role_assumed) =
            distance_owner(scope, sources, types, owner.value, "AlongDistance")
        else {
            continue;
        };
        let offset = at.checked_sub(vector_layout::OWNER_REFERENCE_PREFIX)?;
        let mut vector = frame;
        vector.seek(offset)?;
        let value = Vector3::new(vector.f64_le()?, vector.f64_le()?, vector.f64_le()?);
        if vector.u8()? != 0 {
            continue;
        }
        let Some(value) = unit_vector(value) else {
            continue;
        };
        if result
            .replace(DesignContourTravel {
                owner,
                owner_role_assumed,
                direction: Some(Located {
                    value,
                    offset: u64_from_index(offset),
                }),
            })
            .is_some()
        {
            return None;
        }
    }
    result
}

/// The rule that the settings record `index` of `scope` names.
fn linked_rule(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    index: u32,
    scope: &DesignParameterScope,
    sources: &ParameterScopeSources<'_>,
) -> Option<DesignContourRule> {
    let (record_index, reference_assumed) =
        linked_settings_rule(bytes, records, types, index, scope, CONTOUR_GUID, sources)?;
    let values = rule_values(bytes, records, types, record_index)?;
    Some(DesignContourRule {
        record_index,
        reference_assumed,
        values_assumed: values.assumed,
        bend_radius: values.bend_radius,
        thickness: values.thickness?,
        k_factor: values.k_factor,
    })
}

fn operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
) -> Option<DesignContourFlangeOperation> {
    if scope.kind() != DesignFeatureKind::ContourFlange {
        return None;
    }
    if typed(types, scope.record_index, CONTOUR_GUID, current::VERSION) {
        return current::operation(bytes, records, scope, types, sources);
    }
    if ![3, 4, 6]
        .into_iter()
        .any(|version| typed(types, scope.record_index, CONTOUR_GUID, version))
    {
        return None;
    }
    let mut frame = View::over_retained(bytes).child(
        usize::try_from(scope.byte_offset()).ok()?,
        usize::try_from(scope.reference_count_offset()).ok()?,
    )?;
    frame.skip(prefix::ZERO_RUN)?;
    if frame.take(prefix::EXTENSION - prefix::ZERO_RUN)? != [0; 9] {
        return None;
    }
    match frame.u8()? {
        0 => {}
        1 if frame.u32_le()? == 0 => {}
        _ => return None,
    }
    if frame.u8()? != 1 {
        return None;
    }
    let operation = Located {
        offset: u64_from_index(frame.position()),
        value: frame.u32_le()?,
    };
    let carrier_slot = slot(frame, scope, types, CARRIER_GUID, &[0]);
    let settings_slot = slot(frame, scope, types, SETTINGS_GUID, &[1, 2, 3]);
    if settings_slot
        .as_ref()
        .zip(carrier_slot.as_ref())
        .is_some_and(|((_, after_settings), (carrier, _))| {
            u64_from_index(*after_settings) > carrier.offset
        })
    {
        return None;
    }
    let profile_control = carrier_slot.as_ref().and_then(|(carrier, _)| {
        let mut control = frame;
        control.seek(
            usize::try_from(carrier.offset)
                .ok()?
                .checked_sub(carrier_layout::CARRIER_REFERENCE)?,
        )?;
        let value = Located {
            offset: u64_from_index(control.position()),
            value: control.u32_le()?,
        };
        (control.u8()? == 0).then_some(value)
    });
    let inline_thickness = carrier_slot.as_ref().and_then(|(_, after_carrier)| {
        let mut thickness = frame;
        thickness.seek(*after_carrier)?;
        Some(Located {
            offset: u64_from_index(*after_carrier),
            value: PositiveReal::new(thickness.f64_le()?)?,
        })
    });
    let carrier = carrier_slot.map(|(carrier, _)| carrier);
    let settings = settings_slot.map(|(settings, _)| settings);
    let travel = travel(
        frame,
        scope,
        types,
        sources,
        settings
            .as_ref()
            .map_or(scope.reference_count_offset(), |settings| settings.offset),
    );
    let rule = settings
        .as_ref()
        .and_then(|settings| linked_rule(bytes, records, types, settings.value, scope, sources));
    Some(DesignContourFlangeOperation {
        operation,
        carrier,
        settings,
        profile_control,
        inline_thickness,
        travel,
        rule,
        current: None,
    })
}

pub(super) fn bind(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
    scopes: &mut [DesignParameterScope],
) {
    for scope in scopes {
        if scope.kind() != DesignFeatureKind::ContourFlange {
            continue;
        }
        let value = operation(bytes, records, scope, types, sources);
        if let DesignScopePayloadMut::ContourFlange(slot) = scope.payload_mut() {
            *slot = value;
        }
    }
}

mod current;

#[cfg(test)]
mod tests;
