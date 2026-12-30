// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode::nurbs_surface_point};

fn extrusion(bounds: [[f64; 2]; 2]) -> Extrusion {
    let mut bytes = vec![5];
    for value in [
        0.0_f64,
        0.0,
        1.0,
        bounds[1][0],
        bounds[1][1],
        1.0,
        0.0,
        0.0,
        0.0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([5, 5]);
    Extrusion::read(&bytes, bounds).expect("extrusion chart")
}
fn offset_bytes(from: [f64; 2], result: [f64; 2], distance: f64) -> Vec<u8> {
    let mut bytes = vec![5];
    for value in from {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(5);
    for value in [distance, 0.0, 0.0, 1.0, result[0], result[1]] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

#[test]
fn curved_offset_extrusion_maps_shifted_and_scaled_result_coordinates() {
    for result in [[-0.2, 0.8], [2.0, 2.5]] {
        let chart = extrusion([result, [0.0, 2.0]]);
        let (_, offset) = chart
            .offset(&offset_bytes([0.0, 1.0], result, 0.25))
            .expect("mapped offset");
        let surface = chart
            .surface(&offset, [0.0, 1.0], |t| {
                assert!((0.0..=1.0).contains(&t));
                Some(Point3::new(t, t * t, 0.0))
            })
            .expect("curved offset surface");
        for fraction in [0.1_f64, 0.4, 0.7] {
            let u = result[0] + fraction * (result[1] - result[0]);
            let normal_length = (4.0 * fraction * fraction + 1.0).sqrt();
            let expected = Point3::new(
                fraction + 0.5 * fraction / normal_length,
                fraction * fraction - 0.25 / normal_length,
                1.0,
            );
            let point = nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, 1.0)
                .expect("mapped point")
                .get();
            assert!(
                point.distance(expected) < 0.0005,
                "{point:?} vs {expected:?}"
            );
        }
    }
}

#[test]
fn uncompressed_3d_jet_rejects_a_hostile_count() {
    let mut jet = Vec::new();
    jet.extend(5_u32.to_le_bytes());
    jet.extend(0x4000_0000_u32.to_le_bytes());
    jet.extend([0x04, 0x00]);
    assert!(uncompressed_3d_jet(&jet).is_none());
}

#[test]
fn a_short_directrix_is_offset_along_its_own_normal() {
    use crate::wire::bytes::AllocationReferenceEncoding;
    let end = 0.001;
    let radius = 0.001;
    let extrusion = Extrusion {
        directrix: AllocationReference {
            value: 0,
            encoding: AllocationReferenceEncoding::OwnedChild,
        },
        direction: UnitVector3::Z_AXIS,
        bounds: [[0.0, end], [0.0, 1.0]],
    };
    let offset = DirectrixOffset {
        from: [0.0, end],
        result: [0.0, end],
        distance: 0.1,
        identity_continuation: false,
    };
    let arc = |t: f64| {
        Some(Point3::new(
            radius * (t / radius).cos(),
            radius * (t / radius).sin(),
            0.0,
        ))
    };
    let surface = extrusion
        .surface(&offset, [0.0, end], arc)
        .expect("offset arc");
    for row in [0, surface.u_count() - 1] {
        let point = surface.pole(row, 0).expect("pole").get();
        let distance = point.x.hypot(point.y);
        assert!((distance - (radius + 0.1)).abs() < 1.0e-6, "{distance}");
    }
    let angle = end / radius;
    let last = surface.pole(surface.u_count() - 1, 0).expect("pole").get();
    assert!((last.y.atan2(last.x) - angle).abs() < 1.0e-3, "{last:?}");
}
