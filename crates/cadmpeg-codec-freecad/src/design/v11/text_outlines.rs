// SPDX-License-Identifier: Apache-2.0
//! The filled outlines of Draft texts and curves that an extrusion or a
//! revolution takes as its profile, as v11 planar sketches (§6.1).
//!
//! The document stores the values of the Draft object and the faces of its
//! outline. The faces are the stored result, so the sketch holds their curves
//! and one loop region per face. The font file of a text is not read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, PlanarCurve, SketchEntity, SketchLoop,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, LoopId, PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::topology::{
    Body, Coedge, Edge, Face, FaceBoundary, Loop, LoopBoundary, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3};

use super::{History, Source};
use crate::design::feature::ReadFeature;
use crate::design::operand::ReadProfile;
use crate::design::operation::ReadOperation;
use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::id_key;

/// The faces of one text that a sketch states.
// resource-cap: MAX_TEXT_FACES = 4
const MAX_TEXT_FACES: usize = 4096;
/// The curves of one text that a sketch states.
// resource-cap: MAX_TEXT_CURVES = 4
const MAX_TEXT_CURVES: usize = 65_536;

/// How far the parameter range of a whole circle can be from a full turn.
const ROUND: f64 = 1e-9;

/// Why a text outline is not stated.
type Reason = &'static str;

/// One text outline as the sketch it states.
#[derive(Debug)]
pub(super) struct Outline {
    pub(super) sketch: SketchId,
    /// The text object's id.
    pub(super) object: String,
    /// The frame the text's placement stores.
    pub(super) frame: FrameValue,
    pub(super) status: EvaluationStatus,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) loops: Vec<SketchLoop>,
    /// One loop region per face, in stored order.
    regions: Vec<PickTarget>,
}

/// The text outlines a document states, and the features that use them.
#[derive(Debug, Default)]
pub(super) struct TextOutlines {
    /// Each outline, by the feature of its text.
    pub(super) outlines: BTreeMap<FeatureId, Outline>,
    /// The text whose outline is the whole profile of each feature.
    profiles: BTreeMap<FeatureId, FeatureId>,
}

impl TextOutlines {
    /// The sketch of the text `feature`.
    pub(super) fn sketch(&self, feature: &FeatureId) -> Option<&SketchId> {
        self.outlines.get(feature).map(|outline| &outline.sketch)
    }

    /// The regions that are the profile of `feature`.
    pub(super) fn profile(&self, feature: &FeatureId) -> Option<&[PickTarget]> {
        let text = self.profiles.get(feature)?;
        self.outlines
            .get(text)
            .map(|outline| outline.regions.as_slice())
    }
}

/// Read the outline of each Draft object of `history` that an extrusion or a
/// revolution takes whole as its profile. An object whose stored faces do not
/// make such an outline has a loss that names the reason, and keeps its native
/// kind.
///
/// # Errors
///
/// A resource refusal, or an identity that is not admitted.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    source: &Source<'_>,
    history: &History<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<TextOutlines, CodecError> {
    let texts = history
        .features
        .values()
        .copied()
        .filter_map(|feature| {
            let drawn = drawn(feature, source)?;
            Some((feature.object.as_str(), (feature, drawn)))
        })
        .collect::<HashMap<_, _>>();
    let mut out = TextOutlines::default();
    if texts.is_empty() {
        return Ok(out);
    }
    let positions = history
        .bodies
        .iter()
        .enumerate()
        .flat_map(|(body, tree)| {
            tree.members
                .iter()
                .enumerate()
                .map(move |(member, feature)| (feature, (body, member)))
        })
        .collect::<HashMap<_, _>>();
    let mut uses = BTreeMap::<&FeatureId, (&ReadFeature, Drawn, Vec<&FeatureId>)>::new();
    for consumer in history.features.values().copied() {
        let Some((object, filled)) = profile_object(consumer, source) else {
            continue;
        };
        let Some((text, drawn)) = texts.get(object).copied() else {
            continue;
        };
        // The profile of curves with no face is the result of their object. The
        // whole of a text in a Body is always read as an outline.
        let in_body = consumer.kind.starts_with("PartDesign::");
        let taken = filled || (in_body && drawn == Drawn::Text);
        if !taken {
            continue;
        }
        let precedes = match (positions.get(&text.id), positions.get(&consumer.id)) {
            (Some((home, at)), Some((body, index))) => home == body && at < index,
            (None, None) => !in_body && text.ordinal < consumer.ordinal,
            _ => false,
        };
        if precedes {
            uses.entry(&text.id)
                .or_insert_with(|| (text, drawn, Vec::new()))
                .2
                .push(&consumer.id);
        } else {
            losses.push(unstated(
                text,
                drawn,
                if in_body {
                    "the step that uses it does not follow it in one Body"
                } else {
                    "the step that uses it does not follow it outside a Body"
                },
            ));
        }
    }
    if uses.is_empty() {
        return Ok(out);
    }
    let records = Records::of(ir, uses.values().flat_map(|(text, ..)| &text.outputs));
    for (id, (text, drawn, consumers)) in uses {
        let shape = match shape(&records, text, source) {
            Ok(shape) => shape,
            Err(reason) => {
                losses.push(unstated(text, drawn, reason));
                continue;
            }
        };
        ctx.charge_entities(
            u64_from_index(shape.curves),
            "state a FreeCAD text outline as a sketch",
        )?;
        out.outlines
            .insert(id.clone(), outline(text, shape, source)?);
        out.profiles.extend(
            consumers
                .into_iter()
                .map(|consumer| (consumer.clone(), id.clone())),
        );
        let object = &text.object;
        losses.push(match drawn {
            Drawn::Text => FreecadLossCode::DesignTextOutlineAsCurves.note(format!(
                "text {object} is stated as the curves of its stored outline and is not editable as text; its stored values are native options of the sketch"
            )),
            Drawn::Curves => FreecadLossCode::DesignDraftOutlineAsCurves.note(format!(
                "Draft object {object} is stated as the curves of its stored outline, which do not follow its stored values; the values are native options of the sketch"
            )),
        });
    }
    Ok(out)
}

