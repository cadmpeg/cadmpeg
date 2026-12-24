// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::extrude::{DesignExtrudeMeasurement, DesignExtrudeStart};

/// The sixth reference, whose three high bytes are the u32 `4`.
const TAPER: u32 = 0x047d;
const MEMBERS: [u32; 6] = [1143, 1146, 1152, TAPER, 1160, 1161];

/// The fields of a shifted distance Extrude after its seven slots.
#[derive(Clone, Copy)]
struct Tail {
    option: u32,
    second: u32,
    taper: bool,
    measurement: u32,
}

const PLAIN: Tail = Tail {
    option: 0,
    second: 0,
    taper: false,
    measurement: 0,
};

/// A shifted distance Extrude whose slots name `slots`, with the offset of its
/// first-side extent and of its reference count.
fn frame(
    direction: u32,
    start: u8,
    slots: [Option<u32>; 7],
    tail: Tail,
) -> (Vec<u8>, usize, usize) {
    frame_with_walls(direction, start, slots, tail, None)
}

/// [`frame`] with a present wall slot of the first side that names `wall`.
fn frame_with_walls(
    direction: u32,
    start: u8,
    slots: [Option<u32>; 7],
    tail: Tail,
    wall: Option<u32>,
) -> (Vec<u8>, usize, usize) {
    let mut bytes = vec![0; 20];
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]);
    for value in [2, direction, 2] {
        bytes.extend_from_slice(&u32::to_le_bytes(value));
    }
    bytes.extend_from_slice(&[0, 1, start, 0, 0, 0]);
    for component in [0.0_f64, 0.0, 1.0] {
        bytes.extend_from_slice(&component.to_le_bytes());
    }
    let slot = |bytes: &mut Vec<u8>, reference: Option<u32>| match reference {
        Some(reference) => {
            bytes.push(1);
            bytes.extend_from_slice(&u64::from(reference).to_le_bytes());
            bytes.extend_from_slice(&[0; 2]);
        }
        None => bytes.push(0),
    };
    for reference in slots {
        slot(&mut bytes, reference);
    }
    let first = bytes.len();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    bytes.extend_from_slice(&tail.option.to_le_bytes());
    bytes.extend_from_slice(&tail.second.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    slot(&mut bytes, tail.taper.then_some(1161));
    bytes.push(0);
    bytes.extend_from_slice(&tail.measurement.to_le_bytes());
    bytes.push(u8::from(wall.is_some()));
    bytes.extend_from_slice(&[0; 4]);
    slot(&mut bytes, wall);
    let count = first + 146 + if tail.taper { 10 } else { 0 } + if wall.is_some() { 10 } else { 0 };
    bytes.resize(count + 100, 0);
    (bytes, first, count)
}

fn read(bytes: &[u8], count: usize) -> Option<DesignExtrudePrologue> {
    super::super::exact_extrude_prologue(bytes, 0, bytes.len(), "414", "264", count, &MEMBERS)
}

const THREE_SLOTS: [Option<u32>; 7] = [None, None, Some(1146), Some(1152), None, Some(TAPER), None];
const FOUR_SLOTS: [Option<u32>; 7] = [
    Some(1143),
    None,
    Some(1146),
    Some(1152),
    None,
    Some(TAPER),
    None,
];

const FIVE_SLOTS: [Option<u32>; 7] = [
    Some(1143),
    None,
    Some(1146),
    Some(1152),
    Some(1160),
    Some(TAPER),
    None,
];

fn side_offsets(prologue: DesignExtrudePrologue) -> (bool, [u64; 2]) {
    match prologue {
        DesignExtrudePrologue::LegacyShifted {
            side_extent_discriminator_offsets,
            ..
        } => (true, side_extent_discriminator_offsets),
        DesignExtrudePrologue::ReferenceAware {
            side_extent_discriminator_offsets,
            ..
        } => (false, side_extent_discriminator_offsets),
        _ => panic!("another layout: {prologue:?}"),
    }
}

#[test]
fn slots_that_contradict_the_reference_count_leave_the_frame_to_the_current_layout() {
    for taper in [TAPER, 0xfd, 1280] {
        for start in [0, 2] {
            let mut slots = FOUR_SLOTS;
            slots[5] = Some(taper);
            let (bytes, first, count) = frame(1, start, slots, PLAIN);
            assert_eq!((first, count), (116, 262));
            assert_eq!(View::u32_le_at(&bytes, 106), Some(taper >> 8));
            let members = [1143, 1146, 1152, taper];
            let prologue = super::super::exact_extrude_prologue(
                &bytes,
                0,
                bytes.len(),
                "414",
                "264",
                count,
                &members,
            )
            .expect("a slotted prologue");
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::OneSidedDistance)
            );
            assert_eq!(side_offsets(prologue), (false, [116, 129]));
        }
    }
}

