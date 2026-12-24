// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::extrude::DesignExtrudeStart;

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
    let count = first + if tail.taper { 156 } else { 146 };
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

#[test]
fn a_fourth_slot_moves_the_first_side_extent_at_every_start() {
    for (start, support) in [
        (0, DesignExtrudeStart::ProfilePlane),
        (1, DesignExtrudeStart::OffsetProfilePlane),
        (2, DesignExtrudeStart::FromFace),
    ] {
        let (bytes, first, count) = frame(1, start, FOUR_SLOTS, PLAIN);
        assert_eq!((first, count), (116, 262));
        assert_eq!(View::u32_le_at(&bytes, 106), Some(4));
        let prologue = read(&bytes, count).expect("a shifted prologue");
        assert_eq!(prologue.start(), support);
        assert_eq!(
            prologue.extent(),
            Some(DesignExtrudeExtent::OneSidedDistance)
        );
        let DesignExtrudePrologue::LegacyShifted {
            side_extent_discriminator_offsets,
            ..
        } = prologue
        else {
            panic!("a legacy shifted prologue")
        };
        assert_eq!(side_extent_discriminator_offsets, [116, 130]);
        assert_eq!(prologue.distance_tail(), None);
    }
}

#[test]
fn a_symmetric_distance_reads_its_measurement_word() {
    for (word, measurement) in [
        (1, DesignExtrudeMeasurement::WholeTravel),
        (2, DesignExtrudeMeasurement::EachSide),
    ] {
        for (slots, taper, second, place) in [
            (THREE_SLOTS, false, 0, 131),
            (THREE_SLOTS, true, 1, 141),
            (FOUR_SLOTS, false, 0, 141),
            (FOUR_SLOTS, true, 1, 151),
        ] {
            let tail = Tail {
                option: 0,
                second,
                taper,
                measurement: word,
            };
            let (bytes, first, count) = frame(3, 0, slots, tail);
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
            assert!(symmetric_tail_admitted(prologue, count));
            assert!(!symmetric_tail_admitted(prologue, place + 3));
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
        assert!(symmetric_tail_admitted(prologue, u64_from_index(count)));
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
        assert!(!symmetric_tail_admitted(changed, count), "{changed:?}");
    }
}
