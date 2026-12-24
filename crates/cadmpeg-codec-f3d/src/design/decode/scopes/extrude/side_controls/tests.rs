// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::extrude::DesignExtrudeExtent;
use crate::test_support::typed_reference_scopes::typed_reference;

const GROUP: u32 = 400;
const REFERENCE_COUNT: usize = 260;

/// The control fields `[first, prefix, second]` of a side pair.
type Fields = (u32, u16, u32);

/// An Extrude prologue whose seventh slot names `GROUP`, and the offset of its
/// first-side extent.
fn frame(
    typed: bool,
    (direction, option): (u32, u32),
    [first, second]: [u32; 2],
    (first_control, prefix, second_control): Fields,
) -> (Vec<u8>, usize) {
    let operation = if typed { 22 } else { 28 };
    let mut bytes = vec![0; operation];
    for value in [2, direction, 1] {
        bytes.extend_from_slice(&u32::to_le_bytes(value));
    }
    bytes.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
    for component in [1.0_f64, 0.0, 0.0] {
        bytes.extend_from_slice(&component.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 6]);
    if typed {
        typed_reference(&mut bytes, GROUP);
    } else {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(GROUP).to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    let first_at = bytes.len();
    bytes.extend_from_slice(&first.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&first_control.to_le_bytes());
    bytes.extend_from_slice(&option.to_le_bytes());
    bytes.extend_from_slice(&second.to_le_bytes());
    bytes.extend_from_slice(&prefix.to_le_bytes());
    bytes.extend_from_slice(&second_control.to_le_bytes());
    bytes.resize(REFERENCE_COUNT + 40, 0);
    (bytes, first_at)
}

/// Six scope references with `GROUP` at `ordinal`.
fn members(ordinal: usize) -> Vec<u32> {
    let mut members = (300..306).collect::<Vec<u32>>();
    members[ordinal] = GROUP;
    members
}

fn prologue(bytes: &[u8], typed: bool, members: &[u32]) -> Option<DesignExtrudePrologue> {
    if typed {
        super::super::exact_typed_extrude_prologue(bytes, 0, REFERENCE_COUNT, members)
    } else {
        super::super::exact_current_extrude_prologue(bytes, 0, REFERENCE_COUNT, members, false)
    }
}

/// The controls of a frame that reads as `extent`.
fn controls(
    typed: bool,
    travel: (u32, u32),
    extents: [u32; 2],
    fields: Fields,
    extent: DesignExtrudeExtent,
) -> Option<DesignExtrudeSideControls> {
    let (bytes, _) = frame(typed, travel, extents, fields);
    let members = members(5);
    let prologue = prologue(&bytes, typed, &members).expect("an Extrude prologue");
    assert_eq!(prologue.extent(), Some(extent));
    let controls = exact_extrude_side_controls(&bytes, prologue, typed, &members);
    assert!(
        controls.is_none_or(|controls| extrude_side_controls_admitted(
            controls,
            prologue,
            members.len()
        ))
    );
    controls
}

fn stated((first, second_prefix, second): Fields) -> DesignExtrudeSideControls {
    DesignExtrudeSideControls {
        first,
        second_prefix,
        second,
        ..DesignExtrudeSideControls::default()
    }
}

#[test]
fn each_nonzero_control_field_of_a_through_all_side_is_kept() {
    use DesignExtrudeExtent as Form;
    for typed in [false, true] {
        for (direction, extents, fields, extent) in [
            (1, [4, 0], (2, 0, 0), Form::OneSidedThroughAll),
            (2, [4, 4], (2, 0, 2), Form::TwoSidedThroughAll),
            (2, [4, 4], (2, 1, 0), Form::TwoSidedThroughAll),
            (3, [4, 4], (0, 0, 2), Form::SymmetricThroughAll),
            (2, [1, 4], (0, 0, 2), Form::TwoSidedDistanceThroughAll),
            (2, [1, 4], (0, 1, 0), Form::TwoSidedDistanceThroughAll),
        ] {
            assert_eq!(
                controls(typed, (direction, 0), extents, fields, extent),
                Some(stated(fields)),
                "typed {typed}, direction {direction}, {extents:?}, {fields:?}"
            );
        }
        let zero = controls(typed, (1, 0), [4, 0], (0, 0, 0), Form::OneSidedThroughAll);
        assert_eq!(zero, None);
    }
}

#[test]
fn a_second_side_field_of_target_option_zero_is_kept_with_every_value() {
    for (second, fields, extent) in [
        (
            4,
            (0, 7, 3),
            DesignExtrudeExtent::TwoSidedDistanceThroughAll,
        ),
        (1, (0, 0, 2), DesignExtrudeExtent::TwoSidedDistance),
    ] {
        assert_eq!(
            controls(false, (2, 0), [1, second], fields, extent),
            Some(stated(fields))
        );
    }
}

#[test]
fn a_group_at_scope_reference_four_leaves_the_shape_target_reading_open() {
    for typed in [false, true] {
        for ordinal in 3..6 {
            let (bytes, first_at) = frame(typed, (1, 0), [4, 0], (2, 0, 0));
            let members = members(ordinal);
            let prologue = prologue(&bytes, typed, &members).expect("a through-all prologue");
            let controls = exact_extrude_side_controls(&bytes, prologue, typed, &members)
                .expect("the first control word");
            let expected = (ordinal == 4).then(|| DesignExtrudeTargetOrdinal {
                scope_reference_ordinal: 4,
                scope_reference_ordinal_offset: u64::try_from(first_at).unwrap(),
            });
            assert_eq!(
                controls.shape_target, expected,
                "typed {typed}, ordinal {ordinal}"
            );
            assert!(extrude_side_controls_admitted(controls, prologue, 6));
        }
    }
}

#[test]
fn controls_that_the_prologue_cannot_store_are_refused() {
    let (bytes, _) = frame(false, (1, 0), [4, 0], (2, 0, 0));
    let members = members(4);
    let one_sided = prologue(&bytes, false, &members).unwrap();
    let stored = exact_extrude_side_controls(&bytes, one_sided, false, &members).unwrap();
    let target = stored.shape_target.unwrap();
    assert!(extrude_side_controls_admitted(stored, one_sided, 6));
    assert!(!extrude_side_controls_admitted(stored, one_sided, 4));
    for changed in [
        DesignExtrudeSideControls { first: 3, ..stored },
        DesignExtrudeSideControls { first: 0, ..stored },
        DesignExtrudeSideControls {
            second: 2,
            ..stored
        },
        DesignExtrudeSideControls {
            second_prefix: 1,
            ..stored
        },
        DesignExtrudeSideControls {
            shape_target: Some(DesignExtrudeTargetOrdinal {
                scope_reference_ordinal: 5,
                ..target
            }),
            ..stored
        },
        DesignExtrudeSideControls {
            shape_target: Some(DesignExtrudeTargetOrdinal {
                scope_reference_ordinal_offset: target.scope_reference_ordinal_offset + 1,
                ..target
            }),
            ..stored
        },
    ] {
        assert!(
            !extrude_side_controls_admitted(changed, one_sided, 6),
            "{changed:?}"
        );
    }

    let (bytes, _) = frame(false, (2, 1), [1, 4], (0, 1, 2));
    let two_sided = prologue(&bytes, false, &members).unwrap();
    assert!(two_sided.distance_tail().is_some());
    let stored = exact_extrude_side_controls(&bytes, two_sided, false, &members).unwrap();
    assert!(extrude_side_controls_admitted(stored, two_sided, 6));
    let changed = DesignExtrudeSideControls {
        second: 3,
        ..stored
    };
    assert!(!extrude_side_controls_admitted(changed, two_sided, 6));
}

/// A one-sided through-all Extrude with its operation at offset 27, four present
/// slots, its first-side extent at offset 116, and the control word `control`.
fn legacy(control: u32) -> Vec<u8> {
    let mut bytes = vec![0; 400];
    for (at, value) in [(20, 1_u32), (27, 2), (31, 1), (35, 2), (116, 4)] {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[40..42].fill(1);
    bytes[45..53].copy_from_slice(&1.0_f64.to_le_bytes());
    for slot in [72, 83, 94, 105] {
        bytes[slot] = 1;
        bytes[slot + 1..slot + 5].copy_from_slice(&GROUP.to_le_bytes());
    }
    bytes[121..125].copy_from_slice(&control.to_le_bytes());
    bytes
}

#[test]
fn a_legacy_through_all_side_keeps_its_control_word() {
    let members = members(5);
    for reference_count in [262, 272, 276, 283, 294] {
        for control in [0, 2, 3] {
            let bytes = legacy(control);
            let prologue = super::super::exact_legacy_shifted_extrude_prologue(
                &bytes,
                0,
                reference_count,
                &members,
            )
            .expect("a legacy prologue");
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::OneSidedThroughAll)
            );
            let controls = exact_extrude_side_controls(&bytes, prologue, false, &members);
            let expected = (control != 0).then(|| stated((control, 0, 0)));
            assert_eq!(
                controls, expected,
                "reference count {reference_count}, control {control}"
            );
            if let Some(controls) = controls {
                assert!(extrude_side_controls_admitted(controls, prologue, 6));
                let spelling = SideSpelling::of(prologue, false);
                assert_eq!(spelling, SideSpelling::LegacyShifted);
                assert_eq!(
                    settled_side_controls(controls, prologue, spelling),
                    [false, true, true]
                );
            }
        }
    }
}

