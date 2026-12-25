// SPDX-License-Identifier: Apache-2.0
use crate::layout::current_extrude_face_target_payload as payload;
use crate::layout::current_extrude_non_target_extent_pair as pair;
use crate::layout::current_extrude_wall_block as block;
use crate::records::feature::extrude::{
    DesignExtrudePrologue, DesignExtrudeWall, DesignExtrudeWallLocation, DesignExtrudeWalls,
};
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};

const FIRST: usize = 77;
const SECOND: usize = FIRST + pair::SECOND_SIDE_EXTENT;
const TAPER_SLOT: usize = SECOND + 10;
const REFERENCE_COUNT: usize = 200;
const TAPER: u32 = 255;
const FIRST_WALL: u32 = 258;
const SECOND_WALL: u32 = 263;

fn reference(bytes: &mut [u8], at: usize, record: u32) -> usize {
    bytes[at] = 1;
    bytes[at + 1..at + 5].copy_from_slice(&record.to_le_bytes());
    at + 11
}

/// A current reference-aware distance prologue with seven null slots and the
/// thin-wall block `thin`, `[location, wall record]` per side. A two-sided
/// frame names `TAPER` in its side-two taper slot.
fn frame(direction: u32, thin: u8, walls: [(u32, Option<u32>); 2]) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; 240];
    bytes[28..32].copy_from_slice(&4u32.to_le_bytes());
    bytes[32..36].copy_from_slice(&direction.to_le_bytes());
    bytes[36..40].copy_from_slice(&1u32.to_le_bytes());
    bytes[46..54].copy_from_slice(&1f64.to_le_bytes());
    bytes[FIRST..FIRST + 4].copy_from_slice(&1u32.to_le_bytes());
    let second = u32::from(direction == 2);
    bytes[SECOND..SECOND + 4].copy_from_slice(&second.to_le_bytes());
    let separator = if direction == 2 {
        reference(&mut bytes, TAPER_SLOT, TAPER)
    } else {
        TAPER_SLOT + 1
    };
    let measurement = separator + 1;
    bytes[measurement + block::THIN] = thin;
    let mut at = measurement + block::FIRST_LOCATION;
    for (location, wall) in walls {
        bytes[at..at + 4].copy_from_slice(&location.to_le_bytes());
        at = match wall {
            Some(record) => reference(&mut bytes, at + 4, record),
            None => at + 5,
        };
    }
    (bytes, measurement)
}

fn parse(bytes: &[u8], members: &[u32]) -> Option<DesignExtrudeWalls> {
    let prologue =
        super::super::exact_current_extrude_prologue(bytes, 0, REFERENCE_COUNT, members, false)?;
    super::exact_extrude_walls(bytes, &prologue, REFERENCE_COUNT, members)
}

fn wall(location: DesignExtrudeWallLocation, at: usize, owner: Option<u32>) -> DesignExtrudeWall {
    DesignExtrudeWall {
        location,
        location_offset: u64::try_from(at).unwrap(),
        owner,
    }
}

#[test]
fn a_one_sided_thin_extrude_names_its_wall_owner() {
    let (bytes, measurement) = frame(1, 1, [(0, Some(FIRST_WALL)), (0, None)]);
    let first = measurement + block::FIRST_LOCATION;
    assert_eq!(
        parse(&bytes, &[FIRST_WALL]),
        Some(DesignExtrudeWalls {
            thin: true,
            thin_offset: u64::try_from(measurement + block::THIN).unwrap(),
            sides: [
                wall(DesignExtrudeWallLocation::Side1, first, Some(FIRST_WALL)),
                wall(DesignExtrudeWallLocation::Side1, first + 15, None),
            ],
        })
    );
}

#[test]
fn a_two_sided_thin_extrude_names_a_wall_owner_for_each_side() {
    let (bytes, measurement) = frame(2, 1, [(0, Some(FIRST_WALL)), (2, Some(SECOND_WALL))]);
    let first = measurement + block::FIRST_LOCATION;
    let parsed = parse(&bytes, &[TAPER, FIRST_WALL, SECOND_WALL]).unwrap();
    assert_eq!(
        parsed.sides,
        [
            wall(DesignExtrudeWallLocation::Side1, first, Some(FIRST_WALL)),
            wall(
                DesignExtrudeWallLocation::Side2,
                first + 15,
                Some(SECOND_WALL)
            ),
        ]
    );
}

