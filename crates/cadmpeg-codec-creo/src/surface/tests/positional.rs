// SPDX-License-Identifier: Apache-2.0

use super::parameter_records;

use crate::surface::PositionalTorusFrame;
use crate::surface::SurfaceBodyBoundary;
use crate::surface::SurfaceParameterOpaqueSpan;
use crate::surface::SurfaceParameterRecord;
use crate::surface::SurfaceParameterScalar;
use crate::surface::SurfaceParameterScalarFrame;

fn line_extrusion_parameter_record(
    direction: [f64; 3],
    directrix: [[f64; 3]; 2],
) -> SurfaceParameterRecord {
    let slot = |value, offset| SurfaceParameterScalar {
        value: Some(value),
        raw: vec![0x18].into(),
        offset,
    };
    let direction_slots = direction
        .into_iter()
        .enumerate()
        .map(|(index, value)| slot(value, index))
        .collect::<Vec<_>>();
    let directrix_slots = directrix
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, value)| slot(value, index + 6))
        .collect::<Vec<_>>();
    let scalar_tokens = direction_slots
        .iter()
        .chain(&directrix_slots)
        .cloned()
        .collect::<Vec<_>>();
    SurfaceParameterRecord {
        surface_id: 1,
        body: vec![0; 12],
        scalar_tokens,
        opaque_spans: vec![SurfaceParameterOpaqueSpan {
            raw: vec![0x00, 0x0c, 0x9a].into(),
            offset: 3,
        }],
        scalar_frames: vec![
            SurfaceParameterScalarFrame {
                offset: 0,
                slots: direction_slots,
            },
            SurfaceParameterScalarFrame {
                offset: 6,
                slots: directrix_slots,
            },
        ],
        carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
            crate::surface::SurfaceKind::Extrusion(
                crate::surface::ExtrusionVariant::TabulatedCylinder,
            ),
        ),
        boundary: SurfaceBodyBoundary::CompoundClose,
        offset: 0,
        type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
        body_offset: 0,
    }
}

#[test]
fn positional_line_extrusion_requires_a_non_degenerate_plane_carrier() {
    let valid = line_extrusion_parameter_record([0.0, 0.0, 1.0], [[0.0; 3], [1.0, 0.0, 0.0]]);
    assert!(valid.line_extrusion_frame().is_some());

    let zero_direction = line_extrusion_parameter_record([0.0; 3], [[0.0; 3], [1.0, 0.0, 0.0]]);
    assert!(zero_direction.line_extrusion_frame().is_none());

    let collapsed_directrix =
        line_extrusion_parameter_record([0.0, 0.0, 1.0], [[0.0; 3], [0.0; 3]]);
    assert!(collapsed_directrix.line_extrusion_frame().is_none());

    let parallel_directions =
        line_extrusion_parameter_record([1.0, 0.0, 0.0], [[0.0; 3], [1.0, 0.0, 0.0]]);
    assert!(parallel_directions.line_extrusion_frame().is_none());

    let nearly_parallel =
        line_extrusion_parameter_record([1.0, 1.0e-12, 0.0], [[0.0; 3], [1.0, 0.0, 0.0]]);
    assert!(nearly_parallel.line_extrusion_frame().is_none());
}

#[test]
fn a_round_envelope_ignores_scalar_bytes_in_its_control_payload() {
    for payload3 in [[0x01, 0x00, 0x00], [0x0f, 0x00, 0x00], [0xe4, 0x18, 0xe3]] {
        let mut payload = vec![7, 0x24, 4, 0x01, 0, 0, 0xeb, 0xba];
        payload.extend_from_slice(&payload3);
        payload.extend_from_slice(&[0x2f, 0, 0, 0x12, 0x2f, 0x18, 0]);
        payload.extend_from_slice(&[0x2f, 0, 0, 0x2f, 0x10, 0, 0x2f, 0x10, 0]);
        payload.extend_from_slice(&[0x2f, 0x18, 0, 0x2f, 0x10, 0, 0x2f, 0x1c, 0, 0xe3]);
        let records = parameter_records(&payload);
        assert_eq!(
            records[0].type24_round_radius(),
            Some(2.0),
            "control payload {payload3:x?}"
        );
    }
}

