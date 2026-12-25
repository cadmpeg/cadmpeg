// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::up_axis::UpAxis;

use super::{apply, read_registered_stream, read_stream, UpAxisRead, Y_UP_PAIR, Z_UP_PAIR};
use crate::design::decode::meta::AssetSettingsRegistration;
use crate::layout::base_feature_asset_settings as settings;

/// The layout template at stream offset `prefix` with the given pairs. Its
/// reference and scene fields are zero.
fn template_stream(
    prefix: usize,
    first: ([f64; 3], [f64; 3]),
    second: ([f64; 3], [f64; 3]),
) -> Vec<u8> {
    let mut record = settings::TEMPLATE.to_vec();
    record[..4].copy_from_slice(&3u32.to_le_bytes());
    record[4..7].copy_from_slice(b"001");
    record[7..11].copy_from_slice(&0u32.to_le_bytes());
    for (at, vector) in [
        (settings::FRONT_A, first.0),
        (settings::UP_A, first.1),
        (settings::FRONT_B, second.0),
        (settings::UP_B, second.1),
    ] {
        for (slot, value) in vector.iter().enumerate() {
            record[at + 8 * slot..at + 8 * slot + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    let mut out = vec![0xAA; prefix];
    out.extend_from_slice(&record);
    out
}

/// The 494-byte `AssetSettings` record at stream offset `prefix` with the
/// given pairs: three plain references and the stored scene scale.
fn stream(prefix: usize, first: ([f64; 3], [f64; 3]), second: ([f64; 3], [f64; 3])) -> Vec<u8> {
    let mut out = template_stream(prefix, first, second);
    let plain = Reference::Plain.bytes();
    for at in [
        settings::UNIT_SYSTEM,
        settings::NAMED_VIEWS,
        settings::LIGHTING,
    ] {
        out[prefix + at..prefix + at + plain.len()].copy_from_slice(&plain);
    }
    for (slot, value) in super::SCENE_SCALE_VALUE.iter().enumerate() {
        let at = prefix + settings::SCENE_SCALE + 8 * slot;
        out[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    out
}

#[test]
fn the_z_up_form_reads_as_z() {
    let bytes = stream(0, Z_UP_PAIR, Z_UP_PAIR);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Z)));
}

#[test]
fn the_y_up_form_reads_as_y_at_a_stream_offset() {
    let bytes = stream(37, Y_UP_PAIR, Y_UP_PAIR);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Y)));
}

#[test]
fn a_negative_zero_component_is_a_zero_component() {
    let y_up = ([-0.0, 0.0, -1.0], [-0.0, 1.0, -0.0]);
    let bytes = stream(0, y_up, Y_UP_PAIR);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Y)));
}

#[test]
fn different_recognised_pairs_assume_the_first_axis() {
    let bytes = stream(0, Z_UP_PAIR, Y_UP_PAIR);
    assert!(matches!(
        read_stream(&bytes),
        Some(UpAxisRead::Assumed {
            axis: UpAxis::Z,
            copy: 1
        })
    ));
}

#[test]
fn a_pair_that_is_neither_form_states_no_axis() {
    let other = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let bytes = stream(0, other, other);
    assert_eq!(
        read_stream(&bytes),
        Some(UpAxisRead::Unrecognized {
            front: other.0,
            up: other.1,
            copies_agree: true,
        })
    );
    let mixed = ([0.0, 1.0, 0.0], [0.0, 1.0, 0.0]);
    assert!(matches!(
        read_stream(&stream(0, mixed, mixed)),
        Some(UpAxisRead::Unrecognized { .. })
    ));
}

#[test]
fn a_stream_without_record_zero_reads_nothing() {
    assert_eq!(read_stream(&[0u8; 600]), None);
}

#[test]
fn a_short_or_differently_keyed_record_zero_is_unreadable() {
    let mut bytes = stream(0, Z_UP_PAIR, Z_UP_PAIR);
    bytes.truncate(settings::UP_B + 8);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::RecordUnreadable));
    let mut keyed = stream(0, Z_UP_PAIR, Z_UP_PAIR);
    keyed[settings::KEY + 4] ^= 0xFF;
    assert_eq!(read_stream(&keyed), Some(UpAxisRead::RecordUnreadable));
}

