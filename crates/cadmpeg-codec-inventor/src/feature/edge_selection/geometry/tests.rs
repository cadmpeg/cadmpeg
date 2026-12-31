// SPDX-License-Identifier: Apache-2.0
use super::super::tests::line_edge_records;
use super::*;
use cadmpeg_asm::test_support::sab::record;
use cadmpeg_ir::math::Point3;

fn sample(records: &[Record]) -> Option<EdgeGeometry> {
    let by_index = records
        .iter()
        .map(|r| (i64::try_from(r.index).expect("index"), r))
        .collect();
    line(&records[0], &by_index)
}

#[test]
fn revision_geometry_uses_vertex_positions_and_scaled_carrier_parameters() {
    let value = sample(&line_edge_records()).expect("line");
    assert_eq!(value.start.as_raw(), &Point3::new(30.0, 0.0, 0.0));
    assert_eq!(value.end.as_raw(), &Point3::new(110.0, 0.0, 0.0));
    assert_eq!(value.interior.as_raw(), &Point3::new(70.0, 0.0, 0.0));
    assert_eq!(value.tangent.as_raw(), &Vector3::new(1.0, 0.0, 0.0));
}

#[test]
fn missing_or_changed_endpoint_revisions_do_not_supply_history_geometry() {
    let mut records = line_edge_records();
    records.pop();
    assert!(sample(&records).is_none());
    let mut records = line_edge_records();
    records[4].tokens.with_mut(|tokens| {
        tokens[3] = Token::Position([12.0, 0.0, 0.0]);
    });
    assert!(sample(&records).is_none());
}

const FRAC_1_SQRT_2: f64 = std::f64::consts::FRAC_1_SQRT_2;

struct EllipseSpec {
    center: [f64; 3],
    normal: [f64; 3],
    major: [f64; 3],
    ratio: f64,
    range: [f64; 2],
    reversed: bool,
    start: [f64; 3],
    end: [f64; 3],
}

fn circle(range: [f64; 2], reversed: bool, start: [f64; 3], end: [f64; 3]) -> EllipseSpec {
    EllipseSpec {
        center: [1.0, 2.0, 3.0],
        normal: [0.0, 0.0, 1.0],
        major: [2.0, 0.0, 0.0],
        ratio: 1.0,
        range,
        reversed,
        start,
        end,
    }
}

fn ellipse_records(spec: &EllipseSpec) -> Vec<Record> {
    let vertex = |index, point| {
        record(
            index,
            "vertex",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(1),
                Token::Long(0),
                Token::Ref(point),
            ],
        )
    };
    let point = |index, at: [f64; 3]| {
        record(
            index,
            "point",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position(at),
            ],
        )
    };
    vec![
        record(
            1,
            "edge",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Double(spec.range[0]),
                Token::Ref(3),
                Token::Double(spec.range[1]),
                Token::Ref(-1),
                Token::Ref(6),
                if spec.reversed {
                    Token::True
                } else {
                    Token::False
                },
            ],
        ),
        vertex(2, 4),
        vertex(3, 5),
        point(4, spec.start),
        point(5, spec.end),
        record(
            6,
            "ellipse",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Position(spec.center),
                Token::Vector3(spec.normal),
                Token::Vector3(spec.major),
                Token::Double(spec.ratio),
                Token::False,
                Token::False,
            ],
        ),
    ]
}

fn same_point(actual: &Point3, x: f64, y: f64, z: f64) -> bool {
    [(actual.x, x), (actual.y, y), (actual.z, z)]
        .iter()
        .all(|(a, b)| (a - b).abs() < 1.0e-9)
}

fn same_direction(actual: &Vector3, x: f64, y: f64, z: f64) -> bool {
    let length = (x * x + y * y + z * z).sqrt();
    [(actual.x, x), (actual.y, y), (actual.z, z)]
        .iter()
        .all(|(a, b)| (a - b / length).abs() < 1.0e-12)
}

fn revision_of(records: &[Record]) -> Option<EdgeGeometry> {
    sampled(records).map(|(geometry, _)| geometry)
}

