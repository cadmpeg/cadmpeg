// SPDX-License-Identifier: Apache-2.0
//! Exact restatements that let the writer encode a document in IGES entities.

use super::rational_support::{
    face_sides, pcurve_ends, runs_backward, v_periodic, winding, LoopSpan,
};
use super::records::use_allowance;
use super::{coedge_nurbs, edge_carrier, edge_span, reverse_nurbs, TopologyIndex};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, PcurveId, SurfaceId};
use cadmpeg_ir::math::period::whole_periods;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint2, FiniteVector};
use cadmpeg_ir::topology::{Coedge, Face, LoopBoundaryRole, PcurveUse, Sense};
use cadmpeg_ir::CadIr;
use cadmpeg_lower::parameter_line::ParameterLine;
use cadmpeg_lower::revolved_trace::revolved_trace;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

/// The document with a parameter curve for each coedge on an `admitted`
/// support that Type 144, a Type 143 whose loops already carry parameter
/// curves, or a rational restatement of the support requires. On a plane
/// each computed curve is the image of the edge curve under the plane's
/// inverse frame. On a cylinder, cone, sphere or torus each computed curve is
/// the exact parameter line of an edge line or circle that lies on one
/// parameter line of the support, or else a trace of the edge within its
/// tolerance. Where the next coedge starts at another parameter of the same
/// pole or apex, the parameter line along that pole follows, also after a
/// stated curve. A stated curve keeps its place.
pub(super) fn state_pcurves<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    admitted: impl Fn(&str) -> bool,
) -> Result<(Cow<'ir, CadIr>, Vec<cadmpeg_ir::report::loss::LossNote>), CodecError> {
    if ir
        .geometry
        .coedges
        .iter()
        .all(|coedge| !coedge.pcurves.is_empty())
    {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let index = TopologyIndex::new(ir);
    let ends = pcurve_ends(ctx, ir)?;
    let mut computed = Vec::new();
    let mut losses = Vec::new();
    for face in ir
        .geometry
        .faces
        .iter()
        .filter(|face| admitted(face.surface.as_str()))
    {
        let Some(surface) = index.records.surfaces(face.surface.as_str()) else {
            continue;
        };
        let Some(loops) = face
            .loops
            .stated()
            .map(|loop_id| index.records.loops(loop_id.as_str()))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let Some(coedges) = loops
            .iter()
            .flat_map(|loop_| loop_.coedges())
            .map(|coedge_id| index.records.coedges(coedge_id.as_str()))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let trimmed = loops
            .iter()
            .any(|loop_| face.loop_role(&loop_.id) != LoopBoundaryRole::Unspecified);
        let unstated = coedges.iter().all(|coedge| coedge.pcurves.is_empty());
        let plane = match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => plane,
            SurfaceGeometry::Solved(geometry) => {
                let missing = coedges.iter().any(|coedge| coedge.pcurves.is_empty());
                if let Some(form) = RevolvedForm::of(geometry).filter(|_| missing) {
                    let support = Support {
                        surface,
                        geometry,
                        form: &form,
                        ends: &ends,
                    };
                    if let Some(segments) = revolved_loop_segments(ctx, &index, &support, &loops)? {
                        if let Some((pcurves, band_assumed)) =
                            revolved_pcurves(ctx, &index, &support, face.sense, segments)?
                        {
                            if band_assumed {
                                losses.push(
                                    crate::loss::IgesLossCode::WriterTorusBandAssumed.note(
                                        format!(
                                            "torus face {} of support {} has an undecided ring \
                                             band; keeping the stated band",
                                            face.id, surface.id
                                        ),
                                    ),
                                );
                            }
                            computed.extend(pcurves);
                        }
                    }
                }
                continue;
            }
            SurfaceGeometry::Procedural { .. } => continue,
        };
        if !trimmed && unstated {
            continue;
        }
        for coedge in coedges {
            if !coedge.pcurves.is_empty() {
                continue;
            }
            if let Some(pcurve) = plane_pcurve(ctx, &index, plane, coedge) {
                computed.push((coedge.id.clone(), vec![pcurve]));
            }
        }
    }
    if computed.is_empty() {
        return Ok((Cow::Borrowed(ir), losses));
    }
    let mut stated = ir.clone();
    let mut computed = computed.into_iter().collect::<BTreeMap<_, _>>();
    for coedge in &mut stated.geometry.coedges {
        if let Some(pcurves) = computed.remove(&coedge.id) {
            let uses = pcurves
                .iter()
                .map(|pcurve| PcurveUse::new(pcurve.id.clone()));
            coedge.pcurves.extend(uses);
            stated.geometry.pcurves.extend(pcurves);
        }
    }
    Ok((Cow::Owned(stated), losses))
}

