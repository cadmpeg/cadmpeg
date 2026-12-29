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
        Ok(_) => true,
        Err(CodecError::Truncated { location, .. }) => {
            spaces.rebind(&mut location.space);
            true
        }
        Err(CodecError::Malformed(message)) => !is_core_space_error(message),
        Err(_) => true,
    }
}

fn is_core_space_error(message: &str) -> bool {
    (message.starts_with("stored slice [") && message.contains(" escapes parent space "))
        || ((message.starts_with("invalid value during ")
            || message.starts_with("invalid framing during "))
            && message.contains(" at space "))
}

#[cfg(test)]
mod tests {
    use super::rebind_member;
    use crate::loss::F3dLossCode;
    use cadmpeg_core::decode::{ByteRange, DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::codec::Decoded;
    use cadmpeg_ir::CadIr;

    #[test]
    fn rebind_member_allows_prose_space_digits_in_losses_and_notes() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&[0; 16], &arena, &policy).unwrap();
        let _ = ctx
            .register_slice(root, ByteRange { start: 0, end: 4 })
            .unwrap();
        let _ = ctx
            .register_slice(root, ByteRange { start: 4, end: 8 })
            .unwrap();
        let child_arena = DecodeArena::new();
        let (child_ctx, child_root) =
            DecodeContext::from_root_bytes(&[0; 16], &child_arena, &policy).unwrap();
        let _ = child_ctx
            .register_slice(child_root, ByteRange { start: 0, end: 4 })
            .unwrap();
        let trace = child_ctx.take_trace();
        let mut decoded = Ok(Decoded {
            ir: CadIr::empty(),
            body: {
                let mut body = cadmpeg_ir::codec::DecodeBody::new(
                    cadmpeg_ir::report::decode::DecodeTransfer::at(
                        cadmpeg_core::decode::DecodeDepth::Design,
                        false,
                    ),
                );
                body.losses.push(
                    F3dLossCode::FeatureScopeUnprojected
                        .note("sketch 'Work space 1' has an open loop"),
                );
                body.notes
                    .push("component 'Floor space 2' was read".to_owned());
                body
            },
            source_fidelity: cadmpeg_ir::SourceFidelity::for_root(root),
        });
        let accepted = ctx.accept_trace_rebinding(&trace, |spaces| {
            assert!(!spaces.is_identity());
            rebind_member(&mut decoded, spaces)
        });
        assert!(
            accepted,
            "prose mentioning 'space 1' must not block rebinding"
        );
    }
}
