// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::body_reference_tail_fixture::{
    archive, frame, frame_with_context, metadata, metadata_of, recipe_frame,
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
                assert!(decoded.untyped_loss().is_none());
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
            let loss = decoded.untyped_loss().expect("one untyped tail");
            assert_eq!(
                loss.code,
                crate::loss::F3dLossCode::BodyReferenceTailUntyped.kind()
            );
            assert!(
                loss.message.starts_with("1 ")
                    && loss
                        .message
                        .contains(&format!("record {} of ", frame.entity_id)),
                "{}",
                loss.message
            );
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
            assert!(decoded.untyped_loss().is_none());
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
fn a_recipe_selection_names_its_body_node_in_the_versions_whose_layout_is_known() {
    let node = Some(u64::MAX);
    for (version, zeros, flag, nested, expected) in [
        (1, 9, 0, 20, None),
        (2, 10, 0, 20, node),
        (2, 10, 1, 20, node),
        (2, 10, 2, 20, None),
        (2, 11, 0, 20, None),
        (2, 10, 0, 19, None),
        (3, 11, 0, 20, node),
        (3, 11, 1, 20, node),
        (3, 11, 2, 20, None),
        (3, 10, 0, 20, None),
        (3, 11, 0, 19, None),
        (3, 11, 0, 21, None),
        (4, 11, 0, 20, None),
    ] {
        let (bytes, frame) = recipe_frame(zeros, flag, nested);
        let source = archive(&bytes, &metadata_of(RECIPE_SELECTION_GUID, frame, version));
        crate::test_support::zip_fixture::with_scan(&source, |scan| {
            let meta = scan
                .parsed_metastream("FusionAssetName[Active]/Design1/MetaStream.dat")
                .unwrap();
            let frames = std::collections::HashMap::from([(frame.entity_id, frame)]);
            let visited = |selects: fn(&SegmentTypeData) -> bool| {
                let mut found = Vec::new();
                let root = View::over_retained(&bytes);
                for_each_selection(root, &meta, &frames, selects, |_, stored, nodes| {
                    found.extend(nodes.iter().map(|node| (*node, stored)));
                });
                found
            };
            assert_eq!(
                visited(is_recipe_selection_type).first().copied(),
                expected.map(|node| (node, flag == 1)),
                "version {version}, {zeros} zero bytes, flag {flag}, nested {nested}"
            );
            assert!(visited(is_selection_type).is_empty());
        });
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
