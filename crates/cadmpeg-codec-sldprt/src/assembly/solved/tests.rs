// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::transform::Transform;

use super::super::tests::{display_record, TURN_Z};
use super::DisplayPlacements;

fn read(payload: &[u8]) -> DisplayPlacements {
    DisplayPlacements::read(&service_decode_context(), payload).expect("read")
}

fn path(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

#[test]
fn a_record_states_a_column_rotation_and_a_translation_in_metres() {
    let records = read(&display_record(
        "Sub-1@Top/Pin-2@Sub",
        Some(TURN_Z),
        [0.001, 0.002, 0.003],
    ));
    let expected = Transform::affine([
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ]);
    assert_eq!(records.get(&path(&["Sub-1", "Pin-2"])), expected);
}

#[test]
fn a_record_without_a_rotation_has_the_identity_rotation() {
    let records = read(&display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]));
    assert_eq!(records.get(&path(&["Pin-2"])), Some(Transform::identity()));
}

#[test]
fn a_class_declaration_opens_a_record() {
    let record = display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]);
    let declared = [b"uoTempAssemblySHDData_c".as_slice(), &record[2..]].concat();
    assert!(read(&declared).get(&path(&["Pin-2"])).is_some());
}

#[test]
fn bytes_that_are_not_an_instance_record_place_nothing() {
    let record = display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]);
    let end = record.len();
    let untagged = [&[0x39, 0x00], &record[2..]].concat();
    let mut unknown_flag = record.clone();
    unknown_flag[end - 33] = 2;
    let mut scaled = record.clone();
    scaled[end - 8..].copy_from_slice(&2.0_f64.to_le_bytes());
    let reflected = display_record(
        "Pin-2@Top",
        Some([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
        [0.0, 0.0, 0.0],
    );
    let truncated = record[..end - 1].to_vec();
    for payload in [untagged, unknown_flag, scaled, reflected, truncated] {
        assert!(read(&payload).records.is_empty(), "{payload:02x?}");
    }
    for name in ["Pin-2", "@Top", "Pin-2@", "Sub-1@Top/Pin-2"] {
        let payload = display_record(name, None, [0.0, 0.0, 0.0]);
        assert!(read(&payload).records.is_empty(), "{name}");
    }
}

#[test]
fn an_instance_with_two_records_has_no_placement() {
    let record = display_record("Pin-2@Top", None, [0.0, 0.0, 0.0]);
    assert_eq!(
        read(&[record.clone(), record].concat()).get(&path(&["Pin-2"])),
        None
    );
}
