// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, FRAC_PI_3};

use super::*;
use crate::design::ids::SketchEntityId;
use crate::design::ops::sketch::Planar;
use crate::design::stated_relation::CurvePoint;

const LINEAR: f64 = 1.0 / 1024.0;
const ANGULAR: f64 = 1.0 / 1024.0;

fn tolerances() -> Tolerances {
    Tolerances::new(LINEAR, ANGULAR).expect("tolerances")
}

fn entity(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("test:design:entity#{key}")).expect("entity")
}

fn unbounded(through: [f64; 2], direction: [f64; 2]) -> Shape {
    Shape::Line(Straight::new(plane(through), plane(direction)))
}

fn segment(start: [f64; 2], end: [f64; 2]) -> Shape {
    Shape::segment(start, end).expect("segment")
}

fn measured<const N: usize>(
    shapes: [Shape; N],
    value: Option<f64>,
    state: impl FnOnce([Place<'static, SketchEntityId>; N]) -> StatedRelation<'static, Planar>,
) -> Option<Residual> {
    let ids = std::array::from_fn::<_, N, _>(|index| entity(&index.to_string()));
    let ids: &'static [_; N] = Box::leak(Box::new(ids));
    let relation = state(std::array::from_fn(|index| (&ids[index], None)));
    relation.residual(
        |(entity, _)| Some(shapes[ids.iter().position(|id| id == entity)?]),
        value,
        &tolerances(),
    )
}

fn holds(residual: Option<Residual>) -> bool {
    residual.expect("a decided relation").holds()
}

#[test]
fn incidence_measures_a_point_against_each_other_member() {
    let on = |point: [f64; 2]| {
        let line = segment([0.0, 0.0], [10.0, 0.0]);
        let circle = Shape::circle([5.0, 5.0], 5.0, None);
        measured([line, Shape::point(point), circle], None, |places| {
            StatedRelation::Coincident(places.to_vec())
        })
    };
    assert!(holds(on([5.0, 0.0])));
    assert!(!holds(on([5.0, 2.0 * LINEAR])));
    assert_eq!(on([8.0, 1.0]).map(Residual::off), Some(1.0));
    let lines = [
        segment([0.0, 0.0], [1.0, 0.0]),
        segment([0.0, 0.0], [0.0, 1.0]),
    ];
    let no_point = measured(lines, None, |places| {
        StatedRelation::Coincident(places.to_vec())
    });
    assert_eq!(no_point, None);
}

#[test]
fn circles_of_one_center_are_coradial_where_their_radii_agree() {
    let circles = |radius| {
        [
            Shape::circle([1.0, 2.0], 3.0, None),
            Shape::circle([1.0, 2.0], radius, None),
        ]
    };
    assert!(holds(measured(
        circles(4.0),
        None,
        StatedRelation::Concentric
    )));
    assert!(holds(measured(
        circles(3.0),
        None,
        StatedRelation::Coradial
    )));
    let apart = measured(circles(4.0), None, StatedRelation::Coradial);
    assert_eq!(apart.map(Residual::off), Some(1.0));
}

#[test]
fn a_short_segment_gives_its_direction_less_exactly_than_a_long_one() {
    let turned = |length: f64| {
        let lines = [
            unbounded([0.0, 0.0], [1.0, 0.0]),
            segment([0.0, 1.0], [length, 1.0 + 2.0 * ANGULAR * length]),
        ];
        holds(measured(lines, None, StatedRelation::Parallel))
    };
    assert!(turned(1.0));
    assert!(!turned(10.0));
}

#[test]
fn collinear_lines_are_parallel_and_lie_on_one_line() {
    let line = segment([0.0, 0.0], [4.0, 0.0]);
    let with = |other| holds(measured([line, other], None, StatedRelation::Collinear));
    assert!(with(segment([9.0, 0.0], [6.0, 0.0])));
    assert!(!with(segment([9.0, 1.0], [6.0, 1.0])));
    assert!(!with(segment([0.0, 0.0], [0.0, 3.0])));
}

#[test]
fn a_tangency_touches_a_circle_from_outside_or_inside_and_an_ellipse_at_its_support() {
    let touches = |first, second| holds(measured([first, second], None, StatedRelation::Tangent));
    let circle = Shape::circle([0.0, 0.0], 2.0, None);
    assert!(touches(circle, Shape::circle([5.0, 0.0], 3.0, None)));
    assert!(touches(circle, Shape::circle([1.0, 0.0], 3.0, None)));
    assert!(!touches(circle, Shape::circle([4.0, 0.0], 3.0, None)));
    let level = |height| unbounded([0.0, height], [1.0, 0.0]);
    assert!(touches(level(-2.0), circle));
    assert!(!touches(level(1.0), circle));
    let ellipse = Shape::ellipse([0.0, 0.0], [1.0, 0.0], [5.0, 3.0]);
    assert!(touches(level(3.0), ellipse));
    assert!(touches(ellipse, unbounded([5.0, 0.0], [0.0, 1.0])));
    assert!(!touches(level(5.0), ellipse));
}

#[test]
fn a_line_is_level_and_two_points_have_one_height() {
    let slope = |rise| {
        measured([segment([0.0, 0.0], [8.0, rise])], None, |[line]| {
            StatedRelation::Horizontal(line, None)
        })
    };
    assert!(holds(slope(0.0)));
    assert!(!holds(slope(1.0)));
    let points = |second| {
        measured(
            [Shape::point([1.0, 2.0]), Shape::point(second)],
            None,
            |[a, b]| StatedRelation::Horizontal(a, Some(b)),
        )
    };
    assert!(holds(points([7.0, 2.0])));
    assert_eq!(points([1.0, 5.0]).map(Residual::off), Some(3.0));
}

#[test]
fn the_middle_of_an_arc_lies_counterclockwise_from_its_start() {
    let middle = |of: Shape, point: [f64; 2]| {
        holds(measured(
            [Shape::point(point), of],
            None,
            |[point, (of, _)]| StatedRelation::Midpoint { point, of },
        ))
    };
    assert!(middle(segment([0.0, 0.0], [4.0, 2.0]), [2.0, 1.0]));
    let arc = |start, end| Shape::circle([1.0, 1.0], 2.0, Some([start, end]));
    assert!(middle(arc(0.0, PI), [1.0, 3.0]));
    assert!(middle(arc(PI, 0.0), [1.0, -1.0]));
    let circle = [
        Shape::point([0.0, 0.0]),
        Shape::circle([1.0, 1.0], 2.0, None),
    ];
    let no_middle = measured(circle, None, |[point, (of, _)]| StatedRelation::Midpoint {
        point,
        of,
    });
    assert_eq!(no_middle, None);
}

#[test]
fn mirror_images_lie_across_a_line_or_a_point() {
    let mirrored = |first, second, about| {
        holds(measured([first, second, about], None, |[a, b, about]| {
            StatedRelation::Symmetric {
                members: [a, b],
                about,
            }
        }))
    };
    let diagonal = unbounded([0.0, 0.0], [0.5_f64.sqrt(); 2]);
    assert!(mirrored(
        Shape::point([3.0, 1.0]),
        Shape::point([1.0, 3.0]),
        diagonal
    ));
    assert!(!mirrored(
        Shape::point([3.0, 1.0]),
        Shape::point([1.0, 2.0]),
        diagonal
    ));
    let center = Shape::point([1.0, 1.0]);
    assert!(mirrored(
        Shape::point([3.0, 1.0]),
        Shape::point([-1.0, 1.0]),
        center
    ));
    let circle = |u, radius| Shape::circle([u, 0.0], radius, None);
    let axis = unbounded([0.0, 0.0], [0.0, 1.0]);
    assert!(mirrored(circle(2.0, 1.0), circle(-2.0, 1.0), axis));
    assert!(!mirrored(circle(2.0, 1.0), circle(-2.0, 1.5), axis));
    let ellipse = |u, major: [f64; 2], minor| Shape::Ellipse {
        center: Vector3::new(u, 0.0, 0.0),
        major: Vector3::new(major[0], major[1], 0.0),
        radii: [2.0, minor],
    };
    let first = || ellipse(3.0, [0.6, 0.8], 1.0);
    assert!(mirrored(first(), ellipse(-3.0, [-0.6, 0.8], 1.0), axis));
    assert!(mirrored(first(), ellipse(-3.0, [0.6, -0.8], 1.0), axis));
    assert!(!mirrored(first(), ellipse(-3.0, [0.6, 0.8], 1.0), axis));
    assert!(!mirrored(first(), ellipse(-3.0, [-0.6, 0.8], 1.5), axis));
}

#[test]
fn a_short_line_does_not_miss_what_lies_far_beyond_its_ends() {
    let rounded = |[u, v]: [f64; 2]| [u, v].map(|value| (value * 256.0).round() / 256.0);
    let at = |along: f64, across: f64| {
        let (sin, cos) = 0.3_f64.sin_cos();
        rounded([along * cos - across * sin, along * sin + across * cos])
    };
    let tolerances = Tolerances::new(1.0 / 128.0, 1.0e-9).expect("tolerances");
    let short = segment(at(0.0, 0.0), at(1.0, 0.0));
    let far = segment(at(300.0, 0.0), at(340.0, 0.0));
    for [first, second] in [[short, far], [far, short]] {
        assert!(holds(first.collinear(second, &tolerances)));
    }
    let point = |along, across| Shape::point(at(along, across));
    assert!(holds(point(300.0, 0.0).meets(short, &tolerances)));
    assert!(!holds(point(1.0, 0.1).meets(short, &tolerances)));
    let mirrored = |first: Shape, second| holds(first.mirrors(second, short, &tolerances));
    assert!(mirrored(point(0.5, 300.0), point(0.5, -300.0)));
    assert!(mirrored(point(300.0, 5.0), point(300.0, -5.0)));
    assert!(!mirrored(point(0.5, 1.0), point(0.5, -1.2)));
    assert!(!mirrored(point(0.5, 1.0), point(0.7, -1.0)));
    let touched = |[u, v]: [f64; 2], radii: [f64; 2]| {
        let ellipse = Shape::ellipse([u, v], [1.0, 0.0], radii);
        holds(short.tangent(ellipse, &tolerances))
    };
    let (sin, cos) = 0.3_f64.sin_cos();
    let support = (100.0 * sin).hypot(50.0 * cos);
    assert!(touched(at(200.0, support), [100.0, 50.0]));
    assert!(touched(at(200.0, 50.0), [50.0, 50.0]));
    assert!(!touched(at(0.5, 1.2), [1.0, 1.0]));
}

#[test]
fn a_point_far_along_a_line_does_not_miss_it_where_the_direction_is_rounded() {
    let long = 1.0 + 1.0e-6;
    let line = unbounded([0.0, 0.0], [0.6 * long, 0.8 * long]);
    let tolerances = tolerances();
    let point = |along: f64, across: f64| {
        Shape::point([0.6 * along - 0.8 * across, 0.8 * along + 0.6 * across])
    };
    assert!(holds(point(4096.0, 0.0).meets(line, &tolerances)));
    let mirrored = |first: Shape, second| holds(first.mirrors(second, line, &tolerances));
    assert!(mirrored(point(4096.0, 2.0), point(4096.0, -2.0)));
    assert!(!mirrored(point(4096.0, 2.0), point(4097.0, -2.0)));
}

#[test]
fn equal_shapes_are_of_one_class_and_size() {
    let line = segment([0.0, 0.0], [3.0, 4.0]);
    let circle = Shape::circle([0.0, 0.0], 5.0, None);
    let ellipse = |minor| Shape::ellipse([0.0, 0.0], [1.0, 0.0], [5.0, minor]);
    let equal = |first, second| measured([first, second], None, StatedRelation::Equal);
    assert!(holds(equal(line, segment([1.0, 1.0], [6.0, 1.0]))));
    assert!(holds(equal(circle, Shape::circle([9.0, 0.0], 5.0, None))));
    assert!(!holds(equal(ellipse(2.0), ellipse(3.0))));
    assert_eq!(equal(line, circle), None);
    assert_eq!(equal(line, unbounded([0.0, 0.0], [1.0, 0.0])), None);
}

#[test]
fn a_distance_is_read_along_its_axis_and_doubled_across_a_centerline() {
    let between = |shapes: [Shape; 2], along: DistanceAxis<Planar>, doubled, value| {
        measured(shapes, value, |between| StatedRelation::Distance {
            between,
            along,
            doubled,
            signed: false,
        })
    };
    let points = [Shape::point([1.0, 1.0]), Shape::point([4.0, 5.0])];
    assert!(holds(between(
        points,
        DistanceAxis::Aligned,
        false,
        Some(5.0)
    )));
    assert!(holds(between(
        points,
        DistanceAxis::Horizontal,
        false,
        Some(3.0)
    )));
    assert!(holds(between(
        points,
        DistanceAxis::Vertical,
        false,
        Some(-4.0)
    )));
    assert_eq!(between(points, DistanceAxis::Aligned, false, None), None);
    let line = [Shape::point([3.0, 2.0]), unbounded([0.0, 0.0], [0.0, 1.0])];
    assert!(holds(between(line, DistanceAxis::Aligned, true, Some(6.0))));
    assert_eq!(
        between(line, DistanceAxis::Horizontal, true, Some(6.0)),
        None
    );
    let crossing = [line[1], segment([0.0, 0.0], [1.0, 1.0])];
    assert_eq!(
        between(crossing, DistanceAxis::Aligned, false, Some(0.0)),
        None
    );
}

#[test]
fn a_distance_is_measured_at_the_stated_side_of_each_circle() {
    use CircleSide::{Center, Far, Near};

    let circle = |u, radius| Shape::circle([u, 0.0], radius, None);
    let agrees = |[a, b]: [Shape; 2], along: DistanceAxis<Planar>, sides, value| {
        let sides = (false, Some(sides));
        a.at_distance(b, Some(&along), sides, value, &tolerances())
            .is_some_and(Residual::holds)
    };
    let apart = [circle(0.0, 2.0), circle(10.0, 3.0)];
    let inside = [circle(0.0, 9.0), circle(1.0, 3.0)];
    let concentric = [circle(0.0, 9.0), circle(0.0, 3.0)];
    for (shapes, sides, value) in [
        (apart, [Center, Center], 10.0),
        (apart, [Near, Near], 5.0),
        (apart, [Far, Far], 15.0),
        (apart, [Near, Far], 11.0),
        (apart, [Far, Near], 9.0),
        (apart, [Center, Far], 13.0),
        (inside, [Near, Far], 5.0),
        (inside, [Near, Near], 11.0),
        (concentric, [Near, Near], 6.0),
        (concentric, [Far, Far], 6.0),
        (concentric, [Center, Near], 3.0),
    ] {
        for along in [DistanceAxis::Aligned, DistanceAxis::Horizontal] {
            assert!(agrees(shapes, along, sides, value), "{sides:?}");
        }
    }
    assert!(!agrees(apart, DistanceAxis::Aligned, [Near, Near], 10.0));
    let line = unbounded([0.0, 0.0], [0.0, 1.0]);
    for (shapes, sides, value) in [
        ([apart[1], line], [Near, Center], 7.0),
        ([line, apart[1]], [Center, Far], 13.0),
        ([inside[1], line], [Near, Center], 2.0),
    ] {
        assert!(agrees(shapes, DistanceAxis::Aligned, sides, value));
    }
    assert!(!agrees(
        [line, line],
        DistanceAxis::Aligned,
        [Near, Near],
        0.0
    ));
}

#[test]
fn an_angle_agrees_with_each_sector_of_two_lines() {
    let lines = [
        segment([0.0, 0.0], [2.0, 0.0]),
        segment([0.0, 0.0], [FRAC_PI_3.cos(), FRAC_PI_3.sin()]),
    ];
    let angle = |value| holds(measured(lines, Some(value), StatedRelation::Angle));
    for sector in [FRAC_PI_3, 2.0 * FRAC_PI_3, 4.0 * FRAC_PI_3, -FRAC_PI_3] {
        assert!(angle(sector), "{sector}");
    }
    assert!(!angle(FRAC_PI_2));
    let to_axis = measured([lines[0]], Some(FRAC_PI_2), |[line]| {
        StatedRelation::AngleToAxis(line, PrincipalEntity::YAxis)
    });
    assert!(holds(to_axis));
}

#[test]
fn a_radial_value_holds_on_each_curve_and_a_length_on_its_line() {
    let circles = |second| {
        let circles = [
            Shape::circle([0.0, 0.0], 2.0, None),
            Shape::circle([9.0, 0.0], second, None),
        ];
        measured(circles, Some(4.0), |[(a, _), (b, _)]| {
            StatedRelation::Radial {
                of: vec![a, b],
                measure: RadialMeasure::Diameter,
            }
        })
    };
    assert!(holds(circles(2.0)));
    assert_eq!(circles(3.0).map(Residual::off), Some(2.0));
    let length = |value| {
        let line = [segment([0.0, 0.0], [3.0, 4.0])];
        measured(line, Some(value), |[(of, _)]| StatedRelation::Length(of))
    };
    assert!(holds(length(5.0)));
    assert!(!holds(length(10.0)));
}

#[test]
fn a_point_of_a_curve_is_asked_for_by_its_role() {
    let (line, circle) = (entity("line"), entity("circle"));
    let relation = StatedRelation::<Planar>::Coincident(vec![
        (&line, Some(CurvePoint::End)),
        (&circle, Some(CurvePoint::Center)),
    ]);
    let asked = |(id, point): Place<'_, SketchEntityId>| match point? {
        CurvePoint::End if *id == line => Some(Shape::point([4.0, 0.0])),
        CurvePoint::Center if *id == circle => Some(Shape::point([4.0, 1.0])),
        _ => None,
    };
    let residual = relation.residual(asked, None, &tolerances());
    assert_eq!(residual.map(Residual::off), Some(1.0));
}

#[test]
fn lines_of_space_give_their_distance_and_the_sum_of_their_lengths() {
    let at = |x, y, z| Vector3::new(x, y, z);
    let first = Straight::segment(at(0.0, 0.0, 0.0), at(2.0, 0.0, 0.0)).expect("segment");
    let second = Straight::segment(at(2.0, 3.0, 4.0), at(0.0, 3.0, 4.0)).expect("segment");
    assert_eq!(first.apart(second, &tolerances()), Some([5.0, 5.0]));
    assert!(first.spans_meet(second, 0.0));
    let shifted = Straight::segment(at(3.0, 1.0, 0.0), at(5.0, 1.0, 0.0)).expect("segment");
    assert!(!first.spans_meet(shifted, 0.5));
    assert!(first.spans_meet(shifted, 1.0));
    let relation = SketchRelation::<Planar>::Length {
        of: vec![entity("a"), entity("b")],
        value: crate::design::dimension::Dimension::Literal(
            crate::scalar::Length::new(4.0).expect("length"),
        ),
    };
    let shape = |operand: &Operand<Planar>| {
        let first_entity = *operand == Operand::Entity(entity("a"));
        Some(Shape::Line(if first_entity { first } else { second }))
    };
    let of = |value| relation.residual(shape, Some(value), &tolerances());
    assert!(holds(of(4.0)));
    assert_eq!(of(5.0).map(Residual::off), Some(1.0));
}

#[test]
fn non_symmetric_arc_sweeps_do_not_mirror() {
    let axis = unbounded([0.0, 0.0], [0.0, 1.0]);
    let first = Shape::circle([-2.0, 0.0], 1.0, Some([0.0, FRAC_PI_2]));
    let same_sweep = Shape::circle([2.0, 0.0], 1.0, Some([0.0, FRAC_PI_2]));
    let mirrored_sweep = Shape::circle([2.0, 0.0], 1.0, Some([FRAC_PI_2, std::f64::consts::PI]));
    assert!(
        !holds(first.mirrors(same_sweep, axis, &tolerances())),
        "arcs sweeping [0, pi/2] on both sides do not mirror across x=0"
    );
    assert!(
        holds(first.mirrors(mirrored_sweep, axis, &tolerances())),
        "arcs sweeping [0, pi/2] and [pi/2, pi] mirror across x=0"
    );
}

#[test]
fn line_symmetry_checks_reflected_endpoints() {
    let axis = unbounded([0.0, 0.0], [0.0, 1.0]);
    let first = segment([-2.0, 0.0], [-1.0, 3.0]);
    let mirror = segment([2.0, 0.0], [1.0, 3.0]);
    let mirror_swapped = segment([1.0, 3.0], [2.0, 0.0]);
    let wrong = segment([2.0, 0.0], [3.0, 3.0]);
    assert!(holds(first.mirrors(mirror, axis, &tolerances())));
    assert!(holds(first.mirrors(mirror_swapped, axis, &tolerances())));
    assert!(!holds(first.mirrors(wrong, axis, &tolerances())));
}

#[test]
fn sketch_relation_residual_resolves_frame_operand_itself() {
    let relation = SketchRelation::<Planar>::Angle {
        between: AngleOperands::Between([
            Operand::Entity(entity("a")),
            Operand::Frame(PrincipalEntity::YAxis),
        ]),
        sector: None,
        value: crate::design::dimension::Dimension::Literal(
            crate::scalar::Angle::new(FRAC_PI_2).expect("angle"),
        ),
    };
    let line = segment([0.0, 0.0], [2.0, 0.0]);
    let caller_shape = |operand: &Operand<Planar>| match operand {
        Operand::Entity(_) => Some(line),
        Operand::Frame(_) => Some(line),
        Operand::Model(_) => None,
    };
    assert!(holds(relation.residual(
        caller_shape,
        Some(FRAC_PI_2),
        &tolerances()
    )));
}

/// Positions within a micrometre.
struct Ends;

impl Tolerance for Ends {
    fn length(&self, _: f64) -> f64 {
        1.0e-6
    }

    fn angle(&self, spread: f64) -> f64 {
        1.0e-6 * spread
    }
}

#[test]
fn a_segment_shorter_than_the_tolerance_takes_no_point_beyond_its_ends() {
    let short = segment([0.0, 0.0], [5.0e-7, 0.0]);
    assert!(holds(Shape::point([1.0e-6, 0.0]).meets(short, &Ends)));
    assert!(!holds(Shape::point([10.0, 0.0]).meets(short, &Ends)));
}
