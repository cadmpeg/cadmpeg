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
fn a_negative_zero_component_is_a_zero_component() {
    let y_up = ([-0.0, 0.0, -1.0], [-0.0, 1.0, -0.0]);
    let bytes = stream(0, y_up, Y_UP_PAIR);
    assert_eq!(read_stream(&bytes), Some(UpAxisRead::Stated(UpAxis::Y)));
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

const PLAIN: usize = super::PLAIN_REFERENCE_LEN;

/// The stored forms of a reference field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reference {
    Plain,
}

impl Reference {
    fn bytes(self) -> Vec<u8> {
        match self {
            Self::Plain => {
                let mut out = vec![1];
                out.extend_from_slice(&0x96u32.to_le_bytes());
                out.extend_from_slice(&[0; 6]);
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
