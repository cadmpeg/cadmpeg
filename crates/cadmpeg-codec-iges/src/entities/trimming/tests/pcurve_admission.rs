// SPDX-License-Identifier: Apache-2.0

use super::super::restricted_pcurve_spans;
use super::{decode, reported_count, IgesLossCode};
use crate::test_support::test_owned::{owned_test_file_with_global, OwnedTestEntity};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;

fn unit_interval_quadratic(count: u32) -> PcurveNurbs {
    let mut knots = vec![0.0; 3];
    knots.extend((1..count - 2).map(f64::from));
    knots.extend([f64::from(count - 2); 3]);
    let points = (0..count)
        .map(|index| Point2::new(f64::from(index), 0.0))
        .collect();
    PcurveNurbs::from_lanes(2, knots, points, None, false).unwrap()
}

#[test]
fn pcurve_spans_of_a_long_pcurve_insert_each_knot_near_its_span() {
    let count = 1_u32 << 17;
    let spans =
        restricted_pcurve_spans(&unit_interval_quadratic(count), [0.0, f64::from(count - 2)])
            .unwrap();
    assert_eq!(spans.len(), usize::try_from(count - 2).unwrap());
    assert_eq!(
        spans[1].controls,
        [
            [1.5, 0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
            [2.5, 0.0, 0.0, 1.0]
        ]
    );
}

#[test]
fn a_pcurve_has_no_spans_over_an_empty_reversed_or_outside_range() {
    let nurbs = PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
        vec![
            Point2::new(0.0, 0.5),
            Point2::new(3.0, 0.9),
            Point2::new(3.0, 0.1),
        ],
        None,
        false,
    )
    .unwrap();
    for range in [
        [0.5, 0.5],
        [0.75, 0.25],
        [-0.5, 0.5],
        [0.5, 1.5],
        [1.5, 1.5],
        [f64::NAN, 0.5],
    ] {
        assert!(
            restricted_pcurve_spans(&nurbs, range).is_none(),
            "{range:?}"
        );
    }
    assert_eq!(
        restricted_pcurve_spans(&nurbs, [0.5, 1.0]).unwrap().len(),
        1
    );
}

#[test]
fn a_pcurve_with_a_weight_that_is_not_positive_has_no_spans() {
    let nurbs = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        Some(vec![1.0, -1.0]),
        false,
    )
    .unwrap();
    assert!(restricted_pcurve_spans(&nurbs, [0.0, 0.25]).is_none());
}

fn build_swapped_normalized_revolution_file(interior_offset: f64) -> Vec<u8> {
    let sweep = std::f64::consts::FRAC_PI_2;
    let radius = 10.0_f64;
    let height = 20.0_f64;
    let global = b"1H,,1H;,1H ,1H ,1H ,1H ,32,38,6,308,15,1H ,1.0,2,2HMM,1,1.0,15H20260101.000000,1.0E-4,100.0,1H ,1H ,11,0,15H20260101.000000;";
    // Model-space point on revolution of line (r=10, z=0) -> (r=10, z=20) about Z axis.
    let rev_point = |s: f64, theta: f64| -> [f64; 3] {
        [radius * theta.cos(), radius * theta.sin(), height * s]
    };
    let line_pd = |a: [f64; 3], b: [f64; 3]| -> String {
        format!(
            "110,{:.15},{:.15},{:.15},{:.15},{:.15},{:.15};",
            a[0], a[1], a[2], b[0], b[1], b[2]
        )
    };
    let rational_arc_pd = |p0: [f64; 3], pm: [f64; 3], p2: [f64; 3], w: f64| -> String {
        format!(
            "126,2,2,0,0,0,0,0,0,0,1,1,1,1,{w:.15},1,{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},{:.15},0,1,0,0,0;",
            p0[0], p0[1], p0[2], pm[0], pm[1], pm[2], p2[0], p2[1], p2[2]
        )
    };
    let arc_pd = |s: f64, ta: f64, tb: f64| -> String {
        let tm = 0.5 * (ta + tb);
        let w = (0.5 * (tb - ta)).abs().cos();
        let pm = [radius * tm.cos() / w, radius * tm.sin() / w, height * s];
        rational_arc_pd(rev_point(s, ta), pm, rev_point(s, tb), w)
    };
    // Swapped normalized pcurve: u in [0, 2] maps to [0, sweep], v in [0, 1] maps to [0, 1].
    let pcurve_seg = |ua: f64, va: f64, ub: f64, vb: f64| -> String {
        format!("110,{ua:.15},{va:.15},0.0,{ub:.15},{vb:.15},0.0;")
    };
    let pcurve_bow = |ua: f64, va: f64, ub: f64, vb: f64, bow: f64| -> String {
        let um = 0.5 * (ua + ub);
        let vm = 0.5 * (va + vb) + bow;
        format!(
            "126,2,2,1,0,1,0,0,0,0,1,1,1,1,1,1,{ua:.15},{va:.15},0,{um:.15},{vm:.15},0,{ub:.15},{vb:.15},0,0,1,0,0,1;"
        )
    };
    let (p0_type, p0) = if interior_offset == 0.0 {
        (110, pcurve_seg(0.0, 0.0, 2.0, 0.0))
    } else {
        (126, pcurve_bow(0.0, 0.0, 2.0, 0.0, interior_offset))
    };
    owned_test_file_with_global(
        &[
            // D1: Revolution axis along Z
            OwnedTestEntity::new(110, 0, "AXIS", "00010000", "110,0,0,0,0,0,10;"),
            // D3: Line generatrix at x = radius from z = 0 to z = height
            OwnedTestEntity::new(
                110,
                0,
                "GEN",
                "00010000",
                line_pd([radius, 0.0, 0.0], [radius, 0.0, height]),
            ),
            // D5: Type 120 revolution surface, angle in [0, pi/2]
            OwnedTestEntity::new(
                120,
                0,
                "REV",
                "00010000",
                format!("120,1,3,0.0,{sweep:.15};"),
            ),
            // D7, D9, D11, D13: Swapped normalized parameter-space rectangle [0,2] x [0,1]
            OwnedTestEntity::new(p0_type, 0, "P0", "00010500", p0),
            OwnedTestEntity::new(110, 0, "P1", "00010500", pcurve_seg(2.0, 0.0, 2.0, 1.0)),
            OwnedTestEntity::new(110, 0, "P2", "00010500", pcurve_seg(2.0, 1.0, 0.0, 1.0)),
            OwnedTestEntity::new(110, 0, "P3", "00010500", pcurve_seg(0.0, 1.0, 0.0, 0.0)),
            // D15: Composite parameter curve
            OwnedTestEntity::new(102, 0, "PC", "00010500", "102,4,7,9,11,13;"),
            // D17, D19, D21, D23: Exact model-space boundary curves
            OwnedTestEntity::new(126, 0, "M0", "00010000", arc_pd(0.0, 0.0, sweep)),
            OwnedTestEntity::new(
                110,
                0,
                "M1",
                "00010000",
                line_pd(rev_point(0.0, sweep), rev_point(1.0, sweep)),
            ),
            OwnedTestEntity::new(126, 0, "M2", "00010000", arc_pd(1.0, sweep, 0.0)),
            OwnedTestEntity::new(
                110,
                0,
                "M3",
                "00010000",
                line_pd(rev_point(1.0, 0.0), rev_point(0.0, 0.0)),
            ),
            // D25: Composite model curve
            OwnedTestEntity::new(102, 0, "MC", "00010000", "102,4,17,19,21,23;"),
            // D27: Type 142 curve on surface (PREF=0 either)
            OwnedTestEntity::new(142, 0, "ONS", "00010500", "142,0,5,15,25,0;"),
            // D29: Type 144 trimmed surface
            OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,5,1,0,27;"),
        ],
        global,
    )
}

