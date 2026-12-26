// SPDX-License-Identifier: Apache-2.0
//! Native intersection chart caches and parameter intervals.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::xt::carrier::intersection::chart_samples::{ChartPreamble, ChartSamples};

use crate::geometry::Nodes;

const MM_PER_METRE: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();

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
    pub(crate) fit: Option<LegacyCache>,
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
    let point = cadmpeg_ir::units::FinitePoint3::new(millimetres(*points.first()?))
        .map(cadmpeg_ir::units::FinitePoint3::get)?;
    let branch = match points.get(1) {
        Some(raw) => Some(
            cadmpeg_ir::units::FinitePoint3::new(millimetres(*raw))
                .map(cadmpeg_ir::units::FinitePoint3::get)?,
        ),
        None => None,
    };
    Some((point, branch))
}

fn millimetres([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x * MM_PER_METRE, y * MM_PER_METRE, z * MM_PER_METRE)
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
    let chart = source
        .pointer("chart")
        .and_then(|index| nodes.get(&index))
        .copied()
        .ok_or_else(|| invalid("intersection chart is unresolved"))?;
    let raw = chart
        .hvec_points("hvec")
        .ok_or_else(|| invalid("intersection chart points are absent"))?;
    if raw.len() < 2 || u32::try_from(raw.len()).ok() != chart.integer("chart_count") {
        return Err(invalid("intersection chart count is inconsistent"));
    }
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
    let mut points = ctx.alloc_filled(
        raw.len(),
        Point3::new(0.0, 0.0, 0.0),
        "project intersection chart points",
    )?;
    for (point, metres) in points.iter_mut().zip(raw) {
        *point = millimetres(metres);
    }
    // A repeated point has no chord; its knot would only stop the refinement.
    points.dedup();
    let samples = ChartSamples::along_chords(points, preamble)
        .ok_or_else(|| invalid("intersection chart points or parameters are invalid"))?;
    let (mut points, mut parameters) = (samples.points(), samples.parameters());
    let allowance = preamble.chordal_error().map_or(
        cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM,
        |error| error.get() * MM_PER_METRE,
    );
    let mut displacement = 0.0_f64;
    for (name, end) in [("start", 0_usize), ("end", 1_usize)] {
        let Some((point, branch)) = terminator(nodes, source, name) else {
            continue;
        };
        let index = if end == 0 { 0 } else { points.len() - 1 };
        let endpoint = points[index];
        let distance = point.distance(endpoint);
        if distance <= allowance {
            let beside = if end == 0 {
                points[1]
            } else {
                points[index - 1]
            };
            let step = point.vector_from(endpoint);
            if step.dot(endpoint.vector_from(beside)) > 0.0 {
                let direction = if end == 0 { -1.0 } else { 1.0 };
                let shifted = parameters[index]
                    + direction * (step.norm() / MM_PER_METRE) * preamble.base_scale();
                if !shifted.is_finite() {
                    return Err(invalid("intersection chart parameter overflows"));
                }
                parameters[index] = shifted;
            }
            displacement = displacement.max(distance);
            points[index] = point;
        } else if branch.is_some_and(|witness| witness.distance(endpoint) <= allowance) {
            let direction = if end == 0 { -1.0 } else { 1.0 };
            let extended =
                parameters[index] + direction * (distance / MM_PER_METRE) * preamble.base_scale();
            if !extended.is_finite() {
                return Err(invalid("intersection chart parameter overflows"));
            }
            if end == 0 {
                points.insert(0, point);
                parameters.insert(0, extended);
            } else {
                points.push(point);
                parameters.push(extended);
            }
        } else {
            return Err(invalid(
                "intersection terminator does not match chart endpoint",
            ));
        }
    }
    if preamble.base_scale() < 0.0 {
        parameters.reverse();
        points.reverse();
    }
    let last = points.len() - 1;
    let range = [parameters[0], parameters[last]];
    let knot_count = points
        .len()
        .checked_add(2)
        .ok_or_else(|| invalid("intersection chart knot count overflows"))?;
    let mut knots = ctx.alloc_filled(knot_count, range[0], "project intersection chart knots")?;
    knots[1..=points.len()].copy_from_slice(&parameters);
    knots[knot_count - 1] = range[1];
    let curve = NurbsCurve::from_lanes(1, knots, points, None, false)
        .map_err(|_| invalid("intersection chart curve is invalid"))?;
    let fit = Some(
        LegacyCache::try_new(allowance + displacement)
            .map_err(|_| invalid("intersection chart fit tolerance overflows millimetres"))?,
    );
    Ok(Chart {
        supports,
        curve,
        range,
        fit,
    })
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
            assert!(
                (chart.fit.expect("fit").fit_tolerance().get() - 0.001).abs() < EPS_CHART_FIT_MM
            );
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
        use cadmpeg_parasolid::xt::carrier::intersection::chart_samples::MISSING_PARAMETER;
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
        bytes[err].copy_from_slice(&MISSING_PARAMETER.to_be_bytes());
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
        let fit = chart
            .fit
            .expect("null chordal error should state linear resolution fit")
            .fit_tolerance()
            .get();
        assert!(fit > 0.0 && fit <= 1.0e-4, "unexpected fit {fit}");
        ctx.finish_session().expect("session");
    }
}
