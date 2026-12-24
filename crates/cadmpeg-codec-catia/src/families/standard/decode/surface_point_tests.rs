// SPDX-License-Identifier: Apache-2.0
//! Points on and off the spline surfaces of the standard family.

use super::{point_on_nurbs_surface, NURBS_SURFACE_MEMBERSHIP_TOLERANCE};
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::Point3;

fn holds(surface: &NurbsSurface, point: Point3) -> bool {
    crate::test_support::with_service_context(|ctx| {
        point_on_nurbs_surface(ctx, point, surface).expect("one point search fits")
    })
}

fn point_at(surface: &NurbsSurface, u: f64, v: f64) -> Point3 {
    crate::test_support::with_service_context(|ctx| {
        cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, surface, u, v)
            .expect("surface point")
            .get()
    })
}

/// A sheet over the `[x, z]` profile poles, extruded from y = 0 to y = 1.
fn extruded(
    degree: u32,
    knots: Vec<f64>,
    profile: &[[f64; 2]],
    weights: Option<&[f64]>,
) -> NurbsSurface {
    let rows = profile
        .iter()
        .map(|&[x, z]| vec![Point3::new(x, 0.0, z), Point3::new(x, 1.0, z)])
        .collect();
    let weights = weights.map(|weights| weights.iter().map(|&weight| vec![weight; 2]).collect());
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(degree, knots, false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(rows, weights),
        false,
    )
    .expect("extruded profile")
}

#[test]
fn a_rational_arch_holds_only_its_own_points() {
    let arch = extruded(
        2,
        vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
        &[[0.0, 0.0], [1.0, 2.0], [2.0, 2.0], [3.0, 0.0]],
        Some(&[1.0, 2.0, 1.0, 1.0]),
    );
    for u in [0.0, 0.1, 0.25, 0.5, 0.75, 1.0] {
        for v in [0.0, 0.4, 1.0] {
            let on = point_at(&arch, u, v);
            assert!(holds(&arch, on), "{u} {v}");
            assert!(
                !holds(&arch, Point3::new(on.x, on.y, on.z - 0.25)),
                "{u} {v}"
            );
        }
    }
    // Inside the box of the poles, below the arch.
    assert!(!holds(&arch, Point3::new(1.5, 0.5, 0.2)));
}

#[test]
fn the_tolerance_decides_a_point_beside_a_sheet() {
    // The upright part of the sheet keeps the box of the poles open above it.
    let sheet = extruded(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
        &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
        None,
    );
    for (factor, expected) in [
        (0.0, true),
        (0.5, true),
        (0.999, true),
        (1.001, false),
        (2.0, false),
    ] {
        let beside = Point3::new(0.3, 0.7, factor * NURBS_SURFACE_MEMBERSHIP_TOLERANCE);
        assert_eq!(holds(&sheet, beside), expected, "{factor}");
    }
}

#[test]
fn a_point_within_the_rounding_of_its_coordinates_lies_on_a_sheet() {
    // 2^-6 is one unit in the last place of 1e14.
    for (height, above, expected) in [
        (1.0e10, 0.015_625, false),
        (1.0e14, 0.015_625, true),
        (1.0e14, 10.0, false),
    ] {
        let sheet = extruded(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            &[[0.0, height], [1.0, height]],
            None,
        );
        let point = Point3::new(0.3, 0.7, height + above);
        assert_eq!(holds(&sheet, point), expected, "{height} {above}");
    }
}

#[test]
fn a_chart_with_unequal_scales_holds_its_points() {
    let sheet = extruded(
        1,
        vec![0.0, 0.0, 1e-10, 1e-10],
        &[[0.0, 0.0], [1.0, 0.0]],
        None,
    );
    assert!(holds(&sheet, Point3::new(0.3, 0.4, 0.0)));
}

/// A sheet over the poles `(u, v)`, with every second row of `u` raised by one.
fn ridged(degree: u8, u_poles: u16, v_poles: u16) -> NurbsSurface {
    let axis = |poles: u16| {
        let spans = poles - u16::from(degree);
        let clamp = usize::from(degree);
        let knots = std::iter::repeat_n(0, clamp)
            .chain(0..=spans)
            .chain(std::iter::repeat_n(spans, clamp));
        NurbsSurfaceAxis::new(
            u32::from(degree),
            knots.map(f64::from).collect::<Vec<_>>(),
            false,
        )
    };
    let row = |u: u16| {
        (0..v_poles)
            .map(|v| Point3::new(f64::from(u), f64::from(v), f64::from(u % 2)))
            .collect()
    };
    NurbsSurface::from_lanes(
        axis(u_poles),
        axis(v_poles),
        NurbsSurfaceLanes::new((0..u_poles).map(row).collect(), None),
        false,
    )
    .expect("ridged sheet")
}

#[test]
fn a_ridged_sheet_holds_only_its_own_points() {
    let sheet = ridged(2, 10, 5);
    for u in 0..=16_u8 {
        for v in 0..=6_u8 {
            let on = point_at(&sheet, f64::from(u) / 2.0, f64::from(v) / 2.0);
            assert!(holds(&sheet, on), "{u} {v}");
            assert!(
                !holds(&sheet, Point3::new(on.x, on.y, on.z + 0.05)),
                "{u} {v}"
            );
        }
    }
}

#[test]
fn a_large_ridged_sheet_does_not_hold_a_point_above_it() {
    let sheet = ridged(1, 257, 257);
    assert!(holds(&sheet, Point3::new(0.5, 0.5, 0.5)));
    assert!(!holds(&sheet, Point3::new(0.5, 0.5, 0.9)));
}

#[test]
fn a_sheet_without_finite_derivatives_holds_its_corner() {
    let sheet = extruded(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        &[[f64::MAX, 0.0], [-f64::MAX, 0.0]],
        None,
    );
    assert!(holds(&sheet, Point3::new(f64::MAX, 0.0, 0.0)));
}

/// Two long flanks turn back beside a wall whose knot span is narrow. The
/// poles nearest to the middle of the wall belong to the flanks, and no local
/// search from a flank reaches the wall.
#[test]
fn a_point_on_a_wall_in_a_narrow_span_is_found() {
    let flank = |z: f64| (0..15_u8).map(move |step| [13.0 + f64::from(step), z]);
    let mut profile: Vec<[f64; 2]> = flank(45.0).rev().collect();
    profile.extend([[10.0, 0.0], [10.0, 100.0]]);
    profile.extend(flank(55.0));
    let mut knots = vec![0.0];
    let mut at = 0.0;
    for pair in profile.windows(2) {
        knots.push(at);
        at += if pair[0][0] == pair[1][0] { 1e-3 } else { 1.0 };
    }
    knots.extend([at, at]);
    let sheet = extruded(1, knots, &profile, None);
    assert!(holds(&sheet, Point3::new(10.0, 0.5, 50.0)));
    assert!(!holds(&sheet, Point3::new(10.0 - 0.01, 0.5, 50.0)));
    assert!(!holds(&sheet, Point3::new(10.0 + 0.01, 0.5, 50.0)));
}
