// SPDX-License-Identifier: Apache-2.0

use super::document_parameter::{located, SKETCH_ENTITY, STREAM};
use super::registered_frame::{
    circle, companion, sketch_header, FRAME_BASE_TYPE, MEMBER, OTHER_SCOPE, SCOPE,
};
use super::{push_genesis_block, push_reference};
use crate::design::test_support::{name_scope_references, parameter_record, typed_dimension_frame};
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::references::DesignClassTag;

const RADIAL_FRAME_TYPE: &str = "8EDAC24D-35D4-4591-B8E7-B3EA081C9DF0";
const FIRST_FRAME: u32 = 300;
/// The owner of a linear dimension whose companion payload ends before the
/// frames, at a reference member of another scope.
const EARLIER: u32 = 60;
const A: u32 = 70;
const B: u32 = 80;
const C: u32 = 90;
const FIRST: u32 = 901;
const SECOND: u32 = 902;
const THIRD: u32 = 903;
const LARGE: u32 = 904;
const MEMBER_OFFSET: u16 = 256;

/// A radial frame: the owner it names, its circle, and the radius it stores in
/// millimetres.
type Frame = (u32, u32, f64);

fn radial_frame(
    bytes: &mut Vec<u8>,
    record_index: u32,
    (owner, circle, radius): Frame,
    genesis: Option<u64>,
) {
    crate::test_support::indexed_header(bytes, *b"256", record_index);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (member, role) in [(0, 6u32), (circle, 1)] {
        push_reference(bytes, member);
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&role.to_le_bytes());
    }
    match genesis {
        Some(genesis) => push_genesis_block(bytes, genesis),
        None => bytes.extend_from_slice(&[1, 0, 0, 0, 0]),
    }
    let measurement = bytes.len();
    bytes.resize(measurement + 145, 0);
    bytes.extend_from_slice(&(radius / 10.0).to_le_bytes());
    push_reference(bytes, owner);
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    push_reference(bytes, circle);
    bytes.extend_from_slice(&[0; 7]);
    let paired = bytes.len();
    crate::test_support::indexed_header(bytes, *b"287", record_index);
    bytes.extend_from_slice(&[0; 8]);
    push_reference(bytes, SKETCH_ENTITY);
    bytes.resize(paired + 59, 0);
}

fn archive(frames: &[Frame], genesis: Option<u64>) -> (Vec<u8>, Vec<u64>, u64) {
    let mut bytes = vec![0; usize::from(MEMBER_OFFSET) + 16];
    let mut positions = Vec::new();
    for (record_index, frame) in (FIRST_FRAME..).zip(frames) {
        positions.push((u64::from(record_index), u64::try_from(bytes.len()).unwrap()));
        radial_frame(&mut bytes, record_index, *frame, genesis);
    }
    let end = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 256, 0);
    let records = positions
        .iter()
        .map(|(index, _)| *index)
        .collect::<Vec<_>>();
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            RADIAL_FRAME_TYPE,
            FRAME_BASE_TYPE,
            3,
            "Fusion",
            &records[..],
        )],
        &positions,
    );
    (
        super::registered_null_locus::archive_with_metastream(&bytes, Some(&meta)),
        positions.into_iter().map(|(_, offset)| offset).collect(),
        end,
    )
}

/// The ordinals of the `frames` that are read in a sketch with three circles
/// of 1 mm and one of 2 mm, where each of `owners` has a radius of 1 mm.
fn read(owners: &[u32], frames: &[Frame]) -> Vec<usize> {
    read_with(owners, frames, Some(0x202))
}

fn read_with(owners: &[u32], frames: &[Frame], genesis: Option<u64>) -> Vec<usize> {
    let (archive, offsets, end) = archive(frames, genesis);
    let owners = std::iter::once(&EARLIER)
        .chain(owners)
        .copied()
        .collect::<Vec<_>>();
    let offset = |owner: u32| owner.checked_sub(A).map_or(0, |at| end + u64::from(at));
    let owner_records = owners
        .iter()
        .map(|owner| typed_dimension_frame::owner(*owner, offset(*owner), *owner + 1, *owner + 2))
        .collect::<Vec<_>>();
    let parameters = owners
        .iter()
        .map(|owner| {
            let kind = if *owner == EARLIER {
                "Linear Dimension-2"
            } else {
                "Radial Dimension-2"
            };
            let record = parameter_record(Some(*owner), "1 mm", kind, Some("mm"), "p", 0.1);
            let mut parameter = located(&record, offset(*owner));
            parameter.record_index = owner + 1;
            parameter
        })
        .collect::<Vec<_>>();
    let companions = owners
        .iter()
        .map(|owner| companion(*owner, offset(*owner)))
        .collect::<Vec<_>>();
    let native = cadmpeg_f3d_native::ids::native_scope(STREAM);
    let [mut other, sketch] = [OTHER_SCOPE, SCOPE].map(|record_index| {
        let id = format!("{native}:scope#{record_index}");
        DesignParameterScope::try_empty(&id, DesignFeatureKind::Sketch, record_index).unwrap()
    });
    name_scope_references(&mut other, [MEMBER]);
    let member = DesignRecordHeader {
        id: format!("{native}:record#{MEMBER}"),
        record_index: MEMBER,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        byte_offset: u64::from(MEMBER_OFFSET),
    };
    let curves = [(FIRST, 1.0), (SECOND, 1.0), (THIRD, 1.0), (LARGE, 2.0)]
        .map(|(index, radius)| circle(index, SKETCH_ENTITY, radius));
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let inputs = super::super::DimensionDecodeInputs {
            scan,
            placements: &[],
            parameters: &parameters,
            owners: &owner_records,
            companions: &companions,
            scopes: &[other, sketch],
            headers: &[member],
            points: &[],
            curves: &curves,
        };
        let decoded = super::super::decode_dimension_annotation_frames(&inputs, &[sketch_header()])
            .unwrap()
            .0;
        offsets
            .iter()
            .enumerate()
            .filter(|(_, offset)| decoded.iter().any(|frame| frame.byte_offset() == **offset))
            .map(|(ordinal, _)| ordinal)
            .collect()
    })
}

