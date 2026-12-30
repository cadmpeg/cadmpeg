// SPDX-License-Identifier: Apache-2.0

use super::{expand, DirectoryRow, StoredRegion};
use crate::test_support::legacy_assembly::compress;

const HEAD: &[u8] = b"#Pro/ENGINEER\n@Toc\n";

fn row(
    raw_name: &str,
    offset: usize,
    length: usize,
    stored: Option<(usize, usize)>,
) -> DirectoryRow {
    DirectoryRow {
        raw_name: raw_name.to_owned(),
        offset,
        length,
        stored: stored.map(|(offset, length)| StoredRegion { offset, length }),
    }
}

#[test]
fn a_body_without_a_compressed_region_stays_as_stored() {
    let data = [HEAD, b"#Alpha\nab\n"].concat();
    crate::decode::with_service_context(|ctx| {
        let rows = vec![row("Alpha", HEAD.len(), 10, None)];
        assert!(expand(ctx, &data, 0, rows).expect("bounded").is_none());
    });
}

#[test]
fn an_expanded_section_moves_the_sections_after_it() {
    let expansion = format!("#Alpha\n{}\n", "abc".repeat(200)).into_bytes();
    let stored = compress(&expansion);
    let plain = b"#Beta\nab\n";
    let data = [HEAD, &stored, plain, b"#END_OF_UGC\n"].concat();
    let start = HEAD.len();
    let rows = vec![
        row("Beta", start + stored.len(), plain.len(), None),
        row("Alpha", start, stored.len(), None),
        row("Past", data.len(), 1, None),
    ];
    crate::decode::with_service_context(|ctx| {
        let file = expand(ctx, &data, 0, rows.clone())
            .expect("bounded")
            .expect("a compressed region");
        assert_eq!(
            file.bytes,
            [HEAD, &expansion, plain, b"#END_OF_UGC\n"].concat()
        );
        assert_eq!(
            file.rows,
            [
                row("Alpha", start, expansion.len(), Some((start, stored.len()))),
                row("Beta", start + expansion.len(), plain.len(), None),
            ]
        );
        assert!(file.losses.is_empty());
    });
}

#[test]
fn a_region_that_does_not_expand_keeps_its_stored_bytes() {
    let other_header = compress(b"#Beta\nab\n");
    let undefined_code = [0x1f, 0x9d, 0x90, 0x41, 0x58, 0x02];
    for stored in [&other_header[..], &undefined_code] {
        let data = [HEAD, stored].concat();
        let rows = vec![row("Alpha", HEAD.len(), stored.len(), None)];
        crate::decode::with_service_context(|ctx| {
            let file = expand(ctx, &data, 0, rows.clone())
                .expect("bounded")
                .expect("a compressed region");
            assert_eq!(file.bytes, data);
            assert_eq!(file.rows, rows);
            let lost = file.losses.iter().map(|loss| loss.section_offset);
            assert_eq!(lost.collect::<Vec<_>>(), [HEAD.len()]);
        });
    }
}

#[test]
fn a_stream_after_the_banner_line_expands_as_the_rest_of_the_file() {
    let banner = b"#Pro/ENGINEER\n";
    let body = b"@Solid 1 0\n#END_OF_UGC\n";
    let data = [&banner[..], &compress(body)].concat();
    crate::decode::with_service_context(|ctx| {
        let file = expand(ctx, &data, 0, Vec::new())
            .expect("bounded")
            .expect("a compressed region");
        assert_eq!(file.bytes, [&banner[..], body].concat());
        assert!(file.rows.is_empty());
    });
}

#[test]
fn a_legacy_compressed_section_above_per_expand_allowance_is_skipped_with_a_loss() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::unknown::part::Cause;

    let big = b"#Alpha\n0123456789abcdef0123456789abcdef\n";
    let small = b"#Beta\nab\n";
    let stored_big = compress(big);
    let stored_small = compress(small);
    let data = [HEAD, &stored_big, &stored_small].concat();
    let start_big = HEAD.len();
    let start_small = start_big + stored_big.len();
    let rows = vec![
        row("Alpha", start_big, stored_big.len(), None),
        row("Beta", start_small, stored_small.len(), None),
    ];

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 16;
    let (ctx, _) = DecodeContext::from_root_bytes(&data, &arena, &policy).expect("root");

    let file = expand(&ctx, &data, 0, rows)
        .expect("oversized legacy section degrades instead of refusing the file")
        .expect("compressed regions");
    assert_eq!(file.losses.len(), 1);
    assert_eq!(file.losses[0].section_offset, start_big);
    assert_eq!(file.losses[0].cause, Cause::Undecoded);
    assert_eq!(file.rows.len(), 2);
    assert_eq!(file.rows[0].stored, None);
    assert_eq!(
        &file.bytes[file.rows[0].offset..file.rows[0].offset + file.rows[0].length],
        stored_big.as_slice()
    );
    assert_eq!(
        file.rows[1].stored,
        Some(StoredRegion {
            offset: start_small,
            length: stored_small.len()
        })
    );
    assert_eq!(
        &file.bytes[file.rows[1].offset..file.rows[1].offset + file.rows[1].length],
        small.as_slice()
    );
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn legacy_compressed_section_propagates_session_decompression_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    let banner = b"#Pro/ENGINEER\n";
    let body = b"@Solid 1 0\n#END_OF_UGC\n";
    let data = [&banner[..], &compress(body)].concat();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total = 4;
    let (ctx, _) = DecodeContext::from_root_bytes(&data, &arena, &policy).expect("root");

    let Err(error) = expand(&ctx, &data, 0, Vec::new()) else {
        panic!("session limit is fatal");
    };
    assert!(matches!(
        error,
        cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.dimension == ResourceDimension::DecompressedBytes
    ));
}

#[test]
fn a_monolithic_legacy_body_above_per_expand_allowance_is_skipped_with_a_loss() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::unknown::part::Cause;

    let banner = b"#Pro/ENGINEER\n";
    let body = b"@Solid 1 0\n0123456789abcdef\n#END_OF_UGC\n";
    let stored = compress(body);
    let data = [&banner[..], &stored].concat();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 12;
    let (ctx, _) = DecodeContext::from_root_bytes(&data, &arena, &policy).expect("root");

    let file = expand(&ctx, &data, 0, Vec::new())
        .expect("oversized monolithic body degrades instead of refusing the file")
        .expect("compressed body");
    assert_eq!(file.bytes, data);
    assert_eq!(file.losses.len(), 1);
    assert_eq!(file.losses[0].section_offset, banner.len());
    assert_eq!(file.losses[0].cause, Cause::Undecoded);
    assert!(ctx.resource_refusal().is_none());
}