fn sampled(records: &[Record]) -> Option<(EdgeGeometry, bool)> {
    let by_index = records
        .iter()
        .map(|r| (i64::try_from(r.index).expect("index"), r))
        .collect();
    revision(
        &crate::native::test_ctx(),
        &records[0],
        &by_index,
        &SubtypeTable::from_records(records),
    )
    .expect("no resource refusal")
}

#[test]
fn closed_circle_revision_uses_the_carrier_point_at_the_parameter_midpoint() {
    let pi = std::f64::consts::PI;
    let value = revision_of(&ellipse_records(&circle(
        [-pi, pi],
        false,
        [-1.0, 2.0, 3.0],
        [-1.0, 2.0, 3.0],
    )))
    .expect("circle");
    assert_eq!(value.start.as_raw(), &Point3::new(-10.0, 20.0, 30.0));
    assert_eq!(value.end.as_raw(), &Point3::new(-10.0, 20.0, 30.0));
    assert!(same_point(value.interior.as_raw(), 30.0, 20.0, 30.0));
    assert!(same_direction(value.tangent.as_raw(), 0.0, 1.0, 0.0));
}

#[test]
fn circle_arc_revision_interior_and_tangent_follow_the_parameter_direction() {
    let half = std::f64::consts::FRAC_PI_2;
    let value = revision_of(&ellipse_records(&circle(
        [0.0, half],
        false,
        [3.0, 2.0, 3.0],
        [1.0, 4.0, 3.0],
    )))
    .expect("arc");
    let interior = Point3::new(
        10.0 * (1.0 + 2.0 * FRAC_1_SQRT_2),
        10.0 * (2.0 + 2.0 * FRAC_1_SQRT_2),
        30.0,
    );
    assert!(same_point(
        value.interior.as_raw(),
        interior.x,
        interior.y,
        interior.z
    ));
    assert!(same_direction(
        value.tangent.as_raw(),
        -FRAC_1_SQRT_2,
        FRAC_1_SQRT_2,
        0.0
    ));
}

#[test]
fn reversed_circle_arc_negates_the_stored_parameters_and_the_tangent() {
    let half = std::f64::consts::FRAC_PI_2;
    let value = revision_of(&ellipse_records(&circle(
        [-half, 0.0],
        true,
        [1.0, 4.0, 3.0],
        [3.0, 2.0, 3.0],
    )))
    .expect("reversed arc");
    assert_eq!(value.start.as_raw(), &Point3::new(10.0, 40.0, 30.0));
    assert_eq!(value.end.as_raw(), &Point3::new(30.0, 20.0, 30.0));
    assert!(same_direction(
        value.tangent.as_raw(),
        FRAC_1_SQRT_2,
        -FRAC_1_SQRT_2,
        0.0
    ));
}

#[test]
fn negative_ratio_flips_the_minor_direction() {
    let half = std::f64::consts::FRAC_PI_2;
    let mut spec = circle([0.0, half], false, [3.0, 2.0, 3.0], [1.0, 0.0, 3.0]);
    spec.ratio = -1.0;
    let value = revision_of(&ellipse_records(&spec)).expect("flipped arc");
    assert_eq!(value.end.as_raw(), &Point3::new(10.0, 0.0, 30.0));
    let mut spec = circle([0.0, half], false, [3.0, 2.0, 3.0], [1.0, 4.0, 3.0]);
    spec.ratio = -1.0;
    assert!(revision_of(&ellipse_records(&spec)).is_none());
}

#[test]
fn elliptical_revision_scales_the_minor_axis_by_the_ratio() {
    let half = std::f64::consts::FRAC_PI_2;
    let mut spec = circle([0.0, half], false, [3.0, 2.0, 3.0], [1.0, 3.0, 3.0]);
    spec.ratio = 0.5;
    let value = revision_of(&ellipse_records(&spec)).expect("ellipse arc");
    assert_eq!(value.end.as_raw(), &Point3::new(10.0, 30.0, 30.0));
    assert!(same_direction(value.tangent.as_raw(), -2.0, 1.0, 0.0));
}

