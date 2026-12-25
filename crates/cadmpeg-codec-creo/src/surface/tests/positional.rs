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
fn positional_frames_admit_by_the_ir_orthonormal_frame_measurement() {
    use crate::surface::PositionalFrame;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::units::OrthonormalFrame3;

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
    // Identity local_sys (compact unit matrix + [0, 0, 0] origin)
    payload.extend_from_slice(&[0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5]);
    // height = 10.0
    payload.extend_from_slice(&[0x2f, 0x24, 0x00]);
    // curve_1: radius 5 centered at (0,0,0) from (5,0,0) to (0,5,0), t in [0, pi/2], z = +Z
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
    // curve_2: radius 5 centered at (0,0,10) from (5,0,10) to (0,5,10), t in [0, pi/2], z = +Z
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
        ruled.first.center.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
    );
    assert_eq!(
        ruled.second.center.get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 10.0)
    );
    assert_eq!(ruled.first.radius.get(), 5.0);
    assert_eq!(ruled.second.radius.get(), 5.0);
    assert_eq!(ruled.first.t0, 0.0);
    assert!((ruled.first.t1 - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert_eq!(
        *ruled.first.axis.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    assert_eq!(
        *ruled.first.ref_direction.as_raw(),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );

    // Leading envelope + non-identity local_sys (+1, -1, 0) rotated and translated to (1, 2, 3)
    let mut placed_payload = vec![8, 0x2a, 4, 0x01, 0, 0];
    // dummy envelope closed by 0xe3
    placed_payload.extend_from_slice(&[0x18, 0x0f, 0x12, 0x18, 0x0f, 0xe3]);
    // rotated local_sys: x=(0,1,0), y=(-1,0,0), z=(0,0,1), origin=(1,2,3) -> columns stored in explicit 12 slots:
    // row0=[0, -1, 0], row1=[1, 0, 0], row2=[0, 0, 1], origin=[1, 2, 3]
    placed_payload.extend_from_slice(&[0x18, 0x10, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x18, 0x0f]);
    placed_payload.push(0xed);
    placed_payload.extend_from_slice(&1.0_f64.to_be_bytes());
    placed_payload.push(0xed);
    placed_payload.extend_from_slice(&2.0_f64.to_be_bytes());
    placed_payload.push(0xed);
    placed_payload.extend_from_slice(&3.0_f64.to_be_bytes());
    // height = 0.0 followed by e3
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
        placed_frame.first.center.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        placed_frame.second.center.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 13.0)
    );
    assert_eq!(
        *placed_frame.first.ref_direction.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)
    );

    // Linear extrusion 0x2a row (0x00 0x0c 0x9a directrix frame) remains Tabulated
    let mut linear_payload = vec![9, 0x2a, 4, 0x01, 0, 0];
    linear_payload.extend_from_slice(&[
        0x0f, 0x0f, 0xe4, // direction [0, 0, 1]
        0x00, 0x0c, 0x9a, // tabulated directrix marker
        0x4a, 0x00, 0, 0, 0, 0, 0, 0x0f, 0x0f, // directrix start [2, 0, 0]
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
