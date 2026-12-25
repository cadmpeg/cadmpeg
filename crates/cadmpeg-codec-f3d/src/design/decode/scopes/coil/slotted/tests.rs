// SPDX-License-Identifier: Apache-2.0
//! Slotted Coil prologues in both reference spellings.

use super::{read, SlottedCoil};
use crate::records::feature::coil::{
    DesignCoilExtent, DesignCoilSection, DesignCoilSectionPlacement,
};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::DesignFeatureKind;
use crate::test_support::indexed_header;

/// Support selection, placement construction, diameter, section size, taper
/// angle, the two driving dimensions, and the selected-entity group.
const NEW_BODY: [u32; 8] = [201, 202, 203, 204, 205, 206, 207, 208];
/// `NEW_BODY` and the body-target group with its member.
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
}

const FORM: Form = Form {
    extent: 2,
    operation: 4,
    typed: false,
    matrix: false,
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

/// The prologue of a left-hand Coil with an external triangle on the
/// trajectory, through its taper slot.
fn prologue(form: Form) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"371", 330);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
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
                    crate::records::identity::MaybeRecordedValue::Located(value) => value,
                    crate::records::identity::MaybeRecordedValue::Unlocated(_) => {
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
