// SPDX-License-Identifier: Apache-2.0

use super::parameter_records;
use crate::scalar;
use crate::surface::inline_close;

#[test]
fn inline_close_refuses_nonfinite_values() {
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(!inline_close(value, 1.0));
        assert!(!inline_close(1.0, value));
        assert!(!inline_close(value, value));
    }
}

#[test]
fn a_cone_origin_with_an_unresolved_image_defines_no_apex() {
    // Three directions, `origin[0]` = -4, a reference image for `origin[1]`, a
    // three-byte `origin[2]`, and the half-angle 1.
    let mut body = vec![0x18, 0xe4, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0xe4];
    body.extend_from_slice(&[0x2d, 0x10, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x19, 0, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x20, 0, 0]);
    body.extend_from_slice(&[0x7b, 0, 0, 0, 0, 0, 0]);

    let mut payload = vec![7, 0x25, 4, 0x01, 0, 0];
    payload.extend_from_slice(&body);
    payload.extend_from_slice(&[0xe3, 0x98]);
    let [record] = parameter_records(&payload).try_into().unwrap();
    assert_eq!(record.positional_cone_frame(), None);
}

#[test]
fn a_cone_row_takes_its_axis_and_apex_from_the_stored_local_system() {
    const EPS_CONE: f64 = 1.0e-9;
    // The axial interval 0.51..1.0 and the x corners -36.5 and -36.01 place the
    // apex at -37.01, with the axis toward positive x.
    let row = [
        7, 0x25, 4, 0x01, 0, 0, 0xc5, 0xfb, 0x7e, 0x18, 0xd1, 0xd4, 0x70, 0x6b, 0x51, 0xeb, 0x85,
        0x1e, 0xb8, 0x46, 0x7d, 0xfb, 0x7e, 0x18, 0xd1, 0xd4, 0x70, 0x7b, 0x00, 0x44, 0xcc, 0x63,
        0x11, 0xe4, 0x48, 0x42, 0x40, 0xc0, 0xaa, 0xaf, 0x7d, 0xe8, 0x2d, 0xb1, 0xc3, 0x00, 0x44,
        0xcc, 0x63, 0x11, 0xdc, 0x46, 0x42, 0x01, 0x45, 0x87, 0xb1, 0x62, 0x52, 0x78, 0xaa, 0xaf,
        0x7d, 0xe8, 0x2d, 0xbb, 0x41, 0xc8, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x80, 0xe3, 0x18, 0xe4,
        0x0f, 0x18, 0x0f, 0x18, 0x10, 0x18, 0xe4, 0x46, 0x42, 0x81, 0x47, 0xae, 0x14, 0x7a, 0xe1,
        0x19, 0xc2, 0x91, 0x1d, 0x21, 0x8f, 0x20, 0xd2, 0x34, 0xe9, 0x00, 0x74, 0x21, 0xfb, 0x54,
        0x44, 0x2d, 0x05, 0xe3, 0x98,
    ];
    let [record] = parameter_records(&row).try_into().unwrap();
    let cone = record.positional_cone_frame().expect("complete cone");
    let [x, y, z] = cone.frame().origin();
    assert!((x + 37.01).abs() < EPS_CONE && y.abs() < EPS_CONE && z.abs() < EPS_CONE);
    assert_eq!(cone.frame().axis(), [1.0, 0.0, 0.0]);
    assert_eq!(cone.frame().ref_direction(), [0.0, 0.0, -1.0]);
}

#[test]
fn owned_radius_consensus_withholds_conflicting_pairs_and_offsets() {
    use crate::surface::InlineType26MinorRadius;
    let mut coherent = InlineType26MinorRadius::Absent;
    coherent.observe(0.5, 0.25, 20, 22);
    coherent.observe(0.5, 0.25, 20, 22);
    assert!(matches!(coherent, InlineType26MinorRadius::Unique { .. }));
    for (major, minor, start, end) in [
        (1.0, 0.25, 20, 22),
        (0.5, 0.5, 20, 22),
        (0.5, 0.25, 19, 22),
        (0.5, 0.25, 20, 23),
    ] {
        let mut evidence = coherent;
        evidence.observe(major, minor, start, end);
        evidence.observe(0.5, 0.25, 20, 22);
        assert_eq!(evidence, InlineType26MinorRadius::Withheld);
    }
}

