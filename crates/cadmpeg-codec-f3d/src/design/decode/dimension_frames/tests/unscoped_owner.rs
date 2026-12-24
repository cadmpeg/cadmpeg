// SPDX-License-Identifier: Apache-2.0
//! The dimension frame before a parameter owner without a scope.

use super::document_parameter::{annotation_frame, located, OWNER, SKETCH_ENTITY, STREAM};
use crate::design::test_support::parameter_record;
use crate::design::test_support::typed_dimension_frame::{owner, sketch, unscoped_owner};
use crate::records::parameters::{DesignParameterCompanion, DesignParameterOwner};
use crate::records::references::DesignClassTag;

const COMPANION: u32 = 72;
const PREFIX: usize = 32;

/// The containing companion, the governing owner, and the sketch of each
/// annotation frame of a stream that stores one frame before the owner that
/// `owner` gives at its offset.
fn frames(owner: impl Fn(u64) -> DesignParameterOwner) -> Vec<(Option<u32>, u32, u32)> {
    let mut bytes = vec![0; PREFIX];
    annotation_frame(&mut bytes);
    let owner_offset = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 64, 0);
    let record = parameter_record(
        Some(OWNER),
        "1 mm",
        "Linear Dimension-2",
        Some("mm"),
        "d",
        0.1,
    );
    let parameters = [located(&record, owner_offset + 10)];
    let owners = [owner(owner_offset)];
    let companions = [DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#{COMPANION}",
            crate::ids::native_scope(STREAM)
        ),
        owner_offset + 20,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        COMPANION,
        OWNER,
        std::num::NonZeroU64::MIN,
        owner_offset + 30,
    )];
    let entities = [sketch(SKETCH_ENTITY)];
    let archive = super::registered_null_locus::archive(&bytes, None);
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let inputs = super::super::DimensionDecodeInputs {
            scan,
            placements: &[],
            parameters: &parameters,
            owners: &owners,
            companions: &companions,
            scopes: &[],
            headers: &[],
            points: &[],
            curves: &[],
        };
        let (frames, past_a_position) =
            super::super::decode_dimension_annotation_frames(&inputs, &entities).unwrap();
        assert!(past_a_position.is_empty());
        frames
            .iter()
            .map(|frame| {
                (
                    frame.companion_record_index,
                    frame.governing_owner_record_index,
                    frame.owner_reference,
                )
            })
            .collect()
    })
}

#[test]
fn the_frame_before_an_owner_without_a_scope_is_read() {
    let unscoped = |offset| unscoped_owner(OWNER, offset, 71, COMPANION);
    assert_eq!(frames(unscoped), [(None, OWNER, SKETCH_ENTITY)]);
    let scoped = |offset| owner(OWNER, offset, 71, COMPANION);
    assert!(frames(scoped).is_empty());
}
