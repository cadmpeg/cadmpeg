// SPDX-License-Identifier: Apache-2.0
//! A sketch feature's marker sketch against the profile-stream sketches that
//! read the same profile from a nested Parasolid stream.

use std::collections::{HashMap, HashSet};

use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometryDefinition, SketchPlacement,
};
use crate::design_read::DesignRead;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Edge, Point, Vertex};
use cadmpeg_ir::units::FinitePoint3;

use super::sketch_projection::is_profile_stream_sketch;
use crate::brep::graph::LINEAR_RESOLUTION_MM;
use crate::loss::SldprtLossCode;

/// The sketch entities of the sketches a comparison reads, by id.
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

/// How a feature's marker sketch stands beside the profile-stream sketch of
/// one circle that is bound to the feature.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum MarkerReading {
    /// The marker sketch binds the feature, with this placement.
    Binds(SketchPlacement),
    /// The stream sketch stays bound, and the marker sketch joins the model
    /// unbound for this reason.
    Unbound(UnboundReason),
    /// The profile comparison keeps the stream sketch bound.
    Stays,
}

/// The geometry a feature's marker sketch draws that the profile-stream
/// sketch bound to the feature does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Addition {
    /// Closed loops other than the stream sketch's.
    Loops,
    /// Curves that close no loop.
    OpenCurves,
    /// Both.
    LoopsAndOpenCurves,
}

impl Addition {
    fn text(self) -> &'static str {
        match self {
            Self::Loops => "it closes loops that the stream sketch does not",
            Self::OpenCurves => "it draws curves that close no loop",
            Self::LoopsAndOpenCurves => {
                "it closes loops that the stream sketch does not and draws curves that close no loop"
            }
        }
    }
}

/// What `marker`, the sketch a feature's marker records give, adds to
/// `stream`, the profile-stream sketch bound to the feature: loops when its
/// loops are not the same as the stream sketch's, and open curves when one
/// of its curves, `held` curves among them, is in no loop. `None` when it
/// adds neither.
pub(super) fn addition<'a>(
    marker: &Sketch,
    curves: impl IntoIterator<Item = &'a SketchEntity>,
    stream: &Sketch,
    entities: &EntityIndex<'_>,
) -> Option<Addition> {
    let loops = !marker.profiles.is_empty() && !same_loops(marker, stream, entities);
    let in_loops = marker
        .profiles
        .as_slice()
        .iter()
        .flatten()
        .map(|usage| &usage.entity)
        .collect::<HashSet<_>>();
    let open = curves.into_iter().any(|entity| {
        !matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Point { .. }
        ) && !in_loops.contains(entity.id())
    });
    match (loops, open) {
        (true, true) => Some(Addition::LoopsAndOpenCurves),
        (true, false) => Some(Addition::Loops),
        (false, true) => Some(Addition::OpenCurves),
        (false, false) => None,
    }
}

/// Why a feature's marker sketch stays unbound beside its profile stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnboundReason {
    /// The profile comparison keeps the stream binding, and the marker
    /// sketch adds this geometry.
    StreamBinding(Addition),
    /// The profile-stream sketch bound to the feature is not read.
    StreamUnread,
    /// Its normal is not parallel to the stream sketch's.
    OtherPlane,
    /// Its placement or the stream sketch's is unresolved.
    PlacementUnresolved,
    /// On the stream sketch's plane its loops do not all lie on edges of the
    /// solid, and the stream circle does.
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

/// A feature's marker sketch that stays unbound beside the profile stream
/// bound to the feature.
#[derive(Debug, Clone)]
pub(crate) struct UnboundMarkerReading {
    pub(super) marker: SketchId,
    pub(super) stream: SketchId,
    pub(super) feature: FeatureId,
    pub(super) reason: UnboundReason,
}

/// The largest sine of the angle between two normals that are parallel.
const PARALLEL_SINE: f64 = 1.0e-6;

