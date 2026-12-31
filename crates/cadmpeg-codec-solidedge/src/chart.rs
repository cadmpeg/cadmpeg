// SPDX-License-Identifier: Apache-2.0
//! Native intersection chart caches and parameter intervals.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::xt::carrier::intersection::chart_allowance;
use cadmpeg_parasolid::xt::carrier::intersection::chart_samples::{ChartPreamble, ChartSamples};

use crate::carrier::Nodes;
use crate::units::MM_PER_M;

#[derive(Debug)]
pub(crate) enum ChartError {
    Data(&'static str),
    Refusal(CodecError),
}

impl From<CodecError> for ChartError {
    fn from(error: CodecError) -> Self {
        Self::Refusal(error)
    }
}

pub(crate) struct Chart {
    pub(crate) supports: [u32; 2],
    pub(crate) curve: NurbsCurve,
    pub(crate) range: [f64; 2],
    pub(crate) fit: LegacyCache,
    pub(crate) rows_past_count: bool,
}

fn invalid(message: &'static str) -> ChartError {
    ChartError::Data(message)
}

fn terminator(nodes: &Nodes<'_>, curve: Node<'_>, name: &str) -> Option<(Point3, Option<Point3>)> {
    let node = nodes.get(&curve.pointer(name)?)?;
    if !matches!(node.char("type"), Some(b'L' | b'H' | b'T' | b'B')) {
        return None;
    }
    let points = node.hvec_points("hvec")?;
    if !(1..=2).contains(&points.len()) {
        return None;
    }
    let limit = millimetres(*points.first()?);
    let branch = points.get(1).copied().map(millimetres);
    (limit.is_finite() && branch.is_none_or(|branch| branch.is_finite())).then_some((limit, branch))
}

fn millimetres([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x * MM_PER_M, y * MM_PER_M, z * MM_PER_M)
}

struct LoadedChart {
    samples: ChartSamples,
    preamble: ChartPreamble,
    allowance: f64,
    displacement: f64,
    rows_past_count: bool,
}

fn load_samples(
    nodes: &Nodes<'_>,
    source: Node<'_>,
    points_buf: impl FnOnce(&[[f64; 3]]) -> Result<Vec<Point3>, ChartError>,
) -> Result<LoadedChart, ChartError> {
    let chart = source
        .pointer("chart")
        .and_then(|index| nodes.get(&index))
        .copied()
        .ok_or_else(|| invalid("intersection chart is unresolved"))?;
    let raw = chart
        .hvec_points("hvec")
        .ok_or_else(|| invalid("intersection chart points are absent"))?;
    let rows = chart
        .integer("chart_count")
        .and_then(|count| raw.get(..usize::try_from(count).ok()?))
        .filter(|rows| rows.len() >= 2)
        .ok_or_else(|| invalid("intersection chart count is inconsistent"))?;
    if chart.is_null("base_scale") == Some(true) {
        return Err(invalid("intersection chart scale is absent"));
    }
    let preamble = (|| {
        Some(ChartPreamble::new(
            chart.real("base_parameter")?,
            chart.real("base_scale")?,
            chart.real("chordal_error")?,
            chart.real("angular_error")?,
        ))
    })()
    .ok_or_else(|| invalid("intersection chart preamble is absent"))?
    .map_err(invalid)?;
    let mut points = points_buf(rows)?;
    // A repeated point has no chord; its knot would only stop the refinement.
    points.dedup();
    let mut samples = ChartSamples::along_chords(points, preamble)
        .ok_or_else(|| invalid("intersection chart points or parameters are invalid"))?;
    let allowance = chart_allowance(
        preamble
            .fit_tolerance()
            .map_err(|_| invalid("intersection chart fit tolerance overflows millimetres"))?,
    );
    let mut displacement = 0.0_f64;
    for (end, name) in ["start", "end"].into_iter().enumerate() {
        let Some((limit, branch)) = terminator(nodes, source, name) else {
            continue;
        };
        let stored = samples.endpoints()[end];
        let extended;
        (samples, extended) = samples
            .terminated(end, (limit, branch), allowance, Some(preamble.base_scale()))
            .ok_or_else(|| invalid("intersection terminator does not match chart endpoint"))?;
        if !extended {
            displacement = displacement.max(limit.distance(stored));
        }
    }
    Ok(LoadedChart {
        samples,
        preamble,
        allowance,
        displacement,
        rows_past_count: rows.len() < raw.len(),
    })
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    source: Node<'_>,
) -> Result<Chart, ChartError> {
    let supports = source
        .pointer_array::<2>("surface")
        .filter(|supports| supports[0] > 1 && supports[1] > 1 && supports[0] != supports[1])
        .ok_or_else(|| invalid("intersection supports are unresolved"))?;
    let LoadedChart {
        samples,
        preamble,
        allowance,
        displacement,
        rows_past_count,
    } = load_samples(nodes, source, |rows| {
        let mut points = ctx.alloc_filled(
            rows.len(),
            Point3::new(0.0, 0.0, 0.0),
            "project intersection chart points",
        )?;
        for (point, metres) in points.iter_mut().zip(rows) {
            *point = millimetres(*metres);
        }
        Ok(points)
    })?;
    let (mut points, mut parameters) = (samples.points(), samples.parameters());
    if preamble.base_scale() < 0.0 {
        parameters.reverse();
        points.reverse();
    }
    let last = points
        .len()
        .checked_sub(1)
        .ok_or_else(|| invalid("intersection chart has no points"))?;
    let range = [parameters[0], parameters[last]];
    let knot_count = points
        .len()
        .checked_add(2)
        .ok_or_else(|| invalid("intersection chart knot count overflows"))?;
    let last_knot = knot_count
        .checked_sub(1)
        .ok_or_else(|| invalid("intersection chart has no knots"))?;
    let mut knots = ctx.alloc_filled(knot_count, range[0], "project intersection chart knots")?;
    knots[1..=points.len()].copy_from_slice(&parameters);
    knots[last_knot] = range[1];
    let curve = NurbsCurve::from_lanes(1, knots, points, None, false)
        .map_err(|_| invalid("intersection chart curve is invalid"))?;
    let fit = LegacyCache::try_new(allowance + displacement)
        .map_err(|_| invalid("intersection chart fit tolerance overflows millimetres"))?;
    Ok(Chart {
        supports,
        curve,
        range,
        fit,
        rows_past_count,
    })
}

/// Result of checking a `TRIMMED_CURVE` over a closed `INTERSECTION` curve.
pub(crate) enum ClosedTrim {
    /// Chart limits traverse the closed curve once, mapped onto `solved`.
    OneTurn([f64; 2]),
    /// The chart proves the trim limits do not traverse the closed curve once.
    NotOneTurn,
    /// The chart is missing or unreadable, or the closed seam cannot be checked.
    Unverifiable,
}

/// Upper bound (mm) on `arc_length - chord_length` across `samples` for a
/// curve whose sagitta over each chord is at most `sagitta_mm`. For a circular
/// arc of chord `c` and sagitta `s` with `s < c/2`, `r = ((c/2)^2 + s^2)/(2s)`
/// and `arc = 2 r asin(c / (2r))`.
fn chord_arc_slack_mm(samples: &ChartSamples, sagitta_mm: f64) -> f64 {
    if !(sagitta_mm > 0.0 && sagitta_mm.is_finite()) {
        return 0.0;
    }
    samples
        .points()
        .windows(2)
        .map(|pair| {
            let chord = pair[0].distance(pair[1]);
            let half = chord * 0.5;
            if half <= sagitta_mm {
                return (std::f64::consts::PI - 2.0) * sagitta_mm;
            }
            let radius = (half * half + sagitta_mm * sagitta_mm) / (2.0 * sagitta_mm);
            let arc = 2.0 * radius * (half / radius).clamp(0.0, 1.0).asin();
            (arc - chord).max(0.0)
        })
        .sum()
}

/// Checks the chart-space `limits` of a `TRIMMED_CURVE` whose `INTERSECTION`
/// basis solves to the closed curve `solved`, mapping full-turn limits onto
/// `solved` for analytic conics.
pub(crate) fn closed_trim_range(
    nodes: &Nodes<'_>,
    source: Node<'_>,
    limits: [f64; 2],
    solved: &SolvedCurveGeometry,
) -> ClosedTrim {
    let Ok(loaded) = load_samples(nodes, source, |rows| {
        Ok(rows.iter().copied().map(millimetres).collect())
    }) else {
        return ClosedTrim::Unverifiable;
    };
    let closure_allowance = loaded.allowance + loaded.displacement;
    let [start_pt, end_pt] = loaded.samples.endpoints();
    if start_pt.distance(end_pt) > closure_allowance {
        return ClosedTrim::Unverifiable;
    }
    let params = loaded.samples.parameters();
    let (Some(&p0), Some(&p1)) = (params.first(), params.last()) else {
        return ClosedTrim::Unverifiable;
    };
    let (chart_low, chart_high) = (p0.min(p1), p0.max(p1));
    let chart_span = chart_high - chart_low;
    let [t0, t1] = [limits[0].min(limits[1]), limits[0].max(limits[1])];
    let trim_span = t1 - t0;
    if !(chart_span > 0.0 && trim_span > 0.0) {
        return ClosedTrim::NotOneTurn;
    }
    let scale_abs = loaded.preamble.base_scale().abs();
    let param_allowance = closure_allowance / MM_PER_M * scale_abs;
    let chord_to_arc_bound =
        chord_arc_slack_mm(&loaded.samples, loaded.allowance) / MM_PER_M * scale_abs;
    let arc_span = match solved {
        SolvedCurveGeometry::Circle(circle) => {
            Some(std::f64::consts::TAU * circle.radius().get() / MM_PER_M * scale_abs)
        }
        _ => None,
    };
    let matches_chart = (trim_span - chart_span).abs() <= param_allowance + chord_to_arc_bound;
    let matches_arc = arc_span.is_some_and(|span| (trim_span - span).abs() <= param_allowance);
    if !matches_chart && !matches_arc {
        return ClosedTrim::NotOneTurn;
    }
    let target = chart_low + f64::rem_euclid(t0 - chart_low, chart_span);
    let point = if (target - chart_low).abs() <= param_allowance
        || (chart_high - target).abs() <= param_allowance
    {
        start_pt
    } else {
        let pts = loaded.samples.points();
        let mut found = start_pt;
        for (pair, pt_pair) in params.windows(2).zip(pts.windows(2)) {
            let [a, b] = [pair[0], pair[1]];
            if (a - target) * (b - target) <= 0.0 && a != b {
                let u = ((target - a) / (b - a)).clamp(0.0, 1.0);
                let [p0, p1] = [pt_pair[0], pt_pair[1]];
                found = Point3::new(
                    p0.x + (p1.x - p0.x) * u,
                    p0.y + (p1.y - p0.y) * u,
                    p0.z + (p1.z - p0.z) * u,
                );
                break;
            }
        }
        found
    };
    match solved {
        SolvedCurveGeometry::Circle(circle) => {
            let frame = circle.frame();
            let rel = point.vector_from(circle.center().get());
            let angle = rel
                .dot(*frame.binormal().as_raw())
                .atan2(rel.dot(*frame.reference().as_raw()));
            ClosedTrim::OneTurn([angle, angle + std::f64::consts::TAU])
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let frame = ellipse.frame();
            let rel = point.vector_from(ellipse.center().get());
            let y = rel.dot(*frame.binormal().as_raw()) / ellipse.minor_radius().get();
            let x = rel.dot(*frame.reference().as_raw()) / ellipse.major_radius().get();
            let angle = y.atan2(x);
            ClosedTrim::OneTurn([angle, angle + std::f64::consts::TAU])
        }
        _ => ClosedTrim::Unverifiable,
    }
}

#[cfg(test)]
mod tests {
    use super::{project, ChartError};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_parasolid::records::{node_type, PrimaryRecords};