/// What a Draft object draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    /// A `ShapeString`.
    Text,
    /// An object of another class, such as a rectangle.
    Curves,
}

fn unstated(text: &ReadFeature, drawn: Drawn, reason: Reason) -> LossNote {
    let (code, noun) = match drawn {
        Drawn::Text => (FreecadLossCode::DesignTextOutlineUnstated, "text"),
        Drawn::Curves => (FreecadLossCode::DesignDraftOutlineUnstated, "Draft object"),
    };
    code.note(format!(
        "{noun} {} is the profile of a step, and its outline is not stated as a sketch: {reason}",
        text.object
    ))
}

/// What the Draft object of `feature` draws in its plane, as its stored Proxy
/// names it. `None` where it is no such object.
fn drawn(feature: &ReadFeature, source: &Source<'_>) -> Option<Drawn> {
    if !matches!(
        feature.kind.as_str(),
        "Part::Part2DObjectPython" | "Part::FeaturePython"
    ) || !matches!(feature.operation, ReadOperation::Native(_))
    {
        return None;
    }
    source
        .property(&feature.object, "Proxy")
        .filter(|proxy| proxy.type_name == "App::PropertyPythonObject")?
        .values()
        .iter()
        .find_map(|value| {
            let attribute = |name| value.attributes.get(name).map(String::as_str);
            let module = attribute("module")?.strip_prefix("draftobjects.")?;
            Some(match (module, attribute("class")) {
                ("shapestring", Some("ShapeString")) => Drawn::Text,
                _ => Drawn::Curves,
            })
        })
}

/// The one object that an extrusion or a revolution takes whole as its
/// profile, where no sketch is read from the link, and whether the link has no
/// typed profile at all.
fn profile_object<'a>(feature: &ReadFeature, source: &Source<'a>) -> Option<(&'a str, bool)> {
    let carrier = match feature.kind.as_str() {
        "Part::Extrusion" => "Base",
        "Part::Revolution" => "Source",
        kind if kind.starts_with("PartDesign::") => "Profile",
        _ => return None,
    };
    let profile = match &feature.operation {
        ReadOperation::Extrude(extrude) => &extrude.profile,
        ReadOperation::Revolve(revolve) => revolve.profile.as_ref()?,
        _ => return None,
    };
    let filled = match profile {
        ReadProfile::Native(_) => true,
        ReadProfile::Feature(_) => false,
        _ => return None,
    };
    let [Some(link)] = source.property(&feature.object, carrier)?.links() else {
        return None;
    };
    (link.document().is_none() && link.subelements().iter().all(String::is_empty))
        .then(|| link.object())
        .flatten()
        .map(|object| (object, filled))
}

