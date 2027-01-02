// SPDX-License-Identifier: Apache-2.0
//! Analytic face supports restated as exact rational B-spline surfaces, which
//! a trimmed surface (Type 144 over Type 128) can bound.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::covered_uses::{over, referenced_pcurves, visit_pole_use_lists};
use super::degrade::{ends_the_write, naming, Unwritten};
use super::same_range;
use super::{coedge_nurbs, least_resolution, TopologyIndex};
use crate::entities::curve_conversion::{turn_arc, ANGULAR_TOLERANCE};
use crate::loss::IgesLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::arc_chart::ArcChart;
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::bezier::binomial;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::periods::{band_above, ring_band, LoopWalk, RingBand, RING_BAND_SLACK};
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedPatch, RevolvedProfile};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::topology::{Face, LoopBoundary, PcurveUse, Sense};
use cadmpeg_ir::CadIr;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const RATIONAL_SLOPE_DEGREE: i32 = 6;

/// The number of times the writer halves a piece of a rational image whose
/// Bernstein weights are not all positive.
const RATIONAL_PIECE_SPLITS: u32 = 8;

pub(super) fn rational_analytic_supports<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    admit: impl Fn(&str) -> bool,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>, SeamCuts), Unwritten> {
    let forms = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| admit(surface.id.as_str()))
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(geometry) => {
                Some((surface.id.as_str(), RevolvedForm::of(geometry)?))
            }
            SurfaceGeometry::Procedural { .. } => None,
        })
        .collect::<Vec<_>>();
    if forms.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new(), SeamCuts::default()));
    }
    let ends = pcurve_ends(ctx, ir)?;
    let index = TopologyIndex::new(ir);
    let mut surfaces = Vec::new();
    let mut pcurves = BTreeMap::new();
    let mut model_space = Vec::new();
    let mut copies = Vec::new();
    let mut splits = Vec::new();
    let mut jumps = Vec::new();
    let mut refused = Vec::new();
    let mut assumed_losses = Vec::new();
    for (surface, form) in forms {
        let Some(restated) = restated_support(ctx, &ends, &index, surface, &form) else {
            continue;
        };
        let restated = match restated {
            Ok(restated) => restated,
            Err(unwritten) if ends_the_write(&unwritten.error) => return Err(unwritten),
            Err(unwritten) => {
                refused.push(unwritten);
                continue;
            }
        };
        surfaces.push((surface, restated.surface));
        pcurves.extend(restated.pcurves);
        model_space.extend(restated.model_space);
        copies.extend(restated.copies);
        splits.extend(restated.splits);
        jumps.extend(restated.jumps);
        assumed_losses.extend(restated.losses);
    }
    if let Some(unwritten) = Unwritten::together(refused) {
        return Err(unwritten);
    }
    if surfaces.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new(), SeamCuts::default()));
    }
    let mut restated = ir.clone();
    for (id, nurbs) in surfaces {
        if let Some(surface) = restated
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id.as_str() == id)
        {
            surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs));
        }
    }
    for copy in &copies {
        face_copy(&mut restated, copy);
    }
    for split in &splits {
        face_split(&mut restated, split);
    }
    let referenced = referenced_pcurves(&restated.geometry);
    restated.geometry.pcurves.retain(|pcurve| {
        let id = pcurve.id.as_str();
        referenced.contains(id) || !splits.iter().any(|split| split.source == id)
    });
    for pcurve in &mut restated.geometry.pcurves {
        if let Some(nurbs) = pcurves.remove(pcurve.id.as_str()) {
            pcurve.geometry = PcurveGeometry::Nurbs { nurbs };
        }
    }
    let mut losses = model_space_boundaries(&mut restated, &model_space);
    losses.extend(assumed_losses);
    let mut cuts = SeamCuts::default();
    let pairs = splits
        .iter()
        .filter_map(|split| match split.pieces.as_slice() {
            [(before, _), (after, _)] => Some([
                (before.as_str().to_owned(), CurveEnd::End),
                (after.as_str().to_owned(), CurveEnd::Start),
            ]),
            _ => None,
        })
        .chain(jumps);
    for mut pair in pairs {
        pair.sort();
        cuts.0.insert(pair);
    }
    Ok((Cow::Owned(restated), losses, cuts))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CurveEnd {
    Start,
    End,
}

#[derive(Default)]
pub(super) struct SeamCuts(BTreeSet<[(String, CurveEnd); 2]>);

impl SeamCuts {
    pub(super) fn cut_between(&self, first: (&str, CurveEnd), second: (&str, CurveEnd)) -> bool {
        let mut pair = [first, second].map(|(id, end)| (id.to_owned(), end));
        pair.sort();
        self.0.contains(&pair)
    }
}

fn model_space_boundaries(ir: &mut CadIr, faces: &[ModelSpaceFace]) -> Vec<LossNote> {
    let owners = faces
        .iter()
        .flat_map(|face| face.loops.iter().map(move |loop_| (loop_.as_str(), face)))
        .collect::<BTreeMap<_, _>>();
    let mut removed = BTreeMap::<String, &ModelSpaceFace>::new();
    let mut remove = |uses: &mut Vec<PcurveUse>, face| {
        for pcurve_use in uses.drain(..) {
            removed
                .entry(pcurve_use.pcurve.as_str().to_owned())
                .or_insert(face);
        }
    };
    for coedge in &mut ir.geometry.coedges {
        if let Some(&face) = owners.get(coedge.owner_loop.as_str()) {
            remove(&mut coedge.pcurves, face);
        }
    }
    for loop_ in &mut ir.geometry.loops {
        let Some(&face) = owners.get(loop_.id.as_str()) else {
            continue;
        };
        visit_pole_use_lists(loop_, |uses| remove(uses, face));
    }
    let referenced = referenced_pcurves(&ir.geometry);
    let notes = removed
        .iter()
        .filter(|(pcurve, _)| !referenced.contains(pcurve.as_str()))
        .map(|(pcurve, face)| {
            IgesLossCode::WriterPcurveOmitted.note(format!(
                "parameter curve {pcurve} of face {} was not written: the face is written on \
                 the rational Type 128 of support {} with its model-space boundary, because {}",
                face.face, face.surface, face.reason
            ))
        })
        .collect();
    ir.geometry.pcurves.retain(|pcurve| {
        referenced.contains(pcurve.id.as_str()) || !removed.contains_key(pcurve.id.as_str())
    });
    notes
}