fn plane_pcurve(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    plane: &PlaneSurface,
    coedge: &Coedge,
) -> Option<Pcurve> {
    let id = computed_pcurve_id(index, coedge)?;
    let (edge, mut nurbs, mut range) = coedge_nurbs(ctx, index, coedge)?;
    if coedge.sense == Sense::Reversed {
        (nurbs, range) = reverse_nurbs(&nurbs, range).ok()?;
    }
    let tolerance = use_allowance(index, coedge, edge);
    let image = plane.image(&SolvedCurveGeometry::Nurbs(nurbs)).ok()??;
    if image.departure.offset > tolerance {
        return None;
    }
    Some(Pcurve {
        id,
        geometry: image.pcurve,
        metadata: PcurveMetadata::general(None, Some(range), None),
    })
}

fn computed_pcurve_id(index: &TopologyIndex<'_>, coedge: &Coedge) -> Option<PcurveId> {
    named_pcurve_id(index, "pcurve", coedge)
}

fn named_pcurve_id(index: &TopologyIndex<'_>, kind: &str, coedge: &Coedge) -> Option<PcurveId> {
    let id = PcurveId::try_from(crate::ids::writer_id(kind, coedge.id.as_str(), "")).ok()?;
    index.records.pcurves(id.as_str()).is_none().then_some(id)
}

/// The support of a face of revolution, and the ends of each stated parameter
/// curve.
struct Support<'a> {
    surface: &'a Surface,
    geometry: &'a SolvedSurfaceGeometry,
    form: &'a RevolvedForm,
    ends: &'a BTreeMap<&'a str, [Point2; 2]>,
}

struct Segment<'ir> {
    coedge: &'ir Coedge,
    course: Course,
    tolerance: f64,
}

/// The way of a coedge in the parameters of its support.
enum Course {
    Line(ParameterLine),
    Traced(PcurveNurbs),
    /// The ends of the curves that the coedge states, in its direction.
    Stated([Point2; 2]),
}

fn moved(point: Point2, [u, v]: [f64; 2]) -> Point2 {
    Point2::new(point.u + u, point.v + v)
}

impl Segment<'_> {
    fn is_stated(&self) -> bool {
        matches!(self.course, Course::Stated(_))
    }

    fn ends(&self) -> [Point2; 2] {
        match &self.course {
            Course::Line(line) => line.ends(self.coedge.sense),
            Course::Traced(nurbs) => {
                let points = nurbs.pole_rows().raw_points();
                self.coedge
                    .sense
                    .along([points[0], points[points.len() - 1]])
            }
            Course::Stated(ends) => *ends,
        }
    }

    fn points(&self) -> Vec<Point2> {
        match &self.course {
            Course::Traced(nurbs) => nurbs.pole_rows().raw_points(),
            Course::Line(_) | Course::Stated(_) => self.ends().to_vec(),
        }
    }

    /// Moves the segment by `shift`. Of a stated curve only the ends move, to
    /// their place beside the others, and not the record.
    fn shift(&mut self, shift: [f64; 2]) -> Option<()> {
        match &mut self.course {
            Course::Line(line) => line.shift(shift),
            Course::Traced(nurbs) => nurbs
                .try_map_control_points_in_place(|point| {
                    FinitePoint2::new(moved(point.get(), shift)).ok_or(())
                })
                .ok()?,
            Course::Stated(ends) => *ends = ends.map(|end| moved(end, shift)),
        }
        Some(())
    }
}