/// How `marker`, the sketch a feature's own marker records give, stands
/// beside `stream`, the profile-stream sketch bound to the feature. Only a
/// stream sketch of one circle gives way, and only to a marker sketch whose
/// every entity is `planar` and that does not repeat the circle's loop. A
/// marker sketch that a revolve takes as its profile binds on its own
/// placement. Any other binds only when its normal is parallel to the
/// stream sketch's, and then on the stream sketch's plane, unless the
/// `solid` carries the stream circle on its edges and misses the marker
/// sketch's loops on that plane.
pub(super) fn marker_reading(
    marker: &Sketch,
    stream: &Sketch,
    entities: &EntityIndex<'_>,
    planar: bool,
    revolve_profile: bool,
    solid: &SolidEdges,
) -> MarkerReading {
    if !planar || !is_one_circle(stream, entities) || same_loops(marker, stream, entities) {
        return MarkerReading::Stays;
    }
    if revolve_profile {
        return MarkerReading::Binds(marker.placement);
    }
    match stream_plane_placement(marker, stream) {
        Ok(placement) if solid.prefers_stream(marker, &placement, stream, entities) => {
            MarkerReading::Unbound(UnboundReason::OffSolid)
        }
        Ok(placement) => MarkerReading::Binds(placement),
        Err(reason) => MarkerReading::Unbound(reason),
    }
}

/// The placement of `marker` moved along the normal onto the plane of
/// `stream`, through the marker sketch's origin projected onto that plane.
/// Where the normals have the same sense it keeps its own normal and u axis;
/// where they are opposed it takes the stream sketch's.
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

/// The work one witness decision may spend: one unit per edge a curve is
/// compared with.
// resource-cap: MAX_WITNESS_WORK = 4
const MAX_WITNESS_WORK: usize = 2_000_000;

/// The vertices and the line and circular edges of the decoded solid, in
/// model coordinates: the witness of which reading of a feature's profile,
/// or of a relation point's place, the solid carries.
#[derive(Debug, Default)]
pub(crate) struct SolidEdges {
    /// Each vertex's position.
    vertices: Vec<Point3>,
    /// Each line edge's two ends.
    lines: Vec<(Point3, Point3)>,
    /// Each circular edge's centre, unit axis and radius.
    circles: Vec<(Point3, Vector3, f64)>,
}

impl SolidEdges {
    /// The vertices among `vertices`, and the line and circular edges among
    /// `edges`. An edge whose curve is
    /// unsolved or of another kind, or a line edge whose ends do not
    /// resolve to points, gives no witness.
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

    /// Whether the solid carries `stream`'s circle on its edges and misses
    /// the loops of `marker` placed at `placement`. Without a verdict for
    /// either, it prefers neither.
    fn prefers_stream(
        &self,
        marker: &Sketch,
        placement: &SketchPlacement,
        stream: &Sketch,
        entities: &EntityIndex<'_>,
    ) -> bool {
        let work = WorkBudget::new(MAX_WITNESS_WORK);
        self.carries(stream, &stream.placement, entities, &work) == Some(true)
            && self.carries(marker, placement, entities, &work) == Some(false)
    }

    /// Whether every curve of `sketch`'s loops, placed at `placement`, lies
    /// on an edge of the solid: a line on a line edge whose line holds both
    /// its ends and whose extent holds its midpoint, a circle or an arc on a
    /// circular edge of its centre, radius and axis, each within the linear
    /// resolution. `false` when a curve lies on no edge. Otherwise `None`
    /// when a curve has no test (a curve of another kind, or an entity not
    /// in `entities`); also `None` when the placement is unresolved or the
    /// work runs out.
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

    /// Whether a vertex of the solid, or the centre of one of its circular
    /// edges, lies at `point` within the linear resolution.
    pub(crate) fn marks(&self, point: Point3) -> bool {
        self.vertices
            .iter()
            .chain(self.circles.iter().map(|(center, _, _)| center))
            .any(|mark| mark.distance(point) <= LINEAR_RESOLUTION_MM)
    }

