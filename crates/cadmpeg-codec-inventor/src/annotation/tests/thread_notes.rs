// SPDX-License-Identifier: Apache-2.0
//! Thread hole notes read through their ISO metric designation.

use cadmpeg_ir::design::parameter::Tolerance as DimensionTolerance;

use super::{
    close, dimension_of, has_note, hole_fixture, losses, push_lp_utf16, push_u16, push_u32, qref,
    run, value_record, Fixture, InventorLossCode, HOLE_VALUE, OWNER_AT, PLAIN_FLAGS, REFERENCE_AT,
    VALUE_AT,
};

const THREAD_TEXT: &str = "<QTYNOTE><THDCD> - <THRC> \\F2;x\\F1; <THRD>";

/// The fields of one thread hole value record.
struct Thread<'a> {
    size: Vec<u16>,
    designation: Vec<u16>,
    text: &'a str,
    display: u32,
    /// Words between the reference parameter and the size text.
    before: Vec<u32>,
    /// The record ends after its hole parameters.
    cut: bool,
}

fn thread(size: &str, designation: &str) -> Thread<'static> {
    Thread {
        size: size.encode_utf16().collect(),
        designation: designation.encode_utf16().collect(),
        text: THREAD_TEXT,
        display: 0,
        before: Vec::new(),
        cut: false,
    }
}

fn push_units(bytes: &mut Vec<u8>, units: &[u16]) {
    push_u32(bytes, u32::try_from(units.len()).expect("text length"));
    for unit in units {
        push_u16(bytes, *unit);
    }
}

/// A thread hole value record: the size and designation texts before its
/// hole parameters, then three bytes, the tap-drill and class texts, a byte,
/// a u32, its text, and a tolerance block with the slots `±0.025`.
fn thread_value(note: &Thread<'_>) -> Vec<u8> {
    let mut bytes = value_record(1, 0, note.display, 0.0, 0.0);
    for word in &note.before {
        push_u32(&mut bytes, *word);
    }
    push_units(&mut bytes, &note.size);
    push_units(&mut bytes, &note.designation);
    for _ in 0..4 {
        push_u32(&mut bytes, qref(REFERENCE_AT));
    }
    if note.cut {
        return bytes;
    }
    bytes.extend([1, 1, 0]);
    push_lp_utf16(&mut bytes, "10.25");
    push_lp_utf16(&mut bytes, "6H");
    bytes.push(1);
    push_u32(&mut bytes, 0);
    push_lp_utf16(&mut bytes, note.text);
    for word in [0, 0, 3, 0] {
        push_u32(&mut bytes, word);
    }
    for value in [0.0, 0.0, 0.025, -0.025_f64] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

fn thread_fixture(note: &Thread<'_>) -> Fixture {
    let mut fixture = hole_fixture(PLAIN_FLAGS, "\\F2;n\\F1;<HDIA> THRU");
    fixture.put(VALUE_AT, HOLE_VALUE, thread_value(note));
    fixture
}

/// The nominal and tolerance of the one dimension that `note` gives, with
/// the thread loss and no other.
fn read(fixture: &Fixture) -> (f64, Option<DimensionTolerance>) {
    let (annotations, outcome) = run(fixture, OWNER_AT);
    let dimension = dimension_of(&annotations[0]);
    assert_eq!(losses(&outcome).len(), 1);
    assert!(has_note(
        &outcome,
        InventorLossCode::PmiThreadDiameterAssumed
    ));
    (
        dimension.literal_nominal().expect("nominal").value.get(),
        dimension.tolerance.clone(),
    )
}

fn assert_native(note: &Thread<'_>) {
    let (annotations, outcome) = run(&thread_fixture(note), OWNER_AT);
    assert!(annotations.is_empty());
    assert!(has_note(&outcome, InventorLossCode::PmiRecordMalformed));
    assert!(!has_note(
        &outcome,
        InventorLossCode::PmiThreadDiameterAssumed
    ));
}

#[test]
fn a_thread_hole_note_states_the_size_of_its_metric_designation() {
    for (size, designation, diameter) in [
        ("12", "M12x1.75", 12.0),
        ("3", "M3x0.5", 3.0),
        ("12.5", "M12.5x1.5", 12.5),
    ] {
        let (nominal, tolerance) = read(&thread_fixture(&thread(size, designation)));
        assert!(close(nominal, diameter), "{designation}: {nominal}");
        assert!(tolerance.is_none(), "{designation}");
    }
}

#[test]
fn a_thread_note_whose_size_differs_from_its_designation_stays_native() {
    assert_native(&thread("10", "M12x1.75"));
}

/// The four units `2, 0, 'M', '3'` also end in the two units `M3` that the
/// u32 `2` before them counts.
#[test]
fn a_thread_text_that_two_counts_frame_stays_native() {
    let mut note = thread("3", "M3x0.5");
    note.designation = [2, 0].into_iter().chain("M3x0.5".encode_utf16()).collect();
    assert_native(&note);
}