fn stated_segment<'ir>(
    ends: &BTreeMap<&str, [Point2; 2]>,
    coedge: &'ir Coedge,
    tolerance: f64,
) -> Option<Segment<'ir>> {
    let traversed = |pcurve_use: &PcurveUse| {
        let [start, end] = *ends.get(pcurve_use.pcurve.as_str())?;
        Some(if runs_backward(pcurve_use) {
            [end, start]
        } else {
            [start, end]
        })
    };
    let [start, _] = traversed(coedge.pcurves.first()?)?;
    let [_, end] = traversed(coedge.pcurves.last()?)?;
    Some(Segment {
        coedge,
        course: Course::Stated([start, end]),
        tolerance,
    })
}

fn revolved_segment<'ir>(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'ir>,
    support: &Support<'_>,
    coedge: &'ir Coedge,
) -> Result<Option<Segment<'ir>>, CodecError> {
    let Some(edge) = index.records.edges(coedge.edge.as_str()) else {
        return Ok(None);
    };
    let tolerance = use_allowance(index, coedge, edge);
    if !coedge.pcurves.is_empty() {
        return Ok(stated_segment(support.ends, coedge, tolerance));
    }
    let Ok((.., geometry)) = edge_carrier(index, edge) else {
        return Ok(None);
    };
    let Ok(span) = edge_span(ctx, index, edge, &geometry) else {
        return Ok(None);
    };
    let Some(curve) = geometry.solved() else {
        return Ok(None);
    };
    let range = span.range.finite_components().map(FiniteReal::get);
    let segment = |course| {
        Some(Segment {
            coedge,
            course,
            tolerance,
        })
    };
    let admission = EvaluationAdmission::Write(ctx);
    if let SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Circle(_) = curve {
        let mid = 0.5 * (range[0] + range[1]);
        if let Some(PcurveGeometry::Line(line)) =
            support.form.image(curve, mid).map(|image| image.pcurve)
        {
            let line = ParameterLine::of(&line, range, mid);
            let surface = &support.surface.geometry;
            if line.follows(admission, &index.model, surface, &geometry, tolerance)? {
                return Ok(segment(Course::Line(line)));
            }
        }
    }
    let traced = revolved_trace(admission, support.geometry, curve, range, tolerance)?;
    Ok(traced.and_then(|traced| segment(Course::Traced(traced))))
}

fn revolved_loop_segments<'ir>(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'ir>,
    support: &Support<'_>,
    loops: &[&cadmpeg_ir::topology::Loop],
) -> Result<Option<Vec<Vec<Segment<'ir>>>>, CodecError> {
    let mut segments = Vec::new();
    for loop_ in loops {
        let mut loop_segments = Vec::new();
        for coedge_id in loop_.coedges() {
            let Some(coedge) = index.records.coedges(coedge_id.as_str()) else {
                return Ok(None);
            };
            let Some(segment) = revolved_segment(ctx, index, support, coedge)? else {
                return Ok(None);
            };
            loop_segments.push(segment);
        }
        segments.push(loop_segments);
    }
    Ok(Some(segments))
}

const SEGMENT_SAMPLES: u32 = 8;

struct Piece<'ir> {
    segment: Segment<'ir>,
    pole: Option<[Point2; 2]>,
}

struct LoopChain<'ir> {
    pieces: Vec<Piece<'ir>>,
    winding: [i32; 2],
}

impl LoopChain<'_> {
    fn shift(&mut self, shift: Point2) -> Option<()> {
        let shift = shift.into();
        for piece in &mut self.pieces {
            piece.segment.shift(shift)?;
            if let Some(pole) = &mut piece.pole {
                *pole = pole.map(|point| moved(point, shift));
            }
        }
        Some(())
    }

    fn is_held(&self) -> bool {
        self.pieces.iter().any(|piece| piece.segment.is_stated())
    }

    fn extent(&self, axis: usize) -> [f64; 2] {
        self.pieces
            .iter()
            .flat_map(|piece| piece.segment.points())
            .map(|point| if axis == 0 { point.u } else { point.v })
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], value| {
                [low.min(value), high.max(value)]
            })
    }
}

