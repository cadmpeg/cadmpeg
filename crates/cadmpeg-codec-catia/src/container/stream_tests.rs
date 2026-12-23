// SPDX-License-Identifier: Apache-2.0
//! Logical order of the E5 stream and the counted vertex tables.

use super::{Descriptor, Extent, InnerDir, OUTER_MAGIC};
use crate::test_support::test_e5::append_e5_record;

/// An outer file whose body starts at byte 32 and holds `body`.
fn outer_with_preamble(body: &[u8]) -> Vec<u8> {
    let start = 32_u32;
    let directory = 512_u32;
    let mut bytes = vec![0_u8; 32];
    bytes[..OUTER_MAGIC.len()].copy_from_slice(OUTER_MAGIC);
    bytes[8..12].copy_from_slice(&directory.to_be_bytes());
    bytes[12..16].copy_from_slice(&start.to_be_bytes());
    bytes.extend_from_slice(body);
    bytes.resize(512 + 32, 0);
    bytes
}

#[test]
fn fragmented_e5_stream_follows_the_logical_extent_order() {
    let mut records = Vec::new();
    for id in 0..24 {
        append_e5_record(&mut records, 0xfe, id, &[0]);
    }
    let cut = 14 * 12 + 5;
    let mut stored = records[cut..].to_vec();
    stored.push(0);
    let tail_at = 32;
    let head_at = tail_at + stored.len();
    stored.extend_from_slice(&records[..cut]);
    let data = outer_with_preamble(&stored);
    let fits = |value: usize| u32::try_from(value).expect("fixture value fits u32");
    let extent = |start: usize, length: usize| Extent {
        phys_off: fits(start),
        phys_len: fits(length),
        trailing_word: 0,
    };
    let outer = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![Descriptor {
            name: "Cont".to_owned(),
            desc_offset: 0,
            extents: vec![extent(head_at, cut), extent(tail_at, records.len() - cut)],
        }],
    };
    let body = super::outer_body_range(&data).expect("bounded outer body");
    let select = |outer: Option<&InnerDir>| {
        crate::test_support::with_service_context(|ctx| {
            super::select_e5_records(ctx, &data, outer, Some(&body), &[])
        })
        .expect("service resource budget")
        .expect("coherent record walk")
    };
    assert_ne!(select(None).bytes(&data), records);
    let logical = select(Some(&outer));
    assert_eq!(logical.bytes(&data), records);
    assert_eq!(logical.file_offset(0), Some(head_at));
    assert_eq!(logical.file_offset(cut), Some(tail_at));
    assert_eq!(logical.file_offset(records.len()), None);
}

#[test]
fn counted_vertex_tables_require_every_declared_row() {
    let row = |value: f32| {
        let mut bytes = super::VERTEX_MARKER.to_vec();
        for _ in 0..3 {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    };
    let mut data = vec![0x01, 0x06, 0x02];
    data.extend(row(1.0));
    data.extend(row(2.0));
    data.extend_from_slice(&[0x01, 0x06, 0xff, 0x01, 0x00, 0x00, 0x00]);
    data.extend(row(3.0));
    data.extend_from_slice(&[0x01, 0x06, 0x02]);
    data.extend(row(4.0));
    data.push(0);
    data.extend(row(5.0));
    let tables: Vec<Vec<f64>> = super::counted_vertex_tables(&data)
        .iter()
        .map(|table| table.iter().map(|point| point.get().x).collect())
        .collect();
    assert_eq!(tables, [vec![1.0, 2.0], vec![3.0]]);
}