#[test]
fn decode_recovers_swapped_normalized_angle_pcurve_on_revolution() {
    let result = decode(build_swapped_normalized_revolution_file(0.0));
    assert_eq!(
        result.ir().geometry.faces.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert!(
        !result.ir().geometry.pcurves.is_empty(),
        "expected remapped parameter curves to be retained"
    );
    assert_eq!(
        reported_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ),
        0,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(
        reported_count(result.report(), IgesLossCode::BoundaryPcurveDisagrees),
        0,
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_rejects_swapped_normalized_angle_pcurve_when_interior_disagrees() {
    let result = decode(build_swapped_normalized_revolution_file(0.25));
    assert!(
        reported_count(
            result.report(),
            IgesLossCode::BoundaryPcurveOutsideSupportDomain
        ) > 0,
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn pcurve_coincidence_refines_outside_curved_span_whose_interior_pole_overshoots() {
    use super::super::super::geometry::DeclaredInterval;
    use super::super::pcurve_excess_is_coincident;
    use super::nurbs_pcurve;
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::CadIr;

    let surface_id = SurfaceId::mint("iges:model:surface#D2").expect("surface id");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 100.0, 0.0)],
                        vec![Point3::new(100.0, 0.0, 0.0), Point3::new(100.0, 100.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .expect("bilinear surface"),
        )),
    ));
    let bounds = Some([
        Some(DeclaredInterval::around(0.0, 0.0)),
        Some(DeclaredInterval::around(1.0, 0.0)),
        Some(DeclaredInterval::around(0.0, 0.0)),
        Some(DeclaredInterval::around(1.0, 0.0)),
    ]);
    // Quadratic Bézier wholly past v = 1.0:
    //   endpoints: v = 1.0 + 1e-7  (model excess 1e-5 mm < 1e-4 mm)
    //   mid pole:  v = 1.0 + 1.5e-6 (model excess 1.5e-4 mm > 1e-4 mm)
    //   true peak at t = 0.5: v = 1.0 + 0.5*(1e-7) + 0.5*(1.5e-6) = 1.0 + 8e-7 (8e-5 mm < 1e-4 mm)
    let curved_outside = nurbs_pcurve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(0.2, 1.0 + 1.0e-7),
            Point2::new(0.5, 1.0 + 1.5e-6),
            Point2::new(0.8, 1.0 + 1.0e-7),
        ],
    );
    // Same shape with true peak at v = 1.0 + 1.2e-6 (1.2e-4 mm > 1e-4 mm): must reject.
    let truly_outside = nurbs_pcurve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(0.2, 1.0 + 1.0e-7),
            Point2::new(0.5, 1.0 + 2.3e-6),
            Point2::new(0.8, 1.0 + 1.0e-7),
        ],
    );
    let index = ModelIndex::build(&ir);
    crate::test_support::with_service_context(&[], |ctx| {
        assert!(
            pcurve_excess_is_coincident(
                &index,
                &surface_id,
                (&curved_outside, [0.0, 1.0]),
                (bounds, [false, false]),
                1.0e-4,
                ctx,
            )
            .expect("coincidence check"),
            "curved outside span with sub-resolution true peak must be refined and admitted"
        );
        assert!(
            !pcurve_excess_is_coincident(
                &index,
                &surface_id,
                (&truly_outside, [0.0, 1.0]),
                (bounds, [false, false]),
                1.0e-4,
                ctx,
            )
            .expect("coincidence check"),
            "curved outside span with super-resolution true peak must still be rejected"
        );
    });
}