#[test]
fn a_scalar_directly_after_control_bytes_is_read_for_every_tail() {
    for tail in 0..=u8::MAX {
        let mut payload = vec![7, 0x24, 4, 0x01, 0, 0, 0xed, 0xba];
        payload.extend_from_slice(&[0x83, 0x50, 0xff, tail, 0, 0, 0]);
        payload.extend_from_slice(&[0x2f, 0, 0, 0x2f, 0x10, 0, 0xe3]);
        let offsets = parameter_records(&payload)[0]
            .scalar_tokens
            .iter()
            .map(|token| token.offset)
            .collect::<Vec<_>>();
        assert_eq!(offsets, [2, 9, 12], "scalar tail {tail:#04x}");
    }
}

fn torus_envelope_payload(coordinates: &[&[u8]]) -> Vec<u8> {
    let mut payload = vec![7, 0x26, 4, 0x01, 0, 0];
    payload.extend_from_slice(&[0x01; 8]);
    payload.extend_from_slice(&[
        0x18, 0x94, 0x3f, 0x02, 0x70, 0x16, 0xbe, 0xfc, 0x00, 0x12, 0x20,
    ]);
    payload.extend(coordinates.concat());
    payload.push(0xe3);
    payload
}

const THREE_IN_EIGHT_BYTES: &[u8] = &[0x46, 0x08, 0, 0, 0, 0, 0, 0];

#[test]
fn split_torus_envelope_reads_coordinates_of_any_stored_width() {
    let three = THREE_IN_EIGHT_BYTES;
    let short: &[u8] = &[0x2f, 0x24, 0x00];

    let control: &[u8] = &[0x3a, 1, 1, 1, 1, 1, 1];
    let split = parameter_records(&torus_envelope_payload(&[
        three, three, control, three, short,
    ]));
    let envelope = split[0]
        .type26_split_coordinate_envelope()
        .expect("split torus envelope");
    assert_eq!(envelope.values, [3.0, 3.0, 3.0, 10.0]);
}

#[test]
fn direct_torus_envelope_reads_coordinates_of_any_stored_width() {
    let three = THREE_IN_EIGHT_BYTES;
    let direct = parameter_records(&torus_envelope_payload(&[
        three,
        three,
        three,
        three,
        three,
        &[0x21],
    ]));
    let envelope = direct[0]
        .type26_five_coordinate_envelope()
        .expect("direct torus envelope");
    assert_eq!(envelope.values, [3.0; 5]);
}

#[test]
fn positional_torus_frame_rejects_nonfinite_or_invalid_components() {
    let valid =
        PositionalTorusFrame::new([0.0, 1.0, 2.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 4.0, 0.5)
            .expect("valid positional torus frame");

    assert!(PositionalTorusFrame::new(
        {
            let mut value = valid.frame().origin();
            value[1] = f64::INFINITY;
            value
        },
        valid.frame().axis(),
        valid.frame().ref_direction(),
        valid.major_radius.get(),
        valid.minor_radius.get()
    )
    .is_none());

    assert!(PositionalTorusFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        valid.frame().ref_direction(),
        0.0,
        valid.minor_radius.get()
    )
    .is_some());

    assert!(PositionalTorusFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        valid.frame().ref_direction(),
        -0.1,
        valid.minor_radius.get()
    )
    .is_none());

    assert!(PositionalTorusFrame::new(
        valid.frame().origin(),
        [0.0, 0.0, 2.0],
        valid.frame().ref_direction(),
        valid.major_radius.get(),
        valid.minor_radius.get()
    )
    .is_none());

    assert!(PositionalTorusFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [0.0, 0.0, 1.0],
        valid.major_radius.get(),
        valid.minor_radius.get()
    )
    .is_none());

    assert!(PositionalTorusFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        valid.frame().ref_direction(),
        valid.major_radius.get(),
        f64::NAN
    )
    .is_none());
}

mod cones;

