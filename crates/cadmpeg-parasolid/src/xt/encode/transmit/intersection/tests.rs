// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the INTERSECTION records of the transmit writer.

use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{
    analytic::{CylinderSurface, PlaneSurface},
    procedural_surfaces::ProceduralSurfaceDefinition,
    surface_payloads::OffsetSurfaceConstruction,
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::EdgeCarrier;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector};

use super::chart;
use crate::test_support::intersection::{
    intersection_cube, intersection_on_blend, with_plane_lanes,
};
use crate::xt::carrier::intersection::{scan_with_graph, ChartPointLayout, IntersectionCurve};
use crate::xt::encode::{writable_model, write_transmit_stream};
use crate::xt::layout_profile::ParasolidFixedLayout;
use crate::xt::node_kind::NodeKind;
use crate::xt::XtKind;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, WorkBudget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::blends::BlendCrossSection;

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

/// Whether the writer states `geometry` as a chart.
fn is_charted(ir: &CadIr, geometry: &CurveGeometry) -> bool {
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    chart(&super::ChartIndex::new(ir), geometry, &context)
        .expect("the evaluation stays within limits")
        .is_some()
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
fn a_scaled_chart_reads_back_to_its_exact_parameters() {
    let ir = intersection_cube(std::f64::consts::PI / 7.0, 0.5).expect("the intersection fixture");
    let [intersection] = &read_intersections(&stream_of(&ir))[..] else {
        panic!("one intersection construction")
    };
    let (_, parameters) = edge_cache(&ir);
    assert_eq!(intersection.samples.parameters(), parameters);
}

fn irregular_steps() -> Vec<f64> {
    let points = (0..12_i32)
        .map(|step| {
            let t = f64::from(step);
            Point3::new(
                t * 1.37,
                (t * t).mul_add(0.913, 0.1),
                (t * 0.71).sin() * 3.3,
            )
        })
        .collect::<Vec<_>>();
    points
        .windows(2)
        .map(|pair| Point3::distance(pair[0], pair[1]) / 1000.0)
        .collect()
}

#[test]
fn the_exact_base_scale_reproduces_every_stepped_parameter() {
    let steps = irregular_steps();
    let mut inexact_estimates = 0_usize;
    for step in 1..200_i32 {
        let source_scale = f64::from(step) * 0.618_033_988_749_894_8;
        let mut parameters = vec![-0.25];
        parameters.extend(super::stepped_parameters(&steps, -0.25, source_scale));
        let scale = super::exact_base_scale(&steps, &parameters).expect("an exact scale");
        let read: Vec<f64> = super::stepped_parameters(&steps, -0.25, scale).collect();
        assert_eq!(read, parameters[1..]);
        let span = parameters[parameters.len() - 1] - parameters[0];
        let chord: f64 = steps.iter().sum();
        let estimate: Vec<f64> = super::stepped_parameters(&steps, -0.25, span / chord).collect();
        if estimate != parameters[1..] {
            inexact_estimates += 1;
        }
    }
    assert!(inexact_estimates > 0);
}

#[test]
fn parameters_off_the_chord_rule_have_no_exact_base_scale() {
    let steps = irregular_steps();
    let mut parameters = vec![0.0];
    parameters.extend(super::stepped_parameters(&steps, 0.0, 1.5));
    parameters[4] += 1.0e-9;
    assert_eq!(super::exact_base_scale(&steps, &parameters), None);
}

/// The fixture with its supports turned into a plane and a round cylinder, and
/// its chart into points at unequal angles of their circle with `parameters`.
fn round_intersection(angles: &[f64], parameters: &[f64]) -> (CadIr, CurveGeometry) {
    let points = angles.iter().map(|angle| sloped_point(0.0, *angle));
    sloped_intersection(0.0, points.collect(), parameters)
}

/// The point at `angle` of the cylinder of radius 20 on the plane that rises by
/// `slope` along x.
fn sloped_point(slope: f64, angle: f64) -> Point3 {
    let (x, y) = (20.0 * angle.cos(), 20.0 * angle.sin());
    Point3::new(x, y, slope * x)
}

/// The fixture of [`round_intersection`] with the plane at `slope` and with
/// `points` as its chart.
fn sloped_intersection(
    slope: f64,
    points: Vec<Point3>,
    parameters: &[f64],
) -> (CadIr, CurveGeometry) {
    const RADIUS: f64 = 20.0;
    let mut ir = intersection_cube(1.0, 0.5).expect("the intersection fixture");
    let geometry = &mut ir.geometry;
    let context = geometry.procedural_curves[0]
        .intersection_context_mut()
        .expect("an intersection");
    let supports = [0, 1].map(|side| context.sides()[side].surface.clone().expect("a support"));
    let up = Vector3::new(0.0, 0.0, 1.0);
    let (along, origin) = (Vector3::new(1.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0));
    let length = slope.hypot(1.0);
    let normal = Vector3::new(-slope / length, 0.0, 1.0 / length);
    let written = [
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(origin, normal, Vector3::new(0.0, 1.0, 0.0)).expect("a plane"),
        ),
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, up, along, RADIUS).expect("a cylinder"),
        ),
    ];
    for (support, written) in supports.iter().zip(written) {
        let surface = geometry.surfaces.iter_mut().find(|s| s.id == *support);
        surface.expect("the support").geometry = SurfaceGeometry::Solved(written);
    }
    let mut knots = parameters.to_vec();
    knots.insert(0, parameters[0]);
    knots.push(parameters[parameters.len() - 1]);
    let construction = geometry.procedural_curves[0].id.clone();
    let chart = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, knots, points, None, false)
        .expect("a valid chart cache");
    let carrier = CurveGeometry::Procedural {
        construction,
        cache: Some(SolvedCurveGeometry::Nurbs(chart)),
    };
    (ir, carrier)
}

