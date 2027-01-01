// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, BlendSurfacePayload, LinearSweepSurfaceConstruction,
    OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    analytic::{CircleCurve, CylinderSurface, LineCurve, PlaneSurface},
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::{
    chart_tangents, chart_work_limit, shared_chart_parameters, solve_shared_chart_batch,
    PointChart, SpinePoints,
};
use crate::xt::carrier::geometry_work::{GeometryWorkBudget, MAX_POINT_CHART_GEOMETRY_WORK};
use crate::xt::emitted::replay_solves::ReplaySolves;

/// Radii in mm of the round support about the z axis and of the ball outside
/// it, and the slope of the plane on which the ball rolls.
const ROUND: f64 = 20.0;
const BALL: f64 = 5.0;
const SLOPE: f64 = 0.4;

const ANGLES: [f64; 7] = [-0.5, -0.4, 0.1, 0.3, 0.9, 1.0, 1.7];

struct Model {
    ir: CadIr,
}

impl Model {
    fn new() -> Self {
        Self { ir: CadIr::empty() }
    }

    fn surface(&mut self, name: &str, geometry: SurfaceGeometry) -> SurfaceId {
        let id = SurfaceId::mint(format!("test:model:surface#{name}")).expect("identity grammar");
        self.ir
            .geometry
            .surfaces
            .push(Surface::new(id.clone(), geometry));
        id
    }

    fn plane(&mut self, name: &str, origin: Point3, normal: Vector3, along: Vector3) -> SurfaceId {
        let plane = PlaneSurface::try_new(origin, normal, along).expect("a plane");
        self.surface(
            name,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        )
    }

