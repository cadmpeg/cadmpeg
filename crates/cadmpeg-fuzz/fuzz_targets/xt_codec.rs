// SPDX-License-Identifier: Apache-2.0
//! Fuzz transmit-file detection, inspection, and bounded full decode: the
//! preamble reader, the text-stream reader, and the shared XT driver.

#![no_main]

use std::io::Cursor;

use cadmpeg_codec_xt::XtCodec;
use cadmpeg_core::decode::{DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let codec = XtCodec;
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
