// SPDX-License-Identifier: Apache-2.0
use crate::layout::current_extrude_non_target_extent_pair as pair;
use crate::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeExtent, DesignExtrudeMeasurement, DesignExtrudePrologue,
};

const FIRST: usize = 77;
const SECOND: usize = FIRST + pair::SECOND_SIDE_EXTENT;
const TAPER_SLOT: usize = SECOND + 10;
const REFERENCE_COUNT: usize = 200;
const TAPER: u32 = 255;

/// A current reference-aware distance prologue with seven null slots, a
/// distance first side, and the side-two taper slot naming `TAPER`.
fn frame(direction: u32, second: u32, target_option: u32, measurement: u32) -> Vec<u8> {
    let mut bytes = vec![0; 240];
    bytes[28..32].copy_from_slice(&4u32.to_le_bytes());
    bytes[32..36].copy_from_slice(&direction.to_le_bytes());
    bytes[36..40].copy_from_slice(&1u32.to_le_bytes());
    bytes[46..54].copy_from_slice(&1f64.to_le_bytes());
    bytes[FIRST..FIRST + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes[FIRST + pair::TARGET_OPTION..FIRST + pair::TARGET_OPTION + 4]
        .copy_from_slice(&target_option.to_le_bytes());
    bytes[SECOND..SECOND + 4].copy_from_slice(&second.to_le_bytes());
    bytes[TAPER_SLOT] = 1;
    bytes[TAPER_SLOT + 1..TAPER_SLOT + 9].copy_from_slice(&u64::from(TAPER).to_le_bytes());
    bytes[TAPER_SLOT + 12..TAPER_SLOT + 16].copy_from_slice(&measurement.to_le_bytes());
    bytes
}

fn parse(bytes: &[u8]) -> Option<DesignExtrudePrologue> {
    super::super::exact_current_extrude_prologue(bytes, 0, REFERENCE_COUNT, &[TAPER], false)
}

fn tail(
    target_option: u32,
    measurement: DesignExtrudeMeasurement,
    measurement_offset: usize,
) -> DesignExtrudeDistanceTail {
    DesignExtrudeDistanceTail {
        target_option,
        target_option_offset: u64::try_from(FIRST + pair::TARGET_OPTION).unwrap(),
        measurement,
        measurement_offset: u64::try_from(measurement_offset).unwrap(),
    }
}

#[test]
fn a_two_sided_or_symmetric_distance_prologue_reads_its_target_option_and_measurement() {
    for (direction, second, measurement, extent, expected) in [
        (
            3,
            0,
            2,
            DesignExtrudeExtent::SymmetricDistance,
            DesignExtrudeMeasurement::EachSide,
        ),
        (
            3,
            0,
            1,
            DesignExtrudeExtent::SymmetricDistance,
            DesignExtrudeMeasurement::WholeTravel,
        ),
        (
            2,
            1,
            0,
            DesignExtrudeExtent::TwoSidedDistance,
            DesignExtrudeMeasurement::Sided,
        ),
    ] {
        for target_option in [0, 1] {
            let parsed = parse(&frame(direction, second, target_option, measurement)).unwrap();
            assert_eq!(parsed.extent(), Some(extent));
            assert_eq!(
                parsed.distance_tail(),
                Some(tail(target_option, expected, TAPER_SLOT + 12))
            );
        }
    }

    let mut null_taper = frame(3, 0, 1, 2);
    null_taper[TAPER_SLOT..TAPER_SLOT + 16].fill(0);
    null_taper[TAPER_SLOT + 2..TAPER_SLOT + 6].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        parse(&null_taper).unwrap().distance_tail(),
        Some(tail(1, DesignExtrudeMeasurement::EachSide, TAPER_SLOT + 2))
    );
}

/// The record index of the group that the seventh slot of [`slotted`] names.
const GROUP: u32 = 400;
const SLOTTED_FIRST: usize = 87;