    fn blend(
        &mut self,
        name: &str,
        supports: [&SurfaceId; 2],
        spine: Vec<Point3>,
        radius: f64,
    ) -> SurfaceId {
        let curve = CurveId::mint(format!("test:model:curve#{name}")).expect("identity grammar");
        let mut knots = (0_u8..)
            .take(spine.len())
            .map(f64::from)
            .collect::<Vec<_>>();
        knots.insert(0, knots[0]);
        knots.push(knots[knots.len() - 1]);
        let chart = NurbsCurve::from_lanes(1, knots, spine, None, false).expect("a polyline");
        self.ir.geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart)),
        ));
        let construction = ProceduralSurfaceId::mint(format!("test:model:blend#{name}"))
            .expect("identity grammar");
        let payload = BlendSurfacePayload::try_new(
            supports.map(|surface| {
                Some(BlendSupport {
                    surface: surface.clone(),
                    reversed: false,
                })
            }),
            Some(curve),
            BlendRadiusLaw::Constant {
                signed_radius: cadmpeg_ir::scalar::Length::new(-radius).expect("a finite radius"),
            },
            BlendCrossSection::Circular,
            CacheContract::from_form(None),
        )
        .expect("a constant-radius blend");
        self.ir
            .geometry
            .procedural_surfaces
            .push(ProceduralSurface::new(
                construction.clone(),
                ProceduralSurfaceDefinition::Blend(payload),
                None,
            ));
        self.surface(
            name,
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
        )
    }

    /// The round support as a cylinder.
    fn cylinder(&mut self) -> SurfaceId {
        let cylinder = CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            ROUND,
        )
        .expect("a cylinder");
        self.surface(
            "cylinder",
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
        )
    }

    /// The curve `geometry` as a directrix.
    fn directrix(&mut self, geometry: SolvedCurveGeometry) -> CurveId {
        let id = CurveId::mint("test:model:curve#directrix").expect("identity grammar");
        self.ir
            .geometry
            .curves
            .push(Curve::new(id.clone(), CurveGeometry::Solved(geometry)));
        id
    }

    fn constructed(&mut self, name: &str, definition: ProceduralSurfaceDefinition) -> SurfaceId {
        let construction = ProceduralSurfaceId::mint(format!("test:model:construction#{name}"))
            .expect("identity grammar");
        self.ir
            .geometry
            .procedural_surfaces
            .push(ProceduralSurface::new(
                construction.clone(),
                definition,
                None,
            ));
        self.surface(
            name,
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
        )
    }

    /// The round support as the line at `radius` that turns about the z axis.
    fn spun(&mut self, radius: f64) -> SurfaceId {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let line = LineCurve::try_new(Point3::new(radius, 0.0, 0.0), up).expect("a line");
        let directrix = self.directrix(SolvedCurveGeometry::Line(line));
        let origin = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("a finite point");
        let axis = UnitVector3::new(up).expect("a unit axis");
        let payload = AxisRevolutionSurfaceConstruction::from_parts(directrix, origin, axis);
        self.constructed("spun", ProceduralSurfaceDefinition::AxisRevolution(payload))
    }

    /// The round support as the circle of `radius` that moves along the z axis.
    fn swept(&mut self, radius: f64) -> SurfaceId {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let center = Point3::new(0.0, 0.0, 0.0);
        let circle = CircleCurve::try_new(center, up, Vector3::new(1.0, 0.0, 0.0), radius)
            .expect("a circle");
        let directrix = self.directrix(SolvedCurveGeometry::Circle(circle));
        let payload = LinearSweepSurfaceConstruction::try_new(directrix, up).expect("a sweep");
        self.constructed("swept", ProceduralSurfaceDefinition::LinearSweep(payload))
    }

    /// The round support as the blend of two walls, whose ball runs along the
    /// z axis.
    fn round_blend(&mut self) -> SurfaceId {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let first = self.plane(
            "first-wall",
            Point3::new(-ROUND, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            up,
        );
        let second = self.plane(
            "second-wall",
            Point3::new(0.0, -ROUND, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            up,
        );
        let axis = vec![Point3::new(0.0, 0.0, -100.0), Point3::new(0.0, 0.0, 100.0)];
        self.blend("round", [&first, &second], axis, ROUND)
    }

    /// The sloped plane, and the blend of the ball between it and `round`.
    fn sloped_blend(&mut self, round: &SurfaceId) -> [SurfaceId; 2] {
        let plane = self.plane(
            "slope",
            Point3::new(0.0, 0.0, 0.0),
            slope_normal(),
            Vector3::new(0.0, 1.0, 0.0),
        );
        let spine = ANGLES.map(center).to_vec();
        let blend = self.blend("ball", [round, &plane], spine, BALL);
        [plane, blend]
    }

    fn parameters(&self, supports: [&SurfaceId; 2], points: Vec<Point3>) -> Option<Vec<f64>> {
        self.evaluated(|index, budget| {
            let chart = chart(points);
            chart_tangents(index, supports, &chart, budget, |_| true)
                .expect("the evaluation stays within limits")
                .and_then(|tangents| chart.parameters(&tangents))
        })
    }

    fn tangents(&self, supports: [&SurfaceId; 2], points: Vec<Point3>) -> Option<Vec<Vector3>> {
        self.evaluated(|index, budget| {
            chart_tangents(index, supports, &chart(points), budget, |_| true)
                .expect("the evaluation stays within limits")
        })
    }

    fn evaluated<T>(&self, read: impl FnOnce(&ModelIndex<'_>, &GeometryWorkBudget<'_>) -> T) -> T {
        self.evaluated_within(MAX_POINT_CHART_GEOMETRY_WORK, read)
    }

    fn evaluated_within<T>(
        &self,
        work: usize,
        read: impl FnOnce(&ModelIndex<'_>, &GeometryWorkBudget<'_>) -> T,
    ) -> T {
        let arena = DecodeArena::new();
        let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let budget = GeometryWorkBudget::from_context(&context, work);
        read(&ModelIndex::new_model_only(&self.ir), &budget)
    }
}

fn chart(points: Vec<Point3>) -> PointChart {
    let points = points
        .into_iter()
        .map(|point| FinitePoint3::new(point).expect("a finite point"))
        .collect();
    PointChart::new(points, 0.25, 1.5)
}

fn slope_normal() -> Vector3 {
    Vector3::new(SLOPE.sin(), 0.0, SLOPE.cos())
}

/// The ball centre at the radius from the round support and from the plane.
fn center(angle: f64) -> Point3 {
    let reach = ROUND + BALL;
    let height = (BALL - reach * angle.cos() * SLOPE.sin()) / SLOPE.cos();
    Point3::new(reach * angle.cos(), reach * angle.sin(), height)
}

/// The contact with the round support, and the direction in which it moves:
/// the derivative by the angle.
fn round_contact(angle: f64) -> (Point3, Vector3) {
    let point = Point3::new(ROUND * angle.cos(), ROUND * angle.sin(), center(angle).z);
    let rise = (ROUND + BALL) * angle.sin() * SLOPE.tan();
    (
        point,
        Vector3::new(-ROUND * angle.sin(), ROUND * angle.cos(), rise),
    )
}

/// The contact with the plane, which moves parallel to the centre.
fn plane_contact(angle: f64) -> (Point3, Vector3) {
    let reach = ROUND + BALL;
    let rise = reach * angle.sin() * SLOPE.tan();
    (
        center(angle).translated(slope_normal(), -BALL),
        Vector3::new(-reach * angle.sin(), reach * angle.cos(), rise),
    )
}

/// The parameters whose rate along the curve, `scale · cos(tangent, chord)`,
/// is the same on both sides of each inner point.
fn smooth_parameters(curve: &[(Point3, Vector3)]) -> Vec<f64> {
    let mut parameters = vec![0.25];
    let mut rate = None;
    for pair in curve.windows(2) {
        let chord = pair[1].0.vector_from(pair[0].0);
        let share = |tangent: Vector3| chord.dot(tangent) / chord.norm() / tangent.norm();
        let scale = rate.map_or(1.5, |rate| rate / share(pair[0].1));
        rate = Some(scale * share(pair[1].1));
        parameters.push(parameters[parameters.len() - 1] + chord.norm() / 1000.0 * scale);
    }
    parameters
}

fn assert_native(model: &Model, supports: [&SurfaceId; 2], curve: &[(Point3, Vector3)]) {
    let points = curve.iter().map(|(point, _)| *point).collect::<Vec<_>>();
    let tangents = model
        .tangents(supports, points.clone())
        .expect("a tangent at each inner point");
    for (tangent, (_, expected)) in tangents.iter().zip(&curve[1..]) {
        let sine = tangent.cross(*expected).norm() / expected.norm();
        assert!(sine <= 1.0e-7, "{tangent:?} {expected:?}");
    }
    let parameters = model.parameters(supports, points).expect("parameters");
    let expected = smooth_parameters(curve);
    for (parameter, expected) in parameters.iter().zip(&expected) {
        assert!((parameter - expected).abs() <= 1.0e-9, "{parameters:?}");
    }
    let chord = 0.25
        + 1.5
            * curve
                .windows(2)
                .map(|pair| pair[0].0.distance(pair[1].0) / 1000.0)
                .sum::<f64>();
    assert!((parameters[parameters.len() - 1] - chord).abs() > 1.0e-5);
}

/// A limit past an end of the chart goes on at the scale of the chord there. A
/// limit before the end leaves the parameter as it is.
#[test]
fn a_limit_past_an_end_goes_on_at_the_scale_of_that_end() {
    let points = [(0.0, 0.0), (3.0, 4.0), (9.0, 4.0)].map(|(x, y)| Point3::new(x, y, 0.0));
    // The scale after the inner point is 1.5 times the ratio of the cosines
    // 0.8 and 0.96 of the tangent with the two chords.
    let tangents = [Vector3::new(0.96, 0.28, 0.0)];
    let stated = |chart: PointChart| chart.parameters(&tangents).expect("parameters");
    let plain = stated(chart(points.to_vec()));
    let scale = (plain[2] - plain[1]) / 0.006;
    assert!((scale - 1.5 * 0.8 / 0.96).abs() <= 1.0e-12);
    let past = chart(points.to_vec())
        .ended_at(0, Point3::new(-0.3, -0.4, 0.0))
        .ended_at(1, Point3::new(9.2, 4.0, 0.0));
    let moved = stated(past);
    assert!((moved[0] - (plain[0] - 0.0005 * 1.5)).abs() <= 1.0e-15);
    assert!((moved[1] - plain[1]).abs() <= 1.0e-15);
    assert!((moved[2] - (plain[2] + 0.0002 * scale)).abs() <= 1.0e-15);
    let before = chart(points.to_vec()).ended_at(1, Point3::new(8.8, 4.0, 0.0));
    assert_eq!(stated(before), plain);
}

#[test]
fn crossing_supports_state_the_tangent_by_their_normals() {
    let mut model = Model::new();
    let round = model.cylinder();
    let plane = model.plane(
        "slope",
        Point3::new(0.0, 0.0, 0.0),
        slope_normal(),
        Vector3::new(0.0, 1.0, 0.0),
    );
    let curve = ANGLES.map(|angle| {
        let slope = SLOPE.tan();
        (
            Point3::new(
                ROUND * angle.cos(),
                ROUND * angle.sin(),
                -ROUND * angle.cos() * slope,
            ),
            Vector3::new(
                -ROUND * angle.sin(),
                ROUND * angle.cos(),
                ROUND * angle.sin() * slope,
            ),
        )
    });
    assert_native(&model, [&round, &plane], &curve);
    assert_native(&model, [&plane, &round], &curve);
}

#[test]
fn a_blend_on_its_plane_support_states_the_tangent_by_its_ball() {
    let mut model = Model::new();
    let round = model.cylinder();
    let [plane, blend] = model.sloped_blend(&round);
    assert_native(&model, [&blend, &plane], &ANGLES.map(plane_contact));
}

#[test]
fn a_blend_on_a_curved_support_states_the_tangent_by_the_bend_of_the_support() {
    let mut model = Model::new();
    let round = model.cylinder();
    let [_, blend] = model.sloped_blend(&round);
    assert_native(&model, [&round, &blend], &ANGLES.map(round_contact));
}

#[test]
fn a_blend_on_another_blend_states_the_tangent_by_the_bend_of_that_blend() {
    let mut model = Model::new();
    let round = model.round_blend();
    let [_, blend] = model.sloped_blend(&round);
    assert_native(&model, [&round, &blend], &ANGLES.map(round_contact));
}

#[test]
fn a_blend_on_a_bent_blend_states_the_tangent_by_the_bend_of_its_spine() {
    // The inner ball runs round the cylinder on a floor, along a circle. The
    // outer ball rolls on the inner canal and on a wall.
    const INNER: f64 = 30.0;
    const WALL: f64 = 40.0;
    let ring = ROUND + INNER;
    let reach = |angle: f64| ring + (INNER + BALL) * angle.cos();
    let outer = |angle: f64| {
        let reach = reach(angle);
        let along = (reach * reach - WALL * WALL).sqrt();
        Point3::new(WALL, along, (INNER + BALL) * angle.sin())
    };
    let contact = |angle: f64| {
        let reach = reach(angle);
        let center = outer(angle);
        let inner = Point3::new(center.x * ring / reach, center.y * ring / reach, 0.0);
        inner.translated(center.vector_from(inner), INNER / (INNER + BALL))
    };
    let mut model = Model::new();
    let round = model.cylinder();
    let floor = model.plane(
        "floor",
        Point3::new(0.0, 0.0, -INNER),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let wall = model.plane(
        "wall",
        Point3::new(WALL - BALL, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    let circle = (0..=32_u8).map(|step| {
        let angle = std::f64::consts::TAU * f64::from(step) / 32.0;
        Point3::new(ring * angle.cos(), ring * angle.sin(), 0.0)
    });
    let canal = model.blend("canal", [&floor, &round], circle.collect(), INNER);
    let ball = model.blend("ball", [&canal, &wall], ANGLES.map(outer).to_vec(), BALL);
    let step = 1.0e-5;
    let curve = ANGLES.map(|angle| {
        let along = contact(angle + step).vector_from(contact(angle - step));
        (contact(angle), along.scale(0.5 / step))
    });
    assert_native(&model, [&canal, &ball], &curve);
}

/// The ball runs round the cylinder on a floor, but the one chord of its spine
/// passes through the cylinder.
#[test]
fn a_chart_on_a_blend_with_a_coarse_spine_has_native_parameters() {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let along = Vector3::new(1.0, 0.0, 0.0);
    let mut model = Model::new();
    let round = model.cylinder();
    let floor = model.plane("floor", Point3::new(0.0, 0.0, -BALL), up, along);
    let cut = model.plane("cut", Point3::new(0.0, 0.0, -0.8 * BALL), up, along);
    let ring = |reach: f64, angle: f64| Point3::new(reach * angle.cos(), reach * angle.sin(), 0.0);
    let spine = [-0.9, 0.9].map(|angle| ring(ROUND + BALL, angle));
    let blend = model.blend("ball", [&round, &floor], spine.to_vec(), BALL);
    let curve = [-0.6_f64, -0.1, 0.1, 0.7].map(|angle| {
        let point = ring(ROUND + BALL - 0.6 * BALL, angle).translated(up, -0.8 * BALL);
        (point, Vector3::new(-angle.sin(), angle.cos(), 0.0))
    });
    assert_native(&model, [&cut, &blend], &curve);
}

#[test]
fn a_chart_off_its_supports_has_no_native_parameters() {
    let mut model = Model::new();
    let round = model.cylinder();
    let [plane, blend] = model.sloped_blend(&round);
    let mut points = ANGLES.map(|angle| plane_contact(angle).0).to_vec();
    points[3] = points[3].translated(slope_normal(), 0.01);
    assert_eq!(model.parameters([&blend, &plane], points), None);
}

#[test]
fn touching_supports_without_a_ball_have_no_native_parameters() {
    let mut model = Model::new();
    let round = model.cylinder();
    let wall = model.plane(
        "wall",
        Point3::new(ROUND, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    let points = [0.0, 1.0, 3.0].map(|height| Point3::new(ROUND, 0.0, height));
    assert_eq!(model.parameters([&round, &wall], points.to_vec()), None);
}

#[test]
fn another_decode_reuses_the_parameters_of_an_equal_chart_without_work() {
    let solves = ReplaySolves::default();
    let decode = |ball: f64| {
        let mut model = Model::new();
        let round = model.cylinder();
        let plane = model.plane(
            "slope",
            Point3::new(0.0, 0.0, 0.0),
            slope_normal(),
            Vector3::new(0.0, 1.0, 0.0),
        );
        let blend = model.blend("ball", [&round, &plane], ANGLES.map(center).to_vec(), ball);
        let points = ANGLES.map(|angle| plane_contact(angle).0).to_vec();
        model.evaluated(|index, budget| {
            let supports = [&blend, &plane];
            let found =
                shared_chart_parameters(Some(&solves), index, supports, &chart(points), budget)
                    .expect("the evaluation stays within limits");
            (found, budget.consumed())
        })
    };
    let (first, first_work) = decode(BALL);
    let (again, again_work) = decode(BALL);
    let first = first.expect("parameters");
    assert!(std::sync::Arc::ptr_eq(&first, &again.expect("parameters")));
    assert!(first_work > 0);
    assert_eq!(again_work, 0);
    let (other, _) = decode(1.5 * BALL);
    assert!(other.is_none_or(|other| other != first));
}

#[test]
fn another_decode_reuses_the_parameters_on_a_spun_or_swept_support() {
    let supports: [fn(&mut Model, f64) -> SurfaceId; 2] = [Model::spun, Model::swept];
    for support in supports {
        let solves = ReplaySolves::default();
        let decode = |radius: f64, solves: Option<&ReplaySolves>| {
            let mut model = Model::new();
            let round = support(&mut model, radius);
            let [plane, _] = model.sloped_blend(&round);
            // Where the plane cuts the round support.
            let normal = slope_normal();
            let points = ANGLES.map(|angle| {
                let (x, y) = (ROUND * angle.cos(), ROUND * angle.sin());
                Point3::new(x, y, -(normal.x * x + normal.y * y) / normal.z)
            });
            model.evaluated(|index, budget| {
                let supports = [&round, &plane];
                let chart = chart(points.to_vec());
                let found = shared_chart_parameters(solves, index, supports, &chart, budget)
                    .expect("the evaluation stays within limits");
                (found, budget.consumed())
            })
        };
        let (first, first_work) = decode(ROUND, Some(&solves));
        let (again, again_work) = decode(ROUND, Some(&solves));
        let first = first.expect("parameters");
        assert!(std::sync::Arc::ptr_eq(&first, &again.expect("parameters")));
        assert_eq!(again_work, 0);
        assert_eq!(decode(ROUND, None), (Some(first), first_work));
        // The points lie off a wider support.
        assert_eq!(decode(1.5 * ROUND, Some(&solves)).0, None);
    }
}

/// The charts of a model share one work limit. The charts after it is reached
/// have no parameters, and another decode does not take that for an answer. A
/// decode with no work left still has the parameters that another one found.
#[test]
fn many_charts_together_stay_within_the_work_of_the_model() {
    let mut model = Model::new();
    let round = model.cylinder();
    let [plane, blend] = model.sloped_blend(&round);
    let supports = [&blend, &plane];
    // Charts that differ by their first parameter alone.
    let points = ANGLES.map(|angle| FinitePoint3::new(plane_contact(angle).0));
    let points = points.map(|point| point.expect("a finite point"));
    let chart = |number: u32| PointChart::new(points.to_vec(), f64::from(number), 1.5);
    let read = |solves: &ReplaySolves, work: usize, charts: u32| {
        model.evaluated_within(work, |index, budget| {
            let found = (0..charts)
                .map(|number| {
                    shared_chart_parameters(Some(solves), index, supports, &chart(number), budget)
                        .expect("the evaluation stays within limits")
                        .is_some()
                })
                .collect::<Vec<_>>();
            (found, budget.consumed(), budget.exhausted())
        })
    };
    let (_, one, _) = read(&ReplaySolves::default(), MAX_POINT_CHART_GEOMETRY_WORK, 1);
    let limit = 2 * one + one / 2;
    let solves = ReplaySolves::default();
    assert_eq!(
        read(&solves, limit, 5),
        (vec![true, true, false, false, false], limit, true)
    );
    assert_eq!(read(&solves, 0, 3).0, [true, true, false]);

    let solves = ReplaySolves::default();
    assert_eq!(read(&solves, one - 1, 1).0, [false]);
    assert_eq!(read(&solves, one, 1).0, [true]);
}

/// A quarter circle in three unequal steps, with its tangents.
fn quarter() -> ([Point3; 4], [Vector3; 2]) {
    let angles = [0.0_f64, 0.3, 0.9, std::f64::consts::FRAC_PI_2];
    (
        angles.map(|angle| Point3::new(1000.0 * angle.cos(), 1000.0 * angle.sin(), 0.0)),
        [0.3_f64, 0.9].map(|angle| Vector3::new(-angle.sin(), angle.cos(), 0.0)),
    )
}

#[test]
fn a_point_before_the_stored_chart_takes_its_scale_backwards() {
    let (points, tangents) = quarter();
    let whole = chart(points.to_vec()).parameters(&tangents).unwrap();
    let extended = chart(points[1..].to_vec())
        .extended_to(0, points[0])
        .unwrap()
        .parameters(&tangents)
        .unwrap();
    // The stored chart starts with the base scale at its own first chord.
    let ratio = (extended[3] - extended[1]) / (whole[3] - whole[1]);
    assert_eq!(extended[1], 0.25);
    let start = whole[1];
    for (extended, whole) in extended.iter().zip(&whole) {
        assert!((extended - 0.25 - ratio * (whole - start)).abs() <= 1.0e-12);
    }
}

#[test]
fn a_chart_read_from_another_point_keeps_its_steps() {
    let (points, tangents) = quarter();
    let whole = chart(points.to_vec()).parameters(&tangents).unwrap();
    let read = chart(points.to_vec())
        .read_from(2)
        .parameters(&tangents)
        .unwrap();
    let period = whole[3] - whole[0];
    assert_eq!(
        read,
        [whole[2], whole[3], whole[1] + period, whole[2] + period]
    );
}

#[test]
fn a_tangent_that_leaves_its_chords_gives_no_parameters() {
    let (points, mut tangents) = quarter();
    tangents[1] = Vector3::new(1.0, 0.8, 0.0);
    assert_eq!(chart(points.to_vec()).parameters(&tangents), None);
}

/// A search reads the blocks near its target alone, takes work for them, and
/// finds what a search of every chord finds.
#[test]
fn a_spine_search_takes_work_for_what_it_reads() {
    let spine = (0..4000_u32).map(|at| {
        let angle = f64::from(at) * 0.004;
        Point3::new(30.0 * angle.cos(), 30.0 * angle.sin(), 5.0 * angle)
    });
    let points = spine.collect::<Vec<_>>();
    let spine = SpinePoints::new(points.clone());
    Model::new().evaluated(|_, budget| {
        for at in 0..40_u32 {
            let angle = f64::from(at) * 0.41;
            let target = Point3::new(26.0 * angle.cos(), 26.0 * angle.sin(), 5.3 * angle);
            let before = budget.consumed();
            let found = spine.nearest(target, budget);
            let found = found.expect("no evaluation").expect("a point");
            let work = budget.consumed() - before;
            assert!((63..1000).contains(&work), "{work}");
            // Every point of the spine is as far as the found one, or farther.
            let least = points.iter().map(|point| point.distance(target));
            let least = least.fold(f64::INFINITY, f64::min);
            let miss = found.distance(target);
            assert!(miss <= least && miss >= least - 1.0e-2, "{miss} {least}");
        }
    });
    Model::new().evaluated_within(70, |_, budget| {
        let found = spine.nearest(points[0], budget).expect("no evaluation");
        assert_eq!(found, None);
        assert!(budget.exhausted());
    });
}

/// The driver reads which rail order a blend took, so a decode that reuses a
/// solve notes the same orders as the one that searched.
#[test]
fn a_reused_result_notes_the_rail_orders_that_its_search_read() {
    let mut model = Model::new();
    let round = model.cylinder();
    let [_, blend] = model.sloped_blend(&round);
    let construction =
        ProceduralSurfaceId::mint("test:model:offset#outer").expect("identity grammar");
    let distance = cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("a finite distance");
    model
        .ir
        .geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                blend, distance,
            )),
            None,
        ));
    let outer = model.surface(
        "outer",
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
    );
    let cut = model.plane(
        "cut",
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    // The section of the offset ball around its centre at angle 0.
    let ball = center(0.0);
    let points = (0..5_u8).map(|at| {
        let angle = 3.6 + 0.15 * f64::from(at);
        let reach = BALL + 1.0;
        Point3::new(
            ball.x + reach * angle.cos(),
            0.0,
            ball.z + reach * angle.sin(),
        )
    });
    let points = points.collect::<Vec<_>>();
    let solves = ReplaySolves::default();
    let decode = || {
        model.evaluated(|index, budget| {
            let parameters = shared_chart_parameters(
                Some(&solves),
                index,
                [&outer, &cut],
                &chart(points.clone()),
                budget,
            )
            .expect("the evaluation stays within limits");
            let assumed = budget.take_blend_section_orders_assumed();
            (parameters, assumed, budget.take_blend_section_orders_read())
        })
    };
    let first = decode();
    assert!(!(first.1.is_empty() && first.2.is_empty()));
    assert_eq!(decode(), first);
}

/// The ball of one block can reach farther around the target than the ball of
/// the block that holds the nearest point.
#[test]
fn a_spine_search_reads_past_the_block_with_the_nearest_ball() {
    let along = (0..=64_u8).map(|at| Point3::new(f64::from(at) * 2.0, 0.0, 0.0));
    let aside = (1..=64_u8).map(|at| Point3::new(64.0, 30.0 + 0.01 * f64::from(at), 0.0));
    let spine = SpinePoints::new(along.chain(aside).collect());
    let target = Point3::new(30.0, 10.0, 0.0);
    let found = Model::new().evaluated(|_, budget| spine.nearest(target, budget));
    let found = found.expect("no evaluation").expect("a point");
    assert!(found.distance(Point3::new(30.0, 0.0, 0.0)) <= 1.0e-12);
}

#[test]
fn a_linear_sweep_goes_on_straight_past_its_directrix() {
    let mut model = Model::new();
    let poles = [(0.0, 0.0), (1.0, 0.0), (2.0, 0.5), (3.0, 1.5)]
        .map(|(y, z)| Point3::new(0.0, y, z))
        .to_vec();
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let curve = NurbsCurve::from_lanes(3, knots, poles, None, false).expect("a curve");
    let directrix = model.directrix(SolvedCurveGeometry::Nurbs(curve));
    let sweep = LinearSweepSurfaceConstruction::try_new(directrix, Vector3::new(1.0, 0.0, 0.0))
        .expect("a sweep");
    let swept = model.constructed("swept", ProceduralSurfaceDefinition::LinearSweep(sweep));

    model.evaluated(|index, budget| {
        for past in [
            Point3::new(4.0, 3.0 + 0.7, 1.5 + 0.7),
            Point3::new(4.0, -0.7, 0.0),
        ] {
            let foot = super::SupportTangents::new(index, budget)
                .foot(&swept, past, 0.0, 0)
                .expect("within the limits")
                .expect("a foot");
            assert!(foot.point.distance(past) < 1.0e-9, "{:?}", foot.point);
        }
    });
}

#[test]
fn parallel_chart_batch_matches_serial_under_tight_budget_and_duplicate_keys() {
    let mut model = Model::new();
    let round = model.cylinder();
    let [plane, blend] = model.sloped_blend(&round);
    let supports = [&blend, &plane];
    let points = ANGLES
        .map(|angle| FinitePoint3::new(plane_contact(angle).0).expect("a finite point"))
        .to_vec();
    let make_chart = |number: u32| PointChart::new(points.clone(), f64::from(number), 1.5);
    let single_work = model.evaluated_within(MAX_POINT_CHART_GEOMETRY_WORK, |index, budget| {
        let _ = shared_chart_parameters(None, index, supports, &make_chart(0), budget)
            .expect("the evaluation stays within limits");
        budget.consumed()
    });
    let work_limit = chart_work_limit(&make_chart(0)).expect("chart work limit fits in usize");

    let run_batch = |numbers: &[u32], limit: usize, workers: usize, use_solves: bool| {
        let solves = ReplaySolves::default();
        let charts: Vec<PointChart> = numbers.iter().copied().map(&make_chart).collect();
        let (solved, consumed, exhausted) = model.evaluated_within(limit, |index, budget| {
            let solve = || {
                solve_shared_chart_batch(
                    use_solves.then_some(&solves),
                    index,
                    &model.ir.geometry.surfaces,
                    &charts,
                    |chart| Some((supports, chart)),
                    budget,
                )
            };
            let out = budget
                .with_workers(workers, solve)
                .expect("the evaluation stays within limits");
            (out, budget.consumed(), budget.exhausted())
        });
        let cached: Vec<bool> = if use_solves {
            model.evaluated_within(0, |index, budget| {
                (0..6_u32)
                    .map(|number| {
                        shared_chart_parameters(
                            Some(&solves),
                            index,
                            supports,
                            &make_chart(number),
                            budget,
                        )
                        .expect("zero-work lookup stays within limits")
                        .is_some()
                    })
                    .collect()
            })
        } else {
            Vec::new()
        };
        (solved, consumed, exhausted, cached)
    };

    // 1. Tight budget below work_limit: no speculative cache leak on rejected charts.
    let tight = 2 * single_work + single_work / 2;
    let distinct = [0, 1, 2, 3, 4];
    let serial_tight = run_batch(&distinct, tight, 1, true);
    let parallel_tight = run_batch(&distinct, tight, 4, true);
    assert_eq!(parallel_tight, serial_tight);
    assert_eq!(
        parallel_tight.3,
        vec![true, true, false, false, false, false]
    );

    // 2. Budget allowing the first chart to commit in parallel while later charts hit the limit.
    let partial = work_limit + single_work / 2;
    let serial_partial = run_batch(&distinct, partial, 1, true);
    let parallel_partial = run_batch(&distinct, partial, 4, true);
    assert_eq!(parallel_partial, serial_partial);

    // 3. Duplicate keys within the same batch: full budget and tight budget.
    let duplicates = [0, 1, 0, 2, 1, 3];
    for limit in [MAX_POINT_CHART_GEOMETRY_WORK, tight, partial] {
        let serial_dup = run_batch(&duplicates, limit, 1, true);
        let parallel_dup = run_batch(&duplicates, limit, 4, true);
        assert_eq!(parallel_dup, serial_dup);
    }

    // 4. Without ReplaySolves, duplicate keys still match serial bit-for-bit.
    let serial_no_solves = run_batch(&duplicates, MAX_POINT_CHART_GEOMETRY_WORK, 1, false);
    let parallel_no_solves = run_batch(&duplicates, MAX_POINT_CHART_GEOMETRY_WORK, 4, false);
    assert_eq!(parallel_no_solves, serial_no_solves);
}

#[test]
fn point_charts_shared_vs_duplicated_nonlinear_spine_separate_keys_and_budgets() {
    fn blend_with_spine_id(
        model: &mut Model,
        name: &str,
        supports: [&SurfaceId; 2],
        spine: CurveId,
        radius: f64,
    ) -> SurfaceId {
        let construction = ProceduralSurfaceId::mint(format!("test:model:blend#{name}"))
            .expect("identity grammar");
        let payload = BlendSurfacePayload::try_new(
            supports.map(|surface| {
                Some(BlendSupport {
                    surface: surface.clone(),
                    reversed: false,
                })
            }),
            Some(spine),
            BlendRadiusLaw::Constant {
                signed_radius: cadmpeg_ir::scalar::Length::new(-radius).expect("a finite radius"),
            },
            BlendCrossSection::Circular,
            CacheContract::from_form(None),
        )
        .expect("a constant-radius blend");
        model
            .ir
            .geometry
            .procedural_surfaces
            .push(ProceduralSurface::new(
                construction.clone(),
                ProceduralSurfaceDefinition::Blend(payload),
                None,
            ));
        model.surface(
            name,
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
        )
    }

    fn push_nonlinear_spine(model: &mut Model, name: &str) -> CurveId {
        let curve = CurveId::mint(format!("test:model:curve#{name}")).expect("identity grammar");
        let poles = ANGLES.map(center).to_vec();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0];
        let nurbs = NurbsCurve::from_lanes(3, knots, poles, None, false).expect("cubic spine");
        model.ir.geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        ));
        curve
    }

    fn dual_blend_model(share_spine: bool) -> (Model, SurfaceId, SurfaceId) {
        let mut model = Model::new();
        let round = model.cylinder();
        let slope = model.plane(
            "slope",
            Point3::new(0.0, 0.0, 0.0),
            slope_normal(),
            Vector3::new(0.0, 1.0, 0.0),
        );
        let spine_a = push_nonlinear_spine(&mut model, "spine_a");
        let spine_b = if share_spine {
            spine_a.clone()
        } else {
            push_nonlinear_spine(&mut model, "spine_b")
        };
        let b0 = blend_with_spine_id(&mut model, "b0", [&round, &slope], spine_a, BALL);
        let b1 = blend_with_spine_id(&mut model, "b1", [&round, &slope], spine_b, BALL);
        (model, b0, b1)
    }

    let (shared_model, sb0, sb1) = dual_blend_model(true);
    let (shared_twin, tb0, tb1) = dual_blend_model(true);
    let (dup_model, db0, db1) = dual_blend_model(false);
    let points = ANGLES
        .map(|angle| FinitePoint3::new(plane_contact(angle).0).expect("a finite point"))
        .to_vec();
    let chart = PointChart::new(points, 0.0, 1.5);

    let key_of = |model: &Model, supports: [&SurfaceId; 2]| {
        let index = ModelIndex::new_model_only(&model.ir);
        super::chart_key(&index, supports, &chart).expect("chart key")
    };
    let shared_key = key_of(&shared_model, [&sb0, &sb1]);
    let twin_key = key_of(&shared_twin, [&tb0, &tb1]);
    let dup_key = key_of(&dup_model, [&db0, &db1]);
    assert_eq!(
        shared_key, twin_key,
        "identical spine sharing graphs must still share one cache key"
    );
    assert_ne!(
        shared_key, dup_key,
        "chart_key must distinguish a shared spine CurveId from duplicated equal spines"
    );

    let (shared_res, shared_work, shared_exh) =
        shared_model.evaluated_within(MAX_POINT_CHART_GEOMETRY_WORK, |index, budget| {
            let out = shared_chart_parameters(None, index, [&sb0, &sb1], &chart, budget)
                .expect("no refusal");
            (out, budget.consumed(), budget.exhausted())
        });
    let (_, dup_work, dup_exh) =
        dup_model.evaluated_within(MAX_POINT_CHART_GEOMETRY_WORK, |index, budget| {
            let out = shared_chart_parameters(None, index, [&db0, &db1], &chart, budget)
                .expect("no refusal");
            (out, budget.consumed(), budget.exhausted())
        });
    assert!(!shared_exh && !dup_exh);
    assert!(
        shared_work < dup_work,
        "expected shared spine work ({shared_work}) < duplicated spine work ({dup_work})"
    );

    let binding = shared_work;
    let run = |model: &Model, supports: [&SurfaceId; 2], solves: &ReplaySolves| {
        model.evaluated_within(binding, |index, budget| {
            let out = shared_chart_parameters(Some(solves), index, supports, &chart, budget)
                .expect("no refusal");
            (out, budget.consumed(), budget.exhausted())
        })
    };

    // Order A: shared warms cache under binding allowance -> duplicated must still exhaust.
    let solves_a = ReplaySolves::default();
    let a_shared = run(&shared_model, [&sb0, &sb1], &solves_a);
    let a_dup = run(&dup_model, [&db0, &db1], &solves_a);
    let a_twin = run(&shared_twin, [&tb0, &tb1], &solves_a);
    assert_eq!(a_shared.0, shared_res);
    assert!(!a_shared.2);
    assert_eq!(a_dup.0, None);
    assert!(
        a_dup.2,
        "shared warming must not mask duplicated exhaustion"
    );
    assert_eq!(
        a_twin,
        (shared_res.clone(), 0, false),
        "matching shared graph must still reuse cached entry"
    );

    // Order B: duplicated runs first and exhausts -> shared still succeeds.
    let solves_b = ReplaySolves::default();
    let b_dup = run(&dup_model, [&db0, &db1], &solves_b);
    let b_shared = run(&shared_model, [&sb0, &sb1], &solves_b);
    assert_eq!(b_dup.0, None);
    assert!(b_dup.2);
    assert_eq!(b_shared.0, shared_res);
    assert!(!b_shared.2);
}