#[test]
fn slots_that_agree_with_the_reference_count_keep_the_legacy_layout() {
    for (start, slots, offsets) in [(0, THREE_SLOTS, [106, 110]), (1, FOUR_SLOTS, [116, 130])] {
        let (bytes, _, count) = frame(1, start, slots, PLAIN);
        let prologue = read(&bytes, count).expect("a shifted prologue");
        assert_eq!(side_offsets(prologue), (true, offsets));
        assert_eq!(prologue.distance_tail(), None);
    }
}

#[test]
fn a_symmetric_thin_extrude_keeps_its_walls() {
    use super::super::walls::exact_extrude_walls;
    let tail = Tail {
        option: 0,
        second: 1,
        taper: true,
        measurement: 2,
    };
    let (bytes, first, count) = frame_with_walls(3, 0, THREE_SLOTS, tail, Some(1160));
    assert_eq!((first, count), (106, 272));
    let prologue = read(&bytes, count).expect("a slotted prologue");
    assert_eq!(side_offsets(prologue), (false, [106, 119]));
    assert_eq!(
        prologue.distance_tail().map(|tail| tail.measurement),
        Some(DesignExtrudeMeasurement::EachSide)
    );
    let walls = exact_extrude_walls(&bytes, &prologue, count, &MEMBERS).expect("a wall block");
    assert!(walls.thin);
}

#[test]
fn five_slots_are_not_read_inside_their_last_reference() {
    let (bytes, first, count) = frame(1, 2, FIVE_SLOTS, PLAIN);
    assert_eq!((first, count), (126, 272));
    assert_eq!(View::u32_le_at(&bytes, 116), Some(4));
    let prologue = read(&bytes, count).expect("a slotted prologue");
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::OneSidedDistance)
    );
    assert_eq!(side_offsets(prologue), (false, [126, 139]));

    let mut through_all = bytes;
    through_all[126..130].copy_from_slice(&4_u32.to_le_bytes());
    let prologue = read(&through_all, count).expect("a shifted prologue");
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::OneSidedThroughAll)
    );
    assert_eq!(side_offsets(prologue), (true, [126, 140]));
}

#[test]
fn a_form_that_the_current_layout_refuses_reads_at_its_slot_lane() {
    let option = |option| Tail { option, ..PLAIN };
    for (value, opaque) in [(1, None), (0x3b68_9d7b, Some(0x3b68_9d7b))] {
        let (bytes, first, count) = frame(1, 2, FOUR_SLOTS, option(value));
        let prologue = read(&bytes, count).expect("a shifted prologue");
        assert_eq!(
            prologue.extent(),
            Some(DesignExtrudeExtent::OneSidedDistance)
        );
        assert_eq!(prologue.start(), DesignExtrudeStart::FromFace);
        assert_eq!(side_offsets(prologue), (true, [116, 130]));
        assert_eq!(
            prologue
                .opaque_distance_word()
                .map(|word| (word.value.get(), word.byte_offset)),
            opaque.map(|word| (word, u64_from_index(first + 9)))
        );
        assert!(distance_tail_admitted(prologue, u64_from_index(count)));
    }

    let (mut bytes, first, count) = frame(1, 2, FOUR_SLOTS, PLAIN);
    bytes[first..first + 4].copy_from_slice(&4_u32.to_le_bytes());
    let prologue = read(&bytes, count).expect("a shifted prologue");
    assert_eq!(
        prologue.extent(),
        Some(DesignExtrudeExtent::OneSidedThroughAll)
    );
    assert_eq!(side_offsets(prologue), (true, [116, 130]));
}