#[test]
fn ellipse_revisions_that_the_vertices_do_not_prove_stay_unresolved() {
    let pi = std::f64::consts::PI;
    let half = std::f64::consts::FRAC_PI_2;
    let arc = || circle([0.0, half], false, [3.0, 2.0, 3.0], [1.0, 4.0, 3.0]);
    assert!(revision_of(&ellipse_records(&arc())).is_some());
    let mut spec = arc();
    spec.end = [1.0, 4.5, 3.0];
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    for reversed in [false, true] {
        let off = circle([-pi, pi], reversed, [-1.0, 2.5, 3.0], [-1.0, 2.5, 3.0]);
        assert!(revision_of(&ellipse_records(&off)).is_none());
    }
    let mut spec = arc();
    spec.range = [half, half];
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    spec.range = [half, 0.0];
    spec.start = [1.0, 4.0, 3.0];
    spec.end = [3.0, 2.0, 3.0];
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    let mut spec = arc();
    spec.range = [0.0, 3.0 * pi];
    spec.end = [-1.0, 2.0, 3.0];
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    let mut spec = arc();
    spec.normal = [0.0, 0.0, 2.0];
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    let mut spec = arc();
    spec.major = [2.0, 0.0, 1.0];
    spec.start = [3.0, 2.0, 4.0];
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    let mut spec = arc();
    spec.ratio = 0.0;
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    let mut spec = arc();
    spec.major = [0.0, 0.0, 0.0];
    assert!(revision_of(&ellipse_records(&spec)).is_none());
    let mut records = ellipse_records(&arc());
    records[5].tokens.with_mut(|tokens| {
        tokens[7] = Token::True;
    });
    assert!(revision_of(&records).is_none());
    let mut records = ellipse_records(&arc());
    records[5].name = "intcurve".into();
    assert!(revision_of(&records).is_none());
}

fn bounded_arc(reversed: bool, tail: &[Token]) -> Vec<Record> {
    let half = std::f64::consts::FRAC_PI_2;
    let mut records = if reversed {
        ellipse_records(&circle(
            [-half, 0.0],
            true,
            [1.0, 4.0, 3.0],
            [3.0, 2.0, 3.0],
        ))
    } else {
        ellipse_records(&circle(
            [0.0, half],
            false,
            [3.0, 2.0, 3.0],
            [1.0, 4.0, 3.0],
        ))
    };
    let mut tokens = records[5].tokens[..7].to_vec();
    tokens.extend_from_slice(tail);
    records[5].tokens = tokens.into();
    records
}

#[test]
fn ellipse_range_endpoints_bound_the_carrier_parameter_of_the_edge() {
    let half = std::f64::consts::FRAC_PI_2;
    let range = |low: f64, high: f64| {
        [
            Token::True,
            Token::Double(low),
            Token::True,
            Token::Double(high),
        ]
    };
    let none = || bounded_arc(false, &[]);
    let expected = revision_of(&none()).expect("unbounded arc");
    for (low, high) in [(0.0, half), (-1.0, 4.0)] {
        assert_eq!(
            revision_of(&bounded_arc(false, &range(low, high))),
            Some(expected.clone())
        );
    }
    let low_only = [Token::True, Token::Double(0.0), Token::False];
    assert_eq!(
        revision_of(&bounded_arc(false, &low_only)),
        Some(expected.clone())
    );
    let high_only = [Token::False, Token::True, Token::Double(half)];
    assert_eq!(
        revision_of(&bounded_arc(false, &high_only)),
        Some(expected.clone())
    );
    let reversed = revision_of(&bounded_arc(true, &range(0.0, half))).expect("reversed arc");
    assert_eq!(reversed.start, expected.end);
    assert_eq!(reversed.end, expected.start);
    assert!(revision_of(&bounded_arc(false, &range(0.1, half))).is_none());
    assert!(revision_of(&bounded_arc(false, &range(0.0, half - 0.1))).is_none());
    assert!(revision_of(&bounded_arc(true, &range(-half, 0.0))).is_none());
    assert!(revision_of(&bounded_arc(false, &high_only[..1])).is_none());
    assert!(revision_of(&bounded_arc(false, &range(half, 0.0))).is_none());
    assert!(revision_of(&bounded_arc(false, &[Token::True])).is_none());
    assert!(revision_of(&bounded_arc(
        false,
        &[Token::True, Token::False, Token::False]
    ))
    .is_none());
    assert!(revision_of(&bounded_arc(
        false,
        &[Token::False, Token::False, Token::False]
    ))
    .is_none());
    assert!(revision_of(&bounded_arc(false, &[Token::Long(0), Token::Long(0)])).is_none());
}