pub(super) fn pcurve_ends<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<BTreeMap<&'ir str, [Point2; 2]>, CodecError> {
    let mut ends = BTreeMap::new();
    for pcurve in &ir.geometry.pcurves {
        let Some(range) = pcurve.parameter_range() else {
            continue;
        };
        let [start, end] = range.get();
        let at = |parameter| {
            finite_or_refusal(pcurve_uv(
                EvaluationAdmission::Write(ctx),
                &pcurve.geometry,
                parameter,
            ))
        };
        if let (Some(start), Some(end)) = (at(start)?, at(end)?) {
            ends.insert(pcurve.id.as_str(), [start.get(), end.get()]);
        }
    }
    Ok(ends)
}

pub(super) fn v_periodic(form: &RevolvedForm) -> bool {
    matches!(form.profile, RevolvedProfile::Circular { offset, .. } if offset != 0.0)
}

pub(super) fn face_sides(
    form: &RevolvedForm,
    sense: Sense,
    loops: &[LoopSpan],
) -> Option<(Vec<Point2>, [Vec<f64>; 2], bool)> {
    let mut sides: [(Vec<usize>, Vec<usize>); 2] = Default::default();
    for (position, span) in loops.iter().enumerate() {
        let (around, turn) = match span.winding {
            [0, 0] => continue,
            [turn, 0] => (0, turn),
            [0, turn] => (1, turn),
            _ => return None,
        };
        let (lowers, uppers) = &mut sides[1 - around];
        if band_above(around, turn > 0, sense == Sense::Reversed) {
            lowers.push(position);
        } else {
            uppers.push(position);
        }
    }
    let mut shifts: Vec<Point2> = loops.iter().map(|_| Point2::new(0.0, 0.0)).collect();
    let mut reach: [Vec<f64>; 2] = Default::default();
    let mut band_assumed = false;
    for (axis, (lowers, uppers)) in sides.into_iter().enumerate() {
        let periodic = axis == 0 || v_periodic(form);
        let poles = if periodic { Vec::new() } else { poles(form) };
        match (lowers.as_slice(), uppers.as_slice()) {
            ([], []) => {}
            ([lower], [upper]) => {
                let [_, low] = loops[*lower].extent[axis];
                let [high, _] = loops[*upper].extent[axis];
                if periodic {
                    match ring_band([low, high], [Some(true), Some(false)], TAU, RING_BAND_SLACK) {
                        RingBand::Above { turns, .. } => {
                            let shift = turns * TAU;
                            let shifted = &mut shifts[*upper];
                            if axis == 0 {
                                shifted.u += shift;
                            } else {
                                shifted.v += shift;
                            }
                        }
                        RingBand::SameSide | RingBand::Undecided => {
                            band_assumed = true;
                        }
                    }
                } else if high <= low {
                    return None;
                }
            }
            ([lower], []) => {
                let [_, low] = loops[*lower].extent[axis];
                reach[axis].push(if periodic {
                    low + TAU
                } else {
                    poles
                        .into_iter()
                        .filter(|pole| *pole > low)
                        .min_by(f64::total_cmp)?
                });
            }
            ([], [upper]) => {
                let [high, _] = loops[*upper].extent[axis];
                reach[axis].push(if periodic {
                    high - TAU
                } else {
                    poles
                        .into_iter()
                        .filter(|pole| *pole < high)
                        .max_by(f64::total_cmp)?
                });
            }
            _ => return None,
        }
    }
    Some((shifts, reach, band_assumed))
}

/// The direction in which a closed loop runs about a period when it travels
/// `travel` along it: 1, -1, or 0 for a loop that makes no whole turn.
pub(super) fn winding(travel: f64) -> i32 {
    let turns = (travel / TAU).round();
    if turns >= 1.0 {
        1
    } else if turns <= -1.0 {
        -1
    } else {
        0
    }
}

fn poles(form: &RevolvedForm) -> Vec<f64> {
    match form.profile {
        RevolvedProfile::Ruled { radius, slope, .. } if slope != 0.0 => vec![-radius / slope],
        RevolvedProfile::Circular { offset: 0.0, .. } => vec![-FRAC_PI_2, FRAC_PI_2],
        RevolvedProfile::Ruled { .. } | RevolvedProfile::Circular { .. } => Vec::new(),
    }
}

/// One closed loop of a face in the parameter plane of a revolved support:
/// its winding about each parameter in whole turns, and its least and
/// greatest value of each parameter.
pub(super) struct LoopSpan {
    pub(super) winding: [i32; 2],
    pub(super) extent: [[f64; 2]; 2],
}

struct Restated {
    surface: NurbsSurface,
    pcurves: BTreeMap<String, PcurveNurbs>,
    model_space: Vec<ModelSpaceFace>,
    copies: Vec<FaceCopy>,
    splits: Vec<FaceSplit>,
    jumps: Vec<[(String, CurveEnd); 2]>,
    losses: Vec<LossNote>,
}

struct FaceCopy {
    source: String,
    id: PcurveId,
    loops: BTreeSet<String>,
}

fn face_copy(ir: &mut CadIr, copy: &FaceCopy) {
    let Some(mut pcurve) = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == copy.source)
        .cloned()
    else {
        return;
    };
    pcurve.id = copy.id.clone();
    ir.geometry.pcurves.push(pcurve);
    let moved = |pcurve_use: &mut PcurveUse| {
        if pcurve_use.pcurve.as_str() == copy.source {
            pcurve_use.pcurve = copy.id.clone();
        }
    };
    for coedge in ir
        .geometry
        .coedges
        .iter_mut()
        .filter(|coedge| copy.loops.contains(coedge.owner_loop.as_str()))
    {
        coedge.pcurves.iter_mut().for_each(moved);
    }
    for loop_ in ir
        .geometry
        .loops
        .iter_mut()
        .filter(|loop_| copy.loops.contains(loop_.id.as_str()))
    {
        loop_.boundary.vertex_pcurves_mut().for_each(moved);
    }
}

struct FaceSplit {
    source: String,
    loops: BTreeSet<String>,
    pieces: Vec<(PcurveId, [f64; 2])>,
}