#[test]
fn control_word_two_is_settled_for_the_controlled_side_extents_only() {
    let members = members(5);
    for (direction, extents, fields, settled) in [
        (1, [4, 0], (2, 0, 0), [true; 3]),
        (2, [4, 4], (2, 0, 2), [true; 3]),
        (2, [1, 4], (0, 0, 2), [true; 3]),
        (2, [4, 2], (2, 0, 0), [false, true, true]),
        (2, [4, 1], (2, 0, 0), [false, true, true]),
        (3, [4, 4], (2, 0, 2), [false, true, false]),
        (3, [4, 4], (0, 0, 0), [true; 3]),
    ] {
        let (bytes, _) = frame(false, (2, 0), [4, 4], fields);
        let mut prologue = prologue(&bytes, false, &members).expect("a two-sided prologue");
        let DesignExtrudePrologue::ReferenceAware {
            direction_face_extend_values,
            side_extent_discriminators,
            ..
        } = &mut prologue
        else {
            panic!("a reference-aware prologue")
        };
        direction_face_extend_values[0] = direction;
        *side_extent_discriminators = extents;
        assert_eq!(
            settled_side_controls(stated(fields), prologue, SideSpelling::Plain),
            settled,
            "direction {direction}, {extents:?}, {fields:?}"
        );
    }
}

#[test]
fn control_word_two_is_settled_in_the_plain_spelling_only() {
    let members = members(5);
    for (typed, spelling) in [(false, SideSpelling::Plain), (true, SideSpelling::Typed)] {
        for (fields, settled) in [
            ((2, 0, 2), [!typed, true, !typed]),
            ((2, 1, 0), [!typed, false, true]),
            ((0, 0, 3), [true, true, false]),
        ] {
            let (bytes, _) = frame(typed, (2, 0), [4, 4], fields);
            let prologue = prologue(&bytes, typed, &members).expect("a two-sided prologue");
            assert_eq!(SideSpelling::of(prologue, typed), spelling);
            assert_eq!(
                settled_side_controls(stated(fields), prologue, spelling),
                settled,
                "typed {typed}, {fields:?}"
            );
        }
    }
}
