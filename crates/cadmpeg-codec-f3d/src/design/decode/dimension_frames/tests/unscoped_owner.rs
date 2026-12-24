// SPDX-License-Identifier: Apache-2.0
//! The dimension frame before a parameter owner without a scope.

use super::document_parameter::{annotation_frame, located, OWNER, SKETCH_ENTITY, STREAM};
use crate::design::test_support::parameter_record;
use crate::design::test_support::typed_dimension_frame::{owner, sketch, unscoped_owner};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::records::parameters::{DesignParameterCompanion, DesignParameterOwner};
use crate::records::references::DesignClassTag;

const COMPANION: u32 = 72;
const PREFIX: usize = 32;
const GAP: usize = 16;

/// A record of the stream that is not the owner of the dimension.
#[derive(Clone, Copy, Debug)]
enum Other {
    /// A document parameter at the start of the stream.
    Parameter,
    PositionBeforeFrame,
    PositionAfterFrame,
}

/// A Position scope at `byte_offset` with an empty ordered-reference table.
fn position(byte_offset: u64) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!(
            "{}:parameter-scope#{byte_offset}",
            crate::ids::native_scope(STREAM)
        ),
        DesignFeatureKind::native("Position"),
        500 + u32::try_from(byte_offset).unwrap(),
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = byte_offset;
            draft.reference_count_offset = byte_offset + 9;
            draft.reference_members = ReferenceRun::unlocated(Vec::new());
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

/// The containing companion, the governing owner, and the sketch of each
/// annotation frame of a stream that stores one frame before the owner that
/// `owner` gives at its offset, beside `others`, and the number of frames that
/// are read past a Position.
fn frames(
    owner: impl Fn(u64) -> DesignParameterOwner,
    others: &[Other],
) -> (Vec<(Option<u32>, u32, u32)>, usize) {
    let mut bytes = vec![0; PREFIX];
    annotation_frame(&mut bytes);
    let after_frame = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + GAP, 0);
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
    let mut parameters = vec![located(&record, owner_offset + 10)];
    let mut scopes = Vec::new();
    for other in others {
        match other {
            Other::Parameter => {
                let record = parameter_record(None, "1 mm", "User Parameter", Some("mm"), "p", 0.1);
                let mut document = located(&record, 0);
                document.record_index = 5;
                parameters.push(document);
            }
            Other::PositionBeforeFrame => scopes.push(position(8)),
            Other::PositionAfterFrame => scopes.push(position(after_frame + 4)),
        }
    }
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
            scopes: &scopes,
            headers: &[],
            points: &[],
            curves: &[],
        };
        let (frames, past_a_position) =
            super::super::decode_dimension_annotation_frames(&inputs, &entities).unwrap();
        let frames = frames
            .iter()
            .map(|frame| {
                (
                    frame.companion_record_index,
                    frame.governing_owner_record_index,
                    frame.owner_reference,
                )
            })
            .collect();
        (frames, past_a_position.values().sum())
    })
}

fn unscoped(offset: u64) -> DesignParameterOwner {
    unscoped_owner(OWNER, offset, 71, COMPANION)
}

#[test]
fn the_frame_before_an_owner_without_a_scope_is_read() {
    assert_eq!(
        frames(unscoped, &[]),
        (vec![(None, OWNER, SKETCH_ENTITY)], 0)
    );
    let scoped = |offset| owner(OWNER, offset, 71, COMPANION);
    assert_eq!(frames(scoped, &[]), (Vec::new(), 0));
}

#[test]
fn a_frame_that_is_read_only_across_a_position_is_counted() {
    use Other::{Parameter, PositionAfterFrame, PositionBeforeFrame};

    for (others, count) in [
        (&[PositionBeforeFrame][..], 0),
        (&[PositionAfterFrame], 1),
        (&[PositionBeforeFrame, PositionAfterFrame], 1),
        // The interval after the parameter also holds the frame.
        (&[Parameter], 0),
        (&[Parameter, PositionBeforeFrame], 0),
        (&[Parameter, PositionAfterFrame], 0),
        (&[Parameter, PositionBeforeFrame, PositionAfterFrame], 1),
    ] {
        assert_eq!(
            frames(unscoped, others),
            (vec![(None, OWNER, SKETCH_ENTITY)], count),
            "{others:?}"
        );
    }
}
