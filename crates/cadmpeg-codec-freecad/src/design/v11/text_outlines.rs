// SPDX-License-Identifier: Apache-2.0
//! The filled outlines of Draft texts and curves that an extrusion or a
//! revolution takes as its profile, as v11 planar sketches (§6.1).
//!
//! The document stores the values of the Draft object and the faces of its
//! outline. The faces are the stored result, so the sketch holds their curves
//! and one loop region per face. The font file of a text is not read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, PlanarCurve, SketchEntity, SketchLoop,
};
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::crossings::{PlanarSpans, MAX_PAIR_EVALS};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, EdgeId, LoopId, VertexId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::numeric::planar::{boxes_overlap, merged_bounds};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3};
use cadmpeg_ir::topology::{Body, Edge, Face, FaceBoundary, LoopBoundary, Sense, ShellMember};
use cadmpeg_ir::transform::Transform;

use super::{History, Source};
use crate::design::draft;
use crate::design::feature::ReadFeature;
use crate::design::operand::ReadProfile;
use crate::design::operation::ReadOperation;
use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::id_key;

// resource-cap: MAX_TEXT_FACES = 4
const MAX_TEXT_FACES: usize = 4096;
// resource-cap: MAX_TEXT_CURVES = 4
const MAX_TEXT_CURVES: usize = 65_536;

type Reason = &'static str;

#[derive(Debug)]
pub(super) struct Outline {
    pub(super) sketch: SketchId,
    pub(super) object: String,
    pub(super) frame: FrameValue,
    pub(super) status: EvaluationStatus,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) loops: Vec<SketchLoop>,
    regions: Vec<PickTarget>,
}

#[derive(Debug, Default)]
pub(super) struct TextOutlines {
    pub(super) outlines: BTreeMap<FeatureId, Outline>,
    profiles: BTreeMap<FeatureId, FeatureId>,
}

impl TextOutlines {
    pub(super) fn sketch(&self, feature: &FeatureId) -> Option<&SketchId> {
        self.outlines.get(feature).map(|outline| &outline.sketch)
    }

    pub(super) fn profile(&self, feature: &FeatureId) -> Option<&[PickTarget]> {
        let text = self.profiles.get(feature)?;
        self.outlines
            .get(text)
            .map(|outline| outline.regions.as_slice())
    }
}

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
        let in_body = consumer.kind.starts_with("PartDesign::");
        let taken = filled || (in_body && matches!(drawn, Drawn::Text | Drawn::Sprocket));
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
    let records = Records::of(ir);
    for (id, (text, drawn, consumers)) in uses {
        let shape = match shape(&records, text, drawn, source) {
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
            Drawn::Sprocket => FreecadLossCode::DesignSprocketOutlineAsCurves.note(format!(
                "Sprocket {object} is stated as the curves of its stored outline, which do not follow its stored values; the values are native options of the sketch"
            )),
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    Text,
    Curves,
    Sprocket,
}

fn unstated(text: &ReadFeature, drawn: Drawn, reason: Reason) -> LossNote {
    let (code, noun) = match drawn {
        Drawn::Text => (FreecadLossCode::DesignTextOutlineUnstated, "text"),
        Drawn::Curves => (FreecadLossCode::DesignDraftOutlineUnstated, "Draft object"),
        Drawn::Sprocket => (FreecadLossCode::DesignSprocketOutlineUnstated, "Sprocket"),
    };
    code.note(format!(
        "{noun} {} is the profile of a step, and its outline is not stated as a sketch: {reason}",
        text.object
    ))
}

fn drawn(feature: &ReadFeature, source: &Source<'_>) -> Option<Drawn> {
    if !matches!(
        feature.kind.as_str(),
        "Part::Part2DObjectPython" | "Part::FeaturePython"
    ) || !matches!(feature.operation, ReadOperation::Native(_))
    {
        return None;
    }
    let proxy = source.property(&feature.object, "Proxy")?;
    if feature.kind == "Part::Part2DObjectPython"
        && proxy.is_python_class("SprocketFeature", "Sprocket")
    {
        return Some(Drawn::Sprocket);
    }
    let class = draft::class(proxy)?;
    Some(match class {
        ("shapestring", Some("ShapeString")) => Drawn::Text,
        _ => Drawn::Curves,
    })
}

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

struct Records<'a> {
    linear: PositiveLength,
    localized: HashSet<&'a BodyId>,
    stored: TopologyRecords<'a>,
}

