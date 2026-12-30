// SPDX-License-Identifier: Apache-2.0
//! Slotted Coil prologues in both reference spellings.

use super::{read, SlottedCoil};
use crate::test_support::indexed_header;
use cadmpeg_f3d_native::records::feature::coil::{
    DesignCoilExtent, DesignCoilSection, DesignCoilSectionPlacement,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::identity::MaybeRecordedValue;

const NEW_BODY: [u32; 8] = [201, 202, 203, 204, 205, 206, 207, 208];
const BOOLEAN: [u32; 10] = [201, 202, 203, 204, 205, 206, 207, 208, 209, 210];

const LOCAL: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 1.5],
    [1.0, 0.0, 0.0, -2.0],
    [0.0, 0.0, 1.0, 0.25],
    [0.0, 0.0, 0.0, 1.0],
];

#[derive(Clone, Copy)]
struct Form {
    extent: u32,
    operation: u32,
    typed: bool,
    matrix: bool,
    prefixed: bool,
}

const FORM: Form = Form {
    extent: 2,
    operation: 4,
    typed: false,
    matrix: false,
    prefixed: true,
};

fn reference(bytes: &mut Vec<u8>, target: u32, typed: bool) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(target).to_le_bytes());
    if typed {
        bytes.extend_from_slice(&36_u32.to_le_bytes());
        bytes.extend_from_slice(b"D91D429C-1BB5-4640-B49F-69AF14F463E9");
    }
    bytes.extend_from_slice(&[0; 2]);
}

