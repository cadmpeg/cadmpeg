//! Stored FACE sense through B-rep decoding.

use cadmpeg_ir::topology::Sense;

fn with_test_context<T>(f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("test context");
    f(&ctx)
}

#[test]
fn stored_face_sense_reaches_cadir() {
    use super::{topology, typed};
    use crate::layout::face_bare;
    for marker in [b'+', b'-', 0, b'?'] {
        for ownership in [b'+', b'-', 0, b'?'] {
            for (reversed_support, forward_linked) in
                [(false, true), (true, true), (false, false), (true, false)]
            {
                let mut body = crate::test_support::parasolid::triangle_body();
                for (attr, next, previous) in [(30_u16, 31_u16, 32_u16), (31, 32, 30), (32, 30, 31)]
                {
                    let tag = [0, 0x11, 0, u8::try_from(attr).unwrap()];
                    let at = body.windows(4).position(|bytes| bytes == tag).unwrap();
                    let refs = at + 2 + crate::layout::fin_bare::REFS;
                    // A loop that is not forward linked stores a null
                    // `refs[2]` and names the next coedge in `refs[3]`.
                    let (forward, backward) = if forward_linked {
                        (next, previous)
                    } else {
                        (0, next)
                    };
                    body[refs + 4..refs + 6].copy_from_slice(&forward.to_be_bytes());
                    body[refs + 6..refs + 8].copy_from_slice(&backward.to_be_bytes());
                }
                let at = body
                    .windows(4)
                    .position(|bytes| bytes == [0, 0x0e, 0, 10])
                    .unwrap();
                body[at + 2 + face_bare::SENSE] = marker;
                let scoped = topology::ScopedBody::new(&body, false);
                let facts = typed::scan_with_payload_exclusions(&scoped);
                let end = facts.faces.iter().find(|face| face.attr == 10).unwrap().end;
                body[end - 1] = ownership;
                if reversed_support {
                    let markers = super::super::bare_carrier_markers(&body, 0, 0x32);
                    body[markers[0].1] = b'-';
                }
                with_test_context(|ctx| {
                    let decoded = super::decode_body(
                        ctx,
                        &body,
                        &cadmpeg_ir::stream_name!("face-sense"),
                        false,
                    )
                    .unwrap();
                    assert_eq!(decoded.faces.len(), 1);
                    // The surface marker reverses the sense only on a
                    // face whose loops are forward linked (§7.1).
                    let reversed = (marker == b'-') ^ (reversed_support && forward_linked);
                    assert_eq!(
                        decoded.faces[0].sense,
                        if reversed {
                            Sense::Reversed
                        } else {
                            Sense::Forward
                        }
                    );
                    let valid = |value| matches!(value, b'+' | b'-');
                    let conflict = valid(marker) && valid(ownership) && marker != ownership;
                    let invalid = usize::from(!valid(marker)) + usize::from(!valid(ownership));
                    let count = |code| {
                        decoded
                            .losses
                            .iter()
                            .filter(|note| note.code.local_code() == code)
                            .count()
                    };
                    assert_eq!(count("topology.face-sense-conflict"), usize::from(conflict));
                    assert_eq!(count("topology.face-sense-invalid"), invalid);
                });
            }
        }
    }
}
