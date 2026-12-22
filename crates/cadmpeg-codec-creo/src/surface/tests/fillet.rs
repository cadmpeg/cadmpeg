// SPDX-License-Identifier: Apache-2.0

use super::parameter_records;
use crate::surface::{SurfaceBodyBoundary, SurfaceKind};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::eval::decode::nurbs_surface_point;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_test_support::wire;
use std::f64::consts::FRAC_PI_2;
use std::io::Cursor;

fn push_full_scalar(out: &mut Vec<u8>, value: f64) {
    if value == 0.0 && !value.is_sign_negative() {
        out.push(0x18);
    } else if (value - 1.0).abs() == 0.0 {
        out.push(0x0f);
    } else if (value + 1.0).abs() == 0.0 {
        out.push(0x10);
    } else if (value - 0.5).abs() == 0.0 {
        out.push(0x0e);
    } else if (value - 0.25).abs() == 0.0 {
        out.push(0x0d);
    } else {
        out.push(0xed);
        out.extend_from_slice(&value.to_be_bytes());
    }
}

fn push_points(out: &mut Vec<u8>, points: &[[f64; 3]]) {
    for point in points {
        for coord in point {
            push_full_scalar(out, *coord);
        }
    }
}

fn push_positional_spline(
    out: &mut Vec<u8>,
    tan_cond: u8,
    explicit_count: Option<u8>,
    points: &[[f64; 3]],
    tangents: &[[f64; 3]],
    params: &[f64],
) {
    out.extend_from_slice(&[0xf6, 0x0c, 0xe2, 0x01, tan_cond]);
    if let Some(count) = explicit_count {
        out.extend_from_slice(&[0xfc, count]);
    }
    push_points(out, points);
    push_points(out, tangents);
    for parameter in params {
        push_full_scalar(out, *parameter);
    }
}

