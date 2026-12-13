// SPDX-License-Identifier: Apache-2.0
//! INTERSECTION curve records of the transmit writer.
//!
//! A surface-intersection construction whose solved cache is its degree-1
//! chart becomes one type-38 INTERSECTION record over its support surfaces,
//! one type-40 CHART record of the chart points, and two type-41 LIMIT records
//! that state the chart endpoints as hard limits. A partition chart states its
//! parameters by the chord rule `t_0 = base_parameter`,
//! `t_{k+1} = t_k + chord_k · base_scale`, with chords in metres, so the cache
//! knots must follow that rule. The written base scale is the one whose chord
//! rule reproduces each cache knot exactly, where one exists. The chart
//! chordal error states the cache fit tolerance of the construction.
//!
//! A support side whose pcurve is a complete degree-1 lane with one parameter
//! pair for each chart point and distinct pairs for distinct consecutive
//! chart points states that lane in a type-204 `INTERSECTION_DATA` record, in
//! the parameter order and units of a parameter-space curve on the same
//! support, when the reader transfers it. The reader transfers the lane of a
//! construction whose effective cache fit tolerance does not exceed the chart
//! chordal error. The lane of a construction with a raised effective
//! tolerance transfers when every lane pair evaluates on the written support
//! within the chordal error plus the stated cache fit tolerances of the
//! written blend spines below that support; the writer states it when each
//! coedge on a face of a support along the edge of the construction holds a
//! pcurve. A stream that states such a
//! record declares the `intersection_data` field of INTERSECTION at its first
//! use.

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsPoles3;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, intersection_curves::IntcurveSupportSide,
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::SumSquaresUnitVector3;

use super::super::EmitterProfile;
use super::declaration::{declare, pointer, value, variable, Descriptor};
use super::{kind, metres, metres_vec, node, node_with_count, offset_refusal, Sink, NULL_REAL};
use crate::xt::carrier::geometry_work::GeometryWorkBudget;
use crate::xt::carrier::support_uv::{pcurve_holds_null_parameter, serialized_lane_transfers};
use crate::xt::driver::MISSING_TOLERANCE;
use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::index::ModelIndex;

/// The largest difference, relative to the chart parameter span, between a
/// cache knot and the chord-rule parameter of its chart point.
const CHART_PARAMETER_RELATIVE_TOLERANCE: f64 = 1.0e-12;

/// The hard-limit type of a LIMIT record.
const HARD_LIMIT: u8 = b'L';

/// The chart of one surface-intersection construction.
#[derive(Clone)]
pub(in crate::xt::encode) struct Chart {
    /// The support surfaces in construction order.
    pub(in crate::xt::encode) supports: [Option<SurfaceId>; 2],
    points: Vec<Point3>,
    base_parameter: f64,
    base_scale: f64,
    /// The cache fit tolerance in document length units.
    chordal_error: f64,
    /// The complete support-UV lane of each support side in model
    /// parameters, one pair for each chart point.
    pub(in crate::xt::encode) lanes: [Option<Vec<Point2>>; 2],
    /// Whether the effective cache fit tolerance of the construction does not
    /// exceed the chordal error.
    certified: bool,
}

impl Chart {
    /// The lanes that the reader transfers from the written model `index`.
    /// The lanes of a construction with a raised effective tolerance are
    /// stated only when `attached` holds on both supports: the reader
    /// attaches a stated lane to a coedge through its chart-end witness, and
    /// it completes the lane of one support from the stated lane of the
    /// other.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when a lane evaluation refuses to continue.
    pub(in crate::xt::encode) fn transferred_lanes(
        &self,
        index: &ModelIndex<'_>,
        budget: &GeometryWorkBudget<'_>,
        attached: impl Fn(&SurfaceId) -> bool,
    ) -> Result<[Option<&[Point2]>; 2], ResourceLimit> {
        let mut lanes = [None, None];
        if !self.certified && !self.supports.iter().flatten().all(&attached) {
            return Ok(lanes);
        }
        for (side, transferred) in lanes.iter_mut().enumerate() {
            let (Some(lane), Some(surface)) = (&self.lanes[side], &self.supports[side]) else {
                continue;
            };
            if self.certified
                || serialized_lane_transfers(
                    index,
                    surface,
                    &self.points,
                    lane,
                    self.chordal_error,
                    budget,
                )?
            {
                *transferred = Some(lane.as_slice());
            }
        }
        Ok(lanes)
    }
}

