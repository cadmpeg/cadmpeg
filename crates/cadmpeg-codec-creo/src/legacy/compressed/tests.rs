// SPDX-License-Identifier: Apache-2.0

use super::{expand, DirectoryRow, StoredRegion};
use crate::test_support::legacy_assembly::compress;

/// A banner line and the bytes that stand for the section directory.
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
