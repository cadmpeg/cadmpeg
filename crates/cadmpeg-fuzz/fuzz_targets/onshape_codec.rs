// SPDX-License-Identifier: Apache-2.0
//! Fuzz Onshape bundle detection, inspection, and bounded full decode.

#![no_main]

use std::io::Cursor;

use cadmpeg_codec_onshape::OnshapeCodec;
use cadmpeg_core::decode::{DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, CodecBackend, DecodeOptions};
use libfuzzer_sys::fuzz_target;

fn codec() -> OnshapeCodec {
    OnshapeCodec::new(|ctx, view| {
        let step = cadmpeg_codec_step::StepCodec::default();
        let token = Codec::native_token(&step);
        CodecBackend::decode_impl(&step, ctx, token, view)
    })
}

fuzz_target!(|data: &[u8]| {
    let codec = codec();
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    if let Ok((ctx, root)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        data,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    ) {
        let _ = codec.detect(&ctx, root);
        let _ = ctx.finish_session();
    }
    let _ = codec.inspect(&mut Cursor::new(data), &InspectOptions::default());
    let _ = codec.decode(&mut Cursor::new(data), &options);
});