fn face_split(ir: &mut CadIr, split: &FaceSplit) {
    let cut = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str() == split.source)
        .and_then(|source| {
            let range = source.parameter_range()?.get();
            let pieces = split
                .pieces
                .iter()
                .map(|(id, range)| Some(over(source, id.clone(), FiniteVector::new(*range)?)))
                .collect::<Option<Vec<_>>>()?;
            Some((range[1] > range[0], pieces))
        });
    debug_assert!(
        cut.is_some(),
        "the source {} of a face split is a stored parameter curve with a general \
         range, as its exact image requires, and its pieces have finite ranges",
        split.source
    );
    let Some((ascending, pieces)) = cut else {
        return;
    };
    ir.geometry.pcurves.extend(pieces);
    let replace = |uses: &mut Vec<PcurveUse>| {
        *uses = std::mem::take(uses)
            .into_iter()
            .flat_map(|pcurve_use| {
                if pcurve_use.pcurve.as_str() != split.source {
                    return vec![pcurve_use];
                }
                let backward = pcurve_use.parameter_range.is_some_and(|range| {
                    let [start, end] = range.endpoints();
                    (end > start) != ascending
                });
                let mut pieces = split
                    .pieces
                    .iter()
                    .map(|(id, [start, end])| PcurveUse {
                        pcurve: id.clone(),
                        parameter_range: pcurve_use.parameter_range.and_then(|_| {
                            DirectedParameterRange::new(if backward {
                                [*end, *start]
                            } else {
                                [*start, *end]
                            })
                            .ok()
                        }),
                        ..pcurve_use.clone()
                    })
                    .collect::<Vec<_>>();
                if backward {
                    pieces.reverse();
                }
                pieces
            })
            .collect();
    };
    for coedge in ir
        .geometry
        .coedges
        .iter_mut()
        .filter(|coedge| split.loops.contains(coedge.owner_loop.as_str()))
    {
        replace(&mut coedge.pcurves);
    }
    for loop_ in ir
        .geometry
        .loops
        .iter_mut()
        .filter(|loop_| split.loops.contains(loop_.id.as_str()))
    {
        visit_pole_use_lists(loop_, replace);
    }
}

struct ModelSpaceFace {
    face: String,
    surface: String,
    loops: Vec<String>,
    reason: String,
}

struct Exact {
    id: String,
    range: [f64; 2],
    start: Point2,
    end: Point2,
    run: Run,
    backward: bool,
    turned: bool,
    piece: Option<usize>,
}

impl Exact {
    fn shift(&mut self, shift: Point2) {
        let moved = |point: &mut Point2| {
            *point = Point2::new(point.u + shift.u, point.v + shift.v);
        };
        moved(&mut self.start);
        moved(&mut self.end);
        if let Run::Spline(curve) = &mut self.run {
            curve.corners.iter_mut().for_each(moved);
            moved(&mut curve.shift);
        }
    }

    /// The least and the greatest value of each parameter.
    fn corners(&self) -> [Point2; 2] {
        match &self.run {
            Run::Spline(curve) => curve.corners,
            Run::Parameter | Run::Whole(_) | Run::Slanted => corners([self.start, self.end]),
        }
    }

    fn traversed(&self) -> [Point2; 2] {
        if self.backward {
            [self.end, self.start]
        } else {
            [self.start, self.end]
        }
    }

    fn traversed_ends(&self) -> [CurveEnd; 2] {
        if self.backward {
            [CurveEnd::End, CurveEnd::Start]
        } else {
            [CurveEnd::Start, CurveEnd::End]
        }
    }
}

fn corners(points: impl IntoIterator<Item = Point2>) -> [Point2; 2] {
    let bound = [f64::INFINITY, f64::NEG_INFINITY].map(|value| Point2::new(value, value));
    points.into_iter().fold(bound, |[low, high], point| {
        [
            Point2::new(low.u.min(point.u), low.v.min(point.v)),
            Point2::new(high.u.max(point.u), high.v.max(point.v)),
        ]
    })
}

/// How a parameter curve crosses the parameters of its support.
#[derive(Clone)]
enum Run {
    /// Along one parameter.
    Parameter,
    /// Across both of a circular profile, with an exact rational form.
    Whole(Slope),
    /// Straight across both, without an exact form.
    Slanted,
    /// A curve across both.
    Spline(Box<SplineRun>),
}

/// A parameter curve, the corners of its poles after a move by `shift`.
#[derive(Clone)]
struct SplineRun {
    nurbs: PcurveNurbs,
    corners: [Point2; 2],
    shift: Point2,
}

#[derive(Clone, Copy)]
struct Slope {
    p: i32,
    q: i32,
}

impl Slope {
    fn degree(self) -> Option<usize> {
        usize::try_from(self.p.unsigned_abs() + self.q.unsigned_abs()).ok()
    }
}

/// The exact parameter curves of one loop, and the loop's winding about
/// each parameter in whole turns. The first `chain` curves are those of the
/// coedges, or of the vertex, in the order of the loop.
struct LoopImages {
    images: Vec<Exact>,
    chain: usize,
    winding: [i32; 2],
}

impl LoopImages {
    fn shift(&mut self, shift: Point2) {
        for image in &mut self.images {
            image.shift(shift);
        }
    }

    fn extent(&self, axis: usize) -> Option<[f64; 2]> {
        let [low, high] = self.span().extent[axis];
        (low.is_finite() && high.is_finite()).then_some([low, high])
    }

    fn span(&self) -> LoopSpan {
        let [low, high] = corners(self.images.iter().flat_map(Exact::corners));
        LoopSpan {
            winding: self.winding,
            extent: [[low.u, high.u], [low.v, high.v]],
        }
    }
}

fn face_images(
    ends: &BTreeMap<&str, [Point2; 2]>,
    index: &TopologyIndex<'_>,
    face: &Face,
    form: &RevolvedForm,
) -> Option<Result<Vec<LoopImages>, String>> {
    let mut loops = Vec::new();
    for loop_id in face.loops.stated() {
        let loop_ = index.records.loops(loop_id.as_str())?;
        let mut uses = Vec::<&PcurveUse>::new();
        let chain;
        match &loop_.boundary {
            LoopBoundary::Vertex { pcurves, .. } => {
                uses.extend(pcurves);
                chain = uses.len();
            }
            LoopBoundary::Ring(ring) => {
                for coedge_id in ring.coedges() {
                    let coedge = index.records.coedges(coedge_id.as_str())?;
                    if coedge.pcurves.is_empty() {
                        return Some(Err(format!("coedge {coedge_id} has no parameter curve")));
                    }
                    uses.extend(&coedge.pcurves);
                }
                chain = uses.len();
                for vertex_use in ring.vertex_uses() {
                    uses.extend(&vertex_use.pcurves);
                }
            }
        }
        let mut images = Vec::new();
        let mut travel = [0.0; 2];
        let mut walk = LoopWalk::new([Some(TAU), v_periodic(form).then_some(TAU)]);
        for (position, pcurve_use) in uses.into_iter().enumerate() {
            let mut image = match exact_image(ends, index, pcurve_use, form)? {
                Ok(image) => image,
                Err(reason) => return Some(Err(reason)),
            };
            image.backward = runs_backward(pcurve_use);
            let sign = if image.backward { -1.0 } else { 1.0 };
            travel[0] += sign * (image.end.u - image.start.u);
            travel[1] += sign * (image.end.v - image.start.v);
            if position < chain {
                let joint = walk.step(image.traversed().map(Into::into));
                image.shift(joint.shift.into());
            }
            images.push(image);
        }
        let winding = travel.map(winding);
        loops.push(LoopImages {
            images,
            chain,
            winding,
        });
    }
    Some(Ok(loops))
}

