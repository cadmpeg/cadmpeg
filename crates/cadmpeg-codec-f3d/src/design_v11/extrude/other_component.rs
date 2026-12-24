// SPDX-License-Identifier: Apache-2.0
//! The target face of an Extrude side in another component (f3d.md §3.1).

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Members, Picked, Picks, SetSelection};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use super::super::body::Source;
use super::super::read::{LimitReach, Read};
use super::Group;
use crate::loss::F3dLossCode;

pub(super) const POSE_TRANSLATION_MM: f64 = 1.0e-4;
pub(super) const POSE_ROTATION: f64 = 1.0e-9;

/// State in `target`, the pick of the member of `group`, the component of the
/// face and the face in the frame of that component. Where the present
/// placement of the component is not the stored one, the stored one is a
/// native option of `side`. The stored one is relative to the stored component
/// of the Extrude, so it is no option of an Extrude of another component.
pub(super) fn state(
    group: &Group,
    side: usize,
    target: &mut SetSelection,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) {
    let Some(limit) = Read::limit_face(source.scope, group) else {
        return;
    };
    let Some(LimitReach {
        context,
        placement,
        own_confirmed,
    }) = source.read.limit_reach(limit, source.component)
    else {
        return;
    };
    let Picks::Named(members) = &target.picks else {
        return;
    };
    let [pick] = members.as_slice() else {
        return;
    };
    let Ok(members) = Members::new(vec![Picked {
        context,
        witness: Some(limit.face.witness.clone()),
        ..pick.clone()
    }]) else {
        return;
    };
    target.picks = Picks::Named(members);
    if limit.by_own_name {
        source.assume(
            F3dLossCode::FeatureFaceRecipeOwnNameAssumed,
            format_args!(
                "a side of the extent ends at face {} of state {} of BREP stream {} by the names of the first prefix operand of its recipe; the face lies in another component, and no stored cap confirms it alone",
                limit.face.slot, limit.state_id, limit.brep_source
            ),
        );
    }
    let Some(picked) = limit.target.placement_in(&limit.own) else {
        return;
    };
    let stands = placement
        .is_some_and(|placement| placement.agrees_with(picked, POSE_TRANSLATION_MM, POSE_ROTATION));
    if stands && own_confirmed {
        return;
    }
    let key = [
        cadmpeg_ir::codec_name!("f3d:Side1TargetPlacement"),
        cadmpeg_ir::codec_name!("f3d:Side2TargetPlacement"),
    ][side]
        .clone();
    let stated = own_confirmed && picked.is_proper_rigid();
    let frame = stated.then(|| frame(picked)).flatten();
    if let Some(frame) = frame {
        native_options.insert(key, NativeOption::Frame(frame));
    }
    source
        .unread
        .push("the stored placement of the component of a target of the extent");
}

/// Whether the face of another component that `group` selects has its place by
/// its name alone: no stored cap confirms the face at the stored placements.
pub(super) fn is_placed_by_name(group: &Group, source: &Source<'_>) -> bool {
    Read::limit_face(source.scope, group).is_some_and(|limit| limit.by_own_name)
}

/// The frame that `placement` moves the model frame to.
pub(super) fn frame(placement: Transform) -> Option<FrameValue> {
    let axis = |x, y, z| UnitVector3::new(placement.apply_vector(Vector3::new(x, y, z))?.get());
    Some(FrameValue {
        origin: placement.apply_point(Point3::new(0.0, 0.0, 0.0))?,
        x_axis: axis(1.0, 0.0, 0.0)?,
        y_axis: axis(0.0, 1.0, 0.0)?,
        z_axis: axis(0.0, 0.0, 1.0)?,
    })
}
