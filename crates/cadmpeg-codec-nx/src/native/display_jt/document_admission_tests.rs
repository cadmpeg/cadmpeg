// SPDX-License-Identifier: Apache-2.0
//! Document and table-of-contents admission.

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;

use crate::container::{Container, DirEntry, DirEntryBody, Region};

pub(super) fn one_document() -> Container<'static> {
    let data = crate::test_support::test_streams::display_jt_document(1, &[0; 24]);
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(6),
        entries: vec![DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: Region::Footer,
            body: DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    }
}

fn refused_at(
    adjust: impl FnOnce(&mut cadmpeg_core::decode::DecodePolicy),
) -> (ResourceDimension, String) {
    let container = one_document();

    crate::test_support::with_decode_context(|index_ctx| {
        let indices = super::display_jt_indices(
            index_ctx,
            &container,
            &mut super::DisplayJtUnreadReasons::default(),
        )
        .unwrap();

        cadmpeg_core::decode::test_support::with_decode_context_over(&[], adjust, |ctx| {
            let error = super::display_jt_documents(
                ctx,
                &container,
                &indices,
                &mut super::DisplayJtUnreadReasons::default(),
            )
            .unwrap_err();
            let CodecError::ResourceLimit(limit) = error else {
                panic!("expected resource refusal");
            };
            (limit.dimension, limit.operation.to_string())
        })
    })
}

#[test]
fn display_jt_toc_entity_refuses_before_identity_allocation() {
    let adjust_policy = |policy: &mut cadmpeg_core::decode::DecodePolicy| {
        policy.limits.max_entities = 0;
    };
    assert_eq!(
        refused_at(adjust_policy),
        (
            ResourceDimension::Entities,
            "admit DisplayJT toc entry".to_string()
        )
    );
}

#[test]
fn display_jt_document_entity_refuses_before_identity_allocation() {
    let adjust_policy = |policy: &mut cadmpeg_core::decode::DecodePolicy| {
        policy.limits.max_entities = 1;
    };
    assert_eq!(
        refused_at(adjust_policy),
        (
            ResourceDimension::Entities,
            "admit DisplayJT document entity".to_string()
        )
    );
}

#[test]
fn display_jt_malformed_toc_entry_reports_unread_reason() {
    let mut data = crate::test_support::test_streams::display_jt_document(1, &[0; 24]);
    // Document starts at offset 28; TOC is at doc+105 = 133:
    // count(4) + segment_id(16) + segment_offset(4) + segment_byte_len(4) + attrs(4).
    // Zero out segment_byte_len so the TOC entry is rejected.
    data[28 + 105 + 4 + 20..28 + 105 + 4 + 24].copy_from_slice(&0_u32.to_le_bytes());
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(6),
        entries: vec![DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: Region::Footer,
            body: DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let mut unread = super::DisplayJtUnreadReasons::default();
    crate::test_support::with_decode_context(|ctx| {
        let indices = super::display_jt_indices(ctx, &container, &mut unread).unwrap();
        let documents =
            super::display_jt_documents(ctx, &container, &indices, &mut unread).unwrap();
        assert!(documents.is_empty());
    });
    assert!(
        !unread.losses().is_empty(),
        "malformed DisplayJT TOC entry must report an unread reason"
    );
}

#[test]
fn display_jt_malformed_document_preserves_valid_sibling_document() {
    let bad = crate::test_support::test_streams::display_jt_document(1, &[0; 24]);
    let good = crate::test_support::test_streams::display_jt_document(1, &[0; 24]);
    // Extract each JT document body (starts at offset 28 in display_jt_document).
    let mut bad_doc = bad[28..].to_vec();
    // Corrupt TOC segment_byte_len in the first document.
    bad_doc[105 + 4 + 20..105 + 4 + 24].copy_from_slice(&0_u32.to_le_bytes());
    let good_doc = good[28..].to_vec();

    // Build a 2-row DisplayJT index (8-byte header + 2 * 16-byte rows = 40 bytes).
    let doc0_offset = 40_u32;
    let doc1_offset = doc0_offset + u32::try_from(bad_doc.len()).unwrap();
    let mut data = Vec::new();
    data.extend_from_slice(&9_u32.to_le_bytes());
    data.extend_from_slice(&2_u32.to_le_bytes());
    for (val, off) in [(100_u32, doc0_offset), (101_u32, doc1_offset)] {
        data.extend_from_slice(&0_u32.to_le_bytes());
        data.extend_from_slice(&val.to_le_bytes());
        data.extend_from_slice(&0_u32.to_le_bytes());
        data.extend_from_slice(&off.to_le_bytes());
    }
    data.extend_from_slice(&bad_doc);
    data.extend_from_slice(&good_doc);

    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(6),
        entries: vec![DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: Region::Footer,
            body: DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let mut unread = super::DisplayJtUnreadReasons::default();
    crate::test_support::with_decode_context(|ctx| {
        let indices = super::display_jt_indices(ctx, &container, &mut unread).unwrap();
        let documents =
            super::display_jt_documents(ctx, &container, &indices, &mut unread).unwrap();
        assert_eq!(documents.len(), 1, "valid sibling document must survive");
        assert_eq!(documents[0].index_row, "nx:display-jt:index#0-row-1");
    });
    assert!(
        !unread.losses().is_empty(),
        "malformed sibling document must record an unread reason"
    );
}

#[test]
fn display_jt_documents_keeps_valid_document_when_another_header_is_damaged() {
    let full = crate::test_support::test_streams::display_jt_document(1, &[0; 24]);
    let mut bad_doc = full[28..].to_vec();
    // Corrupt the header reserved/version area of the second document so parse_file_header rejects it.
    for byte in &mut bad_doc[..16] {
        *byte = b'X';
    }
    let second_offset = u32::try_from(full.len()).unwrap();
    let mut data = full;
    data.extend_from_slice(&bad_doc);
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(6),
        entries: vec![DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: Region::Footer,
            body: DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let indices = [super::DisplayJtIndex::new(
        "nx:display-jt:index#0".into(),
        1,
        vec![
            super::DisplayJtIndexRow {
                id: "nx:display-jt:index-row#0".into(),
                ordinal: 0,
                header_offset: 28,
                value: std::num::NonZeroU64::new(1).unwrap(),
                source_offset: 0,
            },
            super::DisplayJtIndexRow {
                id: "nx:display-jt:index-row#1".into(),
                ordinal: 1,
                header_offset: second_offset,
                value: std::num::NonZeroU64::new(1).unwrap(),
                source_offset: 0,
            },
        ],
        0,
    )
    .unwrap()];
    crate::test_support::with_decode_context(|ctx| {
        let mut unread = super::DisplayJtUnreadReasons::default();
        let docs = super::display_jt_documents(ctx, &container, &indices, &mut unread).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].id, "nx:display-jt:document#0");
        assert_eq!(unread.losses().len(), 1);
    });
}