/// Whether the use runs against the parameter of its curve.
pub(super) fn runs_backward(pcurve_use: &PcurveUse) -> bool {
    pcurve_use.parameter_range.is_some_and(|range| {
        let [start, end] = range.endpoints();
        end < start
    })
}

fn exact_image(
    ends: &BTreeMap<&str, [Point2; 2]>,
    index: &TopologyIndex<'_>,
    pcurve_use: &PcurveUse,
    form: &RevolvedForm,
) -> Option<Result<Exact, String>> {
    let pcurve = index.records.pcurves(pcurve_use.pcurve.as_str())?;
    let id = pcurve.id.as_str();
    let Some(range) = pcurve
        .parameter_range()
        .map(cadmpeg_ir::scalar::FiniteVector::get)
    else {
        return Some(Err(format!("parameter curve {id} states no range")));
    };
    if let Some(used) = pcurve_use.parameter_range {
        let used = used.endpoints();
        if !same_range(used, range) && !same_range(used, [range[1], range[0]]) {
            return Some(Err(format!(
                "a use of parameter curve {id} restricts its range"
            )));
        }
    }
    let Some(&[start, end]) = ends.get(id) else {
        return Some(Err(format!(
            "parameter curve {id} has no finite end points"
        )));
    };
    let points = match &pcurve.geometry {
        PcurveGeometry::Line(_) => vec![start, end],
        PcurveGeometry::Nurbs { nurbs } => nurbs
            .control_points()
            .into_iter()
            .map(cadmpeg_ir::scalar::FinitePoint2::get)
            .collect(),
        _ => {
            return Some(Err(format!(
                "parameter curve {id} is not a line or a B-spline"
            )))
        }
    };
    let exact = |run| {
        Some(Ok(Exact {
            id: id.to_owned(),
            range,
            start,
            end,
            run,
            backward: false,
            turned: false,
            piece: None,
        }))
    };
    let along = |coordinate: fn(&Point2) -> f64| {
        let first = coordinate(&points[0]);
        let constant = points
            .iter()
            .all(|point| (coordinate(point) - first).abs() <= ANGULAR_TOLERANCE);
        let steps = points
            .windows(2)
            .map(|pair| coordinate(&pair[1]) - coordinate(&pair[0]))
            .collect::<Vec<_>>();
        let monotone =
            steps.iter().all(|step| *step >= 0.0) || steps.iter().all(|step| *step <= 0.0);
        (constant, monotone)
    };
    let (constant_u, monotone_u) = along(|point| point.u);
    let (constant_v, monotone_v) = along(|point| point.v);
    if constant_u != constant_v && ((constant_u && monotone_v) || (constant_v && monotone_u)) {
        return exact(Run::Parameter);
    }
    let delta = Point2::new(end.u - start.u, end.v - start.v);
    let length = delta.u.hypot(delta.v);
    let straight = length > 0.0
        && points.iter().all(|point| {
            let offset = Point2::new(point.u - start.u, point.v - start.v);
            (offset.u * delta.v - offset.v * delta.u).abs() <= ANGULAR_TOLERANCE * length
        })
        && monotone_u
        && monotone_v;
    if straight {
        let circular = matches!(form.profile, RevolvedProfile::Circular { .. });
        let whole = whole_slope(delta).filter(|_| circular);
        return exact(whole.map_or(Run::Slanted, Run::Whole));
    }
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        return Some(Err(format!("parameter curve {id} has no length")));
    };
    let corners = corners(points);
    let past = |pole: f64| {
        corners[0].v < pole - ANGULAR_TOLERANCE && corners[1].v > pole + ANGULAR_TOLERANCE
    };
    if !v_periodic(form) && poles(form).into_iter().any(past) {
        return Some(Err(format!(
            "parameter curve {id} has poles on both sides of a pole of its support"
        )));
    }
    exact(Run::Spline(Box::new(SplineRun {
        nurbs: nurbs.clone(),
        corners,
        shift: Point2::new(0.0, 0.0),
    })))
}

fn whole_slope(delta: Point2) -> Option<Slope> {
    if delta.u == 0.0 || delta.v == 0.0 {
        return None;
    }
    (1..RATIONAL_SLOPE_DEGREE).find_map(|q| {
        (-RATIONAL_SLOPE_DEGREE..=RATIONAL_SLOPE_DEGREE)
            .filter(|p| *p != 0 && p.abs() + q <= RATIONAL_SLOPE_DEGREE)
            .find(|p| (delta.u - f64::from(*p) / f64::from(q) * delta.v).abs() <= ANGULAR_TOLERANCE)
            .map(|p| Slope { p, q })
    })
}

