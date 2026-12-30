// SPDX-License-Identifier: Apache-2.0

use crate::loss::CreoLossCode;
use crate::test_support::{build_prt, decode_prt, spline_rows::body};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

#[test]
fn complete_spline_transfer_charges_only_inherited_extents_once() {
    let parameters = [0.0, 1.0];
    for (stated, declared) in [([false; 6], 3), ([true; 6], 3), ([false; 6], 4)] {
        let mut payload = b"srf_array\0\xf8".to_vec();
        payload.push(declared);
        for (id, named, stated) in [
            (7_u8, true, [true; 6]),
            (8, false, stated),
            (9, false, [true; 6]),
        ] {
            payload.extend([id, 0x28, 4, 1, 0, 0]);
            payload.extend(body(named, stated, &parameters, &parameters));
        }
        payload.extend(b"crv_array\0\xf3\xf8\0");
        let data = build_prt("spline-rows", &[("ND:0:VisibGeom:0", payload)]);
        let result = decode_prt(&data);
        for id in [7, 8, 9] {
            let id = format!("creo:visibgeom:surface#{id}");
            let surface = result
                .ir()
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id.as_str() == id)
                .expect("complete spline transfer");
            assert!(matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ));
        }
        let code = CreoLossCode::SplineRowExtentsAssumed.kind();
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == code)
                .count(),
            usize::from(!stated.into_iter().all(|stated| stated))
        );
    }
}

#[test]
fn mixed_derivative_corners_reproduce_an_asymmetric_bicubic_patch() {
    const EPS_PATCH: f64 = 1.0e-9;
    let values = [0.0, 1.0];
    let point = |u: f64, v: f64| [u, v, (u + 0.5).powi(2) * (v + 0.5).powi(3) / 8.0];
    let du = |u: f64, v: f64| [1.0, 0.0, (u + 0.5) * (v + 0.5).powi(3) / 4.0];
    let dv = |u: f64, v: f64| [0.0, 1.0, 3.0 * (u + 0.5).powi(2) * (v + 0.5).powi(2) / 8.0];
    let mixed = |u: f64, v: f64| [0.0, 0.0, 3.0 * (u + 0.5) * (v + 0.5).powi(2) / 4.0];
    let points = values
        .iter()
        .flat_map(|u| values.iter().flat_map(move |v| point(*u, *v)))
        .collect();
    let u_derivatives = values
        .iter()
        .flat_map(|u| values.iter().flat_map(move |v| du(*u, *v)))
        .collect();
    let v_derivatives = values
        .iter()
        .flat_map(|v| values.iter().flat_map(move |u| dv(*u, *v)))
        .collect();
    let mixed = values
        .iter()
        .flat_map(|u| values.iter().flat_map(move |v| mixed(*u, *v)))
        .collect();
    let body = crate::test_support::spline_rows::body_with_arrays(
        true,
        [true; 6],
        [
            points,
            u_derivatives,
            v_derivatives,
            mixed,
            values.to_vec(),
            values.to_vec(),
        ],
    );
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend([7, 0x28, 4, 1, 0, 0]);
    payload.extend(body);
    payload.extend(b"crv_array\0\xf3\xf8\0");
    let data = build_prt("bicubic-spline", &[("ND:0:VisibGeom:0", payload)]);
    let result = decode_prt(&data);
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id.as_str() == "creo:visibgeom:surface#7")
        .expect("bicubic patch");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = &surface.geometry else {
        panic!("NURBS patch");
    };
    let bernstein = |t: f64| {
        [
            (1.0 - t).powi(3),
            3.0 * t * (1.0 - t).powi(2),
            3.0 * t * t * (1.0 - t),
            t.powi(3),
        ]
    };
    for u in [0.2, 0.5, 0.8] {
        for v in [0.2, 0.5, 0.8] {
            let mut actual = [0.0; 3];
            for (i, a) in bernstein(u).into_iter().enumerate() {
                for (j, b) in bernstein(v).into_iter().enumerate() {
                    let pole = nurbs.pole(i, j).expect("bicubic pole");
                    for (sum, coordinate) in actual.iter_mut().zip([pole.x, pole.y, pole.z]) {
                        *sum += a * b * coordinate;
                    }
                }
            }
            assert!(actual
                .into_iter()
                .zip(point(u, v))
                .all(|(a, b)| (a - b).abs() < EPS_PATCH));
        }
    }
}

#[test]
fn complete_reader_refusal_does_not_fall_through_to_prototype_replay() {
    let parameters = [0.0, 1.0];
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    for (id, named) in [(7_u8, true), (8, false)] {
        let mut bytes = body(named, [true; 6], &parameters, &parameters);
        let upper_x = 7_usize.checked_mul(9).expect("envelope slot");
        let end = upper_x.checked_add(9).expect("scalar end");
        bytes
            .get_mut(upper_x..end)
            .expect("x upper bound")
            .copy_from_slice(&[0xed, 0, 0, 0, 0, 0, 0, 0, 0]);
        payload.extend([id, 0x28, 4, 1, 0, 0]);
        payload.extend(bytes);
    }
    payload.extend(b"crv_array\0\xf3\xf8\0");
    let result = decode_prt(&build_prt(
        "refused-spline",
        &[("ND:0:VisibGeom:0", payload)],
    ));
    for id in [7, 8] {
        let id = format!("creo:visibgeom:surface#{id}");
        assert!(!result
            .ir()
            .geometry
            .surfaces
            .iter()
            .any(|s| s.id.as_str() == id
                && matches!(
                    s.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
                )));
    }
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::SplineRowExtentsAssumed.kind()));
}