#[test]
fn apply_sets_the_axis_or_charges_a_loss() {
    let mut axis = None;
    let mut losses = Vec::new();
    apply(UpAxisRead::Absent, &mut axis, &mut losses);
    assert_eq!((axis, losses.len()), (None, 0));
    apply(UpAxisRead::Stated(UpAxis::Y), &mut axis, &mut losses);
    assert_eq!((axis, losses.len()), (Some(UpAxis::Y), 0));
    apply(UpAxisRead::RecordUnreadable, &mut axis, &mut losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SettingsUpAxisRecordUnreadable.kind()
    );
    losses.clear();

    let mut axis = None;
    let bytes = stream(0, Z_UP_PAIR, Y_UP_PAIR);
    apply(read_stream(&bytes).unwrap(), &mut axis, &mut losses);
    assert_eq!(axis, Some(UpAxis::Z));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SettingsUpAxisCopyAssumed.kind()
    );
}

#[test]
fn a_pair_of_no_form_is_a_loss_that_states_the_pair() {
    let other = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    for (second, differ) in [(other, false), (Z_UP_PAIR, true)] {
        let read = UpAxisRead::Unrecognized {
            front: other.0,
            up: other.1,
            copies_agree: second == other,
        };
        let (mut axis, mut losses) = (None, Vec::new());
        apply(read, &mut axis, &mut losses);
        assert_eq!(axis, None);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::SettingsUpAxisUnrecognized.kind()
        );
        assert!(
            loss.message
                .contains("front [1.0, 0.0, 0.0], up [0.0, 0.0, 1.0]"),
            "{}",
            loss.message
        );
        assert_eq!(loss.message.contains("two copies differ"), differ);
    }
}

#[test]
fn the_stored_pair_follows_the_document_up_axis() {
    use super::stored_pair;
    assert_eq!(stored_pair(Some(UpAxis::Y)), Y_UP_PAIR);
    assert_eq!(stored_pair(Some(UpAxis::Z)), Z_UP_PAIR);
    assert_eq!(stored_pair(None), Z_UP_PAIR);
}

/// A stream whose first record, record 0, is another record and whose
/// `AssetSettings` record, with the given pairs, is record `record`.
fn later_record_stream(
    record: u32,
    first: ([f64; 3], [f64; 3]),
    second: ([f64; 3], [f64; 3]),
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"002");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&[0xBB; 40]);
    let settings_at = out.len();
    out.extend_from_slice(&stream(0, first, second));
    out[settings_at + 7..settings_at + 11].copy_from_slice(&record.to_le_bytes());
    out
}

#[test]
fn a_registered_later_record_is_read_at_its_index() {
    let bytes = later_record_stream(4, Y_UP_PAIR, Y_UP_PAIR);
    assert_eq!(
        read_registered_stream(&bytes, AssetSettingsRegistration::Record(4)),
        Some(UpAxisRead::Stated(UpAxis::Y))
    );
    assert_eq!(
        read_registered_stream(&bytes, AssetSettingsRegistration::Unregistered),
        Some(UpAxisRead::RecordUnreadable)
    );
}

/// A stream whose record 0 holds the settings key and `zero` pairs, followed
/// by record 4 with the settings key corrupted and Y-up pairs.
fn corrupted_record_four_stream(zero: ([f64; 3], [f64; 3])) -> Vec<u8> {
    let mut bytes = stream(0, zero, zero);
    let later = bytes.len();
    bytes.extend_from_slice(&stream(0, Y_UP_PAIR, Y_UP_PAIR));
    bytes[later + 7..later + 11].copy_from_slice(&4u32.to_le_bytes());
    bytes[later + settings::KEY + 4] ^= 0xFF;
    bytes
}

#[test]
fn an_unreadable_registered_record_keeps_the_axis_of_record_zero() {
    let bytes = corrupted_record_four_stream(Z_UP_PAIR);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Z)));
    for record in [4, 9] {
        assert_eq!(
            read_registered_stream(&bytes, AssetSettingsRegistration::Record(record)),
            Some(UpAxisRead::RecordZeroAssumed {
                axis: UpAxis::Z,
                record
            })
        );
    }
}