fn prologue(form: Form) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"371", 330);
    bytes.extend_from_slice(&[0; 9]);
    if form.prefixed {
        bytes.extend_from_slice(&1_u32.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&form.operation.to_le_bytes());
    bytes.extend_from_slice(&form.extent.to_le_bytes());
    let slot = |bytes: &mut Vec<u8>, target: Option<u32>| match target {
        Some(target) => reference(bytes, target, form.typed),
        None => bytes.push(0),
    };
    let (height, pitch, revolutions) = match form.extent {
        1 => (Some(207), None, Some(206)),
        2 => (None, Some(207), Some(206)),
        _ => (Some(206), Some(207), None),
    };
    slot(&mut bytes, Some(203));
    slot(&mut bytes, height);
    bytes.push(1);
    slot(&mut bytes, pitch);
    slot(&mut bytes, Some(208));
    slot(&mut bytes, Some(202));
    bytes.push(u8::from(!form.matrix));
    if form.matrix {
        for value in LOCAL.into_iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    slot(&mut bytes, revolutions);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    slot(&mut bytes, Some(204));
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    slot(&mut bytes, Some(205));
    bytes
}

fn parse(bytes: &[u8], members: &[u32]) -> Option<SlottedCoil> {
    read(
        bytes,
        0,
        bytes.len(),
        &DesignFeatureKind::CoilPrimitive,
        members,
    )
}

#[test]
fn a_slotted_coil_reads_each_extent_in_both_reference_spellings() {
    for (extent, expected) in [
        (1, DesignCoilExtent::RevolutionsHeight),
        (2, DesignCoilExtent::RevolutionsPitch),
        (3, DesignCoilExtent::HeightPitch),
    ] {
        for (typed, position_at) in [(false, 92), (true, 292)] {
            for matrix in [false, true] {
                let bytes = prologue(Form {
                    extent,
                    typed,
                    matrix,
                    ..FORM
                });
                let coil = parse(&bytes, &NEW_BODY).expect("a slotted coil");
                let read = coil.discriminators;
                let extent = read.extent.map(|extent| match extent {
                    MaybeRecordedValue::Located(value) => value,
                    MaybeRecordedValue::Unlocated(_) => {
                        panic!("the extent word is stored")
                    }
                });
                assert_eq!(
                    extent.map(|word| (word.value, word.offset)),
                    Some((expected, 30))
                );
                assert_eq!(read.operation, DesignExtrudeOperation::NewBody);
                assert!(!read.clockwise);
                let position_at = position_at + if matrix { 128 } else { 0 };
                assert_eq!(
                    read.section_placement,
                    Some(DesignCoilSectionPlacement::Center)
                );
                assert_eq!(read.section_placement_offset, Some(position_at));
                assert_eq!(read.section, Some(DesignCoilSection::ExternalTriangle));
                assert_eq!(
                    read.section_offset,
                    Some(position_at + if typed { 55 } else { 15 })
                );
                assert_eq!(
                    coil.transform.map(|stored| stored.transform.rows()),
                    matrix.then_some(LOCAL)
                );
            }
        }
    }
}

#[test]
fn a_prologue_without_its_prefix_word_stores_the_same_fields_four_bytes_earlier() {
    for (extent, members, operation) in [
        (1, NEW_BODY.as_slice(), 4),
        (2, NEW_BODY.as_slice(), 4),
        (3, NEW_BODY.as_slice(), 4),
        (2, BOOLEAN.as_slice(), 2),
    ] {
        for (typed, matrix) in [(false, false), (false, true), (true, false), (true, true)] {
            let form = Form {
                extent,
                operation,
                typed,
                matrix,
                prefixed: true,
            };
            let prefixed = parse(&prologue(form), members).expect("a prefixed coil");
            let bytes = prologue(Form {
                prefixed: false,
                ..form
            });
            let coil = parse(&bytes, members).expect("an unprefixed coil");
            assert_eq!(
                coil.transform.map(|stored| stored.transform.rows()),
                matrix.then_some(LOCAL)
            );
            let (read, whole) = (coil.discriminators, prefixed.discriminators);
            assert_eq!(read.operation, whole.operation);
            assert_eq!(read.clockwise, whole.clockwise);
            assert_eq!(read.section, whole.section);
            assert_eq!(read.section_placement, whole.section_placement);
            assert_eq!(read.operation_offset, 22);
            assert_eq!(read.clockwise_offset, Some(21));
            let words = |coil: &super::CoilDiscriminators| {
                let extent = match coil.extent {
                    Some(MaybeRecordedValue::Located(word)) => word,
                    other => panic!("the extent word is stored, found {other:?}"),
                };
                (
                    extent.value,
                    [
                        Some(extent.offset),
                        coil.section_placement_offset,
                        coil.section_offset,
                    ],
                )
            };
            let ((extent, at), (whole_extent, whole_at)) = (words(&read), words(&whole));
            assert_eq!(extent, whole_extent);
            assert_eq!(at.map(|offset| offset.map(|offset| offset + 4)), whole_at);
        }
    }
}

#[test]
fn an_unprefixed_coil_refuses_a_foreign_prologue() {
    let bytes = prologue(Form {
        prefixed: false,
        ..FORM
    });
    // The zero run, the left-hand Boolean, the operation, the extent, the
    // diameter reference, the null height, the separator byte, the placement
    // reference, the identity byte, the section position, and the section
    // shape.
    for (offset, value) in [
        (11, 1),
        (20, 1),
        (21, 2),
        (22, 5),
        (26, 1),
        (26, 5),
        (31, 90),
        (41, 1),
        (42, 0),
        (66, 203),
        (76, 2),
        (88, 4),
        (103, 5),
    ] {
        let mut broken = bytes.clone();
        broken[offset] = value;
        assert!(parse(&broken, &NEW_BODY).is_none(), "offset {offset}");
    }
    assert!(parse(&bytes, &BOOLEAN).is_none());
}

#[test]
fn a_slotted_coil_with_ten_references_states_its_boolean_operation() {
    for (operation, expected) in [
        (1, DesignExtrudeOperation::Join),
        (2, DesignExtrudeOperation::Cut),
        (3, DesignExtrudeOperation::Intersect),
    ] {
        for typed in [false, true] {
            let bytes = prologue(Form {
                extent: 1,
                operation,
                typed,
                ..FORM
            });
            let coil = parse(&bytes, &BOOLEAN).expect("a slotted Boolean coil");
            assert_eq!(coil.discriminators.operation, expected);
            assert_eq!(coil.discriminators.operation_offset, 26);
            assert!(parse(&bytes, &NEW_BODY).is_none());
        }
    }
    assert!(parse(&prologue(FORM), &BOOLEAN).is_none());
}

#[test]
fn a_slotted_coil_refuses_a_foreign_prologue() {
    let bytes = prologue(FORM);
    // The zero run, the form constant, the zero byte, the left-hand Boolean,
    // the operation, the extent, the diameter reference, the null height, the
    // separator byte, the placement reference, the identity byte, the section
    // position, and the section shape.
    for (offset, value) in [
        (11, 1),
        (20, 2),
        (24, 1),
        (25, 2),
        (26, 5),
        (30, 1),
        (30, 5),
        (35, 90),
        (45, 1),
        (46, 0),
        (70, 203),
        (80, 2),
        (92, 4),
        (107, 5),
    ] {
        let mut broken = bytes.clone();
        broken[offset] = value;
        assert!(parse(&broken, &NEW_BODY).is_none(), "offset {offset}");
    }
    for end in 0..bytes.len() {
        assert!(parse(&bytes[..end], &NEW_BODY).is_none(), "end {end}");
    }
    let mut reflected = prologue(Form {
        matrix: true,
        ..FORM
    });
    reflected[81 + 8..81 + 16].copy_from_slice(&1.0_f64.to_le_bytes());
    assert!(parse(&reflected, &NEW_BODY).is_none());
}
