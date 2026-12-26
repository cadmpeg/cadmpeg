// SPDX-License-Identifier: Apache-2.0

fn with_surface_ctx<T>(
    input: &[u8],
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<T, cadmpeg_core::CodecError>,
) -> Result<T, cadmpeg_core::CodecError> {
    cadmpeg_core::decode::test_support::with_decode_context(
        input,
        &cadmpeg_core::decode::DecodePolicy::service(),
        run,
    )
}

#[test]
fn plane_envelope_invalid_literal_fallback_is_retained_with_a_loss() {
    let payload = [
        7, 0x22, 4, 1, 0, 0, 0xe4, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0xff, 0xe3,
    ];
    let mut losses = Vec::new();
    let envelopes = with_surface_ctx(&payload, |ctx| {
        crate::surface::plane_envelopes_with_losses(ctx, &payload, &mut losses)
    })
    .expect("bounded plane envelope");
    assert!(envelopes.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.kind()));
}

/// The two corners of the only plane envelope `body` states.
fn plane_corners(body: &[u8]) -> [[Option<f64>; 3]; 2] {
    let payload = [&[7, 0x22, 4, 1, 0, 0], body, &[0xe3]].concat();
    let mut losses = Vec::new();
    let envelopes = with_surface_ctx(&payload, |ctx| {
        crate::surface::plane_envelopes_with_losses(ctx, &payload, &mut losses)
    })
    .expect("bounded plane envelope");
    let [envelope] = envelopes.as_slice() else {
        panic!("one plane envelope");
    };
    match &envelope.envelope {
        crate::surface::PlaneEnvelope::Standard { corners_3d, .. }
        | crate::surface::PlaneEnvelope::Compact { corners_3d, .. } => *corners_3d,
    }
}

#[test]
fn plane_envelope_0d_is_positive_one_quarter() {
    const X0: [u8; 3] = [0x48, 0x00, 0x00];
    const Y0: [u8; 3] = [0x48, 0x08, 0x00];
    const X1: [u8; 3] = [0x29, 0xeb, 0x33];
    const Y1: [u8; 3] = [0x2f, 0x08, 0x00];
    let corners = [&X0[..], &Y0, &[0x0d], &X1, &Y1, &[0x0d]].concat();
    let standard = [&X0[..], &Y0, &X1, &Y1, &corners].concat();
    let compact = [&[0x0e][..], &X0, &Y0, &X1, &corners].concat();
    for body in [standard, compact] {
        let [first, second] = plane_corners(&body);
        assert_eq!([first[2], second[2]], [Some(0.25); 2]);
    }
}