impl<'a> Records<'a> {
    fn of(ir: &'a CadIr) -> Self {
        Self {
            linear: ir.tolerances.linear,
            localized: crate::product::localized_bodies(
                &ir.model.product_definitions,
                &ir.model.occurrences,
            ),
            stored: TopologyRecords::new(&ir.geometry),
        }
    }

    fn tolerance<const N: usize>(&self, tolerances: [Option<PositiveLength>; N]) -> f64 {
        tolerances
            .into_iter()
            .map(|tolerance| tolerance.unwrap_or(self.linear).get())
            .fold(self.linear.get(), f64::max)
    }

    fn vertex(&self, id: &VertexId) -> Result<(FinitePoint3, Option<PositiveLength>), Reason> {
        let vertex = self.stored.vertices(id.as_str()).ok_or(MISSING)?;
        let point = self.stored.points(vertex.point.as_str()).ok_or(MISSING)?;
        Ok((point.position(), vertex.tolerance))
    }
}

const MISSING: Reason = "a record of its stored shape is not read";
const NOT_FACES: Reason = "its stored shape is not only filled faces";
const NOT_WIRES: Reason = "its stored shape is not only closed planar wires";
const OUT_OF_PLANE: Reason = "its stored shape is not in the plane of its placement";
const OPEN: Reason = "a loop of its stored shape is not closed";

struct Shape {
    frame: FrameValue,
    faces: Vec<Vec<Ring>>,
    curves: usize,
}

struct Ring {
    uses: Vec<Use>,
    corners: Vec<Point2>,
    spans: Vec<(PlanarSpans, bool)>,
    bounds: [Point2; 2],
    area: f64,
    tolerance: f64,
}

struct Use {
    curve: PlanarCurve,
    reversed: bool,
}

impl Ring {
    fn passes(&self, point: Point2, tolerance: f64) -> bool {
        self.spans
            .iter()
            .any(|(span, _)| span.passes(span.domain(), point, tolerance))
    }

    fn turned(&self, point: Point2) -> f64 {
        self.spans
            .iter()
            .map(|(span, reversed)| {
                let [lo, hi] = span.domain();
                if *reversed {
                    span.turned(hi, lo, point)
                } else {
                    span.turned(lo, hi, point)
                }
            })
            .sum::<f64>()
            .abs()
    }

    fn contains(&self, other: &Self) -> bool {
        if self.area <= other.area {
            return false;
        }
        let tolerance = self.tolerance.max(other.tolerance);
        if !boxes_overlap(self.bounds, other.bounds, tolerance) {
            return false;
        }
        let mut any_strictly_inside = false;
        for (span, _) in &other.spans {
            let mut nodes = Vec::new();
            for (outer_span, _) in &self.spans {
                if !boxes_overlap(span.bounds(), outer_span.bounds(), tolerance) {
                    continue;
                }
                let mut work = MAX_PAIR_EVALS;
                let Some(found) = span.crossings(None, outer_span, None, tolerance, &mut work)
                else {
                    return false;
                };
                nodes.extend(found);
            }
            let Some(params) = span.split_parameters(span.domain(), &nodes, tolerance) else {
                return false;
            };
            for pair in params.windows(2) {
                let mid = span.point_at(pair[0].midpoint(pair[1]));
                if self.passes(mid, tolerance) {
                    continue;
                }
                let winding = self.turned(mid);
                if !winding.is_finite() || winding <= PI {
                    return false;
                }
                any_strictly_inside = true;
            }
        }
        any_strictly_inside
    }
}