    const EPS_CHART_PARAMETER: f64 = 1.0e-12;
    const EPS_CHART_FIT_MM: f64 = 1.0e-12;

    #[test]
    fn native_chart_retains_closed_points_fit_and_parameter_direction() {
        for (scale, expected) in [(1.0, [0.0, 4.0]), (-2.0, [-8.0, 0.0])] {
            let bytes = crate::test_support::chart_partition(scale);
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
            let records = PrimaryRecords::read(&bytes)
                .expect("header")
                .expect("partition");
            assert!(records.is_terminated());
            let nodes = records.nodes().map(|node| (node.index(), node)).collect();
            let source = records
                .nodes()
                .find(|node| node.kind() == node_type::INTERSECTION)
                .expect("intersection");
            let chart = project(&ctx, &nodes, source).expect("chart");
            for (actual, expected) in chart.range.into_iter().zip(expected) {
                assert!((actual - expected).abs() < EPS_CHART_PARAMETER);
            }
            assert!(!chart.curve.periodic());
            assert_eq!(chart.curve.degree(), 1);
            assert_eq!(chart.curve.control_points().len(), 5);
            assert_eq!(
                chart.curve.control_points()[1].get().x,
                if scale > 0.0 { 1000.0 } else { 0.0 }
            );
            assert!((chart.fit.fit_tolerance().get() - 0.001).abs() < EPS_CHART_FIT_MM);
            ctx.finish_session().expect("session");
        }
    }