fn build_synthetic_positional_fillet_row(
    envelope: &[f64; 10],
    envelope_ref: Option<u8>,
    pnt_points: &[[f64; 3]],
    ctr_points: &[[f64; 3]],
    tan_points: &[[f64; 3]],
    params: &[f64],
) -> Vec<u8> {
    let mut row = vec![7, 0x29, 4, 0x01, 0, 0];
    for value in envelope {
        push_full_scalar(&mut row, *value);
    }
    if let Some(backref) = envelope_ref {
        row.extend_from_slice(&[0xf7, backref]);
    }
    row.push(0xe3);
    row.push(0xe3);

    let count = u8::try_from(params.len()).expect("synthetic count fits u8");
    let edge_end_tangents = [[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
    let zero_tangents = [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0]];

    push_positional_spline(
        &mut row,
        0x00,
        Some(count),
        pnt_points,
        &edge_end_tangents,
        params,
    );
    row.push(0xe3);
    push_positional_spline(&mut row, 0x00, None, ctr_points, &edge_end_tangents, params);
    row.push(0xe3);
    push_positional_spline(&mut row, 0x03, None, tan_points, &zero_tangents, params);

    push_full_scalar(&mut row, params[0]);
    push_full_scalar(&mut row, params[params.len() - 1]);
    row.extend_from_slice(&[0x00, 0xe3]);
    row
}

#[test]
fn positional_fillet_row_decodes_and_evaluates_two_mm_round_along_ten_mm_edge() {
    let params = [0.0, 0.5, 1.0];
    let ctr_points = [[0.0, 2.0, 2.0], [5.0, 2.0, 2.0], [10.0, 2.0, 2.0]];
    let pnt_points = [[0.0, 0.0, 2.0], [5.0, 0.0, 2.0], [10.0, 0.0, 2.0]];
    let tan_points = [[1.0, 0.0, 0.0]; 3];
    let envelope = [0.0, 0.0, FRAC_PI_2, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0];

    let row = build_synthetic_positional_fillet_row(
        &envelope,
        None,
        &pnt_points,
        &ctr_points,
        &tan_points,
        &params,
    );

    let records = parameter_records(&row);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].kind(), SurfaceKind::Fillet);
    assert_eq!(records[0].boundary, SurfaceBodyBoundary::CompoundClose);
    let carrier = records[0]
        .positional_fillet_carrier()
        .expect("decoded positional fillet carrier");
    assert_eq!(carrier.params, params);
    assert_eq!(carrier.ctr_points, ctr_points);
    assert_eq!(carrier.pnt_points, pnt_points);
    assert_eq!(carrier.tan_points, tan_points);

    let mut visibgeom = crate::test_support::visibgeom_payload(1, 0);
    visibgeom.extend_from_slice(&row);
    let bytes = crate::test_support::build_prt("positional_fillet", &[("VisibGeom", visibgeom)]);
    let decoded = crate::CreoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode positional fillet part");

    assert_eq!(
        wire::coverage_count(decoded.report(), "visible_fillet_surface_row_count"),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            "transferred_visible_fillet_surface_row_count"
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            "untransferred_visible_fillet_surface_row_count"
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            "retained_unknown_visible_fillet_surface_row_count"
        ),
        0
    );

    let surface = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#7")
        .expect("transferred positional fillet surface");
    let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
        panic!("expected NURBS surface for positional fillet row");
    };

    super::with_decode_ctx(&[], |ctx| {
        for &v in &[0.0, 0.25, 0.5, 0.75, 1.0] {
            let center_x = 10.0 * v;
            for step in 0..=8 {
                let u = FRAC_PI_2 * (f64::from(step) / 8.0);
                let point = nurbs_surface_point(ctx, nurbs, u, v)
                    .expect("valid NURBS evaluation")
                    .get();
                assert!(
                    (point.x - center_x).abs() < 1.0e-12,
                    "u={u}, v={v}: expected x={center_x}, got {}",
                    point.x
                );
                let dy = point.y - 2.0;
                let dz = point.z - 2.0;
                let radius = dy.hypot(dz);
                assert!(
                    (radius - 2.0).abs() < 1.0e-12,
                    "u={u}, v={v}: expected 2 mm arc radius around centre, got {radius}"
                );
                assert!(point.y <= 2.0 + 1.0e-12 && point.z <= 2.0 + 1.0e-12);
            }
            let start = nurbs_surface_point(ctx, nurbs, 0.0, v)
                .expect("start seam")
                .get();
            assert!((start.y - 0.0).abs() < 1.0e-12 && (start.z - 2.0).abs() < 1.0e-12);
            let end = nurbs_surface_point(ctx, nurbs, FRAC_PI_2, v)
                .expect("end seam")
                .get();
            assert!((end.y - 2.0).abs() < 1.0e-12 && (end.z - 0.0).abs() < 1.0e-12);
        }
        Ok(())
    });
}

#[test]
fn positional_fillet_chart_uses_normalized_longitudinal_parameters_and_angle_tracks_u() {
    let params = [0.0, 5.0, 10.0];
    let ctr_points = [[0.0, 2.0, 2.0], [50.0, 2.0, 2.0], [100.0, 2.0, 2.0]];
    let pnt_points = [[0.0, 0.0, 2.0], [50.0, 0.0, 2.0], [100.0, 0.0, 2.0]];
    let tan_points = [[1.0, 0.0, 0.0]; 3];
    let envelope = [0.0, 0.0, FRAC_PI_2, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0];
    let row = build_synthetic_positional_fillet_row(
        &envelope,
        None,
        &pnt_points,
        &ctr_points,
        &tan_points,
        &params,
    );
    let records = parameter_records(&row);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].kind(), SurfaceKind::Fillet);
    let carrier = records[0]
        .positional_fillet_carrier()
        .expect("decoded positional fillet carrier");
    assert_eq!(carrier.params, params);
    assert_eq!(carrier.par_v, [0.0, 10.0]);

    let mut visibgeom = crate::test_support::visibgeom_payload(1, 0);
    visibgeom.extend_from_slice(&row);
    let bytes = crate::test_support::build_prt("normalized_fillet", &[("VisibGeom", visibgeom)]);
    let decoded = crate::CreoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode positional fillet part");
    let surface = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#7")
        .expect("transferred positional fillet surface");
    let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
        panic!("expected NURBS surface for positional fillet row");
    };
    assert_eq!(nurbs.v_knots().as_slice()[0], 0.0);
    assert_eq!(*nurbs.v_knots().as_slice().last().unwrap(), 1.0);
    super::with_decode_ctx(&[], |ctx| {
        for v in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let point = nurbs_surface_point(ctx, nurbs, FRAC_PI_2 * 0.37, v)
                .expect("valid point")
                .get();
            let expected_x = 100.0 * v;
            assert!(
                (point.x - expected_x).abs() < 1.0e-9,
                "v={v} point={point:?} expected_x={expected_x}"
            );
            let radial = [0.0, point.y - 2.0, point.z - 2.0];
            let angle = (-radial[2]).atan2(-radial[1]);
            assert!((angle - FRAC_PI_2 * 0.37).abs() < 1.0e-4);
        }
        Ok(())
    });
}

