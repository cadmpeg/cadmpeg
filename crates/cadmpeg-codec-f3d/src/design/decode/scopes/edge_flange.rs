#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::as_built_joint_code::flag;
use super::shared_frames::zeros;
use crate::design::decode::meta::StreamTypes;
use crate::layout::edge_flange_full_edge_wrapper as full_layout;
use crate::layout::edge_flange_reference_groups_short as short_groups;
use crate::layout::edge_flange_reference_groups_wide as wide_groups;
use crate::layout::edge_flange_reference_prologue as prologue;
use crate::layout::edge_flange_reference_side_short as short_side;
use crate::layout::edge_flange_reference_side_v3 as v3_side;
use crate::layout::edge_flange_reference_side_v7 as v7_side;
use crate::layout::edge_flange_reference_side_wide as wide_side;
use crate::layout::edge_flange_symmetric_wrapper as symmetric_layout;
use crate::layout::edge_flange_two_offset_wrapper as wrapper_layout;
use crate::layout::edge_flange_two_side_wrapper as two_side_layout;
use crate::layout::edge_flange_v7_prefix as v7_prefix;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::skip_empty_prologue;
use cadmpeg_f3d_native::bytes::{take_reference, Reference};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::sheet_metal::edge::{
    DesignEdgeFlangeScope, DesignReferenceEdgeFlange, DesignReferenceFlangeEdge,
    DesignReferenceFlangeResult,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::scalar::PositiveReal;

const OPERATION_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";
const EDGE_WRAPPER_GUID: &str = "4A557CE2-375C-4F69-AA76-2403109F1491";

fn word(view: &mut View<'_>) -> Option<Located<u32>> {
    Located::read(view, View::u32_le)
}

enum LocalReference {
    Null,
    Target(Located<u32>),
}

impl LocalReference {
    fn into_target(self) -> Option<Located<u32>> {
        match self {
            Self::Null => None,
            Self::Target(target) => Some(target),
        }
    }
}

fn local(view: &mut View<'_>, types: &StreamTypes<'_>) -> Option<LocalReference> {
    let Located { value, offset } = Located::read(view, |view| {
        let mut end = 0;
        let target = match take_reference(view.unread(), &mut end)? {
            Reference::Null => None,
            Reference::Local {
                target,
                inline_type_guid,
            } => {
                if !types.admits_inline(target, inline_type_guid) {
                    return None;
                }
                Some(u32::try_from(target).ok()?)
            }
            _ => return None,
        };
        view.skip(end)?;
        Some(target)
    })?;
    Some(value.map_or(LocalReference::Null, |value| {
        LocalReference::Target(Located { value, offset })
    }))
}

fn member(scope: &DesignParameterScope, reference: Option<&Located<u32>>) -> Option<()> {
    reference
        .is_none_or(|reference| scope.names_record(reference.value))
        .then_some(())
}

/// The form of the block that starts at the reference-side discriminator.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    VersionThree,
    Short,
    Wide,
    VersionSeven,
}

struct Candidate<'a> {
    operation: DesignReferenceEdgeFlange,
    wrappers: View<'a>,
    groups: View<'a>,
    results: View<'a>,
    edge_count: usize,
    result_count: usize,
}

