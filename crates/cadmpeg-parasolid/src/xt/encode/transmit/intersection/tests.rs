// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the INTERSECTION records of the transmit writer.

use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::FiniteVector;

use super::chart;
use crate::test_support::intersection::{
    intersection_cube, intersection_on_blend, with_plane_lanes,
};
use crate::xt::carrier::intersection::{scan_with_graph, ChartPointLayout, IntersectionCurve};
use crate::xt::encode::{writable_model, write_transmit_stream};
use crate::xt::layout_profile::ParasolidFixedLayout;
use crate::xt::node_kind::NodeKind;
use crate::xt::XtKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::blends::BlendCrossSection;

/// The largest model-space or parameter difference that a metre round trip
/// of a millimetre value introduces at the cube scale.
const ROUND_TRIP_TOLERANCE: f64 = 1.0e-12;

fn stream_of(ir: &cadmpeg_ir::document::CadIr) -> Vec<u8> {
    write_transmit_stream(
        &writable_model(ir).expect("the model is writable").ir,
        &crate::test_support::mesh::profile(),
    )
    .expect("the model states a transmit stream")
}

fn read_intersections(stream: &[u8]) -> Vec<IntersectionCurve> {
    let graph = crate::xt::topology::Graph::parse_source(stream, &ParasolidFixedLayout)
        .expect("the written stream parses");
    scan_with_graph(
        &ParasolidFixedLayout,
        stream,
        &graph,
        XtKind::Partition,
        ChartPointLayout::Xyz3,
        crate::xt::carrier::intersection::AbsentLimit::Refused,
    )
    .expect("the intersection scan stays within limits")
    .curves
}

fn edge_cache(ir: &cadmpeg_ir::document::CadIr) -> (Vec<Point3>, Vec<f64>) {
    let curve = ir.geometry.edges[0].carrier.curve().expect("an edge curve");
    let carrier = ir.geometry.curves.iter().find(|c| &c.id == curve).unwrap();
    let Some(SolvedCurveGeometry::Nurbs(cache)) = carrier.geometry.solved_cache() else {
        panic!("a NURBS chart cache")
    };
    let knots = cache.knots().as_slice();
    (
        cache.pole_rows().raw_points(),
        knots[1..knots.len() - 1].to_vec(),
    )
}

#[test]
fn a_raised_cache_tolerance_states_the_serialized_chordal_error() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    for procedural in &mut ir.geometry.procedural_curves {
        procedural
            .require_cache_fit_tolerance(
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(3.0).expect("admissible"),
            )
            .expect("an intersection holds a legacy cache");
    }
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    assert!(intersection
        .fit_tolerance
        .is_some_and(|tolerance| (tolerance.get() - 0.5).abs() <= ROUND_TRIP_TOLERANCE));
}

#[test]
fn a_scaled_chart_states_its_base_scale() {
    let ir = intersection_cube(2.5, 0.5).expect("the intersection fixture");
    let stream = stream_of(&ir);
    let [intersection] = &read_intersections(&stream)[..] else {
        panic!("one intersection construction")
    };
    let (_, parameters) = edge_cache(&ir);
    for (read, written) in intersection.samples.parameters().iter().zip(&parameters) {
        assert!((read - written).abs() <= ROUND_TRIP_TOLERANCE);
    }
}

#[test]
fn a_scaled_chart_reads_back_to_its_exact_parameters() {
    let ir = intersection_cube(std::f64::consts::PI / 7.0, 0.5).expect("the intersection fixture");
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    let (_, parameters) = edge_cache(&ir);
    assert_eq!(intersection.samples.parameters(), parameters);
}

/// Chart points with chords of unequal, irregular lengths.
fn irregular_points() -> Vec<Point3> {
    (0..12_i32)
        .map(|step| {
            let t = f64::from(step);
            Point3::new(
                t * 1.37,
                (t * t).mul_add(0.913, 0.1),
                (t * 0.71).sin() * 3.3,
            )
        })
        .collect()
}

#[test]
fn the_exact_base_scale_reproduces_every_chord_rule_parameter() {
    let points = irregular_points();
    let mut inexact_estimates = 0_usize;
    for step in 1..200_i32 {
        let source_scale = f64::from(step) * 0.618_033_988_749_894_8;
        let mut parameters = vec![-0.25];
        parameters.extend(super::chord_rule_parameters(&points, -0.25, source_scale));
        let scale = super::exact_base_scale(&points, &parameters).expect("an exact scale");
        let read: Vec<f64> = super::chord_rule_parameters(&points, -0.25, scale).collect();
        assert_eq!(read, parameters[1..]);
        let span = parameters[parameters.len() - 1] - parameters[0];
        let chord: f64 = points
            .windows(2)
            .map(|pair| Point3::distance(pair[0], pair[1]) / 1000.0)
            .sum();
        let estimate: Vec<f64> =
            super::chord_rule_parameters(&points, -0.25, span / chord).collect();
        if estimate != parameters[1..] {
            inexact_estimates += 1;
        }
    }
    assert!(inexact_estimates > 0);
}