enum Join {
    Coincident,
    Pole,
    Open,
}

fn join(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    support: &Support<'_>,
    [from, to]: [Point2; 2],
    tolerance: f64,
) -> Result<Join, CodecError> {
    let gap = [to.u - from.u, to.v - from.v];
    if support.form.meets(gap, from.v, tolerance) {
        return Ok(Join::Coincident);
    }
    let at = |uv: Point2| {
        finite_or_refusal(cadmpeg_ir::eval::model_surface_point(
            EvaluationAdmission::Write(ctx),
            &index.model,
            &support.surface.geometry,
            uv.u,
            uv.v,
        ))
    };
    let Some(anchor) = at(from)? else {
        return Ok(Join::Open);
    };
    for step in 1..=SEGMENT_SAMPLES {
        let fraction = f64::from(step) / f64::from(SEGMENT_SAMPLES);
        let uv = Point2::new(
            (to.u - from.u).mul_add(fraction, from.u),
            (to.v - from.v).mul_add(fraction, from.v),
        );
        if !at(uv)?.is_some_and(|point| point.get().distance(anchor.get()) <= tolerance) {
            return Ok(Join::Open);
        }
    }
    Ok(Join::Pole)
}

fn closed_chain<'ir>(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    support: &Support<'_>,
    periods: [Option<f64>; 2],
    segments: Vec<Segment<'ir>>,
) -> Result<Option<LoopChain<'ir>>, CodecError> {
    let mut pieces: Vec<Piece<'ir>> = Vec::new();
    let mut walk = LoopWalk::new(periods);
    let mut held = None;
    for mut segment in segments {
        let joint = walk.step(segment.ends().map(Into::into));
        if segment.shift(joint.shift).is_none() {
            return Ok(None);
        }
        if segment.is_stated() {
            held.get_or_insert(joint.shift);
        }
        if let Some(previous) = pieces.last_mut() {
            let [_, end] = previous.segment.ends();
            let [start, _] = segment.ends();
            match join(
                ctx,
                index,
                support,
                [end, start],
                previous.segment.tolerance,
            )? {
                Join::Coincident => {}
                Join::Pole => previous.pole = Some([end, start]),
                Join::Open => return Ok(None),
            }
        }
        pieces.push(Piece {
            segment,
            pole: None,
        });
    }
    let (Some(first), Some(last), Some(closing)) = (pieces.first(), pieces.last(), walk.closing())
    else {
        return Ok(None);
    };
    let [start, _] = first.segment.ends();
    let [_, end] = last.segment.ends();
    let turns = closing.shift;
    let target = Point2::new(start.u + turns[0], start.v + turns[1]);
    let pole = match join(ctx, index, support, [end, target], last.segment.tolerance)? {
        Join::Coincident => None,
        Join::Pole => Some([end, target]),
        Join::Open => return Ok(None),
    };
    let winding = turns.map(winding);
    if let Some(last) = pieces.last_mut() {
        last.pole = pole;
    }
    let mut chain = LoopChain { pieces, winding };
    let kept = held.map_or(Some(()), |[u, v]| chain.shift(Point2::new(-u, -v)));
    Ok(kept.map(|()| chain))
}

