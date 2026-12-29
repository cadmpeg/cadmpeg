// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{Codec, ContentDigest, DecodeOptions, DecodeResult};
use super::{LargePastTheBoundCodec, PastTheBoundCodec};
use crate::test_support::codec::assert_same_give_ups;

fn decode(
    codec: &impl Codec,
    input: &[u8],
    policy: &DecodePolicy,
    digest: ContentDigest,
) -> DecodeResult {
    let options = DecodeOptions {
        policy: *policy,
        ..DecodeOptions::default()
    };
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::read_root(
        &mut Cursor::new(input),
        &arena,
        &options.policy,
        options.demand,
    )
    .unwrap();
    let result = codec
        .decode_with_context(&ctx, root, &options.strictness, digest)
        .unwrap();
    ctx.finish_session().unwrap();
    result
}

fn assert_decodes_alike(codec: &impl Codec, input: &[u8]) {
    for policy in [DecodePolicy::desktop(), DecodePolicy::service()] {
        let recorded = decode(codec, input, &policy, ContentDigest::Record);
        let omitted = decode(codec, input, &policy, ContentDigest::Omit);
        assert_same_give_ups(&recorded, &omitted);
    }
}

#[test]
fn a_decode_without_a_digest_gives_up_the_record_past_the_document_bound() {
    assert_decodes_alike(&PastTheBoundCodec, &[]);
}

#[test]
fn a_decode_without_a_digest_gives_up_records_past_the_retained_allowance() {
    assert_decodes_alike(
        &LargePastTheBoundCodec,
        &vec![b'a'; LargePastTheBoundCodec::INPUT_BYTES],
    );
}
