// SPDX-License-Identifier: Apache-2.0
//! The operation frame of a version-7 `ContourFlange` scope.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    distance_owner, linked_rule, local, typed, unit_vector, CARRIER_GUID, OWNER_GUID, SETTINGS_GUID,
};
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::scopes::as_built_joint_code::flag;
use crate::design::decode::scopes::parameter_scope::ParameterScopeSources;
use crate::design::decode::scopes::shared_frames::zeros;
use crate::layout::sheet_metal_contour_v7_prefix as prefix;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::sheet_metal::contour::{
    DesignContourCurrentFrame, DesignContourCurve, DesignContourExtent,
    DesignContourFlangeOperation, DesignContourTravel,
};
use cadmpeg_f3d_native::records::feature::sheet_metal::DesignFlangeSide;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveReal;

pub(super) const VERSION: u32 = 7;
const BEND_RADIUS_OVERRIDE_GUID: &str = "9C4242C5-68AE-4C93-B839-AA1989258D06";
const GROUP_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
/// The zero run, the LP-UTF16 UUID and the three zero bytes between the last
/// group reference and the reference count.
const CLOSING_ZERO_RUN: usize = 8;
const UUID_UNITS: u32 = 36;
const CLOSING_ZERO_BYTES: usize = 3;
const EDGE_CONTROLS_LEN: usize = 10;
const DIRECTION_LEN: usize = 24;

fn word(view: &mut View<'_>, expected: u32) -> Option<()> {
    (view.u32_le()? == expected).then_some(())
}

const PROFILE_SELECTION_GUID: &str = "9FAA93B5-F87B-468A-BF9A-99C18B84350A";
const ENTITY_SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const PROFILE_CHAIN_GUID: &str = "E2B2D4F5-6FEC-4B43-9B9F-7A95FF0B9F8C";
const CURVE_IDENTITY_GUID: &str = "E2CEFD18-D755-4E09-8E7F-953A2F6D43F8";
const INDEXED_HEADER: usize = 11;
const REFERENCE_LEN: usize = 11;
const PROFILE_ZEROS: usize = 10;
const IDENTITY_ZEROS: usize = 18;

/// The bytes of the one record at `index`, of type `guid` and version
/// `version`, after its indexed header and `zero_run` zero bytes.
fn record_body<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    (index, guid, version): (u32, &str, u32),
    zero_run: usize,
) -> Option<View<'a>> {
    if !typed(types, index, guid, version) {
        return None;
    }
    let start = *records.offsets(index).first()?;
    let end = records
        .next_offset(start.checked_add(1)?)
        .unwrap_or(bytes.len());
    let mut view = View::over_retained(bytes).child(start, end)?;
    view.skip(INDEXED_HEADER)?;
    zeros(&mut view, zero_run)?;
    Some(view)
}

/// The curves of a profile, and whether the group names each of them by a
/// selection of its own.
type ProfileCurves = (Vec<DesignContourCurve>, bool);

fn references(
    view: &mut View<'_>,
    types: &StreamTypes<'_>,
    guid: Option<&str>,
) -> Option<Vec<u32>> {
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), REFERENCE_LEN)?.get();
    (0..count)
        .map(|_| Some(local(view, types, guid)?.value))
        .collect()
}

fn profile_curves(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    group: u32,
) -> Option<ProfileCurves> {
    let body = |record, zero_run| record_body(bytes, records, types, record, zero_run);
    let curve = |record: u32| {
        let mut identity = body((record, CURVE_IDENTITY_GUID, 0), IDENTITY_ZEROS)?;
        let curve = DesignContourCurve {
            record_index: record,
            sketch: identity.u64_le()?,
            curve: identity.u64_le()?,
        };
        identity.is_empty().then_some(curve)
    };
    let mut view = body((group, GROUP_GUID, 1), PROFILE_ZEROS)?;
    let members = references(&mut view, types, None)?;
    let chain_of = match members.as_slice() {
        [] => return None,
        [member] if typed(types, *member, PROFILE_SELECTION_GUID, 0) => Some(*member),
        _ => None,
    };
    let Some(selection) = chain_of else {
        let curves = members
            .into_iter()
            .map(|member| {
                let mut view = body((member, ENTITY_SELECTION_GUID, 1), PROFILE_ZEROS)?;
                curve(local(&mut view, types, Some(CURVE_IDENTITY_GUID))?.value)
            })
            .collect::<Option<Vec<_>>>()?;
        return Some((curves, true));
    };
    let mut view = body((selection, PROFILE_SELECTION_GUID, 0), PROFILE_ZEROS)?;
    let chain = local(&mut view, types, Some(PROFILE_CHAIN_GUID))?.value;
    let mut view = body((chain, PROFILE_CHAIN_GUID, 0), PROFILE_ZEROS)?;
    if local(&mut view, types, Some(PROFILE_SELECTION_GUID))?.value != selection {
        return None;
    }
    let curves = references(&mut view, types, Some(CURVE_IDENTITY_GUID))?
        .into_iter()
        .map(curve)
        .collect::<Option<Vec<_>>>()?;
    view.is_empty().then_some((curves, false))
}

