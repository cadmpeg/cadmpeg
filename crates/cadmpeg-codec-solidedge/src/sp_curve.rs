// SPDX-License-Identifier: Apache-2.0
//! Model-space carriers sampled from edge-owned or fin-owned `SP_CURVE` records.

use std::cell::OnceCell;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::geometry::nurbs::BCurve;
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;

use crate::geometry::{self, Nodes};

const MM_PER_METRE: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();

/// Largest distance, millimetres, between the sampled polyline and the
/// evaluated curve at a segment midpoint, when the document states a looser
/// linear tolerance than the sampling needs. The caller's target is the
/// smaller of this and half the document tolerance. Tolerant edges also
/// admit this distance between an endpoint and the sampled curve.
pub(crate) const FIT_TOLERANCE_MM: f64 = 1.0e-4;

/// Segments sampled per knot span before midpoint refinement.
const SEED_SEGMENTS_PER_SPAN: usize = 4;

/// Midpoint bisections applied to one seed segment. A segment still
/// outside the fit tolerance at this depth is kept, and the sampled fit
/// tolerance states its midpoint departure.
// resource-cap: MAX_DEPTH = 4
const MAX_DEPTH: u32 = 12;

/// Points one sampled polyline may hold. A segment still outside the fit
/// tolerance at the limit is kept, and the sampled fit tolerance states its
/// midpoint departure. A seeding that alone needs more points leaves the edge
/// without a sampled carrier.
// resource-cap: MAX_SAMPLE_POINTS = 4
const MAX_SAMPLE_POINTS: usize = 16_384;

/// The fewest seed segments.
const MIN_SEED_SEGMENTS: usize = 8;

/// The model-space polyline of a tolerant edge's `SP_CURVE`.
pub(crate) struct Sampled {
    pub(crate) curve: NurbsCurve,
    /// Largest distance, millimetres, from an edge endpoint to the sampled
    /// curve that the trim admits.
    pub(crate) fit_tolerance: f64,
    /// Largest midpoint departure of the polyline from the evaluated curve,
    /// millimetres.
    pub(crate) departure: f64,
    /// Whether the support is a construction that the model evaluates.
    pub(crate) through_construction: bool,
}

/// The index that evaluates the constructed supports of a partition's edges,
/// built from the model at the first support that needs it. Each curve that a
/// surface names is in the model before the first edge, so the carriers that
/// edges add do not change the value of a support.
pub(crate) struct SupportModel<'m> {
    model: &'m OnceCell<CadIr>,
    index: OnceCell<ModelIndex<'m>>,
}

impl<'m> SupportModel<'m> {
    pub(crate) fn new(model: &'m OnceCell<CadIr>) -> Self {
        Self {
            model,
            index: OnceCell::new(),
        }
    }

    /// The support `surface` of an edge in the model `ir`.
    pub(crate) fn support<'a>(&'a self, ir: &'a CadIr, surface: &'a SurfaceId) -> Support<'a, 'm> {
        Support {
            supports: self,
            ir,
            surface,
        }
    }
}

/// The support surface of one `SP_CURVE` in its model.
#[derive(Clone, Copy)]
pub(crate) struct Support<'a, 'm> {
    supports: &'a SupportModel<'m>,
    ir: &'a CadIr,
    surface: &'a SurfaceId,
}

impl<'a, 'm> Support<'a, 'm> {
    fn index(self) -> &'a ModelIndex<'m> {
        self.supports.index.get_or_init(|| {
            ModelIndex::new_model_only(self.supports.model.get_or_init(|| self.ir.clone()))
        })
    }
}