fn candidate<'a>(
    mut view: View<'a>,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    side: Side,
    wide_group: bool,
) -> Option<Candidate<'a>> {
    let start = view.position();
    let bend_position = word(&mut view)?;
    let edge_count = word(&mut view)?;
    let count = view.counted(u64::from(edge_count.value), 1)?.get();
    if count == 0 || view.position().checked_sub(start)? != prologue::LEN {
        return None;
    }
    let wrappers = view;
    for _ in 0..count {
        member(scope, local(&mut view, types)?.into_target().as_ref())?;
    }
    let settings = local(&mut view, types)?.into_target();
    member(scope, settings.as_ref())?;
    let height_datum = word(&mut view)?;
    let angle_owner = local(&mut view, types)?.into_target();
    let height_owner = local(&mut view, types)?.into_target();
    member(scope, angle_owner.as_ref())?;
    member(scope, height_owner.as_ref())?;
    let version_seven = side == Side::VersionSeven;
    let (side_padding, radius_padding) = match side {
        Side::VersionThree => (v3_side::RADIUS_CONTROL - v3_side::SIDE_ZERO, 0),
        Side::Short => (
            short_side::RADIUS_CONTROL - short_side::SIDE_ZERO,
            short_side::LEN - short_side::RADIUS_ZERO,
        ),
        Side::Wide | Side::VersionSeven => (
            wide_side::RADIUS_CONTROL - wide_side::SIDE_ZERO,
            wide_side::LEN - wide_side::RADIUS_ZERO,
        ),
    };
    if view.u32_le()? != short_side::REFERENCE_SIDE_VALUE {
        return None;
    }
    let flipped = if version_seven {
        let flipped = Located::read(&mut view, flag)?;
        zeros(&mut view, v7_side::RADIUS_CONTROL - v7_side::SIDE_ZERO)?;
        Some(flipped)
    } else {
        zeros(&mut view, side_padding)?;
        None
    };
    let radius_control = Located::read(&mut view, |view| PositiveReal::new(view.f64_le()?))?;
    let (height_offset_owner, height_target_group) = if version_seven {
        if view.u32_le()? != v7_side::RADIUS_CONTROL_CODE_VALUE {
            return None;
        }
        zeros(&mut view, v7_side::LEN - v7_side::RADIUS_ZERO)?;
        let offset_owner = local(&mut view, types)?.into_target();
        let target_group = local(&mut view, types)?.into_target();
        if offset_owner.is_some() != target_group.is_some() {
            return None;
        }
        member(scope, offset_owner.as_ref())?;
        member(scope, target_group.as_ref())?;
        (offset_owner, target_group)
    } else {
        zeros(&mut view, radius_padding)?;
        (None, None)
    };
    let result_count = word(&mut view)?;
    let results_count = view.counted(u64::from(result_count.value), 5)?.get();
    let results = view;
    for ordinal in 0..results_count {
        local(&mut view, types)?;
        if view.u32_le()? != u32::from(ordinal.checked_add(1)? < results_count) {
            return None;
        }
    }
    if view.u32_le()? != 1 {
        return None;
    }
    let aggregate_group = local(&mut view, types)?.into_target();
    member(scope, aggregate_group.as_ref())?;
    zeros(
        &mut view,
        if wide_group {
            wide_groups::GROUP_COUNT
        } else {
            short_groups::GROUP_COUNT
        },
    )?;
    if view.u32_le()? != edge_count.value {
        return None;
    }
    let groups = view;
    for _ in 0..count {
        member(scope, local(&mut view, types)?.into_target().as_ref())?;
    }
    Some(Candidate {
        operation: DesignReferenceEdgeFlange {
            bend_position: Some(bend_position),
            edge_count: Some(edge_count),
            settings,
            height_datum: Some(height_datum),
            angle_owner,
            height_owner,
            flipped,
            radius_control: Some(radius_control),
            height_offset_owner,
            height_target_group,
            result_count: Some(result_count),
            aggregate_group,
            ..Default::default()
        },
        wrappers,
        groups,
        results,
        edge_count: count,
        result_count: results_count,
    })
}

fn edge_wrapper(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    scope: &DesignParameterScope,
    edge: &DesignReferenceFlangeEdge,
) -> Option<DesignReferenceFlangeEdge> {
    let index = edge.wrapper.as_ref()?.value;
    let (guid, version) = types.get(u64::from(index))?;
    if !guid.eq_ignore_ascii_case(EDGE_WRAPPER_GUID) || version != 1 {
        return None;
    }
    let mut found = None;
    for (start, end) in records.frames(index) {
        let read = || -> Option<_> {
            let mut view = View::over_retained(bytes).child(start, end)?;
            view.skip(symmetric_layout::ZERO_PREFIX)?;
            zeros(
                &mut view,
                symmetric_layout::SYMMETRIC_OWNER - symmetric_layout::ZERO_PREFIX,
            )?;
            let symmetric_owner = local(&mut view, types)?.into_target();
            let first_side_owner = local(&mut view, types)?.into_target();
            let second_side_owner = local(&mut view, types)?.into_target();
            let count = word(&mut view)?;
            let sides = [
                symmetric_owner.is_some(),
                first_side_owner.is_some(),
                second_side_owner.is_some(),
            ];
            let bounded = match (count.value, view.u32_le()?, sides) {
                (
                    wrapper_layout::MEMBER_COUNT_VALUE,
                    wrapper_layout::CONTROL_VALUE,
                    [false, false, false],
                ) => true,
                (
                    full_layout::MEMBER_COUNT_VALUE,
                    full_layout::CONTROL_VALUE,
                    [false, false, false],
                )
                | (
                    symmetric_layout::MEMBER_COUNT_VALUE,
                    symmetric_layout::CONTROL_VALUE,
                    [true, false, false],
                )
                | (
                    two_side_layout::MEMBER_COUNT_VALUE,
                    two_side_layout::CONTROL_VALUE,
                    [false, true, true],
                ) => false,
                _ => return None,
            };
            let group = local(&mut view, types)?.into_target();
            if group.as_ref().map(|value| value.value)
                != edge.group.as_ref().map(|value| value.value)
            {
                return None;
            }
            let first_boundary = local(&mut view, types)?.into_target();
            let second_boundary = local(&mut view, types)?.into_target();
            let first_offset_owner = local(&mut view, types)?.into_target();
            let second_offset_owner = local(&mut view, types)?.into_target();
            let bounds = [
                &first_boundary,
                &second_boundary,
                &first_offset_owner,
                &second_offset_owner,
            ];
            if !bounded && bounds.into_iter().any(Option::is_some) {
                return None;
            }
            let first_owner = first_offset_owner.or(symmetric_owner).or(first_side_owner);
            let second_owner = second_offset_owner.or(second_side_owner);
            let padding = match view.u8()? {
                0 => 1,
                1 => 2,
                _ => return None,
            };
            zeros(&mut view, padding)?;
            local(&mut view, types)?.into_target()?;
            if view.u8()? != wrapper_layout::CLOSING_ZERO_VALUE
                || local(&mut view, types)?.into_target()?.value != scope.record_index
                || !view.is_empty()
            {
                return None;
            }
            for reference in [
                &first_boundary,
                &second_boundary,
                &first_owner,
                &second_owner,
            ] {
                member(scope, reference.as_ref())?;
            }
            Some(DesignReferenceFlangeEdge {
                first_boundary,
                second_boundary,
                first_owner,
                second_owner,
                wrapper_member_count: Some(count),
                ..edge.clone()
            })
        };
        if let Some(value) = read() {
            if found.replace(value).is_some() {
                return None;
            }
        }
    }
    found
}

