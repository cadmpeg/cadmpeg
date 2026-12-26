// SPDX-License-Identifier: Apache-2.0
//! A sketch feature's marker sketch against the profile-stream sketches that
//! read the same profile from a nested Parasolid stream.

use std::collections::{HashMap, HashSet};

use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
    SketchPlacement,
};
use crate::design_read::DesignRead;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::CurvePoint;
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry};
use cadmpeg_ir::math::planar::segment::counterclockwise_sweep;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Edge, Point, Vertex};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, FiniteVector3};

use super::datums::parallel_plane_offset;
use super::sketch_projection::is_profile_stream_sketch;
use crate::loss::SldprtLossCode;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

pub(super) struct EntityIndex<'a>(HashMap<&'a SketchEntityId, &'a SketchEntity>);

impl<'a> EntityIndex<'a> {
    pub(super) fn new(entities: impl IntoIterator<Item = &'a SketchEntity>) -> Self {
        Self(
            entities
                .into_iter()
                .map(|entity| (entity.id(), entity))
                .collect(),
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum MarkerReading {
    Binds(SketchPlacement),
    /// As `Binds`, but the comparison with the solid is too long to finish.
    Untested(SketchPlacement),
    Unbound(UnboundReason),
    Stays,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Addition {
    loops: bool,
    open_curves: bool,
    free_points: bool,
}

impl Addition {
    fn text(self) -> String {
        let parts = [
            (self.loops, "closes loops that the stream sketch does not"),
            (self.open_curves, "draws curves that close no loop"),
            (self.free_points, "draws points that end no curve"),
        ]
        .into_iter()
        .filter_map(|(added, text)| added.then_some(text))
        .collect::<Vec<_>>();
        match parts.as_slice() {
            [] => String::new(),
            [only] => format!("it {only}"),
            [first, second] => format!("it {first} and {second}"),
            [first @ .., last] => format!("it {}, and {last}", first.join(", ")),
        }
    }
}

pub(super) fn addition<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    marker: &Sketch,
    drawn: impl IntoIterator<Item = &'a SketchEntity>,
    stream: &Sketch,
    entities: &EntityIndex<'_>,
) -> Result<Option<Addition>, cadmpeg_core::CodecError> {
    let drawn = drawn.into_iter().collect::<Vec<_>>();
    let in_loops = marker
        .profiles
        .as_slice()
        .iter()
        .flatten()
        .map(|usage| &usage.entity)
        .collect::<HashSet<_>>();
    let curves = drawn
        .iter()
        .filter(|entity| {
            !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            )
        })
        .collect::<Vec<_>>();
    let named = curves
        .iter()
        .flat_map(|curve| curve.endpoint_refs.iter().chain(&curve.center_ref))
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let mut marks = Vec::new();
    for curve in &curves {
        marks.extend(curve_marks(ctx, &curve.geometry)?);
    }
    let addition = Addition {
        loops: !marker.profiles.is_empty()
            && !same_loops(
                (marker, &marker.placement),
                (stream, &stream.placement),
                entities,
            ),
        open_curves: curves.iter().any(|curve| !in_loops.contains(curve.id())),
        free_points: drawn.iter().any(|entity| {
            let SketchGeometryDefinition::Point { position } = *entity.geometry.definition() else {
                return false;
            };
            let position = position.get();
            entity
                .native_ref
                .as_deref()
                .is_none_or(|native| !named.contains(native))
                && marks.iter().all(|mark| {
                    (mark.u - position.u).hypot(mark.v - position.v) > LINEAR_RESOLUTION_MM
                })
        }),
    };
    Ok((addition.loops || addition.open_curves || addition.free_points).then_some(addition))
}

fn curve_marks(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &SketchGeometry,
) -> Result<Vec<Point2>, cadmpeg_core::CodecError> {
    let Some(curve) = geometry.planar_curve() else {
        return Ok(Vec::new());
    };
    let mut marks = Vec::new();
    for point in [CurvePoint::Center, CurvePoint::Start, CurvePoint::End] {
        marks.extend(curve.evaluated_point(ctx, point)?.map(FinitePoint2::get));
    }
    Ok(marks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnboundReason {
    StreamBinding(Addition),
    StreamUnread,
    OtherPlane,
    PlacementUnresolved,
    OffSolid,
}

impl UnboundReason {
    fn text(self) -> String {
        match self {
            Self::StreamBinding(addition) => format!(
                "the profile comparison keeps the stream binding, and {}",
                addition.text()
            ),
            Self::StreamUnread => "that sketch is not read, so the two cannot be compared".to_owned(),
            Self::OtherPlane => "its normal is not parallel to that sketch's normal".to_owned(),
            Self::PlacementUnresolved => {
                "its placement or that sketch's is unresolved, so their planes cannot be compared"
                    .to_owned()
            }
            Self::OffSolid => {
                "on that sketch's plane its loops do not all lie on edges of the solid, and that circle does"
                    .to_owned()
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct UnboundMarkerReading {
    pub(super) marker: SketchId,
    pub(super) stream: SketchId,
    pub(super) feature: FeatureId,
    pub(super) reason: UnboundReason,
}

const PARALLEL_SINE: f64 = 1.0e-6;

pub(super) fn marker_reading(
    marker: &Sketch,
    stream: &Sketch,
    entities: &EntityIndex<'_>,
    planar: bool,
    revolve_profile: bool,
    solid: &SolidEdges,
) -> MarkerReading {
    let on_stream = stream_plane_placement(marker, stream);
    let compared = on_stream.as_ref().unwrap_or(&marker.placement);
    if !planar
        || !is_one_circle(stream, entities)
        || repeats_loops(marker, compared, stream, entities)
    {
        return MarkerReading::Stays;
    }
    if revolve_profile {
        return MarkerReading::Binds(marker.placement);
    }
    match on_stream {
        Ok(placement) => match solid.prefers_stream(marker, &placement, stream, entities) {
            Some(true) => MarkerReading::Unbound(UnboundReason::OffSolid),
            Some(false) => MarkerReading::Binds(placement),
            None => MarkerReading::Untested(placement),
        },
        Err(reason) => MarkerReading::Unbound(reason),
    }
}

fn stream_plane_placement(
    marker: &Sketch,
    stream: &Sketch,
) -> Result<SketchPlacement, UnboundReason> {
    let (Some((marker_origin, marker_normal, _)), Some((stream_origin, stream_normal, u_axis))) =
        (marker.resolved_placement(), stream.resolved_placement())
    else {
        return Err(UnboundReason::PlacementUnresolved);
    };
    let (marker_origin, stream_origin) = (marker_origin.get(), stream_origin.get());
    let (Some(marker_normal), Some(stream_normal)) =
        (marker_normal.get().unit(), stream_normal.get().unit())
    else {
        return Err(UnboundReason::PlacementUnresolved);
    };
    if marker_normal.cross(stream_normal).norm() > PARALLEL_SINE {
        return Err(UnboundReason::OtherPlane);
    }
    let offset = stream_origin.vector_from(marker_origin).dot(stream_normal);
    let origin = marker_origin.translated(stream_normal, offset);
    if marker_normal.dot(stream_normal) > 0.0 {
        return FinitePoint3::new(origin)
            .map(|origin| marker.placement.with_origin(origin))
            .ok_or(UnboundReason::PlacementUnresolved);
    }
    SketchPlacement::try_resolved(origin, stream_normal, u_axis.get())
        .map_err(|_| UnboundReason::PlacementUnresolved)
}

// resource-cap: MAX_WITNESS_WORK = 4
const MAX_WITNESS_WORK: usize = 2_000_000;

#[derive(Debug, Default)]
pub(crate) struct SolidEdges {
    vertices: Vec<Point3>,
    lines: Vec<(Point3, Point3)>,
    circles: Vec<(Point3, Vector3, f64)>,
}

impl SolidEdges {
    pub(crate) fn new(
        edges: &[Edge],
        vertices: &[Vertex],
        points: &[Point],
        curves: &[Curve],
    ) -> Self {
        let points: HashMap<_, _> = points
            .iter()
            .map(|point| (&point.id, point.position().get()))
            .collect();
        let vertices: HashMap<_, _> = vertices
            .iter()
            .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
            .collect();
        let curves: HashMap<_, _> = curves
            .iter()
            .map(|curve| (&curve.id, &curve.geometry))
            .collect();
        let mut solid = Self {
            vertices: vertices.values().copied().collect(),
            ..Self::default()
        };
        for edge in edges {
            match edge
                .curve()
                .and_then(|curve| curves.get(curve))
                .and_then(|geometry| geometry.solved())
            {
                Some(SolvedCurveGeometry::Line(_)) => {
                    let ends = edge.ends.as_ref().and_then(|ends| {
                        Some((*vertices.get(&ends.start)?, *vertices.get(&ends.end)?))
                    });
                    solid.lines.extend(ends);
                }
                Some(SolvedCurveGeometry::Circle(circle)) => solid.circles.push((
                    circle.center().get(),
                    *circle.frame().axis().as_raw(),
                    circle.radius().get(),
                )),
                _ => {}
            }
        }
        solid
    }

    /// Whether the solid carries the loops of the stream sketch and not those
    /// of the marker sketch. `None` where the test is too long to finish.
    fn prefers_stream(
        &self,
        marker: &Sketch,
        placement: &SketchPlacement,
        stream: &Sketch,
        entities: &EntityIndex<'_>,
    ) -> Option<bool> {
        let work = WorkBudget::new(MAX_WITNESS_WORK);
        let prefers = self.carries(stream, &stream.placement, entities, &work) == Some(true)
            && self.carries(marker, placement, entities, &work) == Some(false);
        (!work.exhausted()).then_some(prefers)
    }

    fn carries(
        &self,
        sketch: &Sketch,
        placement: &SketchPlacement,
        entities: &EntityIndex<'_>,
        work: &WorkBudget,
    ) -> Option<bool> {
        let (origin, normal, u_axis) = placement.resolved()?;
        let (origin, normal, u_axis) = (origin.get(), normal.get().unit()?, u_axis.get());
        let v_axis = normal.cross(u_axis);
        let lift = |point: Point2| {
            origin
                .translated(u_axis, point.u)
                .translated(v_axis, point.v)
        };
        if sketch.profiles.is_empty() {
            return Some(false);
        }
        let mut every_curve_tested = true;
        for entity_use in sketch.profiles.as_slice().iter().flatten() {
            let on_edge = match entities
                .0
                .get(&entity_use.entity)
                .map(|entity| entity.geometry.definition())
            {
                Some(SketchGeometryDefinition::Line { start, end }) => {
                    if !work.charge_by(self.lines.len().max(1)) {
                        return None;
                    }
                    Some(self.holds_line(lift(start.get()), lift(end.get())))
                }
                Some(
                    SketchGeometryDefinition::Circle { center, radius }
                    | SketchGeometryDefinition::Arc { center, radius, .. },
                ) => {
                    if !work.charge_by(self.circles.len().max(1)) {
                        return None;
                    }
                    Some(self.holds_circle(lift(center.get()), normal, radius.get()))
                }
                _ => None,
            };
            match on_edge {
                Some(false) => return Some(false),
                Some(true) => {}
                None => every_curve_tested = false,
            }
        }
        every_curve_tested.then_some(true)
    }

    pub(crate) fn marks(&self, point: Point3) -> bool {
        self.vertices
            .iter()
            .chain(self.circles.iter().map(|(center, _, _)| center))
            .any(|mark| mark.distance(point) <= LINEAR_RESOLUTION_MM)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.vertices.is_empty() && self.circles.is_empty()
    }

    fn holds_line(&self, start: Point3, end: Point3) -> bool {
        let middle = start.translated(end.vector_from(start), 0.5);
        self.lines.iter().any(|&(first, last)| {
            let span = last.vector_from(first);
            let length = span.norm();
            let Some(direction) = span.unit() else {
                return false;
            };
            let off_line = |point: Point3| {
                point.vector_from(first).cross(direction).norm() > LINEAR_RESOLUTION_MM
            };
            let along = middle.vector_from(first).dot(direction);
            !off_line(start)
                && !off_line(end)
                && (-LINEAR_RESOLUTION_MM..=length + LINEAR_RESOLUTION_MM).contains(&along)
        })
    }

    fn holds_circle(&self, center: Point3, normal: Vector3, radius: f64) -> bool {
        self.circles
            .iter()
            .any(|&(edge_center, axis, edge_radius)| {
                (edge_radius - radius).abs() <= LINEAR_RESOLUTION_MM
                    && edge_center.distance(center) <= LINEAR_RESOLUTION_MM
                    && axis.cross(normal).norm() <= PARALLEL_SINE
            })
    }
}

pub(super) fn is_revolve_profile(nodes: &[Node], node: &Node, stream: &SketchId) -> bool {
    nodes.iter().any(|candidate| match &candidate.role {
        Role::Revolve(Profile::Record(record)) => *record == node.native_ref,
        Role::Revolve(Profile::Sketch(sketch)) => sketch == stream,
        _ => false,
    })
}

pub(super) fn note_dropped_reading(
    marker: &SketchId,
    stream: &SketchId,
    feature: &FeatureId,
    reason: UnboundReason,
    losses: &mut Vec<LossNote>,
) {
    let code = SldprtLossCode::SketchMarkerReadingDropped;
    let reading = format!(
        "the marker records of feature {feature} give this sketch, and the feature stays bound to profile-stream sketch {stream}:"
    );
    let note = code.note(format!(
        "sketch {marker}: {reading} {}; an entity of it has no planar geometry, so the sketch is not read",
        reason.text()
    ));
    if !losses
        .iter()
        .any(|existing| existing.code == note.code && existing.message == note.message)
    {
        losses.push(note);
    }
}

pub(crate) fn note_stream_readings(
    stated: &DesignRead,
    unbound: &[UnboundMarkerReading],
    losses: &mut Vec<LossNote>,
) {
    let nodes = || {
        stated
            .nodes
            .iter()
            .chain(stated.configuration_nodes.values().flatten())
    };
    let referenced = nodes()
        .filter_map(|node| match &node.role {
            Role::Extrude(Profile::Sketch(sketch))
            | Role::Revolve(Profile::Sketch(sketch))
            | Role::Sweep {
                profile: Profile::Sketch(sketch),
                ..
            } => Some(sketch),
            _ => node.owned_sketch().map(|(sketch, _)| sketch),
        })
        .collect::<HashSet<_>>();
    for reading in unbound
        .iter()
        .filter(|reading| !referenced.contains(&reading.marker))
    {
        losses.push(SldprtLossCode::SketchMarkerReadingUnbound.note(format!(
            "sketch {}: the marker records of feature {} give this sketch, and the feature stays bound to profile-stream sketch {}: {}",
            reading.marker,
            reading.feature,
            reading.stream,
            reading.reason.text()
        )));
    }
    let feature_sketches = nodes()
        .filter_map(Node::sketch)
        .filter(|id| !is_profile_stream_sketch(id))
        .collect::<HashSet<_>>();
    let read = stated
        .sketches
        .iter()
        .filter(|sketch| feature_sketches.contains(&sketch.id))
        .collect::<Vec<_>>();
    if read.is_empty() {
        return;
    }
    let entities = EntityIndex::new(&stated.sketch_entities);
    for stream in &stated.sketches {
        if !is_profile_stream_sketch(&stream.id) || referenced.contains(&stream.id) {
            continue;
        }
        let mut repeated = read.iter().filter(|sketch| {
            sketch.native_ref == stream.native_ref
                && sketch.profiles.len() == stream.profiles.len()
                && repeats_loops(sketch, &sketch.placement, stream, &entities)
        });
        let (Some(sketch), None) = (repeated.next(), repeated.next()) else {
            continue;
        };
        losses.push(SldprtLossCode::SketchSecondReading.note(format!(
            "sketch {}: a second reading of sketch {}, which a sketch feature binds; its profile loops repeat that sketch's and no feature binds it",
            stream.id, sketch.id
        )));
    }
}

#[derive(Debug, Clone, Copy)]
enum Trace {
    Line([Point3; 2]),
    Circle {
        center: Point3,
        radius: f64,
    },
    Arc {
        ends: [Point3; 2],
        middle: Point3,
        radius: f64,
    },
}

impl Trace {
    fn coincides(&self, other: &Self) -> bool {
        let near = |left: Point3, right: Point3| left.distance(right) <= LINEAR_RESOLUTION_MM;
        let same_ends = |[a, b]: [Point3; 2], [c, d]: [Point3; 2]| {
            (near(a, c) && near(b, d)) || (near(a, d) && near(b, c))
        };
        match (*self, *other) {
            (Self::Line(left), Self::Line(right)) => same_ends(left, right),
            (
                Self::Circle { center, radius },
                Self::Circle {
                    center: other_center,
                    radius: other_radius,
                },
            ) => {
                near(center, other_center) && (radius - other_radius).abs() <= LINEAR_RESOLUTION_MM
            }
            (
                Self::Arc {
                    ends,
                    middle,
                    radius,
                },
                Self::Arc {
                    ends: other_ends,
                    middle: other_middle,
                    radius: other_radius,
                },
            ) => {
                same_ends(ends, other_ends)
                    && near(middle, other_middle)
                    && (radius - other_radius).abs() <= LINEAR_RESOLUTION_MM
            }
            _ => false,
        }
    }
}

/// [`same_loops`] with `marker` at `placement`, in sketch coordinates where
/// one of the two sketches has no resolved placement.
fn repeats_loops(
    marker: &Sketch,
    placement: &SketchPlacement,
    stream: &Sketch,
    entities: &EntityIndex<'_>,
) -> bool {
    let placed = placement.resolved().and(stream.placement.resolved());
    let [left, right] = if placed.is_some() {
        [placement, &stream.placement]
    } else {
        [&SketchPlacement::Unresolved {}; 2]
    };
    same_loops((marker, left), (stream, right), entities)
}

/// Whether each loop of `marker` is a loop of `stream`, each sketch at the
/// placement given with it.
fn same_loops(
    (marker, marker_placement): (&Sketch, &SketchPlacement),
    (stream, stream_placement): (&Sketch, &SketchPlacement),
    entities: &EntityIndex<'_>,
) -> bool {
    let frames = match (marker_placement.resolved(), stream_placement.resolved()) {
        (Some(left), Some(right)) => {
            let one_plane = parallel_plane_offset(
                (right.0.get(), right.1.get()),
                (left.0.get(), left.1.get()),
                PARALLEL_SINE,
            )
            .is_some_and(|(apart, _)| apart.abs() <= LINEAR_RESOLUTION_MM);
            if !one_plane {
                return false;
            }
            (Some(left), Some(right))
        }
        (None, None) => (None, None),
        _ => return false,
    };
    let (Some(left), Some(right)) = (
        loop_traces(marker, frames.0, entities),
        loop_traces(stream, frames.1, entities),
    ) else {
        return false;
    };
    !left.is_empty()
        && left.iter().all(|left| {
            right
                .iter()
                .any(|right| matched_one_for_one(left, right, Trace::coincides))
        })
}

fn matched_one_for_one<T>(left: &[T], right: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    let mut unmatched = right.iter().collect::<Vec<_>>();
    left.len() == right.len()
        && left.iter().all(|item| {
            unmatched
                .iter()
                .position(|candidate| same(item, *candidate))
                .map(|index| unmatched.swap_remove(index))
                .is_some()
        })
}

fn loop_traces(
    sketch: &Sketch,
    frame: Option<(FinitePoint3, FiniteVector3, FiniteVector3)>,
    entities: &EntityIndex<'_>,
) -> Option<Vec<Vec<Trace>>> {
    let frame = match frame {
        Some((origin, normal, u_axis)) => {
            let (origin, normal, u_axis) = (origin.get(), normal.get().unit()?, u_axis.get());
            Some((origin, u_axis, normal.cross(u_axis)))
        }
        None => None,
    };
    let lift = |point: Point2| match frame {
        Some((origin, u_axis, v_axis)) => origin
            .translated(u_axis, point.u)
            .translated(v_axis, point.v),
        None => Point3::new(point.u, point.v, 0.0),
    };
    sketch
        .profiles
        .as_slice()
        .iter()
        .map(|profile| {
            if let Some((center, radius)) = split_circle(profile, entities) {
                let center = lift(center);
                return Some(vec![Trace::Circle { center, radius }]);
            }
            profile
                .iter()
                .map(|entity_use| {
                    let entity = entities.0.get(&entity_use.entity)?;
                    Some(match *entity.geometry.definition() {
                        SketchGeometryDefinition::Line { start, end } => {
                            Trace::Line([lift(start.get()), lift(end.get())])
                        }
                        SketchGeometryDefinition::Circle { center, radius } => Trace::Circle {
                            center: lift(center.get()),
                            radius: radius.get(),
                        },
                        SketchGeometryDefinition::Arc {
                            radius,
                            start_angle,
                            end_angle,
                            ..
                        } => {
                            let curve = entity.geometry.planar_curve()?;
                            let (start, end) = (start_angle.get(), end_angle.get());
                            let middle = start + counterclockwise_sweep(start, end) / 2.0;
                            Trace::Arc {
                                ends: curve.ends()?.map(|end| lift(end.get())),
                                middle: lift(curve.conic_point(middle)?.get()),
                                radius: radius.get(),
                            }
                        }
                        _ => return None,
                    })
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect()
}

/// The circle that the arcs of a loop divide.
fn split_circle(profile: &[SketchEntityUse], entities: &EntityIndex<'_>) -> Option<(Point2, f64)> {
    let mut circle = None;
    let mut turned = 0.0;
    for entity_use in profile {
        let SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } = *entities.0.get(&entity_use.entity)?.geometry.definition()
        else {
            return None;
        };
        let (center, radius) = (center.get(), radius.get());
        turned += radius * counterclockwise_sweep(start_angle.get(), end_angle.get());
        let (first, size) = *circle.get_or_insert((center, radius));
        if (first.u - center.u).hypot(first.v - center.v) > LINEAR_RESOLUTION_MM
            || (size - radius).abs() > LINEAR_RESOLUTION_MM
        {
            return None;
        }
    }
    let whole = std::f64::consts::TAU * circle?.1;
    ((turned - whole).abs() <= LINEAR_RESOLUTION_MM).then_some(circle?)
}

fn is_one_circle(sketch: &Sketch, entities: &EntityIndex<'_>) -> bool {
    let [profile] = sketch.profiles.as_slice() else {
        return false;
    };
    let [entity_use] = profile.as_slice() else {
        return false;
    };
    entities.0.get(&entity_use.entity).is_some_and(|entity| {
        matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Circle { .. }
        )
    })
}

#[cfg(test)]
pub(super) mod tests;