/// The `SP_CURVE` node a tolerant edge's fins state, the index of the node
/// that states it, and the parameter range its trimmed curve restricts it to.
pub(crate) fn locate<'a>(
    nodes: &Nodes<'a>,
    first_fin: Node<'a>,
) -> Option<(Node<'a>, u32, Option<[f64; 2]>)> {
    let other = first_fin
        .pointer("other")
        .filter(|index| *index > 1)
        .and_then(|index| nodes.get(&index).copied());
    [Some(first_fin), other]
        .into_iter()
        .flatten()
        .find_map(|fin| {
            let stated = nodes.get(&fin.pointer("curve").filter(|index| *index > 1)?)?;
            let basis = geometry::trim_basis(nodes, *stated);
            if basis.kind() != kind::SP_CURVE {
                return None;
            }
            let range = (stated.kind() == kind::TRIMMED_CURVE)
                .then(|| Some([stated.real("parm_1")?, stated.real("parm_2")?]))
                .flatten()
                .map(|[a, b]| [a.min(b), a.max(b)])
                .filter(|[low, high]| low.is_finite() && high.is_finite() && low < high);
            Some((basis, stated.index(), range))
        })
}

/// Sample the carrier named by an EDGE, including its trim wrapper.
pub(crate) fn edge_sample(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    source: Node<'_>,
    target: f64,
    support_model: Option<Support<'_, '_>>,
) -> Result<Option<Sampled>, CodecError> {
    let basis = geometry::trim_basis(nodes, source);
    if basis.kind() != kind::SP_CURVE {
        return Ok(None);
    }
    let range = if source.kind() == kind::TRIMMED_CURVE {
        let Some([a, b]) = source
            .real("parm_1")
            .zip(source.real("parm_2"))
            .map(|(a, b)| [a, b])
        else {
            return Ok(None);
        };
        if !a.is_finite() || !b.is_finite() || a == b {
            return Ok(None);
        }
        Some([a.min(b), a.max(b)])
    } else {
        None
    };
    sample(ctx, nodes, basis, range, target, support_model)
}

/// A support's stored parameters as the IR's: planes state metres on both
/// axes, cylinders and cones an angle and a distance in metres.
fn ir_parameters(surface: &SolvedSurfaceGeometry, uv: Point2) -> Option<FinitePoint2> {
    let point = match surface {
        SolvedSurfaceGeometry::Plane(_) => Point2::new(uv.u * MM_PER_METRE, uv.v * MM_PER_METRE),
        SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_) => {
            Point2::new(uv.u, uv.v * MM_PER_METRE)
        }
        SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_)
        | SolvedSurfaceGeometry::Nurbs(_) => uv,
        _ => return None,
    };
    FinitePoint2::new(point)
}

/// The model-space polyline of the `SP_CURVE` node `sp`, restricted to
/// `range` of its parameter when stated. Absent when the support or the
/// parameter-space curve does not resolve.
pub(crate) fn sample(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    sp: Node<'_>,
    range: Option<[f64; 2]>,
    target: f64,
    support_model: Option<Support<'_, '_>>,
) -> Result<Option<Sampled>, CodecError> {
    let support = sp
        .pointer("surface")
        .and_then(|index| nodes.get(&index).copied())
        .and_then(|node| geometry::surface(nodes, node));
    let Some(BCurve::Planar(stored)) = sp
        .pointer("b_curve")
        .and_then(|index| nodes.get(&index).copied())
        .and_then(|node| geometry::b_curve(nodes, node))
    else {
        return Ok(None);
    };
    let mut pcurve = stored;
    if let Some(SurfaceGeometry::Solved(support)) = support {
        if pcurve
            .try_map_control_points_in_place(|point| ir_parameters(&support, point.get()).ok_or(()))
            .is_err()
        {
            return Ok(None);
        }
        return polyline(ctx, &support, &pcurve, range, target);
    }
    let Some(support) = support_model else {
        return Ok(None);
    };
    let (index, surface) = (support.index(), support.surface);
    if pcurve
        .try_map_control_points_in_place(|point| {
            let uv = point.get();
            cadmpeg_parasolid::xt::carrier::offset::model_support_parameters(
                index,
                surface,
                [uv.u, uv.v],
            )
            .ok_or(())
        })
        .is_err()
    {
        return Ok(None);
    }
    sample_polyline(ctx, &pcurve, range, target, true, |uv| {
        let point =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                index,
                surface,
                uv.u,
                uv.v,
            ))?;
        Ok(point.map(FinitePoint3::get))
    })
}

