// SPDX-License-Identifier: Apache-2.0
//! The places of the targets of an extrusion along its profile normal.

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{absent_start_group, other_component, Group, Measure, Measures, EPS_PARALLEL};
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
/// side. `None` where the start is not read as a plane parallel to the profile
/// plane, or the target as a plane that the whole profile meets on one side of
/// the start.
pub(super) fn toward(
    target: Option<&Group>,
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> Option<Toward> {
    let heights = Heights::read(prologue, measures, faces, source)?;
    let [bare, moved] = match heights.target(target, 0) {
        Some(places) => places.map(|height| (height.abs() > EPS_TRAVEL_MM).then_some(height < 0.0)),
        None => heights.inclined_target(target, 0)?,
    };
    moved.map(|reversed| Toward {
        reversed,
        by_offset: bare != Some(reversed),
    })
}

/// How the span between two target planes lies along the profile normal.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Order {
    /// Whether the span runs against the profile normal.
    pub(super) reversed: bool,
    /// The side whose target ends the span: the first, or the one that is
    /// farther from the start where both lie on one side of it.
    pub(super) last: usize,
    /// Whether both targets lie on one side of the start.
    pub(super) same: bool,
}

impl Order {
    /// The order of the targets at two heights above the start.
    fn of([first, second]: [f64; 2]) -> Option<Self> {
        if (first - second).abs() <= EPS_TRAVEL_MM {
            return None;
        }
        let same = first.min(second) > EPS_TRAVEL_MM || first.max(second) < -EPS_TRAVEL_MM;
        Some(Self {
            reversed: if same { first < 0.0 } else { first < second },
            last: usize::from(same && first.abs() < second.abs()),
            same,
        })
    }
}

/// The order of the two targets of a two-sided extrusion, and whether their
/// planes without the offsets have another. `None` where the start and the two
/// targets are not read as planes parallel to the profile plane, or the targets
/// coincide.
pub(super) fn between(
    [first, second]: [Option<&Group>; 2],
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> Option<(Order, bool)> {
    let heights = Heights::read(prologue, measures, faces, source)?;
    let (first, second) = (heights.target(first, 0)?, heights.target(second, 1)?);
    let order = Order::of([first[1], second[1]])?;
    Some((order, Order::of([first[0], second[0]]) != Some(order)))
}

/// Whether the one target of a two-sided extrusion with another extent lies on
/// its own side of the start, with and without its offset: the first side runs
/// in the direction that `reversed` states, and the second side against it. A
/// target or a start of another component that has its place by its name alone
/// gives no known side. An extrusion of another form holds no such target.
pub(super) fn on_sides(
    reversed: bool,
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> bool {
    use DesignExtrudeExtent as Form;
    let side = match prologue.extent() {
        Some(Form::TwoSidedTargetToDistanceOptionZero) => 0,
        Some(
            Form::TwoSidedDistanceToFace
            | Form::TwoSidedDistanceToFaceControlOne
            | Form::TwoSidedThroughAllToFace,
        ) => 1,
        _ => return true,
    };
    if faces
        .end()
        .is_some_and(|group| other_component::is_placed_by_name(group, source))
        || other_component::starts_by_name(faces, source)
    {
        return false;
    }
    let sign = if reversed == (side == 0) { -1.0 } else { 1.0 };
    Heights::read(prologue, measures, faces, source)
        .and_then(|heights| heights.target(faces.end(), side))
        .is_some_and(|places| places.iter().all(|place| place * sign > EPS_TRAVEL_MM))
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
        self.above_start(group?, self.offset(side)?)
    }

    /// The target offset of `side`.
    fn offset(&self, side: usize) -> Option<f64> {
        const ROLES: [&str; 2] = ["Side1Offset", "Side2Offset"];
        stored(
            self.measures.offsets[side].as_ref(),
            ROLES[side],
            self.source,
        )
    }

    /// Whether the profile meets the plane that `group` selects against the
    /// profile normal, without and with the offset of `side`. `None` where the
    /// start is not on one side of the plane in the whole profile sketch.
    fn inclined_target(&self, group: Option<&Group>, side: usize) -> Option<[Option<bool>; 2]> {
        let (at, facing) = limit_plane(group?, self.source)?;
        let along = facing.dot(self.normal);
        if along.abs() <= EPS_PARALLEL {
            return None;
        }
        let across = (1.0 - along * along).max(0.0).sqrt();
        let discs = self.source.read.profile_sketch_discs(self.source.scope)?;
        let offset = self.offset(side)?;
        Some([0.0, offset].map(|offset| {
            let mut sides = discs.iter().map(|(centre, radius)| {
                let gap = at.vector_from(*centre).dot(facing) + offset - self.start * along;
                (gap.abs() > radius * across + EPS_TRAVEL_MM)
                    .then_some((gap < 0.0) != (along < 0.0))
            });
            let first = sides.next()??;
            sides.all(|side| side == Some(first)).then_some(first)
        }))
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
        read.face_plane(scope, read.group(scope, DesignOperandRole::PROFILE)?)
            .map(|plane| point_and_normal(&plane))
    })
}

/// The cosine between the normal of the plane that `group` selects and the
/// profile normal, where both are read in one frame and are not perpendicular.
pub(super) fn facing(
    group: &Group,
    prologue: DesignExtrudePrologue,
    source: &Source<'_>,
) -> Option<f64> {
    let (_, normal) = limit_plane(group, source)?;
    let (_, profile) = profile_plane(prologue, source)?;
    Some(normal.dot(profile)).filter(|cosine| cosine.abs() > EPS_PARALLEL)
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
                .then(|| point_and_normal(&plane))
        }
        // The input state holds the bodies of the component of the extrusion.
        None if read.shares_profile_component(source.scope, source.scope) => read
            .face_plane(source.scope, group)
            .map(|plane| point_and_normal(&plane)),
        None => None,
    }
}

fn point_and_normal(plane: &PlaneValue) -> (Point3, Vector3) {
    (plane.origin.get(), Vector3::from(plane.normal))
}
