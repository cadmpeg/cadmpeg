// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use super::{increasing_interval, open_uuid_list, read_finite, read_finite_array, Uuid};
use crate::chunks::{ArchiveVersion, BoundedReader, FramingError};
use cadmpeg_ir::scalar::{FiniteBinary32, FiniteReal, FiniteVector};

#[test]
fn read_finite_refuses_a_nonfinite_value_at_its_first_byte() {
    let mut bytes = vec![0xa5, 0xa5, 0xa5];
    let value_offset = bytes.len();
    bytes.extend(f64::NAN.to_le_bytes());
    bytes.extend(1.5_f64.to_le_bytes());
    let mut reader = BoundedReader::new(&bytes, 3, bytes.len()).expect("bounded reader");
    let error = read_finite(&mut reader, "witness").expect_err("nonfinite value");
    assert_eq!(
        error,
        FramingError::structural(value_offset, "witness is not finite")
    );

    let mut reader = BoundedReader::new(&bytes, 11, bytes.len()).expect("bounded reader");
    assert_eq!(
        read_finite(&mut reader, "witness"),
        Ok(crate::test_support::finite(1.5))
    );
}

#[test]
fn read_finite_array_refuses_nonfinite_at_first_byte_for_f64_and_f32() {
    let mut bytes = vec![0xaa; 2];
    let f64_offset = bytes.len();
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend(f64::NAN.to_le_bytes());
    let mut reader = BoundedReader::new(&bytes, f64_offset, bytes.len()).expect("reader");
    assert_eq!(
        read_finite_array::<2, FiniteReal>(&mut reader, "point2"),
        Err(FramingError::structural(f64_offset, "point2 is not finite"))
    );

    let mut bytes = vec![0xaa; 2];
    let f32_offset = bytes.len();
    bytes.extend(0.25_f32.to_le_bytes());
    bytes.extend(f32::INFINITY.to_le_bytes());
    bytes.extend(0.5_f32.to_le_bytes());
    bytes.extend(1.0_f32.to_le_bytes());
    let mut reader = BoundedReader::new(&bytes, f32_offset, bytes.len()).expect("reader");
    assert_eq!(
        read_finite_array::<4, FiniteBinary32>(&mut reader, "color"),
        Err(FramingError::structural(f32_offset, "color is not finite"))
    );
}

#[test]
fn increasing_interval_accepts_strictly_increasing_and_refuses_degenerate() {
    let ok = FiniteVector::new([1.0, 2.0]).expect("finite");
    assert!(matches!(increasing_interval(ok, 7, "domain"), Ok(v) if v == ok));
    for bad in [[2.0, 2.0], [3.0, 1.0]] {
        let interval = FiniteVector::new(bad).expect("finite");
        assert!(increasing_interval(interval, 7, "domain").is_err());
    }
}

#[test]
fn open_uuid_list_reports_unsupported_version_at_body_start() {
    let archive = ArchiveVersion::V5;
    let mut payload = Vec::new();
    payload.extend(2_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    let chunk = crate::test_support::test_dump::long_chunk(archive, super::ANONYMOUS, &payload);
    let mut reader = BoundedReader::new(&chunk, 0, chunk.len()).expect("reader");
    let err = open_uuid_list(&mut reader, archive, "UUID list", 1 << 16).expect_err("bad major");
    assert!(
        matches!(err, FramingError::Unsupported { offset: 12, .. }),
        "{err:?}"
    );
}

/// `to_wire` inverts `from_wire` on the mixed-endian group transposition.
#[test]
fn wire_and_canonical_forms_round_trip() {
    let canonical = Uuid::from_canonical([
        0x05, 0x59, 0x73, 0x3b, 0x53, 0x32, 0x49, 0xd1, 0xa9, 0x36, 0x05, 0x32, 0xac, 0x76, 0xad,
        0xe5,
    ]);
    let wire = canonical.to_wire();
    assert_eq!(
        wire,
        [
            0x3b, 0x73, 0x59, 0x05, 0x32, 0x53, 0xd1, 0x49, 0xa9, 0x36, 0x05, 0x32, 0xac, 0x76,
            0xad, 0xe5,
        ]
    );
    assert_eq!(Uuid::from_wire(wire), canonical);
}

#[test]
fn uuid_text_reads_with_and_without_braces_and_hyphens() {
    let uuid = Uuid::from_canonical([
        0x4e, 0xd7, 0xd4, 0xdd, 0xe9, 0x47, 0x11, 0xd3, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22,
        0xf0,
    ]);
    for text in [
        "4ed7d4dd-e947-11d3-bfe5-0010830122f0",
        "{4ED7D4DD-E947-11D3-BFE5-0010830122F0}",
        " 4ED7D4DDE94711D3BFE50010830122F0\n",
    ] {
        assert_eq!(Uuid::from_text(text), Some(uuid), "{text:?}");
    }
    for text in [
        "",
        "4ed7d4dd-e947-11d3-bfe5-0010830122f",
        "4ed7d4dd-e947-11d3-bfe5-0010830122f00",
        "4ed7d4dd-e947-11d3-bfe5-0010830122g0",
    ] {
        assert_eq!(Uuid::from_text(text), None, "{text:?}");
    }
}
