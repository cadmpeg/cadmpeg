// SPDX-License-Identifier: Apache-2.0
//! The operation frame of a `Rip` scope.

use super::fold::{scope_prefix, SELECTION_GUID};
use super::point_data::{exact_point_data_construction, POINT_DATA_TYPE_GUID};
use super::shared_frames::zeros;
use super::sheet_metal_rule::{local, typed};
use crate::design::decode::meta::StreamTypes;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::geometric_relationship::OWNER_TYPE;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::sheet_metal::seam::{
    DesignRipCut, DesignRipOperation, DesignRipPoint,
};
use crate::records::identity::Located;
use cadmpeg_core::decode::View;

const RIP_GUID: &str = "DF92E94F-7F86-495F-814D-B3DD2D139C5E";
/// The least width of a local reference.
pub(super) const REFERENCE_LEN: usize = 11;
/// The code units of the UUID that closes an operation frame, and the zero
/// bytes after it.
const UUID_UNITS: u32 = 36;
const CLOSING_ZERO_BYTES: usize = 3;
/// What a rip removes: the wall under a face, or a cut between two points.
const FACE: u32 = 1;
const BETWEEN_POINTS: u32 = 3;

/// A nullable reference of an operation frame.
pub(super) struct Slot(pub(super) Option<Located<u32>>);

/// A reference to a record of type `guid` that the reference table of `scope`
/// names, or a null reference.
pub(super) fn slot(
    view: &mut View<'_>,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    guid: &str,
) -> Option<Slot> {
    if view.unread().first() == Some(&0) {
        view.skip(1)?;
        return Some(Slot(None));
    }
    let reference = local(view, types, Some(guid))?;
    let named = scope
        .reference_members()
        .values()
        .any(|member| *member == reference.value);
    named.then_some(Slot(Some(reference)))
}

pub(super) fn word(view: &mut View<'_>, expected: u32) -> Option<()> {
    (view.u32_le()? == expected).then_some(())
}

/// Whether `view` holds the UUID and the zero bytes that close an operation
/// frame before its reference count.
pub(super) fn closes(mut view: View<'_>) -> Option<bool> {
    word(&mut view, UUID_UNITS)?;
    view.skip(2 * usize::try_from(UUID_UNITS).ok()?)?;
    zeros(&mut view, CLOSING_ZERO_BYTES)?;
    Some(view.is_empty())
}

fn point(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    record: Located<u32>,
    offset_owner: Option<Located<u32>>,
) -> Option<DesignRipPoint> {
    let point = exact_point_data_construction(bytes, records, [&record.value], types)?;
    let [selection] = point.rule.inputs() else {
        return None;
    };
    Some(DesignRipPoint {
        selection: selection.record_index(),
        position: Located {
            value: point.position,
            offset: point.position_offset,
        },
        record,
        offset_owner,
    })
}

fn operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<DesignRipOperation> {
    let mut view = scope_prefix(bytes, scope, scope.reference_count_offset())?;
    let mut next = |guid| slot(&mut view, scope, types, guid);
    let face_group = next(SELECTION_GUID)?.0?;
    let [gap, first_offset, second_offset] = [
        next(OWNER_TYPE)?.0,
        next(OWNER_TYPE)?.0,
        next(OWNER_TYPE)?.0,
    ];
    let points = [next(POINT_DATA_TYPE_GUID)?.0, next(POINT_DATA_TYPE_GUID)?.0];
    let mode = view.u32_le()?;
    word(&mut view, 0)?;
    let results = view.u32_le()?;
    for _ in 0..view.counted(u64::from(results), REFERENCE_LEN)?.get() {
        local(&mut view, types, None)?;
    }
    word(&mut view, 0)?;
    word(&mut view, 1)?;
    let body_group = slot(&mut view, scope, types, SELECTION_GUID)?.0?;
    if !closes(view)? {
        return None;
    }
    let cut = match (mode, gap, points) {
        (FACE, None, [None, None]) if first_offset.is_none() && second_offset.is_none() => None,
        (BETWEEN_POINTS, Some(gap_owner), [Some(first), Some(second)]) => Some(DesignRipCut {
            gap_owner,
            points: [
                point(bytes, records, types, first, first_offset)?,
                point(bytes, records, types, second, second_offset)?,
            ],
        }),
        _ => return None,
    };
    Some(DesignRipOperation {
        face_group,
        body_group,
        cut,
    })
    .filter(|operation| operation.valid_for_scope(scope))
}

pub(super) fn bind(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    scopes: &mut [DesignParameterScope],
) {
    for scope in scopes.iter_mut().filter(|scope| {
        scope.kind() == DesignFeatureKind::Rip && typed(types, scope.record_index, RIP_GUID, 1)
    }) {
        let value = operation(bytes, records, scope, types);
        if let DesignScopePayloadMut::Rip(slot) = scope.payload_mut() {
            *slot = value;
        }
    }
}
