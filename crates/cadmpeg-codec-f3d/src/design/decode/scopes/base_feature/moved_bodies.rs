// SPDX-License-Identifier: Apache-2.0
//! The bodies that a paste object takes out of their component.

use cadmpeg_core::decode::{u64_from_index, View};

use super::{TimelineBodyOwner, GUID_CODE_UNITS, NULL_GUID};
use crate::bytes::{lp_utf16_bounded, take_reference};
use crate::design::decode::scopes::shared_frames::rigid_transform_at;
use crate::records::feature::base_feature::DesignMovedBody;
use crate::records::identity::Located;

/// The zero bytes between the reference to the owned scope and the count of
/// the moved bodies.
const LEADING_ZEROS: usize = 12;
/// The zero bytes between the counted record references and the removal key.
const KEY_ZEROS: usize = 24;
/// The first byte of a component locator.
const LOCATOR_MARKER: u8 = 3;
const MATRIX_LEN: usize = 16 * size_of::<f64>();

/// The moved bodies of the paste object whose bytes after the owned-scope
/// reference are `at..frame_end`. `None` when the bytes do not follow the
/// grammar up to a removal key.
pub(super) fn read(
    bytes: &[u8],
    owner: TimelineBodyOwner,
    (at, frame_end): (usize, usize),
) -> Option<Vec<DesignMovedBody>> {
    let bytes = bytes.get(..frame_end)?;
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    zeros(&mut view, LEADING_ZEROS)?;
    if count(&mut view)? != owner.body_count {
        return None;
    }
    let mut moved = Vec::new();
    for _ in 0..owner.body_count {
        moved.push(moved_body(bytes, &mut view)?);
    }
    // One removal scope for each moved body, then a counted record run.
    if count(&mut view)? != owner.body_count {
        return None;
    }
    for _ in 0..owner.body_count {
        local_reference(bytes, &mut view)?;
    }
    for _ in 0..count(&mut view)? {
        local_reference(bytes, &mut view)?;
    }
    zeros(&mut view, KEY_ZEROS)?;
    let (key, _) = lp_utf16_bounded(bytes, view.position(), GUID_CODE_UNITS..=GUID_CODE_UNITS)?;
    (key != NULL_GUID).then_some(moved)
}

/// Four zero bytes, the locator of the target component, the source body, four
/// zero bytes, the locator of the source component, and the transform.
fn moved_body(bytes: &[u8], view: &mut View<'_>) -> Option<DesignMovedBody> {
    zeros(view, 4)?;
    locator(bytes, view)?;
    let offset = u64_from_index(view.position() + 1);
    let source = Located {
        value: local_reference(bytes, view)?,
        offset,
    };
    zeros(view, 4)?;
    locator(bytes, view)?;
    let transform = match view.u8()? {
        1 => None,
        0 => {
            let at = view.position();
            view.skip(MATRIX_LEN)?;
            Some(Located {
                value: rigid_transform_at(bytes, at)?,
                offset: u64_from_index(at),
            })
        }
        _ => return None,
    };
    Some(DesignMovedBody { source, transform })
}

/// The marker, a counted run of u32 occurrence numbers, the cross-segment
/// reference, and the reference to a component definition.
fn locator(bytes: &[u8], view: &mut View<'_>) -> Option<()> {
    if view.u8()? != LOCATOR_MARKER {
        return None;
    }
    let path = count(view)?;
    view.skip(path.checked_mul(size_of::<u32>())?)?;
    let mut cursor = view.position();
    take_reference(bytes, &mut cursor)?;
    view.seek(cursor)?;
    local_reference(bytes, view)?;
    Some(())
}

fn local_reference(bytes: &[u8], view: &mut View<'_>) -> Option<u64> {
    let mut cursor = view.position();
    let (target, _) = take_reference(bytes, &mut cursor)?.into_local()?;
    view.seek(cursor)?;
    Some(target)
}

fn count(view: &mut View<'_>) -> Option<usize> {
    usize::try_from(view.u32_le()?).ok()
}

fn zeros(view: &mut View<'_>, len: usize) -> Option<()> {
    view.take(len)?.iter().all(|byte| *byte == 0).then_some(())
}

#[cfg(test)]
mod tests;
