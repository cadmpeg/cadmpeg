// SPDX-License-Identifier: Apache-2.0
//! The pcurves of the faces of revolution with a coedge that carries none: a
//! parameter line for each edge that follows one, a patch pcurve for another edge
//! on a cylinder or a cone of circular section, and the stated pcurve of the
//! coedge where neither exists.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::nurbs::homogeneous::HomogeneousSpline;
use cadmpeg_ir::geometry::pcurve::image::CurveImage;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId, PcurveId, VertexId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::period::whole_periods;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::topology::{Coedge, Edge, LoopBoundary, PcurveUse, Sense};
use cadmpeg_lower::parameter_line::ParameterLine;

use super::super::exact::projected::{Projection, Support};
use super::super::stated_write_tolerance;

pub(super) mod apex;
pub(super) mod band;

const AXIS_ALIGNMENT: f64 = 1.0e-9;

const HULL_WIDENING: f64 = 2.0;
// resource-cap: MAX_HULL_WIDENINGS = N
const MAX_HULL_WIDENINGS: usize = 4;

fn position(index: &ModelIndex<'_>, id: &VertexId) -> Option<Point3> {
    index
        .vertex_position(id.as_str())
        .map(|(position, _)| *position)
}

fn is_bare_ring(index: &ModelIndex<'_>, id: &LoopId) -> bool {
    index.loops(id.as_str(), StandardIndex).is_some_and(|loop_| {
        matches!(&loop_.boundary, LoopBoundary::Ring(ring) if ring.vertex_uses().is_empty())
    })
}

/// A face of revolution whose trims are computed.
struct FaceChart<'a, 'ir> {
    index: &'a ModelIndex<'a>,
    surface: &'a SurfaceGeometry,
    form: RevolvedForm,
    periods: [Option<f64>; 2],
    /// The surface that the pcurves of the face name as their support.
    support: &'a str,
    records: &'a TopologyRecords<'ir>,
}

fn projected_support(form: &RevolvedForm) -> Result<Support, String> {
    match form.profile {
        RevolvedProfile::Ruled {
            radius,
            slope,
            ratio: 1.0,
        } => Ok(Support {
            origin: form.origin,
            x: form.x,
            y: form.y,
            z: form.z,
            radius,
            slope,
        }),
        RevolvedProfile::Ruled { .. } => Err("its cone has an elliptic section".into()),
        RevolvedProfile::Circular { .. } => {
            Err("it follows no parallel and no meridian of its sphere or torus".into())
        }
    }
}

fn parameter_line(
    form: &RevolvedForm,
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
) -> Option<ParameterLine> {
    let CurveImage {
        pcurve: PcurveGeometry::Line(line),
        departure,
    } = form.image(curve, range[0])?
    else {
        return None;
    };
    if matches!(curve, SolvedCurveGeometry::Circle(_))
        && departure.tilt * departure.tilt > 2.0 * AXIS_ALIGNMENT
    {
        return None;
    }
    let line = ParameterLine::of(&line, range, range[0]);
    let ends = line.ends(Sense::Forward);
    match form.profile {
        RevolvedProfile::Ruled { .. } => ends.iter().any(|end| form.radius_at(end.v) > 0.0),
        RevolvedProfile::Circular { offset: 0.0, .. } => ends
            .iter()
            .all(|end| end.v.abs() <= FRAC_PI_2 || form.is_pole(end.v)),
        RevolvedProfile::Circular { .. } => true,
    }
    .then_some(line)
}

struct Trace {
    coedge: CoedgeId,
    sense: Sense,
    /// How far the edge may be from its image, and so from the next edge.
    tolerance: f64,
    path: Path,
}

enum Path {
    Line(ParameterLine),
    Projected {
        edge: EdgeId,
        projection: Projection,
    },
    /// A pcurve traced along an edge on a sphere or torus via `revolved_trace`.
    Traced(HomogeneousSpline),
    /// The pcurves that the coedge states, joined and run along it.
    Stated(HomogeneousSpline),
}

impl Trace {
    fn is_line(&self) -> bool {
        matches!(self.path, Path::Line(_))
    }