/// The largest part of the spine parameter travelled by which the stored spine
/// parameter of a blend departs from the chart-chord parameter
/// (`docs/formats/solidedge.md` §12).
const SPINE_PARAMETER_DEPARTURE: f64 = 0.03;

/// Coarse stations of the search for the spine parameter of one edge end.
const STATION_SEEDS: u32 = 16;

/// Interval reductions of the search for the spine parameter of one edge end.
const STATION_REDUCTIONS: u32 = 64;

/// The model-space polyline of the `SP_CURVE` node `sp` on a blend whose spine
/// is a chart, between the model-space `ends` of its edge. The stored spine
/// parameter departs from the parameter of the chart. Each end takes the spine
/// parameter whose blend point is nearest to it, and the departure varies
/// linearly between the ends. The section parameter runs from either support,
/// and the direction that reaches both ends closest is read. Absent when the
/// support is not such a blend, the stored curve is rational, or an evaluation
/// fails.
pub(crate) fn sample_on_chart_blend(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    sp: Node<'_>,
    range: Option<[f64; 2]>,
    target: f64,
    support: Support<'_, '_>,
    ends: [Point3; 2],
) -> Result<Option<Sampled>, CodecError> {
    let base = sp
        .pointer("surface")
        .and_then(|index| nodes.get(&index).copied())
        .filter(|blend| blend.kind() == kind::BLEND_SURF)
        .and_then(|blend| blend.pointer("spine"))
        .and_then(|index| nodes.get(&index).copied())
        .map(|spine| geometry::trim_basis(nodes, spine))
        .filter(|spine| spine.kind() == kind::INTERSECTION)
        .and_then(|spine| spine.pointer("chart"))
        .and_then(|index| nodes.get(&index).copied())
        .and_then(|chart| chart.real("base_parameter"))
        .filter(|base| base.is_finite());
    let Some(base) = base else {
        return Ok(None);
    };
    let Some(BCurve::Planar(stored)) = sp
        .pointer("b_curve")
        .and_then(|index| nodes.get(&index).copied())
        .and_then(|node| geometry::b_curve(nodes, node))
        .filter(|curve| !matches!(curve, BCurve::Planar(curve) if curve.weights().is_some()))
    else {
        return Ok(None);
    };
    let Some([low, high]) = active_range(&stored, range) else {
        return Ok(None);
    };
    let carrier = PcurveGeometry::Nurbs {
        nurbs: stored.clone(),
    };
    let mut stated = [Point2::new(0.0, 0.0); 2];
    for (end, parameter) in stated.iter_mut().zip([low, high]) {
        let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            ctx, &carrier, parameter,
        ))?
        else {
            return Ok(None);
        };
        *end = uv.get();
    }
    let (index, surface) = (support.index(), support.surface);
    let surface_point = |uv: Point2| -> Result<Option<Point3>, CodecError> {
        let point =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                index,
                surface,
                uv.u,
                uv.v,
            ))?;
        Ok(point.map(FinitePoint3::get))
    };
    let mut best: Option<(f64, [f64; 2], bool)> = None;
    for vertices in [ends, [ends[1], ends[0]]] {
        for reversed in [false, true] {
            let mut departures = [0.0; 2];
            let mut miss = 0.0_f64;
            for ((departure, uv), vertex) in departures.iter_mut().zip(stated).zip(vertices) {
                let v = if reversed { 1.0 - uv.v } else { uv.v };
                let reach = SPINE_PARAMETER_DEPARTURE * (uv.u - base).abs();
                let (u, distance) = nearest_station(uv.u, reach, |u| {
                    Ok(surface_point(Point2::new(u, v))?
                        .map_or(f64::INFINITY, |point| point.distance(vertex)))
                })?;
                *departure = u - uv.u;
                miss = miss.max(distance);
            }
            if miss.is_finite() && best.is_none_or(|(known, _, _)| miss < known) {
                best = Some((miss, departures, reversed));
            }
        }
    }
    let Some((_, departures, reversed)) = best else {
        return Ok(None);
    };
    let Some(pcurve) = departed_lane(&stored, [low, high], departures, reversed) else {
        return Ok(None);
    };
    sample_polyline(ctx, &pcurve, range, target, true, surface_point)
}

