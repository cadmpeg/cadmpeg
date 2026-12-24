// SPDX-License-Identifier: Apache-2.0
//! The operation frame of a `Corner Closure` scope.

use super::fold::{scope_prefix, SELECTION_GUID};
use super::rip::{closes, slot, word, REFERENCE_LEN};
use super::shared_frames::zeros;
use super::sheet_metal_rule::{local, typed};
use crate::design::decode::meta::StreamTypes;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::geometric_relationship::OWNER_TYPE;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::feature::sheet_metal::seam::{
    DesignCornerClosureOperation, DesignCornerRelief,
};
use crate::records::sheet_metal_settings::{CORNER_GUID, SETTINGS_GUID};
use cadmpeg_core::decode::View;

const CORNER_CLOSURE_GUID: &str = "25C0150F-1326-46F3-8F4F-BAA52D09251E";
/// The width of a result reference with the u32 after it.
const RESULT_LEN: usize = REFERENCE_LEN + 4;
const INDEXED_HEADER: usize = 11;
const RELIEF_ZEROS: usize = 10;

fn flag(view: &mut View<'_>) -> Option<bool> {
    match view.u8()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// The corner relief that the one record of its type in the reference table of
/// `scope` holds.
fn relief(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    record: u32,
) -> Option<DesignCornerRelief> {
    if !typed(types, record, CORNER_GUID, 1) {
        return None;
    }
    let (start, end) = records.frames(record).next()?;
    let mut view = View::over_retained(bytes).child(start, end)?;
    view.skip(INDEXED_HEADER)?;
    zeros(&mut view, RELIEF_ZEROS)?;
    Some(DesignCornerRelief {
        record_index: record,
        size_owner: slot(&mut view, scope, types, OWNER_TYPE)?.0,
        control: view.u32_le()?,
        shape: view.u32_le()?,
    })
}

fn operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<DesignCornerClosureOperation> {
    let mut view = scope_prefix(bytes, scope, scope.reference_count_offset())?;
    let [alignment, bend_transition, closure_type] =
        [view.u32_le()?, view.u32_le()?, view.u32_le()?];
    let settings = slot(&mut view, scope, types, SETTINGS_GUID)?.0?;
    let controls = [flag(&mut view)?, flag(&mut view)?];
    let gap_owner = slot(&mut view, scope, types, OWNER_TYPE)?.0;
    if view.u8()? != 0 {
        return None;
    }
    let results = view.u32_le()?;
    for _ in 0..view.counted(u64::from(results), RESULT_LEN)?.get() {
        local(&mut view, types, None)?;
        view.u32_le()?;
    }
    word(&mut view, 2)?;
    let dominant_group = slot(&mut view, scope, types, SELECTION_GUID)?.0?;
    let submissive_group = slot(&mut view, scope, types, SELECTION_GUID)?.0?;
    if !closes(view)? {
        return None;
    }
    let mut reliefs = scope.reference_members().values().filter(|record| {
        types
            .get(&u64::from(**record))
            .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(CORNER_GUID))
    });
    let relief = match (reliefs.next(), reliefs.next()) {
        (None, _) => None,
        (Some(record), None) => Some(relief(bytes, records, scope, types, *record)?),
        (Some(_), Some(_)) => return None,
    };
    Some(DesignCornerClosureOperation {
        alignment,
        bend_transition,
        closure_type,
        settings,
        controls,
        gap_owner,
        dominant_group,
        submissive_group,
        relief,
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
        scope.kind() == DesignFeatureKind::CornerClosure
            && typed(types, scope.record_index, CORNER_CLOSURE_GUID, 1)
    }) {
        let value = operation(bytes, records, scope, types);
        if let DesignScopePayloadMut::CornerClosure(slot) = scope.payload_mut() {
            *slot = value;
        }
    }
}
