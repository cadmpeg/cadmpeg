// SPDX-License-Identifier: Apache-2.0

use super::{attach_body_contexts, body_context, terminal_component, BODY_CONTEXT_TYPE_GUID};
use crate::design::decode::meta::decode_component_naming_spaces;
use crate::records::body_ownership::COMPONENT_GUID;
use crate::test_support::{lp_ascii, lp_utf16, zip_fixture::with_scan};
use std::collections::HashSet;

const CONTEXT: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

fn reference(out: &mut Vec<u8>, target: u64, inline_type: Option<&str>) {
    out.push(1);
    out.extend_from_slice(&target.to_le_bytes());
    if let Some(guid) = inline_type {
        lp_ascii(out, guid);
    }
    out.extend_from_slice(&[0, 0]);
}

/// A definition record with one context for each entry of `anchors`.
fn definition(anchors: &[(u64, Option<&str>)]) -> Vec<u8> {
    let mut record = vec![0; 21];
    for &(target, inline_type) in anchors {
        reference(&mut record, target, inline_type);
        lp_utf16(&mut record, CONTEXT);
    }
    reference(&mut record, 204, None);
    lp_utf16(&mut record, "11111111-2222-3333-4444-555555555555");
    record
}

#[test]
fn a_definition_stores_its_body_context_after_the_reference_to_its_context_entity() {
    let registered = HashSet::from([203]);
    for (inline_type, at) in [(None, 32), (Some(BODY_CONTEXT_TYPE_GUID), 72)] {
        let (uuid, offset) =
            body_context(&definition(&[(203, inline_type)]), &registered).expect("one context");
        assert_eq!((uuid.as_str(), offset), (CONTEXT, at));
    }
}

#[test]
fn a_definition_without_one_registered_context_reference_stores_no_body_context() {
    let registered = HashSet::from([203]);
    for anchors in [
        &[][..],
        &[(205, None)][..],
        &[(203, Some(COMPONENT_GUID))][..],
        &[(203, None), (203, None)][..],
    ] {
        assert!(body_context(&definition(anchors), &registered).is_none());
    }
}

#[test]
fn a_body_container_names_its_component_in_its_last_reference() {
    let components = HashSet::from([202, 265]);
    for inline_type in [None, Some(COMPONENT_GUID)] {
        let mut record = vec![0; 21];
        reference(&mut record, 202, inline_type);
        reference(&mut record, 265, inline_type);
        assert_eq!(terminal_component(&record, &components), Some(265));
        record.push(0);
        assert_eq!(terminal_component(&record, &components), None);
    }
    let mut record = vec![0; 21];
    reference(&mut record, 401, None);
    assert_eq!(terminal_component(&record, &components), None);
}

#[test]
fn a_component_whose_only_body_is_consumed_keeps_the_history_of_its_body_map() {
    let archive = include_bytes!("../../../../../../corpus/f3d/combine_cross_component.f3d");
    let mut contexts = with_scan(archive, |scan| {
        let mut spaces = decode_component_naming_spaces(scan)
            .expect("naming spaces")
            .spaces;
        attach_body_contexts(scan, &mut spaces).expect("body contexts");
        spaces
            .into_iter()
            .filter_map(|space| space.body_context)
            .map(|context| (context.uuid.as_str().to_owned(), context.blob_names))
            .collect::<Vec<_>>()
    });
    contexts.sort();
    assert_eq!(
        contexts,
        [
            (
                "1901ffe0-e284-4ea8-9003-4e54999ad896".to_owned(),
                vec!["BREP.446a790a-1e84-41f0-a934-69a400866998.smbh".to_owned()]
            ),
            (
                "3e2f9387-aad3-480a-86fd-b2e928716919".to_owned(),
                Vec::new()
            ),
            (
                "d6d2d513-a3a0-4e83-850c-dbb42445d5c9".to_owned(),
                vec!["BREP.c548ae2f-94c4-48bb-82e7-5f304c03ef04.smbh".to_owned()]
            ),
        ]
    );
}