#[test]
fn a_thin_extrude_keeps_its_walls_behind_the_control_fields_of_a_through_all_side() {
    let (distance, _) = frame(2, 1, [(0, Some(FIRST_WALL)), (2, Some(SECOND_WALL))]);
    let members = [TAPER, FIRST_WALL, SECOND_WALL];
    let expected = parse(&distance, &members);
    assert!(expected.is_some());
    for (second, prefix, control, walls) in [
        (4, 0, 0, expected),
        (4, 0, 2, expected),
        (4, 1, 0, expected),
        (4, 0, 3, None),
        (1, 0, 2, None),
    ] {
        let mut bytes = distance.clone();
        bytes[SECOND..SECOND + 4].copy_from_slice(&u32::to_le_bytes(second));
        bytes[SECOND + 4..SECOND + 6].copy_from_slice(&u16::to_le_bytes(prefix));
        bytes[SECOND + 6..SECOND + 10].copy_from_slice(&u32::to_le_bytes(control));
        assert_eq!(
            parse(&bytes, &members),
            walls,
            "second side {second}, prefix {prefix}, control {control}"
        );
    }
}

#[test]
fn a_solid_extrude_keeps_its_wall_locations_and_names_no_owner() {
    let (bytes, measurement) = frame(1, 0, [(1, None), (2, None)]);
    let first = measurement + block::FIRST_LOCATION;
    let parsed = parse(&bytes, &[]).unwrap();
    assert!(!parsed.thin);
    assert_eq!(
        parsed.sides,
        [
            wall(DesignExtrudeWallLocation::Center, first, None),
            wall(DesignExtrudeWallLocation::Side2, first + 5, None),
        ]
    );
}

/// Reads the prologue and the walls of a solid one-sided distance that stores
/// `word` in its target option.
fn parse_behind_word(
    mut bytes: Vec<u8>,
    word: u32,
    members: &[u32],
) -> (DesignExtrudePrologue, Option<DesignExtrudeWalls>) {
    bytes[36..40].copy_from_slice(&2u32.to_le_bytes());
    bytes[41] = 1;
    let option = FIRST + pair::TARGET_OPTION;
    bytes[option..option + 4].copy_from_slice(&word.to_le_bytes());
    let prologue = super::super::exact_extrude_prologue(
        &bytes,
        0,
        bytes.len(),
        "300",
        "260",
        REFERENCE_COUNT,
        members,
    )
    .unwrap();
    let walls = super::exact_extrude_walls(&bytes, &prologue, REFERENCE_COUNT, members);
    (prologue, walls)
}

#[test]
fn the_wall_block_is_read_behind_an_opaque_target_option() {
    let members = [FIRST_WALL];
    for (thin, owner) in [(1, Some(FIRST_WALL)), (0, None)] {
        let (bytes, _) = frame(1, thin, [(2, owner), (0, None)]);
        let (plain, expected) = parse_behind_word(bytes.clone(), 0, &members);
        assert_eq!(plain.opaque_distance_word(), None);
        assert_eq!(expected.unwrap().thin, thin == 1);
        for word in [1, 0x1234_abcd] {
            let (prologue, walls) = parse_behind_word(bytes.clone(), word, &members);
            assert_eq!(prologue.opaque_distance_word().unwrap().value.get(), word);
            assert_eq!(walls, expected);
            assert!(super::stores_wall_block(&prologue, false, None));
            assert!(!super::stores_wall_block(&prologue, true, None));
        }
    }
    let (unknown, _) = frame(1, 2, [(0, None), (0, None)]);
    assert_eq!(parse_behind_word(unknown, 5, &members).1, None);
}

/// The profile-group count takes the place of the block in type versions 5
/// and 6.
#[test]
fn an_early_type_version_stores_no_wall_block() {
    let (bytes, _) = frame(1, 0, [(0, None), (0, None)]);
    let (prologue, walls) = parse_behind_word(bytes, 0, &[]);
    assert!(walls.is_some());
    for (version, stored) in [
        (Some(5), false),
        (Some(6), false),
        (Some(8), true),
        (None, true),
    ] {
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_prologue: Some(prologue),
                extrude_walls: walls,
                ..DesignExtrudeScope::default()
            })),
            10,
        );
        super::withhold_absent_walls(&mut scope, version);
        let read = scope.extrude_mut().unwrap().extrude_walls;
        assert_eq!(read, walls.filter(|_| stored));
    }
}