/// A chord over the angle `d` of a circle makes the angle `d / 2` with the
/// tangents at both its ends, so its scale is `cos(d_0 / 2) / cos(d / 2)`.
#[test]
fn a_chart_on_a_bent_curve_is_written_by_its_native_parameters() {
    let angles = [-0.5_f64, -0.4, 0.1, 0.3, 0.9, 1.0];
    let halves = angles.windows(2).map(|pair| (pair[1] - pair[0]) / 2.0);
    let halves = halves.collect::<Vec<_>>();
    let accumulated = |step: &dyn Fn(f64) -> f64| {
        let mut parameters = vec![0.25];
        for half in &halves {
            parameters.push(parameters[parameters.len() - 1] + 0.04 * step(*half));
        }
        parameters
    };
    let native = accumulated(&|half| half.tan() * halves[0].cos());
    let (ir, carrier) = round_intersection(&angles, &native);
    assert!(is_charted(&ir, &carrier));

    // The reader would give this chart other parameters than its knots.
    let chords = accumulated(&f64::sin);
    let (ir, carrier) = round_intersection(&angles, &chords);
    assert!(!is_charted(&ir, &carrier));
}

/// The reader moves the start of a closed chart to a point outside its edges.
/// The scale of the native rule starts at the stored start, so the chart is
/// written from there, and its parameters are those before the move.
#[test]
fn a_closed_chart_is_written_from_its_stored_start() {
    const SLOPE: f64 = 0.8;
    const MOVED: usize = 4;
    let angles = [0.2_f64, 0.6, 1.2, 1.9, 2.7, 3.6, 4.2, 5.1, 5.8];
    let mut stored = angles.map(|angle| sloped_point(SLOPE, angle)).to_vec();
    stored.push(stored[0]);
    let mut native = vec![0.25];
    let mut rate = None;
    for (node, pair) in stored.windows(2).enumerate() {
        let chord = pair[1].vector_from(pair[0]);
        let share = |angle: f64| {
            let tangent = Vector3::new(-angle.sin(), angle.cos(), -SLOPE * angle.sin());
            chord.dot(tangent) / chord.norm() / tangent.norm()
        };
        let scale = rate.map_or(1.0, |rate| rate / share(angles[node]));
        rate = Some(scale * share(angles[(node + 1) % angles.len()]));
        native.push(native[node] + chord.norm() / 1000.0 * scale);
    }
    // The chart as the reader gives it, from the point `MOVED`.
    let period = native[native.len() - 1] - native[0];
    let mut points = stored[MOVED..].to_vec();
    points.extend(&stored[1..=MOVED]);
    let mut parameters = native[MOVED..].to_vec();
    parameters.extend(native[1..=MOVED].iter().map(|value| value + period));
    let written = |ir: &CadIr, carrier: &CurveGeometry| {
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let chart = chart(&super::ChartIndex::new(ir), carrier, &context)
            .expect("the evaluation stays within limits")
            .expect("a written chart");
        assert!((chart.base_parameter - native[0]).abs() <= ROUND_TRIP_TOLERANCE);
        assert!((chart.base_scale - 1.0).abs() <= 1.0e-9);
        assert_eq!(chart.points, stored);
    };
    let (ir, carrier) = sloped_intersection(SLOPE, points.clone(), &parameters);
    written(&ir, &carrier);

    // The same chart through the vertex of an edge between two of its points.
    let vertex = sloped_point(SLOPE, 3.1);
    let chord = points[1].vector_from(points[0]);
    let share = vertex.vector_from(points[0]).dot(chord) / chord.dot(chord);
    let end = share.mul_add(parameters[1] - parameters[0], parameters[0]);
    let range = [parameters[0], end];
    points.insert(1, vertex);
    parameters.insert(1, end);
    let (mut ir, carrier) = sloped_intersection(SLOPE, points, &parameters);
    let edge = &mut ir.geometry.edges[0];
    let curve = edge.carrier.curve().cloned();
    edge.carrier = EdgeCarrier::new(curve.clone(), Some(range)).expect("a range");
    let mut curves = ir.geometry.curves.iter_mut();
    let own = curves.find(|own| Some(&own.id) == curve.as_ref());
    own.expect("the curve of the edge").geometry = carrier.clone();
    ir.geometry.procedural_curves[0]
        .require_cache_fit_tolerance(
            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(5.0).expect("admissible"),
        )
        .expect("an intersection holds a legacy cache");
    written(&ir, &carrier);
}