#[test]
fn an_unreadable_registered_record_keeps_an_unrecognized_record_zero() {
    let other = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let bytes = corrupted_record_four_stream(other);
    assert_eq!(
        read_registered_stream(&bytes, AssetSettingsRegistration::Record(4)),
        read_stream(&bytes)
    );
    assert!(matches!(
        read_stream(&bytes),
        Some(UpAxisRead::Unrecognized { .. })
    ));
}

#[test]
fn an_unreadable_registered_record_keeps_the_recognised_copy_of_record_zero() {
    let unstated = ([0.0; 3], [0.0; 3]);
    for (first, second, axis, copy) in [
        (Z_UP_PAIR, Y_UP_PAIR, UpAxis::Z, 1),
        (unstated, Y_UP_PAIR, UpAxis::Y, 2),
    ] {
        let mut bytes = stream(0, first, second);
        let later = bytes.len();
        bytes.extend_from_slice(&corrupted_record_four_stream(Y_UP_PAIR)[later..]);
        for record in [4, 9] {
            let read = read_registered_stream(&bytes, AssetSettingsRegistration::Record(record));
            assert_eq!(read, Some(UpAxisRead::Assumed { axis, copy }));
            let mut stated = None;
            let mut losses = Vec::new();
            apply(read.unwrap(), &mut stated, &mut losses);
            assert_eq!(stated, Some(axis));
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::SettingsUpAxisCopyAssumed.kind()
            );
        }
    }
}

#[test]
fn an_unreadable_registered_record_without_a_record_zero_form_names_itself() {
    let mut bytes = later_record_stream(4, Y_UP_PAIR, Y_UP_PAIR);
    let key = bytes.len() - stream(0, Y_UP_PAIR, Y_UP_PAIR).len() + settings::KEY + 4;
    bytes[key] ^= 0xFF;
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::RecordUnreadable));
    for record in [4, 9] {
        assert_eq!(
            read_registered_stream(&bytes, AssetSettingsRegistration::Record(record)),
            Some(UpAxisRead::RegisteredRecordUnreadable { record })
        );
    }
}

#[test]
fn registered_record_zero_and_no_registration_keep_the_record_zero_rule() {
    for bytes in [
        stream(0, Y_UP_PAIR, Y_UP_PAIR),
        stream(0, Z_UP_PAIR, Y_UP_PAIR),
        vec![0u8; 600],
        later_record_stream(4, Y_UP_PAIR, Y_UP_PAIR),
    ] {
        for registration in [
            AssetSettingsRegistration::Record(0),
            AssetSettingsRegistration::Unregistered,
        ] {
            assert_eq!(
                read_registered_stream(&bytes, registration),
                read_stream(&bytes)
            );
        }
    }
}

#[test]
fn an_unreadable_registered_record_charges_the_record_loss_with_its_index() {
    let mut axis = Some(UpAxis::Z);
    let mut losses = Vec::new();
    apply(
        UpAxisRead::RegisteredRecordUnreadable { record: 4 },
        &mut axis,
        &mut losses,
    );
    assert_eq!(axis, None);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SettingsUpAxisRecordUnreadable.kind()
    );
    assert!(
        losses[0].message.contains("record 4"),
        "{}",
        losses[0].message
    );
}

#[test]
fn record_zero_assumed_states_the_axis_and_charges_its_loss() {
    let mut axis = None;
    let mut losses = Vec::new();
    apply(
        UpAxisRead::RecordZeroAssumed {
            axis: UpAxis::Z,
            record: 4,
        },
        &mut axis,
        &mut losses,
    );
    assert_eq!(axis, Some(UpAxis::Z));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SettingsUpAxisRecordZeroAssumed.kind()
    );
    assert!(
        losses[0].message.contains("record 4"),
        "{}",
        losses[0].message
    );
}