#[test]
fn frames_that_each_name_a_circle_of_their_own_are_read() {
    let frames = [(A, FIRST, 1.0), (B, SECOND, 1.0), (C, THIRD, 1.0)];
    assert_eq!(read(&[A, B, C], &frames), [0, 1, 2]);
    assert_eq!(read(&[A, B], &frames[..2]), [0, 1]);
}

#[test]
fn a_radial_frame_with_an_empty_metadata_block_is_read() {
    let frames = [(A, FIRST, 1.0), (B, SECOND, 1.0)];
    assert_eq!(read_with(&[A, B], &frames, None), [0, 1]);
}

#[test]
fn one_parameter_of_a_size_that_circles_share_keeps_the_companion_reading() {
    assert!(read(&[A], &[(A, FIRST, 1.0)]).is_empty());
}

#[test]
fn frames_that_do_not_name_one_circle_for_each_parameter_stay_unread() {
    // Two parameters name one circle.
    assert!(read(&[A, B], &[(A, FIRST, 1.0), (B, FIRST, 1.0)]).is_empty());
    // Two frames of one parameter name two circles.
    let twice = [(A, FIRST, 1.0), (A, THIRD, 1.0), (B, SECOND, 1.0)];
    assert!(read(&[A, B], &twice).is_empty());
    // A third parameter of the size has no frame.
    assert!(read(&[A, B, C], &[(A, FIRST, 1.0), (B, SECOND, 1.0)]).is_empty());
}

#[test]
fn a_frame_that_the_geometry_contradicts_decides_nothing() {
    // The named circle has another radius than the parameter.
    assert!(read(&[A, B], &[(A, LARGE, 1.0), (B, SECOND, 1.0)]).is_empty());
    // The frame stores another radius than the circle that it names.
    assert!(read(&[A, B], &[(A, FIRST, 2.0), (B, SECOND, 1.0)]).is_empty());
}

#[test]
fn an_unread_frame_whose_parameter_a_constraint_states_is_not_reported() {
    let (archive, offsets, _) = archive(&[(A, FIRST, 1.0), (B, SECOND, 1.0)], Some(0x202));
    let scope = cadmpeg_f3d_native::ids::native_scope(STREAM);
    let unread = |stated: &[u32]| {
        let stated = stated
            .iter()
            .map(|owner| (scope.as_str(), *owner))
            .collect();
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            super::super::unread_dimension_frames(scan, &std::collections::HashSet::new(), &stated)
                .unwrap()
                .into_values()
                .flatten()
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(unread(&[]), offsets);
    assert_eq!(unread(&[A]), offsets[1..]);
    assert!(unread(&[A, B]).is_empty());
}

#[test]
fn an_owner_in_either_reference_form_is_found() {
    use crate::test_support::typed_local_reference;

    let mut marked = Vec::new();
    radial_frame(&mut marked, FIRST_FRAME, (A, FIRST, 1.0), None);
    let marked_offsets = crate::metastream::IndexedRecordOffsets::build(&marked);
    assert_eq!(
        super::super::frame_owner(&marked, &marked_offsets, 0, marked.len()),
        Some(A)
    );

    let mut typed = vec![0; 24];
    typed[7..11].copy_from_slice(&FIRST_FRAME.to_le_bytes());
    typed_local_reference(&mut typed, u64::from(A), FRAME_BASE_TYPE);
    typed.extend_from_slice(&1u32.to_le_bytes());
    typed_local_reference(&mut typed, u64::from(FIRST), FRAME_BASE_TYPE);
    typed.push(0);
    crate::test_support::indexed_header(&mut typed, *b"287", FIRST_FRAME);
    typed.resize(typed.len() + 32, 0);
    let typed_offsets = crate::metastream::IndexedRecordOffsets::build(&typed);
    assert_eq!(
        super::super::frame_owner(&typed, &typed_offsets, 0, typed.len()),
        Some(A)
    );
}