/// The writer states a support with a solved cache as that cache, so the
/// reader takes the tangents from it and not from the construction.
#[test]
fn a_chart_is_written_by_the_supports_that_the_reader_finds() {
    let angles = [-0.5_f64, -0.4, 0.1, 0.3, 0.9, 1.0];
    let mut native = vec![0.25];
    for pair in angles.windows(2) {
        let step = 0.04 * ((pair[1] - pair[0]) / 2.0).tan() * 0.05_f64.cos();
        native.push(native[native.len() - 1] + step);
    }
    let (mut ir, carrier) = round_intersection(&angles, &native);
    let geometry = &mut ir.geometry;
    let context = geometry.procedural_curves[0]
        .intersection_context_mut()
        .expect("an intersection");
    let [plane, round] =
        [0, 1].map(|side| context.sides()[side].surface.clone().expect("a support"));
    // The construction of the round support is a plane beside the chart.
    let construction =
        ProceduralSurfaceId::mint("test:model:offset#round").expect("identity grammar");
    let distance = cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("a finite distance");
    geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(plane, distance)),
        None,
    ));
    let surface = geometry.surfaces.iter_mut().find(|s| s.id == round);
    let surface = &mut surface.expect("the support").geometry;
    let SurfaceGeometry::Solved(cylinder) = surface.clone() else {
        panic!("a solved support")
    };
    *surface = SurfaceGeometry::Procedural {
        construction,
        cache: Some(cylinder),
    };
    let curve = geometry
        .curves
        .iter_mut()
        .find(|curve| curve.geometry.procedural_construction() == carrier.procedural_construction())
        .expect("the curve of the intersection");
    curve.geometry = carrier;
    let id = curve.id.clone();
    let writable = writable_model(&ir).expect("the model is writable");
    let written = writable.ir.geometry.curves.iter().find(|c| c.id == id);
    assert!(matches!(
        written.expect("the curve").geometry,
        CurveGeometry::Procedural { .. }
    ));
}

