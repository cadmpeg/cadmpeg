// SPDX-License-Identifier: Apache-2.0
//! Fuzz standalone JT detection, container inspection, and bounded full decode:
//! header/TOC framing, ZLIB/LZMA decompression, LSG traversal, and JT 9
//! topological dual-mesh decoding through `cadmpeg-jt`.

#![no_main]

use std::io::Cursor;

use cadmpeg_codec_jt::JtCodec;
use cadmpeg_core::decode::{DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let codec = JtCodec;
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
