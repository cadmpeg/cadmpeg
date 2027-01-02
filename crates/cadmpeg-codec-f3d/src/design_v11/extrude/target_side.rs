// SPDX-License-Identifier: Apache-2.0
//! The places of the targets of an extrusion along its profile normal.

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::math::{Point3, Vector3};

use super::{
    in_profile_frame, limit_point, other_component, Group, Measure, Measures, EPS_PARALLEL,
};
use crate::design::extrude_travel::{LimitGroups, Sides, StoredEnd, StoredExtent, StoredSides};
use crate::design::profile_select::face_profile_sets::side_is_stated;
use crate::design_v11::body::Source;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudePrologue, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const EPS_TRAVEL_MM: f64 = 1e-6;

pub(super) fn settle(
    stored: &mut StoredSides<'_, ParameterId>,
    prologue: DesignExtrudePrologue,
    measures: &Measures,
    faces: &LimitGroups<'_>,
    source: &Source<'_>,
) -> Option<&'static str> {
    let StoredSides {
        reversed,
        extent: StoredExtent::Between { start, end, sides },
    } = stored
    else {
        return None;
    };
    let heights = || Heights::read(prologue, measures, faces, source);
    let by_name = |group: Option<&Group>| {
        group.is_some_and(|group| other_component::is_placed_by_name(group, source))
    };
    let starts_by_name = || other_component::starts_by_name(faces, source);
    let point = |group: Option<&Group>| limit_point::read(group?, source);
    let starts_at_point = || {
        prologue.start() == DesignExtrudeStart::FromFace
            && faces.start.iter().any(|group| point(Some(group)).is_some())
    };
    match (&*start, &*end) {
        (StoredEnd::Target { group: second, .. }, StoredEnd::Target { group: first, .. }) => {
            let targets = [*first, *second];
            let Some((order, by_offset)) = heights().and_then(|heights| heights.between(targets))
            else {
                return Some("by its stored direction reversal: its start and its two targets are not read as distinct planes parallel to the profile plane");
            };
            let against = *reversed == Some(true) && !order.reversed;
            *reversed = Some(order.reversed);
            if order.last == 1 {
                std::mem::swap(start, end);
            }
            if order.same {
                *sides = Sides::Ahead { last: order.last };
            }
            if by_offset {
                Some("between its two target planes in the order that their offsets give them")
            } else if against {
                Some("between its two target planes, against its stored direction reversal")
            } else if targets.into_iter().any(by_name) {
                Some("between its two target planes, of which one is in another occurrence and no stored cap confirms it at the stored placements")
            } else if starts_by_name() {
                Some("between its two target planes from its start face in another occurrence, which no stored cap confirms at the stored placements")
            } else if starts_at_point() || targets.into_iter().any(|group| point(group).is_some()) {
                Some("between its two targets in the order of their places, and its start or a target is the plane through a point")
            } else {
                None
            }
        }
        (StoredEnd::Origin, StoredEnd::Target { group, side }) if *sides == Sides::One => {
            let Some(toward) = heights().and_then(|heights| heights.toward(*group, *side)) else {
                return Some("by its stored direction reversal: its target is not read as a plane that the whole profile meets on one side of its start plane");
            };
            let along_stored = *reversed == Some(toward.reversed);
            let settled_vertex = *reversed == Some(false)
                && !starts_at_point()
                && point(*group).is_none_or(|target| target.is_vertex);
            *reversed = Some(toward.reversed);
            if toward.by_offset {
                Some("to its target plane as its offset moves it across the start plane")
            } else if by_name(*group) {
                Some("to its target in another occurrence, which no stored cap confirms at the stored placements")
            } else if starts_by_name() {
                Some("from its start face in another occurrence, which no stored cap confirms at the stored placements")
            } else if !along_stored
                && !settled_vertex
                && (starts_at_point() || point(*group).is_some())
            {
                Some("to its target against its stored direction reversal, and its start or its target is the plane through a point")
            } else {
                None
            }
        }
        // A target or a start of another occurrence that has its place by its name
        // alone gives no known side.
        (StoredEnd::Target { group, side }, _) | (_, StoredEnd::Target { group, side }) => {
            let placed = reversed.is_none_or(|reversed| {
                !by_name(*group)
                    && !starts_by_name()
                    && heights().is_some_and(|heights| heights.on_side(reversed, *group, *side))
            });
            (!placed).then_some("as its stored direction reversal or the sign of its distance states: the target of one of its two sides is not read on its own side of the start")
        }
        _ => None,
    }
}