#[test]
fn positional_torus_admits_rotation_prefix_within_support_frame_tolerance() {
    // Column 0 = (1 + 3e-10, 0, 0), column 1 = (0, 1, 0), column 2 = (0, 0, 1).
    // rigid_deviation is ~6e-10: within 1e-9 (admitted by rotation_plane_axes),
    // outside 2e-10 (previously rejected by orthonormal_local_system_frame).
    let mut body = Vec::new();
    let near_unit: f64 = 1.0 + 3.0e-10;
    body.push(0x28);
    body.extend_from_slice(&near_unit.to_be_bytes()[1..]);
    // Remaining 8 rotation slots + 3 origin slots: 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0
    body.extend_from_slice(&[0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5]);
    // major radius = 10.0, minor radius = 2.0 (0x2d = 0x40-high 7-byte IEEE form).
    body.push(0x2d);
    body.extend_from_slice(&10.0_f64.to_be_bytes()[1..]);
    body.push(0x2d);
    body.extend_from_slice(&2.0_f64.to_be_bytes()[1..]);

    let cache = crate::scalar::ScalarCache::default();
    let prefix = crate::scalar::decode_cylinder_rotation_prefix(&body, &cache);
    assert!(
        prefix.is_some(),
        "test setup must be admitted by decode_cylinder_rotation_prefix"
    );
    let torus = crate::surface::decode_positional_torus_after_envelope(&body, 0, &cache);
    assert!(
        torus.is_some(),
        "decode_positional_torus_after_envelope must match decode_cylinder_rotation_prefix tolerance"
    );
}

#[test]
fn positional_frames_admit_by_the_ir_orthonormal_frame_measurement() {
    use crate::surface::PositionalFrame;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::OrthonormalFrame3;

    let near = 1.0 + 9.0e-10;
    let far = 1.0 + 2.0e-9;
    for (axis, reference) in [
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, near], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, far], [1.0, 0.0, 0.0]),
        ([0.6, 0.8 * near, 0.0], [-0.8, 0.6, 0.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 5.0e-10]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 2.0e-9]),
        ([0.0, 0.0, f64::NAN], [1.0, 0.0, 0.0]),
    ] {
        let admitted = OrthonormalFrame3::new(Vector3::from(axis), Vector3::from(reference));
        let held = PositionalFrame::new([1.0, 2.0, 3.0], axis, reference);
        assert_eq!(held.map(|frame| frame.orthonormal_frame()), admitted);
        if let Some(frame) = held {
            assert_eq!(frame.origin(), [1.0, 2.0, 3.0]);
            assert_eq!(frame.axis().map(f64::to_bits), axis.map(f64::to_bits));
            assert_eq!(
                frame.ref_direction().map(f64::to_bits),
                reference.map(f64::to_bits)
            );
            let reversed = frame.with_reversed_axis();
            assert_eq!(
                reversed.axis().map(f64::to_bits),
                axis.map(|component| (-component).to_bits())
            );
            assert_eq!(reversed.ref_direction(), frame.ref_direction());
        }
    }
    assert!(
        PositionalFrame::new([f64::INFINITY, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).is_none()
    );
}

struct TestArcZ<'a> {
    center: [f64; 3],
    radius: f64,
    end1: [f64; 3],
    end2: [f64; 3],
    t0: &'a [u8],
    t1: &'a [u8],
    z_vec: &'a [u8],
}

fn push_arc_z_record(out: &mut Vec<u8>, arc: &TestArcZ<'_>) {
    let push_scalar = |buf: &mut Vec<u8>, val: f64| {
        if val == 0.0 {
            buf.push(0x18);
        } else {
            buf.push(0xed);
            buf.extend_from_slice(&val.to_be_bytes());
        }
    };
    out.extend_from_slice(&[0xf6, 0x0f, 0xe2, 0x01]);
    for c in arc.center {
        push_scalar(out, c);
    }
    push_scalar(out, arc.radius);
    for c in arc.end1 {
        push_scalar(out, c);
    }
    for c in arc.end2 {
        push_scalar(out, c);
    }
    out.extend_from_slice(arc.t0);
    out.extend_from_slice(arc.t1);
    out.extend_from_slice(arc.z_vec);
}