#[test]
fn parameters_off_the_chord_rule_have_no_exact_base_scale() {
    let points = irregular_points();
    let mut parameters = vec![0.0];
    parameters.extend(super::chord_rule_parameters(&points, 0.0, 1.5));
    parameters[4] += 1.0e-9;
    assert_eq!(super::exact_base_scale(&points, &parameters), None);
}

#[test]
fn a_chart_cache_intersection_is_not_reduced() {
    let ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let curve = ir.geometry.edges[0].carrier.curve().unwrap();
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.reduced.is_empty());
    let carrier = writable
        .ir
        .geometry
        .curves
        .iter()
        .find(|c| &c.id == curve)
        .unwrap();
    assert!(matches!(carrier.geometry, CurveGeometry::Procedural { .. }));
}

#[test]
fn a_cache_off_the_chord_rule_is_reduced_to_its_cache() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let curve = ir.geometry.edges[0].carrier.curve().unwrap().clone();
    let carrier = ir
        .geometry
        .curves
        .iter_mut()
        .find(|c| c.id == curve)
        .unwrap();
    let CurveGeometry::Procedural {
        cache: Some(SolvedCurveGeometry::Nurbs(cache)),
        ..
    } = &mut carrier.geometry
    else {
        panic!("a NURBS chart cache")
    };
    let mut knots = cache.knots().as_slice().to_vec();
    knots[2] *= 1.25;
    let points = cache.pole_rows().raw_points();
    *cache = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, knots, points, None, false)
        .expect("a valid chart cache");
    let carrier = ir.geometry.curves.iter().find(|c| c.id == curve).unwrap();
    assert!(chart(
        &super::ChartIndex::new(&ir),
        &carrier.geometry,
        super::BlendSupports::Refused
    )
    .is_none());
    assert_eq!(
        writable_model(&ir)
            .expect("the model is writable")
            .reduced
            .len(),
        1
    );
    assert!(read_intersections(&stream_of(&ir)).is_empty());
}

/// Whether the serialized plane `lane` in metres reproduces the model `lane`.
fn states_plane_lane(serialized: &[FiniteVector<2>], lane: &[Point2]) -> bool {
    serialized.len() == lane.len()
        && serialized.iter().zip(lane).all(|(pair, point)| {
            (pair[0] * 1000.0 - point.u).abs() <= ROUND_TRIP_TOLERANCE
                && (pair[1] * 1000.0 - point.v).abs() <= ROUND_TRIP_TOLERANCE
        })
}

#[test]
fn complete_support_lanes_state_one_tuple_for_each_chart_point() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let lanes = with_plane_lanes(&mut ir, [true, true]).expect("the plane lanes");
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    for (serialized, lane) in intersection.support_uv.iter().zip(&lanes) {
        assert!(states_plane_lane(
            serialized.as_deref().expect("a lane"),
            lane
        ));
    }
}

#[test]
fn a_second_support_lane_alone_states_the_sentinel_on_the_first_support() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let lanes = with_plane_lanes(&mut ir, [false, true]).expect("the plane lanes");
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    let first = intersection.support_uv[0].as_deref().expect("a tuple lane");
    assert!(first
        .iter()
        .flat_map(|pair| pair.iter())
        .all(|value| value.to_bits() == crate::xt::driver::MISSING_TOLERANCE.to_bits()));
    assert!(states_plane_lane(
        intersection.support_uv[1].as_deref().expect("a lane"),
        &lanes[1]
    ));
}

#[test]
fn a_first_support_lane_alone_states_one_pair_lane() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let lanes = with_plane_lanes(&mut ir, [true, false]).expect("the plane lanes");
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    assert!(states_plane_lane(
        intersection.support_uv[0].as_deref().expect("a lane"),
        &lanes[0]
    ));
    assert!(intersection.support_uv[1].is_none());
}