fn shape(
    records: &Records<'_>,
    text: &ReadFeature,
    drawn: Drawn,
    source: &Source<'_>,
) -> Result<Shape, Reason> {
    let placement = match source.property(&text.object, "Placement") {
        Some(property) => crate::placement::placement_matrix_unreported(property)
            .ok_or("its placement is not readable")?,
        None => FiniteFrame::default(),
    };
    let frame = super::frame_value(placement).ok_or("its placement is not readable")?;
    let mut faces = Vec::new();
    let mut used = BTreeSet::new();
    if drawn == Drawn::Sprocket {
        return sprocket_shape(records, text, placement, frame, &mut used);
    }
    for output in &text.outputs {
        let body = records.stored.bodies(output.as_str()).ok_or(MISSING)?;
        let first = faces.len();
        let shells = records.stored.children().complete_body_shells(output);
        for shell in shells.ok_or(MISSING)?.into_iter().flatten() {
            let shell = records.stored.shells(shell.as_str()).ok_or(MISSING)?;
            if !shell.members.is_empty() {
                return Err(NOT_FACES);
            }
            for face in records.stored.children().stated_shell_faces(&shell.id) {
                if faces.len() >= MAX_TEXT_FACES {
                    return Err("it has more faces than one sketch states");
                }
                faces.push(rings(records, face, &mut used)?);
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

fn sprocket_shape<'a>(
    records: &Records<'a>,
    text: &ReadFeature,
    placement: FiniteFrame,
    frame: FrameValue,
    used: &mut BTreeSet<&'a EdgeId>,
) -> Result<Shape, Reason> {
    let mut faces = Vec::new();
    for output in &text.outputs {
        let body = records.stored.bodies(output.as_str()).ok_or(MISSING)?;
        let mut body_edges = Vec::new();
        let shells = records.stored.children().complete_body_shells(output);
        for shell in shells.ok_or(MISSING)?.into_iter().flatten() {
            let shell = records.stored.shells(shell.as_str()).ok_or(MISSING)?;
            if !records
                .stored
                .children()
                .stated_shell_faces(&shell.id)
                .is_empty()
            {
                return Err(NOT_WIRES);
            }
            for member in &shell.members {
                let ShellMember::WireEdge { id } = member else {
                    return Err(NOT_WIRES);
                };
                let edge = records.stored.edges(id.as_str()).ok_or(MISSING)?;
                if !used.insert(&edge.id) {
                    return Err("two loops of its stored shape share a curve");
                }
                if used.len() > MAX_TEXT_CURVES {
                    return Err("it has more curves than one sketch states");
                }
                body_edges.push(edge);
            }
        }
        if body_edges.is_empty() {
            return Err(NOT_WIRES);
        }
        let mut body_rings = wire_rings(records, &body_edges)?;
        if faces.len() + body_rings.len() > MAX_TEXT_FACES {
            return Err("it has more loops than one sketch states");
        }
        if body_rings.len() > 1 {
            let outer_idx = outer(&body_rings)?;
            let outer_ring = body_rings.remove(outer_idx);
            body_rings.insert(0, outer_ring);
        }
        placed_alike(
            records,
            body,
            placement.transform(),
            std::slice::from_ref(&body_rings),
        )?;
        faces.push(body_rings);
    }
    if faces.is_empty() {
        return Err(NOT_WIRES);
    }
    Ok(Shape {
        frame,
        faces,
        curves: used.len(),
    })
}

fn wire_rings<'a>(records: &Records<'a>, edges: &[&'a Edge]) -> Result<Vec<Ring>, Reason> {
    struct WireEdge<'a> {
        edge: &'a Edge,
        start_id: &'a str,
        end_id: &'a str,
        from: End,
        to: End,
    }

    let mut list = Vec::with_capacity(edges.len());
    let mut adj = BTreeMap::<&'a str, Vec<usize>>::new();
    for (index, &edge) in edges.iter().enumerate() {
        let ends = edge.ends.as_ref().ok_or(OPEN)?;
        let from = records.vertex(&ends.start)?;
        let to = records.vertex(&ends.end)?;
        let start_id = ends.start.as_str();
        let end_id = ends.end.as_str();
        adj.entry(start_id).or_default().push(index);
        adj.entry(end_id).or_default().push(index);
        list.push(WireEdge {
            edge,
            start_id,
            end_id,
            from,
            to,
        });
    }
    if adj.values().any(|incident| incident.len() != 2) {
        return Err(OPEN);
    }

    let mut visited = vec![false; list.len()];
    let mut rings = Vec::new();
    for start_idx in 0..list.len() {
        if visited[start_idx] {
            continue;
        }
        let loop_start_id = list[start_idx].start_id;
        let loop_start_end = list[start_idx].from;
        let mut ring = Ring {
            uses: Vec::new(),
            corners: Vec::new(),
            low: Point2::new(f64::INFINITY, f64::INFINITY),
            high: Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        };
        let mut cur_idx = start_idx;
        let mut cur_start = loop_start_id;
        let mut prev_end: Option<End> = None;
        loop {
            if visited[cur_idx] {
                return Err(OPEN);
            }
            visited[cur_idx] = true;
            let info = &list[cur_idx];
            let reversed = if cur_start == info.start_id {
                false
            } else if cur_start == info.end_id {
                true
            } else {
                return Err(OPEN);
            };
            let (enters, leaves, next_id) = if reversed {
                (info.to, info.from, info.start_id)
            } else {
                (info.from, info.to, info.end_id)
            };
            if prev_end.is_some_and(|before| !joined(records, before, enters)) {
                return Err(OPEN);
            }
            prev_end = Some(leaves);
            let tolerance = records.tolerance([info.edge.tolerance, info.from.1, info.to.1]);
            let flat = |point: FinitePoint3| {
                if point.z.abs() > tolerance {
                    return Err(OUT_OF_PLANE);
                }
                FinitePoint2::new(Point2::new(point.x, point.y)).ok_or(OUT_OF_PLANE)
            };
            let corners = [flat(info.from.0)?, flat(info.to.0)?];
            let Drawing {
                curve: planar_curve,
                hull,
                against,
            } = curve(
                records,
                info.edge,
                [info.from.0, info.to.0],
                corners,
                tolerance,
                flat,
            )?;
            for point in &hull {
                ring.low = Point2::new(ring.low.u.min(point.u), ring.low.v.min(point.v));
                ring.high = Point2::new(ring.high.u.max(point.u), ring.high.v.max(point.v));
            }
            ring.corners.extend(corners.map(FinitePoint2::get));
            ring.uses.push(Use {
                curve: planar_curve,
                reversed: reversed != against,
            });
            if next_id == loop_start_id {
                if !joined(records, leaves, loop_start_end) {
                    return Err(OPEN);
                }
                break;
            }
            let next_idx = adj
                .get(next_id)
                .ok_or(OPEN)?
                .iter()
                .copied()
                .find(|&idx| idx != cur_idx && !visited[idx])
                .ok_or(OPEN)?;
            cur_idx = next_idx;
            cur_start = next_id;
        }
        rings.push(ring);
    }
    Ok(rings)
}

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

fn rings<'a>(
    records: &Records<'a>,
    face: &Face,
    used: &mut BTreeSet<&'a EdgeId>,
) -> Result<Vec<Ring>, Reason> {
    let surface = records
        .stored
        .surfaces(face.surface.as_str())
        .ok_or(MISSING)?;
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

fn outer(rings: &[Ring]) -> Result<usize, Reason> {
    Nesting::new(rings.len(), |outer, inner| {
        rings[outer].contains(&rings[inner])
    })
    .outermost()
    .ok_or("the outer loop of a face of its stored shape is not certain")
}

fn ring<'a>(
    records: &Records<'a>,
    face: &Face,
    plane: &PlaneSurface,
    id: &LoopId,
    used: &mut BTreeSet<&'a EdgeId>,
) -> Result<Ring, Reason> {
    let record = records.stored.loops(id.as_str()).ok_or(MISSING)?;
    let LoopBoundary::Ring(boundary) = &record.boundary else {
        return Err(OPEN);
    };
    let mut ring = Ring {
        uses: Vec::new(),
        corners: Vec::new(),
        spans: Vec::new(),
        bounds: [Point2::new(0.0, 0.0); 2],
        area: 0.0,
        tolerance: 0.0,
    };
    let mut joint = None;
    let mut start = None;
    for coedge in boundary.coedges() {
        let coedge = records.stored.coedges(coedge.as_str()).ok_or(MISSING)?;
        let edge = records.stored.edges(coedge.edge.as_str()).ok_or(MISSING)?;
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
        let Drawing { curve, against } =
            curve(records, edge, [from.0, to.0], corners, tolerance, flat)?;
        let reversed = coedge.sense == Sense::Reversed;
        let span = curve_spans(&curve).ok_or("a curve of its stored shape has no certain span")?;
        ring.spans.push((span, reversed != against));
        ring.tolerance = ring.tolerance.max(tolerance);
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
    ring.bounds = merged_bounds(ring.spans.iter().map(|(span, _)| span.bounds())).ok_or(OPEN)?;
    let about = ring
        .corners
        .first()
        .copied()
        .unwrap_or(Point2::new(0.0, 0.0));
    ring.area = ring
        .spans
        .iter()
        .map(|(span, reversed)| {
            let [lo, hi] = span.domain();
            if *reversed {
                span.doubled_area(hi, lo, about)
            } else {
                span.doubled_area(lo, hi, about)
            }
        })
        .sum::<f64>()
        .abs();
    match (joint, start) {
        (Some(end), Some(start)) if joined(records, end, start) => Ok(ring),
        _ => Err(OPEN),
    }
}

type End = (FinitePoint3, Option<PositiveLength>);

fn joined(records: &Records<'_>, a: End, b: End) -> bool {
    a.0.distance(b.0.get()) <= records.tolerance([a.1, b.1])
}

struct Drawing {
    curve: PlanarCurve,
    against: bool,
}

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
    let carrier = records.stored.curves(carrier.as_str()).ok_or(MISSING)?;
    let range = edge.param_range().ok_or(UNBOUNDED)?.get();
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
                against: false,
            })
        }
        Some(SolvedCurveGeometry::Circle(circle)) => {
            let center = flat(circle.center())?;
            let radius = circle.radius();
            let x = *circle.frame().reference().as_raw();
            let y = *circle.frame().binormal().as_raw();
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
            let against = circle.frame().axis().as_raw().z < 0.0;
            let [first, last] = range;
            let turn = last - first;
            let whole = ends[0].distance(ends[1].get()) <= tolerance;
            let curve = if whole && (turn - TAU).abs() <= crate::native::FULL_TURN_RAD {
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
            Ok(Drawing { curve, against })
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

fn curve_spans(curve: &PlanarCurve) -> Option<PlanarSpans> {
    match curve {
        PlanarCurve::Line { start, end } => PlanarSpans::of_line(start.get(), end.get()),
        PlanarCurve::Circle { center, radius } => {
            let (center, radius) = (center.get(), radius.get());
            PlanarSpans::of_ellipse(center, [0.0, TAU], |angle| on_circle(center, radius, angle))
        }
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let (center, radius) = (center.get(), radius.get());
            PlanarSpans::of_ellipse(center, [start.get(), end.get()], |angle| {
                on_circle(center, radius, angle)
            })
        }
        PlanarCurve::Nurbs(curve) => PlanarSpans::build(curve),
        _ => None,
    }
}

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
        against: false,
    })
}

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
                    reversed: Some(reversed),
                    ..BoundaryUse::new(entity.clone())
                });
                entities.push(SketchEntity {
                    construction: Some(false),
                    ..SketchEntity::new(entity, sketch.clone(), EntityDefinition::Free(curve))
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
