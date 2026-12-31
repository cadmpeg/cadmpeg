// SPDX-License-Identifier: Apache-2.0
//! The bodies that a paste object takes out of their component.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, View};

use super::paste_groups::{MoveGroups, Placement};
use super::{TimelineBodyOwner, GUID_CODE_UNITS, NULL_GUID};
use crate::design::decode::scopes::shared_frames::{rigid_transform_at, zeros};
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference};
use cadmpeg_f3d_native::records::feature::base_feature::DesignMovedBody;
use cadmpeg_f3d_native::records::identity::Located;

const LEADING_ZEROS: usize = 12;
const KEY_ZEROS: usize = 24;
const LOCATOR_MARKER: u8 = 3;
pub(super) const MATRIX_LEN: usize = 16 * size_of::<f64>();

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

fn moved_body(bytes: &[u8], view: &mut View<'_>) -> Option<DesignMovedBody> {
    zeros(view, 4)?;
    locator(bytes, view)?;
    let offset = u64_from_index(view.position().checked_add(1)?);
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
    Some(DesignMovedBody::placed(source, transform))
}

/// The bodies that a paste object without entries moves, and how many joint
/// origins and joints it lists beside them.
pub(super) struct GroupMoves {
    pub(super) bodies: Vec<DesignMovedBody>,
    pub(super) joint_origins: usize,
    pub(super) joints: usize,
}

/// The moved bodies of a paste object that stores no entry for them. The body
/// group at the place of each body names its source, and the removal scope at
/// the same place removes that source.
pub(super) fn read_groups(
    bytes: &[u8],
    owner: TimelineBodyOwner,
    (at, frame_end): (usize, usize),
    groups: &MoveGroups,
) -> Option<GroupMoves> {
    let bytes = bytes.get(..frame_end)?;
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    zeros(&mut view, LEADING_ZEROS)?;
    if count(&mut view)? != owner.body_count {
        return None;
    }
    let mut named = View::over_retained(bytes);
    named.seek(owner.groups_at)?;
    let mut bodies = Vec::new();
    for _ in 0..owner.body_count {
        let group = groups.group(local_reference(bytes, &mut named)?)?;
        let removed = groups.removed(local_reference(bytes, &mut view)?)?;
        if removed != group.source.value {
            return None;
        }
        bodies.push(match &group.placement {
            Placement::Kept => DesignMovedBody::placed(group.source, None),
            Placement::Between { object, placements } if *object == u64::from(owner.record) => {
                if placements.target.value.agrees_with(placements.source.value) {
                    DesignMovedBody::placed(group.source, None)
                } else {
                    DesignMovedBody::between(group.source, **placements)
                }
            }
            Placement::Between { .. } | Placement::Unread => {
                DesignMovedBody::unplaced(group.source)
            }
        });
    }
    let joint_origins = count(&mut view)?;
    for _ in 0..joint_origins {
        moved_joint_origin(bytes, &mut view)?;
    }
    let joints = count(&mut view)?;
    for _ in 0..joints {
        local_reference(bytes, &mut view)?;
    }
    zeros(&mut view, 4)?;
    let (key, _) = lp_utf16_bounded(bytes, view.position(), GUID_CODE_UNITS..=GUID_CODE_UNITS)?;
    (key != NULL_GUID).then_some(GroupMoves {
        bodies,
        joint_origins,
        joints,
    })
}

/// A joint origin that moves with the bodies: its record, the occurrence path
/// and the component of the target and of the source, and the map.
fn moved_joint_origin(bytes: &[u8], view: &mut View<'_>) -> Option<()> {
    local_reference(bytes, view)?;
    for _ in 0..2 {
        for _ in 0..count(view)? {
            local_reference(bytes, view)?;
        }
        local_reference(bytes, view)?;
    }
    match view.u8()? {
        1 => Some(()),
        0 => view.skip(MATRIX_LEN),
        _ => None,
    }
}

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

pub(super) fn local_reference(bytes: &[u8], view: &mut View<'_>) -> Option<u64> {
    let mut cursor = view.position();
    let (target, _) = take_reference(bytes, &mut cursor)?.into_local()?;
    view.seek(cursor)?;
    Some(target)
}

fn count(view: &mut View<'_>) -> Option<usize> {
    usize::try_from(view.u32_le()?).ok()
}