fn restated_support(
    ctx: &DecodeContext<'_>,
    ends: &BTreeMap<&str, [Point2; 2]>,
    index: &TopologyIndex<'_>,
    surface: &str,
    form: &RevolvedForm,
) -> Option<Result<Restated, Unwritten>> {
    let geometry = &index.ir.geometry;
    let faces = geometry
        .faces
        .iter()
        .filter(|face| face.surface.as_str() == surface)
        .collect::<Vec<_>>();
    if faces.is_empty() {
        return None;
    }
    let circular = matches!(form.profile, RevolvedProfile::Circular { .. });
    let mut curves = Vec::new();
    let mut u_extent = Extent::default();
    let mut v_extent = Extent::default();
    let mut model_space = Vec::new();
    let mut heights = Extent::default();
    let mut placed = BTreeMap::<String, [Point2; 2]>::new();
    let mut copies = Vec::new();
    let mut splits = Vec::new();
    let mut jumps = Vec::new();
    let mut losses = Vec::new();
    let mut whole = false;
    let mut images_of_faces = Vec::new();
    let extent_of = |loops: &[LoopImages], reach: &[Vec<f64>; 2], axis: usize| {
        let mut extent = Extent::default();
        for value in loops
            .iter()
            .filter_map(|images| images.extent(axis))
            .flatten()
            .chain(reach[axis].iter().copied())
        {
            extent.include(value);
        }
        extent.bounds()
    };
    for face in faces {
        if face.loops.stated().next().is_none() {
            if !circular {
                return Some(Err(naming(face.id.as_str())(CodecError::NotImplemented(
                    format!(
                        "IGES restated support {surface}: a cylinder or cone face that states no loop has no finite domain"
                    ),
                ))));
            }
            whole = true;
            continue;
        }
        let one_turn = |mut loops: Vec<LoopImages>| {
            let spans = loops.iter().map(LoopImages::span).collect::<Vec<_>>();
            let (shifts, reach, band_assumed) = face_sides(form, face.sense, &spans)
                .unwrap_or_else(|| {
                    (
                        loops.iter().map(|_| Point2::new(0.0, 0.0)).collect(),
                        Default::default(),
                        true,
                    )
                });
            for (images, shift) in loops.iter_mut().zip(shifts) {
                images.shift(shift);
            }
            for (axis, parameter) in [(0, "azimuth"), (1, "tube angle")] {
                if axis == 1 && !v_periodic(form) {
                    continue;
                }
                windowed(&mut loops, axis, &reach[axis]);
                if extent_of(&loops, &reach, axis)
                    .is_some_and(|[low, high]| high - low > TAU + ANGULAR_TOLERANCE)
                {
                    return Err(format!(
                        "no one turn of the {parameter} holds the loops of the face"
                    ));
                }
            }
            Ok((loops, reach, band_assumed))
        };
        match face_images(ends, index, face, form)?.and_then(one_turn) {
            Ok((loops, reach, band_assumed)) => {
                if band_assumed && v_periodic(form) {
                    losses.push(IgesLossCode::WriterTorusBandAssumed.note(format!(
                        "torus face {} of support {surface} has an undecided ring band; \
                         keeping the stated band",
                        face.id
                    )));
                }
                images_of_faces.push((face, loops, reach));
            }
            Err(reason) => {
                if !circular {
                    for height in edge_heights(ctx, index, face, form)? {
                        heights.include(height);
                    }
                }
                model_space.push(ModelSpaceFace {
                    face: face.id.as_str().to_owned(),
                    surface: surface.to_owned(),
                    loops: face
                        .loops
                        .stated()
                        .map(|loop_| loop_.as_str().to_owned())
                        .collect(),
                    reason,
                });
            }
        }
    }
    for (axis, parameter) in [(0, "azimuth"), (1, "tube angle")] {
        if axis == 1 && !v_periodic(form) {
            continue;
        }
        let extents = images_of_faces
            .iter()
            .map(|(_, loops, reach)| extent_of(loops, reach, axis))
            .collect::<Vec<_>>();
        let (window, placements) = shared_window(&extents);
        for ((face, loops, reach), turns) in images_of_faces.iter_mut().zip(placements) {
            let Some(turns) = turns else {
                return Some(Err(naming(face.id.as_str())(CodecError::NotImplemented(
                    format!(
                        "IGES restated support {surface}: the turn of the {parameter} from {} that holds the most faces of the support does not hold face {}",
                        window.unwrap_or(0.0),
                        face.id
                    ),
                ))));
            };
            for images in loops.iter_mut() {
                images.shift(along(axis, turns));
            }
            for value in &mut reach[axis] {
                *value += turns;
            }
        }
    }
    for (face, loops, reach) in images_of_faces {
        let face_key = face.id.as_str().replace('#', "/");
        let mut own = BTreeSet::new();
        let mut pieces = BTreeMap::<String, Vec<(usize, PcurveId, [f64; 2])>>::new();
        let mut renamed = BTreeMap::<String, String>::new();
        let mut chains = Vec::new();
        for loop_images in loops {
            let mut chain = Vec::new();
            for mut image in loop_images.images {
                let source = image.id.clone();
                if let Some(piece) = image.piece {
                    image.id = crate::ids::writer_id(
                        "pcurve",
                        &source,
                        format_args!("@{face_key}/{piece}"),
                    );
                }
                if chain.len() < loop_images.chain {
                    chain.push((image.id.clone(), image.traversed_ends(), image.turned));
                }
                if !own.insert(image.id.clone()) {
                    continue;
                }
                if let Some(piece) = image.piece {
                    pieces.entry(source).or_default().push((
                        piece,
                        PcurveId::try_from(image.id.as_str()).ok()?,
                        image.range,
                    ));
                }
                for point in image.corners() {
                    u_extent.include(point.u);
                    v_extent.include(point.v);
                }
                let ends = [image.start, image.end];
                match placed.get(&image.id) {
                    None => {
                        placed.insert(image.id.clone(), ends);
                        curves.push(image);
                    }
                    Some(first) if same_ends(*first, ends) => {}
                    Some(_) => {
                        let id = PcurveId::try_from(crate::ids::writer_id(
                            "pcurve",
                            &image.id,
                            format_args!("@{face_key}"),
                        ))
                        .ok()?;
                        copies.push(FaceCopy {
                            source: image.id.clone(),
                            id: id.clone(),
                            loops: face
                                .loops
                                .stated()
                                .map(|loop_| loop_.as_str().to_owned())
                                .collect(),
                        });
                        renamed.insert(image.id.clone(), id.as_str().to_owned());
                        id.as_str().clone_into(&mut image.id);
                        curves.push(image);
                    }
                }
            }
            chains.push(chain);
        }
        for chain in chains {
            let mut before = None;
            for (id, [leading, trailing], turned) in chain {
                let id = renamed.get(&id).cloned().unwrap_or(id);
                if let Some(before) = before.filter(|_| turned) {
                    jumps.push([before, (id.clone(), leading)]);
                }
                before = Some((id, trailing));
            }
        }
        let face_loops = face
            .loops
            .stated()
            .map(|loop_| loop_.as_str().to_owned())
            .collect::<BTreeSet<_>>();
        for (source, mut cut) in pieces {
            cut.sort_by_key(|(piece, ..)| *piece);
            splits.push(FaceSplit {
                source,
                loops: face_loops.clone(),
                pieces: cut.into_iter().map(|(_, id, range)| (id, range)).collect(),
            });
        }
        let [u_reach, v_reach] = reach;
        for u in u_reach {
            u_extent.include(u);
        }
        for v in v_reach {
            v_extent.include(v);
        }
    }
    let full = |extent: &Extent| {
        let low = extent.0.map_or(-PI, |[low, _]| low);
        [low, low + TAU]
    };
    let whole = whole || !model_space.is_empty();
    let [u_start, u_end] = if whole {
        full(&u_extent)
    } else {
        u_extent.bounds()?
    };
    let [v_start, v_end] = match form.profile {
        RevolvedProfile::Circular { offset, .. } if whole => {
            if offset == 0.0 {
                [-FRAC_PI_2, FRAC_PI_2]
            } else {
                full(&v_extent)
            }
        }
        RevolvedProfile::Circular { .. } => v_extent.bounds()?,
        RevolvedProfile::Ruled { .. } => {
            if let Some([low, high]) = heights.0 {
                v_extent.include(low);
                v_extent.include(high);
                for apex in poles(form) {
                    if low >= apex || high <= apex {
                        v_extent.include(apex);
                    }
                }
            }
            v_extent.bounds()?
        }
    };
    let u_arc = turn_arc([u_start, u_end])?;
    match form.profile {
        RevolvedProfile::Ruled { .. } => {
            let ends = [v_start, v_end].map(|v| form.end_radius(v));
            if ends.iter().any(|end| *end < 0.0) || ends.iter().all(|end| *end <= 0.0) {
                return None;
            }
        }
        RevolvedProfile::Circular { .. } => {
            turn_arc([v_start, v_end])?;
        }
    }
    let RevolvedPatch {
        surface,
        profile: v_arc,
    } = form.patch(u_arc, false, [v_start, v_end], false).ok()?;
    let within = |point: Point2| {
        let v = v_arc.map_or(Some(point.v), |arc| angle_on(&arc, point.v))?;
        Some(Point2::new(angle_on(&u_arc, point.u)?, v))
    };
    let map = |point: Point2| {
        let point = within(point)?;
        let v = v_arc.map_or(point.v, |arc| arc.parameter(point.v));
        Some(Point2::new(u_arc.parameter(point.u), v))
    };
    let line = |[start, end]: [f64; 2], poles: [Point2; 2]| {
        let knots = vec![start, start, end, end];
        PcurveNurbs::from_lanes(1, knots, poles.to_vec(), None, false).ok()
    };
    let mut pcurves = BTreeMap::new();
    for curve in curves {
        let restate = |source: PcurveNurbs| {
            ArcChart::new(Some(u_arc).into(), v_arc.into()).restate_trim(
                EvaluationAdmission::Write(ctx),
                source,
                curve.range,
                form.speeds([v_start, v_end]),
                least_resolution(index.ir),
            )
        };
        let drawn = match (&curve.run, &v_arc) {
            (Run::Whole(slope), Some(v_arc)) => Ok(rational_line(
                &u_arc,
                v_arc,
                curve.start,
                curve.end,
                *slope,
                curve.range,
            )),
            (Run::Slanted, _) => restate(line(
                curve.range,
                [within(curve.start)?, within(curve.end)?],
            )?),
            (Run::Spline(curved), _) => {
                let mut source = curved.nurbs.clone();
                let moved = source.try_map_control_points_in_place(|point| {
                    let (point, shift) = (point.get(), curved.shift);
                    let point = Point2::new(point.u + shift.u, point.v + shift.v);
                    within(point).and_then(FinitePoint2::new).ok_or(())
                });
                moved.ok()?;
                restate(source)
            }
            _ => Ok(line(curve.range, [map(curve.start)?, map(curve.end)?])),
        };
        match drawn {
            Ok(nurbs) => pcurves.insert(curve.id, nurbs?),
            Err(limit) => return Some(Err(CodecError::from(limit).into())),
        };
    }
    Some(Ok(Restated {
        surface,
        pcurves,
        model_space,
        copies,
        splits,
        jumps,
        losses,
    }))
}