#[test]
fn the_document_reads_the_record_that_its_type_table_registers() {
    let bulk = later_record_stream(4, Y_UP_PAIR, Y_UP_PAIR);
    let read = |entities: Option<&[u64]>| {
        crate::test_support::zip_fixture::with_scan(
            &crate::test_support::zip_fixture::registered_archive(&bulk, entities),
            super::decode_document_up_axis,
        )
    };
    assert_eq!(read(Some(&[4])), UpAxisRead::Stated(UpAxis::Y));
    assert_eq!(read(None), UpAxisRead::RecordUnreadable);
    assert_eq!(read(Some(&[4, 5])), UpAxisRead::RecordUnreadable);
}

/// A design stream whose first record is another record, with a body-recipe
/// family marker whose zero word the index scan reads as a record-0 header.
#[test]
fn a_record_zero_candidate_inside_another_record_states_nothing() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"001");
    bytes.extend_from_slice(&5u32.to_le_bytes());
    bytes.extend_from_slice(&[0xAA; 40]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"322");
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0xAA; 40]);
    assert_eq!(read_stream(&bytes), None);
}

const PLAIN: usize = super::PLAIN_REFERENCE_LEN;
const TYPED: usize = crate::bytes::TYPED_LOCAL_REFERENCE_LEN;
const WIDE: usize = super::WIDE_SEPARATOR_LEN;

/// The stored forms of a reference field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reference {
    Null,
    Plain,
    Typed,
}

impl Reference {
    fn bytes(self) -> Vec<u8> {
        match self {
            Self::Null => vec![0],
            Self::Plain => {
                let mut out = vec![1];
                out.extend_from_slice(&0x96u32.to_le_bytes());
                out.extend_from_slice(&[0; 6]);
                out
            }
            Self::Typed => {
                let mut out = vec![1];
                out.extend_from_slice(&0x96u64.to_le_bytes());
                out.extend_from_slice(&36u32.to_le_bytes());
                out.extend_from_slice(b"21086CE3-0000-4000-8000-0000000000AA");
                out.extend_from_slice(&[0; 2]);
                out
            }
        }
    }
}

/// A Y-up `AssetSettings` record with the given unit-system reference,
/// reference slots, and separator between the slots.
fn settings_form(
    unit: Reference,
    first: Reference,
    separator: &[u8],
    second: Reference,
) -> Vec<u8> {
    let template = stream(0, Y_UP_PAIR, Y_UP_PAIR);
    let mut out = template[..settings::UNIT_SYSTEM].to_vec();
    out.extend_from_slice(&unit.bytes());
    out.extend_from_slice(&template[settings::UNIT_SYSTEM + PLAIN..settings::NAMED_VIEWS]);
    out.extend_from_slice(&first.bytes());
    out.extend_from_slice(separator);
    out.extend_from_slice(&second.bytes());
    out.extend_from_slice(&template[settings::SCENE_CENTRE..]);
    out
}