/// The records of the current geometry that the texts' shapes consist of.
struct Records<'a> {
    linear: PositiveLength,
    /// The bodies whose placement their occurrences hold.
    localized: HashSet<&'a BodyId>,
    bodies: HashMap<&'a BodyId, &'a Body>,
    regions: HashMap<&'a BodyId, Vec<&'a Region>>,
    shells: HashMap<&'a RegionId, Vec<&'a Shell>>,
    faces: HashMap<&'a ShellId, Vec<&'a Face>>,
    loops: HashMap<&'a LoopId, &'a Loop>,
    coedges: HashMap<&'a CoedgeId, &'a Coedge>,
    edges: HashMap<&'a EdgeId, &'a Edge>,
    vertices: HashMap<&'a VertexId, &'a Vertex>,
    points: HashMap<&'a PointId, &'a Point>,
    surfaces: HashMap<&'a SurfaceId, &'a Surface>,
    curves: HashMap<&'a CurveId, &'a Curve>,
}

impl<'a> Records<'a> {
    fn of<'o>(ir: &'a CadIr, outputs: impl Iterator<Item = &'o BodyId>) -> Self {
        let geometry = &ir.geometry;
        let outputs = outputs.collect::<HashSet<_>>();
        let bodies = geometry
            .bodies
            .iter()
            .filter(|body| outputs.contains(&body.id))
            .map(|body| (&body.id, body))
            .collect::<HashMap<_, _>>();
        let mut regions = HashMap::<_, Vec<_>>::new();
        let mut region_ids = HashSet::new();
        for region in &geometry.regions {
            if bodies.contains_key(&region.body) {
                region_ids.insert(&region.id);
                regions.entry(&region.body).or_default().push(region);
            }
        }
        let mut shells = HashMap::<_, Vec<_>>::new();
        let mut shell_ids = HashSet::new();
        for shell in &geometry.shells {
            if region_ids.contains(&shell.region) {
                shell_ids.insert(&shell.id);
                shells.entry(&shell.region).or_default().push(shell);
            }
        }
        let mut faces = HashMap::<_, Vec<_>>::new();
        let mut face_ids = HashSet::new();
        let mut surface_ids = HashSet::new();
        for face in &geometry.faces {
            if shell_ids.contains(&face.shell) {
                face_ids.insert(&face.id);
                surface_ids.insert(&face.surface);
                faces.entry(&face.shell).or_default().push(face);
            }
        }
        let loops = geometry
            .loops
            .iter()
            .filter(|record| face_ids.contains(&record.face))
            .map(|record| (&record.id, record))
            .collect::<HashMap<_, _>>();
        let coedges = geometry
            .coedges
            .iter()
            .filter(|coedge| loops.contains_key(&coedge.owner_loop))
            .map(|coedge| (&coedge.id, coedge))
            .collect::<HashMap<_, _>>();
        let edge_ids = coedges
            .values()
            .map(|coedge| &coedge.edge)
            .collect::<HashSet<_>>();
        let edges = geometry
            .edges
            .iter()
            .filter(|edge| edge_ids.contains(&edge.id))
            .map(|edge| (&edge.id, edge))
            .collect::<HashMap<_, _>>();
        let curve_ids = edges
            .values()
            .filter_map(|edge| edge.curve())
            .collect::<HashSet<_>>();
        let vertex_ids = edges
            .values()
            .flat_map(|edge| [edge.start(), edge.end()])
            .flatten()
            .collect::<HashSet<_>>();
        let vertices = geometry
            .vertices
            .iter()
            .filter(|vertex| vertex_ids.contains(&vertex.id))
            .map(|vertex| (&vertex.id, vertex))
            .collect::<HashMap<_, _>>();
        let point_ids = vertices
            .values()
            .map(|vertex| &vertex.point)
            .collect::<HashSet<_>>();
        Self {
            linear: ir.tolerances.linear,
            localized: crate::product::localized_bodies(
                &ir.model.product_definitions,
                &ir.model.occurrences,
            ),
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points: geometry
                .points
                .iter()
                .filter(|point| point_ids.contains(&point.id))
                .map(|point| (&point.id, point))
                .collect(),
            surfaces: geometry
                .surfaces
                .iter()
                .filter(|surface| surface_ids.contains(&surface.id))
                .map(|surface| (&surface.id, surface))
                .collect(),
            curves: geometry
                .curves
                .iter()
                .filter(|curve| curve_ids.contains(&curve.id))
                .map(|curve| (&curve.id, curve))
                .collect(),
        }
    }

    /// The largest of `tolerances`, where one that is absent is the
    /// document's own.
    fn tolerance<const N: usize>(&self, tolerances: [Option<PositiveLength>; N]) -> f64 {
        tolerances
            .into_iter()
            .map(|tolerance| tolerance.unwrap_or(self.linear).get())
            .fold(self.linear.get(), f64::max)
    }

    /// The position of the vertex `id`, and its tolerance.
    fn vertex(&self, id: &VertexId) -> Result<(FinitePoint3, Option<PositiveLength>), Reason> {
        let vertex = self.vertices.get(id).ok_or(MISSING)?;
        let point = self.points.get(&vertex.point).ok_or(MISSING)?;
        Ok((point.position(), vertex.tolerance))
    }
}