fn tolerant_start(offset_cm: f64, slots: Option<[f64; 3]>) -> Vec<Record> {
    let mut records = bounded_arc(false, &[Token::False, Token::False]);
    records[3].tokens.with_mut(|tokens| {
        tokens[3] = Token::Position([3.0 + offset_cm, 2.0, 3.0]);
    });
    if let Some(slots) = slots {
        records[1].name = "tvertex".into();
        let mut tokens = records[1].tokens.to_vec();
        tokens.extend(slots.map(Token::Double));
        records[1].tokens = tokens.into();
    }
    records
}

#[test]
fn tolerant_vertex_tolerance_widens_the_endpoint_proof() {
    let off = 2.0e-5;
    let value = revision_of(&tolerant_start(off, Some([-1.0, 3.0e-5, 3.0e-5]))).expect("tolerant");
    assert!(same_point(
        value.start.as_raw(),
        30.0 + 10.0 * off,
        20.0,
        30.0
    ));
    assert!(revision_of(&tolerant_start(off, Some([-1.0, 3.0e-5, 1.0e-5]))).is_none());
    assert!(revision_of(&tolerant_start(off, Some([3.0e-5, 3.0e-5, -1.0]))).is_none());
    assert!(revision_of(&tolerant_start(off, None)).is_none());
    assert!(revision_of(&tolerant_start(0.0, None)).is_some());
    assert!(revision_of(&tolerant_start(1.0e-3, Some([-1.0, 3.0e-5, 3.0e-5]))).is_none());
}

struct SplineSpec {
    degree: i64,
    knots: Vec<(f64, i64)>,
    poles: Vec<[f64; 3]>,
    weights: Option<Vec<f64>>,
    carrier_reversed: bool,
    construction: &'static str,
    fit: Option<f64>,
    closure: i64,
    edge_reversed: bool,
    range: [f64; 2],
    start: [f64; 3],
    end: [f64; 3],
}

fn spline_records(spec: &SplineSpec) -> Vec<Record> {
    let mut records = ellipse_records(&circle(
        spec.range,
        spec.edge_reversed,
        spec.start,
        spec.end,
    ));
    let mut tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        if spec.carrier_reversed {
            Token::True
        } else {
            Token::False
        },
        Token::SubtypeOpen,
        Token::Ident(spec.construction.into()),
        Token::Long(23_100),
        Token::Enum(0),
        Token::Ident(
            if spec.weights.is_some() {
                "nurbs"
            } else {
                "nubs"
            }
            .into(),
        ),
        Token::Long(spec.degree),
        Token::Enum(spec.closure),
        Token::Long(i64::try_from(spec.knots.len()).expect("knot count")),
    ];
    for (knot, multiplicity) in &spec.knots {
        tokens.push(Token::Double(*knot));
        tokens.push(Token::Long(*multiplicity));
    }
    for (index, pole) in spec.poles.iter().enumerate() {
        tokens.extend(pole.iter().map(|value| Token::Double(*value)));
        if let Some(weights) = &spec.weights {
            tokens.push(Token::Double(weights[index]));
        }
    }
    if let Some(fit) = spec.fit {
        tokens.push(Token::Double(fit));
    }
    tokens.push(Token::SubtypeClose);
    records[5] = record(6, "intcurve", tokens);
    records
}

const QUADRATIC_POLES: [[f64; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 2.0, 0.5], [3.0, 0.0, 1.0]];

fn quadratic_point(t: f64) -> [f64; 3] {
    let s = t / 2.0;
    let basis = [(1.0 - s) * (1.0 - s), 2.0 * s * (1.0 - s), s * s];
    [0, 1, 2].map(|axis| (0..3).map(|k| basis[k] * QUADRATIC_POLES[k][axis]).sum())
}

