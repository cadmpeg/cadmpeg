// SPDX-License-Identifier: Apache-2.0
//! The places of the targets of an extrusion along its profile normal.

use cadmpeg_ir::math::{Point3, Vector3};

use super::{absent_start_group, Group, Measure, Measures, EPS_PARALLEL};
use crate::design::extrude_travel::LimitGroups;
use crate::design::profile_select::face_profile_sets::side_is_stated;
use crate::design_v11::body::Source;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::topology::extrude_selection::DesignOperandRole;

/// Smallest distance in millimetres between a start plane and a target plane
/// that has a direction.
const EPS_TRAVEL_MM: f64 = 1e-6;

/// The direction from the start plane to a target plane.
pub(super) struct Toward {
    /// Whether it runs against the profile normal.
    pub(super) reversed: bool,
    /// Whether the target plane without its offset does not lie that way.
    pub(super) by_offset: bool,
}

/// The direction from the start plane to `target`, the target of the first
/// side. `None` where the two are not read as planes parallel to the profile
/// plane, or coincide.
pub(super) fn toward(
    target: Option<&Group>,
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> Option<Toward> {
    let [bare, moved] = Heights::read(prologue, measures, faces, source)?.target(target, 0)?;
    (moved.abs() > EPS_TRAVEL_MM).then(|| Toward {
        reversed: moved < 0.0,
        by_offset: bare.abs() <= EPS_TRAVEL_MM || (bare < 0.0) != (moved < 0.0),
    })
}

/// Whether each target of a two-sided extrusion lies on its own side of the
/// start, with and without its offset: the first side runs in the direction
/// that `reversed` states, and the second side against it. An extrusion of
/// another form holds no such target.
pub(super) fn on_sides(
    reversed: bool,
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> bool {
    use DesignExtrudeExtent as Form;
    let targets = match prologue.extent() {
        Some(
            Form::TwoSidedToFaces
            | Form::TwoSidedToTargetsOptionZero
            | Form::TwoSidedToTargetsOptionTwo,
        ) => faces.two_ends().map(Some),
        Some(Form::TwoSidedTargetToDistanceOptionZero) => [Some(faces.end()), None],
        Some(
            Form::TwoSidedDistanceToFace
            | Form::TwoSidedDistanceToFaceControlOne
            | Form::TwoSidedThroughAllToFace,
        ) => [None, Some(faces.end())],
        _ => return true,
    };
    let Some(heights) = Heights::read(prologue, measures, faces, source) else {
        return false;
    };
    let ahead = if reversed { -1.0 } else { 1.0 };
    targets
        .into_iter()
        .zip([ahead, -ahead])
        .enumerate()
        .all(|(side, (target, sign))| {
            target.is_none_or(|group| {
                heights
                    .target(group, side)
                    .is_some_and(|places| places.iter().all(|place| place * sign > EPS_TRAVEL_MM))
            })
        })
}

/// The heights of the limits of an extrusion along its profile normal.
struct Heights<'a, 'b> {
    origin: Point3,
    normal: Vector3,
    /// The height of the start above the profile plane.
    start: f64,
    measures: &'a Measures,
    source: &'a Source<'b>,
}

impl<'a, 'b> Heights<'a, 'b> {
    fn read(
        prologue: DesignExtrudePrologue,
        measures: &'a Measures,
        faces: &LimitGroups<'_>,
        source: &'a Source<'b>,
    ) -> Option<Self> {
        let (origin, normal) = profile_plane(prologue, source)?;
        let mut heights = Self {
            origin,
            normal,
            start: 0.0,
            measures,
            source,
        };
        let offset = measures.profile_offset.as_ref();
        heights.start = match prologue.start() {
            DesignExtrudeStart::ProfilePlane => 0.0,
            DesignExtrudeStart::OffsetProfilePlane => offset?.value,
            DesignExtrudeStart::FromFace if absent_start_group(prologue, faces) => offset?.value,
            DesignExtrudeStart::FromFace => {
                let [group] = faces.start[..] else {
                    return None;
                };
                let [_, moved] =
                    heights.above_start(group, stored(offset, "ProfileOffset", source)?)?;
                moved
            }
        };
        Some(heights)
    }

    /// The heights above the start of the target of `side` without and with its
    /// offset.
    fn target(&self, group: Option<&Group>, side: usize) -> Option<[f64; 2]> {
        const ROLES: [&str; 2] = ["Side1Offset", "Side2Offset"];
        let offset = self.measures.offsets[side].as_ref();
        self.above_start(group?, stored(offset, ROLES[side], self.source)?)
    }

    /// The heights above the start of the plane that `group` selects and of
    /// that plane moved by `offset` along its own normal.
    fn above_start(&self, group: &Group, offset: f64) -> Option<[f64; 2]> {
        let (at, facing) = limit_plane(group, self.source)?;
        let along = facing.dot(self.normal);
        let bare = at.vector_from(self.origin).dot(self.normal) - self.start;
        (1.0 - along.abs() <= EPS_PARALLEL).then(|| [bare, bare + along.signum() * offset])
    }
}

/// A point and the profile normal of the profile plane: the plane of the
/// profile sketch, or of the one plane face that is the profile where the
/// prologue states that the profile normal is its outward normal.
fn profile_plane(
    prologue: DesignExtrudePrologue,
    source: &Source<'_>,
) -> Option<(Point3, Vector3)> {
    let (read, scope) = (source.read, source.scope);
    read.profile_plane(scope).or_else(|| {
        if !side_is_stated(Some(prologue), scope.byte_offset()) {
            return None;
        }
        read.plane_face(scope, read.group(scope, DesignOperandRole::PROFILE)?)
    })
}

/// The number of `role`: 0 where the extrusion does not hold it, and `None`
/// where it holds one that does not read.
fn stored(measure: Option<&Measure>, role: &'static str, source: &Source<'_>) -> Option<f64> {
    measure
        .map(|measure| measure.value)
        .or_else(|| source.held(role).is_empty().then_some(0.0))
}

/// A point and the normal of the construction plane that `group` selects in the
/// component of the profile, or a point and the outward normal of the
/// plane face that it selects in the bodies of that component.
fn limit_plane(group: &Group, source: &Source<'_>) -> Option<(Point3, Vector3)> {
    let [member] = group.members() else {
        return None;
    };
    let read = source.read;
    match read.plane(source.scope, member.value) {
        Some(plane) => {
            // An origin plane belongs to the component of the extrusion.
            let owner = read
                .named_work_plane(source.scope, member.value)
                .unwrap_or(source.scope);
            read.shares_profile_component(source.scope, owner)
                .then(|| (plane.origin.get(), Vector3::from(plane.normal)))
        }
        // The input state holds the bodies of the component of the extrusion.
        None if read.shares_profile_component(source.scope, source.scope) => {
            read.plane_face(source.scope, group)
        }
        None => None,
    }
}