fn window_turns(start: f64, low: f64) -> f64 {
    ((start - low - ANGULAR_TOLERANCE) / TAU).ceil() * TAU
}

fn along(axis: usize, value: f64) -> Point2 {
    if axis == 0 {
        Point2::new(value, 0.0)
    } else {
        Point2::new(0.0, value)
    }
}

fn shared_window(extents: &[Option<[f64; 2]>]) -> (Option<f64>, Vec<Option<f64>>) {
    let placed = |start: f64| {
        extents
            .iter()
            .map(|extent| match extent {
                None => Some(0.0),
                Some([low, high]) => {
                    let turns = window_turns(start, *low);
                    (high + turns <= start + TAU + ANGULAR_TOLERANCE).then_some(turns)
                }
            })
            .collect::<Vec<_>>()
    };
    let held = |turns: &[Option<f64>]| turns.iter().flatten().count();
    let mut window: Option<(f64, Vec<Option<f64>>)> = None;
    for [start, _] in extents.iter().flatten() {
        let candidate = placed(*start);
        if window
            .as_ref()
            .is_none_or(|(_, window)| held(&candidate) > held(window))
        {
            window = Some((*start, candidate));
        }
    }
    window.map_or_else(
        || (None, extents.iter().map(|_| Some(0.0)).collect()),
        |(start, turns)| (Some(start), turns),
    )
}

fn windowed(loops: &mut [LoopImages], axis: usize, reach: &[f64]) {
    let other = 1 - axis;
    let extents = |turning: bool| {
        loops
            .iter()
            .filter(|images| images.winding[other] == 0 && (turning || images.winding[axis] == 0))
            .filter_map(|images| images.extent(axis))
            .collect::<Vec<_>>()
    };
    let (moved, whole) = (extents(true), extents(false));
    let width = |start: f64, extents: &[[f64; 2]]| {
        extents
            .iter()
            .map(|[low, high]| high + window_turns(start, *low) - start)
            .fold(0.0, f64::max)
    };
    let start = loops
        .iter()
        .filter(|images| images.winding[other] != 0)
        .filter_map(|images| images.extent(axis))
        .map(|[low, _]| low)
        .chain(reach.iter().copied())
        .min_by(f64::total_cmp)
        .or_else(|| {
            moved
                .iter()
                .map(|[start, _]| {
                    let misfit = width(*start, &whole) > TAU + ANGULAR_TOLERANCE;
                    (*start, misfit, width(*start, &moved))
                })
                .min_by(|first, second| first.1.cmp(&second.1).then(first.2.total_cmp(&second.2)))
                .map(|(start, ..)| start)
        });
    let Some(start) = start else {
        return;
    };
    for images in loops.iter_mut().filter(|images| images.winding[other] == 0) {
        if images.winding[axis] == 0 {
            if let Some([low, _]) = images.extent(axis) {
                images.shift(along(axis, window_turns(start, low)));
            }
        } else {
            let mut chain = std::mem::take(&mut images.images);
            let poles = chain.split_off(images.chain);
            let mut placed = Vec::<Exact>::new();
            let mut turns = None;
            for image in chain {
                let low = image_low(&image, axis);
                let current = *turns.get_or_insert_with(|| window_turns(start, low));
                let (pieces, next) = windowed_image(image, axis, start, current);
                turns = Some(next);
                if pieces.first().is_some_and(|piece| piece.turned) {
                    if let Some(before) = placed.last_mut() {
                        before.piece.get_or_insert(0);
                    }
                }
                placed.extend(pieces);
            }
            images.chain = placed.len();
            for image in poles {
                let turns = window_turns(start, image_low(&image, axis));
                placed.extend(windowed_image(image, axis, start, turns).0);
            }
            images.images = placed;
        }
    }
}