#[test]
fn an_incomplete_lane_is_not_stated() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    with_plane_lanes(&mut ir, [true, false]).expect("the plane lanes");
    let context = ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .unwrap();
    let Some(PcurveGeometry::Nurbs { nurbs }) = context.sides()[0]
        .pcurve
        .as_ref()
        .map(|pcurve| pcurve.geometry.clone())
    else {
        panic!("a lane")
    };
    let mut points = nurbs.control_points();
    points[1] = cadmpeg_ir::units::FinitePoint2::new(Point2::new(
        crate::xt::driver::MISSING_TOLERANCE,
        crate::xt::driver::MISSING_TOLERANCE,
    ))
    .unwrap();
    let nurbs = PcurveNurbs::from_lanes(1, nurbs.knots().as_slice().to_vec(), points, None, false)
        .expect("a degree-1 lane");
    context.set_unmapped_pcurve(0, Some(PcurveGeometry::Nurbs { nurbs }));
    let stream = stream_of(&ir);
    let [intersection] = &read_intersections(&stream)[..] else {
        panic!("one intersection construction")
    };
    assert_eq!(intersection.support_uv, [None, None]);
}

/// Give each coedge on the first edge of `ir` the lane of the support side
/// that carries its face as its pcurve.
fn with_edge_pcurves(ir: &mut CadIr) {
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveMetadata};
    use cadmpeg_ir::topology::PcurveUse;
    let edge = ir.geometry.edges[0].id.clone();
    let sides = ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .expect("an intersection")
        .sides()
        .clone();
    for index in 0..ir.geometry.coedges.len() {
        let coedge = &ir.geometry.coedges[index];
        if coedge.edge != edge {
            continue;
        }
        let face = ir
            .geometry
            .loops
            .iter()
            .find(|loop_| loop_.id == coedge.owner_loop)
            .map(|loop_| loop_.face.clone())
            .expect("a loop");
        let surface = ir
            .geometry
            .faces
            .iter()
            .find(|candidate| candidate.id == face)
            .map(|face| face.surface.clone())
            .expect("a face");
        let Some(geometry) = sides
            .iter()
            .find(|side| side.surface.as_ref() == Some(&surface))
            .and_then(|side| side.pcurve.as_ref())
            .map(|pcurve| pcurve.geometry.clone())
        else {
            continue;
        };
        let id = cadmpeg_ir::ids::PcurveId::mint(format!("test:model:edge-pcurve#{index}"))
            .expect("identity grammar");
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry,
            metadata: PcurveMetadata::default(),
        });
        ir.geometry.coedges[index].pcurves = vec![PcurveUse {
            pcurve: id,
            isoparametric: None,
            parameter_range: None,
        }];
    }
}

/// Raise the cache fit tolerance of every construction of `ir` to `value`.
fn raise_cache_tolerances(ir: &mut CadIr, value: f64) {
    for procedural in &mut ir.geometry.procedural_curves {
        procedural
            .require_cache_fit_tolerance(
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(value)
                    .expect("admissible"),
            )
            .expect("an intersection holds a legacy cache");
    }
}

#[test]
fn lanes_of_a_raised_cache_tolerance_that_reproduce_the_chart_are_stated() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let lanes = with_plane_lanes(&mut ir, [true, true]).expect("the plane lanes");
    with_edge_pcurves(&mut ir);
    raise_cache_tolerances(&mut ir, 3.0);
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    for (serialized, lane) in intersection.support_uv.iter().zip(&lanes) {
        assert!(states_plane_lane(
            serialized.as_deref().expect("a lane"),
            lane
        ));
    }
}

#[test]
fn a_lane_of_a_raised_cache_tolerance_beyond_the_chordal_error_is_not_stated() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let lanes = with_plane_lanes(&mut ir, [true, true]).expect("the plane lanes");
    with_edge_pcurves(&mut ir);
    let shifted: Vec<Point2> = lanes[0]
        .iter()
        .map(|point| Point2::new(point.u + 1.0, point.v))
        .collect();
    let (_, parameters) = edge_cache(&ir);
    let mut knots = vec![parameters[0]];
    knots.extend(&parameters);
    knots.push(*parameters.last().unwrap());
    let nurbs = PcurveNurbs::from_lanes(1, knots, shifted, None, false).expect("a degree-1 lane");
    ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .unwrap()
        .set_unmapped_pcurve(0, Some(PcurveGeometry::Nurbs { nurbs }));
    raise_cache_tolerances(&mut ir, 3.0);
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    let first = intersection.support_uv[0].as_deref().expect("a tuple lane");
    assert!(first
        .iter()
        .flat_map(|pair| pair.iter())
        .all(|value| value.to_bits() == crate::xt::driver::MISSING_TOLERANCE.to_bits()));
    assert!(states_plane_lane(
        intersection.support_uv[1].as_deref().expect("a lane"),
        &lanes[1]
    ));
}

