// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::body_reference_tail_fixture::{
    archive, frame, frame_with_context, metadata,
};

#[test]
fn inline_nested_prefix_and_nonzero_source_origin_keep_exact_locations() {
    for inline in [false, true] {
        for trailer in [8, 9] {
            let (bytes, frame) = frame(inline, trailer, 7);
            crate::test_support::with_decode_context(|ctx| {
                let root = View::over_retained(&bytes);
                let header = prefix(root.child(frame.start, frame.member_end).unwrap(), frame, 0)
                    .expect("registered prefix");
                let fields = tail::parse(header, false).expect("reference tail");
                assert_eq!(fields.form.offset, if inline { 243 } else { 203 });
                assert_eq!(fields.first.count.value, 0);
                assert_eq!(fields.second.count.value, 1);
                assert_eq!(fields.trailing.value, trailer);
                let references = references(ctx, root, fields.second).expect("retained reference");
                assert_eq!(references[0].target(), Some(u64::MAX));
                assert!(
                    prefix(root.child(frame.start, frame.member_end).unwrap(), frame, 1).is_none()
                );
            });
        }
    }
}

#[test]
fn archive_registration_selects_the_family_and_unrecognized_forms_abstain() {
    let (bytes, frame) = frame(true, 9, 0);
    for (version, expected) in [(1, 1), (2, 0)] {
        let source = archive(&bytes, &metadata(frame, version));
        crate::test_support::with_decode_context(|ctx| {
            crate::test_support::zip_fixture::with_scan(&source, |scan| {
                let decoded = decode(ctx, scan).expect("native tails");
                assert_eq!(decoded.records.len(), expected);
                assert_eq!(decoded.unparsed, 0);
                if let Some(record) = decoded.records.first() {
                    assert_eq!(record.first_references.len(), 0);
                    assert_eq!(record.second_references.len(), 1);
                    assert_eq!(record.trailing_form.value, 9);
                }
            });
        });
    }
    let mut corrupt = bytes;
    corrupt[frame.member_end - 4..frame.member_end].copy_from_slice(&0u32.to_le_bytes());
    let source = archive(&corrupt, &metadata(frame, 1));
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&source, |scan| {
            let decoded = decode(ctx, scan).expect("source-only tail");
            assert!(decoded.records.is_empty());
            assert_eq!(decoded.unparsed, 1);
        });
    });
}

#[test]
fn a_braced_context_uuid_frames_the_tail() {
    let (bytes, frame) = frame_with_context(false, 8, 0, "{66666666-7777-8888-9999-AAAAAAAAAAAA}");
    let root = View::over_retained(&bytes);
    let header = prefix(root.child(frame.start, frame.member_end).unwrap(), frame, 0)
        .expect("registered prefix");
    let fields = tail::parse(header, false).expect("reference tail");
    assert_eq!(fields.second.count.value, 1);
    assert_eq!(fields.trailing.value, 8);
    let source = archive(&bytes, &metadata(frame, 1));
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&source, |scan| {
            let decoded = decode(ctx, scan).expect("native tails");
            assert_eq!(decoded.records.len(), 1);
            assert_eq!(decoded.unparsed, 0);
        });
    });
}

#[test]
fn a_context_uuid_without_its_closing_brace_leaves_the_tail_untyped() {
    for context in [
        "{66666666-7777-8888-9999-AAAAAAAAAAAA",
        "{66666666-7777-8888-9999-AAAAAAAAAAAAA",
    ] {
        let (bytes, frame) = frame_with_context(false, 8, 0, context);
        let root = View::over_retained(&bytes);
        assert!(prefix(root.child(frame.start, frame.member_end).unwrap(), frame, 0).is_none());
    }
}

#[test]
fn a_failing_tail_record_gives_up_its_frame() {
    let (mut bytes, mut bad_frame) = frame(false, 8, 0);
    // Replace entity_id 17 with 0 and nested local target 19 with 2 so `prefix`
    // and `tail::parse` accept the frame while `DesignBodyReferenceTail::try_from`
    // rejects `record_index == 0`.
    let zero = 0u32.to_le_bytes();
    bytes[7..11].copy_from_slice(&zero);
    bytes[26..34].copy_from_slice(&2u64.to_le_bytes());
    bytes[bad_frame.member_end + 7..bad_frame.member_end + 11].copy_from_slice(&zero);
    bad_frame.entity_id = 0;

    let meta = metadata(bad_frame, 1);
    let source = archive(&bytes[..bad_frame.end], &meta);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&source, |scan| {
            let decoded = decode(ctx, scan).expect("recovered bad tail");
            assert!(decoded.records.is_empty());
            assert_eq!(decoded.given_up.len(), 1);
        });
    });
}
