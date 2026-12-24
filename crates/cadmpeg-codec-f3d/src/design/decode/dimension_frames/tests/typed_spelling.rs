// SPDX-License-Identifier: Apache-2.0

use super::super::decode_dimension_annotation_frames;
use crate::design::test_support::typed_dimension_frame::Frame;

#[test]
fn the_plain_reader_reads_no_typed_reference_frame() {
    let frames = Frame::default().decode_with(|inputs, entities| {
        decode_dimension_annotation_frames(inputs, entities)
            .unwrap()
            .0
    });
    assert!(frames.is_empty());
}