#[test]
fn lanes_of_a_raised_cache_tolerance_on_coedges_without_a_pcurve_are_not_stated() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    with_plane_lanes(&mut ir, [true, true]).expect("the plane lanes");
    raise_cache_tolerances(&mut ir, 3.0);
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    assert_eq!(intersection.support_uv, [None, None]);
}

#[test]
fn lanes_of_a_raised_cache_tolerance_with_one_coedge_without_a_pcurve_are_not_stated() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    with_plane_lanes(&mut ir, [true, true]).expect("the plane lanes");
    with_edge_pcurves(&mut ir);
    let edge = ir.geometry.edges[0].id.clone();
    if let Some(coedge) = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| coedge.edge == edge)
    {
        coedge.pcurves.clear();
    }
    raise_cache_tolerances(&mut ir, 3.0);
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    assert_eq!(intersection.support_uv, [None, None]);
}

#[test]
fn a_lane_constant_over_distinct_chart_points_is_not_stated() {
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let lanes = with_plane_lanes(&mut ir, [true, false]).expect("the plane lanes");
    let mut constant = lanes[0].clone();
    constant[2] = constant[1];
    let (_, parameters) = edge_cache(&ir);
    let mut knots = vec![parameters[0]];
    knots.extend(&parameters);
    knots.push(*parameters.last().unwrap());
    let nurbs = PcurveNurbs::from_lanes(1, knots, constant, None, false).expect("a degree-1 lane");
    ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .unwrap()
        .set_unmapped_pcurve(0, Some(PcurveGeometry::Nurbs { nurbs }));
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    assert_eq!(intersection.support_uv, [None, None]);
}

/// [`intersection_on_blend`] with the edge interval `[0, end_factor · span]`
/// over the chart span.
fn blend_supported_edge(
    spine: Option<usize>,
    cross_section: BlendCrossSection,
    end_factor: f64,
) -> CadIr {
    let mut ir = intersection_on_blend(0.25, spine, cross_section).expect("the blend fixture");
    let (_, parameters) = edge_cache(&ir);
    let span = parameters[parameters.len() - 1];
    ir.geometry.edges[0].set_param_range(Some(
        cadmpeg_ir::topology::ParameterInterval::new([0.0, end_factor * span]).unwrap(),
    ));
    ir
}

#[test]
fn an_interval_past_the_cache_keeps_a_blend_supported_intersection() {
    let ir = blend_supported_edge(Some(1), BlendCrossSection::Circular, 1.01);
    assert!(writable_model(&ir)
        .expect("the model is writable")
        .reduced
        .is_empty());
    let stream = stream_of(&ir);
    let [intersection] = &read_intersections(&stream)[..] else {
        panic!("one intersection construction")
    };
    assert!(intersection
        .fit_tolerance
        .is_some_and(|tolerance| (tolerance.get() - 0.5).abs() <= ROUND_TRIP_TOLERANCE));
    let graph = crate::xt::topology::Graph::parse_source(&stream, &ParasolidFixedLayout)
        .expect("the written stream parses");
    let secondary = intersection.secondary_support.expect("a second support");
    assert!(graph
        .get(NodeKind::BlendSurface, u32::from(secondary))
        .is_some());
}

#[test]
fn an_interval_the_cache_reaches_reduces_a_blend_supported_intersection() {
    let ir = blend_supported_edge(Some(1), BlendCrossSection::Circular, 1.0);
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(writable.reduced.len(), 1);
    assert!(writable.dropped_edge_intervals.is_empty());
    assert!(read_intersections(&stream_of(&ir)).is_empty());
}

#[test]
fn a_blend_support_without_a_spine_reduces_the_intersection_and_names_the_edge() {
    let ir = blend_supported_edge(None, BlendCrossSection::Circular, 1.01);
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(writable.reduced.len(), 1);
    assert_eq!(
        writable.dropped_edge_intervals,
        [ir.geometry.edges[0].id.to_string()]
    );
}

#[test]
fn a_conic_blend_support_reduces_the_intersection_and_names_the_edge() {
    let ir = blend_supported_edge(Some(1), BlendCrossSection::Conic, 1.01);
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(writable.reduced.len(), 1);
    assert_eq!(
        writable.dropped_edge_intervals,
        [ir.geometry.edges[0].id.to_string()]
    );
}
