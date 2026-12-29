// SPDX-License-Identifier: Apache-2.0
//! Rebinding of member-owned locations before archive composition.

use cadmpeg_core::decode::DecodeSpaceRebinding;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;

pub(super) fn rebind_member(
    decoded: &mut Result<Decoded, CodecError>,
    spaces: &DecodeSpaceRebinding,
) -> bool {
    if spaces.is_identity() {
        return true;
    }
    match decoded {
        Ok(decoded) => decoded
            .body
            .losses
            .iter()
            .map(|loss| loss.message.as_str())
            .chain(decoded.body.notes.iter().map(String::as_str))
            .all(|message| !contains_core_space_error(message)),
        Err(CodecError::Truncated { location, .. }) => {
            spaces.rebind(&mut location.space);
            true
        }
        Err(CodecError::Malformed(message)) => !contains_core_space_error(message),
        Err(_) => true,
    }
}

fn contains_core_space_error(message: &str) -> bool {
    (message.contains("stored slice [") && message.contains(" escapes parent space "))
        || ((message.contains("truncated input during ")
            || message.contains("invalid value during ")
            || message.contains("invalid framing during "))
            && message.contains(" at space "))
}

#[cfg(test)]
mod tests {
    use super::rebind_member;
    use crate::loss::F3dLossCode;
    use cadmpeg_core::decode::{ByteRange, DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::Decoded;
    use cadmpeg_ir::CadIr;

    fn with_non_identity_rebind(
        decoded: &mut Result<Decoded, CodecError>,
        check: impl FnOnce(bool),
    ) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&[0; 16], &arena, &policy).unwrap();
        let child_arena = DecodeArena::new();
        let child_ctx = ctx.checkpoint().resume(&child_arena);
        let _ = child_ctx
            .register_slice(root, ByteRange { start: 0, end: 4 })
            .unwrap();
        let trace = child_ctx.take_trace();
        let _ = ctx
            .register_slice(root, ByteRange { start: 0, end: 4 })
            .unwrap();
        let accepted = ctx.accept_trace_rebinding(&trace, |spaces| {
            assert!(!spaces.is_identity());
            rebind_member(decoded, spaces)
        });
        check(accepted);
    }

    fn decoded_with_loss(message: impl Into<String>) -> Result<Decoded, CodecError> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (_, root) = DecodeContext::from_root_bytes(&[0; 16], &arena, &policy).unwrap();
        let mut body =
            cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                false,
            ));
        body.losses
            .push(F3dLossCode::FeatureScopeUnprojected.note(message.into()));
        Ok(Decoded {
            ir: CadIr::empty(),
            body,
            source_fidelity: cadmpeg_ir::SourceFidelity::for_root(root),
        })
    }

    #[test]
    fn rebind_member_allows_prose_space_digits_in_losses_and_notes() {
        let mut decoded = decoded_with_loss("sketch 'Work space 1' has an open loop");
        decoded
            .as_mut()
            .unwrap()
            .body
            .notes
            .push("component 'Floor space 2' was read".to_owned());
        with_non_identity_rebind(&mut decoded, |accepted| {
            assert!(
                accepted,
                "prose mentioning 'space 1' must not block rebinding"
            );
        });
    }

    #[test]
    fn rebind_member_rejects_stale_space_errors_in_losses_and_wrapped_malformed() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&[0; 16], &arena, &policy).unwrap();
        let child = ctx
            .register_slice(root, ByteRange { start: 0, end: 4 })
            .unwrap();
        let truncated = CodecError::truncated(child.location_at(8), "parse header");
        let mut in_loss = decoded_with_loss(format!("CAM document \"a\": {truncated}"));
        with_non_identity_rebind(&mut in_loss, |accepted| {
            assert!(
                !accepted,
                "loss carrying formatted Truncated error must reject non-identity rebinding"
            );
        });

        let wrapped = "design.xml: stored slice [0, 8) escapes parent space 1";
        let mut in_wrapped_loss = decoded_with_loss(wrapped);
        with_non_identity_rebind(&mut in_wrapped_loss, |accepted| {
            assert!(
                !accepted,
                "loss carrying wrapped Malformed space error must reject non-identity rebinding"
            );
        });

        let mut in_malformed_err = Err(CodecError::malformed(wrapped));
        with_non_identity_rebind(&mut in_malformed_err, |accepted| {
            assert!(
                !accepted,
                "wrapped Malformed space error must reject non-identity rebinding"
            );
        });
    }
}