const MISSING: Reason = "a record of its stored shape is not read";
const NOT_FACES: Reason = "its stored shape is not only filled faces";
const OUT_OF_PLANE: Reason = "its stored shape is not in the plane of its placement";
const OPEN: Reason = "a loop of its stored shape is not closed";

/// The faces of one text.
struct Shape {
    frame: FrameValue,
    faces: Vec<Vec<Ring>>,
    curves: usize,
}

/// One closed loop of a face.
struct Ring {
    uses: Vec<Use>,
    /// Points on the loop.
    corners: Vec<Point2>,
    /// A box that holds the loop.
    low: Point2,
    high: Point2,
}

/// One curve of a loop, in its own direction.
struct Use {
    curve: PlanarCurve,
    reversed: bool,
}

impl Ring {
    /// Whether a point on `other` is outside the box that holds this loop, so
    /// that this loop does not go round `other`.
    fn leaves_out(&self, other: &Self) -> bool {
        other.corners.iter().any(|corner| {
            corner.u < self.low.u
                || corner.u > self.high.u
                || corner.v < self.low.v
                || corner.v > self.high.v
        })
    }
}

fn shape(records: &Records<'_>, text: &ReadFeature, source: &Source<'_>) -> Result<Shape, Reason> {
    let placement = match source.property(&text.object, "Placement") {
        Some(property) => crate::placement::placement_matrix_unreported(property)
            .ok_or("its placement is not readable")?,
        None => FiniteFrame::default(),
    };
    let frame = super::frame_value(placement).ok_or("its placement is not readable")?;
    let mut faces = Vec::new();
    let mut used = BTreeSet::new();
    for output in &text.outputs {
        let body = records.bodies.get(output).ok_or(MISSING)?;
        if body.unstated.is_some() {
            return Err(MISSING);
        }
        let first = faces.len();
        for region in records.regions.get(output).into_iter().flatten() {
            if region.unstated.is_some() {
                return Err(MISSING);
            }
            for shell in records.shells.get(&region.id).into_iter().flatten() {
                if shell.unstated.is_some() {
                    return Err(MISSING);
                }
                if !shell.members.is_empty() {
                    return Err(NOT_FACES);
                }
                for face in records.faces.get(&shell.id).into_iter().flatten() {
                    if faces.len() >= MAX_TEXT_FACES {
                        return Err("it has more faces than one sketch states");
                    }
                    faces.push(rings(records, face, &mut used)?);
                }
            }
        }
        placed_alike(
            records,
            body,
            placement.transform(),
            faces.get(first..).unwrap_or_default(),
        )?;
    }
    if faces.is_empty() {
        return Err(NOT_FACES);
    }
    Ok(Shape {
        frame,
        faces,
        curves: used.len(),
    })
}

/// Whether the stored location of `body` puts `faces` where the text's
/// `placement` does. Where an occurrence places the body, the body holds no
/// location.
fn placed_alike(
    records: &Records<'_>,
    body: &Body,
    placement: Transform,
    faces: &[Vec<Ring>],
) -> Result<(), Reason> {
    const APART: Reason = "its stored shape is not at its placement";
    if body.transform.is_none() && records.localized.contains(&body.id) {
        return Ok(());
    }
    let location = body.transform.unwrap_or_else(Transform::identity);
    for corner in faces.iter().flatten().flat_map(|ring| &ring.corners) {
        let point = Point3::new(corner.u, corner.v, 0.0);
        let apart = location
            .apply_point(point)
            .zip(placement.apply_point(point))
            .is_none_or(|(a, b)| a.distance(b.get()) > records.linear.get());
        if apart {
            return Err(APART);
        }
    }
    Ok(())
}