/// A rolling ball of radius 2 in the corner of the plane `z = 0` and a round
/// wall of radius 20, with its contact on the plane as the chart of the first
/// intersection. `cached` is the radius of the cylinder that the blend holds as
/// its solved cache; the contact is a circle of radius 18. Returns the model,
/// the curve of the chart and the blend.
fn contact_on_cached_blend(
    cross_section: BlendCrossSection,
    signed_radius: f64,
    cached: f64,
) -> (CadIr, CurveId, SurfaceId) {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, blends::BlendSupport, legacy_cache::CacheContract,
    };

    let up = Vector3::new(0.0, 0.0, 1.0);
    let along = Vector3::new(1.0, 0.0, 0.0);
    let angles = [-0.5_f64, -0.4, 0.1, 0.3, 0.9, 1.0];
    let mut native = vec![0.25];
    for pair in angles.windows(2) {
        let step = 0.036 * ((pair[1] - pair[0]) / 2.0).tan() * 0.05_f64.cos();
        native.push(native[native.len() - 1] + step);
    }
    let (mut ir, carrier) = round_intersection(&angles, &native);
    let CurveGeometry::Procedural {
        construction,
        cache: Some(SolvedCurveGeometry::Nurbs(mut chart)),
    } = carrier
    else {
        panic!("a chart")
    };
    chart
        .try_map_control_points(|_, point| {
            let point = point.get();
            FinitePoint3::new(Point3::new(point.x * 0.9, point.y * 0.9, point.z)).ok_or(())
        })
        .expect("finite points");
    let geometry = &mut ir.geometry;
    let context = geometry.procedural_curves[0]
        .intersection_context_mut()
        .expect("an intersection");
    let [plane, blend] =
        [0, 1].map(|side| context.sides()[side].surface.clone().expect("a support"));
    let wall = SurfaceId::mint("test:model:surface#wall").expect("identity grammar");
    let spine = CurveId::mint("test:model:curve#spine").expect("identity grammar");
    let ball = ProceduralSurfaceId::mint("test:model:blend#0").expect("identity grammar");
    let carrier = geometry.surfaces.iter_mut().find(|s| s.id == blend);
    let carrier = &mut carrier.expect("the support").geometry;
    let round = std::mem::replace(
        carrier,
        SurfaceGeometry::Procedural {
            construction: ball.clone(),
            cache: Some(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), up, along, cached)
                    .expect("a cylinder"),
            )),
        },
    );
    geometry.surfaces.push(Surface {
        id: wall.clone(),
        geometry: round,
        source_object: None,
    });
    geometry.curves.push(Curve {
        id: spine.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(Point3::new(0.0, 0.0, 2.0), up, along, 18.0).expect("a circle"),
        )),
        parameter_range: None,
        source_object: None,
    });
    let support = |surface, reversed| Some(BlendSupport { surface, reversed });
    geometry.procedural_surfaces.push(ProceduralSurface::new(
        ball,
        ProceduralSurfaceDefinition::Blend(
            BlendSurfacePayload::try_new(
                [support(plane, false), support(wall, true)],
                Some(spine),
                BlendRadiusLaw::Constant {
                    signed_radius: cadmpeg_ir::scalar::Length::new(signed_radius)
                        .expect("a finite radius"),
                },
                cross_section,
                CacheContract::from_form(None),
            )
            .expect("a constant-radius blend"),
        ),
        None,
    ));
    let curve = geometry
        .curves
        .iter_mut()
        .find(|curve| curve.geometry.procedural_construction() == Some(&construction))
        .expect("the curve of the intersection");
    curve.geometry = CurveGeometry::Procedural {
        construction,
        cache: Some(SolvedCurveGeometry::Nurbs(chart)),
    };
    let curve = curve.id.clone();
    (ir, curve, blend)
}

