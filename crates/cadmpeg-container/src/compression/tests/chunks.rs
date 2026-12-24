// SPDX-License-Identifier: Apache-2.0

use crate::compression::write_chunks;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, DecodePolicy, ExpandSpec};
use cadmpeg_core::CodecError;
use cadmpeg_test_support::zip_fixture;

/// An expansion must not treat a SHORT read as end of stream, nor an error as one.
///
/// This drives the expansion loop directly instead of through a decoder, and that is the
/// point. The obvious fixture -- a
/// payload larger than one 16 KiB chunk -- does NOT hold this property: measured, both
/// `flate2` and `ruzstd` return exact 16 384-byte reads until the tail at 20 KB and at
/// 200 KB (`16384 x 12, 3392, 0`), so a plant that returns after the first short read is a
/// no-op on every fixture in this file. It is not a no-op on real input -- a large enough
/// deflate member makes `flate2` return MID-STREAM short reads, and the member then decodes
/// truncated -- but sizing a fixture until a dependency
/// happens to fragment is a test of that dependency's buffering, not of this function,
/// and it would go quiet the next time `flate2` changed.
///
/// A chunk reader is permitted to return fewer bytes than the buffer holds at any time
/// and `0` only at end of stream, so the reader below is a conforming one that exercises
/// exactly the contract.
#[test]
fn an_expansion_is_not_defeated_by_a_short_read_or_an_error() {
    let plain = zip_fixture::zstd_golden_plaintext();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&plain, &arena, &DecodePolicy::default()).expect("root");
    let spec = ExpandSpec::Exact(u64_from_index(plain.len()));

    // Short reads must be reassembled in full.
    for step in [1_usize, 7, 4096] {
        let mut rest = plain.as_slice();
        let mut writer = ctx.begin_expand(spec).expect("the size fits the policy");
        write_chunks(&mut writer, |chunk| {
            let n = step.min(chunk.len()).min(rest.len());
            chunk[..n].copy_from_slice(&rest[..n]);
            rest = &rest[n..];
            Ok(n)
        })
        .expect("expansion succeeds");
        let view = writer.finalize().expect("the size is exact");
        assert_eq!(
            view.window(),
            plain.as_slice(),
            "a {step}-byte read cadence lost bytes"
        );
    }

    // A mid-stream error must propagate, not read as end of stream.
    let mut served = 0_usize;
    let mut writer = ctx.begin_expand(spec).expect("the size fits the policy");
    let result = write_chunks(&mut writer, |chunk| {
        if served >= 4096 {
            return Err(CodecError::Malformed(
                "planted mid-stream read error".into(),
            ));
        }
        let n = 4096.min(chunk.len());
        chunk[..n].copy_from_slice(&plain[served..served + n]);
        served += n;
        Ok(n)
    });
    assert!(
        matches!(&result, Err(CodecError::Malformed(message)) if message == "planted mid-stream read error"),
        "a mid-stream read error was swallowed: {result:?}"
    );
}