    #[test]
    fn a_repeated_chart_point_adds_no_knot() {
        let mut bytes = crate::test_support::chart_partition(1.0);
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let rows = records
            .nodes()
            .find(|node| node.kind() == node_type::CHART)
            .expect("chart")
            .field_range("hvec")
            .expect("points");
        bytes[rows.start + 24..rows.start + 32].copy_from_slice(&0.0_f64.to_be_bytes());
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes = records.nodes().map(|node| (node.index(), node)).collect();
        let source = records
            .nodes()
            .find(|node| node.kind() == node_type::INTERSECTION)
            .expect("intersection");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        let chart = project(&ctx, &nodes, source).expect("chart");
        assert_eq!(chart.curve.control_points().len(), 4);
        assert_eq!(chart.curve.knots().as_slice()[..2], [0.0, 0.0]);
        assert!(chart.curve.knots().as_slice()[2] > 0.0);
        ctx.finish_session().expect("session");
    }

    #[test]
    fn inconsistent_chart_count_is_a_data_refusal() {
        let mut bytes = crate::test_support::chart_partition(1.0);
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let count = records
            .nodes()
            .find(|node| node.kind() == node_type::CHART)
            .expect("chart")
            .field_range("chart_count")
            .expect("count");
        bytes[count].copy_from_slice(&0u32.to_be_bytes());
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes = records.nodes().map(|node| (node.index(), node)).collect();
        let source = records
            .nodes()
            .find(|node| node.kind() == node_type::INTERSECTION)
            .expect("intersection");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        assert!(matches!(
            project(&ctx, &nodes, source),
            Err(ChartError::Data(_))
        ));
        ctx.finish_session().expect("session");
    }

