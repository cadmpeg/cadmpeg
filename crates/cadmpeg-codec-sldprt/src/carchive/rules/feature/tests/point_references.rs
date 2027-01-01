// SPDX-License-Identifier: Apache-2.0
//! The data objects of reference points.

use std::collections::HashMap;
use std::io::Write;

use crate::carchive::reader::{PointPlace, Stop, WalkedEntity, WalkedPoint};
use crate::carchive::rules::feature::{alongcurvepoint, edgecentrepoint, facecenterpt, BLOB_MARK};
use crate::test_support::carchive::{declaration, read_with_classes};
use cadmpeg_test_support::bytes::push_fields;

/// A component without an identity, in place of the curve or the circle.
fn component() -> Vec<u8> {
    let mut bytes = declaration("moCompSolidBody_c");
    bytes.extend(declaration("moUnitComponent_c"));
    push_fields(&mut bytes, "02 00 00 00 00*39 ff*16 00*20 00*2");
    bytes
}

fn body() -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"x").unwrap();
    let compressed = encoder.finish().unwrap();
    let length = u32::try_from(compressed.len()).unwrap();
    let mut bytes = vec![0];
    bytes.extend((length + 29).to_le_bytes());
    bytes.push(0);
    bytes.extend((length + 24).to_le_bytes());
    bytes.extend(BLOB_MARK);
    bytes.extend([0; 12]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(length.to_le_bytes());
    bytes.extend(compressed);
    bytes
}

/// The values after the compressed body, and the reference that the walk keeps.
fn along(zeros: usize, mode: u32, count: u32) -> Option<([f64; 2], Vec<WalkedPoint>)> {
    let mut bytes = component();
    for end in [0.0_f64, 2.5] {
        bytes.extend(end.to_le_bytes());
    }
    bytes.push(1);
    bytes.extend(body());
    bytes.extend([0xff; 8]);
    bytes.extend(vec![0; zeros]);
    for value in [33.3_f64, 0.012_7] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(mode.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    read_with_classes(&bytes, HashMap::new(), 2, Some(16_000), |reader| {
        let read = alongcurvepoint(reader).ok()?;
        assert_eq!(reader.p, bytes.len());
        assert_eq!(read.get("mode").as_int(), Some(mode.into()));
        assert_eq!(read.get("count").as_int(), Some(count.into()));
        let values = ["percentage", "distance"].map(|name| read.get(name).as_f64().unwrap());
        Some((values, reader.point_references.clone()))
    })
}

#[test]
fn a_point_along_a_curve_keeps_its_distance() {
    let (values, points) = along(6, 0, 1).unwrap();
    assert_eq!(values, [33.3, 0.012_7]);
    let [point] = &points[..] else {
        panic!("one reference")
    };
    assert_eq!(point.place, PointPlace::AlongCurve(0.012_7));
    assert_eq!(point.entity, Some(WalkedEntity::Body(None)));
    // Another mode does not place the point by the distance, and several points have no one place.
    for (mode, count) in [(1, 1), (0, 3)] {
        let (values, points) = along(6, mode, count).unwrap();
        assert_eq!(values, [33.3, 0.012_7]);
        assert!(points.is_empty());
    }
}

#[test]
fn a_point_at_the_center_of_an_edge_keeps_the_edge() {
    let mut bytes = component();
    bytes.extend([0; 4]);
    read_with_classes(&bytes, HashMap::new(), 2, Some(16_000), |reader| {
        edgecentrepoint(reader).unwrap();
        assert_eq!(reader.p, bytes.len());
        let point = WalkedPoint {
            end: bytes.len() - 4,
            place: PointPlace::EdgeCenter,
            entity: Some(WalkedEntity::Body(None)),
        };
        assert_eq!(reader.point_references, [point]);
    });
}

/// The face reference takes four zero bytes as its padding, also where they open the handle block.
#[test]
fn a_point_at_the_center_of_a_face_reads_the_block_from_its_first_zero_byte() {
    let left = |zeros: usize| {
        let mut bytes = vec![0; 4 + 2 + zeros];
        push_fields(
            &mut bytes,
            "u32:9 00*4 ff*4 00*4 i32:-12345 i32:-12345 00*4 u32:9000 00*8 \
             f64:-1 f64:1 f64:1 f64:-1 00*4 u32:3 00*6 01 80 11*8",
        );
        let classes = HashMap::from([(1, "moRefAxis_c".into())]);
        read_with_classes(&bytes, classes, 2, Some(9000), |reader| {
            // The four bytes that a reference read before its own null pointer.
            reader.p = 4;
            facecenterpt(reader).map(|_| bytes.len() - reader.p)
        })
    };
    assert_eq!(left(10), Ok(10));
    assert_eq!(left(6), Ok(10));
    assert!(matches!(left(4), Err(Stop::Bad(_))));
}
