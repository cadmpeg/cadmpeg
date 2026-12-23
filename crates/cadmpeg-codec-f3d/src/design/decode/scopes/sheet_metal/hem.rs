// SPDX-License-Identifier: Apache-2.0
//! The operation frame of a sheet-metal hem.

use super::super::shared_frames::marked_record_reference;
use super::SHEET_METAL_HEADER_SHIFTS;
use crate::ids::native_stream;
use crate::layout::edge_flange_reference_groups_wide as groups;
use crate::layout::edge_flange_reference_side_v7 as v7_side;
use crate::layout::hem_common_controls as controls;
use crate::layout::hem_operation_tail as tail;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::sheet_metal::{
    DesignHemForm, DesignHemOperation, DesignHemParameterOwners, SheetMetalHemBendPosition,
};
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::scalar::PositiveReal;

/// The registered type of a hem scope.
pub(in crate::design::decode::scopes) const HEM_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";

/// Offset of the operation from the scope header, before the header shift.
const OPERATION: usize = 85;

/// The LP-UTF16 UUID and the three zero bytes between the operation and the
/// reference count.
const CLOSING_UUID_LEN: usize = 4 + 2 * 36 + 3;

/// Bytes of a marked same-segment reference.
const MARKED_REFERENCE_LEN: usize = 11;

/// The type version whose frame stores a control word after the thickness copy.
const CONTROL_WORD_VERSION: u32 = 7;

pub(in crate::design::decode::scopes) fn bind_hem_operation_from_parameters(
    bytes: &[u8],
    scope: &mut DesignParameterScope,
    version: Option<u32>,
    parameters: &[DesignParameter],
    parameter_owners: &[DesignParameterOwner],
) {
    if scope.kind() != DesignFeatureKind::Hem {
        return;
    }
    let Some(stream) = native_stream(&scope.id) else {
        return;
    };
    let has_kind = |record_index: u32, expected: &str| {
        let mut matches = parameter_owners
            .iter()
            .filter(|owner| {
                native_stream(owner.id()) == Some(stream)
                    && owner.scope_record_index() == scope.record_index
                    && owner.record_index() == record_index
                    && scope
                        .reference_members()
                        .values()
                        .any(|value| value == &owner.record_index())
            })
            .flat_map(|owner| {
                parameters
                    .iter()
                    .filter(move |parameter| {
                        native_stream(&parameter.id) == Some(stream)
                            && parameter.record_index == owner.parameter_record_index()
                    })
                    .map(DesignParameter::source_kind)
            });
        matches.next().is_some_and(|kind| kind == expected) && matches.next().is_none()
    };
    let Some((start, table)) = usize::try_from(scope.byte_offset())
        .ok()
        .zip(usize::try_from(scope.reference_count_offset()).ok())
    else {
        return;
    };
    let references = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let construction = View::over_retained(bytes)
        .child(start, table)
        .and_then(|frame| exact_hem_operation(frame, version, &references, &has_kind));
    if let DesignScopePayloadMut::Hem(slot) = scope.payload_mut() {
        *slot = construction;
    }
}

/// Read the operation of the scope whose primary frame, from its indexed
/// header to its reference count, is `frame`.
fn exact_hem_operation(
    frame: View<'_>,
    version: Option<u32>,
    references: &[u32],
    has_kind: &impl Fn(u32, &str) -> bool,
) -> Option<DesignHemOperation> {
    // The header shift is recovered by agreement, so a frame that reads under
    // both shifts is refused.
    let mut resolved = SHEET_METAL_HEADER_SHIFTS.into_iter().filter_map(|shift| {
        let mut view = frame;
        view.skip(OPERATION.checked_add(shift)?)?;
        operation(
            view,
            version == Some(CONTROL_WORD_VERSION),
            references.to_vec(),
        )
        .filter(|operation| parameter_kinds_match(&operation.parameter_owners, has_kind))
    });
    let operation = resolved.next()?;
    resolved.next().is_none().then_some(operation)
}

fn parameter_kinds_match(
    owners: &DesignHemParameterOwners,
    has_kind: &impl Fn(u32, &str) -> bool,
) -> bool {
    owners
        .slots()
        .into_iter()
        .zip(["HemAngle", "HemGap", "HemLength", "HemRadius", "HemSetback"])
        .all(|(owner, kind)| owner.is_none_or(|owner| has_kind(owner, kind)))
}