fn quadratic_derivative(t: f64) -> [f64; 3] {
    let s = t / 2.0;
    [0, 1, 2].map(|axis| {
        let d0 = QUADRATIC_POLES[1][axis] - QUADRATIC_POLES[0][axis];
        let d1 = QUADRATIC_POLES[2][axis] - QUADRATIC_POLES[1][axis];
        (1.0 - s) * d0 + s * d1
    })
}

fn quadratic(range: [f64; 2]) -> SplineSpec {
    SplineSpec {
        degree: 2,
        knots: vec![(0.0, 2), (2.0, 2)],
        poles: QUADRATIC_POLES.to_vec(),
        weights: None,
        carrier_reversed: false,
        construction: "exact_int_cur",
        fit: Some(0.0),
        closure: 0,
        edge_reversed: false,
        range,
        start: quadratic_point(range[0]),
        end: quadratic_point(range[1]),
    }
}

pub(in crate::feature::edge_selection) fn quadratic_edge_records(middle: f64) -> Vec<Record> {
    let mut spec = quadratic([0.0, 2.0]);
    spec.poles[1][1] = middle;
    spline_records(&spec)
}

fn assert_spline_geometry(
    value: &EdgeGeometry,
    start: [f64; 3],
    end: [f64; 3],
    middle: [f64; 3],
    direction: [f64; 3],
) {
    let millimetres = |p: [f64; 3]| p.map(|v| v * MM_PER_CM);
    let [x, y, z] = millimetres(start);
    assert!(same_point(value.start.as_raw(), x, y, z));
    let [x, y, z] = millimetres(end);
    assert!(same_point(value.end.as_raw(), x, y, z));
    let [x, y, z] = millimetres(middle);
    assert!(same_point(value.interior.as_raw(), x, y, z));
    let [x, y, z] = direction;
    assert!(same_direction(value.tangent.as_raw(), x, y, z));
}

#[test]
fn polynomial_spline_revision_evaluates_the_stored_bspline() {
    let spec = quadratic([0.5, 1.5]);
    let value = revision_of(&spline_records(&spec)).expect("spline revision");
    assert_spline_geometry(
        &value,
        quadratic_point(0.5),
        quadratic_point(1.5),
        quadratic_point(1.0),
        quadratic_derivative(1.0),
    );
}

#[test]
fn spline_sense_negates_the_parameters_once_per_reversal() {
    for (carrier_reversed, edge_reversed) in [(false, true), (true, false)] {
        let mut spec = quadratic([-1.5, -0.5]);
        spec.carrier_reversed = carrier_reversed;
        spec.edge_reversed = edge_reversed;
        spec.start = quadratic_point(1.5);
        spec.end = quadratic_point(0.5);
        let value = revision_of(&spline_records(&spec)).expect("one reversal");
        let tangent = quadratic_derivative(1.0).map(|v| -v);
        assert_spline_geometry(
            &value,
            quadratic_point(1.5),
            quadratic_point(0.5),
            quadratic_point(1.0),
            tangent,
        );
    }
    let mut spec = quadratic([0.5, 1.5]);
    spec.carrier_reversed = true;
    spec.edge_reversed = true;
    let value = revision_of(&spline_records(&spec)).expect("two reversals");
    assert_spline_geometry(
        &value,
        quadratic_point(0.5),
        quadratic_point(1.5),
        quadratic_point(1.0),
        quadratic_derivative(1.0),
    );
}