/// A one-sided prologue whose seventh slot names `GROUP`, with the first-side
/// extent `first` and the control word `control`.
fn slotted(first: u32, control: u32) -> Vec<u8> {
    let mut bytes = vec![0; 240];
    bytes[28..32].copy_from_slice(&2u32.to_le_bytes());
    bytes[32..36].copy_from_slice(&1u32.to_le_bytes());
    bytes[36..40].copy_from_slice(&1u32.to_le_bytes());
    bytes[46..54].copy_from_slice(&1f64.to_le_bytes());
    bytes[76] = 1;
    bytes[77..81].copy_from_slice(&GROUP.to_le_bytes());
    bytes[SLOTTED_FIRST..SLOTTED_FIRST + 4].copy_from_slice(&first.to_le_bytes());
    bytes[SLOTTED_FIRST + pair::CONTROL..SLOTTED_FIRST + pair::CONTROL + 4]
        .copy_from_slice(&control.to_le_bytes());
    bytes
}

#[test]
fn a_through_all_side_does_not_depend_on_the_place_of_its_body_group() {
    for ordinal in [3, 4, 5] {
        let mut members = (300..306).collect::<Vec<u32>>();
        members[ordinal] = GROUP;
        for control in [0, 2] {
            let bytes = slotted(4, control);
            let parsed = super::super::exact_current_extrude_prologue(
                &bytes,
                0,
                REFERENCE_COUNT,
                &members,
                false,
            );
            assert_eq!(
                parsed.and_then(DesignExtrudePrologue::extent),
                Some(DesignExtrudeExtent::OneSidedThroughAll),
                "ordinal {ordinal}, control {control}"
            );
        }
        for (first, control) in [(4, 1), (4, 3)] {
            let bytes = slotted(first, control);
            assert!(super::super::exact_current_extrude_prologue(
                &bytes,
                0,
                REFERENCE_COUNT,
                &members,
                false
            )
            .is_none());
        }
    }
}

#[test]
fn a_second_through_all_side_stores_its_control_word() {
    for (second, control, extent) in [
        (4, 0, Some(DesignExtrudeExtent::TwoSidedDistanceThroughAll)),
        (4, 2, Some(DesignExtrudeExtent::TwoSidedDistanceThroughAll)),
        (4, 1, None),
        (1, 2, None),
    ] {
        let mut bytes = frame(2, second, 1, 0);
        bytes[SECOND + 6..SECOND + 10].copy_from_slice(&u32::to_le_bytes(control));
        assert_eq!(
            parse(&bytes).and_then(DesignExtrudePrologue::extent),
            extent,
            "second side {second}, control {control}"
        );
    }
}

#[test]
fn a_second_through_all_side_can_store_a_prefix_before_its_control_word() {
    for (second, prefix, extent) in [
        (4, 1, Some(DesignExtrudeExtent::TwoSidedDistanceThroughAll)),
        (4, 2, None),
        (1, 1, None),
    ] {
        let mut bytes = frame(2, second, 1, 0);
        bytes[SECOND + 4..SECOND + 6].copy_from_slice(&u16::to_le_bytes(prefix));
        let parsed = parse(&bytes);
        assert_eq!(
            parsed.and_then(DesignExtrudePrologue::extent),
            extent,
            "second side {second}, prefix {prefix}"
        );
        assert_eq!(
            parsed.and_then(DesignExtrudePrologue::distance_tail),
            extent.map(|_| tail(1, DesignExtrudeMeasurement::Sided, TAPER_SLOT + 12))
        );
    }
}

#[test]
fn a_one_sided_distance_prologue_keeps_target_option_zero_and_no_tail() {
    let parsed = parse(&frame(1, 0, 0, 0)).unwrap();
    assert_eq!(parsed.extent(), Some(DesignExtrudeExtent::OneSidedDistance));
    assert_eq!(parsed.distance_tail(), None);
    assert!(parse(&frame(1, 0, 1, 0)).is_none());
}

