// SPDX-License-Identifier: Apache-2.0

use crate::test_support::positional_cylinder_frame;
use cadmpeg_ir::scalar::PositiveLength;

use crate::surface::cylinder_frame_readers::unique_positional_cylinder_frame;
use crate::surface::PositionalCylinderFrame;

#[test]
fn positional_cylinder_frame_rejects_nonfinite_or_nonpositive_components() {
    let valid = positional_cylinder_frame(
        [0.0, 1.0, 2.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        3.0,
        Some(4.0),
    );

    assert!(PositionalCylinderFrame::new(
        {
            let mut value = valid.frame().origin();
            value[1] = f64::NAN;
            value
        },
        valid.frame().axis(),
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        valid.frame().ref_direction(),
        f64::INFINITY,
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        [0.0, 0.0, 2.0],
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        [0.0, 0.0, f64::NAN],
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        [0.0, 0.0, f64::INFINITY],
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [0.0, 1.0, 1.0],
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [f64::NAN, 0.0, 0.0],
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [f64::NEG_INFINITY, 0.0, 0.0],
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        valid.frame().ref_direction(),
        valid.radius.get(),
        Some(0.0)
    )
    .is_none());
}

#[test]
fn positional_cylinder_frame_rejects_conflicting_grammar_candidates() {
    let first = positional_cylinder_frame(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
        Some(8.0),
    );
    assert_eq!(
        unique_positional_cylinder_frame([first, first]),
        Some(first)
    );

    let conflicting = positional_cylinder_frame(
        first.frame().origin(),
        first.frame().axis(),
        first.frame().ref_direction(),
        3.0,
        first.length().map(PositiveLength::get),
    );
    assert_eq!(unique_positional_cylinder_frame([first, conflicting]), None);
}

#[test]
fn bounded_rotation_envelope_rejects_multi_turn_angular_span() {
    fn encode_ieee8(out: &mut Vec<u8>, value: f64) {
        let bytes = value.to_be_bytes();
        out.push(0x2d);
        out.extend_from_slice(&bytes[1..]);
    }
    let mut body = vec![0x18, 0x18];
    encode_ieee8(&mut body, 10.0);
    encode_ieee8(&mut body, 2.0);
    for value in [-1.0_f64, -1.0, 0.0, 1.0, 1.0, 2.0] {
        body.push(if value == 0.0 {
            0x18
        } else if value == 1.0 {
            0x0f
        } else if value == -1.0 {
            0x10
        } else {
            0x2d
        });
        if value == 2.0 {
            body.extend_from_slice(&value.to_be_bytes()[1..]);
        }
    }
    assert!(
        super::super::bounded_rotation_envelope(&body, &crate::scalar::ScalarCache::default())
            .is_none(),
        "angular span 10.0 > TAU must be rejected"
    );
    let identity = cadmpeg_ir::units::FiniteVector::new([
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ])
    .expect("finite frame");
    assert!(
        super::super::bounded_rotation_cylinder_frame(
            [0.0, 0.0, 10.0, 2.0],
            [-1.0, -1.0, 0.0, 1.0, 1.0, 2.0],
            identity,
            1.0,
        )
        .is_none(),
        "bounded_rotation_cylinder_frame must reject angular span > TAU"
    );
}

#[test]
fn ambiguous_positional_cylinder_readers_record_a_loss() {
    let mut body = vec![0x11, 0x18, 0x13];
    // 3.0, 0.0, 0.0, 0.0, 1.0, -0.5, ±3.0 (0x46 decodes +3.0 in row lane, -3.0 in directrix lane)
    body.extend_from_slice(&[0x2f, 0x08, 0]);
    body.extend_from_slice(&[0x0f, 0x0f, 0x0f]);
    body.extend_from_slice(&[0xe4, 0x0e]);
    body.extend_from_slice(&[0x46, 0x08, 0, 0, 0, 0, 0, 0]);
    let cache = crate::scalar::ScalarCache::default();
    assert!(super::super::decode_seven_scalar_axis_aligned_cylinder(
        &body[3..],
        &cache,
        crate::scalar::decode_in_surface_row_lane,
        false,
        true,
    )
    .is_some());
    assert!(super::super::decode_seven_scalar_axis_aligned_cylinder(
        &body[3..],
        &cache,
        crate::scalar::decode_tabulated_cylinder_first_coordinate,
        true,
        false,
    )
    .is_some());
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend([9, 0x24, 4, 1, 0, 0]);
    payload.extend_from_slice(&body);
    payload.push(crate::psb::token::COMPOUND_CLOSE);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let mut losses = Vec::new();
    let records = crate::decode::with_service_context(|ctx| {
        crate::surface::parameter_records_with_losses(ctx, &payload, &mut losses)
    })
    .expect("surface parameters");
    assert_eq!(records.len(), 1);
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == crate::loss::CreoLossCode::VisibGeomSurfaceAmbiguous.kind()),
        "disagreeing positional cylinder readers must record VisibGeomSurfaceAmbiguous, got {losses:?}"
    );
}
