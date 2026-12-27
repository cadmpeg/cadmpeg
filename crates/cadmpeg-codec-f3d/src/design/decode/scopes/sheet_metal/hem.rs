// SPDX-License-Identifier: Apache-2.0
//! The operation frame of a sheet-metal hem.

use super::super::shared_frames::{marked_record_reference, zeros};
use super::{Unclaimed, SHEET_METAL_HEADER_SHIFTS};
use crate::layout::edge_flange_reference_groups_wide as groups;
use crate::layout::edge_flange_reference_side_v7 as v7_side;
use crate::layout::hem_common_controls as controls;
use crate::layout::hem_operation_tail as tail;
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::feature::sheet_metal::{
    DesignHemForm, DesignHemFrame, DesignHemOperation, DesignHemParameterOwners,
    SheetMetalHemBendPosition,
};
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_ir::scalar::PositiveReal;

pub(in crate::design::decode::scopes) const HEM_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";

const OPERATION: usize = 85;

/// The LP-UTF16 UUID and the three zero bytes between the operation and the
/// reference count.
const CLOSING_UUID_LEN: usize = 4 + 2 * 36 + 3;

const MARKED_REFERENCE_LEN: usize = 11;

const FIXED_FRAMES: [([bool; 5], usize); 3] = [
    ([false, true, true, false, false], 494),
    ([true, false, false, true, false], 494),
    ([false, true, true, true, false], 515),
];

const FIXED_RESULTS_LEN: usize = 4 + MARKED_REFERENCE_LEN + 4 + 4;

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
        .and_then(|frame| exact_hem_operation(frame, version, &references, &has_kind))
        .or_else(|| {
            let paired = usize::try_from(scope.paired_byte_offset()).ok()?;
            let frame = View::over_retained(bytes).child(start, paired)?;
            fixed_hem_operation(frame, &references, &has_kind)
        });
    if let DesignScopePayloadMut::Hem(slot) = scope.payload_mut() {
        *slot = construction;
    }
}

fn exact_hem_operation(
    frame: View<'_>,
    version: Option<u32>,
    references: &[u32],
    has_kind: &impl Fn(u32, &str) -> bool,
) -> Option<DesignHemOperation> {
    let control_word = version == Some(CONTROL_WORD_VERSION);
    resolve_shifted_hem(frame, has_kind, |_, view| {
        std::iter::once(operation(view, control_word, references.to_vec()))
    })
}

