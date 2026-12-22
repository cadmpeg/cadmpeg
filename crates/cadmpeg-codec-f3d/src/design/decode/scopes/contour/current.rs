// SPDX-License-Identifier: Apache-2.0
//! The operation frame of a version-7 `ContourFlange` scope.

use super::{
    distance_owner, linked_rule, local, unit_vector, Types, CARRIER_GUID, OWNER_GUID, SETTINGS_GUID,
};
use crate::design::decode::scopes::parameter_scope::ParameterScopeSources;
use crate::layout::sheet_metal_contour_v7_prefix as prefix;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::sheet_metal::contour::{
    DesignContourCurrentFrame, DesignContourExtent, DesignContourFlangeOperation,
    DesignContourTravel,
};
use crate::records::feature::sheet_metal::DesignFlangeSide;
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveReal;

/// The version of the scope type whose frame this module reads.
pub(super) const VERSION: u32 = 7;
/// The type of the record that binds a bend radius of the feature's own.
const BEND_RADIUS_OVERRIDE_GUID: &str = "9C4242C5-68AE-4C93-B839-AA1989258D06";
const GROUP_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
/// The zero run, the LP-UTF16 UUID and the three zero bytes between the last
/// group reference and the reference count.
const CLOSING_ZERO_RUN: usize = 8;
const UUID_UNITS: u32 = 36;
const CLOSING_ZERO_BYTES: usize = 3;
/// The flip byte, five owner slots and the form word, which are zero in a
/// contour flange.
const EDGE_CONTROLS_LEN: usize = 10;
const DIRECTION_LEN: usize = 24;

fn zeros(view: &mut View<'_>, count: usize) -> Option<()> {
    view.take(count)?
        .iter()
        .all(|byte| *byte == 0)
        .then_some(())
}

fn word(view: &mut View<'_>, expected: u32) -> Option<()> {
    (view.u32_le()? == expected).then_some(())
}

fn flag(view: &mut View<'_>) -> Option<bool> {
    match view.u8()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Read the operation of `scope` from its indexed header to its reference
/// count. Every byte of the frame has one place in the grammar.
pub(super) fn operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &Types<'_>,
    sources: &ParameterScopeSources<'_>,
) -> Option<DesignContourFlangeOperation> {
    let member = |reference: &Located<u32>| {
        scope
            .reference_members()
            .values()
            .any(|value| *value == reference.value)
    };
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
    let operation = Located {
        offset: u64_from_index(view.position()),
        value: view.u32_le()?,
    };
    word(&mut view, 1)?;
    zeros(&mut view, prefix::SYMMETRIC - prefix::CONTROL_ZERO_RUN)?;
    let symmetric = flag(&mut view)?;
    let two_sides = flag(&mut view)?;
    let side = DesignFlangeSide::from_bytes(view.u8()?, view.u8()?)?;
    let direction = if view.unread().get(..DIRECTION_LEN)? == [0; DIRECTION_LEN] {
        view.skip(DIRECTION_LEN)?;
        None
    } else {
        Some(Located {
            offset: u64_from_index(view.position()),
            value: unit_vector(Vector3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?))?,
        })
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
    let owner_role_assumed = distance_owner(scope, sources, types, along.value, "AlongDistance")?;
    word(&mut view, 1)?;
    zeros(&mut view, 4)?;
    let settings = local(&mut view, types, Some(SETTINGS_GUID)).filter(member)?;
    word(&mut view, 1)?;
    zeros(&mut view, 2)?;
    word(&mut view, 2)?;
    zeros(&mut view, EDGE_CONTROLS_LEN)?;
    let carrier = local(&mut view, types, Some(CARRIER_GUID)).filter(member)?;
    let inline_thickness = Located {
        offset: u64_from_index(view.position()),
        value: PositiveReal::new(view.f64_le()?)?,
    };
    word(&mut view, 2)?;
    // A zero word, two null references and an empty result run.
    zeros(&mut view, 10)?;
    word(&mut view, 1)?;
    let profile_group = local(&mut view, types, Some(GROUP_GUID)).filter(member)?;
    zeros(&mut view, 4)?;
    word(&mut view, 1)?;
    local(&mut view, types, None)?;
    zeros(&mut view, CLOSING_ZERO_RUN)?;
    word(&mut view, UUID_UNITS)?;
    view.skip(2 * usize::try_from(UUID_UNITS).ok()?)?;
    zeros(&mut view, CLOSING_ZERO_BYTES)?;
    if !view.is_empty() {
        return None;
    }
    let bend_radius_override = scope.reference_members().values().any(|index| {
        types
            .get(&u64::from(*index))
            .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(BEND_RADIUS_OVERRIDE_GUID))
    });
    let rule = linked_rule(bytes, records, types, settings.value, scope, sources);
    Some(DesignContourFlangeOperation {
        operation,
        carrier: Some(carrier),
        settings: Some(settings),
        profile_control: None,
        inline_thickness: Some(inline_thickness),
        travel: Some(DesignContourTravel {
            owner: along,
            owner_role_assumed,
            direction,
        }),
        rule,
        current: Some(DesignContourCurrentFrame {
            extent,
            side,
            against_owner,
            profile_group,
            bend_radius_override,
        }),
    })
}