#[test]
fn rational_spline_revision_evaluates_the_weighted_bspline() {
    let w = FRAC_1_SQRT_2;
    let poles = [[4.0, 1.0, 0.0], [4.0, 4.0, 0.0], [1.0, 4.0, 0.0]];
    let point = |s: f64| {
        let basis = [(1.0 - s) * (1.0 - s), 2.0 * s * (1.0 - s) * w, s * s];
        let sum = (1.0 - s) * (1.0 - s) + 2.0 * s * (1.0 - s) * w + s * s;
        [0, 1, 2].map(|axis| (0..3).map(|k| basis[k] * poles[k][axis]).sum::<f64>() / sum)
    };
    let spec = SplineSpec {
        degree: 2,
        knots: vec![(0.0, 2), (1.0, 2)],
        poles: poles.to_vec(),
        weights: Some(vec![1.0, w, 1.0]),
        carrier_reversed: false,
        construction: "exact_int_cur",
        fit: Some(0.0),
        closure: 0,
        edge_reversed: false,
        range: [0.25, 0.75],
        start: point(0.25),
        end: point(0.75),
    };
    let value = revision_of(&spline_records(&spec)).expect("rational revision");
    let middle = [1.0 + 3.0 * FRAC_1_SQRT_2, 1.0 + 3.0 * FRAC_1_SQRT_2, 0.0];
    assert_spline_geometry(
        &value,
        point(0.25),
        point(0.75),
        middle,
        [-FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0],
    );
}

#[test]
fn spline_revision_refuses_unproven_carriers() {
    let refuses = |change: &dyn Fn(&mut SplineSpec)| {
        let mut spec = quadratic([0.5, 1.5]);
        change(&mut spec);
        assert!(revision_of(&spline_records(&spec)).is_none());
    };
    assert!(revision_of(&spline_records(&quadratic([0.5, 1.5]))).is_some());
    refuses(&|spec| spec.end = [3.0, 0.0, 1.0]);
    refuses(&|spec| spec.start[0] += 1.0e-3);
    refuses(&|spec| {
        spec.range = [0.5, 2.5];
        spec.end = quadratic_point(2.5);
    });
    refuses(&|spec| {
        spec.range = [-0.5, 1.5];
        spec.start = quadratic_point(-0.5);
    });
    refuses(&|spec| spec.range = [1.5, 0.5]);
    refuses(&|spec| spec.range = [1.0, 1.0]);
    refuses(&|spec| spec.edge_reversed = true);
    refuses(&|spec| spec.construction = "off_int_cur");
    refuses(&|spec| spec.fit = Some(1.0e-4));
    refuses(&|spec| spec.fit = None);
    refuses(&|spec| {
        spec.end = spec.start;
    });
    refuses(&|spec| {
        spec.poles.pop();
    });
}

#[test]
fn periodic_spline_revisions_sample_only_strict_subintervals_of_their_domain() {
    let mut spec = quadratic([0.5, 1.5]);
    spec.closure = 2;
    let value = revision_of(&spline_records(&spec)).expect("periodic subinterval");
    assert_spline_geometry(
        &value,
        quadratic_point(0.5),
        quadratic_point(1.5),
        quadratic_point(1.0),
        quadratic_derivative(1.0),
    );
    let mut reversed = quadratic([-1.5, -0.5]);
    reversed.closure = 2;
    reversed.edge_reversed = true;
    reversed.start = quadratic_point(1.5);
    reversed.end = quadratic_point(0.5);
    let rev_value = revision_of(&spline_records(&reversed)).expect("reversed periodic subinterval");
    assert_spline_geometry(
        &rev_value,
        quadratic_point(1.5),
        quadratic_point(0.5),
        quadratic_point(1.0),
        quadratic_derivative(1.0).map(|v| -v),
    );
    let mut full = quadratic([0.0, 2.0]);
    full.closure = 2;
    assert!(revision_of(&spline_records(&full)).is_none());
    let mut outside = quadratic([0.5, 2.5]);
    outside.closure = 2;
    assert!(revision_of(&spline_records(&outside)).is_none());
}

#[test]
fn a_fitted_procedural_cache_samples_its_approximation_within_the_fit_tolerance() {
    let fitted = |fit: f64, offset: f64| {
        let mut spec = quadratic([0.5, 1.5]);
        spec.construction = "off_int_cur";
        spec.fit = Some(fit);
        spec.start[0] += offset;
        sampled(&spline_records(&spec))
    };
    let (value, flag) = fitted(1.0e-4, 0.0).expect("fitted cache");
    assert!(flag);
    assert_spline_geometry(
        &value,
        quadratic_point(0.5),
        quadratic_point(1.5),
        quadratic_point(1.0),
        quadratic_derivative(1.0),
    );
    assert!(fitted(1.0e-4, 5.0e-5).is_some());
    assert!(fitted(1.0e-4, 2.0e-4).is_none());
    for fit in [0.0, -1.0e-4, f64::NAN, f64::INFINITY] {
        assert!(fitted(fit, 0.0).is_none(), "fit {fit}");
    }
    assert_eq!(
        sampled(&spline_records(&quadratic([0.5, 1.5]))).map(|(_, flag)| flag),
        Some(false)
    );
}