/// The kind of the second support of the one intersection that `ir` writes,
/// after the reader finds the chart parameters again. `None` where the curve is
/// written as its cache.
fn written_blend_support(ir: &CadIr) -> Option<NodeKind> {
    let stream = stream_of(ir);
    let curves = read_intersections(&stream);
    let [intersection] = &curves[..] else {
        assert!(curves.is_empty());
        return None;
    };
    let graph = crate::xt::topology::Graph::parse_source(&stream, &ParasolidFixedLayout)
        .expect("the written stream parses");
    let secondary = u32::from(intersection.secondary_support.expect("a second support"));
    [
        NodeKind::BlendSurface,
        NodeKind::Cylinder,
        NodeKind::OffsetSurface,
    ]
    .into_iter()
    .find(|kind| graph.get(*kind, secondary).is_some())
}

/// The points of the chart miss the cache, so a reader of the cache would find
/// no tangent. The chart names the blend, and the face keeps the cache.
#[test]
fn a_chart_off_the_cache_of_a_blend_names_the_blend() {
    let (ir, curve, blend) = contact_on_cached_blend(BlendCrossSection::Circular, 2.0, 18.001);
    let writable = writable_model(&ir).expect("the model is writable");
    let reduced = |id: &str| writable.reduced.iter().any(|reduced| reduced.id == id);
    assert!(!reduced(curve.as_str()));
    assert!(reduced(blend.as_str()));
    let written = &writable.ir.geometry;
    let solved = |id: &SurfaceId| {
        let surface = written.surfaces.iter().find(|surface| surface.id == *id);
        matches!(
            surface.expect("the surface").geometry,
            SurfaceGeometry::Solved(_)
        )
    };
    assert!(written.faces.iter().all(|face| solved(&face.surface)));
    assert_eq!(written_blend_support(&ir), Some(NodeKind::BlendSurface));

    // The written model holds the blend without a cache and without a face.
    let again = writable.ir.into_owned();
    assert_eq!(written_blend_support(&again), Some(NodeKind::BlendSurface));
}

/// A chart that follows the cache names the cache and adds no surface.
#[test]
fn a_chart_on_the_cache_of_a_blend_names_the_cache() {
    let (ir, ..) = contact_on_cached_blend(BlendCrossSection::Circular, 2.0, 18.0);
    assert_eq!(written_blend_support(&ir), Some(NodeKind::Cylinder));
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(
        writable.ir.geometry.surfaces.len(),
        ir.geometry.surfaces.len()
    );
}

/// The copy of an offset on a cached blend rests on the copy of the blend.
#[test]
fn a_chart_on_an_offset_of_a_cached_blend_names_an_offset_of_the_blend() {
    let (mut ir, curve, blend) = contact_on_cached_blend(BlendCrossSection::Circular, 2.0, 18.001);
    let geometry = &mut ir.geometry;
    let construction = ProceduralSurfaceId::mint("test:model:offset#0").expect("identity grammar");
    let offset = SurfaceId::mint("test:model:offset-surf#0").expect("identity grammar");
    let distance = cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("a finite distance");
    geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(blend, distance)),
        None,
    ));
    geometry.surfaces.push(Surface {
        id: offset.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
    // The plane `z = 1` crosses the ball in a circle of radius `18 + sqrt(3)`.
    let level = SurfaceId::mint("test:model:surface#level").expect("identity grammar");
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    geometry.surfaces.push(Surface {
        id: level.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane.expect("a plane"))),
        source_object: None,
    });
    let grown = 1.0 + 3.0_f64.sqrt() / 18.0;
    let carrier = geometry.curves.iter_mut().find(|held| held.id == curve);
    let CurveGeometry::Procedural {
        cache: Some(SolvedCurveGeometry::Nurbs(chart)),
        ..
    } = &mut carrier.expect("the curve").geometry
    else {
        panic!("a chart")
    };
    let mut knots = chart.knots().to_vec();
    for knot in &mut knots {
        *knot *= grown;
    }
    let points = chart.control_points().into_iter();
    let points = points.map(|point| Point3::new(point.x * grown, point.y * grown, 1.0));
    *chart = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        knots,
        points.collect(),
        None,
        false,
    )
    .expect("a valid chart cache");
    let context = geometry.procedural_curves[0]
        .intersection_context_mut()
        .expect("an intersection");
    context.set_surface(0, Some(level));
    context.set_surface(1, Some(offset));
    assert_eq!(written_blend_support(&ir), Some(NodeKind::OffsetSurface));
}

