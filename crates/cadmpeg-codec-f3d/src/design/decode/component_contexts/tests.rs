// SPDX-License-Identifier: Apache-2.0

use super::attach_body_contexts;
use crate::design::decode::components::decode_component_occurrences;
use crate::design::decode::meta::decode_component_naming_spaces;
use crate::test_support::zip_fixture::with_scan;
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

#[test]
fn an_occurrence_names_the_definition_record_of_a_body_context() {
    let archive = include_bytes!("../../../../../../corpus/f3d/combine_cross_component.f3d");
    let (definitions, named) = with_scan(archive, |scan| {
        let mut spaces = decode_component_naming_spaces(scan)
            .expect("naming spaces")
            .spaces;
        attach_body_contexts(scan, &mut spaces).expect("body contexts");
        let definitions = spaces
            .into_iter()
            .filter_map(|space| Some(space.body_context?.definition_record_index))
            .collect::<Vec<_>>();
        let occurrences =
            crate::test_support::with_decode_context(|ctx| decode_component_occurrences(ctx, scan))
                .expect("occurrences")
                .occurrences;
        let named = occurrences
            .iter()
            .map(|occurrence| occurrence.component_record_index)
            .collect::<Vec<_>>();
        (definitions, named)
    });
    assert!(!named.is_empty());
    assert!(
        named.iter().all(|record| definitions.contains(record)),
        "{named:?} {definitions:?}"
    );
}
