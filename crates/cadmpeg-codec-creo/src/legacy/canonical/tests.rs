// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::NativeRecord;
use serde::Serialize;

use super::CanonicalRecord;
use crate::legacy::{
    Continuation, IntegerCode, LegacyCode, NumericPayload, NumericRun, ObjectPayload, ObjectRecord,
    Real, RealCode, StringCode, StringPayload, StringValue, Type3Code, Type5Code, ValueRecord,
};
use std::num::NonZeroUsize;

fn assert_matches_generic<T: Serialize>(record: &T, canonical: Option<CanonicalRecord>) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).expect("test root");
    let mut namespace = NativeNamespace::default();
    namespace
        .set_arena(&ctx, "records", std::slice::from_ref(record))
        .expect("generic canonical text");
    let generic = &namespace.arenas().values().next().expect("one arena")[0];
    let canonical = canonical.expect("canonical text");
    let direct =
        NativeRecord::from_canonical_flat(&ctx, &canonical.id, canonical.text, canonical.depth)
            .expect("direct canonical text");
    assert_eq!(&direct, generic);
}

fn value<K: LegacyCode>(name: &str, parent: Option<usize>, payload: K::Payload) -> ValueRecord<K> {
    ValueRecord {
        name: name.to_owned(),
        attribute_id: 7,
        scope_offset: 12,
        parent,
        depth: 3,
        payload,
        offset: 345,
    }
}

#[test]
fn numeric_records_write_the_generic_canonical_text() {
    for bits in [
        0.0_f64.to_bits(),
        (-0.0_f64).to_bits(),
        1.0_f64.to_bits(),
        (-2.5_f64).to_bits(),
        0.1_f64.to_bits(),
        1e300_f64.to_bits(),
        1e-300_f64.to_bits(),
        123_456_789_012_345_680.0_f64.to_bits(),
        f64::MIN_POSITIVE.to_bits(),
    ] {
        let real = Real::from_bits(bits);
        let record = value::<RealCode>("x", Some(9), NumericPayload::Scalar { value: real });
        assert_matches_generic(&record, record.canonical());
        let array = NumericPayload::array(
            vec![2, 2],
            vec![
                NumericRun {
                    count: 3,
                    value: real,
                },
                NumericRun {
                    count: 1,
                    value: Real::from_bits((-0.0_f64).to_bits()),
                },
            ],
        )
        .expect("runs fill the extents");
        let record = value::<RealCode>("matrix", None, array);
        assert_matches_generic(&record, record.canonical());
    }
    for integer in [0, -1, i32::MIN, i32::MAX] {
        let record = value::<IntegerCode>(
            "a \"quoted\"\tname\u{1}",
            None,
            NumericPayload::Scalar { value: integer },
        );
        assert_matches_generic(&record, record.canonical());
    }
    let empty = value::<Type5Code>(
        "header",
        Some(0),
        NumericPayload::Empty {
            dimensions: vec![3, 0, u32::MAX],
        },
    );
    assert_matches_generic(&empty, empty.canonical());
    let zero_extent = value::<Type5Code>(
        "none",
        None,
        NumericPayload::array(vec![0], Vec::new()).expect("no runs fill no extent"),
    );
    assert_matches_generic(&zero_extent, zero_extent.canonical());
}

#[test]
fn a_non_finite_real_has_no_direct_text() {
    let record = value::<RealCode>(
        "x",
        None,
        NumericPayload::Scalar {
            value: Real::from_bits(f64::NAN.to_bits()),
        },
    );
    assert!(record.canonical().is_none());
}

#[test]
fn object_records_write_the_generic_canonical_text() {
    for payload in [
        ObjectPayload::Arrow,
        ObjectPayload::Inline,
        ObjectPayload::Null,
        ObjectPayload::Array {
            dimensions: vec![2],
            elements: vec![
                "creo:legacy_ascii:object#1".to_owned(),
                "creo:legacy_ascii:object#2".to_owned(),
            ],
        },
        ObjectPayload::Array {
            dimensions: vec![3, 1],
            elements: vec!["creo:legacy_ascii:object#1".to_owned()],
        },
        ObjectPayload::Array {
            dimensions: Vec::new(),
            elements: Vec::new(),
        },
        ObjectPayload::Opaque {
            bytes: vec![0x00, 0x7f, 0xff, b'"'].into(),
        },
    ] {
        for parent in [None, Some(0), Some(usize::MAX)] {
            let record = ObjectRecord {
                name: "obj\\".to_owned(),
                attribute_id: u32::MAX,
                scope_offset: 0,
                parent,
                depth: 0,
                payload: payload.clone(),
                offset: 17,
            };
            assert_matches_generic(&record, record.canonical());
        }
    }
}

#[test]
fn string_records_write_the_generic_canonical_text() {
    let values = [
        StringValue::Null,
        StringValue::Utf8 {
            text: String::new(),
        },
        StringValue::Utf8 {
            text: "line\nbreak \\ \"q\" \u{7f} \u{e9}".to_owned(),
        },
        StringValue::Bytes {
            bytes: vec![0xff, 0x00, 0x41].into(),
        },
        StringValue::EucJp {
            text: "\u{30c6} \"q\"".to_owned(),
            bytes: vec![0xa5, 0xc6, b' ', b'"', b'q', b'"'].into(),
        },
    ];
    for value in &values {
        let record = value_record::<Type3Code>(value.clone());
        assert_matches_generic(&record, record.canonical());
        let record = value_record::<StringCode>(StringPayload::Scalar {
            value: value.clone(),
        });
        assert_matches_generic(&record, record.canonical());
    }
    let continuation = Continuation {
        rows: 4..9,
        count: NonZeroUsize::MIN,
    };
    for (dimensions, rows, header) in [
        (
            vec![2],
            vec![Ok(values[1].clone()), Ok(values[3].clone())],
            None,
        ),
        (vec![3], vec![Ok(values[2].clone())], None),
        (
            vec![2],
            vec![Err(continuation.clone()), Ok(values[0].clone())],
            None,
        ),
        (
            vec![1],
            vec![Ok(values[2].clone())],
            Some(continuation.clone()),
        ),
        (vec![0], Vec::new(), None),
        (vec![1], vec![Err(continuation.clone())], None),
    ] {
        let record = value_record::<StringCode>(StringPayload::Array {
            dimensions,
            values: rows,
            continuation: header,
        });
        assert_matches_generic(&record, record.canonical());
    }
}

fn value_record<K: LegacyCode>(payload: K::Payload) -> ValueRecord<K> {
    value("text", Some(4), payload)
}