/// A `BLEND_SURF` states neither a conic section nor a radius against the side
/// of its first support, so the chart is written as its cache.
#[test]
fn a_chart_on_a_cached_blend_that_no_record_states_is_written_as_its_cache() {
    for (cross_section, radius) in [
        (BlendCrossSection::Conic, 2.0),
        (BlendCrossSection::Circular, -2.0),
    ] {
        let (ir, ..) = contact_on_cached_blend(cross_section, radius, 18.001);
        assert_eq!(written_blend_support(&ir), None);
    }
}

/// The charts of a model share one work limit, and each takes its work once.
/// The charts that the writer keeps are then all found in the written model.
#[test]
fn many_charts_keep_within_the_work_of_the_model_and_are_found_again() {
    let angles = [-0.5_f64, -0.4, 0.1, 0.3, 0.9, 1.0];
    let mut native = vec![0.25];
    for pair in angles.windows(2) {
        let step = 0.04 * ((pair[1] - pair[0]) / 2.0).tan() * 0.05_f64.cos();
        native.push(native[native.len() - 1] + step);
    }
    let (mut ir, carrier) = round_intersection(&angles, &native);
    let CurveGeometry::Procedural { cache, .. } = carrier else {
        panic!("a procedural carrier")
    };
    let mut carriers = Vec::new();
    for copy in 0..5 {
        let mut procedural = ir.geometry.procedural_curves[0].clone();
        procedural.id = ProceduralCurveId::mint(format!("test:model:procedural_curve#copy{copy}"))
            .expect("identity grammar");
        carriers.push(CurveGeometry::Procedural {
            construction: procedural.id.clone(),
            cache: cache.clone(),
        });
        ir.geometry.procedural_curves.push(procedural);
    }
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let index_within = |work: usize| {
        let mut index = super::ChartIndex::new(&ir);
        index.chart_work = WorkBudget::new(work);
        index
    };
    let written = |index: &super::ChartIndex<'_>, geometry: &CurveGeometry| {
        chart(index, geometry, &context)
            .expect("the evaluation stays within limits")
            .is_some()
    };

    let index = super::ChartIndex::new(&ir);
    assert!(written(&index, &carriers[0]));
    let one = index.chart_work.consumed();
    assert!(one > 0);

    let limit = 2 * one + one / 2;
    let index = index_within(limit);
    let found = carriers.iter().map(|carrier| written(&index, carrier));
    let found = found.collect::<Vec<_>>();
    assert_eq!(found, [true, true, false, false, false]);
    assert_eq!(index.chart_work.consumed(), limit);
    assert!(written(&index, &carriers[0]));

    let index = index_within(limit);
    for (carrier, _) in carriers.iter().zip(&found).filter(|(_, found)| **found) {
        assert!(written(&index, carrier));
    }
}

/// The emission takes the steps that the admission found, without more work.
#[test]
fn a_chart_that_the_write_found_is_not_searched_again() {
    let angles = [-0.5_f64, -0.4, 0.1, 0.3, 0.9, 1.0];
    let mut native = vec![0.25];
    for pair in angles.windows(2) {
        let step = 0.04 * ((pair[1] - pair[0]) / 2.0).tan() * 0.05_f64.cos();
        native.push(native[native.len() - 1] + step);
    }
    let (ir, carrier) = round_intersection(&angles, &native);
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let found = super::FoundSteps::default();
    let work_within = |limit: usize| {
        let mut index = super::ChartIndex::new(&ir).sharing(&found);
        index.chart_work = WorkBudget::new(limit);
        let written = chart(&index, &carrier, &context)
            .expect("the evaluation stays within limits")
            .is_some();
        (written, index.chart_work.consumed())
    };
    let (written, work) = work_within(usize::MAX);
    assert!(written && work > 0);
    assert_eq!(found.0.borrow().len(), 1);
    assert_eq!(work_within(usize::MAX), (true, 0));
    // A write with no work left still has them.
    assert_eq!(work_within(0), (true, 0));
    // Steps that no search gives.
    for steps in found.0.borrow_mut().values_mut() {
        steps[1] *= 2.0;
    }
    assert_eq!(work_within(usize::MAX), (false, 0));
}