/// The carriers and procedural constructions of one model by identity, and the
/// surfaces that carry a face.
pub(in crate::xt::encode) struct ChartIndex<'a> {
    face_surfaces: BTreeSet<&'a SurfaceId>,
    surfaces: BTreeMap<&'a SurfaceId, &'a Surface>,
    curves: BTreeMap<&'a CurveId, &'a Curve>,
    procedural_curves: BTreeMap<&'a ProceduralCurveId, &'a ProceduralCurve>,
    procedural_surfaces: BTreeMap<&'a ProceduralSurfaceId, &'a ProceduralSurface>,
}

impl<'a> ChartIndex<'a> {
    pub(in crate::xt::encode) fn new(ir: &'a CadIr) -> Self {
        let model = &ir.geometry;
        Self {
            face_surfaces: model.faces.iter().map(|face| &face.surface).collect(),
            surfaces: model
                .surfaces
                .iter()
                .map(|surface| (&surface.id, surface))
                .collect(),
            curves: model
                .curves
                .iter()
                .map(|curve| (&curve.id, curve))
                .collect(),
            procedural_curves: model
                .procedural_curves
                .iter()
                .map(|procedural| (&procedural.id, procedural))
                .collect(),
            procedural_surfaces: model
                .procedural_surfaces
                .iter()
                .map(|procedural| (&procedural.id, procedural))
                .collect(),
        }
    }
}

/// Whether a support may be a cacheless rolling-ball blend.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::xt::encode) enum BlendSupports {
    /// A blend support refuses the chart.
    Refused,
    /// A constant-radius circular blend whose supports and spine the writer
    /// states is a written support.
    Admitted,
}

/// The chart of the surface-intersection construction that `geometry` names,
/// when its solved cache is a degree-1 chart whose knots follow the partition
/// chord rule and the transmit writer states each support surface.
pub(in crate::xt::encode) fn chart(
    index: &ChartIndex<'_>,
    geometry: &CurveGeometry,
    blends: BlendSupports,
) -> Option<Chart> {
    let CurveGeometry::Procedural {
        construction,
        cache: Some(SolvedCurveGeometry::Nurbs(cache)),
    } = geometry
    else {
        return None;
    };
    let procedural = *index.procedural_curves.get(construction)?;
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        return None;
    };
    let chordal_error = procedural.stated_cache_fit_tolerance()?.get();
    let [first, second] = context.sides();
    let primary = first
        .surface
        .as_ref()
        .filter(|surface| written_support(index, surface, blends, &mut SupportWalk::default()))?;
    if let Some(secondary) = &second.surface {
        if secondary == primary
            || !written_support(index, secondary, blends, &mut SupportWalk::default())
        {
            return None;
        }
    }
    if cache.degree() != 1 || cache.periodic() {
        return None;
    }
    let NurbsPoles3::Polynomial { points } = cache.pole_rows() else {
        return None;
    };
    let points: Vec<Point3> = points.iter().map(|point| point.get()).collect();
    let knots = cache.knots().as_slice();
    if points.len() < 2 || knots.len() != points.len() + 2 {
        return None;
    }
    let parameters = &knots[1..=points.len()];
    if knots.first() != parameters.first() || knots.last() != parameters.last() {
        return None;
    }
    let base_parameter = *parameters.first()?;
    let span = *parameters.last()? - base_parameter;
    let chord_length: f64 = points
        .windows(2)
        .map(|pair| Point3::distance(pair[0], pair[1]) / 1000.0)
        .sum();
    if !(span > 0.0 && chord_length > 0.0) {
        return None;
    }
    let base_scale = exact_base_scale(&points, parameters).or_else(|| {
        [1.0, span / chord_length]
            .into_iter()
            .find(|scale| follows_chord_rule(&points, parameters, *scale))
    })?;
    let certified = procedural
        .cache_fit_tolerance()
        .is_none_or(|effective| effective.get() <= chordal_error);
    let lanes = [first, second]
        .map(|side| complete_lane(side, knots).filter(|lane| separates_points(lane, &points)));
    Some(Chart {
        supports: [Some(primary.clone()), second.surface.clone()],
        points,
        base_parameter,
        base_scale,
        chordal_error,
        lanes,
        certified,
    })
}

