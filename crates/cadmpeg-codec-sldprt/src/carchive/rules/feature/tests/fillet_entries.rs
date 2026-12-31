// SPDX-License-Identifier: Apache-2.0
use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::{fillet_dim, fillet_tail, FILLET_END, FILLET_END_HEAD};
use crate::test_support::carchive::read_with_classes;
use std::collections::HashMap;

/// A radius entry of `swVersion` 5000: its two words, its radius, an edge whose component names
/// no entity, and the 58 zero bytes after the edge.
fn entry() -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend(0.002_f64.to_le_bytes());
    bytes.extend([1, 0x80, 2, 0x80]);
    let mut component = [0; 43];
    component[0] = 2;
    bytes.extend(component);
    bytes.extend([0; 1 + 2]);
    bytes.extend([0; 58]);
    bytes
}

/// The edges of all entries take map indices, and the end block stands behind the last entry.
#[test]
fn a_fillet_of_version_5000_reads_every_entry_with_a_short_tail() {
    let classes = [(1, "moCompEdge_c".into()), (2, "moUnitComponent_c".into())];
    for count in 1..=3 {
        let entries = entry().repeat(count);
        let mut bytes = entries.clone();
        bytes.extend(&FILLET_END[..FILLET_END_HEAD]);
        bytes.extend([1, 0x80]);
        let classes = HashMap::from(classes.clone());
        let read = read_with_classes(&bytes, classes, 20, Some(5000), |reader| {
            let count = u32::try_from(count).expect("a small count");
            fillet_tail::read_entries(reader, count)
                .map(|()| (reader.p, reader.counter, fillet_tail::short_end_len(reader)))
        });
        let objects = 2 * u32::try_from(count).expect("a small count");
        assert_eq!(
            read,
            Ok((entries.len(), 20 + objects, Some(FILLET_END_HEAD)))
        );
    }
}

/// The edge of a dimension at `ends` zero bytes before the positions of its two vertices, then the
/// bytes `next`.
fn edge_dimension(zeros: usize, ends: [u32; 2], next: &[u8]) -> Vec<u8> {
    let mut bytes = vec![1, 0x80, 2, 0x80];
    let mut component = [0; 43];
    component[0] = 2;
    bytes.extend(component);
    bytes.extend([0; 1 + 2]);
    bytes.extend(vec![0; zeros]);
    for end in ends {
        bytes.extend(end.to_le_bytes());
    }
    bytes.extend(next);
    bytes
}

fn dimension_end(bytes: &[u8], version: u32) -> Result<usize, Stop> {
    let classes = HashMap::from([
        (1, "moCompEdge_c".into()),
        (2, "moUnitComponent_c".into()),
        (3, "moEdgeDim_c".into()),
    ]);
    read_with_classes(bytes, classes, 20, Some(version), |reader| {
        fillet_dim(reader).map(|_| reader.p)
    })
}

/// The tail of an edge dimension names the edge's two vertices by their positions in the list of
/// vertex dimensions, whatever the positions are.
#[test]
fn an_edge_dimension_ends_after_the_positions_of_its_two_vertices() {
    for (version, zeros) in [(9000, 58), (10_000, 62)] {
        for ends in [[0, 1], [1, 2], [2, 3], [4, 5], [7, 0], [10, 11]] {
            let bytes = edge_dimension(zeros, ends, &[3, 0x80]);
            assert_eq!(
                dimension_end(&bytes, version),
                Ok(bytes.len() - 2),
                "{version} {ends:?}"
            );
        }
    }
}

#[test]
fn an_edge_dimension_without_its_two_vertex_positions_is_refused() {
    let next = [3, 0x80];
    for bytes in [
        edge_dimension(62, [4, 4], &next),
        edge_dimension(60, [4, 5], &next),
        edge_dimension(62, [4, 5000], &next),
        edge_dimension(62, [4, 5], &[7, 7]),
    ] {
        assert!(matches!(dimension_end(&bytes, 10_000), Err(Stop::Bad(_))));
    }
}

/// A dimension that has lost its edge states no vertex positions.
#[test]
fn an_edge_dimension_without_an_edge_ends_after_two_empty_positions() {
    let next = [3, 0x80];
    let lost = [u32::MAX; 2];
    for (version, zeros) in [(9000, 58), (10_000, 62), (16_000, 62)] {
        let bytes = edge_dimension(zeros, lost, &next);
        assert_eq!(
            dimension_end(&bytes, version),
            Ok(bytes.len() - 2),
            "{version}"
        );
    }
    for bytes in [
        edge_dimension(62, [u32::MAX, 1], &next),
        edge_dimension(20, lost, &next),
        edge_dimension(62, lost, &[7, 7]),
    ] {
        assert!(matches!(dimension_end(&bytes, 10_000), Err(Stop::Bad(_))));
    }
}