/// The loops of `face`, the outer loop first. `used` holds the edges that the
/// text's loops use.
fn rings<'a>(
    records: &Records<'a>,
    face: &Face,
    used: &mut BTreeSet<&'a EdgeId>,
) -> Result<Vec<Ring>, Reason> {
    let surface = records.surfaces.get(&face.surface).ok_or(MISSING)?;
    let shown = surface
        .geometry
        .solved()
        .and_then(SolvedSurfaceGeometry::flattened);
    let Some(SolvedSurfaceGeometry::Plane(plane)) = shown.as_deref() else {
        return Err("a face of its stored shape is not flat");
    };
    let boundary = face.loops.boundary().ok_or(MISSING)?;
    let mut rings = boundary
        .iter()
        .map(|id| ring(records, face, plane, id, used))
        .collect::<Result<Vec<_>, _>>()?;
    if matches!(boundary, FaceBoundary::Unspecified(_)) {
        let outer = outer(&rings)?;
        let outer = rings.remove(outer);
        rings.insert(0, outer);
    }
    Ok(rings)
}

/// The index of the outer loop of a face whose source does not name it. The
/// outer loop goes round every other loop of the face, so it is the only loop
/// that no other loop reaches out of.
fn outer(rings: &[Ring]) -> Result<usize, Reason> {
    let mut candidates = rings.iter().enumerate().filter(|(index, ring)| {
        !rings
            .iter()
            .enumerate()
            .any(|(other, reaching)| other != *index && ring.leaves_out(reaching))
    });
    match (candidates.next(), candidates.next()) {
        (Some((index, _)), None) => Ok(index),
        _ => Err("the outer loop of a face of its stored shape is not certain"),
    }
}

fn ring<'a>(
    records: &Records<'a>,
    face: &Face,
    plane: &PlaneSurface,
    id: &LoopId,
    used: &mut BTreeSet<&'a EdgeId>,
) -> Result<Ring, Reason> {
    let record = records.loops.get(id).ok_or(MISSING)?;
    let LoopBoundary::Ring(boundary) = &record.boundary else {
        return Err(OPEN);
    };
    let mut ring = Ring {
        uses: Vec::new(),
        corners: Vec::new(),
        low: Point2::new(f64::INFINITY, f64::INFINITY),
        high: Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    // The end of the use before, and the start of the first use.
    let mut joint = None;
    let mut start = None;
    for coedge in boundary.coedges() {
        let coedge = records.coedges.get(coedge).ok_or(MISSING)?;
        let edge = *records.edges.get(&coedge.edge).ok_or(MISSING)?;
        if !used.insert(&edge.id) {
            return Err("two loops of its stored shape share a curve");
        }
        if used.len() > MAX_TEXT_CURVES {
            return Err("it has more curves than one sketch states");
        }
        let ends = edge.ends.as_ref().ok_or(OPEN)?;
        let from = records.vertex(&ends.start)?;
        let to = records.vertex(&ends.end)?;
        let tolerance = records.tolerance([face.tolerance, edge.tolerance, from.1, to.1]);
        let flat = |point: FinitePoint3| {
            let origin = plane.origin();
            let away = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z)
                .dot(Vector3::from(*plane.frame().axis()));
            if point.z.abs() > tolerance || away.abs() > tolerance {
                return Err(OUT_OF_PLANE);
            }
            FinitePoint2::new(Point2::new(point.x, point.y)).ok_or(OUT_OF_PLANE)
        };
        let corners = [flat(from.0)?, flat(to.0)?];
        let Drawing {
            curve,
            hull,
            against,
        } = curve(records, edge, [from.0, to.0], corners, tolerance, flat)?;
        for point in &hull {
            ring.low = Point2::new(ring.low.u.min(point.u), ring.low.v.min(point.v));
            ring.high = Point2::new(ring.high.u.max(point.u), ring.high.v.max(point.v));
        }
        let reversed = coedge.sense == Sense::Reversed;
        let (enters, leaves) = if reversed { (to, from) } else { (from, to) };
        if joint.is_some_and(|before| !joined(records, before, enters)) {
            return Err(OPEN);
        }
        start.get_or_insert(enters);
        joint = Some(leaves);
        ring.corners.extend(corners.map(FinitePoint2::get));
        ring.uses.push(Use {
            curve,
            reversed: reversed != against,
        });
    }
    match (joint, start) {
        (Some(end), Some(start)) if joined(records, end, start) => Ok(ring),
        _ => Err(OPEN),
    }
}