#[test]
fn decodes_positional_0x2a_ruled_srf_arc_z_pair_and_preserves_linear_extrusion() {
    let mut payload = vec![7, 0x2a, 4, 0x01, 0, 0];
    payload.extend_from_slice(&[0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5]);
    payload.extend_from_slice(&[0x2f, 0x24, 0x00]);
    push_arc_z_record(
        &mut payload,
        &TestArcZ {
            center: [0.0, 0.0, 0.0],
            radius: 5.0,
            end1: [5.0, 0.0, 0.0],
            end2: [0.0, 5.0, 0.0],
            t0: &[0x18],
            t1: &[0x12],
            z_vec: &[0x18, 0x18, 0x0f],
        },
    );
    payload.push(0xe3);
    push_arc_z_record(
        &mut payload,
        &TestArcZ {
            center: [0.0, 0.0, 10.0],
            radius: 5.0,
            end1: [5.0, 0.0, 10.0],
            end2: [0.0, 5.0, 10.0],
            t0: &[0x18],
            t1: &[0x12],
            z_vec: &[0x18, 0x18, 0x0f],
        },
    );
    payload.push(0xe3);

    let records = parameter_records(&payload);
    let [record] = records.as_slice() else {
        panic!("expected one positional 0x2a parameter record");
    };
    assert_eq!(record.boundary, SurfaceBodyBoundary::CompoundClose);
    assert!(record.tabulated_cylinder_frame().is_none());
    let ruled = record
        .ruled_arc_z_frame()
        .expect("positional 0x2a ruled_srf arc_z carrier");
    assert_eq!(ruled.height, 10.0);
    assert_eq!(
        ruled.first.arc_z().expect("arc_z rail").center.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
    );
    assert_eq!(
        ruled.second.arc_z().expect("arc_z rail").center.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 10.0)
    );
    assert_eq!(ruled.first.arc_z().expect("arc_z rail").radius.get(), 5.0);
    assert_eq!(ruled.second.arc_z().expect("arc_z rail").radius.get(), 5.0);
    assert_eq!(ruled.first.arc_z().expect("arc_z rail").t0, 0.0);
    assert!(
        (ruled.first.arc_z().expect("arc_z rail").t1 - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12
    );
    assert_eq!(
        *ruled.first.arc_z().expect("arc_z rail").axis.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    assert_eq!(
        *ruled
            .first
            .arc_z()
            .expect("arc_z rail")
            .ref_direction
            .as_raw(),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );

    let mut placed_payload = vec![8, 0x2a, 4, 0x01, 0, 0];
    placed_payload.extend_from_slice(&[0x18, 0x0f, 0x12, 0x18, 0x0f, 0xe3]);
    placed_payload.extend_from_slice(&[0x18, 0x10, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x18, 0x0f]);
    placed_payload.push(0xed);
    placed_payload.extend_from_slice(&1.0_f64.to_be_bytes());
    placed_payload.push(0xed);
    placed_payload.extend_from_slice(&2.0_f64.to_be_bytes());
    placed_payload.push(0xed);
    placed_payload.extend_from_slice(&3.0_f64.to_be_bytes());
    placed_payload.extend_from_slice(&[0x18, 0xe3]);
    push_arc_z_record(
        &mut placed_payload,
        &TestArcZ {
            center: [0.0, 0.0, 0.0],
            radius: 5.0,
            end1: [5.0, 0.0, 0.0],
            end2: [0.0, 5.0, 0.0],
            t0: &[0x18],
            t1: &[0x12],
            z_vec: &[0x18, 0x18, 0x0f],
        },
    );
    placed_payload.push(0xe3);
    push_arc_z_record(
        &mut placed_payload,
        &TestArcZ {
            center: [0.0, 0.0, 10.0],
            radius: 5.0,
            end1: [5.0, 0.0, 10.0],
            end2: [0.0, 5.0, 10.0],
            t0: &[0x18],
            t1: &[0x12],
            z_vec: &[0x18, 0x18, 0x0f],
        },
    );
    placed_payload.push(0xe3);

    let placed_records = parameter_records(&placed_payload);
    let placed_frame = placed_records[0]
        .ruled_arc_z_frame()
        .expect("placed local_sys ruled_srf arc_z carrier");
    assert_eq!(
        placed_frame.first.arc_z().expect("arc_z rail").center.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        placed_frame
            .second
            .arc_z()
            .expect("arc_z rail")
            .center
            .get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 13.0)
    );
    assert_eq!(
        *placed_frame
            .first
            .arc_z()
            .expect("arc_z rail")
            .ref_direction
            .as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)
    );

    let mut linear_payload = vec![9, 0x2a, 4, 0x01, 0, 0];
    linear_payload.extend_from_slice(&[
        0x0f, 0x0f, 0xe4, // direction [0, 0, 1]
        0x00, 0x0c, 0x9a, 0x4a, 0x00, 0, 0, 0, 0, 0, 0x0f, 0x0f, // directrix start [2, 0, 0]
        0x4a, 0x10, 0, 0, 0, 0, 0, 0x0f, 0x0f, // directrix end [4, 0, 0]
        0xe3,
    ]);
    let linear_records = parameter_records(&linear_payload);
    let [linear_record] = linear_records.as_slice() else {
        panic!("expected one linear extrusion 0x2a record");
    };
    assert!(linear_record.ruled_arc_z_frame().is_none());
    assert!(linear_record.tabulated_cylinder_frame().is_some());
}