    fn is_stated(&self) -> bool {
        matches!(self.path, Path::Stated(_))
    }

    fn ends(&self) -> [Point2; 2] {
        let [start, end] = match &self.path {
            Path::Line(line) => return line.ends(self.sense),
            Path::Stated(spline) => return super::spline_ends(spline).map(Point2::from),
            Path::Projected { projection, .. } => projection.ends(),
            Path::Traced(spline) => super::spline_ends(spline).map(Point2::from),
        };
        self.sense.along([start, end])
    }

    fn shift(&mut self, shift: [f64; 2]) {
        match &mut self.path {
            Path::Line(line) => line.shift(shift),
            Path::Projected { projection, .. } => projection.shift(shift[0]),
            Path::Traced(spline) | Path::Stated(spline) => {
                super::shift_spline(spline, shift);
            }
        }
    }

    fn bounds(&self) -> Option<[[f64; 2]; 2]> {
        match &self.path {
            Path::Line(line) => {
                let [start, end] = line.ends(self.sense);
                Some([
                    [start.u.min(end.u), start.u.max(end.u)],
                    [start.v.min(end.v), start.v.max(end.v)],
                ])
            }
            Path::Projected { projection, .. } => Some(projection.hull().into()),
            Path::Traced(spline) | Path::Stated(spline) => {
                super::parameter_bounds(super::spline_points([spline]))
            }
        }
    }
}

type Hull = ([f64; 2], [f64; 2]);

type PatchPcurve = (CoedgeId, EdgeId, HomogeneousSpline);

#[derive(Default)]
pub(super) struct Projected {
    pub(super) hulls: HashMap<String, Hull>,
    pub(super) pcurves: HashMap<String, (PcurveId, HomogeneousSpline)>,
    pub(super) refusals: HashMap<String, String>,
    pub(super) seams: Vec<band::Seam>,
    pub(super) apexes: Vec<apex::ApexTrim>,
}

