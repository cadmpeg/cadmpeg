// SPDX-License-Identifier: Apache-2.0

use super::parameter_records;
use crate::test_support::visible_surface;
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
        let retained = visible_surface(&decoded.ir().geometry.surfaces, 7);
        assert!(matches!(
            retained.geometry.solved(),
            Some(SolvedSurfaceGeometry::Unknown { .. })
        ));
    }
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
