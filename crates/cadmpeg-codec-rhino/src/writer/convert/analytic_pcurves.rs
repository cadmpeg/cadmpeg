// SPDX-License-Identifier: Apache-2.0
//! The parameter lines of the line and circle edges of cylinder and cone
//! faces whose coedges carry no pcurve, and the patch pcurves of the NURBS
//! edges of such faces on a cylinder or a cone of circular section.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, surface_point};
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{
    Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId, PcurveId, VertexId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, Edge, Loop, LoopBoundary, PcurveUse, Point, Sense, Vertex};
use cadmpeg_ir::units::FiniteVector;

use super::super::exact::projected::{Projection, Support};
use super::super::exact::Spline;

pub(super) mod apex;
pub(super) mod band;

/// The largest difference from one of the absolute cosine between a circle's
/// axis and the support's axis, for a circle about that axis.
const AXIS_ALIGNMENT: f64 = 1.0e-9;

/// The fractions of an edge range at which a computed parameter line is
/// checked against its edge.
const SAMPLES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// The factor by which the angular interval of a patch is widened past the
/// patch pcurve control points that leave it.
const HULL_WIDENING: f64 = 2.0;
/// Most widenings of the angular interval of one patch.
// resource-cap: MAX_HULL_WIDENINGS = N
const MAX_HULL_WIDENINGS: usize = 4;

/// The records of one scope by id.
struct Index<'a> {
    ir: &'a CadIr,
    surfaces: HashMap<&'a str, &'a Surface>,
    loops: HashMap<&'a str, &'a Loop>,
    coedges: HashMap<&'a str, &'a Coedge>,
    edges: HashMap<&'a str, &'a Edge>,
    curves: HashMap<&'a str, &'a Curve>,
    vertices: HashMap<&'a str, &'a Vertex>,
    points: HashMap<&'a str, &'a Point>,
    pcurves: HashSet<&'a str>,
}

impl<'a> Index<'a> {
    fn new(ir: &'a CadIr) -> Self {
        fn by_id<'a, T>(
            records: &'a [T],
            id: impl Fn(&'a T) -> &'a str,
        ) -> HashMap<&'a str, &'a T> {
            records.iter().map(|record| (id(record), record)).collect()
        }
        let geometry = &ir.geometry;
        Self {
            ir,
            surfaces: by_id(&geometry.surfaces, |record| record.id.as_str()),
            loops: by_id(&geometry.loops, |record| record.id.as_str()),
            coedges: by_id(&geometry.coedges, |record| record.id.as_str()),
            edges: by_id(&geometry.edges, |record| record.id.as_str()),
            curves: by_id(&geometry.curves, |record| record.id.as_str()),
            vertices: by_id(&geometry.vertices, |record| record.id.as_str()),
            points: by_id(&geometry.points, |record| record.id.as_str()),
            pcurves: geometry
                .pcurves
                .iter()
                .map(|record| record.id.as_str())
                .collect(),
        }
    }

    /// The position of the vertex `id`.
    fn position(&self, id: &VertexId) -> Option<Point3> {
        let vertex = self.vertices.get(id.as_str())?;
        let point = self.points.get(vertex.point.as_str())?;
        Some(point.position().get())
    }

    /// Whether the loop `id` is a ring with no stated vertex use.
    fn is_bare_ring(&self, id: &LoopId) -> bool {
        self.loops.get(id.as_str()).is_some_and(|loop_| {
            matches!(&loop_.boundary, LoopBoundary::Ring(ring) if ring.vertex_uses().is_empty())
        })
    }
}

/// The frame of a cylinder or a cone in which a point gives its parameters:
/// `p = origin + r(v) (cos u · x + ratio · sin u · y) + v · z`, with
/// `r(v) = radius + v · slope`.
struct Revolved {
    origin: Point3,
    x: Vector3,
    y: Vector3,
    z: Vector3,
    radius: f64,
    slope: f64,
    ratio: f64,
}