fn revolved_pcurves(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    support: &Support<'_>,
    sense: Sense,
    loops: Vec<Vec<Segment<'_>>>,
) -> Result<Option<(ComputedPcurves, bool)>, CodecError> {
    let form = support.form;
    let periods = [Some(TAU), v_periodic(form).then_some(TAU)];
    let mut chains = Vec::new();
    for segments in loops.into_iter().filter(|segments| !segments.is_empty()) {
        let Some(chain) = closed_chain(ctx, index, support, periods, segments)? else {
            return Ok(None);
        };
        chains.push(chain);
    }
    let centre = |chain: &LoopChain<'_>| {
        let [low, high] = chain.extent(0);
        0.5 * (low + high)
    };
    let held = chains.iter().find(|chain| chain.is_held());
    let Some(first) = held.or(chains.first()).map(centre) else {
        return Ok(None);
    };
    let any_held = held.is_some();
    for chain in chains.iter_mut().filter(|chain| !chain.is_held()) {
        let shift = whole_periods(first - centre(chain), TAU);
        if chain.shift(Point2::new(shift, 0.0)).is_none() {
            return Ok(None);
        }
    }
    let spans = chains
        .iter()
        .map(|chain| LoopSpan {
            winding: chain.winding,
            extent: [chain.extent(0), chain.extent(1)],
        })
        .collect::<Vec<_>>();
    let Some((shifts, _, band_assumed)) = face_sides(form, sense, &spans) else {
        return Ok(None);
    };
    if !any_held {
        for (chain, shift) in chains.iter_mut().zip(shifts) {
            if chain.shift(shift).is_none() {
                return Ok(None);
            }
        }
    }
    let mut computed = Vec::new();
    for piece in chains.into_iter().flat_map(|chain| chain.pieces) {
        let coedge = piece.segment.coedge.id.clone();
        let Some(pcurves) = piece_pcurves(index, piece) else {
            return Ok(None);
        };
        computed.push((coedge, pcurves));
    }
    Ok(Some((computed, band_assumed)))
}

type ComputedPcurves = Vec<(CoedgeId, Vec<Pcurve>)>;

/// The parameter curves that `piece` adds to those that its coedge states.
fn piece_pcurves(index: &TopologyIndex<'_>, piece: Piece<'_>) -> Option<Vec<Pcurve>> {
    let Segment { coedge, course, .. } = piece.segment;
    let mut pcurves = Vec::new();
    let mut add = |kind: &str, nurbs: PcurveNurbs| {
        let knots = nurbs.knots().as_slice();
        let range = FiniteVector::new([*knots.first()?, *knots.last()?])?;
        pcurves.push(Pcurve {
            id: named_pcurve_id(index, kind, coedge)?,
            geometry: PcurveGeometry::Nurbs { nurbs },
            metadata: PcurveMetadata::general(None, Some(range), None),
        });
        Some(())
    };
    let along_edge = match course {
        Course::Line(line) => Some(line.spline()?),
        Course::Traced(nurbs) => Some(nurbs),
        Course::Stated(_) => None,
    };
    if let Some(mut nurbs) = along_edge {
        if coedge.sense == Sense::Reversed {
            let [start, end] = {
                let knots = nurbs.knots().as_slice();
                [*knots.first()?, *knots.last()?].map(FiniteReal::new)
            };
            nurbs.reverse_parameterization_in_range(start?, end?)?;
        }
        add("pcurve", nurbs)?;
    }
    if let Some(pole) = piece.pole {
        let line = PcurveNurbs::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], pole.to_vec(), None, false);
        add("pole-pcurve", line.ok()?)?;
    }
    Some(pcurves)
}

/// The document with the reversed-normal flag of each B-spline support
/// folded into the senses of its faces. A Type 128 normal is the cross
/// product of its `u` and `v` derivatives, so each face on a support whose
/// flag is set takes the opposite sense and keeps its oriented normal.
pub(super) fn forward_normals(ir: &CadIr) -> Cow<'_, CadIr> {
    let reversed = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry.solved(),
                Some(SolvedSurfaceGeometry::Nurbs(nurbs)) if nurbs.normal_reversed()
            )
        })
        .map(|surface| surface.id.clone())
        .collect::<BTreeSet<_>>();
    if reversed.is_empty() {
        return Cow::Borrowed(ir);
    }
    let mut restated = ir.clone();
    let mut folded = BTreeSet::new();
    for surface in &mut restated.geometry.surfaces {
        if !reversed.contains(&surface.id) {
            continue;
        }
        let (SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
        | SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
            ..
        }) = &mut surface.geometry
        else {
            continue;
        };
        if let Some(forward) = forward_nurbs(nurbs) {
            *nurbs = forward;
            folded.insert(surface.id.clone());
        }
    }
    for face in &mut restated.geometry.faces {
        if folded.contains(&face.surface) {
            face.sense = face.sense.reversed();
        }
    }
    Cow::Owned(restated)
}

