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
            let error = super::display_jt_documents(ctx, &container, &indices).unwrap_err();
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
fn display_jt_document_keeps_toc_entry() {
    let container = one_document();

    crate::test_support::with_decode_context(|index_ctx| {
        let indices = super::display_jt_indices(index_ctx, &container).unwrap();

        crate::test_support::with_decode_context(|ctx| {
            let documents = super::display_jt_documents(ctx, &container, &indices).unwrap();
            assert_eq!(documents.len(), 1);
            assert_eq!(documents[0].toc_entries.len(), 1);
            assert_eq!(documents[0].toc_entries[0].segment_offset, 137);
        });
    });
}
