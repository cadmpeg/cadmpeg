// SPDX-License-Identifier: Apache-2.0
//! Bounded mutations of committed part and assembly inputs.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::container::{AlibreContainer, SAB_STREAM, STEP_STREAM};
use crate::AlibreCodec;

/// Accepts a decode result or a typed refusal. A panic is the failure.
fn returned<T>(_: T) {}

fn exercise(bytes: &[u8]) {
    let policy = DecodePolicy::service();
    let arena = DecodeArena::new();
    if let Ok((ctx, root)) = DecodeContext::from_root_bytes(bytes, &arena, &policy) {
        returned(AlibreCodec.detect(&ctx, root));
        returned(ctx.finish_session());
    }
    returned(AlibreCodec.inspect(
        &mut Cursor::new(bytes),
        &InspectOptions {
            limits: policy.limits,
        },
    ));
    returned(AlibreCodec.decode(
        &mut Cursor::new(bytes),
        &DecodeOptions {
            demand: DecodeDepth::Design.into(),
            policy,
            ..DecodeOptions::default()
        },
    ));
}

#[test]
fn bounded_corpus_mutations_return_without_panicking() {
    for bytes in [super::BOX, super::assembly::ASM_TWO] {
        exercise(bytes);
        for cut in [0, 1, bytes.len() / 4, bytes.len() / 2, bytes.len() - 1] {
            exercise(&bytes[..cut]);
        }
        for at in (0..bytes.len().min(512)).step_by(17) {
            let mut changed = bytes.to_vec();
            changed[at] ^= 0xff;
            exercise(&changed);
        }
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        for name in [SAB_STREAM, STEP_STREAM] {
            let Ok(stream) = container.stream(&ctx, name) else {
                continue;
            };
            let stream = stream.window();
            assert!(!stream.is_empty());
            for cut in [0, 1, stream.len() / 2, stream.len() - 1] {
                probe_stream(name, &stream[..cut]);
            }
            for at in (0..stream.len()).step_by((stream.len() / 16).max(1)) {
                let mut changed = stream.to_vec();
                changed[at] ^= 0xff;
                probe_stream(name, &changed);
            }
            let encoded: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let at = bytes
                .windows(encoded.len())
                .position(|window| window == encoded)
                .unwrap();
            let mut missing = bytes.to_vec();
            missing[at] = b'X';
            exercise(&missing);
        }
    }
}

fn probe_stream(name: &str, bytes: &[u8]) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    if name == SAB_STREAM {
        returned(crate::fuzz::sab_stream(&ctx, bytes));
    } else {
        returned(crate::part21::parse(&ctx, bytes));
    }
    returned(ctx.finish_session());
}