fn forward_nurbs(nurbs: &NurbsSurface) -> Option<NurbsSurface> {
    NurbsSurface::new(
        NurbsSurfaceAxis::new(
            nurbs.u_degree(),
            nurbs.u_knots().clone(),
            nurbs.u_periodic(),
        ),
        NurbsSurfaceAxis::new(
            nurbs.v_degree(),
            nurbs.v_knots().clone(),
            nurbs.v_periodic(),
        ),
        nurbs.pole_grid().clone(),
        false,
    )
    .ok()
}

/// The document with each face whose sense runs against its plane or
/// B-spline support moved to the support with its parameters exchanged. The
/// exchange reverses the support normal, so the face is forward, as Type 144
/// states every face. The B-spline supports carry no reversed-normal flag
/// ([`forward_normals`]).
pub(super) fn forward_supports(ir: &CadIr) -> Cow<'_, CadIr> {
    let geometry = &ir.geometry;
    if !geometry
        .faces
        .iter()
        .any(|face| face.sense == Sense::Reversed)
    {
        return Cow::Borrowed(ir);
    }
    let index = TopologyIndex::new(ir);
    let mut changed = BTreeMap::<&str, (&Surface, Vec<Exchange<'_>>)>::new();
    for face in &geometry.faces {
        let Some(surface) = index.records.surfaces(face.surface.as_str()) else {
            continue;
        };
        if !matches!(
            &surface.geometry,
            SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Plane(_) | SolvedSurfaceGeometry::Nurbs(_)
            )
        ) {
            continue;
        }
        let exchanged = face.sense == Sense::Reversed;
        let admitted = !exchanged
            || index
                .face_pcurves(face)
                .all(|pcurve| exchanged_pcurve(pcurve).is_some());
        changed
            .entry(surface.id.as_str())
            .or_insert_with(|| (surface, Vec::new()))
            .1
            .push(Exchange {
                face: face.id.as_str(),
                exchanged,
                admitted,
            });
    }
    changed.retain(|_, (_, faces)| faces.iter().any(|face| face.exchanged && face.admitted));
    if changed.is_empty() {
        return Cow::Borrowed(ir);
    }
    let mut restated = ir.clone();
    let mut supports = BTreeMap::new();
    let mut moved = BTreeMap::new();
    let mut senses = BTreeMap::new();
    for (id, (surface, faces)) in &changed {
        let all = faces.iter().all(|face| face.exchanged && face.admitted);
        let any = faces.iter().any(|face| face.exchanged && face.admitted);
        let (Some(kept), Some(exchanged)) = (
            support_with(&surface.geometry, false),
            support_with(&surface.geometry, true),
        ) else {
            continue;
        };
        if all {
            supports.insert(*id, exchanged);
        } else {
            supports.insert(*id, kept);
            if any {
                let Ok(clone_id) = SurfaceId::try_from(format!("{id}:transposed")) else {
                    continue;
                };
                let mut clone = (*surface).clone();
                clone.id = clone_id.clone();
                clone.geometry = exchanged;
                restated.geometry.surfaces.push(clone);
                for face in faces.iter().filter(|face| face.exchanged && face.admitted) {
                    moved.insert(face.face, clone_id.clone());
                }
            }
        }
        for face in faces {
            let sense = if face.exchanged && !face.admitted {
                Sense::Reversed
            } else {
                Sense::Forward
            };
            senses.insert(face.face, (sense, face.exchanged && face.admitted));
        }
    }
    for surface in &mut restated.geometry.surfaces {
        if let Some(geometry) = supports.remove(surface.id.as_str()) {
            surface.geometry = geometry;
        }
    }
    let is_exchanged = |face: &Face| {
        senses
            .get(face.id.as_str())
            .is_some_and(|(_, exchanged)| *exchanged)
    };
    // A curve that a face that keeps its chart also uses is exchanged as a copy.
    let kept_pcurves = geometry
        .faces
        .iter()
        .filter(|face| !is_exchanged(face))
        .flat_map(|face| index.face_pcurves(face))
        .map(|pcurve| pcurve.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut exchanged_pcurves = BTreeSet::new();
    let mut copies = BTreeMap::<&str, PcurveId>::new();
    let mut made = BTreeSet::new();
    let mut exchanged_loops = BTreeSet::new();
    for face in geometry.faces.iter().filter(|face| is_exchanged(face)) {
        exchanged_loops.extend(face.loops.stated());
        for pcurve in index.face_pcurves(face) {
            let id = pcurve.id.as_str();
            if !kept_pcurves.contains(id) {
                exchanged_pcurves.insert(id);
            } else if !copies.contains_key(id) {
                let copy =
                    super::covered_uses::copy_id(id, "transposed", &index.records, &mut made);
                if let (Some(copy), Some(exchanged)) = (copy, exchanged_pcurve(pcurve)) {
                    restated.geometry.pcurves.push(Pcurve {
                        id: copy.clone(),
                        ..exchanged
                    });
                    copies.insert(id, copy);
                }
            }
        }
    }
    let repoint = |pcurve_use: &mut PcurveUse| {
        if let Some(copy) = copies.get(pcurve_use.pcurve.as_str()) {
            pcurve_use.pcurve = copy.clone();
        }
    };
    for coedge in &mut restated.geometry.coedges {
        if exchanged_loops.contains(&coedge.owner_loop) {
            coedge.pcurves.iter_mut().for_each(repoint);
        }
    }
    for loop_ in &mut restated.geometry.loops {
        if exchanged_loops.contains(&loop_.id) {
            loop_.boundary.vertex_pcurves_mut().for_each(repoint);
        }
    }
    for face in &mut restated.geometry.faces {
        if let Some((sense, _)) = senses.get(face.id.as_str()) {
            face.sense = *sense;
        }
        if let Some(surface) = moved.get(face.id.as_str()) {
            face.surface = surface.clone();
        }
    }
    for pcurve in &mut restated.geometry.pcurves {
        if exchanged_pcurves.contains(pcurve.id.as_str()) {
            if let Some(exchanged) = exchanged_pcurve(pcurve) {
                *pcurve = exchanged;
            }
        }
    }
    Cow::Owned(restated)
}