#[test]
fn every_reference_slot_and_separator_form_reads() {
    let slots = [Reference::Null, Reference::Plain, Reference::Typed];
    for unit in slots {
        for first in slots {
            for separator in [[0u8], [1]] {
                for second in slots {
                    let bytes = settings_form(unit, first, &separator, second);
                    assert_eq!(
                        read_stream(&bytes),
                        Some(UpAxisRead::Stated(UpAxis::Y)),
                        "{unit:?} {first:?} {separator:?} {second:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_six_byte_separator_needs_a_form_without_a_typed_reference() {
    let slots = [Reference::Null, Reference::Plain, Reference::Typed];
    for unit in [Reference::Plain, Reference::Typed] {
        for first in slots {
            for second in slots {
                for flag in [0, 1] {
                    let bytes = settings_form(unit, first, &[flag, 0, 0, 0, 0, 0], second);
                    assert_eq!(
                        read_stream(&bytes),
                        Some(untyped_read(&[unit, first, second])),
                        "{unit:?} {first:?} {flag} {second:?}"
                    );
                }
            }
        }
    }
}

/// The read of a Y-up form that only untyped references close.
fn untyped_read(references: &[Reference]) -> UpAxisRead {
    if references.contains(&Reference::Typed) {
        UpAxisRead::RecordUnreadable
    } else {
        UpAxisRead::Stated(UpAxis::Y)
    }
}

/// The long run between the slots: a zero flag byte, a plain reference, a
/// zero `u32`, and a second plain reference.
fn long_run(word: u32) -> Vec<u8> {
    let mut run = vec![0];
    run.extend_from_slice(&Reference::Plain.bytes());
    run.extend_from_slice(&word.to_le_bytes());
    run.extend_from_slice(&Reference::Plain.bytes());
    run
}

#[test]
fn the_long_run_needs_a_form_without_a_typed_reference() {
    let slots = [Reference::Null, Reference::Plain, Reference::Typed];
    for unit in [Reference::Plain, Reference::Typed] {
        for first in slots {
            for second in slots {
                let bytes = settings_form(unit, first, &long_run(0), second);
                assert_eq!(
                    read_stream(&bytes),
                    Some(untyped_read(&[unit, first, second])),
                    "{unit:?} {first:?} {second:?}"
                );
            }
        }
    }
    let worded = settings_form(
        Reference::Plain,
        Reference::Plain,
        &long_run(1),
        Reference::Plain,
    );
    assert_eq!(read_stream(&worded), Some(UpAxisRead::RecordUnreadable));
    let mut unmarked = settings_form(
        Reference::Plain,
        Reference::Plain,
        &long_run(0),
        Reference::Plain,
    );
    unmarked[settings::NAMED_VIEWS + PLAIN + 1 + PLAIN + 4] = 2;
    assert_eq!(read_stream(&unmarked), Some(UpAxisRead::RecordUnreadable));
    for (at, value) in [(0, 2), (1, 2), (1 + 5, 1), (1 + PLAIN + 4 + 5, 1)] {
        let mut run = long_run(0);
        run[at] = value;
        assert_eq!(
            read_stream(&plain_form(&run)),
            Some(UpAxisRead::RecordUnreadable),
            "run byte {at} = {value}"
        );
    }
}

#[test]
fn the_long_run_reads_with_either_flag_and_either_untyped_reference() {
    let untyped = [Reference::Null, Reference::Plain];
    for flag in [0, 1] {
        for first in untyped {
            for second in untyped {
                let mut run = vec![flag];
                run.extend_from_slice(&first.bytes());
                run.extend_from_slice(&[0; 4]);
                run.extend_from_slice(&second.bytes());
                for lighting in untyped {
                    let bytes = settings_form(Reference::Plain, Reference::Plain, &run, lighting);
                    assert_eq!(
                        read_stream(&bytes),
                        Some(UpAxisRead::Stated(UpAxis::Y)),
                        "{flag} {first:?} {second:?} {lighting:?}"
                    );
                }
            }
        }
    }
}

/// `record` with `viewports` in its viewport list and `names` in its
/// client-type name list. The unit-system reference of `record` is plain.
fn listed(record: &[u8], viewports: &[[i32; 4]], names: &[&str]) -> Vec<u8> {
    let names_at = settings::ZERO_D;
    let mut out = record[..settings::UNIT_SYSTEM - 4].to_vec();
    out.extend_from_slice(&u32::try_from(viewports.len()).unwrap().to_le_bytes());
    for side in viewports.iter().flatten() {
        out.extend_from_slice(&side.to_le_bytes());
    }
    out.extend_from_slice(&record[settings::UNIT_SYSTEM..names_at]);
    out.extend_from_slice(&u32::try_from(names.len()).unwrap().to_le_bytes());
    for name in names {
        out.extend_from_slice(&crate::bytes::lp_utf16_bytes(name).unwrap());
    }
    out.extend_from_slice(&record[names_at + 4..]);
    out
}

#[test]
fn the_pairs_move_with_the_viewport_and_client_type_lists() {
    let split = [
        [0, 0, 2148, 1182],
        [0, 1186, 2148, 1198],
        [2152, 0, 2160, 682],
        [2152, 686, 2160, 1198],
    ];
    let no_name: &[&str] = &[];
    let record = plain_form(&[0]);
    for viewports in [&split[..0], &split[..1], &split[..], &[[-640, -480, 0, 0]]] {
        for names in [no_name, &["JointClientType"], &["JointClientType", "Other"]] {
            assert_eq!(
                read_stream(&listed(&record, viewports, names)),
                Some(UpAxisRead::Stated(UpAxis::Y)),
                "{viewports:?} {names:?}"
            );
        }
    }
}

#[test]
fn a_list_that_does_not_close_moves_nothing() {
    let record = plain_form(&[0]);
    let unordered = listed(&record, &[[640, 0, 0, 480]], &[]);
    assert_eq!(read_stream(&unordered), Some(UpAxisRead::RecordUnreadable));
    let mut counted = listed(&record, &[], &["JointClientType"]);
    counted[settings::ZERO_D..settings::ZERO_D + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(read_stream(&counted), Some(UpAxisRead::RecordUnreadable));
}

/// A Y-up record with three plain references and `separator` between the
/// slots.
fn plain_form(separator: &[u8]) -> Vec<u8> {
    settings_form(
        Reference::Plain,
        Reference::Plain,
        separator,
        Reference::Plain,
    )
}

#[test]
fn the_long_run_form_has_the_offsets_of_its_layout_record() {
    use crate::layout::asset_settings_v18 as long_form;
    let bytes = plain_form(&long_run(0));
    assert_eq!(bytes.len(), long_form::LEN);
    let mut second = bytes;
    second[long_form::FRONT_B + 8..long_form::FRONT_B + 16].copy_from_slice(&0.5f64.to_le_bytes());
    assert_eq!(
        read_stream(&second),
        Some(UpAxisRead::Assumed {
            axis: UpAxis::Y,
            copy: 1
        })
    );
}

#[test]
fn the_fixed_offsets_supply_agreeing_stored_pairs_where_no_form_closes() {
    let bytes = template_stream(0, Y_UP_PAIR, Y_UP_PAIR);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Y)));

    let mut scaled = stream(0, Z_UP_PAIR, Z_UP_PAIR);
    scaled[settings::SCENE_SCALE..settings::SCENE_SCALE + 8].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(read_stream(&scaled), Some(UpAxisRead::Stated(UpAxis::Z)));

    // A null second slot closes at this scale; the pairs it reads state no
    // axis, and the pairs at the fixed offsets do.
    let mut closing = stream(0, Z_UP_PAIR, Z_UP_PAIR);
    let moved = settings::SCENE_SCALE - (PLAIN - 1) - (WIDE - 1);
    for value in 0..3 {
        closing[moved + 8 * value..moved + 8 * value + 8].copy_from_slice(&1.8f64.to_le_bytes());
    }
    assert_eq!(read_stream(&closing), Some(UpAxisRead::Stated(UpAxis::Z)));

    let differing = template_stream(0, Y_UP_PAIR, Z_UP_PAIR);
    assert_eq!(read_stream(&differing), Some(UpAxisRead::RecordUnreadable));
    let other = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let unstored = template_stream(0, other, other);
    assert_eq!(read_stream(&unstored), Some(UpAxisRead::RecordUnreadable));
}

#[test]
fn the_form_with_typed_references_reads_within_its_own_length() {
    let mut bytes = settings_form(Reference::Typed, Reference::Typed, &[1], Reference::Typed);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Y)));
    bytes.extend_from_slice(&[0xAA; 64]);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Y)));
}