fn image_low(image: &Exact, axis: usize) -> f64 {
    if axis == 0 {
        image.corners()[0].u
    } else {
        image.corners()[0].v
    }
}

fn windowed_image(mut image: Exact, axis: usize, start: f64, turns: f64) -> (Vec<Exact>, f64) {
    let coordinate = |point: Point2| if axis == 0 { point.u } else { point.v };
    image.shift(along(axis, turns));
    let (from, to) = (coordinate(image.start), coordinate(image.end));
    let [low, high] = image.corners().map(coordinate);
    let end = start + TAU;
    let (cut, back) = if high > end + ANGULAR_TOLERANCE {
        (end, -TAU)
    } else if low < start - ANGULAR_TOLERANCE {
        (start, TAU)
    } else {
        return (vec![image], turns);
    };
    if high - low > TAU + ANGULAR_TOLERANCE {
        return (vec![image], turns);
    }
    let past = if back < 0.0 {
        low >= cut - ANGULAR_TOLERANCE
    } else {
        high <= cut + ANGULAR_TOLERANCE
    };
    if past {
        image.shift(along(axis, back));
        image.turned = true;
        image.piece = Some(0);
        return (vec![image], turns + back);
    }
    if matches!(image.run, Run::Spline(_)) {
        return (vec![image], turns);
    }
    let fraction = (cut - from) / (to - from);
    let [first, last] = image.range;
    let parameter = fraction.mul_add(last - first, first);
    let point = Point2::new(
        fraction.mul_add(image.end.u - image.start.u, image.start.u),
        fraction.mul_add(image.end.v - image.start.v, image.start.v),
    );
    let point = if axis == 0 {
        Point2::new(cut, point.v)
    } else {
        Point2::new(point.u, cut)
    };
    let mut head = Exact {
        id: image.id.clone(),
        range: [first, parameter],
        start: image.start,
        end: point,
        run: image.run.clone(),
        backward: image.backward,
        turned: false,
        piece: Some(0),
    };
    let mut tail = Exact {
        id: image.id,
        range: [parameter, last],
        start: point,
        end: image.end,
        run: image.run,
        backward: image.backward,
        turned: false,
        piece: Some(1),
    };
    let head_past = (from > to) == (back < 0.0);
    if head_past {
        head.shift(along(axis, back));
    } else {
        tail.shift(along(axis, back));
    }
    let next = if head_past == image.backward {
        turns + back
    } else {
        turns
    };
    (vec![head, tail], next)
}

fn same_ends(first: [Point2; 2], second: [Point2; 2]) -> bool {
    first.iter().zip(&second).all(|(first, second)| {
        (first.u - second.u).abs() <= ANGULAR_TOLERANCE
            && (first.v - second.v).abs() <= ANGULAR_TOLERANCE
    })
}

fn edge_heights(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    face: &Face,
    form: &RevolvedForm,
) -> Option<Vec<f64>> {
    let mut heights = Vec::new();
    for loop_id in face.loops.stated() {
        let loop_ = index.records.loops(loop_id.as_str())?;
        for coedge_id in loop_.coedges() {
            let coedge = index.records.coedges(coedge_id.as_str())?;
            let (_, nurbs, _) = coedge_nurbs(ctx, index, coedge)?;
            heights.extend(nurbs.control_points().into_iter().map(|point| {
                let point = point.get();
                Vector3::new(
                    point.x - form.origin.x,
                    point.y - form.origin.y,
                    point.z - form.origin.z,
                )
                .dot(form.z)
            }));
        }
    }
    Some(heights)
}

/// The exact image on the parameters of the restated sphere or torus of the
/// parameter line from `start` to `end` of slope `p / q`, over `range`.
///
/// On a span of each arc the restated parameter is an affine function of
/// `tan((θ - c) / 2)` for the span centre `c`. Along the line, `θ_u / 2 =
/// α_u + p x` and `θ_v / 2 = α_v + q x`, and `tan(α + n x)` is a rational
/// function of `w = tan x` of degree `|n|`: with `(1 + i w)^n = D + i N`, it is
/// `(N cos α + D sin α) / (D cos α - N sin α)`. Each piece between span
/// boundaries is therefore a rational Bézier curve of degree `|p| + q`. Its
/// knots are the parameters of the line at the piece ends, and its middle is
/// at the line parameter of the piece middle.
fn rational_line(
    u_arc: &RationalArc,
    v_arc: &RationalArc,
    start: Point2,
    end: Point2,
    slope: Slope,
    range: [f64; 2],
) -> Option<PcurveNurbs> {
    let delta = Point2::new(end.u - start.u, end.v - start.v);
    let mut breaks = vec![0.0, 1.0];
    for (arc, origin, extent) in [(u_arc, start.u, delta.u), (v_arc, start.v, delta.v)] {
        breaks.extend(
            arc.joints()
                .map(|joint| (joint - origin) / extent)
                .filter(|s| *s > 0.0 && *s < 1.0),
        );
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|later, earlier| *later - *earlier <= ANGULAR_TOLERANCE);
    let line = Line {
        start,
        delta,
        k: delta.v / f64::from(slope.q),
        slope,
    };
    let mut pieces = Vec::new();
    for pair in breaks.windows(2) {
        line.pieces(
            u_arc,
            v_arc,
            [pair[0], pair[1]],
            RATIONAL_PIECE_SPLITS,
            &mut pieces,
        )?;
    }
    let degree = slope.degree()?;
    let last = pieces.len().checked_sub(1)?;
    let knot = |s: f64| (range[1] - range[0]).mul_add(s, range[0]);
    let mut knots: Vec<f64> = Vec::new();
    for _ in 0..=degree {
        knots.push(range[0]);
    }
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for (position, ([_, s1], piece_points, piece_weights)) in pieces.into_iter().enumerate() {
        let scale = weights
            .last()
            .map_or(1.0, |previous: &f64| previous / piece_weights[0]);
        let skip = usize::from(position > 0);
        points.extend(piece_points.into_iter().skip(skip));
        weights.extend(
            piece_weights
                .into_iter()
                .skip(skip)
                .map(|weight| weight * scale),
        );
        if position == last {
            for _ in 0..=degree {
                knots.push(range[1]);
            }
        } else {
            let value = knot(s1);
            for _ in 0..degree {
                knots.push(value);
            }
        }
    }
    PcurveNurbs::from_lanes(
        u32::try_from(degree).ok()?,
        knots,
        points,
        Some(weights),
        false,
    )
    .ok()
}