/// Whether a version-7 scope miters the corners between its walls. `frame`
/// starts at the indexed header of the scope.
fn mitered(mut frame: View<'_>) -> Option<Located<bool>> {
    frame.skip(v7_prefix::ZERO_RUN)?;
    skip_empty_prologue(&mut frame)?;
    Located::read(&mut frame, flag)
}

pub(super) fn bind(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    scopes: &mut [DesignParameterScope],
) -> Result<(), CodecError> {
    for scope in scopes {
        if scope.kind() != DesignFeatureKind::EdgeFlange || scope.edge_flange_operation().is_some()
        {
            continue;
        }
        let Some((guid, version)) = types.get(u64::from(scope.record_index)) else {
            continue;
        };
        if !guid.eq_ignore_ascii_case(OPERATION_GUID) || !matches!(version, 3 | 4 | 6 | 7) {
            continue;
        }
        let Some((start, end)) = usize::try_from(scope.byte_offset())
            .ok()
            .zip(usize::try_from(scope.reference_count_offset()).ok())
        else {
            continue;
        };
        let Some(frame) = View::over_retained(bytes).child(start, end) else {
            continue;
        };
        let forms: &[(Side, bool)] = match version {
            3 => &[(Side::VersionThree, false)],
            7 => &[(Side::VersionSeven, false), (Side::VersionSeven, true)],
            _ => &[
                (Side::Short, false),
                (Side::Short, true),
                (Side::Wide, false),
                (Side::Wide, true),
            ],
        };
        let mut found = None;
        let mut ambiguous = false;
        for at in start..end {
            let mut view = frame;
            if view.seek(at).is_none() {
                continue;
            }
            for (side, wide_group) in forms {
                if let Some(candidate) = candidate(view, scope, types, *side, *wide_group) {
                    if found.replace(candidate).is_some() {
                        ambiguous = true;
                    }
                }
            }
        }
        let Some(mut found) = found.filter(|_| !ambiguous) else {
            continue;
        };
        let mut edges = ctx.alloc_filled(
            found.edge_count,
            DesignReferenceFlangeEdge::default(),
            "reading EdgeFlange edge slots",
        )?;
        for edge in &mut edges {
            edge.wrapper = local(&mut found.wrappers, types).and_then(LocalReference::into_target);
            edge.group = local(&mut found.groups, types).and_then(LocalReference::into_target);
            if let Some(width) = edge_wrapper(bytes, records, types, scope, edge) {
                *edge = width;
            }
        }
        let mut results = ctx.alloc_filled(
            found.result_count,
            DesignReferenceFlangeResult::default(),
            "reading EdgeFlange result slots",
        )?;
        for result in &mut results {
            result.record = local(&mut found.results, types).and_then(LocalReference::into_target);
            result.trailer = word(&mut found.results);
        }
        if version == 7 {
            found.operation.mitered = mitered(frame);
        }
        found.operation.edges = edges;
        found.operation.results = results;
        if let DesignScopePayloadMut::EdgeFlange(slot) = scope.payload_mut() {
            *slot = DesignEdgeFlangeScope::ReferenceFramed(found.operation);
        }
    }
    Ok(())
}
