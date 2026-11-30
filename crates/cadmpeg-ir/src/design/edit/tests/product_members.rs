// SPDX-License-Identifier: Apache-2.0
//! Removal of a feature that another record's driver or representation names
//! (§4, §5.10, §8.1).

use cadmpeg_core::text::NonBlankString;

use super::{feature, product_definition, timeline};
use crate::design::edit::EditError;
use crate::design::feature::Driver;
use crate::design::refs::Member;
use crate::products::{ListedContent, Representation, RepresentationContent};

#[test]
fn removing_a_feature_that_drives_another_is_refused() {
    let mut document = timeline();
    document.design.features[2].driven_by = Some(Driver::Feature(feature(2)));
    let before = document.clone();
    let refused = document
        .edit(&crate::report::strictness::Strictness::default())
        .unwrap()
        .remove_member(&Member::Feature(feature(2)));
    assert!(
        matches!(&refused, Err(EditError::Referenced(records))
            if records == &[feature(3).as_str().to_owned()]),
        "{refused:?}"
    );
    assert_eq!(document, before);
}

#[test]
fn removing_a_feature_takes_it_out_of_the_representations_that_list_it() {
    let mut document = timeline();
    let mut definition = product_definition(&[2]);
    definition.representations = Some(vec![Representation {
        name: NonBlankString::new("shown").unwrap(),
        content: Some(RepresentationContent::Listed(ListedContent {
            bodies: Vec::new(),
            features: vec![feature(1), feature(2)],
            occurrences: Vec::new(),
        })),
        default: None,
        native_ref: None,
    }]);
    document.model.product_definitions.push(definition);

    document
        .edit(&crate::report::strictness::Strictness::default())
        .unwrap()
        .remove_member(&Member::Feature(feature(2)))
        .unwrap();

    let representation = &document.model.product_definitions[0]
        .representations
        .as_ref()
        .unwrap()[0];
    let Some(RepresentationContent::Listed(listed)) = &representation.content else {
        panic!("{representation:?}");
    };
    assert_eq!(listed.features, [feature(1)]);
}
