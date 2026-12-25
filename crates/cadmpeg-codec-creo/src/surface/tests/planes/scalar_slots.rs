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