/// The parameter within `reach` of `centre` where `distance` is least, with
/// that distance.
fn nearest_station(
    centre: f64,
    reach: f64,
    distance: impl Fn(f64) -> Result<f64, CodecError>,
) -> Result<(f64, f64), CodecError> {
    let mut best = (centre, distance(centre)?);
    if reach.is_nan() || reach <= 0.0 {
        return Ok(best);
    }
    let step = 2.0 * reach / f64::from(STATION_SEEDS);
    for seed in 0..=STATION_SEEDS {
        let at = centre - reach + step * f64::from(seed);
        let found = distance(at)?;
        if found < best.1 {
            best = (at, found);
        }
    }
    let [mut low, mut high] = [
        (best.0 - step).max(centre - reach),
        (best.0 + step).min(centre + reach),
    ];
    for _ in 0..STATION_REDUCTIONS {
        let third = (high - low) / 3.0;
        let [left, right] = [low + third, high - third];
        let [at_left, at_right] = [distance(left)?, distance(right)?];
        for found in [(left, at_left), (right, at_right)] {
            if found.1 < best.1 {
                best = found;
            }
        }
        if at_left <= at_right {
            high = right;
        } else {
            low = left;
        }
    }
    Ok(best)
}

/// The polynomial `curve` with its first coordinate moved by a departure that
/// varies linearly over `range`, and its second coordinate `v` read as `1 - v`
/// when `reversed`. A spline reproduces a linear function from its values at
/// the knot averages of its poles.
fn departed_lane(
    curve: &PcurveNurbs,
    [low, high]: [f64; 2],
    [first, last]: [f64; 2],
    reversed: bool,
) -> Option<PcurveNurbs> {
    let degree = usize::try_from(curve.degree()).ok()?;
    let divisor = f64::from(curve.degree());
    let knots: Vec<f64> = curve.knots().iter().copied().collect();
    let mut departed = curve.clone();
    departed
        .try_map_control_points(|index, point| {
            let lanes = knots.get(index + 1..index + 1 + degree).ok_or(())?;
            let average = lanes.iter().sum::<f64>() / divisor;
            let departure = first + (last - first) * (average - low) / (high - low);
            let uv = point.get();
            let v = if reversed { 1.0 - uv.v } else { uv.v };
            FinitePoint2::new(Point2::new(uv.u + departure, v)).ok_or(())
        })
        .ok()?;
    Some(departed)
}

/// The knot domain of `pcurve` restricted to `range`.
fn active_range(pcurve: &PcurveNurbs, range: Option<[f64; 2]>) -> Option<[f64; 2]> {
    let knots = pcurve.knots();
    let degree = usize::try_from(pcurve.degree()).ok()?;
    let low = *knots.get(degree)?;
    let high = *knots.get(knots.len().checked_sub(degree + 1)?)?;
    let [low, high] = range.map_or([low, high], |[start, end]| [start.max(low), end.min(high)]);
    (low.is_finite() && high.is_finite() && low < high).then_some([low, high])
}

