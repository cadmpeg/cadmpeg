// SPDX-License-Identifier: Apache-2.0
//! The direction of a one-sided extrusion to a target.

use cadmpeg_ir::math::{Point3, Vector3};

use super::{absent_start_group, Group, Measure, Measures, EPS_PARALLEL};
use crate::design::extrude_travel::LimitGroups;
use crate::design_v11::body::Source;
use crate::records::feature::extrude::{DesignExtrudePrologue, DesignExtrudeStart};

/// Smallest distance in millimetres between a start plane and a target plane
/// that has a direction.
const EPS_TRAVEL_MM: f64 = 1e-6;

/// Whether the travel from the start plane to `target` runs against the
/// profile normal. `None` where the two are not read as planes parallel to the
/// profile plane, or coincide.
pub(super) fn reversed_to(
    target: Option<&Group>,
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> Option<bool> {
    let (origin, normal) = source.read.profile_plane(source.scope)?;
    // The place along the profile normal of a plane moved along its own normal.
    let place = |(at, facing): (Point3, Vector3), offset: f64| {
        let along = facing.dot(normal);
        (1.0 - along.abs() <= EPS_PARALLEL)
            .then(|| at.vector_from(origin).dot(normal) + along.signum() * offset)
    };
    let start = match prologue.start() {
        DesignExtrudeStart::ProfilePlane => 0.0,
        DesignExtrudeStart::OffsetProfilePlane => measures.profile_offset.as_ref()?.value,
        DesignExtrudeStart::FromFace if absent_start_group(prologue, faces) => {
            measures.profile_offset.as_ref()?.value
        }
        DesignExtrudeStart::FromFace => {
            let [group] = faces.start[..] else {
                return None;
            };
            let offset = stored(measures.profile_offset.as_ref(), "ProfileOffset", source)?;
            place(limit_plane(group, source)?, offset)?
        }
    };
    let offset = stored(measures.offsets[0].as_ref(), "Side1Offset", source)?;
    let travel = place(limit_plane(target?, source)?, offset)? - start;
    (travel.abs() > EPS_TRAVEL_MM).then_some(travel < 0.0)
}

/// The number of `role`: 0 where the extrusion does not hold it, and `None`
/// where it holds one that does not read.
fn stored(measure: Option<&Measure>, role: &'static str, source: &Source<'_>) -> Option<f64> {
    measure
        .map(|measure| measure.value)
        .or_else(|| source.held(role).is_empty().then_some(0.0))
}

/// A point and the normal of the construction plane that `group` selects in the
/// component of the profile sketch, or a point and the outward normal of the
/// plane face that it selects.
fn limit_plane(group: &Group, source: &Source<'_>) -> Option<(Point3, Vector3)> {
    let [member] = group.members() else {
        return None;
    };
    let read = source.read;
    match read.plane(source.scope, member.value) {
        Some(plane) => read
            .named_work_plane(source.scope, member.value)
            .is_none_or(|named| read.shares_profile_component(source.scope, named))
            .then(|| (plane.origin.get(), Vector3::from(plane.normal))),
        None => read.plane_face(source.scope, group),
    }
}