/// A nullable marked reference.
struct Slot(Option<u32>);

fn nullable(view: &mut View<'_>) -> Option<Slot> {
    if view.unread().first() == Some(&0) {
        view.skip(1)?;
        return Some(Slot(None));
    }
    let record = marked_record_reference(view.unread(), 0)?;
    view.skip(MARKED_REFERENCE_LEN)?;
    Some(Slot(Some(record)))
}

fn zeros(view: &mut View<'_>, count: usize) -> Option<()> {
    view.take(count)?
        .iter()
        .all(|byte| *byte == 0)
        .then_some(())
}

fn operation(
    mut view: View<'_>,
    control_word: bool,
    mut unclaimed: Vec<u32>,
) -> Option<DesignHemOperation> {
    // The scope's table lists its records in record-index order, so each role
    // comes from the slot that names it, and every table entry has one role.
    let mut claim = |index: u32| {
        let at = unclaimed.iter().position(|entry| *entry == index)?;
        unclaimed.remove(at);
        Some(index)
    };
    let bend_position = match view.u32_le()? {
        3 => SheetMetalHemBendPosition::Adjacent,
        4 => SheetMetalHemBendPosition::Tangent,
        _ => return None,
    };
    if view.u32_le()? != 1 {
        return None;
    }
    let edge_wrapper_record_index = claim(nullable(&mut view)?.0?)?;
    let settings_record_index = claim(nullable(&mut view)?.0?)?;
    if view.u32_le()? != 1 {
        return None;
    }
    zeros(
        &mut view,
        controls::COMPATIBILITY_FOUR - controls::LEGACY_REFERENCES,
    )?;
    if view.u32_le()? != 4 {
        return None;
    }
    let flipped = match view.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let mut owner = || {
        let slot = nullable(&mut view)?;
        if let Some(record) = slot.0 {
            claim(record)?;
        }
        Some(slot)
    };
    let parameter_owners = DesignHemParameterOwners {
        angle: owner()?.0,
        gap: owner()?.0,
        length: owner()?.0,
        radius: owner()?.0,
        setback: owner()?.0,
    };
    let form_word = view.u32_le()?;
    let form = match DesignHemForm::from_code(form_word) {
        form if form.admits(&parameter_owners) => form,
        // The owners give the form where the frame itself is assumed.
        _ if !control_word && DesignHemForm::Unstated.admits(&parameter_owners) => {
            DesignHemForm::Unknown(form_word)
        }
        _ => return None,
    };
    zeros(&mut view, tail::THICKNESS_COPY - tail::ZERO)?;
    let thickness_copy_offset = u64_from_index(view.position());
    let thickness_copy = PositiveReal::new(view.f64_le()?)?;
    if control_word && view.u32_le()? != v7_side::RADIUS_CONTROL_CODE_VALUE {
        return None;
    }
    zeros(&mut view, tail::RESULT_COUNT - tail::EXTENT_ZERO)?;
    let results = view.u32_le()?;
    let results = view.counted(u64::from(results), 5)?.get();
    for ordinal in 0..results {
        nullable(&mut view)?;
        if view.u32_le()? != u32::from(ordinal + 1 < results) {
            return None;
        }
    }
    if view.u32_le()? != 1 {
        return None;
    }
    let aggregate_group = claim(nullable(&mut view)?.0?)?;
    zeros(&mut view, groups::GROUP_COUNT)?;
    if view.u32_le()? != 1 {
        return None;
    }
    let edge_group = claim(nullable(&mut view)?.0?)?;
    // The scope's LP-UTF16 UUID and three zero bytes close the frame.
    if view.remaining() != CLOSING_UUID_LEN {
        return None;
    }
    claim(aggregate_group.checked_add(3)?)?;
    claim(edge_group.checked_add(3)?)?;
    if !unclaimed.is_empty() {
        return None;
    }
    Some(DesignHemOperation {
        bend_position,
        flipped,
        edge_wrapper_record_index,
        edge_group_record_index: edge_group.try_into().ok()?,
        aggregate_group_record_index: aggregate_group.try_into().ok()?,
        parameter_owners,
        settings_record_index,
        thickness_copy,
        thickness_copy_offset,
        frame_assumed: !control_word,
        form,
        gap_form: None,
    })
}

#[cfg(test)]
mod tests;
