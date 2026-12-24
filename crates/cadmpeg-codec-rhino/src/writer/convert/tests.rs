// SPDX-License-Identifier: Apache-2.0
//! The closed trim loops of a face lie within one period of its other trims.

use cadmpeg_ir::math::Point3;

/// A stated spline from `from` to `to` in the surface parameters.
fn segment(from: [f64; 2], to: [f64; 2]) -> super::CoedgePcurve {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::math::Point2;
    let length = (to[0] - from[0]).hypot(to[1] - from[1]);
    let line = PcurveGeometry::Line(
        LinePcurve::try_new(
            Point2::new(from[0], from[1]),
            Point2::new((to[0] - from[0]) / length, (to[1] - from[1]) / length),
        )
        .expect("a line pcurve"),
    );
    let spline = super::super::exact::pcurve_spline(&line, [0.0, length]).expect("a line spline");
    super::CoedgePcurve {
        id: format!("test:model:pcurve#{from:?}-{to:?}"),
        form: super::PcurveForm::Stated(spline),
        directed: true,
    }
}

fn splines(trims: &[([f64; 2], [f64; 2])]) -> Vec<super::HomogeneousSpline> {
    trims
        .iter()
        .map(|&(from, to)| match segment(from, to).form {
            super::PcurveForm::Stated(spline) => spline,
            super::PcurveForm::AsIs | super::PcurveForm::Patch(_) => panic!("unexpected branch"),
        })
        .collect()
}

/// A full-turn loop closed over `[-2π, 0]` moves one period up to hold an
/// inner loop over `[1, 1.5]`, and stays out where the inner loop over
/// `[-1, 1.5]` leaves no period that holds both.
#[test]
fn closed_loops_move_by_whole_periods_into_the_face() {
    use std::f64::consts::TAU;
    let periods = [Some(TAU), None];
    let closed = || {
        splines(&[
            ([0.0, 0.0], [0.0, 30.0]),
            ([0.0, 30.0], [-TAU, 30.0]),
            ([-TAU, 30.0], [-TAU, 0.0]),
            ([-TAU, 0.0], [0.0, 0.0]),
        ])
    };
    for (inner, held) in [(1.0, true), (-1.0, false)] {
        let mut pcurves = (0..4)
            .map(|index| (format!("outer-{index}"), None))
            .collect::<Vec<_>>();
        for (index, (from, to)) in [
            ([inner, 10.0], [inner, 20.0]),
            ([inner, 20.0], [1.5, 20.0]),
            ([1.5, 20.0], [1.5, 10.0]),
            ([1.5, 10.0], [inner, 10.0]),
        ]
        .into_iter()
        .enumerate()
        {
            pcurves.push((format!("inner-{index}"), Some(segment(from, to))));
        }
        let placed = super::place_closed_loops(&pcurves, vec![(0..4, closed())], periods);
        assert_eq!(placed.is_some(), held, "inner loop from u = {inner}");
        if let Some(placed) = placed {
            let bounds = super::parameter_bounds(&placed[0].1).expect("bounds");
            assert!(
                (bounds[0][0] - 0.0).abs() <= 1e-12 && (bounds[0][1] - TAU).abs() <= 1e-12,
                "{bounds:?}"
            );
        }
    }
}

/// A closed loop is kept only where its span fits the bound of a written
/// periodic patch: one period times `1 + 1e-12`.
#[test]
fn closed_loops_span_at_most_the_patch_bound() {
    use std::f64::consts::TAU;
    for (width, held) in [(TAU, true), (TAU + 1e-9, false)] {
        let closed = splines(&[
            ([0.0, 0.0], [0.0, 30.0]),
            ([0.0, 30.0], [width, 30.0]),
            ([width, 30.0], [width, 0.0]),
            ([width, 0.0], [0.0, 0.0]),
        ]);
        let pcurves = (0..4)
            .map(|index| (format!("loop-{index}"), None))
            .collect::<Vec<_>>();
        let placed = super::place_closed_loops(&pcurves, vec![(0..4, closed)], [Some(TAU), None]);
        assert_eq!(placed.is_some(), held, "loop of width {width}");
    }
}
