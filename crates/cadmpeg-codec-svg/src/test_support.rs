// SPDX-License-Identifier: Apache-2.0
//! Synthetic SVG builders and decode/validation helpers for tests.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions, DecodeResult};
use cadmpeg_ir::ContainerSummary;

use crate::SvgCodec;

pub(crate) fn svg_doc(attrs: &str, body: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" {attrs}>{body}</svg>\n"
    )
    .into_bytes()
}

pub(crate) fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("ctx");
    let confidence = SvgCodec.detect(&ctx, root).expect("detect");
    ctx.finish_session().expect("finish");
    confidence
}

pub(crate) fn inspect_bytes(bytes: &[u8]) -> ContainerSummary {
    SvgCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("inspect")
}

pub(crate) fn decode_bytes(bytes: &[u8], depth: DecodeDepth) -> DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    SvgCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode")
}

pub(crate) fn assert_valid_neutral(result: &DecodeResult) {
    let check = validate_neutral(result.ir()).expect("validate neutral");
    assert!(
        check.findings.is_empty(),
        "expected zero neutral validation findings, got:\n{:#?}",
        check.findings
    );
}