/// The one operation that a header shift gives and whose parameters have the
/// kinds of their slots. `read` gets the shift and the view at the operation.
fn resolve_shifted_hem<'a, I: IntoIterator<Item = Option<DesignHemOperation>>>(
    frame: View<'a>,
    has_kind: &impl Fn(u32, &str) -> bool,
    read: impl Fn(usize, View<'a>) -> I,
) -> Option<DesignHemOperation> {
    sole(
        SHEET_METAL_HEADER_SHIFTS
            .into_iter()
            .filter_map(|shift| {
                let mut view = frame;
                view.skip(OPERATION.checked_add(shift)?)?;
                Some(read(shift, view))
            })
            .flatten()
            .flatten()
            .filter(|operation| parameter_kinds_match(&operation.parameter_owners, has_kind)),
    )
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

impl Unclaimed {
    fn required(&mut self, view: &mut View<'_>) -> Option<u32> {
        self.claim(nullable(view)?.0?)
    }

    fn close(mut self, aggregate_group: u32, edge_group: u32) -> Option<()> {
        self.operand(aggregate_group)?;
        self.operand(edge_group)?;
        self.0.is_empty().then_some(())
    }
}

struct Controls {
    bend_position: SheetMetalHemBendPosition,
    edge_wrapper: u32,
    settings: u32,
    flipped: bool,
}

fn common_controls(view: &mut View<'_>, unclaimed: &mut Unclaimed) -> Option<Controls> {
    let bend_position = match view.u32_le()? {
        3 => SheetMetalHemBendPosition::Adjacent,
        4 => SheetMetalHemBendPosition::Tangent,
        _ => return None,
    };
    if view.u32_le()? != 1 {
        return None;
    }
    let edge_wrapper = unclaimed.required(view)?;
    let settings = unclaimed.required(view)?;
    if view.u32_le()? != 1 {
        return None;
    }
    zeros(
        view,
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
    Some(Controls {
        bend_position,
        edge_wrapper,
        settings,
        flipped,
    })
}

fn owners([angle, gap, length, radius, setback]: [Option<u32>; 5]) -> DesignHemParameterOwners {
    DesignHemParameterOwners {
        angle,
        gap,
        length,
        radius,
        setback,
    }
}

fn form(word: u32, owners: &DesignHemParameterOwners, assumed: bool) -> Option<DesignHemForm> {
    match DesignHemForm::from_code(word) {
        form if form.admits(owners) => Some(form),
        _ if assumed && DesignHemForm::Unstated.admits(owners) => {
            Some(DesignHemForm::Unknown(word))
        }
        _ => None,
    }
}

fn operation(
    mut view: View<'_>,
    control_word: bool,
    references: Vec<u32>,
) -> Option<DesignHemOperation> {
    let mut unclaimed = Unclaimed(references);
    let common = common_controls(&mut view, &mut unclaimed)?;
    let mut slots = [None; 5];
    for slot in &mut slots {
        *slot = nullable(&mut view)?.0;
        if let Some(record) = *slot {
            unclaimed.claim(record)?;
        }
    }
    let parameter_owners = owners(slots);
    let form = form(view.u32_le()?, &parameter_owners, !control_word)?;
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
    let aggregate_group = unclaimed.required(&mut view)?;
    zeros(&mut view, groups::GROUP_COUNT)?;
    if view.u32_le()? != 1 {
        return None;
    }
    let edge_group = unclaimed.required(&mut view)?;
    if view.remaining() != CLOSING_UUID_LEN {
        return None;
    }
    unclaimed.close(aggregate_group, edge_group)?;
    Some(DesignHemOperation {
        bend_position: common.bend_position,
        flipped: common.flipped,
        edge_wrapper_record_index: common.edge_wrapper,
        edge_group_record_index: edge_group.try_into().ok()?,
        aggregate_group_record_index: aggregate_group.try_into().ok()?,
        parameter_owners,
        settings_record_index: common.settings,
        thickness_copy,
        thickness_copy_offset,
        frame: if control_word {
            DesignHemFrame::VersionSeven
        } else {
            DesignHemFrame::Earlier
        },
        form,
        gap_form: None,
    })
}

fn fixed_hem_operation(
    frame: View<'_>,
    references: &[u32],
    has_kind: &impl Fn(u32, &str) -> bool,
) -> Option<DesignHemOperation> {
    let length = frame.remaining();
    resolve_shifted_hem(frame, has_kind, |shift, view| {
        FIXED_FRAMES
            .into_iter()
            .filter(move |(_, len)| len.checked_add(shift) == Some(length))
            .map(move |(present, _)| fixed_operation(view, present, references.to_vec()))
    })
}

fn fixed_operation(
    mut view: View<'_>,
    present: [bool; 5],
    references: Vec<u32>,
) -> Option<DesignHemOperation> {
    let mut unclaimed = Unclaimed(references);
    let common = common_controls(&mut view, &mut unclaimed)?;
    let mut slots = [None; 5];
    for (slot, present) in slots.iter_mut().zip(present) {
        if present {
            *slot = Some(unclaimed.required(&mut view)?);
        } else {
            view.skip(1)?;
        }
    }
    let parameter_owners = owners(slots);
    let form = form(view.u32_le()?, &parameter_owners, true)?;
    view.skip(tail::THICKNESS_COPY - tail::ZERO)?;
    let thickness_copy_offset = u64_from_index(view.position());
    let thickness_copy = PositiveReal::new(view.f64_le()?)?;
    view.skip(tail::RESULT_COUNT - tail::EXTENT_ZERO + FIXED_RESULTS_LEN)?;
    let aggregate_group = unclaimed.required(&mut view)?;
    view.skip(groups::GROUP_COUNT + 4)?;
    let edge_group = unclaimed.required(&mut view)?;
    unclaimed.close(aggregate_group, edge_group)?;
    Some(DesignHemOperation {
        bend_position: common.bend_position,
        flipped: common.flipped,
        edge_wrapper_record_index: common.edge_wrapper,
        edge_group_record_index: edge_group.try_into().ok()?,
        aggregate_group_record_index: aggregate_group.try_into().ok()?,
        parameter_owners,
        settings_record_index: common.settings,
        thickness_copy,
        thickness_copy_offset,
        frame: DesignHemFrame::Fixed,
        form,
        gap_form: None,
    })
}