type End = (FinitePoint3, Option<PositiveLength>);

fn joined(records: &Records<'_>, a: End, b: End) -> bool {
    a.0.distance(b.0.get()) <= records.tolerance([a.1, b.1])
}

/// A curve of the sketch.
struct Drawing {
    curve: PlanarCurve,
    /// Points whose box holds the curve.
    hull: Vec<FinitePoint2>,
    /// Whether the curve is against the direction of its edge.
    against: bool,
}

/// The planar curve of `edge` between its vertices `ends`, which are `corners`
/// in the sketch.
fn curve(
    records: &Records<'_>,
    edge: &Edge,
    ends: [FinitePoint3; 2],
    corners: [FinitePoint2; 2],
    tolerance: f64,
    flat: impl Fn(FinitePoint3) -> Result<FinitePoint2, Reason>,
) -> Result<Drawing, Reason> {
    const UNBOUNDED: Reason = "a curve of its stored shape has no stated ends";
    const APART: Reason = "a curve of its stored shape does not end on its corners";
    let carrier = edge.curve().ok_or(UNBOUNDED)?;
    let carrier = records.curves.get(carrier).ok_or(MISSING)?;
    let range = edge.param_range().ok_or(UNBOUNDED)?.get();
    // A distance that is not a number is not within the tolerance.
    let meets = |points: [Point3; 2]| {
        points
            .into_iter()
            .zip(ends)
            .all(|(point, end)| end.distance(point) <= tolerance)
    };
    match carrier
        .geometry
        .solved()
        .and_then(SolvedCurveGeometry::flattened)
        .as_deref()
    {
        Some(SolvedCurveGeometry::Line(line)) => {
            let (origin, direction) = (line.origin(), Vector3::from(line.direction()));
            if !meets(range.map(|parameter| {
                Point3::new(
                    origin.x + parameter * direction.x,
                    origin.y + parameter * direction.y,
                    origin.z + parameter * direction.z,
                )
            })) {
                return Err(APART);
            }
            if ends[0].distance(ends[1].get()) <= tolerance {
                return Err("a line of its stored shape has no length");
            }
            let [start, end] = corners;
            Ok(Drawing {
                curve: PlanarCurve::Line { start, end },
                hull: corners.to_vec(),
                against: false,
            })
        }
        Some(SolvedCurveGeometry::Circle(circle)) => {
            let center = flat(circle.center())?;
            let radius = circle.radius();
            let x = *circle.frame().reference().as_raw();
            let y = *circle.frame().binormal().as_raw();
            // The deviation of the far side of the circle from the plane.
            if (x.z.abs() + y.z.abs()) * radius.get() > tolerance {
                return Err(OUT_OF_PLANE);
            }
            if !meets(range.map(|parameter| {
                let (sin, cos) = parameter.portable_sin_cos();
                circle
                    .center()
                    .get()
                    .translated(x.scale(cos) + y.scale(sin), radius.get())
            })) {
                return Err(APART);
            }
            let hull = [-1.0, 1.0]
                .map(|side| {
                    let reach = side * radius.get();
                    FinitePoint2::new(Point2::new(center.u + reach, center.v + reach))
                        .ok_or(OUT_OF_PLANE)
                })
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?;
            let against = circle.frame().axis().as_raw().z < 0.0;
            let [first, last] = range;
            let turn = last - first;
            let whole = ends[0].distance(ends[1].get()) <= tolerance;
            let curve = if whole && (turn - TAU).abs() <= ROUND {
                PlanarCurve::Circle { center, radius }
            } else if whole || !(0.0..TAU).contains(&turn) {
                return Err("an arc of its stored shape has no certain length");
            } else {
                let zero = x.y.portable_atan2(x.x);
                let [start, end] = if against {
                    [zero - last, zero - first]
                } else {
                    [zero + first, zero + last]
                };
                PlanarCurve::Arc {
                    center,
                    radius,
                    start: Angle::new(start).ok_or(OUT_OF_PLANE)?,
                    end: Angle::new(end).ok_or(OUT_OF_PLANE)?,
                }
            };
            Ok(Drawing {
                curve,
                hull,
                against,
            })
        }
        Some(SolvedCurveGeometry::Nurbs(spline)) => {
            let poles = spline.control_points();
            let (true, [first, .., last]) = (is_whole(spline, range), poles.as_slice()) else {
                return Err("a spline of its stored shape is not used from end to end");
            };
            if !meets([first.get(), last.get()]) {
                return Err(APART);
            }
            planar_spline(spline, flat)
        }
        _ => Err("a curve of its stored shape is not a line, a circle, or a spline"),
    }
}