impl Revolved {
    fn of(geometry: &SurfaceGeometry) -> Option<Self> {
        match geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                let z = *cylinder.frame().axis().as_raw();
                let x = *cylinder.frame().reference().as_raw();
                Some(Self {
                    origin: cylinder.origin().get(),
                    x,
                    y: z.cross(x),
                    z,
                    radius: cylinder.radius().get(),
                    slope: 0.0,
                    ratio: 1.0,
                })
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
                let z = *cone.frame().axis().as_raw();
                let x = *cone.frame().reference().as_raw();
                Some(Self {
                    origin: cone.origin().get(),
                    x,
                    y: z.cross(x),
                    z,
                    radius: cone.radius().get(),
                    slope: cone.half_angle().get().portable_tan(),
                    ratio: cone.ratio().get(),
                })
            }
            _ => None,
        }
    }

    /// The support of a projected edge, where its section is a circle.
    fn support(&self) -> Result<Support, String> {
        if self.ratio != 1.0 {
            return Err("its cone has an elliptic section".into());
        }
        Ok(Support {
            origin: self.origin,
            x: self.x,
            y: self.y,
            z: self.z,
            radius: self.radius,
            slope: self.slope,
        })
    }

    /// The parameters of `point`, where its distance from the axis is not
    /// zero.
    fn parameters(&self, point: Point3) -> Option<Point2> {
        let relative = point.vector_from(self.origin);
        let v = relative.dot(self.z);
        let local = self.radius + v * self.slope;
        let (x, y) = (relative.dot(self.x), relative.dot(self.y) / self.ratio);
        if local <= 0.0 || x.hypot(y) <= f64::EPSILON * local {
            return None;
        }
        Some(Point2::new(y.atan2(x), v))
    }
}

/// One coedge's computed parameter line `uv(t) = start + (t - from) rate`
/// over its edge range `[from, to]`.
struct Line {
    coedge: CoedgeId,
    sense: Sense,
    from: f64,
    to: f64,
    start: Point2,
    rate: Point2,
}

impl Line {
    fn at(&self, parameter: f64) -> Point2 {
        let along = parameter - self.from;
        Point2::new(
            self.start.u + along * self.rate.u,
            self.start.v + along * self.rate.v,
        )
    }

    /// The parameters at the coedge's start and end.
    fn ends(&self) -> [Point2; 2] {
        match self.sense {
            Sense::Forward => [self.at(self.from), self.at(self.to)],
            Sense::Reversed => [self.at(self.to), self.at(self.from)],
        }
    }

    fn shift(&mut self, turns: f64) {
        self.start.u += turns * TAU;
    }
}

/// One coedge's trace in the parameters of its cylinder or cone: the
/// parameter line of a line or circle edge, or the projection of a NURBS
/// edge onto a cylinder or a cone of circular section.
enum Trace {
    Line(Line),
    Projected {
        coedge: CoedgeId,
        edge: EdgeId,
        sense: Sense,
        projection: Projection,
    },
}

/// Why a face gets no pcurves: a boundary the parameter lines and patch
/// pcurves do not cover, or the refusal of a NURBS edge's patch pcurve,
/// with its reason.
enum Untraced {
    Uncovered,
    Refused(String),
}

impl Trace {
    /// The parameters at the coedge's start and end.
    fn ends(&self) -> [Point2; 2] {
        match self {
            Self::Line(line) => line.ends(),
            Self::Projected {
                sense, projection, ..
            } => {
                let [start, end] = projection.ends();
                match sense {
                    Sense::Forward => [start, end],
                    Sense::Reversed => [end, start],
                }
            }
        }
    }

    fn shift(&mut self, turns: f64) {
        match self {
            Self::Line(line) => line.shift(turns),
            Self::Projected { projection, .. } => projection.shift(turns),
        }
    }

    /// The box in the support's parameters that holds the trace.
    fn hull(&self) -> Hull {
        match self {
            Self::Line(line) => {
                let [start, end] = line.ends();
                (
                    [start.u.min(end.u), start.u.max(end.u)],
                    [start.v.min(end.v), start.v.max(end.v)],
                )
            }
            Self::Projected { projection, .. } => projection.hull(),
        }
    }
}

/// A box in the parameters of a support: its angle and height intervals.
type Hull = ([f64; 2], [f64; 2]);

/// The patch pcurve of a coedge of a projected edge, with the coedge and
/// the edge.
type PatchPcurve = (CoedgeId, EdgeId, Spline);

/// The patch pcurves of the projected NURBS edges of cylinder and cone
/// faces.
#[derive(Default)]
pub(super) struct Projected {
    /// The parameter box over which each face with a projected edge writes
    /// its NURBS patch.
    pub(super) hulls: HashMap<String, Hull>,
    /// The identity of a new pcurve record for each coedge of a projected
    /// edge, and the pcurve in the parameters of its face's NURBS patch,
    /// running the coedge's way.
    pub(super) pcurves: HashMap<String, (PcurveId, Spline)>,
    /// The reason each face whose NURBS edge has no patch pcurve is not
    /// written.
    pub(super) refusals: HashMap<String, String>,
    /// The seam edge added to each band face.
    pub(super) seams: Vec<band::Seam>,
    /// The singular trim added at the apex of each cone face.
    pub(super) apexes: Vec<apex::ApexTrim>,
}

