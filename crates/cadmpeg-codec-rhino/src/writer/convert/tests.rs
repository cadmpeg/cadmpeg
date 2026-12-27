// SPDX-License-Identifier: Apache-2.0
//! The closed trim loops of a face lie within one period of its other trims.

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
        fit_tolerance: None,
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
            let bounds =
                super::parameter_bounds(super::spline_points(&placed[0].1)).expect("bounds");
            assert!(
                (bounds[0][0] - 0.0).abs() <= 1e-12 && (bounds[0][1] - TAU).abs() <= 1e-12,
                "{bounds:?}"
            );
        }
    }
}

#[test]
fn a_copy_of_a_shared_record_has_an_identity_of_its_own() {
    let mut ir = super::super::tests::adjacent_quad_sheet();
    let [shared, user] = [0, 1].map(|face| {
        let face = &ir.geometry.faces[face];
        [face.surface.as_str(), face.id.as_str()].map(str::to_owned)
    });
    let (_, key) = user[1].split_once('#').expect("an identity with a key");
    let taken = super::SurfaceId::mint(format!("{}.on-{key}", shared[0])).expect("an identity");
    ir.geometry.surfaces[1].id = taken;
    ir.geometry.faces[1].surface = ir.geometry.faces[0].surface.clone();
    let origins = super::unshare_carriers(&mut ir);
    let mut ids = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3, "{ids:?}");
    let written = ir.geometry.faces[1].surface.as_str();
    assert_eq!(origins.get(written), Some(&shared[0]));
}