    /// Whether the solid holds no vertex and no circular edge that
    /// [`Self::marks`] compares.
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

/// Whether a revolve takes sketch feature `feature`, bound to `stream`, as
/// its profile.
pub(super) fn is_revolve_profile(nodes: &[Node], node: &Node, stream: &SketchId) -> bool {
    nodes.iter().any(|candidate| match &candidate.role {
        Role::Revolve(Profile::Record(record)) => *record == node.native_ref,
        Role::Revolve(Profile::Sketch(sketch)) => sketch == stream,
        _ => false,
    })
}

/// Charges `sketch.marker-reading-dropped` for `marker`, the sketch the
/// marker records of `feature` give, which adds `addition` to the
/// profile-stream sketch `stream` bound to the feature and is not read
/// because one of its entities has no planar geometry. A pass that meets
/// the same sketch again charges nothing more.
pub(super) fn note_dropped_reading(
    marker: &SketchId,
    stream: &SketchId,
    feature: &FeatureId,
    addition: Addition,
    losses: &mut Vec<LossNote>,
) {
    let note = SldprtLossCode::SketchMarkerReadingDropped.note(format!(
        "sketch {marker}: the marker records of feature {feature} give this sketch, and the feature stays bound to profile-stream sketch {stream}; {}, but an entity of it has no planar geometry, so the sketch is not read",
        addition.text()
    ));
    if !losses
        .iter()
        .any(|loss| loss.code == note.code && loss.message == note.message)
    {
        losses.push(note);
    }
}

/// Charges `sketch.marker-reading-unbound` for each of the `unbound` marker
/// readings that no feature or configuration state binds, and
/// `sketch.second-reading` for each profile-stream sketch that no feature or
/// configuration state binds and whose loops repeat those of exactly one
/// sketch of its lane that a sketch feature binds and that no profile stream
/// gives.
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
            sketch.native_ref == stream.native_ref && same_loops(sketch, stream, &entities)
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

/// Whether the two sketches close the same number of loops and their loops,
/// ordered by length, have equal lengths within the linear resolution per
/// curve.
fn same_loops(left: &Sketch, right: &Sketch, entities: &EntityIndex<'_>) -> bool {
    let (Some(left), Some(right)) = (loop_lengths(left, entities), loop_lengths(right, entities))
    else {
        return false;
    };
    !left.is_empty()
        && left.len() == right.len()
        && left
            .iter()
            .zip(&right)
            .all(|((left, left_tolerance), (right, right_tolerance))| {
                (left - right).abs() <= left_tolerance + right_tolerance
            })
}

/// The length of each closed loop of `sketch` and its tolerance, ordered by
/// length, when every curve of every loop is a line, an arc or a circle.
fn loop_lengths(sketch: &Sketch, entities: &EntityIndex<'_>) -> Option<Vec<(f64, f64)>> {
    let mut loops = Vec::new();
    for profile in sketch.profiles.as_slice() {
        let mut length = 0.0;
        let mut tolerance = 0.0;
        for entity_use in profile {
            let entity = entities.0.get(&entity_use.entity)?;
            length += match *entity.geometry.definition() {
                SketchGeometryDefinition::Line { start, end } => {
                    let (start, end) = (start.get(), end.get());
                    (end.u - start.u).hypot(end.v - start.v)
                }
                SketchGeometryDefinition::Circle { radius, .. } => {
                    std::f64::consts::TAU * radius.get()
                }
                SketchGeometryDefinition::Arc {
                    radius,
                    start_angle,
                    end_angle,
                    ..
                } => {
                    let sweep =
                        (end_angle.get() - start_angle.get()).rem_euclid(std::f64::consts::TAU);
                    radius.get() * sweep
                }
                _ => return None,
            };
            tolerance += LINEAR_RESOLUTION_MM;
        }
        loops.push((length, tolerance));
    }
    loops.sort_by(|left, right| left.0.total_cmp(&right.0));
    Some(loops)
}

#[cfg(test)]
pub(super) mod tests;