/// Samples `pcurve`, in the IR's parameters of `support`, over `range` (its
/// knot domain when absent) and bisects every segment whose midpoint departs
/// from its chord by more than `target`.
fn polyline(
    ctx: &DecodeContext<'_>,
    support: &SolvedSurfaceGeometry,
    pcurve: &PcurveNurbs,
    range: Option<[f64; 2]>,
    target: f64,
) -> Result<Option<Sampled>, CodecError> {
    sample_polyline(ctx, pcurve, range, target, false, |uv| {
        let point = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::surface_point_solved(ctx, support, uv.u, uv.v),
        )?;
        Ok(point.map(FinitePoint3::get))
    })
}

fn sample_polyline(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveNurbs,
    range: Option<[f64; 2]>,
    target: f64,
    through_construction: bool,
    surface_point: impl Fn(Point2) -> Result<Option<Point3>, CodecError>,
) -> Result<Option<Sampled>, CodecError> {
    let knots = pcurve.knots();
    let Some([low, high]) = active_range(pcurve, range) else {
        return Ok(None);
    };
    let spans = knots
        .windows(2)
        .filter(|pair| pair[0] < pair[1] && pair[0] < high && pair[1] > low)
        .count();
    let Some(seeds) = spans
        .checked_mul(SEED_SEGMENTS_PER_SPAN)
        .map(|count| count.max(MIN_SEED_SEGMENTS))
        .filter(|count| *count < MAX_SAMPLE_POINTS)
    else {
        return Ok(None);
    };
    let geometry = PcurveGeometry::Nurbs {
        nurbs: pcurve.clone(),
    };
    let point_at = |parameter: f64| -> Result<Option<Point3>, CodecError> {
        let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            ctx, &geometry, parameter,
        ))?
        else {
            return Ok(None);
        };
        surface_point(uv.get())
    };
    let mut parameters = ctx.alloc_filled(seeds + 1, 0.0_f64, "sample tolerant edge parameters")?;
    let mut points = ctx.alloc_filled(
        seeds + 1,
        Point3::new(0.0, 0.0, 0.0),
        "sample tolerant edge points",
    )?;
    for step in 0..=seeds {
        let (Ok(step_count), Ok(seed_count)) = (u32::try_from(step), u32::try_from(seeds)) else {
            return Ok(None);
        };
        let fraction = f64::from(step_count) / f64::from(seed_count);
        let parameter = if step == seeds {
            high
        } else {
            low + (high - low) * fraction
        };
        let Some(point) = point_at(parameter)? else {
            return Ok(None);
        };
        parameters[step] = parameter;
        points[step] = point;
    }
    let mut fit_tolerance = FIT_TOLERANCE_MM;
    let mut departure = 0.0_f64;
    let mut refined_parameters = vec![parameters[0]];
    let mut refined_points = vec![points[0]];
    for index in 1..parameters.len() {
        // Every segment still to seed and every pending segment keeps at
        // least its end point.
        let reserved = parameters.len() - 1 - index;
        let mut pending = vec![(
            parameters[index - 1],
            points[index - 1],
            parameters[index],
            points[index],
            0_u32,
        )];
        while let Some((start, from, end, to, depth)) = pending.pop() {
            let middle = 0.5 * (start + end);
            let midpoint = if middle > start && middle < end {
                point_at(middle)?
            } else {
                None
            };
            if through_construction && midpoint.is_none() && middle > start && middle < end {
                return Ok(None);
            }
            let sagitta = midpoint.map(|point| {
                let chord = Point3::new(
                    0.5 * (from.x + to.x),
                    0.5 * (from.y + to.y),
                    0.5 * (from.z + to.z),
                );
                (point, point.distance(chord))
            });
            let split = match sagitta {
                Some((point, distance)) if distance > target => {
                    if depth < MAX_DEPTH
                        && refined_points.len() + pending.len() + reserved + 2 <= MAX_SAMPLE_POINTS
                    {
                        Some(point)
                    } else {
                        // A segment at the bisection cap is kept; the stated
                        // tolerance covers its departure.
                        fit_tolerance = fit_tolerance.max(distance);
                        departure = departure.max(distance);
                        None
                    }
                }
                Some((_, distance)) => {
                    departure = departure.max(distance);
                    None
                }
                None => None,
            };
            match split {
                Some(point) => {
                    pending.push((middle, point, end, to, depth + 1));
                    pending.push((start, from, middle, point, depth + 1));
                }
                None => {
                    refined_parameters.push(end);
                    refined_points.push(to);
                }
            }
        }
    }
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(refined_points.len()),
        "sample tolerant edge carrier",
    )?;
    let last = refined_points.len() - 1;
    let knot_count = refined_points.len() + 2;
    let mut knot_values = Vec::with_capacity(knot_count);
    knot_values.push(refined_parameters[0]);
    knot_values.extend_from_slice(&refined_parameters);
    knot_values.push(refined_parameters[last]);
    let closed = refined_points[0] == refined_points[last];
    let Ok(curve) = NurbsCurve::from_lanes(1, knot_values, refined_points, None, closed) else {
        return Ok(None);
    };
    Ok(Some(Sampled {
        curve,
        fit_tolerance,
        departure,
        through_construction,
    }))
}