#[test]
fn positional_fillet_handles_envelope_backref_compact_scalars_and_inherited_count() {
    let params = [0.0, 0.5, 1.0];
    let ctr_points = [[0.0, 2.0, 2.0], [5.0, 2.0, 2.0], [10.0, 2.0, 2.0]];
    let pnt_points = [[0.0, 0.0, 2.0], [5.0, 0.0, 2.0], [10.0, 0.0, 2.0]];
    let tan_points = [[1.0, 0.0, 0.0]; 3];
    let envelope = [-FRAC_PI_2, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 10.0, 4.0, 4.0];

    let mut payload = build_synthetic_positional_fillet_row(
        &envelope,
        Some(0x1a),
        &pnt_points,
        &ctr_points,
        &tan_points,
        &params,
    );

    // Append a second positional 0x29 row that omits `0xfc <n>` (inherits n = 3)
    // and exercises `0xa4 -> 0xbfc0`, `0x41 -> -0xbf`, and `0xe7` repeats.
    let mut second = vec![8, 0x29, 4, 0x01, 0, 0];
    for value in [0.0, 0.0, FRAC_PI_2, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0] {
        push_full_scalar(&mut second, value);
    }
    second.extend_from_slice(&[0xf7, 0x1a, 0xe3, 0xe3]);
    let neg_eighth = f64::from_bits(0xbfc0_1000_0000_0000);
    let neg_half_alt = -0.375;
    let radial = (1.0 - neg_half_alt * neg_half_alt - neg_eighth * neg_eighth).sqrt();
    // Point at (0, 0, 0) + radial along [1,0,0] rotated? Build orthogonal T = [neg_eighth, neg_half_alt, ...]:
    // Simpler: use axis-aligned T = [1, 0, 0], C = [0, 0, 0], R = [0, neg_eighth, -radial].
    let norm = (neg_eighth * neg_eighth + radial * radial).sqrt();
    let p0 = [0.0, 2.0 * neg_eighth / norm, -2.0 * radial / norm];
    let p1 = [5.0, 2.0 * neg_eighth / norm, -2.0 * radial / norm];
    let p2 = [10.0, 2.0 * neg_eighth / norm, -2.0 * radial / norm];
    // Encode pnt_spline without `0xfc`, using 0xa4 (0xbfc0) and 0x41 (-0xbf) directly.
    second.extend_from_slice(&[0xf6, 0x0c, 0xe2, 0x01, 0x00]);
    for point in [p0, p1, p2] {
        push_full_scalar(&mut second, point[0]);
        if (point[1].to_bits() >> 48) == 0xbfc0 {
            second.push(0xa4);
            second.extend_from_slice(&point[1].to_be_bytes()[2..]);
        } else {
            push_full_scalar(&mut second, point[1]);
        }
        second.push(0x41);
        second.extend_from_slice(&point[2].to_be_bytes()[1..]);
    }
    push_points(&mut second, &[[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
    for parameter in params {
        push_full_scalar(&mut second, parameter);
    }
    second.push(0xe3);
    push_positional_spline(
        &mut second,
        0x00,
        None,
        &[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        &params,
    );
    second.push(0xe3);
    // tan_spline using `0xe7` repeat for zero end tangents.
    second.extend_from_slice(&[0xf6, 0x0c, 0xe2, 0x01, 0x03]);
    push_points(&mut second, &tan_points);
    second.extend_from_slice(&[0x18, 0xe7, 0x05]);
    for parameter in params {
        push_full_scalar(&mut second, parameter);
    }
    second.extend_from_slice(&[0x18, 0x0f, 0x00, 0xe3]);
    payload.extend_from_slice(&second);

    let records = parameter_records(&payload);
    assert_eq!(records.len(), 2);
    let first_carrier = records[0]
        .positional_fillet_carrier()
        .expect("first positional fillet");
    assert_eq!(first_carrier.u_bounds, [-FRAC_PI_2, 0.0]);
    let second_carrier = records[1]
        .positional_fillet_carrier()
        .expect("second positional fillet inheriting count");
    assert_eq!(second_carrier.pnt_points[0], p0);

    let mut visibgeom = crate::test_support::visibgeom_payload(2, 0);
    visibgeom.extend_from_slice(&payload);
    let decoded = crate::CreoCodec
        .decode(
            &mut Cursor::new(crate::test_support::build_prt(
                "fillet_backref_pair",
                &[("VisibGeom", visibgeom)],
            )),
            &DecodeOptions::default(),
        )
        .expect("decode two positional fillet rows");
    let second_ir = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#8")
        .expect("second fillet surface");
    let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = second_ir.geometry.solved() else {
        panic!("expected NURBS surface for second fillet");
    };
    super::with_decode_ctx(&[], |ctx| {
        let mid = nurbs_surface_point(ctx, nurbs, FRAC_PI_2 * 0.5, 0.5)
            .expect("evaluate midpoint")
            .get();
        let radius = mid.y.hypot(mid.z);
        assert!((mid.x - 5.0).abs() < 1.0e-12);
        assert!((radius - 2.0).abs() < 1.0e-12);
        Ok(())
    });
}

#[test]
fn positional_fillet_rejects_malformed_and_truncated_rows_cleanly() {
    let params = [0.0, 0.5, 1.0];
    let ctr_points = [[0.0, 2.0, 2.0], [5.0, 2.0, 2.0], [10.0, 2.0, 2.0]];
    let pnt_points = [[0.0, 0.0, 2.0], [5.0, 0.0, 2.0], [10.0, 0.0, 2.0]];
    let tan_points = [[1.0, 0.0, 0.0]; 3];
    let envelope = [0.0, 0.0, FRAC_PI_2, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0];

    let valid = build_synthetic_positional_fillet_row(
        &envelope,
        None,
        &pnt_points,
        &ctr_points,
        &tan_points,
        &params,
    );

    // Every strict prefix truncation must fail cleanly without emitting a fillet carrier.
    for cut in [8, 25, valid.len() / 2, valid.len() - 2, valid.len() - 1] {
        let truncated = &valid[..cut];
        let records = parameter_records(truncated);
        assert!(
            records
                .iter()
                .all(|record| record.positional_fillet_carrier().is_none()),
            "truncated prefix at {cut} must not emit a fillet carrier"
        );
    }

    // Degenerate / invalid geometric and envelope variants must be rejected.
    let mut bad_offset_type = valid.clone();
    let last_idx = bad_offset_type.len() - 2;
    bad_offset_type[last_idx] = 0x01;
    let bad_rows = vec![
        // Inverted angular bounds: u_max <= u_min.
        build_synthetic_positional_fillet_row(
            &[FRAC_PI_2, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0],
            None,
            &pnt_points,
            &ctr_points,
            &tan_points,
            &params,
        ),
        // Non-finite envelope bound.
        build_synthetic_positional_fillet_row(
            &[0.0, 0.0, f64::NAN, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0],
            None,
            &pnt_points,
            &ctr_points,
            &tan_points,
            &params,
        ),
        // Collapsed radial vector (pnt == ctr).
        build_synthetic_positional_fillet_row(
            &envelope,
            None,
            &ctr_points,
            &ctr_points,
            &tan_points,
            &params,
        ),
        // Non-orthogonal tangent vector.
        build_synthetic_positional_fillet_row(
            &envelope,
            None,
            &pnt_points,
            &ctr_points,
            &[[0.0, 1.0, 0.0]; 3],
            &params,
        ),
        // Non-increasing parameters.
        build_synthetic_positional_fillet_row(
            &envelope,
            None,
            &pnt_points,
            &ctr_points,
            &tan_points,
            &[0.0, 0.5, 0.5],
        ),
        // Non-zero offset_type.
        bad_offset_type,
    ];

    for bad in bad_rows {
        let records = parameter_records(&bad);
        assert_eq!(records.len(), 1);
        assert!(records[0].positional_fillet_carrier().is_none());

        let mut visibgeom = crate::test_support::visibgeom_payload(1, 0);
        visibgeom.extend_from_slice(&bad);
        let decoded = crate::CreoCodec
            .decode(
                &mut Cursor::new(crate::test_support::build_prt(
                    "bad_fillet",
                    &[("VisibGeom", visibgeom)],
                )),
                &DecodeOptions::default(),
            )
            .expect("decode malformed fillet row cleanly");
        assert_eq!(
            wire::coverage_count(
                decoded.report(),
                "transferred_visible_fillet_surface_row_count"
            ),
            0
        );
        let retained = decoded
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#7")
            .expect("retained unknown carrier");
        assert!(matches!(
            retained.geometry.solved(),
            Some(SolvedSurfaceGeometry::Unknown { .. })
        ));
    }
}

#[test]
fn named_fillet_prototype_transfers_and_seeds_following_positional_row_count() {
    let params = [0.0, 0.5, 1.0];
    let ctr_points = [[0.0, 2.0, 2.0], [5.0, 2.0, 2.0], [10.0, 2.0, 2.0]];
    let pnt_points = [[0.0, 0.0, 2.0], [5.0, 0.0, 2.0], [10.0, 0.0, 2.0]];
    let tan_points = [[1.0, 0.0, 0.0]; 3];
    let envelope = [0.0, 0.0, FRAC_PI_2, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0];

    let mut payload = vec![7, 0x29, 4, 0x01, 0, 0];
    for value in envelope {
        push_full_scalar(&mut payload, value);
    }
    payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(fillet_srf)\0\xe3");
    payload.extend_from_slice(b"\xe0\x00pnt_spline\0\xe3");
    payload.extend_from_slice(b"\xe0\x01id\0\xf6\xe0\x01type\0\x0c\xe0\x00gen_info\0\xe2");
    payload.extend_from_slice(b"\xe0\x01flip\0\xf1\x01\xe0\x01tan_cond\0\x00");
    payload.extend_from_slice(b"\xe0\x02i_pnts\0\xf9\x03\x03");
    push_points(&mut payload, &pnt_points);
    payload.extend_from_slice(b"\xe0\x02end_tangts\0\xf9\x02\x03");
    push_points(&mut payload, &[[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
    payload.extend_from_slice(b"\xe0\x02params\0\xf8\x03");
    for parameter in params {
        push_full_scalar(&mut payload, parameter);
    }
    payload.extend_from_slice(b"\xe0\x00ctr_spline\0\xf1\xe3\xf7\x1c");
    push_positional_spline(
        &mut payload,
        0x00,
        None,
        &ctr_points,
        &[[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        &params,
    );
    payload.extend_from_slice(b"\xe0\x00tan_spline\0\xe3\xf7\x1c");
    push_positional_spline(
        &mut payload,
        0x03,
        None,
        &tan_points,
        &[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0]],
        &params,
    );
    payload.extend_from_slice(b"\xe0\x02par_v_0\0");
    push_full_scalar(&mut payload, 0.0);
    payload.extend_from_slice(b"\xe0\x02par_v_1\0");
    push_full_scalar(&mut payload, 1.0);
    payload.extend_from_slice(b"\xe0\x01offset_type\0\x00\xf1\xf7\x0e\xe3");

    // Second row is positional WITHOUT `0xfc`, inheriting count = 3 from the prototype.
    payload.extend_from_slice(&[8, 0x29, 4, 0x01, 0, 0]);
    for value in [0.0, 0.0, FRAC_PI_2, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0] {
        push_full_scalar(&mut payload, value);
    }
    payload.extend_from_slice(&[0xe3, 0xe3]);
    push_positional_spline(
        &mut payload,
        0x00,
        None,
        &pnt_points,
        &[[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        &params,
    );
    payload.push(0xe3);
    push_positional_spline(
        &mut payload,
        0x00,
        None,
        &ctr_points,
        &[[10.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        &params,
    );
    payload.push(0xe3);
    push_positional_spline(
        &mut payload,
        0x03,
        None,
        &tan_points,
        &[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0]],
        &params,
    );
    push_full_scalar(&mut payload, 0.0);
    push_full_scalar(&mut payload, 1.0);
    payload.extend_from_slice(&[0x00, 0xe3]);

    let records = parameter_records(&payload);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].boundary, SurfaceBodyBoundary::NamedRecord);
    assert!(records[0].positional_fillet_carrier().is_some());
    assert_eq!(records[1].boundary, SurfaceBodyBoundary::CompoundClose);
    assert!(records[1].positional_fillet_carrier().is_some());

    let mut visibgeom = crate::test_support::visibgeom_payload(2, 0);
    visibgeom.extend_from_slice(&payload);
    let decoded = crate::CreoCodec
        .decode(
            &mut Cursor::new(crate::test_support::build_prt(
                "named_and_positional_fillets",
                &[("VisibGeom", visibgeom)],
            )),
            &DecodeOptions::default(),
        )
        .expect("decode named prototype and positional fillet");
    assert_eq!(
        wire::coverage_count(decoded.report(), "visible_fillet_surface_row_count"),
        2
    );
    assert_eq!(
        wire::coverage_count(
            decoded.report(),
            "transferred_visible_fillet_surface_row_count"
        ),
        2
    );
}

#[test]
fn positional_fillet_keeps_the_native_sweep_angle_through_a_long_arc() {
    use std::f64::consts::PI;

    let params = [0.0, 0.5, 1.0];
    let ctr_points = [[0.0, 2.0, 2.0], [5.0, 2.0, 2.0], [10.0, 2.0, 2.0]];
    let pnt_points = [[0.0, 0.0, 2.0], [5.0, 0.0, 2.0], [10.0, 0.0, 2.0]];
    let tan_points = [[1.0, 0.0, 0.0]; 3];
    let envelope = [0.0, 0.0, PI, 1.0, 0.0, 0.0, 0.0, 10.0, 2.0, 2.0];
    let row = build_synthetic_positional_fillet_row(
        &envelope,
        None,
        &pnt_points,
        &ctr_points,
        &tan_points,
        &params,
    );
    let mut visibgeom = crate::test_support::visibgeom_payload(1, 0);
    visibgeom.extend_from_slice(&row);
    let bytes = crate::test_support::build_prt("long_fillet", &[("VisibGeom", visibgeom)]);
    let decoded = crate::CreoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode long-sweep positional fillet");
    let surface = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#7")
        .expect("transferred long fillet surface");
    let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
        panic!("expected NURBS surface for long fillet");
    };
    super::with_decode_ctx(&[], |ctx| {
        for &v in &[0.0, 0.5, 1.0] {
            let center_x = 10.0 * v;
            for &u in &[0.0, 0.01, 0.37, PI * 0.25, FRAC_PI_2, 1.234, PI - 0.01, PI] {
                let point = nurbs_surface_point(ctx, nurbs, u, v)
                    .expect("valid long fillet evaluation")
                    .get();
                let expected_y = 2.0 - 2.0 * u.cos();
                let expected_z = 2.0 - 2.0 * u.sin();
                assert!(
                    (point.x - center_x).abs() < 1.0e-8,
                    "u={u}, v={v}: x={} expected={center_x}",
                    point.x
                );
                assert!(
                    (point.y - expected_y).abs() < 1.0e-8,
                    "u={u}, v={v}: y={} expected={expected_y}",
                    point.y
                );
                assert!(
                    (point.z - expected_z).abs() < 1.0e-8,
                    "u={u}, v={v}: z={} expected={expected_z}",
                    point.z
                );
            }
        }
        Ok(())
    });
}