fn patch_pcurves(surface: &str, traces: &[Trace]) -> Result<(Hull, Vec<PatchPcurve>), String> {
    let mut u = [f64::INFINITY, f64::NEG_INFINITY];
    let mut v = [f64::INFINITY, f64::NEG_INFINITY];
    for trace in traces {
        let [trace_u, trace_v] = trace
            .bounds()
            .ok_or("a stated pcurve has no control point")?;
        u = [u[0].min(trace_u[0]), u[1].max(trace_u[1])];
        v = [v[0].min(trace_v[0]), v[1].max(trace_v[1])];
    }
    if FiniteVector::new(u)
        .ok()
        .and_then(|u| crate::wire::increasing_interval(u, 0, "U span").ok())
        .is_none()
        || FiniteVector::new(v)
            .ok()
            .and_then(|v| crate::wire::increasing_interval(v, 0, "V span").ok())
            .is_none()
    {
        return Err("its edges span no parameter area of its surface".into());
    }
    for _ in 0..=MAX_HULL_WIDENINGS {
        let mut pcurves = Vec::new();
        for trace in traces {
            let Path::Projected { edge, projection } = &trace.path else {
                continue;
            };
            let spline = projection
                .pcurve(u, trace.sense == Sense::Reversed)
                .map_err(|reason| format!("edge {}: {reason}", edge.as_str()))?;
            pcurves.push((trace.coedge.clone(), edge.clone(), spline));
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
    Err(format!(
        "surface {surface}: the control points of its patch pcurves leave its angular \
         interval after {MAX_HULL_WIDENINGS} widenings"
    ))
}

/// The pcurves of a face: those of its patch where an edge needs one, and the
/// traces that become parameter lines.
type FacePcurves = (Option<(Hull, Vec<PatchPcurve>)>, Vec<Trace>);

fn face_pcurves(
    ctx: &DecodeContext<'_>,
    chart: &FaceChart<'_, '_>,
    surface: &str,
    face_loops: &[Vec<&Coedge>],
) -> Result<Result<FacePcurves, String>, ResourceLimit> {
    let mut chains = Vec::with_capacity(face_loops.len());
    for coedges in face_loops {
        let mut traced = Vec::with_capacity(coedges.len());
        for coedge in coedges {
            match chart.trace(ctx, coedge)? {
                Ok(trace) => traced.push(trace),
                Err(reason) => return Ok(Err(reason)),
            }
        }
        match chart.chained(traced) {
            Ok(chain) => chains.push(chain),
            Err(reason) => return Ok(Err(reason)),
        }
    }
    let traces = match beside_each_other(chart.periods, chains) {
        Ok(traces) => traces,
        Err(reason) => return Ok(Err(reason)),
    };
    if !traces
        .iter()
        .any(|trace| matches!(trace.path, Path::Projected { .. }))
    {
        return Ok(Ok((None, traces)));
    }
    Ok(patch_pcurves(surface, &traces).map(|patch| (Some(patch), traces)))
}

/// The traces of all loops, each loop moved by the whole periods that bring its
/// middle nearest that of the first one. A loop with a stated pcurve keeps its
/// place.
fn beside_each_other(
    periods: [Option<f64>; 2],
    chains: Vec<Vec<Trace>>,
) -> Result<Vec<Trace>, String> {
    let bounds = |chain: &Vec<Trace>| {
        let ends = chain.iter().flat_map(Trace::ends);
        super::parameter_bounds(ends.map(<[f64; 2]>::from))
    };
    let held = |chain: &Vec<Trace>| chain.iter().any(Trace::is_stated);
    let first = chains.iter().find(|chain| held(chain)).or(chains.first());
    let reference = first.and_then(bounds);
    let mut traces = Vec::new();
    for mut chain in chains {
        let shift = super::turns_beside(reference, bounds(&chain), periods);
        if shift != [0.0; 2] {
            if held(&chain) {
                return Err("the stated pcurves of its loops lie on different turns".into());
            }
            for trace in &mut chain {
                trace.shift(shift);
            }
        }
        traces.append(&mut chain);
    }
    Ok(traces)
}

/// The identity and the spline that the coedge of an identity gets.
type MintedPcurve = (String, (PcurveId, HomogeneousSpline));

fn patch_identities(
    index: &ModelIndex<'_>,
    pcurves: Vec<PatchPcurve>,
) -> Result<Vec<MintedPcurve>, String> {
    pcurves
        .into_iter()
        .map(|(coedge, edge, spline)| {
            let id = super::derived_id(coedge.as_str(), "pcurve", "analytic")
                .and_then(|id| PcurveId::try_from(id).ok())
                .ok_or_else(|| {
                    format!(
                        "coedge {}: its patch pcurve has no identity",
                        coedge.as_str()
                    )
                })?;
            if index.pcurves(id.as_str(), StandardIndex).is_some() {
                return Err(format!(
                    "edge {}: the identity {} of its patch pcurve is taken",
                    edge.as_str(),
                    id.as_str()
                ));
            }
            Ok((coedge.as_str().to_owned(), (id, spline)))
        })
        .collect()
}

pub(super) fn state(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    origins: &HashMap<String, String>,
) -> Result<Projected, ResourceLimit> {
    let mut computed = Vec::new();
    let mut projected = Projected::default();
    let mut bands = Vec::new();
    let mut apexes = Vec::new();
    {
        let geometry = &ir.geometry;
        let index = ModelIndex::new_model_only(ir);
        let records = TopologyRecords::new(geometry);
        for face in &geometry.faces {
            let Some(surface) = index.surfaces(face.surface.as_str(), StandardIndex) else {
                continue;
            };
            let SurfaceGeometry::Solved(solved) = &surface.geometry else {
                continue;
            };
            let Some(form) = RevolvedForm::of(solved) else {
                continue;
            };
            let Some(face_loops) = face
                .loops
                .stated()
                .map(|id| {
                    index.loops(id.as_str(), StandardIndex).map(|loop_| {
                        loop_
                            .coedges()
                            .iter()
                            .map(|id| index.coedges(id.as_str(), StandardIndex))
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
                .all(|coedge| !coedge.pcurves.is_empty())
            {
                continue;
            }
            let chart = FaceChart {
                index: &index,
                surface: &surface.geometry,
                form,
                periods: solved.parameter_periods(),
                support: origins
                    .get(face.surface.as_str())
                    .map_or(face.surface.as_str(), String::as_str),
                records: &records,
            };
            if let Some((chain, band)) = band::seam(ctx, &chart, face, &face_loops)? {
                bands.push(band);
                computed.extend(chain);
                continue;
            }
            if let Some((chain, apex)) = apex::trim(ctx, &chart, face, &face_loops)? {
                apexes.push(apex);
                computed.extend(chain);
                continue;
            }
            let stated = face_pcurves(ctx, &chart, surface.id.as_str(), &face_loops)?.and_then(
                |(patch, traces)| {
                    let patch = patch
                        .map(|(hull, pcurves)| {
                            patch_identities(&index, pcurves).map(|pcurves| (hull, pcurves))
                        })
                        .transpose()?;
                    Ok::<_, String>((patch, traces))
                },
            );
            match stated {
                Ok((patch, traces)) => {
                    if let Some((hull, pcurves)) = patch {
                        projected.hulls.insert(face.id.as_str().to_owned(), hull);
                        projected.pcurves.extend(pcurves);
                    }
                    computed.extend(traces);
                }
                Err(reason) => {
                    projected
                        .refusals
                        .insert(face.id.as_str().to_owned(), reason);
                }
            }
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
    for trace in computed {
        let (nurbs, [from, to], isoparametric) = match trace.path {
            Path::Line(line) => {
                let Some(nurbs) = line.spline() else {
                    continue;
                };
                (nurbs, line.range(), Some(true))
            }
            Path::Traced(spline) => {
                let Ok(PcurveGeometry::Nurbs { nurbs }) = super::exact::pcurve_geometry(spline)
                else {
                    continue;
                };
                let Some([first, last]) = cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
                    nurbs.degree(),
                    nurbs.knots().as_slice(),
                    nurbs.pole_rows().count(),
                ) else {
                    continue;
                };
                (nurbs, [first, last], None)
            }
            Path::Projected { .. } | Path::Stated(_) => continue,
        };
        let Some(id) = super::derived_id(trace.coedge.as_str(), "pcurve", "analytic")
            .and_then(|id| PcurveId::try_from(id).ok())
        else {
            continue;
        };
        if pcurves.contains(&id) {
            continue;
        }
        let Some(range) = FiniteVector::new([from, to]) else {
            continue;
        };
        let parameter_range = match trace.sense {
            Sense::Forward => None,
            Sense::Reversed => DirectedParameterRange::new([to, from]).ok(),
        };
        let Some(&position) = coedges.get(&trace.coedge) else {
            continue;
        };
        let coedge = &mut ir.geometry.coedges[position];
        coedge.pcurves = vec![PcurveUse {
            isoparametric,
            parameter_range,
            ..PcurveUse::new(id.clone())
        }];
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

impl FaceChart<'_, '_> {
    /// The traces of a loop, each moved by the whole periods that start it where
    /// the one before it ends. A stated pcurve keeps its place, and the first
    /// trace starts within the first turn where the loop has none.
    fn chained(&self, mut traced: Vec<Trace>) -> Result<Vec<Trace>, String> {
        let mut walk = LoopWalk::new(self.periods);
        let mut shifts = Vec::with_capacity(traced.len());
        let mut before = traced.last().map_or(0.0, |trace| trace.tolerance);
        let last = before;
        for trace in &traced {
            let ends = trace.ends().map(<[f64; 2]>::from);
            let joint = walk.joint(ends);
            if !self
                .form
                .meets(joint.gap, ends[0][1], trace.tolerance.max(before))
            {
                return Err(format!(
                    "coedge {} starts {:?} from the end of the coedge before it in the \
                     parameters of its surface",
                    trace.coedge.as_str(),
                    joint.gap
                ));
            }
            let shift = if shifts.is_empty() {
                let start = ends[0][0];
                [whole_periods(start.rem_euclid(TAU) - start, TAU), 0.0]
            } else {
                joint.shift
            };
            walk.advance(ends, shift);
            shifts.push(shift);
            before = trace.tolerance;
        }
        let (Some(closing), Some(first)) = (walk.closing(), traced.first()) else {
            return Err("a loop of the face has no edge".into());
        };
        let tolerance = first.tolerance.max(last);
        if closing.shift != [0.0; 2] || !self.form.meets(closing.gap, first.ends()[0].v, tolerance)
        {
            return Err(format!(
                "the loop of coedge {} does not close in the parameters of its surface",
                first.coedge.as_str()
            ));
        }
        let held = traced
            .iter()
            .position(Trace::is_stated)
            .map_or([0.0; 2], |stated| shifts[stated]);
        for (trace, shift) in traced.iter_mut().zip(shifts) {
            let shift = [shift[0] - held[0], shift[1] - held[1]];
            if shift != [0.0; 2] {
                if trace.is_stated() {
                    return Err(format!(
                        "the stated pcurve of coedge {} lies on another turn than the one \
                         before it",
                        trace.coedge.as_str()
                    ));
                }
                trace.shift(shift);
            }
        }
        Ok(traced)
    }

    fn trace(
        &self,
        ctx: &DecodeContext<'_>,
        coedge: &Coedge,
    ) -> Result<Result<Trace, String>, ResourceLimit> {
        let edge = coedge.edge.as_str();
        let Some(edge) = self.index.edges(edge, StandardIndex) else {
            return Ok(Err(format!("edge {edge} is missing")));
        };
        let tolerance = stated_write_tolerance(edge.tolerance, self.index.ir());
        Ok(self
            .computed(ctx, edge, tolerance)?
            .or_else(|reason| self.stated(edge, coedge).ok_or(reason))
            .map(|path| Trace {
                coedge: coedge.id.clone(),
                sense: coedge.sense,
                tolerance,
                path,
            })
            .map_err(|reason| format!("edge {}: {reason}", edge.id.as_str())))
    }

    fn computed(
        &self,
        ctx: &DecodeContext<'_>,
        edge: &Edge,
        tolerance: f64,
    ) -> Result<Result<Path, String>, ResourceLimit> {
        let Some(curve) = edge
            .curve()
            .and_then(|id| self.index.curves(id.as_str(), StandardIndex))
        else {
            return Ok(Err("it has no curve to compute a pcurve from".into()));
        };
        let Some(solved) = curve.geometry.solved() else {
            return Ok(Err("its curve has no solved form".into()));
        };
        let Some(range) = edge.param_range().map(FiniteVector::get) else {
            return Ok(Err("it states no parameter range".into()));
        };
        if let Some(line) = parameter_line(&self.form, solved, range) {
            if line.follows(
                EvaluationAdmission::Write(ctx),
                self.index,
                self.surface,
                &curve.geometry,
                tolerance,
            )? {
                return Ok(Ok(Path::Line(line)));
            }
        }
        if let RevolvedProfile::Circular { .. } = self.form.profile {
            if let Some(solved_surface) = super::solved_surface(self.surface) {
                if let Some(nurbs) = cadmpeg_lower::revolved_trace::revolved_trace(
                    EvaluationAdmission::Write(ctx),
                    solved_surface,
                    solved,
                    range,
                    0.5 * tolerance,
                )? {
                    return Ok(Ok(Path::Traced(HomogeneousSpline::from(&nurbs))));
                }
            }
        }
        Ok(projected_support(&self.form)
            .and_then(|support| {
                let spline = HomogeneousSpline::from(&super::curve_nurbs(solved, range)?);
                Projection::new(&spline, &support, tolerance)
            })
            .map(|projection| Path::Projected {
                edge: edge.id.clone(),
                projection,
            }))
    }

    fn stated(&self, edge: &Edge, coedge: &Coedge) -> Option<Path> {
        let range = edge.param_range().map(FiniteVector::get);
        let rule = super::PcurveRule::Rebuilt;
        match super::coedge_pcurve(coedge, self.support, range, self.records, rule) {
            Ok(Some(super::CoedgePcurve {
                form: super::PcurveForm::Stated(spline),
                ..
            })) => Some(Path::Stated(spline)),
            _ => None,
        }
    }
}
