// SPDX-License-Identifier: Apache-2.0

use super::{NurbsChart, Placement};
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::Point3;

fn bipyramid(gap: f64, cap_open: bool) -> NurbsSurface {
    let h = 3.0_f64.sqrt();
    let mut poles = vec![
        vec![Point3::new(0.0, 0.0, 3.0); 4],
        vec![
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(-1.0, h, 0.0),
            Point3::new(-1.0, -h, 0.0),
            Point3::new(2.0 + gap, 0.0, 0.0),
        ],
        vec![Point3::new(0.0, 0.0, -3.0); 4],
    ];
    if cap_open {
        poles[0][1].x = 1.0;
    }
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0], false),
        NurbsSurfaceLanes::new(poles, None),
        false,
    )
    .unwrap()
}

#[test]
fn clamped_poles_and_a_matching_seam_close_the_domain() {
    let surface = bipyramid(0.0, false);
    let chart = NurbsChart::new(&surface, Placement::identity()).unwrap();
    assert!(chart.closed_domain(0.0));
}

#[test]
fn an_open_seam_or_an_open_cap_keeps_the_domain_open() {
    for surface in [bipyramid(0.125, false), bipyramid(0.0, true)] {
        let chart = NurbsChart::new(&surface, Placement::identity()).unwrap();
        assert!(!chart.closed_domain(1.0e-6));
    }
}

#[test]
fn a_clamped_seam_makes_its_parameter_periodic() {
    let chart_of = |gap| {
        let surface = bipyramid(gap, false);
        NurbsChart::new(&surface, Placement::identity())
            .unwrap()
            .periods
    };
    assert_eq!(chart_of(0.0), [None, Some(3.0)]);
    assert_eq!(chart_of(0.125), [None, None]);
}

#[test]
fn a_parameter_past_a_seam_moves_into_the_knot_domain() {
    let surface = bipyramid(0.0, false);
    let chart = NurbsChart::new(&surface, Placement::identity()).unwrap();
    assert_eq!(chart.in_domain([1.0, 3.5]), [1.0, 0.5]);
    assert_eq!(chart.in_domain([1.0, -0.5]), [1.0, 2.5]);
}

#[test]
fn an_unclamped_closed_nurbs_surface_detects_its_seam() {
    use crate::budget::PassAllowance;
    use crate::context::Eval;
    use crate::test_support::builders::{service_context, Builder};
    use cadmpeg_ir::topology::BodyKind;

    let ring = [
        [2.0, 0.0],
        [0.0, 2.0],
        [-2.0, 0.0],
        [0.0, -2.0],
        [2.0, 0.0],
        [0.0, 2.0],
    ];
    let poles: Vec<Vec<Point3>> = [0.0, 1.0, 2.0]
        .into_iter()
        .map(|z| {
            let r = if z == 1.0 { 1.0 } else { 0.0 };
            ring.iter()
                .map(|&[x, y]| Point3::new(r * x, r * y, z))
                .collect()
        })
        .collect();
    // Uniform degree-2 knots: length = count + degree + 1 = 6 + 2 + 1 = 9, domain [0, 4].
    // Unclamped at both ends, and the surface closes identically at v = 0 and v = 4.
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], false),
        NurbsSurfaceAxis::new(
            2,
            vec![-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            false,
        ),
        NurbsSurfaceLanes::new(poles, None),
        false,
    )
    .unwrap();
    let ir = Builder::new().finish(BodyKind::Sheet);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let ctx = service_context();
    let pass = PassAllowance::new(1 << 20);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &index,
        work: &slice,
    };
    let mut chart = NurbsChart::new(&surface, Placement::identity()).unwrap();
    assert!(!chart.clamped(1));
    chart.detect_seams(&eval).unwrap();
    assert_eq!(chart.periods, [None, Some(4.0)]);
    assert!(chart.closed_domain(1.0e-6));

    let empty_pass = PassAllowance::with_limits(0, 0, 0);
    let empty_slice = empty_pass.face_slice();
    let empty_eval = Eval {
        ctx: &ctx,
        index: &index,
        work: &empty_slice,
    };
    let mut unbudgeted = NurbsChart::new(&surface, Placement::identity()).unwrap();
    let err = unbudgeted.detect_seams(&empty_eval).unwrap_err();
    assert!(
        matches!(
            err,
            crate::failure::MeasureFailure::Unavailable {
                reason: crate::reason::UnavailableReason::EvaluationWorkExhausted,
                ..
            }
        ),
        "got {err:?}"
    );
}
