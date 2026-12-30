// SPDX-License-Identifier: Apache-2.0

mod positional;

#[test]
fn coordinate_axis_admission_tolerates_roundoff_only() {
    assert_eq!(super::exact_coordinate_axis([-1.0, 0.0, 0.0]), Some(0));
    assert_eq!(super::exact_coordinate_axis([0.0, 1.0, 0.0]), Some(1));
    assert_eq!(super::exact_coordinate_axis([-1.0, -1.0e-15, 0.0]), Some(0));
    assert_eq!(super::exact_coordinate_axis([0.0, 1.0, 1.0e-12]), Some(1));
    assert_eq!(super::exact_coordinate_axis([-1.0, -1.0e-7, 0.0]), None);
    assert_eq!(super::exact_coordinate_axis([0.5, 0.5, 0.707]), None);
}

fn push_full_f64(out: &mut Vec<u8>, value: f64) {
    out.push(0xed);
    out.extend_from_slice(&value.to_be_bytes());
}

#[test]
fn compact_rotation_cylinder_accepts_frame_scalar_lattice_and_quarter_constant() {
    // Quarter-turn cylinder patch from u in [0, pi/2], v in [0, 0.5], radius 1.0,
    // origin (0.25, 0.0, 1.0), frame u=(1,0,0), v=(0,1,0), axis=(0,0,1).
    // Uses constant `0x0d` = 0.25 and grouped IEEE `0x28` = 1.5.
    let mut body = Vec::new();
    // u0 = 0.0, v0 = 0.0
    body.extend_from_slice(&[0x18, 0x18]);
    // u1 = pi/2 (full f64), v1 = 0.5 (full f64)
    push_full_f64(&mut body, std::f64::consts::FRAC_PI_2);
    push_full_f64(&mut body, 0.5);
    // box min: (0.25, 0.0, 1.0), box max: (1.25, 1.0, 1.5)
    body.push(0x0d);
    body.push(0x18);
    body.push(0x0f);
    push_full_f64(&mut body, 1.25);
    body.push(0x0f);
    // 1.5 via grouped lattice 0x28 (lead 0x3f, var 0 -> 7 bytes): 0x3ff8000000000000
    body.extend_from_slice(&[0x28, 0xf8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    body.push(crate::psb::token::COMPOUND_CLOSE);
    // 12-slot local_sys: u=(1,0,0), v=(0,1,0), n=(0,0,1), origin=(0.25, 0.0, 1.0)
    body.extend_from_slice(&[0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x0f]);
    body.extend_from_slice(&[0x0d, 0x18, 0x0f]);
    // radius = 1.0 and trailing compound close
    body.push(0x0f);
    body.push(crate::psb::token::COMPOUND_CLOSE);

    let cache = crate::scalar::ScalarCache::default();
    let decoded = super::compact_rotation_cylinder_body(&body, &cache).expect("compact cylinder");
    let Some(crate::surface::InlineSurfaceCarrier::Cylinder { frame, .. }) = decoded.carrier else {
        panic!("expected cylinder carrier");
    };
    assert!((frame.radius().get() - 1.0).abs() < 1.0e-12);
    assert!((frame.frame().origin()[0] - 0.25).abs() < 1.0e-12);
    assert!((frame.frame().origin()[2] - 1.0).abs() < 1.0e-12);
    assert_eq!(frame.frame().axis(), [0.0, 0.0, 1.0]);

    // A mismatched box coordinate is refused.
    let mut bad = body.clone();
    bad[body.len() - 24] = 0x10;
    assert!(super::frame_scalar_rotation_cylinder_body_prefix(&bad)
        .and_then(|(frame, _)| frame.frame())
        .is_none());
}
