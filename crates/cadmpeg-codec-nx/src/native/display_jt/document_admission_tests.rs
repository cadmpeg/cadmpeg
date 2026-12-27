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
        let indices = super::display_jt_indices(index_ctx, &container).unwrap();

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
fn display_jt_documents_keeps_valid_document_when_another_header_is_damaged() {
    let valid_doc = crate::test_support::test_streams::display_jt_document(1, &[0; 24]);
    let mut bad_doc = crate::test_support::test_streams::display_jt_document(1, &[0; 24]);
    // Corrupt the header reserved/version area of the second document so parse_file_header rejects it.
    for byte in &mut bad_doc[..16] {
        *byte = b'X';
    }
    let second_offset = u32::try_from(valid_doc.len()).unwrap();
    let mut data = valid_doc;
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
                header_offset: 0,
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
