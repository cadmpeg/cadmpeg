use super::*;
use crate::resolved_features::sweeps::tests::sketch;

const EPS_TEST: f64 = 1.0e-12;

#[test]
fn planar_path_orders_the_lines_and_arc_by_their_endpoints() {
    let lane = sketch(false);
    let read = planar(&lane, "source", None).unwrap();
    assert!(!read.orientation_assumed);
    let curves = &read.curves;
    assert_eq!(curves.len(), 3);
    assert_eq!(curves[0].ends.unwrap()[0], Point3::new(0.0, 0.0, 0.0));
    assert_eq!(curves[2].ends.unwrap()[1], Point3::new(18.0, 22.0, 0.0));
    assert!(
        matches!(curves[1].geometry.definition(), SketchGeometryDefinition::Arc { radius, .. } if (radius.get() - 6.0).abs() < EPS_TEST)
    );
    assert!(
        curves[0].ends.unwrap()[1]
            .vector_from(curves[1].ends.unwrap()[0])
            .norm()
            <= PATH_JOIN_TOLERANCE_MM
    );
    assert!(
        curves[1].ends.unwrap()[1]
            .vector_from(curves[2].ends.unwrap()[0])
            .norm()
            <= PATH_JOIN_TOLERANCE_MM
    );
}

fn line(start: [f64; 2], end: [f64; 2]) -> SketchGeometry {
    use cadmpeg_ir::scalar::FinitePoint2;
    let point = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
    SketchGeometry::from_parts(SketchGeometryDefinition::Line {
        start: point(start),
        end: point(end),
    })
    .unwrap()
}

fn arc(center: [f64; 2], radius: f64, start: f64, end: f64) -> SketchGeometry {
    use cadmpeg_ir::scalar::FinitePoint2;
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    SketchGeometry::from_parts(SketchGeometryDefinition::Arc {
        center: FinitePoint2::new(Point2::new(center[0], center[1])).unwrap(),
        radius: PositiveLength::new(radius).unwrap(),
        start_angle: Angle::new(start).unwrap(),
        end_angle: Angle::new(end).unwrap(),
    })
    .unwrap()
}

#[test]
fn a_curve_that_moves_by_more_than_the_tolerance_is_another_curve() {
    assert!(!same_curve(
        &line([0.0, 0.0], [30.0, 0.0]),
        &line([0.0, 0.0], [30.001, 0.0])
    ));
    assert!(!same_curve(
        &line([0.0, 0.0], [30.0, 0.0]),
        &line([30.0, 0.0], [0.0, 0.0])
    ));
    let quarter = arc([0.0, 0.0], 10.0, 0.0, std::f64::consts::FRAC_PI_2);
    assert!(!same_curve(
        &quarter,
        &arc([0.0, 0.0], 10.0, 0.0, std::f64::consts::FRAC_PI_2 + 1.0e-3)
    ));
    assert!(!same_curve(
        &quarter,
        &arc([0.0, 0.0], 10.001, 0.0, std::f64::consts::FRAC_PI_2)
    ));
    assert!(!same_curve(&quarter, &line([0.0, 0.0], [10.0, 0.0])));
    let round = full_circle([0.0, 0.0], 10.0);
    assert!(same_curve(&round, &round));
    assert!(!same_curve(&round, &full_circle([0.0, 0.0], 10.001)));
    assert!(!same_curve(&round, &quarter));
}

fn full_circle(center: [f64; 2], radius: f64) -> SketchGeometry {
    use cadmpeg_ir::scalar::{Length, PositiveLength};
    SketchGeometry::try_from(SketchGeometryDefinition::Circle {
        center: Point2::new(center[0], center[1]),
        radius: Length::from(PositiveLength::new(radius).unwrap()),
    })
    .unwrap()
}

fn placed(offset: usize, start: [f64; 2], end: [f64; 2]) -> Curve<SketchGeometry> {
    Curve {
        offset,
        native: format!("curve-{offset}"),
        geometry: line(start, end),
        ends: Some([start, end].map(|[u, v]| Point3::new(u, v, 0.0))),
        assumed: None,
    }
}

#[test]
fn a_path_that_meets_itself_has_no_order() {
    let run = |points: &[[f64; 2]]| {
        ordered(
            points
                .windows(2)
                .enumerate()
                .map(|(offset, ends)| placed(offset, ends[0], ends[1]))
                .collect(),
            |_| true,
        )
    };
    let [a, b, c, d] = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 1.0]];
    assert!(run(&[a, b, c, d]).is_some());
    assert!(run(&[a, b, c, b]).is_none());
    assert!(run(&[a, b, c, d, b]).is_none());
}

#[test]
fn curves_that_part_by_less_than_the_join_make_a_path() {
    let gap = 5.0e-7;
    let first = placed(0, [0.0, 0.0], [1.0, 0.0]);
    let next = placed(1, [1.0 + gap, 0.0], [2.0, 0.0]);
    assert!(ordered(vec![first, next], |_| true).is_some());
}

#[test]
fn a_closed_spline_is_a_path() {
    let curve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        [[0.0, 0.0], [4.0, 0.0], [0.0, 4.0], [0.0, 0.0]]
            .map(|[u, v]| Point2::new(u, v))
            .to_vec(),
        None,
        false,
    )
    .unwrap();
    let spline = Curve {
        geometry: SketchGeometry::nurbs(curve),
        ends: Some([Point3::new(0.0, 0.0, 0.0); 2]),
        ..placed(0, [0.0, 0.0], [1.0, 0.0])
    };
    let read = ordered(vec![spline], |_| false).unwrap();
    assert_eq!(read.curves.len(), 1);
    assert!(read.orientation_assumed);
}
