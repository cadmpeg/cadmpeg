// SPDX-License-Identifier: Apache-2.0
//! The closed loops of curves that share end records.

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::UnitVector2;

use super::super::build_profiles;
use super::{finite_point, test_entity, test_line};

#[test]
fn lines_sharing_one_endpoint_form_one_component_and_no_profile() {
    const LINES: u32 = 1 << 14;
    let lines = (0..LINES)
        .map(|ordinal| {
            let mut line = test_entity(
                ordinal,
                PlanarCurve::Line {
                    start: finite_point(0.0, 0.0),
                    end: finite_point(1.0, f64::from(ordinal)),
                },
            );
            line.endpoint_refs = vec!["hub".to_owned(), format!("tip-{ordinal}")];
            line
        })
        .collect::<Vec<_>>();
    let entities = lines.iter().collect::<Vec<_>>();
    assert!(build_profiles(&entities).is_empty());
}

/// The loops of curves whose end records are named, each curve by its
/// position and whether the loop reverses it.
fn loops_of(curves: &[(PlanarCurve, [&str; 2])]) -> Vec<Vec<(usize, bool)>> {
    let entities = (0_u32..)
        .zip(curves)
        .map(|(ordinal, (curve, ends))| {
            let mut entity = test_entity(ordinal, curve.clone());
            entity.endpoint_refs = ends.map(str::to_owned).to_vec();
            entity
        })
        .collect::<Vec<_>>();
    build_profiles(&entities.iter().collect::<Vec<_>>())
        .iter()
        .map(|profile| {
            profile
                .iter()
                .map(|usage| {
                    let at = entities.iter().position(|entity| entity.id == usage.entity);
                    (at.expect("a curve of the sketch"), usage.reversed)
                })
                .collect()
        })
        .collect()
}

fn test_ellipse_arc() -> PlanarCurve {
    PlanarCurve::Ellipse {
        center: finite_point(0.0, 0.0),
        major: UnitVector2::new([1.0, 0.0]).expect("axis"),
        radii: [2.0, 1.0].map(|radius| PositiveLength::new(radius).expect("radius")),
        range: Some([0.0, std::f64::consts::PI].map(|angle| Angle::new(angle).expect("angle"))),
    }
}

fn test_open_spline() -> PlanarCurve {
    let poles = [(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)];
    PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            poles.map(|(u, v)| Point2::new(u, v)).to_vec(),
            None,
            false,
        )
        .expect("spline"),
    )
}

#[test]
fn an_ellipse_piece_or_a_spline_and_its_chord_form_a_profile_loop() {
    for bent in [test_ellipse_arc(), test_open_spline()] {
        assert_eq!(
            loops_of(&[(test_line(), ["a", "b"]), (bent, ["a", "b"])]),
            [[(0, false), (1, true)]]
        );
    }
    assert!(loops_of(&[(test_line(), ["a", "b"]), (test_line(), ["b", "a"])]).is_empty());
}

#[test]
fn a_curve_with_a_free_end_leaves_the_loop_that_it_hangs_on() {
    let square = [["a", "b"], ["c", "b"], ["c", "d"], ["d", "a"], ["a", "x"]];
    assert_eq!(
        loops_of(&square.map(|ends| (test_line(), ends))),
        [[(0, false), (1, true), (2, false), (3, false)]]
    );
    let divided = [["a", "b"], ["b", "c"], ["c", "d"], ["d", "a"], ["a", "c"]];
    assert!(loops_of(&divided.map(|ends| (test_line(), ends))).is_empty());
}