#[test]
fn target_option_one_needs_a_tail_that_agrees_with_the_direction() {
    assert!(parse(&frame(3, 0, 2, 2)).is_none());
    assert!(parse(&frame(3, 0, 1, 0)).is_none());
    assert!(parse(&frame(3, 0, 1, 3)).is_none());
    assert!(parse(&frame(2, 1, 1, 2)).is_none());

    let mut gap = frame(3, 0, 1, 2);
    gap[SECOND + 6] = 1;
    assert!(parse(&gap).is_none());
    let mut zero_run = frame(3, 0, 1, 2);
    zero_run[FIRST + 6] = 1;
    assert!(parse(&zero_run).is_none());
    let mut pad = frame(3, 0, 1, 2);
    pad[TAPER_SLOT + 11] = 1;
    assert!(parse(&pad).is_none());
    let foreign_taper = frame(3, 0, 1, 2);
    assert!(super::super::exact_current_extrude_prologue(
        &foreign_taper,
        0,
        REFERENCE_COUNT,
        &[TAPER + 1],
        false
    )
    .is_none());
    let short = frame(3, 0, 1, 2);
    assert!(super::super::exact_current_extrude_prologue(
        &short,
        0,
        TAPER_SLOT + 15,
        &[TAPER],
        false
    )
    .is_none());

    let untailed = parse(&frame(3, 0, 0, 0)).unwrap();
    assert_eq!(
        untailed.extent(),
        Some(DesignExtrudeExtent::SymmetricDistance)
    );
    assert_eq!(untailed.distance_tail(), None);
}