#[test]
fn positional_torus_cone_and_cylinder_decode_general_orthonormal_local_systems() {
    let push_f64 = |out: &mut Vec<u8>, value: f64| {
        if value == 0.0 && !value.is_sign_negative() {
            out.push(0x18);
        } else if value == 0.5 {
            out.push(0x0e);
        } else if value == 1.0 {
            out.push(0x0f);
        } else if value == -1.0 {
            out.push(0x10);
        } else {
            let bytes = value.to_be_bytes();
            let prefix = match bytes[0] {
                0x3f => 0x28,
                0x40 => 0x2d,
                0xbf => 0x41,
                0xc0 => 0x46,
                other => panic!("unexpected test float high byte {other:#x}"),
            };
            out.push(prefix);
            out.extend_from_slice(&bytes[1..]);
        }
    };
    let cos_a = 0.6_f64;
    let sin_a = 0.8_f64;

    // 1. Positional 0x26 torus using 0x52 positive dictionary head, 0x19 signed exponent,
    //    and 00 04 fe near-unit literal in its 12-slot column-major local_sys.
    let small_angle = f64::from_be_bytes([0x3f, 0xc4, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let cos_s = (1.0 - small_angle * small_angle).sqrt();
    let tiny_zero = f64::from_be_bytes([0x3c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let mut torus_payload = vec![11, 0x26, 4, 0x01, 0, 0];
    // Envelope prefix then 0xe3
    torus_payload.extend_from_slice(&[0x18, 0x18, 0x0f, 0x0f, 0xe3]);
    // 12-slot column-major orthonormal local_sys:
    // col 0 (ref) = [cos_s, small_angle, 0], col 1 (y) = [-small_angle, cos_s, 0],
    // col 2 (axis) = [tiny_zero, 0, ~1.0 (00 04 fe)]
    push_f64(&mut torus_payload, cos_s);
    push_f64(&mut torus_payload, -small_angle);
    torus_payload.extend_from_slice(&[0x19, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    torus_payload.extend_from_slice(&[0x52, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    push_f64(&mut torus_payload, cos_s);
    torus_payload.push(0x18);
    torus_payload.extend_from_slice(&[0x18, 0x18, 0x00, 0x04, 0xfe]);
    // row 3 (origin): [1.0, 2.0, 3.0]
    push_f64(&mut torus_payload, 1.0);
    push_f64(&mut torus_payload, 2.0);
    push_f64(&mut torus_payload, 3.0);
    // major_radius = 4.0, minor_radius = 0.25 (0x0d), compound close
    push_f64(&mut torus_payload, 4.0);
    torus_payload.push(0x0d);
    torus_payload.push(0xe3);

    let torus_records = parameter_records(&torus_payload);
    let torus = torus_records[0]
        .positional_torus_frame()
        .expect("positional torus with dict-head and tiny literal");
    assert_eq!(torus.frame().origin(), [1.0, 2.0, 3.0]);
    assert!((torus.frame().ref_direction()[1] - small_angle).abs() < 1.0e-12);
    assert!((torus.frame().axis()[0] - tiny_zero).abs() < 1.0e-12);
    assert!((torus.major_radius.get() - 4.0).abs() < 1.0e-12);
    assert!((torus.minor_radius.get() - 0.25).abs() < 1.0e-12);

    // 2. Positional 0x25 cone with tilted orthonormal local_sys and negative half_angle (-0.5 via dict_head 0xb3 -> 0xbfe0).
    let mut cone_payload = vec![12, 0x25, 4, 0x01, 0, 0];
    cone_payload.extend_from_slice(&[0x18, 0x18, 0x0f, 0x0f, 0xe3]);
    for v in [
        cos_a, -sin_a, 0.0, sin_a, cos_a, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0,
    ] {
        push_f64(&mut cone_payload, v);
    }
    cone_payload.extend_from_slice(&[0xb3, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    cone_payload.push(0xe3);
    let cone_records = parameter_records(&cone_payload);
    let cone = cone_records[0]
        .positional_cone_frame()
        .expect("positional cone with orthonormal local_sys and negative half_angle");
    assert_eq!(cone.frame().origin(), [2.0, 3.0, 4.0]);
    assert_eq!(cone.frame().axis(), [0.0, 0.0, 1.0]);
    assert!((cone.frame().ref_direction()[0] + cos_a).abs() < 1.0e-12);
    assert!((cone.half_angle.get().get() - 0.5).abs() < 1.0e-12);

    // 3. Positional 0x24 oblique cylinder with 12-slot column-major orthonormal local_sys + radius.
    let mut cyl_payload = vec![13, 0x24, 4, 0x01, 0, 0];
    cyl_payload.extend_from_slice(&[0x18, 0x18, 0x0f, 0x0f, 0xe3]);
    for v in [
        cos_a, 0.0, -sin_a, 0.0, 1.0, 0.0, sin_a, 0.0, cos_a, 5.0, 6.0, 7.0, 2.5,
    ] {
        push_f64(&mut cyl_payload, v);
    }
    cyl_payload.push(0xe3);
    let cyl_records = parameter_records(&cyl_payload);
    let cyl = cyl_records[0]
        .positional_cylinder_frame()
        .expect("positional oblique orthonormal cylinder");
    assert_eq!(cyl.frame().origin(), [5.0, 6.0, 7.0]);
    assert!((cyl.frame().axis()[0] + sin_a).abs() < 1.0e-12);
    assert!((cyl.frame().axis()[2] - cos_a).abs() < 1.0e-12);
    assert!((cyl.radius.get() - 2.5).abs() < 1.0e-12);
}

#[test]
fn a_cone_reads_the_twelve_slots_before_its_half_angle() {
    use crate::surface::{
        compact_cone_body_end, decode_compact_matrix_cone_frame, local_system_starts,
    };
    for end in [0, 1, 191, 192, 193, 100_000] {
        assert!(local_system_starts(end).eq(end - end.min(192)..end));
    }

    // Twelve scalars of eight bytes, after more than 192 bytes of other data.
    let third = 1.0_f64 / 3.0;
    let mut slots = Vec::new();
    for value in [
        2.0 * third,
        -third,
        2.0 * third,
        2.0 * third,
        2.0 * third,
        -third,
        -third,
        2.0 * third,
        2.0 * third,
        2.0,
        3.0,
        4.0,
    ] {
        let bytes = value.to_be_bytes();
        slots.push(match bytes[0] {
            0x3f => 0x28,
            0x40 => 0x2d,
            _ => 0x41,
        });
        slots.extend_from_slice(&bytes[1..]);
    }
    assert_eq!(slots.len(), 96);
    let half_angle = [0xb3, 0, 0, 0, 0, 0, 0];
    let body = [&[0xf0; 200][..], &slots, &half_angle].concat();
    let cache = crate::scalar::ScalarCache::default();
    let frame = decode_compact_matrix_cone_frame(&body, &cache).expect("cone frame");
    assert_eq!(frame.frame().origin(), [2.0, 3.0, 4.0]);
    assert!(decode_compact_matrix_cone_frame(&half_angle, &cache).is_none());
    assert!(decode_compact_matrix_cone_frame(&half_angle[1..], &cache).is_none());
    let closed = [&body[..], &[0xe3]].concat();
    assert_eq!(compact_cone_body_end(&closed, &cache), Some(body.len()));
}
