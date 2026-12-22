// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;

use crate::design::dimensions::container_only_dimension_companions;
use crate::design::test_support::{annotation_frame, AnnotationFrameSpec};
use crate::records::dimensions::DesignDimensionAnnotationFrame;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const CONTAINER: u32 = 10;
const GOVERNED: u32 = 20;
const PREVIOUS: u32 = 5;

/// A frame with the null locus and one measured member, in the payload of
/// companion `CONTAINER`, that governs the dimension of companion `GOVERNED`.
/// `reference` is the length of each reference: 11 or 51.
fn frame(reference: u64) -> DesignDimensionAnnotationFrame {
    annotation_frame(&AnnotationFrameSpec {
        stream: STREAM,
        typed: reference == 51,
        container: CONTAINER,
        governed_companion: GOVERNED,
        governing_owner: 4,
        sketch: 5,
        member: 11,
    })
}

#[test]
fn a_companion_that_holds_a_plain_frame_of_another_dimension_is_a_container() {
    assert_eq!(
        container_only_dimension_companions(&[], &[], &[frame(11)], &[], &[]),
        HashSet::from([(STREAM, CONTAINER)])
    );
}

#[test]
fn a_companion_that_holds_a_typed_frame_keeps_its_own_dimension_payload() {
    assert!(container_only_dimension_companions(&[], &[], &[frame(51)], &[], &[]).is_empty());
}

#[test]
fn a_companion_that_a_typed_frame_governs_keeps_its_dimension_payload() {
    let governing = annotation_frame(&AnnotationFrameSpec {
        stream: STREAM,
        typed: true,
        container: PREVIOUS,
        governed_companion: CONTAINER,
        governing_owner: 3,
        sketch: 5,
        member: 12,
    });
    assert!(
        container_only_dimension_companions(&[], &[], &[governing, frame(11)], &[], &[]).is_empty()
    );
}