/// Whether every two consecutive distinct chart `points` have distinct lane
/// pairs. A constant lane segment cannot represent distinct chart points.
fn separates_points(lane: &[Point2], points: &[Point3]) -> bool {
    lane.windows(2)
        .zip(points.windows(2))
        .all(|(pairs, chord)| pairs[0] != pairs[1] || chord[0] == chord[1])
}

/// The lane of `side` when its pcurve is a non-periodic polynomial degree-1
/// B-spline over the chart `knots` whose every control point is a stated
/// parameter pair.
fn complete_lane(side: &IntcurveSupportSide, knots: &[f64]) -> Option<Vec<Point2>> {
    side.surface.as_ref()?;
    let pcurve = side.pcurve.as_ref()?;
    if pcurve.parameter_range.is_some() || pcurve_holds_null_parameter(&pcurve.geometry) {
        return None;
    }
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        return None;
    };
    if nurbs.degree() != 1 || nurbs.periodic() || nurbs.weights().is_some() {
        return None;
    }
    let lane_knots = nurbs.knots().as_slice();
    let span = knots
        .last()
        .zip(knots.first())
        .map_or(0.0, |(last, first)| last - first);
    let tolerance = CHART_PARAMETER_RELATIVE_TOLERANCE * span.abs().max(1.0);
    if lane_knots.len() != knots.len()
        || lane_knots
            .iter()
            .zip(knots)
            .any(|(lane, chart)| (lane - chart).abs() > tolerance)
    {
        return None;
    }
    Some(
        nurbs
            .control_points()
            .into_iter()
            .map(cadmpeg_ir::units::FinitePoint2::get)
            .collect(),
    )
}

/// Whether the transmit writer states the surface `id` and every surface and
/// curve that its construction names, blends included.
pub(in crate::xt::encode) fn written_surface<'a>(
    index: &ChartIndex<'a>,
    id: &'a SurfaceId,
) -> bool {
    written_support(
        index,
        id,
        BlendSupports::Admitted,
        &mut SupportWalk::default(),
    )
}

/// The procedural surfaces on the current support chain of one writability
/// walk, and the surfaces whose answer the walk has settled. A surface that
/// two supports share is a settled answer, and a surface that recurs on its
/// own chain is not written.
#[derive(Default)]
struct SupportWalk<'a> {
    chain: BTreeSet<&'a SurfaceId>,
    settled: BTreeMap<&'a SurfaceId, bool>,
}

/// Whether the transmit writer states the support surface `id`: a surface
/// that carries a face, a solved carrier in a written family, a procedural
/// carrier with a solved cache, an offset that an `OFFSET_SURF` states over
/// such a support, or a revolution or unit linear sweep of a line, circle,
/// ellipse, or B-spline curve, or, when `blends` admits it, a constant-radius
/// circular blend over two such supports along a line, circle, ellipse, or
/// B-spline spine.
fn written_support<'a>(
    index: &ChartIndex<'a>,
    id: &'a SurfaceId,
    blends: BlendSupports,
    walk: &mut SupportWalk<'a>,
) -> bool {
    if index.face_surfaces.contains(id) {
        return true;
    }
    let Some(surface) = index.surfaces.get(id) else {
        return false;
    };
    match &surface.geometry {
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. },
        ) => false,
        SurfaceGeometry::Solved(_) | SurfaceGeometry::Procedural { cache: Some(_), .. } => true,
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        } => {
            if let Some(&settled) = walk.settled.get(id) {
                return settled;
            }
            if !walk.chain.insert(id) {
                return false;
            }
            let written = index
                .procedural_surfaces
                .get(construction)
                .is_some_and(|procedural| {
                    written_construction(index, procedural.definition(), blends, walk)
                });
            walk.chain.remove(id);
            walk.settled.insert(id, written);
            written
        }
    }
}