/// The parameter box of `traces` on the surface `surface` and the patch
/// pcurve of each projected one. The box holds every control point of every
/// patch pcurve: an angular interval that a control point leaves is widened
/// by [`HULL_WIDENING`] times the excess, at most [`MAX_HULL_WIDENINGS`]
/// times. An empty box leaves the face uncovered; a pcurve without an exact
/// form, or a box that still does not hold the pcurves, refuses it.
fn patch_pcurves(surface: &str, traces: &[Trace]) -> Result<(Hull, Vec<PatchPcurve>), Untraced> {
    let mut u = [f64::INFINITY, f64::NEG_INFINITY];
    let mut v = [f64::INFINITY, f64::NEG_INFINITY];
    for trace in traces {
        let (trace_u, trace_v) = trace.hull();
        u = [u[0].min(trace_u[0]), u[1].max(trace_u[1])];
        v = [v[0].min(trace_v[0]), v[1].max(trace_v[1])];
    }
    if !(u[0] < u[1] && v[0] < v[1]) {
        return Err(Untraced::Uncovered);
    }
    for _ in 0..=MAX_HULL_WIDENINGS {
        let mut pcurves = Vec::new();
        for trace in traces {
            let Trace::Projected {
                coedge,
                edge,
                sense,
                projection,
            } = trace
            else {
                continue;
            };
            let spline = projection
                .pcurve(u, *sense == Sense::Reversed)
                .map_err(|reason| Untraced::Refused(format!("edge {}: {reason}", edge.as_str())))?;
            pcurves.push((coedge.clone(), edge.clone(), spline));
        }
        let mut reach = u;
        for point in pcurves.iter().flat_map(|(_, _, spline)| spline.points()) {
            reach = [reach[0].min(point.x), reach[1].max(point.x)];
            v = [v[0].min(point.y), v[1].max(point.y)];
        }
        if reach == u {
            return Ok(((u, v), pcurves));
        }
        u = [
            u[0] - HULL_WIDENING * (u[0] - reach[0]),
            u[1] + HULL_WIDENING * (reach[1] - u[1]),
        ];
    }
    Err(Untraced::Refused(format!(
        "surface {surface}: the control points of its patch pcurves leave its angular \
         interval after {MAX_HULL_WIDENINGS} widenings"
    )))
}

/// The value of an evaluation, `None` where it has none, and the refusal of
/// a resource limit.
fn evaluated<T, P>(result: Result<T, EvaluationFailure<P>>) -> Result<Option<T>, ResourceLimit> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit),
        Err(_) => Ok(None),
    }
}

/// The whole number of turns by which `u` moves nearest to `target`.
fn turns_to(u: f64, target: f64) -> f64 {
    ((target - u) / TAU).round()
}

