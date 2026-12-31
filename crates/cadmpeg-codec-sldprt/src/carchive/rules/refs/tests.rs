//! Byte-level tests of the reference rules.

use super::ref_;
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

/// An identity hop with a tagged `moFR_c` that names no document, and four own bytes.
const HOP: &str = "03 80 00*2 04 80 00*2 u32:31 u32:77 u32:5";

fn marker() -> String {
    header::MARKER_VALUE
        .map(|byte| format!("{byte:02x}"))
        .join(" ")
}

/// An edge reference of `hops` hops whose vertex reference holds two counted hops, then the bytes
/// `end`.
fn edge_with_vertex(hops: u32, end: &str) -> Vec<u8> {
    let marker = marker();
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        &format!("01 80 u32:16 00*4 u32:{hops} u32:516 00*4 {marker}"),
    );
    push_fields(
        &mut bytes,
        &format!("02 80 ff*8 u32:2 u32:516 00*4 {marker} 00*2 {HOP} {HOP} 00*8"),
    );
    push_fields(&mut bytes, &format!("{HOP} {HOP} {HOP} {end}"));
    bytes
}

fn edge_end(bytes: &[u8], version: u32) -> Result<usize, Stop> {
    let classes = HashMap::from([
        (1, "moEdgeRef_c".into()),
        (2, "moVertexRef_c".into()),
        (3, "moSimpleEdgeIdRep_c".into()),
        (4, "moFR_c".into()),
        (5, "suObList".into()),
    ]);
    read_with_classes(bytes, classes, 20, Some(version), |reader| {
        reader.ptr(Some(&["moEdgeRef_c"])).map(|_| reader.p)
    })
}

/// Below `swVersion` 10000 the hops after a vertex's eight zero bytes are those of its edge, which
/// four zero bytes end, whatever object follows.
#[test]
fn an_edge_below_version_10000_takes_the_hops_after_its_vertex() {
    for next in ["01 80 00*8", "05 80 00*8", "01 00 05 80 00*8"] {
        let bytes = edge_with_vertex(3, &format!("00*4 {next}"));
        let mut tail = Vec::new();
        push_fields(&mut tail, next);
        assert_eq!(
            edge_end(&bytes, 9000),
            Ok(bytes.len() - tail.len()),
            "{next}"
        );
    }
}

#[test]
fn an_edge_whose_hops_are_not_those_after_its_vertex_is_refused() {
    for (hops, version) in [(2, 9000), (4, 9000), (3, 10_000)] {
        let bytes = edge_with_vertex(hops, "00*4 05 80 00*8");
        assert!(
            matches!(edge_end(&bytes, version), Err(Stop::Bad(_))),
            "{hops} {version}"
        );
    }
}

fn vertex_end(trailer: &str) -> Result<usize, Stop> {
    let marker = marker();
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        &format!("02 80 ff*8 u32:1 u32:512 00*4 {marker} 00*2 {HOP} {trailer}"),
    );
    let classes = HashMap::from([
        (2, "moVertexRef_c".into()),
        (3, "moSimpleEdgeIdRep_c".into()),
        (4, "moFR_c".into()),
    ]);
    read_with_classes(&bytes, classes, 20, Some(17_000), |reader| {
        reader.ptr(None).map(|_| bytes.len() - reader.p)
    })
}

/// The trailer word `4` stands before the version, u32 `0`, u32 `1` and the vertex's point.
#[test]
fn a_vertex_trailer_can_hold_the_word_4_before_the_version() {
    let point = "f64:0.5 f64:1.5 f64:2.5";
    for word in 0..=4 {
        let trailer = format!("u32:{word} 00*4 u32:17000 00*4 u32:1 {point} 00*2");
        assert_eq!(vertex_end(&trailer), Ok(2), "{word}");
    }
    for refused in [
        format!("u32:5 00*4 u32:17000 00*4 u32:1 {point} 00*2"),
        format!("u32:4 00*4 u32:17001 00*4 u32:1 {point} 00*2"),
        format!("u32:4 00*4 u32:17000 u32:1 u32:1 {point} 00*2"),
    ] {
        assert!(
            matches!(vertex_end(&refused), Err(Stop::Bad(_))),
            "{refused}"
        );
    }
}