/// Whether the transmit writer states the cacheless procedural surface over
/// `definition` and every surface and curve that it names.
fn written_construction<'a>(
    index: &ChartIndex<'a>,
    definition: &'a ProceduralSurfaceDefinition,
    blends: BlendSupports,
    walk: &mut SupportWalk<'a>,
) -> bool {
    match definition {
        ProceduralSurfaceDefinition::Offset(offset) => {
            offset_refusal(offset).is_none()
                && written_support(index, offset.support(), blends, walk)
        }
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
            solved_curve(index, revolution.directrix())
        }
        ProceduralSurfaceDefinition::LinearSweep(sweep) => {
            solved_curve(index, sweep.directrix())
                && SumSquaresUnitVector3::new(sweep.direction().get()).is_some()
        }
        ProceduralSurfaceDefinition::Blend(blend) => {
            let [Some(first), Some(second)] = blend.supports() else {
                return false;
            };
            blends == BlendSupports::Admitted
                && matches!(blend.radius(), BlendRadiusLaw::Constant { .. })
                && *blend.cross_section() == BlendCrossSection::Circular
                && blend
                    .spine()
                    .as_ref()
                    .is_some_and(|spine| written_curve(index, spine))
                && written_support(index, &first.surface, blends, walk)
                && written_support(index, &second.surface, blends, walk)
        }
        _ => false,
    }
}

/// Whether `id` names a line, circle, ellipse, or B-spline curve carrier, or a
/// procedural carrier whose solved cache is one of these.
fn written_curve(index: &ChartIndex<'_>, id: &CurveId) -> bool {
    index.curves.get(id).is_some_and(|curve| {
        matches!(
            curve.geometry,
            CurveGeometry::Solved(
                SolvedCurveGeometry::Line(_)
                    | SolvedCurveGeometry::Circle(_)
                    | SolvedCurveGeometry::Ellipse(_)
                    | SolvedCurveGeometry::Nurbs(_)
            ) | CurveGeometry::Procedural {
                cache: Some(
                    SolvedCurveGeometry::Line(_)
                        | SolvedCurveGeometry::Circle(_)
                        | SolvedCurveGeometry::Ellipse(_)
                        | SolvedCurveGeometry::Nurbs(_)
                ),
                ..
            }
        )
    })
}

/// Whether `id` names a line, circle, ellipse, or B-spline curve carrier.
fn solved_curve(index: &ChartIndex<'_>, id: &CurveId) -> bool {
    index.curves.get(id).is_some_and(|curve| {
        matches!(
            curve.geometry,
            CurveGeometry::Solved(
                SolvedCurveGeometry::Line(_)
                    | SolvedCurveGeometry::Circle(_)
                    | SolvedCurveGeometry::Ellipse(_)
                    | SolvedCurveGeometry::Nurbs(_)
            )
        )
    })
}

/// The halvings that settle [`exact_base_scale`]: one for each bit of the
/// ordered positive doubles.
// resource-cap: MAX_BASE_SCALE_BISECTION_STEPS = N
const MAX_BASE_SCALE_BISECTION_STEPS: u32 = u64::BITS;

/// The chord-rule parameters of `points` from `first` with `base_scale`, in
/// the reader's operation order.
fn chord_rule_parameters(
    points: &[Point3],
    first: f64,
    base_scale: f64,
) -> impl Iterator<Item = f64> + '_ {
    points.windows(2).scan(first, move |parameter, pair| {
        *parameter += Point3::distance(pair[0], pair[1]) / 1000.0 * base_scale;
        Some(*parameter)
    })
}