#[test]
fn the_pairs_move_with_the_reference_widths() {
    let bytes = settings_form(Reference::Typed, Reference::Null, &[1], Reference::Typed);
    let shift = TYPED - PLAIN;
    let second_shift = shift - (PLAIN - 1) - (WIDE - 1) + shift;
    assert_eq!(bytes.len(), settings::TEMPLATE.len() + second_shift);
    let mut first = bytes.clone();
    first[settings::UP_A + shift + 8..settings::UP_A + shift + 16]
        .copy_from_slice(&0.5f64.to_le_bytes());
    assert_eq!(
        read_stream(&first),
        Some(UpAxisRead::Assumed {
            axis: UpAxis::Y,
            copy: 2
        })
    );
    let mut second = bytes;
    second[settings::FRONT_B + second_shift + 8..settings::FRONT_B + second_shift + 16]
        .copy_from_slice(&0.5f64.to_le_bytes());
    assert_eq!(
        read_stream(&second),
        Some(UpAxisRead::Assumed {
            axis: UpAxis::Y,
            copy: 1
        })
    );
}

#[test]
fn an_unstored_form_is_unreadable() {
    let separator = settings_form(Reference::Plain, Reference::Plain, &[2], Reference::Plain);
    assert_eq!(read_stream(&separator), Some(UpAxisRead::RecordUnreadable));

    let mut marker = settings_form(Reference::Plain, Reference::Plain, &[0], Reference::Plain);
    marker[settings::NAMED_VIEWS] = 2;
    assert_eq!(read_stream(&marker), Some(UpAxisRead::RecordUnreadable));

    let plain = settings_form(Reference::Plain, Reference::Plain, &[0], Reference::Null);
    let scale_at = settings::SCENE_SCALE - (WIDE - 1) - (PLAIN - 1);
    for value in 0..3 {
        let mut scale = plain.clone();
        scale[scale_at + 8 * value..scale_at + 8 * value + 8]
            .copy_from_slice(&1.0f64.to_le_bytes());
        assert_eq!(
            read_stream(&scale),
            Some(UpAxisRead::RecordUnreadable),
            "scale value {value}"
        );
    }
}

