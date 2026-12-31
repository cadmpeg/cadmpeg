//! Byte-level tests of the reference rules.

use super::{handle_only, handle_only_at, ref_};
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