/// One rational Bézier piece of the image of a line: its interval of the
/// line parameter, its poles and its weights.
type Piece = ([f64; 2], Vec<Point2>, Vec<f64>);

struct Line {
    start: Point2,
    delta: Point2,
    k: f64,
    slope: Slope,
}

impl Line {
    /// Appends the rational Bézier pieces of the image over `[s0, s1]`,
    /// halving a piece whose weights are not all positive at most `splits`
    /// times.
    fn pieces(
        &self,
        u_arc: &RationalArc,
        v_arc: &RationalArc,
        [s0, s1]: [f64; 2],
        splits: u32,
        pieces: &mut Vec<Piece>,
    ) -> Option<()> {
        let middle = 0.5 * (s0 + s1);
        if let Some((points, weights)) = self.piece(u_arc, v_arc, [s0, s1]) {
            pieces.push(([s0, s1], points, weights));
            return Some(());
        }
        let splits = splits.checked_sub(1)?;
        self.pieces(u_arc, v_arc, [s0, middle], splits, pieces)?;
        self.pieces(u_arc, v_arc, [middle, s1], splits, pieces)
    }

    /// The rational Bézier form of the image over `[s0, s1]`, absent when a
    /// weight is not positive.
    fn piece(
        &self,
        u_arc: &RationalArc,
        v_arc: &RationalArc,
        [s0, s1]: [f64; 2],
    ) -> Option<(Vec<Point2>, Vec<f64>)> {
        let middle = 0.5 * (s0 + s1);
        // `x = k (s - middle) / 2`, and `w = tan x` runs over `[-t, t]`.
        let half = (0.25 * self.k * (s1 - s0)).portable_tan();
        let tangent = [-half, 2.0 * half];
        let axis = |arc: &RationalArc, origin: f64, extent: f64, power: i32| {
            let angle = extent.mul_add(middle, origin);
            let span = arc.span_at(angle_on(arc, angle)?);
            let sweep = span[1] - span[0];
            let alpha = 0.5 * (angle - 0.5 * (span[0] + span[1]));
            let (sin, cos) = alpha.sin_cos();
            let (real, imaginary) = Polynomial::tangent_multiple(tangent, power);
            let numerator = real.scaled(sin).plus(&imaginary.scaled(cos));
            let denominator = real.scaled(cos).plus(&imaginary.scaled(-sin));
            Some((
                span[0] + 0.5 * sweep,
                sweep / (2.0 * (0.25 * sweep).portable_tan()),
                numerator,
                denominator,
            ))
        };
        let (u_base, u_gain, u_x, u_y) = axis(u_arc, self.start.u, self.delta.u, self.slope.p)?;
        let (v_base, v_gain, v_x, v_y) = axis(v_arc, self.start.v, self.delta.v, self.slope.q)?;
        let weight = u_y.times(&v_y);
        let u = weight.scaled(u_base).plus(&u_x.times(&v_y).scaled(u_gain));
        let v = weight.scaled(v_base).plus(&v_x.times(&u_y).scaled(v_gain));
        let degree = self.slope.degree()?;
        let [weight, u, v] = [weight, u, v].map(|polynomial| polynomial.bernstein(degree));
        let weight = weight?;
        if weight.iter().any(|weight| *weight <= 0.0) {
            return None;
        }
        let points = u?
            .into_iter()
            .zip(v?)
            .zip(&weight)
            .map(|((u, v), weight)| Point2::new(u / weight, v / weight))
            .collect();
        Some((points, weight))
    }
}

#[derive(Clone)]
struct Polynomial(Vec<f64>);

impl Polynomial {
    fn tangent_multiple(w: [f64; 2], n: i32) -> (Self, Self) {
        let sign = if n < 0 { -1.0 } else { 1.0 };
        let step = Self(vec![sign * w[0], sign * w[1]]);
        let (mut real, mut imaginary) = (Self(vec![1.0]), Self(vec![0.0]));
        for _ in 0..n.unsigned_abs() {
            let next_real = real.plus(&imaginary.times(&step).scaled(-1.0));
            imaginary = imaginary.plus(&real.times(&step));
            real = next_real;
        }
        (real, imaginary)
    }

    fn scaled(&self, factor: f64) -> Self {
        Self(self.0.iter().map(|value| value * factor).collect())
    }

    fn plus(&self, other: &Self) -> Self {
        let length = self.0.len().max(other.0.len());
        Self(
            (0..length)
                .map(|index| {
                    self.0.get(index).copied().unwrap_or(0.0)
                        + other.0.get(index).copied().unwrap_or(0.0)
                })
                .collect(),
        )
    }

    fn times(&self, other: &Self) -> Self {
        Self(
            (1..self.0.len() + other.0.len())
                .map(|terms| {
                    let power = terms - 1;
                    self.0
                        .iter()
                        .enumerate()
                        .filter_map(|(i, left)| Some(left * other.0.get(power.checked_sub(i)?)?))
                        .sum::<f64>()
                })
                .collect(),
        )
    }

    /// The Bernstein coefficients on `[0, 1]` of degree `degree`, absent when
    /// the polynomial has a higher degree.
    fn bernstein(&self, degree: usize) -> Option<Vec<f64>> {
        if self.0.len() > degree + 1 {
            return None;
        }
        (0..=degree)
            .map(|i| {
                (0..=i).try_fold(0.0, |sum, j| {
                    let coefficient = self.0.get(j).copied().unwrap_or(0.0);
                    Some(sum + coefficient * binomial(i, j)? / binomial(degree, j)?)
                })
            })
            .collect()
    }
}

#[derive(Default)]
struct Extent(Option<[f64; 2]>);

impl Extent {
    fn include(&mut self, value: f64) {
        let [low, high] = self.0.get_or_insert([value, value]);
        *low = low.min(value);
        *high = high.max(value);
    }

    fn bounds(&self) -> Option<[f64; 2]> {
        self.0.filter(|[low, high]| high > low)
    }
}

fn angle_on(arc: &RationalArc, angle: f64) -> Option<f64> {
    let [first, last] = arc.range();
    (angle >= first - ANGULAR_TOLERANCE && angle <= last + ANGULAR_TOLERANCE)
        .then(|| angle.clamp(first, last))
}

#[cfg(test)]
mod tests;
