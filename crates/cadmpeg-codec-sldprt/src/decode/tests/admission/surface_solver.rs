// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

fn intersection_surface_source() -> Vec<u8> {
    intersection_surface_source_with_error(0.001)
}

fn intersection_surface_source_with_error(chordal_error: f64) -> Vec<u8> {
    use crate::test_support::parasolid::{
        be16, be32, bef64, nurbs_surface_carrier, plane_carrier, triangle_body,
    };
    let mut body = triangle_body();
    let bridge = body
        .windows(2)
        .position(|window| window == [0, 0x0e])
        .unwrap();
    body[bridge + 26..bridge + 28].copy_from_slice(&180_u16.to_be_bytes());
    let edge = body
        .windows(2)
        .position(|window| window == [0, 0x10])
        .unwrap();
    body[edge + 24..edge + 26].copy_from_slice(&190_u16.to_be_bytes());
    body.extend(nurbs_surface_carrier(180, 181, 10));
    body.extend(plane_carrier(
        200,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    body.extend_from_slice(&[0, 0x26]);
    be16(&mut body, 190);
    body.extend_from_slice(&[0; 14]);
    body.push(0x2b);
    for reference in [180, 200, 194, 195, 196] {
        be16(&mut body, reference);
    }
    body.extend_from_slice(&[0, 0x28]);
    be32(&mut body, 3);
    be16(&mut body, 194);
    bef64(&mut body, 0.0);
    bef64(&mut body, 1.0);
    be32(&mut body, 3);
    bef64(&mut body, chordal_error);
    body.extend_from_slice(&[0; 8]);
    for _ in 0..2 {
        bef64(&mut body, -31_415_800_000_000.0);
    }
    for point in [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]] {
        for coordinate in point {
            bef64(&mut body, coordinate);
        }
    }
    for (reference, point) in [(195, [0.0, 0.0, 0.0]), (196, [1.0, 0.0, 0.0])] {
        body.extend_from_slice(&[0, 0x29]);
        be32(&mut body, 1);
        be16(&mut body, reference);
        body.extend_from_slice(b"L?");
        for coordinate in point {
            bef64(&mut body, coordinate);
        }
    }
    crate::test_support::container::sldprt_with_body(&body)
}

#[test]
fn intersection_chart_edge_tolerance_is_the_chordal_error() {
    let source = intersection_surface_source();
    let options = DecodeOptions {
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut Cursor::new(&source), &options)
            .unwrap(),
    );
    let tolerances: Vec<f64> = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .filter_map(|edge| edge.tolerance)
        .map(cadmpeg_ir::scalar::PositiveLength::get)
        .collect();
    let approximations: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind())
        .collect();
    assert_eq!(approximations.len(), 1);
    assert_eq!(
        approximations[0].message,
        "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 1 mm."
    );
    assert_eq!(tolerances.len(), 1);
    assert!((tolerances[0] - 1.0).abs() <= 1.0e-12);
}

#[test]
fn intersection_chart_without_positive_bound_still_reports_approximation() {
    for (error, message) in [
        (
            0.0,
            "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 0 mm.",
        ),
        (
            -31_415_800_000_000.0,
            "1 intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
        ),
    ] {
        let source = intersection_surface_source_with_error(error);
        let options = DecodeOptions {
            policy: DecodePolicy::service(),
            ..DecodeOptions::default()
        };
        let decoded = cadmpeg_test_support::EditableDecodeResult::from(
            crate::SldprtCodec
                .decode(&mut Cursor::new(source), &options)
                .unwrap(),
        );
        let approximations: Vec<_> = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind()
                    && loss.message.contains("intersection chart")
            })
            .collect();
        assert_eq!(approximations.len(), 1, "chordal error {error}");
        assert_eq!(approximations[0].message, message);
        assert!(!decoded.ir().geometry.curves.is_empty());
    }
}

#[test]
fn geometry_surface_solver_derives_intersection_pcurve() {
    let source = intersection_surface_source();
    let options = DecodeOptions {
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut Cursor::new(&source), &options)
            .unwrap(),
    );
    assert!(decoded.ir().geometry.pcurves.iter().any(|pcurve| {
        pcurve.id.as_str().contains("#intersection:")
            && !decoded
                .source_fidelity()
                .annotations
                .provenance
                .contains_key(pcurve.id.as_str())
    }));
}

#[test]
fn exact_native_carriers_have_no_approximation_loss() {
    use crate::test_support::parasolid::{edge_use, linear_nurbs_curve_carrier, triangle_body};
    let mut body = triangle_body();
    let old_edge = edge_use(40, 0);
    let at = body
        .windows(old_edge.len())
        .position(|bytes| bytes == old_edge)
        .unwrap();
    body.splice(at..at + old_edge.len(), edge_use(40, 70));
    body.extend(linear_nurbs_curve_carrier(70, 80));
    let source = crate::test_support::container::sldprt_with_body(&body);
    let decoded = crate::SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded.ir().geometry.curves.is_empty());
    assert!(!decoded.ir().geometry.surfaces.is_empty());
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind()
    }));
}
