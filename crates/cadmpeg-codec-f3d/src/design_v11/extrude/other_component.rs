// SPDX-License-Identifier: Apache-2.0
//! The faces of other components that limit an Extrude (f3d.md §3.1).

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Members, Picked, Picks, SetSelection};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use super::super::body::Source;
use super::super::read::{record, LimitReach, Read};
use super::Group;
use crate::design::extrude_travel::LimitGroups;
use crate::loss::F3dLossCode;

pub(super) const POSE_TRANSLATION_MM: f64 = 1.0e-4;
pub(super) const POSE_ROTATION: f64 = 1.0e-9;

/// The limit of an Extrude that a face of another occurrence states.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum FaceLimit {
    Start,
    /// The end of the first or of the second side.
    Side(usize),
}

impl FaceLimit {
    fn placement_option(self) -> CodecName {
        match self {
            Self::Start => cadmpeg_ir::codec_name!("f3d:StartFacePlacement"),
            Self::Side(0) => cadmpeg_ir::codec_name!("f3d:Side1TargetPlacement"),
            Self::Side(_) => cadmpeg_ir::codec_name!("f3d:Side2TargetPlacement"),
        }
    }
}

/// State in `target`, the pick of the member of `group`, the component of the
/// face and the face in the frame of that component. Where the present
/// placement of the component is not the stored one, the stored one is a
/// native option of `limited`. The stored one is relative to the stored
/// component of the Extrude, so it is no option of an Extrude of another component.
pub(super) fn state(
    group: &Group,
    limited: FaceLimit,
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
    if limited == FaceLimit::Start {
        // The start group can hold a face of the component of the Extrude.
        *target = record(limit.record_index);
    }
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
                "{} at face {} of state {} of BREP stream {} by the persistent names of its recipe; the face lies in another occurrence, and no stored cap confirms it alone",
                match limited {
                    FaceLimit::Start => "the extent starts",
                    FaceLimit::Side(_) => "a side of the extent ends",
                },
                limit.face.slot,
                limit.state_id,
                limit.brep_source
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
    let stated = own_confirmed && picked.is_proper_rigid();
    let frame = stated.then(|| frame(picked)).flatten();
    if let Some(frame) = frame {
        native_options.insert(limited.placement_option(), NativeOption::Frame(frame));
    }
    source.unread.push(match limited {
        FaceLimit::Start => "the stored placement of the component of the start face",
        FaceLimit::Side(_) => "the stored placement of the component of a target of the extent",
    });
}

/// Whether the face of another occurrence that `group` selects has its place by
/// its name alone: no stored cap confirms the face at the stored placements.
pub(super) fn is_placed_by_name(group: &Group, source: &Source<'_>) -> bool {
    Read::limit_face(source.scope, group).is_some_and(|limit| limit.by_own_name)
}

/// Whether the start of an Extrude with the limits `faces` has its place by the
/// name of a face of another occurrence alone.
pub(super) fn starts_by_name(faces: &LimitGroups<'_>, source: &Source<'_>) -> bool {
    faces
        .start
        .iter()
        .any(|group| is_placed_by_name(group, source))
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