/// The positive base scale whose chord rule reproduces every parameter
/// exactly: 1 when 1 does, else the smallest such scale. Each chord-rule
/// parameter is a non-decreasing function of the scale, so the smallest scale
/// whose parameters all reach `parameters` reproduces them when any scale does.
fn exact_base_scale(points: &[Point3], parameters: &[f64]) -> Option<f64> {
    let (&first, rest) = parameters.split_first()?;
    let reaches = |scale: f64| {
        chord_rule_parameters(points, first, scale)
            .zip(rest)
            .all(|(parameter, expected)| parameter >= *expected)
    };
    let reproduces = |scale: f64| {
        chord_rule_parameters(points, first, scale)
            .zip(rest)
            .all(|(parameter, expected)| parameter == *expected)
    };
    if reproduces(1.0) {
        return Some(1.0);
    }
    let mut low = f64::from_bits(1).to_bits();
    let mut high = f64::MAX.to_bits();
    if !reaches(f64::from_bits(high)) {
        return None;
    }
    for _ in 0..MAX_BASE_SCALE_BISECTION_STEPS {
        if low >= high {
            break;
        }
        let middle = low + (high - low) / 2;
        if reaches(f64::from_bits(middle)) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let scale = f64::from_bits(high);
    reproduces(scale).then_some(scale)
}

/// Whether the chord rule with `base_scale` reproduces every parameter.
fn follows_chord_rule(points: &[Point3], parameters: &[f64], base_scale: f64) -> bool {
    let Some((&first, rest)) = parameters.split_first() else {
        return false;
    };
    let span = parameters.last().map_or(0.0, |last| (last - first).abs());
    let tolerance = CHART_PARAMETER_RELATIVE_TOLERANCE * span.max(1.0);
    chord_rule_parameters(points, first, base_scale)
        .zip(rest)
        .all(|(parameter, expected)| (parameter - expected).abs() <= tolerance)
}

/// The XMT identities of the records one INTERSECTION record names.
#[derive(Clone)]
pub(super) struct IntersectionPlan {
    pub(super) chart: Chart,
    pub(super) chart_xmt: u32,
    pub(super) limits: [u32; 2],
    /// The `INTERSECTION_DATA` record of the stated support lanes.
    pub(super) data: Option<SupportData>,
}

/// One `INTERSECTION_DATA` record: its XMT identity, packing marker, and
/// serialized parameter values.
#[derive(Clone)]
pub(super) struct SupportData {
    pub(super) xmt: u32,
    marker: u8,
    values: Vec<f64>,
}

/// The packing marker of one `(u,v)` lane on support 0.
const FIRST_SUPPORT_MARKER: u8 = 2;
/// The packing marker of `(u0,v0,u1,v1)` tuples on supports 0 and 1.
const BOTH_SUPPORTS_MARKER: u8 = 4;

/// The `INTERSECTION_DATA` values of the serialized `lanes` of supports 0 and
/// 1, or `None` when neither lane is stated. A side without a lane in a
/// two-support tuple states the missing-parameter sentinel.
pub(super) fn support_values(lanes: [Option<Vec<[f64; 2]>>; 2]) -> Option<(u8, Vec<f64>)> {
    match lanes {
        [None, None] => None,
        [Some(first), None] => Some((FIRST_SUPPORT_MARKER, first.into_iter().flatten().collect())),
        [first, Some(second)] => {
            let mut values = Vec::new();
            for (ordinal, pair) in second.into_iter().enumerate() {
                let first = first
                    .as_ref()
                    .and_then(|lane| lane.get(ordinal).copied())
                    .unwrap_or([MISSING_TOLERANCE; 2]);
                values.extend(first);
                values.extend(pair);
            }
            Some((BOTH_SUPPORTS_MARKER, values))
        }
    }
}

impl SupportData {
    pub(super) fn new(xmt: u32, (marker, values): (u8, Vec<f64>)) -> Self {
        Self {
            xmt,
            marker,
            values,
        }
    }
}

/// The highest node type a stream with support-UV data states.
pub(super) const MAXIMUM_NODE_TYPE: u16 = kind::INTERSECTION_DATA;

/// The number of base-13006 INTERSECTION fields.
const BASE_INTERSECTION_FIELDS: usize = 11;

const INTERSECTION_DATA_FIELDS: [Descriptor; 2] =
    [value("uv_type", "u"), variable("values", 0, "f")];

/// The first-use declaration of an INTERSECTION that appends the
/// `intersection_data` field, or of the `INTERSECTION_DATA` type.
pub(super) fn declaration(kind: u16) -> Option<Vec<u8>> {
    match kind {
        kind::INTERSECTION => {
            let mut out = vec![u8::try_from(BASE_INTERSECTION_FIELDS + 1).ok()?];
            out.extend(std::iter::repeat_n(b'C', BASE_INTERSECTION_FIELDS));
            out.push(b'A');
            out.extend(pointer("intersection_data", kind::INTERSECTION_DATA).encoded()?);
            out.push(b'Z');
            Some(out)
        }
        kind::INTERSECTION_DATA => declare(
            "INTERSECTION_DATA",
            "Intersection data",
            &INTERSECTION_DATA_FIELDS,
        ),
        _ => None,
    }
}

/// Write the INTERSECTION record of one construction and its CHART, LIMIT,
/// and `INTERSECTION_DATA` records. `supports` holds the support-surface XMT
/// identities, `1` for an absent support. An embedded-schema stream states the
/// appended `intersection_data` field.
pub(super) fn write(
    out: &mut Sink,
    profile: &EmitterProfile<'_>,
    xmt: u32,
    owner: u32,
    plan: &IntersectionPlan,
    supports: [u32; 2],
) -> Result<(), CodecError> {
    let chart = &plan.chart;
    let embedded = out.declared.is_some();
    if plan.data.is_some() && !embedded {
        return Err(CodecError::malformed(
            "XT support-UV data requires an embedded-schema stream",
        ));
    }
    node(out, kind::INTERSECTION, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.ptr(owner)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.byte(b'+');
        f.ptr(supports[0])?;
        f.ptr(supports[1])?;
        f.ptr(plan.chart_xmt)?;
        f.ptr(plan.limits[0])?;
        f.ptr(plan.limits[1])?;
        if embedded {
            f.ptr(plan.data.as_ref().map_or(1, |data| data.xmt))?;
        }
        Ok(())
    })?;
    let count = u32::try_from(chart.points.len())
        .map_err(|_| CodecError::malformed("XT chart point count does not fit u32"))?;
    node_with_count(out, kind::CHART, Some(count), plan.chart_xmt, |f| {
        f.real(chart.base_parameter);
        f.real(chart.base_scale);
        f.u32(count);
        f.real(metres(chart.chordal_error, profile));
        f.real(NULL_REAL);
        f.real(NULL_REAL);
        f.real(NULL_REAL);
        for point in &chart.points {
            f.vector(metres_vec(*point, profile));
        }
        Ok(())
    })?;
    let endpoints = [chart.points.first(), chart.points.last()];
    for (limit, endpoint) in plan.limits.into_iter().zip(endpoints) {
        let endpoint =
            endpoint.ok_or_else(|| CodecError::malformed("XT chart states no endpoint"))?;
        node_with_count(out, kind::LIMIT, Some(1), limit, |f| {
            f.byte(HARD_LIMIT);
            f.vector(metres_vec(*endpoint, profile));
            Ok(())
        })?;
    }
    if let Some(data) = &plan.data {
        let count = u32::try_from(data.values.len())
            .map_err(|_| CodecError::malformed("XT support-UV value count does not fit u32"))?;
        node_with_count(out, kind::INTERSECTION_DATA, Some(count), data.xmt, |f| {
            f.byte(data.marker);
            for value in &data.values {
                f.real(*value);
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