#[test]
fn line_refuses_nonfinite_parameter_interval() {
    let mut records = line_edge_records();
    records[0].tokens.with_mut(|tokens| {
        tokens[4] = Token::Double(f64::NAN);
    });
    assert!(sample(&records).is_none());
}

#[test]
fn selected_samples_ellipse_edge_revision() {
    let half = std::f64::consts::FRAC_PI_2;
    let mut records = ellipse_records(&circle(
        [0.0, half],
        false,
        [3.0, 2.0, 3.0],
        [1.0, 4.0, 3.0],
    ));
    records.push(record(
        7,
        "ATTRIB_CUSTOM-attrib",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(1),
            Token::Str("INV_NMX_MATCHED_ATTRIB".to_owned()),
            Token::Long(1),
            Token::Long(44),
            Token::Long(1),
            Token::Long(10),
            Token::Long(-1),
            Token::Long(20),
            Token::Long(0),
        ],
    ));
    let key = EdgeKey {
        item: 5,
        source: 10,
    };
    let selector = Selector {
        edge: key,
        generator: 1,
        key: 20,
    };
    let names = HashMap::from([(
        key,
        Some(EdgeName {
            generator: 1,
            family: "INV_NMX_GEN_TAG".to_owned(),
            associative_id: 1,
            role: 10,
        }),
    )]);
    let by_index = super::super::records_by_index(&records);
    let matches = super::super::MatchedOwners::of(&records, 44, 0, |owner| {
        by_index
            .get(&owner)
            .is_some_and(|record| super::super::is_edge(record))
    });
    let subtypes = SubtypeTable::from_records(&records);
    let sampled = selected(
        &crate::native::test_ctx(),
        &by_index,
        &matches,
        &subtypes,
        &[selector],
        &names,
    )
    .expect("no resource refusal");
    assert_eq!(sampled.get(&key).map(|(_, fitted)| *fitted), Some(false));
}

#[test]
fn selected_preserves_fitted_flag_for_procedural_spline_edge() {
    let mut spec = quadratic([0.5, 1.5]);
    spec.construction = "off_int_cur";
    spec.fit = Some(1.0e-4);
    let mut records = spline_records(&spec);
    records.push(record(
        7,
        "ATTRIB_CUSTOM-attrib",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(-1),
            Token::Ref(1),
            Token::Str("INV_NMX_MATCHED_ATTRIB".to_owned()),
            Token::Long(1),
            Token::Long(44),
            Token::Long(1),
            Token::Long(10),
            Token::Long(-1),
            Token::Long(20),
            Token::Long(0),
        ],
    ));
    let key = EdgeKey {
        item: 5,
        source: 10,
    };
    let selector = Selector {
        edge: key,
        generator: 1,
        key: 20,
    };
    let names = HashMap::from([(
        key,
        Some(EdgeName {
            generator: 1,
            family: "INV_NMX_GEN_TAG".to_owned(),
            associative_id: 1,
            role: 10,
        }),
    )]);
    let by_index = super::super::records_by_index(&records);
    let matches = super::super::MatchedOwners::of(&records, 44, 0, |owner| {
        by_index
            .get(&owner)
            .is_some_and(|record| super::super::is_edge(record))
    });
    let subtypes = SubtypeTable::from_records(&records);
    let sampled = selected(
        &crate::native::test_ctx(),
        &by_index,
        &matches,
        &subtypes,
        &[selector],
        &names,
    )
    .expect("no resource refusal");
    assert_eq!(sampled.get(&key).map(|(_, fitted)| *fitted), Some(true));
}