#[cfg(test)]
mod tests {
    use super::{ir_parameters, nearest_station, polyline, FIT_TOLERANCE_MM, MAX_SAMPLE_POINTS};
    const TARGET_MM: f64 = 5.0e-6;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::units::FinitePoint2;

    const EPS_POINT: f64 = 1.0e-9;

    #[test]
    fn a_station_search_stays_within_its_reach() {
        for (least, expected) in [(1.032, 1.03), (0.968, 0.97), (1.011, 1.011)] {
            let (station, distance) =
                nearest_station(1.0, 0.03, |at| Ok((at - least).abs())).unwrap();
            assert!((station - expected).abs() < EPS_POINT);
            assert!((distance - (least - expected).abs()).abs() < EPS_POINT);
        }
    }

    fn line(from: [f64; 2], to: [f64; 2]) -> PcurveNurbs {
        PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                FinitePoint2::new(Point2::new(from[0], from[1])).expect("finite"),
                FinitePoint2::new(Point2::new(to[0], to[1])).expect("finite"),
            ],
            None,
            false,
        )
        .expect("pcurve")
    }

    fn plane() -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 5.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        )
    }

    fn cylinder() -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                10.0,
            )
            .expect("cylinder"),
        )
    }

    fn map(surface: &SolvedSurfaceGeometry, mut pcurve: PcurveNurbs) -> PcurveNurbs {
        pcurve
            .try_map_control_points_in_place(|point| ir_parameters(surface, point.get()).ok_or(()))
            .expect("mapped");
        pcurve
    }

    #[test]
    fn edge_owned_pcurves_sample_plane_and_cylinder_with_trim() {
        use crate::geometry::Nodes;
        use cadmpeg_parasolid::records::PrimaryRecords;
        for cylinder in [false, true] {
            for trimmed in [false, true] {
                let bytes = crate::test_support::edge_sp_partition(cylinder, trimmed);
                let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
                let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
                let source = nodes[&nodes[&40].pointer("curve").unwrap()];
                let arena = DecodeArena::new();
                let policy = DecodePolicy::default();
                let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
                let sampled = super::edge_sample(&ctx, &nodes, source, FIT_TOLERANCE_MM, None)
                    .unwrap()
                    .expect("edge carrier");
                let points = sampled.curve.control_points();
                let bounds = if trimmed { [0.25, 0.75] } else { [0.0, 1.0] };
                for (point, t) in [points[0], points[points.len() - 1]]
                    .into_iter()
                    .zip(bounds)
                {
                    let expected = if cylinder {
                        let angle = t * std::f64::consts::FRAC_PI_2;
                        Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 2.0)
                    } else {
                        Point3::new(t, 2.0, 0.0)
                    };
                    assert!(point.get().distance(expected) < EPS_POINT);
                }
                assert!(sampled.departure <= FIT_TOLERANCE_MM);
                assert_eq!(
                    crate::intersection::support_kinds(&nodes, nodes[&30]),
                    vec![if cylinder { 51 } else { 50 }]
                );
                ctx.finish_session().unwrap();
            }
        }
    }

    #[test]
    fn plane_pcurve_in_metres_samples_to_millimetres() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let surface = plane();
        let pcurve = map(&surface, line([0.0, 0.0], [0.001, 0.002]));
        let sampled = polyline(&ctx, &surface, &pcurve, None, FIT_TOLERANCE_MM)
            .expect("evaluation")
            .expect("polyline");
        let points = sampled.curve.control_points();
        let first = points[0].get();
        let last = points[points.len() - 1].get();
        for (actual, expected) in [first.x, first.y, first.z, last.x, last.y, last.z]
            .into_iter()
            .zip([0.0, 0.0, 5.0, 1.0, 2.0, 5.0])
        {
            assert!((actual - expected).abs() < EPS_POINT);
        }
        ctx.finish_session().expect("session");
    }

    #[test]
    fn cylinder_arc_is_bisected_within_the_fit_tolerance() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let surface = cylinder();
        let quarter = std::f64::consts::FRAC_PI_2;
        let pcurve = map(&surface, line([0.0, 0.002], [quarter, 0.002]));
        let sampled = polyline(
            &ctx,
            &surface,
            &pcurve,
            Some([0.25, 0.75]),
            FIT_TOLERANCE_MM,
        )
        .expect("evaluation")
        .expect("polyline");
        let points: Vec<_> = sampled
            .curve
            .control_points()
            .iter()
            .map(|point| point.get())
            .collect();
        assert!(points.len() > 9);
        for point in &points {
            assert!((point.x.hypot(point.y) - 10.0).abs() < EPS_POINT);
            assert!((point.z - 2.0).abs() < EPS_POINT);
        }
        for pair in points.windows(2) {
            let sag = 10.0 - (0.5 * (pair[0].x + pair[1].x)).hypot(0.5 * (pair[0].y + pair[1].y));
            assert!(sag <= FIT_TOLERANCE_MM);
        }
        ctx.finish_session().expect("session");
    }

    #[test]
    fn cylinder_arc_meets_a_document_scale_target() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let surface = cylinder();
        let quarter = std::f64::consts::FRAC_PI_2;
        let pcurve = map(&surface, line([0.0, 0.002], [quarter, 0.002]));
        let sampled = polyline(&ctx, &surface, &pcurve, None, TARGET_MM)
            .expect("evaluation")
            .expect("polyline");
        let coarse = polyline(&ctx, &surface, &pcurve, None, FIT_TOLERANCE_MM)
            .expect("evaluation")
            .expect("polyline");
        assert!(sampled.curve.control_points().len() > coarse.curve.control_points().len());
        assert!(sampled.departure <= TARGET_MM);
        assert!(coarse.departure <= FIT_TOLERANCE_MM);
        assert!(coarse.departure > TARGET_MM);
        ctx.finish_session().expect("session");
    }

    #[test]
    fn sampling_stops_at_the_point_cap_and_states_the_departure() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let surface = cylinder();
        let quarter = std::f64::consts::FRAC_PI_2;
        let pcurve = map(&surface, line([0.0, 0.002], [quarter, 0.002]));
        let sampled = polyline(&ctx, &surface, &pcurve, None, 1.0e-15)
            .expect("evaluation")
            .expect("polyline");
        assert!(sampled.curve.control_points().len() <= MAX_SAMPLE_POINTS);
        assert!(sampled.curve.control_points().len() > MAX_SAMPLE_POINTS / 2);
        assert!(sampled.departure > 1.0e-15);
        ctx.finish_session().expect("session");
    }
}