struct Exchange<'ir> {
    face: &'ir str,
    exchanged: bool,
    admitted: bool,
}

fn support_with(geometry: &SurfaceGeometry, exchanged: bool) -> Option<SurfaceGeometry> {
    let solved = match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) if exchanged => {
            let frame = plane.frame();
            let axis = frame.axis().as_raw();
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    plane.origin().get(),
                    cadmpeg_ir::math::Vector3::new(-axis.x, -axis.y, -axis.z),
                    *frame.binormal().as_raw(),
                )
                .ok()?,
            )
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
            SolvedSurfaceGeometry::Plane(*plane)
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            let mut nurbs = nurbs.clone();
            if exchanged {
                nurbs.transpose_parameter_axes();
            }
            SolvedSurfaceGeometry::Nurbs(nurbs)
        }
        _ => return None,
    };
    Some(SurfaceGeometry::Solved(solved))
}

fn exchanged_pcurve(pcurve: &Pcurve) -> Option<Pcurve> {
    if pcurve.uv_offset().is_some() {
        return None;
    }
    let mut nurbs = match &pcurve.geometry {
        PcurveGeometry::Nurbs { nurbs } => nurbs.clone(),
        line @ PcurveGeometry::Line(_) => line.to_nurbs(pcurve.parameter_range()?.get(), 0).ok()?,
        _ => return None,
    };
    nurbs
        .try_map_control_points_in_place(|point| {
            FinitePoint2::new(Point2::new(point.v, point.u)).ok_or(())
        })
        .ok()?;
    Some(Pcurve {
        geometry: PcurveGeometry::Nurbs { nurbs },
        ..pcurve.clone()
    })
}