/// Whether `range` is the whole of `spline`, and the spline starts at its
/// first pole and ends at its last.
fn is_whole(spline: &NurbsCurve, range: [f64; 2]) -> bool {
    let knots = spline.knots().as_slice();
    let Some(order) = usize::try_from(spline.degree())
        .ok()
        .and_then(|degree| degree.checked_add(1))
    else {
        return false;
    };
    let [first, last] = range;
    !spline.periodic()
        && first < last
        && knots
            .get(..order)
            .is_some_and(|knots| knots.iter().all(|knot| *knot == first))
        && knots
            .len()
            .checked_sub(order)
            .and_then(|start| knots.get(start..))
            .is_some_and(|knots| knots.iter().all(|knot| *knot == last))
}

/// `spline` in the sketch, with its poles as the hull.
fn planar_spline(
    spline: &NurbsCurve,
    flat: impl Fn(FinitePoint3) -> Result<FinitePoint2, Reason>,
) -> Result<Drawing, Reason> {
    const UNSTATED: Reason = "a spline of its stored shape has no planar form";
    let hull = spline
        .control_points()
        .into_iter()
        .map(flat)
        .collect::<Result<Vec<_>, _>>()?;
    let poles = match spline.pole_rows() {
        NurbsPoles3::Polynomial { .. } => PcurveNurbsPoles::Polynomial {
            points: hull.clone(),
        },
        NurbsPoles3::Rational { points } => PcurveNurbsPoles::Rational {
            points: points
                .iter()
                .zip(&hull)
                .map(|(pole, point)| {
                    // The box of the poles holds the curve only where each
                    // weight is positive.
                    (pole.weight.get() > 0.0)
                        .then_some(WeightedPole2 {
                            point: *point,
                            weight: pole.weight,
                        })
                        .ok_or(UNSTATED)
                })
                .collect::<Result<_, _>>()?,
        },
    };
    let curve = PcurveNurbs::new(spline.degree(), spline.knots().clone(), poles, false)
        .map_err(|_| UNSTATED)?;
    Ok(Drawing {
        curve: PlanarCurve::Nurbs(curve),
        hull,
        against: false,
    })
}

/// The sketch of `text` that `shape` states.
fn outline(text: &ReadFeature, shape: Shape, source: &Source<'_>) -> Result<Outline, CodecError> {
    let key = id_key(&text.object);
    let sketch =
        SketchId::mint(format!("fcstd:design:sketch#{key}")).map_err(CodecError::malformed)?;
    let mut entities = Vec::with_capacity(shape.curves);
    let mut loops = Vec::new();
    let mut regions = Vec::with_capacity(shape.faces.len());
    for face in shape.faces {
        let mut indices = Vec::with_capacity(face.len());
        for ring in face {
            indices.push(u32::try_from(loops.len()).map_err(CodecError::malformed)?);
            let mut boundary = Vec::with_capacity(ring.uses.len());
            for Use { curve, reversed } in ring.uses {
                let entity = SketchEntityId::mint(format!(
                    "fcstd:design:sketch-entity#{key}:outline-{}",
                    entities.len()
                ))
                .map_err(CodecError::malformed)?;
                boundary.push(BoundaryUse {
                    entity: entity.clone(),
                    fragment: None,
                    reversed: Some(reversed),
                });
                entities.push(SketchEntity {
                    id: entity,
                    sketch: sketch.clone(),
                    definition: EntityDefinition::Free(curve),
                    roles: Vec::new(),
                    construction: Some(false),
                    centerline: None,
                    native: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                    native_ref: None,
                });
            }
            loops.push(SketchLoop::Boundary(boundary));
        }
        let mut indices = indices.into_iter();
        if let Some(outer) = indices.next() {
            regions.push(PickTarget::SketchLoopRegion {
                sketch: sketch.clone(),
                outer,
                holes: indices.collect(),
            });
        }
    }
    Ok(Outline {
        sketch,
        object: text.object.clone(),
        frame: shape.frame,
        status: source.status(&text.object),
        entities,
        loops,
        regions,
    })
}
