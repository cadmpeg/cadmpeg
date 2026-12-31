//! Byte-level tests of the reference rules.

use super::{handle_only, handle_only_at, ref_, vertexref};
use crate::carchive::reader::Stop;
use crate::layout::identity_reference_header as header;
use crate::test_support::carchive::read_with_classes;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

/// The version of a reference is that of its data, which can be older than the file's.
#[test]
fn a_reference_trailer_holds_a_version_from_3000_up() {
    for version in [3000, 5800, 14_000] {
        for trailer in ["00*2", "00*4", "00*8 00*2", "00*8 00*6", "00*8"] {
            let mut bytes = vec![0; 38];
            bytes[..4].copy_from_slice(&1_u32.to_le_bytes());
            bytes[header::MARKER..][..header::MARKER_VALUE.len()]
                .copy_from_slice(&header::MARKER_VALUE);
            push_fields(
                &mut bytes,
                &format!("{trailer} u32:{version} 00*4 01 80 00*8"),
            );
            let classes = HashMap::from([(1, "suObList".into())]);
            let left = read_with_classes(&bytes, classes, 2, Some(14_000), |reader| {
                reader.open.push(("moEdgeRef_c".into(), 0));
                ref_(reader).map(|_| bytes.len() - reader.p)
            });
            assert_eq!(left.expect("the reference"), 10, "{version} {trailer}");
        }
    }
}

/// u32 `1` can stand between two zero words before the handle run.
#[test]
fn a_handle_only_reference_can_hold_a_word_before_its_run() {
    let end = |gap: &str| {
        let mut bytes = Vec::new();
        push_fields(
            &mut bytes,
            &format!(
                "00 00 01 00*7 00 00 {gap} i32:-12345 i32:-12345 i32:-12345 00*4 u32:16000 00*12 \
                 ff*4 f64:0.5"
            ),
        );
        read_with_classes(&bytes, HashMap::new(), 2, Some(16_000), |reader| {
            assert!(handle_only_at(reader));
            handle_only(reader).map(|()| bytes.len() - reader.p)
        })
    };
    assert_eq!(end("00*14"), Ok(8));
    assert_eq!(end("00*2 00*4 u32:1 00*4"), Ok(8));
    for gap in ["00*4 u32:1 00*6", "00*2 00*4 u32:2 00*4"] {
        assert!(matches!(end(gap), Err(Stop::Bad(_))));
    }
}

/// A hop with a feature object in place of its owner word.
const HOP: &str = "01 80 02 80 00*6";

/// Reads a vertex reference of one hop, then `tail`, which stands in an edge reference of
/// `edge_hops` hops. Returns where the vertex reference ends.
fn vertex_end(version: u32, edge_hops: u32, tail: &str) -> Result<usize, Stop> {
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        &format!("00*8 u32:{edge_hops} 00*24 03 80 ff*8 u32:1 00*26 {HOP} {tail}"),
    );
    let classes = HashMap::from([
        (1, "moSurfaceIdRep_c".into()),
        (2, "sgPGMSectionHandles_c".into()),
        (3, "moVertexRef_c".into()),
    ]);
    read_with_classes(&bytes, classes, 9, Some(version), |reader| {
        reader.open.push(("moEdgeRef_c".into(), 0));
        reader.open.push(("moVertexRef_c".into(), 36));
        reader.p = 38;
        vertexref(reader).map(|_| reader.p)
    })
}

/// The bytes before the tail of [`vertex_end`].
const VERTEX_LEAD: usize = 38 + 38 + 10;

/// The hops of an edge follow those of the vertex that it holds.
#[test]
fn a_vertex_ends_before_the_hops_that_its_edge_counts() {
    let hops = format!("00*8 {HOP} {HOP} 00*4 07*8");
    assert_eq!(vertex_end(8000, 2, &hops), Ok(VERTEX_LEAD + 8));
    for (version, count) in [(8000, 3), (12_000, 2)] {
        assert!(matches!(
            vertex_end(version, count, &hops),
            Err(Stop::Bad(_))
        ));
    }
}

#[test]
fn a_vertex_trailer_can_hold_the_word_4_before_its_point() {
    let point = "f64:1 f64:2 f64:3";
    for word in [0, 3, 4] {
        let tail = format!("u32:{word} 00*4 u32:17000 00*4 u32:1 {point}");
        assert_eq!(vertex_end(17_000, 0, &tail), Ok(VERTEX_LEAD + 20 + 24));
    }
    for tail in [
        format!("u32:4 00*4 u32:1 {point}"),
        format!("u32:5 00*4 u32:17000 00*4 u32:1 {point}"),
    ] {
        assert!(matches!(vertex_end(17_000, 0, &tail), Err(Stop::Bad(_))));
    }
}