/// A record in the form of type version 0 with a default scene.
fn first_form_record(first: ([f64; 3], [f64; 3]), second: ([f64; 3], [f64; 3])) -> Vec<u8> {
    use crate::layout::asset_settings_v0 as form;
    let mut out = settings_form(Reference::Plain, Reference::Plain, &[0], Reference::Plain);
    out.truncate(form::ZERO_B);
    out.resize(form::LEN, 0);
    let plain = Reference::Plain.bytes();
    out[form::UNIT_SYSTEM..form::VIEW_A_EXTENT_0].copy_from_slice(&plain);
    for (at, values) in [
        (form::FRONT_A, first.0),
        (form::UP_A, first.1),
        (form::SCENE_SCALE, super::SCENE_SCALE_VALUE),
        (form::FRONT_B, second.0),
        (form::UP_B, second.1),
    ] {
        for (slot, value) in values.iter().enumerate() {
            out[at + 8 * slot..at + 8 * slot + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    out
}

#[test]
fn the_form_of_type_version_zero_reads_only_with_two_equal_stored_pairs() {
    use crate::layout::asset_settings_v0 as form;
    for (pair, axis) in [(Y_UP_PAIR, UpAxis::Y), (Z_UP_PAIR, UpAxis::Z)] {
        let record = first_form_record(pair, pair);
        assert_eq!(read_stream(&record), Some(UpAxisRead::Stated(axis)));
        for damaged in [form::ZERO_B, form::UNIT_SYSTEM, form::SCENE_SCALE] {
            let mut record = record.clone();
            record[damaged] ^= 0x40;
            assert_eq!(
                read_stream(&record),
                Some(UpAxisRead::RecordUnreadable),
                "byte {damaged}"
            );
        }
    }
    let differing = first_form_record(Y_UP_PAIR, Z_UP_PAIR);
    assert_eq!(read_stream(&differing), Some(UpAxisRead::RecordUnreadable));
}

#[test]
fn one_recognised_pair_supplies_the_axis_and_charges_an_assumption() {
    let zero = ([0.0; 3], [0.0; 3]);
    for (first, second, copy) in [(Y_UP_PAIR, zero, 1), (zero, Y_UP_PAIR, 2)] {
        let read = read_stream(&stream(0, first, second)).unwrap();
        assert_eq!(
            read,
            UpAxisRead::Assumed {
                axis: UpAxis::Y,
                copy
            }
        );
        let mut axis = None;
        let mut losses = Vec::new();
        apply(read, &mut axis, &mut losses);
        assert_eq!(axis, Some(UpAxis::Y));
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::SettingsUpAxisCopyAssumed.kind()
        );
    }
}