    #[test]
    fn a_chart_with_more_rows_than_its_count_reads_the_first_rows() {
        let mut bytes = crate::test_support::chart_partition(1.0);
        let (count, limit) = {
            let records = PrimaryRecords::read(&bytes)
                .expect("header")
                .expect("partition");
            let field = |index: u32, name: &str| {
                records
                    .nodes()
                    .find(|node| node.index() == index)
                    .and_then(|node| node.field_range(name))
                    .expect("field")
            };
            (field(5, "chart_count"), field(7, "hvec"))
        };
        bytes[count].copy_from_slice(&3u32.to_be_bytes());
        for (at, value) in [1.0_f64, 1.0, 0.0].into_iter().enumerate() {
            let at = limit.start + 8 * at;
            bytes[at..at + 8].copy_from_slice(&value.to_be_bytes());
        }
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes = records.nodes().map(|node| (node.index(), node)).collect();
        let source = records
            .nodes()
            .find(|node| node.kind() == node_type::INTERSECTION)
            .expect("intersection");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        let chart = project(&ctx, &nodes, source).expect("chart");
        assert!(chart.rows_past_count);
        let points: Vec<_> = chart
            .curve
            .control_points()
            .iter()
            .map(|point| [point.get().x, point.get().y, point.get().z])
            .collect();
        assert_eq!(
            points,
            [[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [1000.0, 1000.0, 0.0]]
        );
        ctx.finish_session().expect("session");
    }

    #[test]
    fn closed_chart_polyline_is_clamped_and_non_periodic() {
        let bytes = crate::test_support::chart_partition(-1.0);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes = records.nodes().map(|node| (node.index(), node)).collect();
        let source = records
            .nodes()
            .find(|node| node.kind() == node_type::INTERSECTION)
            .expect("intersection");
        let chart = project(&ctx, &nodes, source).expect("chart");
        assert!(!chart.curve.periodic());
        ctx.finish_session().expect("session");
    }

    #[test]
    fn distant_terminator_without_matching_branch_is_rejected() {
        let mut bytes = crate::test_support::chart_partition(1.0);
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let limit = records
            .nodes()
            .find(|node| node.index() == 6)
            .expect("start limit")
            .field_range("hvec")
            .expect("hvec");
        // Move start terminator 50 mm (0.05 m) away from points[0] = (0,0,0).
        bytes[limit.start..limit.start + 8].copy_from_slice(&0.05_f64.to_be_bytes());
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes = records.nodes().map(|node| (node.index(), node)).collect();
        let source = records
            .nodes()
            .find(|node| node.kind() == node_type::INTERSECTION)
            .expect("intersection");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        assert!(matches!(
            project(&ctx, &nodes, source),
            Err(ChartError::Data(_))
        ));
        ctx.finish_session().expect("session");
    }

    #[test]
    fn null_chordal_error_uses_linear_resolution_as_fit_tolerance() {
        use cadmpeg_parasolid::records::fields::NULL_REAL_BYTES;
        let mut bytes = crate::test_support::chart_partition(1.0);
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let err = records
            .nodes()
            .find(|node| node.kind() == node_type::CHART)
            .expect("chart")
            .field_range("chordal_error")
            .expect("chordal_error");
        bytes[err].copy_from_slice(&NULL_REAL_BYTES);
        let records = PrimaryRecords::read(&bytes)
            .expect("header")
            .expect("partition");
        let nodes = records.nodes().map(|node| (node.index(), node)).collect();
        let source = records
            .nodes()
            .find(|node| node.kind() == node_type::INTERSECTION)
            .expect("intersection");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        let chart = project(&ctx, &nodes, source).expect("chart");
        let fit = chart.fit.fit_tolerance().get();
        assert!(fit > 0.0 && fit <= 1.0e-4, "unexpected fit {fit}");
        ctx.finish_session().expect("session");
    }
}