/// A search ends where the parameters need another scale: one scale states an
/// open chart, and two state a closed one with a moved start.
#[test]
fn a_chart_with_other_parameters_ends_its_search_early() {
    let angles = [-0.5_f64, -0.4, 0.1, 0.3, 0.9, 1.0];
    let work_with = |changed: usize| {
        let mut native = vec![0.25];
        for (chord, pair) in angles.windows(2).enumerate() {
            let step = 0.04 * ((pair[1] - pair[0]) / 2.0).tan() * 0.05_f64.cos();
            let step = if chord == changed { step * 1.5 } else { step };
            native.push(native[native.len() - 1] + step);
        }
        let (ir, carrier) = round_intersection(&angles, &native);
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let index = super::ChartIndex::new(&ir);
        let written = chart(&index, &carrier, &context)
            .expect("the evaluation stays within limits")
            .is_some();
        (written, index.chart_work.consumed())
    };
    let (written, whole) = work_with(angles.len());
    assert!(written);
    let (written, early) = work_with(1);
    assert!(!written && early < whole);
    let (written, late) = work_with(angles.len() - 2);
    assert!(!written && late == whole);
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
    assert!(!is_charted(&ir, &carrier.geometry));
    assert_eq!(
        writable_model(&ir)
            .expect("the model is writable")
            .reduced
            .len(),
        1
    );
    assert!(read_intersections(&stream_of(&ir)).is_empty());
}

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
fn an_interval_the_cache_reaches_keeps_a_blend_supported_intersection() {
    let ir = blend_supported_edge(Some(1), BlendCrossSection::Circular, 1.0);
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.reduced.is_empty());
    assert!(writable.dropped_edge_intervals.is_empty());
    assert_eq!(read_intersections(&stream_of(&ir)).len(), 1);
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

/// A chart that runs through a vertex is written as its stored points, and the
/// vertex stays with the edge that ends there.
#[test]
fn a_chart_is_written_without_the_vertices_of_its_edges() {
    let angles = [-0.5_f64, -0.4, 0.1, 0.3, 0.9, 1.0];
    let mut native = vec![0.25];
    for pair in angles.windows(2) {
        let step = 0.04 * ((pair[1] - pair[0]) / 2.0).tan() * 0.05_f64.cos();
        native.push(native[native.len() - 1] + step);
    }
    // The foot of the point at angle 0.45 on the chord from 0.3 to 0.9.
    let share = 0.5 + (-0.15_f64).sin() / (2.0 * 0.3_f64.sin());
    let trimmed = share.mul_add(native[4] - native[3], native[3]);
    let (mut through, mut parameters) = (angles.to_vec(), native.clone());
    through.insert(4, 0.45);
    parameters.insert(4, trimmed);
    for (end, charted) in [(trimmed, true), (native[4], false)] {
        let (mut ir, carrier) = round_intersection(&through, &parameters);
        let edge = &mut ir.geometry.edges[0];
        let curve = edge.carrier.curve().cloned();
        edge.carrier = EdgeCarrier::new(curve.clone(), Some([native[0], end])).expect("a range");
        let mut curves = ir.geometry.curves.iter_mut();
        let stored = curves.find(|stored| Some(&stored.id) == curve.as_ref());
        stored.expect("the curve of the edge").geometry = carrier.clone();
        ir.geometry.procedural_curves[0]
            .require_cache_fit_tolerance(
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(1.0).expect("admissible"),
            )
            .expect("an intersection holds a legacy cache");
        assert_eq!(is_charted(&ir, &carrier), charted);
    }
}