#[test]
fn positional_cylinder_prefers_column_major_orthonormal_frame_over_row_major_fallback() {
    // 12-slot local_sys with asymmetric right-handed orthonormal rotation:
    // col0 (ref) = (0, 1, 0), col1 = (0, 0, 1), col2 (axis) = (1, 0, 0), origin = (0, 0, 0).
    // Note that columns != rows: row2 is (0, 1, 0) while col2 is (1, 0, 0).
    // Row-major storage of those 3 basis columns followed by origin:
    // row0 = [0, 0, 1], row1 = [1, 0, 0], row2 = [0, 1, 0], origin = [0, 0, 0].
    let mut body = vec![0x99, 0xe3];
    // 12 slots in torus/orthonormal local-system lane: 0x18 = 0.0, 0x0f = 1.0
    body.extend_from_slice(&[
        0x18, 0x18, 0x0f, // row0: (0, 0, 1)
        0x0f, 0x18, 0x18, // row1: (1, 0, 0)
        0x18, 0x0f, 0x18, // row2: (0, 1, 0)
        0x18, 0x18, 0x18, // origin: (0, 0, 0)
    ]);
    // Radius = 1.0 in type26 radius-slot lane (0x0f), then closing 0xe3.
    body.extend_from_slice(&[0x0f, 0xe3]);
    let parsed = crate::decode::with_service_context(|ctx| {
        crate::surface::legacy_inline_surface_body(
            ctx,
            &crate::test_support::surface_row(7, crate::surface::SurfaceKind::Cylinder, 4, 0),
            &body,
            &scalar::ScalarCache::default(),
            &mut Vec::new(),
        )
    })
    .expect("bounded parse")
    .expect("orthonormal cylinder carrier");
    let Some(crate::surface::InlineSurfaceCarrier::Cylinder { frame, .. }) = parsed.carrier else {
        panic!("expected cylinder carrier");
    };
    assert_eq!(frame.frame.axis(), [1.0, 0.0, 0.0]);
    assert_eq!(frame.frame.ref_direction(), [0.0, 1.0, 0.0]);
    assert!((frame.radius.get() - 1.0).abs() <= 1.0e-12);
}

/// The carrier of a cylinder row with one identity frame for each radius.
fn cylinder_from_readings(
    row_id: u32,
    radii: &[f64],
    capped: bool,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<crate::surface::InlineSurfaceCarrier> {
    use crate::surface::{InlineReading, InlineReadings, SurfaceKind};
    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let readings = InlineReadings {
        readings: radii
            .iter()
            .map(|radius| InlineReading {
                frame: scalar::InlineLocalSystemFrame {
                    values: cadmpeg_ir::scalar::FiniteVector::new(identity).expect("finite"),
                    cursor: 12,
                },
                suffix: [*radius, 0.0],
                end: 15,
            })
            .collect(),
        withheld_cone_end: None,
        capped,
    };
    let row = crate::test_support::surface_row(row_id, SurfaceKind::Cylinder, 4, 20);
    let found = readings
        .interpret(&row, 0, losses, |reading| {
            let directions =
                crate::surface::inline_suffix_frame_directions(reading.frame.values.get())?;
            Some(crate::surface::inline_surface_suffix_carrier(
                SurfaceKind::Cylinder,
                reading,
                directions,
            ))
        })
        .expect("geometric readings");
    found.layout(0, 15, found.agreed_carrier()).carrier
}

#[test]
fn a_reading_outside_the_radius_domain_does_not_contradict_a_carrier() {
    let mut losses = Vec::new();
    assert!(cylinder_from_readings(7, &[2.0, -2.0], false, &mut losses).is_some());
    assert!(cylinder_from_readings(7, &[2.0, 3.0], false, &mut losses).is_none());
    assert!(losses.is_empty());
}

#[test]
fn a_capped_search_withholds_its_carrier_with_one_loss_for_each_row() {
    let mut losses = Vec::new();
    for row_id in [7, 7, 9] {
        assert!(cylinder_from_readings(row_id, &[2.0], true, &mut losses).is_none());
    }
    assert_eq!(losses.len(), 2);
    for (loss, row) in losses
        .iter()
        .zip(["Surface 7 at byte 20 ", "Surface 9 at byte 20 "])
    {
        assert_eq!(
            loss.code,
            crate::loss::CreoLossCode::InlineFrameReadingsCapped.kind()
        );
        assert!(loss.message.starts_with(row), "{}", loss.message);
    }
}