#[test]
fn the_ordinal_of_a_shape_target_is_no_extent() {
    let mut slots = FOUR_SLOTS;
    slots[5] = None;
    slots[6] = Some(1146);
    let (mut bytes, first, count) = frame(1, 2, slots, PLAIN);
    bytes[first..first + 9].copy_from_slice(&[1, 0, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!(MEMBERS[1], 1146);
    let read =
        |source| super::super::legacy_shifted_extrude_prologue(&bytes, 0, count, &MEMBERS, source);
    assert_eq!(read(super::super::LaneSource::Slots), None);
    assert_eq!(read(super::super::LaneSource::ReferenceCount), None);
}

#[test]
fn a_shape_target_at_the_lane_of_the_reference_count_keeps_its_ordinal() {
    let mut slots = FOUR_SLOTS;
    slots[5] = None;
    slots[6] = Some(1146);
    let (mut bytes, first, _) = frame(1, 0, slots, PLAIN);
    assert_eq!(first, 116);
    bytes[first..first + 9].copy_from_slice(&[1, 0, 0, 0, 0, 2, 0, 0, 0]);
    let prologue = read(&bytes, 272).expect("a slotted prologue");
    assert_eq!(prologue.extent(), Some(DesignExtrudeExtent::OneSidedToFace));
    assert!(matches!(
        prologue,
        DesignExtrudePrologue::ReferenceAware {
            first_side_target_ordinal: Some(target),
            ..
        } if target.scope_reference_ordinal == 1
    ));
}

#[test]
fn a_symmetric_distance_reads_its_measurement_word() {
    for (word, measurement) in [
        (1, DesignExtrudeMeasurement::WholeTravel),
        (2, DesignExtrudeMeasurement::EachSide),
    ] {
        for (start, slots, taper, second, place) in [
            (0, THREE_SLOTS, false, 0, 131),
            (0, THREE_SLOTS, true, 1, 141),
            (1, FOUR_SLOTS, false, 0, 141),
            (0, FOUR_SLOTS, true, 1, 151),
        ] {
            let tail = Tail {
                option: 0,
                second,
                taper,
                measurement: word,
            };
            let (bytes, first, count) = frame(3, start, slots, tail);
            let prologue = read(&bytes, count).expect("a shifted prologue");
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::SymmetricDistance)
            );
            assert_eq!(
                prologue.distance_tail(),
                Some(DesignExtrudeDistanceTail {
                    target_option: 0,
                    target_option_offset: u64_from_index(first + 9),
                    measurement,
                    measurement_offset: place,
                })
            );
            assert_eq!(prologue.opaque_distance_word(), None);
            let count = u64_from_index(count);
            assert!(distance_tail_admitted(prologue, count));
            assert!(!distance_tail_admitted(prologue, place + 3));
        }
    }
}

#[test]
fn a_tail_with_another_field_states_no_measurement() {
    let stated = Tail {
        measurement: 2,
        ..PLAIN
    };
    for tail in [
        PLAIN,
        Tail {
            measurement: 3,
            ..stated
        },
        Tail {
            second: 2,
            ..stated
        },
    ] {
        let (bytes, _, count) = frame(3, 0, THREE_SLOTS, tail);
        let prologue = read(&bytes, count).expect("a shifted prologue");
        assert_eq!(
            prologue.extent(),
            Some(DesignExtrudeExtent::SymmetricDistance)
        );
        assert_eq!(prologue.distance_tail(), None);
        assert!(distance_tail_admitted(prologue, u64_from_index(count)));
    }
}

#[test]
fn a_nonzero_target_option_of_a_symmetric_distance_is_an_opaque_word() {
    for (option, opaque) in [(1, None), (0x3b68_9d7b, Some(0x3b68_9d7b))] {
        let tail = Tail {
            option,
            second: 1,
            taper: true,
            measurement: 2,
        };
        let (bytes, first, count) = frame(3, 0, FOUR_SLOTS, tail);
        let prologue = read(&bytes, count).expect("a shifted prologue");
        assert_eq!(
            prologue.distance_tail().map(|tail| tail.measurement),
            Some(DesignExtrudeMeasurement::EachSide)
        );
        assert_eq!(
            prologue
                .opaque_distance_word()
                .map(|word| (word.value.get(), word.byte_offset)),
            opaque.map(|word| (word, u64_from_index(first + 9)))
        );
    }
}

#[test]
fn a_moved_or_sided_tail_is_refused() {
    let tail = Tail {
        measurement: 2,
        ..PLAIN
    };
    let (bytes, _, count) = frame(3, 0, THREE_SLOTS, tail);
    let stored = read(&bytes, count).expect("a shifted prologue");
    let count = u64_from_index(count);
    let changes: [fn(&mut DesignExtrudeDistanceTail); 3] = [
        |tail| tail.measurement_offset += 1,
        |tail| tail.target_option_offset += 1,
        |tail| tail.measurement = DesignExtrudeMeasurement::Sided,
    ];
    for change in changes {
        let mut changed = stored;
        let DesignExtrudePrologue::LegacyShifted {
            distance_tail: Some(tail),
            ..
        } = &mut changed
        else {
            panic!("a legacy shifted prologue with a tail")
        };
        change(tail);
        assert!(!distance_tail_admitted(changed, count), "{changed:?}");
    }
}