#[test]
fn a_tapered_through_all_prologue_keeps_the_second_taper_tail() {
    use crate::layout::current_extrude_tapered_through_all_tail as tapered;
    let mut bytes = frame(2, 4, 1, 0);
    for (offset, value) in [
        (tapered::FIRST_SIDE_EXTENT, 4u32),
        (tapered::FIRST_CONTROL, 2),
        (tapered::SECOND_CONTROL, 2),
    ] {
        bytes[FIRST + offset..FIRST + offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    let expected = tail(
        1,
        DesignExtrudeMeasurement::Sided,
        FIRST + tapered::MEASUREMENT,
    );
    assert_eq!(
        super::super::tapered_through_all_tail(&bytes, FIRST, REFERENCE_COUNT, &[TAPER]),
        Some(expected)
    );
    let parsed = parse(&bytes).unwrap();
    assert_eq!(
        parsed.extent(),
        Some(DesignExtrudeExtent::TwoSidedThroughAll)
    );
    assert_eq!(parsed.distance_tail(), Some(expected));
    assert!(super::super::assumes_tapered_through_all(parsed));
    for offset in [
        tapered::FIRST_SIDE_EXTENT,
        tapered::SECOND_SIDE_EXTENT,
        tapered::TARGET_OPTION,
        tapered::FIRST_CONTROL,
        tapered::SECOND_CONTROL,
        tapered::SEPARATOR,
        tapered::ZERO_RUN_2,
        tapered::POST_TAPER_SEPARATOR,
        tapered::MEASUREMENT,
    ] {
        let mut invalid = bytes.clone();
        invalid[FIRST + offset] = 3;
        assert!(
            super::super::tapered_through_all_tail(&invalid, FIRST, REFERENCE_COUNT, &[TAPER])
                .is_none()
        );
        assert!(parse(&invalid).is_none());
    }
    assert!(super::super::tapered_through_all_tail(&bytes, FIRST, REFERENCE_COUNT, &[]).is_none());
    assert!(super::super::tapered_through_all_tail(
        &bytes,
        FIRST,
        FIRST + tapered::LEN - 1,
        &[TAPER]
    )
    .is_none());
}

#[test]
fn a_solid_one_sided_distance_keeps_an_opaque_target_option_word() {
    const WORD: u32 = 0x1234_abcd;
    let solid = |word: u32| {
        let mut bytes = frame(1, 0, word, 0);
        bytes[36..40].copy_from_slice(&2u32.to_le_bytes());
        bytes[41] = 1;
        bytes
    };
    let read = |bytes: &[u8]| {
        super::super::exact_extrude_prologue(
            bytes,
            0,
            bytes.len(),
            "300",
            "260",
            REFERENCE_COUNT,
            &[TAPER],
        )
    };
    let parsed = read(&solid(WORD)).unwrap();
    assert_eq!(parsed.extent(), Some(DesignExtrudeExtent::OneSidedDistance));
    let word = parsed.opaque_distance_word().unwrap();
    assert_eq!(word.value.get(), WORD);
    assert_eq!(
        word.byte_offset,
        u64::try_from(FIRST + pair::TARGET_OPTION).unwrap()
    );
    assert_eq!(read(&solid(0)).unwrap().opaque_distance_word(), None);

    // A sheet, another direction, or another side extent does not take it.
    for (offset, value) in [(41, 0), (32, 3), (36, 1), (SECOND, 1)] {
        let mut different = solid(WORD);
        different[offset] = value;
        assert!(read(&different).is_none());
    }
}

/// A solid eleven-byte-reference scope of a symmetric or two-sided distance
/// with both side extents `1`.
fn solid_two_extents(direction: u32, target_option: u32, last: u32) -> Vec<u8> {
    let mut bytes = frame(direction, 1, target_option, last);
    bytes[36..40].copy_from_slice(&2u32.to_le_bytes());
    bytes[41] = 1;
    bytes
}

fn read(bytes: &[u8]) -> Option<DesignExtrudePrologue> {
    super::super::exact_extrude_prologue(
        bytes,
        0,
        bytes.len(),
        "300",
        "260",
        REFERENCE_COUNT,
        &[TAPER],
    )
}

#[test]
fn a_solid_symmetric_distance_keeps_an_opaque_target_option_word() {
    const WORD: u32 = 0x1234_abcd;
    let last_at = TAPER_SLOT + 12;
    for (last, measurement) in [
        (1, DesignExtrudeMeasurement::WholeTravel),
        (2, DesignExtrudeMeasurement::EachSide),
    ] {
        let parsed = read(&solid_two_extents(3, WORD, last)).unwrap();
        assert_eq!(
            parsed.extent(),
            Some(DesignExtrudeExtent::SymmetricDistance)
        );
        assert_eq!(
            parsed.distance_tail(),
            Some(tail(WORD, measurement, last_at))
        );
        assert_eq!(parsed.opaque_distance_word().unwrap().value.get(), WORD);
    }
    assert!(read(&solid_two_extents(3, WORD, 0)).is_none());
    assert!(read(&solid_two_extents(3, WORD, 3)).is_none());
    // A sheet, another face extension, or an absent second extent refuses it.
    for (offset, value) in [(41, 0), (36, 0), (SECOND, 0)] {
        let mut different = solid_two_extents(3, WORD, 2);
        different[offset] = value;
        assert!(read(&different).is_none(), "byte {offset}");
    }
}

#[test]
fn a_solid_two_sided_distance_stores_two_in_both_words() {
    let parsed = read(&solid_two_extents(2, 2, 2)).unwrap();
    assert_eq!(parsed.extent(), Some(DesignExtrudeExtent::TwoSidedDistance));
    assert_eq!(parsed.distance_tail(), None);
    assert_eq!(parsed.opaque_distance_word().unwrap().value.get(), 2);
    for (target_option, last) in [(2, 0), (2, 1), (3, 3), (3, 2)] {
        assert!(
            read(&solid_two_extents(2, target_option, last)).is_none(),
            "target option {target_option}, last word {last}"
        );
    }
    let mut other_face_extension = solid_two_extents(2, 2, 2);
    other_face_extension[36] = 0;
    assert!(read(&other_face_extension).is_none());
}