#[test]
fn a_block_with_an_unknown_value_or_a_foreign_owner_is_not_read() {
    let (flag, _) = frame(1, 2, [(0, None), (0, None)]);
    assert_eq!(parse(&flag, &[]), None);
    let (location, _) = frame(1, 1, [(3, None), (0, None)]);
    assert_eq!(parse(&location, &[]), None);
    let (foreign, _) = frame(1, 1, [(0, Some(FIRST_WALL)), (0, None)]);
    assert_eq!(parse(&foreign, &[FIRST_WALL + 1]), None);
    let (mut gap, _) = frame(1, 0, [(0, None), (0, None)]);
    gap[SECOND + 6] = 1;
    assert_eq!(parse(&gap, &[]), None);
}

const OFFSET: u32 = 250;

/// A current reference-aware one-sided face-target prologue whose payload
/// names `OFFSET`, followed by a thin-wall block that names `FIRST_WALL`.
fn target_frame() -> (Vec<u8>, usize) {
    let mut bytes = vec![0; 240];
    bytes[28..32].copy_from_slice(&4u32.to_le_bytes());
    bytes[32..36].copy_from_slice(&1u32.to_le_bytes());
    bytes[36..40].copy_from_slice(&1u32.to_le_bytes());
    bytes[46..54].copy_from_slice(&1f64.to_le_bytes());
    bytes[FIRST..FIRST + 4].copy_from_slice(&2u32.to_le_bytes());
    reference(
        &mut bytes,
        FIRST + payload::FIRST_SIDE_OFFSET_REFERENCE,
        OFFSET,
    );
    let measurement = FIRST + payload::SECOND_SIDE_EXTENT + 12;
    bytes[measurement + block::THIN] = 1;
    let first = measurement + block::FIRST_LOCATION;
    reference(&mut bytes, first + 4, FIRST_WALL);
    (bytes, measurement)
}

#[test]
fn a_face_target_thin_extrude_names_its_wall_owner() {
    let (bytes, measurement) = target_frame();
    let first = measurement + block::FIRST_LOCATION;
    assert_eq!(
        parse(&bytes, &[OFFSET, FIRST_WALL]),
        Some(DesignExtrudeWalls {
            thin: true,
            thin_offset: u64::try_from(measurement + block::THIN).unwrap(),
            sides: [
                wall(DesignExtrudeWallLocation::Side1, first, Some(FIRST_WALL)),
                wall(DesignExtrudeWallLocation::Side1, first + 15, None),
            ],
        })
    );
    let (mut second_target, _) = target_frame();
    second_target[FIRST + payload::SECOND_SIDE_EXTENT] = 2;
    assert_eq!(parse(&second_target, &[OFFSET, FIRST_WALL]), None);
}

/// A two-sided face-target prologue with target option `0` and a distance
/// second side stores the side-two taper slot after its payload's second-side
/// extent, then the thin-wall block with a wall owner for each side.
#[test]
fn a_face_target_and_distance_thin_extrude_names_a_wall_owner_for_each_side() {
    let mut bytes = vec![0; 240];
    bytes[28..32].copy_from_slice(&4u32.to_le_bytes());
    bytes[32..36].copy_from_slice(&2u32.to_le_bytes());
    bytes[36..40].copy_from_slice(&1u32.to_le_bytes());
    bytes[46..54].copy_from_slice(&1f64.to_le_bytes());
    bytes[FIRST..FIRST + 4].copy_from_slice(&2u32.to_le_bytes());
    reference(
        &mut bytes,
        FIRST + payload::FIRST_SIDE_OFFSET_REFERENCE,
        OFFSET,
    );
    let second = FIRST + payload::SECOND_SIDE_EXTENT;
    bytes[second..second + 4].copy_from_slice(&1u32.to_le_bytes());
    let separator = reference(&mut bytes, second + 10, TAPER);
    let measurement = separator + 1;
    bytes[measurement + block::THIN] = 1;
    let first = measurement + block::FIRST_LOCATION;
    let second_location = reference(&mut bytes, first + 4, FIRST_WALL);
    bytes[second_location..second_location + 4].copy_from_slice(&2u32.to_le_bytes());
    reference(&mut bytes, second_location + 4, SECOND_WALL);
    let parsed = parse(&bytes, &[OFFSET, TAPER, FIRST_WALL, SECOND_WALL]).unwrap();
    assert!(parsed.thin);
    assert_eq!(
        parsed.sides,
        [
            wall(DesignExtrudeWallLocation::Side1, first, Some(FIRST_WALL)),
            wall(
                DesignExtrudeWallLocation::Side2,
                second_location,
                Some(SECOND_WALL)
            ),
        ]
    );
}
