// SPDX-License-Identifier: Apache-2.0
//! Fuzz target for decoded Parasolid transmit files written and decoded again.
//!
//! Malformed files may return codec errors. A file that decodes must write,
//! and the written file must decode.
#![no_main]

use std::io::Cursor;

use cadmpeg_codec_xt::XtCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let codec = XtCodec;
    let mut source = Cursor::new(data);
    let Ok(decoded) = codec.decode(&mut source, &DecodeOptions::default()) else {
        return;
    };
    let mut encoded = Vec::new();
    assert!(codec
        .plan(EncodeInput::new(decoded.ir(), None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .is_ok());
    let mut round_trip = Cursor::new(encoded);
    assert!(codec
        .decode(&mut round_trip, &DecodeOptions::default())
        .is_ok());
});