struct Toward {
    reversed: bool,
    by_offset: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Order {
    reversed: bool,
    last: usize,
    same: bool,
}

impl Order {
    fn from_sides(first_pos: bool, second_pos: bool, first_gt_second: bool) -> Self {
        let (reversed, last, same) = match (first_pos, second_pos) {
            (true, true) => (false, usize::from(!first_gt_second), true),
            (false, false) => (true, usize::from(first_gt_second), true),
            (true, false) => (false, 0, false),
            (false, true) => (true, 0, false),
        };
        Self {
            reversed,
            last,
            same,
        }
    }

    fn of([first, second]: [f64; 2]) -> Option<Self> {
        if (first - second).abs() <= EPS_TRAVEL_MM {
            return None;
        }
        let same = first.min(second) > EPS_TRAVEL_MM || first.max(second) < -EPS_TRAVEL_MM;
        Some(if same {
            Self::from_sides(first > 0.0, second > 0.0, first > second)
        } else {
            Self {
                reversed: first < second,
                last: 0,
                same: false,
            }
        })
    }
}

struct Heights<'a, 'b> {
    origin: Point3,
    normal: Vector3,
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
            DesignExtrudeStart::FromFace if faces.start_absent => offset?.value,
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

    fn toward(&self, group: Option<&Group>, side: usize) -> Option<Toward> {
        let [bare, moved] = match self.target(group, side) {
            Some(places) => {
                places.map(|height| (height.abs() > EPS_TRAVEL_MM).then_some(height < 0.0))
            }
            None => self.inclined_target(group, side)?,
        };
        moved.map(|reversed| Toward {
            reversed,
            by_offset: bare != Some(reversed),
        })
    }

    fn between(&self, [first, second]: [Option<&Group>; 2]) -> Option<(Order, bool)> {
        let targets = [self.target(first, 0), self.target(second, 1)];
        if let [Some(first), Some(second)] = targets {
            let order = Order::of([first[1], second[1]])?;
            return Some((order, Order::of([first[0], second[0]]) != Some(order)));
        }
        self.inclined_between([first, second], targets)
    }

    fn inclined_plane(
        &self,
        group: Option<&Group>,
        side: usize,
        frame: &cadmpeg_ir::design::construction::FrameValue,
    ) -> Option<(LinearForm, f64)> {
        let (at, facing) = limit_plane(self.present(group)?, self.source)?;
        let height = LinearForm::along_to_plane(frame, self.normal, (at, facing), EPS_PARALLEL)?;
        let offset = cadmpeg_ir::scalar::Length::new(self.offset(side)?)?;
        let moved = crate::history::extrude_face_offset::along_travel(
            offset,
            facing,
            self.normal,
            EPS_PARALLEL,
        )?
        .get();
        Some((height, moved))
    }

    fn inclined_between(
        &self,
        groups: [Option<&Group>; 2],
        targets: [Option<[f64; 2]>; 2],
    ) -> Option<(Order, bool)> {
        let (frame, curves) = self.source.read.profile_curves(self.source.scope)?;
        let form = |side: usize| -> Option<[LinearForm; 2]> {
            if let Some(places) = targets[side] {
                return Some(places.map(|constant| LinearForm {
                    constant,
                    slope: [0.0; 2],
                }));
            }
            let (height, moved) = self.inclined_plane(groups[side], side, frame)?;
            Some([0.0, moved].map(|moved| LinearForm {
                constant: height.constant + moved - self.start,
                slope: height.slope,
            }))
        };
        let order_of = |first: LinearForm, second: LinearForm| -> Option<Order> {
            let first_pos =
                Side::of(first.range_over(curves.iter().copied())?, EPS_TRAVEL_MM).positive()?;
            let second_pos =
                Side::of(second.range_over(curves.iter().copied())?, EPS_TRAVEL_MM).positive()?;
            let difference = LinearForm {
                constant: first.constant - second.constant,
                slope: [
                    first.slope[0] - second.slope[0],
                    first.slope[1] - second.slope[1],
                ],
            };
            let first_gt_second = Side::of(
                difference.range_over(curves.iter().copied())?,
                EPS_TRAVEL_MM,
            )
            .positive()?;
            Some(Order::from_sides(first_pos, second_pos, first_gt_second))
        };
        let (first, second) = (form(0)?, form(1)?);
        let order = order_of(first[1], second[1])?;
        Some((order, order_of(first[0], second[0]) != Some(order)))
    }

    fn on_side(&self, reversed: bool, group: Option<&Group>, side: usize) -> bool {
        let sign = if reversed == (side == 0) { -1.0 } else { 1.0 };
        self.target(group, side)
            .is_some_and(|places| places.iter().all(|place| place * sign > EPS_TRAVEL_MM))
    }