pub(super) fn operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    sources: &ParameterScopeSources<'_>,
) -> Option<DesignContourFlangeOperation> {
    let member = |reference: &Located<u32>| scope.names_record(reference.value);
    let mut view = View::over_retained(bytes).child(
        usize::try_from(scope.byte_offset()).ok()?,
        usize::try_from(scope.reference_count_offset()).ok()?,
    )?;
    view.skip(prefix::ZERO_RUN)?;
    zeros(&mut view, prefix::EXTENSION - prefix::ZERO_RUN)?;
    if !flag(&mut view)? {
        return None;
    }
    word(&mut view, 0)?;
    if !flag(&mut view)? {
        return None;
    }
    let operation = Located::read(&mut view, View::u32_le)?;
    word(&mut view, 1)?;
    zeros(&mut view, prefix::SYMMETRIC - prefix::CONTROL_ZERO_RUN)?;
    let symmetric = flag(&mut view)?;
    let two_sides = flag(&mut view)?;
    let side = DesignFlangeSide::from_bytes(view.u8()?, view.u8()?)?;
    let direction = if view.unread().get(..DIRECTION_LEN)? == [0; DIRECTION_LEN] {
        view.skip(DIRECTION_LEN)?;
        None
    } else {
        Some(Located::read(&mut view, |view| {
            unit_vector(Vector3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?))
        })?)
    };
    let against_owner = if view.unread().first() == Some(&0) {
        view.skip(1)?;
        None
    } else {
        Some(local(&mut view, types, Some(OWNER_GUID)).filter(member)?)
    };
    let extent = match (symmetric, two_sides) {
        (false, false) => DesignContourExtent::OneSide,
        (true, false) => DesignContourExtent::Symmetric,
        (false, true) => DesignContourExtent::TwoSides,
        (true, true) => return None,
    };
    if against_owner.is_some() != two_sides {
        return None;
    }
    if let Some(against) = &against_owner {
        distance_owner(scope, sources, types, against.value, "AgainstDistance")?;
    }
    let along = local(&mut view, types, Some(OWNER_GUID)).filter(member)?;
    distance_owner(scope, sources, types, along.value, "AlongDistance")?;
    word(&mut view, 1)?;
    zeros(&mut view, 4)?;
    let settings = local(&mut view, types, Some(SETTINGS_GUID)).filter(member)?;
    word(&mut view, 1)?;
    zeros(&mut view, 2)?;
    word(&mut view, 2)?;
    zeros(&mut view, EDGE_CONTROLS_LEN)?;
    let carrier = local(&mut view, types, Some(CARRIER_GUID)).filter(member)?;
    let inline_thickness = Located::read(&mut view, |view| PositiveReal::new(view.f64_le()?))?;
    word(&mut view, 2)?;
    zeros(&mut view, 10)?;
    word(&mut view, 1)?;
    let profile_group = local(&mut view, types, Some(GROUP_GUID)).filter(member)?;
    zeros(&mut view, 4)?;
    word(&mut view, 1)?;
    local(&mut view, types, None)?;
    zeros(&mut view, CLOSING_ZERO_RUN)?;
    word(&mut view, UUID_UNITS)?;
    view.skip(usize::try_from(UUID_UNITS).ok()?.checked_mul(2)?)?;
    zeros(&mut view, CLOSING_ZERO_BYTES)?;
    if !view.is_empty() {
        return None;
    }
    let bend_radius_override = scope.reference_members().values().any(|index| {
        types
            .get(u64::from(*index))
            .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(BEND_RADIUS_OVERRIDE_GUID))
    });
    let rule = linked_rule(bytes, records, types, settings.value, scope, sources);
    let (profile_curves, separate_picks) =
        profile_curves(bytes, records, types, profile_group.value).unwrap_or_default();
    Some(DesignContourFlangeOperation {
        operation,
        carrier: Some(carrier),
        settings: Some(settings),
        profile_control: None,
        inline_thickness: Some(inline_thickness),
        travel: Some(DesignContourTravel {
            owner: along,
            owner_role_assumed: false,
            direction,
        }),
        rule,
        current: Some(DesignContourCurrentFrame {
            extent,
            side,
            against_owner,
            profile_curves,
            separate_picks,
            profile_group,
            bend_radius_override,
        }),
    })
}