/// Adds to `ir` a degree-1 pcurve for each coedge of each cylinder or cone
/// face whose coedges carry none, where each coedge runs on a line along a
/// generator or a circle about the axis at one height, or, on a cylinder or
/// a cone of circular section, on a NURBS curve. Each pcurve is the
/// parameter line of its edge over the edge's own range; within a loop each
/// is moved by whole turns of `u` to start where the previous one ends, and
/// each later loop of the face is moved by whole turns toward the first. A NURBS edge gets no pcurve in
/// `ir`: the result holds its exact pcurve in the parameters of the face's
/// NURBS patch, and the parameter box of that patch. A face with another
/// edge, an edge without a range, a loop whose traces do not meet or do not
/// close where they start, a line that misses its edge at a sample beyond
/// the edge tolerance, or a NURBS edge without an exact patch pcurve gets
/// none. The result names the reason for each face that a NURBS edge leaves
/// without a patch pcurve: with the edge, or with the surface where the
/// patch box does not hold the pcurves. A band face, whose two loops
/// cannot close in the parameters, gets the seam of [`band::seam`] where its
/// one joined loop closes, and the result names each seam added. A cone
/// face whose loop meets at the apex at two angles gets the singular trim
/// of [`apex::trim`] where its loop then closes, and the result names each
/// apex trim added.
pub(super) fn state(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<Projected, ResourceLimit> {
    let mut computed = Vec::new();
    let mut projected = Projected::default();
    let mut bands = Vec::new();
    let mut apexes = Vec::new();
    {
        let geometry = &ir.geometry;
        let index = Index::new(ir);
        for face in &geometry.faces {
            let Some(surface) = index.surfaces.get(face.surface.as_str()) else {
                continue;
            };
            let Some(form) = Revolved::of(&surface.geometry) else {
                continue;
            };
            let Some(face_loops) = face
                .loops
                .stated()
                .map(|id| {
                    index.loops.get(id.as_str()).map(|loop_| {
                        loop_
                            .coedges()
                            .iter()
                            .map(|id| index.coedges.get(id.as_str()).copied())
                            .collect::<Option<Vec<_>>>()
                    })
                })
                .collect::<Option<Option<Vec<_>>>>()
                .flatten()
            else {
                continue;
            };
            if face_loops
                .iter()
                .flatten()
                .any(|coedge| !coedge.pcurves.is_empty())
            {
                continue;
            }
            if let Some((chain, band)) =
                band::seam(ctx, &index, face, &surface.geometry, &form, &face_loops)?
            {
                bands.push(band);
                computed.extend(chain.into_iter().filter_map(|trace| match trace {
                    Trace::Line(line) => Some(line),
                    Trace::Projected { .. } => None,
                }));
                continue;
            }
            if let Some((chain, apex)) =
                apex::trim(ctx, &index, face, &surface.geometry, &form, &face_loops)?
            {
                apexes.push(apex);
                computed.extend(chain.into_iter().filter_map(|trace| match trace {
                    Trace::Line(line) => Some(line),
                    Trace::Projected { .. } => None,
                }));
                continue;
            }
            let mut traces = Vec::new();
            let mut middles = Vec::new();
            let mut untraced = None;
            for loop_coedges in &face_loops {
                let mut chain =
                    match loop_lines(ctx, &index, &surface.geometry, &form, loop_coedges)? {
                        Ok(chain) => chain,
                        Err(Untraced::Uncovered) => {
                            untraced = Some(Untraced::Uncovered);
                            break;
                        }
                        Err(refused) => {
                            untraced.get_or_insert(refused);
                            continue;
                        }
                    };
                let (low, high) = chain
                    .iter()
                    .flat_map(Trace::ends)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                        (low.min(point.u), high.max(point.u))
                    });
                let middle = f64::midpoint(low, high);
                let turns = middles
                    .first()
                    .map_or(0.0, |first| turns_to(middle, *first));
                for trace in &mut chain {
                    trace.shift(turns);
                }
                middles.push(middle + turns * TAU);
                traces.extend(chain);
            }
            let refuse = |projected: &mut Projected, why: Untraced| {
                if let Untraced::Refused(reason) = why {
                    projected
                        .refusals
                        .insert(face.id.as_str().to_owned(), reason);
                }
            };
            if let Some(why) = untraced {
                refuse(&mut projected, why);
                continue;
            }
            if traces.is_empty() {
                continue;
            }
            if traces
                .iter()
                .any(|trace| matches!(trace, Trace::Projected { .. }))
            {
                let identified =
                    patch_pcurves(surface.id.as_str(), &traces).and_then(|(hull, pcurves)| {
                        let pcurves = pcurves
                            .into_iter()
                            .map(|(coedge, edge, spline)| {
                                let id = super::derived_id(coedge.as_str(), "pcurve", "analytic")
                                    .and_then(|id| PcurveId::try_from(id).ok())
                                    .ok_or(Untraced::Uncovered)?;
                                if index.pcurves.contains(id.as_str()) {
                                    return Err(Untraced::Refused(format!(
                                        "edge {}: the identity {} of its patch pcurve is taken",
                                        edge.as_str(),
                                        id.as_str()
                                    )));
                                }
                                Ok((coedge.as_str().to_owned(), (id, spline)))
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok((hull, pcurves))
                    });
                match identified {
                    Ok((hull, pcurves)) => {
                        projected.hulls.insert(face.id.as_str().to_owned(), hull);
                        projected.pcurves.extend(pcurves);
                    }
                    Err(why) => {
                        refuse(&mut projected, why);
                        continue;
                    }
                }
            }
            computed.extend(traces.into_iter().filter_map(|trace| match trace {
                Trace::Line(line) => Some(line),
                Trace::Projected { .. } => None,
            }));
        }
    }
    projected
        .seams
        .extend(bands.into_iter().map(|band| band.add_to(ir)));
    projected
        .apexes
        .extend(apexes.into_iter().map(|apex| apex.add_to(ir)));
    let mut pcurves = ir
        .geometry
        .pcurves
        .iter()
        .map(|pcurve| pcurve.id.clone())
        .collect::<HashSet<_>>();
    let coedges = ir
        .geometry
        .coedges
        .iter()
        .enumerate()
        .map(|(position, coedge)| (coedge.id.clone(), position))
        .collect::<HashMap<_, _>>();
    for line in computed {
        let Some(id) = super::derived_id(line.coedge.as_str(), "pcurve", "analytic")
            .and_then(|id| PcurveId::try_from(id).ok())
        else {
            continue;
        };
        if pcurves.contains(&id) {
            continue;
        }
        let (start, end) = (line.at(line.from), line.at(line.to));
        let Ok(nurbs) = PcurveNurbs::from_lanes(
            1,
            vec![line.from, line.from, line.to, line.to],
            vec![start, end],
            None,
            false,
        ) else {
            continue;
        };
        let Some(range) = FiniteVector::new([line.from, line.to]) else {
            continue;
        };
        let parameter_range = match line.sense {
            Sense::Forward => None,
            Sense::Reversed => DirectedParameterRange::new([line.to, line.from]).ok(),
        };
        let Some(&position) = coedges.get(&line.coedge) else {
            continue;
        };
        let coedge = &mut ir.geometry.coedges[position];
        coedge.pcurves.push(PcurveUse {
            pcurve: id.clone(),
            isoparametric: Some(true),
            parameter_range,
        });
        pcurves.insert(id.clone());
        ir.geometry.pcurves.push(Pcurve {
            id,
            geometry: PcurveGeometry::Nurbs { nurbs },
            metadata: PcurveMetadata::general(None, Some(range), None),
        });
    }
    ir.geometry
        .pcurves
        .sort_by(|left, right| left.id.cmp(&right.id));
    Ok(projected)
}

/// The traces of the coedges of one loop, each moved by whole turns of `u`
/// to start where the previous one ends. The loop is uncovered where one of
/// them has no trace, one starts elsewhere, or the last does not end where
/// the first starts. Where every coedge has a trace or a refused NURBS edge
/// and one is refused, the loop is refused with the first refusal.
fn loop_lines(
    ctx: &DecodeContext<'_>,
    index: &Index<'_>,
    surface: &SurfaceGeometry,
    form: &Revolved,
    coedges: &[&Coedge],
) -> Result<Result<Vec<Trace>, Untraced>, ResourceLimit> {
    let mut traced = Vec::with_capacity(coedges.len());
    let mut refusal = None;
    for coedge in coedges {
        match coedge_trace(ctx, index, surface, form, coedge)? {
            Ok(trace) => traced.push(trace),
            Err(Untraced::Uncovered) => return Ok(Err(Untraced::Uncovered)),
            Err(Untraced::Refused(reason)) => {
                refusal.get_or_insert(reason);
            }
        }
    }
    if let Some(reason) = refusal {
        return Ok(Err(Untraced::Refused(reason)));
    }
    Ok(chained(index.ir, form, traced).ok_or(Untraced::Uncovered))
}

/// The document's linear tolerance, at least the degenerate write bound: the
/// distance within which two traces meet, and within which a band's seam
/// lies on its surface.
fn joint_tolerance(ir: &CadIr) -> f64 {
    super::super::stated_write_tolerance(None, ir).max(f64::EPSILON)
}

/// `traced`, each moved by whole turns of `u` to start where the previous
/// one ends; `None` where one starts elsewhere or the last does not end
/// where the first starts.
fn chained(ir: &CadIr, form: &Revolved, traced: Vec<Trace>) -> Option<Vec<Trace>> {
    let tolerance = joint_tolerance(ir);
    let meets = |end: Point2, start: Point2| {
        (end.u - start.u).abs() * form.radius.max(1.0) <= tolerance
            && (end.v - start.v).abs() <= tolerance
    };
    let mut chain: Vec<Trace> = Vec::new();
    for mut line in traced {
        let [start, _] = line.ends();
        let turns = match chain.last() {
            Some(previous) => turns_to(start.u, previous.ends()[1].u),
            None => turns_to(start.u, start.u.rem_euclid(TAU)),
        };
        line.shift(turns);
        if let Some(previous) = chain.last() {
            if !meets(previous.ends()[1], line.ends()[0]) {
                return None;
            }
        }
        chain.push(line);
    }
    let (first, last) = (chain.first()?, chain.last()?);
    meets(last.ends()[1], first.ends()[0]).then_some(chain)
}

/// The trace of `coedge`'s edge: the parameter line where the edge is a
/// line along a generator or a circle about the axis at one height, checked
/// against the edge at [`SAMPLES`], or the projection of a NURBS edge onto a
/// cylinder or a cone of circular section, which names its reason where it
/// is refused.
fn coedge_trace(
    ctx: &DecodeContext<'_>,
    index: &Index<'_>,
    surface: &SurfaceGeometry,
    form: &Revolved,
    coedge: &Coedge,
) -> Result<Result<Trace, Untraced>, ResourceLimit> {
    let Some(edge) = index.edges.get(coedge.edge.as_str()).copied() else {
        return Ok(Err(Untraced::Uncovered));
    };
    let Some(curve) = edge.curve().and_then(|id| index.curves.get(id.as_str())) else {
        return Ok(Err(Untraced::Uncovered));
    };
    let Some(solved) = curve.geometry.solved() else {
        return Ok(Err(Untraced::Uncovered));
    };
    let Some(range) = edge.param_range().map(FiniteVector::get) else {
        return Ok(Err(Untraced::Uncovered));
    };
    let [from, to] = range;
    let point = |parameter: f64| {
        evaluated(curve_point(
            EvaluationAdmission::Write(ctx),
            &curve.geometry,
            parameter,
        ))
        .map(|point| point.map(cadmpeg_ir::units::FinitePoint3::get))
    };
    let (start, rate) = match solved {
        SolvedCurveGeometry::Circle(circle) => {
            let turn = circle.frame().axis().as_raw().dot(form.z);
            if (turn.abs() - 1.0).abs() > AXIS_ALIGNMENT {
                return Ok(Err(Untraced::Uncovered));
            }
            let Some(start) = point(from)?.and_then(|point| form.parameters(point)) else {
                return Ok(Err(Untraced::Uncovered));
            };
            (start, Point2::new(turn.signum(), 0.0))
        }
        SolvedCurveGeometry::Line(line) => {
            let rise = line.direction().as_raw().dot(form.z);
            let ends = [point(from)?, point(to)?];
            let Some(anchor) = ends
                .iter()
                .flatten()
                .find_map(|point| form.parameters(*point))
            else {
                return Ok(Err(Untraced::Uncovered));
            };
            let Some(first) = ends[0] else {
                return Ok(Err(Untraced::Uncovered));
            };
            let start = Point2::new(anchor.u, first.vector_from(form.origin).dot(form.z));
            (start, Point2::new(0.0, rise))
        }
        SolvedCurveGeometry::Nurbs(nurbs) => {
            if from.partial_cmp(&to) != Some(std::cmp::Ordering::Less) {
                return Ok(Err(Untraced::Uncovered));
            }
            let tolerance = super::super::stated_write_tolerance(edge.tolerance, index.ir);
            return Ok(form
                .support()
                .and_then(|support| {
                    Spline::from_curve(nurbs)
                        .and_then(|spline| spline.over(nurbs.periodic(), [from, to]))
                        .and_then(|spline| Projection::new(&spline, &support, tolerance))
                })
                .map(|projection| Trace::Projected {
                    coedge: coedge.id.clone(),
                    edge: edge.id.clone(),
                    sense: coedge.sense,
                    projection,
                })
                .map_err(|reason| {
                    Untraced::Refused(format!("edge {}: {reason}", edge.id.as_str()))
                }));
        }
        _ => return Ok(Err(Untraced::Uncovered)),
    };
    let line = Line {
        coedge: coedge.id.clone(),
        sense: coedge.sense,
        from,
        to,
        start,
        rate,
    };
    let tolerance = super::super::stated_write_tolerance(edge.tolerance, index.ir);
    for fraction in SAMPLES {
        let parameter = from + (to - from) * fraction;
        let uv = line.at(parameter);
        let (Some(on_edge), Some(on_surface)) = (
            point(parameter)?,
            evaluated(surface_point(
                EvaluationAdmission::Write(ctx),
                surface,
                uv.u,
                uv.v,
            ))?,
        ) else {
            return Ok(Err(Untraced::Uncovered));
        };
        if on_edge.distance(on_surface.get()) > tolerance {
            return Ok(Err(Untraced::Uncovered));
        }
    }
    Ok(Ok(Trace::Line(line)))
}