    fn target(&self, group: Option<&Group>, side: usize) -> Option<[f64; 2]> {
        self.above_start(self.present(group)?, self.offset(side)?)
    }

    fn present<'g>(&self, group: Option<&'g Group>) -> Option<&'g Group> {
        group.filter(|group| !self.source.lacks_limit(group))
    }

    fn offset(&self, side: usize) -> Option<f64> {
        const ROLES: [&str; 2] = ["Side1Offset", "Side2Offset"];
        stored(
            self.measures.offsets[side].as_ref(),
            ROLES[side],
            self.source,
        )
    }

    fn inclined_target(&self, group: Option<&Group>, side: usize) -> Option<[Option<bool>; 2]> {
        let (frame, curves) = self.source.read.profile_curves(self.source.scope)?;
        let (height, moved) = self.inclined_plane(group, side, frame)?;
        let [low, high] = height.range_over(curves)?;
        Some([0.0, moved].map(|moved| {
            let moved = moved - self.start;
            let side = Side::of([low + moved, high + moved], EPS_TRAVEL_MM);
            side.positive().map(|above| !above)
        }))
    }

    fn above_start(&self, group: &Group, offset: f64) -> Option<[f64; 2]> {
        let (at, facing) = match limit_point::read(group, self.source) {
            Some(point) if in_profile_frame(group, self.source) => {
                let side = match point.height {
                    Some(height) => (height * offset).signum(),
                    None if offset == 0.0 => 1.0,
                    None => return None,
                };
                (point.position.get(), self.normal.scale(side))
            }
            Some(_) => return None,
            None => limit_plane(group, self.source)?,
        };
        let bare = at.vector_from(self.origin).dot(self.normal) - self.start;
        let offset = cadmpeg_ir::scalar::Length::new(offset)?;
        let moved = crate::history::extrude_face_offset::along_travel(
            offset,
            facing,
            self.normal,
            EPS_PARALLEL,
        )?;
        let parallel =
            crate::design::face_resolve::parallel_vectors(facing, self.normal, EPS_PARALLEL)
                .is_some();
        parallel.then(|| [bare, bare + moved.get()])
    }
}

pub(super) fn profile_plane(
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

/// Whether the travel of a one-sided Extrude from a planar profile face to the
/// parallel target plane of `group` runs along (`1`) or against (`-1`) the
/// outward normal of the target. The places of the two planes give it where the
/// target and the plane at `offset` from it lie on one side of the profile.
pub(super) fn turn_from_profile_face(
    group: &Group,
    offset: f64,
    source: &Source<'_>,
) -> Option<f64> {
    let (read, scope) = (source.read, source.scope);
    let prologue = scope.extrude_prologue()?;
    if prologue.start() != DesignExtrudeStart::ProfilePlane
        || prologue.extent() != Some(DesignExtrudeExtent::OneSidedToFace)
    {
        return None;
    }
    let (target, outward) = limit_plane(group, source)?;
    let profile = read.face_plane(scope, read.group(scope, DesignOperandRole::PROFILE)?)?;
    let (origin, normal) = point_and_normal(&profile);
    crate::design::face_resolve::parallel_vectors(outward, normal, EPS_PARALLEL)?;
    let bare = target.vector_from(origin).dot(outward);
    let moved = bare + offset;
    let one_side = bare.min(moved) > EPS_TRAVEL_MM || bare.max(moved) < -EPS_TRAVEL_MM;
    one_side.then(|| bare.signum())
}

pub(super) fn facing(
    group: &Group,
    prologue: DesignExtrudePrologue,
    source: &Source<'_>,
) -> Option<(Vector3, Vector3)> {
    let (_, normal) = limit_plane(group, source)?;
    let (_, profile) = profile_plane(prologue, source)?;
    let cosine = normal.dot(profile);
    if cosine.abs() <= EPS_PARALLEL {
        return None;
    }
    Some((normal, profile))
}

fn stored(measure: Option<&Measure>, role: &'static str, source: &Source<'_>) -> Option<f64> {
    measure
        .map(|measure| measure.value)
        .or_else(|| source.held(role).is_empty().then_some(0.0))
}

fn limit_plane(group: &Group, source: &Source<'_>) -> Option<(Point3, Vector3)> {
    let [member] = group.members() else {
        return None;
    };
    if !in_profile_frame(group, source) {
        return None;
    }
    match source.read.plane(source.scope, member.value) {
        Some(plane) => Some(point_and_normal(&plane)),
        None => source
            .read
            .face_plane(source.scope, group)
            .map(|plane| point_and_normal(&plane)),
    }
}

fn point_and_normal(plane: &PlaneValue) -> (Point3, Vector3) {
    (plane.origin.get(), Vector3::from(plane.normal))
}
